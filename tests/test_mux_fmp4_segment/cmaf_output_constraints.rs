//! CMAF の出力制約のテスト
//!
//! `SegmentMuxerOptions::cmaf` を指定したときの `tkhd`、`stss`、サンプルエントリー、
//! edit list、composition timing、`pasp` の制約を検証する。

use super::*;

/// CMAF の映像・音声トラックの `tkhd.flags` と、字幕トラックの `tkhd.layer` が
/// ISO/IEC 23000-19:2024 に適合すること
///
/// 9.2.3 / 10.2.2 は映像・音声トラックの flags を 0x000007 にすること、
/// 7.5.4 は字幕トラックの layer を -1 にするべきとしている。
/// CMAF を指定しない場合は従来の flags / layer のままであることも確認する。
#[test]
fn cmaf_tkhd_flags_and_subtitle_layer_follow_spec() {
    // 映像トラック
    let mut muxer = cmaf_video_muxer();
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(
            create_avc1_sample_entry(320, 240),
            3000,
            true,
            None,
            0,
            16,
        )])
        .expect("CMAF の映像セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の映像 init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    let tkhd_box = &moov_box.trak_boxes[0].tkhd_box;
    assert!(
        tkhd_box.flag_track_enabled
            && tkhd_box.flag_track_in_movie
            && tkhd_box.flag_track_in_preview,
        "CMAF の映像トラックの tkhd.flags が 0x000007 になっていない: enabled={}, in_movie={}, in_preview={}",
        tkhd_box.flag_track_enabled,
        tkhd_box.flag_track_in_movie,
        tkhd_box.flag_track_in_preview
    );
    assert_eq!(
        tkhd_box.layer, 0,
        "CMAF の映像トラックの tkhd.layer が 0 でない"
    );

    // 音声トラック
    let mut muxer = Fmp4SegmentMuxer::with_options(SegmentMuxerOptions {
        cmaf: Some(CmafTrackFileBrand::Cmfc),
        ..Default::default()
    })
    .expect("CMAF の Fmp4SegmentMuxer::with_options に失敗した");
    muxer
        .create_media_segment_metadata(&[audio_sample_with_timing(
            create_opus_sample_entry(),
            960,
            None,
            0,
            8,
        )])
        .expect("CMAF の音声セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の音声 init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    let tkhd_box = &moov_box.trak_boxes[0].tkhd_box;
    assert!(
        tkhd_box.flag_track_enabled
            && tkhd_box.flag_track_in_movie
            && tkhd_box.flag_track_in_preview,
        "CMAF の音声トラックの tkhd.flags が 0x000007 になっていない"
    );
    assert_eq!(
        tkhd_box.layer, 0,
        "CMAF の音声トラックの tkhd.layer が 0 でない"
    );

    // 字幕トラック
    let subtitle_sample = Sample {
        encryption_info: None,
        track_kind: TrackKind::Subtitle,
        timescale: NonZeroU32::new(1000).expect("タイムスケールは非ゼロ"),
        sample_entry: Some(create_stpp_sample_entry()),
        duration: 1000,
        keyframe: true,
        composition_time_offset: None,
        data_offset: 0,
        data_size: 8,
    };
    let mut muxer = Fmp4SegmentMuxer::with_options(SegmentMuxerOptions {
        cmaf: Some(CmafTrackFileBrand::Cmfc),
        ..Default::default()
    })
    .expect("CMAF の Fmp4SegmentMuxer::with_options に失敗した");
    muxer
        .create_media_segment_metadata(&[subtitle_sample])
        .expect("CMAF の字幕セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の字幕 init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    let tkhd_box = &moov_box.trak_boxes[0].tkhd_box;
    assert!(
        tkhd_box.flag_track_in_preview,
        "CMAF の字幕トラックの flag_track_in_preview が true になっていない"
    );
    assert_eq!(
        tkhd_box.layer, -1,
        "CMAF の字幕トラックの tkhd.layer が -1 でない"
    );

    // CMAF を指定しない場合は従来の flags / layer のまま
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(
            create_avc1_sample_entry(320, 240),
            3000,
            true,
            None,
            0,
            16,
        )])
        .expect("CMAF ではない映像セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF ではない init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    let tkhd_box = &moov_box.trak_boxes[0].tkhd_box;
    assert!(
        !tkhd_box.flag_track_in_preview,
        "CMAF ではない映像トラックの flag_track_in_preview が true になっている"
    );
    assert_eq!(
        tkhd_box.layer, 0,
        "CMAF ではない映像トラックの tkhd.layer が 0 でない"
    );
}

/// CMAF の初期化セグメントの `stss` が、非同期サンプルを観測したかどうかに
/// 応じて正しく切り替わること
///
/// ISO/IEC 23000-19:2024 7.5.17 は、非同期サンプルを含む CMAF トラックに
/// 空の `SyncSampleBox` を含めることを要求する。全サンプルが同期サンプルの間は
/// `stss` を含めず、非同期サンプルを観測した後は空の `stss` を含める。
#[test]
fn cmaf_stss_is_added_when_non_sync_sample_is_observed() {
    let mut muxer = cmaf_video_muxer();
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(
            create_avc1_sample_entry(320, 240),
            3000,
            true,
            None,
            0,
            16,
        )])
        .expect("CMAF の同期サンプルのセグメント作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の同期サンプルの init セグメント作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    assert!(
        moov_box.trak_boxes[0]
            .mdia_box
            .minf_box
            .stbl_box
            .stss_box
            .is_none(),
        "全サンプルが同期サンプルの CMAF トラックに stss が含まれている"
    );

    // 非同期サンプルを含むセグメントを追加する
    let sample_entry = create_avc1_sample_entry(320, 240);
    muxer
        .create_media_segment_metadata(&[
            cmaf_video_sample(sample_entry.clone(), 3000, true, None, 0, 16),
            cmaf_video_sample(sample_entry, 3000, false, None, 16, 16),
        ])
        .expect("CMAF の非同期サンプルを含むセグメント作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の非同期サンプルを含む init セグメント作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    let stss_box = moov_box.trak_boxes[0]
        .mdia_box
        .minf_box
        .stbl_box
        .stss_box
        .as_ref()
        .expect("非同期サンプルを観測した CMAF トラックに stss が含まれていない");
    assert!(
        stss_box.sample_numbers.is_empty(),
        "CMAF の初期化セグメントの stss が空になっていない"
    );

    // CMAF ではない場合は stss を追加しない
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    let sample_entry = create_avc1_sample_entry(320, 240);
    muxer
        .create_media_segment_metadata(&[
            cmaf_video_sample(sample_entry.clone(), 3000, true, None, 0, 16),
            cmaf_video_sample(sample_entry, 3000, false, None, 16, 16),
        ])
        .expect("CMAF ではない非同期サンプルを含むセグメント作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF ではない init セグメント作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    assert!(
        moov_box.trak_boxes[0]
            .mdia_box
            .minf_box
            .stbl_box
            .stss_box
            .is_none(),
        "CMAF ではないトラックに stss が含まれている"
    );
}

