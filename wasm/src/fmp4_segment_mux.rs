//! fMP4 セグメントのマルチプレックスを行う JavaScript 向けクラス
//!
//! # サンプルメタデータ JSON の形式
//!
//! ```json
//! [
//!   {
//!     "track_kind": "video",
//!     "timescale": 90000,
//!     "sample_entry": { ... },
//!     "duration": 3000,
//!     "keyframe": true,
//!     "composition_time_offset": null,
//!     "data_size": 1024
//!   }
//! ]
//! ```
//!
//! `data_size` の合計は `sample_data` の長さと一致している必要がある。
//! サンプルデータはサンプルの出現順に連結されていてよい。
//! 実際の `mdat` ペイロードの配置は、このモジュールが muxer の要求に合わせて並べ替える。
use shiguredo_mp4::TrackKind;
use shiguredo_mp4::mux::{Fmp4SegmentMuxer as Inner, Sample, SegmentMuxerOptions};
use wasm_bindgen::prelude::*;

use crate::convert::{js_error, to_u64};
use crate::mux_options::MP4_EPOCH_OFFSET_SECS;
use crate::mux_sample;

/// fMP4 の初期化セグメントとメディアセグメントを生成する
#[wasm_bindgen]
pub struct Fmp4SegmentMuxer {
    inner: Inner,
}

#[wasm_bindgen]
impl Fmp4SegmentMuxer {
    /// マルチプレクサを作成する
    ///
    /// `creationTimestampSecs` は生成するセグメントの作成時刻（UNIX エポックからの秒数）である。
    #[wasm_bindgen(constructor)]
    pub fn new(
        #[wasm_bindgen(js_name = creationTimestampSecs)] creation_timestamp_secs: f64,
    ) -> Result<Fmp4SegmentMuxer, JsError> {
        let creation_timestamp_secs =
            to_u64(creation_timestamp_secs, "creationTimestampSecs").map_err(js_error)?;
        // MP4 の時刻は 1904 年 1 月 1 日からの秒数であり、変換時にこの定数を加算する。
        // 加算が u64 を超えないよう、上限をここで抑える
        if creation_timestamp_secs > u64::MAX - MP4_EPOCH_OFFSET_SECS {
            return Err(JsError::new("creationTimestampSecs is too large"));
        }
        let options = SegmentMuxerOptions {
            creation_timestamp: std::time::Duration::from_secs(creation_timestamp_secs),
            ..Default::default()
        };
        Self::from_options(options)
    }

    /// JSON のオプションからマルチプレクサを作成する
    ///
    /// `new()` と異なり、ファイル作成時刻、トラックごとの編集リスト、
    /// `psshBoxes`、`styp`、`cmaf` を指定できる。
    /// スキーマは `wasm/README.md` に記載している。
    #[wasm_bindgen(js_name = withOptions)]
    pub fn with_options(
        #[wasm_bindgen(js_name = optionsJson)] options_json: &str,
    ) -> Result<Fmp4SegmentMuxer, JsError> {
        let parsed = crate::mux_options::parse(options_json)?;
        let options = SegmentMuxerOptions {
            creation_timestamp: parsed.creation_timestamp,
            video_track: parsed.video_track,
            audio_track: parsed.audio_track,
            subtitle_track: parsed.subtitle_track,
            pssh_boxes: parsed.pssh_boxes,
            styp: parsed.styp,
            cmaf: parsed.cmaf,
        };
        Self::from_options(options)
    }

    /// コアのオプションからインスタンスを構築する
    fn from_options(options: SegmentMuxerOptions) -> Result<Fmp4SegmentMuxer, JsError> {
        let inner = Inner::with_options(options)
            .map_err(|error| JsError::new(&format!("failed to create muxer: {error}")))?;
        Ok(Self { inner })
    }

