import { assert, test } from "vitest";
import init, { Fmp4SegmentDemuxer } from "../../dist/mp4_wasm.js";
import { WebCodecsFmp4Muxer } from "../../dist/webcodecs.js";

// H.264 Baseline の avcC ペイロード。
// WebCodecs の VideoEncoderConfig.description と同じ形式で、SPS / PPS を 1 個ずつ含む。
// 16 進数のリテラルは oxfmt が小文字化し、oxlint の number-literal-case と
// 衝突するため、avcC / ASC のバイト列は 10 進数で記述する。
const AVC_DESCRIPTION = new Uint8Array([
  1, 66, 224, 30, 255, 225, 0, 4, 103, 66, 224, 30, 1, 0, 4, 104, 206, 60, 128,
]);

// AAC-LC, 48000 Hz, ステレオの AudioSpecificConfig。
const AAC_DESCRIPTION = new Uint8Array([17, 144]);

// Opus の Identification Header (OpusHead)。48 kHz、ステレオ、pre-skip 312。
const OPUS_HEAD = new Uint8Array([
  79, 112, 117, 115, 72, 101, 97, 100, 1, 2, 56, 1, 128, 187, 0, 0, 0, 0, 0,
]);

/**
 * WebCodecs の FLAC description (`fLaC` + STREAMINFO) を作る。
 * FLAC の STREAMINFO は 48 kHz、ステレオ、16 ビットを表す。
 */
function createFlacDescription(): Uint8Array {
  const streaminfo = new Uint8Array(34);
  // min block size / max block size
  streaminfo[0] = 16;
  streaminfo[1] = 0;
  streaminfo[2] = 16;
  streaminfo[3] = 0;
  // min frame size / max frame size は 0 のまま
  let packed = 0n;
  packed = (packed << 20n) | 48000n;
  // channels - 1
  packed = (packed << 3n) | 1n;
  // bits per sample - 1
  packed = (packed << 5n) | 15n;
  // total samples
  packed <<= 36n;
  for (let byteIndex = 0; byteIndex < 8; byteIndex += 1) {
    const shift = BigInt((7 - byteIndex) * 8);
    streaminfo[10 + byteIndex] = Number((packed >> shift) & 255n);
  }
  const description = new Uint8Array(4 + 4 + 34);
  description.set([102, 76, 97, 67, 128, 0, 0, 34]);
  description.set(streaminfo, 8);
  return description;
}

interface TrackInfo {
  track_id: number;
  kind: string;
}

interface SampleInfo {
  track_id: number;
  timestamp: number;
  duration: number;
  keyframe: boolean;
  composition_time_offset: number | null;
  sample_entry?: {
    kind: string;
  };
}

/**
 * 初期化セグメントとメディアセグメントを読み戻す。
 */
function demuxSegments(
  initSegment: Uint8Array,
  mediaSegment: Uint8Array,
): { tracks: TrackInfo[]; samples: SampleInfo[] } {
  const demuxer = new Fmp4SegmentDemuxer();
  try {
    demuxer.handleInitSegment(initSegment);
    return {
      tracks: JSON.parse(demuxer.tracks()) as TrackInfo[],
      samples: JSON.parse(demuxer.handleMediaSegment(mediaSegment)) as SampleInfo[],
    };
  } finally {
    demuxer.free();
  }
}

test("WebCodecs の EncodedVideoChunk から fMP4 を生成できる", async () => {
  await init();

  const muxer = new WebCodecsFmp4Muxer({
    video: {
      codec: "avc1.42E01E",
      width: 640,
      height: 480,
    },
  });
  try {
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "key",
        timestamp: 0,
        duration: 3000,
        data: new Uint8Array([0, 0, 0, 1]),
      }),
      {
        decoderConfig: {
          description: AVC_DESCRIPTION,
          codedWidth: 640,
          codedHeight: 480,
        },
      },
    );
    const mediaSegment = muxer.createMediaSegment();
    const initSegment = muxer.initSegment();

    const { tracks, samples } = demuxSegments(initSegment, mediaSegment);
    assert.equal(tracks.length, 1);
    assert.equal(samples.length, 1);
    assert.equal(samples[0]?.track_id, tracks[0]?.track_id);
  } finally {
    muxer.free();
  }
});

test("WebCodecs の Opus の EncodedAudioChunk から fMP4 を生成できる", async () => {
  await init();

  const muxer = new WebCodecsFmp4Muxer({
    audio: {
      codec: "opus",
      sampleRate: 48000,
      channelCount: 2,
      description: OPUS_HEAD,
    },
  });
  try {
    muxer.addAudioChunk(
      new EncodedAudioChunk({
        type: "key",
        timestamp: 0,
        duration: 20000,
        data: new Uint8Array([248, 255, 254]),
      }),
    );
    const mediaSegment = muxer.createMediaSegment();
    const initSegment = muxer.initSegment();

    const { tracks, samples } = demuxSegments(initSegment, mediaSegment);
    assert.equal(tracks.length, 1);
    assert.equal(samples.length, 1);
    assert.equal(samples[0]?.sample_entry?.kind, "opus");
  } finally {
    muxer.free();
  }
});

