//! WebCodecs の AV1 設定をサンプルエントリーに変換する
//!
//! 参照仕様は以下のとおり。
//!
//! - AV1 WebCodecs Registration (W3C Group Note Draft)
//!   §3 は `description` を使わないとし、§4 はタイプ `key` のチャンクが
//!   `KEY_FRAME` を含むとする
//! - AV1 Codec ISO Media File Format Binding v1.3.0
//!   §2.2.4 (幅・高さ)、§2.3.4 (av1C と configOBUs)、§2.4 (AV1 サンプル)
//!
//! これらの仕様は将来改訂される可能性がある。ここでの解釈は上記版に基づく。

use shiguredo_mp4::bitstream::av1::{
    Av1ObuParseContext, Av1ObuType, Av1SampleEntryConfig, build_av01_box,
    parse_frame_header_prefix, parse_obus, parse_sequence_header,
};
use shiguredo_mp4::boxes::{Av01Box, Av1cBox};

use crate::boxes_av01 as av01;
use crate::webcodecs::{decode_description, format_sample_entry, parse_optional_description};

use super::parse_visual_fields;

/// AV1 の設定からサンプルエントリー JSON を構築する
///
/// `description` が明示されている場合は従来どおり `av1C` のペイロードとして
/// デコードする。明示された `description` が空でも自動生成では補わない。
/// `description` が無い場合は `key_chunk` のシーケンスヘッダーから `av1C` を構築する。
pub(super) fn build(
    value: nojson::RawJsonValue<'_, '_>,
    key_chunk: Option<&[u8]>,
) -> Result<String, String> {
    if let Some(description) = parse_optional_description(value)? {
        // 明示された av1C をそのまま使う。空配列もここでデコードに失敗するため、
        // キーチャンクからの自動生成で不正な入力を隠さない。
        let av1c_box: Av1cBox = decode_description(b"av1C", &description)?;
        let sample_entry = Av01Box {
            visual: parse_visual_fields(value)?,
            av1c_box,
            unknown_boxes: Vec::new(),
        };
        return Ok(format_sample_entry(|f| av01::fmt_json(f, &sample_entry)));
    }

    let Some(key_chunk) = key_chunk else {
        return Err("AV1 requires a key chunk or an explicit av1C description".to_string());
    };

    // 幅・高さは JSON の width / height ではなく、キーチャンクのシーケンスヘッダーから
    // 導出する (Binding §2.2.4 の SHALL)。build_av01_box がその変換を行う。
    let sample_entry = build_from_key_chunk(key_chunk)?;
    Ok(format_sample_entry(|f| av01::fmt_json(f, &sample_entry)))
}

/// キーフレームのサンプルから `av01` を構築する
fn build_from_key_chunk(key_chunk: &[u8]) -> Result<Av01Box, String> {
    // WebCodecs のキーチャンクは Low Overhead Bitstream Format の Temporal Unit である
    // (AV1 WebCodecs Registration §2)。MP4 サンプルと同じ `Sample` 規則で解析する。
    let obus = parse_obus(key_chunk, Av1ObuParseContext::Sample)
        .map_err(|error| format!("failed to parse AV1 key chunk: {error}"))?;

    // 最初のフレームを Frame Header OBU または Frame OBU の位置で特定する。
    // Binding §2.4 は、サンプルの先頭フレームが Key Frame かつ show_frame = 1 で
    // あることと、その前に Sequence Header OBU があることを要求する。
    let first_frame_index = obus
        .iter()
        .position(|obu| matches!(obu.obu_type, Av1ObuType::FrameHeader | Av1ObuType::Frame))
        .ok_or("AV1 key chunk must contain a Frame Header or Frame OBU")?;

    // 最初のフレームに適用される Sequence Header は、その直前にある最後のものである。
    // Binding §2.4 は Metadata OBU などが Sequence Header より前にあってよいとするため、
    // 先頭だけでなくフレームより前の範囲を探す。
    let sequence_header_obu = obus[..first_frame_index]
        .iter()
        .rev()
        .find(|obu| matches!(obu.obu_type, Av1ObuType::SequenceHeader))
        .ok_or("AV1 key chunk must contain a Sequence Header OBU before the first frame")?;

    let sequence_header = parse_sequence_header(sequence_header_obu.payload)
        .map_err(|error| format!("failed to parse AV1 sequence header: {error}"))?;

    let frame_obu = &obus[first_frame_index];
    let frame_prefix = parse_frame_header_prefix(frame_obu.payload, &sequence_header)
        .map_err(|error| format!("failed to parse AV1 frame header: {error}"))?;
    if !frame_prefix.is_rap() {
        return Err(
            "AV1 key chunk first frame must be a Key Frame with show_frame = 1 (RAP)".to_string(),
        );
    }

    // configOBUs には Sequence Header OBU だけを入れる。フレームの OBU は入れない。
    // シーケンスヘッダーの後ろにフレームがあるため、この OBU の size フィールドは
    // 必ず存在し、ConfigObus 規則のまま build_av01_box に渡せる。
    let config_obus = sequence_header_obu.obu;
    build_av01_box(
        &sequence_header,
        config_obus,
        &Av1SampleEntryConfig {
            initial_presentation_delay_minus_one: None,
        },
    )
    .map_err(|error| format!("failed to build av01 from AV1 key chunk: {error}"))
}
