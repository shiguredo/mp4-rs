# `examples/dump_wasm` の FFI 境界で長さと NULL を検証する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-dump-wasm-ffi-validation
- Polished: 2026-12-22

## 目的

GitHub Pages の MP4 Dump で、範囲外の長さや NULL を生ポインタの参照や入力バッファーの確保より前に扱い、未定義動作や容量超過によるパニックを防ぐ。呼び出し側が FFI の拒否と MP4 のデコードエラーを区別できるようにする。

## 現状

`examples/dump_wasm/src/lib.rs` の `dump` は、`bytes_len: i32` を `usize` に変換して `std::slice::from_raw_parts` に渡す。wasm32 では `-1` が 4,294,967,295 になり、`u8` のスライス長の上限 `isize::MAX`（2,147,483,647）を超える。長さ 0 でも NULL は `from_raw_parts` の安全性の前提を満たさない。

`allocate_vec` の `vec![0; len as usize]` は負値の場合、巨大な領域を確保する前に容量超過でパニックになる。正値は `i32::MAX` までそのまま確保に使う。`vec_offset` / `vec_len` は NULL を検証せずに参照を作り、`free_vec` は無条件に `Box::from_raw` に渡す。

`.github/workflows/deploy.yml` が公開する `examples/dump_wasm/index.html` の `dump()` は、ファイル全体を読み込み、確保結果を確認せずにコピーする。`free_vec` に渡すのは出力だけで、入力のハンドルは解放していない。

open / pending の issue に重複はない。

## 設計方針

- このサンプルでは 1 ファイル分の JS の `ArrayBuffer` と Wasm の入力 `Vec` のデータ長を合計 128 MiB 以内にするため、`MAX_INPUT_BYTES` を 64 MiB（67,108,864 バイト）とする。ISO/IEC 14496-12:2022 の 4.2.2 が定めるボックスサイズとは別の入力制限で、解析結果・出力を含む総メモリの上限や確保成功の保証ではない。
- `allocate_vec` と `dump` は共通の安全なヘルパーで `i32` の長さを検査する。負値と上限超過は確保・スライス生成・デコードをせず NULL を返す。範囲内だけ `usize` に変換する。
- `allocate_vec(0)` は空の `Vec` の非 NULL ハンドルを返す。`dump` は長さ 0 ならポインタによらず `&[]` を使う。正の長さで NULL なら拒否して NULL を返す。それ以外の有効な入力は従来どおり、成功時は JSON、デコード失敗時はエラー文字列を格納した非 NULL ハンドルを返す。
- `vec_offset(NULL)` は NULL、`vec_len(NULL)` は空の長さ 0 と区別できる `-1` を返す。`free_vec(NULL)` は何もしない。NULL の判定は参照生成・`Box::from_raw` より前に行う。
- 生ポインタを参照・解放する 4 関数は Wasm のエクスポート名と引数・戻り値を保ち、Rust では `unsafe fn` として `# Safety` に契約を書く。不要になる `#[expect(clippy::not_unsafe_ptr_arg_deref)]` は外す。
  - `dump` で長さが 1 以上かつ上限以下でポインタが非 NULL の場合、呼び出し中に変更されず、単一の割り当て内でその長さを読み出せる初期化済み領域が必要。
  - 非 NULL のハンドルは同じインスタンスが返した未解放のものだけを使い、排他的に扱い、使用後に 1 回だけ解放する。任意の非 NULL ポインタの妥当性の検査や二重解放の検出は対象外とし、テスト専用の所有権管理は追加しない。
- `index.html` は上限を画面に明記し、同じ値を返す Wasm の `max_input_bytes()` と `file.size` を `arrayBuffer()` より前に比較する。上限超過、確保または `dump` の戻り値が 0 の場合はエラーを表示し、失敗したハンドルを後続処理に渡さない。成功・途中終了とも `finally` で取得済みの非 NULL ハンドルを出力、入力の順に各 1 回解放する。
- `dump_wasm` は `cdylib` のみで現状のテストは 0 件。`examples/dump_wasm/src/lib.rs` の `#[cfg(test)]` 内でヘルパーと FFI の境界値を検証する。`.github/workflows/ci.yml` の `ci` ジョブはワークスペースのテストから `dump_wasm` を除外しているため、除外は維持し、直後に `cargo test -p dump_wasm` を追加する。

