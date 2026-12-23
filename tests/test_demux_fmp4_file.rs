//! `Fmp4FileDemuxer` の意図的なエラーパスと、
//! `Fmp4SegmentMuxer` の出力を書き換えないと作れない入力の単体テスト
//!
//! 意図的なエラーパスの対象は次の 5 つである。
//!
//! - `moof` と `mdat` の間にサイズが 0 のボックスがあるファイル。
//!   32 ビットの size=0 はコンテナの最後のボックスなので、その後ろに `mdat` は存在し得ず、
//!   size=1 + largesize=0 は仕様上の意味が定められていない。どちらも読み飛ばし先を決められないためエラーにする
//! - `mdat` より先に `moof` が出るファイル。`mdat` が存在しない壊れたファイルとしてエラーにする
//! - `moof` と `mdat` の間のボックスの largesize が大きすぎて、次の位置を計算できないファイル
//! - `moof` と `mdat` の間のボックスの宣言サイズがファイルの末尾を超えるファイル。
//!   読み飛ばし先がファイルの外になるため、`mdat` が見つからないエラーにする
//! - 入力のバイト数を超えるサンプル数を宣言する件数だけの `trun` を含むファイル。
//!   内部の `Fmp4SegmentDemuxer` が返すサンプルの総数の上限で `InvalidData` になる
//!
//! サイズが 0 のボックスの検査がないと `mdat` を探す位置が進まず、`required_input()` が同じ範囲を要求し続けて
//! 入力の供給ループが終わらなくなる。これを検出するため、供給ループには回数の上限を設ける。
//!
//! `moof` と `mdat` の間、`mdat` の後ろのボックスを読み飛ばせる正常系は PBT で検証する。
//! 意図的なエラーパスは固定入力で契約を検証するため、PBT ではなく単体テストとして置く。
//!
//! 取り出し順と `traf` の並び順が入れ替わる入力の `sample_entry` の約束のように、
//! `Fmp4SegmentMuxer` の出力を書き換えないと作れない入力も、
//! `rewrite_init_segment` / `rewrite_media_segment_moof` で組み立てて単体テストとして置く。
//!
//! CENC (DRM) の初期化データについては、`pssh` を保持した init セグメントを含むファイルで
//! `pssh_boxes()` が init セグメントの `pssh` を返すことを確認する。
//!
//! `tfdt` の無いセグメントの `timestamp` が、内部の `Fmp4SegmentDemuxer` の累積 DTS に
//! なることを確認する。
//!
//! 大きな未知サンプルエントリーと多数のサンプルを持つ入力では、サンプル数分の
//! サンプルエントリーを複製しないことを、テスト専用のグローバルアロケーターで
//! 割り当て量を計測して確認する。

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    num::NonZeroU32,
};

use shiguredo_mp4::{
    BoxSize, BoxType, Decode, Encode, ErrorKind, TrackKind, Uint,
    boxes::{
        Avc1Box, AvccBox, FtypBox, HdlrBox, MoofBox, MoovBox, PsshBox, SampleEntry, TfdtBox,
        TrunSamples, UnknownBox, VisualSampleEntryFields,
    },
    demux::{DemuxError, Fmp4FileDemuxer, Input},
    mux::{Fmp4SegmentMuxer, Sample, SegmentMuxerOptions},
};

const VIDEO_TIMESCALE: u32 = 90_000;
const AUDIO_TIMESCALE: u32 = 48_000;

/// 入力の供給ループの回数の上限
///
/// 正当なファイルの供給は `ftyp` + `moov` + `moof` + `mdat` で 10 回に満たない。
/// `moof` と `mdat` の間で位置が進まない実装を検出できるだけの余裕を持たせる
const MAX_FEED_COUNT: usize = 64;

/// 未知サンプルエントリーの複製量を測るテストで使うサンプル数
const CLONE_TEST_SAMPLE_COUNT: usize = 20_000;

thread_local! {
    /// 現在のスレッドで割り当て量を数えるかどうか
    static COUNT_ALLOCATIONS: Cell<bool> = const { Cell::new(false) };

    /// 現在のスレッドで数えた割り当てバイト数の合計
    static ALLOCATED_BYTES: Cell<usize> = const { Cell::new(0) };
}

/// テスト中だけスレッドごとの割り当てバイト数を数えるアロケーター
struct CountingAllocator;

// 安全性: すべての割り当て操作を標準ライブラリの `System` に委譲する。
// `GlobalAlloc` の契約は `System` が満たし、追加の操作は割り当て量の記録だけである。
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_allocation(layout.size());
        // 安全性: `System` に委譲する。レイアウトの妥当性は呼び出し側の `GlobalAlloc` 契約による。
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_allocation(layout.size());
        // 安全性: `System` に委譲する。レイアウトの妥当性は呼び出し側の `GlobalAlloc` 契約による。
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // 安全性: `System` に委譲する。ポインターとレイアウトの妥当性は呼び出し側の契約による。
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_allocation(new_size);
        // 安全性: `System` に委譲する。ポインターとレイアウトの妥当性は呼び出し側の契約による。
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL_ALLOCATOR: CountingAllocator = CountingAllocator;

/// 現在のスレッドが割り当て量を数えていれば、バイト数を加算する
fn record_allocation(size: usize) {
    let _ = COUNT_ALLOCATIONS.try_with(|counting| {
        if counting.get() {
            let _ = ALLOCATED_BYTES.try_with(|allocated| {
                allocated.set(allocated.get().saturating_add(size));
            });
        }
    });
}

/// 割り当て量の計測中だけ有効にし、終了時に必ず無効へ戻す
struct AllocationCountingGuard;

impl Drop for AllocationCountingGuard {
    fn drop(&mut self) {
        let _ = COUNT_ALLOCATIONS.try_with(|counting| counting.set(false));
    }
}

/// 現在のスレッドで発生した割り当てバイト数の合計を測りながら `f` を実行する
fn measure_thread_allocations(f: impl FnOnce()) -> usize {
    ALLOCATED_BYTES.with(|allocated| allocated.set(0));
    COUNT_ALLOCATIONS.with(|counting| counting.set(true));
    let _guard = AllocationCountingGuard;
    f();
    ALLOCATED_BYTES.with(|allocated| allocated.get())
}

