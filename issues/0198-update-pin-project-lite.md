# yanked な `pin-project-lite` を更新する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/update-pin-project-lite
- Polished: {YYYY-MM-DD}

## 目的

`cargo audit` が報告する yanked な `pin-project-lite 0.2.18` を解消し、依存関係の警告をなくす。

## 現状

`cargo audit --no-fetch` は、`Cargo.lock` の `pin-project-lite 0.2.18` について `Warning: yanked` を返す。`pin-project-lite` は `futures 0.3.34` の依存で、`examples/transcode_wasm` の `futures` から参照される。

`pin-project-lite` の最新版は `0.2.19` である。脆弱性の報告はないが、yanked なバージョンを lockfile に残すと、再ビルド時の取得とサプライチェーンの確認に余計な調査が必要になる。open / pending の issue に重複はない。

## 設計方針

- `cargo update -p pin-project-lite` で `0.2.19` に更新する。解決できない場合は `futures` の更新も検討する。
- 直接依存を追加せず、lockfile の解決だけで更新する。
- `cargo audit --no-fetch` に yanked の警告が出ないこと、および `examples/transcode_wasm` のビルドが成功することを確認する。

## 完了条件

- `Cargo.lock` の `pin-project-lite` が yanked でないバージョンになる。
- `cargo audit --no-fetch` が yanked の警告を出さない。
- `cargo check --workspace` と `cargo build --release --target wasm32-unknown-unknown -p transcode_wasm` が成功する。
