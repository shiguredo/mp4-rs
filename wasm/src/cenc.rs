//! CENC / CMAF 関連の JSON 変換
//!
//! `pssh` / `styp` / サンプル単位の暗号化情報を JSON と相互変換する。
//! 保護されたサンプルエントリーの `sinf` は `sample_entry::cenc_entry` で扱う。
//!
//! フィールド名は JavaScript 向けに camelCase とし、バイト列は数値配列で表す。
//! スキーマは `wasm/README.md` に記載している。
use shiguredo_mp4::boxes::{Brand, PsshBox, SampleEncryptionInfo, StypBox, Subsample};

use crate::json_limit::{MAX_ARRAY_ELEMENTS, check_array_count};

/// JSON のオブジェクトから省略可能なメンバーを読み取る
///
/// キーが存在しない場合と値が `null` の場合のどちらも `None` として扱う。
pub(crate) fn optional_member<'a, 'b>(
    value: nojson::RawJsonValue<'a, 'b>,
    name: &str,
) -> Result<Option<nojson::RawJsonValue<'a, 'b>>, nojson::JsonParseError> {
    Ok(value
        .to_member(name)?
        .optional()
        .filter(|member| member.kind() != nojson::JsonValueKind::Null))
}

/// 4 文字の FourCC を JSON に出力する
///
/// UTF-8 として解釈できない場合は、数値の配列として出力する。
pub(crate) fn fmt_fourcc(
    f: &mut nojson::JsonObjectFormatter<'_, '_, '_>,
    name: &str,
    bytes: [u8; 4],
) -> std::fmt::Result {
    match core::str::from_utf8(&bytes) {
        Ok(text) => f.member(name, text),
        Err(_) => f.member(name, bytes.as_slice()),
    }
}

/// 4 文字の FourCC を JSON から読み取る
///
/// 4 文字の文字列と、4 バイトの数値配列の両方を受理する。
fn parse_fourcc_value(
    member: nojson::RawJsonValue<'_, '_>,
) -> Result<[u8; 4], nojson::JsonParseError> {
    match member.kind() {
        nojson::JsonValueKind::String => {
            let text: String = member.try_into()?;
            let bytes = text.as_bytes();
            if bytes.len() != 4 {
                return Err(member.invalid("must be exactly 4 bytes"));
            }
            Ok([bytes[0], bytes[1], bytes[2], bytes[3]])
        }
        nojson::JsonValueKind::Array => {
            let bytes: Vec<u8> = member.try_into()?;
            if bytes.len() != 4 {
                return Err(member.invalid("must be exactly 4 bytes"));
            }
            Ok([bytes[0], bytes[1], bytes[2], bytes[3]])
        }
        _ => Err(member.invalid("must be a 4-byte string or a 4-byte array")),
    }
}

/// 4 文字の FourCC を JSON から読み取る
pub(crate) fn parse_fourcc(
    value: nojson::RawJsonValue<'_, '_>,
    name: &str,
) -> Result<[u8; 4], nojson::JsonParseError> {
    parse_fourcc_value(value.to_member(name)?.required()?)
}

/// JSON の値をブランドとして読み取る
fn parse_brand_value(value: nojson::RawJsonValue<'_, '_>) -> Result<Brand, nojson::JsonParseError> {
    Ok(Brand::new(parse_fourcc_value(value)?))
}

/// ブランドを JSON に出力する
pub(crate) fn fmt_brand(
    f: &mut nojson::JsonObjectFormatter<'_, '_, '_>,
    name: &str,
    brand: Brand,
) -> std::fmt::Result {
    f.member(name, BrandJson(brand))
}

/// ブランドを JSON から読み取る
pub(crate) fn parse_brand(
    value: nojson::RawJsonValue<'_, '_>,
    name: &str,
) -> Result<Brand, nojson::JsonParseError> {
    Ok(Brand::new(parse_fourcc(value, name)?))
}

/// JSON の値としてブランドを出力するためのラッパー
struct BrandJson(Brand);

