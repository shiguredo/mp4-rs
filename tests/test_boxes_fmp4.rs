//! `src/boxes_fmp4.rs` の意図的なエラーパスに関する回帰テスト
//!
//! 正常系のラウンドトリップは `pbt/tests/prop_fmp4_boxes.rs` が担う。
//! 本ファイルは PBT で安定して狙いにくい境界・不整合入力のエラーパスを固定する。

/// ペイロードのバイト列（子ボックス列など）を連結し、通常ヘッダー（32 ビットの size と種別）で包む
fn wrap_box(box_type: &[u8; 4], children: &[&[u8]]) -> Vec<u8> {
    let payload_len: usize = children.iter().map(|c| c.len()).sum();
    let size = u32::try_from(8 + payload_len).expect("テスト用のボックスは u32 に収まる大きさ");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&size.to_be_bytes());
    bytes.extend_from_slice(box_type);
    for child in children {
        bytes.extend_from_slice(child);
    }
    bytes
}

/// `StypBox` の既知バイト列と意図的なエラーパスに関するテスト
///
/// ISO/IEC 14496-12:2022 8.16.2 は `styp` の構文を `ftyp` と同じ
/// major_brand (4 バイト) + minor_version (4 バイト) + compatible_brands の列と定めている。
/// 本モジュールは、その構文どおりのバイト列になることと、
/// 種別違い・compatible_brands の端数という 2 つの不整合入力を拒否することを固定する。
mod styp_box {
    use shiguredo_mp4::{
        BaseBox, BoxType, Decode, Encode, ErrorKind,
        boxes::{Brand, StypBox},
    };

    /// `StypBox` のエンコード結果が既知のバイト列になり、そのバイト列をデコードし直すと元の値に戻ること
    #[test]
    fn styp_box_known_bytes() {
        let styp = StypBox {
            major_brand: Brand::ISO6,
            minor_version: 0,
            compatible_brands: vec![Brand::ISO6, Brand::new(*b"cmff")],
        };
        let encoded = styp.encode_to_vec().expect("Vec への書き込みは失敗しない");

        let mut expected = Vec::new();
        // size = 8 (ヘッダー) + 4 (major_brand) + 4 (minor_version) + 4 * 2 (compatible_brands)
        expected.extend_from_slice(&24u32.to_be_bytes());
        expected.extend_from_slice(b"styp");
        expected.extend_from_slice(b"iso6");
        expected.extend_from_slice(&0u32.to_be_bytes());
        expected.extend_from_slice(b"iso6");
        expected.extend_from_slice(b"cmff");
        assert_eq!(
            encoded, expected,
            "StypBox のエンコード結果が既知のバイト列と一致しない"
        );

        let (decoded, size) = StypBox::decode(&encoded)
            .expect("直前にエンコードした有効な StypBox は必ずデコードできる");
        assert_eq!(
            size,
            encoded.len(),
            "decode の消費バイト数がエンコード結果の長さと一致しない"
        );
        assert_eq!(
            decoded, styp,
            "デコードした StypBox がエンコード前の値と一致しない"
        );
        assert_eq!(
            decoded.box_type(),
            BoxType::Normal(*b"styp"),
            "StypBox の box 種別が styp でない"
        );
    }

    /// ボックス種別が `styp` でない入力を `InvalidData` で拒否すること
    ///
    /// `styp` と `ftyp` は構文が同じなので、種別だけを `ftyp` にした入力を渡す。
    #[test]
    fn styp_box_rejects_other_box_type() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&16u32.to_be_bytes());
        buf.extend_from_slice(b"ftyp");
        buf.extend_from_slice(b"iso6");
        buf.extend_from_slice(&0u32.to_be_bytes());

        let err = StypBox::decode(&buf).expect_err("box 種別が styp でない入力は拒否される");
        assert_eq!(
            err.kind,
            ErrorKind::InvalidData,
            "box 種別違いのエラー種別が InvalidData でない: {:?}",
            err.kind
        );
        assert_eq!(
            err.box_type,
            Some(StypBox::TYPE),
            "エラーに StypBox の box 種別が設定されていない"
        );
    }

    /// `compatible_brands` のバイト数が 4 の倍数でない入力を `InvalidData` で拒否すること
    ///
    /// `Brand` は 4 バイトなので、端数がある入力をブランドの列として解釈できない。
    #[test]
    fn styp_box_rejects_partial_compatible_brand() {
        let mut buf = Vec::new();
        // size = 8 (ヘッダー) + 4 (major_brand) + 4 (minor_version) + 3 (端数)
        buf.extend_from_slice(&19u32.to_be_bytes());
        buf.extend_from_slice(b"styp");
        buf.extend_from_slice(b"iso6");
        buf.extend_from_slice(&0u32.to_be_bytes());
        buf.extend_from_slice(b"iso");

        let err =
            StypBox::decode(&buf).expect_err("compatible_brands に端数がある入力は拒否される");
        assert_eq!(
            err.kind,
            ErrorKind::InvalidData,
            "端数のエラー種別が InvalidData でない: {:?}",
            err.kind
        );
        assert!(
            err.reason.contains("multiple of 4"),
            "エラー理由に 4 の倍数でないことが含まれない: {}",
            err.reason
        );
    }
}

/// `TfraBox::encode` のバッファ境界検査に関する回帰テスト
///
/// `encode_variable_uint`（`src/boxes_fmp4.rs` 内の private 関数）は
/// `byte_count` 1〜3 のとき `buf.len()` を検査せず `buf[i]` へ直接代入していたため、
/// 短いバッファで `TfraBox::encode` を呼ぶとインデックス範囲外パニックに至っていた。
/// 本テストは、修正後に `ErrorKind::InsufficientBuffer` エラーが正しく返ることを、
/// 3 呼び出し位置（`traf_number` / `trun_number` / `sample_number`）× `byte_count`
/// 1〜3 の全 9 通りと、`byte_count = 4` を 1 ケース加えた計 10 ケースで検証する。
mod encode_variable_uint_insufficient_buffer {
    use shiguredo_mp4::{
        Encode, ErrorKind,
        boxes::{TfraBox, TfraEntry},
    };

    /// `TfraBox::encode` の書き出しで、1 エントリ・version=0 の場合に
    /// 「最初の可変長整数（`traf_number`）の直前」までに書かれるバイト数
    ///
    /// 内訳:
    /// - `BoxHeader` (`VARIABLE_SIZE` → U32(0) で 4 バイト) + `BoxType::Normal` (4 バイト) = 8
    /// - `FullBoxHeader` (version + flags で 4 バイト)
    /// - `track_id` (4 バイト)
    /// - lengths フィールド (4 バイト)
    /// - `number_of_entry` (4 バイト)
    /// - version=0 の 1 エントリ分の `time` (4 バイト) + `moof_offset` (4 バイト) = 8
    const OFFSET_BEFORE_FIRST_VARIABLE_UINT: usize = 8 + 4 + 4 + 4 + 4 + 8;

    /// 1 エントリ・version=0 の `TfraBox` を組み立てる
    fn make_single_entry_tfra(
        length_size_of_traf_num: u8,
        length_size_of_trun_num: u8,
        length_size_of_sample_num: u8,
    ) -> TfraBox {
        TfraBox {
            version: 0,
            track_id: 1,
            length_size_of_traf_num,
            length_size_of_trun_num,
            length_size_of_sample_num,
            entries: vec![TfraEntry {
                time: 0,
                moof_offset: 0,
                traf_number: 1,
                trun_number: 1,
                sample_number: 1,
            }],
        }
    }

    /// 与えられた長さのバッファで `TfraBox::encode` を呼び、
    /// `ErrorKind::InsufficientBuffer` が返ることを確認する
    #[track_caller]
    fn assert_insufficient_buffer_err(tfra: &TfraBox, buf_len: usize, ctx: &str) {
        let mut buf = vec![0u8; buf_len];
        let err = tfra.encode(&mut buf).expect_err(&format!(
            "バッファ長 {buf_len} は不足しているはずが Ok が返った: {ctx}"
        ));
        assert_eq!(
            err.kind,
            ErrorKind::InsufficientBuffer,
            "エラー種別が `InsufficientBuffer` ではない: {ctx} (実際は {:?})",
            err.kind,
        );
    }

    /// `traf_number` の書き込みで、`byte_count` 1〜3 のそれぞれについて
    /// 残バイトが `byte_count - 1` になるバッファで `InsufficientBuffer` が返ること
    #[test]
    fn traf_number_insufficient_buffer() {
        for length_size in 0u8..=2 {
            let byte_count = (length_size as usize) + 1;
            let tfra = make_single_entry_tfra(length_size, 0, 0);
            // `traf_number` 書き込み直前のオフセット + (byte_count - 1) で残バイトを byte_count 未満にする
            let buf_len = OFFSET_BEFORE_FIRST_VARIABLE_UINT + byte_count - 1;
            assert_insufficient_buffer_err(
                &tfra,
                buf_len,
                &format!("traf_number: length_size={length_size} byte_count={byte_count}"),
            );
        }
    }

    /// `trun_number` の書き込みで、`byte_count` 1〜3 のそれぞれについて
    /// 残バイトが `byte_count - 1` になるバッファで `InsufficientBuffer` が返ること
    ///
    /// `traf_number` は成功する必要があるので、`length_size_of_traf_num` を 0 に固定して
    /// `traf_number` に 1 バイトを消費させ、その直後の `trun_number` を狙う
    #[test]
    fn trun_number_insufficient_buffer() {
        let length_size_traf: u8 = 0;
        let byte_count_traf: usize = (length_size_traf as usize) + 1;
        for length_size in 0u8..=2 {
            let byte_count = (length_size as usize) + 1;
            let tfra = make_single_entry_tfra(length_size_traf, length_size, 0);
            let buf_len = OFFSET_BEFORE_FIRST_VARIABLE_UINT + byte_count_traf + byte_count - 1;
            assert_insufficient_buffer_err(
                &tfra,
                buf_len,
                &format!("trun_number: length_size={length_size} byte_count={byte_count}"),
            );
        }
    }

    /// `sample_number` の書き込みで、`byte_count` 1〜3 のそれぞれについて
    /// 残バイトが `byte_count - 1` になるバッファで `InsufficientBuffer` が返ること
    ///
    /// `traf_number` と `trun_number` は成功する必要があるので、両方の `length_size` を 0 に
    /// 固定して各 1 バイトを消費させ、その直後の `sample_number` を狙う
    #[test]
    fn sample_number_insufficient_buffer() {
        let length_size_traf: u8 = 0;
        let length_size_trun: u8 = 0;
        let byte_count_traf: usize = (length_size_traf as usize) + 1;
        let byte_count_trun: usize = (length_size_trun as usize) + 1;
        for length_size in 0u8..=2 {
            let byte_count = (length_size as usize) + 1;
            let tfra = make_single_entry_tfra(length_size_traf, length_size_trun, length_size);
            let buf_len =
                OFFSET_BEFORE_FIRST_VARIABLE_UINT + byte_count_traf + byte_count_trun + byte_count
                    - 1;
            assert_insufficient_buffer_err(
                &tfra,
                buf_len,
                &format!("sample_number: length_size={length_size} byte_count={byte_count}"),
            );
        }
    }

    /// `byte_count = 4` のサニティチェック
    ///
    /// 境界検査追加の対象は `byte_count` 1〜3 の 3 アームだが、
    /// `encode_variable_uint` 全体の外形的な回帰として `byte_count = 4` でも
    /// `InsufficientBuffer` が返ることを同じテストファイル内で押さえておく
    /// （`byte_count = 4` の書き込みは `value.encode(buf)` に委譲され、
    /// そこでも `check_buffer_size` が走るが、修正後は関数冒頭の検査が先に発火する）
    #[test]
    fn byte_count_four_sanity_insufficient_buffer() {
        let length_size_traf: u8 = 3; // byte_count = 4
        let tfra = make_single_entry_tfra(length_size_traf, 0, 0);
        // `traf_number` 書き込み直前で残 3 バイトにする（byte_count = 4 未満）
        let buf_len = OFFSET_BEFORE_FIRST_VARIABLE_UINT + 3;
        assert_insufficient_buffer_err(
            &tfra,
            buf_len,
            "byte_count=4 の traf_number 直前で残 3 バイト",
        );
    }
}

/// `TfraBox` の番号フィールドが、宣言した幅に収まらない場合に切り詰めずにエラーになること
///
/// ISO/IEC 14496-12:2022 の 8.8.10.2 では、`traf_number` / `trun_number` /
/// `sample_number`（仕様上の `sample_delta`）の幅は `(length_size_of_* + 1)` バイトである。
/// 1〜4 バイト幅の上限値成功とラウンドトリップ、1〜3 バイト幅の上限超過を固定する。
mod tfra_variable_uint_width {
    use shiguredo_mp4::{
        Decode, Encode, ErrorKind,
        boxes::{TfraBox, TfraEntry},
    };

