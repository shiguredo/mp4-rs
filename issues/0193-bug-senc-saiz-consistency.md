# `senc` と `saiz` / `saio` の共存時の整合検査を追加する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-senc-saiz-consistency
- Polished: {YYYY-MM-DD}
- Deps-Open: 0190, 0199

## 目的

`senc` と `saiz` / `saio` が同じ `traf` に存在する場合に、サンプル数、SAI 長、SAI 位置の不一致を受理しないようにし、実装間で解釈がずれる入力を防ぐ。

## 現状

`src/demux_fmp4_segment.rs` の `resolve_traf_encryption` は、`senc` がある場合も `saiz` / `saio` の `aux_info_type` と `saio` の基準位置を検査する。しかし、その後の `senc` 優先分岐では `senc_box.samples.len() == sample_count` だけを確認し、`saiz.sample_count` と `senc` のサンプル数、`saiz` の SAI 長と `senc` の各サンプルの SAI 長、`saio.offsets` と `senc` の SAI 位置を照合せずに返る。

本ライブラリは `senc` を正として受理するが、`saiz` / `saio` を参照する別の実装は異なる件数や位置で SAI を読む可能性がある。open / pending の issue に重複はない。

## 設計方針

- 0190 の `SencSamples` と 0199 の `subsample_encryption` を使い、`SencBox` のアクセサーでサンプル数と各サンプルの SAI 長を取得する。`samples.len()` や `SencSample` の直接走査に依存しない。
- `senc` がある場合も、`saiz` が存在すれば `saiz.sample_count == sample_count` を必須にする。
- `saiz.default_sample_info_size` が 0 でない場合は、各 `senc` サンプルの SAI 長が既定長と一致することを確認する。0 の場合は `saiz.sample_info_sizes` の各値と照合する。
- `saio` が存在する場合は、`saio.offsets` の数が 1 または `traf.trun_boxes.len()` のどちらかであることを確認する。各 offset を `saio_base_offset` の基準位置から解決し、対応する `trun` の先頭サンプルの SAI 開始位置と一致することを、入力 `moof` 内の `senc` ボックスの位置とサンプルごとの SAI 長の累積から計算して確認する。offset が 1 個の場合は全サンプルの SAI が連続するものとして先頭サンプルの開始位置を見る。
- 不一致は `DemuxError::DecodeError(Error::invalid_data(...))` にする。`senc` と `saiz` の整合が取れている既存の入力は受理を維持する。
- 整合検査は `senc` のサンプル数分の比較になるため、サンプル数上限の検査より前に巨大な比較ループを始めない。
- 入力の受理条件が変わるため、`CHANGES.md` の `## develop` に `[FIX]` を記載する。

## 完了条件

- `senc` と `saiz` の `sample_count` が異なる入力が `InvalidData` になる。
- `saiz` の既定 SAI 長またはサンプルごとの SAI 長が、`senc` の各サンプルの SAI 長と一致しない入力が `InvalidData` になる。
- `saio` の offset が対応する `senc` の SAI 開始位置と一致しない入力が `InvalidData` になる。
- 0199 のサブサンプル暗号化フラグが立ち、全サブサンプルが空の `senc` でも、SAI 長がフラグに従って計算される。
- 両者の整合が取れた入力は従来どおり成功し、`senc` の暗号化情報が返る。
- `CHANGES.md` の `## develop` に `[FIX]` がある。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