impl nojson::DisplayJson for BrandJson {
    fn fmt(&self, f: &mut nojson::JsonFormatter<'_, '_>) -> std::fmt::Result {
        let bytes = self.0.get();
        match core::str::from_utf8(&bytes) {
            Ok(text) => f.string(text),
            Err(_) => f.value(bytes.as_slice()),
        }
    }
}

/// 固定長のバイト列を JSON から読み取る
fn parse_bytes<const N: usize>(
    value: nojson::RawJsonValue<'_, '_>,
    name: &str,
) -> Result<[u8; N], nojson::JsonParseError> {
    let member = value.to_member(name)?.required()?;
    let bytes: Vec<u8> = member.try_into()?;
    if bytes.len() != N {
        let message = format!("{name} must be exactly {N} bytes");
        return Err(member.invalid(message.as_str()));
    }
    let mut array = [0u8; N];
    array.copy_from_slice(&bytes);
    Ok(array)
}

/// `pssh` ボックスを JSON に出力する
pub(crate) fn fmt_pssh_box(
    f: &mut nojson::JsonFormatter<'_, '_>,
    pssh: &PsshBox,
) -> std::fmt::Result {
    f.object(|f| {
        f.member("version", pssh.version)?;
        f.member("systemId", pssh.system_id.as_slice())?;
        f.member(
            "kids",
            nojson::array(|f| {
                for kid in &pssh.kids {
                    f.element(kid.as_slice())?;
                }
                Ok(())
            }),
        )?;
        f.member("data", pssh.data.as_slice())
    })
}

/// `pssh` ボックスの配列を JSON に出力する
pub(crate) fn fmt_pssh_boxes_json(boxes: &[PsshBox]) -> String {
    nojson::json(|f| {
        f.array(|f| {
            for pssh in boxes {
                f.element(nojson::json(|f| fmt_pssh_box(f, pssh)))?;
            }
            Ok(())
        })
    })
    .to_string()
}

/// `pssh` ボックスを JSON から読み取る
pub(crate) fn parse_pssh_box(
    value: nojson::RawJsonValue<'_, '_>,
) -> Result<PsshBox, nojson::JsonParseError> {
    let version_value = value.to_member("version")?.required()?;
    let version: u8 = version_value.try_into()?;
    if version > 1 {
        return Err(version_value.invalid("version must be 0 or 1"));
    }

    let system_id = parse_bytes::<16>(value, "systemId")?;

    let mut kids = Vec::new();
    if let Some(member) = optional_member(value, "kids")? {
        check_array_count(member, MAX_ARRAY_ELEMENTS, "kids")?;
        for entry in member.to_array()? {
            let bytes: Vec<u8> = entry.try_into()?;
            if bytes.len() != 16 {
                return Err(entry.invalid("each kid must be exactly 16 bytes"));
            }
            let mut kid = [0u8; 16];
            kid.copy_from_slice(&bytes);
            kids.push(kid);
        }
    }
    if version == 0 && !kids.is_empty() {
        return Err(value
            .to_member("kids")?
            .required()?
            .invalid("version 0 must not have kids"));
    }

    let data = match optional_member(value, "data")? {
        Some(member) => member.try_into()?,
        None => Vec::new(),
    };

    Ok(PsshBox {
        version,
        system_id,
        kids,
        data,
    })
}

/// `pssh` ボックスの配列を JSON から読み取る
///
/// キーが存在しない場合と値が `null` の場合は空の配列を返す。
pub(crate) fn parse_pssh_boxes(
    value: nojson::RawJsonValue<'_, '_>,
    name: &str,
) -> Result<Vec<PsshBox>, nojson::JsonParseError> {
    let Some(member) = optional_member(value, name)? else {
        return Ok(Vec::new());
    };
    check_array_count(member, MAX_ARRAY_ELEMENTS, name)?;
    let mut boxes = Vec::new();
    for entry in member.to_array()? {
        boxes.push(parse_pssh_box(entry)?);
    }
    Ok(boxes)
}

