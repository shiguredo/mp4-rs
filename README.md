# mp4-rs

[![crates.io](https://img.shields.io/crates/v/shiguredo_mp4.svg)](https://crates.io/crates/shiguredo_mp4)
[![docs.rs](https://docs.rs/shiguredo_mp4/badge.svg)](https://docs.rs/shiguredo_mp4)
[![License](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](https://opensource.org/licenses/Apache-2.0)
[![GitHub Actions](https://github.com/shiguredo/mp4-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/shiguredo/mp4-rs/actions/workflows/ci.yml)
[![Discord](https://img.shields.io/badge/Discord-%235865F2.svg?logo=discord&logoColor=white)](https://discord.gg/shiguredo)

## About Shiguredo's open source software

We will not respond to PRs or issues that have not been discussed on Discord. Also, Discord is only available in Japanese.

Please read <https://github.com/shiguredo/oss> before use.

## 時雨堂のオープンソースソフトウェアについて

利用前に <https://github.com/shiguredo/oss> をお読みください。

## 概要

Rust で実装された依存 0 かつ Sans I/O な MP4 ファイルの mux/demux ライブラリです。`no_std` 環境でも利用できます。

## 特徴

- Sans I/O
  - <https://sans-io.readthedocs.io/index.html>
- 依存ライブラリ 0
- `no_std` 対応
  - <https://docs.rust-embedded.org/book/intro/no-std.html>
- MP4 ファイルの mux/demux
- Fragmented MP4 (fMP4) の mux/demux
- CMAF (Common Media Application Format) の構造ブランド (`cmfc` / `cmfs`) 出力
- CENC (Common Encryption) の暗号化情報を扱う fMP4 の mux/demux (Widevine / FairPlay などの DRM 向け)
  - サンプルデータの暗号化・復号は行わない
- 高レベル API の提供
- WebAssembly API の提供
- Windows / macOS / Linux 対応

## 対応コーデック

- 音声
  - AAC (`mp4a`)
  - Opus (`Opus`)
  - FLAC (`fLaC`)
- 映像
  - VP8 (`vp08`)
  - VP9 (`vp09`)
  - AV1 (`av01`)
  - H.264 / AVC (`avc1`)
  - H.265 / HEVC (`hev1`, `hvc1`)

## 使い方

### MP4 ファイルのデマルチプレックス

`Mp4FileDemuxer` を使って MP4 ファイルからトラック情報やサンプルを取得できます。

```rust
use shiguredo_mp4::demux::{Input, Mp4FileDemuxer};

// デマルチプレクサーを生成する
let mut demuxer = Mp4FileDemuxer::new();

// 必要なデータを段階的に供給する (Sans I/O)
while let Some(required) = demuxer.required_input() {
    // required.position と required.size に基づいてデータを読み込む
    let data: &[u8] = read_data(required.position, required.size);
    demuxer.handle_input(Input {
        position: required.position,
        data,
    });
}

// トラック情報を取得する
let tracks = demuxer.tracks()?;

// サンプルを時系列順に取得する
while let Ok(Some(sample)) = demuxer.next_sample() {
    // sample.track, sample.timestamp, sample.data_offset, sample.data_size
}
```

### fMP4 セグメントの生成と読み戻し

`Fmp4SegmentMuxer` でメディアセグメントを生成し、`Fmp4SegmentDemuxer` で読み戻せます。

```rust
use shiguredo_mp4::mux::{Fmp4SegmentMuxer, Sample};
use shiguredo_mp4::demux::Fmp4SegmentDemuxer;

// samples: &[Sample] はセグメントに含めるサンプルの一覧
// Sample の data_offset は、このセグメントの mdat ペイロード領域の先頭からの相対位置で指定する
// payload: &[u8] は samples が参照するサンプルデータを data_offset どおりに並べたバイト列

// Muxer でメディアセグメントを生成する
let mut muxer = Fmp4SegmentMuxer::new()?;
// 返り値は moof と mdat ヘッダーだけなので、後ろに mdat ペイロードを付ける
let mut segment = muxer.create_media_segment_metadata(&samples)?;
segment.extend_from_slice(&payload);
// 初期化セグメントは、メディアセグメントの生成で観測したトラック情報から作る
let init_segment = muxer.init_segment_bytes()?;

// Demuxer で読み戻す
let mut demuxer = Fmp4SegmentDemuxer::new();
demuxer.handle_init_segment(&init_segment)?;
let demuxed = demuxer.handle_media_segment(&segment)?;
```

## サンプル

### demux

MP4 ファイルのトラック情報とサンプル情報を表示します。

```bash
cargo run --example demux -- <mp4_file>
```

### fmp4

fMP4 の mux/demux を行うサンプルです。引数なしで実行できます。

```bash
cargo run --example fmp4
```

### WebAssembly サンプル

WebAssembly を使ったサンプルを GitHub Pages に用意しています。

- [MP4 Dump](https://shiguredo.github.io/mp4-rs/examples/dump/)
- [MP4 Transcode](https://shiguredo.github.io/mp4-rs/examples/transcode/)

### npm パッケージ

ルート直下の `js/` に npm パッケージ `@shiguredo/mp4` を用意しています。`npm install @shiguredo/mp4` でインストールできます。バージョンは mp4-rs と同一で、開発中の版は `npm install @shiguredo/mp4@canary` でインストールできます。ESM のみで、Node.js 22.14 以上とブラウザーに対応します。WebCodecs の `EncodedVideoChunk` / `EncodedAudioChunk` から fMP4 を生成する `WebCodecsFmp4Muxer` は `@shiguredo/mp4/webcodecs` で提供します。

## Agent Skills

[Agent Skills](https://agentskills.io/) 形式のスキルを同梱しています。`gh skill install` コマンドで対応する AI エージェント (Claude Code, Cursor, GitHub Copilot, Gemini CLI 等) にインストールでき、エージェントがこのライブラリの API や規格準拠仕様を理解した上で支援できるようになります。

```bash
gh skill install shiguredo/mp4-rs shiguredo-mp4
```

スキルの内容は [`skills/shiguredo-mp4/SKILL.md`](skills/shiguredo-mp4/SKILL.md) を参照してください。

## 規格書

- ISO/IEC 13818-7
- ISO/IEC 14496-1
- ISO/IEC 14496-3
- ISO/IEC 14496-12
- ISO/IEC 14496-14
- ISO/IEC 14496-15
- ISO/IEC 14496-30
- ISO/IEC 23000-19
- ISO/IEC 23001-7
- 3GPP TS 26.245
- [ITU-T H.264](https://www.itu.int/rec/T-REC-H.264/en)
- [RFC 6184: RTP Payload Format for H.264 Video](https://www.rfc-editor.org/rfc/rfc6184)
- [RFC 6381: The 'Codecs' and 'Profiles' Parameters for "Bucket" Media Types](https://www.rfc-editor.org/rfc/rfc6381)
- [VP Codec ISO Media File Format Binding](https://www.webmproject.org/vp9/mp4/)
- [RFC 6386: VP8 Data Format and Decoding Guide](https://www.rfc-editor.org/rfc/rfc6386)
- [VP9 Bitstream and Decoding Process Specification](https://www.webmproject.org/vp9/)
- [AV1 Codec ISO Media File Format Binding](https://aomediacodec.github.io/av1-isobmff/)
- [AV1 Bitstream & Decoding Process Specification](https://aomediacodec.github.io/av1-spec/)
- [Encapsulation of Opus in ISO Base Media File Format](https://gitlab.xiph.org/xiph/opus/-/blob/main/doc/opus_in_isobmff.html)
- [Encapsulation of FLAC in ISO Base Media File Format](https://github.com/xiph/flac/blob/master/doc/isoflac.txt)

## ロードマップ

- AV2 のサポート
- H.266 (VVC) のサポート
- [Open Audio Codec (OAC)](https://github.com/AOMediaCodec/oac) のサポート

## ライセンス

Apache License 2.0

```text
Copyright 2024 Takeru Ohta (Original Author)
Copyright 2024 Shiguredo Inc.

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
