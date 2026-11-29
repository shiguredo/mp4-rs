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
    /// `data_offset` は渡したメディアセグメントの先頭からの相対位置を表す。
    #[wasm_bindgen(js_name = handleMediaSegment)]
    pub fn handle_media_segment(&mut self, data: &[u8]) -> Result<String, JsError> {
        let samples = self
            .inner
            .handle_media_segment(data)
            .map_err(|error| JsError::new(&format!("failed to handle media segment: {error}")))?;
        Ok(fmt_sample_array(&samples))
    }

    /// ファイル全体を読み込むデマルチプレクサ向けにメディアセグメントを処理する
    ///
    /// `fileOffset` は `data` の先頭がファイル先頭から何バイト目かを表す。
    /// `tfhd` の `base_data_offset` がファイル先頭からの絶対値である場合に、
    /// スライス先頭からの相対値へ変換するために使う。
    #[wasm_bindgen(js_name = handleMediaSegmentWithFileOffset)]
    pub fn handle_media_segment_with_file_offset(
        &mut self,
        data: &[u8],
        #[wasm_bindgen(js_name = fileOffset)] file_offset: f64,
    ) -> Result<String, JsError> {
        let file_offset = to_u64(file_offset, "fileOffset").map_err(js_error)?;
        let samples = self
            .inner
            .handle_media_segment_with_file_offset(data, file_offset)
            .map_err(|error| JsError::new(&format!("failed to handle media segment: {error}")))?;
        Ok(fmt_sample_array(&samples))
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
}

impl Default for Fmp4SegmentDemuxer {
    fn default() -> Self {
        Self::new()
    }
}