/// 指定解像度の `SampleEntry::Avc1` を組み立てる
fn create_avc1_sample_entry(width: u16, height: u16) -> SampleEntry {
    SampleEntry::Avc1(Avc1Box {
        visual: VisualSampleEntryFields {
            data_reference_index: VisualSampleEntryFields::DEFAULT_DATA_REFERENCE_INDEX,
            width,
            height,
            horizresolution: VisualSampleEntryFields::DEFAULT_HORIZRESOLUTION,
            vertresolution: VisualSampleEntryFields::DEFAULT_VERTRESOLUTION,
            frame_count: VisualSampleEntryFields::DEFAULT_FRAME_COUNT,
            compressorname: VisualSampleEntryFields::NULL_COMPRESSORNAME,
            depth: VisualSampleEntryFields::DEFAULT_DEPTH,
        },
        avcc_box: AvccBox {
            avc_profile_indication: 66,
            profile_compatibility: 0,
            avc_level_indication: 30,
            length_size_minus_one: Uint::new(3),
            sps_list: vec![],
            pps_list: vec![],
            chroma_format: None,
            bit_depth_luma_minus8: None,
            bit_depth_chroma_minus8: None,
            sps_ext_list: vec![],
        },
        unknown_boxes: vec![],
    })
}

/// payload が `data_size` バイトの映像サンプル 1 個分の `Sample` を組み立てる
fn create_video_sample(data_size: usize) -> Sample {
    Sample {
        encryption_info: None,
        track_kind: TrackKind::Video,
        timescale: NonZeroU32::new(VIDEO_TIMESCALE).expect("タイムスケールは非ゼロ"),
        sample_entry: Some(create_avc1_sample_entry(320, 240)),
        duration: 3000,
        keyframe: true,
        composition_time_offset: None,
        data_offset: 0,
        data_size,
    }
}

/// payload が `data_size` バイトの音声サンプル 1 個分の `Sample` を組み立てる
fn create_audio_sample(data_size: usize) -> Sample {
    let box_type = BoxType::Normal(*b"test");
    Sample {
        encryption_info: None,
        track_kind: TrackKind::Audio,
        timescale: NonZeroU32::new(AUDIO_TIMESCALE).expect("タイムスケールは非ゼロ"),
        sample_entry: Some(SampleEntry::Unknown(UnknownBox {
            box_type,
            box_size: BoxSize::with_payload_size(box_type, 0)
                .expect("テスト用のボックスサイズが u64 に収まる"),
            payload: Vec::new(),
        })),
        duration: 1,
        keyframe: true,
        composition_time_offset: None,
        data_offset: 0,
        data_size,
    }
}

/// 正当な init セグメントとメディアセグメント（`moof` + `mdat` payload 付き）を組み立てる
///
/// demux 側の検証では構文的に正しいバイト列が必要なため、別 muxer の公開 API だけで生成する。
fn build_init_and_media_segments() -> (Vec<u8>, Vec<u8>) {
    // payload 長はこのファイルで検証するエラーパスには無関係の任意値
    let payload = [0u8; 16];

    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut media_segment = muxer
        .create_media_segment_metadata(&[create_video_sample(payload.len())])
        .expect("media セグメントの作成に失敗した");
    media_segment.extend_from_slice(&payload);

    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");

    (init_segment, media_segment)
}

/// メディアセグメントの `moof` の直後に `between_bytes` を挿し込む
///
/// `trun` の `data_offset` は補正しない。このファイルで作る入力は、
/// サンプルを読む前に `mdat` を探す段階でエラーになるためである。
fn insert_bytes_between_moof_and_mdat(media_segment: &[u8], between_bytes: &[u8]) -> Vec<u8> {
    let (_moof_box, moof_size) =
        MoofBox::decode(media_segment).expect("media セグメントからの moof デコードに失敗した");

    let mut inserted = media_segment[..moof_size].to_vec();
    inserted.extend_from_slice(between_bytes);
    inserted.extend_from_slice(&media_segment[moof_size..]);
    inserted
}

/// `required_input()` が `Some` の間、要求された範囲だけを `handle_input` に渡す
///
/// 上限を超えた場合はテスト失敗としてパニックする。`required_input()` が同じ範囲を要求し続けると、
/// この関数が終わらずテストがハングするためである
fn feed_required_input(demuxer: &mut Fmp4FileDemuxer, file_data: &[u8]) {
    let mut count = 0;
    while demuxer.required_input().is_some() {
        feed_one_required_input(demuxer, file_data, &mut count);
    }
}

/// `required_input()` が要求する範囲を 1 回だけ供給する
fn feed_one_required_input(
    demuxer: &mut Fmp4FileDemuxer,
    file_data: &[u8],
    feed_count: &mut usize,
) {
    let required = demuxer
        .required_input()
        .expect("処理に必要な入力範囲がある");
    let start = required.position as usize;
    let end = match required.size {
        Some(required_size) => start.saturating_add(required_size).min(file_data.len()),
        None => file_data.len(),
    };
    demuxer.handle_input(Input {
        position: required.position,
        data: file_data.get(start..end).unwrap_or(&[]),
    });

    *feed_count += 1;
    assert!(
        *feed_count <= MAX_FEED_COUNT,
        "入力の供給が {MAX_FEED_COUNT} 回を超えた。required_input() が同じ範囲を要求し続けている"
    );
}

