//! `senc` と `saiz` / `saio` の整合検査のテスト
//!
//! `senc` 単独、`senc` + `saiz` のみ、`senc` + `saio` のみ、両方併存の入力について、
//! 件数、SAI 長、SAI 位置、`trun` のサンプル数合計の整合を確認する。
//! 読み飛ばすトラックの `traf` が暗号化トラックの前にある場合と、生 `moof` 走査を
//! 行う条件も確認する。

use super::*;

// ===== senc と saiz / saio の整合検査 =====

/// 最初の `traf` の指定した種別のボックスを置き換える
fn replace_first_traf_unknown_box(moof_box: &mut MoofBox, box_type: [u8; 4], new_box: UnknownBox) {
    let traf_box = &mut moof_box.traf_boxes[0];
    let index = traf_box
        .unknown_boxes
        .iter()
        .position(|unknown_box| unknown_box.box_type.as_bytes() == box_type)
        .unwrap_or_else(|| {
            panic!(
                "traf に {} が見つからない",
                String::from_utf8_lossy(&box_type)
            )
        });
    traf_box.unknown_boxes[index] = new_box;
}

/// 最初の `traf` から指定した種別のボックスを削除する
fn remove_first_traf_unknown_box(moof_box: &mut MoofBox, box_type: [u8; 4]) {
    let traf_box = &mut moof_box.traf_boxes[0];
    let before = traf_box.unknown_boxes.len();
    traf_box
        .unknown_boxes
        .retain(|unknown_box| unknown_box.box_type.as_bytes() != box_type);
    assert!(
        traf_box.unknown_boxes.len() < before,
        "traf に {} が見つからない",
        String::from_utf8_lossy(&box_type)
    );
}

/// 最初の `traf` の `senc` / `saiz` を指定した内容に置き換えたメディアセグメントを返す
///
/// `None` を渡したボックスは書き換えない。`senc` の SAI 位置が変わらない範囲で使う。
fn rewrite_first_traf_senc_saiz(
    segment: &[u8],
    senc_box: Option<&SencBox>,
    saiz_box: Option<&SaizBox>,
) -> Vec<u8> {
    rewrite_media_segment_moof(segment, |moof_box| {
        if let Some(senc_box) = senc_box {
            replace_first_traf_unknown_box(
                moof_box,
                *b"senc",
                unknown_box_from_bytes(
                    senc_box
                        .encode_to_vec()
                        .expect("senc のエンコードに失敗した"),
                ),
            );
        }
        if let Some(saiz_box) = saiz_box {
            replace_first_traf_unknown_box(
                moof_box,
                *b"saiz",
                unknown_box_from_bytes(
                    saiz_box
                        .encode_to_vec()
                        .expect("saiz のエンコードに失敗した"),
                ),
            );
        }
    })
}

/// サブサンプル暗号化フラグを立て、全サンプルのサブサンプルを空にした IV 16 バイトの `senc` を返す
fn build_senc_box_with_empty_subsamples(ivs: &[[u8; 16]]) -> SencBox {
    let samples: Vec<SencSample> = ivs
        .iter()
        .map(|iv| SencSample {
            iv: iv.to_vec(),
            subsamples: Vec::new(),
        })
        .collect();
    SencBox {
        subsample_encryption: true,
        samples: SencSamples::PerSample(
            SencSampleList::try_from_samples(16, samples).expect("senc のサンプル列は構築できる"),
        ),
    }
}

/// 最初の `traf` の `trun` を指定したサンプル数ごとの複数の `trun` に分割する
///
/// `trun_sample_counts` の合計は分割前のサンプル数と一致しなければならない。
/// 0 件の `trun` も指定できる。各 `trun` の `data_offset` は、対応するサンプルデータの
/// 開始位置を指すように設定する。
fn split_first_traf_truns(moof_box: &mut MoofBox, trun_sample_counts: &[usize]) {
    let traf_box = &mut moof_box.traf_boxes[0];
    assert_eq!(
        traf_box.trun_boxes.len(),
        1,
        "テストは分割前の trun が 1 個であることを前提にする"
    );
    let trun_box = traf_box.trun_boxes[0].clone();
    let TrunSamples::PerSample(columns) = &trun_box.samples else {
        panic!("テストはサンプル行を持つ trun を前提にする");
    };
    let rows: Vec<TrunSample> = columns.iter().collect();
    let total: usize = trun_sample_counts.iter().sum();
    assert_eq!(
        total,
        rows.len(),
        "分割後のサンプル数が分割前のサンプル数と一致しない"
    );
    let base_data_offset = trun_box
        .data_offset
        .expect("テストは data_offset を持つ trun を前提にする");
    let mut split_trun_boxes = Vec::new();
    let mut sample_data_offset = base_data_offset;
    let mut sample_index = 0usize;
    for &sample_count in trun_sample_counts {
        let rows_slice = &rows[sample_index..sample_index + sample_count];
        let run_size: i32 = rows_slice
            .iter()
            .map(|row| {
                i32::try_from(
                    row.size
                        .expect("テストは全サンプルにサイズがある trun を前提にする"),
                )
                .expect("テスト用のサンプルサイズが i32 に収まる")
            })
            .sum();
        let mut split_trun_box = trun_box.clone();
        split_trun_box.data_offset = Some(sample_data_offset);
        split_trun_box.samples =
            TrunSamples::try_from_rows(rows_slice.to_vec()).expect("サンプル行は構築できる");
        split_trun_boxes.push(split_trun_box);
        sample_data_offset = sample_data_offset
            .checked_add(run_size)
            .expect("テスト用のサンプルデータ位置が i32 に収まる");
        sample_index += sample_count;
    }
    traf_box.trun_boxes = split_trun_boxes;
}

