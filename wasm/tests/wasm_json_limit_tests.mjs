// wasm の JSON 入力で配列要素数の上限を検査するテスト
//
// wasm_api.test.mjs から読み込み、Node.js 向けバインディングで上限の境界と
// 拒否後のインスタンスの状態を確認する。
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import test from 'node:test';

import { AVC1_ENTRY, buildVp08SampleJson } from './wasm_test_fixtures.mjs';

const require = createRequire(import.meta.url);
const wasm = require('../pkg/node/mp4_wasm.js');

/** JSON の長さ上限 (8 MiB) */
const JSON_LIMIT = 8 * 1024 * 1024;

/** 16 ビット分の配列要素数の上限 */
const ELEMENT_LIMIT = 65_535;

/** メディアセグメントのトップレベル samples の上限 */
const SAMPLE_LIMIT = 32_768;

/** 指定件数の映像サンプルのメタデータ JSON を組み立てる */
function buildVideoSamplesJson(count) {
    const rest =
        '{"track_kind":"video","timescale":90000,"duration":3000,"keyframe":true,"composition_time_offset":null,"data_size":1}';
    const first = `{"track_kind":"video","timescale":90000,"duration":3000,"keyframe":true,"composition_time_offset":null,"data_size":1,"sample_entry":${JSON.stringify(AVC1_ENTRY)}}`;
    if (count === 1) {
        return `[${first}]`;
    }
    return `[${first}${(',' + rest).repeat(count - 1)}]`;
}

/** 指定件数の編集リストエントリーを持つオプション JSON を組み立てる */
function buildEditListOptionsJson(count, firstEntry = null) {
    const entry = '{"segment_duration":0,"media_time":0,"media_rate":1}';
    let entries = '';
    if (count > 0) {
        entries = (firstEntry ?? entry) + (',' + entry).repeat(count - 1);
    }
    return `{"video":{"edit_list":{"movie_timescale":1000,"media_timescale":90000,"entries":[${entries}]}}}`;
}

test('Mp4FileMuxer は unknownBoxes が上限ちょうどなら受理し 1 件超過と 200,000 件を拒否する', () => {
    // 上限ちょうどは受理し、確定まで進められる
    const atLimit = new wasm.Mp4FileMuxer(0);
    try {
        const sampleJson = buildVp08SampleJson({
            dataOffset: atLimit.initialBoxes().length,
            fieldName: 'unknownBoxes',
            boxCount: ELEMENT_LIMIT,
        });
        assert.ok(
            Buffer.byteLength(sampleJson, 'utf8') <= JSON_LIMIT,
            '上限ちょうどの JSON が 8 MiB 以内に収まる',
        );
        atLimit.appendSample(sampleJson);
        atLimit.finalize();
    } finally {
        atLimit.free();
    }

    // 上限を超える入力は同じ muxer で拒否され、拒否後も正常なサンプルを追加できる
    const muxer = new wasm.Mp4FileMuxer(0);
    try {
        const dataOffset = muxer.initialBoxes().length;
        for (const count of [ELEMENT_LIMIT + 1, 200_000]) {
            const sampleJson = buildVp08SampleJson({
                dataOffset,
                fieldName: 'unknownBoxes',
                boxCount: count,
            });
            assert.ok(
                Buffer.byteLength(sampleJson, 'utf8') <= JSON_LIMIT,
                `${count} 件の JSON が 8 MiB 以内に収まる`,
            );
            assert.throws(
                () => muxer.appendSample(sampleJson),
                /unknownBoxes must contain at most 65535 entries/,
                `${count} 件の unknownBoxes は拒否される`,
            );
        }
        // 拒否した呼び出しは muxer の状態を変えないため、同じ data_offset で追加できる
        muxer.appendSample(
            buildVp08SampleJson({ dataOffset, fieldName: 'unknownBoxes', boxCount: 0 }),
        );
        muxer.finalize();
    } finally {
        muxer.free();
    }
    // trap していれば version() が失敗する
    assert.match(wasm.version(), /^\d+\.\d+\.\d+/);
});

