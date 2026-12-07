import { Fmp4SegmentMuxer, webCodecsSampleEntry } from "./mp4_wasm.js";

// WebCodecs の timestamp / duration はマイクロ秒なので、fMP4 の timescale も
// マイクロ秒に揃える。これにより duration をそのままサンプルに写せる。
const TIMESCALE = 1_000_000;

/**
 * WebCodecs のコーデック設定からサンプルエントリー JSON を構築する。
 *
 * @param {object} track
 * @param {string} track.kind
 * @param {object} track.config
 * @param {unknown} description
 * @returns {object}
 */
function createSampleEntry(track, description) {
    const config = {
        kind: track.kind,
        codec: track.config.codec,
    };
    if (track.kind === "video") {
        config.width = track.config.width;
        config.height = track.config.height;
    } else {
        if (track.config.sampleRate !== undefined) {
            config.sampleRate = track.config.sampleRate;
        }
        if (track.config.channelCount !== undefined) {
            config.channelCount = track.config.channelCount;
        }
    }
    if (description !== undefined && description !== null) {
        config.description = descriptionToArray(description);
    }
    return JSON.parse(webCodecsSampleEntry(JSON.stringify(config)));
}

/**
 * WebCodecs の description を数値配列に変換する。
 *
 * @param {unknown} description
 * @returns {number[]}
 */
function descriptionToArray(description) {
    if (Array.isArray(description)) {
        return description.map((value) => {
            if (!Number.isInteger(value) || value < 0 || value > 255) {
                throw new TypeError("description must contain bytes");
            }
            return value;
        });
    }
    if (description instanceof ArrayBuffer) {
        return Array.from(new Uint8Array(description));
    }
    if (typeof SharedArrayBuffer !== "undefined" && description instanceof SharedArrayBuffer) {
        return Array.from(new Uint8Array(description));
    }
    if (ArrayBuffer.isView(description)) {
        return Array.from(
            new Uint8Array(description.buffer, description.byteOffset, description.byteLength),
        );
    }
    throw new TypeError("description must be an ArrayBuffer, an ArrayBufferView, or a number[]");
}

/**
 * WebCodecs のチャンクのペイロードを Uint8Array にコピーする。
 *
 * @param {EncodedVideoChunk | EncodedAudioChunk} chunk
 * @returns {Uint8Array}
 */
function copyChunkData(chunk) {
    const data = new Uint8Array(chunk.byteLength);
    chunk.copyTo(data);
    return data;
}

/**
 * トラックの状態を作る。
 *
 * @param {"video" | "audio"} kind
 * @param {object} config
 * @returns {{ kind: "video" | "audio", config: object, sampleEntry: object | null, nextDts: number }}
 */
function createTrack(kind, config) {
    return {
        kind,
        config,
        sampleEntry: null,
        nextDts: 0,
    };
}

/**
 * 保留中のサンプルをまとめて Uint8Array にする。
 *
 * @param {Uint8Array[]} chunks
 * @param {number} size
 * @returns {Uint8Array}
 */
function concatChunks(chunks, size) {
    const data = new Uint8Array(size);
    let offset = 0;
    for (const chunk of chunks) {
        data.set(chunk, offset);
        offset += chunk.length;
    }
    return data;
}

/**
 * WebCodecs の EncodedVideoChunk / EncodedAudioChunk から fMP4 を生成する。
 *
 * ブラウザーでは `WebCodecsFmp4Muxer` を作る前に wasm の `init()` を呼ぶ必要がある。
 */
export class WebCodecsFmp4Muxer {
    #muxer;
    #video;
    #audio;
    #samples = [];
    #chunks = [];
    #chunkSize = 0;
    #timestampOrigin = null;
    #freed = false;

    /**
     * @param {import("./webcodecs.d.ts").WebCodecsFmp4MuxerOptions} options
     */
    constructor(options) {
        if (options === undefined || options === null || typeof options !== "object") {
            throw new TypeError("options is required");
        }
        if (options.video === undefined && options.audio === undefined) {
            throw new TypeError("video or audio config is required");
        }
        if (options.video !== undefined) {
            assertVideoConfig(options.video);
        }
        if (options.audio !== undefined) {
            assertAudioConfig(options.audio);
        }

        const muxerOptions = { ...(options.muxerOptions ?? {}) };
        if (options.creationTimestampSecs !== undefined) {
            muxerOptions.creationTimestampSecs = options.creationTimestampSecs;
        } else if (muxerOptions.creationTimestampSecs === undefined) {
            muxerOptions.creationTimestampSecs = 0;
        }
        this.#muxer = Fmp4SegmentMuxer.withOptions(JSON.stringify(muxerOptions));
        this.#video = options.video === undefined ? null : createTrack("video", options.video);
        this.#audio = options.audio === undefined ? null : createTrack("audio", options.audio);
    }

