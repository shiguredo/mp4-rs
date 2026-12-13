import { assert, test } from "vitest";
import init, { Fmp4SegmentDemuxer } from "../../dist/mp4_wasm.js";
import type { Sample, TrackInfo } from "../../dist/mp4_wasm.js";
import { WebCodecsFmp4Muxer } from "../../dist/webcodecs.js";

// 実ブラウザーの WebCodecs エンコーダーが出力したチャンクを、公開 API の
// WebCodecsFmp4Muxer で fMP4 にして Fmp4SegmentDemuxer で読み戻す往復を検証する。
// UI を使わないブラウザー API テストであり、E2E テストではない。実エンコーダーの出力は
// 環境依存のため、入力したフレームの枚数とタイムスタンプを基に検証する。

const WIDTH = 64;
const HEIGHT = 48;
const FRAME_RATE = 25;
const BITRATE = 100_000;
const FRAME_DURATION = 40_000;
// 先頭 timestamp を 0 以外にして、先頭サンプルが時刻原点へ正規化されることを見る。
const TIMESTAMP_ORIGIN = 1_000_000;
const AV1_CODEC = "av01.0.01M.08";
const VP9_CODEC = "vp09.00.10.08";

// Chromium のソフトウェアエンコーダーを確実に使う。
function createEncoderConfig(codec: string): VideoEncoderConfig {
  return {
    codec,
    width: WIDTH,
    height: HEIGHT,
    framerate: FRAME_RATE,
    bitrate: BITRATE,
    hardwareAcceleration: "prefer-software",
    latencyMode: "realtime",
  };
}

// I420 (4:2:0) のフレームを作る。輝度だけフレームごとに変え、差分フレームを作らせる。
function createI420Frame(index: number): VideoFrame {
  const data = new Uint8Array((WIDTH * HEIGHT * 3) / 2);
  data.fill((index + 1) * 4, 0, WIDTH * HEIGHT);
  data.fill(128, WIDTH * HEIGHT);
  return new VideoFrame(data, {
    format: "I420",
    codedWidth: WIDTH,
    codedHeight: HEIGHT,
    timestamp: TIMESTAMP_ORIGIN + index * FRAME_DURATION,
    duration: FRAME_DURATION,
    // Chromium の VP9 エンコーダーはこの色情報を decoderConfig に反映する。
    colorSpace: {
      primaries: "smpte170m",
      transfer: "smpte170m",
      matrix: "smpte170m",
      fullRange: true,
    },
  });
}

interface EncodedFrame {
  chunk: EncodedVideoChunk;
  metadata: EncodedVideoChunkMetadata | undefined;
}

// 実エンコーダーで指定枚数のフレームをエンコードし、出力チャンクを返す。
async function encodeVideoFrames(codec: string, keyframeFlags: boolean[]): Promise<EncodedFrame[]> {
  const config = createEncoderConfig(codec);
  // コーデックが使えない環境では往復を検証できないため、skip で隠さず失敗させる。
  const support = await VideoEncoder.isConfigSupported(config);
  assert.isTrue(support.supported, `${codec} をエンコードできない環境である`);
  const encodedFrames: EncodedFrame[] = [];
  let encoderError: DOMException | null = null;
  const encoder = new VideoEncoder({
    output: (chunk, metadata) => {
      encodedFrames.push({ chunk, metadata });
    },
    error: (error) => {
      encoderError = error;
    },
  });
  encoder.configure(config);
  try {
    for (const [index, keyFrame] of keyframeFlags.entries()) {
      const frame = createI420Frame(index);
      try {
        encoder.encode(frame, { keyFrame });
      } finally {
        // encode() が例外を投げても VideoFrame を確実に解放する。
        frame.close();
      }
    }
    // flush が完了するまでに、キューにあるフレームの出力がすべて揃う。
    await encoder.flush();
  } finally {
    // flush() が失敗してもエンコーダーを確実に解放する。
    encoder.close();
  }
  assert.isNull(encoderError, `エンコーダーがエラーを返した: ${String(encoderError)}`);
  assert.lengthOf(encodedFrames, keyframeFlags.length, "出力チャンク数がフレーム数と一致しない");
  return encodedFrames;
}

// チャンクのデータは copyTo() でコピーしないと取り出せない。
function chunkBytes(chunk: EncodedVideoChunk): Uint8Array {
  const bytes = new Uint8Array(chunk.byteLength);
  chunk.copyTo(bytes);
  return bytes;
}

function requireAt<ItemType>(values: ItemType[], index: number): ItemType {
  const item = values[index];
  assert.isDefined(item, `インデックス ${index} に要素がない`);
  return item;
}

// メディアセグメント内のサンプルペイロードを、data_offset / data_size から取り出す。
function sampleData(mediaSegment: Uint8Array, sample: Sample): Uint8Array {
  return mediaSegment.subarray(sample.data_offset, sample.data_offset + sample.data_size);
}

