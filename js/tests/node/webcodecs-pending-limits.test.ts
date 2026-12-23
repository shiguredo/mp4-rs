import { assert, test } from "vitest";
import type { SampleEntry } from "../../dist/mp4_wasm.js";
import { Fmp4SegmentMuxer, webCodecsSampleEntry } from "../../dist/node.js";
import { WebCodecsPendingBatch } from "../../dist/webcodecs-pending.js";

// H.264 Baseline の avcC ペイロード。SPS / PPS を 1 個ずつ含む。
// oxfmt の小文字化と oxlint の number-literal-case の衝突を避けるため 10 進数で書く。
const AVC_DESCRIPTION = [
  1, 66, 224, 30, 255, 225, 0, 4, 103, 66, 224, 30, 1, 0, 4, 104, 206, 60, 128,
];
// 1 メディアセグメントの上限
const MAX_SAMPLE_COUNT = 32_768;
const MAX_PAYLOAD_BYTES = 32 * 1024 * 1024;
const MAX_SAMPLES_JSON_BYTES = 8 * 1024 * 1024;
const AVC_ENTRY = JSON.parse(
  webCodecsSampleEntry(
    JSON.stringify({
      kind: "video",
      codec: "avc1.42E01E",
      width: 640,
      height: 480,
      description: AVC_DESCRIPTION,
    }),
  ),
) as SampleEntry;
const ONE_BYTE = new Uint8Array([0]);
const UTF8_ENCODER = new TextEncoder();

function createMuxer() {
  return Fmp4SegmentMuxer.withOptions(JSON.stringify({ creationTimestampSecs: 0 }));
}

function addOneByteSample(
  batch: WebCodecsPendingBatch,
  sampleEntry: SampleEntry,
  keyframe = false,
) {
  return batch.addSample({
    trackKind: "video",
    sampleEntry,
    keyframe,
    duration: 1,
    compositionTimeOffset: null,
    data: ONE_BYTE,
  });
}

/**
 * 8 MiB のサンプル JSON 上限をちょうど試せる AV1 のサンプルエントリーを作る。
 *
 * `description` は [129, 0, 12, 0] に 0 を続けた AV1 の試験用入力である。
 * 4,194,068 バイトのとき 1 件の samplesJson は 8,388,608 バイトになる。
 * `extraDigit` を真にすると configObus の 1 要素が 2 桁になり、JSON が 1 バイト増える。
 */
function createLargeAv1Entry(extraDigit: boolean): SampleEntry {
  const description = Array.from({ length: 4_194_068 }, () => 0);
  description[0] = 129;
  description[2] = 12;
  if (extraDigit) {
    description[4] = 10;
  }
  return JSON.parse(
    webCodecsSampleEntry(
      JSON.stringify({
        kind: "video",
        codec: "av01.0.01M.08",
        width: 640,
        height: 360,
        description,
      }),
    ),
  ) as SampleEntry;
}

test("サンプル数は 32,768 件ちょうどを受理し、1 件超過を拒否する", () => {
  const batch = new WebCodecsPendingBatch();
  for (let index = 0; index < MAX_SAMPLE_COUNT; index += 1) {
    addOneByteSample(batch, AVC_ENTRY, index === 0);
  }
  const inputs = batch.buildSegmentInputs();
  assert.lengthOf(JSON.parse(inputs.samplesJson) as unknown[], MAX_SAMPLE_COUNT);
  assert.throws(() => {
    batch.assertCanAddChunk(1);
  }, /sample count exceeds limit: at most 32768 samples per media segment, got 32769/);
  assert.throws(() => {
    addOneByteSample(batch, AVC_ENTRY);
  }, /sample count exceeds limit: at most 32768 samples per media segment, got 32769/);
  assert.lengthOf(
    JSON.parse(batch.buildSegmentInputs().samplesJson) as unknown[],
    MAX_SAMPLE_COUNT,
  );
  assert.lengthOf(batch.buildSegmentInputs().data, MAX_SAMPLE_COUNT);

  // 上限ちょうどの保留内容を実際の muxer で生成できる
  const muxer = createMuxer();
  try {
    const segment = muxer.createMediaSegment(inputs.samplesJson, inputs.data);
    assert.isAbove(segment.byteLength, 0);
  } finally {
    muxer.free();
  }
});

