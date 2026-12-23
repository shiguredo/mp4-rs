//! Fragmented MP4 (fMP4) 関連のボックス定義
//!
//! このモジュールは内部的なもので、構造体などの外部への提供は boxes モジュールを通して行う
use alloc::{boxed::Box, format, vec::Vec};

use crate::{
    BaseBox, BoxHeader, BoxSize, BoxType, Decode, Encode, Error, FullBox, FullBoxFlags,
    FullBoxHeader, Result, SampleFlags,
    basic_types::as_box_object,
    boxes::{Brand, UnknownBox, with_box_type},
};

/// [ISO/IEC 14496-12] MovieFragmentBox class
///
/// ムービーフラグメントのコンテナボックス。
/// fMP4 のメディアセグメントはこのボックスと mdat ボックスで構成される。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MoofBox {
    /// このムービーフラグメントの `mfhd` ボックス（シーケンス番号を保持する）
    pub mfhd_box: MfhdBox,

    /// このムービーフラグメント配下のトラックフラグメント群（トラックごとに 1 個の `traf`）
    pub traf_boxes: Vec<TrafBox>,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl MoofBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"moof");
}

impl Encode for MoofBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.mfhd_box.encode(&mut buf[offset..])?;
        for b in &self.traf_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for MoofBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let mut mfhd_box = None;
            let mut traf_boxes = Vec::new();
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                match child_header.box_type {
                    MfhdBox::TYPE if mfhd_box.is_none() => {
                        mfhd_box = Some(MfhdBox::decode_at(payload, &mut offset)?);
                    }
                    TrafBox::TYPE => {
                        traf_boxes.push(TrafBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    mfhd_box: crate::boxes::check_mandatory_box(mfhd_box, "mfhd", "moof")?,
                    traf_boxes,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for MoofBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.mfhd_box).map(as_box_object))
                .chain(self.traf_boxes.iter().map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [ISO/IEC 14496-12] MovieFragmentHeaderBox class (親: [`MoofBox`])
///
/// フラグメントのシーケンス番号を格納する。
/// シーケンス番号は 1 から始まり、フラグメントごとに 1 ずつ増加する。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MfhdBox {
    /// このムービーフラグメントの通番（1 始まり）
    pub sequence_number: u32,
}

impl MfhdBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"mfhd");
}

impl Encode for MfhdBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += self.sequence_number.encode(&mut buf[offset..])?;
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for MfhdBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let _full_header = FullBoxHeader::decode_at(payload, &mut offset)?;

            let sequence_number = u32::decode_at(payload, &mut offset)?;

            Ok((
                Self { sequence_number },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for MfhdBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for MfhdBox {
    fn full_box_version(&self) -> u8 {
        0
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// [ISO/IEC 14496-12] TrackFragmentBox class (親: [`MoofBox`])
///
/// トラックフラグメントのコンテナボックス。
///
/// デコード時、このライブラリが対応しないバージョン（0 と 1 以外）の `tfdt` は読み飛ばし、
/// [`TrafBox::tfdt_box`] にも [`TrafBox::unknown_boxes`] にも含めない。
/// ただし、そうした `tfdt` のサイズが 0 の場合は [`crate::ErrorKind::InvalidData`] を返す。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TrafBox {
    /// このトラックフラグメントの `tfhd` ボックス（デフォルト値やトラック識別を保持する）
    pub tfhd_box: TfhdBox,

    /// このトラックフラグメントの `tfdt` ボックス（先頭サンプルのベース DTS）
    pub tfdt_box: Option<TfdtBox>,

    /// このトラックフラグメントに属する `trun` ボックス群
    pub trun_boxes: Vec<TrunBox>,

    /// 上記のいずれにも該当しなかった子ボックス群（未知の box_type を含む）
    pub unknown_boxes: Vec<UnknownBox>,
}

impl TrafBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"traf");
}

impl Encode for TrafBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += self.tfhd_box.encode(&mut buf[offset..])?;
        if let Some(b) = &self.tfdt_box {
            offset += b.encode(&mut buf[offset..])?;
        }
        for b in &self.trun_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for TrafBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let mut tfhd_box = None;
            let mut tfdt_box = None;
            let mut trun_boxes = Vec::new();
            let mut unknown_boxes = Vec::new();

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                // 未対応バージョンの tfdt は、採用済みの tfdt の後にあっても `UnknownBox` として残さないよう、
                // 重複の判定より先に読み飛ばす
                if child_header.box_type == TfdtBox::TYPE
                    && let Some(child_size) = unsupported_version_child_size(&payload[offset..])?
                {
                    offset += child_size;
                    continue;
                }
                match child_header.box_type {
                    TfhdBox::TYPE if tfhd_box.is_none() => {
                        tfhd_box = Some(TfhdBox::decode_at(payload, &mut offset)?);
                    }
                    TfdtBox::TYPE if tfdt_box.is_none() => {
                        tfdt_box = Some(TfdtBox::decode_at(payload, &mut offset)?);
                    }
                    TrunBox::TYPE => {
                        trun_boxes.push(TrunBox::decode_at(payload, &mut offset)?);
                    }
                    _ => {
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            Ok((
                Self {
                    tfhd_box: crate::boxes::check_mandatory_box(tfhd_box, "tfhd", "traf")?,
                    tfdt_box,
                    trun_boxes,
                    unknown_boxes,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for TrafBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            core::iter::empty()
                .chain(core::iter::once(&self.tfhd_box).map(as_box_object))
                .chain(self.tfdt_box.iter().map(as_box_object))
                .chain(self.trun_boxes.iter().map(as_box_object))
                .chain(self.unknown_boxes.iter().map(as_box_object)),
        )
    }
}

/// [ISO/IEC 14496-12] TrackFragmentHeaderBox class (親: [`TrafBox`])
///
/// トラックフラグメントのヘッダー情報を格納する。
/// フラグによって存在するフィールドが異なる。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TfhdBox {
    /// このトラックフラグメントが対応する [`crate::boxes::TkhdBox::track_id`]
    pub track_id: u32,

    /// サンプルデータの基準オフセット（ファイル先頭からの絶対バイト位置）。
    /// 省略時は [`TfhdBox::default_base_is_moof`] のセマンティクスに従う
    pub base_data_offset: Option<u64>,

    /// このフラグメントのサンプルが参照する `stsd` エントリーのインデックス（1 始まり）
    pub sample_description_index: Option<u32>,

    /// このフラグメント内サンプルの既定の尺（media timescale 単位）
    pub default_sample_duration: Option<u32>,

    /// このフラグメント内サンプルの既定のサイズ（バイト数）
    pub default_sample_size: Option<u32>,

    /// このフラグメント内サンプルの既定のフラグ
    pub default_sample_flags: Option<SampleFlags>,

    /// 継続時間が空（サンプル 0 個相当）であることを示す
    ///
    /// ISO/IEC 14496-12:2022 の 8.8.7.1 では、`tfhd` または `trex` の既定のサンプル duration 分の
    /// サンプルの無い時間を表す。8.8.8.1 では、このフラグが立つとき `trun` を持たない。
    pub duration_is_empty: bool,

    /// `base_data_offset` の既定値を moof の先頭にする
    pub default_base_is_moof: bool,
}

impl TfhdBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"tfhd");

    /// base_data_offset が存在することを示すフラグ
    pub const FLAG_BASE_DATA_OFFSET_PRESENT: u32 = 0x000001;

    /// sample_description_index が存在することを示すフラグ
    pub const FLAG_SAMPLE_DESCRIPTION_INDEX_PRESENT: u32 = 0x000002;

    /// default_sample_duration が存在することを示すフラグ
    pub const FLAG_DEFAULT_SAMPLE_DURATION_PRESENT: u32 = 0x000008;

    /// default_sample_size が存在することを示すフラグ
    pub const FLAG_DEFAULT_SAMPLE_SIZE_PRESENT: u32 = 0x000010;

    /// default_sample_flags が存在することを示すフラグ
    pub const FLAG_DEFAULT_SAMPLE_FLAGS_PRESENT: u32 = 0x000020;

    /// 継続時間が空であることを示すフラグ
    pub const FLAG_DURATION_IS_EMPTY: u32 = 0x010000;

    /// デフォルトの base_data_offset が moof の先頭であることを示すフラグ
    pub const FLAG_DEFAULT_BASE_IS_MOOF: u32 = 0x020000;
}

