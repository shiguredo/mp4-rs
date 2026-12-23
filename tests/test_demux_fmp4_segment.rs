//! `Fmp4SegmentDemuxer` の意図的なエラーパスと、
//! `Fmp4SegmentMuxer` の出力を書き換えないと作れない入力の単体テスト
//!
//! `DemuxError::InvalidState` を返す次の 3 つのエラーパスを対象にする:
//! - 二重 `handle_init_segment`
//! - init 前の `tracks`
//! - init 前の `handle_media_segment`（正当な `moof` + `mdat` を渡した場合）
//!
//! `handle_media_segment` は構文解析が成功したあとに初めて `InvalidState` を返す。
//! 空・不正バイト列では `DecodeError` になるため、別の `Fmp4SegmentMuxer` で
//! 正当なセグメントを組み立ててから未初期化 demuxer に渡す。
//!
//! `handle_media_segment` が `DemuxError::DecodeError` を返す次のエラーパスを対象にする:
//! - 空のデータ
//! - `moof` が見つからないデータ（`styp` だけのデータ、`sidx` だけのデータ、
//!   `moof` より前、または `moof` の後ろのボックスの宣言サイズが入力の末尾を超えるデータ）
//! - `moof` より前にサイズが 0 のボックスがあるデータ（32 ビットの size=0 と、size=1 + largesize=0 の両方）
//! - `mdat` より先に `moof` が出るデータ
//! - `moof` と `mdat` の間にサイズが 0 のボックスがあるデータ（32 ビットの size=0 と、size=1 + largesize=0 の両方）
//! - `mdat` の後ろに size=1 + largesize=0 のボックスがあるデータ
//! - `mdat` の後ろのボックスの宣言サイズが入力の末尾を超えるデータ
//! - `mdat` の後ろにボックスヘッダー（8 バイト）に満たない端数があるデータ
//! - `moof` より前、`moof` と `mdat` の間、`mdat` の後ろのボックスのサイズが大きすぎて、
//!   次のボックスの位置を計算できないデータ
//! - `moof` より前のボックスの後ろで、次のボックスのヘッダーが途中で切れているデータ
//! - `moov` に存在しない track_id の `traf` を含むデータ
//! - 読み飛ばすトラックに `trex` がなく、その `traf` のサンプルサイズを `trun` と `tfhd` のどちらからも決められないデータ
//!   （サンプル行を持つ `trun` と、1 件以上の `TrunSamples::CountOnly` の `trun` の両方）
//! - 読み飛ばすトラックの `TrunSamples::CountOnly` の `trun` で、データ末尾が `usize` に収まらないデータ
//! - 暗号化情報の解決より前にサンプル総数を検査するデータ（`senc` / `saiz` / `saio` を持つデータ）
//! - `senc` と `saiz` / `saio` の整合検査で、件数、SAI 長、SAI 位置、`trun` のサンプル数合計が
//!   一致しないデータ
//! - `senc` と `saio` を併存させ、生 `moof` 走査でサイズ 0 のボックスが見つかるデータ
//! - 1 回の呼び出しで返すサンプルの総数が `data` のバイト数を超えるデータ
//!   （サイズ 0 の件数だけの `trun`、複数の `trun` が同じ範囲を指すデータ、複数の `traf` にわたるデータ）
//! - 1 回の呼び出しで返すサンプルの総数が、`L = data.len()` として
//!   `min(L, max(65_536, L / 4))` 件の予算を超えるデータ
//!
//! サンプル数の予算については、65,536 件と 1 MiB における 262,144 件の境界、複数の `trun` / `traf`、
//! 入力長超過の優先順位、暗号化情報の解決より前の判定、単一の `traf` の超過時に展開が始まらないことを
//! テストする。成功時に全件分の出力配列を二重に確保しないことは、テスト専用のグローバルアロケーターで
//! 割り当て中のバイト数の最大値と、返却された `Vec<Sample>` の容量を記録して確認する。
//!
//! `moof` の前後にあるボックスを読み飛ばせる正常系は PBT で検証する。
//! 先頭の `styp` だけは型付きで読むため、`styp()` の値 (CMAF 指定で muxer が組み立てた値を含む)、
//! `styp` なしの場合、2 個目以降の `styp` の無視、壊れた `styp` の読み飛ばし、エラー時の値の不変も
//! 単体テストで固定する。
//! 意図的なエラーパスは固定入力で契約を検証するため、PBT ではなく単体テストとして置く。
//!
//! 読み飛ばすトラックのデータ末尾の計算のように、`Fmp4SegmentMuxer` の出力を書き換えないと作れない
//! 正常系の入力も、`build_skipped_track_segment` で組み立てて単体テストとして置く。
//!
//! CENC (DRM) の初期化データについては、`pssh` を保持した init セグメントと `Encv` / `Enca` を
//! 使ったメディアセグメントを組み立て、`pssh_boxes()` と各トラックの最初のサンプルの
//! `sample_entry` を確認する。
//!
//! `tfdt` の無いトラックフラグメントの先頭 DTS が、トラックごとの累積 DTS になることを単体テストで確認する。
//! 同じ `moof` 内の複数 `traf`、`tfdt` の無いフラグメントが連続する場合、複数サンプルの duration の和、
//! トラックごとの独立、最初のフラグメントの 0、`tfdt` による累積の上書き、空の `traf`、
//! `duration-is-empty` の空き時間、エラー時の累積 DTS 不変も対象にする。

use std::num::NonZeroU32;

use shiguredo_mp4::{
    BoxHeader, BoxSize, BoxType, Decode, Encode, Error, ErrorKind, FixedPointNumber, TrackKind,
    Uint,
    boxes::{
        AudioSampleEntryFields, Avc1Box, AvccBox, Brand, EncaBox, EncvBox, FrmaBox, FtypBox,
        MoofBox, MoovBox, PsshBox, SaioBox, SaizBox, SampleEncryptionInfo, SampleEntry, SchiBox,
        SchmBox, SencBox, SencSample, SencSampleList, SencSamples, SidxBox, SinfBox, StypBox,
        Subsample, TencBox, TrunBox, TrunSample, TrunSamples, UnknownBox, VisualSampleEntryFields,
    },
    demux::{DemuxError, Fmp4SegmentDemuxer},
    mux::{CmafTrackFileBrand, Fmp4SegmentMuxer, Sample, SegmentMuxerOptions},
};

// テストターゲットのルートは tests/ なので、共有ヘルパーとサブモジュールの配置先を明示する
#[path = "helpers/allocation.rs"]
mod allocation;

#[path = "helpers/media_segment.rs"]
mod media_segment;

#[path = "test_demux_fmp4_segment/sample_budget.rs"]
mod sample_budget;

#[path = "test_demux_fmp4_segment/senc_consistency.rs"]
mod senc_consistency;

const VIDEO_TIMESCALE: u32 = 90_000;
const AUDIO_TIMESCALE: u32 = 48_000;

/// サンプル数の予算を求める除数（実装の `SAMPLE_BUDGET_DIVISOR` と同じ値）
const SAMPLE_BUDGET_DIVISOR: usize = 4;

/// 指定解像度の `SampleEntry::Avc1` を組み立てる
fn create_avc1_sample_entry(width: u16, height: u16) -> SampleEntry {
    SampleEntry::Avc1(Avc1Box {
        visual: VisualSampleEntryFields {
            data_reference_index: VisualSampleEntryFields::DEFAULT_DATA_REFERENCE_INDEX,
            width,
            height,
            horizresolution: VisualSampleEntryFields::DEFAULT_HORIZRESOLUTION,
            vertresolution: VisualSampleEntryFields::DEFAULT_VERTRESOLUTION,
            frame_count: VisualSampleEntryFields::DEFAULT_FRAME_COUNT,
            compressorname: VisualSampleEntryFields::NULL_COMPRESSORNAME,
            depth: VisualSampleEntryFields::DEFAULT_DEPTH,
        },
        avcc_box: AvccBox {
            avc_profile_indication: 66,
            profile_compatibility: 0,
            avc_level_indication: 30,
            length_size_minus_one: Uint::new(3),
            sps_list: vec![],
            pps_list: vec![],
            chroma_format: None,
            bit_depth_luma_minus8: None,
            bit_depth_chroma_minus8: None,
            sps_ext_list: vec![],
        },
        unknown_boxes: vec![],
    })
}

/// payload が `data_size` バイトの映像サンプル 1 個分の `Sample` を組み立てる
fn create_video_sample(data_size: usize) -> Sample {
    Sample {
        encryption_info: None,
        track_kind: TrackKind::Video,
        timescale: NonZeroU32::new(VIDEO_TIMESCALE).expect("タイムスケールは非ゼロ"),
        sample_entry: Some(create_avc1_sample_entry(320, 240)),
        duration: 3000,
        keyframe: true,
        composition_time_offset: None,
        data_offset: 0,
        data_size,
    }
}

/// payload が `data_size` バイトの音声サンプル 1 個分の `Sample` を組み立てる
///
/// `data_offset` はメディアセグメント内のサンプルデータ開始位置とする。
/// 時刻の累積を確認するテストに使うため、サンプルエントリーは最小の `UnknownBox` にする。
fn create_audio_sample(data_offset: u64, data_size: usize) -> Sample {
    Sample {
        encryption_info: None,
        track_kind: TrackKind::Audio,
        timescale: NonZeroU32::new(AUDIO_TIMESCALE).expect("タイムスケールは非ゼロ"),
        sample_entry: Some(SampleEntry::Unknown(UnknownBox {
            box_type: BoxType::Normal(*b"test"),
            box_size: BoxSize::U32(8),
            payload: Vec::new(),
        })),
        duration: 1000,
        keyframe: true,
        composition_time_offset: None,
        data_offset,
        data_size,
    }
}

/// 正当な init セグメントとメディアセグメント（`moof` + `mdat` payload 付き）を組み立てる
///
/// demux 側の検証では構文的に正しいバイト列が必要なため、別 muxer の公開 API だけで生成する。
fn build_init_and_media_segments() -> (Vec<u8>, Vec<u8>) {
    let (init_segment, mut segments) = build_media_segments(1);
    (init_segment, segments.remove(0))
}

/// `first_sample_flags` とサンプルごとの `flags` が両方ある `trun` で、先頭サンプルが
/// `first_sample_flags` を優先することを確認する
#[test]
fn demux_prefers_first_sample_flags_when_both_flags_present() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut first = create_video_sample(16);
    first.keyframe = false;
    first.data_offset = 0;
    let mut second = create_video_sample(16);
    second.keyframe = false;
    second.data_offset = 16;
    let mut media_segment = muxer
        .create_media_segment_metadata(&[first, second])
        .expect("メディアセグメントの作成に失敗した");
    media_segment.extend_from_slice(&[0u8; 32]);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");

    // サンプルごとの flags は両サンプルとも non-sync なので、first_sample_flags を
    // 0（sync）にすると、先頭だけが keyframe になる
    let media_segment =
        rewrite_media_segment_moof_with_raw_trun_first_sample_flags(&media_segment, 0);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&media_segment)
        .expect("メディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    assert!(
        samples[0].keyframe,
        "先頭サンプルは first_sample_flags の sync に従う"
    );
    assert!(
        !samples[1].keyframe,
        "後続サンプルはサンプルごとの flags の non-sync に従う"
    );
}

/// メディアセグメントを `moof` と、それに続くバイト列（`mdat` 以降）に分ける
fn split_moof(media_segment: &[u8]) -> (&[u8], &[u8]) {
    let (_moof_box, moof_size) =
        MoofBox::decode(media_segment).expect("media セグメントからの moof デコードに失敗した");
    media_segment.split_at(moof_size)
}

/// init セグメントの `moov` を `f` で書き換えたバイト列を返す
fn rewrite_init_segment(init_segment: &[u8], f: impl FnOnce(&mut MoovBox)) -> Vec<u8> {
    let (ftyp_box, ftyp_box_size) =
        FtypBox::decode(init_segment).expect("init セグメントからの ftyp デコードに失敗した");
    let (mut moov_box, moov_box_size) = MoovBox::decode(&init_segment[ftyp_box_size..])
        .expect("init セグメントからの moov デコードに失敗した");
    assert_eq!(
        ftyp_box_size + moov_box_size,
        init_segment.len(),
        "init セグメントは ftyp + moov のみを含む"
    );
    f(&mut moov_box);

    let mut rewritten = ftyp_box
        .encode_to_vec()
        .expect("init セグメント書き換え中の ftyp エンコードに失敗した");
    rewritten.extend_from_slice(
        &moov_box
            .encode_to_vec()
            .expect("init セグメント書き換え中の moov エンコードに失敗した"),
    );
    rewritten
}

/// メディアセグメントの `moof` を `f` で書き換え、`trun` の `data_offset` を `moof` のサイズの変化分だけ補正する
///
/// muxer の出力は `default_base_is_moof = true` かつ `base_data_offset` なしで、`trun` の `data_offset` は
/// `moof` の先頭からの相対値である。書き換えで `moof` のサイズが変わると `mdat` の位置もずれるため、
/// サイズの差を各 `trun` の `data_offset` に足してサンプルデータを指す位置を保つ
fn rewrite_media_segment_moof(media_segment: &[u8], f: impl FnOnce(&mut MoofBox)) -> Vec<u8> {
    let (mut moof_box, moof_box_size) =
        MoofBox::decode(media_segment).expect("media セグメントからの moof デコードに失敗した");
    f(&mut moof_box);

    // `data_offset` の補正は、書き換えた後のすべての `trun` の基準が `moof` の先頭であることを前提にしている
    for traf_box in &moof_box.traf_boxes {
        assert!(
            traf_box.tfhd_box.default_base_is_moof,
            "書き換えた後の traf は default_base_is_moof = true である"
        );
        assert_eq!(
            traf_box.tfhd_box.base_data_offset, None,
            "書き換えた後の traf は base_data_offset を明示しない"
        );
    }

    let rewritten_moof_size = moof_box
        .encode_to_vec()
        .expect("media セグメント書き換え中の moof エンコードに失敗した")
        .len();
    let size_delta = i32::try_from(rewritten_moof_size as i64 - moof_box_size as i64)
        .expect("moof のサイズの差は i32 に収まる");
    for traf_box in &mut moof_box.traf_boxes {
        for trun_box in &mut traf_box.trun_boxes {
            let data_offset = trun_box
                .data_offset
                .expect("muxer は trun に data_offset を書く");
            trun_box.data_offset = Some(
                data_offset
                    .checked_add(size_delta)
                    .expect("補正した data_offset は i32 に収まる"),
            );
        }
    }

    let mut rewritten = moof_box
        .encode_to_vec()
        .expect("media セグメント書き換え中の moof エンコードに失敗した");
    // `data_offset` の値だけを変えるので `moof` のサイズは変わらない
    assert_eq!(
        rewritten.len(),
        rewritten_moof_size,
        "data_offset の補正で moof のサイズが変わった"
    );
    rewritten.extend_from_slice(&media_segment[moof_box_size..]);
    rewritten
}

/// メディアセグメントの `trun` に `first_sample_flags` を追加して両方のフラグを立てる
///
/// `TrunBox::encode` は `first_sample_flags` とサンプルごとの `flags` の同時指定を拒否するため、
/// 両方のフラグを持つ `trun` は型付きの `TrunBox` で encode せず、`TrafBox::unknown_boxes` に
/// 生の `trun` を入れて `moof` を組み立てる。
/// `trun` のサイズが 4 バイト増える分だけ `data_offset` を進め、サンプルデータを指す位置を保つ。
fn rewrite_media_segment_moof_with_raw_trun_first_sample_flags(
    media_segment: &[u8],
    first_sample_flags: u32,
) -> Vec<u8> {
    let (mut moof_box, moof_box_size) =
        MoofBox::decode(media_segment).expect("media セグメントからの moof デコードに失敗した");
    assert_eq!(
        moof_box.traf_boxes.len(),
        1,
        "1 トラック 1 traf のメディアセグメントを期待した"
    );
    let traf_box = &mut moof_box.traf_boxes[0];
    assert!(
        traf_box.tfhd_box.default_base_is_moof,
        "書き換える traf は default_base_is_moof = true である"
    );
    assert_eq!(
        traf_box.tfhd_box.base_data_offset, None,
        "書き換える traf は base_data_offset を明示しない"
    );
    assert!(
        traf_box.unknown_boxes.is_empty(),
        "書き換える traf に未知の子ボックスがあってはならない"
    );
    assert_eq!(
        traf_box.trun_boxes.len(),
        1,
        "1 トラック 1 trun のメディアセグメントを期待した"
    );
    let trun_box = traf_box.trun_boxes.remove(0);
    assert!(
        trun_box.first_sample_flags.is_none(),
        "書き換える trun には first_sample_flags がない"
    );
    let TrunSamples::PerSample(columns) = &trun_box.samples else {
        panic!("書き換える trun はサンプルごとの値を持つ");
    };
    assert!(
        columns.iter().all(|sample| sample.flags.is_some()),
        "書き換える trun の全サンプルに flags がある"
    );
    assert!(
        trun_box.data_offset.is_some(),
        "muxer は trun に data_offset を書く"
    );
    let trun_bytes = trun_box
        .encode_to_vec()
        .expect("first_sample_flags のない trun のエンコードに失敗した");

    // 通常ヘッダー 8 バイトを除いた FullBox のペイロードを扱う
    let mut payload = trun_bytes[8..].to_vec();
    // FullBox ヘッダーは version 1 バイト + flags 3 バイト
    let flags = u32::from_be_bytes([0, payload[1], payload[2], payload[3]])
        | TrunBox::FLAG_FIRST_SAMPLE_FLAGS_PRESENT;
    payload[1] = u8::try_from((flags >> 16) & 0xFF).expect("flags の上位バイトは u8 に収まる");
    payload[2] = u8::try_from((flags >> 8) & 0xFF).expect("flags の中央バイトは u8 に収まる");
    payload[3] = u8::try_from(flags & 0xFF).expect("flags の下位バイトは u8 に収まる");

    // sample_count の後ろにある data_offset を 4 バイト増えた trun の分だけ進める
    let data_offset =
        i32::from_be_bytes(payload[8..12].try_into().expect("data_offset は 4 バイト"));
    let data_offset = data_offset
        .checked_add(4)
        .expect("data_offset に 4 を足しても i32 に収まる");
    payload[8..12].copy_from_slice(&data_offset.to_be_bytes());
    // sample_count と data_offset の後ろに first_sample_flags を挿入する
    payload.splice(12..12, first_sample_flags.to_be_bytes());

    let trun_size = u32::try_from(8 + payload.len()).expect("trun のサイズは u32 に収まる");
    traf_box.unknown_boxes.push(UnknownBox {
        box_type: TrunBox::TYPE,
        box_size: BoxSize::U32(trun_size),
        payload,
    });

    let mut rewritten = moof_box
        .encode_to_vec()
        .expect("生の trun を含む moof のエンコードに失敗した");
    assert_eq!(
        rewritten.len(),
        moof_box_size + 4,
        "trun に first_sample_flags を追加した分だけ moof が伸びる"
    );
    rewritten.extend_from_slice(&media_segment[moof_box_size..]);
    rewritten
}

/// 1 サンプルのメディアセグメントを指定個数組み立て、init セグメントと各セグメントを返す
///
/// 各セグメントは duration 3000 の映像サンプル 1 個を含み、payload は 16 バイトの 0 とする。
fn build_media_segments(count: usize) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let sample = create_video_sample(16);
    let mut segments = Vec::with_capacity(count);
    for _ in 0..count {
        let mut segment = muxer
            .create_media_segment_metadata(std::slice::from_ref(&sample))
            .expect("メディアセグメントの作成に失敗した");
        segment.extend_from_slice(&[0u8; 16]);
        segments.push(segment);
    }
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");
    (init_segment, segments)
}

/// 指定した duration の映像サンプルを持つメディアセグメントと init セグメントを返す
///
/// 各サンプルの payload は 16 バイトの 0 とし、data_offset は先頭から連続させる。
fn build_video_segment_with_durations(durations: &[u32]) -> (Vec<u8>, Vec<u8>) {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut samples = Vec::with_capacity(durations.len());
    for (index, &duration) in durations.iter().enumerate() {
        let mut sample = create_video_sample(16);
        sample.duration = duration;
        sample.data_offset = (index * 16) as u64;
        samples.push(sample);
    }
    let mut segment = muxer
        .create_media_segment_metadata(&samples)
        .expect("メディアセグメントの作成に失敗した");
    segment.extend_from_slice(&vec![0u8; 16 * durations.len()]);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");
    (init_segment, segment)
}

/// 映像と音声の 2 トラックを持つメディアセグメントを指定個数組み立て、init セグメントと各セグメントを返す
///
/// 各セグメントは映像 1 サンプル（duration 3000）と音声 1 サンプル（duration 1000）を持ち、
/// payload は 32 バイトの 0 とする。
fn build_video_and_audio_segments(count: usize) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let video_sample = create_video_sample(16);
    let audio_sample = create_audio_sample(16, 16);
    let mut segments = Vec::with_capacity(count);
    for _ in 0..count {
        let mut segment = muxer
            .create_media_segment_metadata(&[video_sample.clone(), audio_sample.clone()])
            .expect("メディアセグメントの作成に失敗した");
        segment.extend_from_slice(&[0u8; 32]);
        segments.push(segment);
    }
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");
    (init_segment, segments)
}

/// メディアセグメントの `tfdt` を指定した値に書き換える。`None` なら `tfdt` を削除する
///
/// 1 トラック 1 `traf` の muxer 出力を前提にする。
fn rewrite_tfdt(media_segment: &[u8], tfdt: Option<u64>) -> Vec<u8> {
    rewrite_media_segment_moof(media_segment, |moof_box| {
        assert_eq!(
            moof_box.traf_boxes.len(),
            1,
            "1 トラックのメディアセグメントを期待した"
        );
        let traf_box = &mut moof_box.traf_boxes[0];
        match tfdt {
            Some(value) => {
                traf_box
                    .tfdt_box
                    .as_mut()
                    .expect("muxer は traf に tfdt を出力する")
                    .base_media_decode_time = value;
            }
            None => {
                traf_box.tfdt_box = None;
            }
        }
    })
}

/// muxer が出力した 2 サンプルの `moof` を、同じトラックの 2 つの `traf` に分ける
///
/// 1 つ目の `traf` に 1 サンプル目、2 つ目の `traf` に 2 サンプル目を入れ、2 つ目の `tfdt` を
/// 削除する。2 つ目の `trun.data_offset` は 1 サンプル目のサイズだけ進める。
fn split_trun_into_two_trafs_without_second_tfdt(moof_box: &mut MoofBox, first_tfdt: u64) {
    assert_eq!(
        moof_box.traf_boxes.len(),
        1,
        "muxer 出力の traf が 1 つでない"
    );
    let mut first_traf_box = moof_box.traf_boxes.remove(0);
    assert_eq!(
        first_traf_box.trun_boxes.len(),
        1,
        "muxer 出力の trun が 1 つでない"
    );
    let mut second_traf_box = first_traf_box.clone();
    let (first_sample_size, first_samples, second_samples) =
        match &first_traf_box.trun_boxes[0].samples {
            TrunSamples::PerSample(columns) => {
                assert_eq!(columns.len(), 2, "2 サンプルの trun を期待した");
                let mut rows = columns.iter();
                let first = rows.next().expect("1 サンプル目の行がある");
                let second = rows.next().expect("2 サンプル目の行がある");
                let first_sample_size = first.size.expect("muxer は trun にサンプルサイズを書く");
                (first_sample_size, vec![first], vec![second])
            }
            TrunSamples::CountOnly(_) => panic!("muxer は trun にサンプルごとの値を書く"),
        };
    first_traf_box.trun_boxes[0].samples =
        TrunSamples::try_from_rows(first_samples).expect("1 行のサンプル行は構築できる");
    second_traf_box.trun_boxes[0].samples =
        TrunSamples::try_from_rows(second_samples).expect("1 行のサンプル行は構築できる");
    let first_data_offset = first_traf_box.trun_boxes[0]
        .data_offset
        .expect("muxer は trun に data_offset を書く");
    second_traf_box.trun_boxes[0].data_offset = Some(
        i32::try_from(i64::from(first_data_offset) + i64::from(first_sample_size))
            .expect("2 つ目の traf の data_offset は i32 に収まる"),
    );
    second_traf_box.tfdt_box = None;
    first_traf_box
        .tfdt_box
        .as_mut()
        .expect("muxer は traf に tfdt を出力する")
        .base_media_decode_time = first_tfdt;
    moof_box.traf_boxes = vec![first_traf_box, second_traf_box];
}

/// 32-bit 環境で `traf` の `trun` のサンプル数合計が `usize` の上限を超える場合に
/// `InvalidData` になること
///
/// `trun` は 1 個あたり 16,777,216 サンプルまで受理されるため、256 個並べると
/// 合計が 2^32 となり、32-bit の `usize` があふれる。
#[cfg(target_pointer_width = "32")]
#[test]
fn traf_sample_count_total_overflow_is_invalid_data() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        moof_box.traf_boxes[0].trun_boxes = (0..256)
            .map(|_| TrunBox {
                data_offset: Some(0),
                first_sample_flags: None,
                samples: TrunSamples::CountOnly(16_777_216),
            })
            .collect();
    });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let error = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("traf のサンプル数合計が usize を超える入力を受理してしまった");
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
    assert!(
        error
            .to_string()
            .contains("traf sample count total overflow"),
        "エラー理由が合計のオーバーフローではない (error={error})"
    );
}

/// 32 ビットの size=0 のボックス（入力の末尾まで続く）を組み立てる
fn build_variable_size_box(box_type: &[u8; 4], payload_len: usize) -> Vec<u8> {
    let mut box_bytes = Vec::new();
    box_bytes.extend_from_slice(&0u32.to_be_bytes());
    box_bytes.extend_from_slice(box_type);
    box_bytes.extend_from_slice(&vec![0u8; payload_len]);
    box_bytes
}

