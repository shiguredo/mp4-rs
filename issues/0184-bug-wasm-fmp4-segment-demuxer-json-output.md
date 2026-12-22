# `Fmp4SegmentDemuxer` の wasm API が全サンプルを一括 JSON 化する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-wasm-fmp4-segment-demuxer-json-output
- Polished: {YYYY-MM-DD}

## 目的

wasm の `Fmp4SegmentDemuxer` が、1 MiB のメディアセグメントから 1,048,576 サンプルを返すような入力で、数百 MiB の出力 JSON を構築しないようにする。

## 現状

`wasm/src/fmp4_segment_demux.rs` の `handle_media_segment` と `handle_media_segment_with_file_offset` は、`fmt_sample_array(&samples)` の結果を 1 本の JSON 文字列で返す。`wasm/src/track.rs` の `fmt_sample_array` はサンプルごとに JSON オブジェクトを配列化し、サンプル数と出力長の上限はない。

コアの `Fmp4SegmentDemuxer` は issue 0140 で返すサンプル総数を `data.len()` 以下に制限しているが、1 MiB の入力で 1,048,576 サンプルを返すことは許容される。64 bit 環境での型サイズからの試算では、`Vec<Sample>` が約 160 MiB、サンプル当たり約 130 バイトの JSON が約 130 MiB になる。

open / pending の issue に重複はない。

## 設計方針

- 一括返却 API に最大サンプル数と最大 JSON バイト数を設ける。ページング / 逐次返却 API の追加はこの issue の対象外とする。
- 上限超過時は、全サンプル分の JSON を構築する前に `JsError` を返す。`wasm/src/track.rs` の `fmt_sample_array` は、文字列を確保せずに長さだけを数える `fmt::Write` 実装で先にフォーマットし、上限を超えたら途中で数えるのをやめる。上限内の場合だけ、数えた長さで `String` を確保して再度フォーマットする。上限値は README に記載する。
- 既存の `handleMediaSegment` の互換性を維持するため、上限超過時は `JsError` を返し、返却形式は変えない。
- 1 MiB の入力から 1,048,576 サンプルを返すケースで、出力長と wasm メモリ使用量を計測するテストを追加する。

## 完了条件

- 1 MiB の入力から 1,048,576 サンプルを返すケースで、無制限に大きな JSON を構築しない。
- 上限超過時に全サンプル分の JSON を構築する前に `JsError` を返す。
- 出力長と wasm メモリ使用量のテストが追加され、上限値が README に記載される。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
- `wasm/scripts/build-wasm.sh node` と `node --test wasm/tests/wasm_api.test.mjs` が成功する。
