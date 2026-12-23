// web ターゲットを新しい Node.js プロセスで初期化し、予約領域構築時のメモリ増加を測る
// 親の wasm_web.test.mjs から MP4_WASM_JS、MP4_WASM_BIN、MP4_RESERVED を受け取る
import { readFileSync } from 'node:fs';

import { sampleJson } from './wasm_test_fixtures.mjs';

const { Mp4FileMuxer, initSync } = await import(process.env.MP4_WASM_JS);
const wasm = initSync({
    module: new WebAssembly.Module(readFileSync(process.env.MP4_WASM_BIN)),
});
const reserved = Number(process.env.MP4_RESERVED);

const memoryBefore = wasm.memory.buffer.byteLength;
const muxer = new Mp4FileMuxer(reserved);
const memoryAfterConstruct = wasm.memory.buffer.byteLength;
const initialBoxesLength = muxer.initialBoxes().length;
const memoryAfterInitial = wasm.memory.buffer.byteLength;
muxer.appendSample(sampleJson(initialBoxesLength));
muxer.finalize();
const memoryAfterFinalize = wasm.memory.buffer.byteLength;
for (;;) {
    const output = muxer.nextOutput();
    if (output === undefined) {
        break;
    }
    output.takeData();
    output.free();
}
const memoryAfterTakeData = wasm.memory.buffer.byteLength;
muxer.free();

// withOptions でも同じ予約サイズを受理する
const second = Mp4FileMuxer.withOptions(JSON.stringify({ reservedMoovBoxSize: reserved }));
second.free();

console.log(
    JSON.stringify({
        memoryBefore,
        memoryAfterConstruct,
        memoryAfterInitial,
        memoryAfterFinalize,
        memoryAfterTakeData,
    }),
);
