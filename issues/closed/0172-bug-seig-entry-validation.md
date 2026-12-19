# `seig` エントリーの constant IV の有無条件と保護パラメーターの検証を仕様に合わせる

- Created: 2026-12-15
- Completed: 2026-12-15
- Branch: feature/fix-seig-entry-validation
- Polished: 2026-12-15

## 目的

`SeigEntry` の constant IV の読み書き条件と、`is_protected` / `per_sample_iv_size` / `constant_iv` の検証を ISO/IEC 23001-7:2023 6 と 9.1 に合わせる。

decode が仕様準拠の `isProtected = 0` のエントリーを読み違えると、`SgpdBox` version 0 で後続のエントリー位置がずれ、`sgpd` 全体の解釈が壊れる。version 1 でも constant IV が失われる。

選択的暗号化の処理自体は本 issue の対象外であり、ボックスの decode / encode の正しさだけを扱う。

## 現状

`src/boxes_cenc.rs`:

- `SeigEntry::decode` は `is_protected == 1 && per_sample_iv_size == 0` の場合だけ `constant_IV_size` と `constant_IV` を読む。ISO/IEC 23001-7:2023 6 の `CencSampleEncryptionInformationGroupEntry` は、`Per_Sample_IV_Size == 0` のとき常に `constant_IV_size` と `constant_IV` を持つ
- ISO/IEC 23001-7:2023 9.1 は、isProtected が 0 のサンプルの `Per_Sample_IV_Size` を 0 としている。そのため isProtected = 0 のエントリーは `Per_Sample_IV_Size == 0` になり、6 の構文では constant IV を持つ
- 現状の decode は isProtected = 0 / Per_Sample_IV_Size = 0 の入力を 20 バイトだけで消費し、constant IV を無視する。`SgpdBox` version 0 では、このエントリーの後ろに別のエントリーが続くと後続の開始位置がずれる。version 1 では外側の長さでエントリーを切り出すため位置はずれないが、constant IV が失われる。固定長 (`default_length` がエントリー長と一致) の場合は、constant IV が失われた状態で encode するため長さが合わず失敗する
- `SeigEntry::decode` は isProtected = 0 で Per_Sample_IV_Size が 8 / 16 の入力も受理する
- `check_seig_entry_for_encode` は constant IV の有無を `is_protected == 1 && per_sample_iv_size == 0` で判定している。そのため仕様準拠の isProtected = 0 / constant IV ありのエントリーを拒否し、isProtected = 0 / Per_Sample_IV_Size 8 / 16 のエントリーを受理する
- `SeigEntry::encode_to_vec` / `encode_into` / `encoded_size` は `check_seig_entry_for_encode` を呼ばない。`SgpdBox::encode` は呼ぶため通常の出力は守られるが、`SeigEntry` を直接エンコードすると is_protected が 0 / 1 以外、per_sample_iv_size が 0 / 8 / 16 以外、constant IV の有無が不正なバイト列を書き出せる

この条件は closed issue 0165 の実装で採用されたもので、0165 の仕様表も `is_protected == 1 && Per_Sample_IV_Size == 0` としている。本 issue は ISO/IEC 23001-7:2023 6 の構文に合わせて条件を改める。

`pbt/tests/prop_boxes_cenc.rs`:

- `arb_seig_entry` は constant IV を `is_protected == 1 && per_sample_iv_size == 0` の場合だけ生成する
- `arb_seig_entry` は is_protected = 0 でも per_sample_iv_size 8 / 16 を生成する
- `arb_fixed_length_seig_entry` は is_protected = 0 でも per_sample_iv_size 8 / 16 を生成する

`tests/test_demux_fmp4_segment.rs`:

- `seig_is_protected_mismatch_is_unsupported` は isProtected = 0、Per_Sample_IV_Size = 16 のエントリーを使っており、9.1 に違反する入力になっている。is_protected の食い違いだけを確認するには、isProtected = 0 / Per_Sample_IV_Size = 0 / constant IV ありのエントリーに更新するだけでは不十分で、現在の cenc / per-sample IV 16 の `tenc` では `Per_Sample_IV_Size` と constant IV の有無も食い違う。`default_per_sample_iv_size = 0` の `cbcs` constant IV トラックと、`tenc` と同じ KID / constant IV / パターン値を持つエントリーを使い、`isProtected` だけを 0 にする必要がある。`build_seig_sgpd` の `default_length` は新しいエントリー長に合わせるか `None` にする

## 設計方針

