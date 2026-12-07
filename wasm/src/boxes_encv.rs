//! CENC で保護された映像サンプルエントリー（`encv`）の JSON 変換
use shiguredo_mp4::boxes::EncvBox;

/// `encv` を JSON オブジェクトとしてフォーマットする
pub(crate) fn fmt_json(f: &mut nojson::JsonFormatter<'_, '_>, data: &EncvBox) -> std::fmt::Result {
    f.object(|f| {
        f.member("kind", "encv")?;
        crate::boxes::fmt_visual_sample_entry_fields(f, &data.visual)?;
        f.member(
            "sinf",
            nojson::json(|f| crate::boxes_cenc_entry::fmt_sinf(f, &data.sinf_box)),
        )?;
        crate::boxes::fmt_unknown_boxes(f, &data.unknown_boxes)
    })
}

/// JSON から `encv` を構築する
pub(crate) fn parse_json(
    value: nojson::RawJsonValue<'_, '_>,
) -> Result<EncvBox, nojson::JsonParseError> {
    let visual = crate::boxes::parse_visual_sample_entry_fields(value)?;
    let sinf_value = value.to_member("sinf")?.required()?;
    let sinf_box = crate::boxes_cenc_entry::parse_sinf(sinf_value)?;
    let unknown_boxes = crate::boxes::parse_unknown_boxes(value, &[b"sinf"])?;
    Ok(EncvBox {
        visual,
        sinf_box,
        unknown_boxes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use shiguredo_mp4::boxes::{FrmaBox, SchiBox, SchmBox, SinfBox, TencBox};

    /// テスト用の `sinf` ボックスを作る
    fn build_sinf() -> SinfBox {
        SinfBox {
            frma_box: FrmaBox {
                data_format: *b"avc1",
            },
            schm_box: Some(SchmBox {
                scheme_type: *b"cenc",
                scheme_version: 65536,
                scheme_uri: None,
            }),
            schi_box: Some(SchiBox {
                tenc_box: Some(TencBox {
                    default_is_protected: 1,
                    default_per_sample_iv_size: 8,
                    default_kid: [0x11; 16],
                    default_constant_iv: None,
                    default_crypt_byte_block: None,
                    default_skip_byte_block: None,
                }),
                unknown_boxes: Vec::new(),
            }),
            unknown_boxes: Vec::new(),
        }
    }

    #[test]
    fn test_encv_roundtrip() {
        let encv = EncvBox {
            visual: crate::boxes::build_visual_sample_entry_fields(640, 480),
            sinf_box: build_sinf(),
            unknown_boxes: Vec::new(),
        };
        let json = nojson::json(|f| fmt_json(f, &encv)).to_string();
        let raw = nojson::RawJson::parse(&json).expect("出力が JSON であること");
        let parsed = parse_json(raw.value()).expect("パースできること");
        assert_eq!(parsed, encv);
    }

    #[test]
    fn test_encv_requires_sinf() {
        let json = r#"{"kind":"encv","width":640,"height":480}"#;
        let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
        assert!(parse_json(raw.value()).is_err());
    }
}
