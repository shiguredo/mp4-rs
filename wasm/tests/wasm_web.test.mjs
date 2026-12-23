// web ターゲットの生成物を Node.js 上で初期化し、ブラウザー向けの経路を確認する
//
// CI では node と web ターゲットを生成した上で、`wasm/pkg/web/` を使う。
// 一部のテストは入力を生成するために Node.js 向け `wasm/pkg/node/` も使う。
// ブラウザーと同じく `initSync()` に WebAssembly.Module を渡して初期化する。
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

import { Mp4FileDemuxer, Mp4FileMuxer, initSync, version } from '../pkg/web/mp4_wasm.js';
import { demuxAll, sampleJson } from './wasm_test_fixtures.mjs';
// JSON の配列要素数の上限前後でメモリ増分を記録するテストを同じテストファイルとして読み込む
import './wasm_web_json_limit_tests.mjs';

const wasmBytes = readFileSync(new URL('../pkg/web/mp4_wasm_bg.wasm', import.meta.url));
const wasm = initSync({ module: new WebAssembly.Module(wasmBytes) });

const MAX_RESERVED_MOOV_BOX_SIZE = 512 * 1024 * 1024;

test('web ターゲットの version() が動く', () => {
    assert.match(version(), /^\d+\.\d+\.\d+/);
});

test('web ターゲットで MP4 を demux できる', () => {
    const bytes = new Uint8Array(
        readFileSync(new URL('../../tests/testdata/black-h264-video.mp4', import.meta.url)),
    );

    const { tracks, samples } = demuxAll(Mp4FileDemuxer, bytes);
    assert.equal(tracks.length, 1);
    assert.equal(samples.length, 1);
    assert.equal(samples[0].track_id, tracks[0].track_id);
});

test('Mp4FileMuxer は予約サイズ 0 を受理し上限 + 1 を拒否する', () => {
    const constructors = [
        (size) => new Mp4FileMuxer(size),
        (size) => Mp4FileMuxer.withOptions(JSON.stringify({ reservedMoovBoxSize: size })),
    ];
    for (const construct of constructors) {
        const muxer = construct(0);
        muxer.free();
        const memoryBefore = wasm.memory.buffer.byteLength;
        assert.throws(
            () => construct(MAX_RESERVED_MOOV_BOX_SIZE + 1),
            /reservedMoovBoxSize must be at most 512 MiB/,
        );
        assert.ok(
            wasm.memory.buffer.byteLength - memoryBefore < 1024 * 1024,
            '上限 + 1 は予約領域を確保する前に拒否される',
        );
    }
});

