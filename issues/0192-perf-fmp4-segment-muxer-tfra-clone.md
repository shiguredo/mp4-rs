# `Fmp4SegmentMuxer` が毎セグメントで `tfra_entries` と `tracks` を clone する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-fmp4-segment-muxer-tfra-clone
- Polished: {YYYY-MM-DD}

## 目的

セグメント数が増えると `tfra_entries` の clone 量が 2 乗で増えるのを避け、長寿命の muxer で時間と一時メモリが膨らまないようにする。

## 現状

`src/mux_fmp4_segment.rs` の `Fmp4SegmentMuxer::build_media_segment_bytes` は、状態を確定する前に `self.tracks.clone()` と `self.tfra_entries.clone()` を実行する。`tfra_entries` はトラックごとに同期サンプルを含むセグメントのエントリーを保持し、セグメントごとに増える。毎回全履歴を clone するため、セグメント数 n に対して総コピー量が O(n^2) になる。`tracks` の clone はサンプルエントリーを含む。

`tfra_entries` は `mfra_bytes()` で出力するために必要だが、ミューテーションのロールバックのために全体を clone する必要はない。同様の一時確保が `Fmp4SegmentMuxer` のセグメント生成ごとに発生する。

open / pending の issue に重複はない。

## 設計方針

- 状態の clone をやめ、変更を差分として構築し、検証に成功した時点で確定する。`tfra_entries` は追加するエントリーだけを保持してから末尾に追記するか、既存履歴を `Arc` などで共有する。
- エラー時に状態を変えないという現在の契約を維持する。
- セグメント数を増やしたときのコピー量と時間を計測するテストを追加する。

## 完了条件

- セグメント生成ごとに `tfra_entries` の全履歴を clone しない。
- エラーを返した場合も、`tracks` と `tfra_entries` の状態が呼び出し前のままである。
- セグメント数に比例する追加コピー量が O(n) に収まることをテストで確認できる。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
