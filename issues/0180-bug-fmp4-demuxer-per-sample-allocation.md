# `Fmp4SegmentDemuxer` の件数上限後もサンプルごとの固定費がメモリを増幅する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-fmp4-demuxer-per-sample-allocation
- Polished: {YYYY-MM-DD}

## 目的

`Fmp4SegmentDemuxer` と `Fmp4FileDemuxer` が、返すサンプル数に比例する構造体の確保と二重保持を抑え、1 MiB の入力から数百 MiB を確保しないようにする。

## 現状

issue 0140 は 1 回の呼び出しで返すサンプル総数を `data.len()` 以下に制限したが、1 サンプル当たりの固定費は制限していない。

- `src/demux_fmp4_segment.rs` の `PendingSample` は 160 バイトで、出力の `Sample` も 160 バイトである。`handle_media_segment_inner` は `pending_samples` を `Vec<Sample>` に変換する間、両方を同時に保持する。
- `src/demux_fmp4_file.rs` の `PendingSample` は 368 バイトで、内部 demuxer が返す `Vec<Sample>` も保持する。

64 bit 環境での型サイズからの試算では、入力 1 MiB、`CountOnly(1,048,576)` のサンプルを渡すと、segment demuxer は 160 MiB の `PendingSample` と 160 MiB の `Vec<Sample>`、file demuxer は 160 MiB の内部 `Vec<Sample>` と 368 MiB の `VecDeque<PendingSample>` を消費する。サンプルエントリーを全サンプル分 clone する問題（issue 0177）や暗号化情報の一括変換（issue 0179）を除いても、この固定費だけで元の 320〜528 倍に達する。

open / pending の issue に重複はない。

## 設計方針

- サンプル数の上限を `data.len()` だけで決めず、サンプル当たりの固定費と暗号化情報のサイズを入力長から見積もった資源予算で制限する。
- `PendingSample` と出力 `Sample` を二重に保持しないよう、並べ替えとサンプルエントリー解決の後に直接 `Sample` を構築するか、低コストな中間表現を使う。必要なら入力を逐次処理する API を検討する。
- 上限を超過した場合は `DemuxError::DecodeError(Error::invalid_data(...))` を返し、確保を先行させない。上限値は定数として文書化する。
- 入力 1 MiB に対する最大メモリ使用量を計測する回帰テストを追加する。

## 完了条件

- `CountOnly` のサンプル数が `data.len()` 以下であっても、入力長に対して過大なサンプル数ではサンプル数分の大きな確保を行わない、または上限超過としてエラーを返す。
- `Fmp4SegmentDemuxer` と `Fmp4FileDemuxer` の両方で、1 サンプル当たりの固定費が改善され、二重保持が解消される。
- 入力 1 MiB から 320〜528 MiB を確保する再現条件に対する回帰テストが追加される。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
