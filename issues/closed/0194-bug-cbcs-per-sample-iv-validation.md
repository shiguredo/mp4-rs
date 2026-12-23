# `cbcs` の per-sample IV 0 要件を検証する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-cbcs-per-sample-iv-validation
- Polished: 2026-12-22

## 目的

ISO/IEC 23001-7:2023 10.4.1 が `cbcs` に要求する per-sample IV 0 と constant IV 必須を、`tenc` と `seig` の検証に反映する。

## 現状

`src/boxes_cenc.rs` のエンコード側の `check_tenc_for_scheme` と、これを呼ばずに独自に検査する `SinfBox::decode` は、`cbcs` のパターン暗号化パラメーターの有無と、`default_constant_iv` が存在する場合の 16 バイト長だけを検査する。`default_is_protected == 1` で `default_per_sample_iv_size` が 8 または 16、constant IV を持たない `cbcs` の `tenc` を受理する。

`src/demux_fmp4_segment.rs` の `check_seig_entry_against_tenc` は、参照された `seig` の constant IV が `cbcs` で 16 バイトであることを検査するが、`cbcs` の `per_sample_iv_size` が 0 であることを単独では要求しない。`tenc` と `seig` がともに 8 またはともに 16 なら IV サイズの一致検査を通り、`tenc` が 0 で `seig` が 8 / 16 なら上書き非対応の `Unsupported` になる。issue 0175 は `cbcs` の per-sample IV 0 要件を明示的に対象外にしている。

open / pending の issue に重複はない。

## 設計方針

- 保護ありの `cbcs` では、パターン検査の後に `default_per_sample_iv_size == 0` を要求し、既存の constant IV 16 バイト検査を維持する。エンコード時は `SinfBox::check_scheme_consistency` と `SinfBox::check_cenc_sample_entry` から呼ばれる `check_tenc_for_scheme` で `InvalidInput`、デコード時は `SinfBox::decode` で `InvalidData` を返す。
- スキームを知らない `TencBox` 単体の検査は変えない。ISO/IEC 23001-7:2023 8.2.2 のとおり `default_is_protected == 1 && default_per_sample_iv_size == 0` のときだけ constant IV が必須であり、`default_is_protected == 0` のときは IV サイズ 0 かつ constant IV なしを維持する。
- `check_seig_entry_against_tenc` では、保護状態の一致を確認した後、参照された `cbcs` の `seig` が `is_protected == 1` かつ `per_sample_iv_size != 0` なら、`tenc` との IV サイズ比較より前に `DemuxError::DecodeError` の `InvalidData` を返す。`if let Some(constant_iv)` の中では IV サイズ 8 / 16 を検出できない。サイズ 0 のときの constant IV の存在は `SeigEntry`、16 バイトの検査は既存のスキーム別検査に任せる。未参照のエントリーにスキーム別検査は追加しない。
- `cbcs` 以外のスキームの IV 制約は本 issue の対象外とする。
- `tests/test_boxes_cenc.rs` で `cbcs` の per-sample IV 8 / 16 を `SinfBox` の両方向で拒否することを確認する。デコード用には `SinfBox` のエンコードを通さずに各子ボックスから入力を組み立てる。`tests/test_demux_fmp4_segment.rs` では `build_cbcs_constant_iv_segments` で正しい初期化セグメントを作り、パターンと KID を揃えた IV サイズ 8 / 16、constant IV なしの `seig` を `sbgp` から参照させ、初期化時ではなくメディアセグメント処理時の拒否を検証する。
- 既存のテストと PBT の生成器では、保護ありの `cbcs` と per-sample IV を検証する入力を分ける。
  - `tests/test_mux_fmp4_segment.rs` の `drm_video_sample` と `tests/test_demux_fmp4_segment.rs` の `create_video_drm_sample` は `iv` を空、`constant_iv` を既定値を使う `None` にする。`cmaf_ftyp_uses_cmfc_brand` も含め、これらの呼び出し元すべてで `cbcs` の専用エントリー（`hev1`、IV サイズ 0、既定 constant IV 16 バイト）を渡す。
  - 一方、両ファイルの共通 `create_encv_sample_entry`（mux 側は `create_encv_sinf_box`）は `cens` に変更して IV 16 バイトを維持する。`two_subsample_encryption_infos` を使う復元、`senc` / `saiz` / `saio` の長さ・位置、`seig` のパターン上書き拒否の検証を失わないようにする。`create_encv_sample_entry_with_zero_pattern_tenc` も `cens` にし、パターン値 0 / 0 と per-sample IV での KID 切り替えを引き続き検証する。
  - `muxer_rejects_kid_rotation_with_pattern_per_sample_tenc` と `seig_kid_rotation_with_pattern_per_sample_tenc_is_unsupported` は `cens` の KID 切り替え拒否を残す。`cbcs` は KID の切り替えとは分け、mux では `create_encv_sample_entry_with_pattern_tenc` を使いサンプルエントリー投入時の IV サイズ違反を検証する。
  - `pbt/tests/prop_boxes_cenc.rs`: `arb_tenc_box` と `arb_tenc_box_for_scheme` で、`cbcs` かつ `default_is_protected == 1` の場合は `default_per_sample_iv_size` を 0 にし、constant IV を 16 バイトに固定する。
  - `pbt/tests/prop_additional_boxes.rs`: `arb_tenc_box` で、`cbcs` かつ `default_is_protected == 1` の場合は `default_per_sample_iv_size` を 0 にし、constant IV を 16 バイトに固定する。
  - `pbt/tests/prop_fmp4_segment_mux_demux.rs`: `cbcs` の生成器がすでに per-sample IV 0 と constant IV 16 を使っていることを確認し、必要な箇所だけ更新する。
