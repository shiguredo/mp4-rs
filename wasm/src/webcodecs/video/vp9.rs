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
    // VP Codec ISO Media File Format Binding v1.1 の Codecs Parameter String では、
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
    // 同仕様の VP Codec Configuration Box のプロファイル表に従う。
    // 0 と 1 はともに 4:2:0 で、クロマの位置だけが異なる。2 は 4:2:2、3 は 4:4:4。
    // エンコーダーが受理した文字列でも、矛盾する値を vpcC に記録してはいけない。
    if !matches!(
        (profile, bit_depth, chroma_subsampling),
        (0, 8, 0 | 1) | (1, 8, 2 | 3) | (2, 10 | 12, 0 | 1) | (3, 10 | 12, 2 | 3)
    ) {
        return Err(format!(
            "invalid VP9 profile {profile}, bit depth {bit_depth} and chroma subsampling {chroma_subsampling} combination"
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

    /// 出力 JSON を muxer と同じ経路で読み戻して vpcC を検査する
    fn build_vpcc(config: &str, codec: &str) -> VpccBox {
        let config = nojson::RawJson::parse(config).expect("設定 JSON を読み取れる");
        let json = build(config.value(), codec).expect("VP9 設定を変換できる");
        let entry = nojson::RawJson::parse(&json).expect("出力 JSON を読み取れる");
        vp09::parse_json(entry.value())
            .expect("出力は muxer が解釈できる")
            .vpcc_box
    }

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
    fn test_profile_rejects_incompatible_depth_or_subsampling() {
        // 各値が単独で範囲内でも、組み合わせが不正なら vpcC を作らない。
        // 色情報を省略した場合も既定の 4:2:0 とプロファイルの整合を検査する。
        for codec in [
            "vp09.00.10.08.03.01.01.01.00",
            "vp09.01.10.08",
            "vp09.02.10.10.02.01.01.01.00",
            "vp09.03.10.12.00.01.01.01.00",
            "vp09.00.10.10",
            "vp09.02.10.08",
            "vp09.04.10.08",
        ] {
            let error = parse_codec_string(codec).expect_err("不正な組み合わせを拒否する");
            assert!(error.contains("VP9 profile"), "{codec}: {error}");
        }
    }

    #[test]
    fn test_profile_preserves_compatible_subsampling() {
        // 4:2:0 の 2 種類の位置指定を区別し、4:2:2 と 4:4:4 もそのまま保持する。
        for (codec, expected) in [
            ("vp09.00.10.08.00.01.01.01.00", 0),
            ("vp09.02.10.12", 1),
            ("vp09.01.10.08.02.01.01.01.00", 2),
            ("vp09.03.10.10.03.01.01.01.00", 3),
        ] {
            let vpcc = parse_codec_string(codec).expect("正しい組み合わせを受理する");
            assert_eq!(vpcc.chroma_subsampling.get(), expected, "{codec}");
        }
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
        // null と省略は元の値を維持するが、明示された false は反映する。
        let vpcc = build_vpcc(
            r#"{"width":64,"height":48,"colorSpace":{"primaries":"smpte170m","transfer":null,"fullRange":false}}"#,
            "vp09.00.10.08.01.01.13.05.01",
        );
        assert_eq!(vpcc.colour_primaries, 6);
        assert_eq!(vpcc.transfer_characteristics, 13);
        assert_eq!(vpcc.matrix_coefficients, 5);
        assert!(!vpcc.video_full_range_flag.as_bool());
    }

    #[test]
    fn test_encoder_colour_names_map_to_cicp_codes() {
        // コーデック文字列の 3 項目をすべて 2 (未指定) にして、変換漏れを検出する。
        // 各列は独立に検査し、未知の名前でもほかの列は変換されることを確かめる。
        for (primaries, transfer, matrix, expected) in [
            ("bt709", "iec61966-2-1", "rgb", [1, 13, 0]),
            ("bt470bg", "bt709", "bt470bg", [5, 1, 5]),
            ("smpte170m", "smpte170m", "smpte170m", [6, 6, 6]),
            ("bt2020", "pq", "bt2020-ncl", [9, 16, 9]),
            ("smpte432", "linear", "bt709", [12, 8, 1]),
            ("unknown", "hlg", "unknown", [2, 18, 2]),
            ("bt2020", "unknown", "bt709", [9, 2, 1]),
        ] {
            let config = nojson::json(|f| {
                f.object(|f| {
                    f.member("width", 64)?;
                    f.member("height", 48)?;
                    f.member(
                        "colorSpace",
                        nojson::json(|f| {
                            f.object(|f| {
                                f.member("primaries", primaries)?;
                                f.member("transfer", transfer)?;
                                f.member("matrix", matrix)?;
                                f.member("fullRange", true)
                            })
                        }),
                    )
                })
            })
            .to_string();
            let vpcc = build_vpcc(&config, "vp09.01.10.08.03.02.02.02.00");
            assert_eq!(
                [
                    vpcc.colour_primaries,
                    vpcc.transfer_characteristics,
                    vpcc.matrix_coefficients
                ],
                expected,
                "色空間の変換結果が異なる: {config}"
            );
            assert!(vpcc.video_full_range_flag.as_bool(), "フルレンジになる");
        }
    }

    #[test]
    fn test_rgb_from_encoder_requires_444() {
        // コーデック文字列だけでは有効でも、上書き後に RGB と 4:2:0 は両立しない。
        let config =
            nojson::RawJson::parse(r#"{"width":64,"height":48,"colorSpace":{"matrix":"rgb"}}"#)
                .expect("設定 JSON を読み取れる");
        let error = build(config.value(), "vp09.00.10.08").expect_err("RGB と 4:2:0 は拒否する");
        assert!(error.contains("4:4:4"), "{error}");
    }

    #[test]
    fn test_explicit_vpcc_takes_precedence_over_colour_metadata() {
        // 明示した vpcC の 3 項目 (6, 6, 6) はコーデック文字列や colorSpace で上書きしない。
        let vpcc = build_vpcc(
            r#"{"width":64,"height":48,"description":[1,0,0,0,0,10,130,6,6,6,0,0],"colorSpace":{"primaries":"bt2020","transfer":"pq","matrix":"bt2020-ncl"}}"#,
            "vp09.00.10.08",
        );
        assert_eq!(vpcc.colour_primaries, 6);
        assert_eq!(vpcc.transfer_characteristics, 6);
        assert_eq!(vpcc.matrix_coefficients, 6);
    }
}