// サンプルの時刻・長さ・キーフレーム・composition offset を 1 行ずつにまとめる。
function sampleSummaries(samples: Sample[]) {
  return samples.map((sample) => [
    sample.timestamp,
    sample.duration,
    sample.keyframe,
    sample.composition_time_offset,
  ]);
}

// 最初のキーフレームだけのセグメントと残りフレームのセグメントに分けて mux し、読み戻す。
async function encodeMuxAndDemux(codec: string, keyframeFlags: boolean[]) {
  await init();
  const encodedFrames = await encodeVideoFrames(codec, keyframeFlags);
  const payloads = encodedFrames.map((encodedFrame) => chunkBytes(encodedFrame.chunk));
  const firstFrame = requireAt(encodedFrames, 0);
  const decoderConfig = firstFrame.metadata?.decoderConfig;
  assert.isDefined(decoderConfig, `${codec} の先頭フレームに decoderConfig がない`);
  const muxer = new WebCodecsFmp4Muxer({ video: { codec, width: WIDTH, height: HEIGHT } });
  const demuxer = new Fmp4SegmentDemuxer();
  try {
    // 最初のキーフレームと decoderConfig を渡してサンプルエントリーを作らせる。
    muxer.addVideoChunk(firstFrame.chunk, { decoderConfig });
    const firstSegment = muxer.createMediaSegment();
    for (const encodedFrame of encodedFrames.slice(1)) {
      muxer.addVideoChunk(encodedFrame.chunk);
    }
    const secondSegment = muxer.createMediaSegment();
    demuxer.handleInitSegment(muxer.initSegment());
    const tracks = JSON.parse(demuxer.tracks()) as TrackInfo[];
    const firstSample = requireAt(
      JSON.parse(demuxer.handleMediaSegment(firstSegment)) as Sample[],
      0,
    );
    const secondSamples = JSON.parse(demuxer.handleMediaSegment(secondSegment)) as Sample[];
    assert.isDefined(firstSample.sample_entry, "先頭サンプルにサンプルエントリーがない");
    return {
      encodedFrames,
      payloads,
      decoderConfig,
      tracks,
      firstSample,
      firstSampleEntry: firstSample.sample_entry,
      firstPayload: sampleData(firstSegment, firstSample),
      secondSamples,
      secondPayloads: secondSamples.map((sample) => sampleData(secondSegment, sample)),
    };
  } finally {
    // 途中で失敗しても wasm 側のメモリを確実に解放する。
    demuxer.free();
    muxer.free();
  }
}

test("実エンコーダーの AV1 出力を fMP4 にして読み戻せる", async () => {
  // 先頭のキーフレームの後に差分フレームと 2 番目のキーフレームを置いて継続を確認する。
  const result = await encodeMuxAndDemux(AV1_CODEC, [true, false, false, true]);
  // Chromium の AV1 は description を返さず、最初のキーフレームから av1C を作る。
  assert.isUndefined(result.decoderConfig.description, "AV1 エンコーダーが description を返した");
  assert.lengthOf(result.tracks, 1, "トラック数が 1 でない");
  assert.equal(result.tracks[0]?.kind, "video", "映像トラックでない");

  const entry = result.firstSampleEntry;
  assert.equal(entry.kind, "av01", "サンプルエントリーが av01 でない");
  assert.equal(entry["width"], WIDTH, "サンプルエントリーの幅が一致しない");
  assert.equal(entry["height"], HEIGHT, "サンプルエントリーの高さが一致しない");
  assert.isTrue(
    Array.isArray(entry["configObus"]) && entry["configObus"].length > 0,
    "av1C の configOBUs がないか空である",
  );
  // AV1 Codec ISO Media File Format Binding 2.4 は ctts と composition offsets を禁止する。
  assert.isNull(result.firstSample.composition_time_offset, "AV1 の CTO が null でない");
  assert.equal(result.firstSample.timestamp, 0, "先頭サンプルの DTS が 0 に正規化されていない");
  assert.equal(result.firstSample.keyframe, true, "先頭サンプルがキーフレームでない");
  assert.deepEqual(result.firstPayload, requireAt(result.payloads, 0), "先頭データが一致しない");

  // 2 番目のセグメントは DTS を継続し、composition offset を書かずデータも一致する。
  assert.deepEqual(
    sampleSummaries(result.secondSamples),
    [
      [FRAME_DURATION, FRAME_DURATION, false, null],
      [2 * FRAME_DURATION, FRAME_DURATION, false, null],
      [3 * FRAME_DURATION, FRAME_DURATION, true, null],
    ],
    "2 番目のサンプル情報が一致しない",
  );
  assert.deepEqual(result.secondPayloads, result.payloads.slice(1), "2 番目のデータが一致しない");

  // 実エンコーダーの出力で、初回差分と不正な時刻を拒否し、その後に継続できることを確認する。
  const recoveryMuxer = new WebCodecsFmp4Muxer({
    video: { codec: AV1_CODEC, width: WIDTH, height: HEIGHT },
  });
  try {
    const keyChunk = requireAt(result.encodedFrames, 0).chunk;
    const deltaChunk = requireAt(result.encodedFrames, 1).chunk;
    assert.throws(
      () => {
        recoveryMuxer.addVideoChunk(deltaChunk);
      },
      /AV1 requires a key chunk/,
      "初回の差分チャンクが拒否されない",
    );
    // キーフレームを追加した後、累積 duration と一致しない AV1 の時刻を拒否する。
    recoveryMuxer.addVideoChunk(keyChunk, { decoderConfig: result.decoderConfig });
    const invalidChunk = new EncodedVideoChunk({
      type: "delta",
      timestamp: deltaChunk.timestamp + 1,
      duration: FRAME_DURATION,
      data: requireAt(result.payloads, 1),
    });
    assert.throws(
      () => {
        recoveryMuxer.addVideoChunk(invalidChunk);
      },
      /AV1 chunk timestamp must match/,
      "AV1 の連続時刻制約が検査されていない",
    );
    // 拒否したチャンクの状態を引き継がず、正しい差分チャンクで継続できる。
    recoveryMuxer.addVideoChunk(deltaChunk);
    assert.isAbove(recoveryMuxer.createMediaSegment().byteLength, 0, "拒否後に継続できない");
  } finally {
    recoveryMuxer.free();
  }
});

