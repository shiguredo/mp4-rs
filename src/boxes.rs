//! ボックス群
use alloc::{boxed::Box, format, vec::Vec};

use crate::{BaseBox, BoxHeader, BoxSize, BoxType, Decode, Encode, Error, Result};

pub use crate::box_validation::{validate_box, validate_top_level_boxes};
pub use crate::boxes_cenc::{
    FrmaBox, PsshBox, SaioBox, SaizBox, SampleEncryptionInfo, SbgpBox, SbgpEntry, SchiBox, SchmBox,
    SeigEntry, SencBox, SencSample, SencSampleList, SencSamples, SgpdBox, SgpdEntry, SinfBox,
    Subsample, TencBox,
};
pub use crate::boxes_fmp4::{
    MfhdBox, MfraBox, MfroBox, MoofBox, PrftBox, SidxBox, SidxReference, SsixBox, SsixRange,
    SsixSubsegment, StypBox, TfdtBox, TfhdBox, TfraBox, TfraEntry, TrafBox, TrunBox, TrunSample,
    TrunSampleColumns, TrunSamples,
};
pub use crate::boxes_moov_tree::{
    Co64Box, CslgBox, CttsBox, CttsEntry, DinfBox, DrefBox, EdtsBox, ElstBox, ElstEntry, EsdsBox,
    HdlrBox, MdhdBox, MdiaBox, MediaHeader, MehdBox, MinfBox, MoovBox, MvexBox, MvhdBox, NmhdBox,
    SdtpBox, SdtpSampleFlags, SmhdBox, StblBox, StcoBox, SthdBox, StscBox, StscEntry, StsdBox,
    StssBox, StszBox, SttsBox, SttsEntry, TkhdBox, TrakBox, TrexBox, UrlBox, VmhdBox,
};
pub use crate::boxes_sample_entry::{
    AudioSampleEntryFields, Av01Box, Av1cBox, Avc1Box, AvccBox, BoxRecord, DflaBox, DopsBox,
    EncaBox, EncvBox, FlacBox, FlacMetadataBlock, FontRecord, FtabBox, Hev1Box, Hvc1Box, HvccBox,
    HvccNalUintArray, Mp4aBox, OpusBox, SampleEntry, StppBox, StyleRecord, Tx3gBox,
    VisualSampleEntryFields, Vp08Box, Vp09Box, VpccBox, VttCBox, WvttBox,
};

pub(crate) fn with_box_type<F, T>(ty: BoxType, f: F) -> Result<T>
where
    F: FnOnce() -> Result<T>,
{
    f().map_err(|mut e| {
        if e.box_type.is_none() {
            // エラー発生時には、エラーの原因となった（最初の）ボックスの種別の情報をセットする
            e.box_type = Some(ty);
        }
        e
    })
}

#[track_caller]
pub(crate) fn check_mandatory_box<T>(
    maybe_box: Option<T>,
    expected: &str,
    parent: &str,
) -> Result<T> {
    // [NOTE]
    // ok_or_else() でも同じことができるが `Error::invalid_data()` をクロージャーで囲ってしまうと、
    // `check_mandatory_box()` 自体の `track_caller` 指定の意味がなくなってしまうので、あえて if-else で実装している
    if let Some(b) = maybe_box {
        Ok(b)
    } else {
        Err(Error::invalid_data(format!(
            "Missing mandatory '{expected}' box in '{parent}' box"
        )))
    }
}

