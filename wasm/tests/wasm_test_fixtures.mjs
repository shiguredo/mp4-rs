// wasm のテストで使う AVC1 サンプルエントリーと補助関数

/** テスト用の AVC1 サンプルエントリー */
export const AVC1_ENTRY = {
    kind: 'avc1',
    width: 640,
    height: 480,
    avcProfileIndication: 66,
    profileCompatibility: 0,
    avcLevelIndication: 30,
    lengthSizeMinusOne: 3,
    sps: [[103, 66, 0, 30]],
    pps: [[104, 206, 60]],
};

/** 1 バイトの映像サンプルを追加する JSON を返す */
export function sampleJson(dataOffset) {
    return JSON.stringify({
        track_kind: 'video',
        timescale: 90000,
        duration: 3000,
        keyframe: true,
        composition_time_offset: null,
        data_offset: dataOffset,
        data_size: 1,
        sample_entry: AVC1_ENTRY,
    });
}

/**
 * ファイル全体を demux してトラックとサンプルを返す
 *
 * node / web で demuxer のモジュールが異なるため、クラスを引数で受け取る。
 */
export function demuxAll(Mp4FileDemuxer, bytes) {
    const demuxer = new Mp4FileDemuxer();
    try {
        for (;;) {
            const requiredJson = demuxer.requiredInput();
            if (requiredJson === undefined) {
                break;
            }
            const required = JSON.parse(requiredJson);
            const start = required.position;
            const end = required.size === null ? bytes.length : start + required.size;
            demuxer.handleInput(start, bytes.subarray(start, end));
        }
        const tracks = JSON.parse(demuxer.tracks());
        const samples = [];
        for (;;) {
            const sampleText = demuxer.nextSample();
            if (sampleText === undefined) {
                break;
            }
            samples.push(JSON.parse(sampleText));
        }
        return { tracks, samples };
    } finally {
        demuxer.free();
    }
}

/** Fmp4SegmentMuxer クラスを受け取り、指定件数の映像セグメントを作る */
export function buildVideoSegment(Fmp4SegmentMuxer, count, styp = null) {
    const metadata = [];
    for (let index = 0; index < count; index += 1) {
        const sample = {
            track_kind: 'video',
            timescale: 90000,
            duration: 3000,
            keyframe: true,
            composition_time_offset: null,
            data_size: 1,
        };
        if (index === 0) {
            sample.sample_entry = AVC1_ENTRY;
        }
        metadata.push(sample);
    }
    const muxer = styp
        ? Fmp4SegmentMuxer.withOptions(JSON.stringify({ styp }))
        : new Fmp4SegmentMuxer(0);
    try {
        const mediaSegment = muxer.createMediaSegment(
            JSON.stringify(metadata),
            new Uint8Array(count),
        );
        return { initSegment: muxer.initSegment(), mediaSegment };
    } finally {
        muxer.free();
    }
}
