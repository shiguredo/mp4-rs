//! `Mp4FileDemuxer` のエラー状態の契約の単体テスト
//!
//! エラー状態が 1 回の呼び出しで解除されず、`required_input` は `None` のまま、
//! `tracks`・`next_sample`・`prev_sample`・`seek` は同じエラーを返し続けることを確認する。
//! また、エラー状態の `handle_input` が入力を処理せず、保存済みのエラーを
//! 新しいエラーで上書きしないことを確認する。

use std::time::Duration;

use shiguredo_mp4::demux::{Input, Mp4FileDemuxer};

const TEST_MP4_FILE: &[u8] = include_bytes!("testdata/beep-aac-audio.mp4");

/// エラー状態にしたあと、`tracks`・`next_sample`・`prev_sample`・`seek` が
/// 同じエラーを返し続け、`required_input` は `None` のままで
/// `last_error` が保持されること
#[test]
fn error_state_persists_across_calls() {
    let mut demuxer = Mp4FileDemuxer::new();
    demuxer.handle_input(Input {
        position: 0,
        data: &TEST_MP4_FILE[..4],
    });

    let first_error = demuxer
        .last_error()
        .expect("不十分な入力のあとエラー状態になっていない")
        .to_string();
    assert!(
        demuxer.required_input().is_none(),
        "エラー状態の required_input が None ではない"
    );

    for attempt in 0..2 {
        let error = demuxer
            .tracks()
            .expect_err("エラー状態の tracks がエラーを返さなかった");
        assert_eq!(
            error.to_string(),
            first_error,
            "{} 回目の tracks が最初のエラーと違う",
            attempt + 1
        );
        assert_eq!(
            demuxer
                .last_error()
                .expect("エラー状態の last_error が None になった")
                .to_string(),
            first_error,
            "{} 回目の tracks のあとで last_error が最初のエラーと違う",
            attempt + 1
        );
        assert!(
            demuxer.required_input().is_none(),
            "{} 回目の tracks のあとで required_input が None ではない",
            attempt + 1
        );
    }

    let error = demuxer
        .next_sample()
        .expect_err("エラー状態の next_sample がエラーを返さなかった");
    assert_eq!(
        error.to_string(),
        first_error,
        "next_sample が最初のエラーと違う"
    );
    let error = demuxer
        .prev_sample()
        .expect_err("エラー状態の prev_sample がエラーを返さなかった");
    assert_eq!(
        error.to_string(),
        first_error,
        "prev_sample が最初のエラーと違う"
    );
    let error = demuxer
        .seek(Duration::from_secs(0))
        .expect_err("エラー状態の seek がエラーを返さなかった");
    assert_eq!(error.to_string(), first_error, "seek が最初のエラーと違う");
    assert_eq!(
        demuxer
            .last_error()
            .expect("エラー状態の last_error が None になった")
            .to_string(),
        first_error,
        "next_sample・prev_sample・seek のあとで last_error が最初のエラーと違う"
    );
    assert!(
        demuxer.required_input().is_none(),
        "next_sample・prev_sample・seek のあとで required_input が None ではない"
    );
}

/// エラー状態の `handle_input` が要求範囲を満たすファイル全体の入力を処理しないこと
#[test]
fn error_state_ignores_handle_input() {
    let mut demuxer = Mp4FileDemuxer::new();
    demuxer.handle_input(Input {
        position: 0,
        data: &TEST_MP4_FILE[..4],
    });
    let first_error = demuxer
        .last_error()
        .expect("不十分な入力のあとエラー状態になっていない")
        .to_string();

    // 要求範囲を満たすファイル全体を渡しても、エラー状態のあいだは処理されない
    demuxer.handle_input(Input {
        position: 0,
        data: TEST_MP4_FILE,
    });
    assert_eq!(
        demuxer
            .last_error()
            .expect("全体の入力を渡したあとに last_error が None になった")
            .to_string(),
        first_error,
        "エラー状態で全体の入力を渡すと last_error が変わった"
    );
    for attempt in 0..2 {
        let error = demuxer
            .tracks()
            .expect_err("エラー状態の tracks がエラーを返さなかった");
        assert_eq!(
            error.to_string(),
            first_error,
            "全体の入力を渡したあとの {} 回目の tracks が最初のエラーと違う",
            attempt + 1
        );
    }
}

/// エラー状態の `handle_input` が保存済みのエラーを新しいエラーで上書きしないこと
///
/// 最初の要求範囲を満たさない入力でエラー状態にしたあと、範囲は満たすが
/// `ftyp` 以外のボックスヘッダーになる 32 バイトの入力（size=8、type=free の
/// 8 バイトヘッダー + 24 バイトの 0）を渡す。エラー状態で入力を処理すると
/// 新しい `DecodeError` で上書きされるため、これを検出する。
#[test]
fn error_state_does_not_overwrite_error_with_handle_input() {
    let mut demuxer = Mp4FileDemuxer::new();
    demuxer.handle_input(Input {
        position: 0,
        data: &TEST_MP4_FILE[..4],
    });
    let first_error = demuxer
        .last_error()
        .expect("不十分な入力のあとエラー状態になっていない")
        .to_string();

    let mut invalid_box_header = [0u8; 32];
    invalid_box_header[..4].copy_from_slice(&8u32.to_be_bytes());
    invalid_box_header[4..8].copy_from_slice(b"free");
    demuxer.handle_input(Input {
        position: 0,
        data: &invalid_box_header,
    });
    assert_eq!(
        demuxer
            .last_error()
            .expect("不正なボックスヘッダーの入力を渡したあとに last_error が None になった")
            .to_string(),
        first_error,
        "エラー状態で不正なボックスヘッダーを渡すと last_error が上書きされた"
    );
    let error = demuxer
        .tracks()
        .expect_err("エラー状態の tracks がエラーを返さなかった");
    assert_eq!(
        error.to_string(),
        first_error,
        "不正なボックスヘッダーを渡したあとの tracks が最初のエラーと違う"
    );
    assert!(
        demuxer.required_input().is_none(),
        "不正なボックスヘッダーを渡したあとの required_input が None ではない"
    );
}