/// CMAF の音声サンプルエントリーの `samplesize` が 16 でない場合にエラーになること
///
/// ISO/IEC 23000-19:2024 10.2.5 は、すべての音声 CMAF トラックの
/// AudioSampleEntry の `samplesize` を 16 にすることを要求する。
#[test]
fn cmaf_audio_sample_entry_requires_samplesize_16() {
    let mut sample_entry = create_opus_sample_entry();
    if let SampleEntry::Opus(opus_box) = &mut sample_entry {
        opus_box.audio.samplesize = 15;
    }
    let mut muxer = Fmp4SegmentMuxer::with_options(SegmentMuxerOptions {
        cmaf: Some(CmafTrackFileBrand::Cmfc),
        ..Default::default()
    })
    .expect("CMAF の Fmp4SegmentMuxer::with_options に失敗した");
    let result = muxer.create_media_segment_metadata(&[audio_sample_with_timing(
        sample_entry,
        960,
        None,
        0,
        8,
    )]);
    assert_cmaf_encode_error(result, "cmaf audio sample entry requires samplesize 16");
}

/// CMAF の音声トラックでは、2 個目以降のサンプルエントリーも `samplesize` が 16 であること
#[test]
fn cmaf_audio_all_sample_entries_require_samplesize_16() {
    let first_entry = create_opus_sample_entry();
    let mut second_entry = create_opus_sample_entry();
    if let SampleEntry::Opus(opus_box) = &mut second_entry {
        opus_box.audio.samplesize = 15;
    }

    let mut muxer = Fmp4SegmentMuxer::with_options(SegmentMuxerOptions {
        cmaf: Some(CmafTrackFileBrand::Cmfc),
        ..Default::default()
    })
    .expect("CMAF の Fmp4SegmentMuxer::with_options に失敗した");
    muxer
        .create_media_segment_metadata(&[audio_sample_with_timing(first_entry, 960, None, 0, 8)])
        .expect("CMAF の 1 本目の音声セグメントの作成に失敗した");
    let result = muxer.create_media_segment_metadata(&[audio_sample_with_timing(
        second_entry,
        960,
        None,
        0,
        8,
    )]);
    assert_cmaf_encode_error(result, "cmaf audio sample entry requires samplesize 16");

    // 失敗したセグメントのサンプルエントリーは内部状態に残らない
    let init_segment = muxer
        .init_segment_bytes()
        .expect("不正なサンプルエントリーを拒否した後の init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    assert_eq!(
        moov_box.trak_boxes[0]
            .mdia_box
            .minf_box
            .stbl_box
            .stsd_box
            .entries
            .len(),
        1,
        "不正なサンプルエントリーが stsd に含まれている"
    );
}

