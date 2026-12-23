//! Fragmented MP4 (fMP4) のデマルチプレックス機能を提供するモジュール
//!
//! このモジュールは、fMP4 形式の初期化セグメントとメディアセグメントを解析して
//! サンプルを取り出すための機能を提供する。
//!
//! # fMP4 の構造
//!
//! fMP4 は以下の 2 種類のセグメントで構成される:
//!
//! - **初期化セグメント**: `ftyp` + `moov` (`mvex` / `trex` を含む)
//! - **メディアセグメント**: `moof` + `mdat` のペア（繰り返し）
//!   - `moof` の前に `styp` / `sidx` など、`moof` と `mdat` の間や `mdat` の後ろに `free` などのボックスが置かれることがある
//!
//! # Examples
//!
//! ```no_run
//! use shiguredo_mp4::demux::Fmp4SegmentDemuxer;
//!
//! # fn main() -> Result<(), Box<dyn 'static + std::error::Error>> {
//! let mut demuxer = Fmp4SegmentDemuxer::new();
//!
//! // 初期化セグメントを処理する
//! let init_data: &[u8] = todo!("bytes of the init segment");
//! demuxer.handle_init_segment(init_data)?;
//!
//! let tracks = demuxer.tracks()?;
//! println!("Found {} track(s)", tracks.len());
//!
//! // メディアセグメントを処理する
//! let segment_data: &[u8] = todo!("bytes of a media segment");
//! let samples = demuxer.handle_media_segment(segment_data)?;
//! for sample in &samples {
//!     let data = &segment_data[sample.data_offset as usize
//!         ..sample.data_offset as usize + sample.data_size];
//!     // data を処理...
//! }
//! # Ok(())
//! # }
//! ```
use alloc::{format, vec, vec::Vec};

use crate::{
    BoxHeader, BoxSize, BoxType, Decode, Encode, Error, TrackKind,
    boxes::{
        FtypBox, HdlrBox, MdatBox, MoofBox, MoovBox, PsshBox, SaioBox, SaizBox,
        SampleEncryptionInfo, SampleEntry, SbgpBox, SeigEntry, SencBox, SencSample, SencSamples,
        SgpdBox, SgpdEntry, StypBox, Subsample, TencBox, TfhdBox, TrafBox, TrexBox, TrunBox,
        TrunSample, TrunSamples, UnknownBox,
    },
    boxes_cenc::SEIG_GROUPING_TYPE,
    demux_mp4_file::{DemuxError, Sample, TrackInfo},
};

#[derive(Debug, Clone)]
struct TrackRuntime {
    trex: TrexBox,
    current_sample_description_index: Option<u32>,

    /// 次に `tfdt` の無い `traf` が始まるデコード時刻（累積 DTS）
    ///
    /// 初期値は 0。`tfdt` がある `traf` を処理した場合は、その `base_media_decode_time` に
    /// その `traf` のサンプルの duration の和を足した値になる。`tfdt` が無い `traf` を
    /// 処理した場合は、この値にその `traf` のサンプルの duration の和を足した値になる。
    /// `duration-is-empty` の空き時間も含む。
    next_decode_time: u64,

    /// 初期化セグメントの `stbl` にある `grouping_type` が `seig` の `sgpd`
    ///
    /// `traf` の `sbgp` が `1..=0x10000` の index で参照する。
    seig_sgpd: Option<SgpdBox>,
}

/// 初期化セグメントで読み飛ばしたトラック
///
/// 映像・音声・字幕以外のハンドラー種別のトラックは、サンプルを返さないためトラック情報に登録しない。
/// ただし、メディアセグメントの `traf` を読み飛ばすために、track_id と `trex` を記録する
#[derive(Debug, Clone)]
struct SkippedTrack {
    track_id: u32,

    /// `trex` は `moov` の各トラックに 1 つずつ必須とされている（ISO/IEC 14496-12:2022 の 8.8.3.1）が、
    /// 読み飛ばすトラックでは初期化セグメントの時点で欠落をエラーにしないため `Option` で持つ
    trex: Option<TrexBox>,
}

/// メディアセグメントの処理中に、共通の展開処理から出力先へ渡すサンプル
///
/// サンプルエントリーの実体は保持せず、内部の demuxer の `sample_entries` における添字だけを保持する。
/// セグメント demuxer の公開 API では即座に公開の [`Sample`] へ変換し、ファイル demuxer では
/// 取り出し順に並べ替える保留要素を構築するために使う。
#[derive(Debug)]
pub(crate) struct PendingSample {
    /// 内部の demuxer の `track_infos` / `track_runtimes` / `sample_entries` における添字
    pub(crate) track_index: usize,

    /// このサンプルに解決済みのサンプルエントリーの添字
    pub(crate) sample_entry_index: usize,

    /// 公開 API の `Sample` にサンプルエントリーを付けるかどうか
    ///
    /// セグメント demuxer 自身の公開 API を組み立てるときに使う。
    /// ファイル demuxer は取り出し順に並べ替えた後で独自に判定するため、この値を使わない。
    emit_sample_entry: bool,

    pub(crate) timestamp: u64,
    pub(crate) duration: u32,
    pub(crate) keyframe: bool,
    pub(crate) data_offset: u64,
    pub(crate) data_size: usize,
    pub(crate) composition_time_offset: Option<i64>,
    pub(crate) encryption_info: Option<SampleEncryptionInfo>,
}

/// fMP4 デマルチプレックス処理を行うための構造体
///
/// 基本的な使用フロー:
/// 1. [`new()`](Self::new) でインスタンスを作成
/// 2. [`handle_init_segment()`](Self::handle_init_segment) で初期化セグメント（`ftyp` + `moov`）を処理
/// 3. [`handle_media_segment()`](Self::handle_media_segment) を繰り返し呼び出してサンプルを取得
#[derive(Debug, Clone)]
pub struct Fmp4SegmentDemuxer {
    track_infos: Vec<TrackInfo>,
    track_runtimes: Option<Vec<TrackRuntime>>,
    /// 初期化セグメントの各対応トラックの `stsd` エントリー
    ///
    /// `track_runtimes` を可変借用したまま、出力の [`Sample`] からサンプルエントリーを
    /// 不変参照できるように、実行時の状態を持つ `TrackRuntime` から分離している。
    sample_entries: Vec<Vec<SampleEntry>>,
    skipped_tracks: Vec<SkippedTrack>,
    pssh_boxes: Vec<PsshBox>,
    /// 直前の成功したメディアセグメントの先頭にあった `styp` ボックス
    styp: Option<StypBox>,
}