/// `senc` の SAI 先頭位置を基準に、`trun` ごとの `saio` offset を求める
///
/// 各 `trun` の offset は、`senc` の SAI 先頭に先行する `trun` の SAI 長を加えた位置になる。
fn per_trun_saio_offsets(senc_sai_start: usize, trun_sai_sizes: &[usize]) -> Vec<usize> {
    let mut offsets = Vec::new();
    let mut preceding_sai_size = 0usize;
    for trun_sai_size in trun_sai_sizes {
        offsets.push(senc_sai_start + preceding_sai_size);
        preceding_sai_size += *trun_sai_size;
    }
    offsets
}

/// 最初の `traf` の `trun` を分割し、`senc` の SAI 位置を基準に `saio` の offset を設定する
///
/// `sai_sizes` はサンプル順の SAI 長で、`trun_sample_counts` の合計と一致しなければならない。
/// `make_offsets` は `senc` の SAI 先頭位置 P と、`trun` ごとの SAI 長の列から
/// `saio` に書く offset の列を返す。
fn rewrite_senc_saio_offsets(
    segment: &[u8],
    trun_sample_counts: &[usize],
    sai_sizes: &[usize],
    make_offsets: impl FnOnce(usize, &[usize]) -> Vec<usize>,
) -> Vec<u8> {
    rewrite_media_segment_moof(segment, |moof_box| {
        if !trun_sample_counts.is_empty() {
            split_first_traf_truns(moof_box, trun_sample_counts);
        }
        let moof_bytes = moof_box
            .encode_to_vec()
            .expect("saio の offset を計算するための moof のエンコードに失敗した");
        let p = moof_relative_senc_sai_offset(&moof_bytes, 0).expect("traf に senc が見つからない");
        let mut trun_sai_sizes = Vec::new();
        let mut sample_index = 0usize;
        for &sample_count in trun_sample_counts {
            let end = sample_index + sample_count;
            trun_sai_sizes.push(sai_sizes[sample_index..end].iter().sum::<usize>());
            sample_index = end;
        }
        assert_eq!(
            sample_index,
            sai_sizes.len(),
            "SAI 長の個数が分割後のサンプル数と一致しない"
        );
        let offsets = make_offsets(p, &trun_sai_sizes);
        replace_saio_offsets(moof_box, &offsets);
    })
}

/// `moof` を書き換え、`trun` の `data_offset` を `moof` のサイズ変化分だけ補正する
///
/// `tfhd` に `base_data_offset` を明示する書き換えにも使う。`trun` の基準が
/// `moof` のサイズ変化と同じだけずれる場合を前提にする。
fn rewrite_media_segment_moof_with_data_offset_shift(
    media_segment: &[u8],
    f: impl FnOnce(&mut MoofBox),
) -> Vec<u8> {
    let (mut moof_box, old_moof_size) =
        MoofBox::decode(media_segment).expect("moof のデコードに失敗した");
    f(&mut moof_box);
    let new_moof_size = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した")
        .len();
    let size_delta = i32::try_from(new_moof_size as i64 - old_moof_size as i64)
        .expect("moof のサイズの差は i32 に収まる");
    for traf_box in &mut moof_box.traf_boxes {
        for trun_box in &mut traf_box.trun_boxes {
            if let Some(data_offset) = trun_box.data_offset {
                trun_box.data_offset = Some(
                    data_offset
                        .checked_add(size_delta)
                        .expect("補正した data_offset は i32 に収まる"),
                );
            }
        }
    }
    let mut result = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    assert_eq!(
        result.len(),
        new_moof_size,
        "data_offset の補正で moof のサイズが変わった"
    );
    result.extend_from_slice(&media_segment[old_moof_size..]);
    result
}