/// CMAF の音声トラックでは、すべてのサンプルエントリーが対応する AudioSampleEntry であること
#[test]
fn cmaf_audio_all_sample_entries_must_be_audio_sample_entries() {
    let first_entry = create_opus_sample_entry();
    let second_entry = create_avc1_sample_entry(320, 240);

    let mut muxer = Fmp4SegmentMuxer::with_options(SegmentMuxerOptions {
        cmaf: Some(CmafTrackFileBrand::Cmfc),
        ..Default::default()
    })
    .expect("CMAF の Fmp4SegmentMuxer::with_options に失敗した");
    muxer
        .create_media_segment_metadata(&[audio_sample_with_timing(first_entry, 960, None, 0, 8)])
        .expect("CMAF の 1 本目の音声セグメントの作成に失敗した");
    let result = muxer.create_media_segment_metadata(&[audio_sample_with_timing(
        second_entry,
        960,
        None,
        0,
        8,
    )]);
    assert_cmaf_encode_error(
        result,
        "cmaf audio sample entry must be a supported AudioSampleEntry",
    );
}

/// CMAF の音声トラックでは、複数の正当な AudioSampleEntry を受理すること
#[test]
fn cmaf_audio_accepts_multiple_valid_sample_entries() {
    let first_entry = create_opus_sample_entry();
    let mut second_entry = create_opus_sample_entry();
    if let SampleEntry::Opus(opus_box) = &mut second_entry {
        opus_box.audio.channelcount = 1;
    }

    let mut muxer = Fmp4SegmentMuxer::with_options(SegmentMuxerOptions {
        cmaf: Some(CmafTrackFileBrand::Cmfc),
        ..Default::default()
    })
    .expect("CMAF の Fmp4SegmentMuxer::with_options に失敗した");
    muxer
        .create_media_segment_metadata(&[audio_sample_with_timing(first_entry, 960, None, 0, 8)])
        .expect("CMAF の 1 本目の音声セグメントの作成に失敗した");
    muxer
        .create_media_segment_metadata(&[audio_sample_with_timing(second_entry, 960, None, 0, 8)])
        .expect("CMAF の 2 本目の音声セグメントの作成に失敗した");

    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の複数サンプルエントリーの init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    assert_eq!(
        moov_box.trak_boxes[0]
            .mdia_box
            .minf_box
            .stbl_box
            .stsd_box
            .entries
            .len(),
        2,
        "CMAF の音声トラックの stsd に 2 つのサンプルエントリーが含まれていない"
    );
}

/// CMAF の編集リストが ISO/IEC 23000-19:2024 7.5.13 の制約を満たすか検査されること
///
/// 正常な offset edit list はそのまま出力され、エントリー数・
/// `segment_duration` (`edit_duration`)・`media_rate` のいずれかが
/// 制約に反する場合はメディアセグメントまたは init セグメントの作成がエラーになる。
#[test]
fn cmaf_edit_list_constraints_are_enforced() {
    // 正常な offset edit list
    let mut muxer =
        cmaf_video_muxer_with_edit_list(Some(offset_edit_list(1000, VIDEO_TIMESCALE, 0)));
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(
            create_avc1_sample_entry(320, 240),
            3000,
            true,
            None,
            0,
            16,
        )])
        .expect("CMAF の映像セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の正常な edit list 付き init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    let edts_box = moov_box.trak_boxes[0]
        .edts_box
        .as_ref()
        .expect("edit list を指定したのに edts が含まれていない");
    let elst_box = edts_box
        .elst_box
        .as_ref()
        .expect("edit list を指定したのに elst が含まれていない");
    assert_eq!(
        elst_box.entries.len(),
        1,
        "CMAF の編集リストのエントリー数が 1 でない"
    );
    assert_eq!(
        elst_box.entries[0].edit_duration, 0,
        "CMAF の編集リストの segment_duration が 0 でない"
    );
    assert_eq!(
        elst_box.entries[0].media_rate,
        FixedPointNumber::new(1i16, 0i16),
        "CMAF の編集リストの media_rate が 1.0 でない"
    );

    // エントリーが 2 つある
    let mut edit_list = offset_edit_list(1000, VIDEO_TIMESCALE, 0);
    edit_list.elst_box.entries.push(ElstEntry {
        edit_duration: 0,
        media_time: 1,
        media_rate: FixedPointNumber::new(1i16, 0i16),
    });
    assert_cmaf_encode_error(cmaf_init_with_edit_list(edit_list), "exactly one entry");

    // segment_duration が 0 でない
    let mut edit_list = offset_edit_list(1000, VIDEO_TIMESCALE, 0);
    edit_list.elst_box.entries[0].edit_duration = 1;
    assert_cmaf_encode_error(cmaf_init_with_edit_list(edit_list), "segment_duration 0");

    // media_rate が 1.0 でない
    let mut edit_list = offset_edit_list(1000, VIDEO_TIMESCALE, 0);
    edit_list.elst_box.entries[0].media_rate = FixedPointNumber::new(2i16, 0i16);
    assert_cmaf_encode_error(cmaf_init_with_edit_list(edit_list), "media_rate 1.0");
}