    /// 幅を検証する対象の番号フィールド
    #[derive(Debug, Clone, Copy)]
    enum Field {
        Traf,
        Trun,
        Sample,
    }

    /// 検証する 3 フィールド
    const FIELDS: [Field; 3] = [Field::Traf, Field::Trun, Field::Sample];

    /// エラー理由に含まれるフィールド名を返す
    fn field_name(field: Field) -> &'static str {
        match field {
            Field::Traf => "traf_number",
            Field::Trun => "trun_number",
            Field::Sample => "sample_number",
        }
    }

    /// `length_size_of_*` に対応する上限値を返す（本体の実装とは独立に固定する）
    fn max_for_length_size(length_size: u8) -> u32 {
        match length_size {
            0 => 0xFF,
            1 => 0xFFFF,
            2 => 0x00FF_FFFF,
            3 => u32::MAX,
            _ => panic!("length_size は 0..=3 の範囲"),
        }
    }

    /// 指定したフィールドと幅を持つ 1 エントリーの `TfraBox` を組み立てる
    fn make_tfra(field: Field, length_size: u8, value: u32) -> TfraBox {
        let (length_size_of_traf_num, length_size_of_trun_num, length_size_of_sample_num) =
            match field {
                Field::Traf => (length_size, 0, 0),
                Field::Trun => (0, length_size, 0),
                Field::Sample => (0, 0, length_size),
            };
        let (traf_number, trun_number, sample_number) = match field {
            Field::Traf => (value, 1, 1),
            Field::Trun => (1, value, 1),
            Field::Sample => (1, 1, value),
        };
        TfraBox {
            version: 0,
            track_id: 1,
            length_size_of_traf_num,
            length_size_of_trun_num,
            length_size_of_sample_num,
            entries: vec![TfraEntry {
                time: 0,
                moof_offset: 0,
                traf_number,
                trun_number,
                sample_number,
            }],
        }
    }

    /// 指定したフィールドの値を返す
    fn field_value(tfra: &TfraBox, field: Field) -> u32 {
        let entry = &tfra.entries[0];
        match field {
            Field::Traf => entry.traf_number,
            Field::Trun => entry.trun_number,
            Field::Sample => entry.sample_number,
        }
    }

    /// 1〜4 バイト幅の上限値が成功し、1〜3 バイト幅の上限超過が `InvalidInput` になること
    #[test]
    fn tfra_numbers_must_fit_the_declared_width() {
        for field in FIELDS {
            for length_size in 0u8..=3 {
                let max = max_for_length_size(length_size);
                let tfra = make_tfra(field, length_size, max);
                let encoded = tfra
                    .encode_to_vec()
                    .expect("上限値は宣言した幅に収まるため encode できる");
                let (decoded, size) =
                    TfraBox::decode(&encoded).expect("直前に encode した TfraBox を decode できる");
                assert_eq!(size, encoded.len(), "decode の消費バイト数が一致しない");
                assert_eq!(
                    field_value(&decoded, field),
                    max,
                    "{} の上限値がラウンドトリップしない",
                    field_name(field)
                );

                if length_size == 3 {
                    continue;
                }
                let too_big = max + 1;
                let tfra = make_tfra(field, length_size, too_big);
                let error = tfra
                    .encode_to_vec()
                    .expect_err("幅を超える番号を切り詰めて encode してしまった");
                assert_eq!(
                    error.kind,
                    ErrorKind::InvalidInput,
                    "{} の幅超過のエラー種別が InvalidInput ではない (reason={})",
                    field_name(field),
                    error.reason
                );
                assert!(
                    error.reason.contains(field_name(field))
                        && error.reason.contains("entry 0")
                        && error.reason.contains(&format!("={too_big}"))
                        && error
                            .reason
                            .contains(&format!("{}-byte width", length_size + 1)),
                    "幅超過の理由にフィールド名、index、値、幅が含まれない (reason={})",
                    error.reason
                );

                // 検証はヘッダを書く前に行うため、空のバッファでも InsufficientBuffer にならない
                let mut empty = [];
                let error = tfra
                    .encode(&mut empty)
                    .expect_err("空バッファへの encode が成功してしまった");
                assert_eq!(
                    error.kind,
                    ErrorKind::InvalidInput,
                    "空バッファでの幅超過のエラー種別が InvalidInput ではない (reason={})",
                    error.reason
                );
            }
        }
    }

    /// 2 件目のエントリーが幅を超える場合も、その index を含む `InvalidInput` になること
    #[test]
    fn tfra_number_error_reports_entry_index() {
        let tfra = TfraBox {
            version: 0,
            track_id: 1,
            length_size_of_traf_num: 0,
            length_size_of_trun_num: 0,
            length_size_of_sample_num: 0,
            entries: vec![
                TfraEntry {
                    time: 0,
                    moof_offset: 0,
                    traf_number: 1,
                    trun_number: 1,
                    sample_number: 1,
                },
                TfraEntry {
                    time: 0,
                    moof_offset: 0,
                    traf_number: 256,
                    trun_number: 1,
                    sample_number: 1,
                },
            ],
        };
        let error = tfra
            .encode_to_vec()
            .expect_err("2 件目の traf_number が 1 バイト幅を超えるのに成功した");
        assert_eq!(
            error.kind,
            ErrorKind::InvalidInput,
            "2 件目の幅超過のエラー種別が InvalidInput ではない (reason={})",
            error.reason
        );
        assert!(
            error.reason.contains("entry 1")
                && error.reason.contains("traf_number")
                && error.reason.contains("=256")
                && error.reason.contains("1-byte width"),
            "2 件目の幅超過の理由に index、フィールド名、値、幅が含まれない (reason={})",
            error.reason
        );
    }
}

/// `TfraBox::encode` が 0..=3 の範囲外の長さフィールドを拒否することの回帰テスト
///
/// ISO/IEC 14496-12:2022 の 8.8.10.2 と 8.8.10.3 では、3 つの長さフィールドはそれぞれ 2 ビットで 0..=3 を取る。
/// 以前は、バッファの長さが足りる場合、範囲外の値を渡すと次のように振る舞っていた。
///
/// - エントリーがある場合は `InvalidData` を返していた。ただし、オーバーフロー検査が有効なビルドでの 255 では、
///   バイト数を求める `+ 1` が `u8` で溢れてパニックしていた
/// - エントリーがない場合はエラーにせず、下位 2 ビットに切り詰めて書き出していた
mod tfra_length_size_out_of_range {
    use shiguredo_mp4::{
        Encode, ErrorKind,
        boxes::{TfraBox, TfraEntry},
    };

    /// version、長さフィールド、エントリーの有無を指定した `TfraBox` を組み立てる（エントリーありの場合は 1 件）
    fn make_tfra(
        version: u8,
        length_size_of_traf_num: u8,
        length_size_of_trun_num: u8,
        length_size_of_sample_num: u8,
        with_entry: bool,
    ) -> TfraBox {
        let entries = if with_entry {
            vec![TfraEntry {
                time: 0,
                moof_offset: 0,
                traf_number: 1,
                trun_number: 1,
                sample_number: 1,
            }]
        } else {
            Vec::new()
        };
        TfraBox {
            version,
            track_id: 1,
            length_size_of_traf_num,
            length_size_of_trun_num,
            length_size_of_sample_num,
            entries,
        }
    }

    /// 長さフィールドを 1 つずつ、境界直後の 4 と `u8::MAX` にしてエンコードすると、
    /// version、エントリーの有無、バッファの長さにかかわらず `InvalidInput` になること
    #[test]
    fn length_size_out_of_range_is_invalid_input() {
        for value in [4, u8::MAX] {
            // 対象のフィールドだけを範囲外にし、残りは 0 にする
            for (name, (traf, trun, sample)) in [
                ("length_size_of_traf_num", (value, 0, 0)),
                ("length_size_of_trun_num", (0, value, 0)),
                ("length_size_of_sample_num", (0, 0, value)),
            ] {
                for version in [0, 1] {
                    for with_entry in [false, true] {
                        let tfra = make_tfra(version, traf, trun, sample, with_entry);
                        let ctx = format!(
                            "{name}={value} (version={version}, エントリーあり={with_entry})"
                        );

                        let err = tfra.encode_to_vec().expect_err(&format!(
                            "範囲外の長さフィールドなのに Ok が返った: {ctx}"
                        ));
                        assert_eq!(
                            err.kind,
                            ErrorKind::InvalidInput,
                            "エラー種別が `InvalidInput` ではない: {ctx} (reason={})",
                            err.reason
                        );
                        assert!(
                            err.reason.contains(name),
                            "理由文字列が対象のフィールド名を含まない: {ctx} (reason={})",
                            err.reason
                        );

                        // 検査がヘッダーの書き込みより前にあることを、空のバッファでも `InvalidInput` になることで確かめる
                        let err = tfra.encode(&mut []).expect_err(&format!(
                            "空のバッファに encode したのに Ok が返った: {ctx}"
                        ));
                        assert_eq!(
                            err.kind,
                            ErrorKind::InvalidInput,
                            "空のバッファでのエラー種別が `InvalidInput` ではない: {ctx} (reason={})",
                            err.reason
                        );
                    }
                }
            }
        }
    }
}

/// `tfdt` と `tfra` の未対応バージョン（0 と 1 以外）の扱いに関する回帰テスト
///
/// ISO/IEC 14496-12:2015 の 8.8.12.2 と 8.8.12.3 は `tfdt` のバージョン 0 と 1 を定義し、
/// このライブラリは `tfra` も 0 と 1 に対応する。
/// 同規格の 4.2 は、認識できないバージョンのボックスを無視して読み飛ばすことを求めている。
/// 以前は未対応バージョンをバージョン 0 と同じ 32 ビットの構文として読んでいた。エンコードでは、
/// 値が 32 ビットに収まればそのバージョンのまま書き出し、収まらなければバージョン 1 に置き換えていた。
///
/// 親の `traf` / `mfra` が未対応バージョンの子を読み飛ばすことは、PBT
/// （`pbt/tests/prop_fmp4_boxes.rs` の `traf_box_skips_unsupported_version_tfdt` など）で確認する
mod tfdt_tfra_unsupported_version {
    use super::wrap_box;
    use shiguredo_mp4::{
        Decode, Encode, ErrorKind,
        boxes::{MfraBox, MfroBox, TfdtBox, TfhdBox, TfraBox, TfraEntry, TrafBox},
    };

    /// 本文を指定した FullBox（flags は 0）のバイト列を、通常ヘッダー（32 ビットの size と種別）付きで組み立てる
    fn full_box_bytes(box_type: &[u8; 4], version: u8, body: &[u8]) -> Vec<u8> {
        wrap_box(box_type, &[&[version, 0, 0, 0], body])
    }

    /// traf の先頭に置く tfhd のバイト列
    fn tfhd_bytes() -> Vec<u8> {
        TfhdBox {
            track_id: 1,
            base_data_offset: None,
            sample_description_index: None,
            default_sample_duration: None,
            default_sample_size: None,
            default_sample_flags: None,
            duration_is_empty: false,
            default_base_is_moof: false,
        }
        .encode_to_vec()
        .expect("Vec への書き込みは失敗しない")
    }

    /// 未対応バージョンの tfdt / tfra を単体でデコードすると、バージョン別のフィールドを読む前に `InvalidData` になること
    ///
    /// FullBox ヘッダーの後にバイトを置かないため、フィールドを先に読むと `InsufficientBuffer` になる
    #[test]
    fn standalone_decode_rejects_unsupported_version() {
        for version in [2, u8::MAX] {
            let ctx = format!("version={version}");

            let err = TfdtBox::decode(&full_box_bytes(b"tfdt", version, &[])).expect_err(&format!(
                "未対応バージョンの tfdt なのに Ok が返った: {ctx}"
            ));
            assert_eq!(
                err.kind,
                ErrorKind::InvalidData,
                "tfdt のエラー種別が `InvalidData` ではない: {ctx} (reason={})",
                err.reason
            );

            let err = TfraBox::decode(&full_box_bytes(b"tfra", version, &[])).expect_err(&format!(
                "未対応バージョンの tfra なのに Ok が返った: {ctx}"
            ));
            assert_eq!(
                err.kind,
                ErrorKind::InvalidData,
                "tfra のエラー種別が `InvalidData` ではない: {ctx} (reason={})",
                err.reason
            );
        }
    }