impl Fmp4SegmentDemuxer {
    /// 新しい [`Fmp4SegmentDemuxer`] インスタンスを生成する
    #[expect(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            track_infos: Vec::new(),
            track_runtimes: None,
            sample_entries: Vec::new(),
            skipped_tracks: Vec::new(),
            pssh_boxes: Vec::new(),
            styp: None,
        }
    }

    /// 初期化セグメント（`ftyp` + `moov`）を処理する
    ///
    /// このメソッドはトラック情報と `trex` のデフォルト値を初期化する。
    /// 2 回目以降の呼び出しは [`DemuxError::InvalidState`] を返す。
    ///
    /// ハンドラー種別が `vide` / `soun` / `subt` / `text` 以外のトラックは、
    /// サンプルを返さないためトラック情報に登録せずに読み飛ばす。
    /// 読み飛ばしたトラックの track_id と `trex` は、メディアセグメントでそのトラックの `traf` を
    /// 読み飛ばすために記録する。`trex` がなくても初期化は成功する。
    pub fn handle_init_segment(&mut self, data: &[u8]) -> Result<(), DemuxError> {
        if self.track_runtimes.is_some() {
            return Err(DemuxError::InvalidState(
                "Init segment has already been processed",
            ));
        }

        let mut offset = 0;

        if data.len() >= BoxHeader::MIN_SIZE {
            let (header, _) = BoxHeader::decode(data)?;
            if header.box_type == FtypBox::TYPE {
                let (_, ftyp_size) = FtypBox::decode(data)?;
                offset = ftyp_size;
            }
        }

        let moov_box = loop {
            if offset >= data.len() {
                return Err(DemuxError::DecodeError(Error::invalid_data(
                    "moov box not found in init segment",
                )));
            }
            let (header, _) = BoxHeader::decode(&data[offset..])?;
            if header.box_type == MoovBox::TYPE {
                let (moov, _) = MoovBox::decode(&data[offset..])?;
                break moov;
            }
            let box_size = usize::try_from(header.box_size.get()).map_err(|_| {
                DemuxError::DecodeError(Error::invalid_data("box size exceeds usize::MAX"))
            })?;
            if box_size == 0 {
                return Err(DemuxError::DecodeError(Error::invalid_data(
                    "found box with size=0 before moov in init segment",
                )));
            }
            offset = offset.checked_add(box_size).ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data("box offset overflow in init segment"))
            })?;
        };

        let pssh_boxes = moov_box.pssh_boxes;
        let movie_timescale = moov_box.mvhd_box.timescale;
        let mvex_box = moov_box.mvex_box.ok_or_else(|| {
            DemuxError::DecodeError(Error::invalid_data(
                "moov box does not contain mvex box (not an fMP4 init segment)",
            ))
        })?;
        let trex_list = mvex_box.trex_boxes;

        let mut track_infos = Vec::new();
        let mut track_runtimes = Vec::new();
        let mut sample_entries_by_track = Vec::new();
        let mut skipped_tracks = Vec::new();
        for trak in moov_box.trak_boxes {
            let track_id = trak.tkhd_box.track_id;
            let kind = match trak.mdia_box.hdlr_box.handler_type {
                HdlrBox::HANDLER_TYPE_VIDE => TrackKind::Video,
                HdlrBox::HANDLER_TYPE_SOUN => TrackKind::Audio,
                // 字幕トラックのハンドラー種別は `subt` (stpp) / `text` (wvtt / tx3g) の 2 種類
                HdlrBox::HANDLER_TYPE_SUBT | HdlrBox::HANDLER_TYPE_TEXT => TrackKind::Subtitle,
                _ => {
                    // 対応していないトラックはサンプルを返さないため、トラック情報には登録しない。
                    // メディアセグメントの `traf` を読み飛ばすために、track_id と `trex` だけ記録する。
                    // `trex` の欠落はここではエラーにしない
                    let trex = trex_list
                        .iter()
                        .find(|trex_box| trex_box.track_id == track_id)
                        .cloned();
                    skipped_tracks.push(SkippedTrack { track_id, trex });
                    continue;
                }
            };

            // `seig` の track-level サンプルグループを取り出す。
            // `grouping_type` が `seig` の track-level `sbgp` は、トラック先頭からの
            // 通算サンプル番号が必要になるため対象外とする
            let seig_sgpd =
                track_level_seig_sgpd(&trak.mdia_box.minf_box.stbl_box.unknown_boxes, track_id)?;
            let sample_entries = trak.mdia_box.minf_box.stbl_box.stsd_box.entries;
            if sample_entries.is_empty() {
                return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                    "stsd box is empty for track_id={track_id}",
                ))));
            }
            sample_entries_by_track.push(sample_entries);

            let trex = trex_list
                .iter()
                .find(|trex_box| trex_box.track_id == track_id)
                .cloned()
                .ok_or_else(|| {
                    DemuxError::DecodeError(Error::invalid_data(format!(
                        "trex not found for track_id={track_id}",
                    )))
                })?;

            let edit_list = trak.edts_box.and_then(|edts_box| edts_box.elst_box);
            track_infos.push(TrackInfo {
                track_id,
                kind,
                duration: trak.mdia_box.mdhd_box.duration,
                timescale: trak.mdia_box.mdhd_box.timescale,
                movie_timescale,
                edit_list,
            });
            track_runtimes.push(TrackRuntime {
                trex,
                current_sample_description_index: None,
                next_decode_time: 0,
                seig_sgpd,
            });
        }

        self.track_infos = track_infos;
        self.track_runtimes = Some(track_runtimes);
        self.sample_entries = sample_entries_by_track;
        self.skipped_tracks = skipped_tracks;
        self.pssh_boxes = pssh_boxes;
        Ok(())
    }

    /// 初期化セグメントに含まれる `pssh` ボックス群を返す
    ///
    /// [`handle_init_segment()`](Self::handle_init_segment) を呼ぶ前は空スライスを返す。
    pub fn pssh_boxes(&self) -> &[PsshBox] {
        &self.pssh_boxes
    }

    /// 直前の成功したメディアセグメントの先頭にあった `styp` ボックスを返す
    ///
    /// 次のいずれかに該当する場合は `None` を返す。
    ///
    /// - [`handle_init_segment()`](Self::handle_init_segment) を呼ぶ前
    /// - 直前の成功したメディアセグメントの先頭に `styp` がない場合
    /// - 先頭の `styp` をデコードできなかった場合（その `styp` は読み飛ばす）
    ///
    /// 2 個目以降の `styp` と、`mdat` の後ろにある `styp` は無視する。
    /// [`handle_media_segment()`](Self::handle_media_segment) がエラーを返した場合、
    /// この値は直前の成功した呼び出しのまま変わらない。
    pub fn styp(&self) -> Option<&StypBox> {
        self.styp.as_ref()
    }

    /// 初期化済みのトラック情報を返す
    pub fn tracks(&self) -> Result<&[TrackInfo], DemuxError> {
        if self.track_runtimes.is_none() {
            return Err(DemuxError::InvalidState(
                "Init segment has not been processed yet",
            ));
        }
        Ok(&self.track_infos)
    }

    /// メディアセグメント（`moof` + `mdat`）を処理してサンプルのリストを返す
    ///
    /// `moof` より前、`moof` と `mdat` の間、`mdat` の後ろにあるトップレベルボックス
    /// （`sidx` / `ssix` / `prft` / `free` など）は、種別を問わず中身を解釈せずに読み飛ばす。
    /// 例外として、メディアセグメントの先頭にある `styp` だけは型付きで読み、
    /// [`styp()`](Self::styp) から取得できるようにする。
    /// ただし、保持するのはボックス全体が入力内にあり、デコードに成功した場合だけである。
    /// デコードに失敗した場合は従来どおり読み飛ばしてエラーにしない。
    /// 2 個目以降の `styp` と `mdat` の後ろにある `styp` は無視する。
    /// `moof` より前にある `ftyp` / `moov` / `mdat` も同じく読み飛ばし、`moov` があってもその内容は反映しない。
    /// トラックの設定には、常に [`handle_init_segment()`](Self::handle_init_segment) で処理した内容を使う。
    ///
    /// 読み飛ばしたボックスの分は `data_offset` に足さない。
    /// `trun` の `data_offset` は `tfhd` で決まる基準（ISO/IEC 14496-12:2022 の 8.8.7.1）に足す値であり（同 8.8.8.3）、
    /// `moof` と `mdat` の間にボックスがあるファイルでは、書き手がその分を含めた値を `trun` に書く。
    ///
    /// 返される [`Sample`] の `data_offset` は、
    /// `data` スライスの先頭からのバイトオフセットである。
    /// 読み飛ばしたボックスがあっても、基準は `moof` の先頭ではなく `data` スライスの先頭のままである。
    ///
    /// `sample_entry` は各トラックの最初のサンプル、または
    /// sample description index が変わったサンプルでのみ `Some` になる。
    ///
    /// # `senc` と `saiz` / `saio` の整合
    ///
    /// 同じ `traf` に `senc` と `saiz` が併存する場合は、`saiz.sample_count` が `senc` の件数と
    /// 一致し、`saiz` の各サンプルの SAI 長が `senc` の SAI 長と一致しなければならない。
    /// `saiz.default_sample_info_size` が 0 でなければ全サンプルの SAI 長を既定長と比較し、
    /// 0 なら `saiz.sample_info_sizes` の各値と比較する。`senc` が
    /// [`SencSamples::CountOnly`] の場合は各サンプルの SAI 長を 0 として扱う。
    ///
    /// 同じ `traf` に `senc` と `saio` が併存する場合は、`saio` の offset が `senc` の SAI の
    /// 位置を指さなければならない。offset が 1 個なら `senc` の SAI 先頭と照合し、それ以外は
    /// `trun` の数と同数を要求して、各 `trun` の offset を `senc` の SAI 先頭に先行する
    /// すべての `trun` の SAI 長を加えた位置と照合する。`trun` が無い場合は offset が 0 個、
    /// または `senc` の SAI 先頭を指す 1 個でなければならない。
    ///
    /// `saiz` だけ、または `saio` だけが併存する場合は、存在する箱だけを照合する。
    /// これらの不一致、`senc` の SAI の範囲外を指す offset、`trun` のサンプル数の合計と
    /// `senc` の件数の不一致は `ErrorKind::InvalidData` の [`DemuxError::DecodeError`] になる。
    /// `senc` と `saio` が併存する場合に限り、入力の `moof` の生バイト列を走査して `senc` の
    /// 位置を求める。この走査では `moof` と `traf` の直下に size=0 のボックスがあると
    /// `InvalidData` になる。`senc` 単独の入力と `senc` の無い入力の扱いは変えない。
    /// `senc` + `saiz` のみの場合は生バイト列を走査せず、存在する `saiz` の整合検査だけを行う。
    ///
    /// なお、ここでの扱いは ISO/IEC 14496-12:2022 の 8.7.8 / 8.7.9 / 8.8.14 と
    /// ISO/IEC 23001-7:2023 の 7.2.1 に基づくものであり、将来の改訂で変わる可能性がある。
    ///
    /// 返す各サンプルの `timestamp` は、`tfdt` のあるトラックフラグメントではその
    /// `base_media_decode_time` を、`tfdt` の無いトラックフラグメントでは、同じトラックの
    /// 先行する `tfdt` が無ければ 0 から、あればその値から数えた累積 DTS を先頭 DTS とする。
    /// 同じ `moof` 内に同じトラックの `traf` が複数ある場合は、先に処理した `traf` の
    /// サンプル duration も含める。フラグメント内の 2 個目以降のサンプルは、直前のサンプルの
    /// duration を足した値になる。`duration-is-empty` の空き時間も含める。
    ///
    /// # サンプル数の上限
    ///
    /// 1 回の呼び出しで返すサンプルの総数は `data` のバイト数以下に制限される。さらに、
    /// `L = data.len()` として `min(L, max(65_536, L / 4))` 件の予算を超える場合は
    /// `ErrorKind::InvalidData` の [`DemuxError::DecodeError`] を返す。
    /// これは出力サンプルと暗号化情報の固定費から決めるこのライブラリ独自の上限であり、実行環境の
    /// 型サイズによって変わらない。ISO/IEC 14496-12:2022 の 8.8.8.2〜8.8.8.3 では `trun` の
    /// 行は空でもよく、フィールドがある行は最小 4 バイトであるため、行にフィールドがない形式の
    /// 小さなサンプルの列は、この上限により従来受理していたものも拒否することがある。
    /// 可変長データや暗号化情報のヒープ確保を含む総メモリ使用量を保証するものではない。
    /// なお、ここでの扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
    ///
    /// # 対応していないトラック
    ///
    /// [`handle_init_segment()`](Self::handle_init_segment) で読み飛ばしたトラックの `traf` からは
    /// サンプルを返さない。ただし `default_base_is_moof = false` かつ `base_data_offset` なしの場合は、
    /// 2 番目以降の `traf` の基準位置が直前の `traf` のデータ末尾になるため、
    /// 読み飛ばす `traf` についてもデータ末尾を計算しておく。
    /// その計算で `trex` の既定値（`default_sample_size`）が要るのに `trex` がない場合はエラーになる。
    /// `moov` に存在しない track_id の `traf` もエラーになる。
    ///
    /// # 制限事項
    ///
    /// 1 回の呼び出しで処理できるのは単一の `moof` + `mdat` ペアのみ。
    /// `mdat` の後ろに `moof` がある場合（入力に `moof` + `mdat` のペアが複数含まれる場合）や、
    /// `moof` の後ろで `mdat` より先に別の `moof` が出た場合はエラーになる。
    ///
    /// ISO/IEC 14496-12:2022 の 8.8.12.1 は、`tfdt` が先行するサンプルの duration の和を
    /// 超える場合に直前サンプルの duration を延ばすことを定めているが、この実装ではその
    /// 延長を行わない。
    ///
    /// 次の入力もエラーになる。
    ///
    /// - `moof` が見つからない場合
    /// - `mdat` が見つからないまま入力の末尾に達した場合
    /// - `moof` より前にサイズが 0 のボックス（32 ビットの size=0、または size=1 + largesize=0）がある場合
    /// - `moof` と `mdat` の間にサイズが 0 のボックスがある場合
    /// - `mdat` の後ろに、size=1 + largesize=0 のボックス、宣言サイズが入力の末尾を超えるボックス、
    ///   ボックスヘッダーに満たない端数がある場合
    /// - 1 回の呼び出しで返すサンプルの総数が `data` のバイト数を超える場合、
    ///   または `min(L, max(65_536, L / 4))` 件の予算を超える場合（`L = data.len()`）
    ///
    /// `mdat` の後ろにある 32 ビットの size=0 のボックスは、入力の末尾まで続くボックスとして受け付ける。
    ///
    /// # サポートする `base_data_offset` モード
    ///
    /// - `tfhd` に `base_data_offset` が明示されている場合: その値を `data` スライス先頭からの相対値として使用する。
    ///   `handle_media_segment_with_file_offset` ではファイル先頭からの絶対値をスライス先頭からの相対値に変換する
    /// - `default_base_is_moof = true` かつ `base_data_offset` なし: moof 先頭を基準とする
    /// - `default_base_is_moof = false` かつ `base_data_offset` なし: 最初の `traf` は moof 先頭、2 番目以降は前の `traf` のデータ末尾を基準とする（ISO 14496-12 Section 8.8.8）
    ///
    /// # エラー返却時の内部状態
    ///
    /// エラーを返した場合も内部状態は変わらない。
    /// そのため、エラーの後も同じインスタンスを使い続けられる。
    /// その後に渡したメディアセグメントで `sample_entry` が `Some` になるサンプルと
    /// `timestamp` は、エラーを返した呼び出しがなかった場合と同じになる。
    /// [`styp()`](Self::styp) が返す値も、エラーを返した呼び出しの前後で変わらない。
    pub fn handle_media_segment(&mut self, data: &[u8]) -> Result<Vec<Sample<'_>>, DemuxError> {
        self.handle_media_segment_inner(data, None)
    }

    /// ファイル全体を読み込むデマルチプレクサ向けにメディアセグメントを処理する
    ///
    /// `file_offset` は `data` の先頭がファイル先頭から何バイト目かを表す。
    /// `tfhd` の `base_data_offset` がファイル先頭からの絶対値である場合に、
    /// スライス先頭からの相対値へ変換するために使う。
    ///
    /// 返すサンプルの総数は `data` のバイト数以下かつ `min(L, max(65_536, L / 4))` 件以下に
    /// 制限される（`L = data.len()`）。上限を超えた場合のエラーと、`trun` の行にフィールドがない
    /// 形式の小さなサンプルを拒否することがあるという受理範囲の変更は
    /// [`handle_media_segment()`](Self::handle_media_segment) と同じである。
    pub fn handle_media_segment_with_file_offset(
        &mut self,
        data: &[u8],
        file_offset: u64,
    ) -> Result<Vec<Sample<'_>>, DemuxError> {
        self.handle_media_segment_inner(data, Some(file_offset))
    }

    /// ファイル全体を読み込むデマルチプレクサ向けに、サンプルを `map_sample` で変換した `Vec<T>` を返す
    ///
    /// `map_sample` は `traf` / `trun` 順に、1 サンプルにつき 1 回呼ばれ、`Result<T, DemuxError>` を
    /// 返す。サンプルのデータ範囲の検査後に呼ばれ、そのサンプルの decode time のオーバーフロー検査や
    /// `mdat` の後ろのトップレベルボックスを含む後続の検証は呼び出しより後に行われる。そのため、
    /// 後続の検証で全体がエラーになった場合も、その時点までの `map_sample` は呼ばれている。
    /// 呼び出しがエラーになった場合は変換済みの値を破棄し、内部状態を書き戻さない
    /// （`map_sample` の副作用は取り消さない）。
    /// [`Fmp4FileDemuxer`](crate::demux::Fmp4FileDemuxer) はここで、ファイル側の保留サンプルを
    /// 直接構築する。
    ///
    /// `file_offset` は [`handle_media_segment_with_file_offset()`](Self::handle_media_segment_with_file_offset) と同じ意味である。
    pub(crate) fn handle_media_segment_with_file_offset_map<T>(
        &mut self,
        data: &[u8],
        file_offset: u64,
        map_sample: impl FnMut(PendingSample) -> Result<T, DemuxError>,
    ) -> Result<Vec<T>, DemuxError> {
        let (samples, styp) = Self::handle_media_segment_into(
            &self.track_infos,
            &self.sample_entries,
            &mut self.track_runtimes,
            &self.skipped_tracks,
            data,
            Some(file_offset),
            map_sample,
        )?;
        self.styp = styp;
        Ok(samples)
    }

    /// 初期化済みのトラックのサンプルエントリーを返す
    ///
    /// # Panics
    ///
    /// 初期化セグメントが処理されていない場合、または `track_index` / `sample_entry_index` が
    /// 初期化セグメントの対応する配列の範囲外の場合はパニックする。
    pub(crate) fn sample_entry(
        &self,
        track_index: usize,
        sample_entry_index: usize,
    ) -> &SampleEntry {
        self.sample_entries
            .get(track_index)
            .and_then(|entries| entries.get(sample_entry_index))
            .expect("bug: sample entries must be initialized and indices validated before access")
    }

    fn handle_media_segment_inner(
        &mut self,
        data: &[u8],
        file_offset: Option<u64>,
    ) -> Result<Vec<Sample<'_>>, DemuxError> {
        let track_infos = &self.track_infos;
        let sample_entries = &self.sample_entries;
        let (samples, styp) = Self::handle_media_segment_into(
            track_infos,
            sample_entries,
            &mut self.track_runtimes,
            &self.skipped_tracks,
            data,
            file_offset,
            |pending| {
                let track = &track_infos[pending.track_index];
                let sample_entry = if pending.emit_sample_entry {
                    Some(&sample_entries[pending.track_index][pending.sample_entry_index])
                } else {
                    None
                };
                Ok(Sample {
                    track,
                    sample_entry,
                    keyframe: pending.keyframe,
                    timestamp: pending.timestamp,
                    duration: pending.duration,
                    data_offset: pending.data_offset,
                    data_size: pending.data_size,
                    composition_time_offset: pending.composition_time_offset,
                    encryption_info: pending.encryption_info,
                })
            },
        )?;
        self.styp = styp;
        Ok(samples)
    }

    /// メディアセグメントを検証し、`map_sample` で変換したサンプルを 1 本の `Vec` に直接格納する
    ///
    /// `sample_entries` を `track_runtimes` から分離しているのは、`track_runtimes` を
    /// 可変借用したまま、公開の [`Sample`] が `sample_entries` の要素を不変参照できるようにするためである。
    /// `map_sample` は 1 サンプルにつき 1 回だけ呼ばれ、出力の要素数とサンプル数は一致する。
    /// サンプルを `Vec<T>` へ積んだ後、`mdat` の後ろのトップレベルボックスの検証が成功した場合だけ
    /// `track_runtimes` を書き戻し、`styp` とともに返す。
    /// `senc` と `saio` が併存する場合の整合検査では、入力の `moof` の生バイト列を走査して
    /// 求めた `senc` の位置を使う。`senc` 単独、`senc` + `saiz` のみ、`senc` なしの入力では
    /// 生バイト列を走査しない。
    fn handle_media_segment_into<T>(
        track_infos: &[TrackInfo],
        sample_entries: &[Vec<SampleEntry>],
        track_runtimes: &mut Option<Vec<TrackRuntime>>,
        skipped_tracks: &[SkippedTrack],
        data: &[u8],
        file_offset: Option<u64>,
        mut map_sample: impl FnMut(PendingSample) -> Result<T, DemuxError>,
    ) -> Result<(Vec<T>, Option<StypBox>), DemuxError> {
        if data.is_empty() {
            return Err(DemuxError::DecodeError(Error::invalid_input(
                "empty media segment",
            )));
        }

        // ISO/IEC 14496-12:2022 では、メディアセグメントの `moof` の前に
        // `styp` (8.16.2) / `sidx` (8.16.3、複数可) / `ssix` (8.16.4) / `prft` (8.16.5) が置かれ得る。
        // `free` / `skip` (8.1.2) も置かれ得るうえ、未知のボックスは無視して読み飛ばすことになっている (4.2.2)。
        // そのため、これらを種別ごとに列挙せず、`moof` が出るまで汎用的に読み飛ばす。
        // ただし、先頭の `styp` だけは型付きで読む。8.16.2 は `styp` をセグメントの先頭ボックスと定めており、
        // 先頭以外の `styp` は無視してよいため、位置が 0 のものだけを対象にする。
        // ボックス全体が入力内にあり、デコードに成功した場合だけ保持し、失敗した場合は読み飛ばす
        // （壊れた `styp` を持つセグメントをエラーにしない）。
        // なお、ここでの扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
        let mut styp = None;
        let mut offset = 0;
        loop {
            if offset >= data.len() {
                return Err(DemuxError::DecodeError(Error::invalid_data(
                    "moof box not found in media segment",
                )));
            }
            let (header, _) = BoxHeader::decode(&data[offset..])?;
            if header.box_type == MoofBox::TYPE {
                break;
            }
            if offset == 0
                && header.box_type == StypBox::TYPE
                && let Ok((styp_box, _)) = StypBox::decode(&data[offset..])
            {
                styp = Some(styp_box);
            }
            let box_size = usize::try_from(header.box_size.get()).map_err(|_| {
                DemuxError::DecodeError(Error::invalid_data("box size exceeds usize::MAX"))
            })?;
            // size=0 のボックスはトップレベルのコンテナの最後のボックスでなければならない (4.2.2)。
            // メディアセグメント単体を渡すこの API では入力全体をそのコンテナとみなすため、その後ろに `moof` は存在し得ない。
            // size=1 + largesize=0 は仕様上の意味が定められておらず、読み飛ばし先を決められない。
            // どちらもボックスサイズは 0 になるため、ここでまとめてエラーにする。
            // この検査がないと `offset` が進まず、ループが終わらなくなる。
            if box_size == 0 {
                return Err(DemuxError::DecodeError(Error::invalid_data(
                    "found box with size=0 before moof in media segment",
                )));
            }
            offset = offset.checked_add(box_size).ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data("box offset overflow in media segment"))
            })?;
        }
        let moof_offset = offset;
        let (moof, moof_size) = MoofBox::decode(&data[offset..])?;
        offset = offset
            .checked_add(moof_size)
            .ok_or_else(|| DemuxError::DecodeError(Error::invalid_data("moof offset overflow")))?;

        // `moof` の後ろも、`mdat` が出るまでトップレベルボックスを種別を問わず読み飛ばす。
        // ISO/IEC 14496-12:2022 の 4.2.2 は認識できない種別のボックスを無視して読み飛ばすことを求めており、
        // `free` / `skip` (8.1.2) も `moof` と `mdat` の間に置かれ得る。
        // ただし、`mdat` より先に `moof` が出た場合は、1 回の呼び出しで扱えるのは 1 組だけなのでエラーにする。
        // なお、ここでの扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
        let (mdat_header, mdat_offset) = loop {
            if offset >= data.len() {
                return Err(DemuxError::DecodeError(Error::invalid_data(
                    "mdat box not found after moof",
                )));
            }
            let (header, _) = BoxHeader::decode(&data[offset..])?;
            if header.box_type == MdatBox::TYPE {
                break (header, offset);
            }
            if header.box_type == MoofBox::TYPE {
                return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                    "expected mdat box after moof but got {:?}",
                    header.box_type
                ))));
            }
            let box_size = usize::try_from(header.box_size.get()).map_err(|_| {
                DemuxError::DecodeError(Error::invalid_data("box size exceeds usize::MAX"))
            })?;
            // size=0 のボックスは読み飛ばし先を決められない。
            // 32 ビットの size=0 はコンテナの最後のボックスなので、その後ろに `mdat` は存在し得ず、
            // size=1 + largesize=0 は仕様上の意味が定められていない。
            // `moof` より前の読み飛ばしと同じ理由でエラーにする。
            // この検査がないと `offset` が進まず、ループが終わらなくなる
            if box_size == 0 {
                return Err(DemuxError::DecodeError(Error::invalid_data(
                    "found box with size=0 between moof and mdat in media segment",
                )));
            }
            offset = offset.checked_add(box_size).ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data("box offset overflow in media segment"))
            })?;
        };
        let mdat_end = if mdat_header.box_size.get() == 0 {
            data.len()
        } else {
            mdat_offset
                .checked_add(usize::try_from(mdat_header.box_size.get()).map_err(|_| {
                    DemuxError::DecodeError(Error::invalid_data("mdat box size exceeds usize::MAX"))
                })?)
                .ok_or_else(|| {
                    DemuxError::DecodeError(Error::invalid_data("mdat box end overflow"))
                })?
        };
        if mdat_end > data.len() {
            return Err(DemuxError::DecodeError(Error::invalid_data(
                "mdat box exceeds segment boundary",
            )));
        }

        let (output_samples, current_sample_description_indices, next_decode_times) = {
            let track_runtimes = track_runtimes.as_ref().ok_or(DemuxError::InvalidState(
                "Init segment has not been processed yet",
            ))?;

            // 各 `traf` 直下の `senc` の位置を、入力の生バイト列から出現順に求める。
            // `TrafBox` は子ボックスの入力順を保持せず、再エンコードすると `tfhd` / `tfdt` /
            // `trun` が `unknown_boxes` より前に並び替わるため、`moof` を再エンコードした結果や
            // mux 側の位置計算から `senc` の位置を推定してはいけない。
            // 位置は `senc` の整合検査で `saio` の offset と照合するために使う。
            // `senc` と `saio` の両方を持つ `traf` がある場合だけ走査する。
            // `senc` 単独、`senc` + `saiz` のみ、`senc` なしの入力の扱いは変えない。
            let senc_locations = if moof_has_senc_and_saio(&moof) {
                let locations = scan_traf_senc_locations(data, moof_offset, moof_size)?;
                if locations.len() != moof.traf_boxes.len() {
                    return Err(DemuxError::DecodeError(Error::invalid_data(
                        "traf count in moof does not match the raw moof scan",
                    )));
                }
                Some(locations)
            } else {
                None
            };

            // エラーを返した場合に内部状態を変えないように、各トラックの直前の sample description index を
            // 作業用に複製し、このメディアセグメントの処理中はこちらだけを読み書きする。
            // `track_runtimes` へは、すべての検証が通った後にまとめて書き戻す。
            //
            // `emit_sample_entry` の判定で `track_runtimes` の値と比べてはいけない。
            // ISO/IEC 14496-12:2022 の 8.8.6.1 は 1 つの `moof` に同じトラックの `traf` を複数置くことを認めており、
            // 2 番目以降の `traf` は、同じ呼び出しで先に処理した `traf` の値と比べる必要があるためである。
            // なお、この扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
            let mut current_sample_description_indices: Vec<Option<u32>> = track_runtimes
                .iter()
                .map(|track_runtime| track_runtime.current_sample_description_index)
                .collect();

            // `tfdt` の無い `traf` の先頭 DTS に使う累積 DTS も、エラー時に `track_runtimes` の値を
            // 変えないよう、作業用に複製する。
            let mut next_decode_times: Vec<u64> = track_runtimes
                .iter()
                .map(|track_runtime| track_runtime.next_decode_time)
                .collect();

            let mut output_samples = Vec::new();
            let mut prev_traf_data_end: Option<usize> = None;
            let encryption_input = EncryptionInput {
                data,
                moof_offset,
                file_offset,
            };

            for (traf_index, traf) in moof.traf_boxes.iter().enumerate() {
                let senc_location = senc_locations
                    .as_ref()
                    .and_then(|locations| locations.get(traf_index).copied().flatten());
                let track_index = track_infos
                    .iter()
                    .position(|track_info| track_info.track_id == traf.tfhd_box.track_id);

                // 初期化セグメントで読み飛ばしたトラックの `traf` はサンプルを返さない。
                // ただし `default_base_is_moof = false` の場合は次の `traf` の基準位置が
                // この `traf` のデータ末尾になるため、`default_base_is_moof` の値によらずデータ末尾を計算する
                let Some(track_index) = track_index else {
                    let skipped_track = skipped_tracks
                        .iter()
                        .find(|skipped| skipped.track_id == traf.tfhd_box.track_id)
                        .ok_or_else(|| {
                            DemuxError::DecodeError(Error::invalid_data(format!(
                                "unknown track_id in media segment: {}",
                                traf.tfhd_box.track_id
                            )))
                        })?;
                    prev_traf_data_end = Some(skipped_traf_data_end(
                        traf,
                        skipped_track,
                        moof_offset,
                        prev_traf_data_end,
                        file_offset,
                    )?);
                    continue;
                };

                let track_runtime = &track_runtimes[track_index];

                let sample_description_index =
                    resolve_sample_description_index(&traf.tfhd_box, &track_runtime.trex)?;
                let sample_entry_index = checked_sample_entry_index(
                    &sample_entries[track_index],
                    sample_description_index,
                    track_infos[track_index].track_id,
                )?;
                let mut emit_sample_entry = current_sample_description_indices[track_index]
                    != Some(sample_description_index);

                let traf_sample_count = checked_traf_sample_count(traf)?;
                // 1 回の呼び出しで返すサンプルの総数を入力のバイト数以下かつ
                // `sample_budget()` 件以下に制限する。入力のバイト数超過を先に判定し、
                // 予算超過だけの場合は理由の異なるエラーを返す。
                // 件数だけの `trun` は既定のサンプルサイズが 0 ならサイズ 0 のサンプルになり、
                // 複数の `trun` や `traf` が同じデータ範囲を指すこともできるため、
                // サンプルごとの境界検査だけでは件数が入力の大きさで抑えられない。
                // 暗号化情報を解決するとサンプル数分の領域を確保することがあるため、
                // 予算は出力サンプルと暗号化情報の固定費から決め、`resolve_traf_encryption` と
                // この `traf` のサンプル展開より前に、ここまでの累積件数で判定する
                let total_sample_count = output_samples
                    .len()
                    .checked_add(traf_sample_count)
                    .filter(|&total| total <= data.len())
                    .ok_or_else(|| {
                        DemuxError::DecodeError(Error::invalid_data(
                            "total sample count exceeds data size",
                        ))
                    })?;
                if total_sample_count > sample_budget(data.len()) {
                    return Err(DemuxError::DecodeError(Error::invalid_data(
                        "total sample count exceeds sample budget",
                    )));
                }
                // この `traf` のサンプルごとの暗号化情報を SAI (`senc` または `saiz` / `saio`)
                // から解決する。`tenc` は `stsd` のサンプルエントリーから取る
                let encryption_infos = resolve_traf_encryption(
                    traf,
                    &encryption_input,
                    &sample_entries[track_index][sample_entry_index],
                    traf_sample_count,
                    track_runtime.seig_sgpd.as_ref(),
                    senc_location,
                )?;

                // `tfdt` がある場合はその値を先頭 DTS にし、無い場合はこのトラックの累積 DTS を使う。
                // ISO/IEC 14496-12:2022 の 8.8.12.1 / 8.8.12.3 は、`tfdt` が任意であることと、
                // その値がトラックフラグメント先頭の絶対デコード時刻であることを定めている。
                // 将来の改訂で仕様が変わる可能性がある。
                let base_media_decode_time = traf
                    .tfdt_box
                    .as_ref()
                    .map(|tfdt_box| tfdt_box.base_media_decode_time)
                    .unwrap_or(next_decode_times[track_index]);

                let base_data_offset =
                    traf_base_data_offset(traf, moof_offset, prev_traf_data_end, file_offset)?;

                let mut traf_decode_time = base_media_decode_time;
                let mut traf_data_end = base_data_offset;
                let mut prev_trun_data_end: Option<usize> = None;
                let mut traf_sample_index = 0usize;
                // `TrafEncryptionInfos::Runs` をサンプル順にたどるための位置。
                // サンプルごとに run を先頭から走査しないよう、状態を保持して進める
                let mut encryption_run_index = 0usize;
                let mut encryption_run_start = 0usize;

                for trun in &traf.trun_boxes {
                    let trun_data_start =
                        resolve_trun_data_start(trun, base_data_offset, prev_trun_data_end)?;

                    let mut sample_data_offset = trun_data_start;

                    for (i, trun_row) in trun_sample_rows(&trun.samples).enumerate() {
                        // 行の値は列から復元した所有値なので、後続の複数回の参照のために借用して使う
                        let trun_row = trun_row.as_ref();
                        let duration = trun_row
                            .and_then(|sample| sample.duration)
                            .or(traf.tfhd_box.default_sample_duration)
                            .unwrap_or(track_runtime.trex.default_sample_duration);
                        let size = usize::try_from(
                            resolve_sample_size(
                                trun_row.and_then(|sample| sample.size),
                                &traf.tfhd_box,
                                Some(&track_runtime.trex),
                            )
                            .expect("bug: a supported track always has a trex box"),
                        )
                        .map_err(|_| {
                            DemuxError::DecodeError(Error::invalid_data(
                                "sample size exceeds usize::MAX",
                            ))
                        })?;

                        let flags = if i == 0
                            && let Some(first_sample_flags) = trun.first_sample_flags
                        {
                            first_sample_flags
                        } else {
                            trun_row
                                .and_then(|sample| sample.flags)
                                .or(traf.tfhd_box.default_sample_flags)
                                .unwrap_or(track_runtime.trex.default_sample_flags)
                        };
                        let keyframe = !flags.sample_is_non_sync_sample();

                        let sample_data_end =
                            sample_data_offset.checked_add(size).ok_or_else(|| {
                                DemuxError::DecodeError(Error::invalid_data(
                                    "sample data offset overflow",
                                ))
                            })?;
                        if sample_data_end > mdat_end {
                            return Err(DemuxError::DecodeError(Error::invalid_data(
                                "sample data range exceeds mdat boundary",
                            )));
                        }

                        // このサンプルの実効暗号化情報を、`TrafEncryptionInfos` の 4 状態に
                        // 応じて決める。`Runs` は run 単位で保持しているため、
                        // サンプル順に run を進めながら該当する run を選ぶ
                        let encryption_info = match &encryption_infos {
                            TrafEncryptionInfos::None => None,
                            TrafEncryptionInfos::Constant(info) => Some(info.clone()),
                            TrafEncryptionInfos::Runs { base, runs } => loop {
                                let Some(run) = runs.get(encryption_run_index) else {
                                    // run を使い切った場合は防御的に `base` を使う。
                                    // `sbgp` の合計一致は事前に検証しているため、受理される入力では到達しない
                                    break Some(base.clone());
                                };
                                let run_end =
                                    encryption_run_start.saturating_add(run.sample_count as usize);
                                if traf_sample_index < run_end {
                                    break Some(run.info.clone());
                                }
                                encryption_run_start = run_end;
                                encryption_run_index += 1;
                            },
                            TrafEncryptionInfos::PerSample(infos) => {
                                infos.get(traf_sample_index).cloned()
                            }
                        };
                        traf_sample_index += 1;

                        output_samples.push(map_sample(PendingSample {
                            track_index,
                            sample_entry_index,
                            emit_sample_entry,
                            timestamp: traf_decode_time,
                            duration,
                            keyframe,
                            data_offset: sample_data_offset as u64,
                            data_size: size,
                            composition_time_offset: trun_row
                                .and_then(|sample| sample.composition_time_offset),
                            encryption_info,
                        })?);
                        current_sample_description_indices[track_index] =
                            Some(sample_description_index);
                        emit_sample_entry = false;

                        traf_decode_time = traf_decode_time
                            .checked_add(duration as u64)
                            .ok_or_else(|| {
                                DemuxError::DecodeError(Error::invalid_data(
                                    "trun decode time overflow",
                                ))
                            })?;
                        sample_data_offset = sample_data_end;
                    }

                    prev_trun_data_end = Some(sample_data_offset);
                    traf_data_end = traf_data_end.max(sample_data_offset);
                }

                // ISO/IEC 14496-12:2022 の 8.8.7.1 の `duration-is-empty` は、`tfhd` または
                // `trex` の既定 duration 分のサンプルの無い時間を表す。8.8.8.1 は
                // `duration-is-empty` の場合に `trun` を持たないと定めるため、`trun` が
                // 共存する不正入力ではサンプルを処理し、空き時間は加算しない。`trun` の無い
                // `traf` で空き時間を累積 DTS に足す。将来の改訂で仕様が変わる可能性がある。
                if traf.tfhd_box.duration_is_empty && traf.trun_boxes.is_empty() {
                    let empty_duration = traf
                        .tfhd_box
                        .default_sample_duration
                        .unwrap_or(track_runtime.trex.default_sample_duration);
                    traf_decode_time = traf_decode_time
                        .checked_add(u64::from(empty_duration))
                        .ok_or_else(|| {
                            DemuxError::DecodeError(Error::invalid_data(
                                "duration-is-empty decode time overflow",
                            ))
                        })?;
                }

                // この `traf` までの累積 DTS を、次に `tfdt` の無い `traf` の
                // 先頭 DTS として作業用に保持する。
                next_decode_times[track_index] = traf_decode_time;

                prev_traf_data_end = Some(traf_data_end);
            }

            (
                output_samples,
                current_sample_description_indices,
                next_decode_times,
            )
        };

        // `mdat` の後ろも、入力の末尾まで `moof` 以外のトップレベルボックスを読み飛ばす。
        // この検査を `traf` のループの後ろに置くのは、エラーを返した場合に内部状態を変えないためである
        // （作業用の sample description index と累積 DTS の書き戻しは、この検査より後ろにある）。
        // 32 ビットの size=0 のボックスは、4.2.2 によりコンテナの最後のボックスなので、
        // 入力の末尾まで続くものとして受け付ける（`Fmp4FileDemuxer` が `mdat` の後ろの size=0 を受け付けるのと揃える）。
        // size=1 + largesize=0 は仕様上の意味が定められておらず、読み飛ばし先を決められない。
        // なお、ここでの扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
        let mut trailing_offset = mdat_end;
        while trailing_offset < data.len() {
            // ボックスヘッダーに満たない端数は、`BoxHeader` のデコードエラー
            // （`ErrorKind::InsufficientBuffer`）をそのまま返す。`moof` より前や `moof` と `mdat` の間の
            // 読み飛ばしでも同じ扱いであり、ここだけ別のエラーに変換しない
            let (header, _) = BoxHeader::decode(&data[trailing_offset..])?;
            if header.box_type == MoofBox::TYPE {
                return Err(DemuxError::DecodeError(Error::invalid_data(
                    "found moof box after mdat in media segment",
                )));
            }
            if header.box_size == BoxSize::VARIABLE_SIZE {
                break;
            }
            let box_size = usize::try_from(header.box_size.get()).map_err(|_| {
                DemuxError::DecodeError(Error::invalid_data("box size exceeds usize::MAX"))
            })?;
            // size=1 + largesize=0
            if box_size == 0 {
                return Err(DemuxError::DecodeError(Error::invalid_data(
                    "found box with size=0 after mdat in media segment",
                )));
            }
            let next_offset = trailing_offset.checked_add(box_size).ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data("box offset overflow in media segment"))
            })?;
            if next_offset > data.len() {
                return Err(DemuxError::DecodeError(Error::invalid_data(
                    "box after mdat exceeds media segment boundary",
                )));
            }
            trailing_offset = next_offset;
        }

        // ここより後でエラーを返すことはないので、作業用の sample description index と累積 DTS を書き戻す。
        let track_runtimes = track_runtimes
            .as_mut()
            .expect("bug: track_runtimes must exist after initialization");
        for (track_runtime, sample_description_index) in track_runtimes
            .iter_mut()
            .zip(current_sample_description_indices)
        {
            track_runtime.current_sample_description_index = sample_description_index;
        }
        for (track_runtime, next_decode_time) in track_runtimes.iter_mut().zip(next_decode_times) {
            track_runtime.next_decode_time = next_decode_time;
        }
        Ok((output_samples, styp))
    }
}

