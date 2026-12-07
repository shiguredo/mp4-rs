//! WebCodecs の音声コーデック設定から音声サンプルエントリーを構築する
use shiguredo_mp4::FixedPointNumber;
use shiguredo_mp4::Uint;
use shiguredo_mp4::bitstream::aac::{
    Mp4aSampleEntryConfig, build_mp4a_box, parse_audio_specific_config,
};
use shiguredo_mp4::boxes::{
    AudioSampleEntryFields, DflaBox, DopsBox, FlacBox, FlacMetadataBlock, Mp4aBox, OpusBox,
};

use super::{format_sample_entry, parse_description};

/// 音声コーデックの設定 JSON からサンプルエントリー JSON を構築する
pub(super) fn build(
    value: nojson::RawJsonValue<'_, '_>,
    codec: &str,
    codec_prefix: &str,
) -> Result<String, String> {
    match codec_prefix {
        "mp4a" => {
            let sample_entry = build_mp4a_sample_entry(value)?;
            Ok(format_sample_entry(|f| {
                crate::boxes_mp4a::fmt_json(f, &sample_entry)
            }))
        }
        "opus" => {
            let sample_entry = build_opus_sample_entry(value)?;
            Ok(format_sample_entry(|f| {
                crate::boxes_opus::fmt_json(f, &sample_entry)
            }))
        }
        "flac" => {
            let sample_entry = build_flac_sample_entry(value)?;
            Ok(format_sample_entry(|f| {
                crate::boxes_flac::fmt_json(f, &sample_entry)
            }))
        }
        _ => Err(format!(
            "unsupported WebCodecs codec: kind=audio, codec={codec}"
        )),
    }
}

/// AAC の AudioSpecificConfig から `Mp4aBox` を構築する
fn build_mp4a_sample_entry(value: nojson::RawJsonValue<'_, '_>) -> Result<Mp4aBox, String> {
    let description = parse_description(value, true)?;
    let asc = parse_audio_specific_config(&description)
        .map_err(|error| format!("failed to parse AAC AudioSpecificConfig: {error}"))?;
    // WebCodecs の AAC エンコーダーはビットレートを必須にしないため、
    // ES 記述子のビットレートは 0 (不明) として構築する。
    build_mp4a_box(
        &asc,
        &Mp4aSampleEntryConfig {
            es_id: 1,
            buffer_size_db: 0,
            max_bitrate: 0,
            avg_bitrate: 0,
        },
    )
    .map_err(|error| format!("failed to build mp4a box: {error}"))
}

/// 省略可能な u16 メンバーを読み取る
fn optional_u16_member(
    value: nojson::RawJsonValue<'_, '_>,
    name: &str,
) -> Result<Option<u16>, String> {
    match value
        .to_member(name)
        .map_err(|error| error.to_string())?
        .optional()
    {
        Some(member) if member.kind() != nojson::JsonValueKind::Null => member
            .try_into()
            .map(Some)
            .map_err(|error: nojson::JsonParseError| error.to_string()),
        _ => Ok(None),
    }
}

/// 省略可能な u32 メンバーを読み取る
fn optional_u32_member(
    value: nojson::RawJsonValue<'_, '_>,
    name: &str,
) -> Result<Option<u32>, String> {
    match value
        .to_member(name)
        .map_err(|error| error.to_string())?
        .optional()
    {
        Some(member) if member.kind() != nojson::JsonValueKind::Null => member
            .try_into()
            .map(Some)
            .map_err(|error: nojson::JsonParseError| error.to_string()),
        _ => Ok(None),
    }
}

/// OpusHead の解析結果
struct OpusHead {
    channels: u8,
    pre_skip: u16,
    input_sample_rate: u32,
    output_gain: i16,
    mapping_family: u8,
}