test("ペイロードは 32 MiB ちょうどを受理し、1 バイト超過を拒否する", () => {
  const batch = new WebCodecsPendingBatch();
  const oneMiB = new Uint8Array(1024 * 1024).fill(171);
  for (let index = 0; index < 32; index += 1) {
    batch.addSample({
      trackKind: "video",
      sampleEntry: AVC_ENTRY,
      keyframe: index === 0,
      duration: 1,
      compositionTimeOffset: null,
      data: oneMiB,
    });
  }
  const inputs = batch.buildSegmentInputs();
  assert.lengthOf(inputs.data, MAX_PAYLOAD_BYTES);
  assert.throws(() => {
    batch.assertCanAddChunk(1);
  }, /sample payload exceeds limit: at most 33554432 bytes per media segment, got 33554433/);
  assert.throws(() => {
    addOneByteSample(batch, AVC_ENTRY);
  }, /sample payload exceeds limit: at most 33554432 bytes per media segment, got 33554433/);
  const retryInputs = batch.buildSegmentInputs();
  assert.strictEqual(retryInputs.data.buffer, inputs.data.buffer);
  assert.lengthOf(retryInputs.data, MAX_PAYLOAD_BYTES);

  const muxer = createMuxer();
  try {
    const segment = muxer.createMediaSegment(inputs.samplesJson, inputs.data);
    assert.isAbove(segment.byteLength, 0);
  } finally {
    muxer.free();
  }
});

test("サンプル JSON は 8 MiB ちょうどを受理し、1 バイト超過を拒否する", () => {
  const exactEntry = createLargeAv1Entry(false);
  const batch = new WebCodecsPendingBatch();
  addOneByteSample(batch, exactEntry);
  const inputs = batch.buildSegmentInputs();
  assert.equal(UTF8_ENCODER.encode(inputs.samplesJson).byteLength, MAX_SAMPLES_JSON_BYTES);

  // 同一バッチへの 2 件目は上限を超えるため拒否し、1 件目の状態を残す
  assert.throws(() => {
    addOneByteSample(batch, exactEntry);
  }, /samples JSON exceeds limit: at most 8388608 bytes per media segment, got 8388726/);
  const retained = batch.buildSegmentInputs();
  assert.equal(UTF8_ENCODER.encode(retained.samplesJson).byteLength, MAX_SAMPLES_JSON_BYTES);
  assert.lengthOf(JSON.parse(retained.samplesJson) as unknown[], 1);
  assert.lengthOf(retained.data, 1);
  assert.equal(retained.data[0], 0);

  // clear でサンプル JSON 長カウンターがリセットされ、同じ 8 MiB の入力を再び受理する
  batch.clear();
  addOneByteSample(batch, exactEntry);
  assert.equal(
    UTF8_ENCODER.encode(batch.buildSegmentInputs().samplesJson).byteLength,
    MAX_SAMPLES_JSON_BYTES,
  );

  // commit 後もサンプル JSON 長カウンターがリセットされ、次のバッチを受理する
  const committedInputs = batch.buildSegmentInputs();
  const muxer = createMuxer();
  try {
    const segment = muxer.createMediaSegment(committedInputs.samplesJson, committedInputs.data);
    assert.isAbove(segment.byteLength, 0);
    batch.commit();
  } finally {
    muxer.free();
  }
  addOneByteSample(batch, exactEntry);
  const afterCommit = batch.buildSegmentInputs();
  assert.lengthOf(afterCommit.data, 1);
  assert.isBelow(UTF8_ENCODER.encode(afterCommit.samplesJson).byteLength, MAX_SAMPLES_JSON_BYTES);

  // 非 ASCII の compressorname を含むと、UTF-16 の文字数では上限未満でも UTF-8 では超える
  const exactConfigObus = exactEntry["configObus"] as number[];
  const utf8Entry = {
    ...exactEntry,
    configObus: exactConfigObus.slice(0, -1),
    compressorname: "あ",
  };
  const utf8Batch = new WebCodecsPendingBatch();
  assert.throws(() => {
    addOneByteSample(utf8Batch, utf8Entry);
  }, /samples JSON exceeds limit: at most 8388608 bytes per media segment, got 8388609/);
  assert.throws(() => {
    utf8Batch.buildSegmentInputs();
  }, /no samples have been added/);

  const overEntry = createLargeAv1Entry(true);
  const overBatch = new WebCodecsPendingBatch();
  assert.throws(() => {
    addOneByteSample(overBatch, overEntry);
  }, /samples JSON exceeds limit: at most 8388608 bytes per media segment, got 8388609/);
  assert.throws(() => {
    overBatch.buildSegmentInputs();
  }, /no samples have been added/);
}, 20_000);

