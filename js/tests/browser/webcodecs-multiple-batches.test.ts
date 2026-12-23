import { assert, test } from "vitest";
import init, { Fmp4SegmentDemuxer } from "../../dist/mp4_wasm.js";
import { WebCodecsFmp4Muxer } from "../../dist/webcodecs.js";

// H.264 Baseline の avcC ペイロード。
// WebCodecs の VideoEncoderConfig.description と同じ形式で、SPS / PPS を 1 個ずつ含む。
// 16 進数のリテラルは oxfmt が小文字化し、oxlint の number-literal-case と
// 衝突するため、avcC / OpusHead のバイト列は 10 進数で記述する。
const AVC_DESCRIPTION = new Uint8Array([
  1, 66, 224, 30, 255, 225, 0, 4, 103, 66, 224, 30, 1, 0, 4, 104, 206, 60, 128,
]);
// 拒否されたチャンクの sampleEntry が後続に使われていないことを区別するため、
// SPS と PPS の末尾バイトだけが異なる avcC ペイロードを用意する。
const AVC_DESCRIPTION_B = new Uint8Array([
  1, 66, 224, 30, 255, 225, 0, 4, 103, 66, 224, 31, 1, 0, 4, 104, 206, 60, 129,
]);
// Opus の Identification Header (OpusHead)。48 kHz、ステレオ、pre-skip 312。
const OPUS_HEAD = new Uint8Array([
  79, 112, 117, 115, 72, 101, 97, 100, 1, 2, 56, 1, 128, 187, 0, 0, 0, 0, 0,
]);

interface TrackInfo {
  track_id: number;
  kind: string;
}

interface SampleInfo {
  track_id: number;
  timestamp: number;
  duration: number;
  composition_time_offset: number | null;
  keyframe: boolean;
  sample_entry?: {
    kind: string;
    sps: number[][];
    pps: number[][];
  };
}

/** 初期化セグメントとメディアセグメントを読み戻し、トラックとサンプルの配列を返す */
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

test("WebCodecsFmp4Muxer は複数バッチでも映像と音声のセグメントを生成できる", async () => {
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
    // 初回のバッチは映像と音声のキーチャンクで生成する
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "key",
        timestamp: 0,
        duration: 3000,
        data: new Uint8Array([0, 0, 0, 1]),
      }),
    );
    muxer.addAudioChunk(
      new EncodedAudioChunk({
        type: "key",
        timestamp: 0,
        duration: 20000,
        data: new Uint8Array([248, 255, 254]),
      }),
    );
    const firstSegment = muxer.createMediaSegment();

    // 次のバッチでは sample_entry を再送せず、映像と音声のデルタチャンクを生成する
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "delta",
        timestamp: 3000,
        duration: 3000,
        data: new Uint8Array([0, 0, 0, 2]),
      }),
    );
    muxer.addAudioChunk(
      new EncodedAudioChunk({
        type: "delta",
        timestamp: 20000,
        duration: 20000,
        data: new Uint8Array([248, 255, 254]),
      }),
    );
    const secondSegment = muxer.createMediaSegment();
    const initSegment = muxer.initSegment();

    const first = demuxSegments(initSegment, firstSegment);
    const second = demuxSegments(initSegment, secondSegment);
    for (const segment of [first, second]) {
      const videoTrack = segment.tracks.find((track) => track.kind === "video");
      const audioTrack = segment.tracks.find((track) => track.kind === "audio");
      assert.isDefined(videoTrack, "映像トラックが含まれる");
      assert.isDefined(audioTrack, "音声トラックが含まれる");
      assert.lengthOf(
        segment.samples.filter((sample) => sample.track_id === videoTrack?.track_id),
        1,
        "映像トラックのサンプルが 1 件ある",
      );
      assert.lengthOf(
        segment.samples.filter((sample) => sample.track_id === audioTrack?.track_id),
        1,
        "音声トラックのサンプルが 1 件ある",
      );
    }
  } finally {
    muxer.free();
  }
});