- 仕様の検査を追加して拒否する入力を、`CHANGES.md` の `## develop` に `[FIX]` として記載する。

## 完了条件

- 保護ありの `cbcs` の `tenc` で IV サイズが 8 または 16 なら、`SinfBox` のデコードは `InvalidData`、エンコードは `InvalidInput`、fMP4 mux は `MuxError::EncodeError` の `InvalidInput` になる。
- 正しい保護ありの `cbcs` の `tenc` に対し、参照された `seig` が `is_protected == 1` で IV サイズ 8 または 16 なら `Unsupported` ではなく `InvalidData` になる。
- `cbcs` の保護ありで IV サイズ 0 と constant IV 16 バイトの入力、保護なしで IV サイズ 0 と constant IV なしの `tenc` は従来どおり成功する。
- 上記の mux / demux テストと 3 つの PBT が成功し、`cens` の per-sample IV と `cbcs` の constant IV の検証が両方残る。
- `CHANGES.md` の `## develop` に `[FIX]` がある。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/boxes_cenc.rs` の `check_tenc_for_scheme` で、パターン暗号化パラメーターの検査の後、`scheme_type == cbcs` かつ `default_is_protected == 1` では `default_per_sample_iv_size == 0` を要求し、違反を `ErrorKind::InvalidInput` で拒否するようにした。既存の `default_constant_iv` 16 バイト検査は維持している。`SinfBox::decode` にも同じ要件を追加し、デコードでは `ErrorKind::InvalidData` を返す。`TencBox` 単体の検査、保護なし `cbcs` の IV 0・constant IV なし、`cbcs` 以外のスキームの扱いは変えていない。
- `src/demux_fmp4_segment.rs` の `check_seig_entry_against_tenc` で、`is_protected` の一致検査の後、`tenc` との `Per_Sample_IV_Size` 比較より前に、参照された保護あり `cbcs` の `seig` が `per_sample_iv_size != 0` なら `DemuxError::DecodeError(ErrorKind::InvalidData)` を返すようにした。未参照の `seig` にはスキーム別検査を追加していない。`cbcs` のパターン・KID・constant IV の既存検査と KID 切り替えの扱いは維持している。
- `tests/test_boxes_cenc.rs` で保護あり `cbcs` の per-sample IV 8 / 16 について、`SinfBox` のエンコードが `InvalidInput`、デコードが `InvalidData` になることを確認した。デコード入力は `SinfBox` のエンコードを通さず、子ボックスを個別にエンコードして組み立てた。保護あり `cbcs` の IV 0 + constant IV 16 バイトは既存テストで成功し、保護なし `cbcs` の IV 0 + constant IV なしは PBT `sinf_box_roundtrip` で往復を確認している。
- `tests/test_mux_fmp4_segment.rs` で保護あり `cbcs` の IV 8 / 16 をサンプルエントリーに持つ入力を `create_media_segment_metadata` に渡すと、サンプルエントリー投入時に `MuxError::EncodeError(ErrorKind::InvalidInput)` になることを確認した。共通の `create_encv_sinf_box` と `create_encv_sample_entry_with_zero_pattern_tenc` は `cens` の per-sample IV 16 に変更し、`drm_video_sample` と呼び出し元は `cbcs` 専用エントリー (IV 0、constant IV 16、`hev1`) を使うようにして、`cmaf_ftyp_uses_cmfc_brand` を含む既存テストの検証を維持した。`muxer_rejects_kid_rotation_with_pattern_per_sample_tenc` は `cens` の KID 切り替え拒否を維持する。
- `tests/test_demux_fmp4_segment.rs` では、共通の `create_encv_sample_entry` を `cens` の per-sample IV 16 に、`create_video_drm_sample` とその呼び出し元を `cbcs` の constant IV 専用に変更した。`build_cbcs_constant_iv_segments` の正しい初期化セグメントに対し、パターンを揃えて KID を切り替えた per-sample IV 8 / 16 バイトで constant IV を持たない `seig` を `sbgp` から参照させ、初期化セグメント処理は成功し、メディアセグメント処理で `InvalidData` になることを確認した。`seig_kid_rotation_with_pattern_per_sample_tenc_is_unsupported` は `cens` の KID 切り替え拒否を維持する。
- `pbt/tests/prop_boxes_cenc.rs` の `arb_tenc_box` / `arb_tenc_box_for_scheme` と `pbt/tests/prop_additional_boxes.rs` の `arb_tenc_box` で、`cbcs` かつ `default_is_protected == 1` の場合は `default_per_sample_iv_size` を 0 にし、constant IV を 16 バイトに固定した。`pbt/tests/prop_fmp4_segment_mux_demux.rs` の `cbcs` 生成器は既に同じ値を使っていたため変更していない。
- `TencBox` / `SeigEntry` / `SinfBox` / `EncvBox` / `EncaBox` の doc、`skills/shiguredo-mp4/SKILL.md`、`CHANGES.md` の `## develop` に `[FIX]` で、保護あり `cbcs` の per-sample IV 0 と constant IV 16 バイト、参照された `seig` の拒否、未参照 `seig` を検査しないことを記載した。
