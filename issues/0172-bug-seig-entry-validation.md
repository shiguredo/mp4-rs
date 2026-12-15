# `seig` エントリーの constant IV の有無条件と保護パラメーターの検証を仕様に合わせる

- Created: 2026-12-15
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-seig-entry-validation
- Polished: {YYYY-MM-DD}

## 目的

`SeigEntry` の constant IV の読み書き条件と、`is_protected` / `per_sample_iv_size` / `constant_iv` の検証を ISO/IEC 23001-7:2023 6 と 9.1 に合わせる。

decode が仕様準拠の `isProtected = 0` のエントリーを読み違えると、後続のエントリー位置がずれ、`sgpd` 全体の解釈が壊れる。

## 現状

`src/boxes_cenc.rs`:

- `SeigEntry::decode` は `is_protected == 1 && per_sample_iv_size == 0` の場合だけ `constant_IV_size` と `constant_IV` を読む。ISO/IEC 23001-7:2023 6 の `CencSampleEncryptionInformationGroupEntry` は、`Per_Sample_IV_Size == 0` のとき常に `constant_IV_size` と `constant_IV` を持つ
- ISO/IEC 23001-7:2023 9.1 は、isProtected が 0 のサンプルの `Per_Sample_IV_Size` を 0 としている。そのため isProtected = 0 のエントリーは `Per_Sample_IV_Size == 0` になり、6 の構文では constant IV を持つ
- 現状の decode は isProtected = 0 / Per_Sample_IV_Size = 0 の入力を 20 バイトだけで消費し、constant IV を無視する。`SgpdBox` がこのエントリーを並べて読むと、後続エントリーの開始位置がずれる
- `SeigEntry::decode` は isProtected = 0 で Per_Sample_IV_Size が 8 / 16 の入力も受理する
- `check_seig_entry_for_encode` は constant IV の有無を `is_protected == 1 && per_sample_iv_size == 0` で判定している。そのため仕様準拠の isProtected = 0 / constant IV ありのエントリーを拒否し、isProtected = 0 / Per_Sample_IV_Size 8 / 16 のエントリーを受理する
- `SeigEntry::encode_to_vec` / `encode_into` / `encoded_size` は `check_seig_entry_for_encode` を呼ばない。`SgpdBox::encode` は呼ぶため通常の出力は守られるが、`SeigEntry` を直接エンコードすると is_protected が 0 / 1 以外、per_sample_iv_size が 0 / 8 / 16 以外、constant IV の有無が不正なバイト列を書き出せる

`pbt/tests/prop_boxes_cenc.rs`:

- `arb_seig_entry` は constant IV を `is_protected == 1 && per_sample_iv_size == 0` の場合だけ生成する
- `arb_fixed_length_seig_entry` は is_protected = 0 でも per_sample_iv_size 8 / 16 を生成する

`tests/test_demux_fmp4_segment.rs`:

- `seig_is_protected_mismatch_is_unsupported` は isProtected = 0、Per_Sample_IV_Size = 16 のエントリーを使っており、仕様準拠の入力になっている

## 設計方針

- `SeigEntry::decode` は `per_sample_iv_size == 0` のとき `constant_IV_size` と `constant_IV` を読む。is_protected の値では分岐しない
- `SeigEntry::decode` は is_protected が 0 / 1 以外、per_sample_iv_size が 0 / 8 / 16 以外、is_protected = 0 で per_sample_iv_size != 0 の入力を `InvalidData` とする
- encode 側の検査を一つの検査処理にまとめ、`SeigEntry` の公開エンコード API からも必ず呼ぶ。is_protected = 0 で per_sample_iv_size != 0 の入力、constant IV の有無が per_sample_iv_size と合わない入力、constant IV の長さが 8 / 16 でない入力を `InvalidInput` とする
- `SeigEntry` の doc comment、`constant_iv` フィールドの説明、`encoded_size` / `encode_to_vec` の説明を仕様に合わせる
- 既存のテストと PBT を、仕様準拠の isProtected = 0 エントリーを含められるように更新する
  - `tests/test_boxes_cenc.rs` に isProtected = 0 / Per_Sample_IV_Size = 0 / constant IV ありの decode と encode のテスト、公開エンコード API の拒否テストを追加する
  - `pbt/tests/prop_boxes_cenc.rs` の `arb_seig_entry` と `arb_fixed_length_seig_entry` を更新する
  - `tests/test_demux_fmp4_segment.rs` の `seig_is_protected_mismatch_is_unsupported` を、仕様準拠の isProtected = 0 エントリーで is_protected の食い違いを確認する形に更新する
- `SgpdBox` の既存の検証と重複しない形で、公開 API の検査を整理する
- スキームごとの constant IV の長さ (cbcs は 16 バイト) や is_protected の扱いなど、保護スキームとの整合検査は本 issue の対象外とする
- `tenc` の同じ `isProtected = 0` と `Per_Sample_IV_Size` の組み合わせは別 issue とする

## 完了条件

- isProtected = 0 / Per_Sample_IV_Size = 0 / constant IV ありの `seig` エントリーを、`SeigEntry::decode` が constant IV まで読んで返す
- そのエントリーを含む `SgpdBox` を decode / encode できる
- isProtected = 0 / Per_Sample_IV_Size 8 または 16 の入力が decode で `InvalidData`、encode で `InvalidInput` になる
- `SeigEntry::encode_to_vec` / `encode_into` / `encoded_size` が、不正な is_protected、per_sample_iv_size、constant IV の有無、constant IV の長さを `InvalidInput` で拒否する
- 既存の `SgpdBox` の encode / decode と PBT が、仕様準拠の入力を往復できる
- `cargo fmt --all --check` が成功する
- `cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz` が成功する
- `cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings` が成功する
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する