- `SeigEntry::decode` は `per_sample_iv_size == 0` のとき `constant_IV_size` と `constant_IV` を読む。is_protected の値では分岐しない
- `SeigEntry::decode` は is_protected が 0 / 1 以外、per_sample_iv_size が 0 / 8 / 16 以外、is_protected = 0 で per_sample_iv_size != 0 の入力を `InvalidData` とする
- encode 側の検査を一つの検査処理にまとめ、`SeigEntry` の公開エンコード API からも必ず呼ぶ。is_protected = 0 で per_sample_iv_size != 0 の入力、constant IV の有無が per_sample_iv_size と合わない入力、constant IV の長さが 8 / 16 でない入力を `InvalidInput` とする
- `SeigEntry` の doc comment、`constant_iv` フィールドの説明、`encoded_size` / `encode_to_vec` の説明を仕様に合わせる
- 既存のテストと PBT を、仕様準拠の isProtected = 0 エントリーを含められるように更新する
  - `tests/test_boxes_cenc.rs` に isProtected = 0 / Per_Sample_IV_Size = 0 / constant IV ありの decode と encode のテスト、公開エンコード API の拒否テストを追加する
  - `pbt/tests/prop_boxes_cenc.rs` の `arb_seig_entry` と `arb_fixed_length_seig_entry` を更新する
  - `tests/test_demux_fmp4_segment.rs` の `seig_is_protected_mismatch_is_unsupported` を、`default_per_sample_iv_size = 0` の `cbcs` constant IV トラックと、`tenc` と同じ KID / constant IV / パターン値を持ち `isProtected` だけが 0 のエントリーで確認する形に更新する。`build_seig_sgpd` の `default_length` は新しいエントリー長に合わせるか `None` にする
- `SgpdBox` の既存の検証と重複しない形で、公開 API の検査を整理する
- スキームごとの constant IV の長さ (cbcs は 16 バイト) や is_protected の扱いなど、保護スキームとの整合検査は本 issue の対象外とする
- `tenc` の同じ `isProtected = 0` と `Per_Sample_IV_Size` の組み合わせは別 issue とする

## 完了条件

- isProtected = 0 / Per_Sample_IV_Size = 0 / constant IV ありの `seig` エントリーを、`SeigEntry::decode` が constant IV まで読んで返す
- `SgpdBox` version 0 で、isProtected = 0 / Per_Sample_IV_Size = 0 / constant IV ありのエントリーの後ろに別のエントリーが続く入力を decode / encode しても、両方のエントリーが保たれ、後続エントリーの開始位置がずれない
- `SgpdBox` version 1 の固定長 / 可変長で、constant IV が保持される
- isProtected = 0 / Per_Sample_IV_Size 8 または 16 の入力が decode で `InvalidData`、encode で `InvalidInput` になる
- isProtected = 0 / Per_Sample_IV_Size = 0 で constant IV が欠けている入力と、constant IV の長さが 8 / 16 以外の入力が decode で `InvalidData` になる
- `SeigEntry::encode_to_vec` / `encode_into` / `encoded_size` が、不正な is_protected、per_sample_iv_size、constant IV の有無、constant IV の長さを `InvalidInput` で拒否する
- 既存の `SgpdBox` の encode / decode と PBT が、仕様準拠の入力を往復できる
- `seig_is_protected_mismatch_is_unsupported` が、`isProtected` だけが異なる仕様準拠のエントリーで `Unsupported` を確認している
- `cargo fmt --all --check` が成功する
- `cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz` が成功する
- `cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings` が成功する
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する

## 解決方法

- `src/boxes_cenc.rs` の `SeigEntry::decode` で constant IV を `per_sample_iv_size == 0` のとき `is_protected` の値にかかわらず読むようにし、`is_protected = 0` で `per_sample_iv_size` が 0 以外の入力を `InvalidData` で拒否するようにした
- `check_seig_entry_for_encode` と `SeigEntry::encoded_size` / `encode_to_vec` / `encode_into` で `is_protected` / `per_sample_iv_size` / constant IV の有無と長さを検査するようにし、`SgpdBox::encode` の明示的な検査を `encoded_size` に一本化した
- `SgpdBox` version 0 の複数エントリーと version 1 固定長で `is_protected = 0` の constant IV 付きエントリーを既知バイト列とデコードのテストで確認し、version 1 可変長の同条件は PBT の往復テストで確認した
- `pbt/tests/prop_boxes_cenc.rs` の `arb_seig_entry` / `arb_fixed_length_seig_entry` を、仕様上有効な組み合わせだけを生成するように更新した
- `tests/test_demux_fmp4_segment.rs` の `seig_is_protected_mismatch_is_unsupported` を、`tenc` と同じ KID / constant IV / パターン値を持ち `is_protected` だけが異なる `cbcs` constant IV トラックのエントリーで確認するようにした
- `CHANGES.md` に `[FIX]` を追加した
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功した
- 保護スキームごとの constant IV 長の検証と、`tenc` の `is_protected = 0` / `Per_Sample_IV_Size` の組み合わせは対象外として残した