    /**
     * EncodedVideoChunk を 1 つ追加する。
     *
     * @param {EncodedVideoChunk} chunk
     * @param {import("./webcodecs.d.ts").WebCodecsVideoChunkOptions} [options]
     */
    addVideoChunk(chunk, options = {}) {
        this.#assertOpen();
        const track = this.#video;
        if (track === null) {
            throw new Error("video track is not configured");
        }
        this.#ensureSampleEntry(track, options.decoderConfig);
        const timestamp = normalizeTimestamp(chunk.timestamp);
        const duration = chunk.duration ?? options.duration;
        const origin = this.#timestampOrigin ?? timestamp;
        this.#timestampOrigin ??= timestamp;
        // WebCodecs は DTS を公開しないため、デコード順に duration を積み上げた値を
        // DTS とみなし、PTS との差を composition_time_offset にする。
        const compositionTimeOffset = options.compositionTimeOffset ??
            Math.round(timestamp - origin - track.nextDts);
        const data = copyChunkData(chunk);
        this.#addSample(track, {
            keyframe: chunk.type === "key",
            duration,
            compositionTimeOffset,
            data,
        });
    }

    /**
     * EncodedAudioChunk を 1 つ追加する。
     *
     * @param {EncodedAudioChunk} chunk
     * @param {import("./webcodecs.d.ts").WebCodecsAudioChunkOptions} [options]
     */
    addAudioChunk(chunk, options = {}) {
        this.#assertOpen();
        const track = this.#audio;
        if (track === null) {
            throw new Error("audio track is not configured");
        }
        this.#ensureSampleEntry(track, options.decoderConfig);
        const timestamp = normalizeTimestamp(chunk.timestamp);
        const duration = chunk.duration ?? options.duration;
        const origin = this.#timestampOrigin ?? timestamp;
        this.#timestampOrigin ??= timestamp;
        const compositionTimeOffset = Math.round(timestamp - origin - track.nextDts);
        const data = copyChunkData(chunk);
        this.#addSample(track, {
            keyframe: true,
            duration,
            compositionTimeOffset,
            data,
        });
    }

    /**
     * 保留中のサンプルからメディアセグメントを生成する。
     *
     * @returns {Uint8Array}
     */
    createMediaSegment() {
        return this.#createMediaSegment(false);
    }

    /**
     * 保留中のサンプルから sidx 付きメディアセグメントを生成する。
     *
     * @returns {Uint8Array}
     */
    createMediaSegmentWithSidx() {
        return this.#createMediaSegment(true);
    }

    /**
     * 初期化セグメント (`ftyp` + `moov`) を返す。
     *
     * メディアセグメントを 1 つ以上生成した後に呼ぶ必要がある。
     *
     * @returns {Uint8Array}
     */
    initSegment() {
        this.#assertOpen();
        return this.#muxer.initSegment();
    }

    /**
     * ランダムアクセス用の mfra ボックスを返す。
     *
     * @returns {Uint8Array}
     */
    mfra() {
        this.#assertOpen();
        return this.#muxer.mfra();
    }

    /**
     * wasm 側のメモリを解放する。
     */
    free() {
        if (this.#freed) {
            return;
        }
        this.#freed = true;
        this.#muxer.free();
        this.#samples = [];
        this.#chunks = [];
        this.#chunkSize = 0;
    }

    #createMediaSegment(withSidx) {
        this.#assertOpen();
        if (this.#samples.length === 0) {
            throw new Error("no samples have been added");
        }
        const data = concatChunks(this.#chunks, this.#chunkSize);
        const samplesJson = JSON.stringify(this.#samples);
        const segment = withSidx
            ? this.#muxer.createMediaSegmentWithSidx(samplesJson, data)
            : this.#muxer.createMediaSegment(samplesJson, data);
        this.#samples = [];
        this.#chunks = [];
        this.#chunkSize = 0;
        return segment;
    }

    #ensureSampleEntry(track, decoderConfig) {
        if (track.sampleEntry !== null) {
            return;
        }
        const description = track.config.description ?? decoderConfig?.description;
        track.sampleEntry = createSampleEntry(track, description);
    }

    #addSample(track, sample) {
        const duration = Number(sample.duration);
        if (!Number.isFinite(duration) || duration <= 0) {
            throw new Error("sample duration must be a positive finite number");
        }
        const compositionTimeOffset = Number(sample.compositionTimeOffset ?? 0);
        if (!Number.isInteger(compositionTimeOffset)) {
            throw new Error("compositionTimeOffset must be an integer");
        }
        if (sample.data.length === 0) {
            throw new Error("sample data must not be empty");
        }
        const roundedDuration = Math.round(duration);
        this.#samples.push({
            track_kind: track.kind,
            timescale: TIMESCALE,
            sample_entry: track.sampleEntry,
            duration: roundedDuration,
            keyframe: sample.keyframe,
            composition_time_offset: compositionTimeOffset,
            data_size: sample.data.length,
        });
        track.nextDts += roundedDuration;
        this.#chunks.push(sample.data);
        this.#chunkSize += sample.data.length;
    }

    #assertOpen() {
        if (this.#freed) {
            throw new Error("muxer has already been freed");
        }
    }
}

function normalizeTimestamp(timestamp) {
    const value = Number(timestamp);
    if (!Number.isFinite(value) || value < 0) {
        throw new Error("chunk timestamp must be a non-negative finite number");
    }
    return value;
}

function assertVideoConfig(config) {
    if (typeof config.codec !== "string" || config.codec.length === 0) {
        throw new TypeError("video.codec is required");
    }
    if (!Number.isInteger(config.width) || config.width <= 0) {
        throw new TypeError("video.width must be a positive integer");
    }
    if (!Number.isInteger(config.height) || config.height <= 0) {
        throw new TypeError("video.height must be a positive integer");
    }
}

function assertAudioConfig(config) {
    if (typeof config.codec !== "string" || config.codec.length === 0) {
        throw new TypeError("audio.codec is required");
    }
    if (config.sampleRate !== undefined && (!Number.isInteger(config.sampleRate) || config.sampleRate <= 0)) {
        throw new TypeError("audio.sampleRate must be a positive integer");
    }
    if (config.channelCount !== undefined && (!Number.isInteger(config.channelCount) || config.channelCount <= 0)) {
        throw new TypeError("audio.channelCount must be a positive integer");
    }
}
