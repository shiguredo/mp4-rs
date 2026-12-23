# @shiguredo/mp4

[![npm](https://img.shields.io/badge/npm-%40shiguredo%2Fmp4-CB3837?logo=npm&logoColor=white)](https://www.npmjs.com/package/@shiguredo/mp4)
[![License](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](https://opensource.org/licenses/Apache-2.0)
[![Discord](https://img.shields.io/badge/Discord-%235865F2.svg?logo=discord&logoColor=white)](https://discord.gg/shiguredo)

> [!WARNING]
> このライブラリは開発中であり、仕様が積極的に変更される場合があります。

## 時雨堂のオープンソースソフトウェアについて

利用前に <https://github.com/shiguredo/oss> をお読みください。

## @shiguredo/mp4 について

`@shiguredo/mp4` は、ブラウザーで MP4 / fMP4 を読み書きするための JavaScript / TypeScript ライブラリです。Rust 製の [shiguredo/mp4-rs](https://github.com/shiguredo/mp4-rs) を WebAssembly として組み込んでいます。

WebCodecs の出力から fMP4 を作る場合は、`@shiguredo/mp4/webcodecs` を使います。

## 特徴

- MP4 / fMP4 の読み書き
  - MP4 ファイルと fMP4 セグメントからトラック情報とサンプルを読み取る
  - MP4 ファイル、fMP4 の初期化セグメントとメディアセグメントを書き出す
  - H.264 / H.265 / VP8 / VP9 / AV1、AAC / Opus / FLAC、TTML / WebVTT / tx3g のサンプルエントリーを扱う
- WebCodecs 連携
  - `EncodedVideoChunk` / `EncodedAudioChunk` から fMP4 を生成する
- CENC / CMAF
  - fMP4 で CENC の初期化データとサンプル単位の暗号化情報を扱う。暗号化されたデータは復号しない
  - fMP4 の `styp` と CMAF の構造ブランド (`cmfc` / `cmfs`) に対応する

## 動作環境

### ブラウザー

次の機能を使います。

- ES Modules (ESM)
- WebAssembly
- WebCodecs (WebCodecs 連携を使う場合のみ)

WebCodecs 連携では、利用するコーデックにブラウザーの WebCodecs 実装が対応している必要があります。

### Node.js

Node.js 22.14 以降で利用できます。Wasm はパッケージの読み込み時に同期的に初期化されます。

### TypeScript

TypeScript の型定義を同梱しています。ブラウザーで使う場合は `tsconfig.json` の `lib` に `DOM` と `ESNext.Disposable` を、Node.js で使う場合は `ESNext.Disposable` を含めてください。Node.js 向けの型定義は `DOM` を必要としません。

## 使い方

### インストール

次のコマンドでインストールできます。バージョンは mp4-rs と同一です。

```bash
# 利用するアプリのプロジェクトで実行する
npm install @shiguredo/mp4
```

開発中の版は次のコマンドでインストールできます。

```bash
npm install @shiguredo/mp4@canary
```

### ブラウザー

`@shiguredo/mp4` を読み込み、WebAssembly の初期化が完了してから処理を始めます。

#### MP4 ファイルを読む

次の例では、ブラウザーで `input.mp4` を取得し、トラック情報と最初のサンプルを読み取ります。

```javascript
import init, { Mp4FileDemuxer } from "@shiguredo/mp4";

// MP4 を処理する前に WebAssembly の初期化を済ませる
await init();

// MP4 ファイルを取得し、バイト列として読み込む
const response = await fetch("./input.mp4");
if (!response.ok) {
  throw new Error(`Failed to load input.mp4: HTTP ${response.status}`);
}
const input = new Uint8Array(await response.arrayBuffer());

const demuxer = new Mp4FileDemuxer();
try {
  // 必要な範囲を要求されるたびに渡し、次の要求がなくなったら読み取りに進む
  for (;;) {
    const request = demuxer.requiredInput();
    if (request === undefined) {
      break;
    }
    const { position, size } = JSON.parse(request);
    // サイズが null の場合は、要求された位置からファイル末尾までを渡す
    const end = size === null ? input.length : position + size;
    demuxer.handleInput(position, input.subarray(position, end));
  }

  // トラック情報と、サンプルがある場合は最初のサンプルの情報を表示する
  console.log(JSON.parse(demuxer.tracks()));
  const sample = demuxer.nextSample();
  if (sample !== undefined) {
    console.log(JSON.parse(sample));
  }
} finally {
  // 処理に失敗した場合も、WebAssembly が確保したメモリを解放する
  demuxer.free();
}
```

#### WebCodecs から fMP4 を作る

WebCodecs でエンコードした映像から、fMP4 の初期化セグメントと最初のメディアセグメントを作ります。
AV1 (`av01.0.01M.08` など) または VP9 (`vp09.00.10.08` など) を使う前に、対象の設定を `VideoEncoder.isConfigSupported()` で確認してください。
このパッケージはエンコードを行わず、エンコーダーの出力を fMP4 に格納します。

```typescript
import { WebCodecsFmp4Muxer, type WebCodecsVideoTrackConfig } from "@shiguredo/mp4/webcodecs";

// WebAssembly の初期化後に呼び出す
// video には、エンコーダーと同じコーデック、幅、高さを指定する
function muxFirstVideoSegment(
  video: WebCodecsVideoTrackConfig,
  outputs: ReadonlyArray<{
    chunk: EncodedVideoChunk;
    metadata: EncodedVideoChunkMetadata | undefined;
  }>,
) {
  const muxer = new WebCodecsFmp4Muxer({ video });
  try {
    // 最初の映像フレームは encoder.encode(frame, { keyFrame: true }) でエンコードする
    // キーフレームを先頭に、VideoEncoder が出力した順にチャンクを追加する
    for (const { chunk, metadata } of outputs) {
      // コーデック設定や VP9 の色空間があれば、チャンクと一緒に渡す
      const decoderConfig = metadata?.decoderConfig;
      muxer.addVideoChunk(chunk, decoderConfig === undefined ? undefined : { decoderConfig });
    }

    // 最初のメディアセグメントを作ってから、初期化セグメントを取得する
    const mediaSegment = muxer.createMediaSegment();
    return { initSegment: muxer.initSegment(), mediaSegment };
  } finally {
    // この例では 1 セグメントで処理を終えるので、マルチプレクサーを解放する
    muxer.free();
  }
}
```

後続のセグメントも作る場合は、時刻を引き継ぐために同じマルチプレクサーを使い続けます。音声を含める場合は、音声トラックを設定し、エンコード済みの音声チャンクを追加します。
チャンクに `duration` がない場合は、`addVideoChunk()` または `addAudioChunk()` のオプションにマイクロ秒で指定します。
各トラックの設定は、最初のチャンクを追加したときに確定します。トラックの `description` は `decoderConfig.description` より優先されます。途中でコーデック設定を変える場合は、新しいマルチプレクサーと初期化セグメントを作ります。

- AV1 は `description` を渡さなくても、最初のキーフレームのシーケンスヘッダーから設定を読み取ります。AV1 の表示時刻オフセットは指定せず、共通の時刻原点から各チャンクの `duration` を足した値に `timestamp` を合わせてください。音声を先に追加する場合は、最初の音声と映像の `timestamp` を揃えてください
  - 1 チャンクに 1 つの Temporal Unit を渡してください。エンコーダーの出力をそのまま保存するため、[AV1 の格納仕様 §2.4](https://aomediacodec.github.io/av1-isobmff/#sampleformat) で非推奨の Temporal Delimiter OBU が含まれていても削除しません
- VP9 で `description` を省略する場合は、色空間を保持するためにエンコーダーが返す `metadata.decoderConfig` を渡してください。色空間の項目が未指定の場合は、コーデック文字列の値を使います
  - エンコーダーが受け付けても、プロファイルとビット深度やクロマサブサンプリングが矛盾するコーデック文字列は拒否します。色情報を省略すると 4:2:0 になるため、プロファイル 1 / 3 では 4:2:2 または 4:4:4 を含む完全な文字列を指定してください
- ファイルとして保存する場合は、初期化セグメント、メディアセグメントの順に連結します。生成した fMP4 の再生対応は、プレーヤーとコーデックの組み合わせに依存します

### Node.js で使う場合

MP4 / fMP4 の読み書きは Node.js 22.14 以降でも利用できます。`@shiguredo/mp4` を読み込むと WebAssembly が初期化されるため、`init()` を呼ぶ必要はありません。

`@shiguredo/mp4/webcodecs` だけを読み込んでも WebAssembly は初期化されません。`WebCodecsFmp4Muxer` を作る前に `import "@shiguredo/mp4";` または `require("@shiguredo/mp4");` を実行してください。

### WebCodecs の保留量の上限とメモリ削減

`WebCodecsFmp4Muxer` が 1 つのメディアセグメントとして保留できる量には、映像と音声の合計で次の上限があります。

- サンプル数: 32,768 件
- サンプルデータ: 32 MiB (33,554,432 バイト)
- サンプル JSON: 8 MiB (8,388,608 バイト、UTF-8 で配列の括弧と区切りを含む)

サンプルエントリーをまだ送っていないトラックの最初のサンプルには、サンプルエントリーも含まれます。`decoderConfig.description` は `webCodecsSampleEntry()` に数値配列の JSON として渡され、Wasm の JSON 長 8 MiB の上限を受けます。
上限を超えるチャンクを `addVideoChunk()` / `addAudioChunk()` に渡すと `Error` が発生し、保留中のサンプル、トラック設定、時刻原点、次の DTS は変わりません。上限に達したら、それ以上追加する前に `createMediaSegment()` または `createMediaSegmentWithSidx()` を呼んでセグメントを区切り、成功後に次のセグメントへ進んでください。生成に成功するか `free()` を呼ぶと、保留バッファと、保留サンプル数、ペイロード長、サンプル JSON 長のカウンターはリセットされます。

サンプルデータは単一の `Uint8Array` に追加し、生成時はその使用範囲を Wasm へ渡します。Wasm の `Fmp4SegmentMuxer` は入力を並べ替えるための中間コピーを作らず、メタデータの `Vec` にペイロードを直接追記します。

次の条件で、新しい Wasm インスタンスごとに `createMediaSegment()` の前後の `WebAssembly.Memory.buffer.byteLength` の差を変更前後で測定しました。

- Node.js v26.13.1、rustc 1.95.0、wasm-bindgen 0.2.130、wasm-opt 133 の `-Oz`、`wasm/scripts/build-wasm.sh all` で生成した `release-wasm` プロファイルの Wasm。CI と Release のワークフローは wasm-opt 125 を使うが、この測定は手元の wasm-opt 133 で変更前後を比較した
- 映像のみの AVC1 サンプルデータを合計 32 MiB とし、1 件 (32 MiB × 1) または 32 件 (1 MiB × 32) を渡す
- サンプルエントリーは 640 × 480 の AVC1 (`avcProfileIndication` 66、`profileCompatibility` 0、`avcLevelIndication` 30、`lengthSizeMinusOne` 3、SPS `[[103, 66, 0, 30]]`、PPS `[[104, 206, 60]]`) を使う
- サンプルメタデータは `timescale` 90,000、`duration` 3,000、先頭サンプルだけ `keyframe` が真、`composition_time_offset` は `null` とする
- 各測定を新しい Node.js プロセスで実行し、Web 向けバインディングの `initSync()` が返す `InitOutput` の `memory` を取得して、`createMediaSegment()` を呼ぶ直前と直後に `buffer.byteLength` を計測する。Node.js 向けラッパーは `memory` を公開しないため、計測には Web 向けバインディングを使う
- 変更前はこの変更を適用する前のビルド成果物、変更後はこの変更を含むビルド成果物を使い、どちらも同じ Node.js と Wasm ビルド手順で用意する

| 入力          |                      変更前の増加 |                    変更後の増加 |                          削減量 |
| ------------- | --------------------------------: | ------------------------------: | ------------------------------: |
| 32 MiB × 1 件 |  100,859,904 バイト (約 96.2 MiB) | 67,239,936 バイト (約 64.1 MiB) | 33,619,968 バイト (約 32.1 MiB) |
| 1 MiB × 32 件 | 133,693,440 バイト (約 127.5 MiB) | 67,239,936 バイト (約 64.1 MiB) | 66,453,504 バイト (約 63.4 MiB) |

この数値は Wasm 線形メモリの増加量であり、JS のヒープやプロセス全体のメモリ上限を表すものではありません。Wasm 線形メモリは解放後も縮小しません。

## ライセンス

Apache License 2.0

```text
Copyright 2024 Shiguredo Inc.
Copyright 2024 Takeru Ohta (Original Author)

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

    http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.
```