/// 読み飛ばす `traf` のデータ末尾を計算する
///
/// サンプルは返さないが、`default_base_is_moof = false` かつ `base_data_offset` なしの場合は、
/// 次の `traf` の基準位置がこの `traf` のデータ末尾になるため、サンプルサイズからデータ末尾だけを求める。
/// サンプルサイズは対応しているトラックと同じ順（`trun`、`tfhd` の `default_sample_size`、
/// `trex` の `default_sample_size`）で決める。件数だけの run は既定サイズと件数の積でデータの長さを求め、
/// 件数が 0 の場合は既定サイズを決めない。
/// `trex` の既定値が要るのに `trex` がない場合はエラーになる
fn skipped_traf_data_end(
    traf: &TrafBox,
    skipped_track: &SkippedTrack,
    moof_offset: usize,
    prev_traf_data_end: Option<usize>,
    file_offset: Option<u64>,
) -> Result<usize, DemuxError> {
    let base_data_offset =
        traf_base_data_offset(traf, moof_offset, prev_traf_data_end, file_offset)?;

    // run のデータ長が溢れる場合は、データ末尾（開始位置 + データ長）も必ず溢れる。
    // そのため run のデータ長の計算とデータ末尾の計算で、同じエラーを返す
    let data_offset_overflow =
        || DemuxError::DecodeError(Error::invalid_data("sample data offset overflow"));
    let resolve_size = |trun_sample_size: Option<u32>| -> Result<usize, DemuxError> {
        let size = resolve_sample_size(
            trun_sample_size,
            &traf.tfhd_box,
            skipped_track.trex.as_ref(),
        )
        .ok_or_else(|| {
            DemuxError::DecodeError(Error::invalid_data(format!(
                "trex not found for skipped track_id={}",
                skipped_track.track_id,
            )))
        })?;
        usize::try_from(size).map_err(|_| {
            DemuxError::DecodeError(Error::invalid_data("sample size exceeds usize::MAX"))
        })
    };

    let mut traf_data_end = base_data_offset;
    let mut prev_trun_data_end: Option<usize> = None;
    for trun in &traf.trun_boxes {
        let sample_data_start =
            resolve_trun_data_start(trun, base_data_offset, prev_trun_data_end)?;

        let run_data_size = match &trun.samples {
            // 件数が 0 の run はデータがないので、既定サイズを決める必要がない（trex がなくてもエラーにしない）
            TrunSamples::CountOnly(0) => 0,
            // 件数だけの run は全サンプルが同じ既定サイズになるため、サンプルごとに走査せず積で求める。
            // u32 同士の積なので、usize が 64 ビットの環境では溢れない（32 ビット環境では溢れうる）
            TrunSamples::CountOnly(sample_count) => resolve_size(None)?
                .checked_mul(*sample_count as usize)
                .ok_or_else(data_offset_overflow)?,
            TrunSamples::PerSample(columns) => {
                columns.iter().try_fold(0usize, |total, trun_sample| {
                    total
                        .checked_add(resolve_size(trun_sample.size)?)
                        .ok_or_else(data_offset_overflow)
                })?
            }
        };
        let sample_data_end = sample_data_start
            .checked_add(run_data_size)
            .ok_or_else(data_offset_overflow)?;

        prev_trun_data_end = Some(sample_data_end);
        traf_data_end = traf_data_end.max(sample_data_end);
    }

    Ok(traf_data_end)
}