/// CMAF の音声トラックの編集リスト構造は init セグメント生成時に検査されること
///
/// 音声トラックの編集リストはメディアセグメント生成時には検査されず、
/// 初期化セグメントの生成時に構造制約が検査される。
#[test]
fn cmaf_audio_edit_list_structure_is_validated_at_init() {
    let mut edit_list = offset_edit_list(1000, AUDIO_TIMESCALE, 0);
    edit_list.elst_box.entries.push(ElstEntry {
        edit_duration: 0,
        media_time: 1,
        media_rate: FixedPointNumber::new(1i16, 0i16),
    });
    let mut muxer = Fmp4SegmentMuxer::with_options(SegmentMuxerOptions {
        cmaf: Some(CmafTrackFileBrand::Cmfc),
        audio_track: TrackMetadata {
            edit_list: Some(edit_list),
            ..Default::default()
        },
        ..Default::default()
    })
    .expect("CMAF の Fmp4SegmentMuxer::with_options に失敗した");
    muxer
        .create_media_segment_metadata(&[audio_sample_with_timing(
            create_opus_sample_entry(),
            960,
            None,
            0,
            8,
        )])
        .expect("CMAF の音声セグメントの作成に失敗した");
    assert_cmaf_encode_error(muxer.init_segment_bytes(), "exactly one entry");
}

