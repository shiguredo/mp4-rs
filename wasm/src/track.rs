//! デマルチプレックス結果（トラック情報・サンプル情報・入力要求）の JSON 変換
//!
//! JavaScript 側に返す小さな構造体を JSON 文字列へ変換する。
//! マルチプレクサへ渡すサンプル JSON の解釈は `crate::mux_sample` が担当する。
//! スキーマは `wasm/README.md` に記載している。
use shiguredo_mp4::{
    TrackKind,
    demux::{RequiredInput, Sample, TrackInfo},
};

use crate::sample_entry::fmt_json as fmt_json_sample_entry;

/// 1 回の出力で返すサンプルの件数上限
///
/// 8 MiB の予算を 1 件 256 バイト目安で割った wasm 独自の上限である。
const MAX_SAMPLE_COUNT: usize = 32_768;

// テストで整形の回数を数えるためのカウンター
#[cfg(test)]
thread_local! {
    static FORMAT_PASSES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

#[cfg(test)]
fn format_passes() -> usize {
    FORMAT_PASSES.with(|count| count.get())
}

#[cfg(test)]
fn reset_format_passes() {
    FORMAT_PASSES.with(|count| count.set(0));
}

// テストで計数ライターが受け入れたバイト数を観測するためのカウンター
#[cfg(test)]
thread_local! {
    static COUNTED_BYTES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

#[cfg(test)]
fn counted_bytes() -> usize {
    COUNTED_BYTES.with(|count| count.get())
}

#[cfg(test)]
fn reset_counted_bytes() {
    COUNTED_BYTES.with(|count| count.set(0));
}

/// サンプル配列の JSON 変換に失敗した理由
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FmtSampleArrayError {
    /// サンプル数が上限を超えた
    SampleCountExceeds,
    /// 出力 JSON が上限バイト数を超えた
    JsonLengthExceeds,
}

impl FmtSampleArrayError {
    /// JavaScript 側へ返すエラーメッセージ
    pub(crate) const fn message(self) -> &'static str {
        match self {
            Self::SampleCountExceeds => "sample count exceeds output limit",
            Self::JsonLengthExceeds => "sample JSON exceeds output limit",
        }
    }
}

/// 出力先へ書かずに UTF-8 バイト数だけを計数する `fmt::Write`
///
/// 加算がオーバーフローした場合、または上限を超えた場合は `fmt::Error` で整形を中断する。
struct CountingWriter {
    len: usize,
    limit: usize,
}

impl CountingWriter {
    fn new(limit: usize) -> Self {
        Self { len: 0, limit }
    }
}

impl core::fmt::Write for CountingWriter {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let len = self.len.checked_add(s.len()).ok_or(core::fmt::Error)?;
        if len > self.limit {
            return Err(core::fmt::Error);
        }
        self.len = len;
        #[cfg(test)]
        COUNTED_BYTES.with(|count| count.set(len));
        Ok(())
    }
}

/// サンプル配列を JSON として出力先へ書き込む
fn write_sample_array(
    writer: &mut impl core::fmt::Write,
    samples: &[Sample<'_>],
) -> core::fmt::Result {
    #[cfg(test)]
    FORMAT_PASSES.with(|count| count.set(count.get() + 1));
    write!(
        writer,
        "{}",
        nojson::json(|f| {
            f.array(|f| {
                for sample in samples {
                    f.element(nojson::json(|f| fmt_sample(f, sample)))?;
                }
                Ok(())
            })
        })
    )
}

/// トラック種別を JavaScript 向けの文字列に変換する
pub(crate) fn track_kind_str(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Audio => "audio",
        TrackKind::Video => "video",
        TrackKind::Subtitle => "subtitle",
    }
}

/// トラック情報の一覧を JSON の配列に変換する
pub(crate) fn fmt_track_info_array(tracks: &[TrackInfo]) -> String {
    nojson::json(|f| {
        f.array(|f| {
            for track in tracks {
                f.element(nojson::json(|f| fmt_track_info(f, track)))?;
            }
            Ok(())
        })
    })
    .to_string()
}

/// トラック情報を JSON に変換する
pub(crate) fn fmt_track_info(
    f: &mut nojson::JsonFormatter<'_, '_>,
    track: &TrackInfo,
) -> std::fmt::Result {
    f.object(|f| {
        f.member("track_id", track.track_id)?;
        f.member("kind", track_kind_str(track.kind))?;
        f.member("duration", track.duration)?;
        f.member("timescale", track.timescale.get())?;
        f.member("movie_timescale", track.movie_timescale.get())?;
        if let Some(edit_list) = &track.edit_list {
            f.member(
                "edit_list",
                nojson::json(|f| {
                    f.object(|f| {
                        f.member("movie_timescale", track.movie_timescale.get())?;
                        f.member("media_timescale", track.timescale.get())?;
                        f.member(
                            "entries",
                            nojson::array(|f| {
                                for entry in &edit_list.entries {
                                    f.element(nojson::json(|f| {
                                        f.object(|f| {
                                            f.member("segment_duration", entry.edit_duration)?;
                                            f.member("media_time", entry.media_time)?;
                                            f.member(
                                                "media_rate",
                                                media_rate_to_f64(entry.media_rate),
                                            )
                                        })
                                    }))?;
                                }
                                Ok(())
                            }),
                        )
                    })
                }),
            )?;
        }
        Ok(())
    })
}

