# `Mp4FileMuxer` の 512 MiB 予約が wasm のメモリを約 6 倍に増幅する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-mp4-file-muxer-reserved-moov-size
- Polished: {YYYY-MM-DD}

## 目的

wasm の `Mp4FileMuxer` で `reservedMoovBoxSize` を最大 512 MiB まで指定しても OOM / trap しにくいようにし、予約領域の不要なコピーをなくす。

## 現状

`wasm/src/mux_options.rs` の `MAX_RESERVED_MOOV_BOX_SIZE` は 512 MiB である。`wasm/src/mux.rs` の `Mp4FileMuxer::new` と `with_options` はこの値をそのまま受け取る。コアの `src/mux_mp4_file.rs` の `build_initial_boxes` は予約領域全体を `Vec<u8>` の free box として確保し、`build_head_boxes_bytes` は finalize 時に先頭領域を再構築する。`initial_boxes_bytes` は finalize 後も保持される。

wasm 側の `initialBoxes()` は `initial_boxes_bytes().to_vec()` を返し、`finalize()` は `offset_and_bytes_pairs()` の各値を `to_vec()` して `outputs` に保持する。

64 MiB の予約で計測すると、wasm のメモリサイズは構築後に 337,444,864 バイト、finalize 後に 404,619,264 バイトになった。`initialBoxes()` の返却値は 67,108,980 バイトである。512 MiB を指定した場合は wasm 側だけで約 3.1 GiB、JS 側に返却値を保持すると約 1 GiB になり、wasm32 の 4 GiB 空間を超える可能性が高い。

open / pending の issue に重複はない。

## 設計方針

- 予約領域を複数回コピーしない。初期化時の free box と finalize 時の head boxes の再構築をなくし、finalize 後は `initial_boxes_bytes` を保持し続けない。
- `initialBoxes()` で予約領域全体を 1 つの `Uint8Array` として返す API を維持する必要があるかを見直す。維持する場合は、実測に基づいて上限を 512 MiB より下げる。
- 予約サイズごとの wasm メモリ使用量を計測するテストを追加し、一定の予算内に収まることを確認する。

## 完了条件

- 64 MiB と上限値の予約で、wasm のメモリ使用量が計測され、以前の約 6 倍から削減される。
- `initialBoxes()` と `finalize()` が予約領域を必要以上にコピーしない。
- 予約サイズの境界値と上限超過のテストが成功する。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
- `wasm/scripts/build-wasm.sh node` と `node --test wasm/tests/wasm_api.test.mjs` が成功する。
