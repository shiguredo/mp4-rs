import { assert, test } from "vitest";
import type { MuxSample, SampleEntry } from "../../dist/mp4_wasm.js";
import { Fmp4SegmentMuxer, webCodecsSampleEntry } from "../../dist/node.js";
import { WebCodecsPendingBatch } from "../../dist/webcodecs-pending.js";

// H.264 Baseline の avcC ペイロード。
// WebCodecs の VideoEncoderConfig.description と同じ形式で、SPS / PPS を 1 個ずつ含む。
// 16 進数のリテラルは oxfmt が小文字化し、oxlint の number-literal-case と
// 衝突するため、avcC / OpusHead のバイト列は 10 進数で記述する。
const AVC_DESCRIPTION = [
  1, 66, 224, 30, 255, 225, 0, 4, 103, 66, 224, 30, 1, 0, 4, 104, 206, 60, 128,
];
// Opus の Identification Header (OpusHead)。48 kHz、ステレオ、pre-skip 312。
const OPUS_HEAD = [79, 112, 117, 115, 72, 101, 97, 100, 1, 2, 56, 1, 128, 187, 0, 0, 0, 0, 0];

/** WebCodecs の設定 JSON から実際の Wasm でサンプルエントリーを作る */
function createSampleEntry(config: Record<string, unknown>): SampleEntry {
  return JSON.parse(webCodecsSampleEntry(JSON.stringify(config))) as SampleEntry;
}

function createVideoSampleEntry(): SampleEntry {
  return createSampleEntry({
    kind: "video",
    codec: "avc1.42E01E",
    width: 640,
    height: 480,
    description: AVC_DESCRIPTION,
  });
}

function createAudioSampleEntry(): SampleEntry {
  return createSampleEntry({
    kind: "audio",
    codec: "opus",
    sampleRate: 48000,
    channelCount: 2,
    description: OPUS_HEAD,
  });
}

/** 実際に muxer へ渡す JSON に sample_entry キーがあるかを、サンプル順に返す */
function sampleEntryPresence(samplesJson: string): boolean[] {
  const samples = JSON.parse(samplesJson) as MuxSample[];
  return samples.map((sample) => Object.hasOwn(sample, "sample_entry"));
}

/** 保留バッチの入力を実際の muxer で処理し、成功時だけ状態を更新する */
function muxAndCommit(batch: WebCodecsPendingBatch, muxer: Fmp4SegmentMuxer) {
  const inputs = batch.buildSegmentInputs();
  const segment = muxer.createMediaSegment(inputs.samplesJson, inputs.data);
  batch.commit();
  return { ...inputs, segment };
}

function addVideoSample(batch: WebCodecsPendingBatch, sampleEntry: SampleEntry) {
  return batch.addSample({
    trackKind: "video",
    sampleEntry,
    keyframe: true,
    duration: 3000,
    compositionTimeOffset: null,
    data: new Uint8Array(4),
  });
}

function addAudioSample(batch: WebCodecsPendingBatch, sampleEntry: SampleEntry) {
  return batch.addSample({
    trackKind: "audio",
    sampleEntry,
    keyframe: true,
    duration: 20000,
    compositionTimeOffset: null,
    data: new Uint8Array(3),
  });
}