## 完了条件

- ヘルパーは 0、1、上限ちょうどを受理する。`i32::MIN`、`-1`、上限 + 1、`i32::MAX` は拒否し、`allocate_vec` と `dump` もこれらの長さでパニックせず NULL を返す。上限ちょうどの検査に大容量の実確保は不要。
- `dump(NULL, 1)` は NULL、`dump(NULL, 0)` と空の入力バッファーの `dump` はともに `InsufficientBuffer` を含むエラー文字列を返す。空のハンドルの長さは 0。NULL に対する `vec_offset`、`vec_len`、`free_vec` の上記動作を確認する。二重解放や解放後の参照をテストで実行しない。
- `tests/testdata/black-h264-video.mp4` を確保した入力にコピーして `dump` すると先頭のボックスが `ftyp` の JSON を取得できる。テストでも入力・出力を各 1 回解放する。ページ側は上限超過を読み込み前に表示し、拒否後も次のファイルを処理できる。
- `cargo fmt --all --check`、`cargo test -p dump_wasm`、`cargo build --release --target wasm32-unknown-unknown -p dump_wasm` が成功する。
- CI の `ci` ジョブで `cargo test -p dump_wasm` が実行される。

## 解決方法

- `examples/dump_wasm/src/lib.rs` に `MAX_INPUT_BYTES = 64 * 1024 * 1024` と `checked_len(i32) -> Option<usize>` を追加した。負値と上限超過は `None` とし、`allocate_vec` と `dump` は領域確保・スライス生成・デコードの前に拒否して NULL を返す。`MAX_INPUT_BYTES` のコメントに ISO/IEC 14496-12:2022 4.2.2 のボックスサイズとは別の入力制限であり、総メモリの上限や確保成功の保証ではない旨を記載した。
- `allocate_vec(0)` は空の `Vec` の非 NULL ハンドルを返す。`dump` は長さ 0 ならポインタによらず `&[]` を使い、正の長さで NULL なら NULL を返す。有効な入力は従来どおりデコードし、成功時は JSON、失敗時はエラー文字列を格納した非 NULL ハンドルを返す。`vec_offset(NULL)` は NULL、`vec_len(NULL)` は `-1`、`free_vec(NULL)` は何もしない。`vec_len` は `i32` に収まらない長さも `-1` とし、NULL 判定は参照生成や `Box::from_raw` より前に行う。
- `dump` / `vec_offset` / `vec_len` / `free_vec` はエクスポート名と引数・戻り値を保ち、Rust では `unsafe fn` にして `# Safety` に契約を記載した。不要になった `#[expect(clippy::not_unsafe_ptr_arg_deref)]` は削除し、`max_input_bytes() -> i32` を追加した。
- `examples/dump_wasm/index.html` に 64 MiB の上限を表示し、`max_input_bytes()` と `file.size` を `arrayBuffer()` より前に比較するようにした。上限超過、確保失敗、`dump` の戻り値 0、`vec_offset` / `vec_len` の異常はエラーを表示して後続処理に渡さない。取得済みの非 NULL ハンドルは `finally` で出力、入力の順に各 1 回解放し、入力要素の値をリセットして次のファイルを処理できるようにした。読み込み失敗の原因を保持して再表示し、`max_input_bytes` を持たない Wasm も検出する。
- `examples/dump_wasm/src/lib.rs` の `#[cfg(test)]` に 8 テストを追加し、ヘルパーが 0、1、上限ちょうどを受理し、`i32::MIN`、`-1`、上限 + 1、`i32::MAX` を拒否すること、`allocate_vec` と `dump` が不正な長さでパニックせず NULL を返すこと、`dump(NULL, 1)` が NULL、`dump(NULL, 0)` と空バッファーが `InsufficientBuffer` を含むエラー文字列を返すことを確認した。空ハンドルの長さ 0、NULL に対する `vec_offset` / `vec_len` / `free_vec` の動作、`tests/testdata/black-h264-video.mp4` をコピーして `dump` すると先頭が `ftyp` の JSON になることも確認し、入出力を各 1 回解放している。二重解放や解放後参照はテストで実行していない。
- `.github/workflows/ci.yml` の `ci` ジョブで `--exclude dump_wasm` を維持し、ワークスペースのテストの直後に `cargo test -p dump_wasm` を追加した。