/// CMAF の音声トラックでは、構造が正しい edit list と composition offset を受理すること
///
/// 音声トラックの edit list は構造だけを検査し、`media_time` と最早の presentation time の
/// 一致や、composition offset と offset edit list の整合は検査しない。
/// `media_time` が最早の presentation time と異なる edit list と正の composition offset を
/// 併用しても成功し、入力した `media_time` がそのまま出力されることを確認する。
#[test]
fn cmaf_audio_valid_edit_list_is_accepted_without_media_time_check() {
    let edit_list = offset_edit_list(1000, AUDIO_TIMESCALE, 0);
    let mut muxer = Fmp4SegmentMuxer::with_options(SegmentMuxerOptions {
        cmaf: Some(CmafTrackFileBrand::Cmfc),
        audio_track: TrackMetadata {
            edit_list: Some(edit_list),
            ..Default::default()
        },
        ..Default::default()
    })
    .expect("CMAF の Fmp4SegmentMuxer::with_options に失敗した");
    muxer
        .create_media_segment_metadata(&[audio_sample_with_timing(
            create_opus_sample_entry(),
            960,
            Some(1000),
            0,
            8,
        )])
        .expect("CMAF の音声セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の音声 init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    let elst_box = moov_box.trak_boxes[0]
        .edts_box
        .as_ref()
        .expect("edit list を指定したのに edts が含まれていない")
        .elst_box
        .as_ref()
        .expect("edit list を指定したのに elst が含まれていない");
    assert_eq!(
        elst_box.entries.len(),
        1,
        "CMAF の音声トラックの編集リストのエントリー数が 1 でない"
    );
    assert_eq!(
        elst_box.entries[0].media_time, 0,
        "CMAF の音声トラックの編集リストの media_time が入力と一致しない"
    );
}

/// CMAF の映像トラックの編集リストの `media_time` が、最早の presentation time と
/// 一致するかが検査されること
///
/// ISO/IEC 23000-19:2024 9.2.7 は、version 0 の `trun` と unsigned の
/// composition offset を使う CMAF 映像トラックの offset edit list について、
/// `media_time` を最早の presented video media sample の composition time と
/// 一致させることを要求する。
#[test]
fn cmaf_video_edit_list_media_time_must_match_earliest_presentation_time() {
    let sample_entry = create_avc1_sample_entry(320, 240);
    let sample = cmaf_video_sample(sample_entry, 3000, true, Some(3000), 0, 16);

    // 正しい media_time なら成功し、その値が出力される
    let mut muxer =
        cmaf_video_muxer_with_edit_list(Some(offset_edit_list(1000, VIDEO_TIMESCALE, 3000)));
    muxer
        .create_media_segment_metadata(std::slice::from_ref(&sample))
        .expect("CMAF の映像セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の映像 init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    let elst_box = moov_box.trak_boxes[0]
        .edts_box
        .as_ref()
        .expect("edit list を指定したのに edts が含まれていない")
        .elst_box
        .as_ref()
        .expect("edit list を指定したのに elst が含まれていない");
    assert_eq!(
        elst_box.entries[0].media_time, 3000,
        "edit list の media_time が入力と一致しない"
    );

    // media_time が最早の presentation time より小さい
    let mut muxer =
        cmaf_video_muxer_with_edit_list(Some(offset_edit_list(1000, VIDEO_TIMESCALE, 2999)));
    muxer
        .create_media_segment_metadata(std::slice::from_ref(&sample))
        .expect("CMAF の映像セグメントの作成に失敗した");
    assert_cmaf_encode_error(muxer.init_segment_bytes(), "media_time must equal");

    // media_time が最早の presentation time より大きい
    let mut muxer =
        cmaf_video_muxer_with_edit_list(Some(offset_edit_list(1000, VIDEO_TIMESCALE, 3001)));
    let result = muxer.create_media_segment_metadata(std::slice::from_ref(&sample));
    assert_cmaf_encode_error(result, "precedes edit list media_time");
}

/// 後続の composition offset を持たない CMAF 映像フラグメントも
/// edit list の `media_time` を下回らないこと
///
/// 最初のフラグメントが正の composition offset で始まり、後続のフラグメントが
/// composition offset を持たない場合、後続フラグメントの presentation time は
/// decode time になる。このとき `edit_list.media_time` を下回ると、
/// ISO/IEC 23000-19:2024 9.2.7 の「media_time は最早の presented video media
/// sample の composition time と一致する」に反する。
#[test]
fn cmaf_zero_offset_fragment_must_not_precede_edit_list_media_time() {
    let sample_entry = create_avc1_sample_entry(320, 240);
    let mut muxer =
        cmaf_video_muxer_with_edit_list(Some(offset_edit_list(1000, VIDEO_TIMESCALE, 6000)));

    // 1 本目のフラグメントは composition offset 6000 で開始し、media_time と一致する
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(
            sample_entry.clone(),
            3000,
            true,
            Some(6000),
            0,
            16,
        )])
        .expect("CMAF の 1 本目の映像セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の映像 init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    assert_eq!(
        moov_box.trak_boxes[0]
            .edts_box
            .as_ref()
            .expect("edit list を指定したのに edts が含まれていない")
            .elst_box
            .as_ref()
            .expect("edit list を指定したのに elst が含まれていない")
            .entries[0]
            .media_time,
        6000,
        "edit list の media_time が入力と一致しない"
    );

    // 2 本目のフラグメントは composition offset がなく、presentation time が 3000 になる
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        sample_entry,
        3000,
        true,
        None,
        0,
        16,
    )]);
    assert_cmaf_encode_error(result, "precedes edit list media_time");
}

/// CMAF の映像トラックで edit list の media timescale がトラックと一致しない場合は
/// `TimescaleMismatch` になること
#[test]
fn cmaf_video_edit_list_media_timescale_mismatch_is_rejected() {
    let mut muxer =
        cmaf_video_muxer_with_edit_list(Some(offset_edit_list(1000, AUDIO_TIMESCALE, 0)));
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        create_avc1_sample_entry(320, 240),
        3000,
        true,
        None,
        0,
        16,
    )]);
    assert!(
        matches!(
            result,
            Err(MuxError::TimescaleMismatch {
                track_kind: TrackKind::Video,
                ..
            })
        ),
        "TimescaleMismatch(Video) を期待したが {:?} だった",
        result
    );
}

