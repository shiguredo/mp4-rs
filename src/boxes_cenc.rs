//! CENC (Common Encryption) 関連のボックス定義
//!
//! ISO/IEC 23001-7 の `pssh` / `tenc` / `senc` と、ISO/IEC 14496-12 の `sinf` /
//! `frma` / `schm` / `schi` / `saiz` / `saio` を扱う。
use alloc::{boxed::Box, format, vec, vec::Vec};

use crate::{
    BaseBox, BoxHeader, BoxType, Decode, Encode, Error, FullBox, FullBoxFlags, FullBoxHeader,
    Result, Uint, Utf8String,
    basic_types::as_box_object,
    boxes::{UnknownBox, check_mandatory_box, with_box_type},
};

/// CENC の保護スキーム (`cenc` / `cbc1` / `cens` / `cbcs`) かどうかを返す
pub(crate) fn is_cenc_scheme(scheme_type: [u8; 4]) -> bool {
    matches!(&scheme_type, b"cenc" | b"cbc1" | b"cens" | b"cbcs")
}

/// パターン暗号化を使うスキーム (`cens` / `cbcs`) かどうかを返す
fn uses_pattern_encryption(scheme_type: [u8; 4]) -> bool {
    matches!(&scheme_type, b"cens" | b"cbcs")
}

/// このライブラリが対応する FullBox のバージョン (0 または 1) を検査する
#[track_caller]
fn check_encode_version(box_name: &str, version: u8) -> Result<()> {
    if version > 1 {
        return Err(Error::invalid_input(format!(
            "{box_name} version must be 0 or 1, got {version}"
        )));
    }
    Ok(())
}

/// デコードした FullBox のバージョン (0 または 1) を検査する
#[track_caller]
fn check_decode_version(box_name: &str, version: u8) -> Result<()> {
    if version > 1 {
        return Err(Error::invalid_data(format!(
            "Unsupported {box_name} version: {version}"
        )));
    }
    Ok(())
}

/// 保護スキームと `tenc` のパターン暗号化パラメーターが整合しているかを返す
fn tenc_pattern_matches_scheme(scheme_type: [u8; 4], tenc: &TencBox) -> bool {
    let has_pattern =
        tenc.default_crypt_byte_block.is_some() && tenc.default_skip_byte_block.is_some();
    if uses_pattern_encryption(scheme_type) {
        has_pattern
    } else {
        !has_pattern
    }
}

/// 保護スキームと `tenc` のパターン暗号化パラメーターの整合性を検査する
#[track_caller]
fn check_tenc_for_scheme(scheme_type: [u8; 4], tenc: &TencBox) -> Result<()> {
    if !tenc_pattern_matches_scheme(scheme_type, tenc) {
        if uses_pattern_encryption(scheme_type) {
            return Err(Error::invalid_input(format!(
                "'{}' requires tenc version 1 pattern encryption parameters",
                BoxType::Normal(scheme_type)
            )));
        }
        return Err(Error::invalid_input(format!(
            "'{}' must not have tenc version 1 pattern encryption parameters",
            BoxType::Normal(scheme_type)
        )));
    }
    // ISO/IEC 23001-7:2023 10.4.1 は `cbcs` で `default_per_sample_iv_size` を 0 とし、
    // constant IV を使うことを要求している
    if scheme_type == *b"cbcs"
        && tenc.default_is_protected == 1
        && tenc.default_per_sample_iv_size != 0
    {
        return Err(Error::invalid_input(
            "TencBox default_per_sample_iv_size must be 0 for the protected 'cbcs' scheme",
        ));
    }
    // ISO/IEC 23001-7:2023 10.4.1 は `cbcs` の `default_constant_IV_size` を 16 とすることを
    // 要求している
    if scheme_type == *b"cbcs"
        && let Some(constant_iv) = &tenc.default_constant_iv
        && constant_iv.len() != 16
    {
        return Err(Error::invalid_input(
            "TencBox default_constant_iv must be 16 bytes for the 'cbcs' scheme",
        ));
    }
    Ok(())
}

/// [ISO/IEC 23001-7] ProtectionSystemSpecificHeaderBox class
///
/// DRM システム固有の初期化データを保持する。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PsshBox {
    /// FullBox バージョン (0 または 1)
    ///
    /// version 0 は KID の一覧を持たず、version 1 は `kids` を持つ。
    pub version: u8,

    /// DRM システムの識別子 (16 バイト)
    pub system_id: [u8; 16],

    /// version 1 の KID 一覧
    ///
    /// version 1 では空の一覧も許容され、その場合はムービー内の全 KID に適用される。
    /// version 0 では空でなければならない。
    pub kids: Vec<[u8; 16]>,

    /// DRM システム固有のデータ
    pub data: Vec<u8>,
}

impl PsshBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"pssh");
}

