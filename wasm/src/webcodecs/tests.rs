//! WebCodecs のサンプルエントリー変換の単体テスト
use shiguredo_mp4::bitstream::aac::{
    Mp4aSampleEntryConfig, build_mp4a_box, parse_audio_specific_config,
};
use shiguredo_mp4::bitstream::av1::{Av1SampleEntryConfig, build_av01_box_from_config_obus};
use shiguredo_mp4::boxes::{AvccBox, RootBox, StszBox};
use shiguredo_mp4::{Decode, Encode, Mp4File, Uint};

use super::build_sample_entry;
use crate::sample_entry::av01;

/// AVC の avcC ペイロードを含む設定 JSON を作る
fn avc_config(avcc_box: &AvccBox) -> String {
    let encoded = avcc_box.encode_to_vec().expect("avcC をエンコードできる");
    // 先頭 8 バイトはボックスヘッダーなので、WebCodecs の description と
    // 同じペイロード部分だけを渡す
    let description = &encoded[8..];
    nojson::json(|f| {
        f.object(|f| {
            f.member("kind", "video")?;
            f.member("codec", "avc1.42E01E")?;
            f.member("width", 640)?;
            f.member("height", 480)?;
            f.member("description", description)
        })
    })
    .to_string()
}

/// 実エンコーダー出力の AV1 configOBUs (Sequence Header OBU 1 個) を返す
fn av1_config_obus() -> &'static [u8] {
    include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/testdata/black-av1-config-obus.bin"
    ))
}

/// 実エンコーダー出力の configOBUs から `av1C` のペイロードを組み立てる
fn av1c_description() -> Vec<u8> {
    let box_ = build_av01_box_from_config_obus(
        av1_config_obus(),
        &Av1SampleEntryConfig {
            initial_presentation_delay_minus_one: None,
        },
    )
    .expect("実データの configOBUs から av01 を構築できる");
    let encoded = box_
        .av1c_box
        .encode_to_vec()
        .expect("av1C をエンコードできる");
    // 先頭 8 バイトはボックスヘッダーなので、WebCodecs の description と
    // 同じペイロード部分だけを渡す
    encoded[8..].to_vec()
}

/// 実エンコーダー出力の AV1 MP4 fixture からサンプルを stsz のサイズで切り出す
fn av1_samples() -> Vec<Vec<u8>> {
    let input = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/testdata/black-av1-video.mp4"
    ));
    let (file, _) = Mp4File::<RootBox>::decode(input).expect("AV1 fixture をデコードできる");
    let mdat_payload = file
        .boxes
        .iter()
        .find_map(|root| match root {
            RootBox::Mdat(mdat) => Some(mdat.payload.as_slice()),
            _ => None,
        })
        .expect("AV1 fixture に mdat がある");
    let stsz_box = file
        .boxes
        .iter()
        .find_map(|root| match root {
            RootBox::Moov(moov) => moov
                .trak_boxes
                .first()
                .map(|trak| &trak.mdia_box.minf_box.stbl_box.stsz_box),
            _ => None,
        })
        .expect("AV1 fixture に stsz がある");
    let StszBox::Variable { entry_sizes } = stsz_box else {
        panic!("AV1 fixture の stsz はサンプルごとにサイズが異なる");
    };
    let mut offset = 0;
    let mut samples = Vec::new();
    for size in entry_sizes {
        let end = offset + usize::try_from(*size).expect("u32 は usize に収まる");
        samples.push(mdat_payload[offset..end].to_vec());
        offset = end;
    }
    samples
}

/// テスト用の OpusHead を作る
fn opus_head(channels: u8, pre_skip: u16, input_sample_rate: u32, output_gain: i16) -> Vec<u8> {
    let mut description = b"OpusHead".to_vec();
    description.push(1);
    description.push(channels);
    description.extend_from_slice(&pre_skip.to_le_bytes());
    description.extend_from_slice(&input_sample_rate.to_le_bytes());
    description.extend_from_slice(&output_gain.to_le_bytes());
    description.push(0);
    description
}