/// CMAF の映像トラックの composition timing 制約が検査されること
///
/// ISO/IEC 23000-19:2024 9.2.5 は、version 1 の `trun` を使う場合は最早の
/// presentation time を baseMediaDecodeTime と一致させること、
/// version 0 の `trun` と正の composition offset を使う場合は offset edit list を
/// 必須とすることを要求する。また、signed な composition offset と edit list の
/// 併用は禁止している。
#[test]
fn cmaf_video_composition_timing_is_validated() {
    let sample_entry = create_avc1_sample_entry(320, 240);

    // 正の CTO があり edit list がない
    let mut muxer = cmaf_video_muxer();
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        sample_entry.clone(),
        3000,
        true,
        Some(3000),
        0,
        16,
    )]);
    assert_cmaf_encode_error(result, "requires an edit list");

    // 負の CTO があるが、最早の presentation time が baseMediaDecodeTime と一致しない
    let mut muxer = cmaf_video_muxer();
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        sample_entry.clone(),
        3000,
        true,
        Some(-1),
        0,
        16,
    )]);
    assert_cmaf_encode_error(
        result,
        "earliest presentation time equal baseMediaDecodeTime",
    );

    // 負の CTO と edit list を併用する
    let mut muxer =
        cmaf_video_muxer_with_edit_list(Some(offset_edit_list(1000, VIDEO_TIMESCALE, 0)));
    let result = muxer.create_media_segment_metadata(&[
        cmaf_video_sample(sample_entry.clone(), 3000, true, Some(0), 0, 16),
        cmaf_video_sample(sample_entry.clone(), 3000, false, Some(-3000), 16, 16),
    ]);
    assert_cmaf_encode_error(
        result,
        "must not use both signed composition offsets and an edit list",
    );

    // 負の CTO があり、最早の presentation time が baseMediaDecodeTime と一致する
    let mut muxer = cmaf_video_muxer();
    muxer
        .create_media_segment_metadata(&[
            cmaf_video_sample(sample_entry.clone(), 3000, true, Some(0), 0, 16),
            cmaf_video_sample(sample_entry.clone(), 3000, false, Some(-3000), 16, 16),
        ])
        .expect("CMAF の version 1 trun を使う映像セグメントの作成に失敗した");

    // フラグメント先頭が同期サンプルでない
    let mut muxer = cmaf_video_muxer();
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        sample_entry,
        3000,
        false,
        None,
        0,
        16,
    )]);
    assert_cmaf_encode_error(result, "must start with a sync sample");
}

/// CMAF の `tkhd` の幅が `pasp` のピクセルアスペクト比で正規化されること
///
/// ISO/IEC 23000-19:2024 9.2.3 は、`tkhd` の width を符号化映像の幅に
/// ピクセルアスペクト比を掛けた値に正規化することを要求する。
/// 幅 320、pasp が 4:3 の場合、320 * 4 / 3 = 426.666... を 16.16 固定小数点数で
/// 表した値になる。CMAF を指定しない場合は `pasp` を見ずに width をそのまま使う。
#[test]
fn cmaf_tkhd_width_is_normalized_with_pasp() {
    let sample_entry = create_avc1_sample_entry_with_pasp(320, 240, 4, 3);

    let mut muxer = cmaf_video_muxer();
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(
            sample_entry.clone(),
            3000,
            true,
            None,
            0,
            16,
        )])
        .expect("CMAF の pasp 付き映像セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の pasp 付き init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    let tkhd_box = &moov_box.trak_boxes[0].tkhd_box;
    assert_eq!(
        tkhd_box.width,
        FixedPointNumber::new(426i16, 43691u16),
        "CMAF の tkhd.width が pasp で正規化されていない"
    );
    assert_eq!(
        tkhd_box.height,
        FixedPointNumber::new(240i16, 0u16),
        "CMAF の tkhd.height が入力と一致しない"
    );

    // CMAF を指定しない場合は pasp を見ない
    let mut muxer = Fmp4SegmentMuxer::new().expect("Fmp4SegmentMuxer::new に失敗した");
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(sample_entry, 3000, true, None, 0, 16)])
        .expect("CMAF ではない pasp 付き映像セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF ではない pasp 付き init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    let tkhd_box = &moov_box.trak_boxes[0].tkhd_box;
    assert_eq!(
        tkhd_box.width,
        FixedPointNumber::new(320i16, 0u16),
        "CMAF ではないトラックの tkhd.width が pasp で変わっている"
    );
    assert_eq!(
        tkhd_box.height,
        FixedPointNumber::new(240i16, 0u16),
        "CMAF ではないトラックの tkhd.height が入力と一致しない"
    );

    // 壊れた pasp はエラーになる
    let mut malformed_sample_entry = create_avc1_sample_entry(320, 240);
    if let SampleEntry::Avc1(avc1_box) = &mut malformed_sample_entry {
        avc1_box.unknown_boxes.push(UnknownBox {
            box_type: BoxType::Normal(*b"pasp"),
            box_size: BoxSize::U32(12),
            payload: vec![0; 4],
        });
    }
    let mut muxer = cmaf_video_muxer();
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        malformed_sample_entry,
        3000,
        true,
        None,
        0,
        16,
    )]);
    assert_cmaf_encode_error(result, "pasp box payload must be 8 bytes");
}

/// CMAF の映像トラックでは、先頭以外の映像サンプルエントリーの `pasp` も検査されること
#[test]
fn cmaf_video_all_sample_entries_validate_pasp() {
    let first_entry = create_avc1_sample_entry(320, 240);
    let mut second_entry = create_avc1_sample_entry(320, 240);
    if let SampleEntry::Avc1(avc1_box) = &mut second_entry {
        avc1_box.unknown_boxes.push(UnknownBox {
            box_type: BoxType::Normal(*b"pasp"),
            box_size: BoxSize::U32(12),
            payload: vec![0; 4],
        });
    }

    let mut muxer = cmaf_video_muxer();
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(first_entry, 3000, true, None, 0, 16)])
        .expect("CMAF の 1 本目の映像セグメントの作成に失敗した");
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        second_entry,
        3000,
        true,
        None,
        0,
        16,
    )]);
    assert_cmaf_encode_error(result, "pasp box payload must be 8 bytes");
}