/// size=1 + largesize=0 のボックスを組み立てる
fn build_large_variable_size_box(box_type: &[u8; 4]) -> Vec<u8> {
    let mut box_bytes = Vec::new();
    box_bytes.extend_from_slice(&1u32.to_be_bytes());
    box_bytes.extend_from_slice(box_type);
    box_bytes.extend_from_slice(&0u64.to_be_bytes());
    box_bytes
}

/// 正当な init を 2 回 `handle_init_segment` すると `InvalidState` になること
#[test]
fn invalid_state_double_init() {
    let (init_segment, _media_segment) = build_init_and_media_segments();
    let mut demuxer = Fmp4SegmentDemuxer::new();

    demuxer
        .handle_init_segment(&init_segment)
        .expect("1 回目の handle_init_segment に失敗した");

    let result = demuxer.handle_init_segment(&init_segment);
    assert!(
        matches!(result, Err(DemuxError::InvalidState(_))),
        "二重 init では InvalidState を期待したが {:?} だった",
        result
    );
}

/// init 前に `tracks` を呼ぶと `InvalidState` になること
#[test]
fn invalid_state_tracks_before_init() {
    let demuxer = Fmp4SegmentDemuxer::new();
    let result = demuxer.tracks();
    assert!(
        matches!(result, Err(DemuxError::InvalidState(_))),
        "init 前の tracks では InvalidState を期待したが {:?} だった",
        result
    );
}

/// init 前に正当なメディアセグメントを渡すと `InvalidState` になること
#[test]
fn invalid_state_media_before_init() {
    let (_init_segment, media_segment) = build_init_and_media_segments();
    let mut demuxer = Fmp4SegmentDemuxer::new();

    let result = demuxer.handle_media_segment(&media_segment);
    assert!(
        matches!(result, Err(DemuxError::InvalidState(_))),
        "init 前の handle_media_segment では InvalidState を期待したが {:?} だった",
        result
    );
}

/// `init_segment` で初期化した新しい demuxer に `data` を `handle_media_segment` で渡し、`DecodeError` の中身を返す
///
/// 成功した場合や `DecodeError` 以外のエラーになった場合は、テスト失敗としてパニックする
fn expect_media_segment_decode_error(init_segment: &[u8], data: &[u8]) -> Error {
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(init_segment)
        .expect("handle_init_segment に失敗した");

    match demuxer.handle_media_segment(data) {
        Err(DemuxError::DecodeError(error)) => error,
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
}

/// 空のデータを渡すと `InvalidInput` の `DecodeError` になること
///
/// 空のデータは、呼び出し側がセグメントを渡し損ねたものとして `InvalidInput` にする。
/// 中身はあるのに `moof` が見つからない壊れたセグメント（`InvalidData`）とは区別する
#[test]
fn decode_error_empty_media_segment() {
    let (init_segment, _media_segment) = build_init_and_media_segments();

    let error = expect_media_segment_decode_error(&init_segment, &[]);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidInput,
        "空のデータでは InvalidInput を期待した"
    );
    assert_eq!(
        error.reason, "empty media segment",
        "空のデータ専用のエラー理由を期待した"
    );
}

/// `styp` だけで `moof` がないデータを渡すと `InvalidData` の `DecodeError` になること
///
/// `moof` より前のボックスは読み飛ばすが、読み飛ばした結果として末尾に達した場合は
/// `moof` が見つからないことをエラーにする
#[test]
fn decode_error_moof_not_found_after_styp() {
    let (init_segment, _media_segment) = build_init_and_media_segments();

    // size=24 + 種別 `styp` + major_brand + minor_version + compatible_brands (2 個)
    //
    // 先頭の `styp` は demuxer が型付きで読むため、構文的に正しいブランドを並べる。
    // DASH のメディアセグメントでよく使われる `msdh` / `msix` にしておく
    let mut styp = Vec::new();
    styp.extend_from_slice(&24u32.to_be_bytes());
    styp.extend_from_slice(b"styp");
    styp.extend_from_slice(b"msdh");
    styp.extend_from_slice(&0u32.to_be_bytes());
    styp.extend_from_slice(b"msdh");
    styp.extend_from_slice(b"msix");

    let error = expect_media_segment_decode_error(&init_segment, &styp);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "moof がないデータでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "moof box not found in media segment",
        "moof が見つからないことを示すエラー理由を期待した"
    );
}

/// `sidx` だけで `moof` がないデータを渡すと、`styp` だけの場合と同じ `InvalidData` の `DecodeError` になること
///
/// `sidx` もほかのボックスと同じく読み飛ばす対象であり、`sidx` を特別扱いしないことを確認する
#[test]
fn decode_error_moof_not_found_after_sidx() {
    // muxer が生成する `sidx` 付きメディアセグメントから、先頭の `sidx` だけを切り出す
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    // payload 長はこのテストの検証内容には無関係の任意値。payload 自体は付けない
    let media_segment_metadata = muxer
        .create_media_segment_metadata_with_sidx(&[create_video_sample(16)])
        .expect("sidx 付き media セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");
    let (_sidx_box, sidx_size) =
        SidxBox::decode(&media_segment_metadata).expect("先頭の sidx のデコードに失敗した");

    let error =
        expect_media_segment_decode_error(&init_segment, &media_segment_metadata[..sidx_size]);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "sidx だけのデータでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "moof box not found in media segment",
        "moof が見つからないことを示すエラー理由を期待した"
    );
}

/// `moof` より前のボックスの宣言サイズが入力の末尾を超えると、`moof` が見つからない `InvalidData` の `DecodeError` になること
///
/// 宣言サイズで読み飛ばした先の位置は、入力の末尾をちょうど指すとは限らず、末尾を超えることがある。
/// 位置が末尾と一致する場合だけを判定する誤りがあると、範囲外のスライスで panic するため、
/// 末尾を超える場合も `moof` が見つからないエラーになることを固定する
#[test]
fn decode_error_box_exceeds_media_segment() {
    let (init_segment, _media_segment) = build_init_and_media_segments();

    // size=100 を宣言した `styp` ボックスのヘッダーの後ろに 16 バイトだけ置く（合計 24 バイト）
    let mut data = Vec::new();
    data.extend_from_slice(&100u32.to_be_bytes());
    data.extend_from_slice(b"styp");
    data.extend_from_slice(&[0u8; 16]);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "宣言サイズが入力を超えるボックスでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "moof box not found in media segment",
        "moof が見つからないことを示すエラー理由を期待した"
    );
}

/// `moof` より前に 32 ビットの size=0 のボックスがあると `InvalidData` の `DecodeError` になること
///
/// size=0 のボックスは入力の末尾まで続くことを意味し、その後ろに `moof` は存在し得ない。
/// 後ろに `moof` + `mdat` のバイト列が続いていても、仕様上はそれもこのボックスの中身にあたるため、
/// `moof` としては扱わずエラーにする
#[test]
fn decode_error_size_zero_box_before_moof() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // size=0 の `free` ボックスのヘッダーだけを正当なメディアセグメントの前に置く
    let mut data = build_variable_size_box(b"free", 0);
    data.extend_from_slice(&media_segment);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "moof より前の size=0 のボックスでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "found box with size=0 before moof in media segment",
        "moof より前の size=0 のボックスを示すエラー理由を期待した"
    );
}

/// `moof` より前に size=1 + largesize=0 のボックスがあると、32 ビットの size=0 と同じエラーになること
///
/// largesize=0 は仕様上の意味が定められておらず、読み飛ばし先を決められない。
/// ボックスサイズとしては 32 ビットの size=0 と同じく 0 になるため、同じエラーにする
#[test]
fn decode_error_large_size_zero_box_before_moof() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // size=1 + 種別 `free` + largesize=0 のヘッダーだけを正当なメディアセグメントの前に置く
    let mut data = build_large_variable_size_box(b"free");
    data.extend_from_slice(&media_segment);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "moof より前の largesize=0 のボックスでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "found box with size=0 before moof in media segment",
        "moof より前の size=0 のボックスを示すエラー理由を期待した"
    );
}

/// `moof` より前のボックスの largesize が大きすぎて次のボックスの位置を計算できないと、
/// `InvalidData` の `DecodeError` になること
///
/// 64 ビット環境では位置の加算がオーバーフローし、32 ビット環境ではボックスサイズを `usize` に変換できない。
/// どちらも次のボックスを読めないため、同じ種別のエラーにする。
///
/// largesize を 32 ビットに切り詰めるような誤りがあった場合も、エラー理由の違いで検出できる。
/// 64 ビット環境では位置の加算がオーバーフローせずに `moof` が見つからないエラーになり、
/// 32 ビット環境では `usize` への変換を通過して位置の加算がオーバーフローするためである
#[test]
fn decode_error_box_offset_overflow_before_moof() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // 8 バイトの `free` ボックスの後ろに、largesize=u64::MAX の `free` ボックスのヘッダーを置く。
    // 64 ビット環境では、先頭の `free` がないと位置が 0 のまま u64::MAX を足すことになり、オーバーフローしない
    let mut data = Vec::new();
    data.extend_from_slice(&8u32.to_be_bytes());
    data.extend_from_slice(b"free");
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(b"free");
    data.extend_from_slice(&u64::MAX.to_be_bytes());
    data.extend_from_slice(&media_segment);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "位置を計算できないボックスでは InvalidData を期待した"
    );
    let expected_reason = if cfg!(target_pointer_width = "64") {
        "box offset overflow in media segment"
    } else {
        "box size exceeds usize::MAX"
    };
    assert_eq!(
        error.reason, expected_reason,
        "位置を計算できないことを示すエラー理由を期待した"
    );
}

/// `moof` より前のボックスを読み飛ばした後ろで、次のボックスのヘッダーが途中で切れていると、
/// `InsufficientBuffer` の `DecodeError` になること
///
/// ボックスヘッダーを読むのに足りないバイト列は、`BoxHeader` のデコードエラーをそのまま返す。
/// `handle_init_segment` の読み飛ばしや `moof` / `mdat` の解析でも同じ扱いであり、
/// ここだけ別の種別に変換しない
#[test]
fn decode_error_truncated_box_header_after_skipped_box() {
    let (init_segment, _media_segment) = build_init_and_media_segments();

    // 8 バイトの `styp` ボックス（ヘッダーだけ）の後ろに、ボックスヘッダーの最小サイズ（8 バイト）に
    // 満たない 4 バイトだけを置く
    let mut data = Vec::new();
    data.extend_from_slice(&8u32.to_be_bytes());
    data.extend_from_slice(b"styp");
    data.extend_from_slice(&[0u8; 4]);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InsufficientBuffer,
        "ヘッダーが途中で切れているデータでは InsufficientBuffer を期待した"
    );
}

/// `mdat` より先に `moof` が出ると `InvalidData` の `DecodeError` になること
///
/// 1 回の呼び出しで処理できるのは `moof` + `mdat` 1 組だけであり、
/// `moof` の後ろに別の `moof` があってもその中身は解析しない
#[test]
fn decode_error_moof_before_mdat() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let (moof_bytes, _mdat_bytes) = split_moof(&media_segment);

    // `moof` の後ろに、もう 1 組の `moof` + `mdat` を置く
    let mut data = Vec::new();
    data.extend_from_slice(moof_bytes);
    data.extend_from_slice(&media_segment);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "mdat より先に moof が出るデータでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "expected mdat box after moof but got BoxType(\"moof\")",
        "mdat の代わりに moof が出たことを示すエラー理由を期待した"
    );
}

/// `moof` と `mdat` の間のボックスの largesize が大きすぎて次のボックスの位置を計算できないと、
/// `InvalidData` の `DecodeError` になること
///
/// 64 ビット環境では位置の加算がオーバーフローし、32 ビット環境ではボックスサイズを `usize` に変換できない。
/// どちらも次のボックスを読めないため、同じ種別のエラーにする。
///
/// largesize を 32 ビットに切り詰めるような誤りがあった場合も、エラー理由の違いで検出できる
#[test]
fn decode_error_box_offset_overflow_between_moof_and_mdat() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let (moof_bytes, mdat_bytes) = split_moof(&media_segment);

    // size=1 + 種別 `free` + largesize=u64::MAX のヘッダーを `moof` と `mdat` の間に置く
    let mut data = Vec::new();
    data.extend_from_slice(moof_bytes);
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(b"free");
    data.extend_from_slice(&u64::MAX.to_be_bytes());
    data.extend_from_slice(mdat_bytes);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "位置を計算できないボックスでは InvalidData を期待した"
    );
    let expected_reason = if cfg!(target_pointer_width = "64") {
        "box offset overflow in media segment"
    } else {
        "box size exceeds usize::MAX"
    };
    assert_eq!(
        error.reason, expected_reason,
        "位置を計算できないことを示すエラー理由を期待した"
    );
}

/// `mdat` の後ろのボックスの largesize が大きすぎて次のボックスの位置を計算できないと、
/// `InvalidData` の `DecodeError` になること
#[test]
fn decode_error_box_offset_overflow_after_mdat() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // size=1 + 種別 `free` + largesize=u64::MAX のヘッダーを `mdat` の後ろに置く
    let mut data = media_segment;
    data.extend_from_slice(&1u32.to_be_bytes());
    data.extend_from_slice(b"free");
    data.extend_from_slice(&u64::MAX.to_be_bytes());

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "位置を計算できないボックスでは InvalidData を期待した"
    );
    let expected_reason = if cfg!(target_pointer_width = "64") {
        "box offset overflow in media segment"
    } else {
        "box size exceeds usize::MAX"
    };
    assert_eq!(
        error.reason, expected_reason,
        "位置を計算できないことを示すエラー理由を期待した"
    );
}

/// `moof` の後ろのボックスの宣言サイズが入力の末尾を超えると、`mdat` が見つからない `InvalidData` の `DecodeError` になること
///
/// 宣言サイズで読み飛ばした先の位置は、入力の末尾をちょうど指すとは限らず、末尾を超えることがある。
/// 位置が末尾と一致する場合だけを判定する誤りがあると、範囲外のスライスで panic する
#[test]
fn decode_error_box_after_moof_exceeds_media_segment() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let (moof_bytes, _mdat_bytes) = split_moof(&media_segment);

    // `moof` の直後に、size=100 を宣言した `free` ボックスのヘッダーと 8 バイトだけ置く
    let mut data = Vec::new();
    data.extend_from_slice(moof_bytes);
    data.extend_from_slice(&100u32.to_be_bytes());
    data.extend_from_slice(b"free");
    data.extend_from_slice(&[0u8; 8]);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "宣言サイズが入力を超えるボックスでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "mdat box not found after moof",
        "mdat が見つからないことを示すエラー理由を期待した"
    );
}

/// `moof` と `mdat` の間に 32 ビットの size=0 のボックスがあると `InvalidData` の `DecodeError` になること
///
/// size=0 のボックスは入力の末尾まで続くことを意味し、その後ろに `mdat` は存在し得ない。
/// `moof` より前の size=0 のボックスと同じ理由でエラーにする
#[test]
fn decode_error_size_zero_box_between_moof_and_mdat() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let (moof_bytes, mdat_bytes) = split_moof(&media_segment);

    let mut data = Vec::new();
    data.extend_from_slice(moof_bytes);
    data.extend_from_slice(&build_variable_size_box(b"free", 4));
    data.extend_from_slice(mdat_bytes);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "moof と mdat の間の size=0 のボックスでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "found box with size=0 between moof and mdat in media segment",
        "moof と mdat の間の size=0 のボックスを示すエラー理由を期待した"
    );
}

/// `moof` と `mdat` の間に size=1 + largesize=0 のボックスがあると、32 ビットの size=0 と同じエラーになること
#[test]
fn decode_error_large_size_zero_box_between_moof_and_mdat() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let (moof_bytes, mdat_bytes) = split_moof(&media_segment);

    let mut data = Vec::new();
    data.extend_from_slice(moof_bytes);
    data.extend_from_slice(&build_large_variable_size_box(b"free"));
    data.extend_from_slice(mdat_bytes);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "moof と mdat の間の largesize=0 のボックスでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "found box with size=0 between moof and mdat in media segment",
        "moof と mdat の間の size=0 のボックスを示すエラー理由を期待した"
    );
}

/// `mdat` の後ろに size=1 + largesize=0 のボックスがあると `InvalidData` の `DecodeError` になること
///
/// largesize=0 は仕様上の意味が定められておらず、読み飛ばし先を決められない
#[test]
fn decode_error_large_size_zero_box_after_mdat() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    let mut data = media_segment;
    data.extend_from_slice(&build_large_variable_size_box(b"free"));

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "mdat の後ろの largesize=0 のボックスでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "found box with size=0 after mdat in media segment",
        "mdat の後ろの size=0 のボックスを示すエラー理由を期待した"
    );
}

/// `mdat` の後ろのボックスの宣言サイズが入力の末尾を超えると `InvalidData` の `DecodeError` になること
///
/// 宣言サイズで読み飛ばした先の位置は、入力の末尾をちょうど指すとは限らず、末尾を超えることがある。
/// 位置が末尾と一致する場合だけを判定する誤りがあると、範囲外のスライスで panic する
#[test]
fn decode_error_box_after_mdat_exceeds_media_segment() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // size=100 を宣言した `free` ボックスのヘッダーの後ろに 8 バイトだけ置く（合計 16 バイト）
    let mut data = media_segment;
    data.extend_from_slice(&100u32.to_be_bytes());
    data.extend_from_slice(b"free");
    data.extend_from_slice(&[0u8; 8]);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "宣言サイズが入力を超えるボックスでは InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "box after mdat exceeds media segment boundary",
        "mdat の後ろのボックスが入力を超えることを示すエラー理由を期待した"
    );
}

/// `mdat` の後ろにボックスヘッダーに満たない端数があると `InsufficientBuffer` の `DecodeError` になること
///
/// `moof` より前や `moof` と `mdat` の間の読み飛ばしと同じく、
/// `BoxHeader` のデコードエラーをそのまま返す
#[test]
fn decode_error_trailing_bytes_after_mdat() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // ボックスヘッダーの最小サイズ（8 バイト）に満たない 4 バイトだけを置く
    let mut data = media_segment;
    data.extend_from_slice(&[0u8; 4]);

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InsufficientBuffer,
        "端数があるデータでは InsufficientBuffer を期待した"
    );
}

/// 読み飛ばすトラックのサンプル 1 個分のデータのサイズ
///
/// 読み飛ばすトラックの `trex` または `tfhd` の既定のサンプルサイズと揃える
const SKIPPED_SAMPLE_SIZE: u32 = 8;

/// 対応しているトラックのサンプルの payload のサイズ
const TRACK_SAMPLE_SIZE: usize = 8;

/// 32 ビットの `mdat` のヘッダーのサイズ
const MDAT_HEADER_SIZE: usize = 8;

/// 読み飛ばすトラックの各 `trun` のサンプルの持ち方
#[derive(Debug, Clone, Copy)]
enum SkippedRun {
    /// サイズを書かないサンプル行を 1 つ持つ（尺とフラグは書く）
    OneRowWithoutSize,
    /// サンプルごとのフィールドを持たない、件数だけの形式
    CountOnly(u32),
}

impl SkippedRun {
    /// この `trun` 1 つに含まれるサンプル数
    fn sample_count(self) -> usize {
        match self {
            Self::OneRowWithoutSize => 1,
            Self::CountOnly(sample_count) => sample_count as usize,
        }
    }
}

/// 読み飛ばすトラックの `traf` を含む init セグメントとメディアセグメントを組み立てる
///
/// 読み飛ばすトラックは track_id を 2、ハンドラー種別を `meta` にしたトラックで、`moof` の先頭の `traf` に置く。
/// そのサンプルサイズは `tfhd` の `default_sample_size`（`tfhd_default_sample_size`）と
/// `trex` の `default_sample_size`（`trex_default_sample_size`）のどちらかから決め、`trun` には書かない。
/// `trex_default_sample_size` が `None` の場合は、読み飛ばすトラックの `trex` を init セグメントに置かない。
/// 両方とも `None` の場合はサンプルサイズを決められない入力になる。
///
/// 対応しているトラック（track_id は 1）のサンプルは、読み飛ばすトラックのデータの直後に置く。
/// すべての `traf` の `tfhd` を `default_base_is_moof = false` にしてあるため、
/// 対応しているトラックの基準位置は読み飛ばすトラックのデータ末尾になる。
///
/// `skipped_run_count` は読み飛ばすトラックの `traf` の `trun` の数で、各 `trun` のサンプルの持ち方は
/// `skipped_run` で決める。`skipped_run_count` が 1 より大きい場合は 2 つ目以降の `data_offset` を省く
/// （直前の `trun` のデータ末尾から始まる）。`mdat` の payload には、読み飛ばすトラックのデータが
/// `skipped_run_count` × `skipped_run` のサンプル数の分だけ入る
///
/// 戻り値は (init セグメント, メディアセグメント, 書き換えた `moof` のサイズ)
fn build_skipped_track_segment(
    tfhd_default_sample_size: Option<u32>,
    trex_default_sample_size: Option<u32>,
    skipped_run_count: usize,
    skipped_run: SkippedRun,
) -> (Vec<u8>, Vec<u8>, usize) {
    let payload = [0u8; TRACK_SAMPLE_SIZE];
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut media_segment = muxer
        .create_media_segment_metadata(&[create_video_sample(payload.len())])
        .expect("media セグメントの作成に失敗した");
    media_segment.extend_from_slice(&payload);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");

    // 読み飛ばすトラックと、必要ならその `trex` を足す
    let init_segment = rewrite_init_segment(&init_segment, |moov_box| {
        let mut trak = moov_box.trak_boxes[0].clone();
        trak.tkhd_box.track_id = 2;
        trak.mdia_box.hdlr_box.handler_type = *b"meta";
        moov_box.trak_boxes.push(trak);

        let mvex_box = moov_box.mvex_box.as_mut().expect("mvex を含む");
        // muxer は `trex` の既定のサンプルサイズに 0 を書く。
        // 読み飛ばすトラックの計算にこの値が使われていないことを確かめられるようにする
        assert_eq!(
            mvex_box.trex_boxes[0].default_sample_size, 0,
            "muxer は trex の既定のサンプルサイズに 0 を書く"
        );
        if let Some(default_sample_size) = trex_default_sample_size {
            let mut trex_box = mvex_box.trex_boxes[0].clone();
            trex_box.track_id = 2;
            trex_box.default_sample_size = default_sample_size;
            mvex_box.trex_boxes.push(trex_box);
        }
    });

    // メディアセグメントの先頭に、読み飛ばすトラックの `traf` を足す
    let (mut moof_box, original_moof_size) =
        MoofBox::decode(&media_segment).expect("media セグメントからの moof デコードに失敗した");
    moof_box.traf_boxes[0].tfhd_box.default_base_is_moof = false;
    let mut skipped_traf_box = moof_box.traf_boxes[0].clone();
    skipped_traf_box.tfhd_box.track_id = 2;
    skipped_traf_box.tfhd_box.default_sample_size = tfhd_default_sample_size;
    // 読み飛ばすトラックに、`skipped_run` で決めた `trun` を `skipped_run_count` 個並べる。
    // 2 つ目以降は `data_offset` を省く（`moof` のサイズが確定してから最初の `trun` にだけ設定する）
    let base_trun_box = skipped_traf_box.trun_boxes[0].clone();
    skipped_traf_box.trun_boxes = (0..skipped_run_count)
        .map(|index| {
            let mut trun_box = base_trun_box.clone();
            trun_box.samples = match skipped_run {
                SkippedRun::OneRowWithoutSize => {
                    let TrunSamples::PerSample(columns) = &base_trun_box.samples else {
                        panic!("muxer は trun にサンプルごとの値を書く");
                    };
                    let mut sample = columns
                        .iter()
                        .next()
                        .expect("muxer は trun にサンプル行を書く");
                    sample.size = None;
                    TrunSamples::try_from_rows(vec![sample]).expect("1 行のサンプル行は構築できる")
                }
                SkippedRun::CountOnly(sample_count) => TrunSamples::CountOnly(sample_count),
            };
            // 最初の `trun` は `moof` のサイズが確定してから値を入れる。
            // フィールドの有無で `moof` のサイズが変わらないよう、ここでは仮の値を入れておく
            trun_box.data_offset = (index == 0).then_some(0);
            trun_box
        })
        .collect();
    moof_box.traf_boxes.insert(0, skipped_traf_box);

    // `trun` の `data_offset` は `moof` のサイズで決まるため、いったん符号化してサイズを確定させる。
    // 最初の `trun` には仮の値が入っており、値を入れ替えても `moof` のサイズは変わらない
    let moof_size = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した")
        .len();
    // 読み飛ばすトラックのデータは `mdat` の payload の先頭にある。
    // 2 つ目以降の `trun` の `data_offset` は省いたままにする
    moof_box.traf_boxes[0].trun_boxes[0].data_offset =
        Some(i32::try_from(moof_size + MDAT_HEADER_SIZE).expect("i32 に収まる"));
    // 対応しているトラックのサンプルは、読み飛ばすトラックのデータの直後にある
    moof_box.traf_boxes[1].trun_boxes[0].data_offset = Some(0);

    // `mdat` の payload の先頭に、読み飛ばすトラックのデータを挿し込む
    let skipped_data_size =
        SKIPPED_SAMPLE_SIZE as usize * skipped_run_count * skipped_run.sample_count();
    let mut mdat = media_segment[original_moof_size..].to_vec();
    let mdat_size = u32::from_be_bytes(mdat[0..4].try_into().expect("mdat のサイズは 4 バイト"));
    mdat[0..4].copy_from_slice(
        &(mdat_size + u32::try_from(skipped_data_size).expect("u32 に収まる")).to_be_bytes(),
    );
    mdat.splice(
        MDAT_HEADER_SIZE..MDAT_HEADER_SIZE,
        vec![0u8; skipped_data_size],
    );

    let mut rewritten = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    assert_eq!(
        rewritten.len(),
        moof_size,
        "data_offset の設定で moof のサイズは変わらない"
    );
    rewritten.extend_from_slice(&mdat);
    (init_segment, rewritten, moof_size)
}