/// `trun` のデータの開始位置を決める
///
/// `data_offset` がある場合は `traf` の基準位置にその値を足した位置から始まり（ISO/IEC 14496-12:2022 の
/// 8.8.8.3）、ない場合は直前の run のデータ末尾から始まる（同 8.8.8.1）。
/// `traf` の最初の run に `data_offset` がない場合は基準位置から始まる。
/// この扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある
fn resolve_trun_data_start(
    trun: &TrunBox,
    base_data_offset: usize,
    prev_trun_data_end: Option<usize>,
) -> Result<usize, DemuxError> {
    match trun.data_offset {
        Some(data_offset) => base_data_offset
            .checked_add_signed(data_offset as isize)
            .ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data("data_offset calculation overflow"))
            }),
        None => Ok(prev_trun_data_end.unwrap_or(base_data_offset)),
    }
}

/// `traf` のデータの基準位置を決める
///
/// `tfhd` に `base_data_offset` が明示されている場合はその値、`default_base_is_moof` が true の場合は
/// `moof` の先頭、どちらでもない場合は直前の `traf` のデータ末尾（最初の `traf` は `moof` の先頭）を使う
fn traf_base_data_offset(
    traf: &TrafBox,
    moof_offset: usize,
    prev_traf_data_end: Option<usize>,
    file_offset: Option<u64>,
) -> Result<usize, DemuxError> {
    if let Some(explicit_offset) = traf.tfhd_box.base_data_offset {
        // ファイル全体を読む場合は、絶対値の base_data_offset をスライス先頭からの相対値に直す
        let explicit_offset = match file_offset {
            Some(file_offset) => explicit_offset.checked_sub(file_offset).ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data(
                    "base_data_offset is before the media segment",
                ))
            })?,
            None => explicit_offset,
        };
        return usize::try_from(explicit_offset).map_err(|_| {
            DemuxError::DecodeError(Error::invalid_data("base_data_offset exceeds usize::MAX"))
        });
    }
    if traf.tfhd_box.default_base_is_moof {
        return Ok(moof_offset);
    }
    Ok(prev_traf_data_end.unwrap_or(moof_offset))
}

/// `trun` のサンプル行を先頭から順に返す
///
/// 件数だけの run は各サンプル行にフィールドがないため、件数分の `None` を返す。
/// 空の [`TrunSample`] を件数分作らないようにするためである。
/// サンプル行を持つ run は、列から 1 行ずつ [`TrunSample`] の値を復元して返す
fn trun_sample_rows(samples: &TrunSamples) -> impl Iterator<Item = Option<TrunSample>> + '_ {
    // 2 つの形式を 1 つのイテレーターの型で返すため、件数分の `None` とサンプル行を連結する。
    // どちらか一方は必ず空になる
    let (count_only_rows, per_sample_columns) = match samples {
        TrunSamples::CountOnly(sample_count) => (*sample_count, None),
        TrunSamples::PerSample(columns) => (0, Some(columns)),
    };
    (0..count_only_rows).map(|_| None).chain(
        per_sample_columns
            .into_iter()
            .flat_map(|columns| columns.iter().map(Some)),
    )
}

/// `trun` のサンプルサイズを決める
///
/// `trun` のサンプル行の値（`trun_sample_size`）、`tfhd` の `default_sample_size`、
/// `trex` の `default_sample_size` の順に使う。
/// `trex` の既定値が要るのに `trex` がない場合は `None` を返す
fn resolve_sample_size(
    trun_sample_size: Option<u32>,
    tfhd_box: &TfhdBox,
    trex_box: Option<&TrexBox>,
) -> Option<u32> {
    trun_sample_size
        .or(tfhd_box.default_sample_size)
        .or_else(|| trex_box.map(|trex_box| trex_box.default_sample_size))
}

fn resolve_sample_description_index(
    tfhd_box: &TfhdBox,
    trex_box: &TrexBox,
) -> Result<u32, DemuxError> {
    let sample_description_index = tfhd_box
        .sample_description_index
        .unwrap_or(trex_box.default_sample_description_index);
    if sample_description_index == 0 {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "sample_description_index must be greater than zero",
        )));
    }
    Ok(sample_description_index)
}

fn checked_sample_entry_index(
    sample_entries: &[SampleEntry],
    sample_description_index: u32,
    track_id: u32,
) -> Result<usize, DemuxError> {
    let Some(sample_entry_index) = usize::try_from(sample_description_index - 1).ok() else {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "sample_description_index exceeds usize::MAX",
        )));
    };
    if sample_entry_index >= sample_entries.len() {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "sample_description_index={sample_description_index} is out of range for track_id={track_id}",
        ))));
    }
    Ok(sample_entry_index)
}

/// `unknown_boxes` から `grouping_type` が `seig` の指定種別のボックスを 1 つだけ取り出す
///
/// `grouping_type` が `seig` 以外のボックスは、意味の解釈をせず生バイトのまま扱うため無視する。
/// 同じ種別の `seig` のボックスが複数ある場合は、どのサンプルグループを使うべきか
/// 決められないため [`crate::ErrorKind::InvalidData`] を返す。
fn find_seig_sample_group_box<'a>(
    unknown_boxes: &'a [UnknownBox],
    box_type: BoxType,
    context: &str,
) -> Result<Option<&'a UnknownBox>, DemuxError> {
    let mut found = None;
    for unknown_box in unknown_boxes {
        if unknown_box.box_type != box_type {
            continue;
        }
        // `grouping_type` は FullBox ヘッダーの直後にあるため、payload が 8 バイト未満なら読めない。
        // ここで読み飛ばすと、切り詰められた `sbgp` / `sgpd` を「該当なし」として扱うことになり、
        // `seig` による KID / constant IV の切り替えが黙って失われる
        let Some(grouping_type) = unknown_box.payload.get(4..8) else {
            return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                "'{box_type}' payload is shorter than 8 bytes in {context}",
            ))));
        };
        if grouping_type == &SEIG_GROUPING_TYPE[..] {
            if found.is_some() {
                return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                    "multiple '{box_type}' boxes for the 'seig' grouping type in {context}",
                ))));
            }
            found = Some(unknown_box);
        }
    }
    Ok(found)
}

/// `seig` の `sgpd` を型付きボックスとしてデコードする
fn decode_seig_sgpd(unknown_box: &UnknownBox) -> Result<SgpdBox, DemuxError> {
    let bytes = unknown_box.encode_to_vec()?;
    let (sgpd_box, _) = SgpdBox::decode(&bytes)?;
    Ok(sgpd_box)
}

/// `stbl` から track-level の `seig` `sgpd` を取り出す
///
/// `grouping_type` が `seig` の track-level `sbgp` は、トラック先頭からの通算サンプル
/// 番号が必要になるため対象外として [`crate::ErrorKind::Unsupported`] を返す。
/// `seig` 以外の track-level `sbgp` は無視する。
fn track_level_seig_sgpd(
    unknown_boxes: &[UnknownBox],
    track_id: u32,
) -> Result<Option<SgpdBox>, DemuxError> {
    if find_seig_sample_group_box(unknown_boxes, SbgpBox::TYPE, "stbl")?.is_some() {
        return Err(DemuxError::DecodeError(Error::unsupported(format!(
            "track-level 'sbgp' box for the 'seig' grouping type is not supported (track_id={track_id})",
        ))));
    }
    match find_seig_sample_group_box(unknown_boxes, SgpdBox::TYPE, "stbl")? {
        Some(unknown_box) => Ok(Some(decode_seig_sgpd(unknown_box)?)),
        None => Ok(None),
    }
}

/// `sbgp` の 1 エントリーに対応する、連続するサンプルの実効暗号化情報
///
/// [`TrafEncryptionInfos::Runs`] の要素である。`sbgp` のエントリー数は入力サイズに
/// 比例するため、サンプル数分の [`SampleEncryptionInfo`] を確保せず、run 単位で保持する。
#[derive(Debug, Clone)]
struct EncryptionRun {
    /// この run が適用されるサンプル数
    sample_count: u32,

    /// この run が適用されるサンプルの実効 KID と実効 constant IV
    ///
    /// `iv` / `subsamples` は SAI から解決した値を使うため、ここでは空にする。
    info: SampleEncryptionInfo,
}

/// `traf` の `seig` サンプルグループからサンプルごとの実効暗号化情報を解決する
///
/// 返り値は `sbgp` のエントリー順の run である。`sbgp` が無い場合は [`None`] を返し、
/// すべてのサンプルは `tenc` の既定値を使う。`sbgp` の `sample_count` の合計は
/// `traf` のサンプル数と一致しなければならず、一致しない場合は
/// [`crate::ErrorKind::InvalidData`] を返す (ISO/IEC 14496-12:2022 8.9.4)。
/// 8.9.2.3 は合計が少ない場合のフォールバックを定めるが、track fragment の
/// `sbgp` には 8.9.4 の要件を適用する。
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 8.9.2.3 と 8.9.4 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
///
/// サンプルごとの実効 KID と実効 constant IV の解決は SAI の解釈とは独立して行う。
/// `seig` 以外のサンプルグループ種別は解釈しない。
fn resolve_seig_sample_group(
    traf: &TrafBox,
    track_seig_sgpd: Option<&SgpdBox>,
    track_encryption: Option<&TrackEncryption>,
    sample_count: usize,
) -> Result<Option<Vec<EncryptionRun>>, DemuxError> {
    let sbgp_unknown_box = find_seig_sample_group_box(&traf.unknown_boxes, SbgpBox::TYPE, "traf")?;
    let sgpd_unknown_box = find_seig_sample_group_box(&traf.unknown_boxes, SgpdBox::TYPE, "traf")?;
    // `sbgp` が参照していなくても、壊れた `seig` の `sgpd` は早期に拒否する
    let fragment_sgpd = match sgpd_unknown_box {
        Some(unknown_box) => Some(decode_seig_sgpd(unknown_box)?),
        None => None,
    };
    let Some(sbgp_unknown_box) = sbgp_unknown_box else {
        return Ok(None);
    };
    let sbgp_bytes = sbgp_unknown_box.encode_to_vec()?;
    let (sbgp_box, _) = SbgpBox::decode(&sbgp_bytes)?;
    // `grouping_type_parameter` はサンプルグループの細分を表す。本実装は `seig` を
    // 1 種類しか扱わないため、0 以外は対象外とする
    if sbgp_box.grouping_type_parameter.unwrap_or(0) != 0 {
        return Err(DemuxError::DecodeError(Error::unsupported(
            "'sbgp' grouping_type_parameter must be 0 for the 'seig' grouping type",
        )));
    }
    let Some(track_encryption) = track_encryption else {
        return Err(DemuxError::DecodeError(Error::unsupported(
            "'seig' sample group requires a CENC protected track",
        )));
    };
    if track_encryption.tenc_box.default_is_protected == 0 {
        return Err(DemuxError::DecodeError(Error::unsupported(
            "'seig' sample group requires a track whose tenc default_is_protected is 1",
        )));
    }

    let mut total_sample_count = 0usize;
    for entry in &sbgp_box.entries {
        total_sample_count = total_sample_count
            .checked_add(usize::try_from(entry.sample_count).map_err(|_| {
                DemuxError::DecodeError(Error::invalid_data(
                    "'sbgp' sample_count exceeds usize::MAX",
                ))
            })?)
            .ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data("'sbgp' sample_count total overflow"))
            })?;
    }
    if total_sample_count != sample_count {
        let relation = if total_sample_count > sample_count {
            "exceeds"
        } else {
            "is less than"
        };
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "'sbgp' sample_count total {total_sample_count} {relation} the number of samples in traf ({sample_count})"
        ))));
    }

    let mut runs = Vec::new();
    for entry in &sbgp_box.entries {
        let info = resolve_sbgp_group_description_index(
            entry.group_description_index,
            track_seig_sgpd,
            fragment_sgpd.as_ref(),
            track_encryption,
        )?;
        runs.push(EncryptionRun {
            sample_count: entry.sample_count,
            info,
        });
    }
    Ok(Some(runs))
}

