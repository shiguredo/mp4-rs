# CENC の `tenc` の保護パラメーターと `cbcs` の constant IV 長の検証を仕様に合わせる

- Created: 2026-12-19
- Completed: 2026-12-20
- Branch: feature/fix-cenc-constant-iv-validation
- Polished: 2026-12-20
- Deps-Closed: 0172

## 目的

ISO/IEC 23001-7:2023 9.1 と 10.4.1 に合わせて、`tenc` の `default_isProtected` / `default_Per_Sample_IV_Size` の組み合わせと、`cbcs` の constant IV 長を検証する。issue 0172 で `seig` エントリーの constant IV の有無条件と保護パラメーターの検証は仕様に合わせたが、`tenc` の保護パラメーターとスキームごとの constant IV 長は対象外として残した。

本 issue は `tenc` の保護パラメーターと `cbcs` の constant IV 長の検証に限る。ISO/IEC 23001-7:2023 10.4.1 が `cbcs` に要求する per-sample IV 0（constant IV 必須）は本 issue の対象外とする。

## 現状

- `TencBox` の decode / encode は `default_is_protected` と `default_per_sample_iv_size` の値域と constant IV の有無・長さを検査するが、`default_is_protected == 0` で `default_per_sample_iv_size` が 8 / 16 の入力を拒否しない。ISO/IEC 23001-7:2023 9.1 は、保護されていないサンプルの `Per_Sample_IV_Size` を 0 としている
- `SeigEntry` と `TencBox` は constant IV の長さが 8 / 16 であることを検査するが、スキームが `cbcs` の場合は 16 バイトでなければならないことを検査しない。ISO/IEC 23001-7:2023 10.4.1 は、`cbcs` の `default_constant_IV_size` と `constant_IV_size` を 16 とすることを要求している
- `tests/test_demux_fmp4_segment.rs` と `tests/test_mux_fmp4_segment.rs` には、`cbcs` で 8 バイトの constant IV を使っているテストがある。PBT の `pbt/tests/prop_boxes_cenc.rs`、`pbt/tests/prop_additional_boxes.rs`、`pbt/tests/prop_fmp4_segment_mux_demux.rs` にも、`cbcs` の 8 バイト constant IV を生成する生成器があり、`pbt/tests/prop_boxes_cenc.rs` と `pbt/tests/prop_additional_boxes.rs` には `default_is_protected == 0` の per-sample IV 8 / 16 を生成する生成器がある
- issue 0172 の解決方法に、保護スキームごとの constant IV 長の検証と `tenc` の `default_is_protected == 0` / `default_per_sample_iv_size` の組み合わせが対象外として残っている

## 設計方針

- `TencBox` の decode / encode で、`default_is_protected == 0` で `default_per_sample_iv_size != 0` の入力を拒否する。decode は `InvalidData`、encode は `InvalidInput` を返す。既存の値域検査（`default_is_protected` が 0 / 1 以外、`default_per_sample_iv_size` が 0 / 8 / 16 以外）は維持する
- `tenc` の constant IV の有無は ISO/IEC 23001-7:2023 8.2 の構文に従い、`default_is_protected == 1 && default_per_sample_iv_size == 0` の場合だけ constant IV を要求する。`seig` は `per_sample_iv_size == 0` の場合に `is_protected` の値にかかわらず constant IV を持つが、`tenc` は `default_is_protected == 1 && default_per_sample_iv_size == 0` の場合だけ constant IV を持ち、それ以外では持たない（現状どおり拒否する）
- 保護スキームは `schm` の `scheme_type` から決まる。`tenc` の `default_constant_iv` は `SinfBox` のスキーム整合検査で、`seig` の `constant_iv` は `demux_fmp4_segment.rs` の `check_seig_entry_against_tenc` と `mux_fmp4_segment.rs` の `TrackEncryption::validate_sample_encryption` で、それぞれ `cbcs` の constant IV が 16 バイトであることを検査する
  - `SinfBox` の encode は `InvalidInput`、decode は `InvalidData` を返す。`check_tenc_for_scheme` と `SinfBox::decode` の両方で同じ条件を検査する
  - `check_seig_entry_against_tenc` は `cbcs` 判定の後、既存の 8 / 16 バイト検査の後に検査し、`DemuxError::DecodeError(ErrorKind::InvalidData)` を返す。非 `cbcs` の constant IV は現状どおり `Unsupported` を返す
  - `validate_sample_encryption` は `cbcs` 判定の後、既存の 8 / 16 バイト検査の後に `SampleEncryptionInfo::constant_iv` を検査し、`MuxError::EncodeError(ErrorKind::InvalidInput)` を返す
  - `seig` の `cbcs` 検査は、参照されたエントリーに対して行う。未参照の `seig` エントリーは対象外とする
