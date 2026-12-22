# `HvccBox` のゼロ長 NALU でメモリが 12 倍に増幅する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-hvcc-zero-length-nalu-allocation
- Polished: {YYYY-MM-DD}

## 目的

ゼロ長 NALU を大量に含む `hvcC` で、2 バイトの長さフィールドごとに 24 バイトの `Vec<u8>` ヘッダーを確保するのを抑える。

## 現状

`src/boxes_sample_entry.rs` の `HvccBox::decode` は、各 NALU を `Vec<u8>` に読み、`HvccNalUintArray::nalus` に格納する。NALU の長さは 2 バイトで、ゼロ長 NALU なら入力は 2 バイト、出力の `Vec<u8>` は 24 バイトのヘッダーを持つ。

最大 255 配列 × 65,535 NALU で、約 33 MiB の入力から約 400 MiB の `Vec` ヘッダーを確保できる。NALU の長さが 0 の場合にサンプル当たりの固定費が入力長から大きく乖離する。open / pending の issue に重複はない。

## 設計方針

- NALU の総数に上限を設け、入力長から決まる範囲を超えた場合は `InvalidData` を返す。上限値は定数として文書化する。
- 必要なら NALU を共有バッファの範囲として保持する表現に変更し、ゼロ長 NALU ごとに `Vec` を確保しないようにする。公開 API が変わる場合は `CHANGES.md` に `[CHANGE]` を記載する。
- ゼロ長 NALU を大量に含む入力で、確保メモリと拒否条件をテストする。

## 完了条件

- ゼロ長 NALU を大量に含む `hvcC` で、入力長に対する NALU ごとの固定費が削減されるか、上限超過として `InvalidData` を返す。
- 通常の NALU 配列のデコード・エンコード結果が変わらない。
- NALU 数の境界値とゼロ長 NALU のテストが追加される。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