/// `sbgp` の `group_description_index` を、そのグループの実効 KID と実効 constant IV に解決する
///
/// `0` はグループに属さないサンプルとして `tenc` の既定値を使う。`1..=0x10000` は
/// track-level の `sgpd`、`0x10001` 以上は fragment-local の `sgpd` の 1 始まり
/// エントリー番号として解決する (ISO/IEC 14496-12:2022 8.9.4)。
///
/// 実効 KID と実効 constant IV が `tenc` の既定値と同じ場合はそれぞれ [`None`] に
/// 正規化する。
fn resolve_sbgp_group_description_index(
    group_description_index: u32,
    track_seig_sgpd: Option<&SgpdBox>,
    fragment_sgpd: Option<&SgpdBox>,
    track_encryption: &TrackEncryption,
) -> Result<SampleEncryptionInfo, DemuxError> {
    // グループに属さないサンプルは `tenc` の既定値を使う
    if group_description_index == 0 {
        return Ok(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        });
    }
    let (sgpd_box, entry_index, scope) = if group_description_index <= 0x1_0000 {
        let sgpd_box = track_seig_sgpd.ok_or_else(|| {
            DemuxError::DecodeError(Error::invalid_data(
                "'sbgp' refers to a track-level 'seig' 'sgpd' box but the init segment does not contain one",
            ))
        })?;
        (sgpd_box, group_description_index - 1, "track-level")
    } else {
        let sgpd_box = fragment_sgpd.ok_or_else(|| {
            DemuxError::DecodeError(Error::invalid_data(
                "'sbgp' refers to a fragment-local 'seig' 'sgpd' box but the traf does not contain one",
            ))
        })?;
        (
            sgpd_box,
            group_description_index - 0x1_0001,
            "fragment-local",
        )
    };
    let entry_index = usize::try_from(entry_index).map_err(|_| {
        DemuxError::DecodeError(Error::invalid_data(
            "'sbgp' group_description_index exceeds usize::MAX",
        ))
    })?;
    let entry = sgpd_box.entries.get(entry_index).ok_or_else(|| {
        DemuxError::DecodeError(Error::invalid_data(format!(
            "'sbgp' group_description_index refers to the {scope} 'sgpd' entry {} but it has only {} entries",
            entry_index + 1,
            sgpd_box.entries.len(),
        )))
    })?;
    let SgpdEntry::Seig(seig_entry) = entry else {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "'sbgp' refers to a 'sgpd' entry that is not a 'seig' entry",
        )));
    };
    check_seig_entry_against_tenc(
        seig_entry,
        &track_encryption.tenc_box,
        track_encryption.scheme_type,
    )?;
    // 実効 KID / constant IV が tenc の既定値と同じ場合は None に正規化する
    let kid = if seig_entry.kid == track_encryption.tenc_box.default_kid {
        None
    } else {
        Some(seig_entry.kid)
    };
    let constant_iv = match &seig_entry.constant_iv {
        Some(constant_iv)
            if Some(constant_iv) == track_encryption.tenc_box.default_constant_iv.as_ref() =>
        {
            None
        }
        Some(constant_iv) => Some(constant_iv.clone()),
        None => None,
    };
    Ok(SampleEncryptionInfo {
        iv: Vec::new(),
        subsamples: Vec::new(),
        kid,
        constant_iv,
    })
}

/// `seig` エントリーが `tenc` の既定値と整合するかを検査する
///
/// 本実装は KID と constant IV の切り替えだけを対象とする。`is_protected` /
/// `Per_Sample_IV_Size` / パターン暗号化パラメーターの上書きは対象外であり、
/// `tenc` の既定値と異なる場合は [`crate::ErrorKind::Unsupported`] を返す。
///
/// 保護ありの `cbcs` では `Per_Sample_IV_Size` が 0 でなければならない
/// (ISO/IEC 23001-7:2023 10.4.1)。`tenc` との比較より前に [`crate::ErrorKind::InvalidData`] を返す。
///
/// constant IV は `cbcs` のときだけ受け付け、長さは 16 バイトでなければならない
/// (`cbc1` / `cenc` / `cens` のスキーム定義では constant IV が認められていない)。
/// KID の切り替えは、per-sample IV かつ `tenc` に
/// パターン値を持たないトラックと、`cbcs` の constant IV トラックだけで受け付ける。
///
/// なお、ここでの扱いは ISO/IEC 23001-7:2023 6、8.2 および 10.4.1 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
fn check_seig_entry_against_tenc(
    entry: &SeigEntry,
    tenc_box: &TencBox,
    scheme_type: [u8; 4],
) -> Result<(), DemuxError> {
    if entry.is_protected != tenc_box.default_is_protected {
        return Err(DemuxError::DecodeError(Error::unsupported(format!(
            "'seig' is_protected {} does not match tenc default_is_protected {}",
            entry.is_protected, tenc_box.default_is_protected,
        ))));
    }
    // ISO/IEC 23001-7:2023 10.4.1 は保護ありの `cbcs` の `Per_Sample_IV_Size` を 0 とすることを
    // 要求している。`seig` の IV サイズは `tenc` との比較より前に検査する
    if scheme_type == *b"cbcs" && entry.is_protected == 1 && entry.per_sample_iv_size != 0 {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "'seig' Per_Sample_IV_Size must be 0 for the protected 'cbcs' scheme",
        )));
    }
    if entry.per_sample_iv_size != tenc_box.default_per_sample_iv_size {
        return Err(DemuxError::DecodeError(Error::unsupported(format!(
            "'seig' Per_Sample_IV_Size {} does not match tenc default_per_sample_iv_size {}",
            entry.per_sample_iv_size, tenc_box.default_per_sample_iv_size,
        ))));
    }
    // `tenc` にパターン値が無い場合は 0 / 0 と比較する。`seig` のパターン値が
    // `tenc` と異なると復号結果が変わってしまうため、上書きは対象外とする
    let crypt_byte_block = tenc_box
        .default_crypt_byte_block
        .map(|v| v.get())
        .unwrap_or(0);
    let skip_byte_block = tenc_box
        .default_skip_byte_block
        .map(|v| v.get())
        .unwrap_or(0);
    if entry.crypt_byte_block.get() != crypt_byte_block
        || entry.skip_byte_block.get() != skip_byte_block
    {
        return Err(DemuxError::DecodeError(Error::unsupported(format!(
            "'seig' pattern encryption parameters ({}, {}) do not match tenc ({crypt_byte_block}, {skip_byte_block})",
            entry.crypt_byte_block.get(),
            entry.skip_byte_block.get(),
        ))));
    }
    if let Some(constant_iv) = &entry.constant_iv {
        // スキーム定義で constant IV が認められているのは `cbcs` だけである
        if scheme_type != *b"cbcs" {
            return Err(DemuxError::DecodeError(Error::unsupported(format!(
                "'seig' constant IV is only supported for the 'cbcs' scheme, got '{}'",
                BoxType::Normal(scheme_type),
            ))));
        }
        // `seig` の constant IV はサンプルごとの IV と排他であり、
        // Per_Sample_IV_Size は 0 でなければならない
        if entry.per_sample_iv_size != 0 {
            return Err(DemuxError::DecodeError(Error::invalid_data(
                "'seig' constant IV requires Per_Sample_IV_Size 0",
            )));
        }
        if constant_iv.len() != 8 && constant_iv.len() != 16 {
            return Err(DemuxError::DecodeError(Error::invalid_data(
                "'seig' constant IV must be 8 or 16 bytes",
            )));
        }
        // ISO/IEC 23001-7:2023 10.4.1 は `cbcs` の `constant_IV_size` を 16 とすることを
        // 要求している。ここに来る時点で scheme_type は `cbcs` である
        if constant_iv.len() != 16 {
            return Err(DemuxError::DecodeError(Error::invalid_data(
                "'seig' constant IV must be 16 bytes for the 'cbcs' scheme",
            )));
        }
    }
    // KID の切り替えを許可するのは、per-sample IV かつ `tenc` にパターン値を持たない
    // トラックと、`cbcs` の constant IV トラックだけである
    if entry.kid != tenc_box.default_kid {
        let per_sample_iv_rotation =
            entry.per_sample_iv_size != 0 && crypt_byte_block == 0 && skip_byte_block == 0;
        let constant_iv_rotation = entry.per_sample_iv_size == 0 && scheme_type == *b"cbcs";
        if !per_sample_iv_rotation && !constant_iv_rotation {
            return Err(DemuxError::DecodeError(Error::unsupported(
                "'seig' KID rotation is only supported for per-sample IV tracks without tenc pattern encryption parameters and for 'cbcs' constant IV tracks",
            )));
        }
    }
    Ok(())
}

/// `seig` サンプルグループから解決した実効 KID と実効 constant IV を、
/// サンプルごとの暗号化情報に反映する
///
/// `TrafEncryptionInfos::Constant` で既定値と異なるサンプルがあれば、run 単位の
/// [`TrafEncryptionInfos::Runs`] を構築する。`runs` は `sbgp` の全エントリーを表し、
/// `sbgp` の合計がサンプル数と一致することは解決時に検証している。
/// `PerSample` では各サンプルに対応する run の KID と constant IV を設定する。
fn apply_seig_sample_runs(
    encryption_infos: &mut TrafEncryptionInfos,
    runs: &[EncryptionRun],
) -> Result<(), DemuxError> {
    match encryption_infos {
        TrafEncryptionInfos::None => {
            if runs
                .iter()
                .any(|run| run.info.kid.is_some() || run.info.constant_iv.is_some())
            {
                return Err(DemuxError::DecodeError(Error::unsupported(
                    "'seig' KID or constant IV rotation requires a CENC encrypted track",
                )));
            }
        }
        TrafEncryptionInfos::Constant(info) => {
            // すべてのサンプルが `tenc` の既定値と同じ場合は、全サンプルで同じ
            // 暗号化情報を共有する `Constant` のままにしてメモリを確保しない
            if runs
                .iter()
                .any(|run| run.info.kid.is_some() || run.info.constant_iv.is_some())
            {
                let base = info.clone();
                *encryption_infos = TrafEncryptionInfos::Runs {
                    base,
                    runs: runs.to_vec(),
                };
            }
        }
        TrafEncryptionInfos::PerSample(infos) => {
            let mut sample_index = 0usize;
            for run in runs {
                let sample_count = usize::try_from(run.sample_count).map_err(|_| {
                    DemuxError::DecodeError(Error::invalid_data(
                        "'sbgp' sample_count exceeds usize::MAX",
                    ))
                })?;
                let end = sample_index.checked_add(sample_count).ok_or_else(|| {
                    DemuxError::DecodeError(Error::invalid_data(
                        "'sbgp' sample_count total overflow",
                    ))
                })?;
                // 合計一致は解決時に検証しているため、受理される入力では
                // ここで範囲外になることはない
                let Some(target) = infos.get_mut(sample_index..end) else {
                    return Err(DemuxError::DecodeError(Error::invalid_data(
                        "'sbgp' sample_count total exceeds the number of samples in traf",
                    )));
                };
                for info in target {
                    info.kid = run.info.kid;
                    info.constant_iv = run.info.constant_iv.clone();
                }
                sample_index = end;
            }
        }
        TrafEncryptionInfos::Runs { .. } => {
            // この関数は暗号化情報を組み立てた直後に 1 回だけ呼ぶため、
            // 既に `Runs` になっている状態には到達しない
            return Err(DemuxError::DecodeError(Error::invalid_data(
                "'seig' sample runs are already applied",
            )));
        }
    }
    Ok(())
}

/// `traf` に含まれるサンプル数を返す
fn trun_sample_count(trun_box: &TrunBox) -> usize {
    match &trun_box.samples {
        TrunSamples::CountOnly(sample_count) => *sample_count as usize,
        TrunSamples::PerSample(columns) => columns.len(),
    }
}

/// `traf` に含まれるサンプル数の合計を返す
///
/// 複数の `trun` の `sample_count` を合計すると、32-bit ターゲットの `usize` を
/// 超える可能性があるため、`checked_add` で計算する。
fn checked_traf_sample_count(traf: &TrafBox) -> Result<usize, DemuxError> {
    checked_sum_sample_counts(traf.trun_boxes.iter().map(trun_sample_count))
}

/// `sample_count` の合計を `checked_add` で計算する
///
/// 合計が `usize` の上限を超える場合は [`crate::ErrorKind::InvalidData`] を返す。
fn checked_sum_sample_counts(mut counts: impl Iterator<Item = usize>) -> Result<usize, DemuxError> {
    counts.try_fold(0usize, |total, count| {
        total.checked_add(count).ok_or_else(|| {
            DemuxError::DecodeError(Error::invalid_data("traf sample count total overflow"))
        })
    })
}

/// `traf` の `unknown_boxes` から指定された種別のボックスを 1 つだけ取り出す
///
/// 同じ種別のボックスが複数ある場合は、どの SAI を使うべきか決められないため
/// [`crate::ErrorKind::InvalidData`] を返す。
fn find_single_unknown_box(
    traf: &TrafBox,
    box_type: BoxType,
) -> Result<Option<&UnknownBox>, DemuxError> {
    let mut found = None;
    for unknown_box in &traf.unknown_boxes {
        if unknown_box.box_type == box_type {
            if found.is_some() {
                return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                    "multiple '{box_type}' boxes in traf"
                ))));
            }
            found = Some(unknown_box);
        }
    }
    Ok(found)
}

/// `traf` の `unknown_boxes` に指定された種別のボックスがあるかを返す
fn traf_has_unknown_box(traf: &TrafBox, box_type: BoxType) -> bool {
    traf.unknown_boxes
        .iter()
        .any(|unknown_box| unknown_box.box_type == box_type)
}

/// `moof` のいずれかの `traf` が `senc` と `saio` の両方を持つかを返す
///
/// `senc` と `saio` が併存する場合だけ、入力の生バイト列から `senc` の位置を求める
/// 必要がある。`senc` 単独、`senc` + `saiz` のみ、`senc` なしの入力では走査しない。
fn moof_has_senc_and_saio(moof: &MoofBox) -> bool {
    moof.traf_boxes.iter().any(|traf| {
        traf_has_unknown_box(traf, SencBox::TYPE) && traf_has_unknown_box(traf, SaioBox::TYPE)
    })
}

/// 入力スライス上の `senc` ボックスの位置
///
/// `senc` の SAI の位置は、実際の入力のボックスヘッダー長で決まる。再エンコードした
/// ボックスの位置や、`senc` のボックスヘッダー長を固定値として扱う計算からは求めない。
#[derive(Debug, Clone, Copy)]
struct SencLocation {
    /// 入力スライス先頭からの `senc` ボックスの先頭位置
    offset: usize,

    /// 入力の `senc` の実際のボックスヘッダー長 (8 または 16 バイト)
    header_size: usize,
}