/// `moof` と `mdat` の間にサイズが 0 のボックスがあるファイルは、
/// 入力の供給が終わった後に `DecodeError` を返すこと
///
/// 32 ビットの size=0 と、size=1 + largesize=0 の両方を確認する
#[test]
fn decode_error_size_zero_box_between_moof_and_mdat() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // 32 ビットの size=0 の `free` ボックス（payload 4 バイト）と、size=1 + largesize=0 の `free` ボックス
    let mut variable_size_box = Vec::new();
    variable_size_box.extend_from_slice(&0u32.to_be_bytes());
    variable_size_box.extend_from_slice(b"free");
    variable_size_box.extend_from_slice(&[0u8; 4]);

    let mut large_variable_size_box = Vec::new();
    large_variable_size_box.extend_from_slice(&1u32.to_be_bytes());
    large_variable_size_box.extend_from_slice(b"free");
    large_variable_size_box.extend_from_slice(&0u64.to_be_bytes());

    let cases = [
        ("32 ビットの size=0", variable_size_box),
        ("size=1 + largesize=0", large_variable_size_box),
    ];

    for (label, between_bytes) in cases {
        let mut file_data = init_segment.clone();
        file_data.extend_from_slice(&insert_bytes_between_moof_and_mdat(
            &media_segment,
            &between_bytes,
        ));

        let mut demuxer = Fmp4FileDemuxer::new();
        feed_required_input(&mut demuxer, &file_data);

        match demuxer.next_sample() {
            Err(DemuxError::DecodeError(error)) => {
                assert_eq!(
                    error.kind,
                    ErrorKind::InvalidData,
                    "{label} のファイルでは InvalidData を期待した"
                );
                assert_eq!(
                    error.reason, "found box with size=0 between moof and mdat in media segment",
                    "{label} のファイルで、moof と mdat の間の size=0 のボックスを示すエラー理由を期待した"
                );
            }
            Err(other) => panic!("{label} のファイルで DecodeError を期待したが {other:?} だった"),
            Ok(sample) => {
                panic!("{label} のファイルで DecodeError を期待したが Ok({sample:?}) だった")
            }
        }
    }
}

/// `mdat` より先に `moof` が出るファイルは `DecodeError` を返すこと
///
/// `moof` と `mdat` の間の読み飛ばしは `mdat` だけを終了条件にする。
/// `moof` は読み飛ばさず、`mdat` が存在しない壊れたファイルとしてエラーにする
#[test]
fn decode_error_moof_before_mdat() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let (_moof_box, moof_size) =
        MoofBox::decode(&media_segment).expect("media セグメントからの moof デコードに失敗した");

    // `moof` の直後に、もう 1 つ `moof` を置く
    let mut file_data = init_segment;
    file_data.extend_from_slice(&insert_bytes_between_moof_and_mdat(
        &media_segment,
        &media_segment[..moof_size],
    ));

    let mut demuxer = Fmp4FileDemuxer::new();
    feed_required_input(&mut demuxer, &file_data);

    match demuxer.next_sample() {
        Err(DemuxError::DecodeError(error)) => {
            assert_eq!(error.kind, ErrorKind::InvalidData, "InvalidData を期待した");
            assert_eq!(
                error.reason, "expected mdat box after moof",
                "mdat の代わりに moof が出たことを示すエラー理由を期待した"
            );
        }
        Err(other) => panic!("DecodeError を期待したが {other:?} だった"),
        Ok(sample) => panic!("DecodeError を期待したが Ok({sample:?}) だった"),
    }
}

/// `moof` と `mdat` の間のボックスの largesize が大きすぎて次の位置を計算できないと `DecodeError` を返すこと
///
/// 64 ビット環境では位置の加算がオーバーフローし、32 ビット環境ではボックスサイズを `usize` に変換できない。
/// どちらも次のボックスを読めないため、同じ種別のエラーにする。
///
/// largesize を 32 ビットに切り詰めるような誤りがあった場合も、エラー理由の違いで検出できる
#[test]
fn decode_error_box_offset_overflow_between_moof_and_mdat() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    // size=1 + 種別 `free` + largesize=u64::MAX のヘッダーを `moof` と `mdat` の間に置く
    let mut between_bytes = Vec::new();
    between_bytes.extend_from_slice(&1u32.to_be_bytes());
    between_bytes.extend_from_slice(b"free");
    between_bytes.extend_from_slice(&u64::MAX.to_be_bytes());

    let mut file_data = init_segment;
    file_data.extend_from_slice(&insert_bytes_between_moof_and_mdat(
        &media_segment,
        &between_bytes,
    ));

    let mut demuxer = Fmp4FileDemuxer::new();
    feed_required_input(&mut demuxer, &file_data);

    match demuxer.next_sample() {
        Err(DemuxError::DecodeError(error)) => {
            assert_eq!(error.kind, ErrorKind::InvalidData, "InvalidData を期待した");
            let expected_reason = if cfg!(target_pointer_width = "64") {
                "box offset overflow"
            } else {
                "box size exceeds usize::MAX"
            };
            assert_eq!(
                error.reason, expected_reason,
                "位置を計算できないことを示すエラー理由を期待した"
            );
        }
        Err(other) => panic!("DecodeError を期待したが {other:?} だった"),
        Ok(sample) => panic!("DecodeError を期待したが Ok({sample:?}) だった"),
    }
}

/// `moof` と `mdat` の間のボックスの宣言サイズがファイルの末尾を超えると `DecodeError` を返すこと
///
/// 宣言サイズの分だけ `mdat` を探す位置が進み、ファイルの末尾を超える。
/// その位置には `mdat` がないため、`mdat` が見つからないエラーになる。
///
/// `mdat` は置かない。置くと、宣言サイズの読み飛ばし先が `mdat` のヘッダーの位置に入り、
/// 狙った `mdat box not found after moof` ではなくサイズが 0 のボックスのエラーになることがある
#[test]
fn decode_error_box_after_moof_exceeds_file() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let (_moof_box, moof_size) =
        MoofBox::decode(&media_segment).expect("media セグメントからの moof デコードに失敗した");

    // `moof` の後ろに、size=100 を宣言した `free` ボックスのヘッダーと 8 バイトだけ置く（合計 16 バイト）
    let mut file_data = init_segment;
    file_data.extend_from_slice(&media_segment[..moof_size]);
    file_data.extend_from_slice(&100u32.to_be_bytes());
    file_data.extend_from_slice(b"free");
    file_data.extend_from_slice(&[0u8; 8]);

    let mut demuxer = Fmp4FileDemuxer::new();
    feed_required_input(&mut demuxer, &file_data);

    match demuxer.next_sample() {
        Err(DemuxError::DecodeError(error)) => {
            assert_eq!(error.kind, ErrorKind::InvalidData, "InvalidData を期待した");
            assert_eq!(
                error.reason, "mdat box not found after moof",
                "mdat が見つからないことを示すエラー理由を期待した"
            );
        }
        Err(other) => panic!("DecodeError を期待したが {other:?} だった"),
        Ok(sample) => panic!("DecodeError を期待したが Ok({sample:?}) だった"),
    }
}