impl Encode for TfhdBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += self.track_id.encode(&mut buf[offset..])?;

        if let Some(v) = self.base_data_offset {
            offset += v.encode(&mut buf[offset..])?;
        }
        if let Some(v) = self.sample_description_index {
            offset += v.encode(&mut buf[offset..])?;
        }
        if let Some(v) = self.default_sample_duration {
            offset += v.encode(&mut buf[offset..])?;
        }
        if let Some(v) = self.default_sample_size {
            offset += v.encode(&mut buf[offset..])?;
        }
        if let Some(v) = self.default_sample_flags {
            offset += v.encode(&mut buf[offset..])?;
        }

        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for TfhdBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            let flags = full_header.flags.get();

            let track_id = u32::decode_at(payload, &mut offset)?;

            let base_data_offset = if flags & Self::FLAG_BASE_DATA_OFFSET_PRESENT != 0 {
                Some(u64::decode_at(payload, &mut offset)?)
            } else {
                None
            };

            let sample_description_index =
                if flags & Self::FLAG_SAMPLE_DESCRIPTION_INDEX_PRESENT != 0 {
                    Some(u32::decode_at(payload, &mut offset)?)
                } else {
                    None
                };

            let default_sample_duration = if flags & Self::FLAG_DEFAULT_SAMPLE_DURATION_PRESENT != 0
            {
                Some(u32::decode_at(payload, &mut offset)?)
            } else {
                None
            };

            let default_sample_size = if flags & Self::FLAG_DEFAULT_SAMPLE_SIZE_PRESENT != 0 {
                Some(u32::decode_at(payload, &mut offset)?)
            } else {
                None
            };

            let default_sample_flags = if flags & Self::FLAG_DEFAULT_SAMPLE_FLAGS_PRESENT != 0 {
                Some(SampleFlags::decode_at(payload, &mut offset)?)
            } else {
                None
            };

            let duration_is_empty = flags & Self::FLAG_DURATION_IS_EMPTY != 0;
            let default_base_is_moof = flags & Self::FLAG_DEFAULT_BASE_IS_MOOF != 0;

            Ok((
                Self {
                    track_id,
                    base_data_offset,
                    sample_description_index,
                    default_sample_duration,
                    default_sample_size,
                    default_sample_flags,
                    duration_is_empty,
                    default_base_is_moof,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for TfhdBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for TfhdBox {
    fn full_box_version(&self) -> u8 {
        0
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        let mut flags = 0u32;
        if self.base_data_offset.is_some() {
            flags |= Self::FLAG_BASE_DATA_OFFSET_PRESENT;
        }
        if self.sample_description_index.is_some() {
            flags |= Self::FLAG_SAMPLE_DESCRIPTION_INDEX_PRESENT;
        }
        if self.default_sample_duration.is_some() {
            flags |= Self::FLAG_DEFAULT_SAMPLE_DURATION_PRESENT;
        }
        if self.default_sample_size.is_some() {
            flags |= Self::FLAG_DEFAULT_SAMPLE_SIZE_PRESENT;
        }
        if self.default_sample_flags.is_some() {
            flags |= Self::FLAG_DEFAULT_SAMPLE_FLAGS_PRESENT;
        }
        if self.duration_is_empty {
            flags |= Self::FLAG_DURATION_IS_EMPTY;
        }
        if self.default_base_is_moof {
            flags |= Self::FLAG_DEFAULT_BASE_IS_MOOF;
        }
        FullBoxFlags::new(flags)
    }
}

/// [ISO/IEC 14496-12] TrackFragmentBaseMediaDecodeTimeBox class (親: [`TrafBox`])
///
/// トラックフラグメントのベースデコード時間を格納する。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TfdtBox {
    /// FullBox バージョン (0 または 1)
    ///
    /// version=1 の場合は base_media_decode_time が 64-bit、
    /// version=0 の場合は 32-bit でエンコードされる。
    /// ただし、base_media_decode_time が 32-bit に収まらない場合は、version=0 でも version=1 でエンコードされる。
    /// ラウンドトリップ時に元のバージョンを保持するために使用される。
    ///
    /// 0 と 1 以外の値を設定すると [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    /// [`TfdtBox::decode`] で 0 と 1 以外のバージョンを読むと [`crate::ErrorKind::InvalidData`] を返す
    /// （[`TrafBox`] のデコードでは読み飛ばす）。
    pub version: u8,

    /// このトラックフラグメントの最初のサンプルの DTS
    /// （そのトラックの media timescale 単位）
    pub base_media_decode_time: u64,
}

impl TfdtBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"tfdt");
}