/// CMAF の映像トラックでは、先頭の映像サンプルエントリーの寸法が
/// 全映像サンプルエントリーの最大値と一致すること
///
/// ISO/IEC 23000-19:2024 9.2.4 は、先頭サンプルエントリーの `width` / `height` が
/// トラック内の全画像の最大クロップ寸法と等しいことを要求する。先頭より大きい寸法の
/// エントリーを後から追加した場合はエラーになり、先頭が最大寸法なら小さい後続エントリーを
/// 受理することを確認する。
#[test]
fn cmaf_video_first_sample_entry_must_be_largest() {
    for (second_width, second_height) in [(640u16, 480u16), (640, 240), (320, 480)] {
        let first_entry = create_avc1_sample_entry(320, 240);
        let second_entry = create_avc1_sample_entry(second_width, second_height);
        let mut muxer = cmaf_video_muxer();
        muxer
            .create_media_segment_metadata(&[cmaf_video_sample(
                first_entry,
                3000,
                true,
                None,
                0,
                16,
            )])
            .expect("CMAF の 1 本目の映像セグメントの作成に失敗した");

        let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
            second_entry,
            3000,
            true,
            None,
            0,
            16,
        )]);
        assert_cmaf_encode_error(
            result,
            "first video sample entry dimensions 320x240 must equal the largest dimensions",
        );

        // 失敗したセグメントのサンプルエントリーが内部状態に残らないことを確認する
        let init_segment = muxer
            .init_segment_bytes()
            .expect("9.2.4 の検査失敗後の init セグメントの作成に失敗した");
        let moov_box = decode_init_moov(&init_segment);
        assert_eq!(
            moov_box.trak_boxes[0]
                .mdia_box
                .minf_box
                .stbl_box
                .stsd_box
                .entries
                .len(),
            1,
            "9.2.4 の検査で拒否したサンプルエントリーが stsd に残っている"
        );
    }

    // 先頭が最大寸法なら、小さい後続エントリーを受理する
    let first_entry = create_avc1_sample_entry(640, 480);
    let second_entry = create_avc1_sample_entry(320, 240);
    let mut muxer = cmaf_video_muxer();
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(first_entry, 3000, true, None, 0, 16)])
        .expect("CMAF の 1 本目の映像セグメントの作成に失敗した");
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(second_entry, 3000, true, None, 0, 16)])
        .expect("CMAF の 2 本目の映像セグメントの作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("CMAF の複数映像サンプルエントリーの init セグメントの作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    assert_eq!(
        moov_box.trak_boxes[0]
            .mdia_box
            .minf_box
            .stbl_box
            .stsd_box
            .entries
            .len(),
        2,
        "CMAF の映像トラックの stsd に 2 つのサンプルエントリーが含まれていない"
    );
}

/// CMAF の映像トラックでは、`pasp` の間隔値とボックスサイズも検証されること
#[test]
fn cmaf_video_pasp_values_and_box_size_are_validated() {
    // hSpacing / vSpacing のどちらかが 0
    for (h_spacing, v_spacing) in [(4, 0), (0, 4)] {
        let mut muxer = cmaf_video_muxer();
        let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
            create_avc1_sample_entry_with_pasp(320, 240, h_spacing, v_spacing),
            3000,
            true,
            None,
            0,
            16,
        )]);
        assert_cmaf_encode_error(result, "pasp box hSpacing and vSpacing must be non-zero");
    }

    // payload は 8 バイトだが box_size がヘッダーと payload の長さに合わない。
    // サンプルエントリーのエンコード時に UnknownBox::encode が拒否する
    let mut sample_entry = create_avc1_sample_entry_with_pasp(320, 240, 4, 3);
    if let SampleEntry::Avc1(avc1_box) = &mut sample_entry {
        let pasp = avc1_box
            .unknown_boxes
            .iter_mut()
            .find(|unknown_box| unknown_box.box_type == BoxType::Normal(*b"pasp"))
            .expect("pasp ボックスが見つからない");
        pasp.box_size = BoxSize::U32(12);
    }
    let mut muxer = cmaf_video_muxer();
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        sample_entry,
        3000,
        true,
        None,
        0,
        16,
    )]);
    assert_cmaf_encode_error(result, "UnknownBox size mismatch");

    // 可変長サイズ (size=0) はサンプルエントリーの子ボックスでは使えない
    let mut sample_entry = create_avc1_sample_entry_with_pasp(320, 240, 4, 3);
    if let SampleEntry::Avc1(avc1_box) = &mut sample_entry {
        let pasp = avc1_box
            .unknown_boxes
            .iter_mut()
            .find(|unknown_box| unknown_box.box_type == BoxType::Normal(*b"pasp"))
            .expect("pasp ボックスが見つからない");
        pasp.box_size = BoxSize::VARIABLE_SIZE;
    }
    let mut muxer = cmaf_video_muxer();
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        sample_entry,
        3000,
        true,
        None,
        0,
        16,
    )]);
    assert_cmaf_encode_error(result, "pasp box must not use a variable box_size");

    // pasp が重複している
    let mut sample_entry = create_avc1_sample_entry_with_pasp(320, 240, 4, 3);
    if let SampleEntry::Avc1(avc1_box) = &mut sample_entry {
        let pasp = avc1_box
            .unknown_boxes
            .iter()
            .find(|unknown_box| unknown_box.box_type == BoxType::Normal(*b"pasp"))
            .expect("pasp ボックスが見つからない")
            .clone();
        avc1_box.unknown_boxes.push(pasp);
    }
    let mut muxer = cmaf_video_muxer();
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        sample_entry,
        3000,
        true,
        None,
        0,
        16,
    )]);
    assert_cmaf_encode_error(result, "must contain at most one pasp box");
}

