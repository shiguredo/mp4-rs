# `SencBox` の IV なし `sample_count` で 48 MiB を確保する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-senc-zero-iv-sample-count-allocation
- Polished: {YYYY-MM-DD}
- Deps-Open: 0199

## 目的

`SencBox` がサンプルごとの IV やサブサンプルを持たない場合に、`sample_count` の値だけでサンプル数分の要素を確保しないようにし、入力サイズから大きく乖離したメモリ消費を防ぐ。

## 現状

`src/boxes_cenc.rs` の `SencBox::decode_with_iv_size` は、`per_sample_iv_size` が 0 でサブサンプル暗号化フラグが立っていない場合、`sample_count` の上限を `MAX_SAMPLES_WITHOUT_AUX_INFO`（1,048,576）まで許容する。各サンプルは `SencSample` を `Vec` に push されるため、入力には IV もサブサンプルもないのに、16 バイトの `senc` から 48 バイト × 1,048,576 = 48 MiB を確保する。

一時クレートで、IV サイズ 0、サブサンプルなし、`sample_count = 1,048,576` の 16 バイトの `senc` を `SencBox::decode_with_iv_size` に渡したところ、RSS が 2,528 KiB から 51,848 KiB に増加した。

`SencBox::samples` は `Vec<SencSample>` で、1 サンプル分の最小入力が 0 バイトのケースでもサンプル数分の要素を実体化する。issue 0126 は `TrunBox` でサンプルごとのフィールドがないランを件数だけの形式にしたが、`senc` の IV なしのケースは同じ扱いになっていない。open / pending の issue に重複はない。

## 設計方針

- `SencBox` の `samples` を `SencSamples` に変更し、件数だけの形式を `SencSamples::CountOnly(u32)`、サンプルごとの形式を `SencSamples::PerSample(...)` とする。最終形は 0190 が定義する `SencSamples::PerSample(SencSampleList)` とし、0178 では中間として `SencSamples::PerSample(Vec<SencSample>)` を導入してよい。0190 がこの型を置き換える。
- IV なし・サブサンプルなし（`senc` の flags 0）の入力は件数だけを保持し、要素を 1 個ずつ確保しない。IV あり、またはサブサンプル暗号化フラグが立っている入力はサンプルごとの情報を保持する。0199 で保持するフラグが true の場合は、サブサンプルが空のサンプルにも `subsample_count` の 2 バイトを保持する。
- `SencBox` のフラグは 0199 で保持する。`CountOnly` は `per_sample_iv_size == 0` かつサブサンプル暗号化フラグが立っていない場合にだけ使う。
- 公開 API の型変更になるため、利用側の影響を確認し、`CHANGES.md` の `## develop` に `[CHANGE]` を記載する。
- デコードとエンコードの往復で `sample_count` が維持されるテストを追加する。

## 完了条件

- IV なし・サブサンプルなしの 16 バイトの `senc` を `SencBox::decode_with_iv_size` に渡しても、サンプル数分の `SencSample` を確保せず、`SencSamples::CountOnly` で保持する。
- 件数だけの形式で `sample_count` が維持され、再エンコードで同じ `senc` になる。
- IV あり・サブサンプルありの形式は既存の拒否条件を変えず、既存テストが成功する。サブサンプル暗号化フラグが立ち、全サブサンプルが空の入力も `PerSample` として往復できる。
- `CHANGES.md` の `## develop` に `[CHANGE]` がある。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