impl Encode for PsshBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        check_encode_version("PsshBox", self.version)?;
        if self.version == 0 && !self.kids.is_empty() {
            return Err(Error::invalid_input("PsshBox version 0 must not have KIDs"));
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += self.system_id.encode(&mut buf[offset..])?;
        if self.version > 0 {
            let kid_count = u32::try_from(self.kids.len())
                .map_err(|_| Error::invalid_input("PsshBox KID count exceeds u32::MAX"))?;
            offset += kid_count.encode(&mut buf[offset..])?;
            for kid in &self.kids {
                offset += kid.encode(&mut buf[offset..])?;
            }
        }
        let data_size = u32::try_from(self.data.len())
            .map_err(|_| Error::invalid_input("PsshBox data size exceeds u32::MAX"))?;
        offset += data_size.encode(&mut buf[offset..])?;
        offset += self.data.encode(&mut buf[offset..])?;
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for PsshBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            check_decode_version("PsshBox", full_header.version)?;

            let system_id = <[u8; 16]>::decode_at(payload, &mut offset)?;
            let mut kids = Vec::new();
            if full_header.version > 0 {
                let kid_count = u32::decode_at(payload, &mut offset)?;
                for _ in 0..kid_count {
                    kids.push(<[u8; 16]>::decode_at(payload, &mut offset)?);
                }
            }

            let data_size = usize::try_from(u32::decode_at(payload, &mut offset)?)
                .map_err(|_| Error::invalid_data("PsshBox data size exceeds usize::MAX"))?;
            let data_end = offset
                .checked_add(data_size)
                .ok_or_else(|| Error::invalid_data("PsshBox data size overflow"))?;
            if data_end > payload.len() {
                return Err(Error::invalid_data(
                    "PsshBox data size exceeds remaining payload",
                ));
            }
            let data = payload[offset..data_end].to_vec();
            if data_end != payload.len() {
                return Err(Error::invalid_data("PsshBox has trailing bytes"));
            }

            Ok((
                Self {
                    version: full_header.version,
                    system_id,
                    kids,
                    data,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for PsshBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for PsshBox {
    fn full_box_version(&self) -> u8 {
        self.version
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// [ISO/IEC 14496-12] OriginalFormatBox class
///
/// 保護される前のサンプルエントリーの 4CC を保持する。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FrmaBox {
    /// 保護される前のサンプルエントリーの 4CC
    pub data_format: [u8; 4],
}

impl FrmaBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"frma");
}

impl Encode for FrmaBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.data_format.encode(&mut buf[offset..])?;
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for FrmaBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;
            if payload.len() != 4 {
                return Err(Error::invalid_data("FrmaBox payload must be 4 bytes"));
            }
            Ok((
                Self {
                    data_format: <[u8; 4]>::decode(payload)?.0,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for FrmaBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [ISO/IEC 14496-12] SchemeTypeBox class
///
/// 保護スキームの種類とバージョンを保持する。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SchmBox {
    /// 保護スキームの 4CC (`cenc` / `cbc1` / `cens` / `cbcs` など)
    pub scheme_type: [u8; 4],

    /// 保護スキームのバージョン
    pub scheme_version: u32,

    /// 保護スキームの URI
    ///
    /// flags の `0x000001` が立っている場合だけ存在する。
    pub scheme_uri: Option<Utf8String>,
}

impl SchmBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"schm");

    /// `SchemeTypeBox` の flags のうち、`scheme_uri` の存在を示すビット
    pub const FLAG_SCHEME_URI_PRESENT: u32 = 0x000001;
}

impl Encode for SchmBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += self.scheme_type.encode(&mut buf[offset..])?;
        offset += self.scheme_version.encode(&mut buf[offset..])?;
        if let Some(uri) = &self.scheme_uri {
            offset += uri.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for SchmBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            if full_header.version != 0 {
                return Err(Error::invalid_data(format!(
                    "Unsupported SchmBox version: {}",
                    full_header.version
                )));
            }
            if full_header.flags.get() & !Self::FLAG_SCHEME_URI_PRESENT != 0 {
                return Err(Error::invalid_data(format!(
                    "Unsupported SchmBox flags: {:#x}",
                    full_header.flags.get()
                )));
            }

            let scheme_type = <[u8; 4]>::decode_at(payload, &mut offset)?;
            let scheme_version = u32::decode_at(payload, &mut offset)?;
            let scheme_uri = if full_header.flags.get() & Self::FLAG_SCHEME_URI_PRESENT != 0 {
                Some(Utf8String::decode_at(payload, &mut offset)?)
            } else {
                None
            };
            if offset != payload.len() {
                return Err(Error::invalid_data("SchmBox has trailing bytes"));
            }

            Ok((
                Self {
                    scheme_type,
                    scheme_version,
                    scheme_uri,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for SchmBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for SchmBox {
    fn full_box_version(&self) -> u8 {
        0
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        let flags = if self.scheme_uri.is_some() {
            Self::FLAG_SCHEME_URI_PRESENT
        } else {
            0
        };
        FullBoxFlags::new(flags)
    }
}

/// [ISO/IEC 23001-7] TrackEncryptionBox class
///
/// トラック全体の暗号化パラメーターの既定値を保持する。
///
/// # エラー条件
///
/// `default_is_protected` が 0 / 1 以外、`default_per_sample_iv_size` が 0 / 8 / 16 以外、
/// `default_is_protected == 0` で `default_per_sample_iv_size != 0` の入力は
/// ISO/IEC 23001-7:2023 9.1 に反し、エンコードは [`crate::ErrorKind::InvalidInput`]、
/// デコードは [`crate::ErrorKind::InvalidData`] を返す。`default_is_protected == 1 && default_per_sample_iv_size == 0`
/// なのに `default_constant_iv` が無い入力のエンコードは [`crate::ErrorKind::InvalidInput`] を
/// 返す。デコードでは、constant IV のサイズバイトが無い場合は
/// [`crate::ErrorKind::InsufficientBuffer`]、サイズバイトはあるが本体が不足している場合は
/// [`crate::ErrorKind::InvalidData`] を返す。constant IV の長さが 8 / 16 以外の入力は
/// エンコードで [`crate::ErrorKind::InvalidInput`]、デコードで
/// [`crate::ErrorKind::InvalidData`] を返す。per-sample IV なのに `default_constant_iv` が
/// ある入力のエンコードは [`crate::ErrorKind::InvalidInput`] を返す。
/// スキーム固有の `cbcs` の検査 (保護ありの per-sample IV 0 と constant IV 16 バイト) は
/// [`SinfBox`] のスキーム整合性検査で行う。
///
/// なお、ここでの扱いは ISO/IEC 23001-7:2023 9.1 に基づくものであり、将来の改訂で
/// 変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TencBox {
    /// 既定の暗号化の有無 (0 または 1)
    pub default_is_protected: u8,

    /// 既定のサンプルごとの IV サイズ (0 / 8 / 16)
    ///
    /// `default_is_protected == 0` の場合は 0 でなければならない。
    pub default_per_sample_iv_size: u8,

    /// 既定の KID (16 バイト)
    pub default_kid: [u8; 16],

    /// 既定の constant IV
    ///
    /// `default_is_protected == 1 && default_per_sample_iv_size == 0` の場合だけ存在する。
    pub default_constant_iv: Option<Vec<u8>>,

    /// パターン暗号化の暗号化ブロック数
    ///
    /// version 1 の場合だけ存在する。
    pub default_crypt_byte_block: Option<Uint<u8, 4>>,

    /// パターン暗号化のスキップブロック数
    ///
    /// version 1 の場合だけ存在する。
    pub default_skip_byte_block: Option<Uint<u8, 4>>,
}

impl TencBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"tenc");
}

impl Encode for TencBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        if self.default_is_protected > 1 {
            return Err(Error::invalid_input(
                "TencBox default_is_protected must be 0 or 1",
            ));
        }
        if !matches!(self.default_per_sample_iv_size, 0 | 8 | 16) {
            return Err(Error::invalid_input(
                "TencBox default_per_sample_iv_size must be 0, 8, or 16",
            ));
        }
        if self.default_is_protected == 0 && self.default_per_sample_iv_size != 0 {
            return Err(Error::invalid_input(
                "TencBox default_is_protected 0 requires default_per_sample_iv_size 0",
            ));
        }
        let has_crypt = self.default_crypt_byte_block.is_some();
        let has_skip = self.default_skip_byte_block.is_some();
        if has_crypt != has_skip {
            return Err(Error::invalid_input(
                "TencBox pattern encryption parameters must both be present or both be absent",
            ));
        }
        if let Some(v) = self.default_crypt_byte_block
            && v.get() > 0x0F
        {
            return Err(Error::invalid_input(
                "TencBox default_crypt_byte_block exceeds 4 bits",
            ));
        }
        if let Some(v) = self.default_skip_byte_block
            && v.get() > 0x0F
        {
            return Err(Error::invalid_input(
                "TencBox default_skip_byte_block exceeds 4 bits",
            ));
        }
        if self.default_is_protected == 1 && self.default_per_sample_iv_size == 0 {
            let iv = self.default_constant_iv.as_ref().ok_or_else(|| {
                Error::invalid_input(
                    "TencBox default_constant_iv is required when constant IV is used",
                )
            })?;
            if iv.len() != 8 && iv.len() != 16 {
                return Err(Error::invalid_input(
                    "TencBox default_constant_iv must be 8 or 16 bytes",
                ));
            }
        } else if self.default_constant_iv.is_some() {
            return Err(Error::invalid_input(
                "TencBox default_constant_iv must be absent when per-sample IV is used",
            ));
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += 0u8.encode(&mut buf[offset..])?;
        if self.full_box_version() == 1 {
            let crypt = self.default_crypt_byte_block.map(|v| v.get()).unwrap_or(0);
            let skip = self.default_skip_byte_block.map(|v| v.get()).unwrap_or(0);
            offset += ((crypt << 4) | skip).encode(&mut buf[offset..])?;
        } else {
            offset += 0u8.encode(&mut buf[offset..])?;
        }
        offset += self.default_is_protected.encode(&mut buf[offset..])?;
        offset += self.default_per_sample_iv_size.encode(&mut buf[offset..])?;
        offset += self.default_kid.encode(&mut buf[offset..])?;
        if let Some(iv) = &self.default_constant_iv {
            offset += u8::try_from(iv.len())
                .map_err(|_| Error::invalid_input("TencBox constant IV exceeds u8::MAX"))?
                .encode(&mut buf[offset..])?;
            offset += iv.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for TencBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            check_decode_version("TencBox", full_header.version)?;

            let _reserved = u8::decode_at(payload, &mut offset)?;
            let (default_crypt_byte_block, default_skip_byte_block) = if full_header.version == 1 {
                let pattern = u8::decode_at(payload, &mut offset)?;
                (
                    Some(Uint::new(pattern >> 4)),
                    Some(Uint::new(pattern & 0x0F)),
                )
            } else {
                let _reserved = u8::decode_at(payload, &mut offset)?;
                (None, None)
            };

            let default_is_protected = u8::decode_at(payload, &mut offset)?;
            if default_is_protected > 1 {
                return Err(Error::invalid_data(
                    "TencBox default_is_protected must be 0 or 1",
                ));
            }
            let default_per_sample_iv_size = u8::decode_at(payload, &mut offset)?;
            if !matches!(default_per_sample_iv_size, 0 | 8 | 16) {
                return Err(Error::invalid_data(
                    "TencBox default_per_sample_iv_size must be 0, 8, or 16",
                ));
            }
            if default_is_protected == 0 && default_per_sample_iv_size != 0 {
                return Err(Error::invalid_data(
                    "TencBox default_is_protected 0 requires default_per_sample_iv_size 0",
                ));
            }
            let default_kid = <[u8; 16]>::decode_at(payload, &mut offset)?;

            let default_constant_iv =
                if default_is_protected == 1 && default_per_sample_iv_size == 0 {
                    let size = usize::from(u8::decode_at(payload, &mut offset)?);
                    if size != 8 && size != 16 {
                        return Err(Error::invalid_data(
                            "TencBox default_constant_iv must be 8 or 16 bytes",
                        ));
                    }
                    let end = offset
                        .checked_add(size)
                        .ok_or_else(|| Error::invalid_data("TencBox constant IV size overflow"))?;
                    if end > payload.len() {
                        return Err(Error::invalid_data(
                            "TencBox constant IV exceeds remaining payload",
                        ));
                    }
                    let iv = payload[offset..end].to_vec();
                    offset = end;
                    Some(iv)
                } else {
                    None
                };
            if offset != payload.len() {
                return Err(Error::invalid_data("TencBox has trailing bytes"));
            }

            Ok((
                Self {
                    default_is_protected,
                    default_per_sample_iv_size,
                    default_kid,
                    default_constant_iv,
                    default_crypt_byte_block,
                    default_skip_byte_block,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for TencBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for TencBox {
    fn full_box_version(&self) -> u8 {
        if self.default_crypt_byte_block.is_some() && self.default_skip_byte_block.is_some() {
            1
        } else {
            0
        }
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// SAI を 1 バイトも持たないサンプルを `senc` のデコードで受理する最大数
///
/// `senc` は IV サイズ 0 かつサブサンプル暗号化でない場合、サンプルごとのデータを持たないため、
/// `sample_count` が入力サイズから制約されない。`SencSamples::CountOnly` はサンプル数分の
/// 領域を確保しないが、従来の受理範囲を維持し、宣言件数だけが過大な入力を拒否するための
/// 上限であり、仕様から決まる値ではない。
pub(crate) const MAX_SAMPLES_WITHOUT_AUX_INFO: usize = 1_048_576;

/// ISO/IEC 23001-7 のサブサンプル暗号化で使う、暗号化されない範囲と暗号化される範囲の組
///
/// `senc` (ISO/IEC 23001-7:2023 7.2.1) の 1 サブサンプル分に相当する。
/// 入力データの形式は将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Subsample {
    /// 暗号化されないバイト数
    pub bytes_of_clear_data: u16,

    /// 暗号化されるバイト数
    pub bytes_of_protected_data: u32,
}

/// サンプル単位の CENC 暗号化情報
///
/// `senc` (ISO/IEC 23001-7:2023 7.2.1) の 1 サンプル分、および `saiz` が指す
/// Sample Auxiliary Information (SAI) の内容と、`seig` サンプルグループから解決した
/// 実効 KID / 実効 constant IV を表す。
/// 入力データの形式は将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SampleEncryptionInfo {
    /// 初期化ベクトル
    ///
    /// constant IV を使うサンプルでは空になる。
    pub iv: Vec<u8>,

    /// 暗号化される範囲
    ///
    /// 空の場合はサンプル全体を暗号化する。
    pub subsamples: Vec<Subsample>,

    /// 実効 KID
    ///
    /// [`None`] は `tenc` の `default_kid` を使うことを表す。実効 KID が
    /// `tenc.default_kid` と異なる場合だけ `Some` になり、同じ値が指定された場合は
    /// [`None`] に正規化する。
    pub kid: Option<[u8; 16]>,

    /// 実効 constant IV
    ///
    /// [`None`] は `tenc` の `default_constant_iv` を使うことを表す。実効 constant IV が
    /// `tenc.default_constant_iv` と異なる場合だけ `Some` になり、同じ値が指定された
    /// 場合は [`None`] に正規化する。長さは 8 / 16 バイトであり、`cbcs` では
    /// 16 バイトでなければならない。
    /// constant IV を使わないトラックでは [`None`] にする。
    pub constant_iv: Option<Vec<u8>>,
}

/// `senc` (ISO/IEC 23001-7:2023 7.2.1) の 1 サンプル分の SAI
///
/// `senc` は KID を持たないため、実効 KID は [`SampleEncryptionInfo::kid`] として
/// 別に扱う。
///
/// 複数サンプルの保持には [`SencSampleList`] を使う。この型は 1 サンプル分の
/// 所有データを扱う入出力用として残す。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SencSample {
    /// 初期化ベクトル
    ///
    /// constant IV を使うサンプルでは空になる。
    pub iv: Vec<u8>,

    /// 暗号化される範囲
    ///
    /// 空の場合はサンプル全体を暗号化する。
    pub subsamples: Vec<Subsample>,
}

impl From<&SampleEncryptionInfo> for SencSample {
    fn from(info: &SampleEncryptionInfo) -> Self {
        Self {
            iv: info.iv.clone(),
            subsamples: info.subsamples.clone(),
        }
    }
}

/// [`SencBox`] のサンプルごとの SAI を列ごとに保持する
///
/// `senc` (ISO/IEC 23001-7:2023 7.2.1) のサンプルごとの SAI を、サンプルごとに
/// [`SencSample`] を実体化せず、次の列に連結して保持する。
///
/// - 共通の IV サイズ (`u8`、0 / 8 / 16)
/// - 連結した IV (`Vec<u8>`)
/// - サンプルごとのサブサンプル件数 (`Vec<u16>`、サブサンプル暗号化フラグが立っていない
///   場合は各値 0)
/// - 連結したサブサンプル (`Vec<Subsample>`)
///
/// サンプル数 N、サブサンプル合計 M のとき、件数列の長さが N、合計が M になる。
/// サンプルごとに 2 個の `Vec` を持つ固定費を避け、デコードでは入力の残量を検査した
/// うえで各列に直接追加するため、要素領域の容量は入力の SAI の大きさに比例する。
///
/// 開始位置は保持せず、[`SencSampleList::iter()`] は順次走査で IV とサブサンプルの
/// 借用スライスを切り出す。
///
/// 構築は [`SencSampleList::try_from_samples()`] を使う。IV サイズが 0 / 8 / 16 以外、
/// 各サンプルの IV の長さが指定した IV サイズと異なる、サンプル数が `u32` を超える、
/// サブサンプル数が `u16` を超える入力は構築時に [`crate::ErrorKind::InvalidInput`] を
/// 返す。0 件でも指定した IV サイズを保持する。
///
/// `iv_size` を含む全フィールドを比較・ハッシュする。
///
/// なお、ここでの扱いは ISO/IEC 23001-7:2023 7.2.1 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SencSampleList {
    /// 共通の IV サイズ (0 / 8 / 16)
    iv_size: u8,

    /// 連結した IV
    ivs: Vec<u8>,

    /// サンプルごとのサブサンプル件数
    ///
    /// サブサンプル暗号化フラグが立っていない場合は各値 0 になる。
    subsample_counts: Vec<u16>,

    /// 連結したサブサンプル
    subsamples: Vec<Subsample>,
}

impl SencSampleList {
    /// IV サイズとサンプルの列挙からサンプルごとの SAI を構築する
    ///
    /// `iv_size` は `senc` のサンプルごとの IV サイズ (0 / 8 / 16) である。
    /// 各サンプルの `iv` の長さは `iv_size` と一致しなければならず、
    /// サンプル数は `u32` 以下、各サンプルのサブサンプル数は `u16` 以下でなければ
    /// ならない。これらの条件を満たさない場合は
    /// [`crate::ErrorKind::InvalidInput`] を返す。0 件の列挙を渡した場合も
    /// `iv_size` を保持する。
    pub fn try_from_samples(
        iv_size: u8,
        samples: impl IntoIterator<Item = SencSample>,
    ) -> Result<Self> {
        let mut list = Self::new(iv_size)?;
        for sample in samples {
            list.push_row(&sample.iv, &sample.subsamples)?;
        }
        Ok(list)
    }

    /// IV サイズと [`SampleEncryptionInfo`] の列からサンプルごとの SAI を構築する
    ///
    /// [`SencSampleList::try_from_samples()`] と同じ検査を各サンプルに適用し、
    /// [`SencSample`] を複製せずに各列へ追加する。mux がサンプルごとの SAI を
    /// `senc` に書き出すときに使う。
    pub(crate) fn try_from_encryption_infos(
        iv_size: u8,
        infos: &[SampleEncryptionInfo],
    ) -> Result<Self> {
        let mut list = Self::new(iv_size)?;
        for info in infos {
            list.push_row(&info.iv, &info.subsamples)?;
        }
        Ok(list)
    }

    /// 空の列を用意する
    fn new(iv_size: u8) -> Result<Self> {
        if !matches!(iv_size, 0 | 8 | 16) {
            return Err(Error::invalid_input(format!(
                "SencSampleList IV size must be 0, 8, or 16, got {iv_size}"
            )));
        }
        Ok(Self {
            iv_size,
            ivs: Vec::new(),
            subsample_counts: Vec::new(),
            subsamples: Vec::new(),
        })
    }

    /// 1 サンプル分の IV とサブサンプルを検査して各列へ追加する
    fn push_row(&mut self, iv: &[u8], subsamples: &[Subsample]) -> Result<()> {
        if iv.len() != usize::from(self.iv_size) {
            return Err(Error::invalid_input(format!(
                "SencSampleList sample IV size {} does not match IV size {}",
                iv.len(),
                self.iv_size
            )));
        }
        let subsample_count = u16::try_from(subsamples.len())
            .map_err(|_| Error::invalid_input("SencSampleList subsample count exceeds u16::MAX"))?;
        // サンプル数 N は `senc` の `sample_count` (u32) で表現できなければならない
        if self.subsample_counts.len() >= u32::MAX as usize {
            return Err(Error::invalid_input(
                "SencSampleList sample count exceeds u32::MAX",
            ));
        }
        self.ivs.extend_from_slice(iv);
        self.subsample_counts.push(subsample_count);
        self.subsamples.extend_from_slice(subsamples);
        Ok(())
    }

    /// サンプル数を返す
    pub fn len(&self) -> usize {
        self.subsample_counts.len()
    }

    /// サンプル数が 0 かどうかを返す
    pub fn is_empty(&self) -> bool {
        self.subsample_counts.is_empty()
    }

    /// 各サンプルの IV とサブサンプルの借用スライスの組を順に返す
    ///
    /// 返す順序は [`SencSampleList::try_from_samples()`] に渡した順序、
    /// またはデコードした `senc` のサンプル順序と同じである。
    pub fn iter(&self) -> impl Iterator<Item = (&[u8], &[Subsample])> + '_ {
        let iv_size = usize::from(self.iv_size);
        let mut iv_rest: &[u8] = &self.ivs;
        let mut subsample_rest: &[Subsample] = &self.subsamples;
        self.subsample_counts.iter().map(move |&count| {
            // 構築時に列の長さと件数を揃えているため、切り出しは必ず成功する
            let (iv, rest) = iv_rest.split_at(iv_size);
            iv_rest = rest;
            let (subsamples, rest) = subsample_rest.split_at(usize::from(count));
            subsample_rest = rest;
            (iv, subsamples)
        })
    }
}

/// [`SencBox`] に含まれるサンプルごとの SAI
///
/// `senc` (ISO/IEC 23001-7:2023 7.2.1) は、`Per_Sample_IV_Size` が 0 で
/// `senc_use_subsamples` が立っていない場合にサンプルごとのデータを持たない。
/// その場合はサンプル数だけを [`SencSamples::CountOnly`] で保持し、サンプル数分の
/// SAI の領域を確保しない。
///
/// # 保持形式
///
/// [`SencSamples::PerSample`] は [`SencSampleList`] を保持する。`SencSampleList` は
/// サンプルごとに 2 個の `Vec` を持つ代わりに、共通の IV サイズ、連結した IV、
/// サンプルごとのサブサンプル件数、連結したサブサンプルを列ごとに保持するため、
/// サンプルごとの固定費を避けられる。
///
/// # エンコードとデコード
///
/// - デコードは、`per_sample_iv_size` が 0 かつ `subsample_encryption` が false の場合だけ、
///   `sample_count` が 0 の箱も含めて [`SencSamples::CountOnly`] を返す。IV がある場合と
///   フラグが立つ場合は [`SencSamples::PerSample`] を返す
/// - デコードは、[`SencSamples::CountOnly`] になる形式の `sample_count` が
///   1,048,576 を超える場合と、末尾に余分なバイトがある場合に
///   [`crate::ErrorKind::InvalidData`] を返す。この上限は
///   従来の受理範囲を維持し、宣言件数だけが過大な入力を拒否するための実装上の制限であり、
///   仕様から決まる値ではない。エンコードはこの上限を検査しない
/// - [`SencSamples::CountOnly`] をエンコードすると、サンプル数だけを書き、サンプル数分の
///   走査や確保を行わない。[`SencBox::subsample_encryption`] が true の場合は
///   書き込み前に [`crate::ErrorKind::InvalidInput`] を返す
/// - [`SencSamples::PerSample`] をエンコードすると、[`SencBox::subsample_encryption`] に
///   応じて各サンプルの IV とサブサンプル表を書く。false でサブサンプル表が空でない場合、
///   または IV サイズ 0 かつ false の場合は [`crate::ErrorKind::InvalidInput`] を返す
///
/// なお、ここでの扱いは ISO/IEC 23001-7:2023 7.2.1〜7.2.3 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SencSamples {
    /// サンプルごとの SAI を持たない `senc` のサンプル数
    ///
    /// 各サンプルの SAI は 0 バイトである。エンコードはサンプル数だけを書き、
    /// サンプルごとの IV とサブサンプル表を書かない。
    CountOnly(u32),

    /// サンプルごとの SAI
    ///
    /// 要素数が `sample_count` になる。constant IV を使うサンプルは `iv` が空になる。
    /// [`SencSampleList`] がサンプル数分の IV とサブサンプル表を列ごとに保持する。
    /// [`SencBox::subsample_encryption`] が false の場合、空でないサブサンプル表を持つと
    /// エンコードは [`crate::ErrorKind::InvalidInput`] を返す。
    /// IV サイズ 0 かつ false の場合も、サンプルごとの SAI を表現できないため
    /// エンコードは [`crate::ErrorKind::InvalidInput`] を返す。
    PerSample(SencSampleList),
}

impl SencSamples {
    /// サンプル数を返す
    pub fn len(&self) -> usize {
        match self {
            Self::CountOnly(sample_count) => *sample_count as usize,
            Self::PerSample(samples) => samples.len(),
        }
    }

    /// サンプル数が 0 かどうかを返す
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// [ISO/IEC 23001-7] SampleEncryptionBox class
///
/// CENC で暗号化されたサンプルごとの SAI (初期化ベクトルとサブサンプル範囲) を保持する。
///
/// # 対応バージョン
///
/// ISO/IEC 23001-7:2023 7.2.1 の version 0 のみ対応する。version 0 以外のデコードは
/// [`crate::ErrorKind::InvalidData`] を返す。
///
/// # IV サイズ
///
/// `senc` 自体はサンプルごとの IV サイズを持たず、対応する `tenc` の
/// `default_per_sample_iv_size` から決まる。そのため [`Decode`] だけではデコードできず、
/// 常に [`crate::ErrorKind::Unsupported`] を返す。正式な API は
/// [`SencBox::decode_with_iv_size()`] である。
///
/// # サブサンプル暗号化フラグ
///
/// flags はサブサンプル暗号化を示す `0x000002` のみ対応する。それ以外のビットが立っている
/// 入力のデコードは [`crate::ErrorKind::InvalidData`] を返す。
/// フラグの値は [`SencBox::subsample_encryption`] に保持し、デコードとエンコードで共用する。
/// `sample_count` が 0 の箱もフラグを保持したまま受理し、再エンコードでは同じフラグを書く。
///
/// `subsample_encryption` が `true` の場合、各サンプルの IV の後に `subsample_count`
/// (16 ビット) を書き、`subsamples` が空でも 0 を書く。`false` の場合は
/// `subsample_count` を書かず、空でないサブサンプル表があるとエンコードは
/// [`crate::ErrorKind::InvalidInput`] を返す。IV サイズ 0 かつ `false` の
/// [`SencSamples::PerSample`] もサンプルごとの SAI を表現できないため、エンコードは
/// [`crate::ErrorKind::InvalidInput`] を返す。
///
/// # サンプルの保持形式
///
/// [`SencBox::samples`] は [`SencSamples::CountOnly`] と [`SencSamples::PerSample`] の
/// 2 形式を持つ。IV サイズが 0 かつサブサンプル暗号化フラグが立っていない `senc` は
/// サンプルごとのデータを持たないため、[`SencSamples::CountOnly`] でサンプル数だけを保持する。
/// IV がある場合とフラグが立つ場合は [`SencSamples::PerSample`] を使う。
/// [`SencSamples::PerSample`] は [`SencSampleList`] を保持し、サンプルごとの IV と
/// サブサンプルを列ごとに連結して保持する。サンプルごとに `Vec` を持たないため、
/// サンプル数が多い入力でも要素領域の容量は SAI の大きさに比例する。
///
/// デコードは、IV サイズが 0 かつフラグが立っていない場合だけ、`sample_count` が 0 の箱も
/// 含めて [`SencSamples::CountOnly`] を返す。この形式の `sample_count` が 1,048,576 を
/// 超える入力は [`crate::ErrorKind::InvalidData`] を返す。この上限は従来の受理範囲を維持し、
/// 宣言件数だけが過大な入力を拒否するための実装上の制限であり、仕様から決まる値ではない。
///
/// [`SencSamples::CountOnly`] のエンコードはサンプル数だけを書き、
/// [`SencBox::subsample_encryption`] が true の場合は書き込み前に
/// [`crate::ErrorKind::InvalidInput`] を返す。エンコードはこの上限を検査しない。
///
/// [`SencBox::sample_count()`] はサンプル数を返し、[`SencBox::aux_info_sizes()`] は
/// 各サンプルの SAI 長を順に返す反復子を返す。どちらもサンプル数分の領域を確保しない。
///
/// # サブサンプル数 0 の扱い
///
/// ISO/IEC 23001-7:2023 9.1 は `subsample_count` に正の値を要求するが、このライブラリの
/// デコーダーは 0 を受理し、エンコードでも 0 をそのまま出力する。これは既存の入出力との
/// 互換性のための扱いであり、規格に適合する値として扱うものではない。
///
/// なお、ここでの扱いは ISO/IEC 23001-7:2023 7.2.1〜7.2.3 と 9.1 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SencBox {
    /// サブサンプル暗号化フラグ (flags の `0x000002`)
    ///
    /// `true` の場合は各サンプルの IV の後に `subsample_count` (16 ビット) を書き、
    /// `subsamples` が空でも 0 を書く。`false` の場合は `subsample_count` を書かず、
    /// 空でないサブサンプル表があるとエンコードは
    /// [`crate::ErrorKind::InvalidInput`] を返す。IV サイズ 0 かつ `false` の
    /// [`SencSamples::PerSample`] の場合も書き込み前に
    /// [`crate::ErrorKind::InvalidInput`] を返す。
    /// デコードでは flags の値をそのまま保持し、`sample_count` が 0 の箱でも保持する。
    pub subsample_encryption: bool,

    /// サンプルごとの SAI
    ///
    /// [`SencSamples::CountOnly`] はサンプルごとの SAI を持たない場合のサンプル数、
    /// [`SencSamples::PerSample`] は [`SencSampleList`] でサンプルごとの SAI を表す。
    /// [`SencSamples::PerSample`] の要素数が `sample_count` になる。
    pub samples: SencSamples,
}

impl SencBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"senc");

    /// サブサンプル暗号化を示す flags のビット
    pub const FLAG_SUBSAMPLE_ENCRYPTION: u32 = 0x000002;

    /// `tenc` から決まるサンプルごとの IV サイズを指定してデコードする
    ///
    /// 第 1 引数はボックスヘッダーを含むバイト列、第 2 引数は `tenc` の
    /// `default_per_sample_iv_size` (0 / 8 / 16) である。
    ///
    /// `per_sample_iv_size` が 0 / 8 / 16 以外の場合は [`crate::ErrorKind::InvalidData`] を返す。
    /// version 0 以外、未知の flags、SAI がペイロードを超える入力、サブサンプル表が
    /// ペイロードの残りに収まらない入力、末尾に余分なバイトがある入力も
    /// [`crate::ErrorKind::InvalidData`] を返す。
    ///
    /// `sample_count` の後の残量を R、`subsample_encryption` が true なら
    /// B = IV サイズ + 2、false なら B = IV サイズとする。B = 0 の場合は
    /// `sample_count` が 0 の箱も含めて [`SencSamples::CountOnly`] を返す。この場合、
    /// `sample_count` は入力サイズから制約されないため、実装上の上限 (1,048,576) を
    /// 超えると [`crate::ErrorKind::InvalidData`] を返す。B > 0 の場合は
    /// `sample_count <= R / B` を確認してから各サンプルの IV、件数欄、サブサンプル表を
    /// 読み、[`SencSamples::PerSample`] を返す。IV サイズ 0 で `subsample_encryption` が
    /// true の場合も `PerSample` になり、`subsample_count` が 0 のサンプルを保持する。
    ///
    /// 入力のサンプル数を使った先行確保は行わず、IV、件数、サブサンプルの列へ読みながら
    /// 直接追加する。各サンプルの件数欄の直後には `subsample_count <= 残量 / 6` を確認する。
    /// IV、件数欄、サブサンプル表の不足と末尾の余りは
    /// [`crate::ErrorKind::InvalidData`] を返す。
    ///
    /// なお、ここでの扱いは ISO/IEC 23001-7:2023 7.2.1 に基づくものであり、
    /// 将来の改訂で変わる可能性がある。
    pub fn decode_with_iv_size(buf: &[u8], per_sample_iv_size: u8) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            if !matches!(per_sample_iv_size, 0 | 8 | 16) {
                return Err(Error::invalid_data(format!(
                    "SencBox per-sample IV size must be 0, 8, or 16, got {per_sample_iv_size}"
                )));
            }

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            if full_header.version != 0 {
                return Err(Error::invalid_data(format!(
                    "Unsupported SencBox version: {}",
                    full_header.version
                )));
            }
            if full_header.flags.get() & !Self::FLAG_SUBSAMPLE_ENCRYPTION != 0 {
                return Err(Error::invalid_data(format!(
                    "Unsupported SencBox flags: {:#x}",
                    full_header.flags.get()
                )));
            }
            let subsample_encryption =
                full_header.flags.get() & Self::FLAG_SUBSAMPLE_ENCRYPTION != 0;

            let raw_sample_count = u32::decode_at(payload, &mut offset)?;
            // サンプル 1 つあたりの最小バイト数。IV サイズ 0 かつサブサンプル暗号化でない場合は
            // 各サンプルがペイロードを持たないため、sample_count は入力サイズから制約されない。
            // 従来の受理範囲を維持し、宣言件数だけが過大な入力を拒否するため上限を設ける
            let bytes_per_sample =
                usize::from(per_sample_iv_size) + if subsample_encryption { 2 } else { 0 };
            let sample_count = usize::try_from(raw_sample_count)
                .map_err(|_| Error::invalid_data("SencBox sample count exceeds usize::MAX"))?;
            if bytes_per_sample == 0 {
                // CountOnly はサンプル数分の領域を確保しないが、従来の受理範囲を維持し、
                // 宣言件数だけが過大な入力を拒否するための上限である
                if sample_count > MAX_SAMPLES_WITHOUT_AUX_INFO {
                    return Err(Error::invalid_data(
                        "SencBox sample count exceeds maximum allowed when samples have no auxiliary information",
                    ));
                }
                // サンプルごとのデータがない場合は件数分の走査と確保を行わず、
                // 件数だけを保持する。末尾の余分なバイトは従来どおり拒否する
                if offset != payload.len() {
                    return Err(Error::invalid_data("SencBox has trailing bytes"));
                }
                return Ok((
                    Self {
                        subsample_encryption,
                        samples: SencSamples::CountOnly(raw_sample_count),
                    },
                    header.external_size() + payload.len(),
                ));
            }
            // `sample_count` の後の残量 R に対して N <= R / B を確認する。
            // これは各サンプルの最小 B バイト分の総量が残量に収まることを確認するもので、
            // 先行サンプルのサブサンプル表が残量を消費すると後続の IV と件数欄は不足し得る。
            // そのため各サンプルでも個別に境界を検査する
            let remaining = payload.len().saturating_sub(offset);
            if sample_count > remaining / bytes_per_sample {
                return Err(Error::invalid_data(
                    "SencBox sample count exceeds available payload",
                ));
            }
            // 入力の件数を使って先行確保せず、空の列へ直接追加する。
            // これにより要素領域の容量は実際に読んだ SAI の大きさに比例する
            let iv_size = usize::from(per_sample_iv_size);
            let mut ivs = Vec::new();
            let mut subsample_counts = Vec::new();
            let mut subsamples = Vec::new();
            for _ in 0..sample_count {
                if per_sample_iv_size > 0 {
                    let iv_end = offset
                        .checked_add(iv_size)
                        .ok_or_else(|| Error::invalid_data("SencBox sample IV size overflow"))?;
                    if iv_end > payload.len() {
                        return Err(Error::invalid_data(
                            "SencBox sample IV exceeds remaining payload",
                        ));
                    }
                    ivs.extend_from_slice(&payload[offset..iv_end]);
                    offset = iv_end;
                }

                let subsample_count = if subsample_encryption {
                    // 件数欄の 2 バイトが残量内にあることを確認してから読む。
                    // `u16::decode_at` に任せると切り詰められた入力を
                    // `InsufficientBuffer` として返してしまうためである
                    let count_end = offset.checked_add(2).ok_or_else(|| {
                        Error::invalid_data("SencBox subsample count size overflow")
                    })?;
                    if count_end > payload.len() {
                        return Err(Error::invalid_data(
                            "SencBox subsample count exceeds remaining payload",
                        ));
                    }
                    let count = u16::decode_at(payload, &mut offset)?;
                    // サブサンプル表が残りのペイロードに収まるかを先に確認する。
                    // 個々のフィールドを読みながら判定すると、切り詰められた入力を
                    // `InsufficientBuffer` として返してしまう (このメソッドは InvalidData を返す)。
                    // 1 サブサンプルは bytes_of_clear_data (2 バイト) + bytes_of_protected_data (4 バイト)
                    let remaining = payload.len().saturating_sub(offset);
                    if usize::from(count) > remaining / 6 {
                        return Err(Error::invalid_data(
                            "SencBox subsample table exceeds available payload",
                        ));
                    }
                    for _ in 0..count {
                        subsamples.push(Subsample {
                            bytes_of_clear_data: u16::decode_at(payload, &mut offset)?,
                            bytes_of_protected_data: u32::decode_at(payload, &mut offset)?,
                        });
                    }
                    count
                } else {
                    // サブサンプル暗号化フラグが立っていない場合は各サンプルの件数を 0 にする
                    0
                };
                subsample_counts.push(subsample_count);
            }
            if offset != payload.len() {
                return Err(Error::invalid_data("SencBox has trailing bytes"));
            }

            Ok((
                Self {
                    subsample_encryption,
                    samples: SencSamples::PerSample(SencSampleList {
                        iv_size: per_sample_iv_size,
                        ivs,
                        subsample_counts,
                        subsamples,
                    }),
                },
                header.external_size() + payload.len(),
            ))
        })
    }

    /// サブサンプル暗号化フラグを返す
    ///
    /// [`SencBox::subsample_encryption`] の値をそのまま返す。
    fn uses_subsample_encryption(&self) -> bool {
        self.subsample_encryption
    }

    /// サンプル数を返す
    ///
    /// [`SencSamples::CountOnly`] の場合は保持している件数、
    /// [`SencSamples::PerSample`] の場合は [`SencSampleList::len()`] を返す。
    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    /// 各サンプルの SAI 長を順に返す反復子を返す
    ///
    /// `senc` の SAI 長は、IV サイズを V、サブサンプル数を c とすると、
    /// [`SencBox::subsample_encryption`] が true なら `V + 2 + 6c`、false なら `V` である
    /// (ISO/IEC 23001-7:2023 7.2.1〜7.2.3)。[`SencSamples::CountOnly`] の場合は
    /// 各サンプルの SAI がないため、長さ 0 をサンプル数分返す。確保は行わない。
    pub fn aux_info_sizes(&self) -> impl Iterator<Item = usize> + '_ {
        let subsample_encryption = self.subsample_encryption;
        let (sample_count, iv_size, counts) = match &self.samples {
            SencSamples::CountOnly(sample_count) => (*sample_count as usize, 0usize, None),
            SencSamples::PerSample(samples) => (
                samples.len(),
                usize::from(samples.iv_size),
                Some(samples.subsample_counts.as_slice()),
            ),
        };
        let base_size = iv_size + if subsample_encryption { 2 } else { 0 };
        (0..sample_count).map(move |index| match counts {
            Some(counts) => {
                let subsample_count = usize::from(counts[index]);
                if subsample_encryption {
                    base_size + 6 * subsample_count
                } else {
                    base_size
                }
            }
            None => 0,
        })
    }
}

