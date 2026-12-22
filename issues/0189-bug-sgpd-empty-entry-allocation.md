# `SgpdBox` の空エントリでメモリが 12 倍に増幅する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-sgpd-empty-entry-allocation
- Polished: {YYYY-MM-DD}

## 目的

`SgpdBox` がエントリを持たない長さ 0 のエントリを大量に含む場合に、4 バイトの `description_length` ごとに 48 バイトの `SgpdEntry` を確保するのを抑える。

## 現状

`src/boxes_cenc.rs` の `SgpdBox::decode` は、version 1 の `default_length == 0` のとき、各エントリの前に 4 バイトの `description_length` を持つ。`grouping_type` が `seig` 以外の場合は、各エントリを `SgpdEntry::Unknown` として保持する。`SgpdEntry` は `Seig(SeigEntry)` と `Unknown(Vec<u8>)` の列挙型で、64 bit 環境で 48 バイトである。最小 4 バイトの空エントリごとに 48 バイトを確保するので 12 倍になる。

`default_length` が 0 でない場合は `description_length` を持たず、エントリのペイロード長に従う。open / pending の issue に重複はない。

## 設計方針

- エントリ数に上限を設け、入力長と `SgpdEntry` のサイズから最大メモリを見積もって、上限を超える場合は `InvalidData` を返す。
- 必要ならエントリのペイロードを共有バッファの範囲として保持する。公開 API が変わる場合は `CHANGES.md` に `[CHANGE]` を記載する。
- 空の `Unknown` エントリを並べた入力で、確保メモリと拒否条件をテストする。

## 完了条件

- `default_length == 0` で空エントリを大量に並べた `SgpdBox` が、4 バイトごとに 48 バイトを確保する実装にならない。
- `seig` と `Unknown` のエントリ内容がデコード・エンコードで維持される。
- エントリ数の境界値と空エントリのテストが追加される。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
