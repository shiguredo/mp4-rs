//! サンプル数の予算のテスト
//!
//! 1 回に処理するメディアセグメントから返すサンプルの総数の上限を確認する。

use super::*;

use super::allocation::measure_thread_allocations_and_peak;
use super::media_segment::extend_mdat_to_len;

/// `CountOnly` の映像サンプルを持つ、長さが `target_len` バイトのメディアセグメントと init セグメントを返す
///
/// テストターゲットごとの基準セグメント生成関数を使う薄いラッパーである。
fn build_budget_segment(sample_count: u32, target_len: usize) -> (Vec<u8>, Vec<u8>) {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.tfhd_box.default_sample_size = Some(1);
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(sample_count);
    });
    let segment = extend_mdat_to_len(&rewritten, target_len);
    (init_segment, segment)
}

/// 入力長が 4 の倍数でない場合も、整数除算で求めた予算の境界になること
#[test]
fn sample_budget_uses_integer_division_boundaries() {
    // L = 1,048,575 のとき L / 4 の端数は切り捨てられ、予算は 262,143 件になる
    let (init_segment, segment) = build_budget_segment(262_143, 1_048_575);
    assert_eq!(segment.len(), 1_048_575, "入力の長さが 1,048,575 バイト");
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    assert_eq!(
        demuxer
            .handle_media_segment(&segment)
            .expect("端数を切り捨てた予算ちょうどのサンプル数が受理されない")
            .len(),
        262_143,
        "端数を切り捨てた予算と返るサンプル数が一致する"
    );

    for (sample_count, target_len, should_succeed) in [
        (262_144u32, 1_048_575usize, false),
        (65_537, 262_147, false),
        (65_537, 262_148, true),
    ] {
        let (init_segment, segment) = build_budget_segment(sample_count, target_len);
        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("init セグメントの処理に失敗した");
        if should_succeed {
            assert_eq!(
                demuxer
                    .handle_media_segment(&segment)
                    .expect("L / 4 が 65,536 を超える境界で受理されない")
                    .len(),
                65_537,
                "L / 4 が 65,536 を超える境界で返るサンプル数"
            );
        } else {
            let err = demuxer
                .handle_media_segment(&segment)
                .expect_err("端数を含む予算の境界を超える入力を受理してしまった");
            assert_demux_decode_error(
                err,
                ErrorKind::InvalidData,
                "total sample count exceeds sample budget",
                "端数を含む入力長に対するサンプル数の予算",
            );
        }
    }
}

/// `CountOnly` のサンプル数に対する予算の境界と、従来の入力長超過との優先順位を確認する
#[test]
fn count_only_trun_sample_budget_boundaries() {
    const SEGMENT_LEN: usize = 1_048_576;

    let (init_segment, segment) = build_budget_segment(262_144, SEGMENT_LEN);
    assert_eq!(segment.len(), SEGMENT_LEN, "入力の長さが 1 MiB");
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let samples = demuxer
        .handle_media_segment(&segment)
        .expect("予算ちょうどのサンプル数が受理されない");
    assert_eq!(samples.len(), 262_144, "返るサンプル数が予算と一致する");
    assert!(
        samples[0].sample_entry.is_some(),
        "最初のサンプルにはサンプルエントリーが付く"
    );
    assert!(
        samples
            .last()
            .expect("サンプルがある")
            .sample_entry
            .is_none(),
        "同じエントリーが続くサンプルには付かない"
    );

    for sample_count in [262_145u32, 1_048_576] {
        let (init_segment, segment) = build_budget_segment(sample_count, SEGMENT_LEN);
        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("init セグメントの処理に失敗した");
        let err = demuxer
            .handle_media_segment(&segment)
            .expect_err("サンプル数の予算を超える入力を受理してしまった");
        assert_demux_decode_error(
            err,
            ErrorKind::InvalidData,
            "total sample count exceeds sample budget",
            "1 MiB の入力に対するサンプル数の予算",
        );
    }

    // 入力長 200,000 では固定の下限 65,536 件が予算になる
    const SMALL_SEGMENT_LEN: usize = 200_000;
    let (init_segment, segment) = build_budget_segment(65_536, SMALL_SEGMENT_LEN);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    assert_eq!(
        demuxer
            .handle_media_segment(&segment)
            .expect("下限ちょうどのサンプル数が受理されない")
            .len(),
        65_536,
        "固定の下限ちょうどの件数が返る"
    );

    let (init_segment, segment) = build_budget_segment(65_537, SMALL_SEGMENT_LEN);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&segment)
        .expect_err("固定の下限を 1 件超える入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds sample budget",
        "固定の下限を 1 件超えるサンプル数",
    );

    // 入力のバイト数も超える場合は、従来の入力長超過の理由を優先する
    let (init_segment, segment) = build_budget_segment(200_001, SMALL_SEGMENT_LEN);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&segment)
        .expect_err("入力のバイト数を超える入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds data size",
        "入力のバイト数超過を予算超過より優先する",
    );
}

