# MP4 ライブラリ WebAssembly API

MP4 ファイルの読み込み（デマルチプレックス）と書き込み（マルチプレックス）を行うための WebAssembly API です。

JavaScript / TypeScript から直接呼び出すことができます。

## アーキテクチャ

`wasm` は `shiguredo_mp4` クレートを `wasm32-unknown-unknown` ターゲット向けにビルドし、[wasm-bindgen](https://github.com/wasm-bindgen/wasm-bindgen) で JavaScript / TypeScript 向けのバインディングを生成します。

- 生ポインタの受け渡しは行わず、文字列・バイト列・ハンドル型だけを境界に出す
- メモリの確保と解放は wasm-bindgen が管理する
- Wasm API の型定義は wasm-bindgen が生成し、JSON API の型は `typescript_custom_section` で補う。npm パッケージでは、ブラウザー向けには `--target web`、Node.js 向けには `--target nodejs` の型定義をそれぞれ使い、WebCodecs 用のサブパスには手書きの型定義を提供する

トラック情報・サンプル情報・サンプルエントリーは JSON 文字列として受け渡します。バイナリデータ（SPS / PPS / NALU 等）は数値配列として表現します。

## ディレクトリ構成

| パス | 用途 |
|---|---|
| `src/` | wasm-bindgen のバインディング実装 |
| `build.rs` | ルートの `Cargo.toml` からバージョンを埋め込むビルドスクリプト |
| `pkg/` | wasm-bindgen の生成物（Git 管理外） |
| `tests/` | Node.js から wasm を直接呼ぶ統合テスト |
| `examples/` | Node.js 向けの最小サンプル |
| `scripts/build-wasm.sh` | wasm のビルド、バインディング生成、最適化 |

## クラス / 関数一覧

| クラス | 用途 |
|---|---|
| `Mp4FileDemuxer` | MP4 ファイルのデマルチプレックス |
| `Mp4FileMuxer` | MP4 ファイルのマルチプレックス |
| `Fmp4SegmentMuxer` | fMP4 の初期化セグメントとメディアセグメントの生成 |
| `Fmp4SegmentDemuxer` | fMP4 の初期化セグメントとメディアセグメントの読み取り |
| `Fmp4FileDemuxer` | fMP4 ファイル全体のデマルチプレックス |
| `Mp4FileKindDetector` | MP4 / fMP4 ファイルの種別判定 |
| `version()` | ライブラリのバージョン |
| `webCodecsSampleEntry()` | WebCodecs 連携用の低レベル API。`@shiguredo/mp4/webcodecs` の内部で使う |

`webCodecsSampleEntry()` は WebCodecs 専用の低レベル関数です。通常は npm パッケージの `@shiguredo/mp4/webcodecs` が提供する `WebCodecsFmp4Muxer` を使ってください。

リポジトリ直下の `js/` は、ブラウザー向けの Wasm 生成物を使って npm パッケージ `@shiguredo/mp4` を組み立てます。[npm パッケージのビルドとテスト](#npm-パッケージのビルドとテスト) と [npm パッケージの利用方法](../js/README.md) を参照してください。

`wasm` は公開しない内部クレートのため、Cargo パッケージのバージョンは `0.0.0` です。`version()` は mp4-rs 本体のリリースバージョンを返します。

## ビルド方法

```bash
# リポジトリルートで実行する

# WebAssembly ターゲットをインストール（初回のみ）
rustup target add wasm32-unknown-unknown

# wasm-bindgen の CLI をインストール（初回のみ）
# バージョンは Cargo.lock に固定された wasm-bindgen クレートと完全に一致させる必要がある
cargo install wasm-bindgen-cli --version 0.2.130

# wasm-opt (binaryen) を導入する
# CI と Release では binaryen の version_125 を使用している
# Linux x86_64 の例。ほかの環境では binaryen のリリースから version_125 の
# アーカイブを取得し、付属の .sha256 で検証して wasm-opt を PATH の通った場所に置く
curl -L -o /tmp/binaryen.tar.gz https://github.com/WebAssembly/binaryen/releases/download/version_125/binaryen-version_125-x86_64-linux.tar.gz
echo "7c3bc16599c8274a04d34a504fe4be2047884f900e0e2da2f6fb9cd667183be4  /tmp/binaryen.tar.gz" | sha256sum -c -
tar xzf /tmp/binaryen.tar.gz -C /tmp
# このシェルでのみ PATH に追加する。シェルを開き直した場合は再実行する
export PATH="/tmp/binaryen-version_125/bin:$PATH"

# Node.js / ブラウザー向けの生成と wasm-opt の最適化をまとめて実行
wasm/scripts/build-wasm.sh all

# 片方だけ生成する場合
wasm/scripts/build-wasm.sh node
wasm/scripts/build-wasm.sh web
```

生成したバインディングは次のコマンドでテストできます。

```bash
# Node.js 向け（node ターゲットの生成後）
node --test wasm/tests/wasm_api.test.mjs

# ブラウザー向け（node と web ターゲットの両方を生成した後。Node.js 上で initSync() して確認する）
# web テストの一部は入力を生成するために node ターゲットも使う
node --test wasm/tests/wasm_web.test.mjs

# 512 MiB の予約領域を含む大容量試験も実行する場合（十分なメモリのある環境で実行する）
MP4_TEST_LARGE_RESERVATION=1 node --test wasm/tests/wasm_web.test.mjs
```

CI ではリリース物と同じく `wasm-opt` を適用した後にテストしています。`wasm-opt` は [binaryen](https://github.com/WebAssembly/binaryen) の `version_125` を CI と Release で使用しています。手元のバージョンが異なると出力サイズも変わるため、リリース物を再現する場合は同じバージョンを使用してください。

### release-wasm プロファイル

`release-wasm` プロファイルはルートの `Cargo.toml` に定義されており、以下の最適化が有効になっています:

- `lto = true`: リンク時最適化
- `codegen-units = 1`: 単一コード生成ユニット
- `opt-level = "z"`: サイズ最適化
- `panic = "abort"`: パニック時に即座に終了

`strip = true` は指定できません。wasm-bindgen が `target_features` カスタムセクションを読んで有効な wasm 機能を判定するため、strip するとその情報が失われます。デバッグ情報の削除はビルド後の `wasm-opt --strip-debug` が行います。

### サイズ

`wasm-opt -Oz --strip-debug` 適用後の `.wasm` は約 679 KiB、gzip 後は約 259 KiB です（binaryen version_125 / version_133 で計測）。これに加えて Node.js 向けの `.js` が約 36 KB、ブラウザー向けの `.js` が約 39 KB、`.d.ts` が約 12〜21 KB になります。

### npm パッケージのビルドとテスト

Vite+ の `vp` と上記の Wasm ツールを用意し、リポジトリ直下で次を実行します。

```bash
wasm/scripts/build-wasm.sh all
cd js
vp install --frozen-lockfile
vp run build
```

`vp run build` は、ブラウザー向けの Wasm 生成物、Node.js 向けの型定義、手書きのエントリーを `dist/` にまとめます。Node.js 向けの型定義には `--target nodejs` の生成物を使うため、`node` と `web` の両方を生成してください。npm パッケージと Rust 本体のバージョンが一致しない場合は、`vp run sync-version` で同期してください。Rust 本体のバージョンを変更した場合は、Wasm も生成し直してください。

`js/` で整形、型、Node.js と Chromium での動作、梱包後の読み込みを確認します。

```bash
vp check
vp run typecheck
vp exec playwright install chromium
vp run test
vp run test:install
```

`vp run test:install` は梱包物を独立した利用プロジェクトにインストールし、CommonJS の `require()`、ESM の `import`、WebCodecs のサブパスからの読み込み、DOM を追加しない TypeScript の型検査、Vite でビルドしたページを Chromium で開いて wasm を初期化して MP4 を読み取ることを検証します。

別のプロジェクトで使う tarball は `js/` で `npm pack` を実行して作ります。`prepack` がパッケージを組み立て直すため、先に Wasm を生成してください。梱包内容だけを確認するには `vp run pack:check` を実行します。

移設前の `wasm/js/` に残った生成物は使いません。必要なものだけ退避し、旧生成物は Git に追加しないでください。

## 使い方

### Node.js

```js
import { createRequire } from 'node:module';
const require = createRequire(import.meta.url);
const {
  Mp4FileDemuxer,
  Mp4FileMuxer,
  Fmp4SegmentMuxer,
  Fmp4SegmentDemuxer,
  Fmp4FileDemuxer,
  Mp4FileKindDetector,
  version,
} = require('./pkg/node/mp4_wasm.js');
```

以降の例は、この import が済んでいる前提で書いています。

### ブラウザー

```js
import init, { Mp4FileDemuxer } from './pkg/web/mp4_wasm.js';

// 同梱の .wasm を読み込んで初期化する
await init();
```

### デマルチプレックス

Sans I/O のため、ファイルの読み込みは呼び出し側が行います。`requiredInput()` が要求するデータを `handleInput()` に渡します。

```js
import fs from 'node:fs';
const fileBytes = new Uint8Array(fs.readFileSync('input.mp4'));

const demuxer = new Mp4FileDemuxer();
try {
  for (;;) {
    const requiredJson = demuxer.requiredInput();
    if (requiredJson === undefined) break;

    const { position, size } = JSON.parse(requiredJson);
    // size が null の場合はファイル末尾までのデータが必要であることを意味する
    const end = size === null ? fileBytes.length : position + size;
    demuxer.handleInput(position, fileBytes.subarray(position, end));
  }

  const tracks = JSON.parse(demuxer.tracks());
  for (;;) {
    const sampleJson = demuxer.nextSample();
    if (sampleJson === undefined) break;
    const sample = JSON.parse(sampleJson);
  }
} finally {
  // wasm 側のメモリを解放する
  demuxer.free();
}
```

### マルチプレックス

以下の例は説明のための擬似コードです。完全な例は `examples/mux.js` を参照してください。

```js
import fs from 'node:fs';

// 書き込み先は任意でよい。ここでは fs を使う
const file = fs.openSync('output.mp4', 'w');
function write(file, offset, data) {
  fs.writeSync(file, data, 0, data.length, offset);
}

const muxer = new Mp4FileMuxer(0);
try {
  // 1. 初期ボックスをファイル先頭に書き込む
  const initial = muxer.initialBoxes();
  write(file, 0, initial);
  let offset = initial.length;

  // 2. サンプルデータを書き込み、その位置とサイズを伝える
  // sampleDataList と sampleEntry は、デマルチプレックス結果などから用意する
  // （完全な例は examples/mux.js を参照）
  for (const sampleData of sampleDataList) {
    write(file, offset, sampleData);
    muxer.appendSample(JSON.stringify({
      track_kind: 'video',
      keyframe: true,
      timescale: 30,
      duration: 1,
      composition_time_offset: null,
      data_offset: offset,
      data_size: sampleData.length,
      sample_entry: sampleEntry,
    }));
    offset += sampleData.length;
  }

  // 3. 完了処理を行い、出力ボックスを書き込む
  muxer.finalize();
  for (;;) {
    const output = muxer.nextOutput();
    if (output === undefined) break;
    write(file, output.offset, output.takeData());
    output.free();
  }
} finally {
  muxer.free();
  fs.closeSync(file);
}
```

## API

### `Mp4FileDemuxer`

MP4 ファイルを段階的に読み込んでメディアサンプルを取り出します。

| メソッド | 説明 |
|---|---|
| `constructor()` | デマルチプレクサを作成する |
| `requiredInput(): string \| undefined` | 次に必要な入力データを JSON で返す。不要になったら `undefined` |
| `handleInput(position: number, data: Uint8Array \| number[])` | 入力データを供給する。`position` が負値や小数の場合と、入力が不正な場合は例外 |
| `tracks(): string` | トラック情報を JSON の配列で返す |
| `nextSample(): string \| undefined` | 時系列順に次のサンプルを JSON で返す |
| `prevSample(): string \| undefined` | 時系列順に前のサンプルを JSON で返す |
| `seek(timestamp: number, timescale: number)` | `timestamp / timescale` 秒の位置へシークする。`timestamp` は小数でもよい。ナノ秒未満は切り上げる |

入力が不正な場合は `handleInput()` が例外になります。エラーになったインスタンスは再利用できないため、新しいインスタンスを作成してください。

### `Mp4FileMuxer`

MP4 ファイルを構築します。

| メソッド | 説明 |
|---|---|
| `constructor(reservedMoovBoxSize: number)` | マルチプレクサを作成する。0 を指定すると faststart は通常無効。512 MiB を超える値や予約領域の初期化のメモリ確保に失敗した場合は例外 |
| `static withOptions(optionsJson: string)` | オプション JSON からマルチプレクサを作成する。`reservedMoovBoxSize`、`creationTimestampSecs`、トラックごとの `edit_list` を指定できる。不正な JSON、上限超過、予約領域の初期化のメモリ確保に失敗した場合は例外 |
| `initialBoxes(): Uint8Array` | ファイル先頭に書き込むべきバイト列を返す。`finalize()` 後も同じ初期出力を返す。返却用にコピーするためメモリ不足時は失敗し得る。初期化時のみ使い、`finalize()` 後に先頭へ書き戻さない |
| `appendSample(sampleJson: string)` | サンプルデータを書き込んだ位置とサイズを伝える |
| `advancePosition(size: number)` | サンプル以外のデータを書き込んだ分だけ位置を進める |
| `finalize()` | マルチプレックス処理を完了する。サンプルを 1 つも追加していない場合や先頭の書き戻しのメモリ確保に失敗した場合は例外 |
| `nextOutput(): Mp4FileMuxerOutput \| undefined` | 未取得の出力ボックスを 1 つ返す。使い終えたら `free()` する |
| `isFaststartEnabled(): boolean` | 確定したファイルで faststart が有効かどうかを返す |
| `moovBoxSize(): number` | 確定した moov ボックスのサイズを返す |

`Mp4FileMuxerOutput` は `offset: number` と `takeData(): Uint8Array` を持ちます。`takeData()` は Rust 側の余分なコピーを避けてデータを渡します。wasm の境界を越えるときのコピーは 1 回発生します。

`finalize()` 後の `nextOutput()` が返す `offset` は、出力ファイル内の書き込み位置です。オフセット 0 の出力は、`initialBoxes()` で得た初期出力の先頭部分への上書きであり、`ftyp`、先頭に配置できた場合の `moov`、残余の `free` ボックスのヘッダーなど必要な範囲だけを含み、予約領域の `free` ペイロードを再生成しません。そのため `initialBoxes()` の結果より短くなることがあります。`initialBoxes()` は `finalize()` 後も同じ初期出力を返しますが、初期化時のみ使うものであり、`finalize()` 後に先頭へ書き戻すと確定結果を上書きします。返されたバイト列だけを指定のオフセットに書き込み、残りの予約領域は初期出力の内容をそのまま使います。末尾に配置する `moov` はサンプルデータの後ろへの書き込みになります。

### `Fmp4SegmentMuxer`

fMP4 の初期化セグメントとメディアセグメントを生成します。

| メソッド | 説明 |
|---|---|
| `constructor(creationTimestampSecs: number)` | マルチプレクサを作成する。u64 の範囲を超える値は例外 |
| `static withOptions(optionsJson: string)` | オプション JSON からマルチプレクサを作成する。`creationTimestampSecs`、トラックごとの `edit_list`、`psshBoxes`、`styp`、`cmaf` を指定できる。不正な JSON や上限超過は例外 |
| `createMediaSegment(samplesJson: string, sampleData: Uint8Array \| number[]): Uint8Array` | メディアセグメント全体を返す |
| `createMediaSegmentWithSidx(samplesJson: string, sampleData: Uint8Array \| number[]): Uint8Array` | `sidx` 付きのメディアセグメント全体を返す |
| `initSegment(): Uint8Array` | 初期化セグメントを返す。メディアセグメントを 1 つ以上生成した後に呼ぶ。`cmaf` 指定時に非同期サンプルを観測した後は、空の `stss` を反映するために呼び直す |
| `mfra(): Uint8Array` | ランダムアクセス用の `mfra` ボックスを返す |

`styp` を指定すると、`createMediaSegment()` / `createMediaSegmentWithSidx()` の返り値の先頭に `styp` が付きます。`cmaf` に `"cmfc"` を指定すると、初期化セグメントの `ftyp` が `cmfc`、メディアセグメントの `styp` が `cmfs` になります。`styp` と `cmaf` は同時に指定できません。`cmaf` を指定した場合は ISO/IEC 23000-19:2024 の制約に適合するように出力し、満たせない入力は例外になります。例えば、映像 CMAF フラグメントの先頭サンプルが同期サンプルでない場合、音声トラックのサンプルエントリーがこのライブラリが型付きで保持する AudioSampleEntry でないか `samplesize` が 16 でない場合、映像トラックのサンプルエントリーがこのライブラリが型付きで保持する VisualSampleEntry でないか `pasp` の形式が不正な場合、先頭の映像サンプルエントリーが他の映像サンプルエントリーより小さい場合、映像トラックの composition offset と `edit_list` の整合がとれない場合に例外になります。出力される `tkhd.flags`、字幕の `layer`、空の `stss`、`pasp` による `tkhd.width` の正規化も制約に合わせます。

`cmaf` を指定した場合も、音声トラックの composition offset と offset edit list の整合、`pasp` がない場合のコーデック固有の SAR (AVC / HEVC の SPS VUI 等)、エンコード済みビットストリームや CMAF メディアプロファイルの制約は検査しません。

`psshBoxes` を指定すると、初期化セグメントの `moov` に `pssh` ボックスが書き込まれます。

以下の例は説明のための擬似コードです。`samplesJson` と `sampleData` は、デマルチプレックス結果などから用意してください。

`sampleData` はサンプルの出現順に連結したペイロードです。muxer が要求する並び順への並べ替えはこの関数が行うため、返り値をそのまま書き込めば完全なメディアセグメントになります。

`createMediaSegment()` と `createMediaSegmentWithSidx()` には、サンプルを 1 つ以上渡してください。`initSegment()` と `mfra()` は、メディアセグメントを 1 つ以上生成する前に呼ぶと `No tracks have been observed yet` で失敗します。`mfra()` は初期化セグメントのサイズを使って位置を計算するため、ファイルの先頭に置く初期化セグメントを確定してから呼んでください。

サンプル JSON に時刻は含まれないため、muxer はデコード時刻を 0 から積み上げます。途中のセグメントだけを新しい `Fmp4SegmentMuxer` に渡すと `tfdt` は 0 起点になります。途中セグメントの時刻を保つには、1 個目から順に同じ muxer に渡してください。

```js
const muxer = new Fmp4SegmentMuxer(0);
const segment = muxer.createMediaSegment(samplesJson, sampleData);
const init = muxer.initSegment();
muxer.free();
```

### `webCodecsSampleEntry()`

WebCodecs のコーデック設定から、`Fmp4SegmentMuxer` に渡せるサンプルエントリー JSON を生成する低レベル API です。通常は `@shiguredo/mp4/webcodecs` の `WebCodecsFmp4Muxer` を使ってください。

```js
const sampleEntry = JSON.parse(webCodecsSampleEntry(JSON.stringify({
  kind: "video",
  codec: "avc1.42E01E",
  width: 1280,
  height: 720,
  description: Array.from(decoderConfig.description),
})));
```

対応する codec は次のとおりです。

- 映像: `avc1` / `avc3`、`hev1` / `hvc1`、`av01`、`vp8`、`vp09`
- 音声: `mp4a` (AAC-LC)、`opus` (OpusHead)、`flac` (`fLaC` + STREAMINFO)

`description` は、外側のボックスヘッダーを除いたコーデック設定のバイト列 (`avcC` / `hvcC` / `av1C` / `vpcC` / AAC の AudioSpecificConfig / OpusHead / FLAC の `fLaC` + STREAMINFO) です。`vp8` では `description` を使いません。`opus` では省略できます。`flac` では必須です。

- `av01` で `description` がない場合は、最初の AV1 キーチャンクのバイト列 (`Uint8Array`) を第 2 引数に渡します。`av1C` と幅 / 高さをシーケンスヘッダーから構築します
- `vp09` で `description` がない場合は、`vp09.PP.LL.DD` または色情報を含む完全なコーデック文字列から `vpcC` を構築します。JSON の `colorSpace` に `decoderConfig.colorSpace` を渡した場合は、認識できる色空間の項目をコーデック文字列の値より優先します。クロマサブサンプリングはコーデック文字列で指定します
  - プロファイル 0 / 1 は 8 ビット、2 / 3 は 10 または 12 ビットです。プロファイル 0 / 2 は 4:2:0 (00 / 01)、1 / 3 は 4:2:2 (02) または 4:4:4 (03) を指定します。色情報を省略した場合の既定値 (01) も含め、この組み合わせに合わない指定は拒否します

### `Fmp4SegmentDemuxer`

fMP4 の初期化セグメントとメディアセグメントを読み取ります。

| メソッド | 説明 |
|---|---|
| `constructor()` | デマルチプレクサを作成する |
| `handleInitSegment(data: Uint8Array \| number[])` | 初期化セグメントを読み込む |
| `tracks(): string` | トラック情報を JSON の配列で返す |
| `handleMediaSegment(data: Uint8Array \| number[]): string` | メディアセグメントを読み込み、サンプル情報を JSON の配列で返す。1 回の出力は 32,768 件、UTF-8 で 8 MiB まで。上限超過は例外 |
| `handleMediaSegmentWithFileOffset(data: Uint8Array \| number[], fileOffset: number): string` | ファイル全体を読むデマルチプレクサ向けに、`data` の先頭がファイル先頭から何バイト目かを指定して読む。`fileOffset` を先に検証し、出力の上限は `handleMediaSegment()` と同じ |
| `psshBoxes(): string` | 初期化セグメントに含まれる `pssh` ボックス群を JSON の配列で返す。処理前は空配列 |
| `styp(): string \| undefined` | 直前の成功したメディアセグメントの先頭の `styp` を JSON で返す。ない場合は `undefined` |

`handleMediaSegment()` と `handleMediaSegmentWithFileOffset()` は、1 回の出力をサンプル数 32,768 件、UTF-8 のバイト数で 8 MiB (配列の括弧と区切り、JSON のエスケープ後を含む) までに制限します。

これは muxer の入力 JSON と同じ大きさのバイト予算を wasm 側で設ける独自の制限であり、ISO/IEC 14496-12:2022 の 8.8.8.2〜8.8.8.3 は `trun` の行が空でもよいと定めているため、規格に適合する入力も拒否し得ます。muxer の入力 JSON が 8 MiB ちょうどでも、demux の出力 JSON は入力と出力で項目が異なるため 8 MiB を超えることがあり、この上限で拒否されることがあります。

上限を超えると、サンプル数超過は `sample count exceeds output limit`、出力長超過は `sample JSON exceeds output limit` の例外になります。サンプル数超過では整形を始めず、出力長超過では計数の途中で中断し、出力用の文字列を確保して 2 回目を整形することはありません。コアの解析がエラーを返した場合は、出力上限の例外より先にそのエラーを返します。失敗時は内部状態を変更しないため、`styp()` と次の正常なセグメントの `timestamp`、`sample_entry` は失敗した呼び出しがなかった場合と同じになります。ページングや逐次返却の API はありません。

### `Fmp4FileDemuxer`

fMP4 ファイル全体（`styp` / `moof` / `mdat` が並んだファイル）を読み取ります。`Mp4FileDemuxer` は通常の MP4 用であり、fMP4 ファイルにはこのクラスを使ってください。

| メソッド | 説明 |
|---|---|
| `constructor()` | デマルチプレクサを作成する |
| `requiredInput(): string \| undefined` | 次に必要な入力データを JSON で返す |
| `handleInput(position: number, data: Uint8Array \| number[])` | 入力データを供給する。`position` が負値や小数の場合と、入力が不正な場合は例外 |
| `tracks(): string` | トラック情報を JSON の配列で返す |
| `nextSample(): string \| undefined` | 次のサンプルを JSON で返す。終端では `undefined` |
| `psshBoxes(): string` | 初期化セグメントに含まれる `pssh` ボックス群を JSON の配列で返す。処理前は空配列 |

`requiredInput()` が `undefined` を返す間は `nextSample()` でサンプルを取り出せます。`nextSample()` が `undefined` を返し、かつ `requiredInput()` も `undefined` なら終端です。入力が必要な間は `requiredInput()` が `{"position": .., "size": ..}` を返すので、その範囲を `handleInput()` に渡してください。

入力が不正な場合は `handleInput()` が例外になります。エラーになったインスタンスは再利用できないため、新しいインスタンスを作成してください。

### `Mp4FileKindDetector`

ファイル先頭部分から MP4 の種類を判定します。

| メソッド | 説明 |
|---|---|
| `constructor()` | 判定器を作成する |
| `requiredInput(): string \| undefined` | 次に必要な入力データを JSON で返す |
| `handleInput(position: number, data: Uint8Array \| number[])` | 入力データを供給する。`position` が負値や小数の場合と、入力が不正な場合は例外 |
| `fileKind(): string \| undefined` | `"mp4"` か `"fragmented-mp4"` を返す。まだ判定できない場合は `undefined` |

入力が不正で判定器がエラー状態になると、その判定器は再利用できません。新しいインスタンスを作成してください。

### `version()`

ライブラリのバージョンを返します。ルートの `Cargo.toml` の `version` と同じ値になるため、npm パッケージのバージョンと一致しているかを利用側で検証できます。

### リソースの解放

wasm-bindgen が生成したクラスは `free()` で明示的に解放するか、`Symbol.dispose` に対応した構文（`using` 宣言）で自動解放します。

### TypeScript の設定

生成される `.d.ts` は `Symbol.dispose` を含むため、TypeScript の `lib` に `ESNext.Disposable` を追加してください。

`.d.ts` には JSON API の型 (`TrackInfo` / `Sample` / `PsshBox` / `StypBox` / `EncryptionInfo` など) も含まれます。各メソッドは JSON 文字列を返すため、`JSON.parse()` の結果にこれらの型を付けて利用してください。

## JSON スキーマ

JSON のネストは 128 段、文字列長は 8 MiB を上限とします。上限を超える入力は wasm を停止させずに例外にします。

サンプルエントリーには次の個数と長さの上限があります。いずれも上限を超えると例外になります。

| フィールド | 上限 |
|---|---|
| `sps` | 31 個 |
| `spsExt` | 255 個 |
| `pps` | 255 個 |
| `naluArrays` | 255 個 |
| `units` | 65535 個 |
| `naluArrays` の `units` 合計 | 327675 個 |
| `ftab` | 65535 個 |
| `font_name` | 255 バイト |
| `sps` / `pps` / `spsExt` の各要素 | 65535 バイト |
| `units` の各要素 | 65535 バイト |

`naluArrays` の `units` 合計の上限は、VPS / SPS / PPS / prefix SEI / suffix SEI の 5 種類それぞれに 1 配列分を確保できる値 (5 × 65535) を目安にした本ライブラリの制限であり、規格上の総数上限でも配列数を 5 に制限するものでもありません。配列の種類の重複や要素の長さによらず、全配列の合計で判定します。

JSON の配列には次の個数上限もあります。いずれも上限を超えると例外になり、要素を Rust の型付きの配列へ展開する前に検査します。

| フィールド | 上限 |
|---|---|
| `createMediaSegment()` / `createMediaSegmentWithSidx()` に渡す JSON 配列 (`samplesJson`) | 32768 個 (全トラック合計) |
| `subsamples` | 65535 個 |
| `unknownBoxes` | 65535 個 |
| `psshBoxes` | 65535 個 |
| `kids` | 65535 個 |
| `styp` の `compatibleBrands` | 65535 個 |
| `metadataBlocks` | 65535 個 |
| `edit_list` の `entries` | 65535 個 |

`samples` の上限は 8 MiB の予算を 1 件 256 バイト目安で割った実装上の上限です。その他の 65,535 件は `senc` version 0 の `subsample_count` など 16 ビットの件数欄に合わせた実装上の上限です。`pssh` version 1 の `KID_count` と `elst` の `entry_count` は 32 ビット、`compatible_brands` はボックス末尾まで続くため (ISO/IEC 23001-7:2023 7.2.2 と 8.1.2、ISO/IEC 14496-12:2022 8.6.6.2、4.3.2、8.16.2.2)、規格上の件数上限ではありません。同名の配列は合算せず、配列ごとに判定します。8 MiB 以内の JSON でも、従来受理していた配列が上限を超える場合は例外になります。

### サンプルエントリーの共通フィールド

映像系のサンプルエントリーは次のキーを共通して持ちます。demux の出力をそのまま mux に渡せるよう、値は往復します。

| キー | 説明 |
|---|---|
| `dataReferenceIndex` | データ参照インデックス（省略時は 1） |
| `width` / `height` | 映像の幅と高さ |
| `horizresolution` / `vertresolution` | 解像度（省略時は 72） |
| `frameCount` | 1 サンプルあたりのフレーム数（省略時は 1） |
| `compressorname` | コンプレッサー名（省略可。32 バイトの配列も受理する） |
| `depth` | 色深度（省略時は 24） |

音声系のサンプルエントリーは `dataReferenceIndex`（省略時は 1）を共通して持ちます。

型付きのサンプルエントリーは `unknownBoxes` を持ちます（`kind` が `unknown` のものを除く）。型付き実装を持たない子ボックス（`pasp` / `btrt` など）を `{ "type": "pasp", "data": [..] }` の配列として保持し、mux 時にそのまま書き戻します。`type` は 4 文字の文字列か、4 バイト / 16 バイト（UUID）の数値配列です。`"uuid"` は 4 文字では指定できず、16 バイトの数値配列で指定します。`avcC` などの型付きボックスは専用のキーで指定するため、`unknownBoxes` には指定できません。

### 入力要求

`requiredInput()` が返す JSON です。

```json
{ "position": 0, "size": 32 }
```

`size` が `null` の場合はファイル末尾までのデータが必要であることを表します。

### トラック情報

`tracks()` が返す配列の要素です。

```json
{
  "track_id": 1,
  "kind": "audio",
  "duration": 45124,
  "timescale": 44100,
  "movie_timescale": 1000,
  "edit_list": {
    "movie_timescale": 1000,
    "media_timescale": 44100,
    "entries": [{ "segment_duration": 1000, "media_time": 1024, "media_rate": 1.0 }]
  }
}
```

`kind` は `"audio"` / `"video"` / `"subtitle"` のいずれかです。

- `movie_timescale` は `moov` の `mvhd` のタイムスケールです
- `edit_list` は編集リスト（`edts` / `elst`）がある場合だけ含まれます。`segment_duration` は `edit_list.movie_timescale` 単位、`media_time` は `media_timescale` 単位です。`media_time` が `-1` のエントリーは empty edit を表します
- `edit_list` をそのまま `withOptions()` に渡すと、mux 時に編集リストが保持されます。`segment_duration` は出力ファイルの movie timescale に換算されるため、再取得した `tracks()` では `movie_timescale` と `segment_duration` が出力側の値になります

### muxer のオプション JSON

`Mp4FileMuxer.withOptions()` と `Fmp4SegmentMuxer.withOptions()` に渡す JSON です。すべてのキーは省略できます。

```json
{
  "reservedMoovBoxSize": 0,
  "creationTimestampSecs": 0,
  "psshBoxes": [
    {
      "version": 0,
      "systemId": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
      "kids": [],
      "data": [1, 2, 3]
    }
  ],
  "styp": {
    "majorBrand": "cmfs",
    "minorVersion": 0,
    "compatibleBrands": ["cmfs", "iso6"]
  },
  "cmaf": null,
  "video": {
    "edit_list": {
      "movie_timescale": 1000,
      "media_timescale": 12800,
      "entries": [{ "segment_duration": 1000, "media_time": 1024, "media_rate": 1.0 }]
    }
  },
  "audio": {
    "edit_list": {
      "movie_timescale": 1000,
      "media_timescale": 44100,
      "entries": [{ "segment_duration": 1000, "media_time": 1024, "media_rate": 1.0 }]
    }
  },
  "subtitle": {}
}
```

- `reservedMoovBoxSize` は `Mp4FileMuxer` のみで使います
- `creationTimestampSecs` は両方で使います
- `psshBoxes` / `styp` / `cmaf` は `Fmp4SegmentMuxer` のみで使います。`Mp4FileMuxer` に指定すると例外になります
- `styp` と `cmaf` は同時に指定できません。`cmaf` に指定できる値は `"cmfc"` だけです
- `video` / `audio` / `subtitle` の `edit_list` の形式は `tracks()` が返すものと同じです。`media_timescale` は mux するトラックの `timescale` と一致させる必要があり、一致しない場合は例外になります
- JSON の深さは 128、長さは 8 MiB が上限です

### `pssh` / `styp`

`psshBoxes()` は次の形式の配列を返します。`styp()` は `styp` がある場合だけ次の形式のオブジェクトを返します。

```json
[
  {
    "version": 0,
    "systemId": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
    "kids": [],
    "data": [1, 2, 3]
  }
]
```

```json
{
  "majorBrand": "cmfs",
  "minorVersion": 0,
  "compatibleBrands": ["cmfs", "iso6"]
}
```

- `systemId` と `kids` の各要素は 16 バイトの数値配列です
- `version` は 0 または 1 です。version 0 では `kids` は空でなければなりません
- `majorBrand` / `compatibleBrands` は 4 文字の文字列です

### サンプル情報

`nextSample()` / `prevSample()` / `handleMediaSegment()` が返す JSON です。

```json
{
  "track_id": 1,
  "sample_entry": { "kind": "encv", "width": 640, "height": 480, "..." : "..." },
  "keyframe": true,
  "timestamp": 0,
  "duration": 512,
  "composition_time_offset": null,
  "data_offset": 48,
  "data_size": 796,
  "encryption_info": {
    "iv": [1, 2, 3, 4, 5, 6, 7, 8],
    "subsamples": [{ "bytesOfClearData": 16, "bytesOfProtectedData": 780 }],
    "kid": null,
    "constantIv": null
  }
}
```

- `sample_entry` は、**同じトラックの**直前のサンプルから内容が変化しない場合には省略されます。省略された場合は同じトラックの直前の値が引き継がれます
- `seek()` の直後と、2 個目以降のメディアセグメントの先頭では、同じトラックの直前のサンプルを返していないため `sample_entry` が省略されることがあります。ファイル先頭のサンプルや sample entry が変わるサンプルでは含まれます。その位置から mux を開始する場合は、それまでに受け取った `sample_entry` を保持して渡してください
- `composition_time_offset` は `null` か整数です。`null` は `ctts` / `trun` にコンポジション時間オフセットが存在しないことを意味します
- `data_offset` は file demuxer ではファイル先頭からの絶対位置、segment demuxer では渡したメディアセグメント先頭からの相対位置です
- `encryption_info` は CENC で保護されたサンプルに含まれます。`Mp4FileDemuxer` のサンプルは `encv` / `enca` のサンプルエントリーでも `encryption_info` を含みません。`kid` / `constantIv` が `null` の場合は `tenc` の既定値を使うことを表します

### マルチプレックス用サンプル

`appendSample()` に渡す JSON です。

```json
{
  "track_kind": "video",
  "keyframe": true,
  "timescale": 90000,
  "duration": 3000,
  "composition_time_offset": null,
  "data_offset": 0,
  "data_size": 12345,
  "sample_entry": { "kind": "avc1", "width": 1920, "height": 1080, "..." : "..." }
}
```

- `sample_entry` は各トラックの最初のサンプルでは必須です。以降は省略可能で、省略した場合は同じトラックの直前のサンプルと同じ値が使われます
- `composition_time_offset` は省略するか `null` を指定すると、コンポジション時間オフセットなしとして扱われます。値は i32 の最小値から u32 の最大値まで指定できます
- 同じトラック内で負値と i32 の最大値を超える値を混在させることはできません。混在させると例外になります
- `Mp4FileMuxer` は非 fragmented MP4 の暗号化に対応していません。`encryption_info` に `null` 以外を指定した場合と、`encv` / `enca` のサンプルエントリーを `defaultIsProtected` の値にかかわらず指定した場合は例外になり、平文のサンプルエントリー (`avc1` / `opus` など) を使用します。CENC を扱う場合は `Fmp4SegmentMuxer` を使用してください

### fMP4 メディアセグメント用サンプル

`createMediaSegment()` / `createMediaSegmentWithSidx()` に渡す JSON 配列の要素です。

```json
[
  {
    "track_kind": "video",
    "timescale": 90000,
    "duration": 3000,
    "keyframe": true,
    "composition_time_offset": null,
    "data_size": 1024,
    "sample_entry": { "kind": "encv", "width": 1920, "height": 1080, "..." : "..." },
    "encryption_info": {
      "iv": [1, 2, 3, 4, 5, 6, 7, 8],
      "subsamples": [],
      "kid": null,
      "constantIv": null
    }
  }
]
```

`data_size` の合計は `sampleData` の長さと一致している必要があります。一致しない場合は例外になります。
`sample_entry` は各トラックの最初のサンプルでは必須です。
`encryption_info` は CENC で保護されたサンプルの場合だけ指定します。このとき有効なサンプルエントリー (省略時は直前の値) は `encv` / `enca` である必要があり、`Fmp4SegmentMuxer` は `tenc` の `defaultIsProtected` や `defaultPerSampleIvSize`、IV 長などと整合しない場合に例外になります。

### サンプルエントリー

サンプルエントリーは `kind` フィールドでコーデックの種類を識別します。未対応のコーデックは `{ "kind": "unknown", "boxType": "xxxx" }` として出力されます。`unknown` は出力専用で、マルチプレクサの入力には使えません。

#### AVC1 (H.264)

```json
{
  "kind": "avc1",
  "width": 1920,
  "height": 1080,
  "avcProfileIndication": 100,
  "profileCompatibility": 0,
  "avcLevelIndication": 40,
  "lengthSizeMinusOne": 3,
  "chromaFormat": 1,
  "bitDepthLumaMinus8": 0,
  "bitDepthChromaMinus8": 0,
  "sps": [[103, 100, 0, 40]],
  "pps": [[104, 238, 60, 128]]
}
```

`chromaFormat` / `bitDepthLumaMinus8` / `bitDepthChromaMinus8` は、`avcC` に該当フィールドがある場合のみ出力されます。`avcProfileIndication` が 66 / 77 / 88 以外の場合はこの 3 つが必須です。

`spsExt` は SPS 拡張の配列です。`avcProfileIndication` が 66 / 77 / 88 の場合に指定すると例外になります。

#### HEV1 / HVC1 (H.265/HEVC)

```json
{
  "kind": "hev1",
  "width": 1920,
  "height": 1080,
  "generalProfileSpace": 0,
  "generalTierFlag": 0,
  "generalProfileIdc": 1,
  "generalProfileCompatibilityFlags": 1610612736,
  "generalConstraintIndicatorFlags": 193514046488576,
  "generalLevelIdc": 120,
  "chromaFormatIdc": 1,
  "bitDepthLumaMinus8": 0,
  "bitDepthChromaMinus8": 0,
  "minSpatialSegmentationIdc": 0,
  "parallelismType": 0,
  "avgFrameRate": 0,
  "constantFrameRate": 0,
  "numTemporalLayers": 1,
  "temporalIdNested": 1,
  "lengthSizeMinusOne": 3,
  "naluArrays": [
    { "naluType": 32, "arrayCompleteness": 0, "units": [[64, 1, 12, 1]] },
    { "naluType": 33, "arrayCompleteness": 0, "units": [[66, 1, 1, 1]] },
    { "naluType": 34, "arrayCompleteness": 0, "units": [[68, 1, 0]] }
  ]
}
```

`kind` が `hev1` か `hvc1` かだけが異なり、他のフィールドは共通です。`arrayCompleteness` を省略した場合、`hev1` はすべて 0、`hvc1` は VPS / SPS / PPS が 1、それ以外が 0 になります。`hev1` は明示値として 0 / 1 のどちらも受理します。`hvc1` は VPS / SPS / PPS が 1、それ以外が 0 の組み合わせだけを受理します。

#### VP8

```json
{
  "kind": "vp08",
  "width": 1920,
  "height": 1080,
  "bitDepth": 8,
  "chromaSubsampling": 1,
  "videoFullRangeFlag": false,
  "colourPrimaries": 1,
  "transferCharacteristics": 1,
  "matrixCoefficients": 1
}
```

`videoFullRangeFlag` は boolean で出力されます。入力では後方互換のため `0` / `1` も受理します。

#### VP9

```json
{
  "kind": "vp09",
  "width": 1280,
  "height": 720,
  "profile": 0,
  "level": 31,
  "bitDepth": 8,
  "chromaSubsampling": 1,
  "videoFullRangeFlag": false,
  "colourPrimaries": 1,
  "transferCharacteristics": 1,
  "matrixCoefficients": 1
}
```

#### AV1

```json
{
  "kind": "av01",
  "width": 3840,
  "height": 2160,
  "seqProfile": 0,
  "seqLevelIdx0": 13,
  "seqTier0": 0,
  "highBitdepth": 0,
  "twelveBit": 0,
  "monochrome": 0,
  "chromaSubsamplingX": 1,
  "chromaSubsamplingY": 1,
  "chromaSamplePosition": 0,
  "configObus": [10, 11, 0, 0]
}
```

`initialPresentationDelayMinusOne` は、`av1C` に該当フィールドがある場合のみ出力されます。

#### Opus

```json
{
  "kind": "opus",
  "channelCount": 2,
  "sampleRate": 48000,
  "sampleSize": 16,
  "preSkip": 312,
  "inputSampleRate": 48000,
  "outputGain": 0
}
```

#### MP4A (AAC)

```json
{
  "kind": "mp4a",
  "channelCount": 2,
  "sampleRate": 44100,
  "sampleSize": 16,
  "bufferSizeDb": 0,
  "maxBitrate": 128000,
  "avgBitrate": 128000,
  "decSpecificInfo": [17, 144, 109, 0]
}
```

ES 記述子の `esId` / `streamPriority` / `dependsOnEsId` / `urlString` / `ocrEsId` / `objectTypeIndication` / `streamType` / `upStream` も出力され、入力で上書きできます。省略した場合は AAC 音声向けの既定値になります。

#### FLAC

```json
{
  "kind": "flac",
  "channelCount": 2,
  "sampleRate": 44100,
  "sampleSize": 16,
  "streaminfoData": [0, 16, 0, 16]
}
```

`streaminfoData` は `dfLa` の STREAMINFO メタデータブロックの内容です（STREAMINFO は 34 バイト固定です）。STREAMINFO 以外のメタデータブロックがある場合は、すべてのブロックを `metadataBlocks` として出力します。

```json
"metadataBlocks": [
  { "type": 0, "last": false, "data": [0, 16, 0, 16] },
  { "type": 1, "last": true, "data": [0, 0] }
]
```

`metadataBlocks` がある場合はそちらが優先され、`streaminfoData` は使われません。先頭のブロックは STREAMINFO（`type` が 0）でなければならず、`last` は最後のブロックだけに指定できます。

#### STPP (TTML 字幕)

```json
{
  "kind": "stpp",
  "dataReferenceIndex": 1,
  "namespace": "http://www.w3.org/ns/ttml",
  "schemaLocation": "https://example.com/ttml.xsd",
  "auxiliaryMimeTypes": ""
}
```

#### WVTT (WebVTT 字幕)

```json
{ "kind": "wvtt", "dataReferenceIndex": 1, "config": "WEBVTT\n\nSTYLE" }
```

字幕系のサンプルエントリーも `dataReferenceIndex` と `unknownBoxes` を持ちます。

#### TX3G (3GPP 字幕)

```json
{
  "kind": "tx3g",
  "dataReferenceIndex": 1,
  "display_flags": 0,
  "horizontal_justification": 0,
  "vertical_justification": 0,
  "background_color_rgba": [0, 0, 0, 255],
  "default_text_box": [0, 0, 240, 320],
  "default_style": {
    "start_char": 0,
    "end_char": 0,
    "font_id": 1,
    "face_style_flags": 0,
    "font_size": 12,
    "text_color_rgba": [255, 255, 255, 255]
  },
  "ftab": [{ "font_id": 1, "font_name": [65, 114, 105, 97, 108] }]
}
```

#### ENCV / ENCA (CENC)

CENC で保護された映像・音声のサンプルエントリーです。`sinf` は必須で、`schm` / `schi` / `tenc` は Core の `EncvBox` / `EncaBox` の書き込み時に検証されます。

```json
{
  "kind": "encv",
  "width": 1920,
  "height": 1080,
  "sinf": {
    "originalFormat": "avc1",
    "schm": {
      "schemeType": "cenc",
      "schemeVersion": 65536,
      "schemeUri": null
    },
    "schi": {
      "tenc": {
        "defaultIsProtected": 1,
        "defaultPerSampleIvSize": 8,
        "defaultKid": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        "defaultConstantIv": null,
        "defaultCryptByteBlock": null,
        "defaultSkipByteBlock": null
      },
      "unknownBoxes": []
    },
    "unknownBoxes": []
  },
  "unknownBoxes": [
    { "type": "avcC", "data": [1, 100, 0, 30, 255, 225, 0, 4, 103, 66, 0, 30, 1, 0, 4, 104, 206, 60, 0] }
  ]
}
```

`enca` は `kind` を `"enca"` にし、映像共通フィールドの代わりに `channelCount` / `sampleRate` / `sampleSize` を指定します。`originalFormat` には保護前の 4CC（`avc1` / `mp4a` など）を指定します。`unknownBoxes` にはコーデック設定ボックス（`avcC` / `hvcC` / `esds` など）を入れます。

## Examples

- デマルチプレックスの例:
  - `node wasm/examples/demux.js /path/to/input.mp4`
  - MP4 ファイルを読み込み、トラック情報とサンプルデータを抽出
- マルチプレックスの例:
  - `node wasm/examples/mux.js /path/to/output.mp4`
  - Opus オーディオトラック（無音）を含む MP4 ファイルを作成