/// 要求された位置が入力の終端より後ろになるときは、位置 0 からファイル全体を渡しても受理されないこと
///
/// 読み飛ばすボックスの宣言サイズがファイルの末尾を超えると、読み飛ばした先の位置が入力の終端より後ろになる。
/// この場合は入力の終端をファイルの終端とみなせないため、入力を拒否して `InvalidInput` の `DecodeError` になる
#[test]
fn decode_error_whole_file_input_beyond_file_end() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let (_moof_box, moof_size) =
        MoofBox::decode(&media_segment).expect("media セグメントからの moof デコードに失敗した");

    // `moof` の後ろに、size=100 を宣言した `free` ボックスのヘッダーと 8 バイトだけ置く（合計 16 バイト）
    let mut file_data = init_segment;
    file_data.extend_from_slice(&media_segment[..moof_size]);
    file_data.extend_from_slice(&100u32.to_be_bytes());
    file_data.extend_from_slice(b"free");
    file_data.extend_from_slice(&[0u8; 8]);

    // 要求された位置にかかわらず、常に位置 0 からファイル全体を渡す
    let mut demuxer = Fmp4FileDemuxer::new();
    let mut count = 0;
    while demuxer.required_input().is_some() {
        demuxer.handle_input(Input {
            position: 0,
            data: &file_data,
        });

        count += 1;
        assert!(
            count <= MAX_FEED_COUNT,
            "入力の供給が {MAX_FEED_COUNT} 回を超えた。required_input() が同じ範囲を要求し続けている"
        );
    }

    match demuxer.next_sample() {
        Err(DemuxError::DecodeError(error)) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidInput,
                "要求された位置が入力の終端より後ろにある入力では InvalidInput を期待した"
            );
        }
        Err(other) => panic!("DecodeError を期待したが {other:?} だった"),
        Ok(sample) => panic!("DecodeError を期待したが Ok({sample:?}) だった"),
    }
}

/// init セグメントの `moov` を `f` で書き換えたバイト列を返す
fn rewrite_init_segment(init_segment: &[u8], f: impl FnOnce(&mut MoovBox)) -> Vec<u8> {
    let (ftyp_box, ftyp_box_size) =
        FtypBox::decode(init_segment).expect("init セグメントからの ftyp デコードに失敗した");
    let (mut moov_box, moov_box_size) = MoovBox::decode(&init_segment[ftyp_box_size..])
        .expect("init セグメントからの moov デコードに失敗した");
    assert_eq!(
        ftyp_box_size + moov_box_size,
        init_segment.len(),
        "init セグメントは ftyp + moov のみを含む"
    );
    f(&mut moov_box);

    let mut rewritten = ftyp_box
        .encode_to_vec()
        .expect("ftyp のエンコードに失敗した");
    rewritten.extend_from_slice(
        &moov_box
            .encode_to_vec()
            .expect("moov のエンコードに失敗した"),
    );
    rewritten
}

/// メディアセグメントの `moof` を `f` で書き換え、`trun` の `data_offset` を `moof` のサイズの変化分だけ補正する
fn rewrite_media_segment_moof(media_segment: &[u8], f: impl FnOnce(&mut MoofBox)) -> Vec<u8> {
    let (mut moof_box, moof_box_size) =
        MoofBox::decode(media_segment).expect("media セグメントからの moof デコードに失敗した");
    f(&mut moof_box);

    // `data_offset` の補正は、書き換えた後のすべての `trun` の基準が `moof` の先頭であることを前提にしている
    for traf_box in &moof_box.traf_boxes {
        assert!(
            traf_box.tfhd_box.default_base_is_moof,
            "書き換えた後の traf は default_base_is_moof = true である"
        );
        assert_eq!(
            traf_box.tfhd_box.base_data_offset, None,
            "書き換えた後の traf は base_data_offset を明示しない"
        );
    }

    let rewritten_moof_size = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した")
        .len();
    let size_delta = i32::try_from(rewritten_moof_size as i64 - moof_box_size as i64)
        .expect("moof のサイズの差は i32 に収まる");
    for traf_box in &mut moof_box.traf_boxes {
        for trun_box in &mut traf_box.trun_boxes {
            let data_offset = trun_box.data_offset.expect("muxer は data_offset を書く");
            trun_box.data_offset = Some(
                data_offset
                    .checked_add(size_delta)
                    .expect("補正した data_offset は i32 に収まる"),
            );
        }
    }

    let mut rewritten = moof_box
        .encode_to_vec()
        .expect("moof のエンコードに失敗した");
    rewritten.extend_from_slice(&media_segment[moof_box_size..]);
    rewritten
}