    /// 保持するバージョンが範囲外の tfdt / tfra をエンコードすると、値が 32 ビットに収まるかどうかにかかわらず
    /// `InvalidInput` になること
    ///
    /// 空のバッファでも `InvalidInput` になることで、検査がヘッダーの書き込みより前にあることも確かめる
    #[test]
    fn encode_rejects_unsupported_version() {
        for version in [2, u8::MAX] {
            for value in [0, u64::from(u32::MAX) + 1] {
                let ctx = format!("version={version} value={value}");

                let tfdt = TfdtBox {
                    version,
                    base_media_decode_time: value,
                };
                let tfra = TfraBox {
                    version,
                    track_id: 1,
                    length_size_of_traf_num: 0,
                    length_size_of_trun_num: 0,
                    length_size_of_sample_num: 0,
                    entries: vec![TfraEntry {
                        time: value,
                        moof_offset: 0,
                        traf_number: 1,
                        trun_number: 1,
                        sample_number: 1,
                    }],
                };

                for (name, result) in [
                    ("tfdt", tfdt.encode_to_vec().map(|_| ())),
                    ("tfdt (空のバッファ)", tfdt.encode(&mut []).map(|_| ())),
                    ("tfra", tfra.encode_to_vec().map(|_| ())),
                    ("tfra (空のバッファ)", tfra.encode(&mut []).map(|_| ())),
                ] {
                    let err = result.expect_err(&format!(
                        "範囲外のバージョンなのに Ok が返った: {name} {ctx}"
                    ));
                    assert_eq!(
                        err.kind,
                        ErrorKind::InvalidInput,
                        "エラー種別が `InvalidInput` ではない: {name} {ctx} (reason={})",
                        err.reason
                    );
                }
            }
        }
    }

    /// サイズが 0 の未対応バージョンの子は、親の残り全体を子の範囲とはみなさず `InvalidData` になること
    ///
    /// エラーの `box_type` は、traf / mfra のどちらでも親ではなく子（tfdt / tfra）になる。
    /// traf では、対応バージョンの tfdt を採用済みかどうかにかかわらず確かめる。
    /// mfra では mfro を先に置くため、誤って残り全体を読み飛ばすと Ok になる
    #[test]
    fn parent_rejects_unsupported_version_child_with_size_zero() {
        let mut tfdt = full_box_bytes(b"tfdt", 2, &[0, 0, 0, 0]);
        // size フィールドを 0（ファイルの末尾まで）に書き換える
        tfdt[..4].copy_from_slice(&0u32.to_be_bytes());
        let adopted_tfdt = TfdtBox {
            version: 0,
            base_media_decode_time: 1,
        }
        .encode_to_vec()
        .expect("Vec への書き込みは失敗しない");
        for (name, traf) in [
            ("tfdt なし", wrap_box(b"traf", &[&tfhd_bytes(), &tfdt])),
            (
                "tfdt を採用済み",
                wrap_box(b"traf", &[&tfhd_bytes(), &adopted_tfdt, &tfdt]),
            ),
        ] {
            let err = TrafBox::decode(&traf).expect_err(&format!(
                "サイズ 0 の未対応バージョンの tfdt を含む traf なのに Ok が返った: {name}"
            ));
            assert_eq!(
                err.kind,
                ErrorKind::InvalidData,
                "エラー種別が `InvalidData` ではない: {name}"
            );
            assert_eq!(
                err.box_type,
                Some(TfdtBox::TYPE),
                "エラーの box_type が tfdt ではない: {name}"
            );
        }

        let mut tfra = full_box_bytes(b"tfra", 2, &[0, 0, 0, 0]);
        // size フィールドを 0（ファイルの末尾まで）に書き換える
        tfra[..4].copy_from_slice(&0u32.to_be_bytes());
        let mfro = MfroBox { size: 0 }
            .encode_to_vec()
            .expect("Vec への書き込みは失敗しない");
        let mfra = wrap_box(b"mfra", &[&mfro, &tfra]);
        let err = MfraBox::decode(&mfra)
            .expect_err("サイズ 0 の未対応バージョンの tfra を含む mfra なのに Ok が返った");
        assert_eq!(
            err.kind,
            ErrorKind::InvalidData,
            "エラー種別が `InvalidData` ではない: mfra"
        );
        assert_eq!(
            err.box_type,
            Some(TfraBox::TYPE),
            "エラーの box_type が tfra ではない: mfra"
        );
    }

    /// 子の外形の検査でエラーになる tfdt / tfra は、バージョンにかかわらず読み飛ばさず、
    /// 従来どおり子の `box_type` を設定したエラーを返すこと
    ///
    /// 子のサイズが親の残りより 1 バイト大きい。mfra では mfro を先に置くため、誤って読み飛ばすと Ok になる
    #[test]
    fn parent_returns_error_for_child_exceeding_parent() {
        for version in [0, 2] {
            // 本文はバージョン 0 の base_media_decode_time（4 バイト）にし、エラーの原因を親の範囲の超過だけにする
            let mut tfdt = full_box_bytes(b"tfdt", version, &[0, 0, 0, 0]);
            let oversized =
                u32::try_from(tfdt.len() + 1).expect("テスト用のボックスは u32 に収まる大きさ");
            tfdt[..4].copy_from_slice(&oversized.to_be_bytes());
            let traf = wrap_box(b"traf", &[&tfhd_bytes(), &tfdt]);
            let err = TrafBox::decode(&traf).expect_err(&format!(
                "親の範囲を超える tfdt を含む traf なのに Ok が返った: version={version}"
            ));
            assert_eq!(
                err.kind,
                ErrorKind::InsufficientBuffer,
                "エラー種別が `InsufficientBuffer` ではない: tfdt version={version}"
            );
            assert_eq!(
                err.box_type,
                Some(TfdtBox::TYPE),
                "エラーの box_type が tfdt ではない: version={version}"
            );

            // 本文はエントリー数 0 のバージョン 0 の構文（track_id、長さフィールド、エントリー数の 12 バイト）にし、
            // エラーの原因を親の範囲の超過だけにする
            let mut tfra = full_box_bytes(b"tfra", version, &[0; 12]);
            let oversized =
                u32::try_from(tfra.len() + 1).expect("テスト用のボックスは u32 に収まる大きさ");
            tfra[..4].copy_from_slice(&oversized.to_be_bytes());
            let mfro = MfroBox { size: 0 }
                .encode_to_vec()
                .expect("Vec への書き込みは失敗しない");
            let mfra = wrap_box(b"mfra", &[&mfro, &tfra]);
            let err = MfraBox::decode(&mfra).expect_err(&format!(
                "親の範囲を超える tfra を含む mfra なのに Ok が返った: version={version}"
            ));
            assert_eq!(
                err.kind,
                ErrorKind::InsufficientBuffer,
                "エラー種別が `InsufficientBuffer` ではない: tfra version={version}"
            );
            assert_eq!(
                err.box_type,
                Some(TfraBox::TYPE),
                "エラーの box_type が tfra ではない: version={version}"
            );
        }
    }

    /// 対応バージョンの子のデコードエラーは、引き続き親から返ること
    ///
    /// バージョン 0 の tfdt / tfra で、FullBox ヘッダーの後に必要なフィールドがない
    #[test]
    fn parent_returns_error_for_supported_version_child() {
        let tfdt = full_box_bytes(b"tfdt", 0, &[]);
        let traf = wrap_box(b"traf", &[&tfhd_bytes(), &tfdt]);
        let err = TrafBox::decode(&traf)
            .expect_err("壊れたバージョン 0 の tfdt を含む traf はエラーになる");
        assert_eq!(err.box_type, Some(TfdtBox::TYPE));

        let tfra = full_box_bytes(b"tfra", 0, &[]);
        let mfro = MfroBox { size: 0 }
            .encode_to_vec()
            .expect("Vec への書き込みは失敗しない");
        let mfra = wrap_box(b"mfra", &[&tfra, &mfro]);
        let err = MfraBox::decode(&mfra)
            .expect_err("壊れたバージョン 0 の tfra を含む mfra はエラーになる");
        assert_eq!(err.box_type, Some(TfraBox::TYPE));
    }

    /// 子の範囲内で FullBox ヘッダーを読めない tfdt は、読み飛ばさずに従来どおり扱うこと
    ///
    /// ペイロードが 2 バイト（0xFF 0xFF）しかない tfdt の後ろに trun を置く。FullBox ヘッダーを子の範囲の外まで読むと、
    /// tfdt のペイロードと trun の先頭 2 バイトを FullBox ヘッダーとして読み、バージョンが 255（未対応）になって
    /// tfdt を読み飛ばしてしまう。読み飛ばすと、前半では `unknown_boxes` が空になり、後半ではエラーにならない
    #[test]
    fn traf_does_not_skip_tfdt_without_full_box_header() {
        let tfdt = TfdtBox {
            version: 0,
            base_media_decode_time: 1,
        }
        .encode_to_vec()
        .expect("Vec への書き込みは失敗しない");
        // ペイロードが 2 バイトしかなく、FullBox ヘッダー（4 バイト）を読めない tfdt
        let short_tfdt = wrap_box(b"tfdt", &[&[0xFF, 0xFF]]);
        let trun = full_box_bytes(b"trun", 0, &[0, 0, 0, 0]);

        // 採用済みの tfdt の後にある場合は、重複した tfdt として UnknownBox に残る
        let traf = wrap_box(b"traf", &[&tfhd_bytes(), &tfdt, &short_tfdt, &trun]);
        let (decoded, _) =
            TrafBox::decode(&traf).expect("外形が正しい重複した tfdt を含む traf はデコードできる");
        assert_eq!(decoded.tfdt_box.map(|b| b.base_media_decode_time), Some(1));
        assert_eq!(decoded.unknown_boxes.len(), 1);
        assert_eq!(decoded.unknown_boxes[0].box_type, TfdtBox::TYPE);
        assert_eq!(decoded.trun_boxes.len(), 1);

        // 最初の tfdt の場合は、型付きのデコードでエラーになる
        let traf = wrap_box(b"traf", &[&tfhd_bytes(), &short_tfdt, &trun]);
        let err = TrafBox::decode(&traf)
            .expect_err("FullBox ヘッダーを読めない最初の tfdt を含む traf はエラーになる");
        assert_eq!(err.kind, ErrorKind::InsufficientBuffer);
        assert_eq!(err.box_type, Some(TfdtBox::TYPE));
    }
}

/// `TrunSamples::try_from_rows` がサンプル間の per-sample `Option` 不整合を構築時に拒否することの回帰テスト
///
/// ISO/IEC 14496-12 8.8.8 の trun では duration / size / flags / composition_time_offset の
/// 有無フラグ (`tr_flags`) が run 全体共通のため、サンプルごとに `Some` / `None` が混在する
/// 入力は表現できない。`TrunSamples::PerSample` が列で保持するようになったため、
/// 以前の encode 時点の検査ではなく構築時に拒否する。
///
/// PBT (`pbt/tests/prop_fmp4_boxes.rs`) は一貫性のあるサンプルと不整合なサンプルの両方を生成し、
/// 不整合経路も検証する。このファイルでは各フィールド、最初の不一致位置、フィールド名を固定する。
mod trun_sample_option_consistency {
    use shiguredo_mp4::{
        ErrorKind, SampleFlags,
        boxes::{TrunSample, TrunSamples},
    };

    /// 全フィールド `None` のベースサンプル
    fn empty_sample() -> TrunSample {
        TrunSample {
            duration: None,
            size: None,
            flags: None,
            composition_time_offset: None,
        }
    }

    /// 先頭と 2 番目で指定フィールドの `Option` 有無だけを食い違わせたサンプル行を作る
    fn rows_with_inconsistent_field(
        set_first: impl FnOnce(&mut TrunSample),
        set_second: impl FnOnce(&mut TrunSample),
    ) -> Vec<TrunSample> {
        let mut first = empty_sample();
        let mut second = empty_sample();
        set_first(&mut first);
        set_second(&mut second);
        vec![first, second]
    }

    /// 構築が per-sample Option 整合性チェックの経路で `ErrorKind::InvalidInput` を返すことを確認する
    ///
    /// エラー理由には、最初に不整合が見つかったサンプル index とフィールド名が含まれる。
    /// 特徴的な句 `"inconsistent Option presence"` も併せて確認し、別経路の `InvalidInput` を
    /// 「合格」と誤認するリスクを消す。
    #[track_caller]
    fn assert_invalid_input_on_construction(
        rows: Vec<TrunSample>,
        expected_index: usize,
        expected_field: &str,
        ctx: &str,
    ) {
        let err = TrunSamples::try_from_rows(rows)
            .expect_err(&format!("不整合入力なのに Ok が返った: {ctx}"));
        assert_eq!(
            err.kind,
            ErrorKind::InvalidInput,
            "エラー種別が `InvalidInput` ではない: {ctx} (実際は {:?}, reason={})",
            err.kind,
            err.reason,
        );
        assert!(
            err.reason.contains("inconsistent Option presence"),
            "エラーが per-sample Option 整合性チェックの経路から出ていない: {ctx} (reason={})",
            err.reason,
        );
        let location = format!(
            "sample {expected_index} has inconsistent Option presence for {expected_field}"
        );
        assert!(
            err.reason.contains(&location),
            "エラー理由に最初の不一致位置とフィールド名が含まれない: {ctx} (reason={})",
            err.reason,
        );
    }