/// 最初の `traf` の子ボックスを、`senc` が `trun` より前に来る順に並べ替える
///
/// 元の `traf` は `tfhd` / `tfdt` / `trun` / `senc` / `saiz` / `saio` を 1 個ずつ持ち、
/// `trun` は 1 個であることを前提にする。ボックスのサイズは変わらないため `moof` の
/// サイズも変わらないが、`senc` の位置が変わるので `saio` の offset は新しい位置に合わせる。
fn move_first_traf_senc_before_trun(segment: &[u8]) -> Vec<u8> {
    let (moof_box, old_moof_size) = MoofBox::decode(segment).expect("moof のデコードに失敗した");
    assert_eq!(
        moof_box.traf_boxes.len(),
        1,
        "テストは 1 個の traf を前提にする"
    );
    let traf_box = &moof_box.traf_boxes[0];
    assert_eq!(
        traf_box.trun_boxes.len(),
        1,
        "テストは 1 個の trun を前提にする"
    );
    let mfhd_bytes = moof_box
        .mfhd_box
        .encode_to_vec()
        .expect("mfhd のエンコードに失敗した");
    let tfhd_bytes = traf_box
        .tfhd_box
        .encode_to_vec()
        .expect("tfhd のエンコードに失敗した");
    let tfdt_bytes = traf_box
        .tfdt_box
        .as_ref()
        .map(|tfdt_box| {
            tfdt_box
                .encode_to_vec()
                .expect("tfdt のエンコードに失敗した")
        })
        .unwrap_or_default();
    let trun_bytes = traf_box.trun_boxes[0]
        .encode_to_vec()
        .expect("trun のエンコードに失敗した");
    let mut senc_bytes = None;
    let mut saiz_bytes = None;
    let mut saio_bytes = None;
    for unknown_box in &traf_box.unknown_boxes {
        let bytes = unknown_box
            .encode_to_vec()
            .expect("未知ボックスのエンコードに失敗した");
        match unknown_box.box_type.as_bytes() {
            b"senc" => senc_bytes = Some(bytes),
            b"saiz" => saiz_bytes = Some(bytes),
            b"saio" => saio_bytes = Some(bytes),
            _ => {
                panic!("テストは senc / saiz / saio 以外の未知ボックスを持たない traf を前提にする")
            }
        }
    }
    let senc_bytes = senc_bytes.expect("traf に senc が見つからない");
    let saiz_bytes = saiz_bytes.expect("traf に saiz が見つからない");
    let mut saio_bytes = saio_bytes.expect("traf に saio が見つからない");

    // 新しい順序: tfhd, tfdt, senc, trun, saiz, saio
    let senc_header_size = BoxHeader::decode(&senc_bytes)
        .expect("senc のヘッダーを読めない")
        .0
        .external_size();
    let senc_start_in_moof = BoxHeader::MIN_SIZE
        + mfhd_bytes.len()
        + BoxHeader::MIN_SIZE
        + tfhd_bytes.len()
        + tfdt_bytes.len();
    let new_sai_offset = senc_start_in_moof + senc_header_size + 8;
    let (mut saio_box, _) = SaioBox::decode(&saio_bytes).expect("saio のデコードに失敗した");
    assert_eq!(
        saio_box.offsets.len(),
        1,
        "テストは 1 個の offset を持つ saio を前提にする"
    );
    saio_box.offsets = vec![u64::try_from(new_sai_offset).expect("SAI 位置が u64 に収まる")];
    saio_bytes = saio_box
        .encode_to_vec()
        .expect("saio のエンコードに失敗した");

    let mut traf_payload = Vec::new();
    traf_payload.extend_from_slice(&tfhd_bytes);
    traf_payload.extend_from_slice(&tfdt_bytes);
    traf_payload.extend_from_slice(&senc_bytes);
    traf_payload.extend_from_slice(&trun_bytes);
    traf_payload.extend_from_slice(&saiz_bytes);
    traf_payload.extend_from_slice(&saio_bytes);
    let traf_size = u32::try_from(BoxHeader::MIN_SIZE + traf_payload.len())
        .expect("traf のサイズが u32 に収まる");
    let mut traf_bytes = Vec::new();
    traf_bytes.extend_from_slice(&traf_size.to_be_bytes());
    traf_bytes.extend_from_slice(b"traf");
    traf_bytes.extend_from_slice(&traf_payload);
    let moof_size = u32::try_from(BoxHeader::MIN_SIZE + mfhd_bytes.len() + traf_bytes.len())
        .expect("moof のサイズが u32 に収まる");
    let mut moof_bytes = Vec::new();
    moof_bytes.extend_from_slice(&moof_size.to_be_bytes());
    moof_bytes.extend_from_slice(b"moof");
    moof_bytes.extend_from_slice(&mfhd_bytes);
    moof_bytes.extend_from_slice(&traf_bytes);
    assert_eq!(
        moof_bytes.len(),
        old_moof_size,
        "子ボックスの順序を変えても moof のサイズは変わらない"
    );
    let mut result = moof_bytes;
    result.extend_from_slice(&segment[old_moof_size..]);
    result
}

/// `trun` を持たず `senc` の件数が 0 のメディアセグメントに書き換え、`saio` の offset を
/// `make_offsets(P)` で設定する
fn rewrite_zero_sample_senc_segment(
    segment: &[u8],
    make_offsets: impl FnOnce(usize) -> Vec<usize>,
) -> Vec<u8> {
    rewrite_media_segment_moof(segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.trun_boxes.clear();
        replace_first_traf_unknown_box(moof_box, *b"senc", build_count_only_senc_box(0));
        let saiz_box = SaizBox {
            aux_info_type: None,
            aux_info_type_parameter: 0,
            default_sample_info_size: 0,
            sample_count: 0,
            sample_info_sizes: Vec::new(),
        };
        replace_first_traf_unknown_box(
            moof_box,
            *b"saiz",
            unknown_box_from_bytes(
                saiz_box
                    .encode_to_vec()
                    .expect("saiz のエンコードに失敗した"),
            ),
        );
        let moof_bytes = moof_box
            .encode_to_vec()
            .expect("saio の offset を計算するための moof のエンコードに失敗した");
        let p = moof_relative_senc_sai_offset(&moof_bytes, 0).expect("traf に senc が見つからない");
        let offsets = make_offsets(p);
        replace_saio_offsets(moof_box, &offsets);
    })
}

