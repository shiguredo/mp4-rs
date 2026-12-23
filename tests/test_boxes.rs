//! `src/boxes.rs` の意図的なエラーパス・境界値に関する回帰テスト
//!
//! 正常系のラウンドトリップは `pbt/tests/prop_additional_boxes.rs` が担う。
//! 本ファイルは PBT で安定して狙いにくい `UnknownBox` の可変長サイズ
//! （`BoxSize::VARIABLE_SIZE`）の扱いを以下の 3 経路で固定する:
//! - `UnknownBox::decode` への直接入力（可変長サイズはエラーになる）
//! - コンテナボックス（`stpp`）内部の未知ボックスループ（可変長サイズでエラーになる）
//! - `RootBox` の未知型 top-level ボックス（可変長サイズを従来どおり受理し、size=0 のまま再エンコードする）
//!
//! あわせて、`UnknownBox::encode` が宣言サイズとヘッダー・ペイロードの長さの不一致、
//! および `BoxType::Normal(*b"uuid")` を拒否するエラーパスを固定する。

mod unknown_box_size_zero {
    use shiguredo_mp4::{BoxSize, BoxType, Decode, ErrorKind, boxes::UnknownBox};

    /// `UnknownBox::decode` に size=0（`BoxSize::VARIABLE_SIZE`）のバッファを与えるとエラーになること
    #[test]
    fn size_zero_returns_invalid_data() {
        // size=0 (4) + type "xxxx" (4) + ペイロード 4 バイト
        let mut buf = Vec::new();
        buf.extend_from_slice(&0u32.to_be_bytes());
        buf.extend_from_slice(b"xxxx");
        buf.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);

        let err = UnknownBox::decode(&buf).expect_err("size=0 の UnknownBox はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidData);
        assert!(
            err.reason.contains("UnknownBox does not accept size=0"),
            "エラー理由に size=0 拒否が含まれること: 実際は {}",
            err.reason
        );
    }

    /// `UnknownBox::decode` に size=8（ヘッダーのみで空ペイロード）のバッファを与えると成功すること
    ///
    /// size=0 拒否の追加による正常系の回帰確認
    #[test]
    fn size_eight_with_empty_payload_succeeds() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&8u32.to_be_bytes());
        buf.extend_from_slice(b"xxxx");

        let (unknown, size) =
            UnknownBox::decode(&buf).expect("size=8 のヘッダーのみ UnknownBox はデコードできる");
        assert_eq!(size, buf.len());
        assert_eq!(unknown.box_size, BoxSize::U32(8));
        assert_eq!(unknown.box_type, BoxType::Normal(*b"xxxx"));
        assert!(
            unknown.payload.is_empty(),
            "size=8 はヘッダーのみなのでペイロードは空であること"
        );
    }

    /// size=1 + largesize=0（`BoxSize::LARGE_VARIABLE_SIZE`）も引き続きエラーになること
    ///
    /// `decode_header_and_payload` のサイズ下限検査に任せた経路の回帰確認
    #[test]
    fn u64_largesize_zero_returns_invalid_data() {
        // size=1 (4) + type "xxxx" (4) + largesize=0 (8)
        let mut buf = Vec::new();
        buf.extend_from_slice(&1u32.to_be_bytes());
        buf.extend_from_slice(b"xxxx");
        buf.extend_from_slice(&0u64.to_be_bytes());

        let err = UnknownBox::decode(&buf).expect_err("largesize=0 はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidData);
    }

    /// `UnknownBox::decode_top_level` は size=0（`BoxSize::VARIABLE_SIZE`）を受理すること
    ///
    /// `RootBox::decode` の未知型分岐はこの関数を使うため、`UnknownBox::decode` の
    /// 拒否との対比でトップレベルの許容を固定する
    #[test]
    fn decode_top_level_size_zero_succeeds() {
        // size=0 (4) + type "xxxx" (4) + ペイロード 4 バイト
        let mut buf = Vec::new();
        buf.extend_from_slice(&0u32.to_be_bytes());
        buf.extend_from_slice(b"xxxx");
        buf.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);

        let (unknown, size) =
            UnknownBox::decode_top_level(&buf).expect("decode_top_level は size=0 を受理する");
        assert_eq!(size, buf.len());
        assert_eq!(unknown.box_size, BoxSize::VARIABLE_SIZE);
        assert_eq!(unknown.box_type, BoxType::Normal(*b"xxxx"));
        assert_eq!(
            unknown.payload,
            &buf[8..],
            "ペイロードはヘッダー直後からバッファ末尾までであること"
        );
    }
}