/// ペイロードの解釈方法が不明なボックスを保持するための構造体
///
/// ペイロードは単なるバイト列として扱われる。
///
/// # NOTE
///
/// この構造体は、デコード時には可変長サイズ（[`BoxSize::VARIABLE_SIZE`]）のボックスを受理しない。
/// これは「0 埋めされた不正な入力を、可変長サイズのボックスとしてデコードしてしまう」という誤認識を防ぐための制約である。
///
/// そもそも可変長サイズのボックスはトップレベル以外では禁止されており、
/// また、トップレベルで使われる場合にも、実用上は mdat 以外で使われることはほぼないため、
/// この制約が実際に問題となることはないという想定である。
/// トップレベルの可変長サイズの未知ボックスを受理したい場合は [`UnknownBox::decode_top_level`] を使う。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UnknownBox {
    /// ボックス種別
    pub box_type: BoxType,

    /// ボックスサイズ
    ///
    /// [`BoxSize::VARIABLE_SIZE`] 以外の値は、その形式（[`BoxSize::U32`] / [`BoxSize::U64`]）と
    /// `box_type` から決まるヘッダーのバイト数に `payload` の長さを足した値と一致している必要がある。
    /// 一致しない場合（[`BoxSize::LARGE_VARIABLE_SIZE`] を含む）、
    /// [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    /// `payload` を変更した場合は、[`BoxSize::with_payload_size`] などでこの値を設定し直すこと。
    ///
    /// [`BoxSize::VARIABLE_SIZE`] は検査せず size=0 のまま書き出す。size=0 はボックスがファイルの末尾まで
    /// 続くことを表し、末尾以外に置くと、仕様どおりに読む読み手は後続のボックスまでペイロードとして読む。
    /// また、[`UnknownBox::decode`] は受理しない（受理するのは [`UnknownBox::decode_top_level`]）。
    /// このため、ファイル末尾のトップレベルのボックスに限って使うこと。
    ///
    /// `box_type` が `BoxType::Normal(*b"uuid")` の場合は、サイズによらず
    /// [`Encode::encode`] が [`crate::ErrorKind::InvalidInput`] を返す。
    pub box_size: BoxSize,

    /// ペイロード
    pub payload: Vec<u8>,
}

impl UnknownBox {
    /// トップレベルの未知ボックスをデコードする
    ///
    /// [`UnknownBox::decode`] と異なり、可変長サイズ（[`BoxSize::VARIABLE_SIZE`]）を受理する。
    /// 可変長サイズは ISO/IEC 14496-12 4.2 で「ボックスがファイルの最後まで拡張される」を意味し、
    /// ファイル末尾のトップレベルボックスに限り仕様上有効である。
    pub fn decode_top_level(buf: &[u8]) -> Result<(Self, usize)> {
        let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
        Ok((
            Self {
                box_type: header.box_type,
                box_size: header.box_size,
                payload: payload.to_vec(),
            },
            header.external_size() + payload.len(),
        ))
    }
}

impl Encode for UnknownBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new(self.box_type, self.box_size);

        // ISO/IEC 14496-12:2015 の 4.2 では、size はヘッダーを含むボックス全体のバイト数で、
        // 0 はボックスがファイルの末尾まで続くことを表す。
        // 宣言サイズがヘッダーとペイロードの長さの合計と食い違ったまま書き出すと、読み手がペイロードの範囲と
        // 後続のボックスの位置を誤るため、一致を検査する。
        // 検査は、バッファの長さによってエラー種別が変わらないよう、書き込む前に行う。
        // decode した結果をそのまま encode し直したときに同じ幅のヘッダーで書き戻せるよう、
        // 指定された形式（U32 / U64）は選び直さない。
        // `BoxSize::VARIABLE_SIZE` は、ファイル末尾のトップレベルにある可変長のボックスを decode した結果を同じ表現で
        // 書き戻せるよう、検査の対象外とし size=0 のまま書き出す。
        // `BoxSize::LARGE_VARIABLE_SIZE`（値は 0）は、ヘッダーとペイロードの長さの合計（`actual_size`）が
        // 常にヘッダー幅以上で 0 と一致しないため、専用の分岐を置かずにこの検査で拒否される。
        // ただし、`box_type` が `BoxType::Normal(*b"uuid")` の場合は、サイズ検査の後に呼ぶ
        // `BoxHeader::encode` が `InvalidInput` を返す（`BoxSize::VARIABLE_SIZE` はサイズ検査を飛ばす。
        // `BoxSize::LARGE_VARIABLE_SIZE` はサイズ検査で拒否される）。
        // なお、ここでの扱いは ISO/IEC 14496-12:2015 に基づくものであり、将来の改訂で変わる可能性がある。
        if self.box_size != BoxSize::VARIABLE_SIZE {
            let header_size = header.external_size() as u64;
            let actual_size = u64::try_from(self.payload.len())
                .ok()
                .and_then(|payload_len| payload_len.checked_add(header_size));
            if actual_size != Some(self.box_size.get()) {
                return Err(Error::invalid_input(format!(
                    "UnknownBox size mismatch: box_size={:?}, header_size={header_size}, payload_len={}",
                    self.box_size,
                    self.payload.len()
                )));
            }
        }

        let mut offset = header.encode(buf)?;
        offset += self.payload.encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for UnknownBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let (header, _) = BoxHeader::decode(buf)?;
        if header.box_size == BoxSize::VARIABLE_SIZE {
            return Err(Error::invalid_data("UnknownBox does not accept size=0"));
        }
        Self::decode_top_level(buf)
    }
}

