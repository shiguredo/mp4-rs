# `SencBox` が `senc` のサブサンプル暗号化フラグを保持しない

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-senc-subsample-flag-not-preserved
- Polished: {YYYY-MM-DD}

## 目的

`senc` の flags `0x000002` を保持し、サブサンプルを持たないサンプルだけの入力でもデコードとエンコードでフラグとサブサンプル表を失わないようにする。

## 現状

`src/boxes_cenc.rs` の `SencBox::decode_with_iv_size` は、`FullBoxHeader` の flags から `subsample_encryption` を読み取るが、`SencBox` は `samples: Vec<SencSample>` だけを保持し、フラグを保存しない。エンコード時の `SencBox::uses_subsample_encryption` は、`samples` のいずれかに空でない `subsamples` があるかを調べてフラグを決める。`FullBox::full_box_flags` と `Encode for SencBox` もこの結果を使う。

そのため、flags `0x000002` が立っていて各サンプルの `subsample_count` が 0 の `senc` をデコードして再エンコードすると、flags は 0 になり、各サンプルの `subsample_count` の 2 バイトも書き出されない。`SencSample::aux_info_size` は呼び出し側が渡す `subsample_encryption` を必要とするが、`SencBox` はデコード時のフラグを返せない。

open / pending の issue に重複はない。

## 設計方針

- `SencBox` に、読み取ったフラグを保持するフィールドを追加する。対応するフラグは `0x000002` だけなので `subsample_encryption: bool` とし、`FullBox::full_box_flags` と `Encode for SencBox` はこの値を使う。`SencBox::uses_subsample_encryption` はサブサンプル列から推測せず、保持したフラグを返す。
- `decode_with_iv_size` はフラグを保存する。後続の 0178 と 0190 は、サンプル数だけの形式とサンプルごとの形式のどちらでもこのフィールドを保持する。`subsample_encryption` が true の場合、サブサンプルを持たないサンプルにも `subsample_count` の 2 バイトを保持する。
- エンコードで、`subsample_encryption` が false なのに空でない `subsamples` を持つサンプルがある場合は、サブサンプルを黙って落とさないよう `InvalidInput` を返す。true で空の場合は、`subsample_count = 0` として書き出す。
- `SencBox` を構築する mux やテストの構造体リテラルには、フラグを明示する。mux はサンプルに空でない `subsamples` がある場合に true とする。
- 公開 API にフラグのフィールドを追加するため、`CHANGES.md` の `## develop` に `[CHANGE]` を記載する。

## 完了条件

- flags `0x000002` が立ち、全サンプルの `subsample_count` が 0 の `senc` をデコードして再エンコードすると、フラグとバイト列が元の入力と一致する。
- flags `0x000002` が立ち、空のサブサンプルだけを持つサンプルをエンコードすると、各サンプルに `subsample_count = 0` の 2 バイトが書き出される。
- flags `0x000002` が立っていない `senc` に空でないサブサンプルをエンコードしようとすると `InvalidInput` になる。
- flags `0x000002` が立っていない `senc` の往復でフラグとバイト列が変わらない。
- `SencBox` を構築する既存の箇所が新しいフィールドに対応し、既存テストが成功する。
- `CHANGES.md` の `## develop` に `[CHANGE]` がある。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
