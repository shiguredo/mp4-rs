/**
 * wasm-bindgen API の統合テスト
 *
 * `wasm/pkg/node` に生成したバインディングを Node.js から呼び出し、
 * mux / demux / fMP4 / 種別判定が往復することを検証する。
 *
 * # 実行方法
 *
 * ```bash
 * # リポジトリルートで実行する
 * wasm/scripts/build-wasm.sh node
 * node --test wasm/tests/wasm_api.test.mjs
 * ```
 */
import assert from 'node:assert/strict';
import fs from 'node:fs';
import { createRequire } from 'node:module';
import test from 'node:test';

import {
    AVC1_ENTRY,
    VP08_ENTRY,
    buildCountOnlyVideoSegment,
    buildVideoSegment,
} from './wasm_test_fixtures.mjs';
// JSON の配列要素数の上限を検査するテストを同じテストファイルとして読み込む
import './wasm_json_limit_tests.mjs';

const require = createRequire(import.meta.url);
const wasm = require('../pkg/node/mp4_wasm.js');

/** テストデータのディレクトリ */
const TESTDATA_DIR = new URL('../../tests/testdata/', import.meta.url);

/** リポジトリルートの Cargo.toml */
const ROOT_CARGO_TOML = new URL('../../Cargo.toml', import.meta.url);

/** テストデータを読み込む */
function readTestData(name) {
    return new Uint8Array(fs.readFileSync(new URL(name, TESTDATA_DIR)));
}

/** ルートの Cargo.toml からパッケージバージョンを読み取る */
function readRootVersion() {
    const text = fs.readFileSync(ROOT_CARGO_TOML, 'utf8');
    const match = /^version\s*=\s*"([^"]+)"/m.exec(text);
    assert.ok(match, 'Cargo.toml に version があること');
    return match[1];
}

/** 必要な入力データをすべて供給する */
function feedAllInput(target, bytes) {
    for (;;) {
        const requiredJson = target.requiredInput();
        if (requiredJson === undefined) {
            return;
        }
        const required = JSON.parse(requiredJson);
        const start = required.position;
        const end = required.size === null ? bytes.length : start + required.size;
        target.handleInput(start, bytes.subarray(start, end));
    }
}

/** MP4 ファイルを最後までデマルチプレックスする */
function demuxFile(bytes) {
    const demuxer = new wasm.Mp4FileDemuxer();
    try {
        feedAllInput(demuxer, bytes);
        const tracks = JSON.parse(demuxer.tracks());
        const samples = [];
        for (;;) {
            const sampleJson = demuxer.nextSample();
            if (sampleJson === undefined) {
                break;
            }
            samples.push(JSON.parse(sampleJson));
        }
        return { demuxer, tracks, samples };
    } catch (error) {
        demuxer.free();
        throw error;
    }
}

/**
 * サンプルを mux して 1 つの MP4 ファイルを組み立てる
 *
 * 書き込み先の位置は `initialBoxes()` の長さから始め、サンプルデータを
 * 追加するたびに進める。`finalize()` の出力は最後に重ね書きする。
 */
function muxWithMuxer(muxer, samples) {
    const chunks = [];
    const initial = muxer.initialBoxes();
    chunks.push({ offset: 0, data: initial });
    let position = initial.length;

    for (const sample of samples) {
        chunks.push({ offset: position, data: sample.data });
        muxer.appendSample(
            JSON.stringify({
                ...sample.metadata,
                data_offset: position,
                data_size: sample.data.length,
            }),
        );
        position += sample.data.length;
    }

    muxer.finalize();
    const faststartEnabled = muxer.isFaststartEnabled();
    const moovBoxSize = muxer.moovBoxSize();

    for (;;) {
        const output = muxer.nextOutput();
        if (output === undefined) {
            break;
        }
        chunks.push({ offset: output.offset, data: output.takeData() });
        output.free();
    }

    return { chunks, faststartEnabled, moovBoxSize };
}

function muxFile(samples, reservedMoovBoxSize) {
    const muxer = new wasm.Mp4FileMuxer(reservedMoovBoxSize);
    try {
        return muxWithMuxer(muxer, samples);
    } finally {
        muxer.free();
    }
}

/** チャンクをオフセットに従って 1 つのバイト列に組み立てる */
function assembleChunks(chunks) {
    let size = 0;
    for (const chunk of chunks) {
        size = Math.max(size, chunk.offset + chunk.data.length);
    }
    const bytes = new Uint8Array(size);
    for (const chunk of chunks) {
        bytes.set(chunk.data, chunk.offset);
    }
    return bytes;
}

/** mux して 1 つの MP4 ファイルにする */
function demuxFmp4File(bytes) {
    const demuxer = new wasm.Fmp4FileDemuxer();
    let tracks;
    const samples = [];
    try {
        for (;;) {
            const requiredJson = demuxer.requiredInput();
            if (requiredJson !== undefined) {
                const required = JSON.parse(requiredJson);
                const size = required.size ?? bytes.length - required.position;
                demuxer.handleInput(
                    required.position,
                    bytes.subarray(required.position, required.position + size),
                );
                continue;
            }
            if (tracks === undefined) {
                tracks = JSON.parse(demuxer.tracks());
            }
            const sampleJson = demuxer.nextSample();
            if (sampleJson === undefined) {
                break;
            }
            samples.push(JSON.parse(sampleJson));
        }
        return { demuxer, tracks, samples };
    } catch (error) {
        demuxer.free();
        throw error;
    }
}

function muxToBytes(samples, reservedMoovBoxSize = 0) {
    const { chunks } = muxFile(samples, reservedMoovBoxSize);
    return assembleChunks(chunks);
}

/** オプション JSON を指定して mux し、1 つの MP4 ファイルにする */
function muxToBytesWithOptions(samples, optionsJson) {
    const muxer = wasm.Mp4FileMuxer.withOptions(optionsJson);
    try {
        return assembleChunks(muxWithMuxer(muxer, samples).chunks);
    } finally {
        muxer.free();
    }
}

/** テスト用の CENC の保護情報 */
const CENC_SINF = {
    originalFormat: 'avc1',
    schm: {
        schemeType: 'cenc',
        schemeVersion: 65536,
        schemeUri: null,
    },
    schi: {
        tenc: {
            defaultIsProtected: 1,
            defaultPerSampleIvSize: 8,
            defaultKid: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
            defaultConstantIv: null,
            defaultCryptByteBlock: null,
            defaultSkipByteBlock: null,
        },
        unknownBoxes: [],
    },
    unknownBoxes: [],
};

/** テスト用の encv サンプルエントリー */
const ENCV_ENTRY = {
    kind: 'encv',
    width: 640,
    height: 480,
    sinf: CENC_SINF,
    unknownBoxes: [],
};

/** テスト用の enca サンプルエントリー */
const ENCA_ENTRY = {
    kind: 'enca',
    channelCount: 2,
    sampleRate: 48000,
    sampleSize: 16,
    sinf: {
        ...CENC_SINF,
        originalFormat: 'opus',
    },
    unknownBoxes: [],
};

/** テスト用の Opus サンプルエントリー */
const OPUS_ENTRY = {
    kind: 'opus',
    channelCount: 2,
    sampleRate: 48000,
    sampleSize: 16,
    preSkip: 0,
    inputSampleRate: 48000,
    outputGain: 0,
};

/** テスト用の映像サンプルデータ */
const VIDEO_FRAME = new Uint8Array([0x00, 0x00, 0x00, 0x01, 0x09, 0xf0]);

/** テスト用の音声サンプルデータ */
const AUDIO_FRAME = new Uint8Array([0xf8, 0xff, 0xfe]);

test('version() が Cargo.toml のバージョンと一致する', () => {
    assert.equal(wasm.version(), readRootVersion());
});

test('1 トラックの MP4 を mux して demux できる', () => {
    const samples = [];
    for (let index = 0; index < 500; index += 1) {
        samples.push({
            metadata: {
                track_kind: 'audio',
                keyframe: true,
                timescale: 48000,
                duration: 960,
                composition_time_offset: null,
                sample_entry: index === 0 ? OPUS_ENTRY : undefined,
            },
            data: AUDIO_FRAME,
        });
    }

    const bytes = muxToBytes(samples);
    const { demuxer, tracks, samples: demuxed } = demuxFile(bytes);
    try {
        assert.equal(tracks.length, 1, 'トラック数が 1 であること');
        assert.equal(tracks[0].kind, 'audio');
        assert.equal(tracks[0].timescale, 48000);
        assert.equal(demuxed.length, 500, 'サンプル数が 500 であること');
        assert.equal(demuxed[0].data_size, AUDIO_FRAME.length);
        assert.equal(demuxed[0].composition_time_offset, null);
        assert.equal(demuxed[1].sample_entry, undefined, '2 件目以降は sample_entry が省略されること');
    } finally {
        demuxer.free();
    }
});