/// 最初の `traf` の末尾に、サイズ 0 の `trun` ボックスを追加する
///
/// `trun` のペイロードは version 0、flags 0、sample_count 0 とする。`MoofBox::decode` は
/// サイズ 0 の `trun` を可変長として受理するため、`senc` と `saio` が併存する入力では
/// 生バイト列の走査で拒否され、`senc` 単独の入力では従来どおり受理されることを確認できる。
fn insert_zero_size_trun_at_end_of_first_traf(segment: &[u8]) -> Vec<u8> {
    let (mut moof_box, old_moof_size) =
        MoofBox::decode(segment).expect("moof のデコードに失敗した");
    assert_eq!(
        moof_box.traf_boxes.len(),
        1,
        "テストは 1 個の traf を前提にする"
    );
    assert!(
        moof_box.unknown_boxes.is_empty(),
        "テストは moof の直下に traf 以外の未知ボックスを持たない"
    );
    assert_eq!(
        BoxHeader::decode(segment)
            .expect("moof のヘッダーを読めない")
            .0
            .external_size(),
        BoxHeader::MIN_SIZE,
        "テストは 32 ビットサイズの moof を前提にする"
    );
    // 追加する 16 バイト分だけ moof が伸びるため、元の trun の data_offset を先に補正する
    for trun_box in &mut moof_box.traf_boxes[0].trun_boxes {
        if let Some(data_offset) = trun_box.data_offset {
            trun_box.data_offset = Some(
                data_offset
                    .checked_add(16)
                    .expect("テスト用の data_offset が i32 に収まる"),
            );
        }
    }
    let mut moof_bytes = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    assert_eq!(
        moof_bytes.len(),
        old_moof_size,
        "data_offset の補正で moof のサイズが変わった"
    );
    // サイズ 0 の trun ヘッダー (8 バイト) と、version 0 / flags 0 / sample_count 0 の
    // ペイロード (8 バイト) を追加する
    let mut zero_size_trun = Vec::new();
    zero_size_trun.extend_from_slice(&0u32.to_be_bytes());
    zero_size_trun.extend_from_slice(b"trun");
    zero_size_trun.extend_from_slice(&0u32.to_be_bytes());
    zero_size_trun.extend_from_slice(&0u32.to_be_bytes());
    // moof ヘッダーは 8 バイト、その直後の mfhd のサイズフィールドから traf の位置を求める
    let mfhd_size = u32::from_be_bytes(
        moof_bytes[BoxHeader::MIN_SIZE..BoxHeader::MIN_SIZE + 4]
            .try_into()
            .expect("mfhd のサイズは 4 バイト"),
    ) as usize;
    let traf_size_offset = BoxHeader::MIN_SIZE + mfhd_size;
    let traf_size = u32::from_be_bytes(
        moof_bytes[traf_size_offset..traf_size_offset + 4]
            .try_into()
            .expect("traf のサイズは 4 バイト"),
    );
    moof_bytes[traf_size_offset..traf_size_offset + 4]
        .copy_from_slice(&(traf_size + 16).to_be_bytes());
    let moof_size = u32::from_be_bytes(
        moof_bytes[..4]
            .try_into()
            .expect("moof のサイズは 4 バイト"),
    );
    moof_bytes[..4].copy_from_slice(&(moof_size + 16).to_be_bytes());
    moof_bytes.extend_from_slice(&zero_size_trun);
    moof_bytes.extend_from_slice(&segment[old_moof_size..]);
    moof_bytes
}

/// `senc` と `saiz` の件数・既定長・個別長が食い違う入力をそれぞれ `InvalidData` にする
#[test]
fn senc_saiz_mismatches_are_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        two_subsample_encryption_infos(),
    );
    let cases = [
        (
            SaizBox {
                aux_info_type: None,
                aux_info_type_parameter: 0,
                default_sample_info_size: 0,
                sample_count: 1,
                sample_info_sizes: vec![24],
            },
            "saiz sample count 1 does not match senc sample count 2",
            "saiz の件数が senc と食い違う入力",
        ),
        (
            SaizBox {
                aux_info_type: None,
                aux_info_type_parameter: 0,
                default_sample_info_size: 24,
                sample_count: 2,
                sample_info_sizes: Vec::new(),
            },
            "does not match saiz default_sample_info_size 24",
            "saiz の既定長が senc の SAI 長と食い違う入力",
        ),
        (
            SaizBox {
                aux_info_type: None,
                aux_info_type_parameter: 0,
                default_sample_info_size: 0,
                sample_count: 2,
                sample_info_sizes: vec![18, 24],
            },
            "does not match saiz sample_info_sizes value 18",
            "saiz の個別長が senc の SAI 長と食い違う入力",
        ),
    ];
    for (saiz_box, expected_reason, description) in cases {
        let rewritten = rewrite_first_traf_senc_saiz(&media_segment, None, Some(&saiz_box));
        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("init セグメントの処理に失敗した");
        let err = demuxer
            .handle_media_segment(&rewritten)
            .expect_err("senc と整合しない saiz を受理してしまった");
        assert_demux_decode_error(err, ErrorKind::InvalidData, expected_reason, description);
    }
}