/// `styp` ボックスを JSON に出力する
pub(crate) fn fmt_styp(f: &mut nojson::JsonFormatter<'_, '_>, styp: &StypBox) -> std::fmt::Result {
    f.object(|f| {
        fmt_brand(f, "majorBrand", styp.major_brand)?;
        f.member("minorVersion", styp.minor_version)?;
        f.member(
            "compatibleBrands",
            nojson::array(|f| {
                for brand in &styp.compatible_brands {
                    f.element(BrandJson(*brand))?;
                }
                Ok(())
            }),
        )
    })
}

/// `styp` ボックスの JSON 文字列を返す
pub(crate) fn styp_to_json(styp: &StypBox) -> String {
    nojson::json(|f| fmt_styp(f, styp)).to_string()
}

/// `styp` ボックスを JSON から読み取る
pub(crate) fn parse_styp(
    value: nojson::RawJsonValue<'_, '_>,
) -> Result<StypBox, nojson::JsonParseError> {
    let major_brand = parse_brand(value, "majorBrand")?;
    let minor_version: u32 = value.to_member("minorVersion")?.required()?.try_into()?;

    let brands_value = value.to_member("compatibleBrands")?.required()?;
    check_array_count(brands_value, MAX_ARRAY_ELEMENTS, "compatibleBrands")?;
    let mut compatible_brands = Vec::new();
    for entry in brands_value.to_array()? {
        compatible_brands.push(parse_brand_value(entry)?);
    }

    Ok(StypBox {
        major_brand,
        minor_version,
        compatible_brands,
    })
}

/// サンプル単位の暗号化情報を JSON に出力する
pub(crate) fn fmt_sample_encryption_info(
    f: &mut nojson::JsonFormatter<'_, '_>,
    info: &SampleEncryptionInfo,
) -> std::fmt::Result {
    f.object(|f| {
        f.member("iv", info.iv.as_slice())?;
        f.member(
            "subsamples",
            nojson::array(|f| {
                for subsample in &info.subsamples {
                    f.element(nojson::json(|f| {
                        f.object(|f| {
                            f.member("bytesOfClearData", subsample.bytes_of_clear_data)?;
                            f.member("bytesOfProtectedData", subsample.bytes_of_protected_data)
                        })
                    }))?;
                }
                Ok(())
            }),
        )?;
        f.member("kid", info.kid.as_ref().map(|kid| kid.as_slice()))?;
        f.member("constantIv", info.constant_iv.as_deref())
    })
}