test('2 トラックの MP4 を mux して demux できる', () => {
    const samples = [];
    for (let index = 0; index < 10; index += 1) {
        samples.push({
            metadata: {
                track_kind: 'video',
                keyframe: index === 0,
                timescale: 90000,
                duration: 3000,
                composition_time_offset: null,
                sample_entry: index === 0 ? AVC1_ENTRY : undefined,
            },
            data: VIDEO_FRAME,
        });
        samples.push({
            metadata: {
                track_kind: 'audio',
                keyframe: true,
                timescale: 48000,
                duration: 960,
                composition_time_offset: null,
                sample_entry: index === 0 ? OPUS_ENTRY : undefined,
            },
            data: AUDIO_FRAME,
        });
    }

    const bytes = muxToBytes(samples);
    const { demuxer, tracks, samples: demuxed } = demuxFile(bytes);
    try {
        assert.equal(tracks.length, 2, 'トラック数が 2 であること');
        const kinds = tracks.map((track) => track.kind).sort();
        assert.deepEqual(kinds, ['audio', 'video']);
        assert.equal(demuxed.length, 20, 'サンプル数が 20 であること');
        const videoSamples = demuxed.filter((sample) => sample.track_id === tracks.find((t) => t.kind === 'video').track_id);
        const audioSamples = demuxed.filter((sample) => sample.track_id === tracks.find((t) => t.kind === 'audio').track_id);
        assert.equal(videoSamples.length, 10);
        assert.equal(audioSamples.length, 10);
        assert.equal(videoSamples[0].sample_entry.kind, 'avc1');
        assert.equal(audioSamples[0].sample_entry.kind, 'opus');
    } finally {
        demuxer.free();
    }
});

test('faststart 形式で mux できる', () => {
    const samples = [
        {
            metadata: {
                track_kind: 'audio',
                keyframe: true,
                timescale: 48000,
                duration: 960,
                composition_time_offset: null,
                sample_entry: OPUS_ENTRY,
            },
            data: AUDIO_FRAME,
        },
    ];

    const { chunks, faststartEnabled, moovBoxSize } = muxFile(samples, 4096);
    assert.ok(faststartEnabled, 'faststart が有効になること');
    assert.ok(moovBoxSize > 0, 'moov のサイズが 0 より大きいこと');

    const bytes = assembleChunks(chunks);
    const { demuxer, samples: demuxed } = demuxFile(bytes);
    try {
        assert.equal(demuxed.length, 1);
    } finally {
        demuxer.free();
    }
});

test('demux したサンプルエントリーを mux に戻すと内容が保たれる', () => {
    // コーデックごとに、mux したファイルを読み戻して sample_entry を比較する。
    // 出力と入力の型が食い違うと、ここで失敗する
    const videoKinds = new Set(['avc1', 'hev1', 'hvc1', 'vp08', 'vp09', 'av01']);
    const cases = [
        ['black-h264-video.mp4', 'avc1'],
        ['black-h265-video.mp4', 'hev1'],
        ['black-h265-hvc1-video.mp4', 'hvc1'],
        ['black-vp9-video.mp4', 'vp09'],
        ['black-av1-video.mp4', 'av01'],
        ['beep-aac-audio.mp4', 'mp4a'],
        ['beep-opus-audio.mp4', 'opus'],
        ['beep-flac-audio.mp4', 'flac'],
    ];

    for (const [fileName, expectedKind] of cases) {
        const { demuxer, samples } = demuxFile(readTestData(fileName));
        try {
            const entry = samples[0].sample_entry;
            assert.equal(entry.kind, expectedKind, `${fileName} の種別`);

            // 型付き実装を持たない子ボックスと、映像共通フィールドが
            // JSON に含まれていること（再 mux で失われないための前提）
            if (fileName === 'black-h264-video.mp4') {
                const types = entry.unknownBoxes.map((box) => box.type);
                assert.ok(types.includes('pasp'), `pasp が含まれること: ${types}`);
                assert.ok(types.includes('btrt'), `btrt が含まれること: ${types}`);
                assert.equal(typeof entry.compressorname, 'string');
                assert.ok(entry.compressorname.length > 0, 'compressorname が入っていること');
            }

            const muxed = muxToBytes([
                {
                    metadata: {
                        track_kind: videoKinds.has(expectedKind) ? 'video' : 'audio',
                        keyframe: true,
                        timescale: 48000,
                        duration: 960,
                        composition_time_offset: null,
                        sample_entry: entry,
                    },
                    data: new Uint8Array(samples[0].data_size),
                },
            ]);

            const roundtrip = demuxFile(muxed);
            try {
                assert.deepEqual(
                    roundtrip.samples[0].sample_entry,
                    entry,
                    `${fileName} の sample_entry が往復すること`,
                );
            } finally {
                roundtrip.demuxer.free();
            }
        } finally {
            demuxer.free();
        }
    }
});

test('VP8 の videoFullRangeFlag は boolean で出力し、0 / 1 も受理する', () => {
    const samples = [
        {
            metadata: {
                track_kind: 'video',
                keyframe: true,
                timescale: 90000,
                duration: 3000,
                composition_time_offset: null,
                sample_entry: VP08_ENTRY,
            },
            data: VIDEO_FRAME,
        },
    ];

    const { demuxer, samples: demuxed } = demuxFile(muxToBytes(samples));
    try {
        assert.equal(
            demuxed[0].sample_entry.videoFullRangeFlag,
            true,
            'boolean で出力されること',
        );

        // 旧実装が出力していた 0 / 1 も受理すること
        for (const [value, expected] of [[0, false], [1, true]]) {
            const muxer = new wasm.Mp4FileMuxer(0);
            try {
                muxer.appendSample(
                    JSON.stringify({
                        track_kind: 'video',
                        keyframe: true,
                        timescale: 90000,
                        duration: 3000,
                        composition_time_offset: null,
                        data_offset: muxer.initialBoxes().length,
                        data_size: VIDEO_FRAME.length,
                        sample_entry: { ...VP08_ENTRY, videoFullRangeFlag: value },
                    }),
                );
                assert.equal(
                    muxer.finalize(),
                    undefined,
                    `${value} を受理すること (${expected})`,
                );
            } finally {
                muxer.free();
            }
        }
    } finally {
        demuxer.free();
    }
});

test('fMP4 のメディアセグメントを mux して demux できる', () => {
    // 映像と音声を交互に並べ、muxer がトラック単位に並べ替えることを確認する
    const metadata = [
        {
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: true,
            composition_time_offset: null,
            data_size: VIDEO_FRAME.length,
            sample_entry: AVC1_ENTRY,
        },
        {
            track_kind: 'audio',
            timescale: 48000,
            duration: 960,
            keyframe: true,
            composition_time_offset: null,
            data_size: AUDIO_FRAME.length,
            sample_entry: OPUS_ENTRY,
        },
        {
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: false,
            composition_time_offset: null,
            data_size: VIDEO_FRAME.length,
        },
        {
            track_kind: 'audio',
            timescale: 48000,
            duration: 960,
            keyframe: true,
            composition_time_offset: null,
            data_size: AUDIO_FRAME.length,
        },
    ];
    const sampleData = new Uint8Array([
        ...VIDEO_FRAME,
        ...AUDIO_FRAME,
        ...VIDEO_FRAME,
        ...AUDIO_FRAME,
    ]);

    const muxer = new wasm.Fmp4SegmentMuxer(0);
    let segment;
    let initSegment;
    try {
        segment = muxer.createMediaSegment(JSON.stringify(metadata), sampleData);
        initSegment = muxer.initSegment();
    } finally {
        muxer.free();
    }

    const demuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        demuxer.handleInitSegment(initSegment);
        const tracks = JSON.parse(demuxer.tracks());
        assert.equal(tracks.length, 2);

        const samples = JSON.parse(demuxer.handleMediaSegment(segment));
        assert.equal(samples.length, 4, 'サンプル数が 4 であること');

        // 並べ替え後も各サンプルのペイロードが元のデータと一致すること
        const videoSamples = samples.filter((sample) => sample.data_size === VIDEO_FRAME.length);
        const audioSamples = samples.filter((sample) => sample.data_size === AUDIO_FRAME.length);
        assert.equal(videoSamples.length, 2);
        assert.equal(audioSamples.length, 2);
        for (const sample of samples) {
            const payload = segment.subarray(
                sample.data_offset,
                sample.data_offset + sample.data_size,
            );
            assert.ok(
                payload.every((byte, index) => byte === (sample.data_size === VIDEO_FRAME.length ? VIDEO_FRAME[index] : AUDIO_FRAME[index])),
                'ペイロードが壊れていないこと',
            );
        }
    } finally {
        demuxer.free();
    }
});