test('Fmp4SegmentMuxer は samples が上限ちょうどなら受理し 1 件超過を拒否する', () => {
    const sampleData = new Uint8Array(SAMPLE_LIMIT + 1);
    const atLimitJson = buildVideoSamplesJson(SAMPLE_LIMIT);
    const overLimitJson = buildVideoSamplesJson(SAMPLE_LIMIT + 1);
    for (const json of [atLimitJson, overLimitJson]) {
        assert.ok(
            Buffer.byteLength(json, 'utf8') <= JSON_LIMIT,
            'samples の JSON が 8 MiB 以内に収まる',
        );
    }

    const methods = [
        { name: 'createMediaSegment', magic: 'moof' },
        { name: 'createMediaSegmentWithSidx', magic: 'sidx' },
    ];
    let plainSegment = null;
    for (const { name, magic } of methods) {
        // 上限ちょうどは受理する
        const atLimit = new wasm.Fmp4SegmentMuxer(0);
        try {
            const segment = atLimit[name](atLimitJson, sampleData.subarray(0, SAMPLE_LIMIT));
            assert.ok(segment instanceof Uint8Array, `${name} はバイト列を返す`);
            assert.equal(
                String.fromCharCode(...segment.subarray(4, 8)),
                magic,
                `${name} の先頭ボックスは ${magic} である`,
            );
            if (plainSegment === null) {
                plainSegment = segment;
            } else {
                // sidx 付きの出力は、sidx の後ろに sidx なしの出力と同じ moof と mdat を持つ
                assert.ok(
                    Buffer.from(
                        segment.buffer,
                        segment.byteOffset + segment.length - plainSegment.length,
                        plainSegment.length,
                    ).equals(
                        Buffer.from(plainSegment.buffer, plainSegment.byteOffset, plainSegment.length),
                    ),
                    'sidx 付きの出力が sidx なしの出力と同じ moof と mdat を持つ',
                );
            }
        } finally {
            atLimit.free();
        }

        // 上限を 1 件超える入力は拒否する
        const overLimit = new wasm.Fmp4SegmentMuxer(0);
        try {
            assert.throws(
                () => overLimit[name](overLimitJson, sampleData),
                /samples must contain at most 32768 entries/,
                `${name} は 32,769 件の samples を拒否する`,
            );
            // 拒否した呼び出しは内部状態を変えないため、同じ muxer で正常な入力を処理できる
            const segment = overLimit[name](buildVideoSamplesJson(1), sampleData.subarray(0, 1));
            assert.ok(segment instanceof Uint8Array, `${name} は拒否後も正常な入力を処理できる`);
        } finally {
            overLimit.free();
        }
    }
});

test('withOptions は edit_list.entries が上限ちょうどなら受理し 1 件超過を拒否する', () => {
    const emptyMuxer = wasm.Mp4FileMuxer.withOptions(buildEditListOptionsJson(0));
    emptyMuxer.free();

    const atLimitJson = buildEditListOptionsJson(ELEMENT_LIMIT);
    assert.ok(
        Buffer.byteLength(atLimitJson, 'utf8') <= JSON_LIMIT,
        '上限ちょうどのオプション JSON が 8 MiB 以内に収まる',
    );
    const muxer = wasm.Mp4FileMuxer.withOptions(atLimitJson);
    muxer.free();

    const overLimitJson = buildEditListOptionsJson(ELEMENT_LIMIT + 1);
    assert.ok(
        Buffer.byteLength(overLimitJson, 'utf8') <= JSON_LIMIT,
        '上限を 1 件超えるオプション JSON が 8 MiB 以内に収まる',
    );
    assert.throws(
        () => wasm.Mp4FileMuxer.withOptions(overLimitJson),
        /entries must contain at most 65535 entries/,
        '65,536 件の entries は拒否される',
    );

    // 上限を 1 件超える配列の先頭に型が不正な要素を置くと、件数エラーが優先される
    const overInvalidFirstJson = buildEditListOptionsJson(
        ELEMENT_LIMIT + 1,
        '{"segment_duration":"x","media_time":0,"media_rate":1}',
    );
    assert.throws(
        () => wasm.Mp4FileMuxer.withOptions(overInvalidFirstJson),
        /entries must contain at most 65535 entries/,
        '件数超過のエラーが要素のエラーより優先される',
    );

    // 上限内の先頭要素の型エラーは従来どおり要素のエラーになる
    const invalidFirstJson = buildEditListOptionsJson(
        1,
        '{"segment_duration":"x","media_time":0,"media_rate":1}',
    );
    assert.throws(
        () => wasm.Mp4FileMuxer.withOptions(invalidFirstJson),
        (error) => {
            assert.match(error.message, /failed to parse options JSON/);
            assert.doesNotMatch(
                error.message,
                /at most 65535/,
                `件数のエラーではなく要素のエラーになること: ${error.message}`,
            );
            return true;
        },
        '上限内の要素の型エラーは要素のエラーになる',
    );
});