    /// 先頭 `None`・後続 `Some` の不整合で各フィールドが `InvalidInput` になること
    #[test]
    fn none_then_some_is_invalid_input() {
        assert_invalid_input_on_construction(
            rows_with_inconsistent_field(|_| {}, |s| s.duration = Some(100)),
            1,
            "duration",
            "duration: None → Some",
        );
        assert_invalid_input_on_construction(
            rows_with_inconsistent_field(|_| {}, |s| s.size = Some(200)),
            1,
            "size",
            "size: None → Some",
        );
        assert_invalid_input_on_construction(
            rows_with_inconsistent_field(|_| {}, |s| s.flags = Some(SampleFlags::empty())),
            1,
            "flags",
            "flags: None → Some",
        );
        assert_invalid_input_on_construction(
            rows_with_inconsistent_field(|_| {}, |s| s.composition_time_offset = Some(10)),
            1,
            "composition_time_offset",
            "composition_time_offset: None → Some",
        );
    }

    /// 先頭 `Some`・後続 `None` の不整合で各フィールドが `InvalidInput` になること
    #[test]
    fn some_then_none_is_invalid_input() {
        assert_invalid_input_on_construction(
            rows_with_inconsistent_field(|s| s.duration = Some(100), |_| {}),
            1,
            "duration",
            "duration: Some → None",
        );
        assert_invalid_input_on_construction(
            rows_with_inconsistent_field(|s| s.size = Some(200), |_| {}),
            1,
            "size",
            "size: Some → None",
        );
        assert_invalid_input_on_construction(
            rows_with_inconsistent_field(|s| s.flags = Some(SampleFlags::empty()), |_| {}),
            1,
            "flags",
            "flags: Some → None",
        );
        assert_invalid_input_on_construction(
            rows_with_inconsistent_field(|s| s.composition_time_offset = Some(10), |_| {}),
            1,
            "composition_time_offset",
            "composition_time_offset: Some → None",
        );
    }

    /// 最初に不整合が見つかったサンプル index とフィールド名が報告されること
    ///
    /// 2 番目のサンプルで `size`、3 番目のサンプルで `duration` が食い違う入力でも、
    /// 先に検出される 2 番目のサンプルの `size` を報告する
    #[test]
    fn first_mismatch_reports_first_index_and_field() {
        let mut first = empty_sample();
        first.duration = Some(100);
        first.size = Some(200);
        let mut second = empty_sample();
        second.duration = Some(100);
        let mut third = empty_sample();
        third.size = Some(200);
        assert_invalid_input_on_construction(
            vec![first, second, third],
            1,
            "size",
            "3 行中 2 行目で最初に size が食い違う",
        );
    }

    /// 先頭行が全フィールド `None` で、後方の行に最初の不整合がある場合も正しい位置を報告すること
    #[test]
    fn leading_none_rows_report_later_mismatch_index() {
        let first = empty_sample();
        let second = empty_sample();
        let mut third = empty_sample();
        third.size = Some(200);
        assert_invalid_input_on_construction(
            vec![first, second, third],
            2,
            "size",
            "3 行中 3 行目で最初に size が食い違う",
        );
    }
}

// ===== 境界値テスト =====

mod fmp4_boxes_boundary_tests {
    use shiguredo_mp4::{
        BaseBox, Decode, Encode, ErrorKind, FullBox, SampleFlags,
        boxes::{
            MehdBox, MfhdBox, MoofBox, MvexBox, SidxBox, SidxReference, TfdtBox, TfhdBox, TfraBox,
            TfraEntry, TrafBox, TrexBox, TrunBox, TrunSample, TrunSamples,
        },
    };

    /// MehdBox: version 0 (32-bit duration)
    #[test]
    fn mehd_box_version0() {
        let mehd = MehdBox {
            fragment_duration: u32::MAX as u64,
        };
        assert_eq!(mehd.full_box_version(), 0);

        let encoded = mehd.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = MehdBox::decode(&encoded)
            .expect("直前にエンコードした有効な MehdBox は必ずデコードできる");
        assert_eq!(decoded.fragment_duration, u32::MAX as u64);
    }

    /// MehdBox: version 1 (64-bit duration)
    #[test]
    fn mehd_box_version1() {
        let mehd = MehdBox {
            fragment_duration: u32::MAX as u64 + 1,
        };
        assert_eq!(mehd.full_box_version(), 1);

        let encoded = mehd.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = MehdBox::decode(&encoded)
            .expect("直前にエンコードした有効な MehdBox は必ずデコードできる");
        assert_eq!(decoded.fragment_duration, u32::MAX as u64 + 1);
    }

    /// TfdtBox: version 0 (32-bit time)
    #[test]
    fn tfdt_box_version0() {
        let tfdt = TfdtBox {
            version: 0,
            base_media_decode_time: u32::MAX as u64,
        };
        assert_eq!(tfdt.full_box_version(), 0);

        let encoded = tfdt.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = TfdtBox::decode(&encoded)
            .expect("直前にエンコードした有効な TfdtBox は必ずデコードできる");
        assert_eq!(decoded.base_media_decode_time, u32::MAX as u64);
    }

    /// TfdtBox: version 1 (64-bit time)
    #[test]
    fn tfdt_box_version1() {
        let tfdt = TfdtBox {
            version: 1,
            base_media_decode_time: u32::MAX as u64 + 1,
        };
        assert_eq!(tfdt.full_box_version(), 1);

        let encoded = tfdt.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = TfdtBox::decode(&encoded)
            .expect("直前にエンコードした有効な TfdtBox は必ずデコードできる");
        assert_eq!(decoded.base_media_decode_time, u32::MAX as u64 + 1);
    }

    /// TfhdBox: 全フラグなし
    #[test]
    fn tfhd_box_no_flags() {
        let tfhd = TfhdBox {
            track_id: 1,
            base_data_offset: None,
            sample_description_index: None,
            default_sample_duration: None,
            default_sample_size: None,
            default_sample_flags: None,
            duration_is_empty: false,
            default_base_is_moof: false,
        };
        assert_eq!(tfhd.full_box_flags().get(), 0);

        let encoded = tfhd.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = TfhdBox::decode(&encoded)
            .expect("直前にエンコードした有効な TfhdBox は必ずデコードできる");
        assert_eq!(decoded.track_id, 1);
        assert!(decoded.base_data_offset.is_none());
    }

    /// TfhdBox: 全フラグあり
    #[test]
    fn tfhd_box_all_flags() {
        let tfhd = TfhdBox {
            track_id: 1,
            base_data_offset: Some(100),
            sample_description_index: Some(1),
            default_sample_duration: Some(1024),
            default_sample_size: Some(512),
            default_sample_flags: Some(SampleFlags::new(0x01010000)),
            duration_is_empty: true,
            default_base_is_moof: true,
        };

        let flags = tfhd.full_box_flags().get();
        assert!(flags & TfhdBox::FLAG_BASE_DATA_OFFSET_PRESENT != 0);
        assert!(flags & TfhdBox::FLAG_SAMPLE_DESCRIPTION_INDEX_PRESENT != 0);
        assert!(flags & TfhdBox::FLAG_DEFAULT_SAMPLE_DURATION_PRESENT != 0);
        assert!(flags & TfhdBox::FLAG_DEFAULT_SAMPLE_SIZE_PRESENT != 0);
        assert!(flags & TfhdBox::FLAG_DEFAULT_SAMPLE_FLAGS_PRESENT != 0);
        assert!(flags & TfhdBox::FLAG_DURATION_IS_EMPTY != 0);
        assert!(flags & TfhdBox::FLAG_DEFAULT_BASE_IS_MOOF != 0);

        let encoded = tfhd.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = TfhdBox::decode(&encoded)
            .expect("直前にエンコードした有効な TfhdBox は必ずデコードできる");
        assert_eq!(decoded.base_data_offset, Some(100));
        assert_eq!(decoded.sample_description_index, Some(1));
        assert_eq!(decoded.default_sample_duration, Some(1024));
        assert_eq!(decoded.default_sample_size, Some(512));
        assert!(decoded.duration_is_empty);
        assert!(decoded.default_base_is_moof);
    }

    /// デコードした TrunBox のサンプル行を返す（サンプルごとの値を持つ形式であることを前提にする）
    #[track_caller]
    fn per_sample_rows(trun: &TrunBox) -> Vec<TrunSample> {
        match &trun.samples {
            TrunSamples::PerSample(columns) => columns.iter().collect(),
            TrunSamples::CountOnly(count) => {
                panic!("サンプルごとの値を持つ形式を期待したが、件数だけの形式 ({count} 件) だった")
            }
        }
    }