/// 取り出し順と `traf` の並び順が入れ替わっても、`sample_entry` がファイル全体の取り出し順で変わること
///
/// 同じトラックの `traf` が複数あり sample description index が変わる入力では、内部の demuxer が
/// 返す `sample_entry` の有無が `traf` の並び順で決まる。取り出し順はタイムスタンプの順なので、
/// 並べ替えた後の直前のサンプルからサンプルエントリーの変化を判定し直す必要がある
#[test]
fn sample_entry_follows_retrieval_order_across_segments() {
    // 1 セグメント目は sample description index が 1 と 2 の 2 つの `traf`、2 セグメント目は index 2 の 1 つの `traf` にする
    let (init_segment, media_segment) = build_init_and_media_segments();

    let (first_entry, second_entry) = {
        let (_ftyp_box, ftyp_box_size) =
            FtypBox::decode(&init_segment).expect("init セグメントからの ftyp デコードに失敗した");
        let (moov_box, _) = MoovBox::decode(&init_segment[ftyp_box_size..])
            .expect("init セグメントからの moov デコードに失敗した");
        (
            moov_box.trak_boxes[0]
                .mdia_box
                .minf_box
                .stbl_box
                .stsd_box
                .entries[0]
                .clone(),
            create_avc1_sample_entry(640, 480),
        )
    };
    assert_ne!(
        first_entry, second_entry,
        "2 つのサンプルエントリーの内容が違う"
    );

    // stsd に 2 つ目のサンプルエントリーを足す
    let init_segment = rewrite_init_segment(&init_segment, |moov_box| {
        moov_box.trak_boxes[0]
            .mdia_box
            .minf_box
            .stbl_box
            .stsd_box
            .entries
            .push(second_entry.clone());
    });

    // 1 セグメント目: `traf` を複製し、1 つ目を index 1 で tfdt 90000、2 つ目を index 2 で tfdt 0 にする。
    // 並べ替えると index 2 のサンプルが先に来る
    let first_segment = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let mut duplicated_traf_box = moof_box.traf_boxes[0].clone();
        moof_box.traf_boxes[0].tfhd_box.sample_description_index = Some(1);
        moof_box.traf_boxes[0].tfdt_box = Some(TfdtBox {
            version: 1,
            base_media_decode_time: 90_000,
        });
        duplicated_traf_box.tfhd_box.sample_description_index = Some(2);
        duplicated_traf_box.tfdt_box = Some(TfdtBox {
            version: 0,
            base_media_decode_time: 0,
        });
        moof_box.traf_boxes.push(duplicated_traf_box);
    });

    // 2 セグメント目: index 2 の `traf` 1 つだけにする。
    // 内部の demuxer は直前の `traf` と同じ index なので `sample_entry` を付けないが、
    // 取り出し順で直前のサンプルは index 1 のサンプルなので、`sample_entry` を付ける必要がある
    let mut second_muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut second_segment = second_muxer
        .create_media_segment_metadata(&[create_video_sample(16)])
        .expect("media セグメントの作成に失敗した");
    second_segment.extend_from_slice(&[0u8; 16]);
    let second_segment = rewrite_media_segment_moof(&second_segment, |moof_box| {
        moof_box.traf_boxes[0].tfhd_box.sample_description_index = Some(2);
        moof_box.traf_boxes[0].tfdt_box = Some(TfdtBox {
            version: 1,
            base_media_decode_time: 100_000,
        });
    });

    let mut file_data = init_segment;
    file_data.extend_from_slice(&first_segment);
    file_data.extend_from_slice(&second_segment);

    let mut demuxer = Fmp4FileDemuxer::new();
    let mut samples = Vec::new();
    loop {
        match demuxer.next_sample() {
            Ok(Some(sample)) => samples.push((sample.timestamp, sample.sample_entry.cloned())),
            Ok(None) => break,
            Err(DemuxError::InputRequired(_)) => feed_required_input(&mut demuxer, &file_data),
            Err(error) => panic!("next_sample エラー: {error}"),
        }
    }

    // 各 `traf` は 1 サンプルなので、1 セグメント目は index 2、index 1 の順になり、
    // 2 セグメント目は index 2 の 1 サンプルになる。
    // 直前のサンプルからエントリーが変わるところにだけ `sample_entry` が付く。
    // 2 セグメント目のサンプルは、内部の demuxer の直前の `traf` と同じ index だが、
    // 取り出し順で直前のサンプルは index 1 なので `sample_entry` が付く
    let expected = vec![
        (0, Some(second_entry.clone())),
        (90_000, Some(first_entry.clone())),
        (100_000, Some(second_entry.clone())),
    ];
    assert_eq!(
        samples, expected,
        "取り出し順でサンプルエントリーが変わるところにだけ sample_entry が付く"
    );
}

/// 同じ内容のサンプルエントリーが別のインデックスにあっても、変更として通知しないこと
///
/// 同じトラックの `traf` で sample description index を 1 と 2 の間で切り替えても、
/// `stsd` の 2 つのエントリーの値が等しければ、最初のサンプル以外では `sample_entry` を付けない。
/// セグメントをまたいで別インデックスへ切り替える場合も同じであることを確認する。
#[test]
fn same_sample_entry_at_different_indices_is_not_emitted_again() {
    let (init_segment, media_segment) = build_init_and_media_segments();

    let first_entry = {
        let (_ftyp_box, ftyp_box_size) =
            FtypBox::decode(&init_segment).expect("init セグメントからの ftyp デコードに失敗した");
        let (moov_box, _) = MoovBox::decode(&init_segment[ftyp_box_size..])
            .expect("init セグメントからの moov デコードに失敗した");
        moov_box.trak_boxes[0]
            .mdia_box
            .minf_box
            .stbl_box
            .stsd_box
            .entries[0]
            .clone()
    };

    // 同じ内容のサンプルエントリーをインデックス 2 として追加する
    let init_segment = rewrite_init_segment(&init_segment, |moov_box| {
        moov_box.trak_boxes[0]
            .mdia_box
            .minf_box
            .stbl_box
            .stsd_box
            .entries
            .push(first_entry.clone());
    });

    // 1 セグメント目はインデックス 2、インデックス 1 の順に取り出される
    let first_segment = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let mut duplicated_traf_box = moof_box.traf_boxes[0].clone();
        moof_box.traf_boxes[0].tfhd_box.sample_description_index = Some(1);
        moof_box.traf_boxes[0].tfdt_box = Some(TfdtBox {
            version: 1,
            base_media_decode_time: 90_000,
        });
        duplicated_traf_box.tfhd_box.sample_description_index = Some(2);
        duplicated_traf_box.tfdt_box = Some(TfdtBox {
            version: 0,
            base_media_decode_time: 0,
        });
        moof_box.traf_boxes.push(duplicated_traf_box);
    });

    // 2 セグメント目はインデックス 2 のサンプルだけを、取り出し順で最後のサンプルより後に置く
    let mut second_muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut second_segment = second_muxer
        .create_media_segment_metadata(&[create_video_sample(16)])
        .expect("media セグメントの作成に失敗した");
    second_segment.extend_from_slice(&[0u8; 16]);
    let second_segment = rewrite_media_segment_moof(&second_segment, |moof_box| {
        moof_box.traf_boxes[0].tfhd_box.sample_description_index = Some(2);
        moof_box.traf_boxes[0].tfdt_box = Some(TfdtBox {
            version: 1,
            base_media_decode_time: 100_000,
        });
    });

    let mut file_data = init_segment;
    file_data.extend_from_slice(&first_segment);
    file_data.extend_from_slice(&second_segment);

    let mut demuxer = Fmp4FileDemuxer::new();
    let mut samples = Vec::new();
    loop {
        match demuxer.next_sample() {
            Ok(Some(sample)) => samples.push((sample.timestamp, sample.sample_entry.cloned())),
            Ok(None) => break,
            Err(DemuxError::InputRequired(_)) => feed_required_input(&mut demuxer, &file_data),
            Err(error) => panic!("next_sample エラー: {error}"),
        }
    }

    let expected = vec![(0, Some(first_entry)), (90_000, None), (100_000, None)];
    assert_eq!(
        samples, expected,
        "値が等しいサンプルエントリーを別インデックスへ切り替えても変更として通知してはいけない"
    );
}

