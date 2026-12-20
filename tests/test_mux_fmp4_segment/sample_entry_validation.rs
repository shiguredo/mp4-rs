//! サンプルエントリーのエンコード検査の単体テスト
//!
//! `Fmp4SegmentMuxer::create_media_segment_metadata` /
//! `create_media_segment_metadata_with_sidx` が、エンコードできない新しい
//! サンプルエントリーを投入時に `MuxError::EncodeError` で拒否し、
//! エラー時に内部状態を変更しないことを固定する。

use super::*;

/// エンコードできない `SampleEntry::Unknown` を組み立てる
///
/// 宣言サイズがヘッダーとペイロードの長さの合計（8 + 4 = 12）と食い違うため、
/// `UnknownBox::encode` が `ErrorKind::InvalidInput` を返す
fn create_unencodable_unknown_sample_entry() -> SampleEntry {
    SampleEntry::Unknown(UnknownBox {
        box_type: BoxType::Normal(*b"zzzz"),
        box_size: BoxSize::U32(100),
        payload: vec![0; 4],
    })
}

/// エンコードできない空の `dfLa` を持つ `SampleEntry::Flac` を組み立てる
///
/// `metadata_blocks` が空のため、`DflaBox::encode` が `ErrorKind::InvalidInput` を返す
fn create_unencodable_flac_sample_entry() -> SampleEntry {
    SampleEntry::Flac(FlacBox {
        audio: AudioSampleEntryFields {
            data_reference_index: NonZeroU16::new(1).expect("data_reference_index は非ゼロ"),
            channelcount: 2,
            samplesize: 16,
            samplerate: FixedPointNumber::new(48000, 0),
        },
        dfla_box: DflaBox {
            metadata_blocks: vec![],
        },
        unknown_boxes: vec![],
    })
}

/// エンコードできない `UnknownBox` を持つ映像サンプルを組み立てる
fn unencodable_video_sample() -> Sample {
    video_sample_with_timing(
        create_unencodable_unknown_sample_entry(),
        3000,
        None,
        0,
        100,
    )
}

/// 正しい `Avc1` サンプルエントリーを持つ映像サンプルを組み立てる
fn accepted_video_sample() -> Sample {
    video_sample_with_timing(create_avc1_sample_entry(320, 240), 3000, None, 0, 100)
}

/// 返り値が `MuxError::EncodeError` で、種別と理由が期待した値であることを確認する
#[track_caller]
fn assert_encode_error(
    result: Result<Vec<u8>, MuxError>,
    expected_kind: ErrorKind,
    expected_reason: &str,
    context: &str,
) {
    match result {
        Err(MuxError::EncodeError(error)) => {
            assert_eq!(
                error.kind, expected_kind,
                "{context}: エラーの種別が期待したものと違う",
            );
            assert!(
                error.reason.contains(expected_reason),
                "{context}: エラーの理由が期待した文字列を含まない: expected={expected_reason}, actual={}",
                error.reason,
            );
        }
        Err(other) => panic!("{context}: EncodeError を期待したが {other:?} だった"),
        Ok(_) => panic!("{context}: EncodeError を期待したが成功した"),
    }
}

/// エラー後のセグメント・init segment・mfra が、失敗を経験していない muxer と
/// バイト列で一致することを確認する
///
/// `mfhd.sequence_number` / `tfdt.base_media_decode_time` / `tfra.moof_offset` の一致を
/// バイト列の一致で確かめる。同期サンプルを含むセグメントを渡すこと
#[track_caller]
fn assert_segments_match(
    muxer_segment: Vec<u8>,
    fresh_segment: Vec<u8>,
    muxer: &Fmp4SegmentMuxer,
    fresh: &Fmp4SegmentMuxer,
) {
    assert_eq!(
        muxer_segment, fresh_segment,
        "エラー後のセグメントが失敗を経験していない muxer と異なる",
    );
    assert_eq!(
        muxer
            .init_segment_bytes()
            .expect("init_segment_bytes に失敗した"),
        fresh
            .init_segment_bytes()
            .expect("init_segment_bytes に失敗した"),
        "エラー後の init segment が失敗を経験していない muxer と異なる",
    );
    assert_eq!(
        muxer.mfra_bytes().expect("mfra_bytes に失敗した"),
        fresh.mfra_bytes().expect("mfra_bytes に失敗した"),
        "エラー後の mfra が失敗を経験していない muxer と異なる",
    );
}

/// `create_media_segment_metadata` にエンコードできないサンプルエントリーを渡すと
/// `EncodeError` になること
///
/// `UnknownBox` と空の `dfLa` の両方で、`ErrorKind::InvalidInput` と理由の文字列まで照合する
#[test]
fn create_media_segment_metadata_rejects_unencodable_sample_entry() {
    let cases = [
        (
            "サイズが食い違う UnknownBox",
            video_sample_with_timing(
                create_unencodable_unknown_sample_entry(),
                3000,
                None,
                0,
                100,
            ),
            "UnknownBox size mismatch: box_size=U32(100), header_size=8, payload_len=4",
        ),
        (
            "metadata_blocks が空の dfLa",
            audio_sample_with_timing(create_unencodable_flac_sample_entry(), 3000, None, 0, 100),
            "dfLa box must contain at least one metadata block (STREAMINFO)",
        ),
    ];
    for (label, sample, expected_reason) in cases {
        let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
        assert_encode_error(
            muxer.create_media_segment_metadata(&[sample]),
            ErrorKind::InvalidInput,
            expected_reason,
            label,
        );
    }
}