/// [`build_skipped_track_segment`] が作る入力で、対応しているトラックのサンプルがある位置
///
/// `mdat` の payload の先頭に読み飛ばすトラックのデータ（`skipped_sample_count` 個分）があり、
/// その直後に対応しているトラックのサンプルがある
fn expected_sample_data_offset(moof_size: usize, skipped_sample_count: usize) -> u64 {
    u64::try_from(
        moof_size + MDAT_HEADER_SIZE + SKIPPED_SAMPLE_SIZE as usize * skipped_sample_count,
    )
    .expect("u64 に収まる")
}

/// `moov` に存在しない track_id の `traf` を含むメディアセグメントは `InvalidData` の `DecodeError` になること
///
/// 初期化セグメントで読み飛ばすトラックは track_id を記録しているが、`moov` に存在しない track_id は
/// 読み飛ばす対象でもないため、これまでどおりエラーにする
#[test]
fn decode_error_unknown_track_id_in_media_segment() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // `moov` に存在しない track_id に書き換える（muxer は track_id を 1 から採番する）
    let data = rewrite_media_segment_moof(&media_segment, |moof_box| {
        moof_box.traf_boxes[0].tfhd_box.track_id = 2;
    });

    let error = expect_media_segment_decode_error(&init_segment, &data);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "存在しない track_id の traf では InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "unknown track_id in media segment: 2",
        "存在しない track_id を示すエラー理由を期待した"
    );
}

/// 読み飛ばすトラックの `traf` で `trex` の既定値が要るのに `trex` がないと `InvalidData` の `DecodeError` になること
///
/// 読み飛ばすトラックの `traf` はサンプルを返さないが、`default_base_is_moof` の値によらずデータ末尾を計算する
/// （`false` の場合は次の `traf` の基準位置になる）。サンプルサイズを `trun` と `tfhd` の
/// どちらからも決められない場合は `trex` の既定値が要る。
/// サイズを書かないサンプル行を持つ `trun` と、1 件以上の `TrunSamples::CountOnly` の `trun` の両方で確認する
#[test]
fn decode_error_skipped_track_without_trex() {
    for skipped_run in [SkippedRun::OneRowWithoutSize, SkippedRun::CountOnly(2)] {
        let (init_segment, data, _moof_size) =
            build_skipped_track_segment(None, None, 1, skipped_run);

        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("読み飛ばすトラックに trex がなくても init セグメントの処理は成功する");
        assert_eq!(
            demuxer.tracks().expect("tracks の取得に失敗した").len(),
            1,
            "未対応のハンドラー種別のトラックはトラック情報に登録されない"
        );

        let state_before_error = format!("{demuxer:?}");
        let result = demuxer
            .handle_media_segment(&data)
            .map(|samples| samples.len());
        let Err(DemuxError::DecodeError(error)) = &result else {
            panic!("{skipped_run:?}: DecodeError を期待したが {result:?} だった");
        };
        assert_eq!(
            error.kind,
            ErrorKind::InvalidData,
            "{skipped_run:?}: trex がない読み飛ばすトラックでは InvalidData を期待した"
        );
        assert_eq!(
            error.reason, "trex not found for skipped track_id=2",
            "{skipped_run:?}: trex がないことを示すエラー理由を期待した"
        );
        assert_eq!(
            format!("{demuxer:?}"),
            state_before_error,
            "{skipped_run:?}: エラーを返した後に内部状態が変わった"
        );
    }
}

/// 読み飛ばすトラックの `TrunSamples::CountOnly` の `trun` で、データ末尾の計算が溢れると
/// `InvalidData` の `DecodeError` になること
///
/// 読み飛ばすトラックの `tfhd` の `base_data_offset` を、既定サイズ 8 バイトのサンプル 2 個分（16 バイト）を
/// 足すとちょうど 1 バイトだけ `usize` に収まらない位置にし、`trun` の `data_offset` を省く。
/// サンプル 1 個分（8 バイト）だけなら収まるため、件数を掛けずに求める誤りも検出できる。
/// `usize` の上限から値を決めるため、32 ビット環境でも同じエラーになる。
/// 対応しているトラックの `traf` は `default_base_is_moof = true` にして、読み飛ばすトラックのデータ末尾を
/// 基準位置に使わないようにする。エラーが読み飛ばすトラックの計算からしか出ないようにするためである
#[test]
fn decode_error_skipped_track_count_only_run_data_end_overflow() {
    let skipped_run = SkippedRun::CountOnly(2);
    let (init_segment, data, _moof_size) =
        build_skipped_track_segment(Some(SKIPPED_SAMPLE_SIZE), None, 1, skipped_run);
    let (mut moof_box, original_moof_size) =
        MoofBox::decode(&data).expect("media セグメントからの moof デコードに失敗した");
    let skipped_traf_box = &mut moof_box.traf_boxes[0];
    assert_eq!(
        skipped_traf_box.tfhd_box.track_id, 2,
        "moof の先頭の traf は読み飛ばすトラックのもの"
    );
    let skipped_data_size = SKIPPED_SAMPLE_SIZE as usize * skipped_run.sample_count();
    skipped_traf_box.tfhd_box.base_data_offset =
        Some(u64::try_from(usize::MAX - (skipped_data_size - 1)).expect("usize は u64 に収まる"));
    skipped_traf_box.trun_boxes[0].data_offset = None;
    moof_box.traf_boxes[1].tfhd_box.default_base_is_moof = true;

    // 対応しているトラックのサンプルは、mdat の payload の先頭にある読み飛ばすトラックのデータの直後にある。
    // `moof` の先頭からの位置で指すため、書き換えた後の `moof` のサイズを先に確定させる
    let moof_size = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した")
        .len();
    moof_box.traf_boxes[1].trun_boxes[0].data_offset = Some(
        i32::try_from(
            moof_size
                + MDAT_HEADER_SIZE
                + SKIPPED_SAMPLE_SIZE as usize * skipped_run.sample_count(),
        )
        .expect("i32 に収まる"),
    );
    let mut rewritten = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    assert_eq!(
        rewritten.len(),
        moof_size,
        "data_offset の値の変更で moof のサイズは変わらない"
    );
    rewritten.extend_from_slice(&data[original_moof_size..]);

    let error = expect_media_segment_decode_error(&init_segment, &rewritten);
    assert_eq!(
        error.kind,
        ErrorKind::InvalidData,
        "データ末尾の計算が溢れる場合は InvalidData を期待した"
    );
    assert_eq!(
        error.reason, "sample data offset overflow",
        "データ末尾の計算が溢れたことを示すエラー理由を期待した"
    );
}

/// 読み飛ばすトラックのデータ末尾を `trex` の既定のサンプルサイズから計算すること
///
/// `default_base_is_moof = false` かつ `base_data_offset` なしの場合、2 番目以降の `traf` の基準位置は
/// 直前の `traf` のデータ末尾になる。読み飛ばすトラックのサンプルサイズが `trun` と `tfhd` の
/// どちらにもない場合は `trex` の `default_sample_size` を使う
#[test]
fn skipped_track_data_end_uses_trex_default_sample_size() {
    let (init_segment, data, moof_size) = build_skipped_track_segment(
        None,
        Some(SKIPPED_SAMPLE_SIZE),
        1,
        SkippedRun::OneRowWithoutSize,
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&data)
        .expect("media セグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        1,
        "対応しているトラックのサンプルが 1 つ返る"
    );
    assert_eq!(
        samples[0].data_offset,
        expected_sample_data_offset(moof_size, 1),
        "読み飛ばすトラックのデータ末尾の分だけ data_offset がずれる"
    );
    assert_eq!(
        samples[0].data_size, TRACK_SAMPLE_SIZE,
        "サンプルサイズは変わらない"
    );
}

/// 読み飛ばすトラックに `trex` がなくても、`tfhd` の既定のサンプルサイズからデータ末尾を計算すること
///
/// サンプルサイズは `trun`、`tfhd` の `default_sample_size`、`trex` の `default_sample_size` の順に決めるため、
/// `tfhd` に既定値があれば `trex` がなくてもエラーにならない
#[test]
fn skipped_track_data_end_uses_tfhd_default_sample_size() {
    let (init_segment, data, moof_size) = build_skipped_track_segment(
        Some(SKIPPED_SAMPLE_SIZE),
        None,
        1,
        SkippedRun::OneRowWithoutSize,
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&data)
        .expect("media セグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        1,
        "対応しているトラックのサンプルが 1 つ返る"
    );
    assert_eq!(
        samples[0].data_offset,
        expected_sample_data_offset(moof_size, 1),
        "読み飛ばすトラックのデータ末尾の分だけ data_offset がずれる"
    );
}

/// 読み飛ばすトラックの `traf` に `data_offset` のない 2 つ目の `trun` があるとき、
/// データ末尾を直前の `trun` のデータの直後から計算すること
///
/// `skipped_traf_data_end` も `handle_media_segment` と同じ規則で run の開始位置を決める。
/// 規則が古いままだと、読み飛ばす `traf` のデータ末尾が短くなり、次のトラックの基準位置がずれる
#[test]
fn skipped_track_data_end_uses_previous_run() {
    let (init_segment, data, moof_size) = build_skipped_track_segment(
        None,
        Some(SKIPPED_SAMPLE_SIZE),
        2,
        SkippedRun::OneRowWithoutSize,
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&data)
        .expect("media セグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        1,
        "対応しているトラックのサンプルが 1 つ返る"
    );
    assert_eq!(
        samples[0].data_offset,
        expected_sample_data_offset(moof_size, 2),
        "読み飛ばすトラックの 2 つの run のデータの分だけ data_offset がずれる"
    );
}

/// 読み飛ばすトラックの `TrunSamples::CountOnly` の `trun` から、既定のサンプルサイズと件数の積で
/// データ末尾を計算すること
///
/// `TrunSamples::CountOnly` の `trun` は全サンプルが同じ既定サイズになる。ここでは `trex` の
/// `default_sample_size` を使う。`data_offset` のない 2 つ目の `trun` は、1 つ目の `trun` のデータの直後から始まる。
/// PBT のヘルパー（`rewrite_media_segment_default_base_is_moof_false`）はすべての `trun` が `data_offset` を
/// 持つことを前提にしており、`data_offset` のない 2 つ目の `trun` と `trex` の既定値の組み合わせを作れないため、
/// 固定入力で確認する
#[test]
fn skipped_track_data_end_uses_count_only_runs() {
    let skipped_run = SkippedRun::CountOnly(3);
    let (init_segment, data, moof_size) =
        build_skipped_track_segment(None, Some(SKIPPED_SAMPLE_SIZE), 2, skipped_run);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&data)
        .expect("media セグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        1,
        "対応しているトラックのサンプルが 1 つ返る"
    );
    assert_eq!(
        samples[0].data_offset,
        expected_sample_data_offset(moof_size, 2 * skipped_run.sample_count()),
        "読み飛ばすトラックのデータ（3 サンプルの trun が 2 つ）の分だけ data_offset がずれる"
    );
}

/// 読み飛ばすトラックの `TrunSamples::CountOnly(0)` の `trun` では、既定のサンプルサイズを決めないこと
///
/// データがないため既定サイズは要らない。読み飛ばすトラックに `trex` がなく、`tfhd` にも既定値がなくても
/// エラーにならず、読み飛ばすトラックのデータ末尾は `trun` のデータの開始位置になる
#[test]
fn skipped_track_count_only_run_without_samples_does_not_need_trex() {
    let (init_segment, data, moof_size) =
        build_skipped_track_segment(None, None, 1, SkippedRun::CountOnly(0));

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("読み飛ばすトラックに trex がなくても init セグメントの処理は成功する");
    let samples = demuxer
        .handle_media_segment(&data)
        .expect("件数 0 の trun だけなら trex がなくても media セグメントの処理は成功する");
    assert_eq!(
        samples.len(),
        1,
        "対応しているトラックのサンプルが 1 つ返る"
    );
    assert_eq!(
        samples[0].data_offset,
        expected_sample_data_offset(moof_size, 0),
        "読み飛ばすトラックのデータがないので、対応しているトラックのサンプルは mdat の payload の先頭にある"
    );
}

// ===== CENC (DRM) の初期化データのテスト =====

/// DRM テスト用の映像トラックの KID
const VIDEO_KID: [u8; 16] = [0x11; 16];

/// DRM テスト用の音声トラックの KID
const AUDIO_KID: [u8; 16] = [0x22; 16];

/// `frma=hev1` の `EncvBox` を持つ `SampleEntry::Encv` を組み立てる
///
/// CMSF 4.2 が要求する `schm` と `schi` / `tenc` を含める。`cens` はパターン暗号化を
/// 使うスキームなので、`tenc` はパターン暗号化パラメーターを持つ version 1 にする。
fn create_encv_sample_entry(width: u16, height: u16) -> SampleEntry {
    SampleEntry::Encv(EncvBox {
        visual: VisualSampleEntryFields {
            data_reference_index: VisualSampleEntryFields::DEFAULT_DATA_REFERENCE_INDEX,
            width,
            height,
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
            schm_box: Some(SchmBox {
                scheme_type: *b"cens",
                // 保護スキームのバージョンは任意値
                scheme_version: 0x0001_0000,
                scheme_uri: None,
            }),
            schi_box: Some(SchiBox {
                tenc_box: Some(TencBox {
                    default_is_protected: 1,
                    default_per_sample_iv_size: 16,
                    default_kid: VIDEO_KID,
                    default_constant_iv: None,
                    default_crypt_byte_block: Some(Uint::new(1)),
                    default_skip_byte_block: Some(Uint::new(9)),
                }),
                unknown_boxes: vec![],
            }),
            unknown_boxes: vec![],
        },
        unknown_boxes: vec![],
    })
}

/// `cbcs` の constant IV トラックの `encv` サンプルエントリーを組み立てる
///
/// `frma` は `hev1`、`tenc` は per-sample IV 0 と 16 バイトの constant IV、
/// パターン暗号化パラメーター (1, 9) を持つ。
fn create_cbcs_constant_iv_encv_sample_entry() -> SampleEntry {
    create_encv_sample_entry_with_tenc_and_pattern(
        *b"cbcs",
        1,
        0,
        Some(vec![0x77; 16]),
        Some(1),
        Some(9),
    )
}

/// `frma=mp4a` の `EncaBox` を持つ `SampleEntry::Enca` を組み立てる
///
/// `cenc` はパターン暗号化を使わないスキームなので、
/// `tenc` はパターン暗号化パラメーターを持たない version 0 にする。
fn create_enca_sample_entry() -> SampleEntry {
    SampleEntry::Enca(EncaBox {
        audio: AudioSampleEntryFields {
            data_reference_index: AudioSampleEntryFields::DEFAULT_DATA_REFERENCE_INDEX,
            channelcount: 2,
            samplesize: AudioSampleEntryFields::DEFAULT_SAMPLESIZE,
            samplerate: FixedPointNumber::new(48_000, 0),
        },
        sinf_box: SinfBox {
            frma_box: FrmaBox {
                data_format: *b"mp4a",
            },
            schm_box: Some(SchmBox {
                scheme_type: *b"cenc",
                // 保護スキームのバージョンは任意値
                scheme_version: 0x0001_0000,
                scheme_uri: None,
            }),
            schi_box: Some(SchiBox {
                tenc_box: Some(TencBox {
                    default_is_protected: 1,
                    default_per_sample_iv_size: 8,
                    default_kid: AUDIO_KID,
                    default_constant_iv: None,
                    default_crypt_byte_block: None,
                    default_skip_byte_block: None,
                }),
                unknown_boxes: vec![],
            }),
            unknown_boxes: vec![],
        },
        unknown_boxes: vec![],
    })
}

/// init セグメントに格納する `pssh` の組を組み立てる
///
/// version 0（KID 一覧なし）と version 1（KID 一覧あり）を 1 つずつ含め、
/// 複数の `pssh` がそのままの順序で返ることを確認できるようにする。
fn create_pssh_boxes() -> Vec<PsshBox> {
    vec![
        PsshBox {
            version: 1,
            system_id: [0x01; 16],
            kids: vec![VIDEO_KID, AUDIO_KID],
            data: vec![0xAA, 0xBB, 0xCC],
        },
        PsshBox {
            version: 0,
            system_id: [0x02; 16],
            kids: Vec::new(),
            data: vec![0xDD],
        },
    ]
}

/// DRM サンプルエントリーを持つ映像サンプルを組み立てる
///
/// `cbcs` の constant IV トラック用のサンプルエントリーを渡す前提で、
/// per-sample IV を持たない空の `iv` と既定の constant IV を使う `None` にする。
fn create_video_drm_sample(
    sample_entry: SampleEntry,
    data_offset: u64,
    data_size: usize,
) -> Sample {
    Sample {
        track_kind: TrackKind::Video,
        timescale: NonZeroU32::new(VIDEO_TIMESCALE).expect("タイムスケールは非ゼロ"),
        sample_entry: Some(sample_entry),
        duration: 3000,
        keyframe: true,
        composition_time_offset: None,
        data_offset,
        data_size,
        // `cbcs` の constant IV トラックは per-sample IV を持たない
        encryption_info: Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
    }
}

/// DRM サンプルエントリーを持つ音声サンプルを組み立てる
fn create_audio_drm_sample(
    sample_entry: SampleEntry,
    data_offset: u64,
    data_size: usize,
) -> Sample {
    Sample {
        track_kind: TrackKind::Audio,
        timescale: NonZeroU32::new(AUDIO_TIMESCALE).expect("タイムスケールは非ゼロ"),
        sample_entry: Some(sample_entry),
        duration: 960,
        keyframe: true,
        composition_time_offset: None,
        data_offset,
        data_size,
        // `create_enca_sample_entry()` の `tenc` の `default_per_sample_iv_size` は 8
        encryption_info: Some(SampleEncryptionInfo {
            iv: vec![0x44; 8],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
    }
}

/// `pssh` と `Encv` / `Enca` を demux できること
///
/// muxer が生成した init セグメントとメディアセグメントを `Fmp4SegmentDemuxer` に渡し、
/// 次の 3 点を確認する。
/// - init セグメントの処理前は `pssh_boxes()` が空であること
/// - init セグメントの処理後は `pssh_boxes()` が入力の `pssh` をそのまま返すこと
/// - 各トラックの最初のサンプルの `sample_entry` が `Encv` / `Enca` で、
///   `sinf` / `schm` / `schi` / `tenc` を型付きで読めること
#[test]
fn pssh_and_drm_sample_entries_are_available_from_init_and_media_segments() {
    let pssh_boxes = create_pssh_boxes();
    let options = SegmentMuxerOptions {
        pssh_boxes: pssh_boxes.clone(),
        ..Default::default()
    };
    let mut muxer =
        Fmp4SegmentMuxer::with_options(options).expect("Fmp4SegmentMuxer::with_options に失敗した");

    let video_size = 16usize;
    let audio_size = 8usize;
    // サンプルはトラックごとに data_offset の昇順で連続して配置する
    let mut media_segment = muxer
        .create_media_segment_metadata(&[
            create_video_drm_sample(create_cbcs_constant_iv_encv_sample_entry(), 0, video_size),
            create_audio_drm_sample(create_enca_sample_entry(), video_size as u64, audio_size),
        ])
        .expect("Encv / Enca のメディアセグメントの作成に失敗した");
    let payload = vec![0u8; video_size + audio_size];
    media_segment.extend_from_slice(&payload);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("DRM の init セグメントの作成に失敗した");

    let mut demuxer = Fmp4SegmentDemuxer::new();
    assert!(
        demuxer.pssh_boxes().is_empty(),
        "init セグメントを処理する前の pssh_boxes は空であるべき"
    );
    demuxer
        .handle_init_segment(&init_segment)
        .expect("DRM の init セグメントの処理に失敗した");
    assert_eq!(
        demuxer.pssh_boxes(),
        pssh_boxes.as_slice(),
        "pssh_boxes が init セグメントに含まれる pssh と一致しない"
    );
    assert_eq!(
        demuxer
            .tracks()
            .expect("init セグメント処理後の tracks の取得に失敗した")
            .len(),
        2,
        "映像・音声の 2 トラックが登録されるべき"
    );

    let samples = demuxer
        .handle_media_segment(&media_segment)
        .expect("Encv / Enca のメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 2, "2 トラック分のサンプルが返るべき");

    let mut has_video = false;
    let mut has_audio = false;
    for sample in &samples {
        let sample_entry = sample
            .sample_entry
            .expect("各トラックの最初のサンプルは sample_entry を持つ");
        match (sample.track.kind, sample_entry) {
            (TrackKind::Video, SampleEntry::Encv(encv_box)) => {
                has_video = true;
                assert_eq!(
                    encv_box.sinf_box.frma_box.data_format, *b"hev1",
                    "映像トラックの encv の frma が hev1 でない"
                );
                let schm_box = encv_box
                    .sinf_box
                    .schm_box
                    .as_ref()
                    .expect("encv の sinf に schm が含まれるべき");
                assert_eq!(
                    schm_box.scheme_type, *b"cbcs",
                    "encv の schm の scheme_type が cbcs でない"
                );
                let tenc_box = encv_box
                    .sinf_box
                    .schi_box
                    .as_ref()
                    .expect("encv の sinf に schi が含まれるべき")
                    .tenc_box
                    .as_ref()
                    .expect("encv の schi に tenc が含まれるべき");
                assert_eq!(
                    tenc_box.default_kid, VIDEO_KID,
                    "encv の tenc の default_KID が入力と一致しない"
                );
                assert_eq!(
                    tenc_box.default_crypt_byte_block,
                    Some(Uint::new(1)),
                    "encv の tenc の暗号化ブロック数が入力と一致しない"
                );
                assert_eq!(
                    tenc_box.default_skip_byte_block,
                    Some(Uint::new(9)),
                    "encv の tenc のスキップブロック数が入力と一致しない"
                );
            }
            (TrackKind::Audio, SampleEntry::Enca(enca_box)) => {
                has_audio = true;
                assert_eq!(
                    enca_box.sinf_box.frma_box.data_format, *b"mp4a",
                    "音声トラックの enca の frma が mp4a でない"
                );
                let schm_box = enca_box
                    .sinf_box
                    .schm_box
                    .as_ref()
                    .expect("enca の sinf に schm が含まれるべき");
                assert_eq!(
                    schm_box.scheme_type, *b"cenc",
                    "enca の schm の scheme_type が cenc でない"
                );
                let tenc_box = enca_box
                    .sinf_box
                    .schi_box
                    .as_ref()
                    .expect("enca の sinf に schi が含まれるべき")
                    .tenc_box
                    .as_ref()
                    .expect("enca の schi に tenc が含まれるべき");
                assert_eq!(
                    tenc_box.default_kid, AUDIO_KID,
                    "enca の tenc の default_KID が入力と一致しない"
                );
                assert_eq!(
                    tenc_box.default_crypt_byte_block, None,
                    "cenc の tenc はパターン暗号化パラメーターを持たないべき"
                );
            }
            (kind, entry) => panic!(
                "DRM のサンプルエントリーとして解釈できないトラック: kind={kind:?}, entry={entry:?}"
            ),
        }
    }
    assert!(
        has_video && has_audio,
        "映像トラックの Encv と音声トラックの Enca の両方を確認できていない"
    );
}

// ===== サンプル補助情報 (senc / saiz / saio) の読み取りテスト =====

/// 保護スキームと `tenc` の既定値を指定して `encv` のサンプルエントリーを組み立てる
fn create_encv_sample_entry_with_tenc(
    scheme_type: [u8; 4],
    default_is_protected: u8,
    default_per_sample_iv_size: u8,
    default_constant_iv: Option<Vec<u8>>,
) -> SampleEntry {
    create_encv_sample_entry_with_tenc_and_pattern(
        scheme_type,
        default_is_protected,
        default_per_sample_iv_size,
        default_constant_iv,
        None,
        None,
    )
}

/// 保護スキームと `tenc` のパターン暗号化パラメーターを指定して `encv` の
/// サンプルエントリーを組み立てる
fn create_encv_sample_entry_with_tenc_and_pattern(
    scheme_type: [u8; 4],
    default_is_protected: u8,
    default_per_sample_iv_size: u8,
    default_constant_iv: Option<Vec<u8>>,
    default_crypt_byte_block: Option<u8>,
    default_skip_byte_block: Option<u8>,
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
            schm_box: Some(SchmBox {
                scheme_type,
                scheme_version: 0x0001_0000,
                scheme_uri: None,
            }),
            schi_box: Some(SchiBox {
                tenc_box: Some(TencBox {
                    default_is_protected,
                    default_per_sample_iv_size,
                    default_kid: VIDEO_KID,
                    default_constant_iv,
                    default_crypt_byte_block: default_crypt_byte_block.map(Uint::new),
                    default_skip_byte_block: default_skip_byte_block.map(Uint::new),
                }),
                unknown_boxes: vec![],
            }),
            unknown_boxes: vec![],
        },
        unknown_boxes: vec![],
    })
}

/// 暗号化情報を指定できる映像サンプルを組み立てる
fn create_encrypted_video_sample(
    sample_entry: SampleEntry,
    encryption_info: Option<SampleEncryptionInfo>,
    data_offset: u64,
) -> Sample {
    Sample {
        track_kind: TrackKind::Video,
        timescale: NonZeroU32::new(VIDEO_TIMESCALE).expect("タイムスケールは非ゼロ"),
        sample_entry: Some(sample_entry),
        duration: 3000,
        keyframe: true,
        composition_time_offset: None,
        data_offset,
        data_size: ENCRYPTED_SAMPLE_DATA_SIZE,
        encryption_info,
    }
}

/// 暗号化テスト用のサンプルデータサイズ
const ENCRYPTED_SAMPLE_DATA_SIZE: usize = 16;

/// 暗号化されたサンプルを含む初期化セグメントとメディアセグメントを組み立てる
///
/// メディアセグメントには `mdat` の payload も含める。
fn build_encrypted_init_and_media_segments(
    sample_entry: SampleEntry,
    encryption_infos: Vec<Option<SampleEncryptionInfo>>,
) -> (Vec<u8>, Vec<u8>) {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut samples = Vec::new();
    let mut payload = Vec::new();
    for (index, encryption_info) in encryption_infos.into_iter().enumerate() {
        let data_offset = (index * ENCRYPTED_SAMPLE_DATA_SIZE) as u64;
        samples.push(create_encrypted_video_sample(
            sample_entry.clone(),
            encryption_info,
            data_offset,
        ));
        // サンプルごとに区別できる payload を作る
        payload.extend_from_slice(&[(index as u8).wrapping_add(0x10); ENCRYPTED_SAMPLE_DATA_SIZE]);
    }
    let mut media_segment = muxer
        .create_media_segment_metadata(&samples)
        .expect("暗号化サンプルのメディアセグメントの作成に失敗した");
    media_segment.extend_from_slice(&payload);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("暗号化サンプルの init セグメントの作成に失敗した");
    (init_segment, media_segment)
}

