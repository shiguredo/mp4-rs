# Wasm の CENC と VP9 で省略可能な JSON メンバーの読み取りを共通化する

- Created: 2026-12-13
- Completed: {YYYY-MM-DD}
- Branch: feature/refactor-wasm-optional-json-member
- Polished: {YYYY-MM-DD}

## 目的

JSON のキーの省略と `null` を同じように扱う規則を 1 か所にまとめ、CENC と VP9 の片方だけで判定が変わるのを防ぐ。

## 現状

`cenc::optional_member` と `webcodecs::video::vp9::non_null_member` は、どちらも `nojson::RawJsonValue` から指定したメンバーを取り出し、キーがない場合と値が `null` の場合に `None` を返す。前者は `mux_sample` と `sample_entry::cenc_entry` からも使われている。

## 設計方針

- CENC にも WebCodecs にも依存しない Wasm クレート内のモジュールに共通関数を置き、公開範囲はクレート内に限る
- 共通関数はメンバーの取得と `null` の判定だけを行う。値の型変換、既定値の選択、VP9 の色情報の上書きは呼び出し側に残す

## 完了条件

- 両関数の呼び出し元が同じ実装を使い、Wasm の公開 API と JSON の形式が変わらない
- キーの省略と `null` は `None`、`false` や `0` は元の値を保持した `Some` になり、オブジェクト以外からメンバーを取得すると `nojson::JsonParseError` が返る
- CENC の `parse_pssh_box` で `data` の省略と `null` がともに空の配列になり、VP9 の `apply_colour_space` で未指定の色情報は維持され、明示した `fullRange: false` は反映されることをテストで確認できる
