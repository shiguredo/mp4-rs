import { assert, test } from "vitest";
import init from "../../dist/mp4_wasm.js";
import { WebCodecsFmp4Muxer } from "../../dist/webcodecs.js";

test("WebCodecsFmp4Muxer は 5 件のサンプルで 8 MiB の JSON 上限を超えずにセグメントを生成できる", async () => {
  await init();

  // description は [129, 0, 12, 0] に 0 を 1,000,000 バイト続けた AV1 の試験用入力である。
  // sample_entry を 5 件分 JSON に含めると 8 MiB の上限を超えることを再現する。
  const description = new Uint8Array(1_000_004);
  description.set([129, 0, 12, 0]);
  const muxer = new WebCodecsFmp4Muxer({
    video: {
      codec: "av01.0.01M.08",
      width: 640,
      height: 360,
      description,
    },
  });
  try {
    for (let timestamp = 0; timestamp < 5; timestamp += 1) {
      muxer.addVideoChunk(
        new EncodedVideoChunk({
          type: "delta",
          timestamp,
          duration: 1,
          data: new Uint8Array([0]),
        }),
      );
    }
    const mediaSegment = muxer.createMediaSegment();
    const initSegment = muxer.initSegment();
    assert.isAbove(mediaSegment.byteLength, 0);
    assert.isAbove(initSegment.byteLength, 0);
  } finally {
    muxer.free();
  }
});