test('sidx が最初のトラックとメディアセグメントの範囲を参照する', () => {
    const metadata = [
        {
            track_kind: 'audio',
            timescale: 48000,
            duration: 960,
            keyframe: true,
            composition_time_offset: null,
            data_size: AUDIO_FRAME.length,
            sample_entry: OPUS_ENTRY,
        },
        {
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: true,
            composition_time_offset: null,
            data_size: VIDEO_FRAME.length,
            sample_entry: AVC1_ENTRY,
        },
    ];
    const sampleData = new Uint8Array([...AUDIO_FRAME, ...VIDEO_FRAME]);
    const muxer = new wasm.Fmp4SegmentMuxer(0);
    const demuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        const segment = Buffer.from(muxer.createMediaSegmentWithSidx(JSON.stringify(metadata), sampleData));
        demuxer.handleInitSegment(muxer.initSegment());
        const audio = JSON.parse(demuxer.tracks()).find((track) => track.kind === 'audio');
        assert.ok(audio, '初期化セグメントに音声トラックがあること');

        const sidxSize = segment.readUInt32BE(0);
        assert.equal(segment.toString('ascii', 4, 8), 'sidx');
        assert.equal(segment.toString('ascii', sidxSize + 4, sidxSize + 8), 'moof');
        // ISO/IEC 14496-12 8.16.3 の version 0 の配置で参照情報を読む。
        assert.equal(segment.readUInt8(8), 0);
        assert.equal(segment.readUInt32BE(12), audio.track_id);
        assert.equal(segment.readUInt32BE(16), 48000);
        assert.equal(segment.readUInt16BE(30), 1);
        // 参照先には sidx 自体を含まず、moof と mdat を含む。
        assert.equal(segment.readUInt32BE(32), segment.length - sidxSize);
        assert.equal(segment.readUInt32BE(36), 960);
    } finally {
        demuxer.free();
        muxer.free();
    }
});

test('Fmp4SegmentMuxer は styp と pssh を出力し demux で取得できる', () => {
    const pssh = {
        version: 0,
        systemId: [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
        kids: [],
        data: [1, 2, 3, 4],
    };
    const styp = {
        majorBrand: 'cmfs',
        minorVersion: 0,
        compatibleBrands: ['cmfs', 'iso6'],
    };
    const metadata = [
        {
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: true,
            composition_time_offset: null,
            data_size: VIDEO_FRAME.length,
            sample_entry: AVC1_ENTRY,
        },
    ];

    const muxer = wasm.Fmp4SegmentMuxer.withOptions(
        JSON.stringify({ psshBoxes: [pssh], styp }),
    );
    let segment;
    let initSegment;
    try {
        segment = muxer.createMediaSegment(JSON.stringify(metadata), VIDEO_FRAME);
        initSegment = muxer.initSegment();
    } finally {
        muxer.free();
    }

    const segmentDemuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        segmentDemuxer.handleInitSegment(initSegment);
        assert.deepEqual(JSON.parse(segmentDemuxer.psshBoxes()), [pssh]);
        assert.equal(segmentDemuxer.styp(), undefined);
        const samples = JSON.parse(segmentDemuxer.handleMediaSegment(segment));
        assert.equal(samples.length, 1);
        assert.deepEqual(JSON.parse(segmentDemuxer.styp()), styp);
    } finally {
        segmentDemuxer.free();
    }

    // fMP4 ファイル全体からも pssh を取得できること
    const file = new Uint8Array(initSegment.length + segment.length);
    file.set(initSegment, 0);
    file.set(segment, initSegment.length);
    const fileDemuxer = new wasm.Fmp4FileDemuxer();
    try {
        for (;;) {
            const requiredJson = fileDemuxer.requiredInput();
            if (requiredJson === undefined) {
                break;
            }
            const required = JSON.parse(requiredJson);
            const size = required.size ?? file.length - required.position;
            fileDemuxer.handleInput(
                required.position,
                file.subarray(required.position, required.position + size),
            );
        }
        assert.deepEqual(JSON.parse(fileDemuxer.psshBoxes()), [pssh]);
    } finally {
        fileDemuxer.free();
    }
});

test('Fmp4SegmentMuxer withOptions で CMAF の styp を出力できる', () => {
    const metadata = [
        {
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: true,
            composition_time_offset: null,
            data_size: VIDEO_FRAME.length,
            sample_entry: AVC1_ENTRY,
        },
    ];
    const muxer = wasm.Fmp4SegmentMuxer.withOptions(JSON.stringify({ cmaf: 'cmfc' }));
    let segment;
    let initSegment;
    try {
        segment = muxer.createMediaSegment(JSON.stringify(metadata), VIDEO_FRAME);
        initSegment = muxer.initSegment();
    } finally {
        muxer.free();
    }

    const demuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        demuxer.handleInitSegment(initSegment);
        demuxer.handleMediaSegment(segment);
        const styp = JSON.parse(demuxer.styp());
        assert.equal(styp.majorBrand, 'cmfs');
        assert.ok(styp.compatibleBrands.includes('cmfs'));
    } finally {
        demuxer.free();
    }
});

test('encv とサンプル暗号化情報を mux して demux できる', () => {
    const encryptionInfo = {
        iv: [1, 2, 3, 4, 5, 6, 7, 8],
        subsamples: [],
        kid: null,
        constantIv: null,
    };
    const metadata = [
        {
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: true,
            composition_time_offset: null,
            data_size: VIDEO_FRAME.length,
            sample_entry: ENCV_ENTRY,
            encryption_info: encryptionInfo,
        },
    ];
    const muxer = new wasm.Fmp4SegmentMuxer(0);
    let segment;
    let initSegment;
    try {
        segment = muxer.createMediaSegment(JSON.stringify(metadata), VIDEO_FRAME);
        initSegment = muxer.initSegment();
    } finally {
        muxer.free();
    }

    const demuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        demuxer.handleInitSegment(initSegment);
        const samples = JSON.parse(demuxer.handleMediaSegment(segment));
        assert.equal(samples.length, 1);
        assert.equal(samples[0].sample_entry.kind, 'encv');
        assert.deepEqual(samples[0].encryption_info, encryptionInfo);
    } finally {
        demuxer.free();
    }
});

test('enca とサンプル暗号化情報を mux して demux できる', () => {
    const encryptionInfo = {
        iv: [11, 12, 13, 14, 15, 16, 17, 18],
        subsamples: [],
        kid: null,
        constantIv: null,
    };
    const metadata = [
        {
            track_kind: 'audio',
            timescale: 48000,
            duration: 960,
            keyframe: true,
            composition_time_offset: null,
            data_size: AUDIO_FRAME.length,
            sample_entry: ENCA_ENTRY,
            encryption_info: encryptionInfo,
        },
    ];
    const muxer = new wasm.Fmp4SegmentMuxer(0);
    let segment;
    let initSegment;
    try {
        segment = muxer.createMediaSegment(JSON.stringify(metadata), AUDIO_FRAME);
        initSegment = muxer.initSegment();
    } finally {
        muxer.free();
    }

    const demuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        demuxer.handleInitSegment(initSegment);
        const samples = JSON.parse(demuxer.handleMediaSegment(segment));
        assert.equal(samples.length, 1);
        assert.equal(samples[0].sample_entry.kind, 'enca');
        assert.deepEqual(samples[0].encryption_info, encryptionInfo);
    } finally {
        demuxer.free();
    }
});

test('Fmp4SegmentDemuxer はファイルオフセット付きでもメディアセグメントを読める', () => {
    const metadata = [
        {
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: true,
            composition_time_offset: null,
            data_size: VIDEO_FRAME.length,
            sample_entry: AVC1_ENTRY,
        },
    ];
    const muxer = new wasm.Fmp4SegmentMuxer(0);
    let segment;
    let initSegment;
    try {
        segment = muxer.createMediaSegment(JSON.stringify(metadata), VIDEO_FRAME);
        initSegment = muxer.initSegment();
    } finally {
        muxer.free();
    }

    const demuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        demuxer.handleInitSegment(initSegment);
        const samples = JSON.parse(demuxer.handleMediaSegmentWithFileOffset(segment, 0));
        assert.equal(samples.length, 1);
    } finally {
        demuxer.free();
    }
});

test('Mp4FileMuxer は保護されたサンプルエントリーを拒否し平文で再投入できる', () => {
    const cases = [
        {
            label: 'encv',
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            protectedEntry: ENCV_ENTRY,
            plainEntry: AVC1_ENTRY,
        },
        {
            label: 'enca',
            track_kind: 'audio',
            timescale: 48000,
            duration: 960,
            protectedEntry: ENCA_ENTRY,
            plainEntry: OPUS_ENTRY,
        },
    ];
    for (const testCase of cases) {
        const muxer = new wasm.Mp4FileMuxer(0);
        try {
            const dataOffset = muxer.initialBoxes().length;
            const baseSample = {
                track_kind: testCase.track_kind,
                keyframe: true,
                timescale: testCase.timescale,
                duration: testCase.duration,
                composition_time_offset: null,
                data_offset: dataOffset,
                data_size: 1,
            };
            // encryption_info がなくても保護されたサンプルエントリーは拒否する
            assert.throws(
                () =>
                    muxer.appendSample(
                        JSON.stringify({
                            ...baseSample,
                            sample_entry: testCase.protectedEntry,
                        }),
                    ),
                /Mp4FileMuxer does not support protected sample entries/,
                `${testCase.label} が保護されたサンプルエントリーとして拒否される`,
            );
            // 拒否したサンプルは追加済みサンプル数に数えられず、確定できない
            assert.throws(
                () => muxer.finalize(),
                /no samples have been appended/,
                `${testCase.label} の拒否が追加済みサンプル数を変えない`,
            );
            // encryption_info を指定した平文サンプルも拒否される
            assert.throws(
                () =>
                    muxer.appendSample(
                        JSON.stringify({
                            ...baseSample,
                            sample_entry: testCase.plainEntry,
                            encryption_info: {
                                iv: [1, 2, 3, 4, 5, 6, 7, 8],
                                subsamples: [],
                                kid: null,
                                constantIv: null,
                            },
                        }),
                    ),
                /Mp4FileMuxer does not support encrypted samples/,
                `${testCase.label} が暗号化情報付きサンプルとして拒否される`,
            );
            // 拒否後も同じ data_offset で平文のサンプルエントリーを再投入できる
            muxer.appendSample(
                JSON.stringify({
                    ...baseSample,
                    sample_entry: testCase.plainEntry,
                }),
            );
            muxer.finalize();
        } finally {
            muxer.free();
        }
    }
});

