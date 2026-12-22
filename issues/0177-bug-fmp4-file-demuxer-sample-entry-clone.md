# `Fmp4FileDemuxer` のサンプルごとの `SampleEntry` clone によるメモリ増幅

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-fmp4-file-demuxer-sample-entry-clone
- Polished: {YYYY-MM-DD}

## 目的

`Fmp4FileDemuxer` がメディアセグメントのサンプルを `PendingSample` に変換するとき、サンプルごとにサンプルエントリーを深く複製するのをやめ、初期化セグメントのペイロード長とサンプル数の積でメモリを消費しないようにする。

## 現状

`src/demux_fmp4_file.rs` の `Fmp4FileDemuxer::build_pending_samples` は、`TrackRuntime::inner_sample_entry` を全サンプル分 clone して `PendingSample::sample_entry` に格納する。`SampleEntry::Unknown` は任意長の `UnknownBox::payload` を保持するため、clone はペイロード全体のコピーになる。並べ替え後に取り出し順で変化したサンプルだけを残す処理はあるが、その時点で全サンプル分の clone が完了している。

`Fmp4SegmentDemuxer` の総サンプル数上限（issue 0140）は `sample_count <= data.len()` だけを検査し、サンプルエントリー長は考慮しない。そのため、初期化セグメントのサンプルエントリーを P バイト、メディアセグメントのサンプル数を N とすると、入力全体が P + N バイトでも N × P バイトを複製できる。

一時クレートで `Fmp4FileDemuxer` に、P = 2,000 バイトの未知サンプルエントリーと、`CountOnly` の `trun` による N = 20,000 サンプルを渡したところ、入力合計 22,521 バイトに対してピーク RSS が 4,016 KiB から 53,484 KiB に増加した。複製される payload だけで 38.1 MiB である。

issue 0140 は「`SampleEntry` をサンプルごとに clone する処理は本 issue では扱わない」とスコープ外にしている。open / pending の issue に重複はない。

## 設計方針

- `PendingSample` に `SampleEntry` の実体を持たせず、サンプルエントリーのインデックスまたは共有参照だけを保持する。
- 内部 demuxer が返すサンプル順でサンプルエントリーの遷移を記録し、並べ替え後の取り出し順で必要なサンプルだけを解決する。`Sample` の `sample_entry` は、そのトラックの先頭サンプルと、取り出し順で直前のサンプルから変化したサンプルにだけ付けるという現在の契約を維持する。
- テストでは、大きな未知サンプルエントリーと多数のサンプルを持つ入力で、サンプルエントリーの複製がサンプル数分発生しないことを、clone 回数または割り当て量の計測で確認する。

## 完了条件

- `build_pending_samples` が全サンプル分の `SampleEntry` clone を行わず、`PendingSample` がサンプルエントリーの実体を重複保持しない。
- 複数トラックの並べ替え、サンプルエントリーの変化、`next_sample` の取り出し順が既存の契約どおりに動く。
- 上記の入力で、サンプル数 × サンプルエントリー長に比例する複製が発生しないことをテストで確認できる。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
