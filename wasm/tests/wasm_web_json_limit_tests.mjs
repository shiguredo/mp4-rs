// web ターゲットの JSON 配列件数上限前後で appendSample のメモリ増分を記録する
//
// wasm_web.test.mjs から読み込む。条件ごとにクエリを変えて web 版を動的に
// import し、initSync で新しい wasm インスタンスを初期化する。
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

import { buildVp08SampleJson } from './wasm_test_fixtures.mjs';

const wasmBytes = readFileSync(new URL('../pkg/web/mp4_wasm_bg.wasm', import.meta.url));
const wasmModule = new WebAssembly.Module(wasmBytes);

/** 16 ビット分の配列要素数の上限 */
const ELEMENT_LIMIT = 65_535;

/** メモリ増分を記録する件数 */
const COUNTS = [ELEMENT_LIMIT, ELEMENT_LIMIT + 1, 200_000];

/** 上限を検査するフィールドと、同じ長さの未使用フィールドの対照 */
const FIELD_NAMES = ['unknownBoxes', 'ignoredBoxes'];

test('web ターゲットで unknownBoxes 件数上限前後の appendSample のメモリ増分を記録する', async (t) => {
    for (const count of COUNTS) {
        for (const fieldName of FIELD_NAMES) {
            // 条件ごとにクエリを変えて web 版を読み込み、新しい wasm インスタンスを初期化する
            const module = await import(`../pkg/web/mp4_wasm.js?case=${count}-${fieldName}`);
            const wasm = module.initSync({ module: wasmModule });
            const muxer = new module.Mp4FileMuxer(0);
            try {
                const sampleJson = buildVp08SampleJson({
                    dataOffset: muxer.initialBoxes().length,
                    fieldName,
                    boxCount: count,
                });
                const memoryBefore = wasm.memory.buffer.byteLength;
                let success = false;
                let error = null;
                try {
                    muxer.appendSample(sampleJson);
                    success = true;
                } catch (exception) {
                    error = exception.message;
                }
                const memoryAfter = wasm.memory.buffer.byteLength;

                // 件数の境界の受理と拒否だけを確認し、メモリ増分の大小は合否にしない
                if (fieldName === 'ignoredBoxes') {
                    assert.equal(success, true, `${count} 件の ignoredBoxes は無視される`);
                } else if (count === ELEMENT_LIMIT) {
                    assert.equal(success, true, '上限ちょうどの unknownBoxes は受理される');
                } else {
                    assert.equal(success, false, `${count} 件の unknownBoxes は拒否される`);
                    assert.match(error, /unknownBoxes must contain at most 65535 entries/);
                }
                t.diagnostic(
                    [
                        `件数 = ${count}`,
                        `フィールド = ${fieldName}`,
                        `appendSample 前 = ${memoryBefore}`,
                        `appendSample 後 = ${memoryAfter}`,
                        `差 = ${memoryAfter - memoryBefore}`,
                        `成功 = ${success}`,
                        `エラー = ${error ?? 'なし'}`,
                    ].join(' '),
                );
            } finally {
                muxer.free();
            }
        }
    }
});
