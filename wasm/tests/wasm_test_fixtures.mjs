// wasm のテストで使うサンプルエントリーと補助関数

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

/** テスト用の VP8 サンプルエントリー */
export const VP08_ENTRY = {
    kind: 'vp08',
    width: 640,
    height: 480,
    bitDepth: 8,
    chromaSubsampling: 1,
    videoFullRangeFlag: true,
    colourPrimaries: 1,
    transferCharacteristics: 1,
    matrixCoefficients: 1,
};

/**
 * VP08 サンプルエントリーに指定した名前の配列を追加したサンプル JSON を返す
 *
 * `fieldName` には `unknownBoxes` か、同じ長さの未使用フィールド `ignoredBoxes` を渡す。
 * 200,000 件の要素をオブジェクトの配列として作らず、JSON 文字列を直接組み立てる。
 */
export function buildVp08SampleJson({ dataOffset, fieldName, boxCount }) {
    const base = JSON.stringify(VP08_ENTRY);
    const entry = '{"type":"test","data":[]}';
    const entries = boxCount === 0 ? '' : entry + `,${entry}`.repeat(boxCount - 1);
    const sampleEntry = `${base.slice(0, -1)},"${fieldName}":[${entries}]}`;
    return `{"track_kind":"video","timescale":90000,"duration":3000,"keyframe":true,"composition_time_offset":null,"data_offset":${dataOffset},"data_size":1,"sample_entry":${sampleEntry}}`;
}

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

/** `styp` ボックスを構築する */
function buildStypBox(styp) {
    const brands = styp.compatibleBrands;
    const box = new Uint8Array(16 + brands.length * 4);
    const view = new DataView(box.buffer);
    view.setUint32(0, box.length);
    box.set(Buffer.from('styp', 'ascii'), 4);
    box.set(Buffer.from(styp.majorBrand, 'ascii'), 8);
    view.setUint32(12, styp.minorVersion);
    for (const [index, brand] of brands.entries()) {
        box.set(Buffer.from(brand, 'ascii'), 16 + index * 4);
    }
    return box;
}

/**
 * サンプル行を持たない `trun` で指定件数の映像サンプルを持つメディアセグメントを構築する
 *
 * 入力 JSON の `samples` 上限を超える件数のセグメントを、muxer を通さずに
 * デマルチプレクサーへ渡すために使う。サンプルの尺とサイズは `tfhd` の既定値で与え、
 * `trun` には件数だけを書く。初期化セグメントは同じ設定の 1 サンプルから生成する。
 */
export function buildCountOnlyVideoSegment(Fmp4SegmentMuxer, count, styp = null) {
    const { initSegment } = buildVideoSegment(Fmp4SegmentMuxer, 1, styp);

    // moof はヘッダー 8 バイト、mfhd 16 バイト、traf 72 バイトの合計 96 バイトになる
    const moof = new Uint8Array(96);
    const view = new DataView(moof.buffer);
    // moof
    view.setUint32(0, 96);
    moof.set(Buffer.from('moof', 'ascii'), 4);
    // mfhd
    view.setUint32(8, 16);
    moof.set(Buffer.from('mfhd', 'ascii'), 12);
    view.setUint32(20, 1);
    // traf
    view.setUint32(24, 72);
    moof.set(Buffer.from('traf', 'ascii'), 28);
    // tfhd: default-base-is-moof、既定の尺、サイズ、フラグを持つ
    view.setUint32(32, 28);
    moof.set(Buffer.from('tfhd', 'ascii'), 36);
    view.setUint32(40, 0x020038);
    view.setUint32(44, 1);
    view.setUint32(48, 3000);
    view.setUint32(52, 1);
    view.setUint32(56, 0);
    // tfdt
    view.setUint32(60, 16);
    moof.set(Buffer.from('tfdt', 'ascii'), 64);
    view.setUint32(72, 0);
    // trun: data_offset を持ち、サンプル行は書かない
    view.setUint32(76, 20);
    moof.set(Buffer.from('trun', 'ascii'), 80);
    view.setUint32(84, 1);
    view.setUint32(88, count);
    view.setUint32(92, 104);

    // mdat のペイロードは 1 サンプル 1 バイト
    const mdat = new Uint8Array(8 + count);
    const mdatView = new DataView(mdat.buffer);
    mdatView.setUint32(0, mdat.length);
    mdat.set(Buffer.from('mdat', 'ascii'), 4);

    const parts = [];
    if (styp) {
        parts.push(buildStypBox(styp));
    }
    parts.push(moof, mdat);
    const mediaSegment = new Uint8Array(parts.reduce((size, part) => size + part.length, 0));
    let offset = 0;
    for (const part of parts) {
        mediaSegment.set(part, offset);
        offset += part.length;
    }
    return { initSegment, mediaSegment };
}