impl Encode for SencBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let subsample_encryption = self.uses_subsample_encryption();
        // サンプルごとのデータを持たない `CountOnly` にサブサンプル暗号化フラグを
        // 立てた場合、サブサンプル表を表現できないため書き込み前に拒否する
        if subsample_encryption && matches!(&self.samples, SencSamples::CountOnly(_)) {
            return Err(Error::invalid_input(
                "SencBox with CountOnly samples must not have subsample_encryption enabled",
            ));
        }
        if let SencSamples::PerSample(samples) = &self.samples {
            // サブサンプル暗号化フラグが立っていないのにサブサンプル表がある場合、
            // その表を表現できないため書き込み前に拒否する
            if !subsample_encryption && !samples.subsamples.is_empty() {
                return Err(Error::invalid_input(
                    "SencBox has subsamples but subsample_encryption is false",
                ));
            }
            // IV サイズ 0 かつサブサンプル暗号化フラグが立っていない `PerSample` は
            // サンプルごとの SAI が 0 バイトになり、デコードでは `CountOnly` に正規化される。
            // `PerSample` として表現できないため書き込み前に拒否する
            if samples.iv_size == 0 && !subsample_encryption {
                return Err(Error::invalid_input(
                    "SencBox PerSample samples must have IV or subsample_encryption",
                ));
            }
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        let sample_count = match &self.samples {
            // `CountOnly` は件数をそのまま書く
            SencSamples::CountOnly(sample_count) => *sample_count,
            SencSamples::PerSample(samples) => u32::try_from(samples.len())
                .map_err(|_| Error::invalid_input("SencBox sample count exceeds u32::MAX"))?,
        };
        offset += sample_count.encode(&mut buf[offset..])?;
        if let SencSamples::PerSample(samples) = &self.samples {
            for (iv, subsamples) in samples.iter() {
                // IV の長さは `SencSampleList` の構築時に検査済み
                offset += iv.encode(&mut buf[offset..])?;
                if subsample_encryption {
                    let subsample_count = u16::try_from(subsamples.len()).map_err(|_| {
                        Error::invalid_input("SencBox subsample count exceeds u16::MAX")
                    })?;
                    offset += subsample_count.encode(&mut buf[offset..])?;
                    for subsample in subsamples {
                        offset += subsample.bytes_of_clear_data.encode(&mut buf[offset..])?;
                        offset += subsample
                            .bytes_of_protected_data
                            .encode(&mut buf[offset..])?;
                    }
                }
            }
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for SencBox {
    fn decode(_buf: &[u8]) -> Result<(Self, usize)> {
        // `senc` はサンプルごとの IV サイズを持たないため、単独では解釈できない。
        // `tenc` の `default_per_sample_iv_size` を受け取る `decode_with_iv_size()` を使う
        Err(Error::unsupported(
            "SencBox requires the per-sample IV size from the 'tenc' box; use SencBox::decode_with_iv_size()",
        ))
    }
}

impl BaseBox for SencBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for SencBox {
    fn full_box_version(&self) -> u8 {
        0
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        let flags = if self.uses_subsample_encryption() {
            Self::FLAG_SUBSAMPLE_ENCRYPTION
        } else {
            0
        };
        FullBoxFlags::new(flags)
    }
}

/// [ISO/IEC 14496-12] SampleAuxiliaryInformationSizesBox class
///
/// SAI のサイズを保持する。`senc` と組み合わせて SAI の位置と長さを決める。
///
/// # 対応バージョンとフラグ
///
/// version 0 のみ対応する。`aux_info_type` / `aux_info_type_parameter` は
/// flags の `0x000001` が立っている場合だけ存在する。`aux_info_type_parameter` は
/// 0 のみ対応し、0 以外のデコードは [`crate::ErrorKind::InvalidData`]、
/// エンコードは [`crate::ErrorKind::InvalidInput`] を返す。
///
/// `aux_info_type` を省略した場合、ISO/IEC 14496-12:2022 8.7.8 では対応するトラックの
/// 保護スキーム (`schm.scheme_type`) の 4CC を既定値として扱う。
///
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 8.7.8 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SaizBox {
    /// SAI の種類を表す 4CC
    ///
    /// flags の `0x000001` が立っている場合だけ存在する。
    pub aux_info_type: Option<[u8; 4]>,

    /// [`SaizBox::aux_info_type`] のパラメーター
    ///
    /// 0 のみ対応する。`aux_info_type` を持たない場合は 0 でなければならない。
    pub aux_info_type_parameter: u32,

    /// 既定の SAI 長
    ///
    /// 0 の場合は [`SaizBox::sample_info_sizes`] を使う。
    pub default_sample_info_size: u8,

    /// サンプル数
    pub sample_count: u32,

    /// サンプルごとの SAI 長
    ///
    /// [`SaizBox::default_sample_info_size`] が 0 の場合だけ使う。
    pub sample_info_sizes: Vec<u8>,
}

impl SaizBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"saiz");

    /// `aux_info_type` と `aux_info_type_parameter` の存在を示す flags のビット
    pub const FLAG_AUX_INFO_TYPE_PRESENT: u32 = 0x000001;
}