const OUTPUT_LIMIT_SAMPLE_COUNT = 32_768;
const OUTPUT_LIMIT_JSON_BYTES = 8 * 1024 * 1024;
const OUTPUT_LIMIT_STYP = {
    majorBrand: 'cmfs',
    minorVersion: 0,
    compatibleBrands: ['cmfs', 'iso6'],
};

/** 指定件数の映像サンプルを持つメディアセグメントと初期化セグメントを作る */
function buildVideoSegmentWithCount(count, styp = null) {
    return buildVideoSegment(wasm.Fmp4SegmentMuxer, count, styp);
}

/** 指定長の ASCII パディングを wvtt の config に持つ字幕セグメントを作る */
function buildSubtitleSegmentWithPad(padLength, duration, styp = null) {
    const config = `WEBVTT\n"あ"${'A'.repeat(padLength)}`;
    const metadata = [
        {
            track_kind: 'subtitle',
            timescale: 1000,
            duration,
            keyframe: true,
            composition_time_offset: null,
            data_size: 1,
            sample_entry: { kind: 'wvtt', config },
        },
    ];
    const metadataJson = JSON.stringify(metadata);
    // 出力長の境界を作る config でも、入力 JSON が 8 MiB 以下に収まることを確認する
    assert.ok(
        Buffer.byteLength(metadataJson, 'utf8') <= OUTPUT_LIMIT_JSON_BYTES,
        '入力 JSON が上限内である',
    );
    const muxer = styp
        ? wasm.Fmp4SegmentMuxer.withOptions(JSON.stringify({ styp }))
        : new wasm.Fmp4SegmentMuxer(0);
    try {
        const mediaSegment = muxer.createMediaSegment(
            metadataJson,
            new Uint8Array([0]),
        );
        return { initSegment: muxer.initSegment(), mediaSegment };
    } finally {
        muxer.free();
    }
}

/** 字幕 1 件の出力 JSON がちょうど 8 MiB になる ASCII パディング長を返す */
function determineSubtitlePadLength() {
    const basePad = 1000;
    const { initSegment, mediaSegment } = buildSubtitleSegmentWithPad(basePad, 1000);
    const demuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        demuxer.handleInitSegment(initSegment);
        const output = demuxer.handleMediaSegment(mediaSegment);
        return basePad + OUTPUT_LIMIT_JSON_BYTES - Buffer.byteLength(output, 'utf8');
    } finally {
        demuxer.free();
    }
}

/** 2 つのメソッドを同じ引数で呼び分ける */
function callHandleMediaSegment(method, demuxer, segment) {
    if (method === 'withFileOffset') {
        return demuxer.handleMediaSegmentWithFileOffset(segment, 0);
    }
    return demuxer.handleMediaSegment(segment);
}

/**
 * moof 内の tfdt ボックスを除き、moof と traf のサイズ、trun の data_offset を詰める
 *
 * 1 トラック、暗号化なしで、tfhd が default-base-is-moof かつ base_data_offset なし、
 * trun に data_offset がある muxer 出力を想定する。
 */
function removeTfdt(segment) {
    const bytes = new Uint8Array(segment);
    const view = new DataView(bytes.buffer);
    const moofSize = view.getUint32(0);
    assert.equal(String.fromCharCode(...bytes.subarray(4, 8)), 'moof');
    let offset = 8;
    while (offset < moofSize) {
        const size = view.getUint32(offset);
        const type = String.fromCharCode(...bytes.subarray(offset + 4, offset + 8));
        if (type === 'traf') {
            let childOffset = offset + 8;
            let tfdtOffset = -1;
            let tfdtSize = 0;
            const trunOffsets = [];
            while (childOffset < offset + size) {
                const childSize = view.getUint32(childOffset);
                const childType = String.fromCharCode(
                    ...bytes.subarray(childOffset + 4, childOffset + 8),
                );
                if (childType === 'tfdt') {
                    tfdtOffset = childOffset;
                    tfdtSize = childSize;
                } else if (childType === 'trun') {
                    // trun の flags に data_offset があれば、その位置を記録する
                    const flags =
                        (bytes[childOffset + 9] << 16) |
                        (bytes[childOffset + 10] << 8) |
                        bytes[childOffset + 11];
                    if ((flags & 0x000001) !== 0) {
                        trunOffsets.push(childOffset + 16);
                    }
                }
                childOffset += childSize;
            }
            if (tfdtOffset >= 0) {
                const end = tfdtOffset + tfdtSize;
                const result = new Uint8Array(bytes.length - tfdtSize);
                result.set(bytes.subarray(0, tfdtOffset), 0);
                result.set(bytes.subarray(end), tfdtOffset);
                const resultView = new DataView(result.buffer);
                resultView.setUint32(0, moofSize - tfdtSize);
                resultView.setUint32(offset, size - tfdtSize);
                for (const trunOffset of trunOffsets) {
                    const newOffset = trunOffset > tfdtOffset ? trunOffset - tfdtSize : trunOffset;
                    resultView.setInt32(
                        newOffset,
                        view.getInt32(trunOffset) - tfdtSize,
                    );
                }
                return result;
            }
        }
        offset += size;
    }
    throw new Error('tfdt ボックスが見つからない');
}

test('Fmp4SegmentDemuxer は出力サンプル数の上限ちょうどを受理し 1 件超過を拒否する', () => {
    // 先頭サンプルだけ sample_entry を持ち、2 件目以降は省略されることを確認する
    const exact = buildVideoSegmentWithCount(OUTPUT_LIMIT_SAMPLE_COUNT);
    // muxer の入力 samples は 32,768 件までなので、1 件超過のセグメントは
    // サンプル行を持たない trun で直接組み立てる
    const over = buildCountOnlyVideoSegment(wasm.Fmp4SegmentMuxer, OUTPUT_LIMIT_SAMPLE_COUNT + 1);
    for (const method of ['handleMediaSegment', 'withFileOffset']) {
        const exactDemuxer = new wasm.Fmp4SegmentDemuxer();
        try {
            exactDemuxer.handleInitSegment(exact.initSegment);
            const samples = JSON.parse(
                callHandleMediaSegment(method, exactDemuxer, exact.mediaSegment),
            );
            assert.equal(samples.length, OUTPUT_LIMIT_SAMPLE_COUNT);
            assert.equal(samples[0].sample_entry.kind, 'avc1');
            assert.equal(samples[1].sample_entry, undefined, '2 件目以降は sample_entry を省略する');
            assert.equal(samples[1].timestamp, 3000);
        } finally {
            exactDemuxer.free();
        }

        const overDemuxer = new wasm.Fmp4SegmentDemuxer();
        try {
            overDemuxer.handleInitSegment(over.initSegment);
            assert.throws(
                () => callHandleMediaSegment(method, overDemuxer, over.mediaSegment),
                /sample count exceeds output limit/,
            );
        } finally {
            overDemuxer.free();
        }
    }
});

test('Fmp4SegmentDemuxer は出力 JSON 長の上限ちょうどを受理し 1 バイト超過を拒否する', () => {
    // wvtt の config に改行、引用符、日本語を含め、ASCII パディングで UTF-8 出力長を調整する
    const padLength = determineSubtitlePadLength();
    const exact = buildSubtitleSegmentWithPad(padLength, 1000);
    const over = buildSubtitleSegmentWithPad(padLength + 1, 1000);
    for (const method of ['handleMediaSegment', 'withFileOffset']) {
        const exactDemuxer = new wasm.Fmp4SegmentDemuxer();
        try {
            exactDemuxer.handleInitSegment(exact.initSegment);
            const output = callHandleMediaSegment(method, exactDemuxer, exact.mediaSegment);
            assert.equal(Buffer.byteLength(output, 'utf8'), OUTPUT_LIMIT_JSON_BYTES);
            const samples = JSON.parse(output);
            assert.equal(samples.length, 1);
            assert.ok(samples[0].sample_entry.config.includes('\n"あ"'));
        } finally {
            exactDemuxer.free();
        }

        const overDemuxer = new wasm.Fmp4SegmentDemuxer();
        try {
            overDemuxer.handleInitSegment(over.initSegment);
            assert.throws(
                () => callHandleMediaSegment(method, overDemuxer, over.mediaSegment),
                /sample JSON exceeds output limit/,
            );
        } finally {
            overDemuxer.free();
        }
    }
});

