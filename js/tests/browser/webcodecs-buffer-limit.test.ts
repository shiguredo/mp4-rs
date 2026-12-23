import { assert, test } from "vitest";
import init, { Fmp4SegmentDemuxer } from "../../dist/mp4_wasm.js";
import { WebCodecsFmp4Muxer } from "../../dist/webcodecs.js";

// Opus の Identification Header (OpusHead)。48 kHz、ステレオ。
// 添字 10 のバイトが pre-skip の下位バイトで、A は 312、B は 313 になる。
// 16 進数のリテラルは oxfmt が小文字化し、oxlint の number-literal-case と
// 衝突するため 10 進数で記述する。
const OPUS_HEAD_A = new Uint8Array([
  79, 112, 117, 115, 72, 101, 97, 100, 1, 2, 56, 1, 128, 187, 0, 0, 0, 0, 0,
]);
const OPUS_HEAD_B = new Uint8Array([
  79, 112, 117, 115, 72, 101, 97, 100, 1, 2, 57, 1, 128, 187, 0, 0, 0, 0, 0,
]);

interface SampleInfo {
  timestamp: number;
  duration: number;
  composition_time_offset: number | null;
  sample_entry?: {
    kind: string;
    preSkip?: number;
  };
}

test("WebCodecsFmp4Muxer は映像と音声を混ぜた上限超過で状態を変えず、直前の分を生成できる", async () => {
  await init();

  // 4,194,066 バイトの AV1 description で、最初の 1 件の入力 JSON が 8 MiB 未満、
  // demux 時の出力 JSON がちょうど 8 MiB になる
  const description = new Uint8Array(4_194_066);
  description.set([129, 0, 12, 0]);
  const muxer = new WebCodecsFmp4Muxer({
    video: {
      codec: "av01.0.01M.08",
      width: 640,
      height: 360,
      description,
    },
    audio: {
      codec: "opus",
    },
  });
  try {
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "delta",
        timestamp: 1000,
        duration: 1,
        data: new Uint8Array([0]),
      }),
    );

    // 音声を追加するとサンプル JSON が 8 MiB を超えるため、設定の解決後に拒否される。
    // 拒否したチャンクのサンプルエントリー、時刻原点、次の DTS を後続に引き継がない
    assert.throws(() => {
      muxer.addAudioChunk(
        new EncodedAudioChunk({
          type: "key",
          timestamp: 500000,
          duration: 20000,
          data: new Uint8Array([1]),
        }),
        { decoderConfig: { description: OPUS_HEAD_A } },
      );
    }, /samples JSON exceeds limit: at most 8388608 bytes per media segment/);

    // 拒否後も保留中の映像サンプルだけで直前までのセグメントを生成できる
    const firstSegment = muxer.createMediaSegment();
    assert.isAbove(firstSegment.byteLength, 0);
    const firstInitSegment = muxer.initSegment();
    const firstDemuxer = new Fmp4SegmentDemuxer();
    try {
      firstDemuxer.handleInitSegment(firstInitSegment);
      const firstSamplesJson = firstDemuxer.handleMediaSegment(firstSegment);
      assert.equal(new TextEncoder().encode(firstSamplesJson).byteLength, 8 * 1024 * 1024);
      const firstSamples = JSON.parse(firstSamplesJson) as SampleInfo[];
      assert.lengthOf(firstSamples, 1);
      assert.equal(firstSamples[0]?.duration, 1);
      assert.equal(firstSamples[0]?.sample_entry?.kind, "av01");
    } finally {
      firstDemuxer.free();
    }

    // 拒否した音声の設定 A は使われず、有効な音声の設定 B が使われる。
    // 拒否した音声の duration 20000 と timestamp 500000 も時刻計算に残らない
    muxer.addAudioChunk(
      new EncodedAudioChunk({
        type: "key",
        timestamp: 1000,
        duration: 20000,
        data: new Uint8Array([2]),
      }),
      { decoderConfig: { description: OPUS_HEAD_B } },
    );
    const secondSegment = muxer.createMediaSegment();
    assert.isAbove(secondSegment.byteLength, 0);
    const initSegment = muxer.initSegment();

    const demuxer = new Fmp4SegmentDemuxer();
    try {
      demuxer.handleInitSegment(initSegment);
      const samples = JSON.parse(demuxer.handleMediaSegment(secondSegment)) as SampleInfo[];
      assert.lengthOf(samples, 1);
      assert.equal(samples[0]?.duration, 20000);
      assert.equal(samples[0]?.composition_time_offset ?? 0, 0);
      assert.equal(samples[0]?.sample_entry?.kind, "opus");
      assert.equal(samples[0]?.sample_entry?.preSkip, 313);
    } finally {
      demuxer.free();
    }
  } finally {
    muxer.free();
  }
});

