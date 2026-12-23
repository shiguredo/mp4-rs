# `Fmp4FileDemuxer` のサンプルごとの `SampleEntry` clone によるメモリ増幅

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-fmp4-file-demuxer-sample-entry-clone
- Polished: 2026-12-22

## 目的

`Fmp4FileDemuxer` がメディアセグメントのサンプルを `PendingSample` に変換するとき、サンプルごとにサンプルエントリーを深く複製するのをやめ、初期化セグメントのペイロード長とサンプル数の積でメモリを消費しないようにする。

## 現状

`src/demux_fmp4_file.rs` の `Fmp4FileDemuxer::build_pending_samples` は、`TrackRuntime::inner_sample_entry` を全サンプル分 clone して `PendingSample::sample_entry` に格納する。`SampleEntry::Unknown` は任意長の `UnknownBox::payload` を保持するため、clone はペイロード全体のコピーになる。並べ替え後に取り出し順で変化したサンプルだけを残す処理はあるが、その時点で全サンプル分の clone が完了している。

issue 0140 では `Fmp4SegmentDemuxer` が 1 回で返す総サンプル数をメディアセグメントの入力バイト数以下に制限した。初期化セグメントにある `SampleEntry` の複製は対象外で、この制限では複製量を抑えられない。

例えば、映像トラックの `stsd` にペイロード長 P バイトの未知エントリーを 1 つ置く。`tfhd` の既定のサンプルサイズと尺をそれぞれ 1 にし、`TrunSamples::CountOnly(N)` の `trun` で `mdat` の N バイトを参照する。入力は P + N バイトにボックスのヘッダーなどの固定分を加えた大きさで、件数制限を満たす。それでも並べ替え直前の `PendingSample` が持つペイロードの複製は N × P バイトになる。P = 2,000、N = 20,000 なら 40,000,000 バイト（約 38.1 MiB）である。

## 設計方針

- `Fmp4SegmentDemuxer` が各サンプルについて解決済みの `sample_entry_index` を、公開 API を変えずにファイル側へ渡す。`PendingSample` と `TrackRuntime` はエントリーの実体ではなくインデックスを保持し、変更のたびに複製せず、内部 demuxer のトラック別 `sample_entries` を参照する。
- `Sample::sample_entry` は並べ替え後の取り出し順で、トラックごとの最初のサンプルと、直前に取り出した同じトラックのサンプルからエントリーの値が変わったときだけ返す。セグメント境界でも直前の状態を引き継ぐ。インデックスが異なっても `SampleEntry` の値が等しければ変更とはしない。
- テストでは、大きな未知サンプルエントリーと多数のサンプルを持つ入力で、サンプルエントリーの複製がサンプル数分発生しないことを、clone 回数または割り当て量の計測で確認する。

## 完了条件

- `build_pending_samples` が全サンプル分の `SampleEntry` clone を行わず、`PendingSample` がサンプルエントリーの実体を重複保持しない。
- 複数トラックの並べ替え、セグメントをまたぐ変更、値が等しい別インデックスへの切り替えで、`next_sample` の取り出し順と `sample_entry` の有無が既存の契約どおりになる。
- 上記の入力で、サンプル数 × サンプルエントリー長に比例する複製が発生しないことをテストで確認できる。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/demux_fmp4_segment.rs` の内部 `PendingSample` に、`checked_sample_entry_index` で検証済みの `sample_entry_index` を持たせ、公開 API を変えずにファイル側へ渡す `handle_media_segment_with_file_offset_pending` と `sample_entry` を `pub(crate)` で追加した。公開の `handle_media_segment` / `handle_media_segment_with_file_offset` は、処理本体を分離した `handle_media_segment_pending` の結果から従来どおり `Sample` を返す。エラー時の状態の書き戻しと `styp` の扱いは変えていない。
- `src/demux_fmp4_file.rs` の `PendingSample` をサンプルエントリーの添字だけを持つ形にし、`build_pending_samples` から `SampleEntry` の clone をなくした。`TrackRuntime` はトラックごとに最後に返したサンプルエントリーの添字を保持し、`build_sample` が同じ添字なら比較を省略し、値が等しい別添字なら通知せず、値が変わったときだけ内部の `sample_entries` への参照を返す。初期化時にファイル側と内部の demuxer の対応トラック順を確認する。
- `tests/test_demux_fmp4_file.rs` に、値が等しい別インデックスの切り替えを通知しない `same_sample_entry_at_different_indices_is_not_emitted_again`、映像と音声の複数トラックで並べ替えとトラックごとの通知を確認する `multiple_tracks_keep_sample_entry_state_and_retrieval_order`、ペイロード長が 2,000 バイトと 4,000 バイトの未知サンプルエントリーでメディアセグメント処理と全サンプル取り出しの割り当て量を差分計測する `pending_samples_do_not_duplicate_large_sample_entry` を追加した。既存の PBT と workspace のテスト、clippy、rustdoc が成功することを確認した。
- 公開ドキュメント、Wasm の JSON API のドキュメント、利用者向けスキルを、取り出し順とサンプルエントリーの通知、取り出し前の `handle_input` の契約に合わせて更新し、`CHANGES.md` の `## develop` に `[FIX]` を追加した。