test('Fmp4SegmentDemuxer は出力上限超過時に styp と次のセグメントの状態を変えない', () => {
    // 次の正常なセグメントから tfdt を外し、累積 DTS の状態が失敗で進まないことを比較する
    // muxer の入力 samples は 32,768 件までなので、1 件超過のセグメントは直接組み立てる
    const countOver = buildCountOnlyVideoSegment(
        wasm.Fmp4SegmentMuxer,
        OUTPUT_LIMIT_SAMPLE_COUNT + 1,
        OUTPUT_LIMIT_STYP,
    );
    const countNext = buildVideoSegmentWithCount(1);
    const padLength = determineSubtitlePadLength() + 1;
    const byteOver = buildSubtitleSegmentWithPad(padLength, 1000, OUTPUT_LIMIT_STYP);
    // 字幕は duration を 1,000 から 1 に短くすると同じ config でも 8 MiB 未満に収まる
    const byteNext = buildSubtitleSegmentWithPad(padLength, 1);
    const cases = [
        {
            name: 'サンプル数超過',
            initSegment: countOver.initSegment,
            failedSegment: countOver.mediaSegment,
            nextSegment: removeTfdt(countNext.mediaSegment),
            pattern: /sample count exceeds output limit/,
        },
        {
            name: 'JSON 長超過',
            initSegment: byteOver.initSegment,
            failedSegment: byteOver.mediaSegment,
            nextSegment: removeTfdt(byteNext.mediaSegment),
            pattern: /sample JSON exceeds output limit/,
        },
    ];

    for (const testCase of cases) {
        for (const method of ['handleMediaSegment', 'withFileOffset']) {
            const control = new wasm.Fmp4SegmentDemuxer();
            const failing = new wasm.Fmp4SegmentDemuxer();
            try {
                control.handleInitSegment(testCase.initSegment);
                failing.handleInitSegment(testCase.initSegment);
                const stypBefore = control.styp();
                assert.throws(
                    () => callHandleMediaSegment(method, failing, testCase.failedSegment),
                    testCase.pattern,
                    `${testCase.name} (${method}) が例外になる`,
                );
                assert.equal(
                    failing.styp(),
                    stypBefore,
                    `${testCase.name} (${method}) で styp が変わらない`,
                );
                const controlSamples = JSON.parse(
                    callHandleMediaSegment(method, control, testCase.nextSegment),
                );
                const failingSamples = JSON.parse(
                    callHandleMediaSegment(method, failing, testCase.nextSegment),
                );
                assert.equal(controlSamples.length, 1);
                assert.equal(failingSamples.length, 1);
                assert.equal(
                    failingSamples[0].timestamp,
                    controlSamples[0].timestamp,
                    `${testCase.name} (${method}) で次の timestamp が変わらない`,
                );
                assert.deepEqual(
                    failingSamples[0].sample_entry,
                    controlSamples[0].sample_entry,
                    `${testCase.name} (${method}) で次の sample_entry が変わらない`,
                );
            } finally {
                control.free();
                failing.free();
            }
        }
    }
});

test('Fmp4SegmentDemuxer は fileOffset を出力上限より先に検証する', () => {
    // muxer の入力 samples は 32,768 件までなので、1 件超過のセグメントは直接組み立てる
    const over = buildCountOnlyVideoSegment(wasm.Fmp4SegmentMuxer, OUTPUT_LIMIT_SAMPLE_COUNT + 1);
    const demuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        demuxer.handleInitSegment(over.initSegment);
        // 出力上限を超えるセグメントでも、先に fileOffset の例外を返す
        assert.throws(
            () => demuxer.handleMediaSegmentWithFileOffset(over.mediaSegment, -1),
            /fileOffset/,
        );
    } finally {
        demuxer.free();
    }

    // 初期化前でも、コアの InvalidState より先に fileOffset の例外を返す
    const uninitialized = new wasm.Fmp4SegmentDemuxer();
    try {
        assert.throws(
            () => uninitialized.handleMediaSegmentWithFileOffset(over.mediaSegment, -1),
            /fileOffset/,
        );
    } finally {
        uninitialized.free();
    }
});

test('Fmp4SegmentDemuxer はコアのエラーを出力上限より先に返す', () => {
    // muxer の入力 samples は 32,768 件までなので、1 件超過のセグメントは直接組み立てる
    const over = buildCountOnlyVideoSegment(wasm.Fmp4SegmentMuxer, OUTPUT_LIMIT_SAMPLE_COUNT + 1);
    // 入力末尾に宣言サイズだけがある壊れたボックスを追加し、コアにエラーを起こさせる
    const malformed = new Uint8Array(over.mediaSegment.length + 4);
    malformed.set(over.mediaSegment, 0);
    malformed.set([0, 0, 0, 100], over.mediaSegment.length);
    const demuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        demuxer.handleInitSegment(over.initSegment);
        assert.throws(
            () => demuxer.handleMediaSegment(malformed),
            /failed to handle media segment/,
        );
    } finally {
        demuxer.free();
    }
});

test('ファイル種別を判定できる', () => {
    for (const [fileName, expected] of [
        ['black-h264-video.mp4', 'mp4'],
        ['black-h264-fmp4.mp4', 'fragmented-mp4'],
    ]) {
        const bytes = readTestData(fileName);
        const detector = new wasm.Mp4FileKindDetector();
        try {
            feedAllInput(detector, bytes);
            assert.equal(detector.fileKind(), expected, `${fileName} の判定`);
        } finally {
            detector.free();
        }
    }
});

test('seek は 1 秒未満の時刻も切り捨てない', () => {
    const bytes = readTestData('beep-opus-audio.mp4');

    // 0.5 秒を指す 2 通りの呼び方で同じサンプルに到達すること
    const timestamps = [];
    for (const [timestamp, timescale] of [[0.5, 1], [24000, 48000]]) {
        const demuxer = demuxFile(bytes).demuxer;
        try {
            demuxer.seek(timestamp, timescale);
            timestamps.push(JSON.parse(demuxer.nextSample()).timestamp);
        } finally {
            demuxer.free();
        }
    }
    assert.equal(timestamps[0], timestamps[1], '同じサンプルに到達すること');
    assert.ok(timestamps[0] > 0, '先頭より後ろにシークすること');
});

test('不正な数値引数は例外になる', () => {
    assert.throws(() => new wasm.Mp4FileMuxer(-1), /reservedMoovBoxSize/);
    assert.throws(() => new wasm.Mp4FileMuxer(Number.NaN), /reservedMoovBoxSize/);
    assert.throws(() => new wasm.Fmp4SegmentMuxer(-1), /creationTimestampSecs/);

    const muxer = new wasm.Mp4FileMuxer(0);
    try {
        assert.throws(() => muxer.advancePosition(-1), /size/);
        assert.throws(() => muxer.advancePosition(Number.NaN), /size/);
        assert.throws(() => muxer.appendSample('{}'), /failed to parse sample JSON/);
    } finally {
        muxer.free();
    }

    const demuxer = new wasm.Mp4FileDemuxer();
    try {
        assert.throws(() => demuxer.handleInput(-1, new Uint8Array(0)), /position/);
        assert.throws(() => demuxer.seek(-1, 48000), /timestamp/);
        assert.throws(() => demuxer.seek(1, 0.5), /timescale/);
    } finally {
        demuxer.free();
    }
});

test('深すぎる JSON は trap せず例外になり、インスタンスは使えるままである', () => {
    const deep = '['.repeat(200) + ']'.repeat(200);
    const json = `{"track_kind":"audio","keyframe":true,"timescale":48000,"duration":960,"x":${deep}}`;
    const muxer = new wasm.Mp4FileMuxer(0);
    try {
        assert.throws(() => muxer.appendSample(json), /nesting depth/);
    } finally {
        muxer.free();
    }
    // trap していれば version() が失敗する
    assert.equal(wasm.version(), readRootVersion());
});

test('ビット幅を超えるサンプルエントリーは例外になる', () => {
    const muxer = new wasm.Mp4FileMuxer(0);
    try {
        assert.throws(
            () =>
                muxer.appendSample(
                    JSON.stringify({
                        track_kind: 'video',
                        keyframe: true,
                        timescale: 48000,
                        duration: 960,
                        composition_time_offset: null,
                        data_offset: muxer.initialBoxes().length,
                        data_size: 1,
                        sample_entry: { ...AVC1_ENTRY, lengthSizeMinusOne: 4 },
                    }),
                ),
            /lengthSizeMinusOne must be less than/,
        );
    } finally {
        muxer.free();
    }
});

test('seek は 44100 のサンプル境界でも 1 サンプル前にずれない', () => {
    const bytes = readTestData('beep-aac-audio.mp4');
    const { demuxer } = demuxFile(bytes);
    try {
        // 1024 / 2048 / 3072 は AAC のサンプル境界
        for (const target of [1024, 2048, 3072]) {
            demuxer.seek(target, 44100);
            assert.equal(
                JSON.parse(demuxer.nextSample()).timestamp,
                target,
                `seek(${target}, 44100)`,
            );
        }
    } finally {
        demuxer.free();
    }
});