/// 複数トラックの並べ替えでも、トラックごとに取り出し順のサンプルエントリーを管理すること
///
/// 映像と音声でそれぞれサンプルエントリーを持ち、映像だけ sample description index を切り替える。
/// セグメント内とセグメントをまたぐ並べ替えで、タイムスタンプ順の取り出し、トラックごとの
/// 最初のサンプルへの通知、値が変わった映像だけへの通知、変化しない音声への非通知を確認する。
#[test]
fn multiple_tracks_keep_sample_entry_state_and_retrieval_order() {
    const PAYLOAD_LEN: usize = 16;

    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut first_audio_sample = create_audio_sample(PAYLOAD_LEN);
    first_audio_sample.data_offset = PAYLOAD_LEN as u64;
    let mut first_segment = muxer
        .create_media_segment_metadata(&[create_video_sample(PAYLOAD_LEN), first_audio_sample])
        .expect("1 つ目のメディアセグメントの作成に失敗した");
    first_segment.extend_from_slice(&[0u8; PAYLOAD_LEN * 2]);
    let mut second_audio_sample = create_audio_sample(PAYLOAD_LEN);
    second_audio_sample.data_offset = PAYLOAD_LEN as u64;
    let mut second_segment = muxer
        .create_media_segment_metadata(&[create_video_sample(PAYLOAD_LEN), second_audio_sample])
        .expect("2 つ目のメディアセグメントの作成に失敗した");
    second_segment.extend_from_slice(&[0u8; PAYLOAD_LEN * 2]);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");

    let (video_track_id, audio_track_id, first_video_entry, audio_entry) = {
        let (_ftyp_box, ftyp_box_size) =
            FtypBox::decode(&init_segment).expect("init セグメントからの ftyp デコードに失敗した");
        let (moov_box, _) = MoovBox::decode(&init_segment[ftyp_box_size..])
            .expect("init セグメントからの moov デコードに失敗した");
        let mut video = None;
        let mut audio = None;
        for trak_box in &moov_box.trak_boxes {
            let track_id = trak_box.tkhd_box.track_id;
            let entry = trak_box.mdia_box.minf_box.stbl_box.stsd_box.entries[0].clone();
            match trak_box.mdia_box.hdlr_box.handler_type {
                HdlrBox::HANDLER_TYPE_VIDE => video = Some((track_id, entry)),
                HdlrBox::HANDLER_TYPE_SOUN => audio = Some((track_id, entry)),
                _ => {}
            }
        }
        let (video_track_id, first_video_entry) = video.expect("映像トラックがある");
        let (audio_track_id, audio_entry) = audio.expect("音声トラックがある");
        (
            video_track_id,
            audio_track_id,
            first_video_entry,
            audio_entry,
        )
    };

    // 映像の `stsd` に異なる内容の 2 つ目のサンプルエントリーを追加する
    let second_video_entry = create_avc1_sample_entry(640, 480);
    assert_ne!(
        first_video_entry, second_video_entry,
        "2 つの映像サンプルエントリーの内容が違う"
    );
    let init_segment = rewrite_init_segment(&init_segment, |moov_box| {
        let trak_box = moov_box
            .trak_boxes
            .iter_mut()
            .find(|trak_box| trak_box.tkhd_box.track_id == video_track_id)
            .expect("映像トラックが見つかる");
        trak_box
            .mdia_box
            .minf_box
            .stbl_box
            .stsd_box
            .entries
            .push(second_video_entry.clone());
    });

    // 1 セグメント目: 音声を先、映像を後に取り出し、映像はインデックス 1 のエントリーを使う
    let first_segment = rewrite_media_segment_moof(&first_segment, |moof_box| {
        for traf_box in &mut moof_box.traf_boxes {
            if traf_box.tfhd_box.track_id == video_track_id {
                traf_box.tfhd_box.sample_description_index = Some(1);
                traf_box.tfdt_box = Some(TfdtBox {
                    version: 1,
                    base_media_decode_time: 45_000,
                });
            } else if traf_box.tfhd_box.track_id == audio_track_id {
                traf_box.tfhd_box.sample_description_index = Some(1);
                traf_box.tfdt_box = Some(TfdtBox {
                    version: 1,
                    base_media_decode_time: 0,
                });
            }
        }
    });

    // 2 セグメント目: 映像を先、音声を後に取り出し、映像だけインデックス 2 へ切り替える
    let second_segment = rewrite_media_segment_moof(&second_segment, |moof_box| {
        for traf_box in &mut moof_box.traf_boxes {
            if traf_box.tfhd_box.track_id == video_track_id {
                traf_box.tfhd_box.sample_description_index = Some(2);
                traf_box.tfdt_box = Some(TfdtBox {
                    version: 1,
                    base_media_decode_time: 90_000,
                });
            } else if traf_box.tfhd_box.track_id == audio_track_id {
                traf_box.tfhd_box.sample_description_index = Some(1);
                traf_box.tfdt_box = Some(TfdtBox {
                    version: 1,
                    base_media_decode_time: 96_000,
                });
            }
        }
    });

    let mut file_data = init_segment;
    file_data.extend_from_slice(&first_segment);
    file_data.extend_from_slice(&second_segment);

    let mut demuxer = Fmp4FileDemuxer::new();
    let mut samples = Vec::new();
    loop {
        match demuxer.next_sample() {
            Ok(Some(sample)) => samples.push((
                sample.track.track_id,
                sample.timestamp,
                sample.sample_entry.cloned(),
            )),
            Ok(None) => break,
            Err(DemuxError::InputRequired(_)) => feed_required_input(&mut demuxer, &file_data),
            Err(error) => panic!("next_sample エラー: {error}"),
        }
    }

    let expected = vec![
        (audio_track_id, 0, Some(audio_entry)),
        (video_track_id, 45_000, Some(first_video_entry)),
        (video_track_id, 90_000, Some(second_video_entry)),
        (audio_track_id, 96_000, None),
    ];
    assert_eq!(
        samples, expected,
        "複数トラックの並べ替えとトラックごとの sample_entry の通知が合わない"
    );
}

