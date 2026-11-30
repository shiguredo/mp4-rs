import { createRequire } from "node:module";
import { assert, test } from "vitest";

const nodeRequire = createRequire(import.meta.url);
const nodeEntry = nodeRequire("../../dist/node.js") as {
  Mp4FileDemuxer: new () => { free(): void };
  version: () => string;
};

test("Node 用エントリーを require() で読み込める", () => {
  // ESM のみのパッケージでも、Node.js 22.14 以上なら require(esm) で読み込める。
  // ここでは Node 用の同期初期化ラッパーが実際に require できることを確認する。
  assert.equal(typeof nodeEntry.Mp4FileDemuxer, "function");
  assert.match(nodeEntry.version(), /^\d+\.\d+\.\d+/);

  const demuxer = new nodeEntry.Mp4FileDemuxer();
  demuxer.free();
});
