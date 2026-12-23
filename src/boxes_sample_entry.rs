//! サンプルエントリー系のボックスをまとめたモジュール
//!
//! このモジュールは内部的なもので、構造体などの外部への提供は boxes モジュールを通して行う
use alloc::{boxed::Box, format, string::String, vec::Vec};
use core::num::NonZeroU16;

use crate::{
    BaseBox, BoxHeader, BoxType, Decode, Encode, Error, FixedPointNumber, FullBox, FullBoxFlags,
    FullBoxHeader, Result, Uint, Utf8String,
    basic_types::as_box_object,
    boxes::{EsdsBox, UnknownBox, check_mandatory_box, with_box_type},
    boxes_cenc::SinfBox,
};

/// [`StsdBox`][crate::boxes::StsdBox] に含まれるエントリー
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SampleEntry {
    /// H.264 (AVC) 用サンプルエントリー（`avc1`）
    Avc1(Avc1Box),

    /// H.265 (HEVC) 用サンプルエントリー（`hev1`。パラメータセットが in-band 前提）
    Hev1(Hev1Box),

    /// H.265 (HEVC) 用サンプルエントリー（`hvc1`。パラメータセットが out-of-band 前提）
    Hvc1(Hvc1Box),

    /// VP8 用サンプルエントリー（`vp08`）
    Vp08(Vp08Box),

    /// VP9 用サンプルエントリー（`vp09`）
    Vp09(Vp09Box),

    /// AV1 用サンプルエントリー（`av01`）
    Av01(Av01Box),

    /// Opus 音声用サンプルエントリー（`Opus`）
    Opus(OpusBox),

    /// MPEG-4 音声（主に AAC）用サンプルエントリー（`mp4a`）
    Mp4a(Mp4aBox),

    /// FLAC 音声用サンプルエントリー（`fLaC`）
    Flac(FlacBox),

    /// XML 字幕（TTML / IMSC 等）用サンプルエントリー（`stpp`）
    Stpp(StppBox),

    /// WebVTT 字幕用サンプルエントリー（`wvtt`）
    Wvtt(WvttBox),

    /// 3GPP タイムドテキスト用サンプルエントリー（`tx3g`）
    Tx3g(Tx3gBox),

    /// CENC で保護された映像サンプルエントリー（`encv`）
    Encv(EncvBox),

    /// CENC で保護された音声サンプルエントリー（`enca`）
    Enca(EncaBox),

    /// 上記のいずれにも該当しない box_type だった場合の受け皿
    ///
    /// demux 時に未知の box_type が出現した場合の保持先、および
    /// mux 時に任意の未知サンプルエントリーを組み込む場合に使う
    Unknown(UnknownBox),
}

impl SampleEntry {
    /// チャンネル数を取得する
    ///
    /// 音声の場合はチャンネル数、映像の場合は None を返す
    pub fn audio_channel_count(&self) -> Option<u8> {
        match self {
            Self::Opus(b) => Some(b.audio.channelcount as u8),
            Self::Mp4a(b) => Some(b.audio.channelcount as u8),
            Self::Flac(b) => Some(b.audio.channelcount as u8),
            Self::Enca(b) => Some(b.audio.channelcount as u8),
            _ => None,
        }
    }

    /// サンプリングレートを取得する
    ///
    /// 音声の場合はサンプリングレート、映像の場合は None を返す
    ///
    /// # NOTE
    ///
    /// このメソッドはサンプリングレートの整数部分のみを返し、小数部分は切り捨てられる。
    /// ただし通常は、MP4 ファイルでは音声のサンプリングレートは常に整数値（例: 44100 Hz, 48000 Hz）であり、
    /// 小数部分が 0 以外の値を持つことはないため、問題ないと想定している。
    ///
    /// なお音声コーデックによっては u16 の範囲を超えるサンプリングレートが使用される場合もある。
    /// その可能性がある場合は、このメソッドではなく、コーデック固有の方法で実際のサンプリングレートを取得すること。
    pub fn audio_sample_rate(&self) -> Option<u16> {
        match self {
            Self::Opus(b) => Some(b.audio.samplerate.integer),
            Self::Mp4a(b) => Some(b.audio.samplerate.integer),
            Self::Flac(b) => Some(b.audio.samplerate.integer),
            Self::Enca(b) => Some(b.audio.samplerate.integer),
            _ => None,
        }
    }

    /// サンプルサイズ（ビット深度）を取得する
    ///
    /// 音声の場合はサンプルサイズ、映像の場合は None を返す
    pub fn audio_sample_size(&self) -> Option<u16> {
        match self {
            Self::Opus(b) => Some(b.audio.samplesize),
            Self::Mp4a(b) => Some(b.audio.samplesize),
            Self::Flac(b) => Some(b.audio.samplesize),
            Self::Enca(b) => Some(b.audio.samplesize),
            _ => None,
        }
    }

    /// 解像度を取得する
    ///
    /// 映像の場合は (幅, 高さ)、音声の場合は None を返す
    pub fn video_resolution(&self) -> Option<(u16, u16)> {
        match self {
            Self::Avc1(b) => Some((b.visual.width, b.visual.height)),
            Self::Hev1(b) => Some((b.visual.width, b.visual.height)),
            Self::Hvc1(b) => Some((b.visual.width, b.visual.height)),
            Self::Vp08(b) => Some((b.visual.width, b.visual.height)),
            Self::Vp09(b) => Some((b.visual.width, b.visual.height)),
            Self::Av01(b) => Some((b.visual.width, b.visual.height)),
            Self::Encv(b) => Some((b.visual.width, b.visual.height)),
            _ => None,
        }
    }

    fn inner_box(&self) -> &dyn BaseBox {
        match self {
            Self::Avc1(b) => b,
            Self::Hev1(b) => b,
            Self::Hvc1(b) => b,
            Self::Vp08(b) => b,
            Self::Vp09(b) => b,
            Self::Av01(b) => b,
            Self::Opus(b) => b,
            Self::Mp4a(b) => b,
            Self::Flac(b) => b,
            Self::Stpp(b) => b,
            Self::Wvtt(b) => b,
            Self::Tx3g(b) => b,
            Self::Encv(b) => b,
            Self::Enca(b) => b,
            Self::Unknown(b) => b,
        }
    }
}

impl Encode for SampleEntry {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        match self {
            Self::Avc1(b) => b.encode(buf),
            Self::Hev1(b) => b.encode(buf),
            Self::Hvc1(b) => b.encode(buf),
            Self::Vp08(b) => b.encode(buf),
            Self::Vp09(b) => b.encode(buf),
            Self::Av01(b) => b.encode(buf),
            Self::Opus(b) => b.encode(buf),
            Self::Mp4a(b) => b.encode(buf),
            Self::Flac(b) => b.encode(buf),
            Self::Stpp(b) => b.encode(buf),
            Self::Wvtt(b) => b.encode(buf),
            Self::Tx3g(b) => b.encode(buf),
            Self::Encv(b) => b.encode(buf),
            Self::Enca(b) => b.encode(buf),
            Self::Unknown(b) => b.encode(buf),
        }
    }
}

impl Decode for SampleEntry {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let (header, _) = BoxHeader::decode(buf)?;
        match header.box_type {
            Avc1Box::TYPE => Avc1Box::decode(buf).map(|(b, n)| (Self::Avc1(b), n)),
            Hev1Box::TYPE => Hev1Box::decode(buf).map(|(b, n)| (Self::Hev1(b), n)),
            Hvc1Box::TYPE => Hvc1Box::decode(buf).map(|(b, n)| (Self::Hvc1(b), n)),
            Vp08Box::TYPE => Vp08Box::decode(buf).map(|(b, n)| (Self::Vp08(b), n)),
            Vp09Box::TYPE => Vp09Box::decode(buf).map(|(b, n)| (Self::Vp09(b), n)),
            Av01Box::TYPE => Av01Box::decode(buf).map(|(b, n)| (Self::Av01(b), n)),
            OpusBox::TYPE => OpusBox::decode(buf).map(|(b, n)| (Self::Opus(b), n)),
            Mp4aBox::TYPE => Mp4aBox::decode(buf).map(|(b, n)| (Self::Mp4a(b), n)),
            FlacBox::TYPE => FlacBox::decode(buf).map(|(b, n)| (Self::Flac(b), n)),
            StppBox::TYPE => StppBox::decode(buf).map(|(b, n)| (Self::Stpp(b), n)),
            WvttBox::TYPE => WvttBox::decode(buf).map(|(b, n)| (Self::Wvtt(b), n)),
            Tx3gBox::TYPE => Tx3gBox::decode(buf).map(|(b, n)| (Self::Tx3g(b), n)),
            EncvBox::TYPE => EncvBox::decode(buf).map(|(b, n)| (Self::Encv(b), n)),
            EncaBox::TYPE => EncaBox::decode(buf).map(|(b, n)| (Self::Enca(b), n)),
            _ => UnknownBox::decode(buf).map(|(b, n)| (Self::Unknown(b), n)),
        }
    }
}

impl BaseBox for SampleEntry {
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

/// 映像系の [`SampleEntry`] に共通のフィールドをまとめた構造体
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VisualSampleEntryFields {
    /// データ参照インデックス（`dref` 内のエントリーを 1-based で指す）
    pub data_reference_index: NonZeroU16,

    /// 映像フレームの幅（ピクセル）
    pub width: u16,

    /// 映像フレームの高さ（ピクセル）
    pub height: u16,

    /// 水平解像度（dpi）
    pub horizresolution: FixedPointNumber<u16, u16>,

    /// 垂直解像度（dpi）
    pub vertresolution: FixedPointNumber<u16, u16>,

    /// 1 サンプルに含まれるフレーム数（通常は 1）
    pub frame_count: u16,

    /// コンプレッサー名（先頭 1 バイトが長さで残りが ASCII 文字列という Pascal 文字列形式）
    pub compressorname: [u8; 32],

    /// 色深度（ビット数。24 は透明無しのカラー画像を意味する）
    pub depth: u16,
}

impl VisualSampleEntryFields {
    /// [`VisualSampleEntryFields::data_reference_index`] のデフォルト値
    pub const DEFAULT_DATA_REFERENCE_INDEX: NonZeroU16 = NonZeroU16::MIN;

    /// [`VisualSampleEntryFields::horizresolution`] のデフォルト値 (72 dpi)
    pub const DEFAULT_HORIZRESOLUTION: FixedPointNumber<u16, u16> = FixedPointNumber::new(0x48, 0);

