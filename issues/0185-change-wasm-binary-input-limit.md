# wasm のバイナリ入力 API に最大サイズの上限を設ける

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/change-wasm-binary-input-limit
- Polished: {YYYY-MM-DD}

## 目的

wasm の各バイナリ入力 API に上限を設け、上限を超える入力でコアのパースと追加の確保を始めないようにする。生成バインディングによる wasm への入力コピーは入力長に比例するため、上限値を文書化し、利用者がコピー前に確認できるようにする。

## 現状

`wasm/src/demux.rs` の `Mp4FileDemuxer::handle_input`、`wasm/src/fmp4_file_demux.rs` の `Fmp4FileDemuxer::handle_input`、`wasm/src/mp4_file_kind_detector.rs` の `Mp4FileKindDetector::handle_input`、`wasm/src/fmp4_segment_demux.rs` の `handle_init_segment` / `handle_media_segment` / `handle_media_segment_with_file_offset`、`wasm/src/fmp4_segment_mux.rs` の `create_media_segment` と `create_media_segment_with_sidx` の `sample_data`、`wasm/src/webcodecs.rs` の `build_sample_entry` の `key_chunk` に、長さの上限がない。8 MiB の上限は JSON 入力だけに適用される。

生成された JS バインディングは `Uint8Array` 引数全体を wasm メモリへコピーしてから Rust を呼ぶ。512 MiB の入力を渡すと、コピーだけで 512 MiB を追加確保し、コアのパース構造体や出力コピーがその上に重なる。

`js/src/node.js` とブラウザー向けの公開エントリーポイントは、生成バインディングを直接または再エクスポートで公開するだけで、公開ラッパー層を持たない。そのため、`passArray8ToWasm0` によるコピーの前に JS 側で長さを検査する経路はない。

open / pending の issue に重複はない。

## 設計方針

- API ごとに最大入力バイト数を定数化し、Rust の入口で長さを検査して `JsError` を返す。
- `js/src/node.js` とブラウザー向けの公開エントリーポイントは生成バインディングを直接公開するだけでラッパーを持たないため、この issue ではラッパーを追加しない。生成バインディングが `Uint8Array` を wasm メモリへコピーしてから Rust の検査が走ることを README に明記し、上限を超える入力を渡す前に利用者が `byteLength` を確認できるよう上限値を文書化する。
- 上限値は wasm32 の 4 GiB 空間と複数コピーを考慮して決め、README と型定義に記載する。
- 上限を超える入力では、少なくとも内部のパースと追加の確保を行わない。

## 完了条件

- 各バイナリ入力 API で、`Mp4FileKindDetector::handle_input` と `webCodecsSampleEntry` の `key_chunk` を含め、上限を超える入力に `JsError` を返す。
- 上限値と、生成バインディングがコピー後に Rust で長さを検査することを README に記載する。
- 上限値と、上限を超える入力で確保されるメモリの計測結果がテストに反映される。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
- `wasm/scripts/build-wasm.sh node` と `node --test wasm/tests/wasm_api.test.mjs` が成功する。