impl Encode for TfdtBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        // バージョンは、64 ビットが必要なときに 1 を返す `full_box_version` ではなく `self.version` を検査し、
        // 値の大きさによらず範囲外のバージョンを拒否する。
        // バッファの長さによってエラー種別が変わらないよう、ヘッダーを書き込む前に検査する。
        check_encode_version("TfdtBox", self.version)?;

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        if self.full_box_version() == 1 {
            offset += self.base_media_decode_time.encode(&mut buf[offset..])?;
        } else {
            let v = u32::try_from(self.base_media_decode_time).map_err(|_| {
                crate::Error::invalid_data(
                    "TfdtBox base_media_decode_time exceeds u32::MAX for version 0",
                )
            })?;
            offset += v.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for TfdtBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            check_decode_version("TfdtBox", full_header.version)?;

            let base_media_decode_time = if full_header.version == 1 {
                u64::decode_at(payload, &mut offset)?
            } else {
                u32::decode_at(payload, &mut offset)? as u64
            };

            Ok((
                Self {
                    version: full_header.version,
                    base_media_decode_time,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for TfdtBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for TfdtBox {
    fn full_box_version(&self) -> u8 {
        // 値が 32-bit に収まらない場合は version=1 が必須
        if self.base_media_decode_time > u32::MAX as u64 {
            1
        } else {
            // それ以外はデコード時に保存されたバージョンを使用
            self.version
        }
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// [ISO/IEC 14496-12] TrackRunBox class (親: [`TrafBox`])
///
/// サンプル情報（サンプル数だけ、またはサンプルごとの値の列）を格納する。
/// フラグによって存在するフィールドが異なる。
///
/// # 事前条件
///
/// [`TrunSamples::PerSample`] の各 [`TrunSample`] の per-sample フィールド (`duration` / `size` / `flags` /
/// `composition_time_offset`) の [`Option`] 有無は run 全体で一致していなければならない
/// （ISO/IEC 14496-12 8.8.8 の `tr_flags` は run 全体共通のため）。
/// 不整合な入力に対して [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
///
/// また、`first_sample_flags` が `Some` のときは、[`TrunSamples::PerSample`] の各 [`TrunSample`] の
/// `flags` を `Some` にしてはならない（ISO/IEC 14496-12:2022 8.8.8.1 が
/// `first-sample-flags-present` と `sample-flags-present` の同時指定を禁じている）。
/// [`TrunSamples::CountOnly`] と空の [`TrunSamples::PerSample`] はサンプルごとの `flags` を
/// 持たないため対象外である。この同時指定の [`Encode::encode`] も
/// [`crate::ErrorKind::InvalidInput`] を返す。
///
/// デコードは既存ファイルを読むため、両方のフラグを持つ `trun` を受理し、
/// サンプルごとの `flags` があればそれを保持する。
/// サンプルごとの `flags` を保持したまま再 encode すると
/// [`crate::ErrorKind::InvalidInput`] になる。
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 8.8.8.1 に基づくものであり、将来の改訂で
/// 変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TrunBox {
    /// この run 内サンプルの基準オフセット（[`TfhdBox`] で決まる基準位置からの相対バイト数）
    pub data_offset: Option<i32>,

    /// 最初のサンプルにだけ適用する [`SampleFlags`]
    ///
    /// このフィールドが `Some` のときは、サンプルごとの [`TrunSample::flags`] を同時に指定できない。
    /// このとき、残りのサンプルのフラグは [`TfhdBox::default_sample_flags`]、次いで
    /// [`crate::boxes::TrexBox::default_sample_flags`] を使う。
    /// `None` のときは、各サンプルの [`TrunSample::flags`] を使い、それがない場合は
    /// [`TfhdBox::default_sample_flags`]、次いで
    /// [`crate::boxes::TrexBox::default_sample_flags`] を使う。
    /// `duration` / `size` / `composition_time_offset` は引き続きサンプルごとの値を使う。
    pub first_sample_flags: Option<SampleFlags>,

    /// この run に含まれるサンプル情報
    pub samples: TrunSamples,
}

impl TrunBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"trun");

    /// data_offset が存在することを示すフラグ
    pub const FLAG_DATA_OFFSET_PRESENT: u32 = 0x000001;

    /// first_sample_flags が存在することを示すフラグ
    pub const FLAG_FIRST_SAMPLE_FLAGS_PRESENT: u32 = 0x000004;

    /// sample_duration が存在することを示すフラグ
    pub const FLAG_SAMPLE_DURATION_PRESENT: u32 = 0x000100;

    /// sample_size が存在することを示すフラグ
    pub const FLAG_SAMPLE_SIZE_PRESENT: u32 = 0x000200;

    /// sample_flags が存在することを示すフラグ
    pub const FLAG_SAMPLE_FLAGS_PRESENT: u32 = 0x000400;

    /// sample_composition_time_offset が存在することを示すフラグ
    pub const FLAG_SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT: u32 = 0x000800;

    fn compute_flags(&self) -> u32 {
        let mut flags = 0u32;
        if self.data_offset.is_some() {
            flags |= Self::FLAG_DATA_OFFSET_PRESENT;
        }
        if self.first_sample_flags.is_some() {
            flags |= Self::FLAG_FIRST_SAMPLE_FLAGS_PRESENT;
        }
        // 件数だけの run は各サンプル行にフィールドがないため、per-sample フラグを立てない
        let TrunSamples::PerSample(samples) = &self.samples else {
            return flags;
        };
        // per-sample フラグは run 全体共通（ISO/IEC 14496-12 8.8.8）。
        // どのサンプルかに Some があればフラグを立てる（uses_version_1 と流儀を揃える）。
        // これで FullBox::full_box_flags 経由で直接呼ばれても決定論的な値を返せる
        // （不整合入力と first_sample_flags の同時指定は Encode::encode が検証して拒否する）。
        if samples.iter().any(|s| s.duration.is_some()) {
            flags |= Self::FLAG_SAMPLE_DURATION_PRESENT;
        }
        if samples.iter().any(|s| s.size.is_some()) {
            flags |= Self::FLAG_SAMPLE_SIZE_PRESENT;
        }
        if samples.iter().any(|s| s.flags.is_some()) {
            flags |= Self::FLAG_SAMPLE_FLAGS_PRESENT;
        }
        if samples.iter().any(|s| s.composition_time_offset.is_some()) {
            flags |= Self::FLAG_SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT;
        }
        flags
    }

    /// 各 per-sample フィールドの `Option` 有無が全サンプルで一致することを検証する
    ///
    /// ISO/IEC 14496-12 8.8.8 の trun では duration / size / flags / composition_time_offset の
    /// 有無フラグ (`tr_flags`) が run 全体で共通のため、サンプルごとに `Some` / `None` が混在する
    /// 入力は表現できない。不整合なら [`crate::ErrorKind::InvalidInput`] を返す。
    /// エラー文言には最初に不整合が検出されたサンプル index とフィールド名が含まれる。
    fn validate_sample_option_consistency(&self) -> Result<()> {
        // 件数だけの run はサンプル行の値を持たないため、不整合になりえない
        let TrunSamples::PerSample(samples) = &self.samples else {
            return Ok(());
        };
        let Some(first) = samples.first() else {
            return Ok(());
        };
        let has_duration = first.duration.is_some();
        let has_size = first.size.is_some();
        let has_flags = first.flags.is_some();
        let has_composition_time_offset = first.composition_time_offset.is_some();

        // enumerate() の index は samples 全体（先頭を含む）を基準とする
        for (index, sample) in samples.iter().enumerate().skip(1) {
            // どのフィールドで最初に不整合を見つけたかを（先頭側 / 当該サンプル側の Some/None つきで）報告する
            let mismatch = if sample.duration.is_some() != has_duration {
                Some(("duration", has_duration, sample.duration.is_some()))
            } else if sample.size.is_some() != has_size {
                Some(("size", has_size, sample.size.is_some()))
            } else if sample.flags.is_some() != has_flags {
                Some(("flags", has_flags, sample.flags.is_some()))
            } else if sample.composition_time_offset.is_some() != has_composition_time_offset {
                Some((
                    "composition_time_offset",
                    has_composition_time_offset,
                    sample.composition_time_offset.is_some(),
                ))
            } else {
                None
            };
            if let Some((field, expected_some, got_some)) = mismatch {
                let presence = |is_some: bool| if is_some { "Some" } else { "None" };
                return Err(Error::invalid_input(format!(
                    "TrunBox sample {index} has inconsistent Option presence for {field}: sample 0 is {}, sample {index} is {}",
                    presence(expected_some),
                    presence(got_some),
                )));
            }
        }
        Ok(())
    }

    /// `first_sample_flags` とサンプルごとの `flags` が同時に指定されていないことを検証する
    ///
    /// ISO/IEC 14496-12:2022 8.8.8.1 は `first-sample-flags-present` と
    /// `sample-flags-present` の同時指定を禁じている。`first_sample_flags` が `Some` で、
    /// [`TrunSamples::PerSample`] のいずれかのサンプルの `flags` が `Some` なら
    /// [`crate::ErrorKind::InvalidInput`] を返す。
    fn validate_first_sample_flags(&self) -> Result<()> {
        if self.first_sample_flags.is_none() {
            return Ok(());
        }
        let TrunSamples::PerSample(samples) = &self.samples else {
            return Ok(());
        };
        if samples.iter().any(|sample| sample.flags.is_some()) {
            return Err(Error::invalid_input(
                "TrunBox cannot specify both first_sample_flags and per-sample flags",
            ));
        }
        Ok(())
    }

    /// version 1 が必要かどうかを判定する
    ///
    /// version 0 の `composition_time_offset` は `0..=u32::MAX`、
    /// version 1 は `i32::MIN..=i32::MAX` を許容する（ISO/IEC 14496-12 8.8.8）。
    /// いずれかのサンプルが負値を含む場合は version 1 が必須。
    /// 負値と `> i32::MAX` の値が同一 `TrunBox` に混在した場合は
    /// どちらのバージョンでも表現できないため、encode 時にエラーとして扱う。
    fn uses_version_1(&self) -> bool {
        match &self.samples {
            // 件数だけの run は composition_time_offset を持たないため、version 0 で表現できる
            TrunSamples::CountOnly(_) => false,
            TrunSamples::PerSample(samples) => samples
                .iter()
                .any(|s| s.composition_time_offset.is_some_and(|offset| offset < 0)),
        }
    }
}

impl Encode for TrunBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        // FullBoxHeader 書き込み時に compute_flags() が呼ばれるため、
        // 不整合入力と first_sample_flags の同時指定ではヘッダへ不正フラグを書く前に検証して拒否する。
        self.validate_sample_option_consistency()?;
        self.validate_first_sample_flags()?;

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;

        let flags = self.compute_flags();

        // sample_count
        let (sample_count, samples) = match &self.samples {
            // 件数だけの run はサンプル行を書かない（各行にフィールドがないため）
            TrunSamples::CountOnly(sample_count) => (*sample_count, &[][..]),
            TrunSamples::PerSample(samples) => {
                let sample_count = u32::try_from(samples.len())
                    .map_err(|_| Error::invalid_data("TrunBox sample count exceeds u32::MAX"))?;
                (sample_count, samples.as_slice())
            }
        };
        offset += sample_count.encode(&mut buf[offset..])?;

        if let Some(v) = self.data_offset {
            offset += v.encode(&mut buf[offset..])?;
        }
        if let Some(v) = self.first_sample_flags {
            offset += v.encode(&mut buf[offset..])?;
        }

        let version = self.full_box_version();

        for sample in samples {
            if flags & Self::FLAG_SAMPLE_DURATION_PRESENT != 0 {
                offset += sample.duration.unwrap_or(0).encode(&mut buf[offset..])?;
            }
            if flags & Self::FLAG_SAMPLE_SIZE_PRESENT != 0 {
                offset += sample.size.unwrap_or(0).encode(&mut buf[offset..])?;
            }
            if flags & Self::FLAG_SAMPLE_FLAGS_PRESENT != 0 {
                offset += sample
                    .flags
                    .unwrap_or(SampleFlags::empty())
                    .encode(&mut buf[offset..])?;
            }
            if flags & Self::FLAG_SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT != 0 {
                // ISO/IEC 14496-12 8.8.8: version 0 は unsigned 32-bit、version 1 は signed 32-bit で
                // sample_composition_time_offset を書き出す。範囲外は「そもそも trun に書けない値」なので
                // Encode 時点で invalid_input として弾き、境界検証を trun encode に一本化する。
                let cto = sample.composition_time_offset.unwrap_or(0);
                if version == 1 {
                    let cto = i32::try_from(cto).map_err(|_| {
                        Error::invalid_input(format!(
                            "trun version 1 requires composition_time_offset to be in i32 range, got {cto}"
                        ))
                    })?;
                    offset += cto.encode(&mut buf[offset..])?;
                } else {
                    let cto = u32::try_from(cto).map_err(|_| {
                        Error::invalid_input(format!(
                            "trun version 0 requires composition_time_offset to be in u32 range, got {cto}"
                        ))
                    })?;
                    offset += cto.encode(&mut buf[offset..])?;
                }
            }
        }

        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for TrunBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            let flags = full_header.flags.get();
            let version = full_header.version;

            let sample_count = u32::decode_at(payload, &mut offset)?;

            let data_offset = if flags & Self::FLAG_DATA_OFFSET_PRESENT != 0 {
                Some(i32::decode_at(payload, &mut offset)?)
            } else {
                None
            };

            let first_sample_flags = if flags & Self::FLAG_FIRST_SAMPLE_FLAGS_PRESENT != 0 {
                Some(SampleFlags::decode_at(payload, &mut offset)?)
            } else {
                None
            };

            // サンプル行 1 つあたりのバイト数。0 なら件数だけの形式にし、
            // そうでなければサンプル行が残りのペイロードに収まるかの確認に使う
            let bytes_per_sample = {
                let mut size = 0usize;
                if flags & Self::FLAG_SAMPLE_DURATION_PRESENT != 0 {
                    size += 4;
                }
                if flags & Self::FLAG_SAMPLE_SIZE_PRESENT != 0 {
                    size += 4;
                }
                if flags & Self::FLAG_SAMPLE_FLAGS_PRESENT != 0 {
                    size += 4;
                }
                if flags & Self::FLAG_SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT != 0 {
                    size += 4;
                }
                size
            };

            let samples = if bytes_per_sample == 0 || sample_count == 0 {
                // 各サンプル行にフィールドがない場合と、行が 0 個の場合は、サンプル数だけを保持する。
                // 行を実体化しないので、ボックスのメモリはサンプル数に比例しない。
                // ISO/IEC 14496-12:2015 の 8.8.8 では行の内容が tr_flags だけで決まるため、
                // 行にフィールドがない場合のサンプル数は trun や moof のバイト長からは制約されない。
                // なお、ここでの扱いは ISO/IEC 14496-12:2015 に基づくものであり、将来の改訂で変わる可能性がある。
                //
                // 上限の値は、行を実体化していたときの受理範囲を変えないために残しているもので、
                // 仕様から決まる値ではない。trun 1 つあたりの受理範囲であり、デマルチプレクサーは
                // 別途、1 回に処理するメディアセグメントから展開するサンプルの総数を
                // 入力の長さ以下かつサンプル数の予算以下に制限する
                const MAX_SAMPLES_WITHOUT_DATA: u32 = 16_777_216;
                if sample_count > MAX_SAMPLES_WITHOUT_DATA {
                    return Err(Error::invalid_data(
                        "TrunBox sample_count exceeds maximum allowed when no per-sample data is present",
                    ));
                }
                TrunSamples::CountOnly(sample_count)
            } else {
                // 行が残りのペイロードに収まることを先に確認する。
                // この分岐では bytes_per_sample が 4 以上なので、0 除算にならない
                let remaining = payload.len().saturating_sub(offset);
                if sample_count as usize > remaining / bytes_per_sample {
                    return Err(Error::invalid_data(
                        "TrunBox sample_count exceeds available payload",
                    ));
                }

                let mut samples = Vec::new();
                for _ in 0..sample_count {
                    let duration = if flags & Self::FLAG_SAMPLE_DURATION_PRESENT != 0 {
                        Some(u32::decode_at(payload, &mut offset)?)
                    } else {
                        None
                    };

                    let size = if flags & Self::FLAG_SAMPLE_SIZE_PRESENT != 0 {
                        Some(u32::decode_at(payload, &mut offset)?)
                    } else {
                        None
                    };

                    let sample_flags = if flags & Self::FLAG_SAMPLE_FLAGS_PRESENT != 0 {
                        Some(SampleFlags::decode_at(payload, &mut offset)?)
                    } else {
                        None
                    };

                    // ISO/IEC 14496-12 8.8.8 では version 0 の sample_composition_time_offset は
                    // unsigned 32-bit（`0..=u32::MAX`）、version 1 は signed 32-bit（`i32::MIN..=i32::MAX`）。
                    // どちらの版も同じ Rust 型で表現できるよう、内部保持は i64 とする。
                    let composition_time_offset =
                        if flags & Self::FLAG_SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT != 0 {
                            if version == 1 {
                                Some(i64::from(i32::decode_at(payload, &mut offset)?))
                            } else {
                                Some(i64::from(u32::decode_at(payload, &mut offset)?))
                            }
                        } else {
                            None
                        };

                    samples.push(TrunSample {
                        duration,
                        size,
                        flags: sample_flags,
                        composition_time_offset,
                    });
                }
                TrunSamples::PerSample(samples)
            };

            Ok((
                Self {
                    data_offset,
                    first_sample_flags,
                    samples,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for TrunBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for TrunBox {
    fn full_box_version(&self) -> u8 {
        if self.uses_version_1() { 1 } else { 0 }
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(self.compute_flags())
    }
}

/// [`TrunBox`] に含まれるサンプル情報
///
/// ISO/IEC 14496-12:2015 の 8.8.8 では、`trun` の各サンプル行に含まれるフィールドは
/// run 全体に共通の `tr_flags` で決まり、行にフィールドが 1 つもないこともある。
/// その場合は行の値を持たず、サンプル数だけを [`TrunSamples::CountOnly`] で保持する。
/// なお、ここでの扱いは ISO/IEC 14496-12:2015 に基づくものであり、将来の改訂で変わる可能性がある。
///
/// # エンコードとデコード
///
/// - 全フィールドが `None` の [`TrunSamples::PerSample`]（空の配列を含む）は、同じ件数の
///   [`TrunSamples::CountOnly`] と同じバイト列にエンコードされる。そのため、そのような
///   [`TrunSamples::PerSample`] はエンコードしてデコードすると [`TrunSamples::CountOnly`] になり、
///   元の値とは等しくならない
/// - デコードは、`tr_flags` にサンプルごとのフィールドのフラグが 1 つも立っていない `trun` と、
///   `sample_count` が 0 の `trun` に対して [`TrunSamples::CountOnly`] を返し、
///   それ以外の `trun` に対して [`TrunSamples::PerSample`] を返す
/// - デコードは、サンプルごとのフィールドのフラグが 1 つも立っていない `trun` の `sample_count` が
///   16,777,216 を超える場合に
///   [`crate::ErrorKind::InvalidData`] を返す。エンコードはこの上限を検査しないため、上限を超える件数の
///   [`TrunSamples::CountOnly`] をエンコードしたバイト列は、このクレートではデコードできない
/// - この上限は `trun` 1 つあたりの受理範囲であり、[`crate::demux::Fmp4SegmentDemuxer`] と
///   [`crate::demux::Fmp4FileDemuxer`] が 1 回に処理するメディアセグメントから展開するサンプルの
///   総数を、入力の長さ（前者は `data` のバイト数、後者は `moof` 先頭から `mdat` 末尾までの
///   バイト数）以下かつサンプル数の予算以下に制限するのとは別である
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TrunSamples {
    /// サンプルごとのフィールドを持たない run のサンプル数
    ///
    /// エンコードでは [`TrunBox::FLAG_SAMPLE_DURATION_PRESENT`]、[`TrunBox::FLAG_SAMPLE_SIZE_PRESENT`]、
    /// [`TrunBox::FLAG_SAMPLE_FLAGS_PRESENT`]、[`TrunBox::FLAG_SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT`] を
    /// いずれも立てず、サンプル行を書かない。
    /// 各サンプルの尺・サイズ・フラグは [`TfhdBox`]、次いで [`crate::boxes::TrexBox`] の既定値を使い、
    /// 先頭サンプルのフラグは [`TrunBox::first_sample_flags`] があればそれを使う。
    /// `composition_time_offset` には既定値がないため、各サンプルは `composition_time_offset` を持たない。
    ///
    /// デコードは `sample_count` が 0 の `trun` もこの形で返す。この場合、`tr_flags` に立っていた
    /// サンプルごとのフィールドのフラグは保持しない
    CountOnly(u32),

    /// サンプル行の値の列
    ///
    /// 各要素の per-sample フィールドの [`Option`] の有無は揃える必要がある（[`TrunBox`] の「事前条件」を参照）
    PerSample(Vec<TrunSample>),
}

/// [`TrunSamples::PerSample`] の 1 サンプル分のサンプル情報
///
/// per-sample フィールドの [`Option`] 有無は run 全体で一致していなければならない
/// （詳細は [`TrunBox`] の「事前条件」を参照）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TrunSample {
    /// このサンプルの尺（media timescale 単位）。省略時は
    /// [`TfhdBox::default_sample_duration`] または [`crate::boxes::TrexBox::default_sample_duration`] を使う
    pub duration: Option<u32>,

    /// このサンプルのサイズ（バイト数）。省略時は
    /// [`TfhdBox::default_sample_size`] または [`crate::boxes::TrexBox::default_sample_size`] を使う
    pub size: Option<u32>,

    /// このサンプルの [`SampleFlags`]。省略時は既定値（[`TfhdBox::default_sample_flags`] 等）を使う
    ///
    /// [`TrunBox::first_sample_flags`] が `Some` のときは `Some` にできない
    /// （[`TrunBox`] の「事前条件」を参照）。
    pub flags: Option<SampleFlags>,

    /// このサンプルの CTS - DTS（media timescale 単位）
    ///
    /// `trun` version 0 は `0..=u32::MAX`（非負）、version 1 は `i32::MIN..=i32::MAX`（符号あり）を仕様上許容する。
    /// 表現力を [`crate::boxes::CttsEntry::sample_offset`] と揃えるため `i64` で保持する。
    /// encode 時に版を自動選択し、両版いずれでも表現できない値が含まれる場合はエラーになる。
    pub composition_time_offset: Option<i64>,
}

/// [ISO/IEC 14496-12] SegmentTypeBox class
///
/// メディアセグメントの種別とブランドを示すボックス。
/// フィールドの構成は `ftyp` と同じで、セグメントの先頭に置く。
///
/// # NOTE
///
/// ISO/IEC 14496-12:2022 8.16.2 は、`styp` をセグメントの先頭ボックスと定め、
/// 先頭以外に現れた `styp` は受信側が無視してよいとしている。
/// なお、この扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StypBox {
    /// このセグメントの主要な準拠仕様を示すブランド
    pub major_brand: Brand,

    /// `major_brand` のマイナーバージョン
    pub minor_version: u32,

    /// このセグメントが同時に満たすブランド群（`major_brand` を含めた列挙）
    pub compatible_brands: Vec<Brand>,
}

impl StypBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"styp");
}

impl Encode for StypBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        // フィールドの並びは ISO/IEC 14496-12:2022 8.16.2 が定める styp の構文
        // （major_brand / minor_version / compatible_brands）に従う。
        // なお、ここでの扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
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

impl Decode for StypBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let major_brand = Brand::decode_at(payload, &mut offset)?;
            let minor_version = u32::decode_at(payload, &mut offset)?;

            // ISO/IEC 14496-12:2022 8.16.2 の compatible_brands は 4 バイトのブランドの列である。
            // 端数がある場合はブランドの列として解釈できないため、
            // `Brand` のデコードが返す InsufficientBuffer ではなく InvalidData にする。
            // なお、ここでの扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
            if (payload.len() - offset) % 4 != 0 {
                return Err(Error::invalid_data(
                    "styp compatible_brands size is not a multiple of 4",
                ));
            }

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

impl BaseBox for StypBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

/// [ISO/IEC 14496-12] SegmentIndexBox class
///
/// セグメントインデックスボックス。DASH などで使用される。
/// メディアセグメントへの参照情報を格納する。
///
/// `referenced_size` が 31 ビットを超える、または `sap_type` が 3 ビットを超える参照を含む場合、
/// [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SidxBox {
    /// 参照対象のストリーム識別子（通常は対応する `tkhd` の `track_id`）
    pub reference_id: u32,

    /// その sidx が定める独立したタイムスケール定義（1 秒あたりの時間単位数）。
    ///
    /// [`SidxBox::earliest_presentation_time`] や [`SidxReference::subsegment_duration`] は
    /// この単位で表す。movie 全体の [`crate::boxes::MvhdBox::timescale`] や
    /// トラック固有の [`crate::boxes::MdhdBox::timescale`] とは別系統である
    pub timescale: u32,

    /// この sidx が指し示す最初のサブセグメントの CTS 相当（[`SidxBox::timescale`] 単位）
    pub earliest_presentation_time: u64,

    /// この sidx 直後から最初のサブセグメント先頭までのバイト数
    pub first_offset: u64,

    /// この sidx が保持するサブセグメント参照列
    pub references: Vec<SidxReference>,
}

impl SidxBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"sidx");
}

