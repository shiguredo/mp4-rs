# CENC の `tenc` の保護パラメーターと `cbcs` の constant IV 長の検証を仕様に合わせる

- Created: 2026-12-19
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-cenc-constant-iv-validation
- Polished: {YYYY-MM-DD}

## 目的

ISO/IEC 23001-7:2023 9.1 と 10.4.1 に合わせて、`tenc` の `default_isProtected` / `default_Per_Sample_IV_Size` の組み合わせと、保護スキームごとの constant IV 長を検証する。issue 0172 で `seig` エントリーの constant IV の有無条件と保護パラメーターの検証は仕様に合わせたが、`tenc` の保護パラメーターとスキームごとの constant IV 長は対象外として残した。

## 現状

- `TencBox` の decode / encode は `default_isProtected` と `default_per_sample_iv_size` の値域だけを検査し、`default_isProtected == 0` で `default_per_sample_iv_size` が 8 / 16 の入力を拒否しない。ISO/IEC 23001-7:2023 9.1 は、保護されていないサンプルの `Per_Sample_IV_Size` を 0 としている。
- `SeigEntry` と `TencBox` は constant IV の長さが 8 / 16 であることだけを検査し、スキームが `cbcs` の場合は 16 バイトでなければならないことを検査しない。ISO/IEC 23001-7:2023 10.4.1 は、`cbcs` の `default_constant_IV_size` と `constant_IV_size` を 16 とすることを要求している。
- `tests/test_demux_fmp4_segment.rs` と `tests/test_mux_fmp4_segment.rs` には、`cbcs` で 8 バイトの constant IV を使っているテストがある。
- issue 0172 の解決方法に、保護スキームごとの constant IV 長の検証と `tenc` の `is_protected = 0` / `Per_Sample_IV_Size` の組み合わせが対象外として残っている。

## 設計方針

- `TencBox` の decode / encode で、`default_isProtected` が 0 / 1 以外、`default_Per_Sample_IV_Size` が 0 / 8 / 16 以外、`default_isProtected == 0` で `default_Per_Sample_IV_Size != 0` の入力を `InvalidData` / `InvalidInput` で拒否する。
- `tenc` の constant IV の有無は ISO/IEC 23001-7:2023 8.2 の構文に従い、`default_isProtected == 1 && default_Per_Sample_IV_Size == 0` の場合だけ constant IV を要求する。`seig` のように `default_Per_Sample_IV_Size == 0` だけでは constant IV を読まない。
- 保護スキームは `schm` の `scheme_type` から決まるため、スキーム種別を保持している層で `cbcs` の constant IV 長が 16 バイトであることを検査する。`tenc` の `default_constant_IV` と `seig` の `constant_IV` の両方を対象にする。
- 既存のテストで `cbcs` に 8 バイトの constant IV を使っている箇所を 16 バイトに更新し、8 バイトの `cbcs` constant IV が `InvalidData` / `InvalidInput` になるテストを追加する。
- `seig` の constant IV 長の 8 / 16 検査自体は `SeigEntry` に残し、スキーム固有の 16 バイト検査はスキームを知る層で行う。
- `CHANGES.md` の `## develop` に `[FIX]` を追加する。

## 完了条件

- `tenc` の `default_isProtected == 0` で `default_per_sample_iv_size` が 8 / 16 の入力が decode で `InvalidData`、encode で `InvalidInput` になる。
- `tenc` の `default_isProtected` が 0 / 1 以外、`default_per_sample_iv_size` が 0 / 8 / 16 以外の入力も従来どおり拒否される。
- `cbcs` の `tenc` の `default_constant_IV` と `seig` の constant IV が 8 バイトの入力が拒否される。
- `cbcs` の constant IV が 16 バイトの既存のテストが成功する。
- 既存の `seig` の constant IV 長の 8 / 16 検査と、`cbc1` / `cenc` / `cens` の扱いが変わらない。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
