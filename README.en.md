# mp4-rs

[![shiguredo_mp4](https://img.shields.io/crates/v/shiguredo_mp4.svg)](https://crates.io/crates/shiguredo_mp4)
[![Documentation](https://docs.rs/shiguredo_mp4/badge.svg)](https://docs.rs/shiguredo_mp4)
[![GitHub Actions](https://github.com/shiguredo/mp4-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/shiguredo/mp4-rs/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](https://opensource.org/licenses/Apache-2.0)

## About Shiguredo's Open Source Software

We will not respond to PRs or issues that have not been discussed on Discord. Also, Discord is only available in Japanese.

Please read <https://github.com/shiguredo/oss> before use.

## Overview

A zero-dependency, Sans I/O MP4 file mux/demux library implemented in Rust. It can also be used in `no_std` environments.

## Features

- Sans I/O
  - <https://sans-io.readthedocs.io/index.html>
- Zero dependencies
- `no_std` compatible
  - <https://docs.rust-embedded.org/book/intro/no-std.html>
- MP4 file mux/demux
- Fragmented MP4 (fMP4) mux/demux
- CMAF (Common Media Application Format) structural brands (`cmfc` / `cmfs`) output
- CENC (Common Encryption) encryption information for fMP4 mux/demux (for DRM systems such as Widevine and FairPlay)
  - Does not encrypt or decrypt sample data
- Provides high-level APIs
- Provides WebAssembly APIs, including the npm package `@shiguredo/mp4`
- Supports Windows / macOS / Linux

## Supported Codecs

- Audio
  - AAC (`mp4a`)
  - Opus (`Opus`)
  - FLAC (`fLaC`)
- Video
  - VP8 (`vp08`)
  - VP9 (`vp09`)
  - AV1 (`av01`)
  - H.264 / AVC (`avc1`)
  - H.265 / HEVC (`hev1`, `hvc1`)

## Usage

### Demultiplexing an MP4 File

Use `Mp4FileDemuxer` to retrieve track information and samples from an MP4 file.

```rust
use shiguredo_mp4::demux::{Input, Mp4FileDemuxer};

// Create a demuxer
let mut demuxer = Mp4FileDemuxer::new();

// Supply data incrementally (Sans I/O)
while let Some(required) = demuxer.required_input() {
    // Read data based on required.position and required.size
    let data: &[u8] = read_data(required.position, required.size);
    demuxer.handle_input(Input {
        position: required.position,
        data,
    });
}

// Retrieve track information
let tracks = demuxer.tracks()?;

// Retrieve samples in chronological order
while let Ok(Some(sample)) = demuxer.next_sample() {
    // sample.track, sample.timestamp, sample.data_offset, sample.data_size
}
```

### Creating and Reading Back fMP4 Segments

Use `Fmp4SegmentMuxer` to create media segments and `Fmp4SegmentDemuxer` to read them back.

```rust
use shiguredo_mp4::mux::{Fmp4SegmentMuxer, Sample};
use shiguredo_mp4::demux::Fmp4SegmentDemuxer;

// samples: &[Sample] lists the samples in the segment
// Each Sample's data_offset is relative to the start of this segment's mdat payload
// payload: &[u8] holds the sample data referenced by samples, laid out as data_offset specifies

// Create a media segment with the muxer
let mut muxer = Fmp4SegmentMuxer::new()?;
// The return value contains only moof and the mdat header, so append the mdat payload
let mut segment = muxer.create_media_segment_metadata(&samples)?;
segment.extend_from_slice(&payload);
// The init segment is built from the track information observed while creating media segments
let init_segment = muxer.init_segment_bytes()?;

// Read it back with the demuxer
let mut demuxer = Fmp4SegmentDemuxer::new();
demuxer.handle_init_segment(&init_segment)?;
let demuxed = demuxer.handle_media_segment(&segment)?;
```

## Examples

### demux

Displays track information and sample information from an MP4 file.

```bash
cargo run --example demux -- <mp4_file>
```

### fmp4

An example that performs fMP4 mux/demux. Can be run without arguments.

```bash
cargo run --example fmp4
```

### WebAssembly Examples

Sample implementations using WebAssembly are available on GitHub Pages.

- [MP4 Dump](https://shiguredo.github.io/mp4-rs/examples/dump/)
- [MP4 Transcode](https://shiguredo.github.io/mp4-rs/examples/transcode/)

### npm Package

The npm package for `@shiguredo/mp4` is in the top-level `js/` directory. Install it with `npm install @shiguredo/mp4`. Its version matches mp4-rs, and development versions are available with `npm install @shiguredo/mp4@canary`. It is ESM-only and supports Node.js 22.14 or later and browsers. The `WebCodecsFmp4Muxer` for creating fMP4 from WebCodecs `EncodedVideoChunk` / `EncodedAudioChunk` is available from `@shiguredo/mp4/webcodecs`.

## Specifications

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

## Roadmap

- Support for AV2
- Support for H.266 (VVC)

## License

Apache License 2.0

```text
Copyright 2024-2026, Takeru Ohta (Original Author)
Copyright 2024-2026, Shiguredo Inc.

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