test("WebCodecsPendingBatch はトラックごとの初回だけ sample_entry を含め、生成用の入力が保留バッファを共有する", () => {
  const videoEntry = createVideoSampleEntry();
  const audioEntry = createAudioSampleEntry();
  const batch = new WebCodecsPendingBatch();
  const muxer = Fmp4SegmentMuxer.withOptions(JSON.stringify({ creationTimestampSecs: 0 }));
  try {
    // 初回は映像のみを追加し、映像の最初の 1 件だけに sample_entry を含める
    addVideoSample(batch, videoEntry);
    addVideoSample(batch, videoEntry);
    // 生成用の入力は保留バッファの同じ範囲を共有し、呼び出しごとにコピーしない
    const firstInputs = batch.buildSegmentInputs();
    const repeatedInputs = batch.buildSegmentInputs();
    assert.strictEqual(
      firstInputs.data.buffer,
      repeatedInputs.data.buffer,
      "生成用の入力が同じ保留バッファを共有する",
    );
    assert.deepEqual([...firstInputs.data], [...repeatedInputs.data]);
    const first = muxAndCommit(batch, muxer);
    assert.isAbove(first.segment.byteLength, 0);
    assert.deepEqual(sampleEntryPresence(first.samplesJson), [true, false]);
    const firstSamples = JSON.parse(first.samplesJson) as MuxSample[];
    assert.deepEqual(firstSamples[0]?.sample_entry, videoEntry);

    // 次回は映像と音声が混在するバッチにし、音声の初出の 1 件だけに sample_entry を含める
    addVideoSample(batch, videoEntry);
    addAudioSample(batch, audioEntry);
    addAudioSample(batch, audioEntry);
    addVideoSample(batch, videoEntry);
    const second = muxAndCommit(batch, muxer);
    assert.isAbove(second.segment.byteLength, 0);
    assert.deepEqual(sampleEntryPresence(second.samplesJson), [false, true, false, false]);

    // その次のバッチでは両トラックとも送信済みなので sample_entry を含めない
    addAudioSample(batch, audioEntry);
    addVideoSample(batch, videoEntry);
    const third = muxAndCommit(batch, muxer);
    assert.isAbove(third.segment.byteLength, 0);
    assert.deepEqual(sampleEntryPresence(third.samplesJson), [false, false]);
  } finally {
    muxer.free();
  }
});

test("WebCodecsPendingBatch は拒否したサンプルで送信状態を進めない", () => {
  const videoEntry = createVideoSampleEntry();
  const batch = new WebCodecsPendingBatch();
  const muxer = Fmp4SegmentMuxer.withOptions(JSON.stringify({ creationTimestampSecs: 0 }));
  try {
    // 最初の不正なサンプルは拒否され、保留状態も sample_entry の送信状態も進めない
    assert.throws(() => {
      batch.addSample({
        trackKind: "video",
        sampleEntry: videoEntry,
        keyframe: true,
        duration: 0,
        compositionTimeOffset: null,
        data: new Uint8Array([0]),
      });
    }, /sample duration must be a positive finite number, got 0$/);
    assert.throws(() => {
      batch.addSample({
        trackKind: "video",
        sampleEntry: videoEntry,
        keyframe: true,
        duration: 0.4,
        compositionTimeOffset: null,
        data: new Uint8Array([0]),
      });
    }, /sample duration must round to a positive integer, got 0.4$/);
    assert.throws(
      () => {
        batch.buildSegmentInputs();
      },
      /no samples have been added/,
      undefined,
      "拒否したサンプルが保留バッチに残っていない",
    );

    addVideoSample(batch, videoEntry);
    // 保留中に不正なサンプルを追加しても、既存のサンプルと保留状態は変わらない
    assert.throws(() => {
      batch.addSample({
        trackKind: "video",
        sampleEntry: videoEntry,
        keyframe: true,
        duration: 3000,
        compositionTimeOffset: null,
        data: new Uint8Array(),
      });
    }, /sample data must not be empty, got 0 bytes$/);
    assert.equal(sampleEntryPresence(batch.buildSegmentInputs().samplesJson).length, 1);
    const first = muxAndCommit(batch, muxer);
    assert.deepEqual(sampleEntryPresence(first.samplesJson), [true]);

    // 成功後は次のバッチで sample_entry を省略する
    addVideoSample(batch, videoEntry);
    const second = muxAndCommit(batch, muxer);
    assert.deepEqual(sampleEntryPresence(second.samplesJson), [false]);
  } finally {
    muxer.free();
  }
});