impl BaseBox for UnknownBox {
    fn box_type(&self) -> BoxType {
        self.box_type
    }

    fn is_unknown_box(&self) -> bool {
        true
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [`FtypBox`] と [`StypBox`] で使われるブランド定義
///
/// ブランドは、対象のファイルやメディアセグメントを読み込んで処理する際に必要となる要件（登場する可能性があるボックス群やハンドリングすべきフラグなど）を指定する。
/// [`FtypBox`] はファイル全体のブランドを、[`StypBox`] はメディアセグメントのブランドを示す。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Brand([u8; 4]);

impl Brand {
    /// [ISO/IEC 14496-12] `isom` ブランド
    pub const ISOM: Self = Self::new(*b"isom");

    /// [ISO/IEC 14496-12] `avc1` ブランド
    pub const AVC1: Self = Self::new(*b"avc1");

    /// [ISO/IEC 14496-15] `hev1` ブランド
    pub const HEV1: Self = Self::new(*b"hev1");

    /// [ISO/IEC 14496-15] `hvc1` ブランド
    pub const HVC1: Self = Self::new(*b"hvc1");

    /// [ISO/IEC 14496-12] `iso2` ブランド
    pub const ISO2: Self = Self::new(*b"iso2");

    /// [ISO/IEC 14496-12] `mp71` ブランド
    pub const MP71: Self = Self::new(*b"mp71");

    /// [ISO/IEC 14496-12] `iso3` ブランド
    pub const ISO3: Self = Self::new(*b"iso3");

    /// [ISO/IEC 14496-12] `iso4` ブランド
    pub const ISO4: Self = Self::new(*b"iso4");

    /// [ISO/IEC 14496-12] `iso5` ブランド
    pub const ISO5: Self = Self::new(*b"iso5");

    /// [ISO/IEC 14496-12] `iso6` ブランド
    pub const ISO6: Self = Self::new(*b"iso6");

    /// [ISO/IEC 14496-12] `iso7` ブランド
    pub const ISO7: Self = Self::new(*b"iso7");

    /// [ISO/IEC 14496-12] `iso8` ブランド
    pub const ISO8: Self = Self::new(*b"iso8");

    /// [ISO/IEC 14496-12] `iso9` ブランド
    pub const ISO9: Self = Self::new(*b"iso9");

    /// [ISO/IEC 14496-12] `isoa` ブランド
    pub const ISOA: Self = Self::new(*b"isoa");

    /// [ISO/IEC 14496-12] `isob` ブランド
    pub const ISOB: Self = Self::new(*b"isob");

    /// [ISO/IEC 14496-12] `relo` ブランド
    pub const RELO: Self = Self::new(*b"relo");

    /// [ISO/IEC 14496-14] `mp41` ブランド
    pub const MP41: Self = Self::new(*b"mp41");

    /// [ISO/IEC 23000-19] `cmfc` ブランド
    ///
    /// CMAF Track File の構造ブランドであり、[`FtypBox`] の `major_brand` と
    /// [`FtypBox`] / [`StypBox`] の `compatible_brands` で使う。
    ///
    /// 根拠は ISO/IEC 23000-19:2024 7.6 である。
    /// なお、このブランドの定義と配置は ISO/IEC 23000-19:2024 に基づくものであり、
    /// 将来の改訂で変わる可能性がある。
    pub const CMFC: Self = Self::new(*b"cmfc");

    /// [ISO/IEC 23000-19] `cmfs` ブランド
    ///
    /// CMAF Segment を示すブランドであり、[`StypBox`] の `major_brand` で使う。
    ///
    /// 根拠は ISO/IEC 23000-19:2024/Amd 2:2026 の Table 1 で、この表では `cmfs` を
    /// SegmentTypeBox 用のブランドとして扱っている。
    /// なお、このブランドの定義と配置は ISO/IEC 23000-19:2024/Amd 2:2026 に基づくものであり、
    /// 将来の改訂で変わる可能性がある。
    pub const CMFS: Self = Self::new(*b"cmfs");

    /// [<https://aomediacodec.github.io/av1-isobmff/>] `av01` ブランド
    pub const AV01: Self = Self::new(*b"av01");

    /// バイト列を渡して、対応するブランドを作成する
    pub const fn new(brand: [u8; 4]) -> Self {
        Self(brand)
    }

    /// このブランドを表すバイト列を取得する
    pub const fn get(self) -> [u8; 4] {
        self.0
    }
}

impl core::fmt::Debug for Brand {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if let Ok(s) = core::str::from_utf8(&self.0) {
            f.debug_tuple("Brand").field(&s).finish()
        } else {
            f.debug_tuple("Brand").field(&self.0).finish()
        }
    }
}

impl Encode for Brand {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        self.0.encode(buf)
    }
}