/// テスト用の FLAC description (`fLaC` + STREAMINFO) を作る
fn flac_description() -> Vec<u8> {
    let mut streaminfo = vec![0u8; 34];
    streaminfo[0..2].copy_from_slice(&4096u16.to_be_bytes());
    streaminfo[2..4].copy_from_slice(&4096u16.to_be_bytes());
    // min frame size / max frame size は 0 のままにする
    let mut packed = 0u64;
    packed = (packed << 20) | 48_000;
    packed = (packed << 3) | 1; // channels - 1
    packed = (packed << 5) | 15; // bits per sample - 1
    packed <<= 36; // total samples
    streaminfo[10..18].copy_from_slice(&packed.to_be_bytes());
    // 最後の 16 バイトの MD5 は 0 のままにする

    let mut description = b"fLaC".to_vec();
    description.push(0x80); // last metadata block + STREAMINFO
    description.extend_from_slice(&[0, 0, 34]);
    description.extend_from_slice(&streaminfo);
    description
}

#[test]
fn test_avc1_from_avcc_payload() {
    let avcc_box = AvccBox {
        avc_profile_indication: 66,
        profile_compatibility: 0,
        avc_level_indication: 30,
        length_size_minus_one: Uint::new(3),
        sps_list: vec![vec![103, 66, 0, 30]],
        pps_list: vec![vec![104, 206, 60, 128]],
        chroma_format: None,
        bit_depth_luma_minus8: None,
        bit_depth_chroma_minus8: None,
        sps_ext_list: Vec::new(),
    };
    let json = build_sample_entry(&avc_config(&avcc_box), None).expect("avc1 を構築できる");
    assert!(json.contains(r#""kind":"avc1""#), "{json}");
    assert!(json.contains(r#""width":640"#), "{json}");
    assert!(json.contains(r#""height":480"#), "{json}");
}

#[test]
fn test_mp4a_from_audio_specific_config() {
    // AAC-LC, 48000 Hz, ステレオ
    let asc = parse_audio_specific_config(&[0x11, 0x90]).expect("ASC を解析できる");
    let mp4a_box = build_mp4a_box(
        &asc,
        &Mp4aSampleEntryConfig {
            es_id: 1,
            buffer_size_db: 0,
            max_bitrate: 0,
            avg_bitrate: 0,
        },
    )
    .expect("mp4a を構築できる");
    let description = mp4a_box
        .esds_box
        .es
        .dec_config_descr
        .dec_specific_info
        .as_ref()
        .expect("ASC が入っている")
        .payload
        .clone();
    let config = nojson::json(|f| {
        f.object(|f| {
            f.member("kind", "audio")?;
            f.member("codec", "mp4a.40.2")?;
            f.member("sampleRate", 48_000)?;
            f.member("channelCount", 2)?;
            f.member("description", description.as_slice())
        })
    })
    .to_string();
    let json = build_sample_entry(&config, None).expect("mp4a を構築できる");
    assert!(json.contains(r#""kind":"mp4a""#), "{json}");
    assert!(json.contains(r#""channelCount":2"#), "{json}");
}

#[test]
fn test_vp8_without_description() {
    let config = nojson::json(|f| {
        f.object(|f| {
            f.member("kind", "video")?;
            f.member("codec", "vp8")?;
            f.member("width", 640)?;
            f.member("height", 480)
        })
    })
    .to_string();
    let json = build_sample_entry(&config, None).expect("vp08 を構築できる");
    assert!(json.contains(r#""kind":"vp08""#), "{json}");
}

#[test]
fn test_vp09_without_description_uses_codec_string() {
    let config = nojson::json(|f| {
        f.object(|f| {
            f.member("kind", "video")?;
            f.member("codec", "vp09.00.10.08")?;
            f.member("width", 640)?;
            f.member("height", 480)
        })
    })
    .to_string();
    let json = build_sample_entry(&config, None).expect("vp09 を構築できる");
    assert!(json.contains(r#""kind":"vp09""#), "{json}");
    assert!(json.contains(r#""profile":0"#), "{json}");
    assert!(json.contains(r#""level":10"#), "{json}");
    assert!(json.contains(r#""bitDepth":8"#), "{json}");
}

#[test]
fn test_opus_from_opus_head() {
    let description = opus_head(2, 312, 48_000, 0);
    let config = nojson::json(|f| {
        f.object(|f| {
            f.member("kind", "audio")?;
            f.member("codec", "opus")?;
            f.member("description", description.as_slice())
        })
    })
    .to_string();
    let json = build_sample_entry(&config, None).expect("opus を構築できる");
    assert!(json.contains(r#""kind":"opus""#), "{json}");
    assert!(json.contains(r#""channelCount":2"#), "{json}");
    assert!(json.contains(r#""sampleRate":48000"#), "{json}");
    assert!(json.contains(r#""preSkip":312"#), "{json}");
    assert!(json.contains(r#""inputSampleRate":48000"#), "{json}");
}

#[test]
fn test_opus_without_description_uses_track_config() {
    let config = nojson::json(|f| {
        f.object(|f| {
            f.member("kind", "audio")?;
            f.member("codec", "opus")?;
            f.member("channelCount", 1)?;
            f.member("sampleRate", 48_000)
        })
    })
    .to_string();
    let json = build_sample_entry(&config, None).expect("opus を構築できる");
    assert!(json.contains(r#""kind":"opus""#), "{json}");
    assert!(json.contains(r#""channelCount":1"#), "{json}");
    assert!(json.contains(r#""preSkip":312"#), "{json}");
}

#[test]
fn test_flac_from_streaminfo() {
    let description = flac_description();
    let config = nojson::json(|f| {
        f.object(|f| {
            f.member("kind", "audio")?;
            f.member("codec", "flac")?;
            f.member("description", description.as_slice())
        })
    })
    .to_string();
    let json = build_sample_entry(&config, None).expect("flac を構築できる");
    assert!(json.contains(r#""kind":"flac""#), "{json}");
    assert!(json.contains(r#""channelCount":2"#), "{json}");
    assert!(json.contains(r#""sampleRate":48000"#), "{json}");
    assert!(json.contains(r#""sampleSize":16"#), "{json}");
    assert!(json.contains(r#""streaminfoData":"#), "{json}");
}

#[test]
fn test_av01_from_explicit_av1c_description() {
    // WebCodecs AV1 Registration §3 は description を使わないとしているが、
    // 低レベル API は従来どおり明示された av1C を優先する。
    let description = av1c_description();
    let config = nojson::json(|f| {
        f.object(|f| {
            f.member("kind", "video")?;
            f.member("codec", "av01.0.04M.08")?;
            f.member("width", 640)?;
            f.member("height", 480)?;
            f.member("description", description.as_slice())
        })
    })
    .to_string();
    let json = build_sample_entry(&config, None).expect("明示 av1C から av01 を構築できる");
    assert!(json.contains(r#""kind":"av01""#), "{json}");
    assert!(json.contains(r#""width":640"#), "{json}");
    assert!(json.contains(r#""height":480"#), "{json}");
    assert!(json.contains(r#""seqProfile":0"#), "{json}");
    assert!(json.contains(r#""seqLevelIdx0":4"#), "{json}");
}

#[test]
fn test_av01_from_key_chunk_without_description() {
    // WebCodecs AV1 Registration §3 は description を使わないため、
    // キーチャンクのシーケンスヘッダーから av1C を構築する。
    let key_chunk = av1_samples().remove(0);
    // 幅・高さはシーケンスヘッダーの値を使うことを確かめるため、
    // 設定 JSON 側には異なる値を入れておく。
    let config = nojson::json(|f| {
        f.object(|f| {
            f.member("kind", "video")?;
            f.member("codec", "av01.0.04M.08")?;
            f.member("width", 320)?;
            f.member("height", 240)
        })
    })
    .to_string();
    let json =
        build_sample_entry(&config, Some(&key_chunk)).expect("キーチャンクから av01 を構築できる");
    let parsed = nojson::RawJson::parse(&json).expect("出力 JSON を読み取れる");
    let sample_entry = av01::parse_json(parsed.value()).expect("出力は muxer が解釈できる");
    assert_eq!(
        sample_entry.visual.width, 640,
        "幅はシーケンスヘッダーの値になる"
    );
    assert_eq!(
        sample_entry.visual.height, 480,
        "高さはシーケンスヘッダーの値になる"
    );
    assert_eq!(
        sample_entry.av1c_box.config_obus.as_slice(),
        av1_config_obus(),
        "configOBUs はシーケンスヘッダー OBU だけになる"
    );
    assert!(
        sample_entry
            .av1c_box
            .initial_presentation_delay_minus_one
            .is_none(),
        "初期表示遅延は指定しない"
    );
}

#[test]
fn test_av01_explicit_description_wins_over_key_chunk() {
    // WebCodecs AV1 Registration §3 は description を使わないとしているが、
    // 低レベル API は従来どおり明示された av1C を優先する。
    let key_chunk = av1_samples().remove(0);
    let description = av1c_description();
    let config = nojson::json(|f| {
        f.object(|f| {
            f.member("kind", "video")?;
            f.member("codec", "av01.0.04M.08")?;
            f.member("width", 1280)?;
            f.member("height", 720)?;
            f.member("description", description.as_slice())
        })
    })
    .to_string();
    let json = build_sample_entry(&config, Some(&key_chunk))
        .expect("明示 av1C を優先して av01 を構築できる");
    assert!(json.contains(r#""width":1280"#), "{json}");
    assert!(json.contains(r#""height":720"#), "{json}");
}

#[test]
fn test_av01_empty_explicit_description_with_key_chunk_is_rejected() {
    // 空の description は明示された設定として扱い、キーチャンクからの
    // 自動生成で隠さない。
    let key_chunk = av1_samples().remove(0);
    let config =
        r#"{"kind":"video","codec":"av01.0.04M.08","width":640,"height":480,"description":[]}"#;
    let error =
        build_sample_entry(config, Some(&key_chunk)).expect_err("空の明示 description は失敗する");
    assert!(
        error.contains("av1C"),
        "明示した av1C のデコードで失敗する: {error}"
    );
}

#[test]
fn test_av01_incomplete_key_chunk_is_rejected() {
    // 実データからシーケンスヘッダーまたはフレームを取り除き、片方だけでは
    // サンプルエントリーを構築しないことを確かめる。null は未指定として扱う。
    let config =
        r#"{"kind":"video","codec":"av01.0.04M.08","width":640,"height":480,"description":null}"#;
    let chunk = av1_samples().remove(0);
    let header = av1_config_obus();
    let frame = chunk
        .strip_prefix(header)
        .expect("先頭にシーケンスヘッダーがある");
    for (incomplete, reason) in [
        (header, "must contain a Frame Header or Frame OBU"),
        (
            frame,
            "must contain a Sequence Header OBU before the first frame",
        ),
        (&chunk[..chunk.len() - 1], "failed to parse AV1 key chunk"),
    ] {
        let error = build_sample_entry(config, Some(incomplete))
            .expect_err("不完全なキーチャンクは拒否する");
        assert!(error.contains(reason), "拒否理由が異なる: {error}");
    }
}

#[test]
fn test_av01_non_rap_key_chunk_is_rejected() {
    // 実エンコーダー出力のシーケンスヘッダーの後に、2 番目のサンプル
    // (非キーフレーム) を連結して、RAP でないキーチャンクを拒否できることを確かめる。
    let samples = av1_samples();
    let mut chunk = av1_config_obus().to_vec();
    chunk.extend_from_slice(&samples[1]);
    let config = r#"{"kind":"video","codec":"av01.0.04M.08","width":640,"height":480}"#;
    let error =
        build_sample_entry(config, Some(&chunk)).expect_err("非 RAP のキーチャンクは失敗する");
    assert!(error.contains("Key Frame with show_frame = 1"), "{error}");
}

#[test]
fn test_av01_requires_configuration_source() {
    let config = r#"{"kind":"video","codec":"av01.0.01M.08","width":640,"height":480}"#;
    let error = build_sample_entry(config, None).expect_err("設定の入力がなければ失敗する");
    assert_eq!(
        error,
        "AV1 requires a key chunk or an explicit av1C description"
    );
}

#[test]
fn test_unsupported_codec_is_rejected() {
    let config = r#"{"kind":"video","codec":"h263","width":640,"height":480}"#;
    let error = build_sample_entry(config, None).expect_err("未対応 codec は失敗する");
    assert!(error.contains("unsupported WebCodecs codec"), "{error}");
}