    /// [`VisualSampleEntryFields::vertresolution`] のデフォルト値 (72 dpi)
    pub const DEFAULT_VERTRESOLUTION: FixedPointNumber<u16, u16> = FixedPointNumber::new(0x48, 0);

    /// [`VisualSampleEntryFields::frame_count`] のデフォルト値 (1)
    pub const DEFAULT_FRAME_COUNT: u16 = 1;

    /// [`VisualSampleEntryFields::depth`] のデフォルト値 (images are in colour with no alpha)
    pub const DEFAULT_DEPTH: u16 = 0x0018;

    /// 名前なしを表す [`VisualSampleEntryFields::compressorname`] の値
    pub const NULL_COMPRESSORNAME: [u8; 32] = [0; 32];
}

impl Encode for VisualSampleEntryFields {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let mut offset = 0;
        offset += [0u8; 6].encode(&mut buf[offset..])?;
        offset += self.data_reference_index.encode(&mut buf[offset..])?;
        offset += [0u8; 2 + 2 + 4 * 3].encode(&mut buf[offset..])?;
        offset += self.width.encode(&mut buf[offset..])?;
        offset += self.height.encode(&mut buf[offset..])?;
        offset += self.horizresolution.encode(&mut buf[offset..])?;
        offset += self.vertresolution.encode(&mut buf[offset..])?;
        offset += [0u8; 4].encode(&mut buf[offset..])?;
        offset += self.frame_count.encode(&mut buf[offset..])?;
        offset += self.compressorname.encode(&mut buf[offset..])?;
        offset += self.depth.encode(&mut buf[offset..])?;
        offset += (-1i16).encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for VisualSampleEntryFields {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;
        let _ = <[u8; 6]>::decode_at(buf, &mut offset)?;
        let data_reference_index = NonZeroU16::decode_at(buf, &mut offset)?;
        let _ = <[u8; 2 + 2 + 4 * 3]>::decode_at(buf, &mut offset)?;
        let width = u16::decode_at(buf, &mut offset)?;
        let height = u16::decode_at(buf, &mut offset)?;
        let horizresolution = FixedPointNumber::decode_at(buf, &mut offset)?;
        let vertresolution = FixedPointNumber::decode_at(buf, &mut offset)?;
        let _ = <[u8; 4]>::decode_at(buf, &mut offset)?;
        let frame_count = u16::decode_at(buf, &mut offset)?;
        let compressorname = <[u8; 32]>::decode_at(buf, &mut offset)?;
        let depth = u16::decode_at(buf, &mut offset)?;
        let _ = <[u8; 2]>::decode_at(buf, &mut offset)?;
        Ok((
            Self {
                data_reference_index,
                width,
                height,
                horizresolution,
                vertresolution,
                frame_count,
                compressorname,
                depth,
            },
            offset,
        ))
    }
}

/// [ISO/IEC 14496-15] AVCSampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Avc1Box {
    /// 映像系サンプルエントリー共通フィールド
    pub visual: VisualSampleEntryFields,

    /// H.264 デコーダー設定を保持する `avcC` ボックス
    pub avcc_box: AvccBox,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl Avc1Box {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"avc1");
}