test('hvc1 の arrayCompleteness は 1 のまま往復する', () => {
    const { demuxer, samples } = demuxFile(readTestData('black-h265-hvc1-video.mp4'));
    try {
        const entry = samples[0].sample_entry;
        const parameterSets = entry.naluArrays.filter((array) =>
            [32, 33, 34].includes(array.naluType),
        );
        assert.ok(parameterSets.length > 0, 'パラメータセットの配列があること');
        for (const array of parameterSets) {
            assert.equal(array.arrayCompleteness, 1, `naluType ${array.naluType}`);
        }

        const muxed = muxToBytes([
            {
                metadata: {
                    track_kind: 'video',
                    keyframe: true,
                    timescale: 48000,
                    duration: 960,
                    composition_time_offset: null,
                    sample_entry: entry,
                },
                data: new Uint8Array(samples[0].data_size),
            },
        ]);
        const roundtrip = demuxFile(muxed);
        try {
            assert.deepEqual(roundtrip.samples[0].sample_entry, entry);
        } finally {
            roundtrip.demuxer.free();
        }
    } finally {
        demuxer.free();
    }
});

test('種別判定器は不正な入力でその場で例外を投げる', () => {
    const bytes = readTestData('black-h264-video.mp4');
    const detector = new wasm.Mp4FileKindDetector();
    try {
        assert.throws(
            () => detector.handleInput(0, bytes.subarray(0, 4)),
            /failed to handle input/,
        );
    } finally {
        detector.free();
    }
});

test('finalize まで待たずに拒否すべき入力は appendSample で例外になる', () => {
    const cases = [
        // 高プロファイルの avc1 で拡張フィールドを省略
        {
            track_kind: 'video',
            sample_entry: {
                kind: 'avc1',
                width: 640,
                height: 480,
                avcProfileIndication: 100,
                profileCompatibility: 0,
                avcLevelIndication: 40,
                lengthSizeMinusOne: 3,
                sps: [[1]],
                pps: [[2]],
            },
        },
        // ctts で表現できないコンポジション時間オフセット
        {
            track_kind: 'video',
            composition_time_offset: -2147483649,
            sample_entry: AVC1_ENTRY,
        },
        // hvcC の NALU 長は 16 ビット
        {
            track_kind: 'video',
            sample_entry: {
                kind: 'hev1',
                width: 640,
                height: 480,
                generalProfileSpace: 0,
                generalTierFlag: 0,
                generalProfileIdc: 2,
                generalProfileCompatibilityFlags: 1610612736,
                generalConstraintIndicatorFlags: 193514046488576,
                generalLevelIdc: 120,
                chromaFormatIdc: 1,
                bitDepthLumaMinus8: 0,
                bitDepthChromaMinus8: 0,
                minSpatialSegmentationIdc: 0,
                parallelismType: 0,
                avgFrameRate: 0,
                constantFrameRate: 0,
                numTemporalLayers: 1,
                temporalIdNested: 0,
                lengthSizeMinusOne: 3,
                naluArrays: [
                    { naluType: 32, arrayCompleteness: 0, units: [new Array(65536).fill(0)] },
                ],
            },
        },
        // SPS の個数上限は 31
        {
            track_kind: 'video',
            sample_entry: {
                ...AVC1_ENTRY,
                sps: Array.from({ length: 32 }, () => [1]),
            },
        },
        // NALU 配列の個数上限は 255
        {
            track_kind: 'video',
            sample_entry: {
                kind: 'hev1',
                width: 640,
                height: 480,
                generalProfileSpace: 0,
                generalTierFlag: 0,
                generalProfileIdc: 2,
                generalProfileCompatibilityFlags: 1610612736,
                generalConstraintIndicatorFlags: 193514046488576,
                generalLevelIdc: 120,
                chromaFormatIdc: 1,
                bitDepthLumaMinus8: 0,
                bitDepthChromaMinus8: 0,
                minSpatialSegmentationIdc: 0,
                parallelismType: 0,
                avgFrameRate: 0,
                constantFrameRate: 0,
                numTemporalLayers: 1,
                temporalIdNested: 0,
                lengthSizeMinusOne: 3,
                naluArrays: Array.from({ length: 256 }, () => ({
                    naluType: 32,
                    arrayCompleteness: 0,
                    units: [[0]],
                })),
            },
        },
    ];

    for (const entry of cases) {
        const muxer = new wasm.Mp4FileMuxer(0);
        try {
            assert.throws(
                () =>
                    muxer.appendSample(
                        JSON.stringify({
                            keyframe: true,
                            timescale: 48000,
                            duration: 960,
                            composition_time_offset: null,
                            data_offset: muxer.initialBoxes().length,
                            data_size: 1,
                            ...entry,
                        }),
                    ),
                /failed to parse sample JSON/,
            );
        } finally {
            muxer.free();
        }
    }
});

test('hev1 と hvc1 の units 合計は上限ちょうどまで受理し 1 件超過を拒否する', () => {
    // 5 配列 × 65,535 件 = 327,675 件。各要素は空配列にする
    const fullUnits = Array.from({ length: 65535 }, () => []);
    const makeEntry = (kind, extraUnit) => ({
        kind,
        width: 640,
        height: 480,
        generalProfileSpace: 0,
        generalTierFlag: 0,
        generalProfileIdc: 2,
        generalProfileCompatibilityFlags: 1610612736,
        generalConstraintIndicatorFlags: 193514046488576,
        generalLevelIdc: 120,
        chromaFormatIdc: 1,
        bitDepthLumaMinus8: 0,
        bitDepthChromaMinus8: 0,
        minSpatialSegmentationIdc: 0,
        parallelismType: 0,
        avgFrameRate: 0,
        constantFrameRate: 0,
        numTemporalLayers: 1,
        temporalIdNested: 0,
        lengthSizeMinusOne: 3,
        naluArrays: [
            ...Array.from({ length: 5 }, () => ({
                naluType: 39,
                arrayCompleteness: 0,
                units: fullUnits,
            })),
            // 上限を 1 件超える場合は 6 配列目に、変換できない要素を 1 個持たせる。
            // 総数検査が要素の変換より先に働くことも確認できる
            ...(extraUnit
                ? [{ naluType: 39, arrayCompleteness: 0, units: [[256]] }]
                : []),
        ],
    });

    for (const kind of ['hev1', 'hvc1']) {
        const atLimitEntry = makeEntry(kind, false);
        const atLimitSample = {
            track_kind: 'video',
            keyframe: true,
            timescale: 48000,
            duration: 960,
            composition_time_offset: null,
            data_offset: 0,
            data_size: 1,
            sample_entry: atLimitEntry,
        };
        const muxer = new wasm.Mp4FileMuxer(0);
        try {
            atLimitSample.data_offset = muxer.initialBoxes().length;
            const atLimitJson = JSON.stringify(atLimitSample);
            const atLimitJsonBytes = Buffer.byteLength(atLimitJson, 'utf8');
            assert.ok(
                atLimitJsonBytes <= 8 * 1024 * 1024,
                `${kind} の上限ちょうどのサンプル JSON が 8 MiB 以内に収まること (実際は ${atLimitJsonBytes} バイト)`,
            );
            muxer.appendSample(atLimitJson);
        } finally {
            muxer.free();
        }

        const overLimitSample = {
            ...atLimitSample,
            sample_entry: makeEntry(kind, true),
        };
        const overLimitMuxer = new wasm.Mp4FileMuxer(0);
        try {
            overLimitSample.data_offset = overLimitMuxer.initialBoxes().length;
            assert.throws(
                () => overLimitMuxer.appendSample(JSON.stringify(overLimitSample)),
                /failed to parse sample JSON: .*at most 327675 \(count so far 327676\)/,
                `${kind} の units 合計が上限を 1 件超えると拒否されること`,
            );
        } finally {
            overLimitMuxer.free();
        }
    }
});

test('sidx の時間があふれる場合は内部状態を進めない', () => {
    const muxer = new wasm.Fmp4SegmentMuxer(0);
    try {
        const overflow = [
            {
                track_kind: 'video',
                timescale: 90000,
                duration: 0xffffffff,
                keyframe: true,
                composition_time_offset: null,
                data_size: VIDEO_FRAME.length,
                sample_entry: AVC1_ENTRY,
            },
            {
                track_kind: 'video',
                timescale: 90000,
                duration: 0xffffffff,
                keyframe: true,
                composition_time_offset: null,
                data_size: VIDEO_FRAME.length,
            },
        ];
        assert.throws(
            () =>
                muxer.createMediaSegmentWithSidx(
                    JSON.stringify(overflow),
                    new Uint8Array(VIDEO_FRAME.length * 2),
                ),
            /subsegment_duration/,
        );

        // 失敗したセグメントの時刻が進んでいないこと
        const good = [
            {
                track_kind: 'video',
                timescale: 90000,
                duration: 3000,
                keyframe: true,
                composition_time_offset: null,
                data_size: VIDEO_FRAME.length,
                sample_entry: AVC1_ENTRY,
            },
        ];
        const segment = muxer.createMediaSegment(JSON.stringify(good), VIDEO_FRAME);
        const init = muxer.initSegment();

        const demuxer = new wasm.Fmp4SegmentDemuxer();
        try {
            demuxer.handleInitSegment(init);
            const samples = JSON.parse(demuxer.handleMediaSegment(segment));
            assert.equal(samples[0].timestamp, 0);
        } finally {
            demuxer.free();
        }
    } finally {
        muxer.free();
    }
});