/// メディアセグメントの `moof` 直後にある `mdat` のヘッダーサイズと payload サイズを返す
///
/// テストで扱うセグメントは payload が小さいため、32 bit サイズの `mdat` だけを前提にする。
fn mdat_header_and_payload_size(segment: &[u8], moof_size: usize) -> (usize, usize) {
    let mdat_size_field = u32::from_be_bytes(
        segment[moof_size..moof_size + 4]
            .try_into()
            .expect("mdat のサイズフィールドは 4 バイト"),
    );
    assert_ne!(
        mdat_size_field, 1,
        "テストでは 32 bit サイズの mdat のみを扱う"
    );
    let mdat_size = usize::try_from(mdat_size_field).expect("mdat のサイズは usize に収まる");
    let header_size = BoxHeader::MIN_SIZE;
    assert!(
        mdat_size >= header_size,
        "mdat のサイズがヘッダーより小さい"
    );
    (header_size, mdat_size - header_size)
}

/// 最初の `traf` の `senc` から、サンプルごとの SAI のバイト列を取り出す
fn extract_senc_sai_bytes(segment: &[u8]) -> Vec<u8> {
    let (moof_box, _) = MoofBox::decode(segment).expect("moof のデコードに失敗した");
    let senc_box = moof_box.traf_boxes[0]
        .unknown_boxes
        .iter()
        .find(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
        .expect("traf に senc が見つからない");
    let senc_bytes = senc_box
        .encode_to_vec()
        .expect("senc のエンコードに失敗した");
    // senc のヘッダー 8 バイト + FullBox 4 バイト + sample_count 4 バイトの後ろが SAI
    senc_bytes[16..].to_vec()
}

/// `senc` を削除し、SAI を `mdat` の payload の後ろに移したメディアセグメントを返す
///
/// `saio` の offset は、移動後の最初の SAI の位置に書き換える。
/// `trun` の `data_offset` と `mdat` のサイズも、移動後のレイアウトに合わせて直す。
fn relocate_sai_after_mdat(segment: &[u8]) -> Vec<u8> {
    let (mut moof_box, old_moof_size) =
        MoofBox::decode(segment).expect("moof のデコードに失敗した");
    let (mdat_header_size, mdat_payload_size) =
        mdat_header_and_payload_size(segment, old_moof_size);
    let mdat_start = old_moof_size;
    let payload_start = mdat_start + mdat_header_size;
    let payload = &segment[payload_start..payload_start + mdat_payload_size];
    let sai_bytes = extract_senc_sai_bytes(segment);

    {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box
            .unknown_boxes
            .retain(|unknown_box| unknown_box.box_type.as_bytes() != b"senc");
    }

    // 1 パス目: `senc` を削除した後の moof のサイズを求める
    let new_moof_size = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した")
        .len();
    // `mdat` は削除したボックス分だけ前へ詰まるため、`trun` の data_offset をその分だけ減らす
    let shift = i32::try_from(old_moof_size - new_moof_size).expect("差分は i32 に収まる");
    {
        let traf_box = &mut moof_box.traf_boxes[0];
        for trun_box in &mut traf_box.trun_boxes {
            if let Some(data_offset) = trun_box.data_offset {
                trun_box.data_offset = Some(data_offset - shift);
            }
        }
    }

    // SAI は mdat の payload の後ろに置くため、最初の SAI は payload の末尾から始まる
    let sai_offset = new_moof_size + mdat_header_size + mdat_payload_size;
    {
        let traf_box = &mut moof_box.traf_boxes[0];
        let saio_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"saio")
            .expect("traf に saio が見つからない");
        let (mut saio_box, _) = SaioBox::decode(
            &traf_box.unknown_boxes[saio_index]
                .encode_to_vec()
                .expect("saio のエンコードに失敗した"),
        )
        .expect("saio のデコードに失敗した");
        saio_box.offsets = vec![u64::try_from(sai_offset).expect("SAI の位置は u64 に収まる")];
        let encoded = saio_box
            .encode_to_vec()
            .expect("書き換えた saio のエンコードに失敗した");
        let (new_unknown_box, _) =
            UnknownBox::decode(&encoded).expect("書き換えた saio のデコードに失敗した");
        traf_box.unknown_boxes[saio_index] = new_unknown_box;
    }

    let moof_bytes = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    assert_eq!(
        moof_bytes.len(),
        new_moof_size,
        "saio の offset を書き換えても moof のサイズは変わらない"
    );

    // mdat のサイズに SAI の分を足す
    let new_mdat_size = mdat_header_size + mdat_payload_size + sai_bytes.len();
    let mut mdat_header = segment[mdat_start..mdat_start + mdat_header_size].to_vec();
    mdat_header[..4].copy_from_slice(
        &u32::try_from(new_mdat_size)
            .expect("テスト用の mdat サイズは u32 に収まる")
            .to_be_bytes(),
    );

    let mut result = moof_bytes;
    result.extend_from_slice(&mdat_header);
    result.extend_from_slice(payload);
    result.extend_from_slice(&sai_bytes);
    result
}

/// 最初の `traf` から `senc` / `saiz` / `saio` をすべて削除したメディアセグメントを返す
///
/// `trun` の `data_offset` は、詰まった分だけ減らす。
fn remove_all_sample_aux_info(segment: &[u8]) -> Vec<u8> {
    let (mut moof_box, old_moof_size) =
        MoofBox::decode(segment).expect("moof のデコードに失敗した");
    {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.unknown_boxes.retain(|unknown_box| {
            let box_type = unknown_box.box_type.as_bytes();
            box_type != b"senc" && box_type != b"saiz" && box_type != b"saio"
        });
    }
    let new_moof_size = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した")
        .len();
    let shift = i32::try_from(old_moof_size - new_moof_size).expect("差分は i32 に収まる");
    {
        let traf_box = &mut moof_box.traf_boxes[0];
        for trun_box in &mut traf_box.trun_boxes {
            if let Some(data_offset) = trun_box.data_offset {
                trun_box.data_offset = Some(data_offset - shift);
            }
        }
    }
    let moof_bytes = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    assert_eq!(
        moof_bytes.len(),
        new_moof_size,
        "data_offset を書き換えても moof のサイズは変わらない"
    );
    let mut result = moof_bytes;
    result.extend_from_slice(&segment[old_moof_size..]);
    result
}

/// init セグメントの `tenc.default_is_protected` を書き換える
///
/// `default_is_protected = 0` の場合は `default_per_sample_iv_size` も 0 にする
fn rewrite_init_tenc_default_is_protected(
    init_segment: &[u8],
    default_is_protected: u8,
) -> Vec<u8> {
    let (ftyp_box, ftyp_size) =
        FtypBox::decode(init_segment).expect("init セグメントからの ftyp デコードに失敗した");
    let (mut moov_box, _) = MoovBox::decode(&init_segment[ftyp_size..])
        .expect("init セグメントからの moov デコードに失敗した");
    let stsd_box = &mut moov_box.trak_boxes[0].mdia_box.minf_box.stbl_box.stsd_box;
    let SampleEntry::Encv(encv_box) = &mut stsd_box.entries[0] else {
        panic!("テスト対象のサンプルエントリーが Encv でない");
    };
    let tenc_box = encv_box
        .sinf_box
        .schi_box
        .as_mut()
        .expect("encv の sinf に schi がある")
        .tenc_box
        .as_mut()
        .expect("encv の schi に tenc がある");
    tenc_box.default_is_protected = default_is_protected;
    if default_is_protected == 0 {
        tenc_box.default_per_sample_iv_size = 0;
    }

    let mut result = ftyp_box
        .encode_to_vec()
        .expect("ftyp のエンコードに失敗した");
    result.extend_from_slice(
        &moov_box
            .encode_to_vec()
            .expect("moov のエンコードに失敗した"),
    );
    result
}

/// `senc` の version を書き換える
///
/// version は FullBox ヘッダーの先頭 1 バイトであり、サイズは変わらない。
fn rewrite_senc_version(segment: &[u8], version: u8) -> Vec<u8> {
    let (mut moof_box, old_moof_size) =
        MoofBox::decode(segment).expect("moof のデコードに失敗した");
    let senc_box = moof_box.traf_boxes[0]
        .unknown_boxes
        .iter_mut()
        .find(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
        .expect("traf に senc が見つからない");
    senc_box.payload[0] = version;
    let moof_bytes = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    assert_eq!(
        moof_bytes.len(),
        old_moof_size,
        "version の書き換えで moof のサイズは変わらない"
    );
    let mut result = moof_bytes;
    result.extend_from_slice(&segment[old_moof_size..]);
    result
}

/// 任意のペイロードから `UnknownBox` を組み立てる
fn build_unknown_box(box_type: [u8; 4], payload: Vec<u8>) -> UnknownBox {
    let box_type = BoxType::Normal(box_type);
    UnknownBox {
        box_type,
        box_size: BoxSize::with_payload_size(box_type, payload.len() as u64)
            .expect("テスト用のペイロード長は総サイズが u64 に収まる"),
        payload,
    }
}

/// 最初の `traf` の指定された種別のボックスを置き換えたメディアセグメントを返す
///
/// 置き換え後のボックスのサイズが変わっても、demux が SAI の解決の途中でエラーになる
/// テストにだけ使う。`trun` の `data_offset` は補正しない。
fn replace_traf_unknown_box(segment: &[u8], box_type: [u8; 4], new_box: UnknownBox) -> Vec<u8> {
    let (mut moof_box, old_moof_size) =
        MoofBox::decode(segment).expect("moof のデコードに失敗した");
    let traf_box = &mut moof_box.traf_boxes[0];
    let index = traf_box
        .unknown_boxes
        .iter()
        .position(|unknown_box| unknown_box.box_type.as_bytes() == box_type)
        .unwrap_or_else(|| {
            panic!(
                "traf に {} が見つからない",
                String::from_utf8_lossy(&box_type)
            )
        });
    traf_box.unknown_boxes[index] = new_box;
    let moof_bytes = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    let mut result = moof_bytes;
    result.extend_from_slice(&segment[old_moof_size..]);
    result
}

/// サブサンプル暗号化のサンプル 2 個分の暗号化情報を返す
fn two_subsample_encryption_infos() -> Vec<Option<SampleEncryptionInfo>> {
    vec![
        Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: vec![Subsample {
                bytes_of_clear_data: 5,
                bytes_of_protected_data: 10,
            }],
            kid: None,
            constant_iv: None,
        }),
        Some(SampleEncryptionInfo {
            iv: vec![0x22; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
    ]
}

/// `senc` から暗号化情報を復元できること
///
/// サブサンプルを持つサンプルと持たないサンプルが混在していても、入力どおりに復元される。
#[test]
fn demuxes_encryption_info_from_senc() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        encryption_infos.clone(),
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&media_segment)
        .expect("senc を含むメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 2);
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `senc` の V = 16、サブサンプル数 `[1, 0]` のサンプルから、`saiz` の SAI 長 `[24, 18]`、
/// IV、範囲、`seig` の実効 KID が復元されること
#[test]
fn demuxes_senc_subsamples_and_effective_kid() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos,
    );

    // mux が書き出した `senc` と `saiz` の内容を確認する
    let (moof_box, _) =
        MoofBox::decode(&media_segment).expect("mux が書き出した moof のデコードに失敗した");
    let traf_box = &moof_box.traf_boxes[0];
    let senc_bytes = traf_box
        .unknown_boxes
        .iter()
        .find(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
        .expect("mux が senc を書き出していない")
        .encode_to_vec()
        .expect("senc のエンコードに失敗した");
    let (senc_box, senc_size) =
        SencBox::decode_with_iv_size(&senc_bytes, 16).expect("senc のデコードに失敗した");
    assert_eq!(senc_size, senc_bytes.len());
    assert!(
        senc_box.subsample_encryption,
        "空でないサブサンプル表を持つサンプルがあるのに senc のサブサンプル暗号化フラグが立っていない"
    );
    assert_eq!(senc_box.sample_count(), 2, "senc のサンプル数が一致しない");
    let SencSamples::PerSample(samples) = &senc_box.samples else {
        panic!("V = 16 の senc が PerSample になっていない");
    };
    let rows: Vec<(&[u8], &[Subsample])> = samples.iter().collect();
    assert_eq!(rows.len(), 2, "senc の行数が一致しない");
    assert_eq!(rows[0].0, &[0x11; 16], "1 番目のサンプルの IV が一致しない");
    assert_eq!(
        rows[0].1,
        &[Subsample {
            bytes_of_clear_data: 5,
            bytes_of_protected_data: 10,
        }],
        "1 番目のサンプルの範囲が一致しない"
    );
    assert_eq!(rows[1].0, &[0x22; 16], "2 番目のサンプルの IV が一致しない");
    assert!(
        rows[1].1.is_empty(),
        "2 番目のサンプルの範囲が空になっていない"
    );
    let saiz_bytes = traf_box
        .unknown_boxes
        .iter()
        .find(|unknown_box| unknown_box.box_type.as_bytes() == b"saiz")
        .expect("mux が saiz を書き出していない")
        .encode_to_vec()
        .expect("saiz のエンコードに失敗した");
    let (saiz_box, _) = SaizBox::decode(&saiz_bytes).expect("saiz のデコードに失敗した");
    assert_eq!(
        saiz_box.sample_count, 2,
        "saiz の sample_count が一致しない"
    );
    assert_eq!(
        saiz_box.sample_info_sizes,
        vec![24, 18],
        "saiz の SAI 長が [24, 18] になっていない"
    );

    // `seig` の KID 切り替えを追加し、IV、範囲、実効 KID が同時に復元されることを確認する
    let sgpd = build_seig_sgpd(&[build_seig_entry(1, 16, ROTATED_KID_A, None)], Some(20));
    let sbgp = build_seig_sbgp(&[(1, 0x1_0001), (1, 0)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let decoded_samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("senc と seig を持つセグメントの処理に失敗した");
    assert_eq!(decoded_samples.len(), 2, "2 サンプルが返る");
    assert_eq!(
        decoded_samples[0].encryption_info,
        Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: vec![Subsample {
                bytes_of_clear_data: 5,
                bytes_of_protected_data: 10,
            }],
            kid: Some(ROTATED_KID_A),
            constant_iv: None,
        }),
        "1 番目のサンプルの IV、範囲、実効 KID が一致しない"
    );
    assert_eq!(
        decoded_samples[1].encryption_info,
        Some(SampleEncryptionInfo {
            iv: vec![0x22; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
        "2 番目のサンプルの IV、範囲、実効 KID が一致しない"
    );
}

/// `senc` が無く `saiz` / `saio` だけの入力でも暗号化情報を復元できること
///
/// SAI を `mdat` の payload の後ろに移し、`saio` の offset をそこへ向けたセグメントを使う。
#[test]
fn demuxes_encryption_info_from_saiz_and_saio() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        encryption_infos.clone(),
    );
    let rewritten = relocate_sai_after_mdat(&media_segment);
    // 書き換えたセグメントに senc が含まれていないことを確認する
    let (moof_box, _) = MoofBox::decode(&rewritten).expect("書き換えた moof のデコードに失敗した");
    assert!(
        moof_box.traf_boxes[0]
            .unknown_boxes
            .iter()
            .all(|unknown_box| unknown_box.box_type.as_bytes() != b"senc"),
        "書き換えたセグメントに senc が残っている"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("saiz / saio だけを含むメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 2);
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "saiz / saio から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `tenc.default_is_protected = 0` で SAI が無い入力では暗号化情報が `None` になること
#[test]
fn clear_track_without_sai_returns_no_encryption_info() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 0, 0, None),
        vec![None],
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&media_segment)
        .expect("暗号化されていないトラックのメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 1);
    assert!(
        samples[0].encryption_info.is_none(),
        "暗号化されていないトラックのサンプルに暗号化情報が付いている"
    );
}

/// `tenc.default_is_protected = 1` かつ `default_per_sample_iv_size = 0` で SAI が無い入力が、
/// 空の `iv` / `subsamples` の暗号化情報として復元されること
///
/// constant IV によるサンプル全体の暗号化を表す。ISO/IEC 23001-7:2023 8.2.3 は
/// counter mode (`cenc` / `cens`) で constant IV を使うことを禁じているため、
/// constant IV を使える CBC のスキーム (`cbc1`) で組み立てる。
#[test]
fn constant_iv_without_sai_returns_empty_encryption_info() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cbc1", 1, 0, Some(vec![0x77; 8])),
        vec![Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = remove_all_sample_aux_info(&media_segment);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("constant IV のメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 1);
    assert_eq!(
        samples[0].encryption_info,
        Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
        "constant IV のサンプル全体暗号化として復元されていない"
    );
}

/// `tenc.default_is_protected = 1` かつ per-sample IV が必要なのに SAI が無い入力が
/// InvalidData になること
#[test]
fn missing_sai_with_per_sample_iv_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 8, None),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 8],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = remove_all_sample_aux_info(&media_segment);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("SAI の無い per-sample IV のトラックを受け付けてしまった");
    match err {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidData,
                "エラー種別が InvalidData ではない (reason={})",
                error.reason,
            );
            assert!(
                error
                    .reason
                    .contains("requires sample auxiliary information"),
                "SAI の有無の検査とは別のエラーである (reason={})",
                error.reason,
            );
        }
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
}

/// `tenc.default_is_protected = 0` のトラックに SAI がある入力 (選択的暗号化) が
/// InvalidData になること
#[test]
fn selective_encryption_sai_with_clear_default_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let init_segment = rewrite_init_tenc_default_is_protected(&init_segment, 0);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&media_segment)
        .expect_err("選択的暗号化の入力を解釈してしまった");
    match err {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidData,
                "エラー種別が InvalidData ではない (reason={})",
                error.reason,
            );
            assert!(
                error
                    .reason
                    .contains("selective encryption is not supported"),
                "選択的暗号化の検査とは別のエラーである (reason={})",
                error.reason,
            );
        }
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
}

// ===== 鍵ローテーション (`seig` サンプルグループ) の読み取りテスト =====

/// 鍵ローテーションテスト用の KID A
const ROTATED_KID_A: [u8; 16] = [0xAA; 16];

/// 鍵ローテーションテスト用の KID B
const ROTATED_KID_B: [u8; 16] = [0xBB; 16];

/// `seig` エントリーのバイト列を組み立てる
///
/// パターン暗号化パラメーターを持たない (`0 / 0` の) エントリーを作る。
fn build_seig_entry(
    is_protected: u8,
    per_sample_iv_size: u8,
    kid: [u8; 16],
    constant_iv: Option<&[u8]>,
) -> Vec<u8> {
    build_seig_entry_with_pattern(0, 0, is_protected, per_sample_iv_size, kid, constant_iv)
}

/// パターン暗号化パラメーターを指定して `seig` エントリーのバイト列を組み立てる
///
/// 20 バイトの固定前置 (`multi_key_flag` / reserved / パターン値 / `is_protected` /
/// `Per_Sample_IV_Size` / KID) に、条件付きで constant IV を続ける。
fn build_seig_entry_with_pattern(
    crypt_byte_block: u8,
    skip_byte_block: u8,
    is_protected: u8,
    per_sample_iv_size: u8,
    kid: [u8; 16],
    constant_iv: Option<&[u8]>,
) -> Vec<u8> {
    let mut entry = vec![
        0x00,
        (crypt_byte_block << 4) | skip_byte_block,
        is_protected,
        per_sample_iv_size,
    ];
    entry.extend_from_slice(&kid);
    if let Some(constant_iv) = constant_iv {
        entry.push(u8::try_from(constant_iv.len()).expect("テスト用の constant IV は u8 に収まる"));
        entry.extend_from_slice(constant_iv);
    }
    entry
}

/// `grouping_type` が `seig` の `sgpd` (version 1) を組み立てる
///
/// `default_length` が `Some` の場合は各エントリーをその長さで並べ、
/// `None` の場合は各エントリーの前に `description_length` を書く。
fn build_seig_sgpd(entries: &[Vec<u8>], default_length: Option<u32>) -> UnknownBox {
    let mut payload = vec![0x01, 0x00, 0x00, 0x00];
    payload.extend_from_slice(b"seig");
    let default_length_value = default_length.unwrap_or(0);
    payload.extend_from_slice(&default_length_value.to_be_bytes());
    payload.extend_from_slice(
        &u32::try_from(entries.len())
            .expect("テスト用のエントリー数は u32 に収まる")
            .to_be_bytes(),
    );
    for entry in entries {
        if default_length_value == 0 {
            payload.extend_from_slice(
                &u32::try_from(entry.len())
                    .expect("テスト用のエントリー長は u32 に収まる")
                    .to_be_bytes(),
            );
        } else {
            assert_eq!(
                entry.len(),
                usize::try_from(default_length_value)
                    .expect("テスト用の default_length は usize に収まる"),
                "テスト用の default_length とエントリー長が一致しない"
            );
        }
        payload.extend_from_slice(entry);
    }
    build_unknown_box(*b"sgpd", payload)
}

/// `sbgp` を組み立てる
///
/// `version == 1` の場合は `grouping_type_parameter` を書き込む。
fn build_sbgp_box(
    grouping_type: [u8; 4],
    version: u8,
    grouping_type_parameter: Option<u32>,
    entries: &[(u32, u32)],
) -> UnknownBox {
    let mut payload = vec![version, 0x00, 0x00, 0x00];
    payload.extend_from_slice(&grouping_type);
    if let Some(grouping_type_parameter) = grouping_type_parameter {
        payload.extend_from_slice(&grouping_type_parameter.to_be_bytes());
    }
    payload.extend_from_slice(
        &u32::try_from(entries.len())
            .expect("テスト用のエントリー数は u32 に収まる")
            .to_be_bytes(),
    );
    for (sample_count, group_description_index) in entries {
        payload.extend_from_slice(&sample_count.to_be_bytes());
        payload.extend_from_slice(&group_description_index.to_be_bytes());
    }
    build_unknown_box(*b"sbgp", payload)
}

/// `grouping_type` が `seig` の `sbgp` (version 0) を組み立てる
fn build_seig_sbgp(entries: &[(u32, u32)]) -> UnknownBox {
    build_sbgp_box(*b"seig", 0, None, entries)
}

/// 最初の `traf` にサンプルグループのボックスを追加したメディアセグメントを返す
fn add_traf_sample_group_boxes(media_segment: &[u8], boxes: Vec<UnknownBox>) -> Vec<u8> {
    rewrite_media_segment_moof(media_segment, move |moof_box| {
        assert_eq!(moof_box.traf_boxes.len(), 1, "テストは 1 traf を前提にする");
        moof_box.traf_boxes[0].unknown_boxes.extend(boxes);
    })
}

/// 最初のトラックの `stbl` に未知ボックスを追加した init セグメントを返す
fn add_stbl_unknown_box(init_segment: &[u8], unknown_box: UnknownBox) -> Vec<u8> {
    let (ftyp_box, ftyp_size) =
        FtypBox::decode(init_segment).expect("init セグメントからの ftyp デコードに失敗した");
    let (mut moov_box, _) = MoovBox::decode(&init_segment[ftyp_size..])
        .expect("init セグメントからの moov デコードに失敗した");
    moov_box.trak_boxes[0]
        .mdia_box
        .minf_box
        .stbl_box
        .unknown_boxes
        .push(unknown_box);
    let mut result = ftyp_box
        .encode_to_vec()
        .expect("ftyp のエンコードに失敗した");
    result.extend_from_slice(
        &moov_box
            .encode_to_vec()
            .expect("moov のエンコードに失敗した"),
    );
    result
}

/// `cenc` の per-sample IV 16 バイトの暗号化トラックと、指定サンプル数の
/// init セグメント / メディアセグメントを組み立てる
fn build_cenc_encrypted_segments(sample_count: usize) -> (Vec<u8>, Vec<u8>) {
    let mut encryption_infos = Vec::new();
    for index in 0..sample_count {
        encryption_infos.push(Some(SampleEncryptionInfo {
            iv: vec![
                u8::try_from(index + 1).expect("テスト用のサンプル数は u8 に収まる");
                16
            ],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }));
    }
    build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos,
    )
}

/// `cbcs` の constant IV トラックの init セグメント / メディアセグメントを組み立てる
///
/// すべてのサンプルの `encryption_info` は、`tenc` の既定 KID と既定 constant IV を
/// 使うことを表す空の情報にする。`seig` サンプルグループのテストでは、ここで作った
/// セグメントの SAI を削除したうえで `sgpd` / `sbgp` を追加する。
fn build_cbcs_constant_iv_segments(
    sample_count: usize,
    default_constant_iv: &[u8],
    crypt_byte_block: u8,
    skip_byte_block: u8,
) -> (Vec<u8>, Vec<u8>) {
    let sample_entry = create_encv_sample_entry_with_tenc_and_pattern(
        *b"cbcs",
        1,
        0,
        Some(default_constant_iv.to_vec()),
        Some(crypt_byte_block),
        Some(skip_byte_block),
    );
    let mut encryption_infos = Vec::new();
    for _ in 0..sample_count {
        encryption_infos.push(Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }));
    }
    build_encrypted_init_and_media_segments(sample_entry, encryption_infos)
}

/// メディアセグメントを処理してサンプルごとの `kid` を返す
fn demux_sample_kids(
    init_segment: &[u8],
    media_segment: &[u8],
) -> Result<Vec<Option<[u8; 16]>>, DemuxError> {
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer.handle_init_segment(init_segment)?;
    let samples = demuxer.handle_media_segment(media_segment)?;
    Ok(samples
        .iter()
        .map(|sample| sample.encryption_info.as_ref().and_then(|info| info.kid))
        .collect())
}

