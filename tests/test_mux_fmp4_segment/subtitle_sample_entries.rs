//! `Fmp4SegmentMuxer` の字幕トラックのサンプルエントリー混在のテスト
//!
//! 字幕トラックで別セグメントに、既存の先頭サンプルエントリーとハンドラー種別・
//! メディアヘッダーの組が異なるサンプルエントリーを渡したときの `MixedSampleEntries` と
//! 内部状態不変の契約、同じ組のサンプルエントリーの許容、未知の字幕サンプルエントリーの
//! 扱い、CMAF 指定時の挙動を検証する。

use super::*;

/// 最小限の `wvtt` サンプルエントリーを組み立てる
fn create_wvtt_sample_entry() -> SampleEntry {
    SampleEntry::Wvtt(WvttBox {
        data_reference_index: WvttBox::DEFAULT_DATA_REFERENCE_INDEX,
        vttc_box: VttCBox {
            config: String::from("WEBVTT"),
        },
        unknown_boxes: vec![],
    })
}

/// 最小限の `tx3g` サンプルエントリーを組み立てる
fn create_tx3g_sample_entry() -> SampleEntry {
    SampleEntry::Tx3g(Tx3gBox {
        data_reference_index: Tx3gBox::DEFAULT_DATA_REFERENCE_INDEX,
        display_flags: 0,
        horizontal_justification: 0,
        vertical_justification: 0,
        background_color_rgba: [0, 0, 0, 0],
        default_text_box: BoxRecord::default(),
        default_style: StyleRecord::default(),
        ftab_box: FtabBox::default(),
        unknown_boxes: vec![],
    })
}

/// エンコードできる未知のサンプルエントリーを組み立てる
///
/// `UnknownBox` の `box_size` は通常ヘッダー 8 バイトと payload 0 バイトの和 8 にし、
/// `Encode::encode` の整合検査を通過させる。
fn create_unknown_subtitle_sample_entry() -> SampleEntry {
    SampleEntry::Unknown(UnknownBox {
        box_type: BoxType::Normal(*b"zzzz"),
        box_size: BoxSize::U32(8),
        payload: vec![],
    })
}

/// 字幕トラックのサンプル 1 個分の `Sample` を組み立てる
fn subtitle_sample(sample_entry: SampleEntry, data_offset: u64, data_size: usize) -> Sample {
    Sample {
        encryption_info: None,
        track_kind: TrackKind::Subtitle,
        timescale: NonZeroU32::new(1000).expect("タイムスケールは非ゼロ"),
        sample_entry: Some(sample_entry),
        duration: 1000,
        keyframe: true,
        composition_time_offset: None,
        data_offset,
        data_size,
    }
}

/// init セグメントの先頭トラックの `stsd` / `hdlr` / メディアヘッダーを確認する
fn subtitle_trak_parts(init_segment: &[u8]) -> (Vec<SampleEntry>, [u8; 4], MediaHeader) {
    let moov_box = decode_init_moov(init_segment);
    let trak_box = moov_box
        .trak_boxes
        .first()
        .expect("init セグメントに trak が無い");
    let entries = trak_box.mdia_box.minf_box.stbl_box.stsd_box.entries.clone();
    let handler_type = trak_box.mdia_box.hdlr_box.handler_type;
    let media_header = trak_box
        .mdia_box
        .minf_box
        .media_header
        .clone()
        .expect("字幕トラックに media_header がある");
    (entries, handler_type, media_header)
}

