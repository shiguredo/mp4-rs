//! ISO BMFF の box 構造を検証する
//!
//! [`Fmp4SegmentDemuxer`](crate::demux::Fmp4SegmentDemuxer) は、
//! `moof` より前や `moof` と `mdat` の間などのトップレベル box を
//! 型付きで検証せずに読み飛ばす。LOCMAF などの上位仕様が、
//! 再構成した box を利用者に渡す前に構造検証を求める場合に使う。

use crate::{
    BoxHeader, BoxSize, Decode, Encode, Error, FullBoxHeader, Result,
    boxes::{
        FtypBox, MdatBox, MfhdBox, MfraBox, MoofBox, MoovBox, PrftBox, PsshBox, SaioBox, SaizBox,
        SbgpBox, SdtpBox, SencBox, SgpdBox, SidxBox, SsixBox, StypBox, TfdtBox, TfhdBox, TrafBox,
        TrunBox, UnknownBox,
    },
};

/// `UnknownBox` をたどる再帰の最大の深さ
///
/// `moof` / `traf` などの入れ子を使った攻撃で再帰が深くなりすぎるのを防ぐ。
/// 通常の ISO BMFF の box の入れ子はこれより十分に浅い。
const MAX_UNKNOWN_BOX_NESTING: usize = 16;

/// 1 個の完全な box の構造を検証する
///
/// 既知の box type は型付きデコーダで検証する。未知の box type と、
/// このライブラリが対応していない FullBox version は、ISO/IEC 14496-12:2022 4.2.2 に従い
/// エラーにせず、ヘッダーとサイズの整合だけを確認する。
///
/// `data` は 1 個の box 全体でなければならない。box の後ろに余分なバイトがある場合はエラーになる。
///
/// `moof` と `traf` の子 box のうち、`UnknownBox` に保持された既知の型は、
/// 単体で検証できるものを再帰的に検証する。`senc` のように `tenc` などの
/// トラック文脈がないと構造を決められない box は、この関数では内部構造を検証しない。
/// そのような box は [`Fmp4SegmentDemuxer`](crate::demux::Fmp4SegmentDemuxer) の
/// 暗号化解決で検証する。
pub fn validate_box(data: &[u8]) -> Result<()> {
    validate_box_at_depth(data, 0)
}

/// 入れ子の深さを受け取って 1 個の完全な box を検証する
fn validate_box_at_depth(data: &[u8], depth: usize) -> Result<()> {
    let (header, _) = BoxHeader::decode(data)?;
    let box_len = checked_box_len(&header, data.len())?;
    if box_len != data.len() {
        return Err(Error::invalid_data(
            "box has trailing bytes after the declared box size",
        ));
    }
    validate_box_bytes(&header, data, depth)
}

/// トップレベル box の列の構造を検証する
///
/// `data` は 1 個以上の完全な box の列でなければならない。
/// 各 box は [`validate_box`] と同じ規則で検証する。
///
/// 空のスライスは成功する。最終 box の 32 ビット size が 0 の場合は、
/// ISO/IEC 14496-12:2022 4.2.2 に従い、その box が入力の末尾まで続くものとして扱う。
///
/// [`validate_box`] と同じく、`senc` のようにトラック文脈が必要な box の内部構造は検証しない。
pub fn validate_top_level_boxes(data: &[u8]) -> Result<()> {
    let mut offset = 0;
    while offset < data.len() {
        let remaining = &data[offset..];
        let (header, _) = BoxHeader::decode(remaining)?;
        let box_len = checked_box_len(&header, remaining.len())?;
        validate_box_bytes(&header, &remaining[..box_len], 0)?;
        offset += box_len;
    }
    Ok(())
}

/// box のヘッダーで宣言されたサイズが、残りの入力に収まっているかを確認して返す
fn checked_box_len(header: &BoxHeader, remaining_len: usize) -> Result<usize> {
    if header.box_size == BoxSize::VARIABLE_SIZE {
        if remaining_len < header.external_size() {
            return Err(Error::invalid_data("box size is smaller than its header"));
        }
        return Ok(remaining_len);
    }

    let box_len = match header.box_size {
        BoxSize::U64(0) => {
            return Err(Error::invalid_data(
                "box size is 0 with a 64-bit largesize field",
            ));
        }
        BoxSize::U32(size) => u64::from(size),
        BoxSize::U64(size) => size,
    };
    let box_len =
        usize::try_from(box_len).map_err(|_| Error::invalid_data("box size exceeds usize::MAX"))?;
    if box_len < header.external_size() {
        return Err(Error::invalid_data("box size is smaller than its header"));
    }
    if box_len > remaining_len {
        return Err(Error::invalid_data("box size exceeds the remaining input"));
    }
    Ok(box_len)
}

