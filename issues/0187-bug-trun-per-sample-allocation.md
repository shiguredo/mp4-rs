# `TrunBox` のサンプル行ごとの固定費でメモリが 10 倍に増幅する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-trun-per-sample-allocation
- Polished: {YYYY-MM-DD}

## 目的

サンプル行を持つ `trun` のデコードで、最小 4 バイトの入力行に対して `TrunSample` が 40 バイトになり、10 倍のメモリを確保するのを抑える。

## 現状

`src/boxes_fmp4.rs` の `TrunSample` は、duration / size / flags / composition_time_offset をそれぞれ `Option` で保持し、64 bit 環境で 40 バイトである。`TrunBox::decode` は `TrunSamples::PerSample(Vec<TrunSample>)` に各行を実体化する。1 サンプル行の最小入力は 4 バイト（いずれか 1 フィールドのフラグだけが立つ場合）なので、入力の 10 倍になる。

issue 0126 はサンプルごとのフィールドがない `CountOnly` 形式を導入したが、`PerSample` 形式は入力長に対して 10 倍の固定費を払い続ける。open / pending の issue に重複はない。

## 設計方針

- `TrunSamples::PerSample` の表現を、`tr_flags` に対応する列ごとの `Vec` と行数の組にする。存在しないフィールドの列は確保しない。
- `TrunSample` を返す既存 API は、必要ならイテレーターやメソッドに置き換え、公開 API が変わる場合は `CHANGES.md` に `[CHANGE]` を記載する。
- 各行に 1 フィールドだけがある入力と全フィールドがある入力で、デコード後の値とエンコード結果が一致することをテストする。

## 完了条件

- 1 サンプル行の最小入力が 4 バイトの `PerSample` 形式で、`TrunSample` を 40 バイトずつ確保する実装にならない。
- 全フィールドの有無の組み合わせで、`TrunBox` のデコード・エンコードの往復結果が変わらない。
- 入力行数とフィールド構成の組み合わせに対するメモリ使用量のテストが追加される。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