test("実エンコーダーの VP9 出力を fMP4 にして読み戻せる", async () => {
  // 先頭はキーフレーム、残りは差分フレームにする。
  const result = await encodeMuxAndDemux(VP9_CODEC, [true, false, false]);
  // Chromium の VP9 も description を返さず、色情報は decoderConfig.colorSpace に入る。
  assert.isUndefined(result.decoderConfig.description, "VP9 エンコーダーが description を返した");
  const colorSpace = result.decoderConfig.colorSpace;
  assert.deepEqual(
    [colorSpace?.primaries, colorSpace?.transfer, colorSpace?.matrix, colorSpace?.fullRange],
    ["smpte170m", "smpte170m", "smpte170m", true],
    "VP9 エンコーダーの色情報が一致しない",
  );
  assert.lengthOf(result.tracks, 1, "トラック数が 1 でない");
  assert.equal(result.tracks[0]?.kind, "video", "映像トラックでない");

  const entry = result.firstSampleEntry;
  assert.equal(entry.kind, "vp09", "サンプルエントリーが vp09 でない");
  assert.equal(entry["profile"], 0, "VP9 のプロファイルが 0 でない");
  assert.equal(entry["chromaSubsampling"], 1, "既定の 4:2:0 が保持されていない");
  assert.equal(entry["width"], WIDTH, "サンプルエントリーの幅が一致しない");
  assert.equal(entry["height"], HEIGHT, "サンプルエントリーの高さが一致しない");
  // WebCodecs の colorSpace は ISO の colour_primaries / transfer_characteristics /
  // matrix_coefficients = 6 (SMPTE 170M) に対応する。
  assert.equal(entry["colourPrimaries"], 6, "colourPrimaries が 6 でない");
  assert.equal(entry["transferCharacteristics"], 6, "transferCharacteristics が 6 でない");
  assert.equal(entry["matrixCoefficients"], 6, "matrixCoefficients が 6 でない");
  assert.equal(entry["videoFullRangeFlag"], true, "videoFullRangeFlag が true でない");
  assert.equal(result.firstSample.timestamp, 0, "先頭サンプルの DTS が 0 に正規化されていない");
  assert.equal(result.firstSample.keyframe, true, "先頭サンプルがキーフレームでない");
  assert.deepEqual(result.firstPayload, requireAt(result.payloads, 0), "先頭データが一致しない");

  // 2 番目のセグメントも同じサンプルエントリーを繰り返し使い、データも一致する。
  assert.deepEqual(
    sampleSummaries(result.secondSamples),
    [
      [FRAME_DURATION, FRAME_DURATION, false, 0],
      [2 * FRAME_DURATION, FRAME_DURATION, false, 0],
    ],
    "2 番目のサンプル情報が一致しない",
  );
  assert.deepEqual(result.secondPayloads, result.payloads.slice(1), "2 番目のデータが一致しない");

  // Chromium が矛盾した指定を受理するかどうかに依存せず、実際の 4:2:0 の出力を使う。
  // プロファイル 0 で 4:4:4 を指定しても、誤った vpcC を書き出さない。
  const invalidMuxer = new WebCodecsFmp4Muxer({
    video: { codec: "vp09.00.10.08.03.01.01.01.00", width: WIDTH, height: HEIGHT },
  });
  try {
    const keyChunk = requireAt(result.encodedFrames, 0).chunk;
    assert.throws(
      () => {
        invalidMuxer.addVideoChunk(keyChunk, { decoderConfig: result.decoderConfig });
      },
      /VP9 profile/,
      "プロファイルと矛盾するクロマサブサンプリングが拒否されない",
    );
  } finally {
    invalidMuxer.free();
  }
});