test("5 件のサンプル JSON が 2,000,952 バイトになり、メディアセグメントを生成できる", () => {
  // description は [129, 0, 12, 0] に 0 を 1,000,000 バイト続けた AV1 の試験用入力である。
  // 再生可能な AV1 データを想定せず、sample_entry をサンプルごとに含めると
  // samplesJson が 8 MiB 上限を超える入力を再現する。
  const description = Array.from({ length: 1_000_004 }, () => 0);
  description[0] = 129;
  description[1] = 0;
  description[2] = 12;
  description[3] = 0;
  const entryJson = webCodecsSampleEntry(
    JSON.stringify({
      kind: "video",
      codec: "av01.0.01M.08",
      width: 640,
      height: 360,
      description,
    }),
  );
  assert.equal(
    new TextEncoder().encode(entryJson).byteLength,
    2_000_345,
    "サンプルエントリー JSON のバイト数",
  );
  const entry = JSON.parse(entryJson) as SampleEntry;

  const batch = new WebCodecsPendingBatch();
  const muxer = Fmp4SegmentMuxer.withOptions(JSON.stringify({ creationTimestampSecs: 0 }));
  try {
    for (let index = 0; index < 5; index += 1) {
      batch.addSample({
        trackKind: "video",
        sampleEntry: entry,
        keyframe: false,
        duration: 1,
        compositionTimeOffset: null,
        data: new Uint8Array([0]),
      });
    }
    const inputs = batch.buildSegmentInputs();
    // 5 件のサンプルのうち初回の 1 件だけに sample_entry を含めると、旧実装の
    // 10,002,396 バイトから、sample_entry のキーと区切り文字を含む 4 件分の
    // 8,001,444 バイトが減り、8 MiB 未満になる
    assert.equal(
      new TextEncoder().encode(inputs.samplesJson).byteLength,
      2_000_952,
      "samplesJson のバイト数",
    );
    assert.deepEqual(sampleEntryPresence(inputs.samplesJson), [true, false, false, false, false]);
    const segment = muxer.createMediaSegment(inputs.samplesJson, inputs.data);
    assert.isAbove(segment.byteLength, 0);
    batch.commit();
  } finally {
    muxer.free();
  }
});

test("生成に失敗したバッチは送信済みにせず、同じ JSON で再試行できる", () => {
  const videoEntry = createVideoSampleEntry();
  const batch = new WebCodecsPendingBatch();
  const muxer = Fmp4SegmentMuxer.withOptions(JSON.stringify({ creationTimestampSecs: 0 }));
  try {
    // 各サンプルの duration を 2,147,483,648 にすると、合計が u32::MAX を超えて
    // sidx の subsegment_duration の生成に失敗する。表示時刻オフセットは指定しない。
    const duration = 2_147_483_648;
    batch.addSample({
      trackKind: "video",
      sampleEntry: videoEntry,
      keyframe: true,
      duration,
      compositionTimeOffset: null,
      data: new Uint8Array([0]),
    });
    batch.addSample({
      trackKind: "video",
      sampleEntry: videoEntry,
      keyframe: false,
      duration,
      compositionTimeOffset: null,
      data: new Uint8Array([1]),
    });
    const inputs = batch.buildSegmentInputs();
    assert.deepEqual(sampleEntryPresence(inputs.samplesJson), [true, false]);

    // sidx の生成に失敗しても送信済みにせず、保留サンプルを残す
    assert.throws(() => {
      muxer.createMediaSegmentWithSidx(inputs.samplesJson, inputs.data);
    }, /subsegment_duration overflow/);

    // 同じ JSON を再試行し、sidx なしのメディアセグメント生成に成功させる
    const retryInputs = batch.buildSegmentInputs();
    assert.equal(retryInputs.samplesJson, inputs.samplesJson, "再試行の JSON が同じ");
    assert.deepEqual([...retryInputs.data], [...inputs.data], "再試行のサンプルデータが同じ");
    const segment = muxer.createMediaSegment(retryInputs.samplesJson, retryInputs.data);
    assert.isAbove(segment.byteLength, 0);
    batch.commit();

    // 成功後は次のバッチで sample_entry を省略する
    addVideoSample(batch, videoEntry);
    const after = batch.buildSegmentInputs();
    assert.deepEqual(sampleEntryPresence(after.samplesJson), [false]);
  } finally {
    muxer.free();
  }
});
