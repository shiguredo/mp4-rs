# `cbcs` の per-sample IV 0 要件を検証する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-cbcs-per-sample-iv-validation
- Polished: {YYYY-MM-DD}

## 目的

ISO/IEC 23001-7:2023 10.4.1 が `cbcs` に要求する per-sample IV 0 と constant IV 必須を、`tenc` と `seig` の検証に反映する。

## 現状

`src/boxes_cenc.rs` の `check_tenc_for_scheme` は、`cbcs` のパターン暗号化パラメーターと、`default_constant_iv` が存在する場合の 16 バイト長だけを検査する。`default_is_protected == 1` で `default_per_sample_iv_size` が 8 または 16、constant IV を持たない `cbcs` の `tenc` を受理する。

`src/demux_fmp4_segment.rs` の `check_seig_entry_against_tenc` は、参照された `seig` の constant IV が `cbcs` で 16 バイトであることを検査するが、`cbcs` の `per_sample_iv_size` が 0 であることを単独では要求しない。issue 0175 は `cbcs` の per-sample IV 0 要件を明示的に対象外にしている。

open / pending の issue に重複はない。

## 設計方針

- `check_tenc_for_scheme` で、`cbcs` かつ `default_is_protected == 1` の場合は `default_per_sample_iv_size == 0` を要求する。`TencBox::decode` は per-sample IV 0 のとき constant IV を要求するため、constant IV の存在も併せて確認する。`TencBox` 単体はスキームを知らないため、検査は `SinfBox::check_scheme_consistency` と `SinfBox::check_cenc_sample_entry` から呼ばれる `check_tenc_for_scheme` で行う。
- `check_seig_entry_against_tenc` で、参照された `seig` について `cbcs` かつ `is_protected == 1` の場合は `per_sample_iv_size == 0` と constant IV 16 バイトを要求する。
- `cbcs` 以外のスキームの IV 制約は本 issue の対象外とする。
- `cbcs` の per-sample IV 8 / 16 を拒否するテストを、`tenc` と参照された `seig` の両方に追加する。
- 既存の正系テストと PBT の生成器を、`cbcs` では `default_per_sample_iv_size == 0` かつ constant IV 16 を使うように更新する。対象は次のとおり。
  - `tests/test_mux_fmp4_segment.rs`: `create_encv_sinf_box` と `create_encv_sample_entry_with_zero_pattern_tenc`、および `create_encv_sample_entry_with_pattern_tenc` に `cbcs` を渡しているテストを更新する。暗号化情報は空の `iv` と tenc の既定 constant IV に合わせ、`senc` / `saiz` の期待値を更新する。per-sample IV とパターン暗号化の組み合わせを正系として検証しているテストは `cens` だけで検証し、`cbcs` は拒否テストにする。
  - `tests/test_demux_fmp4_segment.rs`: `create_encv_sample_entry` と `create_encv_sample_entry_with_tenc_and_pattern` を使う DRM テストのフィクスチャを、`cbcs` の per-sample IV 0 と constant IV 16 に更新する。`seig_kid_rotation_with_pattern_per_sample_tenc_is_unsupported` の `cbcs` は per-sample IV 16 を使っているため、正系の `cens` と拒否テストの `cbcs` に分ける。
  - `pbt/tests/prop_boxes_cenc.rs`: `arb_tenc_box` と `arb_tenc_box_for_scheme` で、`cbcs` かつ `default_is_protected == 1` の場合は `default_per_sample_iv_size` を 0 にし、constant IV を 16 バイトに固定する。
  - `pbt/tests/prop_additional_boxes.rs`: `arb_tenc_box` で、`cbcs` かつ `default_is_protected == 1` の場合は `default_per_sample_iv_size` を 0 にし、constant IV を 16 バイトに固定する。
  - `pbt/tests/prop_fmp4_segment_mux_demux.rs`: `cbcs` の生成器がすでに per-sample IV 0 と constant IV 16 を使っていることを確認し、必要な箇所だけ更新する。
- 仕様の検査を追加して拒否する入力を、`CHANGES.md` の `## develop` に `[FIX]` として記載する。

## 完了条件

- `cbcs` の `tenc` で `default_is_protected == 1` かつ `default_per_sample_iv_size` が 8 または 16 の入力が、デコード・エンコードで拒否される。
- `cbcs` の参照された `seig` で `is_protected == 1` かつ `per_sample_iv_size` が 8 または 16 の入力が拒否される。
- `cbcs` の per-sample IV 0 と constant IV 16 バイトを持つ入力は従来どおり成功する。
- 既存の正系テストのフィクスチャと、`tests/test_mux_fmp4_segment.rs`、`tests/test_demux_fmp4_segment.rs`、`pbt/tests/prop_boxes_cenc.rs`、`pbt/tests/prop_additional_boxes.rs`、`pbt/tests/prop_fmp4_segment_mux_demux.rs` の PBT 生成器が仕様に合わせて更新され、成功する。
- `CHANGES.md` の `## develop` に `[FIX]` がある。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
