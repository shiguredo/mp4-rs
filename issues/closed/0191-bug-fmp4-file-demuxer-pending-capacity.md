# `Fmp4FileDemuxer` の `VecDeque` がドレイン後もサンプル数分の容量を保持する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-fmp4-file-demuxer-pending-capacity
- Polished: 2026-12-22

## 目的

`Fmp4FileDemuxer` が `next_sample` で全サンプルを取り出した後も、`pending_samples` が確保した容量を保持し続けないようにする。

## 現状

`src/demux_fmp4_file.rs` の `Fmp4FileDemuxer.pending_samples` は `VecDeque<PendingSample>` で、`next_sample` は `pop_front` で要素を取り出すだけである。`VecDeque` は空になっても容量を自動で解放しない。

未知のサンプルエントリー（ペイロード 2,000 バイト）を持つ同一トラックで、20,000 件と 1 件のメディアセグメントを順に処理した。先頭の `trun` は `CountOnly(20_000)` で、`tfhd` の既定サイズと継続時間はともに 1 とした。現行の `read_media_segment` は `extend` でキューに追加する。各セグメントの最後の 1 件を取り出した直後も EOF 確認後も、キューの長さは 0、容量は 20,000 件だった。

0177 適用前の x86_64 Linux、rustc 1.95.0 では `PendingSample` は 368 バイトなので、キューが保持する要素用の領域は 20,000 × 368 = 7,360,000 バイト（約 7.02 MiB）。容量が 1,048,576 件なら 368 MiB になる。これは RSS ではなく、エントリーの参照先も含まない。0177 はエントリーの複製、0180 は展開件数とキューへの転送を扱い、最後の取り出し後の解放は扱わない。

## 設計方針

- `next_sample` の `pop_front()` が成功し、残りが 0 件なら `build_sample(pending)` を呼ぶ前に `pending_samples` を `VecDeque::new()` に置き換える。次の呼び出しや EOF 判定まで解放を待たない。未出力の要素がある間は縮小しない。
- 公開 API、トラックごとのエントリー情報、入力要求とエラーの扱いは変更しない。0180 で並べ替えた `Vec` の領域をキューに引き渡す場合も、最後の取り出しで解放する。

## 完了条件

- `src/demux_fmp4_file.rs` 内の単体テストで、上記の 2 セグメントを含む実際の fMP4 を `required_input` に従って渡す。最初の 20,000 件がキューに入った時点で `capacity() >= 20_000`、残り 1 件で容量が変わらず `required_input()` が `None` であることを確認する。
- 各セグメントの最後の `Some` を受け取り、返却値の借用を終えた直後、次の入力や `next_sample` の前に `len() == 0` かつ `capacity() == 0` となる。保持量は `capacity() × size_of::<PendingSample>()` で判定し、RSS の減少や特定環境の型サイズを合否条件にしない。
- 同一エントリー、各 1 バイト、継続時間 1、開始 DTS を 0 と 20,000 とした入力で、タイムスタンプは 0〜20,000 の順、データ位置と内容は入力に一致し、`sample_entry` は先頭の 1 件だけに付く。EOF で `Ok(None)` となる。既存の `sample_entry_follows_retrieval_order_across_segments` も成功する。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/demux_fmp4_file.rs` の `Fmp4FileDemuxer::next_sample` で、`pending_samples.pop_front()` が成功し、残りが 0 件になったなら `build_sample(pending)` を呼ぶ前に `self.pending_samples = VecDeque::new()` に置き換えるようにした。未出力のサンプルが残っている間は容量を縮小しない。公開 API、トラックごとのエントリー情報、入力要求とエラーの扱いは変えていない。0180 で並べ替えた `Vec` の領域をキューに引き渡す経路も、各メディアセグメントの最後の 1 件の取り出しで解放される。
- `src/demux_fmp4_file.rs` 内に `#[cfg(all(test, not(miri)))] mod tests` を追加した。20,000 件の保留サンプルを確保するため Miri では実行しない理由をコメントに残す。テストでは `Fmp4SegmentMuxer` と moof の書き換えで、未知サンプルエントリー (ペイロード 2,000 バイト) を持つ同一トラックの 2 セグメントを組み立てる。1 セグメント目は `trun` を `CountOnly(20_000)`、`tfhd` の既定サイズと継続時間を 1、`tfdt` の開始 DTS を 0 にし、`mdat` に 20,000 バイトのパターンを追加する。2 セグメント目は 1 件、開始 DTS を 20,000 にし、`mdat` に 1 バイトを追加する。全体を `required_input()` に従って `handle_input` に渡す。
- テストでは、1 セグメント目がキューに入った時点で `len() == 20,000`、`capacity() >= 20,000` (実測 `capacity = 32,768`、`32,768 × size_of::<PendingSample>() = 5,242,880` バイト) を確認した。19,999 件を取り出した残り 1 件で容量が変わらず、`required_input()` が `None` であることを確認した。各セグメントの最後の `Some` を受け取り、返却値の借用を終えた直後、次の入力や `next_sample` の前に `len() == 0` かつ `capacity() == 0`、保持量 0 バイトになることを確認した。
- 20,000 件のタイムスタンプが 0〜20,000 の順になること、データ位置と 1 バイトの内容が入力に一致すること、`sample_entry` が先頭の 1 件だけに付くこと、EOF で `Ok(None)` になることを確認した。既存の `sample_entry_follows_retrieval_order_across_segments` も成功する。
- `Fmp4FileDemuxer` と `next_sample` の doc、`skills/shiguredo-mp4/SKILL.md`、`CHANGES.md` の `## develop` にある `[FIX]` に、各メディアセグメントの最後の保留サンプルを取り出した直後にキューの領域を解放することを記載した。