/// `senc` と整合する `saiz` の個別長・既定長では暗号化情報が復元される
#[test]
fn senc_saiz_matching_sizes_succeed() {
    // 個別長 [24, 18] が senc の SAI 長と一致する
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let saiz_box = SaizBox {
        aux_info_type: None,
        aux_info_type_parameter: 0,
        default_sample_info_size: 0,
        sample_count: 2,
        sample_info_sizes: vec![24, 18],
    };
    let rewritten = rewrite_first_traf_senc_saiz(&media_segment, None, Some(&saiz_box));
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("senc と整合する saiz の個別長のセグメントを処理できない");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }

    // 既定長 16 が IV 16 バイトのみの senc の SAI 長と一致する
    let iv_only_infos = vec![
        Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
        Some(SampleEncryptionInfo {
            iv: vec![0x22; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
    ];
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        iv_only_infos.clone(),
    );
    let saiz_box = SaizBox {
        aux_info_type: None,
        aux_info_type_parameter: 0,
        default_sample_info_size: 16,
        sample_count: 2,
        sample_info_sizes: Vec::new(),
    };
    let rewritten = rewrite_first_traf_senc_saiz(&media_segment, None, Some(&saiz_box));
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("senc と整合する saiz の既定長のセグメントを処理できない");
    for (sample, expected) in samples.iter().zip(iv_only_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// サブサンプル暗号化フラグが立ち全サンプルのサブサンプルが空の場合は、
/// 各サンプルの SAI 長が 18 バイトになる
#[test]
fn senc_saiz_subsample_flag_with_empty_subsamples_uses_18_byte_sai() {
    let encryption_infos = vec![
        Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
        Some(SampleEncryptionInfo {
            iv: vec![0x22; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        }),
    ];
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let senc_box = build_senc_box_with_empty_subsamples(&[[0x11; 16], [0x22; 16]]);
    let saiz_box = SaizBox {
        aux_info_type: None,
        aux_info_type_parameter: 0,
        default_sample_info_size: 0,
        sample_count: 2,
        sample_info_sizes: vec![18, 18],
    };
    let rewritten = rewrite_first_traf_senc_saiz(&media_segment, Some(&senc_box), Some(&saiz_box));
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("サブサンプル数 0 の senc と 18 バイトの saiz を処理できない");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// 2 つの `trun` に分けたサンプルの SAI 位置を、1 個の `saio` offset で指す場合に解決できる
#[test]
fn senc_saio_single_offset_with_two_truns_succeeds() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let rewritten = rewrite_senc_saio_offsets(&media_segment, &[1, 1], &[24, 18], |p, _| vec![p]);
    let (moof_box, _) = MoofBox::decode(&rewritten).expect("書き換えた moof のデコードに失敗した");
    assert_eq!(
        moof_box.traf_boxes[0].trun_boxes.len(),
        2,
        "2 つの trun に分割されていない"
    );
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("2 つの trun と 1 個の saio offset を持つセグメントを処理できない");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// 2 つの `trun` に分けたサンプルの SAI 位置を、`trun` ごとの `saio` offset で指す場合に解決できる
#[test]
fn senc_saio_per_trun_offsets_with_two_truns_succeeds() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let rewritten =
        rewrite_senc_saio_offsets(&media_segment, &[1, 1], &[24, 18], |p, trun_sai_sizes| {
            per_trun_saio_offsets(p, trun_sai_sizes)
        });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("2 つの trun と trun ごとの saio offset を持つセグメントを処理できない");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `saio` の offset の個数が 1 でも `trun` の数でもない入力を `InvalidData` にする
#[test]
fn senc_saio_offset_count_mismatch_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        two_subsample_encryption_infos(),
    );
    let rewritten = rewrite_senc_saio_offsets(&media_segment, &[1, 1], &[24, 18], |p, _| {
        vec![p, p + 24, p + 24]
    });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("saio の offset の個数が不正な入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "saio offset count 3 must be 1 or equal to the number of trun boxes (2)",
        "saio の offset の個数の検査",
    );
}

/// 1 個の `saio` offset が `senc` の SAI 先頭から 1 バイトずれている入力を `InvalidData` にする
#[test]
fn senc_saio_single_offset_shifted_by_one_byte_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        two_subsample_encryption_infos(),
    );
    let rewritten =
        rewrite_senc_saio_offsets(&media_segment, &[1, 1], &[24, 18], |p, _| vec![p + 1]);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("senc の SAI 先頭から 1 バイトずれた saio offset を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "saio offset 0 points to",
        "1 個の saio offset の位置の検査",
    );
}

/// `trun` ごとの `saio` offset の先頭または後続が 1 バイトずれている入力を `InvalidData` にする
#[test]
fn senc_saio_per_trun_offsets_shifted_by_one_byte_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        two_subsample_encryption_infos(),
    );
    let shifted_first =
        rewrite_senc_saio_offsets(&media_segment, &[1, 1], &[24, 18], |p, trun_sai_sizes| {
            let mut offsets = per_trun_saio_offsets(p, trun_sai_sizes);
            offsets[0] += 1;
            offsets
        });
    let shifted_second =
        rewrite_senc_saio_offsets(&media_segment, &[1, 1], &[24, 18], |p, trun_sai_sizes| {
            let mut offsets = per_trun_saio_offsets(p, trun_sai_sizes);
            offsets[1] += 1;
            offsets
        });
    for (rewritten, expected_reason, description) in [
        (
            shifted_first,
            "saio offset 0 points to",
            "先頭の trun の saio offset の位置の検査",
        ),
        (
            shifted_second,
            "saio offset 1 points to",
            "後続の trun の saio offset の位置の検査",
        ),
    ] {
        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("init セグメントの処理に失敗した");
        let err = demuxer
            .handle_media_segment(&rewritten)
            .expect_err("trun ごとの saio offset が 1 バイトずれた入力を受理してしまった");
        assert_demux_decode_error(err, ErrorKind::InvalidData, expected_reason, description);
    }
}

/// 空の `trun` は SAI 位置を進めず、後続の `trun` の offset は先行する SAI 長だけ進む
#[test]
fn senc_saio_empty_trun_does_not_advance_position() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let rewritten = rewrite_senc_saio_offsets(
        &media_segment,
        &[0, 1, 1],
        &[24, 18],
        |p, trun_sai_sizes| {
            assert_eq!(
                trun_sai_sizes,
                &[0, 24, 18],
                "空の trun の SAI 長が 0 でない"
            );
            per_trun_saio_offsets(p, trun_sai_sizes)
        },
    );
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("空の trun を含むセグメントを処理できない");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }

    let shifted = rewrite_senc_saio_offsets(
        &media_segment,
        &[0, 1, 1],
        &[24, 18],
        |p, trun_sai_sizes| {
            let mut offsets = per_trun_saio_offsets(p, trun_sai_sizes);
            offsets[1] += 1;
            offsets
        },
    );
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&shifted)
        .expect_err("空の trun の後の saio offset が 1 バイトずれた入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "saio offset 1 points to",
        "空の trun の後の saio offset の位置の検査",
    );
}

/// `senc` が `CountOnly` の場合は全サンプルの SAI 長が 0 として `saio` の位置を照合する
#[test]
fn senc_saio_count_only_truns_use_zero_sai_lengths() {
    let encryption_info = SampleEncryptionInfo {
        iv: Vec::new(),
        subsamples: Vec::new(),
        kid: None,
        constant_iv: None,
    };
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cbc1", 1, 0, Some(vec![0x77; 8])),
        vec![Some(encryption_info.clone()), Some(encryption_info.clone())],
    );
    let rewritten =
        rewrite_senc_saio_offsets(&media_segment, &[1, 1], &[0, 0], |p, trun_sai_sizes| {
            assert_eq!(
                trun_sai_sizes,
                &[0, 0],
                "CountOnly の trun の SAI 長が 0 でない"
            );
            per_trun_saio_offsets(p, trun_sai_sizes)
        });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("CountOnly の senc を持つセグメントを処理できない");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    for sample in &samples {
        assert_eq!(
            sample.encryption_info.as_ref(),
            Some(&encryption_info),
            "CountOnly の senc から復元した暗号化情報が入力と一致しない"
        );
    }

    let shifted =
        rewrite_senc_saio_offsets(&media_segment, &[1, 1], &[0, 0], |p, trun_sai_sizes| {
            let mut offsets = per_trun_saio_offsets(p, trun_sai_sizes);
            offsets[1] += 1;
            offsets
        });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&shifted)
        .expect_err("CountOnly の後続の saio offset が 1 バイトずれた入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "saio offset 1 points to",
        "CountOnly の saio offset の位置の検査",
    );
}