- `seig` の constant IV 長の 8 / 16 検査自体は `SeigEntry` に残し、スキーム固有の 16 バイト検査はスキームを知る層で行う
- `wasm` の `parse_tenc` に `default_is_protected == 0` なら `default_per_sample_iv_size == 0` の検査を追加する。`cbcs` の constant IV 長は `SinfBox` の encode 時の検査に任せ、`parse_sinf` では検査しない
- 既存のテストと PBT で `cbcs` に 8 バイトの constant IV を使っている箇所と、`default_is_protected == 0` で per-sample IV 8 / 16 を使っている箇所を更新する。更新対象は次のとおり
  - `tests/test_boxes_cenc.rs`: `TencBox` の `default_is_protected == 0` / per-sample IV 8 / 16 の拒否テスト、`SinfBox` の `cbcs` constant IV 8 の拒否と 16 の受理テストを追加する
  - `tests/test_mux_fmp4_segment.rs`: `muxer_rejects_encryption_info_for_clear_track` の `tenc` を `default_is_protected = 0` / IV 0 に更新する。`cbcs` の 8 バイト constant IV を使うテストを 16 バイトに更新し、8 バイトの `tenc` / サンプル constant IV の拒否テストを追加する。`muxer_writes_fixed_default_length_for_constant_iv_rotation` を削除し、`muxer_writes_sgpd_and_sbgp_for_constant_iv_rotation` に `sgpd` エントリーの内容と `sbgp` の分割の検証を残したまま統合する。`muxer_writes_sgpd_and_sbgp_for_constant_iv_rotation` の `default_length` は `Some(37)` に更新する
  - `tests/test_demux_fmp4_segment.rs`: `cbcs` の 8 バイト constant IV を使うテストを 16 バイトに更新する。`clear_track_without_sai_returns_no_encryption_info` の `tenc` を `default_is_protected = 0` / IV 0 に更新する。`selective_encryption_sai_with_clear_default_is_invalid_data` の `tenc` の書き換えで IV も 0 にする。`seig` の `cbcs` 8 バイト拒否テストを追加する
  - `pbt/tests/prop_boxes_cenc.rs`: `arb_tenc_box` を `default_is_protected == 0` なら IV 0 にする。`arb_tenc_box_for_scheme` の `cbcs` の constant IV は 16 に固定し、`arb_sinf_box` も同様に更新する
  - `pbt/tests/prop_additional_boxes.rs`: `arb_tenc_box` / `arb_cenc_sinf_box` を同様に更新する
  - `pbt/tests/prop_fmp4_segment_mux_demux.rs`: `encrypted_video_with_constant_iv_rotation_roundtrip` の `cbcs` constant IV を 16 に固定し、helper の doc の `8 / 16 バイト` も 16 バイトに合わせて更新する
- `TencBox` / `SinfBox` / `EncvBox` / `EncaBox` / `SampleEncryptionInfo::constant_iv` / `TrackEncryption` / `check_seig_entry_against_tenc` の doc と、`skills/shiguredo-mp4/SKILL.md` の `seig` と `constant_iv` の記述を更新する
- `CHANGES.md` の `## develop` に `[FIX]` を追加する。`TencBox` と `SinfBox` の検査なので、非 fragmented MP4 の mux / demux も同じ入力を拒否するようになることも書く

## 完了条件

