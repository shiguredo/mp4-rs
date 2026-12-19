# `SmhdBox::balance` が符号なし 8.8 のため、左寄りの balance を表せない

- Created: 2026-09-29
- Completed: 2026-12-19
- Branch: feature/fix-smhd-balance-sign
- Polished: 2026-12-19
- Refreshed: 2026-11-14

## 目的

`smhd` の `balance` を、ISO/IEC 14496-12:2022 の符号付き 8.8 として読み書きする。今の型は全左（-1.0）を保持できず、そのバイト列を読むと 255.0 になる。

## 現状

ISO/IEC 14496-12:2022 の 12.2.2.2 は `template int(16) balance` である。12.2.2.3 は、これを固定小数 8.8 とし、0 が中央、全左が -1.0、全右が +1.0 としている。

`src/boxes_moov_tree.rs` の `SmhdBox::balance` の型は `FixedPointNumber<u8, u8>` である。doc は「0.0 が中央、-1.0 が全左、+1.0 が全右」と書いている。同じファイルの `MvhdBox::volume` と `TkhdBox::volume` は `FixedPointNumber<i8, u8>` である。

`FixedPointNumber` の encode / decode は整数部と小数部をその型のまま並べる。ワイヤ上の `0xFF00`（-1.0）は、整数部 `u8` の 255 と小数部 0 になる。-1.0 を作って encode することは、この型ではできない。

公開フィールドの型が変わる。`SmhdBox::DEFAULT_BALANCE` の型も変わる。

## 設計方針

- `balance` と `DEFAULT_BALANCE` を `FixedPointNumber<i8, u8>` にする
- 0 の既定値はそのままにする
- `SmhdBox::balance` の doc に、0 が中央、-1.0 が全左、+1.0 が全右であるという意味と、出典として ISO/IEC 14496-12:2022 の 12.2.2.3 を記載する（現行 doc に節番号は無いので追記する）
- `pbt/tests/prop_boxes.rs` と `pbt/tests/prop_container_boxes.rs` で `balance` を生成している箇所の `balance_int` を `sample_u8` から `sample_i8` に追従させる（`balance_frac` は `u8` なので `sample_u8` のまま）
- `CHANGES.md` の develop に `[CHANGE]` を追記する。`FixedPointNumber<u8, u8>` から `FixedPointNumber<i8, u8>` への型変更で後方互換が無いためであり、種別順（CHANGE → ADD → UPDATE → FIX）に従って既存の `[FIX]` より前に置く
- Branch は `feature/fix-smhd-balance-sign` のままとする。作業の主目的はバグ修正であり、後方互換の無さは `CHANGES.md` の種別で表す（`MdhdBox::language` の型変更のときと同じ扱い）

## 完了条件

- サイズ 16、種別 `smhd`、version 0、flags 0、balance フィールドが `0xFF00`、reserved が 0 のボックスをデコードすると、整数部 -1、小数部 0 になる。今はこの balance フィールドが整数部 255、小数部 0 になる
- 整数部 -1、小数部 0 をエンコードすると、balance フィールドが `0xFF00` になる
- `0x0100` をデコードすると整数部 1、小数部 0 になり、整数部 1、小数部 0 をエンコードすると `0x0100` になる。`0x0000` も同様に往復する（負値対応のあとも、この 2 値の分解とバイト列が変わらないことの回帰確認）
- `SmhdBox::balance` と `SmhdBox::DEFAULT_BALANCE` の型が `FixedPointNumber<i8, u8>` になっている
- `SmhdBox::balance` の doc に、0 が中央、-1.0 が全左、+1.0 が全右であることと、ISO/IEC 14496-12:2022 の 12.2.2.3 が記載されている
- `pbt/tests/prop_boxes.rs` と `pbt/tests/prop_container_boxes.rs` の `balance` を生成する箇所が、整数部 `balance_int` を `sample_i8`、小数部 `balance_frac` を `sample_u8` で生成するように追従している
- `CHANGES.md` の develop に `[CHANGE]` エントリがある
- CI と同じ次のコマンドが warning なしで通る: `cargo fmt --all --check` / `cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz -- -D warnings` / `cargo clippy --all-targets -- -D warnings`（`fuzz/` 内で実行。CI では Windows 以外が対象） / `cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz` / `cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`（環境変数 `RUSTDOCFLAGS="-D warnings"` を設定）

## 解決方法

- `src/boxes_moov_tree.rs`
  - `SmhdBox::balance` と `SmhdBox::DEFAULT_BALANCE` の型を `FixedPointNumber<i8, u8>` に変更する
  - `SmhdBox::balance` の doc に ISO/IEC 14496-12:2022 の 12.2.2.2 と 12.2.2.3、符号付きの固定小数 8.8 の意味、0 が中央、-1.0 が全左、+1.0 が全右、-0.5 が `0xFF80` になること、将来の改訂で変わる可能性があることを記載する
- `tests/test_boxes_moov_tree.rs`
  - 固定バイト列のテストを追加し、`0xFF00`（-1.0）、`0x0100`（1.0）、`0x0000`（0.0）、`0xFF80`（-0.5）のデコードとエンコード、サイズ 16 を確認する
- `pbt/tests/prop_boxes.rs`、`pbt/tests/prop_container_boxes.rs`
  - `balance_int` を `sample_i8` に変更し、`balance_frac` は `sample_u8` のままにする
  - `MinfBox` の PBT で `MediaHeader::Smhd` 経由の `balance` がエンコード前と一致することを確認する
- `fuzz/fuzz_targets/fuzz_basic_types.rs`
  - `FixedPointNumber<u8, u8>` の型組み合わせのコメントを、ボックス用途ではなく公開 API の型組み合わせとしての説明に変更する
- `CHANGES.md`
  - 公開フィールドの型変更と後方互換のない変更として `[CHANGE]` を追記する