test("WebCodecs の FLAC の EncodedAudioChunk から fMP4 を生成できる", async () => {
  await init();

  const muxer = new WebCodecsFmp4Muxer({
    audio: {
      codec: "flac",
      sampleRate: 48000,
      channelCount: 2,
      description: createFlacDescription(),
    },
  });
  try {
    muxer.addAudioChunk(
      new EncodedAudioChunk({
        type: "key",
        timestamp: 0,
        duration: 20000,
        data: new Uint8Array([255, 248, 0, 0]),
      }),
    );
    const mediaSegment = muxer.createMediaSegment();
    const initSegment = muxer.initSegment();

    const { tracks, samples } = demuxSegments(initSegment, mediaSegment);
    assert.equal(tracks.length, 1);
    assert.equal(samples.length, 1);
    assert.equal(samples[0]?.sample_entry?.kind, "flac");
  } finally {
    muxer.free();
  }
});

test("WebCodecs の映像と音声は時刻原点を共有し、DTS は別々に進める", async () => {
  await init();

  const muxer = new WebCodecsFmp4Muxer({
    video: {
      codec: "avc1.42E01E",
      width: 640,
      height: 480,
      description: AVC_DESCRIPTION,
    },
    audio: {
      codec: "opus",
      description: OPUS_HEAD,
    },
  });
  try {
    // 最初の timestamp は 0 ではないが、最初のサンプルを基準に 0 へ正規化する。
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "key",
        timestamp: 90000,
        duration: 3000,
        data: new Uint8Array([0, 0, 0, 1]),
      }),
    );
    // 音声の最初の PTS は映像の時刻原点より 1500 マイクロ秒後になる。
    // duration はオプションから補い、チャンクの type にかかわらず同期サンプルにする。
    muxer.addAudioChunk(
      new EncodedAudioChunk({
        type: "delta",
        timestamp: 91500,
        data: new Uint8Array([248, 255, 254]),
      }),
      { duration: 20000 },
    );
    // 2 番目の映像の PTS は、音声とは独立した映像の DTS より 3000 マイクロ秒進む。
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "delta",
        timestamp: 96000,
        duration: 3000,
        data: new Uint8Array([0, 0, 0, 2]),
      }),
    );
    const mediaSegment = muxer.createMediaSegment();
    const initSegment = muxer.initSegment();

    const { tracks, samples } = demuxSegments(initSegment, mediaSegment);
    assert.lengthOf(tracks, 2);
    assert.lengthOf(samples, 3);
    const videoTrack = tracks.find((track) => track.kind === "video");
    const audioTrack = tracks.find((track) => track.kind === "audio");
    const videoSamples = samples.filter((sample) => sample.track_id === videoTrack?.track_id);
    const audioSamples = samples.filter((sample) => sample.track_id === audioTrack?.track_id);
    assert.deepEqual(
      videoSamples.map((sample) => [
        sample.timestamp,
        sample.composition_time_offset,
        sample.keyframe,
      ]),
      [
        [0, 0, true],
        [3000, 3000, false],
      ],
    );
    assert.lengthOf(audioSamples, 1);
    assert.equal(audioSamples[0]?.timestamp, 0);
    assert.equal(audioSamples[0]?.composition_time_offset, 1500);
    assert.equal(audioSamples[0]?.duration, 20000);
    assert.equal(audioSamples[0]?.keyframe, true);
  } finally {
    muxer.free();
  }
});

test("WebCodecs の EncodedAudioChunk から fMP4 を生成できる", async () => {
  await init();

  const muxer = new WebCodecsFmp4Muxer({
    audio: {
      codec: "mp4a.40.2",
      sampleRate: 48000,
      channelCount: 2,
      description: AAC_DESCRIPTION,
    },
  });
  try {
    muxer.addAudioChunk(
      new EncodedAudioChunk({
        type: "key",
        timestamp: 0,
        duration: 21333,
        data: new Uint8Array([33, 16, 4, 96]),
      }),
    );
    const mediaSegment = muxer.createMediaSegment();
    const initSegment = muxer.initSegment();

    const { tracks, samples } = demuxSegments(initSegment, mediaSegment);
    assert.equal(tracks.length, 1);
    assert.equal(samples.length, 1);
    assert.equal(samples[0]?.track_id, tracks[0]?.track_id);
  } finally {
    muxer.free();
  }
});