/// 字幕トラックで別セグメントに組が異なるサンプルエントリーを渡すと
/// `MixedSampleEntries(Subtitle)` になり、状態を変更しないこと
///
/// 先行セグメントの先頭サンプルエントリーと、2 つ目のセグメントのサンプルエントリーの
/// ハンドラー種別とメディアヘッダーの組が異なる入力で確認する。
/// エラー直後の `init_segment_bytes()` と `mfra_bytes()` が失敗前と一致し、再試行でも
/// 同じエラーになり、その後の有効なセグメント・init セグメント・mfra が、
/// 失敗を経験していない muxer と一致することを合わせて確認する。
fn assert_subtitle_mix_error_does_not_change_state(
    first_entry: SampleEntry,
    second_entry: SampleEntry,
    valid_entry: SampleEntry,
    expected_handler_type: [u8; 4],
    expected_media_header: MediaHeader,
) {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let first_samples = [subtitle_sample(first_entry.clone(), 0, 8)];
    muxer
        .create_media_segment_metadata(&first_samples)
        .expect("先行セグメントの生成に失敗した");

    let init_before = muxer
        .init_segment_bytes()
        .expect("エラー前の init セグメントの生成に失敗した");
    let (entries, handler_type, media_header) = subtitle_trak_parts(&init_before);
    assert_eq!(entries.len(), 1, "エラー前の stsd は 1 件");
    assert_eq!(
        entries[0], first_entry,
        "エラー前の stsd が先頭エントリーと一致しない"
    );
    assert_eq!(
        handler_type, expected_handler_type,
        "先行トラックの hdlr が期待と違う"
    );
    assert_eq!(
        media_header, expected_media_header,
        "先行トラックのメディアヘッダーが期待と違う"
    );
    let mfra_before = muxer
        .mfra_bytes()
        .expect("エラー前の mfra の生成に失敗した");

    let second_samples = [subtitle_sample(second_entry, 0, 8)];
    let error = muxer
        .create_media_segment_metadata(&second_samples)
        .expect_err("組が異なる字幕サンプルエントリーの追加が成功してしまった");
    assert!(
        matches!(
            error,
            MuxError::MixedSampleEntries {
                track_kind: TrackKind::Subtitle
            }
        ),
        "MixedSampleEntries(Subtitle) を期待したが {error:?} だった"
    );
    assert_eq!(
        muxer
            .init_segment_bytes()
            .expect("エラー直後の init セグメントの生成に失敗した"),
        init_before,
        "エラー直後の init セグメントが失敗前と変わった"
    );
    assert_eq!(
        muxer
            .mfra_bytes()
            .expect("エラー直後の mfra の生成に失敗した"),
        mfra_before,
        "エラー直後の mfra が失敗前と変わった"
    );

    let retry = muxer.create_media_segment_metadata(&second_samples);
    assert!(
        matches!(
            retry,
            Err(MuxError::MixedSampleEntries {
                track_kind: TrackKind::Subtitle
            })
        ),
        "再試行で MixedSampleEntries(Subtitle) を期待したが {retry:?} だった"
    );

    // エラー後の有効なセグメントと、その後の init セグメント・mfra
    let valid_samples = [subtitle_sample(valid_entry, 0, 8)];
    let after_segment = muxer
        .create_media_segment_metadata(&valid_samples)
        .expect("エラー後の有効なセグメントの生成に失敗した");
    let after_init = muxer
        .init_segment_bytes()
        .expect("エラー後の init セグメントの生成に失敗した");
    let after_mfra = muxer
        .mfra_bytes()
        .expect("エラー後の mfra の生成に失敗した");

    let mut control = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    control
        .create_media_segment_metadata(&first_samples)
        .expect("比較用の先行セグメントの生成に失敗した");
    let expected_segment = control
        .create_media_segment_metadata(&valid_samples)
        .expect("比較用の有効なセグメントの生成に失敗した");
    let expected_init = control
        .init_segment_bytes()
        .expect("比較用の init セグメントの生成に失敗した");
    let expected_mfra = control
        .mfra_bytes()
        .expect("比較用の mfra の生成に失敗した");

    assert_eq!(
        after_segment, expected_segment,
        "エラーを返した呼び出しで後続セグメントの出力が変わった"
    );
    assert_eq!(
        after_init, expected_init,
        "エラーを返した呼び出しで init セグメントが変わった"
    );
    assert_eq!(
        after_mfra, expected_mfra,
        "エラーを返した呼び出しで mfra が変わった"
    );
}