// ===== CENC (DRM) の初期化データのテスト =====

/// init セグメントに格納する `pssh` の組を組み立てる
///
/// version 0（KID 一覧なし）と version 1（KID 一覧あり）を 1 つずつ含め、
/// 複数の `pssh` がそのままの順序で返ることを確認できるようにする。
fn create_pssh_boxes() -> Vec<PsshBox> {
    vec![
        PsshBox {
            version: 1,
            system_id: [0x01; 16],
            kids: vec![[0x11; 16], [0x22; 16]],
            data: vec![0xAA, 0xBB, 0xCC],
        },
        PsshBox {
            version: 0,
            system_id: [0x02; 16],
            kids: Vec::new(),
            data: vec![0xDD],
        },
    ]
}

/// `pssh_boxes()` が init セグメントの `pssh` を返すこと
///
/// `ftyp` + `moov` + `moof` + `mdat` を連結したファイルを `Fmp4FileDemuxer` に与え、
/// 初期化セグメントを処理する前は空、処理した後は init セグメントの `pssh` を返すことを確認する。
/// `pssh_boxes()` は内部の `Fmp4SegmentDemuxer` に委譲しているため、その値がそのまま見える。
#[test]
fn pssh_boxes_returns_init_segment_pssh_boxes() {
    let pssh_boxes = create_pssh_boxes();
    let options = SegmentMuxerOptions {
        pssh_boxes: pssh_boxes.clone(),
        ..Default::default()
    };
    let mut muxer =
        Fmp4SegmentMuxer::with_options(options).expect("Fmp4SegmentMuxer::with_options に失敗した");

    let payload = [0u8; 16];
    let mut media_segment = muxer
        .create_media_segment_metadata(&[create_video_sample(payload.len())])
        .expect("メディアセグメントの作成に失敗した");
    media_segment.extend_from_slice(&payload);
    let mut file_data = muxer
        .init_segment_bytes()
        .expect("pssh を含む init セグメントの作成に失敗した");
    file_data.extend_from_slice(&media_segment);

    let mut demuxer = Fmp4FileDemuxer::new();
    assert!(
        demuxer.pssh_boxes().is_empty(),
        "init セグメントを処理する前の pssh_boxes は空であるべき"
    );

    feed_required_input(&mut demuxer, &file_data);
    assert_eq!(
        demuxer.pssh_boxes(),
        pssh_boxes.as_slice(),
        "Fmp4FileDemuxer::pssh_boxes が init セグメントの pssh と一致しない"
    );

    // init セグメントの後ろのメディアセグメントも通常どおり取り出せる。
    // ファイル末尾の判定には追加の入力要求が発生するため、既存のテストと同じく
    // `InputRequired` のたびに要求された範囲を供給する
    let mut sample_sizes = Vec::new();
    loop {
        match demuxer.next_sample() {
            Ok(Some(sample)) => sample_sizes.push(sample.data_size),
            Ok(None) => break,
            Err(DemuxError::InputRequired(_)) => feed_required_input(&mut demuxer, &file_data),
            Err(error) => panic!("next_sample エラー: {error}"),
        }
    }
    assert_eq!(
        sample_sizes,
        vec![payload.len()],
        "メディアセグメントのサンプルが 1 個だけ取り出せるべき"
    );
}

// ===== tfdt のテスト =====

/// `tfdt` の無いセグメントの `timestamp` が、直前のセグメントの累積 DTS になること
///
/// 1 個目のセグメントの `tfdt` を 90000 にし、2 個目のセグメントの `tfdt` を削除する。
/// 2 個目の先頭 `timestamp` が 93000 になることで、`Fmp4FileDemuxer` が内部の
/// `Fmp4SegmentDemuxer` の累積 DTS を使うことを確認する。
#[test]
fn tfdt_absent_segment_uses_accumulated_decode_time() {
    let (init_segment, first_segment) = build_init_and_media_segments();
    let first_segment = rewrite_media_segment_moof(&first_segment, |moof_box| {
        moof_box.traf_boxes[0].tfdt_box = Some(TfdtBox {
            version: 1,
            base_media_decode_time: 90_000,
        });
    });

    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut second_segment = muxer
        .create_media_segment_metadata(&[create_video_sample(16)])
        .expect("メディアセグメントの作成に失敗した");
    second_segment.extend_from_slice(&[0u8; 16]);
    let second_segment = rewrite_media_segment_moof(&second_segment, |moof_box| {
        moof_box.traf_boxes[0].tfdt_box = None;
    });

    let mut file_data = init_segment;
    file_data.extend_from_slice(&first_segment);
    file_data.extend_from_slice(&second_segment);

    let mut demuxer = Fmp4FileDemuxer::new();
    let mut timestamps = Vec::new();
    loop {
        match demuxer.next_sample() {
            Ok(Some(sample)) => timestamps.push(sample.timestamp),
            Ok(None) => break,
            Err(DemuxError::InputRequired(_)) => feed_required_input(&mut demuxer, &file_data),
            Err(error) => panic!("next_sample エラー: {error}"),
        }
    }
    assert_eq!(
        timestamps,
        vec![90_000, 93_000],
        "tfdt の無いセグメントの timestamp が累積 DTS になっていない"
    );
}

// ===== サンプル数の上限 =====