    /// 指定した version の `trun` のバイト列を組み立てる
    ///
    /// `fields` には `sample_count` より後ろのフィールド（`data_offset`、`first_sample_flags`、サンプル行）を
    /// 並べたバイト列を渡す
    fn trun_bytes_with_version(
        version: u8,
        tr_flags: u32,
        sample_count: u32,
        fields: &[u8],
    ) -> Vec<u8> {
        // 通常ヘッダー 8 バイト、FullBox ヘッダー 4 バイト、sample_count 4 バイト
        let size = u32::try_from(16 + fields.len()).expect("trun のサイズは u32 に収まる");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&size.to_be_bytes());
        bytes.extend_from_slice(b"trun");
        // FullBox ヘッダーは version 1 バイトと flags 3 バイト
        bytes.push(version);
        bytes.extend_from_slice(&tr_flags.to_be_bytes()[1..]);
        bytes.extend_from_slice(&sample_count.to_be_bytes());
        bytes.extend_from_slice(fields);
        bytes
    }

    /// version 0 の `trun` のバイト列を組み立てる
    fn trun_bytes(tr_flags: u32, sample_count: u32, fields: &[u8]) -> Vec<u8> {
        trun_bytes_with_version(0, tr_flags, sample_count, fields)
    }

    /// TrunBox: サンプルごとのフィールドのフラグが立っていても、`sample_count` が 0 なら件数だけの形式になる
    ///
    /// 行が 0 個なので保持する値がない。エンコードはサンプル行がないためフラグを立てず、
    /// 再デコードしても同じ値に戻る。このようなバイト列はこのクレートのエンコードでは作れないため、
    /// PBT ではなくバイト列を固定して確認する
    #[test]
    fn trun_box_zero_sample_count_with_per_sample_flags_is_count_only() {
        let flags = TrunBox::FLAG_DATA_OFFSET_PRESENT
            | TrunBox::FLAG_SAMPLE_DURATION_PRESENT
            | TrunBox::FLAG_SAMPLE_SIZE_PRESENT;
        let bytes = trun_bytes(flags, 0, &8i32.to_be_bytes());
        let (decoded, size) =
            TrunBox::decode(&bytes).expect("サンプル行が 0 個の trun はデコードできる");
        assert_eq!(size, bytes.len());
        assert_eq!(decoded.samples, TrunSamples::CountOnly(0));
        assert_eq!(decoded.data_offset, Some(8));

        // サンプル行がないので、エンコードはサンプルごとのフィールドのフラグを立てない
        let reencoded = decoded
            .encode_to_vec()
            .expect("デコードした TrunBox は必ずエンコードできる");
        assert_eq!(
            reencoded,
            trun_bytes(TrunBox::FLAG_DATA_OFFSET_PRESENT, 0, &8i32.to_be_bytes())
        );
        let (redecoded, _) =
            TrunBox::decode(&reencoded).expect("再エンコードした TrunBox は必ずデコードできる");
        assert_eq!(redecoded, decoded, "再デコードしても同じ値に戻る");
    }

    /// TrunBox: サンプル行が残りのペイロードに収まらない `sample_count` は `InvalidData` になる
    ///
    /// 残りのペイロードは `data_offset` を読んだ後から数える。ちょうど収まる件数は受理する
    #[test]
    fn trun_box_per_sample_rows_must_fit_in_payload() {
        let flags = TrunBox::FLAG_DATA_OFFSET_PRESENT | TrunBox::FLAG_SAMPLE_DURATION_PRESENT;
        // data_offset（4 バイト）の後に、duration だけのサンプル行（4 バイト）を 1 つ置く
        let mut fields = 8i32.to_be_bytes().to_vec();
        fields.extend_from_slice(&1024u32.to_be_bytes());

        let bytes = trun_bytes(flags, 1, &fields);
        let (decoded, size) =
            TrunBox::decode(&bytes).expect("サンプル行がちょうど収まる件数はデコードできる");
        assert_eq!(size, bytes.len());
        assert_eq!(decoded.data_offset, Some(8));
        assert_eq!(
            decoded.samples,
            TrunSamples::try_from_rows(vec![TrunSample {
                duration: Some(1024),
                size: None,
                flags: None,
                composition_time_offset: None,
            }])
            .expect("1 行のサンプル行は構築できる")
        );

        let bytes = trun_bytes(flags, 2, &fields);
        let err = TrunBox::decode(&bytes)
            .expect_err("サンプル行が 1 つ分足りない件数はデコードに失敗する");
        assert_eq!(err.kind, ErrorKind::InvalidData);
        assert_eq!(err.reason, "TrunBox sample_count exceeds available payload");
    }

    /// TrunBox: サンプルごとのフィールドがない場合の件数の上限
    ///
    /// 上限ちょうどの件数は件数だけの形式でデコードでき、上限を 1 つ超える件数は `InvalidData` になる
    #[test]
    fn trun_box_count_only_sample_count_limit() {
        const MAX_SAMPLES_WITHOUT_DATA: u32 = 16_777_216;

        let bytes = trun_bytes(0, MAX_SAMPLES_WITHOUT_DATA, &[]);
        let (decoded, size) =
            TrunBox::decode(&bytes).expect("上限ちょうどの件数は件数だけの形式でデコードできる");
        assert_eq!(size, bytes.len());
        assert_eq!(
            decoded.samples,
            TrunSamples::CountOnly(MAX_SAMPLES_WITHOUT_DATA)
        );

        let bytes = trun_bytes(0, MAX_SAMPLES_WITHOUT_DATA + 1, &[]);
        let err = TrunBox::decode(&bytes).expect_err("上限を超える件数はデコードに失敗する");
        assert_eq!(err.kind, ErrorKind::InvalidData);
        assert_eq!(
            err.reason,
            "TrunBox sample_count exceeds maximum allowed when no per-sample data is present"
        );

        // encode は CountOnly の件数上限を検査せず、その出力を decode すると拒否される
        let trun = TrunBox {
            data_offset: None,
            first_sample_flags: None,
            samples: TrunSamples::CountOnly(MAX_SAMPLES_WITHOUT_DATA + 1),
        };
        let encoded = trun
            .encode_to_vec()
            .expect("CountOnly の encode は件数上限を検査しない");
        let err =
            TrunBox::decode(&encoded).expect_err("上限を超える CountOnly の decode は失敗する");
        assert_eq!(err.kind, ErrorKind::InvalidData);
    }

    /// TrunBox: 4 フィールドの有無 16 通りで、正規形の値と再エンコードのバイト列が一致すること
    ///
    /// サンプル行を `TrunSamples::try_from_rows` で構築し、値と encode 結果を確認する。
    /// フィールドが 1 つもない場合は件数だけの形式に正規化され、サンプル行を書かない
    #[test]
    fn trun_box_all_field_presence_combinations_roundtrip() {
        for field_bits in 0..16u32 {
            let has_duration = field_bits & 1 != 0;
            let has_size = field_bits & 2 != 0;
            let has_flags = field_bits & 4 != 0;
            let has_cto = field_bits & 8 != 0;
            let rows = vec![
                TrunSample {
                    duration: has_duration.then_some(1024),
                    size: has_size.then_some(512),
                    flags: has_flags.then_some(SampleFlags::new(0x01010000)),
                    composition_time_offset: has_cto.then_some(0),
                },
                TrunSample {
                    duration: has_duration.then_some(2048),
                    size: has_size.then_some(256),
                    flags: has_flags.then_some(SampleFlags::new(0x02020000)),
                    composition_time_offset: has_cto.then_some(1024),
                },
            ];
            let trun = TrunBox {
                data_offset: None,
                first_sample_flags: None,
                samples: TrunSamples::try_from_rows(rows.clone())
                    .expect("全行でフィールドの有無が揃っているので構築できる"),
            };

            // 正規形: フィールドが 1 つもない場合は件数だけの形式になる
            if field_bits == 0 {
                assert_eq!(
                    trun.samples,
                    TrunSamples::CountOnly(2),
                    "全フィールド None の 2 行は件数だけの形式になる"
                );
            } else {
                let TrunSamples::PerSample(columns) = &trun.samples else {
                    panic!("フィールドを持つ 2 行はサンプル行の列になる");
                };
                assert_eq!(columns.len(), 2, "列の行数が一致しない");
                assert_eq!(
                    columns.iter().collect::<Vec<_>>(),
                    rows,
                    "フィールドの有無 {field_bits:04b} の値が一致しない"
                );
            }

            // 期待するバイト列を、encode を通さずにヘッダーとフィールドから直接組み立てる
            let mut fields = Vec::new();
            for row in &rows {
                if let Some(duration) = row.duration {
                    fields.extend_from_slice(&duration.to_be_bytes());
                }
                if let Some(size) = row.size {
                    fields.extend_from_slice(&size.to_be_bytes());
                }
                if let Some(flags) = row.flags {
                    fields.extend_from_slice(&flags.get().to_be_bytes());
                }
                if let Some(cto) = row.composition_time_offset {
                    let cto = u32::try_from(cto)
                        .expect("テストの composition_time_offset は u32 に収まる");
                    fields.extend_from_slice(&cto.to_be_bytes());
                }
            }
            let flags = (if has_duration {
                TrunBox::FLAG_SAMPLE_DURATION_PRESENT
            } else {
                0
            }) | (if has_size {
                TrunBox::FLAG_SAMPLE_SIZE_PRESENT
            } else {
                0
            }) | (if has_flags {
                TrunBox::FLAG_SAMPLE_FLAGS_PRESENT
            } else {
                0
            }) | (if has_cto {
                TrunBox::FLAG_SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT
            } else {
                0
            });
            let expected = trun_bytes(flags, 2, &fields);

            let encoded = trun.encode_to_vec().expect("Vec への書き込みは失敗しない");
            assert_eq!(
                encoded, expected,
                "フィールドの有無 {field_bits:04b} の再エンコード結果が一致しない"
            );
            let (decoded, size) = TrunBox::decode(&encoded)
                .expect("直前にエンコードした有効な TrunBox は必ずデコードできる");
            assert_eq!(size, encoded.len(), "消費バイト数が一致しない");
            assert_eq!(
                decoded, trun,
                "フィールドの有無 {field_bits:04b} のデコード結果が一致しない"
            );
        }
    }

    /// TrunBox: 負値のない version 1 の `composition_time_offset` は version 0 で再エンコードされること
    ///
    /// decode は version 1 の signed 32-bit を読み、値に負値がなければ version 0 を選ぶ。
    /// 固定入力から decode し、再エンコードしたバイト列が version 0 になることを確認する
    #[test]
    fn trun_box_version1_without_negative_cto_is_reencoded_as_version0() {
        let flags = TrunBox::FLAG_SAMPLE_DURATION_PRESENT
            | TrunBox::FLAG_SAMPLE_COMPOSITION_TIME_OFFSETS_PRESENT;
        let mut version1_fields = Vec::new();
        version1_fields.extend_from_slice(&1024u32.to_be_bytes());
        version1_fields.extend_from_slice(&0i32.to_be_bytes());
        version1_fields.extend_from_slice(&2048u32.to_be_bytes());
        version1_fields.extend_from_slice(&1024i32.to_be_bytes());
        let bytes = trun_bytes_with_version(1, flags, 2, &version1_fields);

        let (decoded, size) =
            TrunBox::decode(&bytes).expect("負値のない version 1 の trun はデコードできる");
        assert_eq!(size, bytes.len(), "消費バイト数が一致しない");
        assert_eq!(
            decoded.full_box_version(),
            0,
            "負値のない composition_time_offset は version 0 で表現できる"
        );
        let rows = per_sample_rows(&decoded);
        assert_eq!(rows[0].composition_time_offset, Some(0));
        assert_eq!(rows[1].composition_time_offset, Some(1024));

        let mut version0_fields = Vec::new();
        version0_fields.extend_from_slice(&1024u32.to_be_bytes());
        version0_fields.extend_from_slice(&0u32.to_be_bytes());
        version0_fields.extend_from_slice(&2048u32.to_be_bytes());
        version0_fields.extend_from_slice(&1024u32.to_be_bytes());
        let expected = trun_bytes(flags, 2, &version0_fields);
        let reencoded = decoded
            .encode_to_vec()
            .expect("デコードした TrunBox は必ずエンコードできる");
        assert_eq!(
            reencoded, expected,
            "負値のない version 1 は version 0 のバイト列に再エンコードされる"
        );
    }

    /// TrunBox: `first_sample_flags` とサンプルごとの `flags` の同時指定は `InvalidInput` になること
    #[test]
    fn trun_box_rejects_first_sample_flags_with_sample_flags() {
        let trun = TrunBox {
            data_offset: None,
            first_sample_flags: Some(SampleFlags::new(0x02000000)),
            samples: TrunSamples::try_from_rows(vec![
                TrunSample {
                    duration: None,
                    size: None,
                    flags: Some(SampleFlags::new(0x01010000)),
                    composition_time_offset: None,
                },
                TrunSample {
                    duration: None,
                    size: None,
                    flags: Some(SampleFlags::new(0x01010000)),
                    composition_time_offset: None,
                },
            ])
            .expect("2 行のサンプル行は構築できる"),
        };
        assert_eq!(
            trun.full_box_flags().get()
                & (TrunBox::FLAG_FIRST_SAMPLE_FLAGS_PRESENT | TrunBox::FLAG_SAMPLE_FLAGS_PRESENT),
            TrunBox::FLAG_FIRST_SAMPLE_FLAGS_PRESENT | TrunBox::FLAG_SAMPLE_FLAGS_PRESENT,
            "読み取り用の full_box_flags は従来どおり両方のビットを立てる"
        );
        let error = trun
            .encode_to_vec()
            .expect_err("first_sample_flags とサンプルごとの flags の同時指定が成功してしまった");
        assert_eq!(
            error.kind,
            ErrorKind::InvalidInput,
            "同時指定のエラー種別が InvalidInput ではない (reason={})",
            error.reason
        );
        assert!(
            error.reason.contains("first_sample_flags")
                && error.reason.contains("per-sample flags"),
            "同時指定の理由に両方のフィールド名が含まれない (reason={})",
            error.reason
        );

        // 検証はヘッダを書く前に行うため、空のバッファでも InsufficientBuffer ではなく InvalidInput になる
        let mut empty = [];
        let error = trun
            .encode(&mut empty)
            .expect_err("空バッファへの encode が成功してしまった");
        assert_eq!(
            error.kind,
            ErrorKind::InvalidInput,
            "空バッファへの encode のエラー種別が InvalidInput ではない (reason={})",
            error.reason
        );
    }

    /// TrunBox: `first_sample_flags` だけがある場合は encode できること
    #[test]
    fn trun_box_first_sample_flags_only_is_valid() {
        let trun = TrunBox {
            data_offset: None,
            first_sample_flags: Some(SampleFlags::new(0x02000000)),
            samples: TrunSamples::try_from_rows(vec![
                TrunSample {
                    duration: Some(1024),
                    size: Some(512),
                    flags: None,
                    composition_time_offset: None,
                },
                TrunSample {
                    duration: Some(1024),
                    size: Some(256),
                    flags: None,
                    composition_time_offset: None,
                },
            ])
            .expect("2 行のサンプル行は構築できる"),
        };
        let encoded = trun.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = TrunBox::decode(&encoded)
            .expect("直前にエンコードした有効な TrunBox は必ずデコードできる");
        assert_eq!(decoded.first_sample_flags, trun.first_sample_flags);
        let samples = per_sample_rows(&decoded);
        assert_eq!(samples.len(), 2);
        assert!(samples.iter().all(|sample| sample.flags.is_none()));

        // CountOnly はサンプルごとの flags を持たないため成功する。
        // 0 件の run は空の列挙と同じく CountOnly(0) になる
        for sample_count in [0u32, 2] {
            let trun = TrunBox {
                data_offset: None,
                first_sample_flags: Some(SampleFlags::new(0x02000000)),
                samples: TrunSamples::CountOnly(sample_count),
            };
            trun.encode_to_vec()
                .expect("サンプルごとの flags を持たない TrunBox の encode が失敗した");
        }
    }

    /// TrunBox: 両方のフラグが立った固定バイトを decode できること
    ///
    /// 一度もこのクレートの encode を通さない固定入力で、既存ファイルを読む互換性を固定する。
    #[test]
    fn trun_box_decode_accepts_first_sample_flags_and_sample_flags() {
        let tr_flags = TrunBox::FLAG_FIRST_SAMPLE_FLAGS_PRESENT
            | TrunBox::FLAG_SAMPLE_FLAGS_PRESENT
            | TrunBox::FLAG_SAMPLE_SIZE_PRESENT;
        let first_sample_flags = SampleFlags::new(0x00000000);
        let mut fields = first_sample_flags.get().to_be_bytes().to_vec();
        fields.extend_from_slice(&16u32.to_be_bytes());
        fields.extend_from_slice(&SampleFlags::new(0x00010000).get().to_be_bytes());
        fields.extend_from_slice(&32u32.to_be_bytes());
        fields.extend_from_slice(&SampleFlags::new(0x00010000).get().to_be_bytes());
        let bytes = trun_bytes(tr_flags, 2, &fields);
        let (decoded, size) =
            TrunBox::decode(&bytes).expect("両方のフラグを持つ trun のデコードに失敗した");
        assert_eq!(size, bytes.len());
        assert_eq!(decoded.first_sample_flags, Some(first_sample_flags));
        let samples = per_sample_rows(&decoded);
        assert_eq!(samples.len(), 2);
        assert!(
            samples
                .iter()
                .all(|sample| sample.flags == Some(SampleFlags::new(0x00010000)))
        );

        // 読み取った両フラグの状態はそのまま再 encode できない
        let err = decoded
            .encode_to_vec()
            .expect_err("両方のフラグを保持した trun の再 encode は失敗する");
        assert_eq!(
            err.kind,
            ErrorKind::InvalidInput,
            "両フラグの再 encode のエラー種別が InvalidInput ではない (reason={})",
            err.reason
        );
    }

    /// TrunBox: 負の composition_time_offset (version 1)
    #[test]
    fn trun_box_negative_cto() {
        let trun = TrunBox {
            data_offset: None,
            first_sample_flags: None,
            samples: TrunSamples::try_from_rows(vec![TrunSample {
                duration: Some(1024),
                size: Some(512),
                flags: None,
                composition_time_offset: Some(-100),
            }])
            .expect("1 行のサンプル行は構築できる"),
        };

        assert_eq!(trun.full_box_version(), 1);

        let encoded = trun.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = TrunBox::decode(&encoded)
            .expect("直前にエンコードした有効な TrunBox は必ずデコードできる");
        assert_eq!(
            per_sample_rows(&decoded)[0].composition_time_offset,
            Some(-100)
        );
    }

    /// 指定した composition_time_offset を持つ TrunBox を組み立てるヘルパー
    fn trun_with_cto(cto: i64) -> TrunBox {
        TrunBox {
            data_offset: None,
            first_sample_flags: None,
            samples: TrunSamples::try_from_rows(vec![TrunSample {
                duration: Some(1024),
                size: Some(512),
                flags: None,
                composition_time_offset: Some(cto),
            }])
            .expect("1 行のサンプル行は構築できる"),
        }
    }

    /// TrunBox: version 0 の composition_time_offset 境界値 roundtrip
    #[test]
    fn trun_box_cto_version0_boundaries() {
        for cto in [0i64, i32::MAX as i64, i32::MAX as i64 + 1, u32::MAX as i64] {
            let trun = trun_with_cto(cto);
            assert_eq!(
                trun.full_box_version(),
                0,
                "cto={cto} は version 0 で表現できる"
            );

            let encoded = trun
                .encode_to_vec()
                .unwrap_or_else(|e| panic!("cto={cto} の encode は成功する: {e:?}"));
            let (decoded, _) = TrunBox::decode(&encoded)
                .unwrap_or_else(|e| panic!("cto={cto} の decode は成功する: {e:?}"));
            assert_eq!(
                per_sample_rows(&decoded)[0].composition_time_offset,
                Some(cto),
                "cto={cto} の roundtrip 値が一致する"
            );
        }
    }

    /// TrunBox: version 1 の負値 composition_time_offset 境界値 roundtrip
    #[test]
    fn trun_box_cto_version1_negative_boundaries() {
        for cto in [-1i64, i32::MIN as i64] {
            let trun = trun_with_cto(cto);
            assert_eq!(trun.full_box_version(), 1, "cto={cto} は version 1 が必要");

            let encoded = trun
                .encode_to_vec()
                .unwrap_or_else(|e| panic!("cto={cto} の encode は成功する: {e:?}"));
            let (decoded, _) = TrunBox::decode(&encoded)
                .unwrap_or_else(|e| panic!("cto={cto} の decode は成功する: {e:?}"));
            assert_eq!(
                per_sample_rows(&decoded)[0].composition_time_offset,
                Some(cto),
                "cto={cto} の roundtrip 値が一致する"
            );
        }
    }

    /// TrunBox: `u32::MAX` を超える composition_time_offset は encode 時にエラーとなる
    #[test]
    fn trun_box_cto_above_u32_max_is_encode_error() {
        let trun = trun_with_cto(u32::MAX as i64 + 1);
        assert_eq!(trun.full_box_version(), 0);
        assert!(
            trun.encode_to_vec().is_err(),
            "cto > u32::MAX は encode 時にエラーとなる"
        );
    }

    /// TrunBox: `i32::MIN` を下回る composition_time_offset は encode 時にエラーとなる
    #[test]
    fn trun_box_cto_below_i32_min_is_encode_error() {
        let trun = trun_with_cto(i32::MIN as i64 - 1);
        assert_eq!(trun.full_box_version(), 1);
        assert!(
            trun.encode_to_vec().is_err(),
            "cto < i32::MIN は encode 時にエラーとなる"
        );
    }

    /// TrunBox: 負値と `> i32::MAX` の値が混在する場合は encode 時にエラーとなる
    #[test]
    fn trun_box_cto_mixed_negative_and_above_i32_max_is_encode_error() {
        let trun = TrunBox {
            data_offset: None,
            first_sample_flags: None,
            samples: TrunSamples::try_from_rows(vec![
                TrunSample {
                    duration: Some(1024),
                    size: Some(512),
                    flags: None,
                    composition_time_offset: Some(i32::MIN as i64),
                },
                TrunSample {
                    duration: Some(1024),
                    size: Some(512),
                    flags: None,
                    composition_time_offset: Some(u32::MAX as i64),
                },
            ])
            .expect("2 行のサンプル行は構築できる"),
        };
        assert_eq!(trun.full_box_version(), 1);
        assert!(
            trun.encode_to_vec().is_err(),
            "i32::MIN と u32::MAX の混在は version 1 でも書けないため encode 時にエラーとなる"
        );
    }

    /// SidxBox: version 0 (32-bit values)
    #[test]
    fn sidx_box_version0() {
        let sidx = SidxBox {
            reference_id: 1,
            timescale: 90000,
            earliest_presentation_time: u32::MAX as u64,
            first_offset: u32::MAX as u64,
            references: vec![],
        };
        assert_eq!(sidx.full_box_version(), 0);

        let encoded = sidx.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = SidxBox::decode(&encoded)
            .expect("直前にエンコードした有効な SidxBox は必ずデコードできる");
        assert_eq!(decoded.earliest_presentation_time, u32::MAX as u64);
    }

    /// SidxBox: version 1 (64-bit values)
    #[test]
    fn sidx_box_version1() {
        let sidx = SidxBox {
            reference_id: 1,
            timescale: 90000,
            earliest_presentation_time: u32::MAX as u64 + 1,
            first_offset: 0,
            references: vec![],
        };
        assert_eq!(sidx.full_box_version(), 1);

        let encoded = sidx.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = SidxBox::decode(&encoded)
            .expect("直前にエンコードした有効な SidxBox は必ずデコードできる");
        assert_eq!(decoded.earliest_presentation_time, u32::MAX as u64 + 1);
    }

    /// SidxBox: 複数の参照
    #[test]
    fn sidx_box_multiple_references() {
        let sidx = SidxBox {
            reference_id: 1,
            timescale: 90000,
            earliest_presentation_time: 0,
            first_offset: 0,
            references: vec![
                SidxReference {
                    reference_type: false,
                    referenced_size: 10000,
                    subsegment_duration: 90000,
                    starts_with_sap: true,
                    sap_type: 1,
                    sap_delta_time: 0,
                },
                SidxReference {
                    reference_type: true,
                    referenced_size: 5000,
                    subsegment_duration: 45000,
                    starts_with_sap: false,
                    sap_type: 0,
                    sap_delta_time: 1000,
                },
            ],
        };

        let encoded = sidx.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = SidxBox::decode(&encoded)
            .expect("直前にエンコードした有効な SidxBox は必ずデコードできる");
        assert_eq!(decoded.references.len(), 2);
        assert!(!decoded.references[0].reference_type);
        assert!(decoded.references[1].reference_type);
        assert_eq!(decoded.references[0].referenced_size, 10000);
        assert_eq!(decoded.references[1].sap_delta_time, 1000);
    }

    /// `referenced_size` と `sap_type` を指定した参照 1 個の `SidxBox` を組み立てる
    fn sidx_box_with_reference(referenced_size: u32, sap_type: u8) -> SidxBox {
        SidxBox {
            reference_id: 1,
            timescale: 90_000,
            earliest_presentation_time: 0,
            first_offset: 0,
            references: vec![SidxReference {
                reference_type: false,
                referenced_size,
                subsegment_duration: 1,
                starts_with_sap: false,
                sap_type,
                sap_delta_time: 0,
            }],
        }
    }

    /// `referenced_size` の最大値と `sap_type` の 3 ビットの最大値は encode でき、往復すること
    #[test]
    fn sidx_box_accepts_max_referenced_size_and_sap_type() {
        let sidx = sidx_box_with_reference(0x7FFF_FFFF, 7);
        let encoded = sidx.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = SidxBox::decode(&encoded)
            .expect("直前にエンコードした有効な SidxBox は必ずデコードできる");
        assert_eq!(
            decoded.references[0].referenced_size, 0x7FFF_FFFF,
            "referenced_size の最大値が往復しない"
        );
        assert_eq!(
            decoded.references[0].sap_type, 7,
            "3 ビットに収まる予約値 7 が往復しない"
        );
    }

    /// 31 ビットを超える `referenced_size` と 3 ビットを超える `sap_type` は encode で拒否すること
    #[test]
    fn sidx_box_rejects_out_of_range_reference_fields() {
        for (referenced_size, sap_type, field_name) in [
            (0x8000_0000, 0, "referenced_size"),
            (0, 8, "sap_type"),
            (0, u8::MAX, "sap_type"),
        ] {
            let sidx = sidx_box_with_reference(referenced_size, sap_type);
            let error = sidx
                .encode_to_vec()
                .expect_err("範囲外の参照フィールドが encode できてしまった");
            assert_eq!(
                error.kind,
                ErrorKind::InvalidInput,
                "{field_name} の範囲外エラーが InvalidInput ではない (reason={})",
                error.reason
            );
            assert!(
                error.reason.contains(field_name),
                "エラー理由に {field_name} が含まれない (reason={})",
                error.reason
            );

            // ヘッダーを書く前に検査するため、空のバッファでも InvalidInput になる
            let mut empty = [];
            let error = sidx
                .encode(&mut empty)
                .expect_err("範囲外の参照フィールドが空バッファへの encode で受理された");
            assert_eq!(
                error.kind,
                ErrorKind::InvalidInput,
                "{field_name} の空バッファへの encode が InvalidInput ではない (reason={})",
                error.reason
            );
        }
    }

    /// 先頭以外の参照が範囲外でも、すべての参照を検査して encode を拒否すること
    #[test]
    fn sidx_box_checks_all_references() {
        for (referenced_size, sap_type, field_name) in
            [(0x8000_0000, 0, "referenced_size"), (1, 8, "sap_type")]
        {
            let mut sidx = sidx_box_with_reference(1, 0);
            sidx.references.push(SidxReference {
                reference_type: false,
                referenced_size,
                subsegment_duration: 1,
                starts_with_sap: false,
                sap_type,
                sap_delta_time: 0,
            });
            let error = sidx
                .encode_to_vec()
                .expect_err("2 番目の参照の範囲外フィールドが encode できてしまった");
            assert_eq!(
                error.kind,
                ErrorKind::InvalidInput,
                "2 番目の参照の {field_name} の範囲外エラーが InvalidInput ではない (reason={})",
                error.reason
            );
            assert!(
                error.reason.contains(field_name),
                "2 番目の参照のエラー理由に {field_name} が含まれない (reason={})",
                error.reason
            );

            // ヘッダーを書く前に全参照を検査するため、空のバッファでも InvalidInput になる
            let mut empty = [];
            let error = sidx
                .encode(&mut empty)
                .expect_err("2 番目の参照の範囲外フィールドが空バッファへの encode で受理された");
            assert_eq!(
                error.kind,
                ErrorKind::InvalidInput,
                "2 番目の参照の {field_name} の空バッファへの encode が InvalidInput ではない (reason={})",
                error.reason
            );
        }
    }

    /// MoofBox: 最小構成
    #[test]
    fn moof_box_minimal() {
        let moof = MoofBox {
            mfhd_box: MfhdBox { sequence_number: 1 },
            traf_boxes: vec![],
            unknown_boxes: vec![],
        };

        let encoded = moof.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = MoofBox::decode(&encoded)
            .expect("直前にエンコードした有効な MoofBox は必ずデコードできる");
        assert_eq!(decoded.mfhd_box.sequence_number, 1);
        assert!(decoded.traf_boxes.is_empty());
    }

    /// MoofBox: 複数の traf
    #[test]
    fn moof_box_multiple_traf() {
        let moof = MoofBox {
            mfhd_box: MfhdBox { sequence_number: 1 },
            traf_boxes: vec![
                TrafBox {
                    tfhd_box: TfhdBox {
                        track_id: 1,
                        base_data_offset: None,
                        sample_description_index: None,
                        default_sample_duration: None,
                        default_sample_size: None,
                        default_sample_flags: None,
                        duration_is_empty: false,
                        default_base_is_moof: true,
                    },
                    tfdt_box: Some(TfdtBox {
                        version: 0,
                        base_media_decode_time: 0,
                    }),
                    trun_boxes: vec![],
                    unknown_boxes: vec![],
                },
                TrafBox {
                    tfhd_box: TfhdBox {
                        track_id: 2,
                        base_data_offset: None,
                        sample_description_index: None,
                        default_sample_duration: None,
                        default_sample_size: None,
                        default_sample_flags: None,
                        duration_is_empty: false,
                        default_base_is_moof: true,
                    },
                    tfdt_box: None,
                    trun_boxes: vec![],
                    unknown_boxes: vec![],
                },
            ],
            unknown_boxes: vec![],
        };

        let encoded = moof.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = MoofBox::decode(&encoded)
            .expect("直前にエンコードした有効な MoofBox は必ずデコードできる");
        assert_eq!(decoded.traf_boxes.len(), 2);
        assert_eq!(decoded.traf_boxes[0].tfhd_box.track_id, 1);
        assert_eq!(decoded.traf_boxes[1].tfhd_box.track_id, 2);
        assert!(decoded.traf_boxes[0].tfdt_box.is_some());
        assert!(decoded.traf_boxes[1].tfdt_box.is_none());
    }

    /// MvexBox: 最小構成
    #[test]
    fn mvex_box_minimal() {
        let mvex = MvexBox {
            mehd_box: None,
            trex_boxes: vec![],
            unknown_boxes: vec![],
        };

        let encoded = mvex.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = MvexBox::decode(&encoded)
            .expect("直前にエンコードした有効な MvexBox は必ずデコードできる");
        assert!(decoded.mehd_box.is_none());
        assert!(decoded.trex_boxes.is_empty());
    }

    /// MvexBox: mehd と複数の trex
    #[test]
    fn mvex_box_full() {
        let mvex = MvexBox {
            mehd_box: Some(MehdBox {
                fragment_duration: 1000000,
            }),
            trex_boxes: vec![
                TrexBox {
                    track_id: 1,
                    default_sample_description_index: 1,
                    default_sample_duration: 1024,
                    default_sample_size: 0,
                    default_sample_flags: SampleFlags::new(0x01010000),
                },
                TrexBox {
                    track_id: 2,
                    default_sample_description_index: 1,
                    default_sample_duration: 1024,
                    default_sample_size: 0,
                    default_sample_flags: SampleFlags::new(0x02000000),
                },
            ],
            unknown_boxes: vec![],
        };

        let encoded = mvex.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = MvexBox::decode(&encoded)
            .expect("直前にエンコードした有効な MvexBox は必ずデコードできる");
        assert!(decoded.mehd_box.is_some());
        assert_eq!(
            decoded
                .mehd_box
                .expect("直前の is_some 検証で Some であることを確認済み")
                .fragment_duration,
            1000000
        );
        assert_eq!(decoded.trex_boxes.len(), 2);
        assert_eq!(decoded.trex_boxes[0].track_id, 1);
        assert_eq!(decoded.trex_boxes[1].track_id, 2);
    }

    /// BaseBox::box_type テスト
    #[test]
    fn fmp4_box_types() {
        use shiguredo_mp4::BoxType;

        assert_eq!(MoofBox::TYPE, BoxType::Normal(*b"moof"));
        assert_eq!(MfhdBox::TYPE, BoxType::Normal(*b"mfhd"));
        assert_eq!(TrafBox::TYPE, BoxType::Normal(*b"traf"));
        assert_eq!(TfhdBox::TYPE, BoxType::Normal(*b"tfhd"));
        assert_eq!(TrunBox::TYPE, BoxType::Normal(*b"trun"));
        assert_eq!(TfdtBox::TYPE, BoxType::Normal(*b"tfdt"));
        assert_eq!(SidxBox::TYPE, BoxType::Normal(*b"sidx"));
        assert_eq!(MvexBox::TYPE, BoxType::Normal(*b"mvex"));
        assert_eq!(MehdBox::TYPE, BoxType::Normal(*b"mehd"));
        assert_eq!(TrexBox::TYPE, BoxType::Normal(*b"trex"));
    }

    /// MoofBox の children テスト
    #[test]
    fn moof_box_children() {
        let moof = MoofBox {
            mfhd_box: MfhdBox { sequence_number: 1 },
            traf_boxes: vec![TrafBox {
                tfhd_box: TfhdBox {
                    track_id: 1,
                    base_data_offset: None,
                    sample_description_index: None,
                    default_sample_duration: None,
                    default_sample_size: None,
                    default_sample_flags: None,
                    duration_is_empty: false,
                    default_base_is_moof: true,
                },
                tfdt_box: None,
                trun_boxes: vec![],
                unknown_boxes: vec![],
            }],
            unknown_boxes: vec![],
        };

        let children: Vec<_> = moof.children().collect();
        assert_eq!(children.len(), 2); // mfhd + 1 traf
    }

    /// TfraBox: version = 0 の上限値ラウンドトリップ
    #[test]
    fn tfra_box_version0_max_boundaries() {
        let tfra = TfraBox {
            version: 0,
            track_id: u32::MAX,
            length_size_of_traf_num: 3,
            length_size_of_trun_num: 3,
            length_size_of_sample_num: 3,
            entries: vec![TfraEntry {
                time: u32::MAX as u64,
                moof_offset: u32::MAX as u64,
                traf_number: u32::MAX,
                trun_number: u32::MAX,
                sample_number: u32::MAX,
            }],
        };
        assert_eq!(tfra.full_box_version(), 0);

        let encoded = tfra.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = TfraBox::decode(&encoded)
            .expect("直前にエンコードした有効な TfraBox は必ずデコードできる");
        assert_eq!(decoded, tfra);
    }

    /// TfraBox: self.version = 0 でも time > u32::MAX で自動的に version = 1 に昇格する
    #[test]
    fn tfra_box_version_auto_promotion() {
        let tfra = TfraBox {
            version: 0,
            track_id: 1,
            length_size_of_traf_num: 0,
            length_size_of_trun_num: 0,
            length_size_of_sample_num: 0,
            entries: vec![TfraEntry {
                time: u32::MAX as u64 + 1,
                moof_offset: 0,
                traf_number: 1,
                trun_number: 1,
                sample_number: 1,
            }],
        };
        assert_eq!(
            tfra.full_box_version(),
            1,
            "time が u32::MAX を超えるので version は 1 に昇格する"
        );

        let encoded = tfra.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = TfraBox::decode(&encoded)
            .expect("直前にエンコードした有効な TfraBox は必ずデコードできる");
        assert_eq!(
            decoded.version, 1,
            "decode 側は書かれた版数 1 をそのまま self.version に戻す"
        );
        assert_eq!(decoded.entries, tfra.entries);
    }

    /// TfraBox: `length_size_of_*` = 0 の最小構成ラウンドトリップ
    #[test]
    fn tfra_box_length_size_zero() {
        let tfra = TfraBox {
            version: 0,
            track_id: 1,
            length_size_of_traf_num: 0,
            length_size_of_trun_num: 0,
            length_size_of_sample_num: 0,
            entries: vec![TfraEntry {
                time: 0,
                moof_offset: 0,
                traf_number: 0xFF,
                trun_number: 0xFF,
                sample_number: 0xFF,
            }],
        };

        let encoded = tfra.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = TfraBox::decode(&encoded)
            .expect("直前にエンコードした有効な TfraBox は必ずデコードできる");
        assert_eq!(decoded, tfra);
    }

    /// TfraBox: entries が空
    #[test]
    fn tfra_box_empty_entries() {
        let tfra = TfraBox {
            version: 0,
            track_id: 1,
            length_size_of_traf_num: 0,
            length_size_of_trun_num: 0,
            length_size_of_sample_num: 0,
            entries: vec![],
        };

        let encoded = tfra.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let (decoded, _) = TfraBox::decode(&encoded)
            .expect("直前にエンコードした有効な TfraBox は必ずデコードできる");
        assert_eq!(decoded, tfra);
    }
}