impl Encode for SidxBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        // ISO/IEC 14496-12:2022 の 8.16.3.2 では、referenced_size は unsigned int(31)、
        // SAP_type は unsigned int(3) である。8.16.3.3 では SAP_type の 7 が予約値だが、
        // 3 ビットに収まるため受理する。範囲外の値をマスクせずエラーにする。
        // ヘッダーを書き込む前に全参照を検査し、バッファ長によってエラー種別が変わらない
        // ようにする。将来の改訂で仕様が変わる可能性がある。
        for reference in &self.references {
            if reference.referenced_size > 0x7FFF_FFFF {
                return Err(Error::invalid_input(format!(
                    "SidxBox referenced_size exceeds 31 bits: {}",
                    reference.referenced_size
                )));
            }
            if reference.sap_type > 0x7 {
                return Err(Error::invalid_input(format!(
                    "SidxBox sap_type exceeds 3 bits: {}",
                    reference.sap_type
                )));
            }
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;

        offset += self.reference_id.encode(&mut buf[offset..])?;
        offset += self.timescale.encode(&mut buf[offset..])?;

        if self.full_box_version() == 1 {
            offset += self.earliest_presentation_time.encode(&mut buf[offset..])?;
            offset += self.first_offset.encode(&mut buf[offset..])?;
        } else {
            let ept = u32::try_from(self.earliest_presentation_time).map_err(|_| {
                crate::Error::invalid_data(
                    "SidxBox earliest_presentation_time exceeds u32::MAX for version 0",
                )
            })?;
            let fo = u32::try_from(self.first_offset).map_err(|_| {
                crate::Error::invalid_data("SidxBox first_offset exceeds u32::MAX for version 0")
            })?;
            offset += ept.encode(&mut buf[offset..])?;
            offset += fo.encode(&mut buf[offset..])?;
        }

        // reserved (16 bits)
        offset += 0u16.encode(&mut buf[offset..])?;

        // reference_count
        let reference_count = u16::try_from(self.references.len())
            .map_err(|_| crate::Error::invalid_data("SidxBox reference count exceeds u16::MAX"))?;
        offset += reference_count.encode(&mut buf[offset..])?;

        for reference in &self.references {
            // reference_type (1 bit) | referenced_size (31 bits)
            let first_word = ((reference.reference_type as u32) << 31) | reference.referenced_size;
            offset += first_word.encode(&mut buf[offset..])?;

            offset += reference.subsegment_duration.encode(&mut buf[offset..])?;

            // starts_with_sap (1 bit) | sap_type (3 bits) | sap_delta_time (28 bits)
            // sap_delta_time は 28 ビットにマスクする。値の検査は行わない。
            let third_word = ((reference.starts_with_sap as u32) << 31)
                | ((reference.sap_type as u32) << 28)
                | (reference.sap_delta_time & 0x0FFFFFFF);
            offset += third_word.encode(&mut buf[offset..])?;
        }

        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for SidxBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            let version = full_header.version;

            let reference_id = u32::decode_at(payload, &mut offset)?;
            let timescale = u32::decode_at(payload, &mut offset)?;

            let (earliest_presentation_time, first_offset) = if version == 1 {
                let ept = u64::decode_at(payload, &mut offset)?;
                let fo = u64::decode_at(payload, &mut offset)?;
                (ept, fo)
            } else {
                let ept = u32::decode_at(payload, &mut offset)? as u64;
                let fo = u32::decode_at(payload, &mut offset)? as u64;
                (ept, fo)
            };

            // reserved (16 bits)
            let _reserved = u16::decode_at(payload, &mut offset)?;

            let reference_count = u16::decode_at(payload, &mut offset)?;

            // 各 reference は 12 バイト (3 x u32)
            let required_bytes = usize::from(reference_count) * 12;
            if offset + required_bytes > payload.len() {
                return Err(crate::Error::invalid_data(
                    "SidxBox reference_count exceeds remaining payload",
                ));
            }

            let mut references = Vec::new();
            for _ in 0..reference_count {
                let first_word = u32::decode_at(payload, &mut offset)?;
                let reference_type = (first_word >> 31) != 0;
                let referenced_size = first_word & 0x7FFFFFFF;

                let subsegment_duration = u32::decode_at(payload, &mut offset)?;

                let third_word = u32::decode_at(payload, &mut offset)?;
                let starts_with_sap = (third_word >> 31) != 0;
                let sap_type = ((third_word >> 28) & 0x7) as u8;
                let sap_delta_time = third_word & 0x0FFFFFFF;

                references.push(SidxReference {
                    reference_type,
                    referenced_size,
                    subsegment_duration,
                    starts_with_sap,
                    sap_type,
                    sap_delta_time,
                });
            }

            Ok((
                Self {
                    reference_id,
                    timescale,
                    earliest_presentation_time,
                    first_offset,
                    references,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for SidxBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for SidxBox {
    fn full_box_version(&self) -> u8 {
        if self.earliest_presentation_time > u32::MAX as u64 || self.first_offset > u32::MAX as u64
        {
            1
        } else {
            0
        }
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// [`SidxBox`] の参照情報
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SidxReference {
    /// true の場合は sidx への参照、false の場合はメディアセグメントへの参照
    pub reference_type: bool,
    /// 参照先のサイズ（バイト）
    ///
    /// ISO/IEC 14496-12:2022 の 8.16.3.2 では `unsigned int(31)` である。
    /// 31 ビットを超える値を設定すると [`SidxBox`] の [`Encode::encode`] は
    /// [`crate::ErrorKind::InvalidInput`] を返す。
    pub referenced_size: u32,
    /// サブセグメントの継続時間（[`SidxBox::timescale`] 単位）
    pub subsegment_duration: u32,
    /// SAP で始まるかどうか
    pub starts_with_sap: bool,
    /// SAP の種類 (0-7)
    ///
    /// ISO/IEC 14496-12:2022 の 8.16.3.2 では `unsigned int(3)` であり、
    /// 8.16.3.3 では 7 が予約値とされている。7 は 3 ビットに収まるため受理し、
    /// 8 以上を設定すると [`SidxBox`] の [`Encode::encode`] は
    /// [`crate::ErrorKind::InvalidInput`] を返す。
    pub sap_type: u8,
    /// SAP までのデルタ時間（[`SidxBox::timescale`] 単位）
    pub sap_delta_time: u32,
}

/// [ISO/IEC 14496-12] ProducerReferenceTimeBox class
///
/// プロデューサーの参照時刻を保持するボックス。
/// 直後に続く `moof` の生成時刻と、対応するメディア時刻を関連付ける。
///
/// version 0 では `media_time` が 32 bit、version 1 では 64 bit になる。
/// flags は仕様で定義されたビットフラグをそのまま保持する。
///
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 の 8.16.5 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PrftBox {
    /// このボックスの FullBox version (0 または 1)
    pub version: u8,

    /// このボックスの FullBox flags
    pub flags: FullBoxFlags,

    /// 参照対象のトラック ID
    pub reference_track_id: u32,

    /// NTP 形式の UTC 時刻
    pub ntp_timestamp: u64,

    /// `ntp_timestamp` に対応するメディア時刻
    ///
    /// version 0 では 32 bit に収まる必要がある。
    pub media_time: u64,
}

impl PrftBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"prft");
}

impl Encode for PrftBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        if self.version > 1 {
            return Err(Error::invalid_input(format!(
                "PrftBox version must be 0 or 1, got {}",
                self.version
            )));
        }
        if self.flags.get() > 0x00FF_FFFF {
            return Err(Error::invalid_input(
                "PrftBox flags exceeds the 24-bit FullBox flags field",
            ));
        }
        if self.version == 0 && self.media_time > u32::MAX as u64 {
            return Err(Error::invalid_input(
                "PrftBox media_time exceeds u32::MAX for version 0",
            ));
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += self.reference_track_id.encode(&mut buf[offset..])?;
        offset += self.ntp_timestamp.encode(&mut buf[offset..])?;
        if self.version == 0 {
            offset += (self.media_time as u32).encode(&mut buf[offset..])?;
        } else {
            offset += self.media_time.encode(&mut buf[offset..])?;
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for PrftBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            if full_header.version > 1 {
                return Err(Error::invalid_data(format!(
                    "Unsupported PrftBox version: {}",
                    full_header.version
                )));
            }

            let reference_track_id = u32::decode_at(payload, &mut offset)?;
            let ntp_timestamp = u64::decode_at(payload, &mut offset)?;
            let media_time = if full_header.version == 0 {
                u64::from(u32::decode_at(payload, &mut offset)?)
            } else {
                u64::decode_at(payload, &mut offset)?
            };
            if offset != payload.len() {
                return Err(Error::invalid_data("PrftBox has trailing bytes"));
            }

            Ok((
                Self {
                    version: full_header.version,
                    flags: full_header.flags,
                    reference_track_id,
                    ntp_timestamp,
                    media_time,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for PrftBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for PrftBox {
    fn full_box_version(&self) -> u8 {
        self.version
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        self.flags
    }
}

/// [ISO/IEC 14496-12] SubsegmentIndexBox class
///
/// サブセグメントのレベルごとのバイト範囲を保持するボックス。
/// 直前の `sidx` が指すサブセグメントの構造を記述する。
///
/// `subsegment_count` と直前の `sidx` の `reference_count` の一致は、
/// このボックス単体では検証しない。
///
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 の 8.16.4 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SsixBox {
    /// サブセグメントごとのレベル範囲
    pub subsegments: Vec<SsixSubsegment>,
}

impl SsixBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"ssix");
}

impl Encode for SsixBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        if self.subsegments.is_empty() {
            return Err(Error::invalid_input(
                "SsixBox must contain at least one subsegment",
            ));
        }
        let subsegment_count = u32::try_from(self.subsegments.len())
            .map_err(|_| Error::invalid_input("SsixBox subsegment count exceeds u32::MAX"))?;
        // 書き込みを始める前に範囲と件数をすべて確認し、途中まで書き込んだ状態でエラーにしない
        for subsegment in &self.subsegments {
            if subsegment.ranges.len() < 2 {
                return Err(Error::invalid_input(
                    "SsixBox range_count must be 2 or greater",
                ));
            }
            if u32::try_from(subsegment.ranges.len()).is_err() {
                return Err(Error::invalid_input("SsixBox range count exceeds u32::MAX"));
            }
            for range in &subsegment.ranges {
                if range.range_size > 0x00FF_FFFF {
                    return Err(Error::invalid_input("SsixBox range_size exceeds 24 bits"));
                }
            }
        }

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += subsegment_count.encode(&mut buf[offset..])?;
        for subsegment in &self.subsegments {
            let range_count = u32::try_from(subsegment.ranges.len())
                .expect("bug: SsixBox range count was validated before writing");
            offset += range_count.encode(&mut buf[offset..])?;
            for range in &subsegment.ranges {
                offset += range.level.encode(&mut buf[offset..])?;
                let bytes = range.range_size.to_be_bytes();
                offset += bytes[1..].encode(&mut buf[offset..])?;
            }
        }
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for SsixBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            if full_header.version != 0 {
                return Err(Error::invalid_data(format!(
                    "Unsupported SsixBox version: {}",
                    full_header.version
                )));
            }
            if full_header.flags.get() != 0 {
                return Err(Error::invalid_data("SsixBox flags must be 0"));
            }

            let subsegment_count = u32::decode_at(payload, &mut offset)?;
            let subsegment_count = usize::try_from(subsegment_count)
                .map_err(|_| Error::invalid_data("SsixBox subsegment count exceeds usize::MAX"))?;
            if subsegment_count == 0 {
                return Err(Error::invalid_data(
                    "SsixBox must contain at least one subsegment",
                ));
            }
            // 各サブセグメントは少なくとも range_count の 4 バイトを持つ。
            if subsegment_count > (payload.len() - offset) / 4 {
                return Err(Error::invalid_data(
                    "SsixBox subsegment count exceeds available payload",
                ));
            }

            let mut subsegments = Vec::new();
            for _ in 0..subsegment_count {
                let range_count = u32::decode_at(payload, &mut offset)?;
                let range_count = usize::try_from(range_count)
                    .map_err(|_| Error::invalid_data("SsixBox range count exceeds usize::MAX"))?;
                if range_count < 2 {
                    return Err(Error::invalid_data(
                        "SsixBox range_count must be 2 or greater",
                    ));
                }
                // 各 range は level (1 バイト) + range_size (3 バイト) の 4 バイト。
                if range_count > (payload.len() - offset) / 4 {
                    return Err(Error::invalid_data(
                        "SsixBox range count exceeds available payload",
                    ));
                }

                let mut ranges = Vec::new();
                for _ in 0..range_count {
                    let level = u8::decode_at(payload, &mut offset)?;
                    let range_size = decode_variable_uint(payload, &mut offset, 3)?;
                    ranges.push(SsixRange { level, range_size });
                }
                subsegments.push(SsixSubsegment { ranges });
            }
            if offset != payload.len() {
                return Err(Error::invalid_data("SsixBox has trailing bytes"));
            }

            Ok((Self { subsegments }, header.external_size() + payload.len()))
        })
    }
}

impl BaseBox for SsixBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for SsixBox {
    fn full_box_version(&self) -> u8 {
        0
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// [`SsixBox`] のサブセグメント 1 個分のレベル範囲
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SsixSubsegment {
    /// このサブセグメントを構成するレベル範囲
    pub ranges: Vec<SsixRange>,
}

/// [`SsixBox`] のレベル範囲
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SsixRange {
    /// レベル番号
    pub level: u8,

    /// このレベルのバイト範囲の大きさ
    ///
    /// 3 バイトのフィールドに格納するため、`0x00FF_FFFF` 以下でなければならない。
    pub range_size: u32,
}

/// [ISO/IEC 14496-12] MovieFragmentRandomAccessBox class
///
/// ムービーフラグメントのランダムアクセス情報を格納するボックス。
/// ファイルの末尾に配置される。
///
/// デコード時、このライブラリが対応しないバージョン（0 と 1 以外）の `tfra` は読み飛ばし、
/// [`MfraBox::tfra_boxes`] にも [`MfraBox::unknown_boxes`] にも含めない。
/// ただし、そうした `tfra` のサイズが 0 の場合は [`crate::ErrorKind::InvalidData`] を返す。
/// また、`tfra` と `mfro` 以外の子ボックスのうち、サイズが 0 のものは
/// [`crate::ErrorKind::InvalidData`] を返す。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MfraBox {
    /// トラックごとに 0 個または 1 個の `tfra` ボックス（ランダムアクセスエントリー列）
    ///
    /// このライブラリの `Fmp4SegmentMuxer::mfra_bytes` は、同期サンプルが 1 件も無い
    /// トラックの `tfra` を書き出さない。`tfra` が無いことは
    /// 全サンプルが同期サンプルであることを意味しない
    /// (ISO/IEC 14496-12:2022 の 8.8.10.1)。なお、この扱いは将来の改訂で変わる可能性がある。
    pub tfra_boxes: Vec<TfraBox>,

    /// `tfra` と `mfro` 以外の子ボックス群（未知の box_type を含む）
    ///
    /// 対応しないバージョンの `tfra` は含まない。
    pub unknown_boxes: Vec<UnknownBox>,

    /// 末尾に配置される必須の `mfro` ボックス（仕様上は親の `mfra` 全体のバイト数を持つ）
    ///
    /// デコード時は入力の `mfro.size` の値をそのまま保持する。
    /// エンコード時は `mfro_box.size` の値を使わず、エンコード後の `mfra` 全体のバイト数を
    /// `mfro.size` に書き込む。
    /// このため入力の `mfro.size` が実サイズと異なる場合、decode → encode → decode で
    /// `mfro_box.size` の値は変わる。
    pub mfro_box: MfroBox,
}

impl MfraBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"mfra");
}

impl Encode for MfraBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        for b in &self.tfra_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        for b in &self.unknown_boxes {
            offset += b.encode(&mut buf[offset..])?;
        }

        // ISO/IEC 14496-12:2015 8.8.11.3 では、mfro.size は親の mfra ボックス全体のバイト数を表す。
        // なお、ここでの扱いは ISO/IEC 14496-12:2015 に基づくものであり、将来の改訂で変わる可能性がある。
        //
        // self.mfro_box.size はデコード元の値や利用者が設定した値であり、エンコード後の実サイズと
        // 一致する保証がない（未対応バージョンの tfra を読み飛ばした場合や、複数ある mfro の
        // 先頭を捨てた場合、64 ビットサイズのヘッダーの 32 ビット化で出力が短くなる）ため使わない。
        // mfra のサイズは書き終えるまで確定しないので、size = 0 で mfro を書いてから上書きする。
        offset += MfroBox { size: 0 }.encode(&mut buf[offset..])?;
        header.finalize_box_size(&mut buf[..offset])?;

        // finalize_box_size は mfra 全体のサイズが通常ヘッダー（32 ビットの size）に収まる場合だけ成功する
        let mfra_size = u32::try_from(offset)
            .expect("mfra box size must fit in u32 after finalize_box_size succeeds");

        // mfro のペイロードは FullBox ヘッダー（4 バイト）の後に 32 ビットの size が続く固定長なので、
        // mfra の末尾 4 バイトが mfro.size フィールドにあたる
        let mfro_size_offset = offset - size_of::<u32>();
        mfra_size.encode(&mut buf[mfro_size_offset..offset])?;
        Ok(offset)
    }
}