    /// メディアセグメント全体 (`moof` と `mdat`) を返す
    ///
    /// `withOptions()` で `styp` または `cmaf` を指定した場合は、
    /// 返り値の先頭に `styp` が含まれる。
    ///
    /// `samplesJson` の出現順に並んだペイロードを muxer の要求順に並べ替え、
    /// メタデータの後ろに連結したものを返す。したがって返り値をそのまま書き込めば
    /// 完全なメディアセグメントになる。
    ///
    /// 中間の並べ替えバッファは作らず、コアが返すメタデータの `Vec` にペイロード長を
    /// 予約してから、入力の各範囲を muxer の要求順に直接追記する。
    #[wasm_bindgen(js_name = createMediaSegment)]
    pub fn create_media_segment(
        &mut self,
        #[wasm_bindgen(js_name = samplesJson)] samples_json: &str,
        #[wasm_bindgen(js_name = sampleData)] sample_data: &[u8],
    ) -> Result<Vec<u8>, JsError> {
        let prepared = prepare_media_segment(samples_json, sample_data)?;
        let metadata = self
            .inner
            .create_media_segment_metadata(&prepared.samples)
            .map_err(|error| JsError::new(&format!("failed to create media segment: {error}")))?;
        Ok(append_payload(
            metadata,
            &prepared.payload_ranges,
            prepared.payload_size,
        ))
    }

    /// `sidx` 付きのメディアセグメント全体を返す
    ///
    /// ペイロードの扱いは [`Self::create_media_segment`] と同じである。
    #[wasm_bindgen(js_name = createMediaSegmentWithSidx)]
    pub fn create_media_segment_with_sidx(
        &mut self,
        #[wasm_bindgen(js_name = samplesJson)] samples_json: &str,
        #[wasm_bindgen(js_name = sampleData)] sample_data: &[u8],
    ) -> Result<Vec<u8>, JsError> {
        let prepared = prepare_media_segment(samples_json, sample_data)?;
        let metadata = self
            .inner
            .create_media_segment_metadata_with_sidx(&prepared.samples)
            .map_err(|error| {
                JsError::new(&format!(
                    "failed to create media segment with sidx: {error}"
                ))
            })?;
        Ok(append_payload(
            metadata,
            &prepared.payload_ranges,
            prepared.payload_size,
        ))
    }

    /// 初期化セグメント（`ftyp` と `moov`）を返す
    ///
    /// メディアセグメントを 1 つ以上生成した後に呼び出す必要がある。
    /// `cmaf` を指定して非同期サンプルを観測した後に初期化セグメントを取得済みの場合は、
    /// 空の `stss` を反映するためにもう一度呼び出す必要がある。
    #[wasm_bindgen(js_name = initSegment)]
    pub fn init_segment(&self) -> Result<Vec<u8>, JsError> {
        self.inner
            .init_segment_bytes()
            .map_err(|error| JsError::new(&format!("failed to create init segment: {error}")))
    }

    /// ランダムアクセス用の `mfra` ボックスを返す
    #[wasm_bindgen(js_name = mfra)]
    pub fn mfra(&self) -> Result<Vec<u8>, JsError> {
        self.inner
            .mfra_bytes()
            .map_err(|error| JsError::new(&format!("failed to create mfra box: {error}")))
    }
}

/// メタデータの後ろにペイロードの各範囲を muxer の要求順に追記する
///
/// `metadata` の容量を、必要なペイロード長だけ先に確保してから入力範囲を追記する。
/// 並べ替え済みのペイロードを作らずに済むため、入力全体の追加コピーを避けられる。
fn append_payload(mut metadata: Vec<u8>, payload_ranges: &[&[u8]], payload_size: usize) -> Vec<u8> {
    metadata.reserve(payload_size);
    for range in payload_ranges {
        metadata.extend_from_slice(range);
    }
    metadata
}

/// コアを呼び出す前にサンプルの JSON を読み取り、並べ替え順と入力範囲を確定する
fn prepare_media_segment<'a>(
    samples_json: &str,
    sample_data: &'a [u8],
) -> Result<ArrangedPayload<'a>, JsError> {
    crate::json_limit::check(samples_json)
        .map_err(|error| JsError::new(&format!("failed to parse samples JSON: {error}")))?;
    let samples = parse_json_samples(samples_json)
        .map_err(|error| JsError::new(&format!("failed to parse samples JSON: {error}")))?;
    arrange_payload(samples, sample_data).map_err(js_error)
}

/// muxer に渡すサンプルと、そのサンプルデータが入力に占める範囲
#[derive(Debug)]
struct ArrangedPayload<'a> {
    /// muxer の要求順（トラック初出順、同一トラック内は追加順）に並べたサンプル
    samples: Vec<Sample>,
    /// `samples` と同じ順に並べた、入力 `sample_data` 内の各サンプルデータの範囲
    payload_ranges: Vec<&'a [u8]>,
    /// 全サンプルのデータ長の合計
    payload_size: usize,
}

