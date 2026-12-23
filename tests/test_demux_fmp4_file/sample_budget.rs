//! ファイル demuxer のサンプル数の予算と割り当てのテスト
//!
//! 予算内の 1 MiB のメディアセグメントを処理するときの出力配列と、
//! 予算超過時に展開を始めないことを確認する。

use super::*;

use super::media_segment::extend_mdat_to_len;

/// `CountOnly` の映像サンプルを持つ、長さが `target_len` バイトのメディアセグメントと init セグメントを返す
///
/// テストターゲットごとの基準セグメント生成関数を使う薄いラッパーである。
fn build_budget_file(sample_count: u32, target_len: usize) -> (Vec<u8>, Vec<u8>) {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.tfhd_box.default_sample_size = Some(1);
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(sample_count);
    });
    let segment = extend_mdat_to_len(&rewritten, target_len);
    (init_segment, segment)
}

/// エラーがサンプル数の予算超過であることを確認する
fn assert_sample_budget_error(error: &DemuxError) {
    match error {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidData,
                "エラー種別が InvalidData ではない (reason={})",
                error.reason,
            );
            assert!(
                error
                    .reason
                    .contains("total sample count exceeds sample budget"),
                "サンプル数の予算超過の理由になっていない (reason={})",
                error.reason,
            );
        }
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
}

/// ファイル demuxer がサンプル数の予算内の 1 MiB セグメントを展開し、出力配列を二重に確保しないこと
#[test]
fn file_demuxer_sample_budget_keeps_one_output_array() {
    const SAMPLE_COUNT: usize = 262_144;
    const SEGMENT_LEN: usize = 1_048_576;

    let (init_segment, media_segment) = build_budget_file(SAMPLE_COUNT as u32, SEGMENT_LEN);
    assert_eq!(
        media_segment.len(),
        SEGMENT_LEN,
        "メディアセグメントが 1 MiB"
    );
    let mut file_data = init_segment;
    file_data.extend_from_slice(&media_segment);
    let mut demuxer = Fmp4FileDemuxer::new();
    feed_init_segment(&mut demuxer, &file_data);

    let (sample_count, allocated_bytes, peak_bytes) = measure_thread_allocations_and_peak(|| {
        feed_required_input(&mut demuxer, &file_data);
        let mut count = 0;
        for index in 0..SAMPLE_COUNT {
            let sample = demuxer
                .next_sample()
                .expect("保留サンプルの取り出しに失敗した")
                .expect("保留サンプルが不足している");
            if index == 0 {
                assert!(
                    sample.sample_entry.is_some(),
                    "最初のサンプルにはサンプルエントリーが付く"
                );
            } else {
                assert!(
                    sample.sample_entry.is_none(),
                    "同じサンプルエントリーが続くサンプルには付かない"
                );
            }
            assert_eq!(sample.data_size, 1, "各サンプルのデータサイズは 1 バイト");
            count += 1;
        }
        count
    });
    assert_eq!(
        sample_count, SAMPLE_COUNT,
        "展開して取り出したサンプル数が予算と一致する"
    );
    assert!(
        allocated_bytes >= peak_bytes,
        "割り当ての合計が最大値より小さい: allocated={allocated_bytes}, peak={peak_bytes}"
    );

    let sample_size = std::mem::size_of::<shiguredo_mp4::demux::Sample<'static>>();
    let single_array_bytes = SAMPLE_COUNT * sample_size;
    assert!(
        peak_bytes >= single_array_bytes,
        "割り当てのピークが 1 配列分より小さい: single_array_bytes={single_array_bytes}, peak={peak_bytes}"
    );
    // ファイル側は Vec<PendingSample> に加えて安定ソートの作業領域（要素数の約半分）を
    // 確保するため、現在のピークは 1 配列分の約 1.5 倍になる。旧実装は展開用の配列と
    // ファイル側の配列が同時に存在して 2 配列分になる。ここでは PendingSample と Sample が
    // 同じサイズである現状を前提に、Sample のサイズから 2 配列分を見積もり、
    // 2 配列分未満であることを確認する
    let double_allocation_threshold = single_array_bytes * 2;
    assert!(
        peak_bytes < double_allocation_threshold,
        "1 配列分のおよそのバイト数={single_array_bytes}、割り当て最大={peak_bytes} であり、全件分の出力配列を二重に確保している疑いがある"
    );
}

/// `mdat` の後ろに大きなボックスがあっても、サンプル数の基準は `moof` 先頭から `mdat` 末尾までであり、
/// `mdat` 後方のボックスを `L` に含めないこと
#[test]
fn file_demuxer_sample_budget_excludes_boxes_after_mdat() {
    const SEGMENT_LEN: usize = 1_048_576;

    let (init_segment, media_segment) = build_budget_file(262_145, SEGMENT_LEN);
    let mut file_data = init_segment;
    file_data.extend_from_slice(&media_segment);
    // `mdat` の直後に 1 MiB の `free` ボックスを置く。L に含まれれば予算が 524,288 件になり、
    // 262,145 件が受理されてしまう
    let free_box_size = 1_048_576u32;
    file_data.extend_from_slice(&free_box_size.to_be_bytes());
    file_data.extend_from_slice(b"free");
    let free_end = file_data.len() + (free_box_size as usize - 8);
    file_data.resize(free_end, 0);

    let mut demuxer = Fmp4FileDemuxer::new();
    feed_init_segment(&mut demuxer, &file_data);
    feed_required_input(&mut demuxer, &file_data);
    assert_sample_budget_error(
        demuxer
            .last_error()
            .expect("mdat 後方のボックスを L に含めたため予算超過エラーが保持されていない"),
    );
}

/// ファイル demuxer が予算を超えるセグメントを展開せず、エラーを last_error と next_sample で返すこと
///
/// 予算超過時に展開を始めていないことは、割り当てのピークが 64 KiB 未満であることで粗く確認する。
#[test]
fn file_demuxer_rejects_over_budget_without_expansion() {
    const SEGMENT_LEN: usize = 1_048_576;

    for sample_count in [262_145u32, 1_048_576] {
        let (init_segment, media_segment) = build_budget_file(sample_count, SEGMENT_LEN);
        let mut file_data = init_segment;
        file_data.extend_from_slice(&media_segment);
        let mut demuxer = Fmp4FileDemuxer::new();
        feed_init_segment(&mut demuxer, &file_data);

        let ((), allocated_bytes, peak_bytes) = measure_thread_allocations_and_peak(|| {
            feed_required_input(&mut demuxer, &file_data);
        });
        assert!(
            allocated_bytes >= peak_bytes && peak_bytes > 0,
            "割り当ての計測ができていない: sample_count={sample_count}, allocated={allocated_bytes}, peak={peak_bytes}"
        );
        assert!(
            peak_bytes < 64 * 1024,
            "予算超過の判定前に展開を始めている疑いがある: sample_count={sample_count}, 割り当て最大={peak_bytes}"
        );
        assert_sample_budget_error(
            demuxer
                .last_error()
                .expect("サンプル数の予算超過エラーが保持されていない"),
        );
        let error = demuxer
            .next_sample()
            .expect_err("保持したエラーが next_sample から返らない");
        assert_sample_budget_error(&error);
    }
}