/// OpusHead / AudioEncoderConfig から `OpusBox` を構築する
fn build_opus_sample_entry(value: nojson::RawJsonValue<'_, '_>) -> Result<OpusBox, String> {
    let description = parse_description(value, false)?;
    let head = if description.is_empty() {
        // description がない場合はトラック設定から最小限の dOps を組み立てる。
        // pre-skip は Opus の 48 kHz 基準で一般的な 312 サンプルを使う。
        let channels = optional_u16_member(value, "channelCount")?.unwrap_or(2);
        let input_sample_rate = optional_u32_member(value, "sampleRate")?.unwrap_or(48_000);
        if channels == 0 || channels > u16::from(u8::MAX) {
            return Err("channelCount must be between 1 and 255".to_string());
        }
        if input_sample_rate == 0 {
            return Err("sampleRate must be greater than zero".to_string());
        }
        OpusHead {
            channels: channels as u8,
            pre_skip: 312,
            input_sample_rate,
            output_gain: 0,
            mapping_family: 0,
        }
    } else {
        parse_opus_head(&description)?
    };
    if head.mapping_family != 0 {
        return Err(format!(
            "Opus channel mapping family {} is not supported",
            head.mapping_family
        ));
    }
    Ok(OpusBox {
        audio: AudioSampleEntryFields {
            data_reference_index: AudioSampleEntryFields::DEFAULT_DATA_REFERENCE_INDEX,
            channelcount: u16::from(head.channels),
            samplesize: 16,
            // Opus のサンプルレートは常に 48 kHz。元の入力を保持するのは dOps 側。
            samplerate: FixedPointNumber::new(48_000, 0),
        },
        dops_box: DopsBox {
            output_channel_count: head.channels,
            pre_skip: head.pre_skip,
            input_sample_rate: head.input_sample_rate,
            output_gain: head.output_gain,
        },
        unknown_boxes: Vec::new(),
    })
}

/// OpusHead（Ogg Opus の Identification Header）を解析する
fn parse_opus_head(description: &[u8]) -> Result<OpusHead, String> {
    if description.len() < 19 || &description[..8] != b"OpusHead" {
        return Err("Opus description must be an OpusHead structure".to_string());
    }
    let version = description[8];
    if version != 1 {
        return Err(format!("unsupported OpusHead version: {version}"));
    }
    let channels = description[9];
    if channels == 0 {
        return Err("OpusHead channel count must be greater than zero".to_string());
    }
    let pre_skip = u16::from_le_bytes([description[10], description[11]]);
    let input_sample_rate = u32::from_le_bytes([
        description[12],
        description[13],
        description[14],
        description[15],
    ]);
    let output_gain = i16::from_le_bytes([description[16], description[17]]);
    let mapping_family = description[18];
    if mapping_family == 0 && description.len() != 19 {
        return Err("OpusHead with channel mapping family 0 must be 19 bytes".to_string());
    }
    Ok(OpusHead {
        channels,
        pre_skip,
        input_sample_rate,
        output_gain,
        mapping_family,
    })
}

/// FLAC の STREAMINFO から得られる音声トラック情報
struct FlacStreamInfo {
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
}

/// FLAC description (`fLaC` + STREAMINFO) から `FlacBox` を構築する
fn build_flac_sample_entry(value: nojson::RawJsonValue<'_, '_>) -> Result<FlacBox, String> {
    let description = parse_description(value, true)?;
    let (metadata_blocks, stream_info) = parse_flac_description(&description)?;
    let sample_rate_integer = if stream_info.sample_rate <= u32::from(u16::MAX) {
        stream_info.sample_rate as u16
    } else {
        // AudioSampleEntry の 16.16 固定小数点の整数部に収まらない場合は 0 にし、
        // 実際の値は STREAMINFO 側に残す。
        0
    };
    Ok(FlacBox {
        audio: AudioSampleEntryFields {
            data_reference_index: AudioSampleEntryFields::DEFAULT_DATA_REFERENCE_INDEX,
            channelcount: stream_info.channels,
            samplesize: stream_info.bits_per_sample,
            samplerate: FixedPointNumber::new(sample_rate_integer, 0),
        },
        dfla_box: DflaBox { metadata_blocks },
        unknown_boxes: Vec::new(),
    })
}