/// CMAF の `pasp` で正規化した幅が `tkhd.width` の `i16` 上限を超える場合は
/// 初期化セグメント生成時にエラーになること
#[test]
fn cmaf_video_normalized_width_overflow_is_rejected() {
    let mut muxer = cmaf_video_muxer();
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(
            create_avc1_sample_entry_with_pasp(32767, 240, 4, 3),
            3000,
            true,
            None,
            0,
            16,
        )])
        .expect("CMAF の映像セグメントの作成に失敗した");
    let result = muxer.init_segment_bytes();
    assert_cmaf_encode_error_with_kind(
        result,
        ErrorKind::InvalidData,
        "normalized video width exceeds i16::MAX",
    );
}

/// CMAF の映像トラックでは、すべてのサンプルエントリーが対応する VisualSampleEntry であること
#[test]
fn cmaf_video_all_sample_entries_must_be_video_sample_entries() {
    let first_entry = create_avc1_sample_entry(320, 240);
    let second_entry = create_opus_sample_entry();

    let mut muxer = cmaf_video_muxer();
    muxer
        .create_media_segment_metadata(&[cmaf_video_sample(first_entry, 3000, true, None, 0, 16)])
        .expect("CMAF の 1 本目の映像セグメントの作成に失敗した");
    let result = muxer.create_media_segment_metadata(&[cmaf_video_sample(
        second_entry,
        3000,
        true,
        None,
        0,
        16,
    )]);
    assert_cmaf_encode_error(
        result,
        "cmaf video sample entry must be a supported VisualSampleEntry",
    );
}

/// CMAF の制約検査でエラーを返した場合に、muxer の内部状態が変わらないこと
///
/// `validate_cmaf_segment_constraints` は `resolve_segment_tracks` が更新した
/// `next_tracks` に対して検査し、エラー時はそのクローンを破棄する。
/// エラー後にトラックが登録されていないことと、正しい入力なら続行できることを確認する。
#[test]
fn cmaf_validation_error_does_not_change_state() {
    let mut muxer = cmaf_video_muxer();
    let sample_entry = create_avc1_sample_entry(320, 240);
    let invalid_samples = [cmaf_video_sample(
        sample_entry.clone(),
        3000,
        true,
        Some(3000),
        0,
        16,
    )];
    let result = muxer.create_media_segment_metadata(&invalid_samples);
    assert_cmaf_encode_error(result, "requires an edit list");

    // エラーを返した呼び出しでトラックが登録されていない
    assert!(
        matches!(muxer.init_segment_bytes(), Err(MuxError::EmptyTracks)),
        "CMAF の制約検査でエラーを返した呼び出しでトラックが登録された"
    );

    // 正しい入力なら続行できる
    let valid_samples = [cmaf_video_sample(sample_entry, 3000, true, Some(0), 0, 16)];
    muxer
        .create_media_segment_metadata(&valid_samples)
        .expect("エラー後の正しい CMAF セグメント作成に失敗した");
    let init_segment = muxer
        .init_segment_bytes()
        .expect("エラー後の CMAF init セグメント作成に失敗した");
    let moov_box = decode_init_moov(&init_segment);
    assert_eq!(
        moov_box.trak_boxes.len(),
        1,
        "エラー後の init セグメントのトラック数が 1 でない"
    );
}
