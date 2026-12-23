import { assert, test } from "vitest";
import init, { Fmp4SegmentDemuxer } from "../../dist/mp4_wasm.js";
import { WebCodecsFmp4Muxer } from "../../dist/webcodecs.js";

// H.264 Baseline の avcC ペイロード。SPS / PPS を 1 個ずつ含む。
// 16 進数のリテラルは oxfmt が小文字化し、oxlint の number-literal-case と
// 衝突するため 10 進数で記述する。
const AVC_DESCRIPTION = new Uint8Array([
  1, 66, 224, 30, 255, 225, 0, 4, 103, 66, 224, 30, 1, 0, 4, 104, 206, 60, 128,
]);

test("WebCodecsFmp4Muxer は createMediaSegmentWithSidx で生成し、次のバッチも生成できる", async () => {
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
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "key",
        timestamp: 0,
        duration: 3000,
        data: new Uint8Array([0, 0, 0, 1]),
      }),
    );
    const sidxSegment = muxer.createMediaSegmentWithSidx();
    assert.isAbove(sidxSegment.byteLength, 0);

    // 成功時に保留状態が解除されているため、次のバッチの最初のサンプルには sample_entry が含まれない
    muxer.addVideoChunk(
      new EncodedVideoChunk({
        type: "delta",
        timestamp: 3000,
        duration: 3000,
        data: new Uint8Array([0, 0, 0, 2]),
      }),
    );
    const nextSegment = muxer.createMediaSegment();
    assert.isAbove(nextSegment.byteLength, 0);
    const initSegment = muxer.initSegment();
    assert.isAbove(initSegment.byteLength, 0);
    const demuxer = new Fmp4SegmentDemuxer();
    try {
      demuxer.handleInitSegment(initSegment);
      const samples = JSON.parse(demuxer.handleMediaSegment(nextSegment)) as {
        timestamp: number;
      }[];
      assert.lengthOf(samples, 1);
      assert.equal(samples[0]?.timestamp, 3000);
    } finally {
      demuxer.free();
    }
  } finally {
    muxer.free();
  }
});