mod stpp_box_trailing_zero_padding {
    use shiguredo_mp4::{Decode, ErrorKind, boxes::StppBox};

    /// `StppBox::decode` で、末尾のゼロ埋めが size=0 の未知ボックスとして読める長さ（8 バイト以上）あるとエラーになること
    ///
    /// 3 つの null 終端空文字列（namespace / schema_location / auxiliary_mime_types）を
    /// 正常に消費した後、残ったゼロパディングが `UnknownBox` の size=0 として
    /// 吸収されずにエラーになることを確認する。
    /// ゼロ埋めが 8 バイト以上ないと `UnknownBox` は size フィールドと type フィールドを
    /// 読み切れず `InsufficientBuffer` になる（従来も失敗）ため、
    /// 8 バイト以上にして size=0 の拒否（新挙動）を確実に検証する
    #[test]
    fn trailing_zero_padding_returns_invalid_data() {
        // size (4) + type "stpp" (4) + reserved (6) + data_reference_index (2)
        // + namespace (1) + schema_location (1) + auxiliary_mime_types (1) + ゼロ埋め (8)
        let mut buf = Vec::new();
        buf.extend_from_slice(&27u32.to_be_bytes());
        buf.extend_from_slice(b"stpp");
        buf.extend_from_slice(&[0u8; 6]);
        buf.extend_from_slice(&1u16.to_be_bytes());
        buf.extend_from_slice(&[0x00]);
        buf.extend_from_slice(&[0x00]);
        buf.extend_from_slice(&[0x00]);
        buf.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);

        let err =
            StppBox::decode(&buf).expect_err("末尾ゼロ埋めが size=0 として読めるとエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidData);
        assert!(
            err.reason.contains("UnknownBox does not accept size=0"),
            "エラー理由に size=0 拒否が含まれること: 実際は {}",
            err.reason
        );
    }
}

mod root_box_unknown_size_zero {
    use shiguredo_mp4::{BoxSize, Decode, Encode, boxes::RootBox};

    /// `RootBox::decode` の未知型分岐は、size=0 の未知型 top-level ボックスを従来どおり受理すること
    ///
    /// また、デコードした結果を再エンコードすると size=0 の表現のまま書き出されること
    #[test]
    fn unknown_type_size_zero_succeeds() {
        // size=0 (4) + type "test" (4) + ペイロード 4 バイト
        let mut buf = Vec::new();
        buf.extend_from_slice(&0u32.to_be_bytes());
        buf.extend_from_slice(b"test");
        buf.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]);

        let (decoded, size) =
            RootBox::decode(&buf).expect("未知型 top-level の size=0 は従来どおり成功する");
        assert_eq!(size, buf.len());
        let unknown = match decoded {
            RootBox::Unknown(unknown) => unknown,
            _ => panic!("未知型 top-level は RootBox::Unknown にデコードされる"),
        };
        assert_eq!(unknown.box_size, BoxSize::VARIABLE_SIZE);
        assert_eq!(
            unknown.payload,
            &buf[8..],
            "ペイロードはヘッダー直後からバッファ末尾までであること"
        );

        // 可変長サイズの未知ボックスは、サイズの一致の検査の対象外として従来どおり size=0 で書き出す
        let encoded = unknown
            .encode_to_vec()
            .expect("可変長サイズの未知ボックスはエンコードできる");
        assert_eq!(
            encoded, buf,
            "可変長サイズの表現のまま再エンコードされること"
        );
    }

    /// `RootBox::decode` の既知型分岐（`mdat`）は、size=0 を従来どおり受理すること
    #[test]
    fn known_type_mdat_size_zero_succeeds() {
        // size=0 (4) + type "mdat" (4) + ペイロード 3 バイト
        let mut buf = Vec::new();
        buf.extend_from_slice(&0u32.to_be_bytes());
        buf.extend_from_slice(b"mdat");
        buf.extend_from_slice(&[0xAA, 0xBB, 0xCC]);

        let (decoded, size) =
            RootBox::decode(&buf).expect("既知型 mdat の size=0 は従来どおり成功する");
        assert!(matches!(decoded, RootBox::Mdat(_)));
        assert_eq!(size, buf.len());
    }
}

mod unknown_box_encode_size_mismatch {
    use shiguredo_mp4::{BoxSize, BoxType, Encode, ErrorKind, boxes::UnknownBox};