- `tenc` の `default_is_protected == 0` で `default_per_sample_iv_size` が 8 / 16 の入力が decode で `InvalidData`、encode で `InvalidInput` になる
- `tenc` の `default_is_protected` が 0 / 1 以外、`default_per_sample_iv_size` が 0 / 8 / 16 以外の入力も従来どおり拒否される
- `cbcs` の `tenc` の `default_constant_iv` が 8 バイトの入力が、`SinfBox` の decode で `InvalidData`、encode で `InvalidInput` になる
- 参照された `seig` エントリーの constant IV が `cbcs` で 8 バイトの入力が、`Fmp4SegmentDemuxer` で `DemuxError::DecodeError(ErrorKind::InvalidData)` になる
- `cbcs` の `SampleEncryptionInfo::constant_iv` が 8 バイトの入力が、`Fmp4SegmentMuxer` で `MuxError::EncodeError(ErrorKind::InvalidInput)` になる
- `cbcs` の constant IV が 16 バイトの既存のテストが成功する
- 既存の `seig` の constant IV 長の 8 / 16 検査と、`cbcs` 以外のスキームに 16 バイト要求を課さないことは変わらない。ただし `tenc` の `default_is_protected == 0` と `default_per_sample_iv_size` の組み合わせ検査はスキームによらず適用する
- `wasm` の `parse_tenc` が `default_is_protected == 0` で `default_per_sample_iv_size` が 8 / 16 の JSON を拒否する。wasm crate の単体テストを追加する
- 既存のテストと PBT の更新、新しい拒否テストの追加が完了している
- `TencBox` / `SinfBox` / `EncvBox` / `EncaBox` / `SampleEncryptionInfo::constant_iv` / `TrackEncryption` / `check_seig_entry_against_tenc` の doc と `skills/shiguredo-mp4/SKILL.md` が更新されている
- `CHANGES.md` の `## develop` に `[FIX]` がある
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する

## 解決方法

- `src/boxes_cenc.rs`
  - `TencBox` の decode / encode で、`default_is_protected == 0` で `default_per_sample_iv_size != 0` の入力を拒否するようにした (decode は `InvalidData`、encode は `InvalidInput`)
  - `check_tenc_for_scheme` と `SinfBox::decode` で、`cbcs` で `tenc.default_constant_iv` が存在し 16 バイトでない入力を拒否するようにした (encode は `InvalidInput`、decode は `InvalidData`)
  - 根拠 (ISO/IEC 23001-7:2023 9.1 と 10.4.1) と将来改訂の注記を doc / コメントに書いた
  - `TencBox` / `SinfBox` / `EncvBox` / `EncaBox` / `SampleEncryptionInfo::constant_iv` / `SeigEntry::constant_iv` の doc を更新した
- `src/demux_fmp4_segment.rs`
  - `check_seig_entry_against_tenc` で、`cbcs` の `seig.constant_iv` が 16 バイトでない入力を `DemuxError::DecodeError(ErrorKind::InvalidData)` で拒否するようにした (`cbcs` 判定と既存の 8 / 16 検査の後)
- `src/mux_fmp4_segment.rs`
  - `TrackEncryption::validate_sample_encryption` で、`cbcs` の `SampleEncryptionInfo::constant_iv` が 16 バイトでない入力を `MuxError::EncodeError(ErrorKind::InvalidInput)` で拒否するようにした (`cbcs` 判定と既存の 8 / 16 検査の後)
  - `build_seig_sample_groups` の可変長 `default_length = 0` 分岐を削除し、`seig` エントリーの長さを常に `default_length` に設定するようにした
- `wasm/src/sample_entry/cenc_entry.rs`
  - `parse_tenc` で `default_is_protected == 0` で `default_per_sample_iv_size != 0` の JSON を拒否するようにした
- `tests/test_boxes_cenc.rs` / `tests/test_mux_fmp4_segment.rs` / `tests/test_demux_fmp4_segment.rs`
  - 既存の `cbcs` の 8 バイト constant IV を 16 バイトに更新し、`tenc` の 0 / 8・0 / 16 の拒否、`SinfBox` の `cbcs` 8 バイト拒否と 16 バイト受理、`seig` の `cbcs` 8 バイト拒否、`SampleEncryptionInfo::constant_iv` の `cbcs` 8 バイト拒否、`InsufficientBuffer` のテストを追加した
  - `muxer_writes_fixed_default_length_for_constant_iv_rotation` を削除し、`muxer_writes_sgpd_and_sbgp_for_constant_iv_rotation` に統合した
- `pbt/tests/prop_boxes_cenc.rs` / `pbt/tests/prop_additional_boxes.rs` / `pbt/tests/prop_fmp4_segment_mux_demux.rs`
  - 生成器を更新し、`cbcs` の constant IV を 16 バイトに固定し、`default_is_protected == 0` なら per-sample IV を 0 にした
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、既存の `[ADD]` の `sgpd` の `default_length` の記述を最終状態に更新した
- `skills/shiguredo-mp4/SKILL.md`
  - `seig` と `constant_iv` の記述を 16 バイトに更新した