/// 1 個の完全な box を、種別に応じて検証する
fn validate_box_bytes(header: &BoxHeader, data: &[u8], depth: usize) -> Result<()> {
    match header.box_type {
        FtypBox::TYPE => validate_decodable::<FtypBox>(data),
        StypBox::TYPE => validate_decodable::<StypBox>(data),
        MoovBox::TYPE => {
            let (moov, consumed) = MoovBox::decode(data)?;
            ensure_consumed(consumed, data)?;
            validate_unknown_boxes(&moov.unknown_boxes, depth + 1)
        }
        MoofBox::TYPE => {
            let (moof, consumed) = MoofBox::decode(data)?;
            ensure_consumed(consumed, data)?;
            for traf in &moof.traf_boxes {
                validate_unknown_boxes(&traf.unknown_boxes, depth + 1)?;
            }
            validate_unknown_boxes(&moof.unknown_boxes, depth + 1)
        }
        TrafBox::TYPE => {
            let (traf, consumed) = TrafBox::decode(data)?;
            ensure_consumed(consumed, data)?;
            validate_unknown_boxes(&traf.unknown_boxes, depth + 1)
        }
        MfraBox::TYPE => validate_decodable::<MfraBox>(data),
        MfhdBox::TYPE => validate_versioned::<MfhdBox>(header, data, &[0]),
        TfhdBox::TYPE => validate_versioned::<TfhdBox>(header, data, &[0]),
        TfdtBox::TYPE => validate_versioned::<TfdtBox>(header, data, &[0, 1]),
        TrunBox::TYPE => validate_versioned::<TrunBox>(header, data, &[0, 1]),
        PsshBox::TYPE => validate_versioned::<PsshBox>(header, data, &[0, 1]),
        SaizBox::TYPE => validate_versioned::<SaizBox>(header, data, &[0]),
        SaioBox::TYPE => validate_versioned::<SaioBox>(header, data, &[0]),
        SbgpBox::TYPE => validate_versioned::<SbgpBox>(header, data, &[0, 1]),
        SgpdBox::TYPE => validate_versioned::<SgpdBox>(header, data, &[0, 1]),
        SdtpBox::TYPE => validate_versioned::<SdtpBox>(header, data, &[0]),
        SidxBox::TYPE => validate_versioned::<SidxBox>(header, data, &[0, 1]),
        SsixBox::TYPE => validate_versioned::<SsixBox>(header, data, &[0]),
        PrftBox::TYPE => validate_versioned::<PrftBox>(header, data, &[0, 1]),
        // `mdat` と `free` のペイロードは不透明であり、box 全体のサイズ以外に検証する構造はない。
        // `skip` と `uuid` も未知の box type として同じ扱いになる。
        MdatBox::TYPE => Ok(()),
        // `senc` の構造は `tenc` の per-sample IV size に依存するため、単体では決められない。
        // 暗号化されたトラックの `senc` は Fmp4SegmentDemuxer がトラックの文脈付きで検証する。
        SencBox::TYPE => Ok(()),
        _ => Ok(()),
    }
}

/// 既知の FullBox を、対応する version の場合だけデコードして検証する
fn validate_versioned<B: Decode>(
    header: &BoxHeader,
    data: &[u8],
    supported_versions: &[u8],
) -> Result<()> {
    let version = full_box_version(header, data)?;
    if supported_versions.contains(&version) {
        validate_decodable::<B>(data)?;
    }
    Ok(())
}

/// box の FullBox ヘッダーから version を取り出す
fn full_box_version(header: &BoxHeader, data: &[u8]) -> Result<u8> {
    let payload = &data[header.external_size()..];
    let (full_header, _) = FullBoxHeader::decode(payload)?;
    Ok(full_header.version)
}

/// 型付きデコーダで box を検証し、宣言された box 全体を消費したことを確認する
fn validate_decodable<B: Decode>(data: &[u8]) -> Result<()> {
    let (_, consumed) = B::decode(data)?;
    ensure_consumed(consumed, data)
}

/// デコーダが box 全体を消費したことを確認する
fn ensure_consumed(consumed: usize, data: &[u8]) -> Result<()> {
    if consumed != data.len() {
        return Err(Error::invalid_data(
            "box decoder did not consume the entire box",
        ));
    }
    Ok(())
}

/// `UnknownBox` に保持された子 box を、既知の型なら再帰的に検証する
fn validate_unknown_boxes(unknown_boxes: &[UnknownBox], depth: usize) -> Result<()> {
    if depth > MAX_UNKNOWN_BOX_NESTING {
        return Err(Error::invalid_data(
            "box nesting depth exceeds the validation limit",
        ));
    }
    for unknown_box in unknown_boxes {
        let bytes = unknown_box.encode_to_vec()?;
        validate_box_at_depth(&bytes, depth)?;
    }
    Ok(())
}