/// `moof` の生バイト列から、各 `traf` 直下の `senc` の位置を出現順に求める
///
/// 返り値は `moof` の `traf` と同じ並びで、`senc` を持たない `traf` も `None` として含む。
/// 初期化セグメントで読み飛ばすトラックの `traf` も含めて対応付ける。
///
/// 各ボックスの境界は `checked_add` で計算し、範囲外またはオーバーフローは
/// [`crate::ErrorKind::InvalidData`] を返す。`senc` が同じ `traf` に複数ある場合は、
/// 位置の照合より前に [`find_single_unknown_box()`] が拒否するため、最初の 1 個だけを記録する。
fn scan_traf_senc_locations(
    data: &[u8],
    moof_offset: usize,
    moof_size: usize,
) -> Result<Vec<Option<SencLocation>>, DemuxError> {
    let moof_end = moof_offset
        .checked_add(moof_size)
        .ok_or_else(|| DemuxError::DecodeError(Error::invalid_data("moof end offset overflow")))?;
    if moof_end > data.len() {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "moof exceeds media segment boundary",
        )));
    }
    let moof_bytes = &data[moof_offset..moof_end];
    let (moof_header, moof_header_size) = BoxHeader::decode(moof_bytes)?;
    if moof_header.box_type != MoofBox::TYPE {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "moof box not found at the moof offset",
        )));
    }

    let mut locations = Vec::new();
    let mut offset = moof_header_size;
    while offset < moof_bytes.len() {
        let (header, header_size) = BoxHeader::decode(&moof_bytes[offset..])?;
        let box_end = checked_scan_box_end(&header, offset, header_size, moof_bytes.len(), "moof")?;
        if header.box_type == TrafBox::TYPE {
            let mut senc_location = None;
            let mut child_offset = offset.checked_add(header_size).ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data("traf payload offset overflow"))
            })?;
            while child_offset < box_end {
                let (child_header, child_header_size) =
                    BoxHeader::decode(&moof_bytes[child_offset..box_end])?;
                let child_end = checked_scan_box_end(
                    &child_header,
                    child_offset,
                    child_header_size,
                    box_end,
                    "traf",
                )?;
                if child_header.box_type == SencBox::TYPE && senc_location.is_none() {
                    let absolute_offset =
                        moof_offset.checked_add(child_offset).ok_or_else(|| {
                            DemuxError::DecodeError(Error::invalid_data(
                                "senc absolute offset overflow",
                            ))
                        })?;
                    senc_location = Some(SencLocation {
                        offset: absolute_offset,
                        header_size: child_header.external_size(),
                    });
                }
                child_offset = child_end;
            }
            locations.push(senc_location);
        }
        offset = box_end;
    }
    Ok(locations)
}

/// 生バイト列を走査するときのボックス終端を計算する
///
/// `container_name` のコンテナ内にあるボックスについて、サイズ 0 の拒否と、
/// ヘッダー長・コンテナ境界に対する範囲の検査を行う。
fn checked_scan_box_end(
    header: &BoxHeader,
    box_start: usize,
    header_size: usize,
    container_end: usize,
    container_name: &str,
) -> Result<usize, DemuxError> {
    let box_size = usize::try_from(header.box_size.get()).map_err(|_| {
        DemuxError::DecodeError(Error::invalid_data(format!(
            "box size exceeds usize::MAX in {container_name}"
        )))
    })?;
    // 32 ビットの size=0 と size=1 + largesize=0 はどちらもサイズ 0 になる。
    // コンテナ内のボックスでは読み飛ばし先を決められないため拒否する。
    if box_size == 0 {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "found box with size=0 in {container_name}"
        ))));
    }
    if box_size < header_size {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "box size is smaller than its header in {container_name}"
        ))));
    }
    let box_end = box_start.checked_add(box_size).ok_or_else(|| {
        DemuxError::DecodeError(Error::invalid_data(format!(
            "box end offset overflow in {container_name}"
        )))
    })?;
    if box_end > container_end {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "box exceeds {container_name} boundary"
        ))));
    }
    Ok(box_end)
}

/// サンプルエントリーから取り出した CENC のトラック暗号化情報
#[derive(Debug)]
struct TrackEncryption {
    scheme_type: [u8; 4],
    tenc_box: TencBox,
}

impl TrackEncryption {
    /// サンプルエントリーから CENC のトラック暗号化情報を取り出す
    ///
    /// `Encv` / `Enca` 以外のサンプルエントリーと、`tenc` を持たないサンプルエントリーは
    /// `Ok(None)` になる。
    ///
    /// CENC 系以外の保護スキームの場合は、SAI を CENC として解釈できないため
    /// 対象外として [`crate::ErrorKind::Unsupported`] を返す。平文として `Ok(None)` を
    /// 返すと、暗号化されたサンプルを復号せずに返してしまう。
    fn from_sample_entry(sample_entry: &SampleEntry) -> Result<Option<Self>, DemuxError> {
        let sinf_box = match sample_entry {
            SampleEntry::Encv(encv_box) => &encv_box.sinf_box,
            SampleEntry::Enca(enca_box) => &enca_box.sinf_box,
            _ => return Ok(None),
        };
        let Some(schm_box) = &sinf_box.schm_box else {
            // 保護スキームが無いサンプルエントリーは保護情報を持たない。
            // ただし `tenc` を持っている場合は保護されているため、平文として扱わない
            let has_tenc = sinf_box
                .schi_box
                .as_ref()
                .and_then(|schi_box| schi_box.tenc_box.as_ref())
                .is_some();
            if has_tenc {
                return Err(DemuxError::DecodeError(Error::invalid_data(
                    "'tenc' requires a 'schm' box",
                )));
            }
            return Ok(None);
        };
        if !crate::boxes_cenc::is_cenc_scheme(schm_box.scheme_type) {
            // CENC 以外の保護スキームは SAI の解釈方法が異なるため対象外とする。
            // 平文として扱うと、暗号化されたサンプルをそのまま返してしまう
            return Err(DemuxError::DecodeError(Error::unsupported(format!(
                "unsupported protection scheme '{}'",
                BoxType::Normal(schm_box.scheme_type),
            ))));
        }
        // `SinfBox` のデコードは CENC 系の `schm` に `tenc` を要求するため、
        // ここに来る入力には `tenc` がある。それでも平文として扱わないよう防御する
        let Some(tenc_box) = sinf_box
            .schi_box
            .as_ref()
            .and_then(|schi_box| schi_box.tenc_box.clone())
        else {
            return Err(DemuxError::DecodeError(Error::invalid_data(
                "CENC protected sample entry requires a 'tenc' box",
            )));
        };
        Ok(Some(Self {
            scheme_type: schm_box.scheme_type,
            tenc_box,
        }))
    }
}

/// `saiz` / `saio` から per-sample の SAI を復元するときに受理するサンプル数の上限
///
/// 呼び出し元の総数検査で `sample_count` は入力のバイト数とサンプル数の予算以下に制限される。ただし
/// `saiz` / `saio` は SAI が 0 バイトのサンプルも表せ、`sample_info_sizes` やサンプルごとの
/// 情報を件数分確保すると入力サイズの定数倍の領域になる。確保量が入力長に比例して
/// 増え続けることを防ぐための絶対上限であり、入力サイズの定数倍の領域をなくすものではない。
/// 仕様から決まる値ではない。
const MAX_PER_SAMPLE_AUX_INFO_SAMPLES: usize = 1_048_576;

/// サンプル数の予算の下限（上限の最小値）
///
/// 出力の [`Sample`] 約 160 バイト（[`SampleEncryptionInfo`] 約 96 バイトをインラインで含む）に、
/// per-sample の暗号化情報を別の `Vec` として解決する経路の追加分約 96 バイトを合わせた
/// 256 バイトを目安に、65,536 件で 16 MiB 相当となる値。暗号化情報の可変長データは
/// 別途ヒープに確保される。実行環境の型サイズによって受理範囲を変えないため固定値とする。
const MIN_SAMPLE_BUDGET: usize = 65_536;

/// 入力のバイト数からサンプル数の上限を求めるための除数
///
/// `trun` の行にフィールドがある場合の最小 4 バイトに合わせている。`L / 4` 件のとき、
/// 出力配列と別途解決する暗号化情報の固定費は入力長の約 64 倍に比例する。
const SAMPLE_BUDGET_DIVISOR: usize = 4;

/// 入力のバイト数 `L` から、1 回のメディアセグメント処理で返すサンプル数の上限を求める
///
/// `min(L, max(MIN_SAMPLE_BUDGET, L / SAMPLE_BUDGET_DIVISOR))` を返す。除算は整数除算である。
/// `L <= MIN_SAMPLE_BUDGET` では `L` 件、`MIN_SAMPLE_BUDGET < L` では `L / 4` が
/// `MIN_SAMPLE_BUDGET` を上回るまで `MIN_SAMPLE_BUDGET` 件を上限とし、それより大きい入力では
/// `L / 4` 件を上限とする。固定費の上限を入力長に比例させるための制限であり、
/// 合計メモリ使用量を保証するものではない。
///
/// ISO/IEC 14496-12:2022 の 8.8.8.2〜8.8.8.3 では `trun` の行は空でもよく、フィールドがある行は
/// 最小 4 バイトである。全行にフィールドがある場合の件数は `L / 4` 以下だが、件数だけの `trun` を
/// 含む場合には、規格に適合する小さなサンプルの列もこの上限で拒否することがある。
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
fn sample_budget(data_len: usize) -> usize {
    data_len.min(MIN_SAMPLE_BUDGET.max(data_len / SAMPLE_BUDGET_DIVISOR))
}

/// `traf` のサンプルごとの暗号化情報
///
/// SAI がない暗号化されていないトラックと constant IV を使うトラックでは、サンプル数分の
/// [`SampleEncryptionInfo`] を確保しない。`trun` の `sample_count` は宣言値であり、
/// 実際のサンプルデータの範囲を検査する前にサンプル数分の `Vec` を確保すると、
/// 小さな入力から巨大なメモリを確保できてしまうためである。
///
/// `seig` サンプルグループで KID または constant IV が切り替わる場合は、
/// `sbgp` のエントリー数分の run だけを持つ [`TrafEncryptionInfos::Runs`] を使う。
#[derive(Debug, Clone)]
enum TrafEncryptionInfos {
    /// 暗号化されていない (すべてのサンプルの `encryption_info` が `None`)
    None,

    /// すべてのサンプルが同じ暗号化情報を持つ (`senc` が `SencSamples::CountOnly` の場合や
    /// constant IV によるサンプル全体暗号化)
    Constant(SampleEncryptionInfo),

    /// `seig` サンプルグループの run ごとに異なる暗号化情報を持つ
    Runs {
        /// 防御用の `tenc` 既定値
        ///
        /// `sbgp` の合計一致は解決時に検証しているため、受理される入力では run が
        /// 全サンプルを覆う。run の合計がサンプル数に満たない場合のフォールバックとしてのみ使う。
        base: SampleEncryptionInfo,

        /// `sbgp` のエントリー順の run
        runs: Vec<EncryptionRun>,
    },

    /// サンプルごとに異なる暗号化情報を持つ
    PerSample(Vec<SampleEncryptionInfo>),
}

/// `traf` の暗号化情報を解決するときの入力スライスと基準位置
#[derive(Debug, Clone, Copy)]
struct EncryptionInput<'a> {
    /// メディアセグメントの入力スライス
    data: &'a [u8],

    /// 入力スライス先頭からの `moof` の先頭位置
    moof_offset: usize,

    /// `data` の先頭がファイル先頭から何バイト目か
    file_offset: Option<u64>,
}

