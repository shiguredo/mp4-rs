//! メディアセグメントのテストで使う長さ調整ヘルパー

use shiguredo_mp4::{
    BoxHeader, BoxSize, Decode,
    boxes::{MdatBox, MoofBox},
};

/// メディアセグメントの `mdat` のペイロードを伸ばして、全体の長さを `target_len` バイトにする
///
/// セグメントは `moof` で始まり、その直後の `mdat` が末尾まで続き、0 でない 32 ビットのサイズを持つことを前提とする。
pub(crate) fn extend_mdat_to_len(segment: &[u8], target_len: usize) -> Vec<u8> {
    assert!(
        segment.len() <= target_len,
        "元のメディアセグメントが目標の長さを超えている"
    );
    let (_moof_box, moof_size) =
        MoofBox::decode(segment).expect("メディアセグメントからの moof デコードに失敗した");
    let (mdat_header, _) =
        BoxHeader::decode(&segment[moof_size..]).expect("moof の後ろのボックスヘッダーを読めない");
    assert_eq!(
        mdat_header.box_type,
        MdatBox::TYPE,
        "moof の後ろのボックスが mdat ではない"
    );
    let BoxSize::U32(mdat_size) = mdat_header.box_size else {
        panic!("テストでは 32 ビットサイズの mdat のみを扱う");
    };
    assert_ne!(
        mdat_size, 0,
        "テストでは 0 でない 32 ビットサイズの mdat のみを扱う"
    );
    let mdat_end = moof_size
        .checked_add(usize::try_from(mdat_size).expect("mdat のサイズが usize に収まる"))
        .expect("mdat の終端が usize に収まる");
    assert_eq!(
        mdat_end,
        segment.len(),
        "mdat がメディアセグメントの末尾まで続いていない"
    );
    let extra = target_len - segment.len();
    let new_mdat_size = mdat_size
        .checked_add(u32::try_from(extra).expect("テスト用の追加サイズが u32 に収まる"))
        .expect("mdat の新しいサイズが u32 に収まる");
    let mut result = segment.to_vec();
    result[moof_size..moof_size + 4].copy_from_slice(&new_mdat_size.to_be_bytes());
    result.resize(target_len, 0);
    result
}