const CTTS_BASE = (muxer) => ({
    track_kind: 'video',
    timescale: 90000,
    duration: 3000,
    keyframe: true,
    data_offset: muxer.initialBoxes().length,
    data_size: 0,
    sample_entry: AVC1_ENTRY,
});

test('ctts の u32 値は finalize まで成功する', () => {
    const muxer = new wasm.Mp4FileMuxer(0);
    try {
        muxer.appendSample(
            JSON.stringify({ ...CTTS_BASE(muxer), composition_time_offset: 3000000000 }),
        );
        muxer.finalize();
    } finally {
        muxer.free();
    }
});

test('ctts の負値と i32 を超える値の混在は例外になる', () => {
    const muxer = new wasm.Mp4FileMuxer(0);
    try {
        muxer.appendSample(
            JSON.stringify({ ...CTTS_BASE(muxer), composition_time_offset: 3000000000 }),
        );
        // 負値を混ぜると ctts version 1 になり、u32 の値を表現できない
        assert.throws(
            () =>
                muxer.appendSample(
                    JSON.stringify({ ...CTTS_BASE(muxer), composition_time_offset: -1 }),
                ),
            /cannot mix/,
        );
    } finally {
        muxer.free();
    }
});

test('appendSample が失敗した場合は ctts の状態を汚さない', () => {
    const muxer = new wasm.Mp4FileMuxer(0);
    try {
        const base = {
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: true,
            data_offset: muxer.initialBoxes().length,
            data_size: 0,
        };
        // sample_entry を欠落させてコアの append を失敗させる
        assert.throws(
            () => muxer.appendSample(JSON.stringify({ ...base, composition_time_offset: 3000000000 })),
            /failed to append sample/,
        );
        // 失敗したサンプルは取り込まれていないため、負値はそのまま受理される
        muxer.appendSample(
            JSON.stringify({ ...base, composition_time_offset: -1, sample_entry: AVC1_ENTRY }),
        );
    } finally {
        muxer.free();
    }
});

test('不正な入力は handleInput で例外になる', () => {
    const bytes = readTestData('black-h264-video.mp4');
    const demuxer = new wasm.Mp4FileDemuxer();
    try {
        // 必要な位置と違うデータを渡す
        assert.throws(
            () => demuxer.handleInput(100, bytes.subarray(100, 140)),
            /failed to handle input/,
        );
    } finally {
        demuxer.free();
    }
});

test('メモリを枯渇させる引数は例外になる', () => {
    // faststart の予約サイズは 512 MiB まで
    assert.throws(
        () => new wasm.Mp4FileMuxer(513 * 1024 * 1024),
        /reservedMoovBoxSize must be at most 512 MiB/,
    );
    // 作成時刻は u64 に収まる範囲まで
    assert.throws(
        () => new wasm.Fmp4SegmentMuxer(2 ** 64 - 4096),
        /creationTimestampSecs is too large/,
    );
});

test('サンプルを追加せずに finalize すると例外になる', () => {
    const muxer = new wasm.Mp4FileMuxer(0);
    try {
        assert.throws(() => muxer.finalize(), /no samples have been appended/);
    } finally {
        muxer.free();
    }
});

test('fMP4 ファイルを Fmp4FileDemuxer で読める', () => {
    const { demuxer, tracks, samples } = demuxFmp4File(readTestData('black-h264-fmp4.mp4'));
    try {
        assert.equal(tracks.length, 1);
        assert.equal(samples.length, 1);
        assert.equal(samples[0].timestamp, 0);
        assert.equal(samples[0].track_id, tracks[0].track_id);
    } finally {
        demuxer.free();
    }
});

test('生成した fMP4 ファイルを Fmp4FileDemuxer で読める', () => {
    const muxer = new wasm.Fmp4SegmentMuxer(0);
    let initSegment;
    let first;
    let second;
    try {
        const metadata = (duration) => ({
            track_kind: 'video',
            timescale: 90000,
            duration,
            keyframe: true,
            composition_time_offset: null,
            data_size: VIDEO_FRAME.length,
            sample_entry: AVC1_ENTRY,
        });
        first = muxer.createMediaSegment(JSON.stringify([metadata(3000)]), VIDEO_FRAME);
        second = muxer.createMediaSegment(JSON.stringify([metadata(3000)]), VIDEO_FRAME);
        initSegment = muxer.initSegment();
    } finally {
        muxer.free();
    }

    const file = new Uint8Array([...initSegment, ...first, ...second]);
    const { demuxer, tracks, samples } = demuxFmp4File(file);
    try {
        assert.equal(tracks.length, 1);
        assert.equal(samples.length, 2);
        assert.deepEqual(
            samples.map((sample) => sample.timestamp),
            [0, 3000],
        );
    } finally {
        demuxer.free();
    }
});

test('prevSample は逆順にサンプルを返す', () => {
    // サンプルを読み進めるため、入力だけを供給してから使う
    const demuxer = new wasm.Mp4FileDemuxer();
    feedAllInput(demuxer, readTestData('beep-opus-audio.mp4'));
    try {
        const forward = [];
        for (let i = 0; i < 3; i++) {
            forward.push(JSON.parse(demuxer.nextSample()).timestamp);
        }
        const backward = [];
        for (let i = 0; i < 3; i++) {
            backward.push(JSON.parse(demuxer.prevSample()).timestamp);
        }
        assert.deepEqual(backward, [...forward].reverse());
        assert.equal(demuxer.prevSample(), undefined);
    } finally {
        demuxer.free();
    }
});

test('サンプル以外のデータを挟んでも mux できる', () => {
    const muxer = new wasm.Mp4FileMuxer(0);
    const chunks = [];
    let file;
    try {
        const initial = muxer.initialBoxes();
        chunks.push({ offset: 0, data: initial });
        const metadata = (offset, size) => ({
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: true,
            composition_time_offset: null,
            data_offset: offset,
            data_size: size,
            sample_entry: AVC1_ENTRY,
        });
        const first = new Uint8Array([1, 2, 3, 4]);
        chunks.push({ offset: initial.length, data: first });
        muxer.appendSample(JSON.stringify(metadata(initial.length, first.length)));

        // サンプル以外の 16 バイトを挟む
        muxer.advancePosition(16);
        const secondOffset = initial.length + first.length + 16;
        const second = new Uint8Array([5, 6, 7, 8]);
        chunks.push({ offset: secondOffset, data: second });
        muxer.appendSample(JSON.stringify(metadata(secondOffset, second.length)));

        muxer.finalize();
        for (;;) {
            const output = muxer.nextOutput();
            if (output === undefined) {
                break;
            }
            chunks.push({ offset: output.offset, data: output.takeData() });
            output.free();
        }
        file = assembleChunks(chunks);
    } finally {
        muxer.free();
    }

    const { demuxer, samples } = demuxFile(file);
    try {
        assert.equal(samples.length, 2);
        assert.deepEqual(
            samples.map((sample) => sample.data_size),
            [4, 4],
        );
    } finally {
        demuxer.free();
    }
});

test('fMP4 の mfra を出力できる', () => {
    const muxer = new wasm.Fmp4SegmentMuxer(0);
    let mfra;
    try {
        muxer.createMediaSegment(
            JSON.stringify([
                {
                    track_kind: 'video',
                    timescale: 90000,
                    duration: 3000,
                    keyframe: true,
                    composition_time_offset: null,
                    data_size: VIDEO_FRAME.length,
                    sample_entry: AVC1_ENTRY,
                },
            ]),
            VIDEO_FRAME,
        );
        mfra = muxer.mfra();
    } finally {
        muxer.free();
    }
    assert.ok(mfra.length > 0);
    assert.ok(Buffer.from(mfra).includes(Buffer.from('mfra')));
    assert.ok(Buffer.from(mfra).includes(Buffer.from('tfra')));
});

test('初期化セグメントを読む前の tracks は例外になる', () => {
    const demuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        assert.throws(() => demuxer.tracks(), /failed to get tracks/);
    } finally {
        demuxer.free();
    }
});

