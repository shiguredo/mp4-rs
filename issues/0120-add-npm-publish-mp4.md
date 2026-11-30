# @shiguredo/mp4 を npm に公開する

- Created: 2026-10-31
- Completed: {YYYY-MM-DD}
- Branch: feature/add-npm-publish-mp4
- Polished: {YYYY-MM-DD}

## 目的

MP4 ライブラリを JavaScript / TypeScript から容易に利用できるようにするため、`crates/wasm` の WebAssembly ビルドを npm パッケージ `@shiguredo/mp4` として公開する。現状の配布手段は GitHub Release の tarball のみで、ブラウザ・Node からの利用には利用者自身が wasm のロードを実装し、生成されたバインディングを配置する必要がある。

## 現状

- `crates/wasm` は 0121 で wasm-bindgen ベースの API に移行済みである。生ポインタの C ABI は廃止し、`Mp4FileDemuxer` / `Mp4FileMuxer` / `Fmp4SegmentMuxer` / `Fmp4SegmentDemuxer` / `Fmp4FileDemuxer` / `Mp4FileKindDetector` のクラスと `version()` を公開している
- `wasm-bindgen --target nodejs` と `--target web` で `crates/wasm/pkg/node` / `crates/wasm/pkg/web` に `.js` / `.d.ts` / `.wasm` を生成できる
- 配布は `release.yml` の `upload-wasm-assets` ジョブによる GitHub Release の tarball のみ (`mp4-{version}_wasm.tar.gz`、`node/` と `web/` を含む)
- 2026-11-29: `crates/wasm/js` のパッケージ整備を開始した。ESM のみとし、Node.js 22.14 以上では Node 用の同期初期化ラッパーで `require()` も利用できる。npm への公開は未実施
- `@shiguredo/mp4/webcodecs` の `WebCodecsFmp4Muxer` で、WebCodecs の `EncodedVideoChunk` / `EncodedAudioChunk` から fMP4 を生成できる

## 設計方針

- パッケージは別リポジトリではなく本リポジトリに置く。wasm は `shiguredo_mp4` の配布形態の 1 つであり、JSON スキーマと型定義の整合を同一 CI で検証できるようにするため
- パッケージのプロジェクトルートは `crates/wasm/js/` とし、パッケージマネージャーに pnpm、JS 側のビルド・テスト・lint に vite-plus (`vp` CLI) を使う
  - Node / pnpm のバージョンは `package.json` の `packageManager` / `engines` で宣言する (Rust の `rust-toolchain.toml` との対応)
- パッケージ名は `@shiguredo/mp4` とする。`@shiguredo/mp4` と `@shiguredo/mp4-wasm` はどちらも npm に未登録である
- `.wasm` はパッケージに同梱する。サイズは gzip 後約 259 KiB、ESM のみの tarball は約 290 KB で同梱に十分小さい
- ESM のみとする。CJS ビルドは同梱しない
  - Node.js 用は `initSync` で同期的に wasm を初期化する ESM ラッパーを `exports` の `node` 条件で公開する
  - ブラウザー用は `wasm-bindgen --target web` の生成物を `browser` / `default` 条件で公開し、利用側は `init()` を呼ぶ
  - Node.js 22.14 以上では `require(esm)` により `require()` も利用できる。Node.js 22.14 未満の CJS 利用者は対象外とする
  - `--target bundler` は使わない。`--target web` と `init()` で Vite / Chromium の動作を確認済み
- パッケージのビルドは `cargo build` + `wasm-bindgen --target web` + `wasm-opt` で行い、`vp pack` は使わない
  - tarball の確認は `vp pm pack` または `npm pack --dry-run` を使う
- 型定義は wasm-bindgen が生成する `.d.ts` を同梱する。JSON API の型は `typescript_custom_section` で補い、Node 用エントリーの型は `node.d.ts` で再エクスポートする
  - 生成される `.d.ts` は `Symbol.dispose` を含むため、TypeScript の `lib` に `ESNext.Disposable` が必要になる旨を README に書く
- テストは Vitest (`vp test`) で Node 環境と実ブラウザーの両方で実行する
  - Node: wasm のロード、`require()` / `import`、demux / mux の動作確認
  - ブラウザー: Vitest Browser Mode (Playwright provider、Chromium) で実 wasm と実 MP4 データを使う
  - tarball を一時ディレクトリにインストールし、`require()` / `import` の両方で動作することを確認する
  - モックやスタブは使わない
- `ci.yml` に `test-npm` ジョブを追加する。Node.js 22 と 24 のマトリクスで、ビルド、`vp check`、型チェック、Node / ブラウザーテスト、tarball インストールテストを実行する
- WebCodecs 連携は別パッケージにせず、同一パッケージの `@shiguredo/mp4/webcodecs` サブパスとして提供する。`@shiguredo/mp4` 本体は汎用 MP4 API に保つ
- npm への公開は今回の整備では行わない。将来 `release.yml` に npm publish ジョブを追加する場合は、既存の wasm-opt 最適化フローを再利用し、タグのバージョンを `package.json` に注入し、canary タグは `--tag canary` で公開する
  - 初回公開は OIDC trusted publishing を使えない (npm CLI の制約)。手動で 1 回公開した後に Trusted Publisher を設定する
  - scoped パッケージの初回公開は `--access public` が必要になる
- npm バージョンは mp4-rs のバージョン (calver) と同一にし、`@shiguredo/mp4@2026.6.0` が GitHub Release と crates.io の同一バージョンに対応するようにする
  - `version()` の返り値と `package.json` の `version` が一致することを CI で検証する
  - 利用側が確認できるよう、`exports` に `./package.json` を含める

## 完了条件

今回の整備では npm への公開は行わない。公開に関する項目は将来のリリース作業で満たす。

- `crates/wasm/js/` に `@shiguredo/mp4` パッケージが存在し、wasm-bindgen の生成物 + 型定義 + wasm 同梱の構成でビルドできる
- `require()` / `import` / ブラウザ bundler の 3 経路で読み込める
- `vp test` で Node 環境とブラウザ (Playwright) 環境の両方のテストが pass する
- WebCodecs の EncodedVideoChunk / EncodedAudioChunk から fMP4 を生成できる
- `ci.yml` で JS 側のテストが実行される
- タグ push を契機に npm へ公開され、`npm install @shiguredo/mp4` で利用できる
- canary タグで `--tag canary` での公開が行われる
- `prek` のフックと `.gitignore` が Node 側のファイル (`node_modules` / `dist` 等) に対応している