/// セグメント側では `mdat` の後ろのボックスも `L = data.len()` に含まれること
#[test]
fn sample_budget_counts_boxes_after_mdat_for_segment_demuxer() {
    let (init_segment, mut segment) = build_budget_segment(65_537, 262_147);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&segment)
        .expect_err("予算を 1 件超える入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds sample budget",
        "mdat 後方のボックスを含まない入力長での予算",
    );

    // `mdat` の後ろに 8 バイトの `free` ボックスを足すと L が 262,155 になり、予算は 65,538 件になる
    segment.extend_from_slice(&8u32.to_be_bytes());
    segment.extend_from_slice(b"free");
    assert_eq!(segment.len(), 262_155, "mdat 後方のボックスを含む入力長");
    let samples = demuxer
        .handle_media_segment(&segment)
        .expect("mdat 後方のボックスを含む入力長で受理されない");
    assert_eq!(samples.len(), 65_537, "返るサンプル数");
}

/// 複数の `trun` の合計が予算を超える場合も、予算超過として拒否されること
#[test]
fn multiple_truns_count_toward_sample_budget() {
    const SEGMENT_LEN: usize = 1_048_576;

    for (second_count, should_succeed) in [(131_072u32, true), (131_073, false)] {
        let (init_segment, media_segment) = build_init_and_media_segments();
        let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
            let traf_box = &mut moof_box.traf_boxes[0];
            traf_box.tfhd_box.default_sample_size = Some(1);
            let base_trun = traf_box.trun_boxes[0].clone();
            let mut first_trun = base_trun.clone();
            first_trun.samples = TrunSamples::CountOnly(131_072);
            let mut second_trun = base_trun;
            second_trun.samples = TrunSamples::CountOnly(second_count);
            traf_box.trun_boxes = vec![first_trun, second_trun];
        });
        let segment = extend_mdat_to_len(&rewritten, SEGMENT_LEN);
        let mut demuxer = Fmp4SegmentDemuxer::new();
        demuxer
            .handle_init_segment(&init_segment)
            .expect("init セグメントの処理に失敗した");
        if should_succeed {
            assert_eq!(
                demuxer
                    .handle_media_segment(&segment)
                    .expect("複数の trun の合計が予算ちょうどで受理されない")
                    .len(),
                262_144,
                "複数の trun から返る合計サンプル数が予算と一致する"
            );
        } else {
            let err = demuxer
                .handle_media_segment(&segment)
                .expect_err("複数の trun の合計が予算を超える入力を受理してしまった");
            assert_demux_decode_error(
                err,
                ErrorKind::InvalidData,
                "total sample count exceeds sample budget",
                "複数の trun の合計に対するサンプル数の予算",
            );
        }
    }
}

/// 対応トラックの `traf` を 2 つ持ち、各 `traf` は予算以下だが合計が予算を超える場合に
/// `total sample count exceeds sample budget` になること
///
/// エラー後に正当なセグメントを処理し、作業用の sample description index と累積 DTS が
/// 書き戻されていないことも control と比較して確認する。
#[test]
fn multiple_trafs_count_toward_sample_budget() {
    const SEGMENT_LEN: usize = 200_000;

    let (init_segment, media_segment) = build_init_and_media_segments();
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let base_traf = moof_box.traf_boxes[0].clone();
        let mut first_traf = base_traf.clone();
        first_traf.tfhd_box.default_sample_size = Some(1);
        first_traf.tfhd_box.default_sample_duration = Some(1);
        first_traf.trun_boxes[0].samples = TrunSamples::CountOnly(40_000);
        let mut second_traf = base_traf;
        second_traf.tfhd_box.default_sample_size = Some(1);
        second_traf.trun_boxes[0].samples = TrunSamples::CountOnly(40_000);
        moof_box.traf_boxes = vec![first_traf, second_traf];
    });
    let segment = extend_mdat_to_len(&rewritten, SEGMENT_LEN);
    assert_eq!(segment.len(), SEGMENT_LEN, "入力の長さが 200,000 バイト");

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&segment)
        .expect_err("複数の traf の合計が予算を超える入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds sample budget",
        "複数の traf にわたるサンプル数の予算",
    );

    // 1 つ目の traf の処理中に作業用の sample description index と累積 DTS が進むため、
    // 書き戻されていればこのセグメントの先頭サンプルの値が control とずれる
    // tfdt の無いセグメントで、累積 DTS が書き戻されていれば timestamp が 40,000 進む
    let post_error_segment = rewrite_tfdt(&media_segment, None);
    let samples = demuxer
        .handle_media_segment(&post_error_segment)
        .expect("予算超過のエラー後に正当なメディアセグメントを処理できない");
    let mut control = Fmp4SegmentDemuxer::new();
    control
        .handle_init_segment(&init_segment)
        .expect("control の init セグメントの処理に失敗した");
    let expected = control
        .handle_media_segment(&post_error_segment)
        .expect("control のメディアセグメントの処理に失敗した");
    assert_eq!(
        samples.len(),
        expected.len(),
        "エラー後のサンプル数が変わった"
    );
    assert_eq!(
        samples[0].sample_entry, expected[0].sample_entry,
        "予算超過のエラー後に sample_entry が変わった"
    );
    assert_eq!(
        samples[0].timestamp, expected[0].timestamp,
        "予算超過のエラー後に timestamp が変わった"
    );
}