/// `PrftBox` の既知バイト列と意図的なエラーパスに関するテスト
mod prft_box {
    use shiguredo_mp4::{Decode, Encode, ErrorKind, FullBoxFlags, boxes::PrftBox};

    /// `PrftBox` version 0 のエンコード結果が既知のバイト列になり、デコードで元に戻ること
    #[test]
    fn prft_box_v0_known_bytes() {
        let prft = PrftBox {
            version: 0,
            flags: FullBoxFlags::new(0x000018),
            reference_track_id: 0x0102_0304,
            ntp_timestamp: 0x1122_3344_5566_7788,
            media_time: 0x89AB_CDEF,
        };
        let encoded = prft.encode_to_vec().expect("Vec への書き込みは失敗しない");

        let mut expected = Vec::new();
        expected.extend_from_slice(&28u32.to_be_bytes());
        expected.extend_from_slice(b"prft");
        expected.extend_from_slice(&[0, 0x00, 0x00, 0x18]);
        expected.extend_from_slice(&0x0102_0304u32.to_be_bytes());
        expected.extend_from_slice(&0x1122_3344_5566_7788u64.to_be_bytes());
        expected.extend_from_slice(&0x89AB_CDEFu32.to_be_bytes());
        assert_eq!(
            encoded, expected,
            "PrftBox version 0 のエンコード結果が既知のバイト列と一致しない"
        );

        let (decoded, size) = PrftBox::decode(&encoded)
            .expect("直前にエンコードした有効な PrftBox は必ずデコードできる");
        assert_eq!(
            size,
            encoded.len(),
            "decode の消費バイト数が入力長と一致しない"
        );
        assert_eq!(
            decoded, prft,
            "デコードした PrftBox がエンコード前の値と一致しない"
        );
    }