impl Decode for MfraBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let mut tfra_boxes = Vec::new();
            let mut unknown_boxes = Vec::new();
            let mut mfro_box = None;

            while offset < payload.len() {
                let (child_header, _) = BoxHeader::decode(&payload[offset..])?;
                // 未対応バージョンの tfra は `TfraBox::decode` がエラーにするため、その前に読み飛ばす
                if child_header.box_type == TfraBox::TYPE
                    && let Some(child_size) = unsupported_version_child_size(&payload[offset..])?
                {
                    offset += child_size;
                    continue;
                }
                match child_header.box_type {
                    TfraBox::TYPE => {
                        let (b, n) = TfraBox::decode(&payload[offset..])?;
                        tfra_boxes.push(b);
                        offset += n;
                    }
                    MfroBox::TYPE => {
                        let (b, n) = MfroBox::decode(&payload[offset..])?;
                        mfro_box = Some(b);
                        offset += n;
                    }
                    _ => {
                        // 未知のボックスはほかのコンテナと同じく unknown_boxes に保持する
                        unknown_boxes.push(UnknownBox::decode_at(payload, &mut offset)?);
                    }
                }
            }

            let mfro_box = mfro_box.ok_or_else(|| {
                crate::Error::invalid_data("Missing mandatory 'mfro' box in 'mfra' box")
            })?;

            Ok((
                Self {
                    tfra_boxes,
                    unknown_boxes,
                    mfro_box,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for MfraBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(
            self.tfra_boxes
                .iter()
                .map(as_box_object)
                .chain(self.unknown_boxes.iter().map(as_box_object))
                .chain(core::iter::once(as_box_object(&self.mfro_box))),
        )
    }
}

/// [ISO/IEC 14496-12] TrackFragmentRandomAccessBox class
///
/// トラックフラグメントのランダムアクセス情報を格納するボックス。
///
/// # 事前条件
///
/// 各エントリーの `traf_number`、`trun_number`、`sample_number`（仕様上の `sample_delta`）は、それぞれ
/// [`TfraBox::length_size_of_traf_num`]、[`TfraBox::length_size_of_trun_num`]、
/// [`TfraBox::length_size_of_sample_num`] に 1 を足したバイト幅に収まっていなければならない。
/// 収まらない場合、[`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
///
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 の 8.8.10.2 に基づくものであり、
/// 将来の改訂で変わる可能性がある。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TfraBox {
    /// FullBox バージョン (0 または 1)
    ///
    /// version=1 の場合は time と moof_offset が 64-bit、
    /// version=0 の場合は 32-bit でエンコードされる。
    /// ただし、いずれかのエントリーの time または moof_offset が 32-bit に収まらない場合は、
    /// version=0 でも version=1 でエンコードされる。
    /// ラウンドトリップ時に元のバージョンを保持するために使用される。
    ///
    /// 0 と 1 以外の値を設定すると [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    /// [`TfraBox::decode`] で 0 と 1 以外のバージョンを読むと [`crate::ErrorKind::InvalidData`] を返す
    /// （[`MfraBox`] のデコードでは読み飛ばす）。
    pub version: u8,

    /// このエントリーが対応する [`crate::boxes::TkhdBox::track_id`]
    pub track_id: u32,

    /// traf_number のバイト数 - 1 (0-3)
    ///
    /// 範囲外の値を設定すると [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    pub length_size_of_traf_num: u8,
    /// trun_number のバイト数 - 1 (0-3)
    ///
    /// 範囲外の値を設定すると [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    pub length_size_of_trun_num: u8,
    /// sample_number のバイト数 - 1 (0-3)
    ///
    /// 範囲外の値を設定すると [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    pub length_size_of_sample_num: u8,

    /// ランダムアクセスエントリー列
    ///
    /// 各エントリーは 1 個の同期サンプルの位置と presentation time を持つ。
    /// 空の場合は、そのトラックの全サンプルが同期サンプルであることを示す
    /// (ISO/IEC 14496-12:2022 の 8.8.10.3)。
    /// なお、ここでの扱いは将来の改訂で変わる可能性がある。
    pub entries: Vec<TfraEntry>,
}

