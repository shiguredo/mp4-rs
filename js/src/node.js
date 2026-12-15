// @ts-check
// Node.js では wasm を同期的に初期化し、require(esm) でも読み込めるようにする。
// トップレベル await を使うと require(esm) が失敗するため、initSync を使う。
// 初期化関数は公開せず、パッケージの読み込み時に初期化を済ませる。
// 公開する名前は dist/node.d.ts (nodejs ターゲットの生成物) と一致させる。
import { readFileSync } from "node:fs";
import {
  Fmp4FileDemuxer,
  Fmp4SegmentDemuxer,
  Fmp4SegmentMuxer,
  Mp4FileDemuxer,
  Mp4FileKindDetector,
  Mp4FileMuxer,
  Mp4FileMuxerOutput,
  initSync,
  version,
  webCodecsSampleEntry,
} from "./mp4_wasm.js";

const wasmBytes = readFileSync(new URL("./mp4_wasm_bg.wasm", import.meta.url));
initSync({ module: new WebAssembly.Module(wasmBytes) });

export {
  Fmp4FileDemuxer,
  Fmp4SegmentDemuxer,
  Fmp4SegmentMuxer,
  Mp4FileDemuxer,
  Mp4FileKindDetector,
  Mp4FileMuxer,
  Mp4FileMuxerOutput,
  version,
  webCodecsSampleEntry,
};