impl Decode for Brand {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let (bytes, offset) = <[u8; 4]>::decode(buf)?;
        Ok((Self(bytes), offset))
    }
}

/// [ISO/IEC 14496-12] FileTypeBox class
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FtypBox {
    /// このファイルの主要な準拠仕様を示すブランド
    pub major_brand: Brand,

    /// `major_brand` のマイナーバージョン
    pub minor_version: u32,

    /// このファイルが同時に満たすブランド群（`major_brand` を含めた列挙）
    pub compatible_brands: Vec<Brand>,
}

impl FtypBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"ftyp");
}

impl Encode for FtypBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.major_brand.encode(&mut buf[offset..])?;
        offset += self.minor_version.encode(&mut buf[offset..])?;
        for brand in &self.compatible_brands {
            offset += brand.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for FtypBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let major_brand = Brand::decode_at(payload, &mut offset)?;
            let minor_version = u32::decode_at(payload, &mut offset)?;

            let mut compatible_brands = Vec::new();
            while offset < payload.len() {
                compatible_brands.push(Brand::decode_at(payload, &mut offset)?);
            }

            Ok((
                Self {
                    major_brand,
                    minor_version,
                    compatible_brands,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for FtypBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [`Mp4File`](crate::Mp4File) のトップレベルに位置するボックス群のデフォルト実装
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RootBox {
    /// `free` ボックス（空き領域埋め）
    Free(FreeBox),

    /// `mdat` ボックス（メディアデータ本体）
    Mdat(MdatBox),

    /// `moov` ボックス（movie メタデータ）
    Moov(MoovBox),

    /// `moof` ボックス（fMP4 のムービーフラグメント）
    Moof(MoofBox),

    /// `mfra` ボックス（fMP4 のランダムアクセスインデックス）
    Mfra(MfraBox),

    /// `sidx` ボックス（DASH などで使うセグメントインデックス）
    Sidx(SidxBox),

    /// 上記のいずれにも該当しない box_type だった場合の受け皿
    ///
    /// 既知のトップレベルボックス型（`free` / `mdat` / `moov` / `moof` / `mfra` / `sidx`）に
    /// 該当しない box を demux 時に保持する場合や、mux 時に任意の未知 box を組み込む場合に使う
    Unknown(UnknownBox),
}

impl RootBox {
    fn inner_box(&self) -> &dyn BaseBox {
        match self {
            RootBox::Free(b) => b,
            RootBox::Mdat(b) => b,
            RootBox::Moov(b) => b,
            RootBox::Moof(b) => b,
            RootBox::Mfra(b) => b,
            RootBox::Sidx(b) => b,
            RootBox::Unknown(b) => b,
        }
    }
}

impl Encode for RootBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        match self {
            RootBox::Free(b) => b.encode(buf),
            RootBox::Mdat(b) => b.encode(buf),
            RootBox::Moov(b) => b.encode(buf),
            RootBox::Moof(b) => b.encode(buf),
            RootBox::Mfra(b) => b.encode(buf),
            RootBox::Sidx(b) => b.encode(buf),
            RootBox::Unknown(b) => b.encode(buf),
        }
    }
}

impl Decode for RootBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let (header, _header_size) = BoxHeader::decode(buf)?;
        match header.box_type {
            FreeBox::TYPE => FreeBox::decode(buf).map(|(b, n)| (RootBox::Free(b), n)),
            MdatBox::TYPE => MdatBox::decode(buf).map(|(b, n)| (RootBox::Mdat(b), n)),
            MoovBox::TYPE => MoovBox::decode(buf).map(|(b, n)| (RootBox::Moov(b), n)),
            MoofBox::TYPE => MoofBox::decode(buf).map(|(b, n)| (RootBox::Moof(b), n)),
            MfraBox::TYPE => MfraBox::decode(buf).map(|(b, n)| (RootBox::Mfra(b), n)),
            SidxBox::TYPE => SidxBox::decode(buf).map(|(b, n)| (RootBox::Sidx(b), n)),
            _ => UnknownBox::decode_top_level(buf).map(|(b, n)| (RootBox::Unknown(b), n)),
        }
    }
}