    /// 書き込む前に `InvalidInput` で拒否されることを、`encode_to_vec` と空のバッファへの `encode` で確認する
    #[track_caller]
    fn assert_encode_rejected(unknown: &UnknownBox) {
        let err = unknown
            .encode_to_vec()
            .expect_err(&format!("encode_to_vec が Ok を返した: {unknown:?}"));
        assert_eq!(
            err.kind,
            ErrorKind::InvalidInput,
            "encode_to_vec のエラー種別が `InvalidInput` ではない: {unknown:?} (reason={})",
            err.reason
        );

        // 空のバッファでも `InvalidInput` になることで、書き込む前に検査していることを確かめる
        let err = unknown.encode(&mut []).expect_err(&format!(
            "空のバッファへの encode が Ok を返した: {unknown:?}"
        ));
        assert_eq!(
            err.kind,
            ErrorKind::InvalidInput,
            "空のバッファへの encode のエラー種別が `InvalidInput` ではない: {unknown:?} (reason={})",
            err.reason
        );
    }

    /// 固定長の宣言サイズが、その形式のヘッダーの幅とペイロード長の合計から 1 だけずれると拒否されること
    ///
    /// 通常型と UUID 型、32-bit の size と largesize の全組み合わせで確かめる。
    /// 以前は宣言サイズをそのまま書き出し、ペイロードの範囲と食い違うボックスを出力していた
    #[test]
    fn rejects_size_off_by_one_from_header_and_payload() {
        let payload = vec![0xAA, 0xBB, 0xCC];
        for (box_type, compact_header_size, large_header_size) in [
            (BoxType::Normal(*b"test"), 8u32, 16u64),
            (BoxType::Uuid([0x11; 16]), 24, 32),
        ] {
            let compact_size = compact_header_size + payload.len() as u32;
            let large_size = large_header_size + payload.len() as u64;
            for box_size in [
                BoxSize::U32(compact_size - 1),
                BoxSize::U32(compact_size + 1),
                BoxSize::U64(large_size - 1),
                BoxSize::U64(large_size + 1),
            ] {
                assert_encode_rejected(&UnknownBox {
                    box_type,
                    box_size,
                    payload: payload.clone(),
                });
            }
        }
    }

    /// `BoxSize::LARGE_VARIABLE_SIZE` は完成したボックスのサイズではないため拒否されること
    #[test]
    fn rejects_large_variable_size() {
        for box_type in [BoxType::Normal(*b"test"), BoxType::Uuid([0x11; 16])] {
            for payload in [vec![], vec![0xAA, 0xBB, 0xCC]] {
                assert_encode_rejected(&UnknownBox {
                    box_type,
                    box_size: BoxSize::LARGE_VARIABLE_SIZE,
                    payload,
                });
            }
        }
    }

    /// `BoxType::Normal(*b"uuid")` の `UnknownBox` は、`BoxSize::with_payload_size` で
    /// 求めたサイズでも拒否されること
    ///
    /// `UnknownBox::encode` はサイズの一致を検査した後に `BoxHeader::encode` を呼ぶため、
    /// サイズの検査ではなく `BoxType::Normal(*b"uuid")` の拒否で `InvalidInput` になる
    #[test]
    fn rejects_normal_uuid_type() {
        let payload = vec![0xAA, 0xBB, 0xCC];
        let box_type = BoxType::Normal(*b"uuid");
        let unknown = UnknownBox {
            box_type,
            box_size: BoxSize::with_payload_size(box_type, payload.len() as u64)
                .expect("テスト用のペイロード長は総サイズが u64 に収まる"),
            payload,
        };
        assert_encode_rejected(&unknown);
        let err = unknown
            .encode_to_vec()
            .expect_err("BoxType::Normal(*b\"uuid\") の UnknownBox がエンコードされた");
        assert!(
            err.reason.contains("uuid"),
            "エラーの理由に uuid が含まれない (reason={})",
            err.reason
        );
    }

    /// `BoxType::Normal(*b"uuid")` の `UnknownBox` は、`BoxSize::VARIABLE_SIZE` でも拒否されること
    ///
    /// `BoxSize::VARIABLE_SIZE` はサイズの一致の検査を飛ばすため、`BoxHeader::encode` の
    /// `BoxType::Normal(*b"uuid")` の拒否に到達することを確かめる
    #[test]
    fn rejects_normal_uuid_type_with_variable_size() {
        let unknown = UnknownBox {
            box_type: BoxType::Normal(*b"uuid"),
            box_size: BoxSize::VARIABLE_SIZE,
            payload: vec![0xAA, 0xBB, 0xCC],
        };
        assert_encode_rejected(&unknown);
    }
}

// ===== RootBox のテスト =====

mod root_box_tests {
    use shiguredo_mp4::{
        BaseBox, BoxSize, BoxType, Decode, Encode,
        boxes::{Brand, FreeBox, MdatBox, RootBox, UnknownBox},
    };