/// 入力のバイト数を超えるサンプル数を宣言する件数だけの `trun` を含むファイルで、
/// `next_sample` が `ErrorKind::InvalidData` の `DemuxError::DecodeError` を返すこと
#[test]
fn count_only_trun_exceeding_data_size_is_decode_error() {
    let (init_segment, media_segment) = build_init_and_media_segments();
    let rewritten = rewrite_media_segment_moof(&media_segment, |moof_box| {
        moof_box.traf_boxes[0].trun_boxes[0].samples = TrunSamples::CountOnly(16_777_216);
    });
    let mut file_data = init_segment;
    file_data.extend_from_slice(&rewritten);

    let mut demuxer = Fmp4FileDemuxer::new();
    feed_required_input(&mut demuxer, &file_data);
    let err = demuxer
        .next_sample()
        .expect_err("入力のバイト数を超えるサンプル数を展開してしまった");
    match err {
        DemuxError::DecodeError(error) => {
            assert_eq!(
                error.kind,
                ErrorKind::InvalidData,
                "エラー種別が InvalidData ではない (reason={})",
                error.reason
            );
            assert!(
                error
                    .reason
                    .contains("total sample count exceeds data size"),
                "エラーの理由が合わない (reason={})",
                error.reason
            );
        }
        other => panic!("DecodeError を期待したが {other:?} だった"),
    }
}

/// 指定したペイロード長の未知サンプルエントリーを使い、メディアセグメント処理と全サンプル取り出しの割り当て量を測る
///
/// `mdat` を 20,000 バイトにし、1 バイトのサンプルを 20,000 件指す件数だけの `trun` を使う。
/// 最初のサンプルでは未知サンプルエントリーの種別とペイロード長を確認し、以降は
/// サンプルエントリーが付かないことを確認する。
fn measure_large_sample_entry_allocations(payload_len: usize) -> usize {
    let box_type = BoxType::Normal(*b"test");
    let unknown_box = UnknownBox {
        box_type,
        box_size: BoxSize::with_payload_size(box_type, payload_len as u64)
            .expect("テスト用のボックスサイズが u64 に収まる"),
        payload: vec![0u8; payload_len],
    };
    let mut sample = create_video_sample(CLONE_TEST_SAMPLE_COUNT);
    sample.sample_entry = Some(SampleEntry::Unknown(unknown_box));

    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut media_segment = muxer
        .create_media_segment_metadata(&[sample])
        .expect("メディアセグメントの作成に失敗した");
    media_segment.resize(media_segment.len() + CLONE_TEST_SAMPLE_COUNT, 0);
    let init_segment = muxer
        .init_segment_bytes()
        .expect("init セグメントの作成に失敗した");

    // `mdat` は 20,000 バイトのまま、1 バイトのサンプルを 20,000 件指す件数だけの run にする
    let media_segment = rewrite_media_segment_moof(&media_segment, |moof_box| {
        let traf_box = &mut moof_box.traf_boxes[0];
        traf_box.tfhd_box.sample_description_index = Some(1);
        traf_box.tfhd_box.default_sample_duration = Some(1);
        traf_box.tfhd_box.default_sample_size = Some(1);
        traf_box.trun_boxes[0].samples = TrunSamples::CountOnly(CLONE_TEST_SAMPLE_COUNT as u32);
    });
    let mut file_data = init_segment;
    file_data.extend_from_slice(&media_segment);

    let mut demuxer = Fmp4FileDemuxer::new();
    let mut feed_count = 0;
    loop {
        match demuxer.tracks() {
            Ok(_) => break,
            Err(DemuxError::InputRequired(_)) => {
                feed_one_required_input(&mut demuxer, &file_data, &mut feed_count);
            }
            Err(error) => panic!("init セグメントの処理に失敗した: {error}"),
        }
    }

    measure_thread_allocations(|| {
        let mut feed_count = 0;
        while demuxer.required_input().is_some() {
            feed_one_required_input(&mut demuxer, &file_data, &mut feed_count);
        }

        for index in 0..CLONE_TEST_SAMPLE_COUNT {
            let sample = demuxer
                .next_sample()
                .expect("保留サンプルの取り出しに失敗した")
                .expect("保留サンプルが不足している");
            if index == 0 {
                match sample.sample_entry {
                    Some(SampleEntry::Unknown(entry)) => {
                        assert_eq!(
                            entry.box_type, box_type,
                            "最初のサンプルの未知サンプルエントリーの種別が合わない"
                        );
                        assert_eq!(
                            entry.payload.len(),
                            payload_len,
                            "最初のサンプルの未知サンプルエントリーのペイロード長が合わない"
                        );
                    }
                    other => panic!("最初のサンプルは未知のサンプルエントリーである: {other:?}"),
                }
            } else {
                assert!(
                    sample.sample_entry.is_none(),
                    "最初のサンプル以降は同じサンプルエントリーなので付かない"
                );
            }
            assert_eq!(sample.data_size, 1, "各サンプルのデータサイズは 1 バイト");
        }
    })
}

/// 大きな未知サンプルエントリーと多数のサンプルを持つ入力でも、サンプル数分のサンプルエントリーを複製しないこと
///
/// 初期化セグメントにペイロード長 2,000 バイトと 4,000 バイトの未知サンプルエントリーを置き、それぞれについて
/// 初期化セグメントを処理した後のメディアセグメント処理と全サンプルの取り出しで、現在のスレッドの
/// 割り当て量を測る。サンプル数分の複製があれば、2 条件の差は 20,000 × 2,000 = 40,000,000 バイトになる。
/// 構造体の大きさに依存する固定値ではなく、その差が複製の半分未満であることを確認する。
#[test]
fn pending_samples_do_not_duplicate_large_sample_entry() {
    const SMALL_PAYLOAD_LEN: usize = 2_000;
    const LARGE_PAYLOAD_LEN: usize = 4_000;

    let small_allocated = measure_large_sample_entry_allocations(SMALL_PAYLOAD_LEN);
    let large_allocated = measure_large_sample_entry_allocations(LARGE_PAYLOAD_LEN);
    assert!(
        small_allocated > 0 && large_allocated > 0,
        "割り当て量を計測できていない: small_allocated={small_allocated}, large_allocated={large_allocated}"
    );
    let clone_difference_threshold =
        CLONE_TEST_SAMPLE_COUNT * (LARGE_PAYLOAD_LEN - SMALL_PAYLOAD_LEN) / 2;
    assert!(
        large_allocated < small_allocated + clone_difference_threshold,
        "サンプル数分のサンプルエントリーを複製している疑いがある: small_allocated={small_allocated}, large_allocated={large_allocated}, threshold={clone_difference_threshold}"
    );
}
