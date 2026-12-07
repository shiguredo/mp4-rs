//! WebCodecs のサンプルエントリー変換の単体テスト
use shiguredo_mp4::Encode;
use shiguredo_mp4::Uint;
use shiguredo_mp4::bitstream::aac::{
    Mp4aSampleEntryConfig, build_mp4a_box, parse_audio_specific_config,
};
use shiguredo_mp4::boxes::AvccBox;

use super::build_sample_entry;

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
    let json = build_sample_entry(&avc_config(&avcc_box)).expect("avc1 を構築できる");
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
    let json = build_sample_entry(&config).expect("mp4a を構築できる");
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
    let json = build_sample_entry(&config).expect("vp08 を構築できる");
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
    let json = build_sample_entry(&config).expect("vp09 を構築できる");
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
    let json = build_sample_entry(&config).expect("opus を構築できる");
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
    let json = build_sample_entry(&config).expect("opus を構築できる");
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
    let json = build_sample_entry(&config).expect("flac を構築できる");
    assert!(json.contains(r#""kind":"flac""#), "{json}");
    assert!(json.contains(r#""channelCount":2"#), "{json}");
    assert!(json.contains(r#""sampleRate":48000"#), "{json}");
    assert!(json.contains(r#""sampleSize":16"#), "{json}");
    assert!(json.contains(r#""streaminfoData":"#), "{json}");
}

#[test]
fn test_missing_description_is_rejected() {
    let config = r#"{"kind":"video","codec":"av01.0.01M.08","width":640,"height":480}"#;
    let error = build_sample_entry(config).expect_err("description 無しは失敗する");
    assert!(error.contains("description is required"), "{error}");
}

#[test]
fn test_unsupported_codec_is_rejected() {
    let config = r#"{"kind":"video","codec":"h263","width":640,"height":480}"#;
    let error = build_sample_entry(config).expect_err("未対応 codec は失敗する");
    assert!(error.contains("unsupported WebCodecs codec"), "{error}");
}