/// `traf` のサンプルごとの暗号化情報を、`senc` または `saiz` / `saio` から解決する
///
/// - `senc` があれば `tenc` の IV サイズを使って [`SencBox::decode_with_iv_size()`] で読む
/// - `senc` が [`SencSamples::CountOnly`] の場合はサンプルごとの SAI がないため、空の IV と
///   サブサンプルを持つ [`TrafEncryptionInfos::Constant`] を作り、`seig` の run を適用する。
///   KID や constant IV が切り替わる場合は件数分の配列に展開せず
///   [`TrafEncryptionInfos::Runs`] にする
/// - `senc` と `saiz` が併存する場合は、`saiz` の件数と各サンプルの SAI 長が `senc` と一致する
///   ことを確認する。`saiz` の SAI 長は `saiz.default_sample_info_size` が 0 でなければ既定長、
///   0 なら `saiz.sample_info_sizes` の各値と比較する
/// - `senc` と `saio` が併存する場合は、`saio` の offset が `senc` の SAI の位置を指すことを
///   確認する。1 個の offset は `senc` の SAI 先頭を指し、それ以外は `trun` ごとに 1 個の
///   offset が、`senc` の SAI 先頭に先行する `trun` の SAI 長を加えた位置を指す
///   `trun` が無い場合は offset が 0 個または `senc` の SAI 先頭を指す 1 個でなければならない
/// - `senc` が無く `saiz` / `saio` があれば、SAI を CENC の SampleAuxiliaryDataFormat として読む
/// - `tenc.default_is_protected = 1` かつ `default_per_sample_iv_size = 0` のトラックは、
///   SAI が無ければ constant IV のサンプル全体暗号化として扱う
/// - `tenc.default_is_protected = 0` のトラックに SAI がある場合と、
///   `default_is_protected = 1` かつ per-sample IV が必要なのに SAI が無い場合は、
///   選択的暗号化など対象外の構成なので [`crate::ErrorKind::InvalidData`] を返す
/// - 保護されていないトラックの `saiz` / `saio` は、`aux_info_type` が CENC 系でなければ
///   本ライブラリの対象外として無視する
///
/// SAI がない暗号化されていないトラックと constant IV のトラックでは、サンプル数分の
/// [`SampleEncryptionInfo`] を確保しない。`saiz` / `saio` からサンプルごとの情報を
/// 復元する場合は、[`TrafEncryptionInfos::PerSample`] を返す前にサンプル数の上限を検査する。
fn resolve_traf_encryption(
    traf: &TrafBox,
    input: &EncryptionInput<'_>,
    sample_entry: &SampleEntry,
    sample_count: usize,
    track_seig_sgpd: Option<&SgpdBox>,
    senc_location: Option<SencLocation>,
) -> Result<TrafEncryptionInfos, DemuxError> {
    let data = input.data;
    let moof_offset = input.moof_offset;
    let file_offset = input.file_offset;
    let senc_unknown_box = find_single_unknown_box(traf, SencBox::TYPE)?;
    let saiz_unknown_box = find_single_unknown_box(traf, SaizBox::TYPE)?;
    let saio_unknown_box = find_single_unknown_box(traf, SaioBox::TYPE)?;
    let has_sai =
        senc_unknown_box.is_some() || saiz_unknown_box.is_some() || saio_unknown_box.is_some();
    let track_encryption = TrackEncryption::from_sample_entry(sample_entry)?;
    // KID の解決は SAI の解釈とは独立して行う。`seig` の `sbgp` が無ければ `None` であり、
    // すべてのサンプルが `tenc` の既定 KID を使う
    let seig_sample_runs = resolve_seig_sample_group(
        traf,
        track_seig_sgpd,
        track_encryption.as_ref(),
        sample_count,
    )?;

    if !has_sai {
        let Some(track_encryption) = track_encryption else {
            return Ok(TrafEncryptionInfos::None);
        };
        if track_encryption.tenc_box.default_is_protected == 0 {
            // 暗号化されていないサンプルとして扱う
            return Ok(TrafEncryptionInfos::None);
        }
        if track_encryption.tenc_box.default_per_sample_iv_size != 0 {
            return Err(DemuxError::DecodeError(Error::invalid_data(
                "encrypted track requires sample auxiliary information when per-sample IV is used",
            )));
        }
        // constant IV を使うサンプル全体暗号化なので、iv / subsamples が空の情報を
        // 全サンプルで共有する
        let mut encryption_infos = TrafEncryptionInfos::Constant(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        });
        apply_seig_sample_runs(
            &mut encryption_infos,
            seig_sample_runs.as_deref().unwrap_or_default(),
        )?;
        return Ok(encryption_infos);
    }

    let Some(track_encryption) = track_encryption else {
        // 保護されていないトラックの SAI は、`aux_info_type` が CENC 系でなければ
        // 本ライブラリの対象外として無視する (ISO/IEC 14496-12:2022 8.7.8 / 8.7.9)。
        // 汎用 SAI では `aux_info_type_parameter` が 0 以外になり得るため、
        // CENC 向けの厳密なデコードを先に行わず、生のペイロードから `aux_info_type` を読む
        let aux_info_types = [
            saiz_unknown_box.and_then(raw_aux_info_type),
            saio_unknown_box.and_then(raw_aux_info_type),
        ];
        if aux_info_types
            .iter()
            .flatten()
            .any(|aux_info_type| !crate::boxes_cenc::is_cenc_scheme(*aux_info_type))
        {
            return Ok(TrafEncryptionInfos::None);
        }
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "sample auxiliary information requires a CENC protected sample entry",
        )));
    };
    if track_encryption.tenc_box.default_is_protected == 0 {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "selective encryption is not supported: sample auxiliary information exists for a track whose tenc default_is_protected is 0",
        )));
    }
    // `senc` があっても `saiz` / `saio` の妥当性は確認する
    let saiz_box = decode_optional_box::<SaizBox>(saiz_unknown_box)?;
    let saio_box = decode_optional_box::<SaioBox>(saio_unknown_box)?;
    if let Some(saiz_box) = &saiz_box {
        check_aux_info_type("saiz", saiz_box.aux_info_type, track_encryption.scheme_type)?;
    }
    let mut saio_base = None;
    if let Some(saio_box) = &saio_box {
        check_aux_info_type("saio", saio_box.aux_info_type, track_encryption.scheme_type)?;
        // `saiz` / `saio` を持つ `traf` は、SAI の位置を解決するための基準が必須である
        // (ISO/IEC 14496-12:2022 8.8.14)。`senc` を優先する場合も、base の無い入力は不正とする
        saio_base = Some(saio_base_offset(traf, moof_offset, file_offset)?);
    }

    let iv_size = usize::from(track_encryption.tenc_box.default_per_sample_iv_size);

    if let Some(senc_unknown_box) = senc_unknown_box {
        let senc_bytes = senc_unknown_box.encode_to_vec()?;
        let (senc_box, _) = SencBox::decode_with_iv_size(
            &senc_bytes,
            track_encryption.tenc_box.default_per_sample_iv_size,
        )?;
        let senc_sample_count = senc_box.sample_count();
        if senc_sample_count != sample_count {
            return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                "senc sample count {} does not match the number of samples in traf ({sample_count})",
                senc_sample_count
            ))));
        }
        // 暗号化情報へ変換する前に、併存する `saiz` / `saio` が `senc` の SAI と整合することを
        // 確認する。片方だけが存在する場合は、存在する箱だけを照合し、対の欠落自体の扱いは
        // 変えない。
        if saiz_box.is_some() || saio_box.is_some() {
            check_senc_saiz_saio_consistency(
                &senc_box,
                saiz_box.as_ref(),
                saio_box.as_ref(),
                senc_location,
                traf,
                saio_base,
                data.len(),
            )?;
        }
        let mut encryption_infos = match &senc_box.samples {
            // サンプルごとの SAI がない場合は、すべてのサンプルが空の IV と
            // サブサンプルを持つ暗号化情報として扱う。件数分の
            // `SampleEncryptionInfo` を確保しない
            SencSamples::CountOnly(_) => TrafEncryptionInfos::Constant(SampleEncryptionInfo {
                iv: Vec::new(),
                subsamples: Vec::new(),
                kid: None,
                constant_iv: None,
            }),
            SencSamples::PerSample(samples) => {
                // `senc` は KID を持たないため、解決済みの実効 KID を後から付ける。
                // `SencSampleList` から借用した IV とサブサンプルを所有データへ変換する
                let samples: Vec<SampleEncryptionInfo> = samples
                    .iter()
                    .map(|(iv, subsamples)| SampleEncryptionInfo {
                        iv: iv.to_vec(),
                        subsamples: subsamples.to_vec(),
                        kid: None,
                        constant_iv: None,
                    })
                    .collect();
                TrafEncryptionInfos::PerSample(samples)
            }
        };
        apply_seig_sample_runs(
            &mut encryption_infos,
            seig_sample_runs.as_deref().unwrap_or_default(),
        )?;
        return Ok(encryption_infos);
    }

    let (Some(saiz_box), Some(saio_box)) = (saiz_box, saio_box) else {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "sample auxiliary information requires both 'saiz' and 'saio' when 'senc' is absent",
        )));
    };

    let saiz_sample_count = usize::try_from(saiz_box.sample_count).map_err(|_| {
        DemuxError::DecodeError(Error::invalid_data("saiz sample count exceeds usize::MAX"))
    })?;
    if saiz_sample_count != sample_count {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "saiz sample count {saiz_sample_count} does not match the number of samples in traf ({sample_count})"
        ))));
    }
    // `saiz` / `saio` は `sample_count` を宣言するだけで、SAI が 0 バイトのサンプルも表せる。
    // 総数検査で `sample_count` は入力のバイト数とサンプル数の予算以下に制限されるが、件数分の `Vec` を
    // 確保すると入力サイズの定数倍の領域になるため、独立した上限を検査する。
    // `senc` を持つ場合は、総数検査の後に `SencBox::decode_with_iv_size` が
    // IV サイズ 0 かつサブサンプル暗号化フラグなしでは `MAX_SAMPLES_WITHOUT_AUX_INFO`、
    // それ以外では入力ペイロード長で件数を制限するため、この上限は適用しない
    if sample_count > MAX_PER_SAMPLE_AUX_INFO_SAMPLES {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "sample auxiliary information sample count {sample_count} exceeds the maximum {MAX_PER_SAMPLE_AUX_INFO_SAMPLES}"
        ))));
    }
    let sample_info_sizes: Vec<usize> = if saiz_box.default_sample_info_size == 0 {
        saiz_box
            .sample_info_sizes
            .iter()
            .map(|size| usize::from(*size))
            .collect()
    } else {
        vec![usize::from(saiz_box.default_sample_info_size); sample_count]
    };

    // `saio` の offset は `tfhd` の base data offset と同じ基準で解決する
    // (ISO/IEC 14496-12:2022 8.8.14)
    let Some(base) = saio_base else {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "saio base offset is not available for the traf",
        )));
    };
    let mut sample_starts: Vec<usize> = Vec::new();
    if saio_box.offsets.len() == 1 {
        // 1 個の offset は「全 trun の SAI が連続している」ことを意味する
        let mut cursor = saio_offset_position(base, saio_box.offsets[0])?;
        for size in &sample_info_sizes {
            sample_starts.push(cursor);
            cursor = cursor.checked_add(*size).ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data(
                    "sample auxiliary information offset overflow",
                ))
            })?;
        }
    } else if saio_box.offsets.len() == traf.trun_boxes.len() {
        // 複数ある場合は trun ごとに 1 個の offset を持つ
        let mut sample_index = 0usize;
        for (run_index, trun) in traf.trun_boxes.iter().enumerate() {
            let mut cursor = saio_offset_position(base, saio_box.offsets[run_index])?;
            for _ in 0..trun_sample_count(trun) {
                let size = *sample_info_sizes.get(sample_index).ok_or_else(|| {
                    DemuxError::DecodeError(Error::invalid_data(
                        "saiz sample info sizes are shorter than the number of samples in traf",
                    ))
                })?;
                sample_starts.push(cursor);
                cursor = cursor.checked_add(size).ok_or_else(|| {
                    DemuxError::DecodeError(Error::invalid_data(
                        "sample auxiliary information offset overflow",
                    ))
                })?;
                sample_index += 1;
            }
        }
    } else {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "saio offset count {} must be 1 or equal to the number of trun boxes ({})",
            saio_box.offsets.len(),
            traf.trun_boxes.len()
        ))));
    }

    let mut samples = Vec::new();
    for (sample_index, start) in sample_starts.iter().enumerate() {
        let size = *sample_info_sizes.get(sample_index).ok_or_else(|| {
            DemuxError::DecodeError(Error::invalid_data(
                "saiz sample info sizes are shorter than the number of samples in traf",
            ))
        })?;
        let end = start.checked_add(size).ok_or_else(|| {
            DemuxError::DecodeError(Error::invalid_data(
                "sample auxiliary information offset overflow",
            ))
        })?;
        if end > data.len() {
            return Err(DemuxError::DecodeError(Error::invalid_data(
                "sample auxiliary information exceeds the media segment",
            )));
        }
        let sample = parse_sample_aux_info(&data[*start..end], iv_size)?;
        samples.push(SampleEncryptionInfo {
            iv: sample.iv,
            subsamples: sample.subsamples,
            kid: None,
            constant_iv: None,
        });
    }
    let mut encryption_infos = TrafEncryptionInfos::PerSample(samples);
    apply_seig_sample_runs(
        &mut encryption_infos,
        seig_sample_runs.as_deref().unwrap_or_default(),
    )?;
    Ok(encryption_infos)
}

/// `senc` と併存する `saiz` の 1 サンプル分の SAI 長が一致することを検査する
///
/// `saiz.default_sample_info_size` が 0 でなければ既定長、0 なら
/// `saiz.sample_info_sizes` の値と `usize` で比較する。[`SencSamples::CountOnly`] の
/// 各サンプルの SAI 長は 0 として扱う。
///
/// 不一致は [`crate::ErrorKind::InvalidData`] を返す。
fn check_senc_saiz_sample_size(
    saiz_box: &SaizBox,
    sample_index: usize,
    size: usize,
) -> Result<(), DemuxError> {
    if saiz_box.default_sample_info_size != 0 {
        let default_size = usize::from(saiz_box.default_sample_info_size);
        if size != default_size {
            return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                "senc sample {sample_index} auxiliary information size {size} does not match saiz default_sample_info_size {default_size}"
            ))));
        }
    } else {
        let Some(saiz_size) = saiz_box.sample_info_sizes.get(sample_index) else {
            return Err(DemuxError::DecodeError(Error::invalid_data(
                "saiz sample_info_sizes is shorter than the number of samples in senc",
            )));
        };
        let saiz_size = usize::from(*saiz_size);
        if size != saiz_size {
            return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                "senc sample {sample_index} auxiliary information size {size} does not match saiz sample_info_sizes value {saiz_size}"
            ))));
        }
    }
    Ok(())
}

/// `senc` と併存する `saiz` / `saio` が `senc` の SAI と整合することを検査する
///
/// `saiz` がある場合は、`saiz.sample_count` が `senc` の件数と一致し、各サンプルの SAI 長が
/// `senc` の SAI 長と一致することを確認する。`saio` がある場合は、`saio` の offset が
/// `senc` の SAI の位置を指すことを確認する。`saio` の offset は `saio_base_offset()` と
/// 同じ基準で、入力スライス先頭からの位置に直す。
///
/// 期待位置は入力の `senc` 先頭に、実際のボックスヘッダー長、FullBox の 4 バイト、
/// `sample_count` の 4 バイトを加えた位置 P である。
///
/// - offset が 1 個なら、その位置が P と一致しなければならない
/// - offset が 1 個でなければ `trun` の数と同数を要求し、各 `trun` の offset は P に先行する
///   すべての `trun` の SAI 長を加えた位置と一致しなければならない。空の `trun` や
///   SAI 長が 0 のサンプルでも位置を進めない
/// - `trun` が無い場合は offset が 0 個、または P を指す 1 個でなければならない
///
/// `saiz` と `saio` が両方ある場合は、`SencBox::aux_info_sizes()` を 1 回の走査で消費し、
/// SAI 長の比較と `trun` ごとの位置の累積を同時に行う。サンプルごとの長さの配列や
/// 開始位置の配列は確保しない。`saiz` だけがある場合は `saiz` の照合だけを行い、
/// `saio` だけがある場合は位置の照合だけを行う。
///
/// `trun` のサンプル数の合計が `senc` の件数と一致しない場合、offset の位置が SAI の位置と
/// 一致しない場合、範囲外や算術オーバーフローが生じる場合は
/// [`crate::ErrorKind::InvalidData`] を返す。
///
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 の 8.7.8 / 8.7.9.3 / 8.8.14 と
/// ISO/IEC 23001-7:2023 の 7.2.1 に基づくものであり、将来の改訂で変わる可能性がある。
fn check_senc_saiz_saio_consistency(
    senc_box: &SencBox,
    saiz_box: Option<&SaizBox>,
    saio_box: Option<&SaioBox>,
    senc_location: Option<SencLocation>,
    traf: &TrafBox,
    saio_base: Option<usize>,
    data_len: usize,
) -> Result<(), DemuxError> {
    let senc_sample_count = senc_box.sample_count();

    if let Some(saiz_box) = saiz_box {
        let saiz_sample_count = usize::try_from(saiz_box.sample_count).map_err(|_| {
            DemuxError::DecodeError(Error::invalid_data("saiz sample count exceeds usize::MAX"))
        })?;
        if saiz_sample_count != senc_sample_count {
            return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                "saiz sample count {saiz_sample_count} does not match senc sample count {senc_sample_count}"
            ))));
        }
        if saiz_box.default_sample_info_size == 0 {
            if saiz_box.sample_info_sizes.len() != senc_sample_count {
                return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                    "saiz sample_info_sizes length {} does not match senc sample count {senc_sample_count}",
                    saiz_box.sample_info_sizes.len()
                ))));
            }
        } else if !saiz_box.sample_info_sizes.is_empty() {
            return Err(DemuxError::DecodeError(Error::invalid_data(
                "saiz sample_info_sizes must be empty when default_sample_info_size is non-zero",
            )));
        }
    }

    let Some(saio_box) = saio_box else {
        // `saio` がない場合は `saiz` の各サンプルの SAI 長だけを照合する。
        // `senc` の SAI 長の走査は 1 回だけ行う。
        if let Some(saiz_box) = saiz_box {
            for (sample_index, size) in senc_box.aux_info_sizes().enumerate() {
                check_senc_saiz_sample_size(saiz_box, sample_index, size)?;
            }
        }
        return Ok(());
    };

    // `saio` の位置照合には `senc` の入力スライス上の位置と基準位置が必要である
    let senc_location = senc_location.ok_or_else(|| {
        DemuxError::DecodeError(Error::invalid_data(
            "senc position is not available for the traf",
        ))
    })?;
    let saio_base = saio_base.ok_or_else(|| {
        DemuxError::DecodeError(Error::invalid_data(
            "saio base offset is not available for the traf",
        ))
    })?;

    let sai_start = senc_location
        .offset
        .checked_add(senc_location.header_size)
        .and_then(|offset| offset.checked_add(4))
        .and_then(|offset| offset.checked_add(4))
        .ok_or_else(|| {
            DemuxError::DecodeError(Error::invalid_data(
                "senc sample auxiliary information position overflow",
            ))
        })?;
    if sai_start > data_len {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "senc sample auxiliary information starts outside the media segment",
        )));
    }

    let offsets = &saio_box.offsets;
    let single_offset = offsets.len() == 1;
    if !single_offset && offsets.len() != traf.trun_boxes.len() {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "saio offset count {} must be 1 or equal to the number of trun boxes ({})",
            offsets.len(),
            traf.trun_boxes.len()
        ))));
    }

    // `senc` の SAI 長を 1 回の走査で消費し、`saiz` の長さ比較と `saio` の位置の累積を
    // 同時に行う。サンプルごとの長さの配列や開始位置の配列は確保しない。
    let mut aux_info_sizes = senc_box.aux_info_sizes();
    let mut trun_sample_total = 0usize;
    let mut preceding_sai_size = 0usize;
    let mut sample_index = 0usize;
    for (trun_index, trun) in traf.trun_boxes.iter().enumerate() {
        let trun_sample_count = trun_sample_count(trun);
        trun_sample_total = trun_sample_total
            .checked_add(trun_sample_count)
            .ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data(
                    "trun sample count total overflow while checking senc",
                ))
            })?;
        let mut trun_sai_size = 0usize;
        for _ in 0..trun_sample_count {
            let size = aux_info_sizes.next().ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data(format!(
                    "senc sample count {senc_sample_count} is less than the number of samples in trun boxes"
                )))
            })?;
            if let Some(saiz_box) = saiz_box {
                check_senc_saiz_sample_size(saiz_box, sample_index, size)?;
            }
            sample_index += 1;
            trun_sai_size = trun_sai_size.checked_add(size).ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data(
                    "senc sample auxiliary information length overflow",
                ))
            })?;
        }
        if !single_offset {
            let expected_position = sai_start.checked_add(preceding_sai_size).ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data(
                    "senc sample auxiliary information position overflow",
                ))
            })?;
            let actual_position = saio_offset_position(saio_base, offsets[trun_index])?;
            if actual_position != expected_position {
                return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                    "saio offset {trun_index} points to {actual_position} but senc sample auxiliary information starts at {expected_position}"
                ))));
            }
        }
        preceding_sai_size = preceding_sai_size
            .checked_add(trun_sai_size)
            .ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data(
                    "senc sample auxiliary information length overflow",
                ))
            })?;
    }
    if aux_info_sizes.next().is_some() {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "senc sample count {senc_sample_count} exceeds the number of samples in trun boxes ({trun_sample_total})"
        ))));
    }
    if trun_sample_total != senc_sample_count {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "trun sample count total {trun_sample_total} does not match senc sample count {senc_sample_count}"
        ))));
    }
    let sai_end = sai_start.checked_add(preceding_sai_size).ok_or_else(|| {
        DemuxError::DecodeError(Error::invalid_data(
            "senc sample auxiliary information end overflow",
        ))
    })?;
    if sai_end > data_len {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "senc sample auxiliary information exceeds the media segment",
        )));
    }
    if single_offset {
        let actual_position = saio_offset_position(saio_base, offsets[0])?;
        if actual_position != sai_start {
            return Err(DemuxError::DecodeError(Error::invalid_data(format!(
                "saio offset 0 points to {actual_position} but senc sample auxiliary information starts at {sai_start}"
            ))));
        }
    }
    Ok(())
}

