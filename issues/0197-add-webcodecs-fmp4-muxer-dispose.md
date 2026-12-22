# `WebCodecsFmp4Muxer` に `Symbol.dispose` を追加する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/add-webcodecs-fmp4-muxer-dispose
- Polished: {YYYY-MM-DD}

## 目的

`using` や `await using` による自動解放を `WebCodecsFmp4Muxer` でも使えるようにし、`free()` の呼び忘れによる wasm メモリと JS 側バッファの残留を防ぐ。

## 現状

wasm-bindgen が生成するクラスは `Symbol.dispose` に `free` を割り当てている（生成 JS の `Fmp4FileDemuxer.prototype[Symbol.dispose]` など）。一方、`js/src/webcodecs.js` の `WebCodecsFmp4Muxer` は `free()` を公開するが、`Symbol.dispose` を持たない。

`WebCodecsFmp4Muxer.free()` は `#freed` で二重呼び出しを防ぎ、`#samples` / `#chunks` をクリアする。しかし `using` で扱えないため、利用者が明示的に `free()` を呼ばない限り、`#chunks` と `#samples` は GC まで保持される。wasm の線形メモリは縮小されないため、GC 待ちの間も高水位が残る。

open / pending の issue に重複はない。

## 設計方針

- `WebCodecsFmp4Muxer` に `[Symbol.dispose]()` を追加し、既存の `free()` を呼び出す。
- `js/src/webcodecs.d.ts` のクラス宣言に `Symbol.dispose` のメソッドを追加する。
- `Symbol.dispose` が利用できない環境でも問題ないよう、既存の `free()` は維持する。
- ブラウザーのテストで、`Symbol.dispose` による解放後にバッファがクリアされ、wasm が解放されることを確認する。

## 完了条件

- `new WebCodecsFmp4Muxer(...)[Symbol.dispose]()` が呼べ、`free()` と同じ結果になる。
- 二重の `free()` は冪等に成功し、`free()` 後のメソッド呼び出しはエラーになる。
- TypeScript の型検査とブラウザーのテストが成功する。
