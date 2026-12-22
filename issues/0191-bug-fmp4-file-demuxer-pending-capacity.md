# `Fmp4FileDemuxer` の `VecDeque` がドレイン後もサンプル数分の容量を保持する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-fmp4-file-demuxer-pending-capacity
- Polished: {YYYY-MM-DD}

## 目的

`Fmp4FileDemuxer` が `next_sample` で全サンプルを取り出した後も、`pending_samples` が確保した容量を保持し続けないようにする。

## 現状

`src/demux_fmp4_file.rs` の `Fmp4FileDemuxer.pending_samples` は `VecDeque<PendingSample>` で、`next_sample` は `pop_front` で要素を取り出すだけである。`VecDeque` は空になっても容量を自動で解放しない。

一時クレートで、P = 2,000 バイトの未知サンプルエントリーと N = 20,000 サンプルを持つ入力をドレインしたところ、RSS が計測前 4,016 KiB から 11,324 KiB になり、約 7.3 MiB が残った。1,048,576 サンプルでは約 368 MiB の試算になる。

open / pending の issue に重複はない。

## 設計方針

- `pending_samples` が空になった時点で `shrink_to_fit` するか、新しい空の `VecDeque` に置き換える。
- セグメントをまたいで容量を再利用する設計にする場合は、最大容量を明示し、アイドル時に解放する。
- ドレイン後のメモリ使用量を計測する回帰テストを追加する。

## 完了条件

- `next_sample` で全サンプルを取り出した後、`pending_samples` がサンプル数分の容量を保持しない。
- 次のメディアセグメントを処理しても、既存の取り出し順とサンプル内容が変わらない。
- ドレイン後の容量とメモリ使用量のテストが追加される。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