test("WebCodecsFmp4Muxer は sidx 生成に失敗しても再追加なしでセグメントを生成できる", async () => {
  await init();

  const muxer = new WebCodecsFmp4Muxer({
    video: {
      codec: "avc1.42E01E",
      width: 640,
      height: 480,
      description: AVC_DESCRIPTION,
    },
  });
  try {
    // 各サンプルの duration を 2,147,483,648 にすると、合計が u32::MAX を超えて
    // sidx の subsegment_duration の生成に失敗する。表示時刻オフセットは指定しない。
    const duration = 2_147_483_648;
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "key",
        timestamp: 0,
        duration,
        data: new Uint8Array([0, 0, 0, 1]),
      }),
    );
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "delta",
        timestamp: duration,
        duration,
        data: new Uint8Array([0, 0, 0, 2]),
      }),
    );
    assert.throws(() => {
      muxer.createMediaSegmentWithSidx();
    }, /subsegment_duration overflow/);

    // 追加し直さずに、同じ保留サンプルで sidx なしのセグメントを生成する
    const mediaSegment = muxer.createMediaSegment();
    const initSegment = muxer.initSegment();
    const { tracks, samples } = demuxSegments(initSegment, mediaSegment);
    assert.lengthOf(tracks, 1);
    assert.lengthOf(samples, 2);
    assert.equal(samples[0]?.timestamp, 0);
    assert.equal(samples[1]?.timestamp, duration);
  } finally {
    muxer.free();
  }
});

test("WebCodecsFmp4Muxer は拒否したチャンクの状態を後続のチャンクに引き継がない", async () => {
  await init();

  const muxer = new WebCodecsFmp4Muxer({
    video: {
      codec: "avc1.42E01E",
      width: 640,
      height: 480,
    },
  });
  try {
    // compositionTimeOffset が整数でないため、サンプルとして追加する直前に拒否される。
    // 拒否したチャンクには description A を渡し、後続の有効なチャンクには B を渡す
    assert.throws(() => {
      muxer.addVideoChunk(
        new EncodedVideoChunk({
          type: "key",
          timestamp: 500000,
          duration: 3000,
          data: new Uint8Array([0, 0, 0, 1]),
        }),
        {
          compositionTimeOffset: 0.5,
          decoderConfig: { description: AVC_DESCRIPTION, codedWidth: 640, codedHeight: 480 },
        },
      );
    }, /compositionTimeOffset must be an integer, got 0.5/);

    // 拒否したチャンクの時刻原点、DTS、サンプルエントリーが後続に影響しない。
    // サンプルエントリーが B になれば、拒否したチャンクの A がキャッシュされていない
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "key",
        timestamp: 90000,
        duration: 3000,
        data: new Uint8Array([0, 0, 0, 2]),
      }),
      {
        decoderConfig: { description: AVC_DESCRIPTION_B, codedWidth: 640, codedHeight: 480 },
      },
    );
    const mediaSegment = muxer.createMediaSegment();
    const initSegment = muxer.initSegment();
    const { tracks, samples } = demuxSegments(initSegment, mediaSegment);
    assert.lengthOf(tracks, 1);
    assert.lengthOf(samples, 1);
    assert.equal(samples[0]?.timestamp, 0);
    assert.equal(samples[0]?.duration, 3000);
    assert.equal(samples[0]?.composition_time_offset, 0);
    assert.equal(samples[0]?.sample_entry?.kind, "avc1");
    assert.deepEqual(samples[0]?.sample_entry?.sps, [[103, 66, 224, 31]]);
    assert.deepEqual(samples[0]?.sample_entry?.pps, [[104, 206, 60, 129]]);
  } finally {
    muxer.free();
  }
});

test("WebCodecsFmp4Muxer は丸めた duration を DTS に使い、後続サンプルのオフセットを保つ", async () => {
  await init();

  const muxer = new WebCodecsFmp4Muxer({
    video: {
      codec: "avc1.42E01E",
      width: 640,
      height: 480,
      description: AVC_DESCRIPTION,
    },
  });
  try {
    // duration 3000.5 は四捨五入して 3001 になる。次のチャンクの timestamp を 3001 に
    // すると、丸めた duration を DTS に使った場合だけ composition offset が 0 になる
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "key",
        timestamp: 0,
        data: new Uint8Array([0, 0, 0, 1]),
      }),
      { duration: 3000.5 },
    );
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "delta",
        timestamp: 3001,
        duration: 3000,
        data: new Uint8Array([0, 0, 0, 2]),
      }),
    );
    const mediaSegment = muxer.createMediaSegment();
    const initSegment = muxer.initSegment();
    const { tracks, samples } = demuxSegments(initSegment, mediaSegment);
    assert.lengthOf(tracks, 1);
    assert.lengthOf(samples, 2);
    assert.equal(samples[0]?.duration, 3001);
    assert.equal(samples[0]?.composition_time_offset, 0);
    assert.equal(samples[1]?.timestamp, 3001);
    assert.equal(samples[1]?.composition_time_offset, 0);
  } finally {
    muxer.free();
  }
});