test('Mp4FileMuxer は先頭 moov の残余サイズ境界で書き戻しと faststart を切り替える', () => {
    const probe = new Mp4FileMuxer(8192);
    let ftypSize;
    let moovSize;
    try {
        const probeInitial = probe.initialBoxes();
        probe.appendSample(sampleJson(probeInitial.length));
        probe.finalize();
        moovSize = probe.moovBoxSize();
        for (;;) {
            const output = probe.nextOutput();
            if (output === undefined) {
                break;
            }
            const data = output.takeData();
            if (output.offset === 0) {
                ftypSize = new DataView(data.buffer, data.byteOffset, 4).getUint32(0);
            }
            output.free();
        }
    } finally {
        probe.free();
    }
    assert.ok(ftypSize > 0, 'プローブの ftyp サイズが取得できる');
    assert.ok(moovSize > 0, 'プローブの moov サイズが取得できる');

    // 初期出力は ftyp 28 + free ヘッダー 8 + (予約 + 64) + mdat ヘッダー 16
    const fixedSize = 116;
    const cases = [
        // 予約なしの場合は先頭に moov を置かず、末尾に配置する
        { reserved: 0, trailingSize: null, expectedFaststart: false },
        ...[0, 1, 2, 7, 8, 4096].map((trailingSize) => ({
            reserved: trailingSize + moovSize + ftypSize - (fixedSize - 16),
            trailingSize,
            expectedFaststart: trailingSize === 0 || trailingSize >= 8,
        })),
    ];
    for (const { reserved, trailingSize, expectedFaststart } of cases) {
        // 先頭領域 = 予約 + 100 = ftyp + moov + 残余
        assert.ok(reserved >= 0, '先頭領域の境界を作る予約サイズが 0 以上である');
        const muxer = new Mp4FileMuxer(reserved);
        const initial = muxer.initialBoxes();
        assert.equal(initial.length, reserved + fixedSize);
        const sampleData = new Uint8Array([171]);
        muxer.appendSample(sampleJson(initial.length));
        muxer.finalize();
        assert.equal(muxer.isFaststartEnabled(), expectedFaststart);
        assert.equal(muxer.moovBoxSize(), moovSize);
        assert.deepEqual(muxer.initialBoxes(), initial);
        const outputs = [];
        for (;;) {
            const output = muxer.nextOutput();
            if (output === undefined) {
                break;
            }
            outputs.push({ offset: output.offset, data: output.takeData() });
            output.free();
        }
        muxer.free();

        const headOutput = outputs.find((output) => output.offset === 0);
        assert.ok(headOutput, 'オフセット 0 の出力がある');
        const expectedHeadSize = expectedFaststart
            ? ftypSize + moovSize + (trailingSize === 0 ? 0 : 8)
            : ftypSize + 8;
        assert.equal(headOutput.data.length, expectedHeadSize);
        assert.ok(
            headOutput.data.length < initial.length,
            '先頭の書き戻しに free ペイロードを含めない',
        );

        const fileSize = Math.max(
            initial.length + sampleData.length,
            ...outputs.map((output) => output.offset + output.data.length),
        );
        const file = new Uint8Array(fileSize);
        file.set(initial, 0);
        file.set(sampleData, initial.length);
        for (const output of outputs) {
            file.set(output.data, output.offset);
        }

        const view = new DataView(file.buffer, file.byteOffset);
        assert.equal(String.fromCharCode(...file.subarray(4, 8)), 'ftyp');
        assert.equal(view.getUint32(0), ftypSize);
        const brands = [];
        for (let offset = 16; offset < ftypSize; offset += 4) {
            brands.push(String.fromCharCode(...file.subarray(offset, offset + 4)));
        }
        assert.ok(brands.includes('avc1'), '確定後の ftyp に avc1 ブランドが含まれる');
        const mdatOffset = initial.length - 16;
        const moovOffset = expectedFaststart ? ftypSize : initial.length + sampleData.length;
        const expectedOffsets = expectedFaststart ? [0, mdatOffset] : [0, moovOffset, mdatOffset];
        assert.deepEqual(
            outputs.map((output) => output.offset),
            expectedOffsets,
            '出力順は先頭、末尾 moov、mdat ヘッダーである',
        );
        assert.equal(
            String.fromCharCode(...file.subarray(mdatOffset + 4, mdatOffset + 8)),
            'mdat',
        );
        if (expectedFaststart) {
            assert.equal(
                String.fromCharCode(...file.subarray(ftypSize + 4, ftypSize + 8)),
                'moov',
            );
        } else {
            const moovOutput = outputs.find((output) => output.offset === moovOffset);
            assert.ok(moovOutput, '末尾の moov 出力がある');
            assert.equal(
                String.fromCharCode(...file.subarray(moovOffset + 4, moovOffset + 8)),
                'moov',
            );
        }

        const { tracks, samples } = demuxAll(Mp4FileDemuxer, file);
        assert.equal(tracks.length, 1);
        assert.equal(samples.length, 1);
        assert.equal(samples[0].duration, 3000);
        assert.equal(samples[0].data_size, 1);
        assert.equal(file[samples[0].data_offset], 171);
    }
});