/// 字幕トラックで別セグメントにハンドラー種別とメディアヘッダーの組が異なる
/// サンプルエントリーを渡すと `MixedSampleEntries(Subtitle)` になること
///
/// `stpp`（`subt` + `sthd`）と `wvtt`（`text` + `sthd`）の組違い、および
/// `stpp` と `tx3g`（`text` + `nmhd`）の両方の属性が異なる組違いを確認する。
#[test]
fn subtitle_handler_mix_across_segments_is_rejected() {
    assert_subtitle_mix_error_does_not_change_state(
        create_stpp_sample_entry(),
        create_wvtt_sample_entry(),
        create_stpp_sample_entry_with_namespace("http://example.com/valid"),
        HdlrBox::HANDLER_TYPE_SUBT,
        MediaHeader::Sthd(SthdBox),
    );
    assert_subtitle_mix_error_does_not_change_state(
        create_stpp_sample_entry(),
        create_tx3g_sample_entry(),
        create_stpp_sample_entry_with_namespace("http://example.com/valid"),
        HdlrBox::HANDLER_TYPE_SUBT,
        MediaHeader::Sthd(SthdBox),
    );
}

/// 字幕トラックで別セグメントにメディアヘッダーだけが異なるサンプルエントリーを渡すと
/// `MixedSampleEntries(Subtitle)` になること
///
/// `wvtt`（`text` + `sthd`）と `tx3g`（`text` + `nmhd`）はハンドラー種別が同じ `text` で
/// メディアヘッダーだけが異なるため、メディアヘッダーも比較対象であることを確認する。
#[test]
fn subtitle_media_header_mix_across_segments_is_rejected() {
    assert_subtitle_mix_error_does_not_change_state(
        create_wvtt_sample_entry(),
        create_tx3g_sample_entry(),
        create_wvtt_sample_entry(),
        HdlrBox::HANDLER_TYPE_TEXT,
        MediaHeader::Sthd(SthdBox),
    );
    assert_subtitle_mix_error_does_not_change_state(
        create_tx3g_sample_entry(),
        create_wvtt_sample_entry(),
        create_tx3g_sample_entry(),
        HdlrBox::HANDLER_TYPE_TEXT,
        MediaHeader::Nmhd(NmhdBox),
    );
}

/// `create_media_segment_metadata_with_sidx` でも字幕の組が異なると
/// `MixedSampleEntries(Subtitle)` になること
#[test]
fn subtitle_handler_mix_with_sidx_is_rejected() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    muxer
        .create_media_segment_metadata_with_sidx(&[subtitle_sample(
            create_stpp_sample_entry(),
            0,
            8,
        )])
        .expect("sidx 付きの先行セグメントの生成に失敗した");
    let init_before = muxer
        .init_segment_bytes()
        .expect("エラー前の init セグメントの生成に失敗した");
    let mfra_before = muxer
        .mfra_bytes()
        .expect("エラー前の mfra の生成に失敗した");

    let second_samples = [subtitle_sample(create_wvtt_sample_entry(), 0, 8)];
    let error = muxer
        .create_media_segment_metadata_with_sidx(&second_samples)
        .expect_err("sidx 付きの組違い字幕の追加が成功してしまった");
    assert!(
        matches!(
            error,
            MuxError::MixedSampleEntries {
                track_kind: TrackKind::Subtitle
            }
        ),
        "MixedSampleEntries(Subtitle) を期待したが {error:?} だった"
    );
    assert_eq!(
        muxer
            .init_segment_bytes()
            .expect("エラー直後の init セグメントの生成に失敗した"),
        init_before,
        "エラー直後の init セグメントが失敗前と変わった"
    );
    assert_eq!(
        muxer
            .mfra_bytes()
            .expect("エラー直後の mfra の生成に失敗した"),
        mfra_before,
        "エラー直後の mfra が失敗前と変わった"
    );

    let retry = muxer.create_media_segment_metadata_with_sidx(&second_samples);
    assert!(
        matches!(
            retry,
            Err(MuxError::MixedSampleEntries {
                track_kind: TrackKind::Subtitle
            })
        ),
        "sidx 付きの再試行で MixedSampleEntries(Subtitle) を期待したが {retry:?} だった"
    );

    // エラー後の有効なセグメントと、その後の init セグメント・mfra が
    // 失敗を経験していない muxer と一致すること
    let first_samples = [subtitle_sample(create_stpp_sample_entry(), 0, 8)];
    let valid_samples = [subtitle_sample(
        create_stpp_sample_entry_with_namespace("http://example.com/valid"),
        0,
        8,
    )];
    let after_segment = muxer
        .create_media_segment_metadata_with_sidx(&valid_samples)
        .expect("エラー後の有効なセグメントの生成に失敗した");
    let after_init = muxer
        .init_segment_bytes()
        .expect("エラー後の init セグメントの生成に失敗した");
    let after_mfra = muxer
        .mfra_bytes()
        .expect("エラー後の mfra の生成に失敗した");

    let mut control = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    control
        .create_media_segment_metadata_with_sidx(&first_samples)
        .expect("比較用の先行セグメントの生成に失敗した");
    let expected_segment = control
        .create_media_segment_metadata_with_sidx(&valid_samples)
        .expect("比較用の有効なセグメントの生成に失敗した");
    let expected_init = control
        .init_segment_bytes()
        .expect("比較用の init セグメントの生成に失敗した");
    let expected_mfra = control
        .mfra_bytes()
        .expect("比較用の mfra の生成に失敗した");

    assert_eq!(
        after_segment, expected_segment,
        "エラーを返した呼び出しで後続セグメントの出力が変わった"
    );
    assert_eq!(
        after_init, expected_init,
        "エラーを返した呼び出しで init セグメントが変わった"
    );
    assert_eq!(
        after_mfra, expected_mfra,
        "エラーを返した呼び出しで mfra が変わった"
    );
}