/// 0 件の `senc` では `saio` の offset が 0 個または SAI 先頭を指す 1 個なら成功し、
/// 1 バイトずれた 1 個は `InvalidData` になる
#[test]
fn senc_saio_zero_samples_offsets() {
    let encryption_info = SampleEncryptionInfo {
        iv: Vec::new(),
        subsamples: Vec::new(),
        kid: None,
        constant_iv: None,
    };
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cbc1", 1, 0, Some(vec![0x77; 8])),
        vec![Some(encryption_info)],
    );
    for (make_offsets, description) in [
        (
            Box::new(|_p: usize| Vec::<usize>::new()) as Box<dyn FnOnce(usize) -> Vec<usize>>,
            "offset が 0 個の saio",
        ),
        (
            Box::new(|p: usize| vec![p]),
            "offset が SAI 先頭を指す 1 個の saio",
        ),
    ] {
        let rewritten = rewrite_zero_sample_senc_segment(&media_segment, make_offsets);
        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("init セグメントの処理に失敗した");
        let samples = demuxer
            .handle_media_segment(&rewritten)
            .expect("0 件の senc を持つセグメントを処理できない");
        assert!(samples.is_empty(), "{description} で 0 サンプルが返らない");
    }

    let shifted = rewrite_zero_sample_senc_segment(&media_segment, |p| vec![p + 1]);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&shifted)
        .expect_err("0 件の senc で 1 バイトずれた saio offset を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "saio offset 0 points to",
        "0 件の senc の saio offset の位置の検査",
    );
}

/// `moof` より前に `free` ボックスがある場合も `moof_offset` を基準に `senc` の位置を求める
#[test]
fn boxes_before_moof_keep_senc_saio_positions() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let prefixed = prepend_free_box_to_min_len(&media_segment, media_segment.len() + 8);
    assert!(
        prefixed.len() > media_segment.len(),
        "moof の前に free ボックスが置かれていない"
    );
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&prefixed)
        .expect("moof より前に free ボックスがあるセグメントを処理できない");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// 暗号化されていない映像トラックと暗号化された音声トラックの 2 トラックの
/// init セグメント / メディアセグメントと、音声の暗号化情報を返す
///
/// メディアセグメントの `traf` は映像が先、音声が後になる。
fn build_clear_video_and_encrypted_audio_segments() -> (Vec<u8>, Vec<u8>, SampleEncryptionInfo) {
    let audio_encryption = SampleEncryptionInfo {
        iv: vec![0x22; 8],
        subsamples: vec![Subsample {
            bytes_of_clear_data: 3,
            bytes_of_protected_data: 4,
        }],
        kid: None,
        constant_iv: None,
    };
    let video_sample = create_video_sample(16);
    let audio_sample = Sample {
        track_kind: TrackKind::Audio,
        timescale: NonZeroU32::new(AUDIO_TIMESCALE).expect("タイムスケールは非ゼロ"),
        sample_entry: Some(create_enca_sample_entry()),
        duration: 1000,
        keyframe: true,
        composition_time_offset: None,
        data_offset: 16,
        data_size: 16,
        encryption_info: Some(audio_encryption.clone()),
    };
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut media_segment = muxer
        .create_media_segment_metadata(&[video_sample, audio_sample])
        .expect("複数トラックのメディアセグメントの作成に失敗した");
    media_segment.extend_from_slice(&[0u8; 32]);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");
    (init_segment, media_segment, audio_encryption)
}

/// `senc` を持たない `traf` の後に `senc` を持つ `traf` が続く場合も、
/// それぞれの `traf` の `senc` の位置を正しく対応付ける
#[test]
fn senc_on_second_traf_after_clear_traf_resolves_encryption_info() {
    let (init_segment, media_segment, audio_encryption) =
        build_clear_video_and_encrypted_audio_segments();

    let (moof_box, _) = MoofBox::decode(&media_segment).expect("moof のデコードに失敗した");
    assert_eq!(
        moof_box.traf_boxes.len(),
        2,
        "2 つの traf を持つセグメントを期待した"
    );
    assert!(
        moof_box.traf_boxes[0]
            .unknown_boxes
            .iter()
            .all(|unknown_box| unknown_box.box_type.as_bytes() != b"senc"),
        "1 番目の traf に senc がある"
    );
    assert!(
        moof_box.traf_boxes[1]
            .unknown_boxes
            .iter()
            .any(|unknown_box| unknown_box.box_type.as_bytes() == b"senc"),
        "2 番目の traf に senc がない"
    );

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&media_segment)
        .expect("senc を持たない traf の後の traf の senc を解決できない");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    let audio_sample = samples
        .iter()
        .find(|sample| sample.track.kind == TrackKind::Audio)
        .expect("音声トラックのサンプルがない");
    assert_eq!(
        audio_sample.encryption_info.as_ref(),
        Some(&audio_encryption),
        "2 番目の traf の senc から復元した暗号化情報が入力と一致しない"
    );
    let video_sample = samples
        .iter()
        .find(|sample| sample.track.kind == TrackKind::Video)
        .expect("映像トラックのサンプルがない");
    assert!(
        video_sample.encryption_info.is_none(),
        "senc を持たない traf のサンプルに暗号化情報が付いている"
    );
}

