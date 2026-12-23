import { assert, test } from "vitest";
import type { MuxSample, SampleEntry } from "../../dist/mp4_wasm.js";
import { Fmp4SegmentMuxer, webCodecsSampleEntry } from "../../dist/node.js";
import { WebCodecsPendingBatch } from "../../dist/webcodecs-pending.js";

// H.264 Baseline の avcC ペイロード。SPS / PPS を 1 個ずつ含む。
// oxfmt の小文字化と oxlint の number-literal-case の衝突を避けるため 10 進数で書く。
const AVC_DESCRIPTION = [
  1, 66, 224, 30, 255, 225, 0, 4, 103, 66, 224, 30, 1, 0, 4, 104, 206, 60, 128,
];
// Opus の Identification Header (OpusHead)。48 kHz、ステレオ、pre-skip 312。
const OPUS_HEAD = [79, 112, 117, 115, 72, 101, 97, 100, 1, 2, 56, 1, 128, 187, 0, 0, 0, 0, 0];

function createSampleEntry(config: Record<string, unknown>): SampleEntry {
  return JSON.parse(webCodecsSampleEntry(JSON.stringify(config))) as SampleEntry;
}

function createVideoEntry(): SampleEntry {
  return createSampleEntry({
    kind: "video",
    codec: "avc1.42E01E",
    width: 640,
    height: 480,
    description: AVC_DESCRIPTION,
  });
}

function createAudioEntry(): SampleEntry {
  return createSampleEntry({
    kind: "audio",
    codec: "opus",
    sampleRate: 48000,
    channelCount: 2,
    description: OPUS_HEAD,
  });
}

function addVideo(
  batch: WebCodecsPendingBatch,
  sampleEntry: SampleEntry,
  compositionTimeOffset: number,
) {
  return batch.addSample({
    trackKind: "video",
    sampleEntry,
    keyframe: true,
    duration: 3000,
    compositionTimeOffset,
    data: new Uint8Array([0]),
  });
}

function addVideoWithDuration(
  batch: WebCodecsPendingBatch,
  sampleEntry: SampleEntry,
  duration: number,
) {
  return batch.addSample({
    trackKind: "video",
    sampleEntry,
    keyframe: true,
    duration,
    compositionTimeOffset: null,
    data: new Uint8Array([0]),
  });
}

function addLongVideo(
  batch: WebCodecsPendingBatch,
  sampleEntry: SampleEntry,
  compositionTimeOffset: number,
) {
  return batch.addSample({
    trackKind: "video",
    sampleEntry,
    keyframe: true,
    duration: 2_147_483_648,
    compositionTimeOffset,
    data: new Uint8Array([0]),
  });
}

function addAudio(
  batch: WebCodecsPendingBatch,
  sampleEntry: SampleEntry,
  compositionTimeOffset: number,
) {
  return batch.addSample({
    trackKind: "audio",
    sampleEntry,
    keyframe: true,
    duration: 20000,
    compositionTimeOffset,
    data: new Uint8Array([0, 1]),
  });
}

function sampleEntryPresence(samplesJson: string): boolean[] {
  return (JSON.parse(samplesJson) as MuxSample[]).map((sample) =>
    Object.hasOwn(sample, "sample_entry"),
  );
}

function createMuxer() {
  return Fmp4SegmentMuxer.withOptions(JSON.stringify({ creationTimestampSecs: 0 }));
}

test("compositionTimeOffset の混在判定は i32::MAX を境界とし、拒否時に状態を汚さない", () => {
  const videoEntry = createVideoEntry();
  const batch = new WebCodecsPendingBatch();
  addVideo(batch, videoEntry, -1);
  // i32::MAX は負値と共存できる
  addVideo(batch, videoEntry, 2_147_483_647);
  assert.deepEqual(sampleEntryPresence(batch.buildSegmentInputs().samplesJson), [true, false]);
  // i32::MAX + 1 は拒否され、同じ符号のサンプルはその後も追加できる
  assert.throws(() => {
    addVideo(batch, videoEntry, 2_147_483_648);
  }, /compositionTimeOffset cannot mix negative values and values greater than 2147483647/);
  addVideo(batch, videoEntry, -2);
  assert.deepEqual(sampleEntryPresence(batch.buildSegmentInputs().samplesJson), [
    true,
    false,
    false,
  ]);

  const reverseBatch = new WebCodecsPendingBatch();
  addVideo(reverseBatch, videoEntry, 4_294_967_295);
  assert.throws(() => {
    addVideo(reverseBatch, videoEntry, -1);
  }, /compositionTimeOffset cannot mix negative values and values greater than 2147483647/);
  addVideo(reverseBatch, videoEntry, 2_147_483_648);
  assert.deepEqual(sampleEntryPresence(reverseBatch.buildSegmentInputs().samplesJson), [
    true,
    false,
  ]);

  // 0 は負値ではないため、i32::MAX 超の値と共存できる
  const zeroBatch = new WebCodecsPendingBatch();
  addVideo(zeroBatch, videoEntry, 0);
  addVideo(zeroBatch, videoEntry, 4_294_967_295);
  assert.deepEqual(sampleEntryPresence(zeroBatch.buildSegmentInputs().samplesJson), [true, false]);
});

