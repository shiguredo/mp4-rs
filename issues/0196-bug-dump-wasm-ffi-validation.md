# `examples/dump_wasm` の FFI 境界で長さと NULL を検証する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-dump-wasm-ffi-validation
- Polished: {YYYY-MM-DD}

## 目的

公開される wasm の FFI 関数で、負の長さや NULL ポインタによって未定義動作や巨大なメモリ確保が起きないようにする。

## 現状

`examples/dump_wasm/src/lib.rs` の `dump` は、`bytes_len: i32` を `usize` に変換して `std::slice::from_raw_parts` に渡す。負の値は巨大な `usize` になり、`bytes` が NULL の場合も長さ 0 のスライスに対して NULL を渡すと未定義動作になる。`allocate_vec` は負の `len` をそのまま `vec![0; len as usize]` に渡し、`vec_offset` / `vec_len` は NULL を検証しない。`free_vec` は同じポインタの二重 `Box::from_raw` を防がない。

`examples/dump_wasm` は `unsafe` を許可した小さな FFI 例で、GitHub Pages に公開される。

open / pending の issue に重複はない。

## 設計方針

- `bytes_len` のような長さを負値・ゼロ・上限超過で検証し、`from_raw_parts` に渡す前に範囲を確定する。
- 長さ 0 の場合は NULL ポインタでも安全な空スライスを作り、長さが正の場合は NULL を拒否する。
- `allocate_vec` は負の長さを拒否し、`vec_offset` / `vec_len` は NULL を拒否する。`free_vec` の二重解放は呼び出し側の契約として文書化し、可能ならテスト用の所有権管理を追加する。
- 検証は安全なヘルパー関数に分け、単体テストで負値、NULL、境界値を確認する。
- `examples/dump_wasm` の単体テストは現在の CI の `cargo test --workspace --exclude dump_wasm` から外れて実行されていないため、CI の `ci` ジョブに `cargo test -p dump_wasm` を追加する。

## 完了条件

- `dump` に負の `bytes_len` や不正な NULL ポインタを渡しても、未定義動作にならずエラーまたは空の結果を返す。
- `allocate_vec` が負の長さで巨大な確保を試みない。
- `vec_offset` / `vec_len` の NULL 入力と `free_vec` の扱いが文書化され、テストされる。
- `cargo fmt --all --check` と `cargo test -p dump_wasm` が成功する。
- CI の `ci` ジョブで `cargo test -p dump_wasm` が実行される。
