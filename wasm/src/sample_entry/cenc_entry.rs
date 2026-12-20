//! 保護されたサンプルエントリーの `sinf` とその子ボックスの JSON 変換
//!
//! `encv` / `enca` の JSON 表現で共通して使う。
//! フィールド名は JavaScript 向けに camelCase とし、バイト列は数値配列で表す。
use shiguredo_mp4::Utf8String;
use shiguredo_mp4::boxes::{FrmaBox, SchiBox, SchmBox, SinfBox, TencBox};

/// `sinf` ボックスを JSON に出力する
pub(crate) fn fmt_sinf(f: &mut nojson::JsonFormatter<'_, '_>, sinf: &SinfBox) -> std::fmt::Result {
    f.object(|f| {
        crate::cenc::fmt_fourcc(f, "originalFormat", sinf.frma_box.data_format)?;
        match &sinf.schm_box {
            Some(schm) => f.member("schm", nojson::json(|f| fmt_schm(f, schm)))?,
            None => f.member("schm", Option::<u8>::None)?,
        }
        match &sinf.schi_box {
            Some(schi) => f.member("schi", nojson::json(|f| fmt_schi(f, schi)))?,
            None => f.member("schi", Option::<u8>::None)?,
        }
        super::fmt_unknown_boxes(f, &sinf.unknown_boxes)
    })
}

/// `sinf` ボックスを JSON から読み取る
pub(crate) fn parse_sinf(
    value: nojson::RawJsonValue<'_, '_>,
) -> Result<SinfBox, nojson::JsonParseError> {
    let data_format = crate::cenc::parse_fourcc(value, "originalFormat")?;
    let schm_box = match crate::cenc::optional_member(value, "schm")? {
        Some(member) => Some(parse_schm(member)?),
        None => None,
    };
    let schi_box = match crate::cenc::optional_member(value, "schi")? {
        Some(member) => Some(parse_schi(member)?),
        None => None,
    };
    let unknown_boxes = super::parse_unknown_boxes(value, &[b"frma", b"schm", b"schi"])?;

    Ok(SinfBox {
        frma_box: FrmaBox { data_format },
        schm_box,
        schi_box,
        unknown_boxes,
    })
}

/// `schm` ボックスを JSON に出力する
fn fmt_schm(f: &mut nojson::JsonFormatter<'_, '_>, schm: &SchmBox) -> std::fmt::Result {
    f.object(|f| {
        crate::cenc::fmt_fourcc(f, "schemeType", schm.scheme_type)?;
        f.member("schemeVersion", schm.scheme_version)?;
        f.member("schemeUri", schm.scheme_uri.as_ref().map(Utf8String::get))
    })
}

/// `schm` ボックスを JSON から読み取る
fn parse_schm(value: nojson::RawJsonValue<'_, '_>) -> Result<SchmBox, nojson::JsonParseError> {
    let scheme_type = crate::cenc::parse_fourcc(value, "schemeType")?;
    let scheme_version: u32 = value.to_member("schemeVersion")?.required()?.try_into()?;
    let scheme_uri = match crate::cenc::optional_member(value, "schemeUri")? {
        Some(member) => {
            let text: String = member.try_into()?;
            Some(
                Utf8String::new(&text)
                    .ok_or_else(|| member.invalid("schemeUri must not contain a NUL byte"))?,
            )
        }
        None => None,
    };
    Ok(SchmBox {
        scheme_type,
        scheme_version,
        scheme_uri,
    })
}

/// `schi` ボックスを JSON に出力する
fn fmt_schi(f: &mut nojson::JsonFormatter<'_, '_>, schi: &SchiBox) -> std::fmt::Result {
    f.object(|f| {
        match &schi.tenc_box {
            Some(tenc) => f.member("tenc", nojson::json(|f| fmt_tenc(f, tenc)))?,
            None => f.member("tenc", Option::<u8>::None)?,
        }
        super::fmt_unknown_boxes(f, &schi.unknown_boxes)
    })
}

/// `schi` ボックスを JSON から読み取る
fn parse_schi(value: nojson::RawJsonValue<'_, '_>) -> Result<SchiBox, nojson::JsonParseError> {
    let tenc_box = match crate::cenc::optional_member(value, "tenc")? {
        Some(member) => Some(parse_tenc(member)?),
        None => None,
    };
    let unknown_boxes = super::parse_unknown_boxes(value, &[b"tenc"])?;
    Ok(SchiBox {
        tenc_box,
        unknown_boxes,
    })
}

/// `tenc` ボックスを JSON に出力する
fn fmt_tenc(f: &mut nojson::JsonFormatter<'_, '_>, tenc: &TencBox) -> std::fmt::Result {
    f.object(|f| {
        f.member("defaultIsProtected", tenc.default_is_protected)?;
        f.member("defaultPerSampleIvSize", tenc.default_per_sample_iv_size)?;
        f.member("defaultKid", tenc.default_kid.as_slice())?;
        f.member("defaultConstantIv", tenc.default_constant_iv.as_deref())?;
        f.member(
            "defaultCryptByteBlock",
            tenc.default_crypt_byte_block.as_ref().map(|v| v.get()),
        )?;
        f.member(
            "defaultSkipByteBlock",
            tenc.default_skip_byte_block.as_ref().map(|v| v.get()),
        )
    })
}