impl TfraBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"tfra");

    /// 各エントリーの番号が対応する `length_size_of_*` の幅に収まることを検証する
    ///
    /// ISO/IEC 14496-12:2022 の 8.8.10.2 では、`traf_number`、`trun_number`、
    /// `sample_number`（仕様上の `sample_delta`）の幅はそれぞれ `(length_size_of_* + 1)` バイトである。
    /// 値の幅超過を書き込み時に検出するとバッファの長さによってエラー種別が変わるため、
    /// ヘッダーを書き込む前に拒否する。
    /// なお、ここでの扱いは ISO/IEC 14496-12:2022 の 8.8.10.2 に基づくものであり、
    /// 将来の改訂で変わる可能性がある。
    fn validate_entry_numbers(&self) -> Result<()> {
        for (index, entry) in self.entries.iter().enumerate() {
            for (field, value, length_size) in [
                (
                    "traf_number",
                    entry.traf_number,
                    self.length_size_of_traf_num,
                ),
                (
                    "trun_number",
                    entry.trun_number,
                    self.length_size_of_trun_num,
                ),
                (
                    "sample_number",
                    entry.sample_number,
                    self.length_size_of_sample_num,
                ),
            ] {
                let byte_count = length_size.saturating_add(1);
                let max = variable_uint_max(byte_count).ok_or_else(|| {
                    Error::invalid_input(format!(
                        "TfraBox {field} length size must be 0..=3, got {length_size}"
                    ))
                })?;
                if value > max {
                    return Err(Error::invalid_input(format!(
                        "TfraBox entry {index} {field}={value} exceeds {byte_count}-byte width"
                    )));
                }
            }
        }
        Ok(())
    }
}