/// `DemuxError::DecodeError` の種別と理由の一部を検査する
fn assert_demux_decode_error(
    err: DemuxError,
    expected_kind: ErrorKind,
    expected_reason: &str,
    description: &str,
) {
    match err {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind, expected_kind,
                "{description} のエラー種別が {expected_kind:?} ではない (reason={})",
                error.reason,
            );
            assert!(
                error.reason.contains(expected_reason),
                "{description} の検査とは別のエラーである (reason={})",
                error.reason,
            );
        }
        other => panic!("{description} で DecodeError を期待したが {other:?} だった"),
    }
}

/// fragment-local の `sgpd` を参照する `sbgp` からサンプルごとの KID が設定されること
///
/// `sbgp` の `group_description_index` は `0x10001` 以上で fragment-local の
/// `sgpd` の 1 始まりエントリー番号を表す (ISO/IEC 14496-12:2022 8.9.4)。
#[test]
fn demuxes_kid_from_fragment_local_seig_sgpd() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(3);
    let sgpd = build_seig_sgpd(
        &[
            build_seig_entry(1, 16, ROTATED_KID_A, None),
            build_seig_entry(1, 16, ROTATED_KID_B, None),
        ],
        Some(20),
    );
    let sbgp = build_seig_sbgp(&[(1, 0x1_0001), (1, 0x1_0002), (1, 0)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let kids = demux_sample_kids(&init_segment, &rewritten)
        .expect("fragment-local の seig sgpd を持つセグメントの処理に失敗した");
    assert_eq!(
        kids,
        vec![Some(ROTATED_KID_A), Some(ROTATED_KID_B), None],
        "fragment-local の sgpd から復元した KID が入力と一致しない"
    );
}

/// track-level の `sgpd` を参照する `sbgp` からサンプルごとの KID が設定されること
///
/// `sbgp` の `group_description_index` が `1..=0x10000` の場合は、初期化セグメントの
/// `stbl` にある `sgpd` の 1 始まりエントリー番号を表す。
#[test]
fn demuxes_kid_from_track_level_seig_sgpd() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(2);
    let sgpd = build_seig_sgpd(&[build_seig_entry(1, 16, ROTATED_KID_A, None)], Some(20));
    let init_segment = add_stbl_unknown_box(&init_segment, sgpd);
    let sbgp = build_seig_sbgp(&[(1, 1), (1, 0)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sbgp]);

    let kids = demux_sample_kids(&init_segment, &rewritten)
        .expect("track-level の seig sgpd を持つセグメントの処理に失敗した");
    assert_eq!(
        kids,
        vec![Some(ROTATED_KID_A), None],
        "track-level の sgpd から復元した KID が入力と一致しない"
    );
}

/// `seig` のエントリーの KID が `tenc.default_kid` と同じ場合は `kid: None` に
/// 正規化されること
#[test]
fn normalizes_seig_kid_equal_to_tenc_default_kid() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(2);
    let sgpd = build_seig_sgpd(&[build_seig_entry(1, 16, VIDEO_KID, None)], Some(20));
    let sbgp = build_seig_sbgp(&[(2, 0x1_0001)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let kids = demux_sample_kids(&init_segment, &rewritten)
        .expect("既定 KID と同じ KID を持つセグメントの処理に失敗した");
    assert_eq!(
        kids,
        vec![None, None],
        "tenc.default_kid と同じ KID が None に正規化されていない"
    );
}

/// `sbgp` の `sample_count` の合計がサンプル数より少ない入力が InvalidData になること
///
/// 3 サンプルに対して合計 2 (不足 1) の境界を確認する。
#[test]
fn sbgp_sample_count_less_than_samples_is_invalid_data() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(3);
    let sgpd = build_seig_sgpd(&[build_seig_entry(1, 16, ROTATED_KID_A, None)], Some(20));
    let sbgp = build_seig_sbgp(&[(2, 0x1_0001)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("sample_count の合計がサンプル数より少ない sbgp を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "is less than the number of samples",
        "sample_count の合計不足",
    );
}

/// `sample_count` が 0 の `sbgp` エントリーを含んでも、合計がサンプル数と一致すれば
/// 受理され、サンプルの解決が壊れないこと
///
/// `senc` を持つトラックであるため `PerSample` 経路を通る。先頭の 0 件エントリーが
/// 指す KID A がサンプル 0 に適用されず、次のエントリーの KID B が適用されることで、
/// 0 件 run のスキップを検出する。
#[test]
fn sbgp_zero_sample_count_entry_is_accepted_when_total_matches() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(2);
    let sgpd = build_seig_sgpd(
        &[
            build_seig_entry(1, 16, ROTATED_KID_A, None),
            build_seig_entry(1, 16, ROTATED_KID_B, None),
        ],
        Some(20),
    );
    let sbgp = build_seig_sbgp(&[(0, 0x1_0001), (1, 0x1_0002), (1, 0)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let kids = demux_sample_kids(&init_segment, &rewritten)
        .expect("sample_count が 0 の run を含む sbgp の処理に失敗した");
    assert_eq!(
        kids,
        vec![Some(ROTATED_KID_B), None],
        "sample_count が 0 の run を含む sbgp のサンプル解決が壊れている"
    );
}

/// `grouping_type` が `seig` 以外の track-level の `sbgp` が無視されること
#[test]
fn non_seig_track_level_sbgp_is_ignored() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(1);
    let sbgp = build_sbgp_box(*b"roll", 0, None, &[(1, 1)]);
    let init_segment = add_stbl_unknown_box(&init_segment, sbgp);

    let kids = demux_sample_kids(&init_segment, &media_segment)
        .expect("seig 以外の track-level sbgp でエラーになった");
    assert_eq!(
        kids,
        vec![None],
        "seig 以外の track-level sbgp を解釈してしまった"
    );
}

/// `grouping_type` が `seig` の track-level の `sbgp` が Unsupported になること
///
/// track-level の `sbgp` はトラック先頭からの通算サンプル番号が必要になるため対象外。
#[test]
fn track_level_seig_sbgp_is_unsupported() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(1);
    let sbgp = build_seig_sbgp(&[(1, 1)]);
    let init_segment = add_stbl_unknown_box(&init_segment, sbgp);

    let err = demux_sample_kids(&init_segment, &media_segment)
        .expect_err("track-level の seig sbgp を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::Unsupported,
        "track-level 'sbgp'",
        "track-level の seig sbgp",
    );
}

/// `sbgp` の `sample_count` の合計がサンプル数より多い入力が InvalidData になること
#[test]
fn sbgp_sample_count_exceeding_samples_is_invalid_data() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(1);
    let sbgp = build_seig_sbgp(&[(2, 0)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("sample_count の合計がサンプル数より多い sbgp を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "exceeds the number of samples",
        "sample_count の合計超過",
    );
}

/// `sbgp` の `group_description_index` が `sgpd` のエントリー数の範囲外の入力が
/// InvalidData になること
#[test]
fn sbgp_group_description_index_out_of_range_is_invalid_data() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(1);
    let sgpd = build_seig_sgpd(&[build_seig_entry(1, 16, ROTATED_KID_A, None)], Some(20));
    // sgpd は 1 エントリーしかないのに 2 番目のエントリーを参照する
    let sbgp = build_seig_sbgp(&[(1, 0x1_0002)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("範囲外の group_description_index を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "entry 2 but it has only 1 entries",
        "group_description_index の範囲外",
    );
}

/// `sbgp` が参照する `sgpd` が無い入力が InvalidData になること
#[test]
fn sbgp_referencing_missing_sgpd_is_invalid_data() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(1);
    let sbgp = build_seig_sbgp(&[(1, 0x1_0001)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("参照先の sgpd が無い sbgp を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "fragment-local 'seig' 'sgpd'",
        "参照先の sgpd が無い入力",
    );
}

/// `grouping_type` が `seig` の `sbgp` が同じ `traf` に複数ある入力が
/// InvalidData になること
#[test]
fn duplicate_seig_sbgp_is_invalid_data() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(1);
    let sgpd = build_seig_sgpd(&[build_seig_entry(1, 16, ROTATED_KID_A, None)], Some(20));
    let sbgp = build_seig_sbgp(&[(1, 0x1_0001)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp.clone(), sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("seig の sbgp が重複する入力を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "multiple 'sbgp' boxes",
        "sbgp の重複",
    );
}

/// `grouping_type` が `seig` の `sgpd` が同じ `traf` に複数ある入力が
/// InvalidData になること
#[test]
fn duplicate_seig_sgpd_is_invalid_data() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(1);
    let sgpd = build_seig_sgpd(&[build_seig_entry(1, 16, ROTATED_KID_A, None)], Some(20));
    let sbgp = build_seig_sbgp(&[(1, 0x1_0001)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd.clone(), sgpd, sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("seig の sgpd が重複する入力を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "multiple 'sgpd' boxes",
        "sgpd の重複",
    );
}

/// `sbgp` の version 1 で `grouping_type_parameter` が 0 以外の入力が
/// Unsupported になること
#[test]
fn sbgp_non_zero_grouping_type_parameter_is_unsupported() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(1);
    let sbgp = build_sbgp_box(*b"seig", 1, Some(1), &[(1, 0)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("grouping_type_parameter が 0 以外の sbgp を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::Unsupported,
        "grouping_type_parameter",
        "grouping_type_parameter が 0 以外の入力",
    );
}

/// `sgpd` のエントリーが切り詰められた入力が InvalidData になること
#[test]
fn truncated_seig_sgpd_is_invalid_data() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(1);
    // version 1, flags 0, grouping_type 'seig', default_length 20,
    // entry_count 1 だがエントリーバイトが無い
    let mut payload = vec![0x01, 0x00, 0x00, 0x00];
    payload.extend_from_slice(b"seig");
    payload.extend_from_slice(&20u32.to_be_bytes());
    payload.extend_from_slice(&1u32.to_be_bytes());
    let sgpd = build_unknown_box(*b"sgpd", payload);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("エントリーが切り詰められた sgpd を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "truncated",
        "sgpd のエントリーの切り詰め",
    );
}

/// `seig` の `is_protected` が `tenc` と食い違う入力が Unsupported になること
///
/// `tenc` と同じ KID / constant IV / パターン値を持ち、`is_protected` だけが異なる
/// 仕様準拠の `seig` エントリーを使う。
#[test]
fn seig_is_protected_mismatch_is_unsupported() {
    let constant_iv = [0x77u8; 16];
    let (init_segment, media_segment) = build_cbcs_constant_iv_segments(1, &constant_iv, 1, 9);
    let sgpd = build_seig_sgpd(
        &[build_seig_entry_with_pattern(
            1,
            9,
            0,
            0,
            VIDEO_KID,
            Some(&constant_iv),
        )],
        None,
    );
    let sbgp = build_seig_sbgp(&[(1, 0x1_0001)]);
    let media_segment = remove_all_sample_aux_info(&media_segment);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("is_protected が tenc と食い違う seig を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::Unsupported,
        "is_protected",
        "is_protected の食い違い",
    );
}

/// `seig` の `Per_Sample_IV_Size` が `tenc` と食い違う入力が Unsupported になること
#[test]
fn seig_per_sample_iv_size_mismatch_is_unsupported() {
    let (init_segment, media_segment) = build_cenc_encrypted_segments(1);
    let sgpd = build_seig_sgpd(&[build_seig_entry(1, 8, ROTATED_KID_A, None)], Some(20));
    let sbgp = build_seig_sbgp(&[(1, 0x1_0001)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("Per_Sample_IV_Size が tenc と食い違う seig を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::Unsupported,
        "Per_Sample_IV_Size",
        "Per_Sample_IV_Size の食い違い",
    );
}

/// 保護ありの `cbcs` の `tenc` に対し、パターンを揃えて KID を切り替えた per-sample IV 8 / 16 バイトの
/// `seig` を `sbgp` から参照させると、初期化セグメントでは失敗せずメディアセグメントの
/// 処理で InvalidData になること
///
/// 初期化セグメントの処理では `seig` を読まないため、参照されたときだけスキーム別の
/// 検査で拒否されることを確認する。constant IV を持たない `seig` は `tenc` との
/// IV サイズ比較より前に拒否される。
#[test]
fn seig_cbcs_per_sample_iv_is_invalid_data_on_media_segment() {
    let default_constant_iv = vec![0x77; 16];
    for iv_size in [8u8, 16] {
        let (init_segment, media_segment) =
            build_cbcs_constant_iv_segments(1, &default_constant_iv, 1, 9);
        let sgpd = build_seig_sgpd(
            &[build_seig_entry_with_pattern(
                1,
                9,
                1,
                iv_size,
                ROTATED_KID_A,
                None,
            )],
            None,
        );
        let sbgp = build_seig_sbgp(&[(1, 0x1_0001)]);
        let media_segment = remove_all_sample_aux_info(&media_segment);
        let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("cbcs の constant IV トラックの init セグメントの処理に失敗した");
        let err = demuxer
            .handle_media_segment(&rewritten)
            .expect_err("保護ありの cbcs の per-sample IV を持つ seig を解釈してしまった");
        assert_demux_decode_error(
            err,
            ErrorKind::InvalidData,
            "Per_Sample_IV_Size must be 0 for the protected 'cbcs' scheme",
            &format!("保護ありの cbcs の seig の per-sample IV {iv_size} バイト"),
        );
    }
}

/// `cbcs` の constant IV トラックで、`seig` により KID と constant IV が
/// 切り替わること
///
/// `senc` / `saiz` / `saio` を持たないセグメントに `sgpd` / `sbgp` を追加するため、
/// `TrafEncryptionInfos::Constant` から `Runs` を構築する経路を通る。
/// `sbgp` の先頭の 0 件エントリーは KID B を指すが、サンプル 0 には KID A が
/// 適用されることで 0 件 run のスキップを検出する。3 番目のサンプルの
/// `group_description_index` を 0 にして、3 番目のサンプルが `tenc` の既定値
/// (KID と constant IV) になることも確認する。
#[test]
fn demuxes_kid_and_constant_iv_from_cbcs_seig() {
    let default_constant_iv = vec![0x77; 16];
    let (init_segment, media_segment) =
        build_cbcs_constant_iv_segments(3, &default_constant_iv, 1, 9);
    let rotated_constant_iv_a = vec![0xAA; 16];
    let rotated_constant_iv_b = vec![0xBB; 16];
    let sgpd = build_seig_sgpd(
        &[
            build_seig_entry_with_pattern(1, 9, 1, 0, ROTATED_KID_A, Some(&rotated_constant_iv_a)),
            build_seig_entry_with_pattern(1, 9, 1, 0, ROTATED_KID_B, Some(&rotated_constant_iv_b)),
        ],
        None,
    );
    let sbgp = build_seig_sbgp(&[(0, 0x1_0002), (1, 0x1_0001), (1, 0x1_0002), (1, 0)]);
    let media_segment = remove_all_sample_aux_info(&media_segment);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("cbcs の constant IV トラックの seig を持つセグメントの処理に失敗した");
    assert_eq!(samples.len(), 3, "3 サンプルが返る");
    assert_eq!(
        samples[0].encryption_info,
        Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: Some(ROTATED_KID_A),
            constant_iv: Some(rotated_constant_iv_a),
        }),
        "1 番目のサンプルの実効 KID / constant IV が seig と一致しない"
    );
    assert_eq!(
        samples[1].encryption_info,
        Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: Some(ROTATED_KID_B),
            constant_iv: Some(rotated_constant_iv_b),
        }),
        "2 番目のサンプルの実効 KID / constant IV が seig と一致しない"
    );
    assert_eq!(
        samples[2].encryption_info,
        Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
        "group_description_index が 0 のサンプルが tenc の既定値になっていない"
    );
}

/// `cbcs` の `seig` エントリーの constant IV が 8 バイトの場合に InvalidData になること
#[test]
fn seig_cbcs_short_constant_iv_is_invalid_data() {
    let default_constant_iv = vec![0x77; 16];
    let (init_segment, media_segment) =
        build_cbcs_constant_iv_segments(1, &default_constant_iv, 1, 9);
    let rotated_constant_iv = vec![0xAA; 8];
    let sgpd = build_seig_sgpd(
        &[build_seig_entry_with_pattern(
            1,
            9,
            1,
            0,
            ROTATED_KID_A,
            Some(&rotated_constant_iv),
        )],
        None,
    );
    let sbgp = build_seig_sbgp(&[(1, 0x1_0001)]);
    let media_segment = remove_all_sample_aux_info(&media_segment);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("cbcs の 8 バイト seig constant IV を受け付けてしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "constant IV must be 16 bytes for the 'cbcs' scheme",
        "cbcs の 8 バイト seig constant IV",
    );
}

/// `cbcs` の constant IV トラックで、`senc` を持つ場合でもサンプルごとの
/// 実効 KID と constant IV が設定されること
///
/// mux が `senc` / `saiz` / `saio` と `sgpd` / `sbgp` を書き出したセグメントを
/// そのまま demux する。サンプルごとの SAI がないため `senc` は件数だけの形式になり、
/// `TrafEncryptionInfos::Constant` に `seig` の run を適用して `Runs` を構築する経路で
/// 実効値が反映されることを確認する。
#[test]
fn demuxes_kid_and_constant_iv_from_senc_on_cbcs_constant_iv_track() {
    let default_constant_iv = vec![0x77; 16];
    let rotated_constant_iv = vec![0xBB; 16];
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc_and_pattern(
            *b"cbcs",
            1,
            0,
            Some(default_constant_iv),
            Some(1),
            Some(9),
        ),
        vec![
            Some(SampleEncryptionInfo {
                iv: Vec::new(),
                subsamples: Vec::new(),
                kid: Some(ROTATED_KID_A),
                constant_iv: None,
            }),
            Some(SampleEncryptionInfo {
                iv: Vec::new(),
                subsamples: Vec::new(),
                kid: Some(ROTATED_KID_B),
                constant_iv: Some(rotated_constant_iv.clone()),
            }),
        ],
    );
    // mux が書き出した `senc` / `saiz` / `saio` をそのまま使う
    let (moof_box, _) =
        MoofBox::decode(&media_segment).expect("mux が書き出した moof のデコードに失敗した");
    let traf_box = &moof_box.traf_boxes[0];
    let senc_bytes = traf_box
        .unknown_boxes
        .iter()
        .find(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
        .expect("mux が senc を書き出していない")
        .encode_to_vec()
        .expect("senc のエンコードに失敗した");
    let (senc_box, senc_size) =
        SencBox::decode_with_iv_size(&senc_bytes, 0).expect("senc のデコードに失敗した");
    assert_eq!(senc_size, senc_bytes.len());
    assert_eq!(
        senc_box.samples,
        SencSamples::CountOnly(2),
        "サンプルごとの SAI がない senc が件数だけの形式になっていない"
    );
    // `saiz` は件数だけの senc でも各サンプルの長さ 0 を件数分並べる
    let saiz_bytes = traf_box
        .unknown_boxes
        .iter()
        .find(|unknown_box| unknown_box.box_type.as_bytes() == b"saiz")
        .expect("mux が saiz を書き出していない")
        .encode_to_vec()
        .expect("saiz のエンコードに失敗した");
    let (saiz_box, _) = SaizBox::decode(&saiz_bytes).expect("saiz のデコードに失敗した");
    assert_eq!(
        saiz_box.default_sample_info_size, 0,
        "saiz の default_sample_info_size は使わない"
    );
    assert_eq!(
        saiz_box.sample_count, 2,
        "saiz の sample_count が senc の件数と一致しない"
    );
    assert_eq!(
        saiz_box.sample_info_sizes,
        vec![0, 0],
        "SAI を持たないサンプルの saiz の長さが 0 になっていない"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&media_segment)
        .expect("cbcs の constant IV トラックの senc を持つセグメントの処理に失敗した");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    assert_eq!(
        samples[0].encryption_info,
        Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: Some(ROTATED_KID_A),
            // `tenc` の既定 constant IV と同じ値は None に正規化される
            constant_iv: None,
        }),
        "senc を持つ経路で 1 番目のサンプルの実効値が一致しない"
    );
    assert_eq!(
        samples[1].encryption_info,
        Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: Some(ROTATED_KID_B),
            constant_iv: Some(rotated_constant_iv),
        }),
        "senc を持つ経路で 2 番目のサンプルの実効値が一致しない"
    );
}

/// `cbcs` 以外のスキームで `seig` の constant IV を持つ入力が Unsupported になること
///
/// `cenc` / `cbc1` / `cens` のスキーム定義では constant IV が認められていない。
#[test]
fn seig_constant_iv_with_non_cbcs_scheme_is_unsupported() {
    let default_constant_iv = vec![0x77; 8];
    for (scheme_type, pattern) in [
        (*b"cenc", None),
        (*b"cbc1", None),
        // `cens` はパターン暗号化を使うスキームなので `tenc` にパターン値が必要
        (*b"cens", Some((1u8, 9u8))),
    ] {
        let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
            create_encv_sample_entry_with_tenc_and_pattern(
                scheme_type,
                1,
                0,
                Some(default_constant_iv.clone()),
                pattern.map(|pattern| pattern.0),
                pattern.map(|pattern| pattern.1),
            ),
            vec![Some(SampleEncryptionInfo {
                iv: Vec::new(),
                subsamples: Vec::new(),
                kid: None,
                constant_iv: None,
            })],
        );
        let (crypt_byte_block, skip_byte_block) = pattern.unwrap_or((0, 0));
        let sgpd = build_seig_sgpd(
            &[build_seig_entry_with_pattern(
                crypt_byte_block,
                skip_byte_block,
                1,
                0,
                ROTATED_KID_A,
                Some(&default_constant_iv),
            )],
            None,
        );
        let sbgp = build_seig_sbgp(&[(1, 0x1_0001)]);
        let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

        let err = demux_sample_kids(&init_segment, &rewritten)
            .expect_err("cbcs 以外のスキームの seig の constant IV を解釈してしまった");
        assert_demux_decode_error(
            err,
            ErrorKind::Unsupported,
            "'cbcs' scheme",
            "cbcs 以外のスキームの constant IV",
        );
    }
}

/// per-sample IV かつ `tenc` にパターン値を持つトラックで `seig` の KID が
/// 切り替わる入力が Unsupported になること
///
/// `cens` の per-sample IV はパターン暗号化を使うため、`seig` の KID の
/// 切り替えは対象外である。
#[test]
fn seig_kid_rotation_with_pattern_per_sample_tenc_is_unsupported() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc_and_pattern(*b"cens", 1, 16, None, Some(1), Some(9)),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    // パターン値は `tenc` と一致させ、KID の切り替えだけを対象外にする
    let sgpd = build_seig_sgpd(
        &[build_seig_entry_with_pattern(
            1,
            9,
            1,
            16,
            ROTATED_KID_A,
            None,
        )],
        Some(20),
    );
    let sbgp = build_seig_sbgp(&[(1, 0x1_0001)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("パターン暗号化を使う per-sample IV トラックの KID 切り替えを解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::Unsupported,
        "KID rotation",
        "パターン暗号化を使う per-sample IV トラックの KID 切り替え",
    );
}

/// `tenc` にパターン暗号化パラメーターを持つトラックで、`seig` のパターン値が
/// `tenc` と異なる入力が Unsupported になること
///
/// `seig` のパターン値は `tenc` と一致しなければならず、上書きは対象外である。
#[test]
fn seig_pattern_override_is_unsupported() {
    // `create_encv_sample_entry()` の `tenc` は `cens` かつパターン値 (1, 9) を持つ
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    // `tenc` のパターン値 (1, 9) に対して 0 / 0 を書いた `seig` を作る
    let sgpd = build_seig_sgpd(&[build_seig_entry(1, 16, ROTATED_KID_A, None)], Some(20));
    let sbgp = build_seig_sbgp(&[(1, 0x1_0001)]);
    let rewritten = add_traf_sample_group_boxes(&media_segment, vec![sgpd, sbgp]);

    let err = demux_sample_kids(&init_segment, &rewritten)
        .expect_err("パターン暗号化パラメーターを上書きする seig を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::Unsupported,
        "do not match tenc",
        "パターン暗号化パラメーターの上書き",
    );
}

/// `senc` の version が 0 以外の入力が InvalidData になること
#[test]
fn senc_version_1_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_senc_version(&media_segment, 1);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("version 1 の senc を解釈してしまった");
    match err {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidData,
                "エラー種別が InvalidData ではない (reason={})",
                error.reason,
            );
            assert!(
                error.reason.contains("Unsupported SencBox version"),
                "senc のバージョンの検査とは別のエラーである (reason={})",
                error.reason,
            );
        }
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
}

/// `saiz` の `aux_info_type_parameter` が 0 以外の入力が InvalidData になること
#[test]
fn saiz_non_zero_aux_info_type_parameter_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    // version 0, flags 0x000001 (aux_info_type あり), aux_info_type 'cenc',
    // aux_info_type_parameter 1
    let mut payload = vec![0x00, 0x00, 0x00, 0x01];
    payload.extend_from_slice(b"cenc");
    payload.extend_from_slice(&1u32.to_be_bytes());
    payload.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
    let rewritten = replace_traf_unknown_box(
        &media_segment,
        *b"saiz",
        build_unknown_box(*b"saiz", payload),
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("aux_info_type_parameter が 0 以外の saiz を解釈してしまった");
    match err {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidData,
                "エラー種別が InvalidData ではない (reason={})",
                error.reason,
            );
            assert!(
                error.reason.contains("aux_info_type_parameter must be 0"),
                "パラメーターの検査とは別のエラーである (reason={})",
                error.reason,
            );
        }
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
}

/// `saio` の `aux_info_type_parameter` が 0 以外の入力が InvalidData になること
#[test]
fn saio_non_zero_aux_info_type_parameter_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    // version 0, flags 0x000001 (aux_info_type あり), aux_info_type 'cenc',
    // aux_info_type_parameter 1, entry_count 0
    let mut payload = vec![0x00, 0x00, 0x00, 0x01];
    payload.extend_from_slice(b"cenc");
    payload.extend_from_slice(&1u32.to_be_bytes());
    payload.extend_from_slice(&0u32.to_be_bytes());
    let rewritten = replace_traf_unknown_box(
        &media_segment,
        *b"saio",
        build_unknown_box(*b"saio", payload),
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("aux_info_type_parameter が 0 以外の saio を解釈してしまった");
    match err {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidData,
                "エラー種別が InvalidData ではない (reason={})",
                error.reason,
            );
            assert!(
                error.reason.contains("aux_info_type_parameter must be 0"),
                "パラメーターの検査とは別のエラーである (reason={})",
                error.reason,
            );
        }
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
}

