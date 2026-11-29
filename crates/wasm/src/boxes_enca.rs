//! CENC で保護された音声サンプルエントリー（`enca`）の JSON 変換
use shiguredo_mp4::boxes::EncaBox;

/// `enca` を JSON オブジェクトとしてフォーマットする
pub(crate) fn fmt_json(f: &mut nojson::JsonFormatter<'_, '_>, data: &EncaBox) -> std::fmt::Result {
    f.object(|f| {
        f.member("kind", "enca")?;
        crate::boxes::fmt_audio_sample_entry_fields(f, &data.audio)?;
        f.member(
            "sinf",
            nojson::json(|f| crate::boxes_cenc_entry::fmt_sinf(f, &data.sinf_box)),
        )?;
        crate::boxes::fmt_unknown_boxes(f, &data.unknown_boxes)
    })
}

/// JSON から `enca` を構築する
pub(crate) fn parse_json(
    value: nojson::RawJsonValue<'_, '_>,
) -> Result<EncaBox, nojson::JsonParseError> {
    let audio = crate::boxes::parse_audio_sample_entry_fields(value)?;
    let sinf_value = value.to_member("sinf")?.required()?;
    let sinf_box = crate::boxes_cenc_entry::parse_sinf(sinf_value)?;
    let unknown_boxes = crate::boxes::parse_unknown_boxes(value, &[b"sinf"])?;
    Ok(EncaBox {
        audio,
        sinf_box,
        unknown_boxes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use shiguredo_mp4::FixedPointNumber;
    use shiguredo_mp4::boxes::{
        AudioSampleEntryFields, FrmaBox, SchiBox, SchmBox, SinfBox, TencBox,
    };

    /// テスト用の `sinf` ボックスを作る
    fn build_sinf() -> SinfBox {
        SinfBox {
            frma_box: FrmaBox {
                data_format: *b"mp4a",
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
                    default_kid: [0x22; 16],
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
    fn test_enca_roundtrip() {
        let enca = EncaBox {
            audio: AudioSampleEntryFields {
                data_reference_index: AudioSampleEntryFields::DEFAULT_DATA_REFERENCE_INDEX,
                channelcount: 2,
                samplesize: 16,
                samplerate: FixedPointNumber::new(48000, 0),
            },
            sinf_box: build_sinf(),
            unknown_boxes: Vec::new(),
        };
        let json = nojson::json(|f| fmt_json(f, &enca)).to_string();
        let raw = nojson::RawJson::parse(&json).expect("出力が JSON であること");
        let parsed = parse_json(raw.value()).expect("パースできること");
        assert_eq!(parsed, enca);
    }

    #[test]
    fn test_enca_requires_sinf() {
        let json = r#"{"kind":"enca","channelCount":2,"sampleRate":48000,"sampleSize":16}"#;
        let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
        assert!(parse_json(raw.value()).is_err());
    }
}