impl Encode for TfraBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        // バージョンは、64 ビットが必要なときに 1 を返す `full_box_version` ではなく `self.version` を検査し、
        // 値の大きさによらず範囲外のバージョンを拒否する。
        // 下の長さフィールドと同じく、バッファの長さによってエラー種別が変わらないよう、ヘッダーを書き込む前に検査する。
        check_encode_version("TfraBox", self.version)?;

        // ISO/IEC 14496-12:2022 の 8.8.10.2 と 8.8.10.3 では、3 つの長さフィールドはそれぞれ 2 ビットで、
        // 対応する番号のバイト数から 1 を引いた値（0..=3）を持つ。
        // 範囲外の値は 2 ビットで表せず、バイト数を求める `+ 1` も `u8` で溢れうるため、
        // エントリーの有無にかかわらず拒否する。
        // バッファの長さによってエラー種別が変わらないよう、ヘッダーを書き込む前に検査する。
        // なお、ここでの扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
        for (name, length_size) in [
            ("length_size_of_traf_num", self.length_size_of_traf_num),
            ("length_size_of_trun_num", self.length_size_of_trun_num),
            ("length_size_of_sample_num", self.length_size_of_sample_num),
        ] {
            if length_size > 3 {
                return Err(Error::invalid_input(format!(
                    "TfraBox {name} must be 0..=3, got {length_size}"
                )));
            }
        }

        // 番号の値が宣言された幅に収まらない場合も、バッファの長さによってエラー種別が変わらないよう、
        // ヘッダーを書き込む前に拒否する。
        self.validate_entry_numbers()?;

        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;

        offset += self.track_id.encode(&mut buf[offset..])?;

        // reserved (26 bits) + length_size_of_traf_num (2 bits) + length_size_of_trun_num (2 bits) + length_size_of_sample_num (2 bits)
        // 各長さフィールドは冒頭で 0..=3 を確認済みなので、マスクしなくても隣の長さフィールドや reserved のビットにはみ出さない
        let lengths: u32 = (u32::from(self.length_size_of_traf_num) << 4)
            | (u32::from(self.length_size_of_trun_num) << 2)
            | u32::from(self.length_size_of_sample_num);
        offset += lengths.encode(&mut buf[offset..])?;

        let number_of_entry = u32::try_from(self.entries.len())
            .map_err(|_| crate::Error::invalid_data("TfraBox entry count exceeds u32::MAX"))?;
        offset += number_of_entry.encode(&mut buf[offset..])?;

        let version = self.full_box_version();
        for entry in &self.entries {
            if version == 1 {
                offset += entry.time.encode(&mut buf[offset..])?;
                offset += entry.moof_offset.encode(&mut buf[offset..])?;
            } else {
                let t = u32::try_from(entry.time).map_err(|_| {
                    crate::Error::invalid_data("TfraBox entry time exceeds u32::MAX for version 0")
                })?;
                let mo = u32::try_from(entry.moof_offset).map_err(|_| {
                    crate::Error::invalid_data(
                        "TfraBox entry moof_offset exceeds u32::MAX for version 0",
                    )
                })?;
                offset += t.encode(&mut buf[offset..])?;
                offset += mo.encode(&mut buf[offset..])?;
            }

            // traf_number, trun_number, sample_number は可変長。
            // 長さフィールドは冒頭で 0..=3 に収まることを確認済みなので、`+ 1` は 1..=4 になり溢れない。
            offset += encode_variable_uint(
                entry.traf_number,
                self.length_size_of_traf_num + 1,
                &mut buf[offset..],
            )?;
            offset += encode_variable_uint(
                entry.trun_number,
                self.length_size_of_trun_num + 1,
                &mut buf[offset..],
            )?;
            offset += encode_variable_uint(
                entry.sample_number,
                self.length_size_of_sample_num + 1,
                &mut buf[offset..],
            )?;
        }

        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for TfraBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let full_box_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            let version = full_box_header.version;
            check_decode_version("TfraBox", version)?;

            let track_id = u32::decode_at(payload, &mut offset)?;
            let lengths = u32::decode_at(payload, &mut offset)?;
            let length_size_of_traf_num = ((lengths >> 4) & 0x3) as u8;
            let length_size_of_trun_num = ((lengths >> 2) & 0x3) as u8;
            let length_size_of_sample_num = (lengths & 0x3) as u8;

            let number_of_entry = u32::decode_at(payload, &mut offset)?;

            // エントリーごとの最小バイト数を計算してペイロード残量と照合する
            let time_moof_size: usize = if version == 1 { 16 } else { 8 };
            let variable_size: usize = (length_size_of_traf_num as usize + 1)
                + (length_size_of_trun_num as usize + 1)
                + (length_size_of_sample_num as usize + 1);
            let entry_size = time_moof_size + variable_size;
            let remaining = payload.len().saturating_sub(offset);
            if let Some(required) = (number_of_entry as usize).checked_mul(entry_size) {
                if required > remaining {
                    return Err(crate::Error::invalid_data(
                        "TfraBox number_of_entry exceeds remaining payload",
                    ));
                }
            } else {
                return Err(crate::Error::invalid_data(
                    "TfraBox number_of_entry causes overflow",
                ));
            }

            let mut entries = Vec::new();
            for _ in 0..number_of_entry {
                let (time, moof_offset) = if version == 1 {
                    let time = u64::decode_at(payload, &mut offset)?;
                    let moof_offset = u64::decode_at(payload, &mut offset)?;
                    (time, moof_offset)
                } else {
                    let time = u32::decode_at(payload, &mut offset)? as u64;
                    let moof_offset = u32::decode_at(payload, &mut offset)? as u64;
                    (time, moof_offset)
                };

                let traf_number =
                    decode_variable_uint(payload, &mut offset, length_size_of_traf_num + 1)?;
                let trun_number =
                    decode_variable_uint(payload, &mut offset, length_size_of_trun_num + 1)?;
                let sample_number =
                    decode_variable_uint(payload, &mut offset, length_size_of_sample_num + 1)?;

                entries.push(TfraEntry {
                    time,
                    moof_offset,
                    traf_number,
                    trun_number,
                    sample_number,
                });
            }

            Ok((
                Self {
                    version,
                    track_id,
                    length_size_of_traf_num,
                    length_size_of_trun_num,
                    length_size_of_sample_num,
                    entries,
                },
                header.external_size() + payload.len(),
            ))
        })
    }
}