    /// `PrftBox` version 1 のエンコード結果が既知のバイト列になり、デコードで元に戻ること
    #[test]
    fn prft_box_v1_known_bytes() {
        let prft = PrftBox {
            version: 1,
            flags: FullBoxFlags::new(0),
            reference_track_id: 1,
            ntp_timestamp: 2,
            media_time: 0x0000_0001_0000_0002,
        };
        let encoded = prft.encode_to_vec().expect("Vec への書き込みは失敗しない");

        let mut expected = Vec::new();
        expected.extend_from_slice(&32u32.to_be_bytes());
        expected.extend_from_slice(b"prft");
        expected.extend_from_slice(&[1, 0, 0, 0]);
        expected.extend_from_slice(&1u32.to_be_bytes());
        expected.extend_from_slice(&2u64.to_be_bytes());
        expected.extend_from_slice(&0x0000_0001_0000_0002u64.to_be_bytes());
        assert_eq!(
            encoded, expected,
            "PrftBox version 1 のエンコード結果が既知のバイト列と一致しない"
        );

        let (decoded, size) = PrftBox::decode(&encoded)
            .expect("直前にエンコードした有効な PrftBox は必ずデコードできる");
        assert_eq!(
            size,
            encoded.len(),
            "decode の消費バイト数が入力長と一致しない"
        );
        assert_eq!(
            decoded, prft,
            "デコードした PrftBox がエンコード前の値と一致しない"
        );
    }