/// 固定小数点数（i16.16）を JSON の数値に変換する
fn media_rate_to_f64(value: shiguredo_mp4::FixedPointNumber<i16, i16>) -> f64 {
    f64::from(value.integer) + f64::from(value.fraction as u16) / 65536.0
}

/// デマルチプレックスしたサンプルの一覧を JSON の配列に変換する
///
/// 1 回の出力は 32,768 件、UTF-8 で 8 MiB までとする。これは入力 JSON と同じ大きさの
/// バイト予算を wasm 側で設ける独自の制限であり、ISO/IEC 14496-12:2022 の 8.8.8.2〜8.8.8.3 は
/// `trun` の行が空でもよいと定めている。そのため、行にフィールドがない形式の小さなサンプルを
/// 多く含む規格に適合する入力も拒否し得る。将来の改訂で変わる可能性がある。
pub(crate) fn fmt_sample_array(samples: &[Sample<'_>]) -> Result<String, FmtSampleArrayError> {
    fmt_sample_array_with_limit(samples, crate::json_limit::MAX_LENGTH)
}

/// 出力長の上限を指定してサンプル配列を JSON の配列に変換する
fn fmt_sample_array_with_limit(
    samples: &[Sample<'_>],
    max_bytes: usize,
) -> Result<String, FmtSampleArrayError> {
    // 件数超過では計数用の整形を始めない
    if samples.len() > MAX_SAMPLE_COUNT {
        return Err(FmtSampleArrayError::SampleCountExceeds);
    }

    let mut counter = CountingWriter::new(max_bytes);
    write_sample_array(&mut counter, samples)
        .map_err(|_| FmtSampleArrayError::JsonLengthExceeds)?;

    // 計数した容量で確保し、同じ内容を書き出す
    let mut output = String::with_capacity(counter.len);
    write_sample_array(&mut output, samples)
        .expect("bug: writing sample JSON to String should not fail");
    debug_assert_eq!(output.len(), counter.len);
    Ok(output)
}

/// デマルチプレックスしたサンプルを JSON に変換する
pub(crate) fn fmt_sample(
    f: &mut nojson::JsonFormatter<'_, '_>,
    sample: &Sample<'_>,
) -> std::fmt::Result {
    f.object(|f| {
        f.member("track_id", sample.track.track_id)?;
        // サンプルエントリーは同じトラックの直前のサンプルから変化がない場合に省略されるため、
        // その場合はキー自体を出力しない（利用側は直前の値を引き継ぐ）
        if let Some(sample_entry) = sample.sample_entry {
            f.member(
                "sample_entry",
                nojson::json(|f| fmt_json_sample_entry(f, sample_entry)),
            )?;
        }
        f.member("keyframe", sample.keyframe)?;
        f.member("timestamp", sample.timestamp)?;
        f.member("duration", sample.duration)?;
        f.member("composition_time_offset", sample.composition_time_offset)?;
        f.member("data_offset", sample.data_offset)?;
        f.member("data_size", sample.data_size)?;
        if let Some(encryption_info) = &sample.encryption_info {
            f.member(
                "encryption_info",
                nojson::json(|f| crate::cenc::fmt_sample_encryption_info(f, encryption_info)),
            )?;
        }
        Ok(())
    })
}

/// 次に必要な入力データを JSON に変換する
///
/// `size` が `null` の場合はファイル末尾までのデータが必要であることを表す。
pub(crate) fn fmt_required_input(
    f: &mut nojson::JsonFormatter<'_, '_>,
    required: RequiredInput,
) -> std::fmt::Result {
    f.object(|f| {
        f.member("position", required.position)?;
        f.member("size", required.size)?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use core::num::NonZeroU32;
    use shiguredo_mp4::boxes::{SampleEncryptionInfo, SampleEntry, Subsample, VttCBox, WvttBox};

    fn test_track() -> TrackInfo {
        TrackInfo {
            track_id: 1,
            kind: TrackKind::Video,
            duration: 0,
            timescale: NonZeroU32::new(90_000).expect("timescale は非ゼロである"),
            movie_timescale: NonZeroU32::new(1000).expect("movie_timescale は非ゼロである"),
            edit_list: None,
        }
    }

    fn test_sample(track: &TrackInfo) -> Sample<'_> {
        Sample {
            track,
            sample_entry: None,
            keyframe: true,
            timestamp: 0,
            duration: 1000,
            data_offset: 48,
            data_size: 1,
            composition_time_offset: None,
            encryption_info: None,
        }
    }

    /// 空配列と上限ちょうど、1 バイト超過の挙動を確認する
    #[test]
    fn test_fmt_sample_array_utf8_length_limit() {
        reset_format_passes();
        assert_eq!(fmt_sample_array(&[]).expect("空配列を変換できる"), "[]");
        assert_eq!(format_passes(), 2, "空配列は計数と書き出しの 2 回整形する");

        let track = test_track();
        let samples = [test_sample(&track), test_sample(&track)];
        let full = fmt_sample_array(&samples).expect("上限内のサンプルを変換できる");
        let full_len = full.len();

        reset_format_passes();
        let exact = fmt_sample_array_with_limit(&samples, full_len)
            .expect("UTF-8 バイト数が上限ちょうどなら受理される");
        assert_eq!(exact, full);
        assert_eq!(format_passes(), 2);

        // 出力長が上限を 1 バイト超えると、計数の途中で中断して 2 回目の整形に進まない
        reset_format_passes();
        let error = fmt_sample_array_with_limit(&samples, full_len - 1)
            .expect_err("上限を 1 バイト超えると失敗する");
        assert_eq!(error, FmtSampleArrayError::JsonLengthExceeds);
        assert_eq!(error.message(), "sample JSON exceeds output limit");
        assert_eq!(
            format_passes(),
            1,
            "出力文字列を作る 2 回目の整形に進まない"
        );

        // 上限を大きく下回る値では、全出力を計数し終える前に中断する
        reset_format_passes();
        reset_counted_bytes();
        let aborted =
            fmt_sample_array_with_limit(&samples, 20).expect_err("上限を大きく下回ると失敗する");
        assert_eq!(aborted, FmtSampleArrayError::JsonLengthExceeds);
        assert_eq!(format_passes(), 1, "計数のみで中断する");
        assert!(
            counted_bytes() <= 20,
            "計数ライターが受け入れたバイト数は上限以下である"
        );
        assert!(
            counted_bytes() < full_len,
            "全出力を計数し終える前に中断する"
        );
    }

    /// 件数超過では計数を開始せず、件数ちょうどでは計数を開始することを確認する
    #[test]
    fn test_fmt_sample_array_count_limit() {
        let track = test_track();
        let sample = test_sample(&track);

        reset_format_passes();
        let over = vec![sample.clone(); MAX_SAMPLE_COUNT + 1];
        let error =
            fmt_sample_array_with_limit(&over, 0).expect_err("上限を 1 件超えるサンプルは失敗する");
        assert_eq!(error, FmtSampleArrayError::SampleCountExceeds);
        assert_eq!(error.message(), "sample count exceeds output limit");
        assert_eq!(format_passes(), 0, "件数超過時は計数用の整形を開始しない");

        // 件数が上限ちょうどなら計数を開始し、この場合は長さ上限 0 で失敗する
        reset_format_passes();
        let at_limit = vec![sample; MAX_SAMPLE_COUNT];
        let error = fmt_sample_array_with_limit(&at_limit, 0)
            .expect_err("長さ上限 0 では計数の途中で失敗する");
        assert_eq!(error, FmtSampleArrayError::JsonLengthExceeds);
        assert_eq!(format_passes(), 1);
    }

    /// 上限内の JSON が sample_entry の省略と暗号化情報を含めて従来と同じ形式であることを確認する
    #[test]
    fn test_fmt_sample_array_keeps_existing_json() {
        let track = test_track();
        let entry = SampleEntry::Wvtt(WvttBox {
            data_reference_index: WvttBox::DEFAULT_DATA_REFERENCE_INDEX,
            vttc_box: VttCBox {
                config: "WEBVTT\n\"あ\"".to_owned(),
            },
            unknown_boxes: Vec::new(),
        });
        let first = Sample {
            track: &track,
            sample_entry: Some(&entry),
            keyframe: true,
            timestamp: 0,
            duration: 1000,
            data_offset: 48,
            data_size: 5,
            composition_time_offset: None,
            encryption_info: None,
        };
        let second = Sample {
            track: &track,
            sample_entry: None,
            keyframe: false,
            timestamp: 1000,
            duration: 1000,
            data_offset: 53,
            data_size: 6,
            composition_time_offset: Some(-2),
            encryption_info: Some(SampleEncryptionInfo {
                iv: vec![1, 2],
                subsamples: vec![Subsample {
                    bytes_of_clear_data: 3,
                    bytes_of_protected_data: 4,
                }],
                kid: None,
                constant_iv: None,
            }),
        };
        let json = fmt_sample_array(&[first, second]).expect("上限内の JSON を変換できる");
        let expected = concat!(
            r#"[{"track_id":1,"sample_entry":{"kind":"wvtt","dataReferenceIndex":1,"config":"WEBVTT\n\"あ\"","unknownBoxes":[]},"keyframe":true,"timestamp":0,"duration":1000,"composition_time_offset":null,"data_offset":48,"data_size":5},"#,
            r#"{"track_id":1,"keyframe":false,"timestamp":1000,"duration":1000,"composition_time_offset":-2,"data_offset":53,"data_size":6,"encryption_info":{"iv":[1,2],"subsamples":[{"bytesOfClearData":3,"bytesOfProtectedData":4}],"kid":null,"constantIv":null}}]"#,
        );
        assert_eq!(json, expected);
    }
}
