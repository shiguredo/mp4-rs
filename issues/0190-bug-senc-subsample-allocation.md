# サブサンプル付き `SencBox` のサンプルごとの固定費がメモリを増幅する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-senc-subsample-allocation
- Polished: {YYYY-MM-DD}
- Deps-Open: 0178, 0199

## 目的

サブサンプル暗号化フラグが立った `senc` で、サンプルごとに `SencSample` を実体化する固定費と、サブサンプルごとの `Vec` ヘッダーを抑える。

## 現状

`src/boxes_cenc.rs` の `SencBox::decode_with_iv_size` は、サブサンプル暗号化フラグが立っている場合、各サンプルに少なくとも 2 バイトの `subsample_count` を要求する。IV サイズが 0 の場合、最小入力は 2 バイト/サンプルになる。

各サンプルは `SencSample`（64 bit 環境で 48 バイト）として `Vec<SencSample>` に格納され、サブサンプルは `Vec<Subsample>` に格納される。サンプル数はペイロード長から制約されるが、2 バイトの入力に対して 48 バイトの `SencSample` を確保するため、サンプル当たりの固定費で 24 倍になる。

open / pending の issue に重複はない。

## 設計方針

- 0178 の `SencSamples::PerSample(Vec<SencSample>)` を、最終形の `SencSamples::PerSample(SencSampleList)` に置き換える。`SencSampleList` は IV の連続バッファ、サンプルごとの IV 開始位置と長さ、サブサンプルの連続バッファ、サンプルごとのサブサンプル開始位置と件数を保持し、サンプルごとに `Vec` ヘッダーを持たない。
- 0199 の `subsample_encryption` を使い、true の場合はサブサンプルが空のサンプルにも 2 バイトの `subsample_count` を保持する。`SencSample` は 1 サンプル分の情報を取り出す型として残し、保存には使わない。
- サンプル数とサブサンプル数に入力長由来の上限を設け、上限超過時は `InvalidData` を返す。
- `SencSamples::PerSample` の型変更を含む公開 API の変更になるため、`CHANGES.md` の `## develop` に `[CHANGE]` を記載し、サンプル IV とサブサンプルの内容が往復で維持されるテストを追加する。
- IV なし・サブサンプルなしの件数だけの形式は issue 0178 で扱う。

## 完了条件

- サブサンプル付き `senc` で、サンプル数分の `SencSample` とサブサンプル分の `Vec` ヘッダーを無制限に確保しない。サンプルごとの IV とサブサンプルは `SencSampleList` の共有バッファに格納する。
- サブサンプル暗号化フラグ、IV 長、サブサンプル数の組み合わせで、デコード後の値とエンコード結果が変わらない。
- サブサンプル暗号化フラグが立ち、全サブサンプルが空の入力でも、2 バイトの `subsample_count` とフラグが往復で維持される。
- 最小 2 バイト/サンプルの入力で、確保メモリのテストが追加される。
- `CHANGES.md` の `## develop` に `[CHANGE]` がある。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