/// サンプル単位の暗号化情報を JSON から読み取る
pub(crate) fn parse_sample_encryption_info(
    value: nojson::RawJsonValue<'_, '_>,
) -> Result<SampleEncryptionInfo, nojson::JsonParseError> {
    let iv = match optional_member(value, "iv")? {
        Some(member) => member.try_into()?,
        None => Vec::new(),
    };

    let mut subsamples = Vec::new();
    if let Some(member) = optional_member(value, "subsamples")? {
        check_array_count(member, MAX_ARRAY_ELEMENTS, "subsamples")?;
        for entry in member.to_array()? {
            let bytes_of_clear_data: u16 = entry
                .to_member("bytesOfClearData")?
                .required()?
                .try_into()?;
            let bytes_of_protected_data: u32 = entry
                .to_member("bytesOfProtectedData")?
                .required()?
                .try_into()?;
            subsamples.push(Subsample {
                bytes_of_clear_data,
                bytes_of_protected_data,
            });
        }
    }

    let kid = match optional_member(value, "kid")? {
        Some(member) => {
            let bytes: Vec<u8> = member.try_into()?;
            if bytes.len() != 16 {
                return Err(member.invalid("kid must be exactly 16 bytes"));
            }
            let mut kid = [0u8; 16];
            kid.copy_from_slice(&bytes);
            Some(kid)
        }
        None => None,
    };

    let constant_iv = match optional_member(value, "constantIv")? {
        Some(member) => {
            let bytes: Vec<u8> = member.try_into()?;
            if !matches!(bytes.len(), 8 | 16) {
                return Err(member.invalid("constantIv must be 8 or 16 bytes"));
            }
            Some(bytes)
        }
        None => None,
    };

    Ok(SampleEncryptionInfo {
        iv,
        subsamples,
        kid,
        constant_iv,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用の `pssh` ボックスを作る
    fn build_pssh(version: u8) -> PsshBox {
        PsshBox {
            version,
            system_id: [0x10; 16],
            kids: if version == 0 {
                Vec::new()
            } else {
                vec![[0x20; 16], [0x30; 16]]
            },
            data: vec![1, 2, 3, 4],
        }
    }

    /// テスト用の `styp` ボックスを作る
    fn build_styp() -> StypBox {
        StypBox {
            major_brand: Brand::CMFS,
            minor_version: 0,
            compatible_brands: vec![Brand::CMFS, Brand::ISO6],
        }
    }

    #[test]
    fn test_pssh_version_0_roundtrip() {
        let pssh = build_pssh(0);
        let json = nojson::json(|f| fmt_pssh_box(f, &pssh)).to_string();
        let raw = nojson::RawJson::parse(&json).expect("出力が JSON であること");
        let parsed = parse_pssh_box(raw.value()).expect("パースできること");
        assert_eq!(parsed, pssh);
    }

    #[test]
    fn test_pssh_version_1_roundtrip() {
        let pssh = build_pssh(1);
        let json = nojson::json(|f| fmt_pssh_box(f, &pssh)).to_string();
        let raw = nojson::RawJson::parse(&json).expect("出力が JSON であること");
        let parsed = parse_pssh_box(raw.value()).expect("パースできること");
        assert_eq!(parsed, pssh);
    }

    #[test]
    fn test_pssh_version_0_rejects_kids() {
        let json = r#"{
            "version": 0,
            "systemId": [0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],
            "kids": [[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1]],
            "data": []
        }"#;
        let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
        assert!(parse_pssh_box(raw.value()).is_err());
    }

    #[test]
    fn test_styp_roundtrip() {
        let styp = build_styp();
        let json = styp_to_json(&styp);
        let raw = nojson::RawJson::parse(&json).expect("出力が JSON であること");
        let parsed = parse_styp(raw.value()).expect("パースできること");
        assert_eq!(parsed, styp);
    }

    #[test]
    fn test_sample_encryption_info_roundtrip() {
        let info = SampleEncryptionInfo {
            iv: vec![1, 2, 3, 4, 5, 6, 7, 8],
            subsamples: vec![
                Subsample {
                    bytes_of_clear_data: 16,
                    bytes_of_protected_data: 1024,
                },
                Subsample {
                    bytes_of_clear_data: 0,
                    bytes_of_protected_data: 512,
                },
            ],
            kid: Some([0x40; 16]),
            constant_iv: Some(vec![0x50; 16]),
        };
        let json = nojson::json(|f| fmt_sample_encryption_info(f, &info)).to_string();
        let raw = nojson::RawJson::parse(&json).expect("出力が JSON であること");
        let parsed = parse_sample_encryption_info(raw.value()).expect("パースできること");
        assert_eq!(parsed, info);
    }

    #[test]
    fn test_sample_encryption_info_accepts_null_fields() {
        let json = r#"{
            "iv": [],
            "subsamples": [],
            "kid": null,
            "constantIv": null
        }"#;
        let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
        let parsed = parse_sample_encryption_info(raw.value()).expect("パースできること");
        assert!(parsed.kid.is_none());
        assert!(parsed.constant_iv.is_none());
    }

    #[test]
    fn test_parse_fourcc_accepts_array() {
        let json = r#"{"majorBrand": [99, 109, 102, 115]}"#;
        let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
        let brand = parse_brand(raw.value(), "majorBrand").expect("パースできること");
        assert_eq!(brand, Brand::CMFS);
    }

    /// `subsamples` の省略・`null`・空配列は従来どおり空として扱うこと
    #[test]
    fn test_sample_encryption_info_keeps_omitted_null_and_empty_subsamples() {
        for json in [
            r#"{"iv":[]}"#,
            r#"{"iv":[],"subsamples":null}"#,
            r#"{"iv":[],"subsamples":[]}"#,
        ] {
            let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
            let info = parse_sample_encryption_info(raw.value()).expect("空として扱えること");
            assert!(
                info.subsamples.is_empty(),
                "{json} は空の subsamples として扱われること"
            );
        }
    }

    /// `subsamples` の要素の範囲や長さの制約を件数検査で緩和しないこと
    #[test]
    fn test_sample_encryption_info_keeps_element_constraints() {
        // bytesOfClearData は u16、bytesOfProtectedData は u32 の範囲に収まること
        let cases = [
            r#"{"iv":[],"subsamples":[{"bytesOfClearData":65536,"bytesOfProtectedData":0}]}"#,
            r#"{"iv":[],"subsamples":[{"bytesOfClearData":0,"bytesOfProtectedData":4294967296}]}"#,
            r#"{"iv":[],"kid":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]}"#,
            r#"{"iv":[],"constantIv":[0,0,0,0,0,0,0]}"#,
        ];
        for json in cases {
            let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
            assert!(
                parse_sample_encryption_info(raw.value()).is_err(),
                "{json} は拒否されること"
            );
        }
    }

    /// `subsamples` の件数上限ちょうどは受理し、1 件超過は変換前に拒否すること
    ///
    /// 65,536 要素の JSON を構築するため Miri では実行しない。
    #[test]
    #[cfg(not(miri))]
    fn test_parse_sample_encryption_info_enforces_subsamples_count() {
        let entry = r#"{"bytesOfClearData":0,"bytesOfProtectedData":0}"#;
        let entries = vec![entry; MAX_ARRAY_ELEMENTS].join(",");
        let json = format!(r#"{{"iv":[],"subsamples":[{entries}]}}"#);
        let raw = nojson::RawJson::parse(&json).expect("有効な JSON であること");
        let info = parse_sample_encryption_info(raw.value()).expect("上限ちょうどは受理されること");
        assert_eq!(info.subsamples.len(), MAX_ARRAY_ELEMENTS);

        // 上限を 1 件超える配列の先頭に型が不正な要素を置き、件数エラーが優先されることを確認する
        let invalid_first = r#"{"bytesOfClearData":"x","bytesOfProtectedData":0}"#;
        let entries = vec![invalid_first; MAX_ARRAY_ELEMENTS + 1].join(",");
        let json = format!(r#"{{"iv":[],"subsamples":[{entries}]}}"#);
        let raw = nojson::RawJson::parse(&json).expect("有効な JSON であること");
        let error =
            parse_sample_encryption_info(raw.value()).expect_err("上限超過は拒否されること");
        assert!(
            error
                .to_string()
                .contains("subsamples must contain at most 65535 entries"),
            "件数超過のエラーが要素のエラーより優先されること: {error}"
        );

        // 上限内の先頭要素の型エラーは従来どおり要素のエラーになる
        let json = r#"{"iv":[],"subsamples":[{"bytesOfClearData":"x","bytesOfProtectedData":0}]}"#;
        let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
        let error =
            parse_sample_encryption_info(raw.value()).expect_err("要素の型エラーは拒否されること");
        assert!(
            !error.to_string().contains("at most 65535"),
            "件数のエラーではなく要素のエラーになること: {error}"
        );
    }

    /// `psshBoxes` の件数上限ちょうどは受理し、1 件超過は変換前に拒否すること
    ///
    /// 65,536 要素の JSON を構築するため Miri では実行しない。
    #[test]
    #[cfg(not(miri))]
    fn test_parse_pssh_boxes_enforces_element_count() {
        let entry = r#"{"version":0,"systemId":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"data":[]}"#;
        let entries = vec![entry; MAX_ARRAY_ELEMENTS].join(",");
        let json = format!(r#"{{"psshBoxes":[{entries}]}}"#);
        let raw = nojson::RawJson::parse(&json).expect("有効な JSON であること");
        let boxes =
            parse_pssh_boxes(raw.value(), "psshBoxes").expect("上限ちょうどは受理されること");
        assert_eq!(boxes.len(), MAX_ARRAY_ELEMENTS);

        // 上限を 1 件超える配列の先頭に version が不正な要素を置き、件数エラーが優先されることを確認する
        let invalid_first = r#"{"version":2}"#;
        let entries = vec![invalid_first; MAX_ARRAY_ELEMENTS + 1].join(",");
        let json = format!(r#"{{"psshBoxes":[{entries}]}}"#);
        let raw = nojson::RawJson::parse(&json).expect("有効な JSON であること");
        let error =
            parse_pssh_boxes(raw.value(), "psshBoxes").expect_err("上限超過は拒否されること");
        assert!(
            error
                .to_string()
                .contains("psshBoxes must contain at most 65535 entries"),
            "件数超過のエラーが要素のエラーより優先されること: {error}"
        );

        // 上限内の先頭要素の型エラーは従来どおり要素のエラーになる
        let raw = nojson::RawJson::parse(r#"{"psshBoxes":[{"version":2}]}"#)
            .expect("有効な JSON であること");
        let error =
            parse_pssh_boxes(raw.value(), "psshBoxes").expect_err("要素の型エラーは拒否されること");
        assert!(
            !error.to_string().contains("at most 65535"),
            "件数のエラーではなく要素のエラーになること: {error}"
        );
    }

    /// `kids` の件数上限ちょうどは受理し、1 件超過は変換前に拒否すること
    ///
    /// 65,536 要素の JSON を構築するため Miri では実行しない。
    #[test]
    #[cfg(not(miri))]
    fn test_parse_pssh_box_enforces_kids_count() {
        let kid = "[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]";
        let kids = vec![kid; MAX_ARRAY_ELEMENTS].join(",");
        let json = format!(
            r#"{{"version":1,"systemId":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"kids":[{kids}],"data":[]}}"#
        );
        let raw = nojson::RawJson::parse(&json).expect("有効な JSON であること");
        let pssh = parse_pssh_box(raw.value()).expect("上限ちょうどは受理されること");
        assert_eq!(pssh.kids.len(), MAX_ARRAY_ELEMENTS);

        // 上限を 1 件超える配列の先頭に長さが不正な要素を置き、件数エラーが優先されることを確認する
        let invalid_first = "[0]";
        let kids = vec![invalid_first; MAX_ARRAY_ELEMENTS + 1].join(",");
        let json = format!(
            r#"{{"version":1,"systemId":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"kids":[{kids}],"data":[]}}"#
        );
        let raw = nojson::RawJson::parse(&json).expect("有効な JSON であること");
        let error = parse_pssh_box(raw.value()).expect_err("上限超過は拒否されること");
        assert!(
            error
                .to_string()
                .contains("kids must contain at most 65535 entries"),
            "件数超過のエラーが要素のエラーより優先されること: {error}"
        );

        // 上限内の先頭要素の長さエラーは従来どおり要素のエラーになる
        let raw = nojson::RawJson::parse(
            r#"{"version":1,"systemId":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"kids":[[0]],"data":[]}"#,
        )
        .expect("有効な JSON であること");
        let error = parse_pssh_box(raw.value()).expect_err("要素の長さエラーは拒否されること");
        assert!(
            !error.to_string().contains("at most 65535"),
            "件数のエラーではなく要素のエラーになること: {error}"
        );
    }

    /// `styp` の `compatibleBrands` の件数上限ちょうどは受理し、1 件超過は変換前に拒否すること
    ///
    /// 65,536 要素の JSON を構築するため Miri では実行しない。
    #[test]
    #[cfg(not(miri))]
    fn test_parse_styp_enforces_compatible_brands_count() {
        let brands = vec![r#""cmfs""#; MAX_ARRAY_ELEMENTS].join(",");
        let json =
            format!(r#"{{"majorBrand":"cmfs","minorVersion":0,"compatibleBrands":[{brands}]}}"#);
        let raw = nojson::RawJson::parse(&json).expect("有効な JSON であること");
        let styp = parse_styp(raw.value()).expect("上限ちょうどは受理されること");
        assert_eq!(styp.compatible_brands.len(), MAX_ARRAY_ELEMENTS);

        // 上限を 1 件超える配列の先頭に型が不正な要素を置き、件数エラーが優先されることを確認する
        let mut entries = vec![r#""cmfs""#; MAX_ARRAY_ELEMENTS + 1];
        entries[0] = "1";
        let brands = entries.join(",");
        let json =
            format!(r#"{{"majorBrand":"cmfs","minorVersion":0,"compatibleBrands":[{brands}]}}"#);
        let raw = nojson::RawJson::parse(&json).expect("有効な JSON であること");
        let error = parse_styp(raw.value()).expect_err("上限超過は拒否されること");
        assert!(
            error
                .to_string()
                .contains("compatibleBrands must contain at most 65535 entries"),
            "件数超過のエラーが要素のエラーより優先されること: {error}"
        );

        // 上限内の先頭要素の型エラーは従来どおり要素のエラーになる
        let raw = nojson::RawJson::parse(
            r#"{"majorBrand":"cmfs","minorVersion":0,"compatibleBrands":[1]}"#,
        )
        .expect("有効な JSON であること");
        let error = parse_styp(raw.value()).expect_err("要素の型エラーは拒否されること");
        assert!(
            !error.to_string().contains("at most 65535"),
            "件数のエラーではなく要素のエラーになること: {error}"
        );
    }

    /// `psshBoxes` / `kids` / `compatibleBrands` の省略・`null`・空配列の扱いを変えないこと
    #[test]
    fn test_cenc_arrays_keep_omitted_null_and_empty() {
        // psshBoxes は省略・null・空配列のいずれも空の配列として扱う
        for json in [r#"{}"#, r#"{"psshBoxes":null}"#, r#"{"psshBoxes":[]}"#] {
            let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
            let boxes = parse_pssh_boxes(raw.value(), "psshBoxes").expect("空として扱えること");
            assert!(
                boxes.is_empty(),
                "{json} は空の psshBoxes として扱われること"
            );
        }

        // version 1 の kids は省略・null・空配列のいずれも空として扱う
        for json in [
            r#"{"version":1,"systemId":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"data":[]}"#,
            r#"{"version":1,"systemId":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"kids":null,"data":[]}"#,
            r#"{"version":1,"systemId":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0],"kids":[],"data":[]}"#,
        ] {
            let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
            let pssh = parse_pssh_box(raw.value()).expect("空として扱えること");
            assert!(
                pssh.kids.is_empty(),
                "{json} は空の kids として扱われること"
            );
        }

        // compatibleBrands は空配列を受理し、省略と null は従来どおり拒否する
        let raw = nojson::RawJson::parse(
            r#"{"majorBrand":"cmfs","minorVersion":0,"compatibleBrands":[]}"#,
        )
        .expect("有効な JSON であること");
        let styp = parse_styp(raw.value()).expect("空配列は受理されること");
        assert!(styp.compatible_brands.is_empty());
        for json in [
            r#"{"majorBrand":"cmfs","minorVersion":0}"#,
            r#"{"majorBrand":"cmfs","minorVersion":0,"compatibleBrands":null}"#,
        ] {
            let raw = nojson::RawJson::parse(json).expect("有効な JSON であること");
            assert!(
                parse_styp(raw.value()).is_err(),
                "{json} は従来どおり拒否されること"
            );
        }
    }
}