    /// RootBox::Free の encode/decode roundtrip
    #[test]
    fn root_box_free_roundtrip() {
        let free = FreeBox {
            payload: vec![0u8; 100],
        };
        let root = RootBox::Free(free);

        let encoded = root.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, size) = RootBox::decode(&encoded)
            .expect("直前にエンコードした有効な RootBox は必ずデコードできる");

        assert_eq!(size, encoded.len());
        assert!(matches!(decoded, RootBox::Free(_)));
        assert_eq!(decoded.box_type(), FreeBox::TYPE);
        assert!(!decoded.is_unknown_box());

        // children() のテスト
        assert_eq!(decoded.children().count(), 0);
    }

    /// RootBox::Mdat の encode/decode roundtrip
    #[test]
    fn root_box_mdat_roundtrip() {
        let mdat = MdatBox {
            payload: vec![1, 2, 3, 4, 5],
        };
        let root = RootBox::Mdat(mdat);

        let encoded = root.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, size) = RootBox::decode(&encoded)
            .expect("直前にエンコードした有効な RootBox は必ずデコードできる");

        assert_eq!(size, encoded.len());
        assert!(matches!(decoded, RootBox::Mdat(_)));
        assert_eq!(decoded.box_type(), MdatBox::TYPE);
        assert!(!decoded.is_unknown_box());
    }

    /// RootBox::Unknown の encode/decode roundtrip
    #[test]
    fn root_box_unknown_roundtrip() {
        let unknown = UnknownBox {
            box_type: BoxType::Normal(*b"test"),
            box_size: BoxSize::with_payload_size(BoxType::Normal(*b"test"), 10)
                .expect("テスト用のペイロード長は総サイズが u64 に収まる"),
            payload: vec![0u8; 10],
        };
        let root = RootBox::Unknown(unknown);

        let encoded = root.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, size) = RootBox::decode(&encoded)
            .expect("直前にエンコードした有効な RootBox は必ずデコードできる");

        assert_eq!(size, encoded.len());
        assert!(matches!(decoded, RootBox::Unknown(_)));
        assert_eq!(decoded.box_type(), BoxType::Normal(*b"test"));
        assert!(decoded.is_unknown_box());
    }

    /// Brand の Debug 実装テスト: 有効な UTF-8
    #[test]
    fn brand_debug_valid_utf8() {
        let brand = Brand::new(*b"isom");
        let debug_str = format!("{brand:?}");
        assert!(debug_str.contains("isom"));
    }

    /// Brand の Debug 実装テスト: 無効な UTF-8
    #[test]
    fn brand_debug_invalid_utf8() {
        let brand = Brand::new([0xFF, 0xFE, 0x00, 0x01]);
        let debug_str = format!("{brand:?}");
        // 無効な UTF-8 の場合はバイト配列として表示される
        assert!(debug_str.contains("Brand"));
    }

    /// Brand の各定数のテスト
    #[test]
    fn brand_constants() {
        assert_eq!(Brand::ISOM.get(), *b"isom");
        assert_eq!(Brand::AVC1.get(), *b"avc1");
        assert_eq!(Brand::ISO2.get(), *b"iso2");
        assert_eq!(Brand::MP71.get(), *b"mp71");
        assert_eq!(Brand::ISO3.get(), *b"iso3");
        assert_eq!(Brand::ISO4.get(), *b"iso4");
        assert_eq!(Brand::ISO5.get(), *b"iso5");
        assert_eq!(Brand::ISO6.get(), *b"iso6");
        assert_eq!(Brand::ISO7.get(), *b"iso7");
        assert_eq!(Brand::ISO8.get(), *b"iso8");
        assert_eq!(Brand::ISO9.get(), *b"iso9");
        assert_eq!(Brand::ISOA.get(), *b"isoa");
        assert_eq!(Brand::ISOB.get(), *b"isob");
        assert_eq!(Brand::RELO.get(), *b"relo");
        assert_eq!(Brand::MP41.get(), *b"mp41");
        assert_eq!(Brand::CMFC.get(), *b"cmfc");
        assert_eq!(Brand::CMFS.get(), *b"cmfs");
        assert_eq!(Brand::AV01.get(), *b"av01");
    }

    /// Brand の encode/decode roundtrip
    #[test]
    fn brand_roundtrip() {
        let brand = Brand::new(*b"test");
        let encoded = brand.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, size) =
            Brand::decode(&encoded).expect("直前にエンコードした有効な Brand は必ずデコードできる");

        assert_eq!(size, 4);
        assert_eq!(decoded.get(), *b"test");
    }
}