/// FLAC の `fLaC` + メタデータブロック列を解析する
fn parse_flac_description(
    description: &[u8],
) -> Result<(Vec<FlacMetadataBlock>, FlacStreamInfo), String> {
    if description.len() < 4 || &description[..4] != b"fLaC" {
        return Err("FLAC description must start with the fLaC marker".to_string());
    }
    let mut offset = 4;
    let mut metadata_blocks = Vec::new();
    loop {
        if offset + 4 > description.len() {
            return Err("FLAC description is truncated at a metadata block header".to_string());
        }
        let first_byte = description[offset];
        offset += 1;
        let last = first_byte & 0x80 != 0;
        let block_type = first_byte & 0x7f;
        let length = (usize::from(description[offset]) << 16)
            | (usize::from(description[offset + 1]) << 8)
            | usize::from(description[offset + 2]);
        offset += 3;
        let end = offset
            .checked_add(length)
            .ok_or_else(|| "FLAC metadata block length overflow".to_string())?;
        if end > description.len() {
            return Err("FLAC description is truncated in a metadata block".to_string());
        }
        metadata_blocks.push(FlacMetadataBlock {
            last_metadata_block_flag: Uint::new(u8::from(last)),
            block_type: Uint::new(block_type),
            block_data: description[offset..end].to_vec(),
        });
        offset = end;
        if last {
            break;
        }
    }
    if offset != description.len() {
        return Err("FLAC description has trailing bytes".to_string());
    }
    if metadata_blocks.is_empty()
        || metadata_blocks[0].block_type != FlacMetadataBlock::BLOCK_TYPE_STREAMINFO
    {
        return Err("the first FLAC metadata block must be STREAMINFO".to_string());
    }
    if metadata_blocks[0].block_data.len() != 34 {
        return Err("FLAC STREAMINFO must be 34 bytes".to_string());
    }
    let stream_info = parse_flac_streaminfo(&metadata_blocks[0].block_data)?;
    Ok((metadata_blocks, stream_info))
}

/// FLAC の STREAMINFO からサンプルレート、チャンネル数、ビット深度を読み取る
fn parse_flac_streaminfo(data: &[u8]) -> Result<FlacStreamInfo, String> {
    if data.len() != 34 {
        return Err("FLAC STREAMINFO must be 34 bytes".to_string());
    }
    // 先頭 10 バイトはブロックサイズとフレームサイズなので、その後から読む。
    let mut bit_offset = 80;
    let sample_rate = read_bits(data, &mut bit_offset, 20)? as u32;
    let channels = read_bits(data, &mut bit_offset, 3)? as u16 + 1;
    let bits_per_sample = read_bits(data, &mut bit_offset, 5)? as u16 + 1;
    // total samples は 36 ビット。ここでは使用しない。
    let _ = read_bits(data, &mut bit_offset, 36)?;
    if sample_rate == 0 {
        return Err("FLAC sample rate must be greater than zero".to_string());
    }
    if channels == 0 || channels > 8 {
        return Err("FLAC channel count must be between 1 and 8".to_string());
    }
    if bits_per_sample == 0 || bits_per_sample > 32 {
        return Err("FLAC bits per sample must be between 1 and 32".to_string());
    }
    Ok(FlacStreamInfo {
        sample_rate,
        channels,
        bits_per_sample,
    })
}

/// MSB first のビット列を読み取る
fn read_bits(data: &[u8], bit_offset: &mut usize, count: usize) -> Result<u64, String> {
    let mut value = 0u64;
    for _ in 0..count {
        let byte = data
            .get(*bit_offset / 8)
            .ok_or_else(|| "FLAC STREAMINFO is truncated".to_string())?;
        let bit = (byte >> (7 - (*bit_offset % 8))) & 1;
        value = (value << 1) | u64::from(bit);
        *bit_offset += 1;
    }
    Ok(value)
}