test("WebCodecsFmp4Muxer はサンプル数上限をサンプルエントリー解決より前に拒否する", async () => {
  await init();

  const muxer = new WebCodecsFmp4Muxer({
    video: {
      codec: "av01.0.01M.08",
      width: 640,
      height: 360,
    },
    audio: {
      codec: "opus",
    },
  });
  try {
    // 音声だけでサンプル数上限ちょうどまで追加する。timestamp を固定しているため
    // 表示時刻オフセットは 0 から負方向に減るが、いずれも i32 の範囲に収まる
    const audioChunk = new EncodedAudioChunk({
      type: "key",
      timestamp: 0,
      duration: 1,
      data: new Uint8Array([0]),
    });
    muxer.addAudioChunk(audioChunk, { decoderConfig: { description: OPUS_HEAD_A } });
    for (let index = 1; index < 32_768; index += 1) {
      muxer.addAudioChunk(audioChunk);
    }

    // 上限超過なら AV1 のキーチャンクをコピーして設定を解決する前に拒否される。
    // 設定が解決されていれば [1, 2, 3] の AV1 解析エラーになるはずである
    assert.throws(() => {
      muxer.addVideoChunk(
        new EncodedVideoChunk({
          type: "key",
          timestamp: 0,
          duration: 1,
          data: new Uint8Array([1, 2, 3]),
        }),
      );
    }, /sample count exceeds limit: at most 32768 samples per media segment, got 32769/);

    // 拒否後も直前までの 32,768 件でセグメントを生成できる
    const segment = muxer.createMediaSegment();
    assert.isAbove(segment.byteLength, 0);
    const initSegment = muxer.initSegment();
    const demuxer = new Fmp4SegmentDemuxer();
    try {
      demuxer.handleInitSegment(initSegment);
      const tracks = JSON.parse(demuxer.tracks()) as { kind: string }[];
      assert.deepEqual(
        tracks.map((track) => track.kind),
        ["audio"],
        "拒否した映像トラックは含まれない",
      );
      const samples = JSON.parse(demuxer.handleMediaSegment(segment)) as unknown[];
      assert.lengthOf(samples, 32_768);
    } finally {
      demuxer.free();
    }
  } finally {
    muxer.free();
  }
});

test("WebCodecsFmp4Muxer はペイロード上限をサンプルエントリー解決より前に拒否する", async () => {
  await init();

  const muxer = new WebCodecsFmp4Muxer({
    video: {
      codec: "av01.0.01M.08",
      width: 640,
      height: 360,
    },
    audio: {
      codec: "opus",
    },
  });
  try {
    // 音声だけでペイロード上限ちょうど 32 MiB まで追加する
    const oneMiB = new Uint8Array(1024 * 1024).fill(0);
    const audioChunk = new EncodedAudioChunk({
      type: "key",
      timestamp: 0,
      duration: 1,
      data: oneMiB,
    });
    muxer.addAudioChunk(audioChunk, { decoderConfig: { description: OPUS_HEAD_A } });
    for (let index = 1; index < 32; index += 1) {
      muxer.addAudioChunk(audioChunk);
    }

    // 上限超過なら AV1 のキーチャンクをコピーして設定を解決する前に拒否される。
    // 設定が解決されていれば [1, 2, 3] の AV1 解析エラーになるはずである
    assert.throws(() => {
      muxer.addVideoChunk(
        new EncodedVideoChunk({
          type: "key",
          timestamp: 0,
          duration: 1,
          data: new Uint8Array([1, 2, 3]),
        }),
      );
    }, /sample payload exceeds limit: at most 33554432 bytes per media segment, got 33554435/);

    // 拒否後も直前までの 32 MiB でセグメントを生成できる
    const segment = muxer.createMediaSegment();
    assert.isAbove(segment.byteLength, 32 * 1024 * 1024);
    const initSegment = muxer.initSegment();
    const demuxer = new Fmp4SegmentDemuxer();
    try {
      demuxer.handleInitSegment(initSegment);
      const tracks = JSON.parse(demuxer.tracks()) as { kind: string }[];
      assert.deepEqual(
        tracks.map((track) => track.kind),
        ["audio"],
        "拒否した映像トラックは含まれない",
      );
    } finally {
      demuxer.free();
    }
  } finally {
    muxer.free();
  }
});
