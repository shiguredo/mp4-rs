//! fMP4 セグメントのデマルチプレックスを行う JavaScript 向けクラス
use wasm_bindgen::prelude::*;

use shiguredo_mp4::demux::Fmp4SegmentDemuxer as Inner;

use crate::cenc::{fmt_pssh_boxes_json, styp_to_json};
use crate::convert::{js_error, to_u64};
use crate::track::{fmt_sample_array, fmt_track_info_array};

/// fMP4 の初期化セグメントとメディアセグメントを読み取る
#[wasm_bindgen]
pub struct Fmp4SegmentDemuxer {
    inner: Inner,
}

#[wasm_bindgen]
impl Fmp4SegmentDemuxer {
    /// デマルチプレクサを作成する
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            inner: Inner::new(),
        }
    }

    /// 初期化セグメントを読み込む
    #[wasm_bindgen(js_name = handleInitSegment)]
    pub fn handle_init_segment(&mut self, data: &[u8]) -> Result<(), JsError> {
        self.inner
            .handle_init_segment(data)
            .map_err(|error| JsError::new(&format!("failed to handle init segment: {error}")))
    }

    /// トラック情報を JSON の配列で返す
    #[wasm_bindgen(js_name = tracks)]
    pub fn tracks(&self) -> Result<String, JsError> {
        let tracks = self
            .inner
            .tracks()
            .map_err(|error| JsError::new(&format!("failed to get tracks: {error}")))?;
        Ok(fmt_track_info_array(tracks))
    }

    /// メディアセグメントを読み込み、サンプル情報を JSON の配列で返す
    ///
    /// 返すサンプルの `data_offset` は、渡したメディアセグメントの先頭からの相対位置を表す。
    ///
    /// # 出力の上限
    ///
    /// 1 回の呼び出しで返す JSON 配列は 32,768 件、UTF-8 のバイト数で 8 MiB までとする。
    /// 配列の括弧と区切り、JSON のエスケープ後を含む。
    /// これは muxer の入力 JSON と同じ大きさのバイト予算を wasm 側で設ける独自の制限であり、
    /// ISO/IEC 14496-12:2022 の 8.8.8.2〜8.8.8.3 は `trun` の行が空でもよいと定めているため、
    /// 行にフィールドがない形式の小さなサンプルを多く含む規格に適合する入力も拒否し得る
    /// (将来の改訂で変わる可能性がある)。
    /// サンプル数が上限を超える場合は整形を始めず `sample count exceeds output limit`、
    /// 出力長が上限を超える場合は計数の途中で中断して `sample JSON exceeds output limit` の例外になる。
    /// 例外時は内部状態を変更しないため、`styp()` と次のメディアセグメントの `timestamp`、
    /// `sample_entry` は失敗した呼び出しがなかった場合と同じになる。
    /// コアの解析がエラーを返した場合は、出力上限の例外より先にそのエラーを返す。
    /// muxer の入力 JSON が 8 MiB ちょうどでも、demux の出力 JSON は入力と出力で項目が
    /// 異なるため 8 MiB を超えることがあり、この上限で拒否されることがある。
    #[wasm_bindgen(js_name = handleMediaSegment)]
    pub fn handle_media_segment(&mut self, data: &[u8]) -> Result<String, JsError> {
        self.handle_media_segment_inner(data, None)
    }

    /// ファイル全体を読み込むデマルチプレクサ向けにメディアセグメントを処理する
    ///
    /// `fileOffset` は `data` の先頭がファイル先頭から何バイト目かを表す。
    /// `tfhd` の `base_data_offset` がファイル先頭からの絶対値である場合に、
    /// スライス先頭からの相対値へ変換するために使う。
    /// 返すサンプルの `data_offset` は `data` の先頭からの相対位置である。
    ///
    /// `fileOffset` は出力の上限判定やコアの処理より先に検証する。
    /// 出力の上限と例外時の状態保持は [`Self::handle_media_segment()`] と同じである。
    #[wasm_bindgen(js_name = handleMediaSegmentWithFileOffset)]
    pub fn handle_media_segment_with_file_offset(
        &mut self,
        data: &[u8],
        #[wasm_bindgen(js_name = fileOffset)] file_offset: f64,
    ) -> Result<String, JsError> {
        let file_offset = to_u64(file_offset, "fileOffset").map_err(js_error)?;
        self.handle_media_segment_inner(data, Some(file_offset))
    }

    /// 初期化セグメントに含まれる `pssh` ボックス群を JSON の配列で返す
    ///
    /// 初期化セグメントを処理する前は空の配列を返す。
    #[wasm_bindgen(js_name = psshBoxes)]
    pub fn pssh_boxes(&self) -> String {
        fmt_pssh_boxes_json(self.inner.pssh_boxes())
    }

    /// 直前の成功したメディアセグメントの先頭にあった `styp` ボックスを JSON で返す
    ///
    /// `styp` がない場合は `undefined` を返す。
    #[wasm_bindgen(js_name = styp)]
    pub fn styp(&self) -> Option<String> {
        self.inner.styp().map(styp_to_json)
    }

    /// 作業用のコピーでメディアセグメントと JSON 変換を完了してから内部状態を入れ替える
    ///
    /// コアのエラーを先に返し、JSON 変換のエラー時は元の内部状態を変更しない。
    fn handle_media_segment_inner(
        &mut self,
        data: &[u8],
        file_offset: Option<u64>,
    ) -> Result<String, JsError> {
        let mut inner = self.inner.clone();
        let json = {
            let samples = match file_offset {
                Some(file_offset) => inner.handle_media_segment_with_file_offset(data, file_offset),
                None => inner.handle_media_segment(data),
            }
            .map_err(|error| JsError::new(&format!("failed to handle media segment: {error}")))?;
            fmt_sample_array(&samples).map_err(|error| JsError::new(error.message()))?
        };
        self.inner = inner;
        Ok(json)
    }
}

impl Default for Fmp4SegmentDemuxer {
    fn default() -> Self {
        Self::new()
    }
}
