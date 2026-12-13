# @shiguredo/mp4 を npm に公開する

- Created: 2026-10-31
- Completed: {YYYY-MM-DD}
- Branch: feature/add-npm-publish-mp4
- Polished: {YYYY-MM-DD}
- Deps-Open: 0168

## 目的

MP4 ライブラリを JavaScript / TypeScript から利用できるように、既存の WebAssembly ビルドを `@shiguredo/mp4` として npm に公開する。利用者は Rust のツールチェーンや Wasm の生成手順を用意せずにインストールできる。

## 現状

- wasm-bindgen の生成物と `.wasm` を含む ESM パッケージは梱包できる。Node.js 22.14 以上では Wasm を同期初期化し、`import` / `require()` の両方から読み込める
- CI の `test-npm` は `.tgz` をインストールした Node.js のテストを実行する。一方、ブラウザーのテストはビルド出力を直接読み込むため、インストール済みパッケージの `exports` と `.wasm` の解決は検証していない
- `Release` ワークフローは `upload-wasm-assets` で GitHub Release に Wasm の成果物を添付し、`publish` で crates.io に公開する。npm への公開は未実施

## 設計方針

- Rust コア、Wasm バインディング、npm パッケージを同じリポジトリで管理する。`.wasm` は 1 個だけ同梱し、初期化は Node.js では同期、ブラウザーでは明示的な `init()` とする。WebCodecs 連携は `@shiguredo/mp4/webcodecs` に置く
- リリース対象のコミットから既存の Wasm ビルド手順で生成し、`npm pack` は 1 回だけ実行する。作成した `.tgz` を独立した利用プロジェクトにインストールし、Node.js の実行と型検査、Vite / Chromium での初期化と実際の MP4 の読み取りを CI で確認する
- バージョンの正本は Rust コアクレートの CalVer とする。Git タグ、梱包済みの npm マニフェスト、梱包済み Wasm の `version()` が一致しない場合は公開しない
- 初回は権限者が 2 要素認証を使い、検証済みの `.tgz` を `--access public --tag canary` で公開する。次回からは [npm Trusted Publishing](https://docs.npmjs.com/trusted-publishers/) を使い、GitHub Actions の npm 公開ジョブは OIDC で認証する。検証後に再梱包しない
- `-canary.N` のタグは `canary`、安定版のタグは `latest` に割り当て、他のタグでは公開しない。README は公開状況に合わせてインストール方法と対応環境を示す

## 完了条件

- 同じ `.tgz` に対する Node.js / TypeScript と Vite / Chromium の利用側テストが通り、その成果物だけが公開に渡る
- Git タグ、Rust コア、npm マニフェスト、Wasm のバージョンが一致しない場合に公開が止まる
- `npm install @shiguredo/mp4@canary` で初回の公開版を利用できる
- 次の新しい公開バージョンを、長期トークンを使わず Git タグから公開できる。canary では `latest` が更新されない