/// `tenc` ボックスを JSON から読み取る
fn parse_tenc(value: nojson::RawJsonValue<'_, '_>) -> Result<TencBox, nojson::JsonParseError> {
    let default_is_protected: u8 = value
        .to_member("defaultIsProtected")?
        .required()?
        .try_into()?;
    if default_is_protected > 1 {
        return Err(value
            .to_member("defaultIsProtected")?
            .required()?
            .invalid("defaultIsProtected must be 0 or 1"));
    }

    let default_per_sample_iv_size: u8 = value
        .to_member("defaultPerSampleIvSize")?
        .required()?
        .try_into()?;
    if !matches!(default_per_sample_iv_size, 0 | 8 | 16) {
        return Err(value
            .to_member("defaultPerSampleIvSize")?
            .required()?
            .invalid("defaultPerSampleIvSize must be 0, 8, or 16"));
    }
    // ISO/IEC 23001-7:2023 9.1 は、保護されていないサンプルの Per_Sample_IV_Size を 0 としている
    if default_is_protected == 0 && default_per_sample_iv_size != 0 {
        return Err(value
            .to_member("defaultPerSampleIvSize")?
            .required()?
            .invalid("defaultPerSampleIvSize must be 0 when defaultIsProtected is 0"));
    }

    let default_kid_value = value.to_member("defaultKid")?.required()?;
    let default_kid_bytes: Vec<u8> = default_kid_value.try_into()?;
    if default_kid_bytes.len() != 16 {
        return Err(default_kid_value.invalid("defaultKid must be exactly 16 bytes"));
    }
    let mut default_kid = [0u8; 16];
    default_kid.copy_from_slice(&default_kid_bytes);

    let default_constant_iv = match crate::cenc::optional_member(value, "defaultConstantIv")? {
        Some(member) => {
            let bytes: Vec<u8> = member.try_into()?;
            if !matches!(bytes.len(), 8 | 16) {
                return Err(member.invalid("defaultConstantIv must be 8 or 16 bytes"));
            }
            Some(bytes)
        }
        None => None,
    };
    if default_constant_iv.is_some()
        && (default_is_protected != 1 || default_per_sample_iv_size != 0)
    {
        return Err(value.to_member("defaultConstantIv")?.required()?.invalid(
            "defaultConstantIv requires defaultIsProtected = 1 and defaultPerSampleIvSize = 0",
        ));
    }

    let default_crypt_byte_block =
        super::optional_uint_u8_member::<4, 0>(value, "defaultCryptByteBlock")?;
    let default_skip_byte_block =
        super::optional_uint_u8_member::<4, 0>(value, "defaultSkipByteBlock")?;
    if default_crypt_byte_block.is_some() != default_skip_byte_block.is_some() {
        return Err(value.invalid(
            "defaultCryptByteBlock and defaultSkipByteBlock must both be present or both be absent",
        ));
    }

    Ok(TencBox {
        default_is_protected,
        default_per_sample_iv_size,
        default_kid,
        default_constant_iv,
        default_crypt_byte_block,
        default_skip_byte_block,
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
    fn test_sinf_roundtrip() {
        let sinf = build_sinf();
        let json = nojson::json(|f| fmt_sinf(f, &sinf)).to_string();
        let raw = nojson::RawJson::parse(&json).expect("出力が JSON であること");
        let parsed = parse_sinf(raw.value()).expect("パースできること");
        assert_eq!(parsed, sinf);
    }

    #[test]
    fn test_sinf_accepts_null_schm_and_schi() {
        let json = r#"{
            "originalFormat": "avc1",
            "schm": null,
            "schi": null,
            "unknownBoxes": []
        }"#;
        let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
        let parsed = parse_sinf(raw.value()).expect("パースできること");
        assert!(parsed.schm_box.is_none());
        assert!(parsed.schi_box.is_none());
    }

    #[test]
    fn test_tenc_rejects_invalid_kid_length() {
        let json = r#"{
            "originalFormat": "avc1",
            "schm": null,
            "schi": {
                "tenc": {
                    "defaultIsProtected": 1,
                    "defaultPerSampleIvSize": 8,
                    "defaultKid": [1, 2, 3],
                    "defaultConstantIv": null,
                    "defaultCryptByteBlock": null,
                    "defaultSkipByteBlock": null
                }
            }
        }"#;
        let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
        assert!(parse_sinf(raw.value()).is_err());
    }

    #[test]
    fn test_tenc_accepts_unprotected_with_zero_iv_size() {
        let json = r#"{
            "originalFormat": "avc1",
            "schm": null,
            "schi": {
                "tenc": {
                    "defaultIsProtected": 0,
                    "defaultPerSampleIvSize": 0,
                    "defaultKid": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
                    "defaultConstantIv": null,
                    "defaultCryptByteBlock": null,
                    "defaultSkipByteBlock": null
                }
            }
        }"#;
        let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
        assert!(parse_sinf(raw.value()).is_ok());
    }

    #[test]
    fn test_tenc_rejects_unprotected_with_per_sample_iv_size() {
        for iv_size in [8, 16] {
            let json = format!(
                r#"{{
                    "originalFormat": "avc1",
                    "schm": null,
                    "schi": {{
                        "tenc": {{
                            "defaultIsProtected": 0,
                            "defaultPerSampleIvSize": {iv_size},
                            "defaultKid": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
                            "defaultConstantIv": null,
                            "defaultCryptByteBlock": null,
                            "defaultSkipByteBlock": null
                        }}
                    }}
                }}"#,
            );
            let raw = nojson::RawJson::parse(&json).expect("有効な JSON であること");
            assert!(
                parse_sinf(raw.value()).is_err(),
                "defaultIsProtected=0, defaultPerSampleIvSize={iv_size} を受け付けてしまった",
            );
        }
    }
}