/// 読み飛ばすトラックの `traf` が暗号化トラックの前にある場合も、
/// 暗号化トラックの `senc` と `saio` の位置照合が正しく動く
///
/// 読み飛ばす `traf` に `senc` がある場合とない場合の両方を確認する。
#[test]
fn skipped_traf_before_encrypted_traf_keeps_senc_saio_alignment() {
    for add_senc_to_skipped in [false, true] {
        let (init_segment, media_segment, audio_encryption) =
            build_clear_video_and_encrypted_audio_segments();
        // 1 番目の映像トラックを読み飛ばすハンドラー種別にする
        let init_segment = rewrite_init_segment(&init_segment, |moov_box| {
            moov_box.trak_boxes[0].mdia_box.hdlr_box.handler_type = *b"meta";
        });
        let media_segment = if add_senc_to_skipped {
            rewrite_media_segment_moof(&media_segment, |moof_box| {
                // 読み飛ばす traf に senc を追加する。中身はデコードされないため
                // CountOnly の senc でよい
                moof_box.traf_boxes[0]
                    .unknown_boxes
                    .push(build_count_only_senc_box(1));
                // 追加した senc の分だけ moof が伸び、2 番目の traf の senc の位置も
                // 後ろにずれるため、2 番目の traf の saio offset を合わせる
                point_saio_to_senc_sai(moof_box, 1);
            })
        } else {
            media_segment
        };
        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("init セグメントの処理に失敗した");
        let samples = demuxer
            .handle_media_segment(&media_segment)
            .expect("読み飛ばす traf の後の暗号化 traf を処理できない");
        assert_eq!(
            samples.len(),
            1,
            "読み飛ばすトラックを除いて 1 サンプルが返る"
        );
        let audio_sample = samples
            .iter()
            .find(|sample| sample.track.kind == TrackKind::Audio)
            .expect("音声トラックのサンプルがない");
        assert_eq!(
            audio_sample.encryption_info.as_ref(),
            Some(&audio_encryption),
            "読み飛ばす traf の後の暗号化 traf の暗号化情報が入力と一致しない"
        );
    }
}

/// `traf` の子ボックスの順番が mux の出力と異なり、`senc` が `trun` より前にあっても
/// 入力の生バイト列から `senc` の位置を求めて整合検査を通す
#[test]
fn senc_before_trun_in_raw_moof_resolves_encryption_info() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let rewritten = move_first_traf_senc_before_trun(&media_segment);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("senc が trun より前にあるセグメントを処理できない");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `largesize` の `senc` でも実際の 16 バイトヘッダーを使って SAI 位置を求める
#[test]
fn largesize_senc_resolves_encryption_info() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        let senc_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
            .expect("traf に senc が見つからない");
        let old_senc = traf_box.unknown_boxes[senc_index].clone();
        let old_size = usize::try_from(old_senc.box_size.get())
            .expect("テスト用の senc のサイズが usize に収まる");
        let new_senc = UnknownBox {
            box_type: old_senc.box_type,
            // 8 バイトのヘッダーを 16 バイトの largesize ヘッダーにする
            box_size: BoxSize::U64(
                u64::try_from(old_size + 8).expect("テスト用の senc のサイズが u64 に収まる"),
            ),
            payload: old_senc.payload,
        };
        traf_box.unknown_boxes[senc_index] = new_senc;
        // `senc` のヘッダーが 8 バイト伸びるため、`saio` の offset を新しい SAI 先頭に合わせる
        point_saio_to_senc_sai(moof_box, 0);
    });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("largesize の senc を持つセグメントを処理できない");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// 明示的な `base_data_offset` と非ゼロの `file_offset` でも整合する入力から暗号化情報を返す
#[test]
fn explicit_base_data_offset_with_file_offset_resolves_encryption_info() {
    const FILE_OFFSET: u64 = 1024;
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let rewritten = rewrite_media_segment_moof_with_data_offset_shift(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.tfhd_box.base_data_offset = Some(FILE_OFFSET);
        traf_box.tfhd_box.default_base_is_moof = false;
        // `base_data_offset` の追加で `senc` の位置が 8 バイト後ろにずれるため、
        // `saio` の offset を新しい SAI 先頭に合わせる
        point_saio_to_senc_sai(moof_box, 0);
    });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment_with_file_offset(&rewritten, FILE_OFFSET)
        .expect("明示的な base_data_offset と file_offset を持つセグメントを処理できない");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `senc` 単独の入力では生 `moof` 走査を行わないため、サイズ 0 の `trun` を追加しても
/// 従来どおり受理する
#[test]
fn senc_only_with_size_zero_trun_is_accepted() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let senc_only = rewrite_media_segment_moof(&media_segment, |moof_box| {
        remove_first_traf_unknown_box(moof_box, *b"saiz");
        remove_first_traf_unknown_box(moof_box, *b"saio");
    });
    let rewritten = insert_zero_size_trun_at_end_of_first_traf(&senc_only);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("senc 単独の入力でサイズ 0 の trun を含むセグメントを処理できない");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `senc` と `saiz` だけが併存する入力でも生 `moof` 走査を行わないため、
/// サイズ 0 の `trun` を追加しても従来どおり受理する
#[test]
fn senc_with_saiz_only_with_size_zero_trun_is_accepted() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let senc_and_saiz = rewrite_media_segment_moof(&media_segment, |moof_box| {
        remove_first_traf_unknown_box(moof_box, *b"saio");
    });
    let rewritten = insert_zero_size_trun_at_end_of_first_traf(&senc_and_saiz);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("senc と saiz だけが併存する入力でサイズ 0 の trun を含むセグメントを処理できない");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `senc` と `saio` を併存させた入力では、サイズ 0 の `trun` を生 `moof` 走査で拒否する
