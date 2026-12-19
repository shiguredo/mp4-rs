# fMP4 の `traf` サンプル数合計が 32-bit 環境でオーバーフローする

- Created: 2026-12-19
- Completed: 2026-12-19
- Branch: feature/fix-sbgp-sample-count-total
- Polished: {YYYY-MM-DD}

## 目的

`Fmp4SegmentDemuxer` が `traf` のサンプル数を計算するときに、複数の `trun` の `sample_count` の合計が 32-bit の `usize` を超えてオーバーフローしないようにする。この値は `sbgp` の `sample_count` 合計との比較と、その後のサンプル走査の件数に使われる。

## 現状

- `handle_media_segment_inner` は `traf.trun_boxes.iter().map(trun_sample_count).sum::<usize>()` で `traf` のサンプル数を計算している。`sum::<usize>()` はオーバーフローを検査しない。
- `TrunBox::decode` はサンプル行を持たない `trun` について 1 個あたり最大 16,777,216 サンプルを受理する。32-bit ターゲットでは、16,777,216 サンプルの `trun` を 256 個並べると合計が 2^32 となり、`usize` があふれる。
- debug ビルドでは panic し、release ビルドでは 0 に巻き戻る。巻き戻った値は `resolve_seig_sample_group` の `sbgp` 合計一致検査に渡される。
- この値は issue 0171 の `sbgp` 合計一致検証の前提にもなっている。

## 設計方針

- `traf` のサンプル数合計を `checked_add` で計算し、オーバーフローした場合は `DemuxError::DecodeError(Error::invalid_data(...))` を返す。
- 合計を計算する処理を関数に切り出し、`trun_sample_count` を 1 回ずつ足すときのオーバーフローを検査する。
- 32-bit 環境で 256 個の `trun` (各 16,777,216 サンプル) を合計する入力が `InvalidData` になるテストを追加する。
- issue 0171 と同じ `sbgp` のサンプル数検証の経路で直すため、`feature/fix-sbgp-sample-count-total` ブランチで対応する。
- `CHANGES.md` の `## develop` に、`traf` のサンプル数合計のオーバーフローを防ぐ `[FIX]` を追加する。

## 完了条件

- 32-bit 環境で `traf` のサンプル数合計が `usize` を超える入力が、panic せず `InvalidData` になる。
- 64-bit 環境でも `checked_add` によるオーバーフロー検査が入っている。
- 32-bit 環境で 256 個の `trun` を持つ `traf` のテストが成功する。
- 既存の `sbgp` 合計一致のテストが成功する。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `handle_media_segment_inner` で `traf` のサンプル数を計算するときに、`trun_sample_count` の合計を `checked_add` で計算する `checked_traf_sample_count` / `checked_sum_sample_counts` を使うようにした。合計が `usize` の上限を超える場合は `DemuxError::DecodeError(Error::invalid_data("traf sample count total overflow"))` を返す。
- `src/demux_fmp4_segment.rs` の単体テストに、`sample_count` の合計が `usize` の上限を超える場合に `InvalidData` になるテストを追加した。
- `tests/test_demux_fmp4_segment.rs` に、32-bit 環境で 256 個の `trun` (各 16,777,216 サンプル) を持つ `traf` が `InvalidData` になるテストを追加した。
- `CHANGES.md` の `## develop` に `[FIX]` を追加した。`cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功することを確認した。