/// 複数の暗号化トラックがあるセグメントでも、`traf` ごとの `saio` offset が正しく解決されること
///
/// 映像 (IV 16 バイト) と音声 (IV 8 バイト) の `traf` が並ぶセグメントを作り、
/// それぞれのサンプルに別々の暗号化情報が復元されることを確認する。
#[test]
fn demuxes_encryption_info_for_multiple_encrypted_tracks() {
    let video_encryption = SampleEncryptionInfo {
        iv: vec![0x11; 16],
        subsamples: vec![Subsample {
            bytes_of_clear_data: 5,
            bytes_of_protected_data: 10,
        }],
        kid: None,
        constant_iv: None,
    };
    let audio_encryption = SampleEncryptionInfo {
        iv: vec![0x22; 8],
        subsamples: vec![Subsample {
            bytes_of_clear_data: 3,
            bytes_of_protected_data: 4,
        }],
        kid: None,
        constant_iv: None,
    };
    let video_size = 16usize;
    let audio_size = 8usize;
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut media_segment = muxer
        .create_media_segment_metadata(&[
            create_encrypted_video_sample(
                create_encv_sample_entry(320, 240),
                Some(video_encryption.clone()),
                0,
            ),
            Sample {
                track_kind: TrackKind::Audio,
                timescale: NonZeroU32::new(AUDIO_TIMESCALE).expect("タイムスケールは非ゼロ"),
                sample_entry: Some(create_enca_sample_entry()),
                duration: 960,
                keyframe: true,
                composition_time_offset: None,
                data_offset: video_size as u64,
                data_size: audio_size,
                encryption_info: Some(audio_encryption.clone()),
            },
        ])
        .expect("複数トラックの暗号化サンプルのメディアセグメントの作成に失敗した");
    media_segment.extend_from_slice(&vec![0u8; video_size + audio_size]);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("暗号化サンプルの init セグメントの作成に失敗した");

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&media_segment)
        .expect("複数トラックの暗号化サンプルの処理に失敗した");
    assert_eq!(samples.len(), 2);
    for sample in &samples {
        let expected = match sample.track.kind {
            TrackKind::Video => &video_encryption,
            TrackKind::Audio => &audio_encryption,
            TrackKind::Subtitle => panic!("字幕トラックは作っていない"),
        };
        assert_eq!(
            sample.encryption_info.as_ref(),
            Some(expected),
            "traf ごとの暗号化情報が正しく解決されていない (kind={:?})",
            sample.track.kind,
        );
    }
}

/// `senc` があっても、`saiz` / `saio` を持つ `traf` に `base_data_offset` も
/// `default_base_is_moof` も無い入力が InvalidData になること
///
/// 仕様上、`saiz` / `saio` の SAI の位置は `tfhd` の base data offset と同じ基準で解決するため、
/// どちらの基準も無い入力は不正になる。
#[test]
fn saiz_saio_without_base_data_offset_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let (mut moof_box, old_moof_size) =
        MoofBox::decode(&media_segment).expect("moof のデコードに失敗した");
    let traf_box = &mut moof_box.traf_boxes[0];
    traf_box.tfhd_box.default_base_is_moof = false;
    assert_eq!(
        traf_box.tfhd_box.base_data_offset, None,
        "mux は base_data_offset を明示しない"
    );
    let moof_bytes = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    assert_eq!(
        moof_bytes.len(),
        old_moof_size,
        "フラグの書き換えで moof のサイズは変わらない"
    );
    let mut rewritten = moof_bytes;
    rewritten.extend_from_slice(&media_segment[old_moof_size..]);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("base の無い saiz / saio を解釈してしまった");
    match err {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidData,
                "エラー種別が InvalidData ではない (reason={})",
                error.reason,
            );
            assert!(
                error
                    .reason
                    .contains("saiz/saio require base_data_offset or default_base_is_moof"),
                "base の検査とは別のエラーである (reason={})",
                error.reason,
            );
        }
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
}

// ===== CENC 以外の保護スキームと汎用 SAI の扱い =====

/// init セグメントの `encv` / `enca` 内の `schm.scheme_type` を書き換える
///
/// `schm` のペイロードは FullBox ヘッダー (4 バイト) の後に `scheme_type` (4 バイト) が
/// 並ぶ。ボックス種別の 4 バイトの直後から数えて 8 バイト目が `scheme_type` になる。
/// サイズは変わらないため、ほかのボックスの位置を補正する必要はない。
fn rewrite_init_scheme_type(init_segment: &[u8], scheme_type: [u8; 4]) -> Vec<u8> {
    let mut result = init_segment.to_vec();
    let position = result
        .windows(4)
        .position(|window| window == b"schm")
        .expect("init セグメントに schm が見つからない");
    // `schm` のボックス種別 (4 バイト) + FullBox ヘッダー (4 バイト) の後ろ
    let scheme_type_start = position + 8;
    result[scheme_type_start..scheme_type_start + 4].copy_from_slice(&scheme_type);
    result
}

/// `tenc` を持つが CENC 系以外の保護スキームのトラックが Unsupported になること
///
/// 平文として返すと、暗号化されたサンプルを復号せずに呼び出し元へ渡してしまう。
#[test]
fn non_cenc_protection_scheme_is_unsupported() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    // `EncvBox::encode` は CENC 系以外のスキームを書き出せないため、
    // エンコード済みの init セグメントの `schm.scheme_type` だけを書き換える
    let init_segment = rewrite_init_scheme_type(&init_segment, *b"piff");

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&media_segment)
        .expect_err("CENC 以外の保護スキームを持つトラックを平文として解釈してしまった");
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

/// 保護されていないトラックの `saiz` / `saio` が、CENC 系以外の `aux_info_type` なら
/// 無視されること
///
/// 汎用 SAI は CENC 以外の用途でも使われるため、`aux_info_type` が CENC 系でなければ
/// エラーにせず、暗号化情報なしのサンプルとして返す。
#[test]
fn generic_sai_with_non_cenc_aux_info_type_is_ignored() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // 汎用 SAI を表す `saiz` / `saio`。`aux_info_type` は CENC 系ではない 'abcd' にする
    let saiz_box = SaizBox {
        aux_info_type: Some(*b"abcd"),
        aux_info_type_parameter: 0,
        default_sample_info_size: 0,
        sample_count: 1,
        sample_info_sizes: vec![0],
    };
    let saio_box = SaioBox {
        version: 0,
        aux_info_type: Some(*b"abcd"),
        aux_info_type_parameter: 0,
        offsets: vec![0],
    };
    let rewritten = rewrite_media_segment_moof(&media_segment, move |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.unknown_boxes.push(unknown_box_from_bytes(
            saiz_box
                .encode_to_vec()
                .expect("saiz のエンコードに失敗した"),
        ));
        traf_box.unknown_boxes.push(unknown_box_from_bytes(
            saio_box
                .encode_to_vec()
                .expect("saio のエンコードに失敗した"),
        ));
    });

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("汎用 SAI を持つ保護されていないトラックの処理に失敗した");
    assert_eq!(samples.len(), 1, "サンプルが 1 つ返る");
    assert!(
        samples[0].encryption_info.is_none(),
        "無視した汎用 SAI を暗号化情報として解釈してしまった"
    );
}

// ===== サンプル総数と暗号化情報の解決順序 =====

/// constant IV のトラックが巨大な `sample_count` を宣言していても、
/// サンプル数分の暗号化情報を確保せずに InvalidData になること
///
/// 暗号化情報をサンプルごとの `Vec` で確保する実装では、この小さな入力から
/// 数 GB のメモリを確保してしまう。constant IV は全サンプルで同じ暗号化情報を
/// 共有できるため、`mdat` の範囲検査より前に、1 回の呼び出しで返すサンプルの
/// 総数を入力のバイト数以下に制限する検査でエラーになることを固定する。
#[test]
fn constant_iv_with_huge_sample_count_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cbc1", 1, 0, Some(vec![0x77; 8])),
        vec![Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    // constant IV では SAI が無くても暗号化情報を復元できるため、SAI をすべて削除する
    let no_sai_segment = remove_all_sample_aux_info(&media_segment);
    let rewritten = rewrite_media_segment_moof(&no_sai_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        // サンプルサイズを `mdat` のサイズより大きくし、`mdat` の範囲検査より前に
        // 合計サンプル数の上限の検査でエラーにする
        traf_box.tfhd_box.default_sample_size = Some(1_000_000);
        let mut huge_trun_box = traf_box.trun_boxes[0].clone();
        huge_trun_box.samples = TrunSamples::CountOnly(16_777_216);
        // 合計 67,108,864 サンプルを宣言する小さな `moof` にする
        traf_box.trun_boxes = vec![huge_trun_box; 4];
    });

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("巨大な sample_count を宣言する入力を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "合計サンプル数の上限",
    );
}

/// 巨大な `sample_count` を宣言する `saiz` / `saio` の入力が、
/// 暗号化情報の解決より前に総数検査で InvalidData になること
///
/// この入力は `data` のバイト数より大きなサンプル数を宣言しているため、
/// SAI の上限を検査する前に、サンプル総数の上限で拒否される。
#[test]
fn per_sample_sai_with_huge_sample_count_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    // `saiz` の `default_sample_info_size` を 1 にすると、`sample_info_sizes` を
    // 持たなくてもサンプル数分の SAI 長を宣言できる
    const HUGE_SAMPLE_COUNT: u32 = 16_777_216;
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        // `senc` を削除し、`saiz` / `saio` だけで SAI を指す構成にする
        traf_box
            .unknown_boxes
            .retain(|unknown_box| unknown_box.box_type.as_bytes() != b"senc");
        let mut huge_trun_box = traf_box.trun_boxes[0].clone();
        huge_trun_box.samples = TrunSamples::CountOnly(HUGE_SAMPLE_COUNT);
        traf_box.trun_boxes = vec![huge_trun_box];
        let saiz_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"saiz")
            .expect("traf に saiz が見つからない");
        let saiz_box = SaizBox {
            aux_info_type: None,
            aux_info_type_parameter: 0,
            default_sample_info_size: 1,
            sample_count: HUGE_SAMPLE_COUNT,
            sample_info_sizes: Vec::new(),
        };
        traf_box.unknown_boxes[saiz_index] = unknown_box_from_bytes(
            saiz_box
                .encode_to_vec()
                .expect("saiz のエンコードに失敗した"),
        );
    });

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("入力サイズに比例しない sample_count を宣言する入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "暗号化情報の解決より前の総数検査",
    );
}

/// `senc` の件数と `traf` の件数が一致しない入力でも、暗号化情報の解決より前に
/// 総数検査で InvalidData になること
#[test]
fn total_sample_count_check_precedes_senc_sample_count_validation() {
    const SAMPLE_COUNT: u32 = 1_048_576;

    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        // `senc` は 1 件のまま残し、`trun` だけを 1,048,576 件にする
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(SAMPLE_COUNT);
    });
    assert!(
        rewritten.len() < SAMPLE_COUNT as usize,
        "入力のバイト数が宣言するサンプル数より小さい"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("senc と traf の件数が一致しない入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "senc の件数照合より前の総数検査",
    );
}

/// `senc` と `traf` の件数がともに 1,048,576 件でも、入力が短ければ
/// `senc` をデコードせずに総数検査で InvalidData になること
#[test]
fn total_sample_count_check_precedes_senc_decode_with_matching_count() {
    const SAMPLE_COUNT: u32 = 1_048_576;

    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        let senc_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
            .expect("traf に senc が見つからない");
        // IV を含まない 16 バイトの `senc` で 1,048,576 件を宣言する。
        // 実際のトラックは per-sample IV 16 バイトなので、解決すると不足になる
        traf_box.unknown_boxes[senc_index] = build_count_only_senc_box(SAMPLE_COUNT);
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(SAMPLE_COUNT);
    });
    assert!(
        rewritten.len() < SAMPLE_COUNT as usize,
        "入力のバイト数が宣言するサンプル数より小さい"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("短い入力で一致する大量の senc サンプルをデコードしてしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "senc のデコードより前の総数検査",
    );
}

/// 指定した最小長に達するよう、メディアセグメントの先頭に `free` ボックスを置く
fn prepend_free_box_to_min_len(segment: &[u8], min_len: usize) -> Vec<u8> {
    let free_size = min_len
        .saturating_sub(segment.len())
        .max(BoxHeader::MIN_SIZE);
    let free_size_u32 = u32::try_from(free_size).expect("テスト用の free のサイズが u32 に収まる");
    let mut result = Vec::with_capacity(free_size + segment.len());
    result.extend_from_slice(&free_size_u32.to_be_bytes());
    result.extend_from_slice(b"free");
    result.resize(free_size, 0);
    result.extend_from_slice(segment);
    result
}

/// version 0、flags 0、指定件数の `senc` ボックスを組み立てる
fn build_count_only_senc_box(sample_count: u32) -> UnknownBox {
    let mut payload = Vec::new();
    payload.extend_from_slice(&0u32.to_be_bytes());
    payload.extend_from_slice(&sample_count.to_be_bytes());
    build_unknown_box(*b"senc", payload)
}

/// `trun` と `saiz` が 1,048,577 件を宣言し、`data` のバイト数がその件数以上ある場合は、
/// `senc` なしの SAI 件数上限で InvalidData になること
#[test]
fn per_sample_sai_limit_is_checked_when_total_sample_count_within_data_size() {
    const SAMPLE_COUNT: u32 = 1_048_577;

    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        // `senc` を削除し、`saiz` / `saio` だけで SAI を指す構成にする
        traf_box
            .unknown_boxes
            .retain(|unknown_box| unknown_box.box_type.as_bytes() != b"senc");
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(SAMPLE_COUNT);
        let saiz_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"saiz")
            .expect("traf に saiz が見つからない");
        let saiz_box = SaizBox {
            aux_info_type: None,
            aux_info_type_parameter: 0,
            default_sample_info_size: 1,
            sample_count: SAMPLE_COUNT,
            sample_info_sizes: Vec::new(),
        };
        traf_box.unknown_boxes[saiz_index] = unknown_box_from_bytes(
            saiz_box
                .encode_to_vec()
                .expect("saiz のエンコードに失敗した"),
        );
    });
    // サンプル数の予算は入力長の 1 / SAMPLE_BUDGET_DIVISOR なので、
    // 予算で先に拒否されないよう入力長を 4 倍にする
    let padded_min_len = SAMPLE_COUNT as usize * SAMPLE_BUDGET_DIVISOR;
    let padded = prepend_free_box_to_min_len(&rewritten, padded_min_len);
    assert_eq!(
        padded.len(),
        padded_min_len,
        "data の長さをサンプル数の 4 倍と等しくする"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&padded)
        .expect_err("SAI の件数上限を超える入力を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "sample auxiliary information sample count",
        "SAI の件数上限",
    );
}

/// 総数が入力のバイト数以下なら、`senc` の件数不一致は暗号化情報の解決時に検出されること
#[test]
fn senc_sample_count_mismatch_is_invalid_data_when_total_within_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        // `senc` は 1 件のまま残し、`trun` だけを 2 件にする
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(2);
    });
    assert!(
        rewritten.len() >= 2,
        "入力のバイト数が 2 件のサンプル数以上ある"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("senc と traf の件数が一致しない入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "senc sample count",
        "総数検査を通った後の senc の件数照合",
    );
}

/// `senc` が `SencSamples::CountOnly` の場合も、`traf` のサンプル数と一致しなければ
/// InvalidData になること
#[test]
fn count_only_senc_sample_count_mismatch_is_invalid_data() {
    let sample_entry = create_encv_sample_entry_with_tenc_and_pattern(
        *b"cbcs",
        1,
        0,
        Some(vec![0x77; 16]),
        Some(1),
        Some(9),
    );
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        sample_entry,
        vec![Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        let senc_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
            .expect("traf に senc が見つからない");
        // `senc` は CountOnly 2 件、`trun` は 3 件にして件数を一致させない
        traf_box.unknown_boxes[senc_index] = build_count_only_senc_box(2);
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(3);
    });
    assert!(
        rewritten.len() >= 3,
        "入力のバイト数が 3 件のサンプル数以上ある"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("CountOnly の senc と traf の件数が一致しない入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "senc sample count",
        "CountOnly の senc の件数照合",
    );
}

/// 総数が入力のバイト数以下なら、`saiz` の件数不一致は暗号化情報の解決時に検出されること
#[test]
fn saiz_sample_count_mismatch_is_invalid_data_when_total_within_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        // `senc` を削除し、`saiz` は 1 件のまま残して `trun` だけを 2 件にする
        traf_box
            .unknown_boxes
            .retain(|unknown_box| unknown_box.box_type.as_bytes() != b"senc");
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(2);
    });
    assert!(
        rewritten.len() >= 2,
        "入力のバイト数が 2 件のサンプル数以上ある"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("saiz と traf の件数が一致しない入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "saiz sample count",
        "総数検査を通った後の saiz の件数照合",
    );
}

/// constant IV の `senc` が独自の件数上限を超える件数を宣言していても、
/// 入力が短ければ `SencBox` の上限より先に総数検査で InvalidData になること
#[test]
fn total_sample_count_check_precedes_senc_limit_for_constant_iv() {
    const SAMPLE_COUNT: u32 = 1_048_577;

    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cbc1", 1, 0, Some(vec![0x77; 8])),
        vec![Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        let senc_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
            .expect("traf に senc が見つからない");
        // IV を含まない 16 バイトの `senc` で、`SencBox` の独自上限を超える件数を宣言する
        traf_box.unknown_boxes[senc_index] = build_count_only_senc_box(SAMPLE_COUNT);
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(SAMPLE_COUNT);
    });
    assert!(
        rewritten.len() < SAMPLE_COUNT as usize,
        "入力のバイト数が宣言するサンプル数より小さい"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("短い入力で大量の constant IV サンプルをデコードしてしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "SencBox の独自上限より前の総数検査",
    );
}

/// constant IV の `senc` が独自上限を超える件数を宣言し、入力長がその件数以上ある場合は、
/// 総数検査を通った後に `SencBox` の独自上限で InvalidData になること
#[test]
fn senc_limit_is_checked_when_total_sample_count_within_data_size() {
    const SAMPLE_COUNT: u32 = 1_048_577;

    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cbc1", 1, 0, Some(vec![0x77; 8])),
        vec![Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        let senc_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
            .expect("traf に senc が見つからない");
        traf_box.unknown_boxes[senc_index] = build_count_only_senc_box(SAMPLE_COUNT);
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(SAMPLE_COUNT);
    });
    // サンプル数の予算は入力長の 1 / SAMPLE_BUDGET_DIVISOR なので、
    // 予算で先に拒否されないよう入力長を 4 倍にする
    let padded_min_len = SAMPLE_COUNT as usize * SAMPLE_BUDGET_DIVISOR;
    let padded = prepend_free_box_to_min_len(&rewritten, padded_min_len);
    assert_eq!(
        padded.len(),
        padded_min_len,
        "data の長さをサンプル数の 4 倍と等しくする"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&padded)
        .expect_err("SencBox の件数上限を超える constant IV の入力を解釈してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "SencBox sample count exceeds maximum allowed when samples have no auxiliary information",
        "総数検査を通った後の SencBox の独自上限",
    );
}

/// 複数の `trun` の合計が入力のバイト数を超える場合は、`senc` を解決せずに
/// 総数検査で InvalidData になること
#[test]
fn total_sample_count_check_precedes_encryption_for_multiple_truns() {
    const HUGE_SAMPLE_COUNT: u32 = 1_048_576;

    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        let base_trun = traf_box.trun_boxes[0].clone();
        let mut first_trun = base_trun.clone();
        first_trun.samples = TrunSamples::CountOnly(1);
        let mut second_trun = base_trun;
        second_trun.samples = TrunSamples::CountOnly(HUGE_SAMPLE_COUNT);
        traf_box.trun_boxes = vec![first_trun, second_trun];
    });
    assert!(
        rewritten.len() < (HUGE_SAMPLE_COUNT + 1) as usize,
        "入力のバイト数が 2 つの trun の合計サンプル数より小さい"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("複数の trun の合計が入力長を超える入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "複数の trun の合計に対する暗号化情報解決前の総数検査",
    );
}

/// `trun` のサンプル数は小さく `senc` の宣言件数だけが過大な場合は、
/// 総数検査では拒否せず、`SencBox` の独自上限で InvalidData になること
#[test]
fn senc_declared_count_only_excess_is_checked_by_senc_limit() {
    const SAMPLE_COUNT: u32 = 1_048_577;

    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cbc1", 1, 0, Some(vec![0x77; 8])),
        vec![Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        let senc_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
            .expect("traf に senc が見つからない");
        // `trun` は 1 件のまま、`senc` の宣言件数だけを大きくする
        traf_box.unknown_boxes[senc_index] = build_count_only_senc_box(SAMPLE_COUNT);
    });
    assert!(
        rewritten.len() < SAMPLE_COUNT as usize,
        "入力のバイト数が senc の宣言件数より小さい"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("trun の件数は小さいが senc の宣言件数が過大な入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "SencBox sample count exceeds maximum allowed when samples have no auxiliary information",
        "trun ではなく senc の宣言件数だけが過大な入力",
    );
}

/// 2 つ目の `traf` で累積サンプル数が入力のバイト数を超える場合は、
/// その `traf` の `senc` を解決せずに総数検査で InvalidData になること
#[test]
fn total_sample_count_check_precedes_encryption_for_multiple_trafs() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    // `CountOnly` の件数を変えてもデータの長さは変わらないため、まず 0 件で長さを求める
    let base_segment = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let base_traf = moof_box.traf_boxes[0].clone();
        let mut first_traf = base_traf.clone();
        first_traf.trun_boxes[0].samples = TrunSamples::CountOnly(0);
        let mut second_traf = base_traf;
        second_traf.trun_boxes[0].samples = TrunSamples::CountOnly(0);
        moof_box.traf_boxes = vec![first_traf, second_traf];
    });
    let segment_len = base_segment.len();
    let per_traf_count = u32::try_from(segment_len).expect("テスト用のセグメント長は u32 に収まる");

    // 1 つ目は 1 件、2 つ目は入力長と等しい件数にし、合計が入力長を超えるようにする。
    // 各 traf 単体では入力長以下なので、累積を検査しない実装では 2 つ目の senc 解決に進む
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let base_traf = moof_box.traf_boxes[0].clone();
        let mut first_traf = base_traf.clone();
        first_traf.trun_boxes[0].samples = TrunSamples::CountOnly(1);
        let mut second_traf = base_traf;
        second_traf.trun_boxes[0].samples = TrunSamples::CountOnly(per_traf_count);
        moof_box.traf_boxes = vec![first_traf, second_traf];
        // 1 つ目の traf は `senc` と整合するように `saio` の位置を合わせる。
        // 2 つ目の traf は `senc` の解決より前に累積サンプル数の検査で拒否される
        point_saio_to_senc_sai(moof_box, 0);
        point_saio_to_senc_sai(moof_box, 1);
    });
    assert_eq!(
        rewritten.len(),
        segment_len,
        "CountOnly の件数を変えても入力の長さは変わらない"
    );
    assert!(
        1 + per_traf_count as usize > rewritten.len(),
        "2 つの traf の合計サンプル数が入力のバイト数を超える"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("複数の traf にわたる累積サンプル数が入力長を超える入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "複数の traf にわたる暗号化情報解決前の累積総数検査",
    );
}

// ===== 複数の trun と saiz.default_sample_info_size =====

/// `saiz` / `saio` を書き換えるときに `saio` へ書く offset の決め方
#[derive(Debug, Clone, Copy)]
enum SaioOffsetMode {
    /// 全サンプルの SAI が連続していることを示す 1 個の offset
    Single,

    /// `trun` ごとの最初の SAI を指す offset
    PerTrun,

    /// `trun` の数と一致しない個数の offset (エラーパスのテスト用)
    InvalidCount(usize),
}

/// `trun` に含まれるサンプル数を返す
fn trun_sample_count(trun_box: &TrunBox) -> usize {
    match &trun_box.samples {
        TrunSamples::CountOnly(sample_count) => *sample_count as usize,
        TrunSamples::PerSample(columns) => columns.len(),
    }
}

/// エンコード済みのボックスバイト列を [`UnknownBox`] に変換する
fn unknown_box_from_bytes(bytes: Vec<u8>) -> UnknownBox {
    let (unknown_box, size) =
        UnknownBox::decode(&bytes).expect("エンコード済みボックスのデコードに失敗した");
    assert_eq!(
        size,
        bytes.len(),
        "エンコード結果が複数のボックスを含んでいる"
    );
    unknown_box
}

/// エンコード済みの `moof` から、指定した `traf` の `senc` の SAI 先頭位置を返す
///
/// 位置は `moof` 先頭からのバイト数である。`senc` が無い場合は `None` を返す。
/// ボックスヘッダーの実際の長さを使うため、`largesize` の `senc` にも対応する。
fn moof_relative_senc_sai_offset(moof_bytes: &[u8], traf_index: usize) -> Option<usize> {
    let (moof_header, moof_header_size) =
        BoxHeader::decode(moof_bytes).expect("moof ヘッダーのデコードに失敗した");
    assert_eq!(
        moof_header.box_type,
        MoofBox::TYPE,
        "moof 以外のボックスが渡された"
    );
    let mut offset = moof_header_size;
    let mut current_traf = 0usize;
    while offset < moof_bytes.len() {
        let (header, header_size) = BoxHeader::decode(&moof_bytes[offset..])
            .expect("moof の子ボックスのヘッダーを読めない");
        let box_size = usize::try_from(header.box_size.get())
            .expect("moof の子ボックスのサイズが usize に収まる");
        let box_end = offset
            .checked_add(box_size)
            .expect("moof の子ボックスの終端が usize に収まる");
        if header.box_type.as_bytes() == b"traf" {
            if current_traf == traf_index {
                let mut child_offset = offset
                    .checked_add(header_size)
                    .expect("traf の子ボックスの開始位置が usize に収まる");
                while child_offset < box_end {
                    let (child_header, child_header_size) =
                        BoxHeader::decode(&moof_bytes[child_offset..box_end])
                            .expect("traf の子ボックスのヘッダーを読めない");
                    let child_size = usize::try_from(child_header.box_size.get())
                        .expect("traf の子ボックスのサイズが usize に収まる");
                    if child_header.box_type.as_bytes() == b"senc" {
                        // SAI はボックスヘッダー + FullBox ヘッダー 4 バイト +
                        // sample_count 4 バイトの後ろから始まる
                        return Some(child_offset + child_header_size + 8);
                    }
                    child_offset = child_offset
                        .checked_add(child_size)
                        .expect("traf の子ボックスの終端が usize に収まる");
                }
                return None;
            }
            current_traf += 1;
        }
        offset = box_end;
    }
    None
}