#[test]
fn senc_and_saio_with_size_zero_trun_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        two_subsample_encryption_infos(),
    );
    let senc_and_saio = rewrite_media_segment_moof(&media_segment, |moof_box| {
        remove_first_traf_unknown_box(moof_box, *b"saiz");
    });
    let rewritten = insert_zero_size_trun_at_end_of_first_traf(&senc_and_saio);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("senc と saio の併存でサイズ 0 の trun を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "found box with size=0 in traf",
        "senc と saio の併存時の生 moof 走査",
    );
}

/// `senc` 単独の入力では従来どおり暗号化情報を復元する
#[test]
fn senc_only_resolves_encryption_info() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        remove_first_traf_unknown_box(moof_box, *b"saiz");
        remove_first_traf_unknown_box(moof_box, *b"saio");
    });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("senc 単独のセグメントを処理できない");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `senc` と `saiz` だけが併存する入力でも `saiz` を照合して暗号化情報を復元する
#[test]
fn senc_with_saiz_only_resolves_encryption_info() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        remove_first_traf_unknown_box(moof_box, *b"saio");
    });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("senc と saiz だけが併存するセグメントを処理できない");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `senc` と `saio` だけが併存する入力でも `saio` を照合して暗号化情報を復元する
#[test]
fn senc_with_saio_only_resolves_encryption_info() {
    let encryption_infos = two_subsample_encryption_infos();
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        encryption_infos.clone(),
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        remove_first_traf_unknown_box(moof_box, *b"saiz");
    });
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&rewritten)
        .expect("senc と saio だけが併存するセグメントを処理できない");
    assert_eq!(samples.len(), 2, "2 サンプルが返る");
    for (sample, expected) in samples.iter().zip(encryption_infos.iter()) {
        assert_eq!(
            sample.encryption_info.as_ref(),
            expected.as_ref(),
            "senc から復元した暗号化情報が入力と一致しない"
        );
    }
}

/// `senc` と `saiz` だけが併存する場合に `saiz` の件数・既定長・個別長が
/// `senc` と食い違う入力を `InvalidData` にする
#[test]
fn senc_with_saiz_only_mismatches_are_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        two_subsample_encryption_infos(),
    );
    let saio_removed = rewrite_media_segment_moof(&media_segment, |moof_box| {
        remove_first_traf_unknown_box(moof_box, *b"saio");
    });
    let cases = [
        (
            SaizBox {
                aux_info_type: None,
                aux_info_type_parameter: 0,
                default_sample_info_size: 0,
                sample_count: 1,
                sample_info_sizes: vec![24],
            },
            "saiz sample count 1 does not match senc sample count 2",
            "senc と saiz だけが併存する場合の saiz の件数不一致",
        ),
        (
            SaizBox {
                aux_info_type: None,
                aux_info_type_parameter: 0,
                default_sample_info_size: 24,
                sample_count: 2,
                sample_info_sizes: Vec::new(),
            },
            "does not match saiz default_sample_info_size 24",
            "senc と saiz だけが併存する場合の saiz の既定長不一致",
        ),
        (
            SaizBox {
                aux_info_type: None,
                aux_info_type_parameter: 0,
                default_sample_info_size: 0,
                sample_count: 2,
                sample_info_sizes: vec![18, 24],
            },
            "does not match saiz sample_info_sizes value 18",
            "senc と saiz だけが併存する場合の saiz の個別長不一致",
        ),
    ];
    for (saiz_box, expected_reason, description) in cases {
        let rewritten = rewrite_first_traf_senc_saiz(&saio_removed, None, Some(&saiz_box));
        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("init セグメントの処理に失敗した");
        let err = demuxer
            .handle_media_segment(&rewritten)
            .expect_err("senc と saiz だけが併存する不一致入力を受理してしまった");
        assert_demux_decode_error(err, ErrorKind::InvalidData, expected_reason, description);
    }
}

/// `senc` と `saio` だけが併存する場合に `saio` の offset が `senc` の SAI 先頭から
/// ずれている入力を `InvalidData` にする
#[test]
fn senc_with_saio_only_offset_mismatch_is_invalid_data() {
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cenc", 1, 16, None),
        two_subsample_encryption_infos(),
    );
    let saiz_removed = rewrite_media_segment_moof(&media_segment, |moof_box| {
        remove_first_traf_unknown_box(moof_box, *b"saiz");
    });
    let rewritten =
        rewrite_senc_saio_offsets(&saiz_removed, &[1, 1], &[24, 18], |p, _| vec![p + 1]);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("senc と saio だけが併存する不一致入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "saio offset 0 points to",
        "senc と saio だけが併存する場合の saio の位置不一致",
    );
}

/// `senc` が `CountOnly` の場合に `saiz.default_sample_info_size` が 0 でない入力を
/// `InvalidData` にする
#[test]
fn senc_saiz_count_only_non_zero_default_is_invalid_data() {
    let encryption_info = SampleEncryptionInfo {
        iv: Vec::new(),
        subsamples: Vec::new(),
        kid: None,
        constant_iv: None,
    };
    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cbc1", 1, 0, Some(vec![0x77; 8])),
        vec![Some(encryption_info.clone()), Some(encryption_info)],
    );
    let saiz_box = SaizBox {
        aux_info_type: None,
        aux_info_type_parameter: 0,
        default_sample_info_size: 16,
        sample_count: 2,
        sample_info_sizes: Vec::new(),
    };
    let rewritten = rewrite_first_traf_senc_saiz(&media_segment, None, Some(&saiz_box));
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&rewritten)
        .expect_err("CountOnly の senc と 0 でない既定長の saiz を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "does not match saiz default_sample_info_size 16",
        "CountOnly の senc と 0 でない既定長の saiz の検査",
    );
}