/// 字幕トラックで別セグメントに同じ組の異なるサンプルエントリーを渡すと成功すること
///
/// `namespace` だけが異なる `stpp` 2 種はどちらも `subt` + `sthd` の組になる。
/// init セグメントの `stsd` には 2 件が並び、`hdlr` は `subt`、メディアヘッダーは
/// `sthd` のままであることを確認する。
#[test]
fn same_group_subtitle_sample_entries_across_segments_are_accepted() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    muxer
        .create_media_segment_metadata(&[subtitle_sample(
            create_stpp_sample_entry_with_namespace("http://example.com/a"),
            0,
            8,
        )])
        .expect("1 つ目の字幕セグメントの生成に失敗した");
    muxer
        .create_media_segment_metadata(&[subtitle_sample(
            create_stpp_sample_entry_with_namespace("http://example.com/b"),
            0,
            8,
        )])
        .expect("2 つ目の字幕セグメントの生成に失敗した");

    let init = muxer
        .init_segment_bytes()
        .expect("init セグメントの生成に失敗した");
    let (entries, handler_type, media_header) = subtitle_trak_parts(&init);
    assert_eq!(
        entries,
        vec![
            create_stpp_sample_entry_with_namespace("http://example.com/a"),
            create_stpp_sample_entry_with_namespace("http://example.com/b"),
        ],
        "stsd に同じ組の異なる stpp が 2 件並ぶ"
    );
    assert_eq!(
        handler_type,
        HdlrBox::HANDLER_TYPE_SUBT,
        "hdlr が subt ではない"
    );
    assert_eq!(
        media_header,
        MediaHeader::Sthd(SthdBox),
        "メディアヘッダーが sthd ではない"
    );
}

/// 同じ組の異なる字幕サンプルエントリーを同一セグメントに並べると
/// 従来どおり `MixedSampleEntries(Subtitle)` になること
#[test]
fn same_group_different_subtitle_sample_entries_in_segment_are_rejected() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let samples = [
        subtitle_sample(
            create_stpp_sample_entry_with_namespace("http://example.com/a"),
            0,
            8,
        ),
        subtitle_sample(
            create_stpp_sample_entry_with_namespace("http://example.com/b"),
            8,
            8,
        ),
    ];
    let error = muxer
        .create_media_segment_metadata(&samples)
        .expect_err("同一セグメント内の異なる字幕サンプルエントリーが成功してしまった");
    assert!(
        matches!(
            error,
            MuxError::MixedSampleEntries {
                track_kind: TrackKind::Subtitle
            }
        ),
        "MixedSampleEntries(Subtitle) を期待したが {error:?} だった"
    );
}