// ===== FreeBox / MdatBox / UnknownBox の境界値テスト =====

mod additional_boxes_boundary_tests {
    use shiguredo_mp4::{
        BoxSize, BoxType, Decode, Encode,
        boxes::{FreeBox, MdatBox, UnknownBox},
    };

    /// UnknownBox: 空のペイロード
    #[test]
    fn unknown_box_empty_payload() {
        let unknown = UnknownBox {
            box_type: BoxType::Normal(*b"test"),
            box_size: BoxSize::with_payload_size(BoxType::Normal(*b"test"), 0)
                .expect("テスト用のペイロード長は総サイズが u64 に収まる"),
            payload: vec![],
        };
        let encoded = unknown
            .encode_to_vec()
            .expect("Vec への書き込みは失敗しない");
        let (decoded, _) = UnknownBox::decode(&encoded)
            .expect("直前にエンコードした有効な UnknownBox は必ずデコードできる");
        assert!(decoded.payload.is_empty());
    }

    /// FreeBox: 空のペイロード
    #[test]
    fn free_box_empty_payload() {
        let free = FreeBox { payload: vec![] };
        let encoded = free.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = FreeBox::decode(&encoded)
            .expect("直前にエンコードした有効な FreeBox は必ずデコードできる");
        assert!(decoded.payload.is_empty());
    }

    /// MdatBox: 空のペイロード
    #[test]
    fn mdat_box_empty_payload() {
        let mdat = MdatBox { payload: vec![] };
        let encoded = mdat.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = MdatBox::decode(&encoded)
            .expect("直前にエンコードした有効な MdatBox は必ずデコードできる");
        assert!(decoded.payload.is_empty());
    }
}

/// `boxes::validate_box` と `boxes::validate_top_level_boxes` のテスト
mod box_validation {
    use core::num::NonZeroU32;

    use shiguredo_mp4::{
        BoxSize, Encode, ErrorKind, FullBoxFlags, Mp4FileTime,
        boxes::{
            Brand, FreeBox, FtypBox, MdatBox, MfhdBox, MoofBox, MoovBox, MvhdBox, PrftBox, SaizBox,
            SidxBox, SidxReference, SsixBox, SsixRange, SsixSubsegment, StypBox, TfhdBox, TrafBox,
            UnknownBox, validate_box, validate_top_level_boxes,
        },
    };

    /// 型付き box をエンコードしてバイト列にする
    fn encode_box<B: Encode>(box_: &B) -> Vec<u8> {
        box_.encode_to_vec().expect("Vec への書き込みは失敗しない")
    }

    /// 標準ヘッダーだけを持つ任意種別の box バイト列を作る
    fn raw_box(box_type: [u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = u32::try_from(8 + payload.len()).expect("テスト用の box サイズは u32 に収まる");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&size.to_be_bytes());
        bytes.extend_from_slice(&box_type);
        bytes.extend_from_slice(payload);
        bytes
    }