test("commit と clear は保留バッファへの参照と各カウンターをリセットする", () => {
  const batch = new WebCodecsPendingBatch();
  const muxer = createMuxer();
  try {
    addOneByteSample(batch, AVC_ENTRY, true);
    const beforeCommit = batch.buildSegmentInputs();
    const oldBuffer = beforeCommit.data.buffer;
    const segment = muxer.createMediaSegment(beforeCommit.samplesJson, beforeCommit.data);
    assert.isAbove(segment.byteLength, 0);
    batch.commit();

    // 成功後は新しいバッファを確保し、カウンターも新しいバッチの内容だけになる
    addOneByteSample(batch, AVC_ENTRY);
    const afterCommit = batch.buildSegmentInputs();
    assert.notStrictEqual(afterCommit.data.buffer, oldBuffer);
    assert.lengthOf(afterCommit.data, 1);
    assert.lengthOf(JSON.parse(afterCommit.samplesJson) as unknown[], 1);
    const committedBuffer = afterCommit.data.buffer;

    batch.clear();
    addOneByteSample(batch, AVC_ENTRY);
    const afterClear = batch.buildSegmentInputs();
    assert.notStrictEqual(afterClear.data.buffer, committedBuffer);
    assert.lengthOf(afterClear.data, 1);
    assert.lengthOf(JSON.parse(afterClear.samplesJson) as unknown[], 1);
  } finally {
    muxer.free();
  }
});

test("バッファの倍増はペイロード上限で打ち切る", () => {
  const batch = new WebCodecsPendingBatch();
  const first = new Uint8Array(20 * 1024 * 1024).fill(1);
  const second = new Uint8Array(12 * 1024 * 1024).fill(2);
  batch.addSample({
    trackKind: "video",
    sampleEntry: AVC_ENTRY,
    keyframe: true,
    duration: 1,
    compositionTimeOffset: null,
    data: first,
  });
  batch.addSample({
    trackKind: "video",
    sampleEntry: AVC_ENTRY,
    keyframe: false,
    duration: 1,
    compositionTimeOffset: null,
    data: second,
  });
  const inputs = batch.buildSegmentInputs();
  assert.lengthOf(inputs.data, MAX_PAYLOAD_BYTES);
  assert.strictEqual(inputs.data.buffer.byteLength, MAX_PAYLOAD_BYTES);
  assert.equal(inputs.data[0], 1);
  assert.equal(inputs.data[20 * 1024 * 1024 - 1], 1);
  assert.equal(inputs.data[20 * 1024 * 1024], 2);
  assert.equal(inputs.data[MAX_PAYLOAD_BYTES - 1], 2);
});