impl BaseBox for RootBox {
    fn box_type(&self) -> BoxType {
        self.inner_box().box_type()
    }

    fn is_unknown_box(&self) -> bool {
        self.inner_box().is_unknown_box()
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        self.inner_box().children()
    }
}

/// [ISO/IEC 14496-12] FreeSpaceBox class
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FreeBox {
    /// この `free` ボックスのペイロード（内容は未指定のパディングとして扱われる）
    pub payload: Vec<u8>,
}

impl FreeBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"free");
}

impl Encode for FreeBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let box_size = BoxSize::with_payload_size(Self::TYPE, self.payload.len() as u64)?;
        let mut offset = BoxHeader::new(Self::TYPE, box_size).encode(buf)?;
        offset += self.payload.encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for FreeBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            Ok((
                Self {
                    payload: payload.to_vec(),
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for FreeBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [ISO/IEC 14496-12] MediaDataBox class
///
/// # NOTE
///
/// 可変長ペイロードを表現したい場合には、この構造体ではなく [`BoxHeader`] を直接使用する必要がある
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MdatBox {
    /// ペイロード
    pub payload: Vec<u8>,
}

impl MdatBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"mdat");
}

impl Encode for MdatBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let box_size = BoxSize::with_payload_size(Self::TYPE, self.payload.len() as u64)?;
        let mut offset = BoxHeader::new(Self::TYPE, box_size).encode(buf)?;
        offset += self.payload.encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for MdatBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            Ok((
                Self {
                    payload: payload.to_vec(),
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for MdatBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}