impl Encode for SaizBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        if self.aux_info_type_parameter != 0 {
            return Err(Error::invalid_input(
                "SaizBox aux_info_type_parameter must be 0",
            ));
        }
        if self.default_sample_info_size == 0 {
            let sample_count = usize::try_from(self.sample_count)
                .map_err(|_| Error::invalid_input("SaizBox sample count exceeds usize::MAX"))?;
            if sample_count != self.sample_info_sizes.len() {
                return Err(Error::invalid_input(
                    "SaizBox sample_info_sizes length must equal sample_count when default_sample_info_size is 0",
                ));
            }
        } else if !self.sample_info_sizes.is_empty() {
            return Err(Error::invalid_input(
                "SaizBox sample_info_sizes must be empty when default_sample_info_size is non-zero",
            ));
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        if let Some(aux_info_type) = self.aux_info_type {
            offset += aux_info_type.encode(&mut buf[offset..])?;
            offset += self.aux_info_type_parameter.encode(&mut buf[offset..])?;
        }
        offset += self.default_sample_info_size.encode(&mut buf[offset..])?;
        offset += self.sample_count.encode(&mut buf[offset..])?;
        offset += self.sample_info_sizes.encode(&mut buf[offset..])?;
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for SaizBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            if full_header.version != 0 {
                return Err(Error::invalid_data(format!(
                    "Unsupported SaizBox version: {}",
                    full_header.version
                )));
            }
            if full_header.flags.get() & !Self::FLAG_AUX_INFO_TYPE_PRESENT != 0 {
                return Err(Error::invalid_data(format!(
                    "Unsupported SaizBox flags: {:#x}",
                    full_header.flags.get()
                )));
            }
            let (aux_info_type, aux_info_type_parameter) =
                if full_header.flags.get() & Self::FLAG_AUX_INFO_TYPE_PRESENT != 0 {
                    (
                        Some(<[u8; 4]>::decode_at(payload, &mut offset)?),
                        u32::decode_at(payload, &mut offset)?,
                    )
                } else {
                    (None, 0)
                };
            if aux_info_type_parameter != 0 {
                return Err(Error::invalid_data(
                    "SaizBox aux_info_type_parameter must be 0",
                ));
            }

            let default_sample_info_size = u8::decode_at(payload, &mut offset)?;
            let sample_count = u32::decode_at(payload, &mut offset)?;
            let sample_info_sizes = if default_sample_info_size == 0 {
                let mut sizes = Vec::new();
                for _ in 0..sample_count {
                    sizes.push(u8::decode_at(payload, &mut offset)?);
                }
                sizes
            } else {
                Vec::new()
            };
            if offset != payload.len() {
                return Err(Error::invalid_data("SaizBox has trailing bytes"));
            }

            Ok((
                Self {
                    aux_info_type,
                    aux_info_type_parameter,
                    default_sample_info_size,
                    sample_count,
                    sample_info_sizes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for SaizBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for SaizBox {
    fn full_box_version(&self) -> u8 {
        0
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        let flags = if self.aux_info_type.is_some() {
            Self::FLAG_AUX_INFO_TYPE_PRESENT
        } else {
            0
        };
        FullBoxFlags::new(flags)
    }
}

/// [ISO/IEC 14496-12] SampleAuxiliaryInformationOffsetsBox class
///
/// SAI の位置を保持する。fragment 内では、オフセットの基準は `tfhd` の
/// base data offset と同じ基準になる (ISO/IEC 14496-12:2022 8.8.14)。
///
/// # 対応バージョンとフラグ
///
/// version 0 (32 bit offset) と version 1 (64 bit offset) に対応する。
/// `aux_info_type` / `aux_info_type_parameter` は flags の `0x000001` が
/// 立っている場合だけ存在する。`aux_info_type_parameter` は 0 のみ対応し、
/// 0 以外のデコードは [`crate::ErrorKind::InvalidData`]、エンコードは
/// [`crate::ErrorKind::InvalidInput`] を返す。
///
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 8.7.9 / 8.8.14 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SaioBox {
    /// FullBox バージョン (0: 32 bit offset、1: 64 bit offset)
    pub version: u8,

    /// SAI の種類を表す 4CC
    ///
    /// flags の `0x000001` が立っている場合だけ存在する。
    pub aux_info_type: Option<[u8; 4]>,

    /// [`SaioBox::aux_info_type`] のパラメーター
    ///
    /// 0 のみ対応する。`aux_info_type` を持たない場合は 0 でなければならない。
    pub aux_info_type_parameter: u32,

    /// SAI の位置 (バージョンに応じて 32 bit / 64 bit)
    pub offsets: Vec<u64>,
}

impl SaioBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"saio");

    /// `aux_info_type` と `aux_info_type_parameter` の存在を示す flags のビット
    pub const FLAG_AUX_INFO_TYPE_PRESENT: u32 = 0x000001;
}

impl Encode for SaioBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        if self.version > 1 {
            return Err(Error::invalid_input(format!(
                "SaioBox version must be 0 or 1, got {}",
                self.version
            )));
        }
        if self.aux_info_type_parameter != 0 {
            return Err(Error::invalid_input(
                "SaioBox aux_info_type_parameter must be 0",
            ));
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        if let Some(aux_info_type) = self.aux_info_type {
            offset += aux_info_type.encode(&mut buf[offset..])?;
            offset += self.aux_info_type_parameter.encode(&mut buf[offset..])?;
        }
        let entry_count = u32::try_from(self.offsets.len())
            .map_err(|_| Error::invalid_input("SaioBox offset count exceeds u32::MAX"))?;
        offset += entry_count.encode(&mut buf[offset..])?;
        if self.version == 0 {
            for value in &self.offsets {
                let value = u32::try_from(*value).map_err(|_| {
                    Error::invalid_input("SaioBox version 0 offset exceeds u32::MAX; use version 1")
                })?;
                offset += value.encode(&mut buf[offset..])?;
            }
        } else {
            for value in &self.offsets {
                offset += value.encode(&mut buf[offset..])?;
            }
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for SaioBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            if full_header.version > 1 {
                return Err(Error::invalid_data(format!(
                    "Unsupported SaioBox version: {}",
                    full_header.version
                )));
            }
            if full_header.flags.get() & !Self::FLAG_AUX_INFO_TYPE_PRESENT != 0 {
                return Err(Error::invalid_data(format!(
                    "Unsupported SaioBox flags: {:#x}",
                    full_header.flags.get()
                )));
            }
            let (aux_info_type, aux_info_type_parameter) =
                if full_header.flags.get() & Self::FLAG_AUX_INFO_TYPE_PRESENT != 0 {
                    (
                        Some(<[u8; 4]>::decode_at(payload, &mut offset)?),
                        u32::decode_at(payload, &mut offset)?,
                    )
                } else {
                    (None, 0)
                };
            if aux_info_type_parameter != 0 {
                return Err(Error::invalid_data(
                    "SaioBox aux_info_type_parameter must be 0",
                ));
            }

            let entry_count = u32::decode_at(payload, &mut offset)?;
            let mut offsets = Vec::new();
            for _ in 0..entry_count {
                if full_header.version == 0 {
                    offsets.push(u64::from(u32::decode_at(payload, &mut offset)?));
                } else {
                    offsets.push(u64::decode_at(payload, &mut offset)?);
                }
            }
            if offset != payload.len() {
                return Err(Error::invalid_data("SaioBox has trailing bytes"));
            }

            Ok((
                Self {
                    version: full_header.version,
                    aux_info_type,
                    aux_info_type_parameter,
                    offsets,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for SaioBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for SaioBox {
    fn full_box_version(&self) -> u8 {
        self.version
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        let flags = if self.aux_info_type.is_some() {
            Self::FLAG_AUX_INFO_TYPE_PRESENT
        } else {
            0
        };
        FullBoxFlags::new(flags)
    }
}

/// `seig` サンプルグループの `grouping_type`
pub(crate) const SEIG_GROUPING_TYPE: [u8; 4] = *b"seig";

/// [ISO/IEC 23001-7] `seig` サンプルグループの 1 エントリー
///
/// `CencSampleEncryptionInformationGroupEntry` (ISO/IEC 23001-7:2023 6) のうち、
/// `multi_key_flag == 0` の形式だけを扱う。ワイヤ形式は 20 バイトの固定前置
/// (`multi_key_flag` 1 bit + reserved 7 bit、`crypt_byte_block` 4 bit +
/// `skip_byte_block` 4 bit、`is_protected` 8 bit、`Per_Sample_IV_Size` 8 bit、
/// KID 16 バイト) に、条件付きで constant IV が続く。
///
/// `crypt_byte_block` / `skip_byte_block` はパターン暗号化のパラメーターであり、
/// 同じトラックの `tenc` (ISO/IEC 23001-7:2023 8.2) と同じ値でなければならない。
/// 本ライブラリは `seig` によるパターン値の上書きを対象外としているため、`tenc` と
/// 異なる値の `seig` はサンプルグループの解決時に
/// [`crate::ErrorKind::Unsupported`] として拒否する。
///
/// `multi_key_flag == 1` のデコードは [`crate::ErrorKind::Unsupported`] を返す。
/// `is_protected` が 0 / 1 以外、`Per_Sample_IV_Size` が 0 / 8 / 16 以外、
/// `is_protected == 0` で `Per_Sample_IV_Size` が 0 以外、`Per_Sample_IV_Size == 0`
/// なのに constant IV が無い、constant IV の長さが 8 / 16 以外、constant IV が
/// 切り詰められている入力のデコードは [`crate::ErrorKind::InvalidData`] を返す。
///
/// 定義済みフィールドの後ろに追加バイトがあっても無視し、消費バイト数を返す
/// ([`SeigEntry::decode()`])。仕様では将来の拡張を読み飛ばす必要がある。
/// なお、ここでの扱いは ISO/IEC 23001-7:2023 6 および 9.1 に基づくものであり、パターン値の
/// 解釈を含めて将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SeigEntry {
    /// パターン暗号化の暗号化ブロック数
    ///
    /// 同じトラックの `tenc` の `default_crypt_byte_block`
    /// (ISO/IEC 23001-7:2023 8.2) と同じ値でなければならない。
    pub crypt_byte_block: Uint<u8, 4>,

    /// パターン暗号化のスキップブロック数
    ///
    /// 同じトラックの `tenc` の `default_skip_byte_block`
    /// (ISO/IEC 23001-7:2023 8.2) と同じ値でなければならない。
    pub skip_byte_block: Uint<u8, 4>,

    /// サンプルが保護されるか (0 または 1)
    pub is_protected: u8,

    /// サンプルごとの IV サイズ (0 / 8 / 16)
    ///
    /// `is_protected == 0` の場合は 0 でなければならない。
    pub per_sample_iv_size: u8,

    /// 暗号化に使う KID (16 バイト)
    pub kid: [u8; 16],

    /// constant IV
    ///
    /// `per_sample_iv_size == 0` の場合だけ存在し、長さは 8 / 16 バイトでなければ
    /// ならない。`is_protected == 0` のエントリーでは `per_sample_iv_size` が 0 に
    /// なるため、この場合も必要になる。
    /// スキーム固有の `cbcs` の検査 (ISO/IEC 23001-7:2023 10.4.1) のうち、
    /// 保護ありの per-sample IV 0 と constant IV 16 バイトは、スキームを知るトラック層で行う。
    pub constant_iv: Option<Vec<u8>>,
}

impl SeigEntry {
    /// 固定前置のバイト数
    pub const FIXED_SIZE: usize = 20;

    /// `seig` エントリーの定義済みフィールドをデコードする
    ///
    /// 返り値の第 2 要素は消費したバイト数であり、定義済みフィールドの後ろに追加バイトが
    /// あってもそれは消費せず、無視する。
    ///
    /// `multi_key_flag == 1` の入力は [`crate::ErrorKind::Unsupported`] を返す。
    /// `is_protected` が 0 / 1 以外、`Per_Sample_IV_Size` が 0 / 8 / 16 以外、
    /// `is_protected == 0` で `Per_Sample_IV_Size` が 0 以外、`Per_Sample_IV_Size == 0`
    /// なのに constant IV が無い、constant IV の長さが 8 / 16 以外、固定前置や
    /// constant IV が切り詰められた入力は [`crate::ErrorKind::InvalidData`] を返す。
    ///
    /// なお、ここでの扱いは ISO/IEC 23001-7:2023 6 および 9.1 に基づくものであり、将来の改訂で
    /// 変わる可能性がある。
    pub fn decode(payload: &[u8]) -> Result<(Self, usize)> {
        if payload.len() < Self::FIXED_SIZE {
            return Err(Error::invalid_data(
                "SeigEntry is shorter than the 20-byte fixed prefix",
            ));
        }

        let multi_key_flag = payload[0] >> 7;
        if multi_key_flag != 0 {
            return Err(Error::unsupported("SeigEntry multi_key_flag must be 0"));
        }
        // 4 bit フィールドは上位・下位 4 bit に分けて読む。
        // 4 bit を超える値は原理的に現れないため、範囲検査は不要
        let crypt_byte_block = Uint::new(payload[1] >> 4);
        let skip_byte_block = Uint::new(payload[1] & 0x0F);

        let is_protected = payload[2];
        if is_protected > 1 {
            return Err(Error::invalid_data("SeigEntry is_protected must be 0 or 1"));
        }
        let per_sample_iv_size = payload[3];
        if !matches!(per_sample_iv_size, 0 | 8 | 16) {
            return Err(Error::invalid_data(
                "SeigEntry per_sample_iv_size must be 0, 8, or 16",
            ));
        }
        if is_protected == 0 && per_sample_iv_size != 0 {
            return Err(Error::invalid_data(
                "SeigEntry is_protected 0 requires per_sample_iv_size 0",
            ));
        }
        let kid = <[u8; 16]>::try_from(&payload[4..Self::FIXED_SIZE])
            .expect("bug: the fixed prefix length is already checked");

        let mut offset = Self::FIXED_SIZE;
        let constant_iv = if per_sample_iv_size == 0 {
            let constant_iv_size = *payload
                .get(offset)
                .ok_or_else(|| Error::invalid_data("SeigEntry constant_IV_size is missing"))?;
            offset += 1;
            if constant_iv_size != 8 && constant_iv_size != 16 {
                return Err(Error::invalid_data(
                    "SeigEntry constant_IV_size must be 8 or 16",
                ));
            }
            let end = offset
                .checked_add(usize::from(constant_iv_size))
                .ok_or_else(|| Error::invalid_data("SeigEntry constant IV size overflow"))?;
            if end > payload.len() {
                return Err(Error::invalid_data(
                    "SeigEntry constant_IV exceeds remaining payload",
                ));
            }
            let constant_iv = payload[offset..end].to_vec();
            offset = end;
            Some(constant_iv)
        } else {
            None
        };

        Ok((
            Self {
                crypt_byte_block,
                skip_byte_block,
                is_protected,
                per_sample_iv_size,
                kid,
                constant_iv,
            },
            offset,
        ))
    }

    /// `seig` エントリーをバイト列に変換する
    ///
    /// 先頭 2 バイトは `multi_key_flag = 0` / reserved = 0 と
    /// `(crypt_byte_block << 4) | skip_byte_block` を書き込む。
    /// [`SeigEntry::constant_iv`] は、`per_sample_iv_size == 0` の場合に設定すること。
    /// `is_protected == 0` の場合も `per_sample_iv_size` は 0 なので必須になる。
    ///
    /// `is_protected` が 0 / 1 以外、`per_sample_iv_size` が 0 / 8 / 16 以外、
    /// `is_protected == 0` で `per_sample_iv_size != 0`、constant IV の有無や長さが
    /// 仕様と合わない場合、パターン値が 4 bit を超える場合は
    /// [`crate::ErrorKind::InvalidInput`] を返す。
    /// パターン値をそのまま `u8` で計算すると上位ビットが黙って消えるため、`Uint::new()` の
    /// 値もここで検査する。
    pub fn encode_to_vec(&self) -> Result<Vec<u8>> {
        let mut bytes = vec![0u8; self.encoded_size()?];
        let written = self.encode_into(&mut bytes)?;
        debug_assert_eq!(written, bytes.len());
        Ok(bytes)
    }

    /// エンコード後のバイト数を返す
    ///
    /// エンコードの前提条件を検査するため、不正な値では [`crate::ErrorKind::InvalidInput`] を返す。
    pub fn encoded_size(&self) -> Result<usize> {
        check_seig_entry_for_encode(self)?;
        let constant_iv_size = match &self.constant_iv {
            None => 0,
            Some(constant_iv) => 1 + constant_iv.len(),
        };
        Ok(Self::FIXED_SIZE + constant_iv_size)
    }

    /// エンコード結果を `buf` の先頭に書き、書いたバイト数を返す
    ///
    /// エンコードの前提条件は [`SeigEntry::encoded_size`] と同じで、不正な値では
    /// [`crate::ErrorKind::InvalidInput`] を返す。`buf` がエンコード結果より短い場合は
    /// [`crate::ErrorKind::InsufficientBuffer`] を返す。
    pub fn encode_into(&self, buf: &mut [u8]) -> Result<usize> {
        let size = self.encoded_size()?;
        Error::check_buffer_size(size, buf)?;
        let pattern = (self.crypt_byte_block.get() << 4) | self.skip_byte_block.get();
        buf[0] = 0x00;
        buf[1] = pattern;
        buf[2] = self.is_protected;
        buf[3] = self.per_sample_iv_size;
        buf[4..Self::FIXED_SIZE].copy_from_slice(&self.kid);
        let mut offset = Self::FIXED_SIZE;
        if let Some(constant_iv) = &self.constant_iv {
            let constant_iv_size = u8::try_from(constant_iv.len())
                .expect("bug: SeigEntry constant_iv length is validated to be 8 or 16");
            buf[offset] = constant_iv_size;
            offset += 1;
            buf[offset..offset + constant_iv.len()].copy_from_slice(constant_iv);
            offset += constant_iv.len();
        }
        Ok(offset)
    }
}

/// `seig` エントリーのエンコード内容を検査する
///
/// `is_protected` が 0 / 1 以外、`per_sample_iv_size` が 0 / 8 / 16 以外、
/// `is_protected == 0` で `per_sample_iv_size != 0`、`per_sample_iv_size == 0` なのに
/// constant IV が無い、`per_sample_iv_size != 0` なのに constant IV がある、
/// constant IV の長さが 8 / 16 以外、パターン値が 4 bit を超える場合は
/// [`crate::ErrorKind::InvalidInput`] を返す。
fn check_seig_entry_for_encode(entry: &SeigEntry) -> Result<()> {
    if entry.is_protected > 1 {
        return Err(Error::invalid_input(
            "SeigEntry is_protected must be 0 or 1",
        ));
    }
    if !matches!(entry.per_sample_iv_size, 0 | 8 | 16) {
        return Err(Error::invalid_input(
            "SeigEntry per_sample_iv_size must be 0, 8, or 16",
        ));
    }
    if entry.is_protected == 0 && entry.per_sample_iv_size != 0 {
        return Err(Error::invalid_input(
            "SeigEntry is_protected 0 requires per_sample_iv_size 0",
        ));
    }
    // `Uint::new()` は範囲を検証しないため、隣接フィールドを侵食しないようここで検査する
    if entry.crypt_byte_block.get() > 0x0F {
        return Err(Error::invalid_input(
            "SeigEntry crypt_byte_block exceeds 4 bits",
        ));
    }
    if entry.skip_byte_block.get() > 0x0F {
        return Err(Error::invalid_input(
            "SeigEntry skip_byte_block exceeds 4 bits",
        ));
    }
    if entry.per_sample_iv_size == 0 {
        let constant_iv = entry.constant_iv.as_ref().ok_or_else(|| {
            Error::invalid_input("SeigEntry constant_iv is required when per_sample_iv_size is 0")
        })?;
        if constant_iv.len() != 8 && constant_iv.len() != 16 {
            return Err(Error::invalid_input(
                "SeigEntry constant_iv must be 8 or 16 bytes",
            ));
        }
    } else if entry.constant_iv.is_some() {
        return Err(Error::invalid_input(
            "SeigEntry constant_iv must be absent when per-sample IV is used",
        ));
    }
    Ok(())
}

/// `sgpd` の 1 エントリー
///
/// `grouping_type` が `seig` の場合は [`SgpdEntry::Seig`] にし、それ以外は version 1 の
/// `default_length` / `description_length` で切り出した生バイトを [`SgpdEntry::Unknown`]
/// として保持する。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SgpdEntry {
    /// `seig` サンプルグループのエントリー
    Seig(SeigEntry),

    /// `seig` 以外のサンプルグループのエントリー
    ///
    /// 意味の解釈はせず、生バイトのまま保持する。
    Unknown(Vec<u8>),
}

/// [ISO/IEC 14496-12] SampleGroupDescriptionBox class
///
/// `grouping_type` ごとのサンプルグループのエントリーを保持する。
///
/// # 対応バージョン
///
/// version 0 と 1 に対応する。version 0 は `default_length` を持たず、
/// `grouping_type` が `seig` の場合だけエントリー長を決められるため、それ以外は
/// [`crate::ErrorKind::Unsupported`] を返す。
/// version 1 は `default_length` を持ち、`default_length == 0` の場合は各エントリーの
/// 直前に 32 ビットの `description_length` が入る。
/// version 2 は `default_group_description_index` を持つが、本実装では
/// [`crate::ErrorKind::Unsupported`] として拒否する。
///
/// # エンコード時のエラー
///
/// version 1 で `default_length` が 0 以外の場合、各エントリーのエンコード結果の長さは
/// `default_length` と一致しなければならず、一致しない場合は
/// [`crate::ErrorKind::InvalidInput`] を返す。`seig` エントリーは定義済みフィールドだけを
/// 書き出すため、デコード時に読み飛ばした将来の拡張バイトは保持しない。
///
/// `grouping_type` と [`SgpdEntry`] の variant も検査する。`grouping_type` が `seig` の
/// 場合は [`SgpdEntry::Seig`] だけを許可し、それ以外の場合は [`SgpdEntry::Unknown`] だけを
/// 許可する。不一致は [`crate::ErrorKind::InvalidInput`] を返す。デコードは
/// `grouping_type` だけで variant を決めるため、不一致のまま書き出すとエンコードと
/// デコードの往復契約が壊れるためである。
///
/// # エントリー数の上限
///
/// version 1 かつ `grouping_type` が `seig` 以外の場合、固定長・可変長のどちらでも
/// 全エントリーの合計を [`SgpdBox::MAX_UNKNOWN_ENTRIES`] (65,535 件) までに制限する。
/// 上限を超える入力は decode で [`crate::ErrorKind::InvalidData`]、encode で
/// [`crate::ErrorKind::InvalidInput`] を返す。version 1 の `seig` と version 0 の `seig`
/// には適用しない。
///
/// この上限は ISO/IEC 14496-12:2022 8.9.4 の、フラグメント利用時に `stbl` 内で同じ
/// トラック・同じ種別に定義できる数 (65,536 未満) を目安にした本ライブラリ独自の制限であり、
/// 規格がすべての `sgpd` に課す上限ではない。`traf` 内の `sgpd` にも適用するため、
/// 従来読めていた入力も上限を超える場合は拒否する。
///
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 8.9.3 および 8.9.4 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SgpdBox {
    /// FullBox バージョン (0 または 1)
    pub version: u8,

    /// サンプルグループの種類を表す 4CC
    pub grouping_type: [u8; 4],

    /// version 1 の既定エントリー長
    ///
    /// 0 の場合は各エントリーの直前に `description_length` が入る。
    /// version 0 では存在しない。
    pub default_length: Option<u32>,

    /// サンプルグループのエントリー
    pub entries: Vec<SgpdEntry>,
}

impl SgpdBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"sgpd");

    /// version 1 の `seig` 以外の `sgpd` 1 個が保持できるエントリー数の上限
    ///
    /// 固定長・可変長のどちらでも、全エントリーの合計で判定する。version 1 かつ
    /// `grouping_type` が `seig` 以外の [`SgpdBox`] だけに適用し、`seig` の version 0 / 1
    /// には適用しない。
    ///
    /// ISO/IEC 14496-12:2022 8.9.4 の、フラグメント利用時に `stbl` 内で同じトラック・同じ
    /// 種別に定義できる数 (65,536 未満) を目安にした本ライブラリ独自の制限であり、
    /// 規格がすべての `sgpd` に課す上限ではない。`traf` 内の `sgpd` にも適用するため、
    /// 従来読めていた入力も上限を超える場合は拒否する。
    ///
    /// 上限を超える入力は decode で [`crate::ErrorKind::InvalidData`]、encode で
    /// [`crate::ErrorKind::InvalidInput`] を返す。節番号は将来の改訂で変わる可能性がある。
    pub const MAX_UNKNOWN_ENTRIES: usize = 65_535;
}

impl Encode for SgpdBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        if self.version > 1 {
            return Err(Error::unsupported(format!(
                "SgpdBox version {} is not supported",
                self.version
            )));
        }
        if self.version == 0 && self.grouping_type != SEIG_GROUPING_TYPE {
            return Err(Error::unsupported(
                "SgpdBox version 0 only supports the 'seig' grouping type",
            ));
        }
        match (self.version, self.default_length) {
            (0, None) | (1, Some(_)) => {}
            (0, Some(_)) => {
                return Err(Error::invalid_input(
                    "SgpdBox version 0 must not have default_length",
                ));
            }
            (1, None) => {
                return Err(Error::invalid_input(
                    "SgpdBox version 1 requires default_length",
                ));
            }
            _ => {
                return Err(Error::unsupported(format!(
                    "SgpdBox version {} is not supported",
                    self.version
                )));
            }
        }

        // version 1 の `seig` 以外のエントリー数に上限を設ける。
        // `entry_sizes` の確保やエントリーごとの型検査・長さ計算より前に検査し、
        // 上限を超える入力を一時領域の確保や書き込みへ進めない
        if self.version == 1
            && self.grouping_type != SEIG_GROUPING_TYPE
            && self.entries.len() > Self::MAX_UNKNOWN_ENTRIES
        {
            return Err(Error::invalid_input(format!(
                "SgpdBox entry count {} for version 1 with a grouping type other than 'seig' exceeds limit {}",
                self.entries.len(),
                Self::MAX_UNKNOWN_ENTRIES
            )));
        }

        // `decode()` は `grouping_type` だけでエントリーの variant を決めるため、
        // 不一致のまま書き出すとエンコードとデコードの往復契約が壊れる。
        // この検査は version 0 / 1 の両方に適用する。version 0 は `grouping_type` が
        // `seig` に限られるため、`SgpdEntry::Unknown` はここで拒否される
        for entry in &self.entries {
            match entry {
                SgpdEntry::Seig(_) if self.grouping_type != SEIG_GROUPING_TYPE => {
                    return Err(Error::invalid_input(
                        "SgpdBox 'seig' entries require grouping_type 'seig'",
                    ));
                }
                SgpdEntry::Unknown(_) if self.grouping_type == SEIG_GROUPING_TYPE => {
                    return Err(Error::invalid_input(
                        "SgpdBox grouping_type 'seig' requires 'seig' entries",
                    ));
                }
                _ => {}
            }
        }

        // エントリーをいったん `Vec<Vec<u8>>` に展開せず、長さだけを先に求めて
        // `default_length` との整合を検査する。書き出しは各エントリーを直接 `buf` へ書く
        let mut entry_sizes = Vec::with_capacity(self.entries.len());
        for entry in &self.entries {
            match entry {
                SgpdEntry::Seig(seig_entry) => {
                    entry_sizes.push(seig_entry.encoded_size()?);
                }
                SgpdEntry::Unknown(bytes) => entry_sizes.push(bytes.len()),
            }
        }
        let fixed_entry_length =
            match (self.version, self.default_length) {
                (1, Some(0)) => None,
                (1, Some(length)) => Some(usize::try_from(length).map_err(|_| {
                    Error::invalid_input("SgpdBox default_length exceeds usize::MAX")
                })?),
                _ => None,
            };
        if let Some(fixed_entry_length) = fixed_entry_length {
            for size in &entry_sizes {
                if *size != fixed_entry_length {
                    return Err(Error::invalid_input(format!(
                        "SgpdBox entry length {size} does not match default_length {fixed_entry_length}",
                    )));
                }
            }
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += self.grouping_type.encode(&mut buf[offset..])?;
        if self.version == 1 {
            let default_length = self
                .default_length
                .expect("bug: SgpdBox version 1 requires default_length");
            offset += default_length.encode(&mut buf[offset..])?;
        }
        let entry_count = u32::try_from(self.entries.len())
            .map_err(|_| Error::invalid_input("SgpdBox entry count exceeds u32::MAX"))?;
        offset += entry_count.encode(&mut buf[offset..])?;
        for (entry, size) in self.entries.iter().zip(&entry_sizes) {
            if self.version == 1 && fixed_entry_length.is_none() {
                let description_length = u32::try_from(*size)
                    .map_err(|_| Error::invalid_input("SgpdBox entry length exceeds u32::MAX"))?;
                offset += description_length.encode(&mut buf[offset..])?;
            }
            match entry {
                SgpdEntry::Seig(seig_entry) => {
                    offset += seig_entry.encode_into(&mut buf[offset..])?;
                }
                SgpdEntry::Unknown(bytes) => {
                    // `Unknown` の生バイトはバッファの残量を検査せずに直接書いていたため、
                    // `encode_to_vec()` のバッファ拡張前に範囲外アクセスで panic していた。
                    // `Encode` 経由で `InsufficientBuffer` を返し、拡張後に書き直せるようにする
                    offset += bytes.as_slice().encode(&mut buf[offset..])?;
                }
            }
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for SgpdBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            let version = full_header.version;
            if version > 1 {
                return Err(Error::unsupported(format!(
                    "Unsupported SgpdBox version: {version}"
                )));
            }
            let grouping_type = <[u8; 4]>::decode_at(payload, &mut offset)?;
            if version == 0 && grouping_type != SEIG_GROUPING_TYPE {
                return Err(Error::unsupported(
                    "SgpdBox version 0 cannot determine entry lengths for a grouping type other than 'seig'",
                ));
            }
            let default_length = if version == 1 {
                Some(u32::decode_at(payload, &mut offset)?)
            } else {
                None
            };
            let entry_count = u32::decode_at(payload, &mut offset)?;
            let entry_count = usize::try_from(entry_count)
                .map_err(|_| Error::invalid_data("SgpdBox entry count exceeds usize::MAX"))?;

            // version 1 の `seig` 以外のエントリー数に上限を設ける。
            // 残量計算やエントリーの展開より前に検査し、宣言件数だけが大きい
            // 切り詰められた入力でも件数超過を先に報告する
            if version == 1
                && grouping_type != SEIG_GROUPING_TYPE
                && entry_count > Self::MAX_UNKNOWN_ENTRIES
            {
                return Err(Error::invalid_data(format!(
                    "SgpdBox entry count {entry_count} for version 1 with a grouping type other than 'seig' exceeds limit {}",
                    Self::MAX_UNKNOWN_ENTRIES
                )));
            }

            // 切り詰められた入力を InvalidData として返すため、エントリーを読む前に
            // 残りのペイロード長とエントリー数の整合性を検査する。
            // 入力サイズに比例しないメモリを確保しないよう、最小エントリー長も使う
            let fixed_entry_length = match default_length {
                Some(0) => None,
                Some(length) => Some(usize::try_from(length).map_err(|_| {
                    Error::invalid_data("SgpdBox default_length exceeds usize::MAX")
                })?),
                None => None,
            };
            if let Some(fixed_entry_length) = fixed_entry_length {
                if grouping_type == SEIG_GROUPING_TYPE && fixed_entry_length < SeigEntry::FIXED_SIZE
                {
                    return Err(Error::invalid_data(
                        "SgpdBox default_length is shorter than the 20-byte 'seig' fixed prefix",
                    ));
                }
                let required = entry_count
                    .checked_mul(fixed_entry_length)
                    .ok_or_else(|| Error::invalid_data("SgpdBox entry sizes overflow"))?;
                if payload.len().saturating_sub(offset) < required {
                    return Err(Error::invalid_data("SgpdBox entries are truncated"));
                }
            } else {
                // version 0 は `seig` のみ、version 1 の `default_length == 0` は
                // 各エントリーの前に 4 バイトの `description_length` が入る
                let minimum_entry_length = if version == 0 {
                    SeigEntry::FIXED_SIZE
                } else {
                    4
                };
                let required = entry_count
                    .checked_mul(minimum_entry_length)
                    .ok_or_else(|| Error::invalid_data("SgpdBox entry sizes overflow"))?;
                if payload.len().saturating_sub(offset) < required {
                    return Err(Error::invalid_data("SgpdBox entries are truncated"));
                }
            }

            let mut entries = Vec::new();
            for _ in 0..entry_count {
                let (entry_payload, entry_length) = if let Some(fixed_entry_length) =
                    fixed_entry_length
                {
                    let end = offset
                        .checked_add(fixed_entry_length)
                        .ok_or_else(|| Error::invalid_data("SgpdBox entry length overflow"))?;
                    if end > payload.len() {
                        return Err(Error::invalid_data("SgpdBox entries are truncated"));
                    }
                    (&payload[offset..end], fixed_entry_length)
                } else if version == 1 {
                    let description_length = usize::try_from(u32::decode_at(payload, &mut offset)?)
                        .map_err(|_| {
                            Error::invalid_data("SgpdBox description_length exceeds usize::MAX")
                        })?;
                    let end = offset
                        .checked_add(description_length)
                        .ok_or_else(|| Error::invalid_data("SgpdBox entry length overflow"))?;
                    if end > payload.len() {
                        return Err(Error::invalid_data("SgpdBox entries are truncated"));
                    }
                    (&payload[offset..end], description_length)
                } else {
                    // version 0 は `seig` のみなので、エントリー自身が長さを持つ
                    let (seig_entry, consumed) = SeigEntry::decode(&payload[offset..])?;
                    offset += consumed;
                    entries.push(SgpdEntry::Seig(seig_entry));
                    continue;
                };

                if grouping_type == SEIG_GROUPING_TYPE {
                    let (seig_entry, _) = SeigEntry::decode(entry_payload)?;
                    entries.push(SgpdEntry::Seig(seig_entry));
                } else {
                    entries.push(SgpdEntry::Unknown(entry_payload.to_vec()));
                }
                offset += entry_length;
            }
            if offset != payload.len() {
                return Err(Error::invalid_data("SgpdBox has trailing bytes"));
            }

            Ok((
                Self {
                    version,
                    grouping_type,
                    default_length,
                    entries,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for SgpdBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for SgpdBox {
    fn full_box_version(&self) -> u8 {
        self.version
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// [ISO/IEC 14496-12] SampleToGroupBox class の 1 エントリー
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SbgpEntry {
    /// このエントリーが適用される連続サンプル数
    pub sample_count: u32,

    /// `sgpd` のエントリー番号
    ///
    /// `0` はグループに属さないことを表す。`1..=0x10000` は track-level の `sgpd`、
    /// `0x10001` 以上は fragment-local の `sgpd` の 1 始まりエントリー番号
    /// (`index - 0x10000`) を表す (ISO/IEC 14496-12:2022 8.9.4)。
    pub group_description_index: u32,
}

impl Encode for SbgpEntry {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let mut offset = self.sample_count.encode(buf)?;
        offset += self.group_description_index.encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for SbgpEntry {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;
        let sample_count = u32::decode_at(buf, &mut offset)?;
        let group_description_index = u32::decode_at(buf, &mut offset)?;
        Ok((
            Self {
                sample_count,
                group_description_index,
            },
            offset,
        ))
    }
}

/// [ISO/IEC 14496-12] SampleToGroupBox class
///
/// 連続するサンプルと、`sgpd` に格納されたサンプルグループのエントリー番号との
/// 対応を保持する。
///
/// # 対応バージョン
///
/// version 0 と 1 に対応する。version 1 は `grouping_type_parameter` を持つ。
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 8.9.2 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SbgpBox {
    /// FullBox バージョン (0 または 1)
    pub version: u8,

    /// サンプルグループの種類を表す 4CC
    pub grouping_type: [u8; 4],

    /// version 1 の `grouping_type_parameter`
    ///
    /// version 0 では存在しない。
    pub grouping_type_parameter: Option<u32>,

    /// サンプルとグループの対応
    pub entries: Vec<SbgpEntry>,
}

impl SbgpBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"sbgp");
}

impl Encode for SbgpBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        match (self.version, self.grouping_type_parameter) {
            (0, None) | (1, Some(_)) => {}
            (0, Some(_)) => {
                return Err(Error::invalid_input(
                    "SbgpBox version 0 must not have grouping_type_parameter",
                ));
            }
            (1, None) => {
                return Err(Error::invalid_input(
                    "SbgpBox version 1 requires grouping_type_parameter",
                ));
            }
            _ => {
                return Err(Error::invalid_input(format!(
                    "SbgpBox version must be 0 or 1, got {}",
                    self.version
                )));
            }
        }
        let entry_count = u32::try_from(self.entries.len())
            .map_err(|_| Error::invalid_input("SbgpBox entry count exceeds u32::MAX"))?;

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += self.grouping_type.encode(&mut buf[offset..])?;
        if self.version == 1 {
            let grouping_type_parameter = self
                .grouping_type_parameter
                .expect("bug: SbgpBox version 1 requires grouping_type_parameter");
            offset += grouping_type_parameter.encode(&mut buf[offset..])?;
        }
        offset += entry_count.encode(&mut buf[offset..])?;
        for entry in &self.entries {
            offset += entry.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for SbgpBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            let version = full_header.version;
            if version > 1 {
                return Err(Error::invalid_data(format!(
                    "Unsupported SbgpBox version: {version}"
                )));
            }
            let grouping_type = <[u8; 4]>::decode_at(payload, &mut offset)?;
            let grouping_type_parameter = if version == 1 {
                Some(u32::decode_at(payload, &mut offset)?)
            } else {
                None
            };
            let entry_count = u32::decode_at(payload, &mut offset)?;
            let entry_count = usize::try_from(entry_count)
                .map_err(|_| Error::invalid_data("SbgpBox entry count exceeds usize::MAX"))?;
            // 切り詰められた入力を InvalidData として返し、入力サイズに比例しない
            // メモリを確保しないよう、エントリーを読む前に件数を検査する
            let required = entry_count
                .checked_mul(8)
                .ok_or_else(|| Error::invalid_data("SbgpBox entry sizes overflow"))?;
            if payload.len().saturating_sub(offset) < required {
                return Err(Error::invalid_data("SbgpBox entries are truncated"));
            }
            let mut entries = Vec::new();
            for _ in 0..entry_count {
                entries.push(SbgpEntry::decode_at(payload, &mut offset)?);
            }
            if offset != payload.len() {
                return Err(Error::invalid_data("SbgpBox has trailing bytes"));
            }

            Ok((
                Self {
                    version,
                    grouping_type,
                    grouping_type_parameter,
                    entries,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for SbgpBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for SbgpBox {
    fn full_box_version(&self) -> u8 {
        self.version
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// [ISO/IEC 14496-12] SchemeInformationBox class
///
/// 保護スキーム固有の情報を保持するコンテナボックス。
/// CENC では `tenc` を子に持つ。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SchiBox {
    /// トラック暗号化の既定値を保持する `tenc` ボックス
    pub tenc_box: Option<TencBox>,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl SchiBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"schi");
}

impl Encode for SchiBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        if let Some(b) = &self.tenc_box {
            offset += b.encode(&mut buf[offset..])?;
        }
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for SchiBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let mut tenc_box = None;
            let mut unknown_boxes = Vec::new();
            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    TencBox::TYPE if tenc_box.is_none() => {
                        tenc_box = Some(TencBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    tenc_box,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for SchiBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(self.tenc_box.iter().map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [ISO/IEC 14496-12] ProtectionSchemeInfoBox class
///
/// 保護される前の形式と保護スキームの情報を保持するコンテナボックス。
///
/// # エラー条件
///
/// `schm` と `schi` は両方存在するか両方存在しないかでなければならない。
/// CENC 系 scheme では `schi.tenc` が必須で、`cens` / `cbcs` は version 1 のパターン暗号化
/// パラメーター、`cenc` / `cbc1` は version 0 でなければならない。
/// 保護ありの `cbcs` では `tenc.default_per_sample_iv_size` が 0 でなければならない。
/// `cbcs` で `tenc.default_constant_iv` が存在する場合は 16 バイトでなければならない
/// (ISO/IEC 23001-7:2023 10.4.1)。
/// これらに違反する場合、エンコードは [`crate::ErrorKind::InvalidInput`]、
/// デコードは [`crate::ErrorKind::InvalidData`] を返す。
///
/// なお、ここでの扱いは ISO/IEC 23001-7:2023 10.4.1 に基づくものであり、将来の改訂で
/// 変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SinfBox {
    /// 保護される前のサンプルエントリーの 4CC を保持する `frma`
    pub frma_box: FrmaBox,

    /// 保護スキームの種類を保持する `schm`
    ///
    /// `schi_box` と同時に存在するか、同時に存在しないかのどちらかでなければならない
    /// (ISO/IEC 14496-12 8.12.1.1 c)。
    pub schm_box: Option<SchmBox>,

    /// 保護スキーム固有の情報を保持する `schi`
    pub schi_box: Option<SchiBox>,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl SinfBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"sinf");

    /// 保護スキームと `schm` / `schi` / `tenc` の整合性を検査する
    fn check_scheme_consistency(&self) -> Result<()> {
        if self.schm_box.is_some() != self.schi_box.is_some() {
            return Err(Error::invalid_input(
                "SinfBox schm and schi must both be present or both be absent",
            ));
        }
        if let Some(schm) = &self.schm_box
            && is_cenc_scheme(schm.scheme_type)
        {
            let schi = self
                .schi_box
                .as_ref()
                .ok_or_else(|| Error::invalid_input("SinfBox CENC scheme requires a schi box"))?;
            let tenc = schi
                .tenc_box
                .as_ref()
                .ok_or_else(|| Error::invalid_input("SinfBox CENC scheme requires a tenc box"))?;
            check_tenc_for_scheme(schm.scheme_type, tenc)?;
        }
        Ok(())
    }

    /// CENC の保護サンプルエントリー用の情報が揃っているかを検査する
    ///
    /// `schm`、`schi`、`tenc` を必須とし、保護スキームが CENC 系であることを要求する。
    pub(crate) fn check_cenc_sample_entry(&self) -> Result<()> {
        let schm = self
            .schm_box
            .as_ref()
            .ok_or_else(|| Error::invalid_input("CENC sample entry requires a schm box"))?;
        if !is_cenc_scheme(schm.scheme_type) {
            return Err(Error::unsupported(format!(
                "CENC sample entry does not support scheme '{}'",
                BoxType::Normal(schm.scheme_type)
            )));
        }
        let schi = self
            .schi_box
            .as_ref()
            .ok_or_else(|| Error::invalid_input("CENC sample entry requires a schi box"))?;
        let tenc = schi
            .tenc_box
            .as_ref()
            .ok_or_else(|| Error::invalid_input("CENC sample entry requires a tenc box"))?;
        check_tenc_for_scheme(schm.scheme_type, tenc)
    }
}

impl Encode for SinfBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        self.check_scheme_consistency()?;

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.frma_box.encode(&mut buf[offset..])?;
        if let Some(b) = &self.schm_box {
            offset += b.encode(&mut buf[offset..])?;
        }
        if let Some(b) = &self.schi_box {
            offset += b.encode(&mut buf[offset..])?;
        }
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for SinfBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let mut frma_box = None;
            let mut schm_box = None;
            let mut schi_box = None;
            let mut unknown_boxes = Vec::new();
            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    FrmaBox::TYPE if frma_box.is_none() => {
                        frma_box = Some(FrmaBox::decode_at(payload, &mut offset)?);
                    }
                    SchmBox::TYPE if schm_box.is_none() => {
                        schm_box = Some(SchmBox::decode_at(payload, &mut offset)?);
                    }
                    SchiBox::TYPE if schi_box.is_none() => {
                        schi_box = Some(SchiBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            let sinf_box = Self {
                frma_box: check_mandatory_box(frma_box, "frma", "sinf")?,
                schm_box,
                schi_box,
                unknown_boxes,
            };
            if sinf_box.schm_box.is_some() != sinf_box.schi_box.is_some() {
                return Err(Error::invalid_data(
                    "SinfBox schm and schi must both be present or both be absent",
                ));
            }
            if let Some(schm) = &sinf_box.schm_box
                && is_cenc_scheme(schm.scheme_type)
            {
                let schi = sinf_box.schi_box.as_ref().ok_or_else(|| {
                    Error::invalid_data("SinfBox CENC scheme requires a schi box")
                })?;
                let tenc = schi.tenc_box.as_ref().ok_or_else(|| {
                    Error::invalid_data("SinfBox CENC scheme requires a tenc box")
                })?;
                if !tenc_pattern_matches_scheme(schm.scheme_type, tenc) {
                    return Err(Error::invalid_data(format!(
                        "tenc pattern encryption parameters do not match scheme '{}'",
                        BoxType::Normal(schm.scheme_type)
                    )));
                }
                // ISO/IEC 23001-7:2023 10.4.1 は `cbcs` で `default_per_sample_iv_size` を 0 とし、
                // constant IV を使うことを要求している
                if schm.scheme_type == *b"cbcs"
                    && tenc.default_is_protected == 1
                    && tenc.default_per_sample_iv_size != 0
                {
                    return Err(Error::invalid_data(
                        "TencBox default_per_sample_iv_size must be 0 for the protected 'cbcs' scheme",
                    ));
                }
                // ISO/IEC 23001-7:2023 10.4.1 は `cbcs` の `default_constant_IV_size` を 16 とすることを
                // 要求している
                if schm.scheme_type == *b"cbcs"
                    && let Some(constant_iv) = &tenc.default_constant_iv
                    && constant_iv.len() != 16
                {
                    return Err(Error::invalid_data(
                        "TencBox default_constant_iv must be 16 bytes for the 'cbcs' scheme",
                    ));
                }
            }

            Ok((sinf_box, header.external_size() + payload.len()))
        })
    }
}

impl BaseBox for SinfBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.frma_box).map(as_box_object))
                .chain(self.schm_box.iter().map(as_box_object))
                .chain(self.schi_box.iter().map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

#[cfg(all(test, not(miri)))]
// 4,096 件分の列を確保するため Miri では実行しない
mod tests {
    use alloc::vec::Vec;

    extern crate std;

    use super::{SencBox, SencSamples, Subsample};

    /// V = 0、サブサンプル暗号化フラグありの `senc` を組み立てる
    ///
    /// 通常ヘッダー 8 バイト、FullBox ヘッダー 4 バイト、`sample_count` 4 バイトの後に、
    /// 各サンプルの `subsample_count` と、指定件数のサブサンプルを並べる。
    fn build_senc_bytes(sample_count: usize, subsample_count: u16) -> Vec<u8> {
        let sample_bytes = 2 + 6 * usize::from(subsample_count);
        let payload_len = sample_count * sample_bytes;
        let size = u32::try_from(16 + payload_len).expect("テストの senc サイズは u32 に収まる");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&size.to_be_bytes());
        bytes.extend_from_slice(b"senc");
        // version 0, flags 0x000002 (サブサンプル暗号化)
        bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x02]);
        bytes.extend_from_slice(
            &u32::try_from(sample_count)
                .expect("テストのサンプル数は u32 に収まる")
                .to_be_bytes(),
        );
        for _ in 0..sample_count {
            bytes.extend_from_slice(&subsample_count.to_be_bytes());
            for _ in 0..subsample_count {
                bytes.extend_from_slice(&1u16.to_be_bytes());
                bytes.extend_from_slice(&2u32.to_be_bytes());
            }
        }
        bytes
    }

    /// デコード直後の `senc` の 3 列の容量が要素領域の 2 倍以下であること
    ///
    /// V = 0、サブサンプル暗号化フラグありで、N = 4,096 / 4,097 と全件 c = 0 / c = 1 の
    /// 4 通りを固定入力で確認する。3 列の要素領域は `2N + M × size_of::<Subsample>()`
    /// バイトであり、容量はその 2 倍以下である。空の列の容量は 0 である。
    #[test]
    fn decoded_senc_columns_reserve_at_most_double_element_bytes() {
        let subsample_size = core::mem::size_of::<Subsample>();
        for sample_count in [4_096usize, 4_097] {
            for subsample_count in [0u16, 1] {
                let bytes = build_senc_bytes(sample_count, subsample_count);
                let (decoded, size) = SencBox::decode_with_iv_size(&bytes, 0)
                    .expect("固定入力の senc のデコードに失敗した");
                assert_eq!(
                    size,
                    bytes.len(),
                    "デコードで消費したサイズが入力と一致しない"
                );
                assert!(
                    decoded.subsample_encryption,
                    "サブサンプル暗号化フラグが保持されていない"
                );
                let SencSamples::PerSample(samples) = &decoded.samples else {
                    panic!("V = 0 でフラグありの senc が PerSample になっていない");
                };
                let subsample_total = sample_count * usize::from(subsample_count);
                assert_eq!(samples.ivs.len(), 0, "V = 0 の IV 列が空でない");
                assert_eq!(
                    samples.subsample_counts.len(),
                    sample_count,
                    "件数列の長さが一致しない"
                );
                assert_eq!(
                    samples.subsamples.len(),
                    subsample_total,
                    "サブサンプル列の長さが一致しない"
                );
                // 各行の内容と順序を確認する
                for (iv, subsamples) in samples.iter() {
                    assert!(iv.is_empty(), "V = 0 の行に IV がある");
                    assert_eq!(
                        subsamples.len(),
                        usize::from(subsample_count),
                        "行のサブサンプル数が一致しない"
                    );
                    for subsample in subsamples {
                        assert_eq!(
                            subsample.bytes_of_clear_data, 1,
                            "clear バイト数が一致しない"
                        );
                        assert_eq!(
                            subsample.bytes_of_protected_data, 2,
                            "protected バイト数が一致しない"
                        );
                    }
                }
                // 空の列の容量は 0 である
                if subsample_total == 0 {
                    assert_eq!(
                        samples.subsamples.capacity(),
                        0,
                        "空のサブサンプル列の容量が 0 でない"
                    );
                }
                assert_eq!(samples.ivs.capacity(), 0, "空の IV 列の容量が 0 でない");
                let allocated_bytes = samples.ivs.capacity() * core::mem::size_of::<u8>()
                    + samples.subsample_counts.capacity() * core::mem::size_of::<u16>()
                    + samples.subsamples.capacity() * subsample_size;
                let element_bytes = 2 * sample_count + subsample_total * subsample_size;
                std::eprintln!(
                    "V = 0、N = {sample_count}、c = {subsample_count}: 要素領域 {element_bytes} バイト、容量合計 {allocated_bytes} バイト (IV 列 {}, 件数列 {}, サブサンプル列 {})",
                    samples.ivs.capacity(),
                    samples.subsample_counts.capacity(),
                    samples.subsamples.capacity()
                );
                assert!(
                    allocated_bytes <= element_bytes * 2,
                    "容量合計 {allocated_bytes} バイトが要素領域 {element_bytes} バイトの 2 倍を超える"
                );
            }
        }
    }
}
