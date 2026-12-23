// fMP4 セグメントを別インスタンスで生成し、web 版で読む前後のメモリ増加を記録する
// 親の wasm_web.test.mjs から MP4_SAMPLE_COUNT を受け取る
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';

import { buildCountOnlyVideoSegment, buildVideoSegment } from './wasm_test_fixtures.mjs';

const require = createRequire(import.meta.url);
const nodeWasm = require('../pkg/node/mp4_wasm.js');
const count = Number(process.env.MP4_SAMPLE_COUNT);

// muxer の入力 samples は 32,768 件までなので、1 件超過のセグメントは直接組み立てる
const { initSegment, mediaSegment } =
    count > 32_768
        ? buildCountOnlyVideoSegment(nodeWasm.Fmp4SegmentMuxer, count)
        : buildVideoSegment(nodeWasm.Fmp4SegmentMuxer, count);

// 生成用の Node.js 版インスタンスとは別に、読み取り用の web 版を初期化する
const { Fmp4SegmentDemuxer, initSync } = await import('../pkg/web/mp4_wasm.js');
const wasm = initSync({
    module: new WebAssembly.Module(readFileSync(new URL('../pkg/web/mp4_wasm_bg.wasm', import.meta.url))),
});

const demuxer = new Fmp4SegmentDemuxer();
let readerBefore;
let readerAfter;
let success = false;
let outputBytes = null;
let error = null;
try {
    demuxer.handleInitSegment(initSegment);
    // 失敗時もコアのサンプル展開を含む線形メモリの増分を記録する
    readerBefore = wasm.memory.buffer.byteLength;
    try {
        const output = demuxer.handleMediaSegment(mediaSegment);
        success = true;
        outputBytes = Buffer.byteLength(output, 'utf8');
    } catch (exception) {
        error = exception.message;
    }
    readerAfter = wasm.memory.buffer.byteLength;
} finally {
    demuxer.free();
}

console.log(
    JSON.stringify({
        count,
        readerBefore,
        readerAfter,
        delta: readerAfter - readerBefore,
        success,
        outputBytes,
        error,
    }),
);