/// サンプル数の予算超過は、暗号化情報の解決より前に判定されること
#[test]
fn sample_budget_check_precedes_encryption_resolution() {
    const SAMPLE_COUNT: u32 = 65_537;
    const SEGMENT_LEN: usize = 262_144;

    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry(320, 240),
        vec![Some(SampleEncryptionInfo {
            iv: vec![0x11; 16],
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.tfhd_box.default_sample_size = Some(1);
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(SAMPLE_COUNT);
    });
    let segment = prepend_free_box_to_min_len(&rewritten, SEGMENT_LEN);
    assert_eq!(segment.len(), SEGMENT_LEN, "入力の長さが 262,144 バイト");

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let err = demuxer
        .handle_media_segment(&segment)
        .expect_err("予算を超える暗号化入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds sample budget",
        "暗号化情報の解決前のサンプル数の予算",
    );
}

/// 単一の `traf` が予算を超える場合はサンプルの展開に伴う大きな割り当てを行わずに拒否し、
/// 成功時は出力用の配列を二重に確保しないこと
///
/// 返却された `Vec<Sample>` の容量と割り当てのピークを記録し、全件分の出力配列が
/// 1 本だけであることを確認する。以前の `PendingSample` を経由する実装も、要素のサイズと
/// アラインメントが一致すれば `collect()` が領域を再利用し得るため、このテストだけで
/// 旧経路との差を検出できるとは限らない。
/// 予算超過時に展開を始めていないことは、割り当てのピークが 64 KiB 未満であることで
/// 粗く確認する。
#[test]
fn sample_budget_rejects_before_expansion_and_keeps_one_output_array() {
    const SAMPLE_COUNT: usize = 262_144;
    const SEGMENT_LEN: usize = 1_048_576;

    let (init_segment, segment) = build_budget_segment(SAMPLE_COUNT as u32, SEGMENT_LEN);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let (result, allocated_bytes, peak_bytes) =
        measure_thread_allocations_and_peak(|| demuxer.handle_media_segment(&segment));
    assert!(
        allocated_bytes >= peak_bytes,
        "割り当ての合計が最大値より小さい: allocated={allocated_bytes}, peak={peak_bytes}"
    );
    let samples = result.expect("予算ちょうどの入力を処理できない");
    assert_eq!(samples.len(), SAMPLE_COUNT, "展開したサンプル数");
    let capacity = samples.capacity();
    let sample_size = std::mem::size_of::<shiguredo_mp4::demux::Sample<'static>>();
    assert!(
        capacity >= SAMPLE_COUNT,
        "出力配列の容量がサンプル数より小さい"
    );
    let output_bytes = capacity
        .checked_mul(sample_size)
        .expect("出力配列のバイト数が usize に収まる");
    assert!(
        peak_bytes >= output_bytes,
        "割り当てのピークが出力配列の容量より小さい: capacity={capacity}, sample_size={sample_size}, peak={peak_bytes}"
    );
    // `record_reallocation` は再確保の前後を論理サイズの差として記録する。
    // 再確保が別領域の確保と解放で行われた場合に備え、2 配列分未満であることを確認する
    assert!(
        peak_bytes < output_bytes.saturating_mul(2),
        "出力配列の容量={capacity}、要素サイズ={sample_size}、割り当て最大={peak_bytes} であり、全件分の出力配列を二重に確保している疑いがある"
    );

    let (init_segment, over_segment) = build_budget_segment(SAMPLE_COUNT as u32 + 1, SEGMENT_LEN);
    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let (result, over_allocated_bytes, over_peak_bytes) =
        measure_thread_allocations_and_peak(|| demuxer.handle_media_segment(&over_segment));
    assert!(
        over_allocated_bytes >= over_peak_bytes && over_peak_bytes > 0,
        "割り当ての計測ができていない: allocated={over_allocated_bytes}, peak={over_peak_bytes}"
    );
    let err = result.expect_err("予算を 1 件超える入力を受理してしまった");
    assert_demux_decode_error(
        err,
        ErrorKind::InvalidData,
        "total sample count exceeds sample budget",
        "単一 traf の予算超過",
    );
    assert!(
        over_peak_bytes < 64 * 1024,
        "予算超過の判定前に展開を始めている疑いがある: 割り当て最大={over_peak_bytes}"
    );
}

/// `senc` が `CountOnly` のとき、demux が件数分の暗号化情報を展開しないこと
///
/// constant IV のトラックで 65,536 件のサンプルを宣言する。`senc` は 16 バイトの
/// `CountOnly` なので、サンプルごとの `SampleEncryptionInfo` を `Vec` に展開すると
/// その要素サイズ分の追加領域が必要になる。割り当てのピークが出力配列と中間配列の
/// 半分の和未満に収まることを確認し、件数分の中間配列を展開していないことを確認する。
#[test]
fn count_only_senc_does_not_allocate_per_sample_encryption_infos() {
    const SAMPLE_COUNT: u32 = 65_536;
    const SEGMENT_LEN: usize = 262_144;

    let (init_segment, media_segment) = build_encrypted_init_and_media_segments(
        create_encv_sample_entry_with_tenc(*b"cbc1", 1, 0, Some(vec![0x77; 8])),
        vec![Some(SampleEncryptionInfo {
            iv: Vec::new(),
            subsamples: Vec::new(),
            kid: None,
            constant_iv: None,
        })],
    );
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.tfhd_box.default_sample_size = Some(1);
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(SAMPLE_COUNT);
        let senc_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"senc")
            .expect("traf に senc が見つからない");
        traf_box.unknown_boxes[senc_index] = build_count_only_senc_box(SAMPLE_COUNT);
        let saiz_index = traf_box
            .unknown_boxes
            .iter()
            .position(|unknown_box| unknown_box.box_type.as_bytes() == b"saiz")
            .expect("traf に saiz が見つからない");
        // `saiz` は件数だけの `senc` に合わせて、各サンプルの長さ 0 を件数分並べる
        let saiz_box = SaizBox {
            aux_info_type: None,
            aux_info_type_parameter: 0,
            default_sample_info_size: 0,
            sample_count: SAMPLE_COUNT,
            sample_info_sizes: vec![0; SAMPLE_COUNT as usize],
        };
        traf_box.unknown_boxes[saiz_index] = unknown_box_from_bytes(
            saiz_box
                .encode_to_vec()
                .expect("saiz のエンコードに失敗した"),
        );
        // `trun` を `CountOnly` に変えて `senc` の位置がずれるため、`saio` の offset を
        // `senc` の SAI 先頭に合わせる
        point_saio_to_senc_sai(moof_box, 0);
    });
    let segment = extend_mdat_to_len(&rewritten, SEGMENT_LEN);
    assert_eq!(segment.len(), SEGMENT_LEN, "入力の長さが 262,144 バイト");

    let mut demuxer = Fmp4SegmentDemuxer::new();
    demuxer
        .handle_init_segment(&init_segment)
        .expect("init セグメントの処理に失敗した");
    let (result, _, peak_bytes) =
        measure_thread_allocations_and_peak(|| demuxer.handle_media_segment(&segment));
    let samples = result.expect("CountOnly の senc を持つセグメントを処理できない");
    assert_eq!(
        samples.len(),
        SAMPLE_COUNT as usize,
        "展開したサンプル数が入力の宣言と一致しない"
    );
    assert!(
        samples.iter().all(|sample| sample
            .encryption_info
            .as_ref()
            .is_some_and(|info| info.iv.is_empty() && info.subsamples.is_empty())),
        "CountOnly の senc から復元した暗号化情報が空の IV とサブサンプルを持たない"
    );
    let capacity = samples.capacity();
    let sample_size = std::mem::size_of::<shiguredo_mp4::demux::Sample<'static>>();
    let output_bytes = capacity
        .checked_mul(sample_size)
        .expect("出力配列のバイト数が usize に収まる");
    // サンプルごとの `SampleEncryptionInfo` を件数分確保すると、その要素サイズ分の
    // 追加領域が必要になる。中間配列の半分のサイズも下回ることで、件数分の中間配列を
    // 展開していないことを確認する
    let encryption_info_size = std::mem::size_of::<shiguredo_mp4::boxes::SampleEncryptionInfo>();
    let expansion_bytes = capacity
        .checked_mul(encryption_info_size)
        .expect("中間配列のバイト数が usize に収まる");
    assert!(
        peak_bytes < output_bytes + expansion_bytes / 2,
        "出力配列の容量={capacity}、要素サイズ={sample_size}、割り当て最大={peak_bytes} であり、件数分の暗号化情報を展開している疑いがある"
    );
}
