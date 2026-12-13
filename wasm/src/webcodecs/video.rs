//! WebCodecs の映像コーデック設定から映像サンプルエントリーを構築する
mod av1;
mod vp9;

use shiguredo_mp4::Uint;
use shiguredo_mp4::boxes::{
    Avc1Box, AvccBox, Hev1Box, Hvc1Box, HvccBox, VisualSampleEntryFields, Vp08Box, VpccBox,
};

use super::{decode_description, format_sample_entry, parse_description};

/// 映像コーデックの設定 JSON からサンプルエントリー JSON を構築する
pub(super) fn build(
    value: nojson::RawJsonValue<'_, '_>,
    codec: &str,
    codec_prefix: &str,
    key_chunk: Option<&[u8]>,
) -> Result<String, String> {
    match codec_prefix {
        "avc1" | "avc3" => {
            let description = parse_description(value, true)?;
            let avcc_box: AvccBox = decode_description(b"avcC", &description)?;
            let sample_entry = Avc1Box {
                visual: parse_visual_fields(value)?,
                avcc_box,
                unknown_boxes: Vec::new(),
            };
            Ok(format_sample_entry(|f| {
                crate::boxes_avc1::fmt_json(f, &sample_entry)
            }))
        }
        "hev1" | "hvc1" => {
            let description = parse_description(value, true)?;
            let hvcc_box: HvccBox = decode_description(b"hvcC", &description)?;
            let visual = parse_visual_fields(value)?;
            if codec_prefix == "hvc1" {
                let sample_entry = Hvc1Box {
                    visual,
                    hvcc_box,
                    unknown_boxes: Vec::new(),
                };
                Ok(format_sample_entry(|f| {
                    crate::boxes_hvc1::fmt_json(f, &sample_entry)
                }))
            } else {
                let sample_entry = Hev1Box {
                    visual,
                    hvcc_box,
                    unknown_boxes: Vec::new(),
                };
                Ok(format_sample_entry(|f| {
                    crate::boxes_hev1::fmt_json(f, &sample_entry)
                }))
            }
        }
        "av01" => av1::build(value, key_chunk),
        "vp8" => {
            // VP8 は WebCodecs でも codec 設定を必要としない。
            let sample_entry = Vp08Box {
                visual: parse_visual_fields(value)?,
                vpcc_box: VpccBox {
                    profile: 0,
                    level: 0,
                    bit_depth: Uint::new(8),
                    chroma_subsampling: Uint::new(1),
                    video_full_range_flag: Uint::new(0),
                    colour_primaries: 1,
                    transfer_characteristics: 1,
                    matrix_coefficients: 1,
                    codec_initialization_data: Vec::new(),
                },
                unknown_boxes: Vec::new(),
            };
            Ok(format_sample_entry(|f| {
                crate::boxes_vp08::fmt_json(f, &sample_entry)
            }))
        }
        "vp09" => vp9::build(value, codec),
        _ => Err(format!(
            "unsupported WebCodecs codec: kind=video, codec={codec}"
        )),
    }
}

/// JSON の映像共通フィールドを読み取る
fn parse_visual_fields(
    value: nojson::RawJsonValue<'_, '_>,
) -> Result<VisualSampleEntryFields, String> {
    let width: u16 = value
        .to_member("width")
        .map_err(|error| error.to_string())?
        .required()
        .map_err(|error| error.to_string())?
        .try_into()
        .map_err(|error: nojson::JsonParseError| error.to_string())?;
    let height: u16 = value
        .to_member("height")
        .map_err(|error| error.to_string())?
        .required()
        .map_err(|error| error.to_string())?
        .try_into()
        .map_err(|error: nojson::JsonParseError| error.to_string())?;
    if width == 0 || height == 0 {
        return Err("width and height must be greater than zero".to_string());
    }
    Ok(VisualSampleEntryFields {
        data_reference_index: VisualSampleEntryFields::DEFAULT_DATA_REFERENCE_INDEX,
        width,
        height,
        horizresolution: VisualSampleEntryFields::DEFAULT_HORIZRESOLUTION,
        vertresolution: VisualSampleEntryFields::DEFAULT_VERTRESOLUTION,
        frame_count: VisualSampleEntryFields::DEFAULT_FRAME_COUNT,
        compressorname: VisualSampleEntryFields::NULL_COMPRESSORNAME,
        depth: VisualSampleEntryFields::DEFAULT_DEPTH,
    })
}
