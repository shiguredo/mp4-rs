# Node.js 向けの型定義から DOM への依存を除く

- Created: 2026-12-07
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-node-types-require-dom
- Polished: {YYYY-MM-DD}

## 目的

Node.js の TypeScript プロジェクトで、DOM の型を追加せずに `@shiguredo/mp4` の MP4 / fMP4 API を利用できるようにする。

## 現状

パッケージの `exports` で `node` 条件から選ばれる型定義は、ブラウザー向け Wasm バインディングの宣言を再エクスポートする。その宣言には、Node.js での同期初期化には不要な `RequestInfo`、`BufferSource`、`WebAssembly` を参照する初期化 API が含まれる。

梱包した `.tgz` を独立した TypeScript プロジェクトにインストールして `@shiguredo/mp4` から `Mp4FileDemuxer` をインポートすると、`module` / `moduleResolution` が `NodeNext`、`lib` が `ES2022` と `ESNext.Disposable`、`types` が `node`、`skipLibCheck` が `false` の設定で型検査に失敗する。リポジトリ内の型検査は `DOM` を含むため、この不具合を検出しない。

## 設計方針

- Node.js 向けの公開型に、同じ Wasm ビルドから `wasm-bindgen --target nodejs` で生成した型定義を使う
- Node.js 向けのエントリーは同期初期化を維持し、初期化用の関数は公開せず、実行時のエクスポートと型定義を一致させる
- npm に同梱する `.wasm` は引き続き 1 個とし、ブラウザー向けの `init()` と `@shiguredo/mp4/webcodecs` の型を変更しない

## 完了条件

- `.tgz` からインストールした `@shiguredo/mp4` を Node.js 向けの設定でインポートし、`DOM` を追加せず `skipLibCheck: false` のまま `tsc --noEmit` が通る
- 上記の型検査を npm パッケージの CI で実行する
- 最小サポート版の Node.js 22.14 で既存の ESM `import` と `require()` を使った実ファイルのデマルチプレックスが通る
