# @shiguredo/mp4

MP4 / fMP4 のデマルチプレックスとマルチプレックスを WebAssembly で行う JavaScript / TypeScript ライブラリです。

> [!NOTE]
> このパッケージは npm への公開準備中です。現在は npm からインストールできません。公開手順とリリースワークフローはまだ整備していません。

## 特徴

- MP4 ファイルと fMP4 セグメントの読み書きに対応
- H.264 / H.265 / VP8 / VP9 / AV1、AAC / Opus / FLAC、TTML / WebVTT / tx3g のサンプルエントリーに対応
- CENC で保護された `encv` / `enca`、`pssh`、サンプル単位の暗号化情報に対応
- fMP4 の `styp` と CMAF の構造ブランド (`cmfc` / `cmfs`) に対応
- Node.js とブラウザーの両方で利用可能
- ESM のみのパッケージ。CommonJS 向けのビルドは同梱しない
- Node.js 22.14 以上では `require()` でも読み込める
- wasm-bindgen が生成した型定義を同梱

## 動作環境

| 環境       | 要件                                    |
| ---------- | --------------------------------------- |
| Node.js    | 22.14 以上                              |
| ブラウザー | ESM と WebAssembly に対応したブラウザー |
| TypeScript | `lib` に `ESNext.Disposable` が必要     |

Node.js 22.14 未満、CommonJS 専用の古いバンドラー、`require()` の ESM 相互運用に対応していない環境は対象外です。

## インストール

公開後は次のコマンドでインストールできます。

```bash
npm install @shiguredo/mp4
```

現在は公開準備中のため、リポジトリからビルドして利用してください。

## Node.js での使い方

### ESM

```js
import { Mp4FileDemuxer, version } from "@shiguredo/mp4";

console.log(version());
```

### CommonJS

CommonJS 向けのビルドは同梱していませんが、Node.js 22.14 以上では ESM の Node.js 用エントリーを `require()` で読み込めます。

```js
const { Mp4FileDemuxer, version } = require("@shiguredo/mp4");

console.log(version());
```

## ブラウザーでの使い方

ブラウザーでは wasm を明示的に初期化する必要があります。`init()` を 1 回だけ呼んでください。

```js
import init, { Mp4FileDemuxer } from "@shiguredo/mp4";

await init();

const demuxer = new Mp4FileDemuxer();
// ...
demuxer.free();
```

Vite などのバンドラーでは、パッケージ内の `.wasm` が自動的にアセットとして解決されます。

## デマルチプレックスの例

```js
import fs from "node:fs";
import { Mp4FileDemuxer } from "@shiguredo/mp4";

const bytes = new Uint8Array(fs.readFileSync("input.mp4"));
const demuxer = new Mp4FileDemuxer();

try {
  for (;;) {
    const requiredJson = demuxer.requiredInput();
    if (requiredJson === undefined) {
      break;
    }

    const { position, size } = JSON.parse(requiredJson);
    const end = size === null ? bytes.length : position + size;
    demuxer.handleInput(position, bytes.subarray(position, end));
  }

  const tracks = JSON.parse(demuxer.tracks());
  for (;;) {
    const sampleJson = demuxer.nextSample();
    if (sampleJson === undefined) {
      break;
    }
    const sample = JSON.parse(sampleJson);
    // sample を処理する
  }
} finally {
  demuxer.free();
}
```

`requiredInput()` の `size` が `null` の場合は、ファイル末尾までのデータが必要であることを表します。

