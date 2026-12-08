//! WebCodecs の VP9 設定をサンプルエントリーに変換する

use shiguredo_mp4::Uint;
use shiguredo_mp4::boxes::{Vp09Box, VpccBox};

use crate::boxes_vp09 as vp09;
use crate::webcodecs::{decode_description, format_sample_entry, parse_description};

use super::parse_visual_fields;

/// VP9 の設定からサンプルエントリー JSON を構築する
pub(super) fn build(value: nojson::RawJsonValue<'_, '_>, codec: &str) -> Result<String, String> {
    let vpcc_box = match parse_description(value, false)? {
        description if description.is_empty() => {
            let mut vpcc = parse_codec_string(codec)?;
            apply_colour_space(&mut vpcc, value).map_err(|error| error.to_string())?;
            check_rgb_subsampling(&vpcc)?;
            vpcc
        }
        description => decode_description(b"vpcC", &description)?,
    };
    let sample_entry = Vp09Box {
        visual: parse_visual_fields(value)?,
        vpcc_box,
        unknown_boxes: Vec::new(),
    };
    Ok(format_sample_entry(|f| vp09::fmt_json(f, &sample_entry)))
}

/// VP9 のコーデック文字列から `vpcC` を組み立てる
fn parse_codec_string(codec: &str) -> Result<VpccBox, String> {
    let mut parts = codec.split('.');
    if parts.next() != Some("vp09") {
        return Err(format!("invalid VP9 codec string: {codec}"));
    }
    let profile = parts
        .next()
        .ok_or_else(|| format!("invalid VP9 codec string: {codec}"))?
        .parse::<u8>()
        .map_err(|_| format!("invalid VP9 profile: {codec}"))?;
    let level = parts
        .next()
        .ok_or_else(|| format!("invalid VP9 codec string: {codec}"))?
        .parse::<u8>()
        .map_err(|_| format!("invalid VP9 level: {codec}"))?;
    let bit_depth = parts
        .next()
        .ok_or_else(|| format!("invalid VP9 codec string: {codec}"))?
        .parse::<u8>()
        .map_err(|_| format!("invalid VP9 bit depth: {codec}"))?;
    if !matches!(bit_depth, 8 | 10 | 12) {
        return Err(format!("invalid VP9 bit depth: {bit_depth}"));
    }

    // VP Codec ISO Media File Format Binding v1.0 の Codecs Parameter String では、
    // 色情報の 5 項目をすべて省略したときだけ既定値を使用する。将来の改訂で変わる可能性がある。
    let mut colour_fields = [1, 1, 1, 1, 0];
    if parts.clone().next().is_some() {
        for field in &mut colour_fields {
            let part = parts
                .next()
                .filter(|part| part.len() == 2 && part.as_bytes().iter().all(u8::is_ascii_digit))
                .ok_or_else(|| format!("invalid VP9 codec colour fields: {codec}"))?;
            *field = part
                .parse::<u8>()
                .map_err(|_| format!("invalid VP9 codec colour fields: {codec}"))?;
        }
        if parts.next().is_some() {
            return Err(format!("invalid VP9 codec colour fields: {codec}"));
        }
    }
    let [
        chroma_subsampling,
        colour_primaries,
        transfer_characteristics,
        matrix_coefficients,
        full_range,
    ] = colour_fields;
    if chroma_subsampling > 3 {
        return Err(format!(
            "invalid VP9 chroma subsampling: {chroma_subsampling}"
        ));
    }
    if full_range > 1 {
        return Err(format!("invalid VP9 full range flag: {full_range}"));
    }
    let vpcc = VpccBox {
        profile,
        level,
        bit_depth: Uint::new(bit_depth),
        chroma_subsampling: Uint::new(chroma_subsampling),
        video_full_range_flag: Uint::new(full_range),
        colour_primaries,
        transfer_characteristics,
        matrix_coefficients,
        codec_initialization_data: Vec::new(),
    };
    check_rgb_subsampling(&vpcc)?;
    Ok(vpcc)
}