test("混在判定はトラックごとに独立し、commit と clear でリセットされる", () => {
  const videoEntry = createVideoEntry();
  const audioEntry = createAudioEntry();
  const batch = new WebCodecsPendingBatch();
  const muxer = createMuxer();
  try {
    // 映像に負値、音声に i32::MAX 超を入れても、トラックが違えば成功する
    addVideo(batch, videoEntry, -1);
    addAudio(batch, audioEntry, 4_294_967_295);
    const inputs = batch.buildSegmentInputs();
    assert.deepEqual(sampleEntryPresence(inputs.samplesJson), [true, true]);
    const segment = muxer.createMediaSegment(inputs.samplesJson, inputs.data);
    assert.isAbove(segment.byteLength, 0);
    batch.commit();

    // commit で混在判定のフラグがリセットされるため、同じトラックで i32::MAX 超を使える
    addVideo(batch, videoEntry, 4_294_967_295);
    assert.deepEqual(sampleEntryPresence(batch.buildSegmentInputs().samplesJson), [false]);
  } finally {
    muxer.free();
  }

  const clearedBatch = new WebCodecsPendingBatch();
  addVideo(clearedBatch, videoEntry, -1);
  clearedBatch.clear();
  addVideo(clearedBatch, videoEntry, 4_294_967_295);
  assert.deepEqual(sampleEntryPresence(clearedBatch.buildSegmentInputs().samplesJson), [true]);
});

test("sidx 生成に失敗しても混在判定フラグを保持し、受理した境界値は muxer で処理できる", () => {
  const videoEntry = createVideoEntry();
  const batch = new WebCodecsPendingBatch();
  const muxer = createMuxer();
  try {
    addLongVideo(batch, videoEntry, -1);
    addLongVideo(batch, videoEntry, 0);
    const inputs = batch.buildSegmentInputs();
    assert.throws(() => {
      muxer.createMediaSegmentWithSidx(inputs.samplesJson, inputs.data);
    }, /failed to create media segment with sidx: .*overflow/);
    assert.throws(() => {
      addVideo(batch, videoEntry, 4_294_967_295);
    }, /compositionTimeOffset cannot mix negative values and values greater than 2147483647/);
    assert.lengthOf(JSON.parse(batch.buildSegmentInputs().samplesJson) as MuxSample[], 2);
  } finally {
    muxer.free();
  }

  for (const offset of [-2_147_483_648, 4_294_967_295]) {
    const boundaryBatch = new WebCodecsPendingBatch();
    const boundaryMuxer = createMuxer();
    try {
      addVideo(boundaryBatch, videoEntry, offset);
      const boundaryInputs = boundaryBatch.buildSegmentInputs();
      const segment = boundaryMuxer.createMediaSegment(
        boundaryInputs.samplesJson,
        boundaryInputs.data,
      );
      assert.isAbove(segment.byteLength, 0);
    } finally {
      boundaryMuxer.free();
    }
  }
});

test("受理した値と組み合わせを実際の muxer で処理できる", () => {
  const videoEntry = createVideoEntry();
  // 負値と i32::MAX、0 と u32::MAX、正値だけの i32::MAX 超は trun で表現できる
  for (const offsets of [
    [-1, 2_147_483_647],
    [0, 4_294_967_295],
    [2_147_483_648, 4_294_967_295],
  ]) {
    const batch = new WebCodecsPendingBatch();
    const muxer = createMuxer();
    try {
      for (const offset of offsets) {
        addVideo(batch, videoEntry, offset);
      }
      const inputs = batch.buildSegmentInputs();
      const segment = muxer.createMediaSegment(inputs.samplesJson, inputs.data);
      assert.isAbove(segment.byteLength, 0);
    } finally {
      muxer.free();
    }
  }

  const durationBatch = new WebCodecsPendingBatch();
  const durationMuxer = createMuxer();
  try {
    addVideoWithDuration(durationBatch, videoEntry, 4_294_967_295);
    const inputs = durationBatch.buildSegmentInputs();
    const segment = durationMuxer.createMediaSegment(inputs.samplesJson, inputs.data);
    assert.isAbove(segment.byteLength, 0);
  } finally {
    durationMuxer.free();
  }
});