/// JSON から読み取ったサンプル 1 件分の情報
#[derive(Debug)]
struct SampleWithSize {
    metadata: mux_sample::MuxSampleMetadata,
    data_size: usize,
}

/// サンプルメタデータの JSON を読み取る
fn parse_json_samples(text: &str) -> Result<Vec<SampleWithSize>, nojson::JsonParseError> {
    let raw_json = nojson::RawJson::parse(text)?;
    let samples_value = raw_json.value();
    // 上限を超える入力は、要素を 1 件も SampleWithSize に変換する前に拒否する
    crate::json_limit::check_array_count(
        samples_value,
        crate::json_limit::MAX_SAMPLE_COUNT,
        "samples",
    )?;
    samples_value
        .to_array()?
        .map(|item| {
            Ok(SampleWithSize {
                metadata: mux_sample::parse_metadata(item)?,
                data_size: mux_sample::required_usize_member(item, "data_size")?,
            })
        })
        .collect()
}

/// サンプルと入力上のデータ範囲をトラック単位に並べ替え、各サンプルの `data_offset` を確定する
///
/// muxer は同一トラックのペイロードが連続した 1 区間に並んでいることを前提とするため、
/// トラックの初出順に並べる。この順序は `sidx` の参照先にも使われる。
/// 入力の長さ過不足とオーバーフローはコアを呼ぶ前に検査し、入力全体の追加コピーは作らない。
fn arrange_payload<'a>(
    samples: Vec<SampleWithSize>,
    sample_data: &'a [u8],
) -> Result<ArrangedPayload<'a>, String> {
    // sample_count は JSON から実際にパースできたサンプル数であり、8 MiB の JSON 長上限で有界である。
    let sample_count = samples.len();
    let mut tracks: Vec<(TrackKind, Vec<_>)> = Vec::new();
    let mut offset = 0usize;
    for SampleWithSize {
        metadata,
        data_size,
    } in samples
    {
        let end = offset
            .checked_add(data_size)
            .ok_or_else(|| "sample data size overflow".to_string())?;
        if end > sample_data.len() {
            return Err(format!(
                "sample data is too short: required at least {end} bytes, but got {} bytes",
                sample_data.len()
            ));
        }
        let track_kind = metadata.track_kind;
        let sample = (metadata, &sample_data[offset..end]);
        if let Some((_, track_samples)) = tracks.iter_mut().find(|(kind, _)| *kind == track_kind) {
            track_samples.push(sample);
        } else {
            tracks.push((track_kind, vec![sample]));
        }
        offset = end;
    }
    // 余剰バイトを取りこぼすと、呼び出し側の data_size の誤りに気付けない
    if offset != sample_data.len() {
        return Err(format!(
            "sample data size mismatch: required {offset} bytes, but got {} bytes",
            sample_data.len()
        ));
    }

    let mut payload_ranges = Vec::with_capacity(sample_count);
    let mut next_offset = 0u64;
    let mut mux_samples = Vec::with_capacity(sample_count);
    for (track_kind, track_samples) in tracks {
        for (metadata, payload) in track_samples {
            mux_samples.push(Sample {
                encryption_info: metadata.encryption_info,
                track_kind,
                sample_entry: metadata.sample_entry,
                keyframe: metadata.keyframe,
                timescale: metadata.timescale,
                duration: metadata.duration,
                composition_time_offset: metadata.composition_time_offset,
                data_offset: next_offset,
                data_size: payload.len(),
            });
            // 1 ループ目で全サンプルの合計が usize に収まることを確認済みであり、
            // 対応するターゲットでは usize は u64 以下なので、この加算はオーバーフローしない。
            next_offset += payload.len() as u64;
            payload_ranges.push(payload);
        }
    }

    Ok(ArrangedPayload {
        samples: mux_samples,
        payload_ranges,
        payload_size: offset,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use shiguredo_mp4::demux::Fmp4SegmentDemuxer;

    /// テスト用の AVC1 サンプルエントリー JSON
    const AVC1_SAMPLE_ENTRY_JSON: &str = r#"{"kind":"avc1","width":640,"height":480,"avcProfileIndication":66,"profileCompatibility":0,"avcLevelIndication":30,"lengthSizeMinusOne":3,"sps":[[103,66,0,30]],"pps":[[104,206,60]]}"#;

    /// テスト用の Opus サンプルエントリー JSON
    const OPUS_SAMPLE_ENTRY_JSON: &str = r#"{"kind":"opus","channelCount":2,"sampleRate":48000,"sampleSize":16,"preSkip":0,"inputSampleRate":48000,"outputGain":0}"#;

    /// テスト用のサンプルメタデータを構築する
    fn build_sample(track_kind: TrackKind, data_size: usize) -> SampleWithSize {
        SampleWithSize {
            metadata: mux_sample::MuxSampleMetadata {
                track_kind,
                timescale: std::num::NonZeroU32::new(90000).expect("0 ではない"),
                sample_entry: None,
                duration: 3000,
                keyframe: true,
                composition_time_offset: None,
                encryption_info: None,
            },
            data_size,
        }
    }

    #[test]
    fn test_arrange_payload_reorders_by_track() {
        // 映像と音声を交互に並べる
        let samples = vec![
            build_sample(TrackKind::Video, 2),
            build_sample(TrackKind::Audio, 3),
            build_sample(TrackKind::Video, 4),
        ];
        let data = vec![1, 2, 3, 4, 5, 6, 7, 8, 9];

        let arranged = arrange_payload(samples, &data).expect("並べ替えられること");
        let mux_samples = arranged.samples;

        // 映像 2 件が先、音声 1 件が後になる
        assert_eq!(mux_samples.len(), 3);
        assert!(matches!(mux_samples[0].track_kind, TrackKind::Video));
        assert_eq!(mux_samples[0].data_offset, 0);
        assert_eq!(mux_samples[0].data_size, 2);
        assert!(matches!(mux_samples[1].track_kind, TrackKind::Video));
        assert_eq!(mux_samples[1].data_offset, 2);
        assert_eq!(mux_samples[1].data_size, 4);
        assert!(matches!(mux_samples[2].track_kind, TrackKind::Audio));
        assert_eq!(mux_samples[2].data_offset, 6);
        assert_eq!(mux_samples[2].data_size, 3);

        // 入力範囲も同じ順になり、全体の長さは入力と一致する
        assert_eq!(arranged.payload_size, data.len());
        assert_eq!(
            arranged.payload_ranges,
            vec![&data[0..2], &data[5..9], &data[2..5],],
            "入力範囲が muxer の要求順になっている"
        );
    }

    #[test]
    fn test_arrange_payload_rejects_short_data() {
        let samples = vec![build_sample(TrackKind::Video, 4)];
        let error = arrange_payload(samples, &[1, 2, 3]).expect_err("データ不足は拒否されること");
        assert!(error.contains("too short"), "{error}");
    }

    #[test]
    fn test_arrange_payload_rejects_excess_data() {
        let samples = vec![build_sample(TrackKind::Video, 2)];
        let error = arrange_payload(samples, &[1, 2, 3]).expect_err("余剰データは拒否されること");
        assert!(error.contains("mismatch"), "{error}");
    }

    #[test]
    fn test_arrange_payload_rejects_data_size_overflow() {
        let samples = vec![
            build_sample(TrackKind::Video, 1),
            build_sample(TrackKind::Video, usize::MAX),
        ];
        let error =
            arrange_payload(samples, &[1]).expect_err("入力長のオーバーフローは拒否されること");
        assert!(error.contains("sample data size overflow"), "{error}");
    }

    /// 映像と音声を交互に並べた入力を mux し、データと時刻を読み戻して確認する
    fn assert_interleaved_segment_roundtrip(with_sidx: bool) {
        let samples_json = format!(
            r#"[
                {{"track_kind":"video","timescale":90000,"duration":3000,"keyframe":true,"composition_time_offset":null,"data_size":3,"sample_entry":{AVC1_SAMPLE_ENTRY_JSON}}},
                {{"track_kind":"audio","timescale":48000,"duration":960,"keyframe":true,"composition_time_offset":null,"data_size":2,"sample_entry":{OPUS_SAMPLE_ENTRY_JSON}}},
                {{"track_kind":"video","timescale":90000,"duration":3000,"keyframe":false,"composition_time_offset":null,"data_size":4}},
                {{"track_kind":"audio","timescale":48000,"duration":960,"keyframe":true,"composition_time_offset":null,"data_size":3}}
            ]"#
        );
        let sample_data = [11u8, 12, 13, 21, 22, 31, 32, 33, 34, 41, 42, 43];
        let mut muxer =
            Inner::with_options(SegmentMuxerOptions::default()).expect("muxer を作れること");
        let prepared =
            prepare_media_segment(&samples_json, &sample_data).expect("入力を準備できること");
        assert_eq!(prepared.samples.len(), 4);
        assert_eq!(prepared.payload_size, sample_data.len());
        assert_eq!(
            prepared.payload_ranges,
            vec![
                &sample_data[0..3],
                &sample_data[5..9],
                &sample_data[3..5],
                &sample_data[9..12],
            ],
            "入力範囲が muxer の要求順になっている"
        );

        let metadata = if with_sidx {
            muxer.create_media_segment_metadata_with_sidx(&prepared.samples)
        } else {
            muxer.create_media_segment_metadata(&prepared.samples)
        }
        .expect("メタデータを作れること");
        let segment = append_payload(metadata, &prepared.payload_ranges, prepared.payload_size);
        let init_segment = muxer
            .init_segment_bytes()
            .expect("初期化セグメントを作れること");

        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("初期化セグメントを読めること");
        let demuxed = demuxer
            .handle_media_segment(&segment)
            .expect("メディアセグメントを読めること");
        let expected = [
            (TrackKind::Video, 0u64, 3000u32, &sample_data[0..3]),
            (TrackKind::Video, 3000, 3000, &sample_data[5..9]),
            (TrackKind::Audio, 0, 960, &sample_data[3..5]),
            (TrackKind::Audio, 960, 960, &sample_data[9..12]),
        ];
        assert_eq!(demuxed.len(), expected.len());
        for (sample, (track_kind, timestamp, duration, payload)) in demuxed.iter().zip(expected) {
            assert_eq!(sample.track.kind, track_kind);
            assert_eq!(sample.timestamp, timestamp);
            assert_eq!(sample.duration, duration);
            assert_eq!(sample.data_size, payload.len());
            let start =
                usize::try_from(sample.data_offset).expect("オフセットが usize に収まること");
            assert_eq!(&segment[start..start + sample.data_size], payload);
        }
    }

    #[test]
    fn test_media_segment_roundtrips_interleaved_tracks() {
        assert_interleaved_segment_roundtrip(false);
    }

    #[test]
    fn test_media_segment_with_sidx_roundtrips_interleaved_tracks() {
        assert_interleaved_segment_roundtrip(true);
    }

    /// トップレベルの `samples` が空配列なら 0 件として受理すること
    #[test]
    fn test_parse_json_samples_accepts_empty_array() {
        let samples = parse_json_samples("[]").expect("空配列は受理されること");
        assert!(samples.is_empty());
    }

    /// トップレベルの `samples` の件数上限ちょうどは受理し、1 件超過は変換前に拒否すること
    ///
    /// 32,769 要素の JSON を構築するため Miri では実行しない。
    #[test]
    #[cfg(not(miri))]
    fn test_parse_json_samples_enforces_element_count() {
        let sample = r#"{"track_kind":"video","timescale":90000,"duration":3000,"keyframe":true,"data_size":0}"#;

        // 上限ちょうどは受理する
        let entries = vec![sample; crate::json_limit::MAX_SAMPLE_COUNT].join(",");
        let json = format!("[{entries}]");
        let samples = parse_json_samples(&json).expect("上限ちょうどは受理されること");
        assert_eq!(samples.len(), crate::json_limit::MAX_SAMPLE_COUNT);

        // 上限を 1 件超える配列の先頭に型が不正な要素を置き、件数エラーが優先されることを確認する
        let mut entries = vec![sample; crate::json_limit::MAX_SAMPLE_COUNT + 1];
        entries[0] = r#"{"track_kind":"x"}"#;
        let json = format!("[{}]", entries.join(","));
        let error = parse_json_samples(&json).expect_err("上限超過は拒否されること");
        assert!(
            error
                .to_string()
                .contains("samples must contain at most 32768 entries"),
            "件数超過のエラーが要素のエラーより優先されること: {error}"
        );

        // 上限内の先頭要素のエラーは従来どおり要素のエラーになる
        let error = parse_json_samples(r#"[{"track_kind":"x"}]"#)
            .expect_err("要素の型エラーは拒否されること");
        assert!(
            !error.to_string().contains("at most 32768"),
            "件数のエラーではなく要素のエラーになること: {error}"
        );
    }
}