/// 既存トラックの途中でエンコードできない新しいサンプルエントリーを渡しても
/// `EncodeError` になること
///
/// 字幕トラックで属性の異なるエントリーを使うと `MixedSampleEntries` が先に返るため、
/// 映像トラックのエントリーで確かめる
#[test]
fn create_media_segment_metadata_rejects_unencodable_sample_entry_mid_track() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let first = [accepted_video_sample()];
    muxer
        .create_media_segment_metadata(&first)
        .expect("最初のセグメントを追加できなかった");

    let second = [unencodable_video_sample()];
    assert_encode_error(
        muxer.create_media_segment_metadata(&second),
        ErrorKind::InvalidInput,
        "UnknownBox size mismatch",
        "既存トラックの途中",
    );
}

/// `create_media_segment_metadata_with_sidx` でもエンコードできないサンプルエントリーを
/// `EncodeError` で拒否すること
///
/// PTS と `subsegment_duration` の事前検査を通すため、`duration` が正、
/// `composition_time_offset` なし、`keyframe = true` のサンプルを使う
#[test]
fn create_media_segment_metadata_with_sidx_rejects_unencodable_sample_entry() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let samples = [unencodable_video_sample()];
    assert_encode_error(
        muxer.create_media_segment_metadata_with_sidx(&samples),
        ErrorKind::InvalidInput,
        "UnknownBox size mismatch",
        "with_sidx",
    );
}

/// 同じ不正な入力を再試行しても同じエラーになること
#[test]
fn create_media_segment_metadata_retry_rejects_same_error() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let samples = [unencodable_video_sample()];
    let first = muxer
        .create_media_segment_metadata(&samples)
        .expect_err("エンコードできないサンプルエントリーを追加できてしまった");
    let second = muxer
        .create_media_segment_metadata(&samples)
        .expect_err("再試行でもエンコードできないサンプルエントリーを追加できてしまった");
    let (first, second) = match (first, second) {
        (MuxError::EncodeError(first), MuxError::EncodeError(second)) => (first, second),
        (first, second) => panic!("EncodeError を期待したが {first:?} / {second:?} だった"),
    };
    assert_eq!(first.kind, second.kind, "再試行でエラー種別が変わった");
    assert_eq!(
        first.reason, second.reason,
        "再試行でエラーの理由が変わった"
    );
}

/// エラーの直後はトラックが登録されておらず、その後に正しいサンプルエントリーで
/// 成功し、init segment の `stsd` に拒否したエントリーが含まれないこと
#[test]
fn create_media_segment_metadata_error_does_not_change_state() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let rejected = [unencodable_video_sample()];
    assert_encode_error(
        muxer.create_media_segment_metadata(&rejected),
        ErrorKind::InvalidInput,
        "UnknownBox size mismatch",
        "エラー直後の状態確認",
    );

    // 最初のサンプルでエラーになったため、トラックはまだ登録されていない
    assert!(
        matches!(muxer.init_segment_bytes(), Err(MuxError::EmptyTracks)),
        "トラック未登録のまま init_segment_bytes が成功した",
    );
    assert!(
        matches!(muxer.mfra_bytes(), Err(MuxError::EmptyTracks)),
        "トラック未登録のまま mfra_bytes が成功した",
    );

    let accepted = [accepted_video_sample()];
    muxer
        .create_media_segment_metadata(&accepted)
        .expect("エラー後に正しいサンプルエントリーで成功するはず");

    let init_segment = muxer
        .init_segment_bytes()
        .expect("init_segment_bytes に失敗した");
    let moov = decode_init_moov(&init_segment);
    let entries = &moov.trak_boxes[0]
        .mdia_box
        .minf_box
        .stbl_box
        .stsd_box
        .entries;
    assert_eq!(entries.len(), 1, "stsd のエントリー数が 1 ではない",);
    assert!(
        matches!(entries[0], SampleEntry::Avc1(_)),
        "拒否したサンプルエントリーが stsd に含まれている",
    );
    muxer.mfra_bytes().expect("mfra_bytes に失敗した");
}

/// `create_media_segment_metadata` のエラー後のセグメント・init segment・mfra が、
/// 失敗を経験していない muxer とバイト列で一致すること
#[test]
fn create_media_segment_metadata_error_matches_fresh_muxer() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut fresh = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let rejected = [unencodable_video_sample()];
    assert_encode_error(
        muxer.create_media_segment_metadata(&rejected),
        ErrorKind::InvalidInput,
        "UnknownBox size mismatch",
        "fresh muxer との比較",
    );

    let accepted = [accepted_video_sample()];
    let muxer_segment = muxer
        .create_media_segment_metadata(&accepted)
        .expect("エラー後に正しいサンプルエントリーで成功するはず");
    let fresh_segment = fresh
        .create_media_segment_metadata(&accepted)
        .expect("失敗を経験していない muxer で成功するはず");
    assert_segments_match(muxer_segment, fresh_segment, &muxer, &fresh);
}

/// `create_media_segment_metadata_with_sidx` のエラー後も内部状態が変わらないこと
#[test]
fn create_media_segment_metadata_with_sidx_error_does_not_change_state() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let mut fresh = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let rejected = [unencodable_video_sample()];
    assert_encode_error(
        muxer.create_media_segment_metadata_with_sidx(&rejected),
        ErrorKind::InvalidInput,
        "UnknownBox size mismatch",
        "with_sidx のエラー直後の状態確認",
    );

    let accepted = [accepted_video_sample()];
    let muxer_segment = muxer
        .create_media_segment_metadata_with_sidx(&accepted)
        .expect("エラー後に正しいサンプルエントリーで成功するはず");
    let fresh_segment = fresh
        .create_media_segment_metadata_with_sidx(&accepted)
        .expect("失敗を経験していない muxer で成功するはず");
    assert_segments_match(muxer_segment, fresh_segment, &muxer, &fresh);
}