/// 指定した `traf` の `saio` の offset を、その `traf` の `senc` の SAI 先頭に揃える
///
/// `saio` の offset が 1 個のときだけ使う。`senc` や `trun` を書き換えて位置関係が
/// 変わった後に呼び出すこと。
fn point_saio_to_senc_sai(moof_box: &mut MoofBox, traf_index: usize) {
    let moof_bytes = moof_box
        .encode_to_vec()
        .expect("saio を書き換える前の moof のエンコードに失敗した");
    let sai_offset = moof_relative_senc_sai_offset(&moof_bytes, traf_index)
        .expect("traf に senc が見つからない");
    let traf_box = &mut moof_box.traf_boxes[traf_index];
    let saio_index = traf_box
        .unknown_boxes
        .iter()
        .position(|unknown_box| unknown_box.box_type.as_bytes() == b"saio")
        .expect("traf に saio が見つからない");
    let (mut saio_box, _) = SaioBox::decode(
        &traf_box.unknown_boxes[saio_index]
            .encode_to_vec()
            .expect("saio のエンコードに失敗した"),
    )
    .expect("saio のデコードに失敗した");
    assert_eq!(
        saio_box.offsets.len(),
        1,
        "このヘルパーは offset が 1 個の saio だけを扱う"
    );
    saio_box.offsets = vec![u64::try_from(sai_offset).expect("senc の SAI 位置が u64 に収まる")];
    traf_box.unknown_boxes[saio_index] = unknown_box_from_bytes(
        saio_box
            .encode_to_vec()
            .expect("saio のエンコードに失敗した"),
    );
}

/// 最初の `traf` の `saio` の offset を書き換える
///
/// offset の個数を変えないため、書き換えても `moof` のサイズは変わらない。
fn replace_saio_offsets(moof_box: &mut MoofBox, offsets: &[usize]) {
    let traf_box = &mut moof_box.traf_boxes[0];
    let index = traf_box
        .unknown_boxes
        .iter()
        .position(|unknown_box| unknown_box.box_type.as_bytes() == b"saio")
        .expect("traf に saio が見つからない");
    let (mut saio_box, _) = SaioBox::decode(
        &traf_box.unknown_boxes[index]
            .encode_to_vec()
            .expect("saio のエンコードに失敗した"),
    )
    .expect("saio のデコードに失敗した");
    saio_box.offsets = offsets
        .iter()
        .map(|offset| u64::try_from(*offset).expect("テスト用の offset は u64 に収まる"))
        .collect();
    traf_box.unknown_boxes[index] = unknown_box_from_bytes(
        saio_box
            .encode_to_vec()
            .expect("saio のエンコードに失敗した"),
    );
}

/// `senc` を削除して SAI を `mdat` の後ろへ移し、`trun` と `saiz` / `saio` を
/// 指定どおりに書き換えたメディアセグメントを返す
///
/// - `split_truns`: `true` なら各サンプルを別々の `trun` に分ける
/// - `default_sample_info_size`: `saiz` の既定 SAI 長。0 なら `sample_info_sizes` を並べる
/// - `sample_info_sizes`: `default_sample_info_size` が 0 の場合の、サンプル順の SAI 長
/// - `saio_offset_mode`: `saio` に書く offset の決め方
///
/// SAI の内容は `senc` のサンプルごとの領域をそのまま使う。
fn rewrite_sai_layout(
    segment: &[u8],
    split_truns: bool,
    default_sample_info_size: u8,
    sample_info_sizes: &[u8],
    saio_offset_mode: SaioOffsetMode,
) -> Vec<u8> {
    let (mut moof_box, old_moof_size) =
        MoofBox::decode(segment).expect("moof のデコードに失敗した");
    let (mdat_header_size, mdat_payload_size) =
        mdat_header_and_payload_size(segment, old_moof_size);
    let payload_start = old_moof_size + mdat_header_size;
    let payload = &segment[payload_start..payload_start + mdat_payload_size];
    let sai_bytes = extract_senc_sai_bytes(segment);

    // `trun` をサンプルごとに分ける。`data_offset` は先頭の `trun` にだけ残し、
    // それ以外は直前の run のデータ末尾から続くものとして省略する
    if split_truns {
        let traf_box = &mut moof_box.traf_boxes[0];
        assert_eq!(
            traf_box.trun_boxes.len(),
            1,
            "テストは分割前の trun が 1 個であることを前提にする"
        );
        let trun_box = traf_box.trun_boxes[0].clone();
        let TrunSamples::PerSample(columns) = &trun_box.samples else {
            panic!("テストはサンプル行を持つ trun を前提にする");
        };
        let mut split_trun_boxes = Vec::new();
        for (index, row) in columns.iter().enumerate() {
            let mut split_trun_box = trun_box.clone();
            split_trun_box.samples =
                TrunSamples::try_from_rows(vec![row]).expect("1 行のサンプル行は構築できる");
            split_trun_box.data_offset = if index == 0 {
                trun_box.data_offset
            } else {
                None
            };
            split_trun_boxes.push(split_trun_box);
        }
        traf_box.trun_boxes = split_trun_boxes;
    }

    let total_sample_count = moof_box.traf_boxes[0]
        .trun_boxes
        .iter()
        .map(trun_sample_count)
        .sum::<usize>();
    assert!(
        total_sample_count > 0,
        "テストは 1 件以上のサンプルを前提にする"
    );
    let sample_sai_sizes: Vec<usize> = if default_sample_info_size == 0 {
        sample_info_sizes
            .iter()
            .map(|size| usize::from(*size))
            .collect()
    } else {
        vec![usize::from(default_sample_info_size); total_sample_count]
    };
    assert_eq!(
        sample_sai_sizes.len(),
        total_sample_count,
        "sample_info_sizes の個数がサンプル数と一致しない"
    );
    let total_sai_size = sample_sai_sizes.iter().sum::<usize>();
    assert_eq!(
        total_sai_size,
        sai_bytes.len(),
        "SAI の長さが sample_info_sizes の合計と一致しない"
    );

    // `senc` / `saiz` / `saio` を削除し、書き換えた `saiz` / `saio` を末尾に追加する。
    // `saio` の offset は、moof のサイズが確定した後に書き換える
    {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.unknown_boxes.retain(|unknown_box| {
            let box_type = unknown_box.box_type.as_bytes();
            box_type != b"senc" && box_type != b"saiz" && box_type != b"saio"
        });
        let sample_count =
            u32::try_from(total_sample_count).expect("テスト用のサンプル数は u32 に収まる");
        let saiz_box = SaizBox {
            aux_info_type: None,
            aux_info_type_parameter: 0,
            default_sample_info_size,
            sample_count,
            sample_info_sizes: if default_sample_info_size == 0 {
                sample_info_sizes.to_vec()
            } else {
                Vec::new()
            },
        };
        traf_box.unknown_boxes.push(unknown_box_from_bytes(
            saiz_box
                .encode_to_vec()
                .expect("saiz のエンコードに失敗した"),
        ));
        let saio_offset_count = match saio_offset_mode {
            SaioOffsetMode::Single => 1,
            SaioOffsetMode::PerTrun => traf_box.trun_boxes.len(),
            SaioOffsetMode::InvalidCount(count) => count,
        };
        let saio_box = SaioBox {
            version: 0,
            aux_info_type: None,
            aux_info_type_parameter: 0,
            offsets: vec![0; saio_offset_count],
        };
        traf_box.unknown_boxes.push(unknown_box_from_bytes(
            saio_box
                .encode_to_vec()
                .expect("saio のエンコードに失敗した"),
        ));
    }

    // 仮の値でエンコードして moof のサイズを確定する。`saio` の offset と `trun` の
    // `data_offset` は固定長なので、値を書き換えてもサイズは変わらない
    let new_moof_size = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した")
        .len();
    let sample_data_start = new_moof_size + mdat_header_size;
    let sai_start = sample_data_start + mdat_payload_size;

    // サンプルごとの SAI の開始位置を求める
    let mut sample_sai_starts = Vec::new();
    let mut cursor = sai_start;
    for size in &sample_sai_sizes {
        sample_sai_starts.push(cursor);
        cursor += *size;
    }
    // `trun` ごとの最初のサンプルの SAI 開始位置を求める
    let mut trun_sai_starts = Vec::new();
    {
        let mut sample_index = 0;
        for trun_box in &moof_box.traf_boxes[0].trun_boxes {
            trun_sai_starts.push(sample_sai_starts[sample_index]);
            sample_index += trun_sample_count(trun_box);
        }
    }
    let saio_offsets: Vec<usize> = match saio_offset_mode {
        SaioOffsetMode::Single => vec![sample_sai_starts[0]],
        SaioOffsetMode::PerTrun => trun_sai_starts,
        // 個数が不正な場合は offset を使わないため、先頭から順に埋める
        SaioOffsetMode::InvalidCount(count) => (0..count)
            .map(|index| sample_sai_starts[index % sample_sai_starts.len()])
            .collect(),
    };
    replace_saio_offsets(&mut moof_box, &saio_offsets);

    // `trun` の `data_offset` を新しい `mdat` の位置に合わせる
    {
        let traf_box = &mut moof_box.traf_boxes[0];
        for (index, trun_box) in traf_box.trun_boxes.iter_mut().enumerate() {
            trun_box.data_offset = (index == 0).then_some(
                i32::try_from(sample_data_start).expect("テスト用の data_offset は i32 に収まる"),
            );
        }
    }

    let moof_bytes = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    assert_eq!(
        moof_bytes.len(),
        new_moof_size,
        "offset を書き換えても moof のサイズは変わらない"
    );

    let new_mdat_size = mdat_header_size + mdat_payload_size + total_sai_size;
    let mut mdat_header = segment[old_moof_size..payload_start].to_vec();
    mdat_header[..4].copy_from_slice(
        &u32::try_from(new_mdat_size)
            .expect("テスト用の mdat サイズは u32 に収まる")
            .to_be_bytes(),
    );

    let mut result = moof_bytes;
    result.extend_from_slice(&mdat_header);
    result.extend_from_slice(payload);
    result.extend_from_slice(&sai_bytes);
    result
}

/// サブサンプル暗号化のサンプル 2 個分の SAI 長を返す
///
/// 1 個目は IV 16 バイト + `subsample_count` 2 バイト + サブサンプル 1 個 (6 バイト)、
/// 2 個目は IV 16 バイト + `subsample_count` 2 バイトになる。
/// `senc` の flags は全サンプル共通なので、サブサンプルを持たないサンプルにも
/// `subsample_count` が入る。
fn subsample_sai_sizes() -> [u8; 2] {
    [24, 18]
}

/// `trun` が 2 個あり `saio` の offset も 2 個ある場合に、`trun` ごとに SAI が
/// 解決されること
#[test]
fn demuxes_encryption_info_from_two_truns_with_per_trun_saio_offsets() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        encryption_infos.clone(),
    );
    let rewritten = rewrite_sai_layout(
        &media_segment,
        true,
        0,
        &subsample_sai_sizes(),
        SaioOffsetMode::PerTrun,
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("2 個の trun と 2 個の saio offset を持つセグメントの処理に失敗した");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "trun ごとの saio offset から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `trun` が 2 個あり `saio` の offset が 1 個だけの場合に、全サンプルの SAI が
/// 連続しているものとして解決されること
#[test]
fn demuxes_encryption_info_from_two_truns_with_single_saio_offset() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        encryption_infos.clone(),
    );
    let rewritten = rewrite_sai_layout(
        &media_segment,
        true,
        0,
        &subsample_sai_sizes(),
        SaioOffsetMode::Single,
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("2 個の trun と 1 個の saio offset を持つセグメントの処理に失敗した");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "連続した SAI から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `saio` の offset の個数が 1 でも `trun` の数でもない入力が InvalidData になること
#[test]
fn invalid_saio_offset_count_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        two_subsample_encryption_infos(),
    );
    let rewritten = rewrite_sai_layout(
        &media_segment,
        true,
        0,
        &subsample_sai_sizes(),
        SaioOffsetMode::InvalidCount(3),
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("saio の offset の個数が不正な入力を解釈してしまった");
    match err {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidData,
                "エラー種別が InvalidData ではない (reason={})",
                error.reason,
            );
            assert!(
                error.reason.contains(
                    "saio offset count 3 must be 1 or equal to the number of trun boxes (2)"
                ),
                "offset の個数の検査とは別のエラーである (reason={})",
                error.reason,
            );
        }
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
}

/// `saiz.default_sample_info_size` が 0 以外の場合に、サンプルごとの長さを
/// 持たなくても暗号化情報が復元されること
#[test]
fn demuxes_encryption_info_with_default_sample_info_size() {
    let encryption_infos = vec![
        Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
        Some(SampleEncryptionInfo {
            iv: vec![0x22; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
    ];
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        encryption_infos.clone(),
    );
    // IV 16 バイトを持つサンプルで、サブサンプル暗号化ではないため SAI 長は全サンプル 16 バイトになる
    let rewritten = rewrite_sai_layout(&media_segment, false, 16, &[], SaioOffsetMode::Single);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("default_sample_info_size を持つセグメントの処理に失敗した");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "default_sample_info_size から復元した暗号化情報が入力と一致しない"
        );
    }
}

// ===== styp (セグメント種別ボックス) のテスト =====

/// テスト用の `styp` を組み立てる
///
/// `major_brand` を変えた値を複数作り、どの `styp` が採用されたかを区別できるようにする。
fn create_styp(major_brand: [u8; 4]) -> StypBox {
    StypBox {
        major_brand: Brand::new(major_brand),
        minor_version: 0,
        compatible_brands: vec![Brand::new(major_brand)],
    }
}

/// メディアセグメントの `styp` の指定方法
///
/// `SegmentMuxerOptions::styp` と `SegmentMuxerOptions::cmaf` は同時に指定できないため、
/// どちらか一方だけを指定できるようにする。
enum StypSource<'a> {
    /// `styp` ボックスをそのまま指定する
    Explicit(&'a StypBox),

    /// CMAF の構造ブランドとして muxer に `styp` を組み立てさせる
    Cmaf,
}

/// `styp` を持たせたメディアセグメントを作り、init セグメントとともに返す
///
/// `styp` の指定方法は `source` で切り替える。
fn build_segments_with_styp(source: StypSource<'_>) -> (Vec<u8>, Vec<u8>) {
    let payload = [0u8; 16];
    let options = match source {
        StypSource::Explicit(styp) => SegmentMuxerOptions {
            styp: Some(styp.clone()),
            ..Default::default()
        },
        StypSource::Cmaf => SegmentMuxerOptions {
            cmaf: Some(CmafTrackFileBrand::Cmfc),
            ..Default::default()
        },
    };
    let mut muxer =
        Fmp4SegmentMuxer::with_options(options).expect("Fmp4SegmentMuxer::with_options に失敗した");
    let mut media_segment = muxer
        .create_media_segment_metadata(&[create_video_sample(payload.len())])
        .expect("styp 付き media セグメントの作成に失敗した");
    media_segment.extend_from_slice(&payload);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");
    (init_segment, media_segment)
}

/// `styp` を指定したメディアセグメントを処理すると `styp()` からその値が取得できること
///
/// init セグメントの処理前とメディアセグメントの処理前は `None` になることも確認する。
#[test]
fn styp_value_is_available_after_media_segment() {
    let styp = create_styp(*b"msdh");
    let (init_segment, media_segment) = build_segments_with_styp(StypSource::Explicit(&styp));

    let mut demuxer = Fmp4SegmentDemuxer::new();
    assert!(
        demuxer.styp().is_none(),
        "init セグメントの処理前の styp() は None であるべき"
    );
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    assert!(
        demuxer.styp().is_none(),
        "メディアセグメントの処理前の styp() は None であるべき"
    );

    let samples = demuxer
        .handle_media_segment(&media_segment)
        .expect("styp 付きメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 1, "サンプルが 1 つ返る");
    assert_eq!(
        demuxer.styp(),
        Some(&styp),
        "処理したメディアセグメントの先頭の styp が取得できない"
    );
}

/// CMAF 指定で生成したメディアセグメントを処理すると、`styp()` が
/// `major_brand = cmfs` の `StypBox` を返すこと
///
/// `styp` は muxer がセグメント生成時に組み立てるため、muxer と demuxer の間で
/// `major_brand` と互換 brand が往復することも合わせて確認する。
#[test]
fn cmaf_styp_value_is_available_after_media_segment() {
    let (init_segment, media_segment) = build_segments_with_styp(StypSource::Cmaf);

    // init セグメントの `ftyp` をデコードし、`styp` の期待値を組み立てる。
    // `styp` の互換 brand は、`ftyp` の互換 brand に `major_brand` の `cmfs` を加えた集合になる
    let (ftyp_box, _) =
        FtypBox::decode(&init_segment).expect("init セグメントからの ftyp デコードに失敗した");
    let mut expected_compatible_brands = vec![Brand::CMFS];
    expected_compatible_brands.extend_from_slice(&ftyp_box.compatible_brands);
    let expected_styp = StypBox {
        major_brand: Brand::CMFS,
        minor_version: 0,
        compatible_brands: expected_compatible_brands,
    };

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&media_segment)
        .expect("CMAF 指定のメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 1, "サンプルが 1 つ返る");
    assert_eq!(
        demuxer.styp(),
        Some(&expected_styp),
        "CMAF 指定で生成したメディアセグメントの styp が取得できない"
    );
}

/// `styp` を持たないメディアセグメントを処理すると `styp()` が `None` になること
///
/// 直前の成功したメディアセグメントの値をそのまま残さず、
/// `styp` を持たないセグメントを処理した後は `None` に戻ることを確認する。
#[test]
fn styp_is_none_when_segment_has_no_styp() {
    let styp = create_styp(*b"msdh");
    let (init_segment, media_segment_with_styp) =
        build_segments_with_styp(StypSource::Explicit(&styp));
    let (_, media_segment_without_styp) = build_init_and_media_segments();

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");

    demuxer
        .handle_media_segment(&media_segment_with_styp)
        .expect("styp 付きメディアセグメントの処理に失敗した");
    assert_eq!(
        demuxer.styp(),
        Some(&styp),
        "styp 付きメディアセグメントの styp が取得できない"
    );

    demuxer
        .handle_media_segment(&media_segment_without_styp)
        .expect("styp なしメディアセグメントの処理に失敗した");
    assert!(
        demuxer.styp().is_none(),
        "styp を持たないメディアセグメントを処理した後の styp() は None であるべき"
    );
}

/// 先頭以外の `styp` を無視すること
///
/// 先頭の `styp` だけを型付きで読むため、2 個目の `styp` は採用しない。
#[test]
fn second_styp_is_ignored() {
    let first_styp = create_styp(*b"msdh");
    let second_styp = create_styp(*b"cmff");
    let (init_segment, media_segment) = build_init_and_media_segments();

    // 先頭に 2 個の `styp` を置く。どちらも構文的には正しい `styp` である
    let mut data = first_styp
        .encode_to_vec()
        .expect("Vec への書き込みは失敗しない");
    data.extend_from_slice(
        &second_styp
            .encode_to_vec()
            .expect("Vec への書き込みは失敗しない"),
    );
    data.extend_from_slice(&media_segment);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&data)
        .expect("2 個の styp を持つメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 1, "サンプルが 1 つ返る");
    assert_eq!(
        demuxer.styp(),
        Some(&first_styp),
        "先頭の styp ではなく 2 個目の styp が採用された"
    );
}

/// 壊れた `styp` を読み飛ばし、メディアセグメントの処理をエラーにしないこと
///
/// `compatible_brands` に 4 バイト未満の端数がある `styp` はデコードできないが、
/// 読み飛ばす対象のボックスとして扱い、`styp()` には反映しない。
#[test]
fn invalid_styp_is_skipped() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // size=19 + 種別 `styp` + major_brand + minor_version + 3 バイトの端数
    let mut invalid_styp = Vec::new();
    invalid_styp.extend_from_slice(&19u32.to_be_bytes());
    invalid_styp.extend_from_slice(b"styp");
    invalid_styp.extend_from_slice(b"msdh");
    invalid_styp.extend_from_slice(&0u32.to_be_bytes());
    invalid_styp.extend_from_slice(b"msx");

    let mut data = invalid_styp;
    data.extend_from_slice(&media_segment);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&data)
        .expect("壊れた styp を読み飛ばせずにエラーになった");
    assert_eq!(samples.len(), 1, "サンプルが 1 つ返る");
    assert!(
        demuxer.styp().is_none(),
        "デコードに失敗した壊れた styp を保持してしまった"
    );
}

/// `styp` を保持した後にメディアセグメントのデコードが失敗しても `styp()` が変わらないこと
///
/// 先頭の `styp` は保持するが、そのセグメントの後半の検証でエラーになった場合に、
/// 直前の成功した呼び出しで保持した `styp` を書き換えないことを確認する。
#[test]
fn styp_is_unchanged_when_media_segment_decoding_fails() {
    let kept_styp = create_styp(*b"msdh");
    let rejected_styp = create_styp(*b"cmff");
    let (init_segment, media_segment) = build_segments_with_styp(StypSource::Explicit(&kept_styp));

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    demuxer
        .handle_media_segment(&media_segment)
        .expect("styp 付きメディアセグメントの処理に失敗した");
    assert_eq!(
        demuxer.styp(),
        Some(&kept_styp),
        "最初のメディアセグメントの styp が取得できない"
    );

    // 正常なセグメントのサンプルサイズを `mdat` より大きくして、
    // `styp` を読んだ後のサンプルデータ範囲の検査でエラーにする
    let (_, invalid_segment) = build_init_and_media_segments();
    let invalid_segment = rewrite_media_segment_moof(&invalid_segment, |moof_box| {
        let trun_box = &mut moof_box.traf_boxes[0].trun_boxes[0];
        let TrunSamples::PerSample(columns) = &trun_box.samples else {
            panic!("muxer の trun はサンプル行を持つ");
        };
        let mut rows: Vec<TrunSample> = columns.iter().collect();
        rows[0].size = Some(1_000_000);
        trun_box.samples = TrunSamples::try_from_rows(rows).expect("サンプル行は構築できる");
    });
    let mut data = rejected_styp
        .encode_to_vec()
        .expect("Vec への書き込みは失敗しない");
    data.extend_from_slice(&invalid_segment);

    let err = demuxer
        .handle_media_segment(&data)
        .expect_err("サンプルデータが mdat を超える入力がエラーにならなかった");
    match err {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidData,
                "エラー種別が InvalidData ではない (reason={})",
                error.reason,
            );
            assert!(
                error
                    .reason
                    .contains("sample data range exceeds mdat boundary"),
                "サンプルデータの範囲検査とは別のエラーである (reason={})",
                error.reason,
            );
        }
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
    assert_eq!(
        demuxer.styp(),
        Some(&kept_styp),
        "エラーを返した呼び出しで styp() の値が変わった"
    );
}

// ===== tfdt のテスト =====

/// `tfdt` の無いフラグメントの先頭 DTS が、直前の `tfdt` とそれ以降のサンプル duration の和に
/// よる累積 DTS になること
///
/// 1 個目の `tfdt` を 90000 にし、2 個目と 3 個目の `tfdt` を削除する。2 個目と 3 個目の
/// 先頭 `timestamp` が 93000、96000 になることで、呼び出しをまたいだ累積と、`tfdt` の無い
/// フラグメントが続く場合の累積を確認する。
#[test]
fn tfdt_absent_fragments_use_accumulated_decode_time() {
    let (init_segment, segments) = build_media_segments(3);
    let first = rewrite_tfdt(&segments[0], Some(90_000));
    let second = rewrite_tfdt(&segments[1], None);
    let third = rewrite_tfdt(&segments[2], None);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");

    let samples = demuxer
        .handle_media_segment(&first)
        .expect("tfdt のあるメディアセグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        1,
        "1 個目のセグメントのサンプル数が 1 でない"
    );
    assert_eq!(
        samples[0].timestamp, 90_000,
        "1 個目の先頭 timestamp が tfdt と一致しない"
    );

    let samples = demuxer
        .handle_media_segment(&second)
        .expect("1 個目の後に続く tfdt の無いメディアセグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        1,
        "2 個目のセグメントのサンプル数が 1 でない"
    );
    assert_eq!(
        samples[0].timestamp, 93_000,
        "2 個目の先頭 timestamp が 1 個目の tfdt と duration の和と一致しない"
    );

    let samples = demuxer
        .handle_media_segment(&third)
        .expect("2 個目の後に続く tfdt の無いメディアセグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        1,
        "3 個目のセグメントのサンプル数が 1 でない"
    );
    assert_eq!(
        samples[0].timestamp, 96_000,
        "3 個目の先頭 timestamp が 1 個目の tfdt と 2 個目までの duration の和と一致しない"
    );
}

