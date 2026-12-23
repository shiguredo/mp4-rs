import { assert, test } from "vitest";
import type { SampleEntry } from "../../dist/mp4_wasm.js";
import { webCodecsSampleEntry } from "../../dist/node.js";
import { WebCodecsPendingBatch } from "../../dist/webcodecs-pending.js";
import { utf8ByteLength } from "../../dist/webcodecs-pending-utils.js";

// H.264 Baseline の avcC ペイロード。SPS / PPS を 1 個ずつ含む。
// oxfmt の小文字化と oxlint の number-literal-case の衝突を避けるため 10 進数で書く。
const AVC_DESCRIPTION = [
  1, 66, 224, 30, 255, 225, 0, 4, 103, 66, 224, 30, 1, 0, 4, 104, 206, 60, 128,
];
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

test("UTF-8 バイト長は 1 バイトから 4 バイトの文字と孤立サロゲートを正しく数える", () => {
  assert.equal(utf8ByteLength("a"), 1);
  assert.equal(utf8ByteLength("é"), 2);
  assert.equal(utf8ByteLength("あ"), 3);
  assert.equal(utf8ByteLength("😀"), 4);
  // JSON.stringify は孤立サロゲートをエスケープするが、関数の一般契約として 3 バイトに数える
  assert.equal(utf8ByteLength("\uD800"), 3);
  assert.equal(utf8ByteLength("\uD800a"), 4);
  assert.equal(utf8ByteLength("\uDC00"), 3);
  assert.equal(utf8ByteLength("aéあ😀"), 10);
});

test("ペイロードバッファは初回必要長、通常倍増、容量内再利用で拡張を抑える", () => {
  const batch = new WebCodecsPendingBatch();
  const first = new Uint8Array(1024 * 1024).fill(1);
  batch.addSample({
    trackKind: "video",
    sampleEntry: AVC_ENTRY,
    keyframe: true,
    duration: 1,
    compositionTimeOffset: null,
    data: first,
  });
  const initial = batch.buildSegmentInputs();
  // 初回は必要な 1 MiB だけを確保する
  assert.strictEqual(initial.data.buffer.byteLength, 1024 * 1024);
  assert.lengthOf(initial.data, 1024 * 1024);

  // 1 バイト追加で容量が足りなくなると、倍の 2 MiB を確保する
  batch.addSample({
    trackKind: "video",
    sampleEntry: AVC_ENTRY,
    keyframe: false,
    duration: 1,
    compositionTimeOffset: null,
    data: new Uint8Array([2]),
  });
  const doubled = batch.buildSegmentInputs();
  assert.strictEqual(doubled.data.buffer.byteLength, 2 * 1024 * 1024);
  assert.lengthOf(doubled.data, 1024 * 1024 + 1);
  assert.equal(doubled.data[0], 1);
  assert.equal(doubled.data[1024 * 1024 - 1], 1);
  assert.equal(doubled.data[1024 * 1024], 2);

  // さらに 1 バイト追加しても容量 2 MiB に収まるため、同じバッファを使う
  batch.addSample({
    trackKind: "video",
    sampleEntry: AVC_ENTRY,
    keyframe: false,
    duration: 1,
    compositionTimeOffset: null,
    data: new Uint8Array([3]),
  });
  const reused = batch.buildSegmentInputs();
  assert.strictEqual(reused.data.buffer, doubled.data.buffer);
  assert.strictEqual(reused.data.buffer.byteLength, 2 * 1024 * 1024);
  assert.lengthOf(reused.data, 1024 * 1024 + 2);
  assert.equal(reused.data[1024 * 1024], 2);
  assert.equal(reused.data[1024 * 1024 + 1], 3);
});

test("ペイロードバッファは必要長が倍増値より大きい場合も必要長を確保する", () => {
  const batch = new WebCodecsPendingBatch();
  const first = new Uint8Array(1024 * 1024).fill(1);
  const second = new Uint8Array(10 * 1024 * 1024).fill(2);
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
  assert.lengthOf(inputs.data, 11 * 1024 * 1024);
  // 倍増値は 2 MiB だが、必要な 11 MiB が大きいため 11 MiB を確保する
  assert.strictEqual(inputs.data.buffer.byteLength, 11 * 1024 * 1024);
  assert.equal(inputs.data[0], 1);
  assert.equal(inputs.data[1024 * 1024 - 1], 1);
  assert.equal(inputs.data[1024 * 1024], 2);
  assert.equal(inputs.data[11 * 1024 * 1024 - 1], 2);
});