    /// 32 bit size の uuid box バイト列を作る
    fn uuid_box(usertype: [u8; 16], payload: &[u8]) -> Vec<u8> {
        let size = u32::try_from(24 + payload.len()).expect("テスト用の box サイズは u32 に収まる");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&size.to_be_bytes());
        bytes.extend_from_slice(b"uuid");
        bytes.extend_from_slice(&usertype);
        bytes.extend_from_slice(payload);
        bytes
    }

    /// 最小限の `TfhdBox`
    fn minimal_tfhd() -> TfhdBox {
        TfhdBox {
            track_id: 1,
            base_data_offset: None,
            sample_description_index: None,
            default_sample_duration: None,
            default_sample_size: None,
            default_sample_flags: None,
            duration_is_empty: false,
            default_base_is_moof: true,
        }
    }

    /// `unknown_boxes` を指定した最小限の `MoofBox`
    fn minimal_moof(unknown_boxes: Vec<UnknownBox>) -> MoofBox {
        MoofBox {
            mfhd_box: MfhdBox { sequence_number: 1 },
            traf_boxes: vec![TrafBox {
                tfhd_box: minimal_tfhd(),
                tfdt_box: None,
                trun_boxes: vec![],
                unknown_boxes,
            }],
            unknown_boxes: vec![],
        }
    }

    /// 最小限の `MoovBox`
    fn minimal_moov() -> MoovBox {
        MoovBox {
            mvhd_box: MvhdBox {
                creation_time: Mp4FileTime::from_secs(0),
                modification_time: Mp4FileTime::from_secs(0),
                timescale: NonZeroU32::new(1).expect("テスト用のタイムスケールは 1"),
                duration: 0,
                rate: MvhdBox::DEFAULT_RATE,
                volume: MvhdBox::DEFAULT_VOLUME,
                matrix: MvhdBox::DEFAULT_MATRIX,
                next_track_id: 1,
            },
            trak_boxes: vec![],
            mvex_box: None,
            pssh_boxes: vec![],
            unknown_boxes: vec![],
        }
    }

    /// 正常なトップレベル box 群
    fn valid_boxes() -> Vec<Vec<u8>> {
        vec![
            encode_box(&FtypBox {
                major_brand: Brand::ISOM,
                minor_version: 0,
                compatible_brands: vec![Brand::ISOM],
            }),
            encode_box(&StypBox {
                major_brand: Brand::new(*b"msdh"),
                minor_version: 0,
                compatible_brands: vec![Brand::new(*b"msdh")],
            }),
            encode_box(&SidxBox {
                reference_id: 1,
                timescale: 1000,
                earliest_presentation_time: 0,
                first_offset: 0,
                references: vec![SidxReference {
                    reference_type: false,
                    referenced_size: 1,
                    subsegment_duration: 1,
                    starts_with_sap: true,
                    sap_type: 1,
                    sap_delta_time: 0,
                }],
            }),
            encode_box(&PrftBox {
                version: 0,
                flags: FullBoxFlags::new(0),
                reference_track_id: 1,
                ntp_timestamp: 2,
                media_time: 3,
            }),
            encode_box(&SsixBox {
                subsegments: vec![SsixSubsegment {
                    ranges: vec![
                        SsixRange {
                            level: 1,
                            range_size: 1,
                        },
                        SsixRange {
                            level: 2,
                            range_size: 2,
                        },
                    ],
                }],
            }),
            encode_box(&FreeBox {
                payload: vec![0xAA, 0xBB],
            }),
            raw_box(*b"skip", &[1, 2, 3, 4]),
            uuid_box([0x11; 16], &[1, 2, 3, 4]),
            encode_box(&minimal_moov()),
            encode_box(&minimal_moof(vec![])),
            encode_box(&MdatBox {
                payload: vec![1, 2, 3, 4],
            }),
            raw_box(*b"zzzz", &[5, 6, 7, 8]),
        ]
    }

    /// 正常なトップレベル box は単体でも列でも検証できること
    #[test]
    fn valid_boxes_are_accepted() {
        let boxes = valid_boxes();
        for box_bytes in &boxes {
            validate_box(box_bytes).expect("正常な box は検証に成功する");
        }
        validate_top_level_boxes(&[]).expect("空の box 列は検証に成功する");
        let sequence: Vec<u8> = boxes.into_iter().flatten().collect();
        validate_top_level_boxes(&sequence).expect("正常なトップレベル box 列は検証に成功する");
    }

    /// 最終 box の 32 ビット size が 0 の入力をトップレベルとして受理すること
    #[test]
    fn top_level_size_zero_box_is_accepted() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0u32.to_be_bytes());
        bytes.extend_from_slice(b"free");
        validate_box(&bytes).expect("トップレベルの size=0 box は検証に成功する");
        validate_top_level_boxes(&bytes).expect("トップレベルの size=0 box は検証に成功する");
    }

    /// 既知 box の壊れた構造を単体検証で拒否すること
    #[test]
    fn malformed_known_box_is_rejected() {
        // compatible_brands が 4 バイトの倍数でない styp
        let mut malformed_styp = Vec::new();
        malformed_styp.extend_from_slice(&19u32.to_be_bytes());
        malformed_styp.extend_from_slice(b"styp");
        malformed_styp.extend_from_slice(b"msdh");
        malformed_styp.extend_from_slice(&0u32.to_be_bytes());
        malformed_styp.extend_from_slice(b"msx");
        validate_box(&malformed_styp)
            .expect_err("compatible_brands に端数がある styp はエラーになる");
    }

    /// ペイロードが欠けた既知のトップレベル box を単体検証で拒否すること
    #[test]
    fn malformed_top_level_known_boxes_are_rejected() {
        for box_type in [
            *b"ftyp", *b"styp", *b"sidx", *b"ssix", *b"prft", *b"moov", *b"moof",
        ] {
            let bytes = raw_box(box_type, &[]);
            validate_box(&bytes).expect_err("必要なフィールドが欠けた既知 box はエラーになる");
        }
    }

    /// box の宣言サイズの後ろに余分なバイトがある入力を拒否すること
    #[test]
    fn trailing_bytes_after_box_are_rejected() {
        let mut bytes = encode_box(&FreeBox {
            payload: vec![1, 2],
        });
        bytes.push(0);
        validate_box(&bytes).expect_err("宣言サイズの後ろに余分なバイトがある box はエラーになる");
        validate_top_level_boxes(&bytes).expect_err("末尾に端数がある box 列はエラーになる");
    }

    /// 未知の box type と未知の FullBox version はエラーにせず読み飛ばすこと
    #[test]
    fn unknown_type_and_version_are_skipped() {
        let unknown = raw_box(*b"zzzz", &[1, 2, 3, 4]);
        validate_box(&unknown).expect("未知の box type は検証に失敗しない");

        // prft と sidx を、未対応 version を宣言する最小の box に差し替える。
        // ペイロードが空でも、未知の FullBox version は構造を解釈せず読み飛ばされる。
        for box_type in [*b"prft", *b"sidx"] {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&12u32.to_be_bytes());
            bytes.extend_from_slice(&box_type);
            bytes.extend_from_slice(&[2, 0, 0, 0]);
            validate_box(&bytes).expect("未知の FullBox version は検証に失敗しない");
        }
    }

    /// `moof` / `traf` の `UnknownBox` に残った既知の子 box の壊れた構造を拒否すること
    #[test]
    fn malformed_known_child_box_in_traf_is_rejected() {
        // saiz は FullBox ヘッダーだけを置いた切り詰められた入力
        let malformed_saiz = UnknownBox {
            box_type: SaizBox::TYPE,
            box_size: BoxSize::with_payload_size(SaizBox::TYPE, 4)
                .expect("テスト用の saiz サイズは u32 に収まる"),
            payload: vec![0; 4],
        };
        let moof = minimal_moof(vec![malformed_saiz]);
        let moof_bytes = encode_box(&moof);
        validate_box(&moof_bytes)
            .expect_err("traf の UnknownBox に残った壊れた既知子 box はエラーになる");
    }

    /// `traf` の `UnknownBox` に残った未対応 version の既知子 box をエラーにしないこと
    #[test]
    fn unknown_version_child_box_in_traf_is_skipped() {
        let unknown_version_tfhd = UnknownBox {
            box_type: TfhdBox::TYPE,
            box_size: BoxSize::with_payload_size(TfhdBox::TYPE, 4)
                .expect("テスト用の tfhd サイズは u32 に収まる"),
            payload: vec![1, 0, 0, 0],
        };
        let moof = minimal_moof(vec![unknown_version_tfhd]);
        let moof_bytes = encode_box(&moof);
        validate_box(&moof_bytes)
            .expect("traf の UnknownBox に残った未対応 version の子 box は読み飛ばす");
    }

    /// `moof` / `traf` の型付き子 box でも未対応 version のものは読み飛ばすこと
    #[test]
    fn unsupported_version_typed_child_box_is_skipped() {
        let tfhd = encode_box(&minimal_tfhd());
        // size 12、version 2 の trun。sample_count を持たないが、未対応 version なので
        // 構造を解釈せず読み飛ばされる。
        let unsupported_trun = raw_box(*b"trun", &[2, 0, 0, 0]);
        let traf_payload = [tfhd.as_slice(), unsupported_trun.as_slice()].concat();
        let traf = raw_box(*b"traf", &traf_payload);
        let mfhd = encode_box(&MfhdBox { sequence_number: 1 });
        let moof_payload = [mfhd.as_slice(), traf.as_slice()].concat();
        let moof = raw_box(*b"moof", &moof_payload);
        validate_box(&moof).expect("traf の型付き子 box の未対応 version はエラーにせず読み飛ばす");
    }

    /// コンテナ内の size=0 子 box を拒否すること
    #[test]
    fn size_zero_child_box_is_rejected() {
        let tfhd = encode_box(&minimal_tfhd());
        let mut traf_payload = tfhd;
        // size=0 の free 子 box
        traf_payload.extend_from_slice(&[0, 0, 0, 0]);
        traf_payload.extend_from_slice(b"free");
        let traf = raw_box(*b"traf", &traf_payload);
        let mfhd = encode_box(&MfhdBox { sequence_number: 1 });
        let moof_payload = [mfhd.as_slice(), traf.as_slice()].concat();
        let moof = raw_box(*b"moof", &moof_payload);
        validate_box(&moof).expect_err("トップレベル以外の size=0 box は検証でエラーになる");
    }

    /// 必須の `mfhd` / `tfhd` が未対応 version の場合はエラーになること
    #[test]
    fn unsupported_required_box_version_is_rejected() {
        // traf 内の tfhd が version 2
        let tfhd_v2 = raw_box(*b"tfhd", &[2, 0, 0, 0]);
        let traf = raw_box(*b"traf", &tfhd_v2);
        validate_box(&traf).expect_err("未対応 version の tfhd だけでは必須 box を満たさない");

        // moof 内の mfhd が version 2。traf 自体は正常。
        let mfhd_v2 = raw_box(*b"mfhd", &[2, 0, 0, 0]);
        let tfhd = encode_box(&minimal_tfhd());
        let traf = raw_box(*b"traf", &tfhd);
        let moof_payload = [mfhd_v2.as_slice(), traf.as_slice()].concat();
        let moof = raw_box(*b"moof", &moof_payload);
        validate_box(&moof).expect_err("未対応 version の mfhd だけでは必須 box を満たさない");
    }

    /// `senc` はトラック文脈が必要なため、単体検証の対象外であること
    #[test]
    fn senc_box_is_not_validated_without_track_context() {
        // FullBox ヘッダーだけの senc。単体では per-sample IV size が決まらないため、
        // 検証 API は内部構造を解釈しない。
        let senc = raw_box(*b"senc", &[0, 0, 0, 0]);
        validate_box(&senc).expect("senc はトラック文脈なしでは内部構造を検証しない対象である");
    }

    /// `traf` の子として置かれた `senc` も単体検証の対象外であること
    #[test]
    fn senc_child_box_in_traf_is_not_validated_without_track_context() {
        let tfhd = encode_box(&minimal_tfhd());
        let senc = raw_box(*b"senc", &[0, 0, 0, 0]);
        let traf_payload = [tfhd.as_slice(), senc.as_slice()].concat();
        let traf = raw_box(*b"traf", &traf_payload);
        validate_box(&traf)
            .expect("traf の子の senc はトラック文脈なしでは内部構造を検証しない対象である");
    }

    /// 深く入れ子にした既知 box を再帰検証の上限で拒否すること
    #[test]
    fn deeply_nested_unknown_boxes_are_rejected() {
        let mut bytes = encode_box(&minimal_moov());
        for _ in 0..18 {
            let unknown_moov = UnknownBox {
                box_type: MoovBox::TYPE,
                box_size: BoxSize::with_payload_size(
                    MoovBox::TYPE,
                    u64::try_from(bytes.len() - 8).expect("テスト用の moov サイズは u64 に収まる"),
                )
                .expect("テスト用の moov サイズは u32 に収まる"),
                payload: bytes
                    .get(8..)
                    .expect("先頭の moov ヘッダーは 8 バイト")
                    .to_vec(),
            };
            let mut outer = minimal_moov();
            outer.unknown_boxes.push(unknown_moov);
            bytes = encode_box(&outer);
        }
        validate_box(&bytes).expect_err("再帰の深さが上限を超える入れ子はエラーになる");
    }

    /// version 1 の `seig` 以外の `sgpd` が保持するエントリー数が上限を超える場合、
    /// `validate_box` も InvalidData として検出すること
    #[test]
    fn sgpd_unknown_entries_over_limit_is_rejected() {
        // 上限内の sgpd は validate_box で受理される
        // version 1、flags 0、grouping_type は 'roll'、default_length 0、
        // entry_count 1、description_length 0
        let mut payload = vec![0x01, 0x00, 0x00, 0x00];
        payload.extend_from_slice(b"roll");
        payload.extend_from_slice(&0u32.to_be_bytes());
        payload.extend_from_slice(&1u32.to_be_bytes());
        payload.extend_from_slice(&0u32.to_be_bytes());
        let bytes = raw_box(*b"sgpd", &payload);
        validate_box(&bytes).expect("上限内の sgpd は validate_box で受理されるはず");

        // version 1、flags 0、grouping_type は 'roll'、default_length 0、entry_count 65536。
        // 件数欄の直後で終わる入力でも、切り詰めより先に件数超過を検出する
        let mut payload = vec![0x01, 0x00, 0x00, 0x00];
        payload.extend_from_slice(b"roll");
        payload.extend_from_slice(&0u32.to_be_bytes());
        payload.extend_from_slice(&65_536u32.to_be_bytes());
        let bytes = raw_box(*b"sgpd", &payload);
        let error =
            validate_box(&bytes).expect_err("上限を超える sgpd は validate_box で拒否されるはず");
        assert_eq!(
            error.kind,
            ErrorKind::InvalidData,
            "validate_box の sgpd のエラー種別が InvalidData ではない: {}",
            error.reason
        );
        assert!(
            error.reason.contains("exceeds limit"),
            "validate_box の sgpd のエラー理由が件数超過と分かるはず: {}",
            error.reason
        );
    }
}