/// `tfdt` が以前の累積より小さい値に切り替わったとき、累積がその値で上書きされること
///
/// 1 個目を `tfdt` 90000、2 個目を `tfdt` 0、3 個目を `tfdt` なしにする。3 個目の先頭
/// `timestamp` が 2 個目の `tfdt` と duration の和である 3000 になることを確認する。
#[test]
fn tfdt_overwrites_accumulated_decode_time() {
    let (init_segment, segments) = build_media_segments(3);
    let first = rewrite_tfdt(&segments[0], Some(90_000));
    let second = rewrite_tfdt(&segments[1], Some(0));
    let third = rewrite_tfdt(&segments[2], None);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&first)
        .expect("1 個目のメディアセグメントの処理に失敗した");
    assert_eq!(
        samples[0].timestamp, 90_000,
        "1 個目の先頭 timestamp が tfdt と一致しない"
    );
    let samples = demuxer
        .handle_media_segment(&second)
        .expect("2 個目のメディアセグメントの処理に失敗した");
    assert_eq!(
        samples[0].timestamp, 0,
        "tfdt が以前の累積より小さいとき、2 個目の先頭 timestamp が tfdt に上書きされない"
    );
    let samples = demuxer
        .handle_media_segment(&third)
        .expect("3 個目のメディアセグメントの処理に失敗した");
    assert_eq!(
        samples[0].timestamp, 3_000,
        "3 個目の先頭 timestamp が 2 個目の tfdt と duration の和と一致しない"
    );
}

/// `tfdt` の無いフラグメントの先頭 DTS が、直前のフラグメントの全サンプルの duration の和を
/// 含むこと
///
/// 1 個目のフラグメントに duration 1000 と 2000 の 2 サンプル、2 個目に duration 3000 の
/// 1 サンプルを置き、1 個目の `tfdt` を 90000 にして 2 個目の `tfdt` を削除する。
/// 1 個目内の 2 サンプル目の `timestamp` と、2 個目の先頭 `timestamp` が、全サンプルの
/// duration の和を反映することを確認する。
#[test]
fn tfdt_absent_next_fragment_uses_all_sample_durations() {
    let (init_segment, first_segment) = build_video_segment_with_durations(&[1_000, 2_000]);
    let (_, second_segment) = build_video_segment_with_durations(&[3_000]);
    let first = rewrite_tfdt(&first_segment, Some(90_000));
    let second = rewrite_tfdt(&second_segment, None);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");

    let samples = demuxer
        .handle_media_segment(&first)
        .expect("2 サンプルを持つメディアセグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        2,
        "1 個目のセグメントのサンプル数が 2 でない"
    );
    assert_eq!(
        samples[0].timestamp, 90_000,
        "1 個目の 1 サンプル目の timestamp が tfdt と一致しない"
    );
    assert_eq!(
        samples[1].timestamp, 91_000,
        "1 個目の 2 サンプル目の timestamp が 1 サンプル目の duration を反映していない"
    );

    let samples = demuxer
        .handle_media_segment(&second)
        .expect("2 個目のメディアセグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        1,
        "2 個目のセグメントのサンプル数が 1 でない"
    );
    assert_eq!(
        samples[0].timestamp, 93_000,
        "2 個目の先頭 timestamp が 1 個目の全サンプルの duration の和と一致しない"
    );
}

/// `tfdt` の無いフラグメントの累積 DTS がトラックごとに独立していること
///
/// 映像と音声の 2 トラックを持つ 2 つのフラグメントで、1 個目の `tfdt` を映像 90000、
/// 音声 50000 にし、2 個目の `tfdt` を両方削除する。2 個目の先頭 `timestamp` が映像 93000、
/// 音声 51000 になることで、トラックごとに別の累積 DTS を持つことを確認する。
#[test]
fn tfdt_absent_fragments_keep_per_track_decode_time() {
    let (init_segment, segments) = build_video_and_audio_segments(2);
    let first = rewrite_media_segment_moof(&segments[0], |moof_box| {
        for traf_box in &mut moof_box.traf_boxes {
            let base = match traf_box.tfhd_box.track_id {
                1 => 90_000,
                2 => 50_000,
                track_id => panic!("想定していない track_id={track_id}"),
            };
            traf_box
                .tfdt_box
                .as_mut()
                .expect("muxer は traf に tfdt を出力する")
                .base_media_decode_time = base;
        }
    });
    let second = rewrite_media_segment_moof(&segments[1], |moof_box| {
        for traf_box in &mut moof_box.traf_boxes {
            traf_box.tfdt_box = None;
        }
    });

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");

    let samples = demuxer
        .handle_media_segment(&first)
        .expect("2 トラックを持つ 1 個目のメディアセグメントの処理に失敗した");
    let video = samples
        .iter()
        .find(|sample| sample.track.kind == TrackKind::Video)
        .expect("映像トラックのサンプルが見つからない");
    let audio = samples
        .iter()
        .find(|sample| sample.track.kind == TrackKind::Audio)
        .expect("音声トラックのサンプルが見つからない");
    assert_eq!(
        video.timestamp, 90_000,
        "映像トラックの先頭 timestamp が tfdt と一致しない"
    );
    assert_eq!(
        audio.timestamp, 50_000,
        "音声トラックの先頭 timestamp が tfdt と一致しない"
    );

    let samples = demuxer
        .handle_media_segment(&second)
        .expect("2 トラックを持つ 2 個目のメディアセグメントの処理に失敗した");
    let video = samples
        .iter()
        .find(|sample| sample.track.kind == TrackKind::Video)
        .expect("映像トラックのサンプルが見つからない");
    let audio = samples
        .iter()
        .find(|sample| sample.track.kind == TrackKind::Audio)
        .expect("音声トラックのサンプルが見つからない");
    assert_eq!(
        video.timestamp, 93_000,
        "映像トラックの 2 個目の先頭 timestamp が 1 個目の duration の和と一致しない"
    );
    assert_eq!(
        audio.timestamp, 51_000,
        "音声トラックの 2 個目の先頭 timestamp が 1 個目の duration の和と一致しない"
    );
}

/// `tfdt` の無い最初のフラグメントの先頭 `timestamp` が 0 のままであること
#[test]
fn tfdt_absent_first_fragment_starts_at_zero() {
    let (init_segment, segments) = build_media_segments(1);
    let no_tfdt = rewrite_tfdt(&segments[0], None);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&no_tfdt)
        .expect("tfdt の無い最初のメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 1, "サンプル数が 1 でない");
    assert_eq!(
        samples[0].timestamp, 0,
        "tfdt の無い最初のフラグメントの先頭 timestamp が 0 でない"
    );
}

/// 同じ `moof` の 2 番目の `traf` が `tfdt` を持たないとき、1 番目の `traf` の分を含めた DTS になること
#[test]
fn same_moof_second_traf_without_tfdt_uses_first_traf_decode_time() {
    let (init_segment, segment) = build_video_segment_with_durations(&[3_000, 3_000]);
    let rewritten = rewrite_media_segment_moof(&segment, |moof_box| {
        split_trun_into_two_trafs_without_second_tfdt(moof_box, 90_000);
    });

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("同じ moof に同じトラックの traf が 2 つあるメディアセグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        2,
        "同じ moof の 2 つの traf のサンプル数が 2 でない"
    );
    assert_eq!(
        samples[0].timestamp, 90_000,
        "1 番目の traf の先頭 timestamp が tfdt と一致しない"
    );
    assert_eq!(
        samples[1].timestamp, 93_000,
        "2 番目の traf の先頭 timestamp が 1 番目の traf の tfdt と duration の和と一致しない"
    );
}

/// サンプルの無い `traf` に `tfdt` があるとき、その値が次の `tfdt` の無いフラグメントの
/// 先頭 DTS になること
///
/// 1 個目のセグメントの `traf` からサンプルを除き、`tfdt` を 90000 にする。2 個目の
/// `tfdt` を削除し、その先頭 `timestamp` が 90000 になることを確認する。
#[test]
fn empty_traf_with_tfdt_sets_following_decode_time() {
    let (init_segment, segments) = build_media_segments(2);
    let empty_with_tfdt = rewrite_media_segment_moof(&segments[0], |moof_box| {
        assert_eq!(
            moof_box.traf_boxes.len(),
            1,
            "1 トラックのメディアセグメントを期待した"
        );
        let traf_box = &mut moof_box.traf_boxes[0];
        // サンプルの無い traf にするため、0 件の件数だけの形式にする
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(0);
        traf_box
            .tfdt_box
            .as_mut()
            .expect("muxer は traf に tfdt を出力する")
            .base_media_decode_time = 90_000;
    });
    let second = rewrite_tfdt(&segments[1], None);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&empty_with_tfdt)
        .expect("サンプルの無い traf を持つメディアセグメントの処理に失敗した");
    assert!(
        samples.is_empty(),
        "サンプルの無い traf からサンプルが返った"
    );
    let samples = demuxer
        .handle_media_segment(&second)
        .expect("サンプルの無い traf の後に続くメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 1, "サンプル数が 1 でない");
    assert_eq!(
        samples[0].timestamp, 90_000,
        "サンプルの無い traf の tfdt が次の先頭 timestamp に反映されていない"
    );
}

/// `duration-is-empty` の空き時間が累積 DTS に含まれること
///
/// 1 個目のセグメントを `tfdt` 90000 のサンプル 1 個（duration 3000）にし、2 個目の
/// セグメントを `tfdt` なしの `duration-is-empty`（空き時間 2000）にする。3 個目の
/// `tfdt` を削除し、その先頭 `timestamp` が 95000 になることを確認する。
#[test]
fn duration_is_empty_traf_advances_decode_time() {
    let (init_segment, segments) = build_media_segments(3);
    let first = rewrite_tfdt(&segments[0], Some(90_000));
    let empty = rewrite_media_segment_moof(&segments[1], |moof_box| {
        assert_eq!(
            moof_box.traf_boxes.len(),
            1,
            "1 トラックのメディアセグメントを期待した"
        );
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.tfdt_box = None;
        traf_box.tfhd_box.duration_is_empty = true;
        traf_box.tfhd_box.default_sample_duration = Some(2_000);
        traf_box.trun_boxes.clear();
    });
    let second = rewrite_tfdt(&segments[2], None);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&first)
        .expect("1 個目のメディアセグメントの処理に失敗した");
    assert_eq!(
        samples[0].timestamp, 90_000,
        "1 個目の先頭 timestamp が tfdt と一致しない"
    );

    let samples = demuxer
        .handle_media_segment(&empty)
        .expect("duration-is-empty のメディアセグメントの処理に失敗した");
    assert!(
        samples.is_empty(),
        "duration-is-empty の traf からサンプルが返った"
    );

    let samples = demuxer
        .handle_media_segment(&second)
        .expect("duration-is-empty の後に続くメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 1, "サンプル数が 1 でない");
    assert_eq!(
        samples[0].timestamp, 95_000,
        "duration-is-empty の空き時間が次の先頭 timestamp に反映されていない"
    );
}

/// `duration-is-empty` の空き時間が `trex` の既定 duration から決まること
///
/// init セグメントの `trex.default_sample_duration` を 2000 にし、2 個目のセグメントの
/// `tfhd.default_sample_duration` を設定しない。3 個目の `tfdt` を削除し、その先頭
/// `timestamp` が 95000 になることを確認する。
#[test]
fn duration_is_empty_uses_trex_default_sample_duration() {
    let (init_segment, segments) = build_media_segments(3);
    let init_segment = rewrite_init_segment(&init_segment, |moov_box| {
        moov_box
            .mvex_box
            .as_mut()
            .expect("muxer は moov に mvex を出力する")
            .trex_boxes[0]
            .default_sample_duration = 2_000;
    });
    let first = rewrite_tfdt(&segments[0], Some(90_000));
    let empty = rewrite_media_segment_moof(&segments[1], |moof_box| {
        assert_eq!(
            moof_box.traf_boxes.len(),
            1,
            "1 トラックのメディアセグメントを期待した"
        );
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.tfdt_box = None;
        traf_box.tfhd_box.duration_is_empty = true;
        assert_eq!(
            traf_box.tfhd_box.default_sample_duration, None,
            "muxer は tfhd に default_sample_duration を書かない"
        );
        traf_box.trun_boxes.clear();
    });
    let second = rewrite_tfdt(&segments[2], None);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&first)
        .expect("1 個目のメディアセグメントの処理に失敗した");
    assert_eq!(
        samples[0].timestamp, 90_000,
        "1 個目の先頭 timestamp が tfdt と一致しない"
    );

    let samples = demuxer
        .handle_media_segment(&empty)
        .expect("duration-is-empty のメディアセグメントの処理に失敗した");
    assert!(
        samples.is_empty(),
        "duration-is-empty の traf からサンプルが返った"
    );

    let samples = demuxer
        .handle_media_segment(&second)
        .expect("duration-is-empty の後に続くメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 1, "サンプル数が 1 でない");
    assert_eq!(
        samples[0].timestamp, 95_000,
        "trex の既定 duration が duration-is-empty の空き時間に反映されていない"
    );
}

/// エラーを返した呼び出しが、累積 DTS を進めないこと
///
/// 1 個目の正しいセグメントで累積 DTS を 3000 にした後、有効な `traf` の後ろに 2 つ目の
/// `moof` を置いて `mdat` の後ろでエラーにする。同じエラー入力を再試行した後に `tfdt` の
/// 無い正しいセグメントを渡し、その先頭 `timestamp` が 3000 のままであることを確認する。
#[test]
fn media_segment_error_does_not_advance_decode_time() {
    let (init_segment, segments) = build_media_segments(3);
    let first = rewrite_tfdt(&segments[0], None);
    let second = rewrite_tfdt(&segments[1], None);
    let mut invalid = second.clone();
    invalid.extend_from_slice(&segments[2]);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&first)
        .expect("エラー前の正しいメディアセグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        1,
        "エラー前のセグメントのサンプル数が 1 でない"
    );
    assert_eq!(
        samples[0].timestamp, 0,
        "エラー前のセグメントの先頭 timestamp が 0 でない"
    );

    let first_error = match demuxer.handle_media_segment(&invalid) {
        Err(DemuxError::DecodeError(error)) => error.reason,
        Err(other) => panic!("DecodeError を期待したが {other:?} だった"),
        Ok(_) => panic!("エラーを期待したが成功した"),
    };
    assert!(
        first_error.contains("found moof box after mdat"),
        "mdat の後ろの moof によるエラーではない (reason={first_error})"
    );

    let second_error = match demuxer.handle_media_segment(&invalid) {
        Err(DemuxError::DecodeError(error)) => error.reason,
        Err(other) => panic!("DecodeError を期待したが {other:?} だった"),
        Ok(_) => panic!("エラーを期待したが成功した"),
    };
    assert_eq!(
        second_error, first_error,
        "同じエラー入力を再試行したときのエラーが変わった"
    );

    let samples = demuxer
        .handle_media_segment(&second)
        .expect("エラー後の正しいメディアセグメントの処理に失敗した");
    assert_eq!(samples.len(), 1, "サンプル数が 1 でない");
    assert_eq!(
        samples[0].timestamp, 3_000,
        "エラー後に累積 DTS が進んだ、または戻った"
    );
}

// ===== 件数だけの trun から展開するサンプル数の上限 =====

/// payload が 65,536 バイトの映像サンプル 1 個を持つ init セグメントとメディアセグメントを返す
fn build_large_payload_segments() -> (Vec<u8>, Vec<u8>) {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let sample = create_video_sample(65_536);
    let mut media_segment = muxer
        .create_media_segment_metadata(std::slice::from_ref(&sample))
        .expect("メディアセグメントの作成に失敗した");
    media_segment.extend_from_slice(&vec![0u8; 65_536]);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");
    (init_segment, media_segment)
}

/// サイズ 0 の `TrunSamples::CountOnly(16_777_216)` を持つメディアセグメントが
/// `ErrorKind::InvalidData` の `DecodeError` になること
#[test]
fn count_only_trun_with_huge_sample_count_is_invalid_data() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        moof_box.traf_boxes[0].trun_boxes[0].samples = TrunSamples::CountOnly(16_777_216);
    });

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("入力のバイト数を超えるサンプル数を展開してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "入力のバイト数を超えるサンプル数",
    );
}

/// サイズ 0 の件数だけの `trun` のサンプル数が `data` のバイト数と等しい場合は成功し、
/// 1 多い場合は `ErrorKind::InvalidData` の `DecodeError` になること
#[test]
fn count_only_trun_sample_count_boundary_matches_data_size() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    // `CountOnly(0)` に置き換えた後の `data` のバイト数を L とする。
    // 件数だけの trun のバイト数は件数によらないので、L は件数を変えても変わらない
    let base_segment = rewrite_media_segment_moof(&media_segment, |moof_box| {
        moof_box.traf_boxes[0].trun_boxes[0].samples = TrunSamples::CountOnly(0);
    });
    let data_len = u32::try_from(base_segment.len()).expect("data の長さは u32 に収まる");

    let boundary_segment = rewrite_media_segment_moof(&media_segment, |moof_box| {
        moof_box.traf_boxes[0].trun_boxes[0].samples = TrunSamples::CountOnly(data_len);
    });
    assert_eq!(
        boundary_segment.len(),
        base_segment.len(),
        "件数を変えても data の長さが変わった"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&boundary_segment)
        .expect("サンプル数が data のバイト数と等しい入力がエラーになった");
    assert_eq!(
        samples.len(),
        data_len as usize,
        "返るサンプル数が data のバイト数と一致しない"
    );

    let over_segment = rewrite_media_segment_moof(&media_segment, |moof_box| {
        moof_box.traf_boxes[0].trun_boxes[0].samples = TrunSamples::CountOnly(data_len + 1);
    });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&over_segment)
        .expect_err("サンプル数が data のバイト数を超える入力がエラーにならない");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "サンプル数が data のバイト数を超える入力",
    );
}

/// サイズが 1 以上の複数の `trun` が同じ範囲を指し、総数が `data` のバイト数を超えると
/// `ErrorKind::InvalidData` の `DecodeError` になること
#[test]
fn multiple_count_only_truns_sharing_mdat_range_exceed_data_size() {
    let (init_segment, media_segment) = build_large_payload_segments();

    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.tfhd_box.default_sample_size = Some(1);
        let base_trun = traf_box.trun_boxes[0].clone();
        // mdat のペイロードの先頭を data_offset で指す trun を 64 個並べる
        traf_box.trun_boxes = (0..64)
            .map(|_| {
                let mut trun_box = base_trun.clone();
                trun_box.samples = TrunSamples::CountOnly(65_536);
                trun_box
            })
            .collect();
    });
    assert!(
        rewritten.len() < 64 * 65_536,
        "data の長さが 64 個の trun の合計サンプル数より小さい"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("複数の trun が同じ範囲を指す入力を展開してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "複数の trun が同じ範囲を指す入力",
    );
}

/// 対応トラックの `traf` を 2 つ持ち、`traf` をまたいだ総数が `data` のバイト数を超えると
/// `ErrorKind::InvalidData` の `DecodeError` になること
#[test]
fn multiple_trafs_count_only_truns_exceed_data_size() {
    let (init_segment, media_segment) = build_large_payload_segments();

    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let base_traf = moof_box.traf_boxes[0].clone();
        let mut first_traf = base_traf.clone();
        first_traf.tfhd_box.default_sample_size = Some(1);
        first_traf.trun_boxes[0].samples = TrunSamples::CountOnly(65_536);
        let mut second_traf = base_traf;
        second_traf.tfhd_box.default_sample_size = Some(1);
        second_traf.trun_boxes[0].samples = TrunSamples::CountOnly(65_536);
        moof_box.traf_boxes = vec![first_traf, second_traf];
    });
    assert!(
        rewritten.len() >= 65_536 && rewritten.len() < 131_072,
        "data の長さが 1 つの traf のサンプル数以上で 2 つの traf の合計未満"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("複数の traf にわたるサンプル数が上限を超える入力を展開してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "複数の traf にわたるサンプル数",
    );
}

/// 読み飛ばすトラックの `CountOnly(16_777_216)` は件数に数えず、
/// 対応トラックのサンプルが成功すること
///
/// 読み飛ばすトラックの `default_sample_size` を 0 にして `mdat` に読み飛ばすデータを入れず、
/// `data.len()` を 16,777,216 未満にする。読み飛ばすトラックを誤って数える実装では、
/// 新しい上限に当たってこのテストが失敗する。
#[test]
fn skipped_track_count_only_trun_is_not_counted() {
    let payload = [0u8; TRACK_SAMPLE_SIZE];
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut media_segment = muxer
        .create_media_segment_metadata(&[create_video_sample(payload.len())])
        .expect("media セグメントの作成に失敗した");
    media_segment.extend_from_slice(&payload);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");

    // 読み飛ばすトラック（handler_type = meta、track_id = 2、trex.default_sample_size = 0）を足す
    let init_segment = rewrite_init_segment(&init_segment, |moov_box| {
        let mut trak = moov_box.trak_boxes[0].clone();
        trak.tkhd_box.track_id = 2;
        trak.mdia_box.hdlr_box.handler_type = *b"meta";
        moov_box.trak_boxes.push(trak);

        let mvex_box = moov_box.mvex_box.as_mut().expect("mvex を含む");
        let mut trex_box = mvex_box.trex_boxes[0].clone();
        trex_box.track_id = 2;
        trex_box.default_sample_size = 0;
        mvex_box.trex_boxes.push(trex_box);
    });

    // メディアセグメントの先頭に、読み飛ばすトラックの traf を足す
    let (mut moof_box, original_moof_size) =
        MoofBox::decode(&media_segment).expect("media セグメントからの moof デコードに失敗した");
    moof_box.traf_boxes[0].tfhd_box.default_base_is_moof = false;
    let mut skipped_traf_box = moof_box.traf_boxes[0].clone();
    skipped_traf_box.tfhd_box.track_id = 2;
    // 読み飛ばすトラックのサンプルサイズを 0 にして、mdat に読み飛ばすデータを入れない
    skipped_traf_box.tfhd_box.default_sample_size = Some(0);
    skipped_traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(16_777_216);
    skipped_traf_box.trun_boxes[0].data_offset = Some(0);
    moof_box.traf_boxes.insert(0, skipped_traf_box);

    let moof_size = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した")
        .len();
    moof_box.traf_boxes[0].trun_boxes[0].data_offset =
        Some(i32::try_from(moof_size + MDAT_HEADER_SIZE).expect("i32 に収まる"));
    // 対応トラックのサンプルは読み飛ばすトラックのデータの直後（mdat の payload 先頭）にある
    moof_box.traf_boxes[1].trun_boxes[0].data_offset = Some(0);
    let mut rewritten = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    rewritten.extend_from_slice(&media_segment[original_moof_size..]);
    assert!(
        rewritten.len() < 16_777_216,
        "data の長さが 16,777,216 バイト以上ある"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("読み飛ばすトラックの CountOnly が上限に数えられた");
    assert_eq!(samples.len(), 1, "対応トラックのサンプル数が 1 でない");
    assert_eq!(
        samples[0].track.track_id, 1,
        "対応トラックのサンプルではない"
    );
    assert_eq!(
        samples[0].data_size, TRACK_SAMPLE_SIZE,
        "対応トラックのサンプルサイズが合わない"
    );
}

/// 上限を超える入力でエラーを返した後に正当なメディアセグメントを渡すと、
/// エラーがなかった場合と同じサンプルを返すこと
///
/// サンプルを一部積んだ後にエラーになる入力を使い、作業用の状態を
/// `track_runtimes` に書き戻さないことも確認する。
#[test]
fn count_only_trun_error_does_not_change_state() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let first_sample = create_video_sample(16);
    let mut first_segment = muxer
        .create_media_segment_metadata(std::slice::from_ref(&first_sample))
        .expect("1 つ目のメディアセグメントの作成に失敗した");
    first_segment.extend_from_slice(&[0u8; 16]);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");
    let second_sample = create_video_sample(65_536);
    let mut second_segment = muxer
        .create_media_segment_metadata(std::slice::from_ref(&second_sample))
        .expect("2 つ目のメディアセグメントの作成に失敗した");
    second_segment.extend_from_slice(&vec![0u8; 65_536]);

    // 1 つ目の traf は正常に完了させて作業用の next_decode_times を進め、
    // 2 つ目の traf で上限エラーを起こす
    let invalid_segment = rewrite_media_segment_moof(&second_segment, |moof_box| {
        let base_traf = moof_box.traf_boxes[0].clone();
        let mut first_traf = base_traf.clone();
        first_traf.tfhd_box.default_sample_size = Some(1);
        first_traf.tfhd_box.default_sample_duration = Some(1);
        first_traf.trun_boxes[0].samples = TrunSamples::CountOnly(65_536);
        let mut second_traf = base_traf;
        second_traf.tfhd_box.default_sample_size = Some(1);
        second_traf.tfhd_box.default_sample_duration = Some(1);
        second_traf.trun_boxes[0].samples = TrunSamples::CountOnly(65_536);
        moof_box.traf_boxes = vec![first_traf, second_traf];
    });
    assert!(
        invalid_segment.len() >= 65_536 && invalid_segment.len() < 131_072,
        "data の長さが 1 つの traf のサンプル数以上で 2 つの traf の合計未満"
    );

    // tfdt の無い正当なセグメント。timestamp が next_decode_times から始まるため、
    // 作業用の next_decode_times が書き戻されていれば control と値がずれる
    let no_tfdt_segment = rewrite_tfdt(&first_segment, None);

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    demuxer
        .handle_media_segment(&first_segment)
        .expect("1 つ目のメディアセグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&invalid_segment)
        .expect_err("上限を超える入力がエラーにならない");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "上限を超える入力",
    );

    let samples = demuxer
        .handle_media_segment(&no_tfdt_segment)
        .expect("エラー後の正当なメディアセグメントの処理に失敗した");

    let mut control = Fmp4SegmentDemuxer::new();
    control
        .handle_init_segment(&init_segment)
        .expect("control の init セグメントの処理に失敗した");
    control
        .handle_media_segment(&first_segment)
        .expect("control の 1 つ目のメディアセグメントの処理に失敗した");
    let expected = control
        .handle_media_segment(&no_tfdt_segment)
        .expect("control の 2 つ目のメディアセグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        expected.len(),
        "エラー後のサンプル数が変わった"
    );
    assert_eq!(
        samples[0].sample_entry, expected[0].sample_entry,
        "エラー後の sample_entry が変わった"
    );
    assert_eq!(
        samples[0].timestamp, expected[0].timestamp,
        "エラー後の timestamp が変わった"
    );
}