/** 予約量ごとに新しい Node.js プロセスで web 版を初期化してメモリ使用量を測る */
function measureReservationMemory(reserved, t) {
    const childPath = fileURLToPath(new URL('./wasm_web_memory_child.mjs', import.meta.url));
    const result = spawnSync(process.execPath, [childPath], {
        env: {
            ...process.env,
            MP4_WASM_JS: new URL('../pkg/web/mp4_wasm.js', import.meta.url).href,
            MP4_WASM_BIN: fileURLToPath(new URL('../pkg/web/mp4_wasm_bg.wasm', import.meta.url)),
            MP4_RESERVED: String(reserved),
        },
        encoding: 'utf8',
        maxBuffer: 1024 * 1024,
        timeout: 120000,
    });
    assert.equal(result.status, 0, `子プロセスが失敗した: ${result.stderr}`);
    const measured = JSON.parse(result.stdout.trim());
    t.diagnostic(
        [
            `予約量 = ${reserved}`,
            `構築前 = ${measured.memoryBefore}`,
            `構築後 = ${measured.memoryAfterConstruct}`,
            `initialBoxes() 後 = ${measured.memoryAfterInitial}`,
            `finalize() 後 = ${measured.memoryAfterFinalize}`,
            `全 takeData() 後 = ${measured.memoryAfterTakeData}`,
        ].join(' '),
    );
    // 初期出力 N と initialBoxes() の返却用コピー N に、固定費とアロケーターの余裕 16 MiB を加える
    const limit = 2 * reserved + 16 * 1024 * 1024;
    // 構築直後は初期出力 N だけを保持するため、一時的な N サイズのバッファを作らないことを確認する
    const constructLimit = reserved + 16 * 1024 * 1024;
    assert.ok(
        measured.memoryAfterConstruct - measured.memoryBefore <= constructLimit,
        `${reserved} バイト予約の構築後の増分 ${measured.memoryAfterConstruct - measured.memoryBefore} が上限 ${constructLimit} を超えた`,
    );
    for (const [name, value] of [
        ['構築後', measured.memoryAfterConstruct],
        ['initialBoxes() 後', measured.memoryAfterInitial],
        ['finalize() 後', measured.memoryAfterFinalize],
        ['全 takeData() 後', measured.memoryAfterTakeData],
    ]) {
        assert.ok(
            value - measured.memoryBefore <= limit,
            `${reserved} バイト予約の ${name} の増分 ${value - measured.memoryBefore} が上限 ${limit} を超えた`,
        );
    }
}

test('Mp4FileMuxer は 64 MiB の予約領域を上限内のメモリ増加で構築できる', (t) => {
    measureReservationMemory(64 * 1024 * 1024, t);
});

test(
    'Mp4FileMuxer は 512 MiB の予約領域を上限内のメモリ増加で構築できる',
    {
        skip:
            process.env.MP4_TEST_LARGE_RESERVATION === '1'
                ? false
                : 'MP4_TEST_LARGE_RESERVATION=1 のときだけ実行する',
    },
    (t) => {
        measureReservationMemory(MAX_RESERVED_MOOV_BOX_SIZE, t);
    },
);

test('Fmp4SegmentDemuxer は件数上限前後で処理前後のメモリ増分と出力長を記録する', (t) => {
    const sampleLimit = 32_768;
    const jsonLimit = 8 * 1024 * 1024;
    const childPath = fileURLToPath(
        new URL('./wasm_web_demux_memory_child.mjs', import.meta.url),
    );
    // 上限ちょうどと 1 件超過を、件数ごとに別プロセスで計測する
    for (const count of [sampleLimit, sampleLimit + 1]) {
        const result = spawnSync(process.execPath, [childPath], {
            env: {
                ...process.env,
                MP4_SAMPLE_COUNT: String(count),
            },
            encoding: 'utf8',
            maxBuffer: 1024 * 1024,
            timeout: 120000,
        });
        assert.equal(result.status, 0, `子プロセスが失敗した: ${result.stderr}`);
        const measured = JSON.parse(result.stdout.trim());
        assert.equal(measured.count, count);
        if (count === sampleLimit) {
            assert.equal(measured.success, true);
            assert.ok(
                measured.outputBytes > 0 && measured.outputBytes <= jsonLimit,
                '上限内の出力バイト数が 8 MiB 以下である',
            );
        } else {
            assert.equal(measured.success, false);
            assert.equal(measured.outputBytes, null);
            assert.match(measured.error, /sample count exceeds output limit/);
        }
        // 線形メモリの増分は、失敗時もコアがサンプルを展開する分を含み、合否判定には使わない
        t.diagnostic(
            [
                `件数 = ${count}`,
                `処理前 = ${measured.readerBefore}`,
                `処理後 = ${measured.readerAfter}`,
                `増分 = ${measured.delta}`,
                `成功 = ${measured.success}`,
                `出力バイト数 = ${measured.outputBytes ?? 'なし'}`,
            ].join(' '),
        );
    }
});
