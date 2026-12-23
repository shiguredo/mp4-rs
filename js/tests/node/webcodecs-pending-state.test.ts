import { assert, test } from "vitest";
import type { MuxSample, SampleEntry } from "../../dist/mp4_wasm.js";
import { Fmp4SegmentMuxer, webCodecsSampleEntry } from "../../dist/node.js";
import { WebCodecsPendingBatch } from "../../dist/webcodecs-pending.js";

// H.264 Baseline の avcC ペイロード。SPS / PPS を 1 個ずつ含む。
// oxfmt の小文字化と oxlint の number-literal-case の衝突を避けるため 10 進数で書く。
const AVC_DESCRIPTION = [
  1, 66, 224, 30, 255, 225, 0, 4, 103, 66, 224, 30, 1, 0, 4, 104, 206, 60, 128,
];

function createVideoEntry(): SampleEntry {
  return JSON.parse(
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
}

function addVideoSample(batch: WebCodecsPendingBatch, sampleEntry: SampleEntry, duration = 3000) {
  return batch.addSample({
    trackKind: "video",
    sampleEntry,
    keyframe: true,
    duration,
    compositionTimeOffset: null,
    data: new Uint8Array([0]),
  });
}

function addVideoSampleWithOffset(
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

function sampleEntryPresence(samplesJson: string): boolean[] {
  return (JSON.parse(samplesJson) as MuxSample[]).map((sample) =>
    Object.hasOwn(sample, "sample_entry"),
  );
}

test("addSample は duration を四捨五入し、duration と compositionTimeOffset の範囲外を拒否する", () => {
  const videoEntry = createVideoEntry();
  const batch = new WebCodecsPendingBatch();
  // 丸めた duration を返し、JSON にもその値を書く
  assert.equal(addVideoSample(batch, videoEntry, 3000.5), 3001);
  const inputs = batch.buildSegmentInputs();
  assert.equal((JSON.parse(inputs.samplesJson) as MuxSample[])[0]?.duration, 3001);

  // JS 側の範囲検査で拒否したサンプルは、保留バッチの状態を進めない
  const invalidBatch = new WebCodecsPendingBatch();
  assert.throws(() => {
    addVideoSample(invalidBatch, videoEntry, 4_294_967_296);
  }, /sample duration must round to at most 4294967295, got 4294967296$/);
  assert.throws(() => {
    addVideoSample(invalidBatch, videoEntry, Number.NaN);
  }, /sample duration must be a positive finite number, got NaN$/);
  assert.throws(() => {
    addVideoSampleWithOffset(invalidBatch, videoEntry, 4_294_967_296);
  }, /compositionTimeOffset must be between -2147483648 and 4294967295, got 4294967296$/);
  assert.throws(() => {
    addVideoSampleWithOffset(invalidBatch, videoEntry, -2_147_483_649);
  }, /compositionTimeOffset must be between -2147483648 and 4294967295, got -2147483649$/);
  assert.throws(
    () => {
      invalidBatch.buildSegmentInputs();
    },
    /no samples have been added/,
    undefined,
    "範囲外のサンプルが保留バッチに残っていない",
  );

  // 受理する側の境界値では、丸めた duration と offset がそのまま JSON に反映される
  const boundaryBatch = new WebCodecsPendingBatch();
  assert.equal(addVideoSample(boundaryBatch, videoEntry, 0.5), 1);
  assert.equal(addVideoSample(boundaryBatch, videoEntry, 4_294_967_295.4), 4_294_967_295);
  const boundarySamples = JSON.parse(boundaryBatch.buildSegmentInputs().samplesJson) as MuxSample[];
  assert.equal(boundarySamples[0]?.duration, 1);
  assert.equal(boundarySamples[1]?.duration, 4_294_967_295);
  assert.throws(() => {
    addVideoSample(boundaryBatch, videoEntry, 4_294_967_295.5);
  }, /sample duration must round to at most 4294967295, got 4294967295.5$/);
  const negativeOffsetBatch = new WebCodecsPendingBatch();
  addVideoSampleWithOffset(negativeOffsetBatch, videoEntry, -2_147_483_648);
  const negativeOffsetSamples = JSON.parse(
    negativeOffsetBatch.buildSegmentInputs().samplesJson,
  ) as MuxSample[];
  assert.equal(negativeOffsetSamples[0]?.composition_time_offset, -2_147_483_648);
  const positiveOffsetBatch = new WebCodecsPendingBatch();
  addVideoSampleWithOffset(positiveOffsetBatch, videoEntry, 4_294_967_295);
  const positiveOffsetSamples = JSON.parse(
    positiveOffsetBatch.buildSegmentInputs().samplesJson,
  ) as MuxSample[];
  assert.equal(positiveOffsetSamples[0]?.composition_time_offset, 4_294_967_295);
});

test("clear は保留状態を解除するが送信済みの状態は維持する", () => {
  const videoEntry = createVideoEntry();
  const batch = new WebCodecsPendingBatch();
  const muxer = Fmp4SegmentMuxer.withOptions(JSON.stringify({ creationTimestampSecs: 0 }));
  try {
    addVideoSample(batch, videoEntry);
    batch.clear();
    assert.throws(() => {
      batch.buildSegmentInputs();
    }, /no samples have been added/);

    // 保留状態が解除されているため、次の追加では sample_entry を再び含める
    addVideoSample(batch, videoEntry);
    const first = batch.buildSegmentInputs();
    assert.deepEqual(sampleEntryPresence(first.samplesJson), [true]);
    const segment = muxer.createMediaSegment(first.samplesJson, first.data);
    assert.isAbove(segment.byteLength, 0);
    batch.commit();

    // 送信済みの状態は clear で解除されないため、次の追加では sample_entry を省略する
    addVideoSample(batch, videoEntry);
    batch.clear();
    addVideoSample(batch, videoEntry);
    const afterClear = batch.buildSegmentInputs();
    assert.deepEqual(sampleEntryPresence(afterClear.samplesJson), [false]);
  } finally {
    muxer.free();
  }
});

test("失敗後にサンプルを追加してから再試行しても sample_entry は重複しない", () => {
  const videoEntry = createVideoEntry();
  const batch = new WebCodecsPendingBatch();
  const muxer = Fmp4SegmentMuxer.withOptions(JSON.stringify({ creationTimestampSecs: 0 }));
  try {
    const duration = 2_147_483_648;
    addVideoSample(batch, videoEntry, duration);
    addVideoSample(batch, videoEntry, duration);
    const inputs = batch.buildSegmentInputs();
    assert.throws(() => {
      muxer.createMediaSegmentWithSidx(inputs.samplesJson, inputs.data);
    }, /subsegment_duration overflow/);

    // 失敗後も pending が残るため、追加したサンプルには sample_entry を含めない
    addVideoSample(batch, videoEntry, 3000);
    const retry = batch.buildSegmentInputs();
    assert.deepEqual(sampleEntryPresence(retry.samplesJson), [true, false, false]);
    const segment = muxer.createMediaSegment(retry.samplesJson, retry.data);
    assert.isAbove(segment.byteLength, 0);
    batch.commit();

    addVideoSample(batch, videoEntry, 3000);
    assert.deepEqual(sampleEntryPresence(batch.buildSegmentInputs().samplesJson), [false]);
  } finally {
    muxer.free();
  }
});

test("createMediaSegmentWithSidx の成功後に commit すると次のバッチで sample_entry を省略する", () => {
  const videoEntry = createVideoEntry();
  const batch = new WebCodecsPendingBatch();
  const muxer = Fmp4SegmentMuxer.withOptions(JSON.stringify({ creationTimestampSecs: 0 }));
  try {
    addVideoSample(batch, videoEntry);
    const inputs = batch.buildSegmentInputs();
    const segment = muxer.createMediaSegmentWithSidx(inputs.samplesJson, inputs.data);
    assert.isAbove(segment.byteLength, 0);
    batch.commit();

    addVideoSample(batch, videoEntry);
    assert.deepEqual(sampleEntryPresence(batch.buildSegmentInputs().samplesJson), [false]);
  } finally {
    muxer.free();
  }
});