/// 未知の字幕サンプルエントリーは `stpp` と同じ組として扱われ、`wvtt` や `tx3g` とは拒否されること
///
/// `subtitle_trak_attributes` のフォールバックは対応表にない字幕エントリーを `subt` + `sthd` に
/// 丸めるため、`stpp` との別セグメントの混在は成功し、`wvtt` / `tx3g` との混在は拒否される。
/// 未知エントリーは `Encode::encode` の整合検査を通るよう、宣言サイズと payload が
/// 整合する `UnknownBox` を使う。
#[test]
fn unknown_subtitle_sample_entry_follows_stpp_group() {
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    muxer
        .create_media_segment_metadata(&[subtitle_sample(create_stpp_sample_entry(), 0, 8)])
        .expect("1 つ目の字幕セグメントの生成に失敗した");
    muxer
        .create_media_segment_metadata(&[subtitle_sample(
            create_unknown_subtitle_sample_entry(),
            0,
            8,
        )])
        .expect("未知の字幕サンプルエントリーの追加に失敗した");

    let init = muxer
        .init_segment_bytes()
        .expect("init セグメントの生成に失敗した");
    let (entries, handler_type, media_header) = subtitle_trak_parts(&init);
    assert_eq!(
        entries,
        vec![
            create_stpp_sample_entry(),
            create_unknown_subtitle_sample_entry(),
        ],
        "stsd に stpp と未知の字幕サンプルエントリーが並ぶ"
    );
    assert_eq!(
        handler_type,
        HdlrBox::HANDLER_TYPE_SUBT,
        "hdlr が subt ではない"
    );
    assert_eq!(
        media_header,
        MediaHeader::Sthd(SthdBox),
        "メディアヘッダーが sthd ではない"
    );

    for second_entry in [create_wvtt_sample_entry(), create_tx3g_sample_entry()] {
        let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
        muxer
            .create_media_segment_metadata(&[subtitle_sample(
                create_unknown_subtitle_sample_entry(),
                0,
                8,
            )])
            .expect("未知の字幕サンプルエントリーの先行セグメントの生成に失敗した");
        let error = muxer
            .create_media_segment_metadata(&[subtitle_sample(second_entry, 0, 8)])
            .expect_err("未知エントリーのあとに組が異なる字幕サンプルエントリーが成功してしまった");
        assert!(
            matches!(
                error,
                MuxError::MixedSampleEntries {
                    track_kind: TrackKind::Subtitle
                }
            ),
            "MixedSampleEntries(Subtitle) を期待したが {error:?} だった"
        );
    }
}

/// CMAF 指定時も字幕の組が異なるサンプルエントリーは `MixedSampleEntries(Subtitle)` になること
#[test]
fn cmaf_subtitle_handler_mix_is_rejected() {
    let mut muxer = Fmp4SegmentMuxer::with_options(SegmentMuxerOptions {
        cmaf: Some(CmafTrackFileBrand::Cmfc),
        ..Default::default()
    })
    .expect("CMAF の Fmp4SegmentMuxer::with_options に失敗した");
    muxer
        .create_media_segment_metadata(&[subtitle_sample(create_stpp_sample_entry(), 0, 8)])
        .expect("CMAF の字幕先行セグメントの生成に失敗した");
    let error = muxer
        .create_media_segment_metadata(&[subtitle_sample(create_wvtt_sample_entry(), 0, 8)])
        .expect_err("CMAF の字幕組違い追加が成功してしまった");
    assert!(
        matches!(
            error,
            MuxError::MixedSampleEntries {
                track_kind: TrackKind::Subtitle
            }
        ),
        "MixedSampleEntries(Subtitle) を期待したが {error:?} だった"
    );
}