impl Encode for Avc1Box {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.visual.encode(&mut buf[offset..])?;
        offset += self.avcc_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for Avc1Box {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let visual = VisualSampleEntryFields::decode_at(payload, &mut offset)?;

            let mut avcc_box = None;
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    AvccBox::TYPE if avcc_box.is_none() => {
                        avcc_box = Some(AvccBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    visual,
                    avcc_box: check_mandatory_box(avcc_box, "avcc", "avc1")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for Avc1Box {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.avcc_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [ISO/IEC 14496-15] AVCConfigurationBox class (親: [`Avc1Box`])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AvccBox {
    /// H.264 プロファイル識別子（`profile_idc`）
    pub avc_profile_indication: u8,

    /// プロファイル互換性フラグ（`constraint_set*_flag` のビット列）
    pub profile_compatibility: u8,

    /// H.264 レベル識別子（`level_idc`）
    pub avc_level_indication: u8,

    /// NAL ユニット長のバイト数から 1 を引いた値（0..=3。値 3 は 4 バイト長を表す）
    pub length_size_minus_one: Uint<u8, 2>,

    /// SPS (Sequence Parameter Set) NAL ユニットのバイト列（最大 31 個）
    pub sps_list: Vec<Vec<u8>>,

    /// PPS (Picture Parameter Set) NAL ユニットのバイト列（最大 255 個）
    pub pps_list: Vec<Vec<u8>>,

    /// クロマフォーマット (0..=3)。`avc_profile_indication` が
    /// 66 / 77 / 88 以外の場合のみ ISO/IEC 14496-15 仕様上は必須
    pub chroma_format: Option<Uint<u8, 2>>,

    /// 輝度のビット深度から 8 を引いた値。`chroma_format` と同じ条件で存在する
    pub bit_depth_luma_minus8: Option<Uint<u8, 3>>,

    /// 色差のビット深度から 8 を引いた値。`chroma_format` と同じ条件で存在する
    pub bit_depth_chroma_minus8: Option<Uint<u8, 3>>,

    /// SPS 拡張 NAL ユニットのバイト列（`chroma_format` と同じ条件で存在しうる）
    pub sps_ext_list: Vec<Vec<u8>>,
}

impl AvccBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"avcC");

    const CONFIGURATION_VERSION: u8 = 1;
}

impl Encode for AvccBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;

        offset += Self::CONFIGURATION_VERSION.encode(&mut buf[offset..])?;
        offset += self.avc_profile_indication.encode(&mut buf[offset..])?;
        offset += self.profile_compatibility.encode(&mut buf[offset..])?;
        offset += self.avc_level_indication.encode(&mut buf[offset..])?;
        offset += (0b1111_1100 | self.length_size_minus_one.get()).encode(&mut buf[offset..])?;

        // ISO/IEC 14496-15 の numOfSequenceParameterSets は unsigned int(5) のため最大 31。
        // PPS 側の numOfPictureParameterSets（unsigned int(8)、最大 255）と取り違えないこと。
        if self.sps_list.len() > 31 {
            return Err(Error::invalid_input("Too many SPSs (max 31)"));
        }
        let sps_count = self.sps_list.len() as u8;
        offset += (0b1110_0000 | sps_count).encode(&mut buf[offset..])?;
        for sps in &self.sps_list {
            let size =
                u16::try_from(sps.len()).map_err(|_| Error::invalid_input("Too long SPS"))?;
            offset += size.encode(&mut buf[offset..])?;
            offset += sps.encode(&mut buf[offset..])?;
        }

        // ISO/IEC 14496-15 の numOfPictureParameterSets は unsigned int(8) のため最大 255。
        // SPS 側の numOfSequenceParameterSets（unsigned int(5)、最大 31）と取り違えないこと。
        let pps_count = u8::try_from(self.pps_list.len())
            .map_err(|_| Error::invalid_input("Too many PPSs (max 255)"))?;
        offset += pps_count.encode(&mut buf[offset..])?;
        for pps in &self.pps_list {
            let size =
                u16::try_from(pps.len()).map_err(|_| Error::invalid_input("Too long PPS"))?;
            offset += size.encode(&mut buf[offset..])?;
            offset += pps.encode(&mut buf[offset..])?;
        }

        if !matches!(self.avc_profile_indication, 66 | 77 | 88) {
            let chroma_format = self.chroma_format.ok_or_else(|| {
                Error::invalid_input("Missing 'chroma_format' field in 'avcC' box")
            })?;
            let bit_depth_luma_minus8 = self.bit_depth_luma_minus8.ok_or_else(|| {
                Error::invalid_input("Missing 'bit_depth_luma_minus8' field in 'avcC' box")
            })?;
            let bit_depth_chroma_minus8 = self.bit_depth_chroma_minus8.ok_or_else(|| {
                Error::invalid_input("Missing 'bit_depth_chroma_minus8' field in 'avcC' box")
            })?;
            offset += (0b1111_1100 | chroma_format.get()).encode(&mut buf[offset..])?;
            offset += (0b1111_1000 | bit_depth_luma_minus8.get()).encode(&mut buf[offset..])?;
            offset += (0b1111_1000 | bit_depth_chroma_minus8.get()).encode(&mut buf[offset..])?;

            let sps_ext_count = u8::try_from(self.sps_ext_list.len())
                .map_err(|_| Error::invalid_input("Too many SPS EXTs"))?;
            offset += sps_ext_count.encode(&mut buf[offset..])?;
            for sps_ext in &self.sps_ext_list {
                let size = u16::try_from(sps_ext.len())
                    .map_err(|_| Error::invalid_input("Too long SPS EXT"))?;
                offset += size.encode(&mut buf[offset..])?;
                offset += sps_ext.encode(&mut buf[offset..])?;
            }
        }

        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for AvccBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let configuration_version = u8::decode_at(payload, &mut offset)?;
            if configuration_version != Self::CONFIGURATION_VERSION {
                return Err(Error::invalid_data(format!(
                    "Unsupported avcC configuration version: {configuration_version}"
                )));
            }

            let avc_profile_indication = u8::decode_at(payload, &mut offset)?;
            let profile_compatibility = u8::decode_at(payload, &mut offset)?;
            let avc_level_indication = u8::decode_at(payload, &mut offset)?;
            let length_size_minus_one = Uint::from_bits(u8::decode_at(payload, &mut offset)?);

            let sps_count =
                Uint::<u8, 5>::from_bits(u8::decode_at(payload, &mut offset)?).get() as usize;
            let mut sps_list = Vec::new();
            for _ in 0..sps_count {
                let size = u16::decode_at(payload, &mut offset)? as usize;
                if offset + size > payload.len() {
                    return Err(Error::invalid_data("SPS data exceeds payload boundary"));
                }
                let sps = payload[offset..offset + size].to_vec();
                offset += size;
                sps_list.push(sps);
            }

            let pps_count = u8::decode_at(payload, &mut offset)? as usize;
            let mut pps_list = Vec::new();
            for _ in 0..pps_count {
                let size = u16::decode_at(payload, &mut offset)? as usize;
                if offset + size > payload.len() {
                    return Err(Error::invalid_data("PPS data exceeds payload boundary"));
                }
                let pps = payload[offset..offset + size].to_vec();
                offset += size;
                pps_list.push(pps);
            }

            let mut chroma_format = None;
            let mut bit_depth_luma_minus8 = None;
            let mut bit_depth_chroma_minus8 = None;
            let mut sps_ext_list = Vec::new();

            // [NOTE]
            // ISO/IEC 14496-15 の仕様としては、プロファイルが 66 | 77 | 88 以外の場合には、
            // 以降のフィールドが必須扱いとなっている。
            // ただし、現実的にはその仕様を守っていないファイルが存在するため、
            // 「残りのペイロードのサイズが空の場合には、以降の処理をスキップする」というチェックを追加している。
            if !matches!(avc_profile_indication, 66 | 77 | 88) && offset < payload.len() {
                chroma_format = Some(Uint::from_bits(u8::decode_at(payload, &mut offset)?));
                bit_depth_luma_minus8 = Some(Uint::from_bits(u8::decode_at(payload, &mut offset)?));
                bit_depth_chroma_minus8 =
                    Some(Uint::from_bits(u8::decode_at(payload, &mut offset)?));

                let sps_ext_count = u8::decode_at(payload, &mut offset)? as usize;
                for _ in 0..sps_ext_count {
                    let size = u16::decode_at(payload, &mut offset)? as usize;
                    if offset + size > payload.len() {
                        return Err(Error::invalid_data("SPS EXT data exceeds payload boundary"));
                    }
                    let sps_ext = payload[offset..offset + size].to_vec();
                    offset += size;
                    sps_ext_list.push(sps_ext);
                }
            }

            Ok((
                Self {
                    avc_profile_indication,
                    profile_compatibility,
                    avc_level_indication,
                    length_size_minus_one,
                    sps_list,
                    pps_list,
                    chroma_format,
                    bit_depth_luma_minus8,
                    bit_depth_chroma_minus8,
                    sps_ext_list,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for AvccBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [ISO/IEC 14496-15] HEVCSampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
///
/// `hev1` はパラメータセット（VPS / SPS / PPS）がサンプル中に in-band で現れうる場合に使う
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Hev1Box {
    /// 映像系サンプルエントリー共通フィールド
    pub visual: VisualSampleEntryFields,

    /// H.265 デコーダー設定を保持する `hvcC` ボックス
    pub hvcc_box: HvccBox,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl Hev1Box {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"hev1");
}

impl Encode for Hev1Box {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        encode_hevc_sample_entry(
            buf,
            Self::TYPE,
            &self.visual,
            &self.hvcc_box,
            &self.unknown_boxes,
        )
    }
}

impl Decode for Hev1Box {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let (visual, hvcc_box, unknown_boxes, size) =
            decode_hevc_sample_entry(buf, Self::TYPE, "hev1")?;
        Ok((
            Self {
                visual,
                hvcc_box,
                unknown_boxes,
            },
            size,
        ))
    }
}

impl BaseBox for Hev1Box {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.hvcc_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [ISO/IEC 14496-15] HEVCSampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
///
/// `hvc1` はパラメータセット（VPS / SPS / PPS）が全て `hvcC` の out-of-band に格納される場合に使う
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Hvc1Box {
    /// 映像系サンプルエントリー共通フィールド
    pub visual: VisualSampleEntryFields,

    /// H.265 デコーダー設定を保持する `hvcC` ボックス
    pub hvcc_box: HvccBox,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl Hvc1Box {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"hvc1");
}

impl Encode for Hvc1Box {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        encode_hevc_sample_entry(
            buf,
            Self::TYPE,
            &self.visual,
            &self.hvcc_box,
            &self.unknown_boxes,
        )
    }
}

impl Decode for Hvc1Box {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let (visual, hvcc_box, unknown_boxes, size) =
            decode_hevc_sample_entry(buf, Self::TYPE, "hvc1")?;
        Ok((
            Self {
                visual,
                hvcc_box,
                unknown_boxes,
            },
            size,
        ))
    }
}

impl BaseBox for Hvc1Box {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.hvcc_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// HEVC サンプルエントリー（`hev1` / `hvc1`）のエンコード共通処理
///
/// ISO/IEC 14496-15 上、`hev1` と `hvc1` の内部構造は同一であるため、
/// ボックス種別だけを引数で受け取り、ヘッダ書き込みからサイズ確定までを一括で行う
fn encode_hevc_sample_entry(
    buf: &mut [u8],
    box_type: BoxType,
    visual: &VisualSampleEntryFields,
    hvcc_box: &HvccBox,
    unknown_boxes: &[UnknownBox],
) -> Result<usize> {
    let header = BoxHeader::new_variable_size(box_type);
    let mut offset = header.encode(buf)?;
    offset += visual.encode(&mut buf[offset..])?;
    offset += hvcc_box.encode(&mut buf[offset..])?;
    for b in unknown_boxes {
        offset += b.encode(&mut buf[offset..])?;
    }
    header.finalize_box_size(&mut buf[..offset])?;
    Ok(offset)
}

/// HEVC サンプルエントリー（`hev1` / `hvc1`）のデコード共通処理
///
/// `parent_name` は `check_mandatory_box` のエラーメッセージ用に呼び出し側が明示する
/// （`BoxType` から `&str` を導出する API がないため）
fn decode_hevc_sample_entry(
    buf: &[u8],
    expected_type: BoxType,
    parent_name: &str,
) -> Result<(VisualSampleEntryFields, HvccBox, Vec<UnknownBox>, usize)> {
    with_box_type(expected_type, || {
        let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
        header.box_type.expect(expected_type)?;

        let mut offset = 0;
        let visual = VisualSampleEntryFields::decode_at(payload, &mut offset)?;

        let mut hvcc_box = None;
        let mut unknown_boxes = Vec::new();

        while offset < payload.len() {
            let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
            match child_header.box_type {
                HvccBox::TYPE if hvcc_box.is_none() => {
                    hvcc_box = Some(HvccBox::decode_at(payload, &mut offset)?);
                }
                _ => {
                    unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                }
            }
        }

        Ok((
            visual,
            check_mandatory_box(hvcc_box, "hvcc", parent_name)?,
            unknown_boxes,
            header.external_size() + payload.len(),
        ))
    })
}

/// [`HvccBox`] 内の NAL ユニット配列を保持する構造体
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HvccNalUintArray {
    /// この配列が該当種別の NAL ユニットを網羅しているかを示すフラグ（1 ビット）
    pub array_completeness: Uint<u8, 1, 7>,

    /// この配列に含まれる NAL ユニットの `nal_unit_type`（6 ビット）
    pub nal_unit_type: Uint<u8, 6, 0>,

    /// NAL ユニット本体のバイト列
    pub nalus: Vec<Vec<u8>>,
}

/// [ISO/IEC 14496-15] HVCConfigurationBox class (親: [`Hev1Box`], [`Hvc1Box`])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HvccBox {
    /// `general_profile_space`（2 ビット）
    pub general_profile_space: Uint<u8, 2, 6>,

    /// `general_tier_flag`（1 ビット）
    pub general_tier_flag: Uint<u8, 1, 5>,

    /// `general_profile_idc`（5 ビット）
    pub general_profile_idc: Uint<u8, 5, 0>,

    /// `general_profile_compatibility_flags`（32 ビット）
    pub general_profile_compatibility_flags: u32,

    /// `general_constraint_indicator_flags`（48 ビット）
    pub general_constraint_indicator_flags: Uint<u64, 48>,

    /// `general_level_idc`
    pub general_level_idc: u8,

    /// `min_spatial_segmentation_idc`（12 ビット）
    pub min_spatial_segmentation_idc: Uint<u16, 12>,

    /// `parallelism_type`（2 ビット）
    pub parallelism_type: Uint<u8, 2>,

    /// `chroma_format_idc`（2 ビット）
    pub chroma_format_idc: Uint<u8, 2>,

    /// 輝度のビット深度から 8 を引いた値（3 ビット）
    pub bit_depth_luma_minus8: Uint<u8, 3>,

    /// 色差のビット深度から 8 を引いた値（3 ビット）
    pub bit_depth_chroma_minus8: Uint<u8, 3>,

    /// 平均フレームレート（256 秒あたりのフレーム数。0 は未指定）
    ///
    /// ISO/IEC 14496-15:2022 8.3.2.1.3 の `avgFrameRate`。値は 16 ビット raw
    /// 値であり、0 は平均フレームレートが未指定であることを表す
    pub avg_frame_rate: u16,

    /// フレームレートが定数かどうか（2 ビット。0 は定フレームレートとは限らない、1 は定フレームレート、2 は temporal layer ごとに定フレームレート、3 は予約）
    ///
    /// ISO/IEC 14496-15:2022 8.3.2.1.3 の `constantFrameRate`
    pub constant_frame_rate: Uint<u8, 2, 6>,

    /// 一時レイヤー数（3 ビット）
    pub num_temporal_layers: Uint<u8, 3, 3>,

    /// `temporal_id_nested` フラグ（1 ビット）
    pub temporal_id_nested: Uint<u8, 1, 2>,

    /// NAL ユニット長のバイト数から 1 を引いた値（2 ビット。値 3 は 4 バイト長を表す）
    pub length_size_minus_one: Uint<u8, 2, 0>,

    /// NAL ユニット種別ごとの配列（VPS / SPS / PPS など）
    ///
    /// 全配列の `nalus.len()` の合計は [`HvccBox::MAX_TOTAL_NALUS`] 以下である必要があり、
    /// 超える場合は encode が [`crate::ErrorKind::InvalidInput`] を返す。
    pub nalu_arrays: Vec<HvccNalUintArray>,
}

impl HvccBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"hvcC");

    /// `hvcC` 1 個が保持できる NAL ユニットの総数の上限
    ///
    /// VPS、SPS、PPS、prefix SEI、suffix SEI の 5 種類それぞれに 1 配列分を
    /// 確保できる値 (`5 × 65,535 = 327,675`) を目安にした本ライブラリの制限である。
    /// ISO/IEC 14496-15:2022 8.3.2.1.2〜8.3.2.1.3 が定める総数の上限でも、
    /// 配列数を 5 に制限するものでもない。
    ///
    /// 種類の重複や NAL ユニット本体の長さによらず、全配列の `nalus.len()` の
    /// 合計で判定する。従来は表現できた非空の入力も、上限を超える場合は
    /// decode と encode の両方で拒否する。
    ///
    /// 配列数 (`numOfArrays`、`u8` の最大 255)、配列ごとの NALU 数 (`numNalus`、
    /// `u16` の最大 65,535)、NALU 長 (`nalUnitLength`、`u16` の最大 65,535 バイト) の
    /// 制限は変えない。
    ///
    /// 上限を超える入力は decode で [`crate::ErrorKind::InvalidData`]、encode で
    /// [`crate::ErrorKind::InvalidInput`] を返す。この上限は本ライブラリ独自の制限であり、
    /// ISO/IEC 14496-15:2022 の将来の改訂で解釈が変わる可能性がある。
    pub const MAX_TOTAL_NALUS: usize = 5 * 65_535;

    const CONFIGURATION_VERSION: u8 = 1;
}

impl Encode for HvccBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        // 総数の上限を超える設定を書き出すと、その出力を decode で読めなくなる。
        // 書き込みを始める前に拒否し、自分で書いた設定が読めない状態を作らない
        let total_nalus = self.nalu_arrays.iter().fold(0usize, |total, array| {
            total.saturating_add(array.nalus.len())
        });
        if total_nalus > Self::MAX_TOTAL_NALUS {
            return Err(Error::invalid_input(format!(
                "total NAL unit count in hvcC exceeds limit {} (actual {total_nalus})",
                Self::MAX_TOTAL_NALUS
            )));
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += Self::CONFIGURATION_VERSION.encode(&mut buf[offset..])?;
        offset += (self.general_profile_space.to_bits()
            | self.general_tier_flag.to_bits()
            | self.general_profile_idc.to_bits())
        .encode(&mut buf[offset..])?;
        offset += self
            .general_profile_compatibility_flags
            .encode(&mut buf[offset..])?;
        offset += self.general_constraint_indicator_flags.get().to_be_bytes()[2..]
            .encode(&mut buf[offset..])?;
        offset += self.general_level_idc.encode(&mut buf[offset..])?;
        offset += (0b1111_0000_0000_0000 | self.min_spatial_segmentation_idc.to_bits())
            .encode(&mut buf[offset..])?;
        offset += (0b1111_1100 | self.parallelism_type.to_bits()).encode(&mut buf[offset..])?;
        offset += (0b1111_1100 | self.chroma_format_idc.to_bits()).encode(&mut buf[offset..])?;
        offset +=
            (0b1111_1000 | self.bit_depth_luma_minus8.to_bits()).encode(&mut buf[offset..])?;
        offset +=
            (0b1111_1000 | self.bit_depth_chroma_minus8.to_bits()).encode(&mut buf[offset..])?;
        offset += self.avg_frame_rate.encode(&mut buf[offset..])?;
        offset += (self.constant_frame_rate.to_bits()
            | self.num_temporal_layers.to_bits()
            | self.temporal_id_nested.to_bits()
            | self.length_size_minus_one.to_bits())
        .encode(&mut buf[offset..])?;
        offset += u8::try_from(self.nalu_arrays.len())
            .map_err(|_| {
                Error::invalid_input(format!("Too many NALU arrays: {}", self.nalu_arrays.len()))
            })?
            .encode(&mut buf[offset..])?;
        for nalu_array in &self.nalu_arrays {
            offset += (nalu_array.array_completeness.to_bits()
                | nalu_array.nal_unit_type.to_bits())
            .encode(&mut buf[offset..])?;
            offset += u16::try_from(nalu_array.nalus.len())
                .map_err(|_| {
                    Error::invalid_input(format!("Too many NALUs: {}", nalu_array.nalus.len()))
                })?
                .encode(&mut buf[offset..])?;
            for nalu in &nalu_array.nalus {
                offset += u16::try_from(nalu.len())
                    .map_err(|_| Error::invalid_input(format!("Too large NALU: {}", nalu.len())))?
                    .encode(&mut buf[offset..])?;
                offset += nalu.encode(&mut buf[offset..])?;
            }
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for HvccBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let configuration_version = u8::decode_at(payload, &mut offset)?;
            if configuration_version != Self::CONFIGURATION_VERSION {
                return Err(Error::invalid_data(format!(
                    "Unsupported hvcC version: {configuration_version}"
                )));
            }

            let b = u8::decode_at(payload, &mut offset)?;
            let general_profile_space = Uint::from_bits(b);
            let general_tier_flag = Uint::from_bits(b);
            let general_profile_idc = Uint::from_bits(b);

            let general_profile_compatibility_flags = u32::decode_at(payload, &mut offset)?;

            let mut buf_constraint = [0; 8];
            if offset + 6 > payload.len() {
                return Err(Error::invalid_data(
                    "general_constraint_indicator_flags exceeds payload boundary",
                ));
            }
            buf_constraint[2..].copy_from_slice(&payload[offset..offset + 6]);
            offset += 6;
            let general_constraint_indicator_flags =
                Uint::from_bits(u64::from_be_bytes(buf_constraint));

            let general_level_idc = u8::decode_at(payload, &mut offset)?;
            let min_spatial_segmentation_idc =
                Uint::from_bits(u16::decode_at(payload, &mut offset)?);
            let parallelism_type = Uint::from_bits(u8::decode_at(payload, &mut offset)?);
            let chroma_format_idc = Uint::from_bits(u8::decode_at(payload, &mut offset)?);
            let bit_depth_luma_minus8 = Uint::from_bits(u8::decode_at(payload, &mut offset)?);
            let bit_depth_chroma_minus8 = Uint::from_bits(u8::decode_at(payload, &mut offset)?);
            let avg_frame_rate = u16::decode_at(payload, &mut offset)?;

            let b = u8::decode_at(payload, &mut offset)?;
            let constant_frame_rate = Uint::from_bits(b);
            let num_temporal_layers = Uint::from_bits(b);
            let temporal_id_nested = Uint::from_bits(b);
            let length_size_minus_one = Uint::from_bits(b);

            let num_of_arrays = u8::decode_at(payload, &mut offset)?;
            let mut nalu_arrays = Vec::new();
            let mut total_nalus = 0usize;
            for _ in 0..num_of_arrays {
                let b = u8::decode_at(payload, &mut offset)?;
                let array_completeness = Uint::from_bits(b);
                let nal_unit_type = Uint::from_bits(b);

                let num_nalus = u16::decode_at(payload, &mut offset)?;
                // 総数の上限は、その配列の長さ欄や本体を読む前に検査する。
                // 上限を超える宣言をここで拒否すれば、長さ欄の有無にかかわらず
                // 総数超過として報告できる
                let next = total_nalus.saturating_add(usize::from(num_nalus));
                if next > Self::MAX_TOTAL_NALUS {
                    return Err(Error::invalid_data(format!(
                        "total NAL unit count in hvcC exceeds limit {} (count so far {next})",
                        Self::MAX_TOTAL_NALUS
                    )));
                }
                total_nalus = next;
                let mut nalus = Vec::new();
                for _ in 0..num_nalus {
                    let nal_unit_length = u16::decode_at(payload, &mut offset)? as usize;
                    if offset + nal_unit_length > payload.len() {
                        return Err(Error::invalid_data(
                            "NAL unit data exceeds payload boundary",
                        ));
                    }
                    let nal_unit = payload[offset..offset + nal_unit_length].to_vec();
                    offset += nal_unit_length;
                    nalus.push(nal_unit);
                }
                nalu_arrays.push(HvccNalUintArray {
                    array_completeness,
                    nal_unit_type,
                    nalus,
                });
            }

            Ok((
                Self {
                    general_profile_space,
                    general_tier_flag,
                    general_profile_idc,
                    general_profile_compatibility_flags,
                    general_constraint_indicator_flags,
                    general_level_idc,
                    min_spatial_segmentation_idc,
                    parallelism_type,
                    chroma_format_idc,
                    bit_depth_luma_minus8,
                    bit_depth_chroma_minus8,
                    avg_frame_rate,
                    constant_frame_rate,
                    num_temporal_layers,
                    temporal_id_nested,
                    length_size_minus_one,
                    nalu_arrays,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for HvccBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [<https://www.webmproject.org/vp9/mp4/>] VP8SampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Vp08Box {
    /// 映像系サンプルエントリー共通フィールド
    pub visual: VisualSampleEntryFields,

    /// VP コーデック設定を保持する `vpcC` ボックス
    pub vpcc_box: VpccBox,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl Vp08Box {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"vp08");
}

impl Encode for Vp08Box {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.visual.encode(&mut buf[offset..])?;
        offset += self.vpcc_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for Vp08Box {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let visual = VisualSampleEntryFields::decode_at(payload, &mut offset)?;

            let mut vpcc_box = None;
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    VpccBox::TYPE if vpcc_box.is_none() => {
                        vpcc_box = Some(VpccBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    visual,
                    vpcc_box: check_mandatory_box(vpcc_box, "vpcC", "vp08")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for Vp08Box {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.vpcc_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [<https://www.webmproject.org/vp9/mp4/>] VP9SampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Vp09Box {
    /// 映像系サンプルエントリー共通フィールド
    pub visual: VisualSampleEntryFields,

    /// VP コーデック設定を保持する `vpcC` ボックス
    pub vpcc_box: VpccBox,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl Vp09Box {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"vp09");
}

impl Encode for Vp09Box {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.visual.encode(&mut buf[offset..])?;
        offset += self.vpcc_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for Vp09Box {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let visual = VisualSampleEntryFields::decode_at(payload, &mut offset)?;

            let mut vpcc_box = None;
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    VpccBox::TYPE if vpcc_box.is_none() => {
                        vpcc_box = Some(VpccBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    visual,
                    vpcc_box: check_mandatory_box(vpcc_box, "vpcC", "vp09")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for Vp09Box {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.vpcc_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [<https://www.webmproject.org/vp9/mp4/>] VPCodecConfigurationBox class (親: [`Vp08Box`], [`Vp09Box`])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VpccBox {
    /// VP コーデックのプロファイル
    pub profile: u8,

    /// VP コーデックのレベル
    pub level: u8,

    /// ビット深度（4 ビット。8 / 10 / 12 のいずれか）
    pub bit_depth: Uint<u8, 4, 4>,

    /// クロマサブサンプリング（3 ビット）
    pub chroma_subsampling: Uint<u8, 3, 1>,

    /// 映像レンジフラグ（1 ビット。1 なら full-range、0 なら limited-range）
    pub video_full_range_flag: Uint<u8, 1>,

    /// 色域（ISO/IEC 23001-8 の `ColourPrimaries`）
    pub colour_primaries: u8,

    /// 伝達特性（ISO/IEC 23001-8 の `TransferCharacteristics`）
    pub transfer_characteristics: u8,

    /// マトリックス係数（ISO/IEC 23001-8 の `MatrixCoefficients`）
    pub matrix_coefficients: u8,

    /// コーデック初期化データ（VP8 / VP9 は仕様上は常に空バイト列）
    pub codec_initialization_data: Vec<u8>,
}

impl VpccBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"vpcC");
}

impl Encode for VpccBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += self.profile.encode(&mut buf[offset..])?;
        offset += self.level.encode(&mut buf[offset..])?;
        offset += (self.bit_depth.to_bits()
            | self.chroma_subsampling.to_bits()
            | self.video_full_range_flag.to_bits())
        .encode(&mut buf[offset..])?;
        offset += self.colour_primaries.encode(&mut buf[offset..])?;
        offset += self.transfer_characteristics.encode(&mut buf[offset..])?;
        offset += self.matrix_coefficients.encode(&mut buf[offset..])?;
        offset += u16::try_from(self.codec_initialization_data.len())
            .map_err(|_| Error::invalid_input("codec_initialization_data exceeds u16::MAX"))?
            .encode(&mut buf[offset..])?;
        offset += self.codec_initialization_data.encode(&mut buf[offset..])?;
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for VpccBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let header_obj = FullBoxHeader::decode_at(payload, &mut offset)?;
            if header_obj.version != 1 {
                return Err(Error::invalid_data(format!(
                    "Unexpected full box header version: box=vpcC, version={}",
                    header_obj.version
                )));
            }

            let profile = u8::decode_at(payload, &mut offset)?;
            let level = u8::decode_at(payload, &mut offset)?;

            let b = u8::decode_at(payload, &mut offset)?;
            let bit_depth = Uint::from_bits(b);
            let chroma_subsampling = Uint::from_bits(b);
            let video_full_range_flag = Uint::from_bits(b);
            let colour_primaries = u8::decode_at(payload, &mut offset)?;
            let transfer_characteristics = u8::decode_at(payload, &mut offset)?;
            let matrix_coefficients = u8::decode_at(payload, &mut offset)?;
            let codec_init_size = u16::decode_at(payload, &mut offset)? as usize;
            if offset + codec_init_size > payload.len() {
                return Err(Error::invalid_data(
                    "codec initialization data exceeds payload boundary",
                ));
            }
            let codec_initialization_data = payload[offset..offset + codec_init_size].to_vec();

            Ok((
                Self {
                    profile,
                    level,
                    bit_depth,
                    chroma_subsampling,
                    video_full_range_flag,
                    colour_primaries,
                    transfer_characteristics,
                    matrix_coefficients,
                    codec_initialization_data,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for VpccBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for VpccBox {
    fn full_box_version(&self) -> u8 {
        1
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// [<https://aomediacodec.github.io/av1-isobmff/>] AV1SampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Av01Box {
    /// 映像系サンプルエントリー共通フィールド
    pub visual: VisualSampleEntryFields,

    /// AV1 コーデック設定を保持する `av1C` ボックス
    pub av1c_box: Av1cBox,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl Av01Box {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"av01");
}

impl Encode for Av01Box {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.visual.encode(&mut buf[offset..])?;
        offset += self.av1c_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for Av01Box {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let visual = VisualSampleEntryFields::decode_at(payload, &mut offset)?;

            let mut av1c_box = None;
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    Av1cBox::TYPE if av1c_box.is_none() => {
                        av1c_box = Some(Av1cBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    visual,
                    av1c_box: check_mandatory_box(av1c_box, "av1c", "av01")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for Av01Box {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.av1c_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [<https://aomediacodec.github.io/av1-isobmff/>] AV1CodecConfigurationBox class (親: [`StsdBox`][crate::boxes::StsdBox])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Av1cBox {
    /// AV1 の `seq_profile`（3 ビット）
    pub seq_profile: Uint<u8, 3, 5>,

    /// AV1 の `seq_level_idx[0]`（5 ビット）
    pub seq_level_idx_0: Uint<u8, 5, 0>,

    /// AV1 の `seq_tier[0]`（1 ビット）
    pub seq_tier_0: Uint<u8, 1, 7>,

    /// AV1 の `high_bitdepth`（1 ビット）
    pub high_bitdepth: Uint<u8, 1, 6>,

    /// AV1 の `twelve_bit`（1 ビット）
    pub twelve_bit: Uint<u8, 1, 5>,

    /// AV1 の `monochrome`（1 ビット）
    pub monochrome: Uint<u8, 1, 4>,

    /// AV1 の `subsampling_x`（1 ビット）
    pub chroma_subsampling_x: Uint<u8, 1, 3>,

    /// AV1 の `subsampling_y`（1 ビット）
    pub chroma_subsampling_y: Uint<u8, 1, 2>,

    /// AV1 の `chroma_sample_position`（2 ビット）
    pub chroma_sample_position: Uint<u8, 2, 0>,

    /// AV1 の `initial_presentation_delay_minus_one`（4 ビット。存在する場合のみ有効）
    pub initial_presentation_delay_minus_one: Option<Uint<u8, 4, 0>>,

    /// AV1 の設定 OBU 列（`Sequence Header OBU` などを raw で保持する）
    pub config_obus: Vec<u8>,
}

impl Av1cBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"av1C");

    const MARKER: Uint<u8, 1, 7> = Uint::new(1);
    const VERSION: Uint<u8, 7, 0> = Uint::new(1);
}

impl Encode for Av1cBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += (Self::MARKER.to_bits() | Self::VERSION.to_bits()).encode(&mut buf[offset..])?;
        offset += (self.seq_profile.to_bits() | self.seq_level_idx_0.to_bits())
            .encode(&mut buf[offset..])?;
        offset += (self.seq_tier_0.to_bits()
            | self.high_bitdepth.to_bits()
            | self.twelve_bit.to_bits()
            | self.monochrome.to_bits()
            | self.chroma_subsampling_x.to_bits()
            | self.chroma_subsampling_y.to_bits()
            | self.chroma_sample_position.to_bits())
        .encode(&mut buf[offset..])?;
        if let Some(v) = self.initial_presentation_delay_minus_one {
            offset += (0b1_0000 | v.to_bits()).encode(&mut buf[offset..])?;
        } else {
            offset += 0u8.encode(&mut buf[offset..])?;
        }
        offset += self.config_obus.encode(&mut buf[offset..])?;
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for Av1cBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let b = u8::decode_at(payload, &mut offset)?;
            let marker = Uint::from_bits(b);
            let version = Uint::from_bits(b);
            if marker != Self::MARKER {
                return Err(Error::invalid_data("Unexpected av1C marker"));
            }
            if version != Self::VERSION {
                return Err(Error::invalid_data(format!(
                    "Unsupported av1C version: {}",
                    version.get()
                )));
            }

            let b = u8::decode_at(payload, &mut offset)?;
            let seq_profile = Uint::from_bits(b);
            let seq_level_idx_0 = Uint::from_bits(b);

            let b = u8::decode_at(payload, &mut offset)?;
            let seq_tier_0 = Uint::from_bits(b);
            let high_bitdepth = Uint::from_bits(b);
            let twelve_bit = Uint::from_bits(b);
            let monochrome = Uint::from_bits(b);
            let chroma_subsampling_x = Uint::from_bits(b);
            let chroma_subsampling_y = Uint::from_bits(b);
            let chroma_sample_position = Uint::from_bits(b);

            let b = u8::decode_at(payload, &mut offset)?;
            let initial_presentation_delay_minus_one = if Uint::<u8, 1, 4>::from_bits(b).get() == 1
            {
                Some(Uint::from_bits(b))
            } else {
                None
            };

            let config_obus = payload[offset..].to_vec();

            Ok((
                Self {
                    seq_profile,
                    seq_level_idx_0,
                    seq_tier_0,
                    high_bitdepth,
                    twelve_bit,
                    monochrome,
                    chroma_subsampling_x,
                    chroma_subsampling_y,
                    chroma_sample_position,
                    initial_presentation_delay_minus_one,
                    config_obus,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for Av1cBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [<https://gitlab.xiph.org/xiph/opus/-/blob/main/doc/opus_in_isobmff.html>] OpusSampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OpusBox {
    /// 音声系サンプルエントリー共通フィールド
    pub audio: AudioSampleEntryFields,

    /// Opus のデコーダー設定を保持する `dOps` ボックス
    pub dops_box: DopsBox,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl OpusBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"Opus");
}

impl Encode for OpusBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.audio.encode(&mut buf[offset..])?;
        offset += self.dops_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for OpusBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let audio = AudioSampleEntryFields::decode_at(payload, &mut offset)?;

            let mut dops_box = None;
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    DopsBox::TYPE if dops_box.is_none() => {
                        dops_box = Some(DopsBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    audio,
                    dops_box: check_mandatory_box(dops_box, "dops", "Opus")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for OpusBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.dops_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [ISO/IEC 14496-14] MP4AudioSampleEntry class
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Mp4aBox {
    /// 音声系サンプルエントリー共通フィールド
    pub audio: AudioSampleEntryFields,

    /// MPEG-4 コーデック設定（ES 記述子）を保持する `esds` ボックス
    pub esds_box: EsdsBox,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl Mp4aBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"mp4a");
}

impl Encode for Mp4aBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.audio.encode(&mut buf[offset..])?;
        offset += self.esds_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for Mp4aBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let audio = AudioSampleEntryFields::decode_at(payload, &mut offset)?;

            let mut esds_box = None;
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    EsdsBox::TYPE if esds_box.is_none() => {
                        esds_box = Some(EsdsBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    audio,
                    esds_box: check_mandatory_box(esds_box, "esds", "mp4a")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for Mp4aBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.esds_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [Encapsulation of FLAC in ISO Base Media File Format] FLACSampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
///
/// <https://github.com/xiph/flac/blob/master/doc/isoflac.txt>
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FlacBox {
    /// 音声系サンプルエントリー共通フィールド
    pub audio: AudioSampleEntryFields,

    /// FLAC のデコーダー設定を保持する `dfLa` ボックス
    pub dfla_box: DflaBox,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl FlacBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"fLaC");
}

impl Encode for FlacBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.audio.encode(&mut buf[offset..])?;
        offset += self.dfla_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for FlacBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let audio = AudioSampleEntryFields::decode_at(payload, &mut offset)?;

            let mut dfla_box = None;
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    DflaBox::TYPE if dfla_box.is_none() => {
                        dfla_box = Some(DflaBox::decode_at(payload, &mut offset)?);
                    }

                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    audio,
                    dfla_box: check_mandatory_box(dfla_box, "dfLa", "fLaC")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for FlacBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.dfla_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [Encapsulation of FLAC in ISO Base Media File Format] FLACSpecificBox class (親: [`FlacBox`])
///
/// <https://github.com/xiph/flac/blob/master/doc/isoflac.txt>
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DflaBox {
    /// FLAC メタデータブロックのリスト
    ///
    /// 最初のブロックは必ず STREAMINFO (block_type=0) でなければならない。
    /// 空の場合と、最初のブロックが STREAMINFO でない場合、
    /// [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    /// 最終ブロックフラグは末尾のブロックだけに 1 を立て、それ以外のブロックは 0 でなければならず、
    /// 満たさない場合（末尾のブロックのフラグが 1 でない場合や、
    /// 末尾以外のブロックのフラグが 0 でない場合）は
    /// [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    /// [`Decode::decode`] はフラグが立っていない列も受理する。
    pub metadata_blocks: Vec<FlacMetadataBlock>,
}

impl DflaBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"dfLa");

    const VERSION: u8 = 0;
}

impl Encode for DflaBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        // Encapsulation of FLAC in ISO Base Media File Format（バージョン 0.0.4）の 3.3.2 は、
        // `dfLa` に最低 1 個のメタデータブロックがあり、先頭が STREAMINFO であることと、
        // 最終ブロックフラグを末尾のブロックだけに立てることを求める。
        // ここではこの 3 つを検査し、満たさない列は `InvalidInput` を返す。
        // 最終ブロックフラグの位置を直して書き出すことはしない。
        // `DflaBox::decode` はフラグが立っていない列も受理する。
        // バッファの長さによってエラー種別が変わらないよう、ヘッダーを書き込む前に検査する。
        // なお、ここでの扱いはこの文書のバージョン 0.0.4 に基づくものであり、将来の改訂で変わる可能性がある。
        let Some(first_block) = self.metadata_blocks.first() else {
            return Err(Error::invalid_input(
                "dfLa box must contain at least one metadata block (STREAMINFO)",
            ));
        };
        if first_block.block_type != FlacMetadataBlock::BLOCK_TYPE_STREAMINFO {
            return Err(Error::invalid_input(format!(
                "First metadata block in dfLa must be STREAMINFO (block_type=0), got {}",
                first_block.block_type.get()
            )));
        }
        // `Uint::new` は範囲を検証しないため、`as_bool()` ではなく `get()` で期待値と比較する
        for (index, block) in self.metadata_blocks.iter().enumerate() {
            let expected = if index + 1 == self.metadata_blocks.len() {
                1
            } else {
                0
            };
            let actual = block.last_metadata_block_flag.get();
            if actual != expected {
                return Err(Error::invalid_input(format!(
                    "Last metadata block flag must be 1 on the last metadata block and 0 on all others (index={index}, last_metadata_block_flag={actual})"
                )));
            }
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;

        for block in &self.metadata_blocks {
            offset += block.encode(&mut buf[offset..])?;
        }

        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for DflaBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            if full_header.version != Self::VERSION {
                return Err(Error::invalid_data(format!(
                    "Unsupported dfLa version: {}",
                    full_header.version
                )));
            }

            let mut metadata_blocks = Vec::new();
            while offset < payload.len() {
                let block = FlacMetadataBlock::decode_at(payload, &mut offset)?;
                let is_last = block.last_metadata_block_flag.as_bool();
                metadata_blocks.push(block);
                if is_last {
                    break;
                }
            }

            if offset < payload.len() {
                return Err(Error::invalid_data(format!(
                    "Unexpected data after last metadata block ({} bytes remaining)",
                    payload.len() - offset
                )));
            }

            if metadata_blocks.is_empty() {
                return Err(Error::invalid_data(
                    "dfLa box must contain at least one metadata block (STREAMINFO)",
                ));
            }

            if metadata_blocks[0].block_type != FlacMetadataBlock::BLOCK_TYPE_STREAMINFO {
                return Err(Error::invalid_data(
                    "First metadata block in dfLa must be STREAMINFO (block_type=0)",
                ));
            }

            Ok((
                Self { metadata_blocks },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for DflaBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for DflaBox {
    fn full_box_version(&self) -> u8 {
        Self::VERSION
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// FLAC メタデータブロック
///
/// FLAC 仕様の METADATA_BLOCK 構造を表現する
///
/// <https://xiph.org/flac/format.html>
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FlacMetadataBlock {
    /// 最後のメタデータブロックかどうかを示すフラグ
    pub last_metadata_block_flag: Uint<u8, 1, 7>,

    /// ブロックタイプ
    /// 0: STREAMINFO, 1: PADDING, 2: APPLICATION, 3: SEEKTABLE,
    /// 4: VORBIS_COMMENT, 5: CUESHEET, 6: PICTURE
    pub block_type: Uint<u8, 7>,

    /// ブロックデータ
    pub block_data: Vec<u8>,
}

impl FlacMetadataBlock {
    /// ブロックタイプ: STREAMINFO
    pub const BLOCK_TYPE_STREAMINFO: Uint<u8, 7> = Uint::new(0);

    /// ブロックタイプ: PADDING
    pub const BLOCK_TYPE_PADDING: Uint<u8, 7> = Uint::new(1);

    /// ブロックタイプ: APPLICATION
    pub const BLOCK_TYPE_APPLICATION: Uint<u8, 7> = Uint::new(2);

    /// ブロックタイプ: SEEK TABLE
    pub const BLOCK_TYPE_SEEKTABLE: Uint<u8, 7> = Uint::new(3);

    /// ブロックタイプ: VORBIS COMMENT
    pub const BLOCK_TYPE_VORBIS_COMMENT: Uint<u8, 7> = Uint::new(4);

    /// ブロックタイプ: CUESHEET
    pub const BLOCK_TYPE_CUESHEET: Uint<u8, 7> = Uint::new(5);

    /// ブロックタイプ: PICTURE
    pub const BLOCK_TYPE_PICTURE: Uint<u8, 7> = Uint::new(6);
}

impl Encode for FlacMetadataBlock {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let length = self.block_data.len();
        if length > 0xFF_FFFF {
            return Err(Error::invalid_input(
                "FLAC metadata block data is too large (max 16777215 bytes)",
            ));
        }

        let mut offset = 0;
        let first_byte = self.last_metadata_block_flag.to_bits() | self.block_type.to_bits();
        offset += first_byte.encode(&mut buf[offset..])?;

        let length_bytes = [
            ((length >> 16) & 0xFF) as u8,
            ((length >> 8) & 0xFF) as u8,
            (length & 0xFF) as u8,
        ];
        offset += length_bytes.encode(&mut buf[offset..])?;
        offset += self.block_data.as_slice().encode(&mut buf[offset..])?;

        Ok(offset)
    }
}

impl Decode for FlacMetadataBlock {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;

        let first_byte = u8::decode_at(buf, &mut offset)?;
        let last_metadata_block_flag = Uint::from_bits(first_byte);
        let block_type = Uint::from_bits(first_byte);

        let length_bytes = <[u8; 3]>::decode_at(buf, &mut offset)?;
        let length = ((length_bytes[0] as usize) << 16)
            | ((length_bytes[1] as usize) << 8)
            | (length_bytes[2] as usize);

        Error::check_buffer_size(offset + length, buf)?;
        let block_data = buf[offset..offset + length].to_vec();
        offset += length;

        Ok((
            Self {
                last_metadata_block_flag,
                block_type,
                block_data,
            },
            offset,
        ))
    }
}

/// 音声系の [`SampleEntry`] に共通のフィールドをまとめた構造体
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AudioSampleEntryFields {
    /// データ参照インデックス（`dref` 内のエントリーを 1-based で指す）
    pub data_reference_index: NonZeroU16,

    /// チャンネル数（1 = モノラル、2 = ステレオ など）
    pub channelcount: u16,

    /// 1 サンプルあたりのビット数（例: 16）
    pub samplesize: u16,

    /// サンプリングレート（Hz）。整数部が u16 に収まらないコーデックでは
    /// コーデック固有のフィールド（例: `dOps` の `input_sample_rate`）を優先する
    pub samplerate: FixedPointNumber<u16, u16>,
}

impl AudioSampleEntryFields {
    /// [`AudioSampleEntryFields::data_reference_index`] のデフォルト値
    pub const DEFAULT_DATA_REFERENCE_INDEX: NonZeroU16 = NonZeroU16::MIN;

    /// [`AudioSampleEntryFields::samplesize`] のデフォルト値 (16)
    pub const DEFAULT_SAMPLESIZE: u16 = 16;
}

impl Encode for AudioSampleEntryFields {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let mut offset = 0;
        offset += [0u8; 6].encode(&mut buf[offset..])?;
        offset += self.data_reference_index.encode(&mut buf[offset..])?;
        offset += [0u8; 4 * 2].encode(&mut buf[offset..])?;
        offset += self.channelcount.encode(&mut buf[offset..])?;
        offset += self.samplesize.encode(&mut buf[offset..])?;
        offset += [0u8; 2].encode(&mut buf[offset..])?;
        offset += [0u8; 2].encode(&mut buf[offset..])?;
        offset += self.samplerate.encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for AudioSampleEntryFields {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;
        let _ = <[u8; 6]>::decode_at(buf, &mut offset)?;
        let data_reference_index = NonZeroU16::decode_at(buf, &mut offset)?;
        let _ = <[u8; 4 * 2]>::decode_at(buf, &mut offset)?;
        let channelcount = u16::decode_at(buf, &mut offset)?;
        let samplesize = u16::decode_at(buf, &mut offset)?;
        let _ = <[u8; 2]>::decode_at(buf, &mut offset)?;
        let _ = <[u8; 2]>::decode_at(buf, &mut offset)?;
        let samplerate = FixedPointNumber::decode_at(buf, &mut offset)?;
        Ok((
            Self {
                data_reference_index,
                channelcount,
                samplesize,
                samplerate,
            },
            offset,
        ))
    }
}

/// [<https://gitlab.xiph.org/xiph/opus/-/blob/main/doc/opus_in_isobmff.html>] OpusSpecificBox class (親: [`OpusBox`])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DopsBox {
    /// Opus のデコード後チャンネル数
    pub output_channel_count: u8,

    /// 出力先頭で捨てるサンプル数（48 kHz 基準のサンプル数）
    pub pre_skip: u16,

    /// エンコード前のオリジナルのサンプリングレート（Hz。参考値であり再生には影響しない）
    pub input_sample_rate: u32,

    /// 出力ゲイン（Q7.8 固定小数点の dB。復号後に線形スケールで適用する）
    pub output_gain: i16,
}

impl DopsBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"dOps");

    const VERSION: u8 = 0;
}

impl Encode for DopsBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += Self::VERSION.encode(&mut buf[offset..])?;
        offset += self.output_channel_count.encode(&mut buf[offset..])?;
        offset += self.pre_skip.encode(&mut buf[offset..])?;
        offset += self.input_sample_rate.encode(&mut buf[offset..])?;
        offset += self.output_gain.encode(&mut buf[offset..])?;
        offset += 0u8.encode(&mut buf[offset..])?; // ChannelMappingFamily
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for DopsBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let version = u8::decode_at(payload, &mut offset)?;
            if version != Self::VERSION {
                return Err(Error::invalid_data(format!(
                    "Unsupported dOps version: {version}"
                )));
            }

            let output_channel_count = u8::decode_at(payload, &mut offset)?;
            let pre_skip = u16::decode_at(payload, &mut offset)?;
            let input_sample_rate = u32::decode_at(payload, &mut offset)?;
            let output_gain = i16::decode_at(payload, &mut offset)?;
            let channel_mapping_family = u8::decode_at(payload, &mut offset)?;
            if channel_mapping_family != 0 {
                return Err(Error::unsupported(
                    "`ChannelMappingFamily != 0` in 'dOps' box is not supported",
                ));
            }

            Ok((
                Self {
                    output_channel_count,
                    pre_skip,
                    input_sample_rate,
                    output_gain,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for DopsBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [ISO/IEC 14496-30] XMLSubtitleSampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
///
/// XML 形式の字幕（TTML / IMSC 等）を格納するためのサンプルエントリー。
/// サンプルデータ自体は生バイト列として扱い、XML 構造の解釈は利用側の責務とする
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StppBox {
    /// データ参照インデックス（`dref` 内のエントリーを 1-based で指す）
    pub data_reference_index: NonZeroU16,
    /// XML 名前空間 URI のスペース区切りリスト
    ///
    /// 仕様上は非空前提だが、パーサの堅牢性のため空文字列も受け入れる。
    /// 複数名前空間を扱う場合は利用側で分割する運用
    pub namespace: Utf8String,
    /// 対応する XML スキーマの URL のスペース区切りリスト（空可）
    pub schema_location: Utf8String,
    /// 補助 MIME タイプのスペース区切りリスト（空可）
    pub auxiliary_mime_types: Utf8String,
    /// 型付き実装を持たない任意の子ボックス（`btrt` / `m4ds` 等）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl StppBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"stpp");

    /// [`StppBox::data_reference_index`] のデフォルト値
    pub const DEFAULT_DATA_REFERENCE_INDEX: NonZeroU16 = NonZeroU16::MIN;
}

impl Encode for StppBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += [0u8; 6].encode(&mut buf[offset..])?;
        offset += self.data_reference_index.encode(&mut buf[offset..])?;
        offset += self.namespace.encode(&mut buf[offset..])?;
        offset += self.schema_location.encode(&mut buf[offset..])?;
        offset += self.auxiliary_mime_types.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for StppBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let _ = <[u8; 6]>::decode_at(payload, &mut offset)?;
            let data_reference_index = NonZeroU16::decode_at(payload, &mut offset)?;

            // Utf8String::decode の元エラーメッセージを保持しつつ、
            // どのフィールドで失敗したかを接頭辞で示す
            let namespace = Utf8String::decode_at(payload, &mut offset)
                .map_err(|e| Error::invalid_input(format!("stpp.namespace: {e}")))?;
            let schema_location = Utf8String::decode_at(payload, &mut offset)
                .map_err(|e| Error::invalid_input(format!("stpp.schema_location: {e}")))?;
            let auxiliary_mime_types = Utf8String::decode_at(payload, &mut offset)
                .map_err(|e| Error::invalid_input(format!("stpp.auxiliary_mime_types: {e}")))?;

            let mut unknown_boxes = Vec::new();
            while offset < payload.len() {
                unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
            }

            Ok((
                Self {
                    data_reference_index,
                    namespace,
                    schema_location,
                    auxiliary_mime_types,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for StppBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(self.unknown_boxes.iter().map(as_box_object))
    }
}

/// [ISO/IEC 14496-30] WVTTSampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
///
/// WebVTT 字幕を格納するためのサンプルエントリー。
/// サンプルデータ自体は WebVTT の cue ボックス列（`vttc` / `vtte` / `vtta` 等）で
/// 構成される生バイト列として扱い、内部構造の解釈は利用側の責務とする
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WvttBox {
    /// データ参照インデックス（`dref` 内のエントリーを 1-based で指す）
    pub data_reference_index: NonZeroU16,
    /// 必須の WebVTT 設定ボックス
    pub vttc_box: VttCBox,
    /// 型付き実装を持たない任意の子ボックス（`vlab` / `btrt` 等）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl WvttBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"wvtt");

    /// [`WvttBox::data_reference_index`] のデフォルト値
    pub const DEFAULT_DATA_REFERENCE_INDEX: NonZeroU16 = NonZeroU16::MIN;
}

impl Encode for WvttBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += [0u8; 6].encode(&mut buf[offset..])?;
        offset += self.data_reference_index.encode(&mut buf[offset..])?;
        offset += self.vttc_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for WvttBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let _ = <[u8; 6]>::decode_at(payload, &mut offset)?;
            let data_reference_index = NonZeroU16::decode_at(payload, &mut offset)?;

            let mut vttc_box = None;
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    VttCBox::TYPE if vttc_box.is_none() => {
                        vttc_box = Some(VttCBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    data_reference_index,
                    vttc_box: check_mandatory_box(vttc_box, "vttC", "wvtt")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for WvttBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.vttc_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [ISO/IEC 14496-30] WebVTTConfigurationBox class (親: [`WvttBox`])
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VttCBox {
    /// WebVTT の設定テキスト（`"WEBVTT"` 行で始まる UTF-8 文字列）
    ///
    /// null 終端せず、BoxHeader 残バイト全体を 1 個の UTF-8 テキストとして扱う
    /// （バイト数はボックスサイズから一意に決まる）
    pub config: String,
}

impl VttCBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"vttC");
}

impl Encode for VttCBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.config.as_bytes().encode(&mut buf[offset..])?;
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for VttCBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            // BoxHeader 残バイト全体を 1 個の UTF-8 テキストとして復元する
            // （null 終端ではなく、box_size からサイズが一意に決まる）
            let config = String::from_utf8(payload.to_vec())
                .map_err(|e| Error::invalid_input(format!("vttC.config: {e}")))?;

            Ok((Self { config }, header.external_size() + payload.len()))
        })
    }
}

impl BaseBox for VttCBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [3GPP TS 26.245] BoxRecord (親: [`Tx3gBox`])
///
/// テキスト表示領域の矩形を表す 8 バイト固定レコード。
/// ボックスではないので [`BaseBox`] は実装しない
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BoxRecord {
    /// 表示領域の上端
    pub top: i16,
    /// 表示領域の左端
    pub left: i16,
    /// 表示領域の下端
    pub bottom: i16,
    /// 表示領域の右端
    pub right: i16,
}

impl Encode for BoxRecord {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let mut offset = 0;
        offset += self.top.encode(&mut buf[offset..])?;
        offset += self.left.encode(&mut buf[offset..])?;
        offset += self.bottom.encode(&mut buf[offset..])?;
        offset += self.right.encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for BoxRecord {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;
        let top = i16::decode_at(buf, &mut offset)?;
        let left = i16::decode_at(buf, &mut offset)?;
        let bottom = i16::decode_at(buf, &mut offset)?;
        let right = i16::decode_at(buf, &mut offset)?;
        Ok((
            Self {
                top,
                left,
                bottom,
                right,
            },
            offset,
        ))
    }
}

/// [3GPP TS 26.245] StyleRecord (親: [`Tx3gBox`])
///
/// 既定のテキストスタイルを表す 12 バイト固定レコード。
/// ボックスではないので [`BaseBox`] は実装しない
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StyleRecord {
    /// style を適用する文字範囲の開始インデックス
    pub start_char: u16,
    /// style を適用する文字範囲の終了インデックス
    pub end_char: u16,
    /// フォント識別子（`FtabBox::entries` の `font_id` を参照する）
    pub font_id: u16,
    /// 装飾ビットマスク（3GPP TS 26.245 §5.16.1.2 の `face-style-flags`。値域チェックはしない）
    pub face_style_flags: u8,
    /// フォントサイズ（ピクセル単位）
    pub font_size: u8,
    /// テキスト色（RGBA 4 バイト）
    pub text_color_rgba: [u8; 4],
}

impl Encode for StyleRecord {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let mut offset = 0;
        offset += self.start_char.encode(&mut buf[offset..])?;
        offset += self.end_char.encode(&mut buf[offset..])?;
        offset += self.font_id.encode(&mut buf[offset..])?;
        offset += self.face_style_flags.encode(&mut buf[offset..])?;
        offset += self.font_size.encode(&mut buf[offset..])?;
        offset += self.text_color_rgba.encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for StyleRecord {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;
        let start_char = u16::decode_at(buf, &mut offset)?;
        let end_char = u16::decode_at(buf, &mut offset)?;
        let font_id = u16::decode_at(buf, &mut offset)?;
        let face_style_flags = u8::decode_at(buf, &mut offset)?;
        let font_size = u8::decode_at(buf, &mut offset)?;
        let text_color_rgba = <[u8; 4]>::decode_at(buf, &mut offset)?;
        Ok((
            Self {
                start_char,
                end_char,
                font_id,
                face_style_flags,
                font_size,
                text_color_rgba,
            },
            offset,
        ))
    }
}

/// [3GPP TS 26.245] FontRecord (親: [`FtabBox`])
///
/// `FtabBox` 内のフォントエントリー。ボックスではないので [`BaseBox`] は実装しない。
/// `font_name` は Pascal string で、`font_name_length: u8` バイト分のバイト列を保持する。
/// 3GPP TS 26.245 は文字エンコーディングを明示していないため、
/// 本ライブラリは UTF-8 として検証せずに生バイト列として保持する
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontRecord {
    /// フォント識別子（[`StyleRecord::font_id`] からの参照先）
    pub font_id: u16,
    /// フォント名の生バイト列（Pascal string、null 終端なし、最大 255 バイト）
    pub font_name: Vec<u8>,
}

impl Encode for FontRecord {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let font_name_length = u8::try_from(self.font_name.len())
            .map_err(|_| Error::invalid_input("FontRecord.font_name_length exceeds u8::MAX"))?;
        let mut offset = 0;
        offset += self.font_id.encode(&mut buf[offset..])?;
        offset += font_name_length.encode(&mut buf[offset..])?;
        offset += self.font_name.as_slice().encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for FontRecord {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;
        let font_id = u16::decode_at(buf, &mut offset)?;
        let font_name_length = u8::decode_at(buf, &mut offset)?;
        Error::check_buffer_size(font_name_length as usize, &buf[offset..])?;
        let font_name = buf[offset..offset + font_name_length as usize].to_vec();
        offset += font_name_length as usize;
        Ok((Self { font_id, font_name }, offset))
    }
}

/// [3GPP TS 26.245] FontTableBox class (親: [`Tx3gBox`])
///
/// `Tx3gBox` の必須子ボックスで、`Tx3gBox` から参照されるフォントテーブルを保持する。
/// エントリー数（`entry_count`）は [`FtabBox::entries`] の要素数から一意に決まる
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
pub struct FtabBox {
    /// フォントエントリー
    pub entries: Vec<FontRecord>,
}

impl FtabBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"ftab");
}

impl Encode for FtabBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        let entry_count = u16::try_from(self.entries.len())
            .map_err(|_| Error::invalid_input("ftab.entry_count exceeds u16::MAX"))?;
        offset += entry_count.encode(&mut buf[offset..])?;
        for entry in &self.entries {
            offset += entry.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for FtabBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let entry_count = u16::decode_at(payload, &mut offset)?;
            let mut entries = Vec::new();
            for _ in 0..entry_count {
                entries.push(FontRecord::decode_at(payload, &mut offset)?);
            }

            Ok((Self { entries }, header.external_size() + payload.len()))
        })
    }
}

impl BaseBox for FtabBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [3GPP TS 26.245] TextSampleEntry class (§5.16、親: [`StsdBox`][crate::boxes::StsdBox])
///
/// 3GPP Timed Text 形式の字幕を格納するためのサンプルエントリー。
/// サンプルデータ自体は `text_length: u16` (BE) + テキスト + 任意 modifier boxes
/// （`styl` / `hlit` / `hclr` / `krok` / `dlay` / `href` / `tbox` / `blnk` / `twrp`）で
/// 構成される生バイト列として扱い、内部構造の解釈は利用側の責務とする
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Tx3gBox {
    /// データ参照インデックス（`dref` 内のエントリーを 1-based で指す）
    pub data_reference_index: NonZeroU16,
    /// 表示挙動フラグ（3GPP TS 26.245 §5.16.1.1 のビットマスク。値域チェックはしない）
    pub display_flags: u32,
    /// 水平方向のジャスティフィケーション（`0 = left` / `1 = centered` / `-1 = right`）
    pub horizontal_justification: i8,
    /// 垂直方向のジャスティフィケーション（`0 = top` / `1 = centered` / `-1 = bottom`）
    pub vertical_justification: i8,
    /// テキスト背景色（RGBA 4 バイト）
    pub background_color_rgba: [u8; 4],
    /// テキスト表示領域の既定矩形
    pub default_text_box: BoxRecord,
    /// 既定のテキストスタイル
    pub default_style: StyleRecord,
    /// 必須の FontTableBox
    pub ftab_box: FtabBox,
    /// 型付き実装を持たない任意の子ボックス（`dprp` 等）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl Tx3gBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"tx3g");

    /// [`Tx3gBox::data_reference_index`] のデフォルト値
    pub const DEFAULT_DATA_REFERENCE_INDEX: NonZeroU16 = NonZeroU16::MIN;
}

impl Encode for Tx3gBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += [0u8; 6].encode(&mut buf[offset..])?;
        offset += self.data_reference_index.encode(&mut buf[offset..])?;
        offset += self.display_flags.encode(&mut buf[offset..])?;
        offset += self.horizontal_justification.encode(&mut buf[offset..])?;
        offset += self.vertical_justification.encode(&mut buf[offset..])?;
        offset += self.background_color_rgba.encode(&mut buf[offset..])?;
        offset += self.default_text_box.encode(&mut buf[offset..])?;
        offset += self.default_style.encode(&mut buf[offset..])?;
        offset += self.ftab_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for Tx3gBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let _ = <[u8; 6]>::decode_at(payload, &mut offset)?;
            let data_reference_index = NonZeroU16::decode_at(payload, &mut offset)?;
            let display_flags = u32::decode_at(payload, &mut offset)?;
            let horizontal_justification = i8::decode_at(payload, &mut offset)?;
            let vertical_justification = i8::decode_at(payload, &mut offset)?;
            let background_color_rgba = <[u8; 4]>::decode_at(payload, &mut offset)?;
            let default_text_box = BoxRecord::decode_at(payload, &mut offset)?;
            let default_style = StyleRecord::decode_at(payload, &mut offset)?;

            let mut ftab_box = None;
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    FtabBox::TYPE if ftab_box.is_none() => {
                        ftab_box = Some(FtabBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    data_reference_index,
                    display_flags,
                    horizontal_justification,
                    vertical_justification,
                    background_color_rgba,
                    default_text_box,
                    default_style,
                    ftab_box: check_mandatory_box(ftab_box, "ftab", "tx3g")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for Tx3gBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.ftab_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [ISO/IEC 14496-12] ProtectedVisualSampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
///
/// CENC で保護された映像サンプルエントリー（`encv`）。
/// コーデック設定ボックスは [`EncvBox::unknown_boxes`] に保持する。
///
/// # エラー条件
///
/// エンコード時は `sinf` に `schm` と `schi.tenc` が必要で、`sinf` のスキームが CENC 系で
/// ない場合や、`tenc` のパターン暗号化パラメーターがスキームと一致しない場合は
/// [`Encode::encode`] が [`crate::ErrorKind::InvalidInput`] または
/// [`crate::ErrorKind::Unsupported`] を返す。
/// 保護ありの `cbcs` で `tenc.default_per_sample_iv_size` が 0 でない場合も
/// [`crate::ErrorKind::InvalidInput`] を返す。
/// `cbcs` で `tenc.default_constant_iv` が存在し、16 バイトでない場合も
/// [`crate::ErrorKind::InvalidInput`] を返す。
/// デコード時は `sinf` の存在だけを必須とするが、`SinfBox::decode` の検証により
/// 保護ありの `cbcs` で `tenc.default_per_sample_iv_size` が 0 でない場合は
/// [`crate::ErrorKind::InvalidData`] を返す。
/// `cbcs` で `tenc.default_constant_iv` が存在し、16 バイトでない場合は
/// [`crate::ErrorKind::InvalidData`] を返す。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EncvBox {
    /// 映像系サンプルエントリー共通フィールド
    pub visual: VisualSampleEntryFields,

    /// 保護スキームの情報を保持する `sinf` ボックス
    pub sinf_box: SinfBox,

    /// 上記のいずれにも該当しなかった子ボックス群（コーデック設定ボックスを含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl EncvBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"encv");
}

impl Encode for EncvBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        // CMSF が要求する CENC の保護情報を欠いた init segment を生成しないよう、
        // `schm` / `schi` / `tenc` が揃っていることを書き込み前に検査する。
        self.sinf_box.check_cenc_sample_entry()?;

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.visual.encode(&mut buf[offset..])?;
        offset += self.sinf_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for EncvBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let visual = VisualSampleEntryFields::decode_at(payload, &mut offset)?;

            let mut sinf_box = None;
            let mut unknown_boxes = Vec::new();
            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    SinfBox::TYPE if sinf_box.is_none() => {
                        sinf_box = Some(SinfBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    visual,
                    sinf_box: check_mandatory_box(sinf_box, "sinf", "encv")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for EncvBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.sinf_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [ISO/IEC 14496-12] ProtectedAudioSampleEntry class (親: [`StsdBox`][crate::boxes::StsdBox])
///
/// CENC で保護された音声サンプルエントリー（`enca`）。
/// コーデック設定ボックスは [`EncaBox::unknown_boxes`] に保持する。
///
/// # エラー条件
///
/// エンコード時は `sinf` に `schm` と `schi.tenc` が必要で、`sinf` のスキームが CENC 系で
/// ない場合や、`tenc` のパターン暗号化パラメーターがスキームと一致しない場合は
/// [`Encode::encode`] が [`crate::ErrorKind::InvalidInput`] または
/// [`crate::ErrorKind::Unsupported`] を返す。
/// 保護ありの `cbcs` で `tenc.default_per_sample_iv_size` が 0 でない場合も
/// [`crate::ErrorKind::InvalidInput`] を返す。
/// `cbcs` で `tenc.default_constant_iv` が存在し、16 バイトでない場合も
/// [`crate::ErrorKind::InvalidInput`] を返す。
/// デコード時は `sinf` の存在だけを必須とするが、`SinfBox::decode` の検証により
/// 保護ありの `cbcs` で `tenc.default_per_sample_iv_size` が 0 でない場合は
/// [`crate::ErrorKind::InvalidData`] を返す。
/// `cbcs` で `tenc.default_constant_iv` が存在し、16 バイトでない場合は
/// [`crate::ErrorKind::InvalidData`] を返す。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EncaBox {
    /// 音声系サンプルエントリー共通フィールド
    pub audio: AudioSampleEntryFields,

    /// 保護スキームの情報を保持する `sinf` ボックス
    pub sinf_box: SinfBox,

    /// 上記のいずれにも該当しなかった子ボックス群（コーデック設定ボックスを含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl EncaBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"enca");
}

impl Encode for EncaBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        // CMSF が要求する CENC の保護情報を欠いた init segment を生成しないよう、
        // `schm` / `schi` / `tenc` が揃っていることを書き込み前に検査する。
        self.sinf_box.check_cenc_sample_entry()?;

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.audio.encode(&mut buf[offset..])?;
        offset += self.sinf_box.encode(&mut buf[offset..])?;
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for EncaBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let audio = AudioSampleEntryFields::decode_at(payload, &mut offset)?;

            let mut sinf_box = None;
            let mut unknown_boxes = Vec::new();
            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    SinfBox::TYPE if sinf_box.is_none() => {
                        sinf_box = Some(SinfBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    audio,
                    sinf_box: check_mandatory_box(sinf_box, "sinf", "enca")?,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for EncaBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.sinf_box).map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}