    /// `PrftBox` version 0 で 32 bit に収まらない media_time をエンコードできないこと
    #[test]
    fn prft_box_v0_large_media_time_is_invalid_input() {
        let prft = PrftBox {
            version: 0,
            flags: FullBoxFlags::new(0),
            reference_track_id: 1,
            ntp_timestamp: 2,
            media_time: u64::from(u32::MAX) + 1,
        };
        let err = prft
            .encode_to_vec()
            .expect_err("version 0 で 32 bit を超える media_time はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidInput);
    }

    /// `PrftBox` の flags が 24 bit を超える場合はエンコードできないこと
    #[test]
    fn prft_box_flags_exceed_24_bits_is_invalid_input() {
        let prft = PrftBox {
            version: 1,
            flags: FullBoxFlags::new(0x0100_0000),
            reference_track_id: 1,
            ntp_timestamp: 2,
            media_time: 3,
        };
        let err = prft
            .encode_to_vec()
            .expect_err("24 bit を超える flags を持つ PrftBox はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidInput);
    }

    /// 未対応 version の `PrftBox` と末尾に余分なバイトがある入力を拒否すること
    #[test]
    fn prft_box_invalid_version_and_trailing_bytes() {
        let mut invalid_version = Vec::new();
        invalid_version.extend_from_slice(&28u32.to_be_bytes());
        invalid_version.extend_from_slice(b"prft");
        invalid_version.extend_from_slice(&[2, 0, 0, 0]);
        invalid_version.extend_from_slice(&[0; 16]);
        let err = PrftBox::decode(&invalid_version)
            .expect_err("未対応 version の PrftBox はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidData);

        let prft = PrftBox {
            version: 1,
            flags: FullBoxFlags::new(0),
            reference_track_id: 1,
            ntp_timestamp: 2,
            media_time: 3,
        };
        let mut trailing = prft.encode_to_vec().expect("Vec への書き込みは失敗しない");
        let size = u32::from_be_bytes(
            trailing[..4]
                .try_into()
                .expect("box ヘッダーの size フィールドは 4 バイト"),
        );
        trailing[..4].copy_from_slice(&(size + 1).to_be_bytes());
        trailing.push(0);
        let err = PrftBox::decode(&trailing)
            .expect_err("末尾に余分なバイトがある PrftBox はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidData);
    }
}

/// `SsixBox` の既知バイト列と意図的なエラーパスに関するテスト
mod ssix_box {
    use shiguredo_mp4::{
        Decode, Encode, ErrorKind,
        boxes::{SsixBox, SsixRange, SsixSubsegment},
    };

    /// `SsixBox` のエンコード結果が既知のバイト列になり、デコードで元に戻ること
    #[test]
    fn ssix_box_known_bytes() {
        let ssix = SsixBox {
            subsegments: vec![SsixSubsegment {
                ranges: vec![
                    SsixRange {
                        level: 1,
                        range_size: 0x0000_0102,
                    },
                    SsixRange {
                        level: 2,
                        range_size: 0x0000_FFFE,
                    },
                ],
            }],
        };
        let encoded = ssix.encode_to_vec().expect("Vec への書き込みは失敗しない");

        let mut expected = Vec::new();
        expected.extend_from_slice(&28u32.to_be_bytes());
        expected.extend_from_slice(b"ssix");
        expected.extend_from_slice(&[0, 0, 0, 0]);
        expected.extend_from_slice(&1u32.to_be_bytes());
        expected.extend_from_slice(&2u32.to_be_bytes());
        expected.extend_from_slice(&[1, 0, 1, 2, 2, 0, 0xFF, 0xFE]);
        assert_eq!(
            encoded, expected,
            "SsixBox のエンコード結果が既知のバイト列と一致しない"
        );

        let (decoded, size) = SsixBox::decode(&encoded)
            .expect("直前にエンコードした有効な SsixBox は必ずデコードできる");
        assert_eq!(
            size,
            encoded.len(),
            "decode の消費バイト数が入力長と一致しない"
        );
        assert_eq!(
            decoded, ssix,
            "デコードした SsixBox がエンコード前の値と一致しない"
        );
    }

    /// `SsixBox` の range_count が 2 未満だとエンコードできないこと
    #[test]
    fn ssix_box_range_count_less_than_two_is_invalid_input() {
        let ssix = SsixBox {
            subsegments: vec![SsixSubsegment {
                ranges: vec![SsixRange {
                    level: 1,
                    range_size: 1,
                }],
            }],
        };
        let err = ssix
            .encode_to_vec()
            .expect_err("range_count が 2 未満の SsixBox はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidInput);
    }

    /// `SsixBox` のサブセグメントが空だとエンコードできないこと
    #[test]
    fn ssix_box_empty_subsegments_is_invalid_input() {
        let ssix = SsixBox {
            subsegments: vec![],
        };
        let err = ssix
            .encode_to_vec()
            .expect_err("サブセグメントが空の SsixBox はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidInput);
    }

    /// `SsixBox` の range_size が 24 bit を超えるとエンコードできないこと
    #[test]
    fn ssix_box_large_range_size_is_invalid_input() {
        let ssix = SsixBox {
            subsegments: vec![SsixSubsegment {
                ranges: vec![
                    SsixRange {
                        level: 1,
                        range_size: 0x0100_0000,
                    },
                    SsixRange {
                        level: 2,
                        range_size: 1,
                    },
                ],
            }],
        };
        let err = ssix
            .encode_to_vec()
            .expect_err("24 bit を超える range_size を持つ SsixBox はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidInput);
    }

    /// `SsixBox` の flags、未対応 version、末尾の余分なバイトを拒否すること
    #[test]
    fn ssix_box_invalid_flags_version_and_trailing_bytes() {
        let mut base = Vec::new();
        base.extend_from_slice(&28u32.to_be_bytes());
        base.extend_from_slice(b"ssix");
        base.extend_from_slice(&[0, 0, 0, 0]);
        base.extend_from_slice(&1u32.to_be_bytes());
        base.extend_from_slice(&2u32.to_be_bytes());
        base.extend_from_slice(&[1, 0, 1, 2, 2, 0, 0, 3]);

        let mut invalid_flags = base.clone();
        invalid_flags[8] = 0;
        invalid_flags[11] = 1;
        let err =
            SsixBox::decode(&invalid_flags).expect_err("flags が 0 でない SsixBox はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidData);

        let mut invalid_version = base.clone();
        invalid_version[8] = 1;
        let err = SsixBox::decode(&invalid_version)
            .expect_err("未対応 version の SsixBox はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidData);

        let mut trailing = base;
        let size = u32::from_be_bytes(
            trailing[..4]
                .try_into()
                .expect("box ヘッダーの size フィールドは 4 バイト"),
        );
        trailing[..4].copy_from_slice(&(size + 1).to_be_bytes());
        trailing.push(0);
        let err = SsixBox::decode(&trailing)
            .expect_err("末尾に余分なバイトがある SsixBox はエラーになる");
        assert_eq!(err.kind, ErrorKind::InvalidData);
    }
}

/// `mfra` の未知の子ボックスの保持と `mfro` の位置に関する単体テスト
mod mfra_unknown_boxes {
    use super::wrap_box;
    use shiguredo_mp4::{
        BaseBox, BoxSize, BoxType, Decode, Encode, ErrorKind,
        boxes::{MfraBox, MfroBox, TfraBox, UnknownBox},
    };

    /// `mfro` のバイト列を組み立てる
    fn mfro_bytes(size: u32) -> Vec<u8> {
        MfroBox { size }
            .encode_to_vec()
            .expect("Vec への書き込みは失敗しない")
    }

    /// `mfro` の後ろにある未知の子ボックスが decode で `unknown_boxes` に入り、
    /// encode で `mfro` の前に移ること
    #[test]
    fn unknown_child_after_mfro_is_kept_and_moved_before_mfro() {
        let free = wrap_box(b"free", &[b"abc"]);
        // 入力の mfra は通常ヘッダー 8 バイト、free、mfro 16 バイトからなる
        let input_size = 8 + free.len() + 16;
        // 入力の mfro.size は出力のバイト数と異なる値にして、encode で書き換わることを確認する
        let input = wrap_box(b"mfra", &[&mfro_bytes(0), &free]);
        assert_eq!(input.len(), input_size);

        let (decoded, consumed) = MfraBox::decode(&input).expect("mfra のデコードに失敗した");
        assert_eq!(consumed, input.len());
        assert_eq!(
            decoded.unknown_boxes,
            vec![UnknownBox {
                box_type: BoxType::Normal(*b"free"),
                box_size: BoxSize::U32(11),
                payload: b"abc".to_vec(),
            }],
            "mfro の後ろの未知の子ボックスが unknown_boxes に入らない"
        );
        assert_eq!(
            decoded.mfro_box.size, 0,
            "decode で入力の mfro.size が保持されない"
        );

        let encoded = decoded
            .encode_to_vec()
            .expect("デコードした mfra のエンコードに失敗した");
        let encoded_size = u32::try_from(encoded.len()).expect("出力の mfra は u32 に収まる大きさ");
        let expected = wrap_box(b"mfra", &[&free, &mfro_bytes(encoded_size)]);
        assert_eq!(
            encoded, expected,
            "encode で未知の子ボックスが mfro の前に移らない、または mfro.size が実サイズと一致しない"
        );
    }

    /// `mfro` の後ろにある 32 ビットの size=0 の未知の子ボックスが
    /// `ErrorKind::InvalidData` で拒否されること
    ///
    /// size=0 の未知の子ボックスを `mfro` の前に置くと、修正前でも残り全体を読み飛ばして
    /// `mfro` を見つけられず `InvalidData` になる。修正前後で差が出るよう、`mfro` の後ろに置く。
    #[test]
    fn size_zero_unknown_child_after_mfro_is_rejected() {
        // size フィールドを 0 にした free を mfro の後ろに置く
        let mut size_zero_free = vec![0u8; 8];
        size_zero_free[4..8].copy_from_slice(b"free");
        let input_size = 8 + size_zero_free.len() + 16;
        let input_size_u32 = u32::try_from(input_size).expect("入力の mfra は u32 に収まる大きさ");
        let input = wrap_box(b"mfra", &[&mfro_bytes(input_size_u32), &size_zero_free]);

        let err = MfraBox::decode(&input)
            .expect_err("size=0 の未知の子ボックスを含む mfra なのに Ok が返った");
        assert_eq!(
            err.kind,
            ErrorKind::InvalidData,
            "エラー種別が `InvalidData` ではない (reason={})",
            err.reason
        );
        assert_eq!(
            err.box_type,
            Some(MfraBox::TYPE),
            "エラーの box_type が mfra ではない"
        );
        assert!(
            err.reason.contains("size=0"),
            "エラー理由に size=0 が含まれない (reason={})",
            err.reason
        );
    }

    /// `mfro` を 2 つ含む `mfra` の decode で、`unknown_boxes` に `mfro` が入らず、
    /// 後の `mfro` が採用されること
    ///
    /// どちらの `mfro` が採用されたかを区別するため、異なる値 111 / 222 を入れる。
    /// decode は `mfro.size` の値をそのまま保持するため、実サイズと一致しなくても受理される。
    #[test]
    fn multiple_mfro_keeps_last_and_is_not_in_unknown_boxes() {
        let input = wrap_box(b"mfra", &[&mfro_bytes(111), &mfro_bytes(222)]);

        let (decoded, consumed) = MfraBox::decode(&input).expect("mfra のデコードに失敗した");
        assert_eq!(consumed, input.len());
        assert!(
            decoded.unknown_boxes.is_empty(),
            "mfro が unknown_boxes に入っている"
        );
        assert_eq!(decoded.mfro_box.size, 222, "後の mfro が採用されていない");
    }

    /// `MfraBox::children` が `tfra_boxes`、`unknown_boxes`、`mfro` の順に返し、
    /// `unknown_boxes` の子が `is_unknown_box()` で `true` になること
    #[test]
    fn children_returns_tfra_unknown_mfro_in_order() {
        let mfra = MfraBox {
            tfra_boxes: vec![TfraBox {
                version: 0,
                track_id: 1,
                length_size_of_traf_num: 0,
                length_size_of_trun_num: 0,
                length_size_of_sample_num: 0,
                entries: vec![],
            }],
            unknown_boxes: vec![UnknownBox {
                box_type: BoxType::Normal(*b"free"),
                box_size: BoxSize::U32(8),
                payload: vec![],
            }],
            mfro_box: MfroBox { size: 0 },
        };

        let children: Vec<_> = mfra.children().collect();
        assert_eq!(children.len(), 3, "children の数が合わない");
        assert_eq!(
            children[0].box_type(),
            TfraBox::TYPE,
            "children[0] が tfra ではない"
        );
        assert_eq!(
            children[1].box_type(),
            BoxType::Normal(*b"free"),
            "children[1] が unknown_boxes の子ではない"
        );
        assert!(
            children[1].is_unknown_box(),
            "unknown_boxes の子が is_unknown_box() で false になる"
        );
        assert_eq!(
            children[2].box_type(),
            MfroBox::TYPE,
            "children[2] が mfro ではない"
        );
    }
}
