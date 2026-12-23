# `HvccBox` がゼロ長 NALU の長さ欄に対して 12 倍の要素領域を使う

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-hvcc-zero-length-nalu-allocation
- Polished: 2026-12-22

## 目的

`hvcC` 1 個で保持する NAL ユニット（NALU）の総数を制限し、空要素が多い場合も `Vec<u8>` の管理情報に使う領域を一定量以下に抑える。

## 現状

ISO/IEC 14496-15:2022 8.3.2.1.2〜8.3.2.1.3 では、設定レコードの `numOfArrays` は 8 ビット、配列ごとの `numNalus` と各 `nalUnitLength` は 16 ビットである。映像サンプル内の長さ欄の幅を決める `lengthSizeMinusOne` とは別である。`nalUnit` は VPS / SPS / PPS / 宣言的な SEI のいずれかを格納する。以下のゼロ長要素は現行のボックス処理が受理する入力であり、規格に適合する NALU の例ではない。

`src/boxes_sample_entry.rs` の `HvccBox::decode` は各本体を `to_vec()` し、`HvccNalUintArray::nalus` に追加する。空なら本体用の確保はないが、x86_64 Linux、rustc 1.95.0 では 2 バイトの長さ欄に対して外側の `Vec` に 24 バイトの要素が 1 個必要になる。12 倍はこの比であり、余剰容量やプロセス全体のメモリ使用量を含めない。

フィールド幅から計算すると最大 `N = 255 × 65,535 = 16,711,425` 件。全件が空なら通常ヘッダー 8 バイト、設定の固定部 23 バイト、配列ごとに 3 バイトを含めて `8 + 23 + 3 × 255 + 2N` = 33,423,646 バイト（約 31.9 MiB）に対し、要素だけで `24N` = 401,074,200 バイト（約 382.5 MiB）になる。入力長を 2 で割った件数を上限にしても、全件に長さ欄があるためこの例は通る。issue 0151 は設定の受け渡し、0195 は Wasm の配列一般の事前検査であり、`hvcC` 単位の総数制限とは重複しない。

## 設計方針

- `HvccBox::MAX_TOTAL_NALUS` を `5 × 65,535 = 327,675` 件とする。VPS、SPS、PPS、prefix SEI、suffix SEI の 5 種類それぞれに 1 配列分を確保できる値を目安にした本ライブラリの制限であり、規格上の総数上限でも配列数を 5 とする制限でもない。種類の重複や本体長によらず全配列の合計で判定する。従来は表現できた非空の入力も上限超過なら拒否する。
- decode は配列ごとに `numNalus` を読んだ直後に累計を検査し、上限超過ならその配列の長さ欄を読む前に `InvalidData` を返す。上限内では従来どおり `Vec::new()` から始め、各要素の長さ欄と本体の境界を確認してから `push` する。宣言件数に基づく事前確保はしない。既存の長さ欄不足・本体超過のエラーを保つ。
- 公開型 `HvccNalUintArray::nalus` は `Vec<Vec<u8>>` のまま、配列 0 個、要素 0 個の配列、ゼロ長の要素は区別して保持する。`bitstream::h265` の NAL ヘッダー検証は変更しない。`HvccBox::encode` は配列数・配列ごとの件数・本体長の既存制限に加えて総数を検査し、超過は `InvalidInput` とする。自分で書いた設定が総数制限で読めなくなるのを防ぐ。
- `wasm/src/sample_entry/hevc.rs` の `parse_json` でも同じ公開定数を参照し、各 `units` の件数検査後、`try_into()` の前に累計超過を JSON エラーにする。`HvccBox` の doc と `wasm/README.md` の上限表に別々の制限として示し、`CHANGES.md` の `## develop` に `[FIX]` で受理範囲の変更と上限値、公開定数の追加を記載する。

## 完了条件

- `tests/test_boxes_sample_entry.rs` で、ゼロ長要素が 65,535 件の配列 5 個は往復し、全配列の `nalus.len()` の合計が 327,675 になる。上記環境で管理情報は `327,675 × 24` = 7,864,200 バイト（約 7.5 MiB）。別途 `capacity()` の合計に要素サイズを掛けて余剰を含む容量を記録し、件数との一致は要求しない。6 配列目が空なら受理し、1 件なら decode は `InvalidData`、encode は `InvalidInput`。超過配列に長さ欄がない場合も総数超過が先に報告される。
- 配列なし、空配列、空と非空の混在、通常の VPS / SPS / PPS の値・順序・再エンコード結果を維持する。長さ欄の切り詰めと既存の本体境界試験、`pbt/tests/prop_codec_boxes.rs` の往復試験が成功する。
- Wasm では `hev1` / `hvc1` の `units` 合計が上限ちょうどなら受理、1 件超過なら拒否する。既存の `test_json_to_hevc_empty_nalu_element_roundtrip` が成功し、上記の doc・上限表・変更履歴が更新されている。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