マルチプレックスの例は [crates/wasm/examples/mux.js](https://github.com/shiguredo/mp4-rs/blob/develop/crates/wasm/examples/mux.js) を参照してください。

## API

| クラス / 関数         | 用途                                                  |
| --------------------- | ----------------------------------------------------- |
| `Mp4FileDemuxer`      | MP4 ファイルのデマルチプレックス                      |
| `Mp4FileMuxer`        | MP4 ファイルのマルチプレックス                        |
| `Mp4FileMuxerOutput`  | マルチプレックス結果の出力                            |
| `Fmp4SegmentDemuxer`  | fMP4 の初期化セグメントとメディアセグメントの読み取り |
| `Fmp4SegmentMuxer`    | fMP4 の初期化セグメントとメディアセグメントの生成     |
| `Fmp4FileDemuxer`     | fMP4 ファイル全体のデマルチプレックス                 |
| `Mp4FileKindDetector` | MP4 / fMP4 の種別判定                                 |
| `version()`           | ライブラリのバージョン                                |

トラック情報・サンプル情報・サンプルエントリーは JSON 文字列で受け渡します。JSON のスキーマと各メソッドの詳細は [WebAssembly API のドキュメント](https://github.com/shiguredo/mp4-rs/blob/develop/crates/wasm/README.md) を参照してください。

## メモリの解放

wasm-bindgen が生成したクラスは `free()` で明示的に解放してください。TypeScript の `using` 宣言を使う場合は、`lib` に `ESNext.Disposable` を追加してください。

```ts
import { Mp4FileDemuxer } from "@shiguredo/mp4";

using demuxer = new Mp4FileDemuxer();
```

`free()` を呼ばなかった場合も `FinalizationRegistry` による解放が試みられますが、確実な解放は `free()` または `using` で行ってください。

## CENC / CMAF

CENC で保護されたサンプルを扱う場合は、`encv` / `enca` のサンプルエントリーに `sinf` (`schm` / `schi` / `tenc`) を含め、各サンプルに `encryption_info` を指定します。CENC は fMP4 の `Fmp4SegmentMuxer` / `Fmp4SegmentDemuxer` で扱い、非フラグメント MP4 の `Mp4FileMuxer` は対応していません。詳細な JSON スキーマは [WebAssembly API のドキュメント](https://github.com/shiguredo/mp4-rs/blob/develop/crates/wasm/README.md) を参照してください。

fMP4 の `Fmp4SegmentMuxer.withOptions()` では次のオプションを指定できます。

- `psshBoxes`: 初期化セグメントに書き込む `pssh` ボックス群
- `styp`: メディアセグメントの先頭に書き込む `styp` ボックス
- `cmaf`: `"cmfc"` を指定すると CMAF の構造ブランド (`cmfc` / `cmfs`) で出力する

`styp` と `cmaf` は同時に指定できません。`Mp4FileMuxer` はこれらの fMP4 専用オプションを受け付けません。

## 制限

- Node.js 22.14 未満では `require()` を利用できません
- CommonJS 専用のバンドラーは対象外です
- 暗号化されたサンプルの復号は行いません。暗号化されたペイロードとメタデータをそのまま扱います
- `Sample.sample_entry` の `unknownBoxes` にコーデック設定ボックスを含める必要があります。CENC の `encv` / `enca` ではコーデック設定ボックスが型付きフィールドにならないためです

## 開発

### ビルド

wasm-bindgen の CLI は `Cargo.lock` に固定されたクレートと同じバージョンを使用してください。CI と Release では binaryen の `version_125` を使用しています。

```bash
cargo build -p wasm --target wasm32-unknown-unknown --profile release-wasm

wasm-bindgen --target web \
  --out-dir crates/wasm/pkg/web \
  target/wasm32-unknown-unknown/release-wasm/mp4_wasm.wasm

wasm-opt -Oz --strip-debug --enable-bulk-memory \
  -o crates/wasm/pkg/web/mp4_wasm_bg.wasm \
  crates/wasm/pkg/web/mp4_wasm_bg.wasm
```

wasm の生成後、このディレクトリで npm パッケージの成果物を作ります。

```bash
cd crates/wasm/npm
vp install
vp run build
```

`vp run build` は `crates/wasm/pkg/web/` の生成物を `dist/` にコピーします。`package.json` のバージョンがルートの `Cargo.toml` と一致しない場合は失敗するため、必要に応じて `vp run sync-version` を実行してください。

### テスト

```bash
vp check
vp exec tsc --noEmit
vp run test:node
vp exec playwright install chromium
vp run test:browser
vp run test:install
```

`vp run test:install` は `npm pack` で tarball を作り、一時ディレクトリにインストールして CommonJS の `require()` と ESM の `import` の両方を検証します。

### tarball の確認

```bash
vp pm pack
# または
npm pack --dry-run --json
```

`vp pack` は tsdown によるライブラリビルドであり、tarball の作成は行いません。npm 公開前の最終確認には、`npm publish` と同じ packer を使う `npm pack --dry-run` を推奨します。

## ライセンス

Apache-2.0。詳細は [LICENSE](./LICENSE) を参照してください。