/// `saiz` / `saio` を持つ `traf` の SAI の基準位置を返す
///
/// `tfhd` に `base_data_offset` がある場合はその値、`default_base_is_moof` が true の場合は
/// moof の先頭を使う。どちらも無い場合は、SAI の位置を決められないため
/// [`crate::ErrorKind::InvalidData`] を返す (ISO/IEC 14496-12:2022 8.8.14)。
fn saio_base_offset(
    traf: &TrafBox,
    moof_offset: usize,
    file_offset: Option<u64>,
) -> Result<usize, DemuxError> {
    if let Some(explicit_offset) = traf.tfhd_box.base_data_offset {
        // ファイル全体を読む場合は、絶対値の base_data_offset をスライス先頭からの相対値に直す
        let explicit_offset = match file_offset {
            Some(file_offset) => explicit_offset.checked_sub(file_offset).ok_or_else(|| {
                DemuxError::DecodeError(Error::invalid_data(
                    "base_data_offset is before the media segment",
                ))
            })?,
            None => explicit_offset,
        };
        return usize::try_from(explicit_offset).map_err(|_| {
            DemuxError::DecodeError(Error::invalid_data("base_data_offset exceeds usize::MAX"))
        });
    }
    if traf.tfhd_box.default_base_is_moof {
        return Ok(moof_offset);
    }
    Err(DemuxError::DecodeError(Error::invalid_data(
        "saiz/saio require base_data_offset or default_base_is_moof in tfhd",
    )))
}

/// SAI の基準位置と `saio` の offset から、SAI の先頭位置を求める
fn saio_offset_position(base: usize, offset: u64) -> Result<usize, DemuxError> {
    let offset = usize::try_from(offset).map_err(|_| {
        DemuxError::DecodeError(Error::invalid_data("saio offset exceeds usize::MAX"))
    })?;
    base.checked_add(offset).ok_or_else(|| {
        DemuxError::DecodeError(Error::invalid_data("saio offset calculation overflow"))
    })
}

/// SAI のバイト列を CENC の SampleAuxiliaryDataFormat として読む
///
/// `sample_info_size <= Per_Sample_IV_Size` の場合は IV のみ、それより大きい場合は
/// IV の後ろに `subsample_count` とサブサンプルが続く
/// (ISO/IEC 23001-7:2023 7.2.1 の `SampleEncryption` と同じ形式)。
///
/// SAI は KID を持たないため [`SencSample`] を返す。実効 KID は `seig` サンプルグループの
/// 解決処理で後から付ける。
///
/// IV より短い入力、サブサンプル表が切り詰められた入力、末尾に余分なバイトがある入力は
/// [`crate::ErrorKind::InvalidData`] を返す。
fn parse_sample_aux_info(bytes: &[u8], iv_size: usize) -> Result<SencSample, DemuxError> {
    if bytes.len() < iv_size {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "sample auxiliary information is shorter than the IV size",
        )));
    }
    let iv = bytes[..iv_size].to_vec();
    let rest = &bytes[iv_size..];
    if rest.is_empty() {
        return Ok(SencSample {
            iv,
            subsamples: Vec::new(),
        });
    }

    let mut offset = 0;
    let subsample_count = u16::decode_at(rest, &mut offset)?;
    // サブサンプル表が残りに収まるかを先に確認する。
    // 個々のフィールドを読みながら判定すると、切り詰められた入力を
    // InsufficientBuffer として返してしまう (この関数は InvalidData を返す)。
    // 1 サブサンプルは bytes_of_clear_data (2 バイト) + bytes_of_protected_data (4 バイト)
    let remaining = rest.len().saturating_sub(offset);
    if usize::from(subsample_count) > remaining / 6 {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "sample auxiliary information has a truncated subsample table",
        )));
    }
    let mut subsamples = Vec::new();
    for _ in 0..subsample_count {
        subsamples.push(Subsample {
            bytes_of_clear_data: u16::decode_at(rest, &mut offset)?,
            bytes_of_protected_data: u32::decode_at(rest, &mut offset)?,
        });
    }
    if offset != rest.len() {
        return Err(DemuxError::DecodeError(Error::invalid_data(
            "sample auxiliary information has trailing bytes",
        )));
    }
    Ok(SencSample { iv, subsamples })
}

/// 型付きボックスとしてデコードする
fn decode_optional_box<B: Decode>(
    unknown_box: Option<&UnknownBox>,
) -> Result<Option<B>, DemuxError> {
    let Some(unknown_box) = unknown_box else {
        return Ok(None);
    };
    let bytes = unknown_box.encode_to_vec()?;
    let (decoded, _) = B::decode(&bytes)?;
    Ok(Some(decoded))
}

/// `saiz` / `saio` のペイロードから `aux_info_type` を、型付きボックスにデコードせずに読む
///
/// [`UnknownBox::payload`] はボックスヘッダーを除いた中身で、先頭 4 バイトが FullBox の
/// version と flags である。flags の `0x000001` が立っている場合だけ、その直後の
/// 4 バイトが `aux_info_type` になる (ISO/IEC 14496-12:2022 8.7.8 / 8.7.9)。
/// 保護されていないトラックの汎用 SAI を無視する判定にだけ使う。汎用 SAI では
/// `aux_info_type_parameter` が 0 以外になり得るため、CENC 向けの厳密なデコードを
/// 先に行うと、無視すべき入力をエラーにしてしまう。
fn raw_aux_info_type(unknown_box: &UnknownBox) -> Option<[u8; 4]> {
    // version (1 バイト) + flags (3 バイト) をまとめて読み、flags の部分だけを使う
    let full_box_header = u32::from_be_bytes(unknown_box.payload.get(0..4)?.try_into().ok()?);
    if full_box_header & 0x0000_0001 == 0 {
        return None;
    }
    unknown_box.payload.get(4..8)?.try_into().ok()
}

/// `aux_info_type` がトラックの保護スキームと一致するかを検査する
///
/// `aux_info_type` を省略した場合は、ISO/IEC 14496-12:2022 8.7.8 / 8.7.9 により
/// トラックの保護スキームの 4CC が既定値になる。
fn check_aux_info_type(
    box_name: &str,
    aux_info_type: Option<[u8; 4]>,
    scheme_type: [u8; 4],
) -> Result<(), DemuxError> {
    if let Some(aux_info_type) = aux_info_type
        && aux_info_type != scheme_type
    {
        return Err(DemuxError::DecodeError(Error::invalid_data(format!(
            "'{box_name}' aux_info_type '{}' does not match the track protection scheme '{}'",
            BoxType::Normal(aux_info_type),
            BoxType::Normal(scheme_type),
        ))));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 切り詰められた `sbgp` / `sgpd` を「該当なし」として無視せず、エラーにすること
    ///
    /// `grouping_type` を payload の 4..8 バイトで判定していたため、payload が
    /// 8 バイト未満のボックスは読み飛ばされ、`seig` による KID の切り替えが
    /// 黙って失われていた。
    #[test]
    fn truncated_seig_sample_group_box_is_invalid_data() {
        let unknown_box = UnknownBox {
            box_type: SbgpBox::TYPE,
            box_size: BoxSize::U32(8 + 4),
            payload: vec![0x00, 0x00, 0x00, 0x00],
        };
        let error =
            find_seig_sample_group_box(core::slice::from_ref(&unknown_box), SbgpBox::TYPE, "traf")
                .expect_err("切り詰められた sbgp を受理してしまった");
        assert!(
            matches!(
                &error,
                DemuxError::DecodeError(Error {
                    kind: ErrorKind::InvalidData,
                    ..
                })
            ),
            "エラー種別が InvalidData ではない (error={error:?})"
        );
    }

    /// `sample_count` の合計が `usize` の上限を超える場合に `InvalidData` になること
    #[test]
    fn checked_sum_sample_counts_overflow_is_invalid_data() {
        assert_eq!(
            checked_sum_sample_counts([1usize, 2, 3].into_iter()).expect("通常の合計で失敗した"),
            6,
            "sample_count の合計が正しく計算されていない"
        );
        let error = checked_sum_sample_counts([usize::MAX, 1].into_iter())
            .expect_err("usize の上限を超える合計を受理してしまった");
        let DemuxError::DecodeError(error) = &error else {
            panic!("DecodeError を期待したが {error:?} だった");
        };
        assert_eq!(
            error.kind,
            ErrorKind::InvalidData,
            "エラー種別が InvalidData ではない (reason={})",
            error.reason
        );
        assert!(
            error.reason.contains("traf sample count total overflow"),
            "エラー理由が合計のオーバーフローではない (reason={})",
            error.reason
        );
    }

    use crate::{
        ErrorKind,
        boxes::{EncvBox, FrmaBox, SchiBox, SchmBox, SinfBox, VisualSampleEntryFields},
    };

    /// `from_sample_entry()` に渡す `Encv` サンプルエントリーを組み立てる
    ///
    /// `SinfBox` のデコードが拒否する組み合わせも作れるよう、`schm_box` と `tenc_box` は
    /// 個別に指定する。
    fn create_encv_sample_entry(
        schm_box: Option<SchmBox>,
        tenc_box: Option<TencBox>,
    ) -> SampleEntry {
        SampleEntry::Encv(EncvBox {
            visual: VisualSampleEntryFields {
                data_reference_index: VisualSampleEntryFields::DEFAULT_DATA_REFERENCE_INDEX,
                width: 320,
                height: 240,
                horizresolution: VisualSampleEntryFields::DEFAULT_HORIZRESOLUTION,
                vertresolution: VisualSampleEntryFields::DEFAULT_VERTRESOLUTION,
                frame_count: VisualSampleEntryFields::DEFAULT_FRAME_COUNT,
                compressorname: VisualSampleEntryFields::NULL_COMPRESSORNAME,
                depth: VisualSampleEntryFields::DEFAULT_DEPTH,
            },
            sinf_box: SinfBox {
                frma_box: FrmaBox {
                    data_format: *b"hev1",
                },
                schm_box,
                schi_box: Some(SchiBox {
                    tenc_box,
                    unknown_boxes: Vec::new(),
                }),
                unknown_boxes: Vec::new(),
            },
            unknown_boxes: Vec::new(),
        })
    }

    /// テスト用の `tenc` を組み立てる
    fn create_tenc_box() -> TencBox {
        TencBox {
            default_is_protected: 1,
            default_per_sample_iv_size: 16,
            default_kid: [0x11; 16],
            default_constant_iv: None,
            default_crypt_byte_block: None,
            default_skip_byte_block: None,
        }
    }

    /// `tenc` が無い CENC 以外の保護スキームのサンプルエントリーが Unsupported になること
    ///
    /// `SinfBox` のデコードは CENC 以外のスキームに `tenc` を要求しないため、
    /// この組み合わせは実際の入力から到達できる。平文として扱わないことを固定する。
    #[test]
    fn non_cenc_scheme_without_tenc_is_unsupported() {
        let sample_entry = create_encv_sample_entry(
            Some(SchmBox {
                scheme_type: *b"piff",
                scheme_version: 0x0001_0000,
                scheme_uri: None,
            }),
            None,
        );
        let err = TrackEncryption::from_sample_entry(&sample_entry)
            .expect_err("CENC 以外の保護スキームを平文として解釈してしまった");
        match err {
            DemuxError::DecodeError(error) => {
                assert_eq!(
                    error.kind,
                    ErrorKind::Unsupported,
                    "エラー種別が Unsupported ではない (reason={})",
                    error.reason,
                );
                assert!(
                    error.reason.contains("unsupported protection scheme"),
                    "保護スキームの検査とは別のエラーである (reason={})",
                    error.reason,
                );
            }
            other => panic!("DecodeError を期待したが {other:?} だった"),
        }
    }

    /// `schm` を持たずに `tenc` を持つサンプルエントリーが InvalidData になること
    ///
    /// `SinfBox` のデコードはこの組み合わせを拒否するが、デコードより後段でも
    /// 保護されている入力を平文として扱わないことを固定する。
    #[test]
    fn sample_entry_with_tenc_without_schm_is_invalid_data() {
        let sample_entry = create_encv_sample_entry(None, Some(create_tenc_box()));
        let err = TrackEncryption::from_sample_entry(&sample_entry)
            .expect_err("保護スキームの無い tenc を平文として解釈してしまった");
        match err {
            DemuxError::DecodeError(error) => {
                assert_eq!(
                    error.kind,
                    ErrorKind::InvalidData,
                    "エラー種別が InvalidData ではない (reason={})",
                    error.reason,
                );
                assert!(
                    error.reason.contains("requires a 'schm' box"),
                    "保護スキームの有無の検査とは別のエラーである (reason={})",
                    error.reason,
                );
            }
            other => panic!("DecodeError を期待したが {other:?} だった"),
        }
    }

    /// サブサンプル表が切り詰められた SAI が InvalidData になること
    ///
    /// `subsample_count` が残りのバイト数に対して大きすぎる場合、個々のフィールドを
    /// 読みながら判定すると InsufficientBuffer が返ってしまう。関数の契約どおり
    /// InvalidData を返すことを固定する。
    #[test]
    fn parse_sample_aux_info_truncated_subsample_table_is_invalid_data() {
        // IV 8 バイト + subsample_count 2 + サブサンプル 1 個分 (6 バイト)
        let mut sai = alloc::vec![0x11; 8];
        sai.extend_from_slice(&2u16.to_be_bytes());
        sai.extend_from_slice(&[0x00, 0x05, 0x00, 0x00, 0x00, 0x0A]);

        let err = parse_sample_aux_info(&sai, 8)
            .expect_err("サブサンプル表が切り詰められた SAI を解釈してしまった");
        match err {
            DemuxError::DecodeError(error) => {
                assert_eq!(
                    error.kind,
                    ErrorKind::InvalidData,
                    "エラー種別が InvalidData ではない (reason={})",
                    error.reason,
                );
                assert!(
                    error.reason.contains("truncated subsample table"),
                    "サブサンプル表の検査とは別のエラーである (reason={})",
                    error.reason,
                );
            }
            other => panic!("DecodeError を期待したが {other:?} だった"),
        }
    }
}