test('編集リスト（edts / elst）が demux → mux で保持される', () => {
    // 入力 movie timescale は 1000、出力は最長トラックの timescale になる。
    // segment_duration は出力側の movie timescale に換算される
    const cases = [
        ['beep-aac-audio.mp4', 'audio'],
        ['beep-flac-audio.mp4', 'audio'],
        ['beep-opus-audio.mp4', 'audio'],
        ['black-av1-video.mp4', 'video'],
        ['black-h264-video.mp4', 'video'],
        ['black-h265-hvc1-video.mp4', 'video'],
        ['black-h265-video.mp4', 'video'],
        ['black-vp9-video.mp4', 'video'],
    ];
    for (const [fileName, kind] of cases) {
        const input = readTestData(fileName);
        const { demuxer, tracks, samples } = demuxFile(input);
        try {
            assert.equal(tracks.length, 1, `${fileName} のトラック数`);
            assert.equal(tracks[0].kind, kind, `${fileName} の種別`);
            assert.equal(tracks[0].movie_timescale, 1000, `${fileName} の movie_timescale`);
            const editList = tracks[0].edit_list;
            assert.ok(editList, `${fileName} に edit_list があること`);
            assert.equal(editList.movie_timescale, 1000, `${fileName} の edit_list.movie_timescale`);
            assert.equal(
                editList.media_timescale,
                tracks[0].timescale,
                `${fileName} の edit_list.media_timescale`,
            );
            assert.ok(editList.entries.length > 0, `${fileName} のエントリー数`);

            // sample_entry は変更がない場合に省略されるため、直前の値を引き継ぐ
            const lastEntries = new Map();
            const muxSamples = samples.map((sample) => {
                const track = tracks.find((item) => item.track_id === sample.track_id);
                if (sample.sample_entry !== undefined) {
                    lastEntries.set(sample.track_id, sample.sample_entry);
                }
                return {
                    metadata: {
                        track_kind: track.kind,
                        keyframe: sample.keyframe,
                        timescale: track.timescale,
                        duration: sample.duration,
                        composition_time_offset: sample.composition_time_offset,
                        sample_entry: lastEntries.get(sample.track_id),
                    },
                    data: new Uint8Array(
                        input.subarray(sample.data_offset, sample.data_offset + sample.data_size),
                    ),
                };
            });

            const optionsJson = JSON.stringify({ [kind]: { edit_list: editList } });
            const output = muxToBytesWithOptions(muxSamples, optionsJson);

            const roundtrip = demuxFile(output);
            try {
                const actual = roundtrip.tracks[0];
                assert.equal(
                    actual.movie_timescale,
                    tracks[0].timescale,
                    `${fileName} の出力 movie_timescale`,
                );
                assert.ok(actual.edit_list, `${fileName} の出力 edit_list`);
                assert.equal(
                    actual.edit_list.entries.length,
                    editList.entries.length,
                    `${fileName} の出力エントリー数`,
                );
                for (let i = 0; i < editList.entries.length; i++) {
                    const expectedEntry = editList.entries[i];
                    const actualEntry = actual.edit_list.entries[i];
                    assert.equal(
                        actualEntry.media_time,
                        expectedEntry.media_time,
                        `${fileName} の media_time`,
                    );
                    assert.equal(
                        actualEntry.media_rate,
                        expectedEntry.media_rate,
                        `${fileName} の media_rate`,
                    );
                    // 出力 movie timescale への換算（四捨五入）
                    const expectedDuration = Math.round(
                        (expectedEntry.segment_duration * actual.movie_timescale) /
                            editList.movie_timescale,
                    );
                    assert.equal(
                        actualEntry.segment_duration,
                        expectedDuration,
                        `${fileName} の segment_duration`,
                    );
                }
            } finally {
                roundtrip.demuxer.free();
            }
        } finally {
            demuxer.free();
        }
    }
});

test('withOptions は複数エントリーと media_rate を保持する', () => {
    // 入力 movie timescale は 1000、出力は音声トラックの 44100 になる
    const editList = {
        movie_timescale: 1000,
        media_timescale: 44100,
        entries: [
            { segment_duration: 500, media_time: -1, media_rate: 1 },
            { segment_duration: 1000, media_time: 0, media_rate: 2.5 },
            { segment_duration: 200, media_time: 1024, media_rate: -0.5 },
        ],
    };
    const output = muxToBytesWithOptions(
        [
            {
                metadata: {
                    track_kind: 'audio',
                    keyframe: true,
                    timescale: 44100,
                    duration: 1024,
                    composition_time_offset: null,
                    sample_entry: OPUS_ENTRY,
                },
                data: new Uint8Array(4),
            },
        ],
        JSON.stringify({ audio: { edit_list: editList } }),
    );

    const roundtrip = demuxFile(output);
    try {
        assert.deepEqual(roundtrip.tracks[0].edit_list, {
            movie_timescale: 44100,
            media_timescale: 44100,
            entries: [
                { segment_duration: 22050, media_time: -1, media_rate: 1 },
                { segment_duration: 44100, media_time: 0, media_rate: 2.5 },
                { segment_duration: 8820, media_time: 1024, media_rate: -0.5 },
            ],
        });
    } finally {
        roundtrip.demuxer.free();
    }
});

test('Fmp4SegmentMuxer withOptions で初期化セグメントに編集リストが入る', () => {
    const editList = {
        movie_timescale: 1000,
        media_timescale: 90000,
        entries: [{ segment_duration: 1000, media_time: 1024, media_rate: 1 }],
    };
    const metadata = [
        {
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: true,
            composition_time_offset: null,
            data_size: 4,
            sample_entry: AVC1_ENTRY,
        },
    ];
    const muxer = wasm.Fmp4SegmentMuxer.withOptions(
        JSON.stringify({ video: { edit_list: editList } }),
    );
    let segment;
    let initSegment;
    try {
        segment = muxer.createMediaSegment(
            JSON.stringify(metadata),
            new Uint8Array([1, 2, 3, 4]),
        );
        initSegment = muxer.initSegment();
    } finally {
        muxer.free();
    }

    // init セグメント単体を demux して編集リストを確認する
    const segmentDemuxer = new wasm.Fmp4SegmentDemuxer();
    try {
        segmentDemuxer.handleInitSegment(initSegment);
        const tracks = JSON.parse(segmentDemuxer.tracks());
        assert.equal(tracks[0].movie_timescale, 1000);
        assert.deepEqual(tracks[0].edit_list, editList);
    } finally {
        segmentDemuxer.free();
    }

    // init セグメントとメディアセグメントを連結したファイルも demux できること
    const file = new Uint8Array(initSegment.length + segment.length);
    file.set(initSegment, 0);
    file.set(segment, initSegment.length);
    const result = demuxFmp4File(file);
    try {
        assert.equal(result.tracks[0].movie_timescale, 1000);
        assert.deepEqual(result.tracks[0].edit_list, editList);
    } finally {
        result.demuxer.free();
    }
});

test('withOptions は不正なオプションを拒否する', () => {
    // movie_timescale は 1 以上
    assert.throws(
        () =>
            wasm.Mp4FileMuxer.withOptions(
                JSON.stringify({
                    audio: {
                        edit_list: { movie_timescale: 0, media_timescale: 44100, entries: [] },
                    },
                }),
            ),
        /movie_timescale must be greater than 0/,
    );
    // 予約サイズは 512 MiB 以下
    assert.throws(
        () =>
            wasm.Mp4FileMuxer.withOptions(
                JSON.stringify({ reservedMoovBoxSize: 513 * 1024 * 1024 }),
            ),
        /at most 512 MiB/,
    );
    // JSON の長さは 8 MiB 以下
    assert.throws(
        () => wasm.Mp4FileMuxer.withOptions(' '.repeat(8 * 1024 * 1024 + 1)),
        /at most 8388608 bytes/,
    );
    // media_rate は i16.16 の範囲内
    assert.throws(
        () =>
            wasm.Mp4FileMuxer.withOptions(
                JSON.stringify({
                    audio: {
                        edit_list: {
                            movie_timescale: 1000,
                            media_timescale: 44100,
                            entries: [
                                {
                                    segment_duration: 1,
                                    media_time: 0,
                                    media_rate: 1e300,
                                },
                            ],
                        },
                    },
                }),
            ),
        /media_rate is out of range/,
    );
    // JSON の深さは 128 以下
    const deep = '['.repeat(130) + ']'.repeat(130);
    assert.throws(() => wasm.Mp4FileMuxer.withOptions(deep), /nesting depth/);
    // fMP4 専用のオプションは Mp4FileMuxer では拒否する
    assert.throws(
        () =>
            wasm.Mp4FileMuxer.withOptions(
                JSON.stringify({
                    psshBoxes: [
                        {
                            version: 0,
                            systemId: Array(16).fill(1),
                            kids: [],
                            data: [],
                        },
                    ],
                }),
            ),
        /only supported by Fmp4SegmentMuxer/,
    );
    // styp と cmaf は同時に指定できない
    assert.throws(
        () =>
            wasm.Fmp4SegmentMuxer.withOptions(
                JSON.stringify({
                    styp: {
                        majorBrand: 'cmfs',
                        minorVersion: 0,
                        compatibleBrands: ['cmfs'],
                    },
                    cmaf: 'cmfc',
                }),
            ),
        /cannot be specified together/,
    );
    // trap せず、同じインスタンス上で引き続き操作できること
    assert.equal(typeof wasm.version(), 'string');
});

test('webCodecsSampleEntry が avcC から avc1 を構築する', () => {
    // H.264 Baseline の avcC ペイロード (SPS 1 個 + PPS 1 個)
    const config = JSON.stringify({
        kind: 'video',
        codec: 'avc1.42E01E',
        width: 640,
        height: 480,
        description: [
            1, 66, 224, 30, 255, 225, 0, 4, 103, 66, 224, 30, 1, 0, 4, 104, 206, 60, 128,
        ],
    });
    const sampleEntry = JSON.parse(wasm.webCodecsSampleEntry(config));
    assert.equal(sampleEntry.kind, 'avc1');
    assert.equal(sampleEntry.width, 640);
    assert.equal(sampleEntry.height, 480);
    assert.equal(sampleEntry.avcProfileIndication, 66);
});