/// 色空間のうち、エンコーダーが確定した項目を `vpcC` に反映する
fn apply_colour_space(
    vpcc: &mut VpccBox,
    value: nojson::RawJsonValue<'_, '_>,
) -> Result<(), nojson::JsonParseError> {
    let Some(colour_space) = non_null_member(value, "colorSpace")? else {
        return Ok(());
    };
    // WebCodecs §9.11–9.13 が参照する ITU-T H.273 §8.1–8.3 の符号値を使う。
    // WebCodecs の改訂で値が増える場合があるため、不明な名前は既存の指定を上書きしない。
    if let Some(primaries) = colour_code(
        colour_space,
        "primaries",
        &[
            ("bt709", 1),
            ("bt470bg", 5),
            ("smpte170m", 6),
            ("bt2020", 9),
            ("smpte432", 12),
        ],
    )? {
        vpcc.colour_primaries = primaries;
    }
    if let Some(transfer) = colour_code(
        colour_space,
        "transfer",
        &[
            ("bt709", 1),
            ("smpte170m", 6),
            ("iec61966-2-1", 13),
            ("linear", 8),
            ("pq", 16),
            ("hlg", 18),
        ],
    )? {
        vpcc.transfer_characteristics = transfer;
    }
    if let Some(matrix) = colour_code(
        colour_space,
        "matrix",
        &[
            ("rgb", 0),
            ("bt709", 1),
            ("bt470bg", 5),
            ("smpte170m", 6),
            ("bt2020-ncl", 9),
        ],
    )? {
        vpcc.matrix_coefficients = matrix;
    }
    if let Some(full_range) = non_null_member(colour_space, "fullRange")? {
        let full_range: bool = full_range.try_into()?;
        vpcc.video_full_range_flag = Uint::new(u8::from(full_range));
    }
    Ok(())
}

/// VP Codec ISO Media File Format Binding v1.0 の RGB と 4:4:4 の制約を検査する
fn check_rgb_subsampling(vpcc: &VpccBox) -> Result<(), String> {
    if vpcc.matrix_coefficients == 0 && vpcc.chroma_subsampling.get() != 3 {
        return Err("VP9 RGB matrix requires 4:4:4 chroma subsampling in the codec string".into());
    }
    Ok(())
}

/// 色空間の名前を CICP の数値に変換する
fn colour_code(
    colour_space: nojson::RawJsonValue<'_, '_>,
    member: &str,
    codes: &[(&str, u8)],
) -> Result<Option<u8>, nojson::JsonParseError> {
    let Some(value) = non_null_member(colour_space, member)? else {
        return Ok(None);
    };
    let value = value.to_unquoted_string_str()?;
    Ok(codes
        .iter()
        .find_map(|&(name, code)| (name == value.as_ref()).then_some(code)))
}

/// 未指定と null を区別せずに読み取る
fn non_null_member<'text, 'raw>(
    value: nojson::RawJsonValue<'text, 'raw>,
    name: &str,
) -> Result<Option<nojson::RawJsonValue<'text, 'raw>>, nojson::JsonParseError> {
    Ok(value
        .to_member(name)?
        .optional()
        .filter(|member| member.kind() != nojson::JsonValueKind::Null))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_full_codec_string_preserves_colour_fields() {
        // VP Codec ISO Media File Format Binding のコーデック文字列の例。
        let vpcc = parse_codec_string("vp09.02.10.10.01.09.16.09.01")
            .expect("すべての色フィールドを読み取れる");
        assert_eq!(vpcc.bit_depth.get(), 10);
        assert_eq!(vpcc.colour_primaries, 9);
        assert_eq!(vpcc.transfer_characteristics, 16);
        assert_eq!(vpcc.matrix_coefficients, 9);
        assert!(vpcc.video_full_range_flag.as_bool());
    }

    #[test]
    fn test_rejects_invalid_colour_suffixes() {
        for codec in [
            "vp09.00.10.08.01.09",
            "vp09.00.10.08.04.01.01.01.00",
            "vp09.00.10.08.01.01.01.01.02",
            "vp09.00.10.08.01.01.01.01.00.extra",
            "vp09.00.10.08.01.01.01.00.00",
        ] {
            assert!(
                parse_codec_string(codec).is_err(),
                "不正な色フィールド: {codec}"
            );
        }
    }

    #[test]
    fn test_encoder_colour_metadata_overrides_only_defined_fields() {
        let config = nojson::RawJson::parse(
            r#"{"width":64,"height":48,"colorSpace":{"primaries":"smpte170m","transfer":null,"fullRange":false}}"#,
        )
        .expect("設定 JSON を読み取れる");
        let json = build(config.value(), "vp09.00.10.08.01.01.13.05.01")
            .expect("色空間を指定した VP9 設定を変換できる");
        let entry = nojson::RawJson::parse(&json).expect("出力 JSON を読み取れる");
        let entry = vp09::parse_json(entry.value()).expect("出力は muxer が解釈できる");
        assert_eq!(entry.vpcc_box.colour_primaries, 6);
        assert_eq!(entry.vpcc_box.transfer_characteristics, 13);
        assert_eq!(entry.vpcc_box.matrix_coefficients, 5);
        assert!(!entry.vpcc_box.video_full_range_flag.as_bool());
    }
}