impl BaseBox for TfraBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for TfraBox {
    fn full_box_version(&self) -> u8 {
        // 値が 32-bit に収まらない場合は version=1 が必須
        let needs_64bit = self
            .entries
            .iter()
            .any(|e| e.time > u32::MAX as u64 || e.moof_offset > u32::MAX as u64);
        if needs_64bit {
            1
        } else {
            // それ以外はデコード時に保存されたバージョンを使用
            self.version
        }
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

/// [`TfraBox`] のエントリー
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TfraEntry {
    /// このエントリーが指す同期サンプルの presentation time
    /// （そのトラックの media timescale 単位）
    ///
    /// なお、ここでの扱いは ISO/IEC 14496-12:2022 の 8.8.10.3 に基づくものであり、
    /// 将来の改訂で変わる可能性がある。
    pub time: u64,

    /// 該当サンプルを含む `moof` ボックスのファイル先頭からの絶対バイトオフセット
    pub moof_offset: u64,

    /// 該当 `moof` 配下で数えたときの `traf` の番号（1 始まり）
    ///
    /// [`TfraBox::length_size_of_traf_num`] に 1 を足したバイト幅に収まらなければならない。
    /// 収まらない場合、[`TfraBox`] の [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    pub traf_number: u32,

    /// 該当 `traf` 配下で数えたときの `trun` の番号（1 始まり）
    ///
    /// [`TfraBox::length_size_of_trun_num`] に 1 を足したバイト幅に収まらなければならない。
    /// 収まらない場合、[`TfraBox`] の [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    pub trun_number: u32,

    /// 該当 `trun` 配下で数えたときのサンプル番号（1 始まり）
    ///
    /// ISO/IEC 14496-12:2022 の 8.8.10.2 では `sample_delta` に対応する。
    /// [`TfraBox::length_size_of_sample_num`] に 1 を足したバイト幅に収まらなければならない。
    /// 収まらない場合、[`TfraBox`] の [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    pub sample_number: u32,
}

/// [ISO/IEC 14496-12] MovieFragmentRandomAccessOffsetBox class
///
/// mfra ボックスのサイズを格納するボックス。
/// ファイル末尾から逆方向にシークするために使用される。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MfroBox {
    /// mfra ボックスのサイズ
    ///
    /// [`MfraBox`] の子としてエンコードする場合、この値は使われず、
    /// エンコード後の `mfra` 全体のバイト数が書き込まれる（[`MfraBox::mfro_box`] 参照）。
    pub size: u32,
}

impl MfroBox {
    /// ボックス種別
    pub const TYPE: BoxType = BoxType::Normal(*b"mfro");
}

impl Encode for MfroBox {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let header = BoxHeader::new_variable_size(Self::TYPE);
        let mut offset = header.encode(buf)?;
        offset += FullBoxHeader::from_box(self).encode(&mut buf[offset..])?;
        offset += self.size.encode(&mut buf[offset..])?;
        header.finalize_box_size(&mut buf[..offset])?;
        Ok(offset)
    }
}

impl Decode for MfroBox {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        with_box_type(Self::TYPE, || {
            let (header, payload) = BoxHeader::decode_header_and_payload(buf)?;
            header.box_type.expect(Self::TYPE)?;

            let mut offset = 0;
            let _full_box_header = FullBoxHeader::decode_at(payload, &mut offset)?;
            let size = u32::decode_at(payload, &mut offset)?;

            Ok((Self { size }, header.external_size() + payload.len()))
        })
    }
}

impl BaseBox for MfroBox {
    fn box_type(&self) -> BoxType {
        Self::TYPE
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        Box::new(core::iter::empty())
    }
}

impl FullBox for MfroBox {
    fn full_box_version(&self) -> u8 {
        0
    }

    fn full_box_flags(&self) -> FullBoxFlags {
        FullBoxFlags::new(0)
    }
}

// `tfdt` は ISO/IEC 14496-12:2015 の 8.8.12.2 と 8.8.12.3 でバージョン 0 と 1 が定義されている。
// `tfra` は同規格の 8.8.10.2 でバージョン 1 とそれ以外に構文を分けているが、このライブラリの対応範囲は 0 と 1 とする。
// 同規格の 4.2 は、認識できないバージョンのボックスを無視して読み飛ばすことを求めている。
// なお、ここでの扱いは ISO/IEC 14496-12:2015 に基づくものであり、将来の改訂で変わる可能性がある。

/// このライブラリが対応する `tfdt` と `tfra` のバージョンの最大値
const MAX_SUPPORTED_TFDT_TFRA_VERSION: u8 = 1;

/// エンコードする `tfdt` / `tfra` が保持するバージョンが、このライブラリの対応範囲（0 と 1）にあるかを検査する
///
/// 範囲外なら [`crate::ErrorKind::InvalidInput`] を返す
#[track_caller]
fn check_encode_version(box_name: &str, version: u8) -> Result<()> {
    if version > MAX_SUPPORTED_TFDT_TFRA_VERSION {
        return Err(Error::invalid_input(format!(
            "{box_name} version must be 0..={MAX_SUPPORTED_TFDT_TFRA_VERSION}, got {version}"
        )));
    }
    Ok(())
}

/// デコードした `tfdt` / `tfra` の FullBox ヘッダーのバージョンが、このライブラリの対応範囲（0 と 1）にあるかを検査する
///
/// 範囲外なら [`crate::ErrorKind::InvalidData`] を返す
#[track_caller]
fn check_decode_version(box_name: &str, version: u8) -> Result<()> {
    if version > MAX_SUPPORTED_TFDT_TFRA_VERSION {
        return Err(Error::invalid_data(format!(
            "Unsupported {box_name} version: {version}"
        )));
    }
    Ok(())
}

/// 親ボックスのペイロードのうち `buf` の先頭にある `tfdt` / `tfra` の子ボックスが、
/// このライブラリの対応範囲（0 と 1）にないバージョンなら、読み飛ばすバイト数（子のヘッダー長とペイロード長の合計）を返す
///
/// 宣言サイズが `buf` を超えるなど子の外形の検査でエラーになる場合、子の範囲内で FullBox ヘッダーを読めない場合、
/// 対応範囲のバージョンの場合は `None` を返し、呼び出し側の通常のデコードに任せる。
/// 対応範囲外のバージョンでサイズが 0 の子は、親の残り全体を子の範囲とはみなさず、
/// [`crate::ErrorKind::InvalidData`] を返す。
#[track_caller]
fn unsupported_version_child_size(buf: &[u8]) -> Result<Option<usize>> {
    let Ok((header, payload)) = BoxHeader::decode_header_and_payload(buf) else {
        return Ok(None);
    };
    let Ok((full_header, _)) = FullBoxHeader::decode(payload) else {
        return Ok(None);
    };
    if full_header.version <= MAX_SUPPORTED_TFDT_TFRA_VERSION {
        return Ok(None);
    }
    // サイズ 0 はファイルの末尾までを意味する（ISO/IEC 14496-12:2015 の 4.2）。コンテナの中で読み飛ばすと
    // 後続の兄弟ボックスまで飲み込んでしまうため、読み飛ばさずにエラーにする
    if header.box_size == BoxSize::VARIABLE_SIZE {
        let version = full_header.version;
        let mut error = Error::invalid_data(format!(
            "Cannot skip box with unsupported version {version} because its size is 0"
        ));
        // 親の `with_box_type` は未設定のときだけ親の種別を入れるため、ここで子の種別を入れておく
        error.box_type = Some(header.box_type);
        return Err(error);
    }
    Ok(Some(header.external_size() + payload.len()))
}

/// 可変長の符号なし整数が `byte_count` バイトに収まる最大値を返す
///
/// ISO/IEC 14496-12:2022 の 8.8.10.2 では、`tfra` の番号フィールドの幅は
/// `(length_size_of_* + 1)` バイトである。1 から 4 バイトの幅に対応し、それ以外は `None` を返す。
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 の 8.8.10.2 に基づくものであり、
/// 将来の改訂で仕様が変わる可能性がある。
fn variable_uint_max(byte_count: u8) -> Option<u32> {
    match byte_count {
        1 => Some(0xFF),
        2 => Some(0xFFFF),
        3 => Some(0x00FF_FFFF),
        4 => Some(u32::MAX),
        _ => None,
    }
}

/// 可変長の符号なし整数をエンコード
///
/// `value` が `byte_count` バイトに収まらない場合は、値を切り詰めずに
/// [`crate::ErrorKind::InvalidInput`] を返す。値の幅検査はバッファ長の検査より先に行う。
/// なお、ここでの扱いは ISO/IEC 14496-12:2022 の 8.8.10.2 に基づくものであり、
/// 将来の改訂で仕様が変わる可能性がある。
fn encode_variable_uint(value: u32, byte_count: u8, buf: &mut [u8]) -> Result<usize> {
    let max = variable_uint_max(byte_count)
        .ok_or_else(|| crate::Error::invalid_data("Invalid byte count for variable uint"))?;
    if value > max {
        return Err(crate::Error::invalid_input(format!(
            "variable uint value {value} exceeds {byte_count}-byte width"
        )));
    }

    // 1〜3 バイトのアームは buf[i] への直接代入で書き込むため、
    // バッファ長不足時に InsufficientBuffer を返せるよう match の直前で長さを検査する
    Error::check_buffer_size(byte_count as usize, buf)?;

    match byte_count {
        1 => {
            buf[0] = value as u8;
            Ok(1)
        }
        2 => {
            buf[0] = (value >> 8) as u8;
            buf[1] = value as u8;
            Ok(2)
        }
        3 => {
            buf[0] = (value >> 16) as u8;
            buf[1] = (value >> 8) as u8;
            buf[2] = value as u8;
            Ok(3)
        }
        // 冒頭の variable_uint_max で 1..=4 を確認済みなので、ここに来るのは 4 だけである
        _ => value.encode(buf),
    }
}

/// 可変長の符号なし整数をデコード
fn decode_variable_uint(buf: &[u8], offset: &mut usize, byte_count: u8) -> Result<u32> {
    if *offset + byte_count as usize > buf.len() {
        return Err(crate::Error::invalid_data("Unexpected end of data"));
    }

    let value = match byte_count {
        1 => {
            let v = buf[*offset] as u32;
            *offset += 1;
            v
        }
        2 => {
            let v = ((buf[*offset] as u32) << 8) | (buf[*offset + 1] as u32);
            *offset += 2;
            v
        }
        3 => {
            let v = ((buf[*offset] as u32) << 16)
                | ((buf[*offset + 1] as u32) << 8)
                | (buf[*offset + 2] as u32);
            *offset += 3;
            v
        }
        4 => u32::decode_at(buf, offset)?,
        _ => {
            return Err(crate::Error::invalid_data(
                "Invalid byte count for variable uint",
            ));
        }
    };

    Ok(value)
}
