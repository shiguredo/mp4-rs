// @ts-check
import { Fmp4SegmentMuxer, webCodecsSampleEntry } from "./mp4_wasm.js";

/**
 * @import {
 *     Fmp4SegmentMuxerOptions,
 *     MuxSample,
 *     SampleEntry,
 *     WebCodecsSampleEntryConfig,
 * } from "./mp4_wasm.js"
 */
/**
 * @import {
 *     WebCodecsAudioChunkOptions,
 *     WebCodecsAudioTrackConfig,
 *     WebCodecsFmp4MuxerOptions,
 *     WebCodecsVideoChunkOptions,
 *     WebCodecsVideoTrackConfig,
 * } from "./webcodecs.d.ts"
 */

/** @typedef {{ video: WebCodecsVideoTrackConfig, audio: WebCodecsAudioTrackConfig }} TrackConfig */
/**
 * @template {keyof TrackConfig} Kind
 * @typedef {object} Track
 * @property {Kind} kind
 * @property {TrackConfig[Kind]} config
 * @property {SampleEntry | null} sampleEntry
 * @property {number} nextDts
 */
/** @typedef {Track<"video"> | Track<"audio">} ConfiguredTrack */

// WebCodecs の timestamp / duration はマイクロ秒なので、fMP4 の timescale も
// マイクロ秒に揃える。これにより duration をそのままサンプルに写せる。
const TIMESCALE = 1_000_000;

/**
 * WebCodecs のコーデック設定からサンプルエントリー JSON を構築する。
 *
 * @param {ConfiguredTrack} track
 * @param {unknown} description
 * @param {VideoColorSpaceInit | undefined} colorSpace
 * @param {Uint8Array | undefined} keyChunk
 * @returns {SampleEntry}
 */
function createSampleEntry(track, description, colorSpace, keyChunk) {
    /** @type {WebCodecsSampleEntryConfig} */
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
    if (colorSpace !== undefined) {
        config.colorSpace = colorSpace;
    }
    // Wasm は SampleEntry の JSON を返すか、構築できない場合は例外を投げる。
    return JSON.parse(webCodecsSampleEntry(JSON.stringify(config), keyChunk));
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
 * トラックの設定を解決し、AV1 の設定のためにコピーしたデータは mux にも再利用する。
 *
 * @param {ConfiguredTrack} track
 * @param {EncodedVideoChunk | EncodedAudioChunk} chunk
 * @param {WebCodecsVideoChunkOptions["decoderConfig"]} decoderConfig
 */
function resolveSampleEntry(track, chunk, decoderConfig) {
    if (track.sampleEntry !== null) {
        return { sampleEntry: track.sampleEntry, keyChunk: undefined };
    }
    const description = track.config.description ?? decoderConfig?.description;
    const codec = track.kind === "video"
        ? track.config.codec.split(".", 1)[0]?.toLowerCase()
        : undefined;
    let keyChunk;
    // AV1 WebCodecs Registration §3–4 では description を使わず、キーフレームに設定を含める。
    // この登録資料はドラフトであり、将来の改訂で変わる可能性がある。
    if (codec === "av01" && (description === undefined || description === null)) {
        if (chunk.type !== "key") {
            throw new Error("AV1 requires a key chunk before adding delta chunks");
        }
        keyChunk = copyChunkData(chunk);
    }
    const colorSpace = codec === "vp09" ? decoderConfig?.colorSpace : undefined;
    return { sampleEntry: createSampleEntry(track, description, colorSpace, keyChunk), keyChunk };
}

/**
 * トラックの状態を作る。
 *
 * @template {keyof TrackConfig} Kind
 * @param {Kind} kind
 * @param {TrackConfig[Kind]} config
 * @returns {Track<Kind>}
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
    /** @type {MuxSample[]} */
    #samples = [];
    /** @type {Uint8Array[]} */
    #chunks = [];
    #chunkSize = 0;
    /** @type {number | null} */
    #timestampOrigin = null;
    #freed = false;

    /**
     * @param {WebCodecsFmp4MuxerOptions} options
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

        /** @type {Fmp4SegmentMuxerOptions} */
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
     * @param {WebCodecsVideoChunkOptions} [options]
     */
    addVideoChunk(chunk, options = {}) {
        this.#addChunk("video", chunk, options);
    }

    /**
     * EncodedAudioChunk を 1 つ追加する。
     *
     * @param {EncodedAudioChunk} chunk
     * @param {WebCodecsAudioChunkOptions} [options]
     */
    addAudioChunk(chunk, options = {}) {
        this.#addChunk("audio", chunk, options);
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

    /**
     * @param {keyof TrackConfig} kind
     * @param {EncodedVideoChunk | EncodedAudioChunk} chunk
     * @param {WebCodecsVideoChunkOptions} options
     */
    #addChunk(kind, chunk, options) {
        this.#assertOpen();
        const track = kind === "video" ? this.#video : this.#audio;
        if (track === null) {
            throw new Error(`${kind} track is not configured`);
        }
        const { sampleEntry, keyChunk } = resolveSampleEntry(track, chunk, options.decoderConfig);
        const timestamp = normalizeTimestamp(chunk.timestamp);
        const duration = chunk.duration ?? options.duration;
        const origin = this.#timestampOrigin ?? timestamp;
        // WebCodecs は DTS を公開しないため、デコード順に duration を積み上げた値を
        // DTS とみなし、PTS との差を composition_time_offset にする。
        const timestampOffset = Math.round(timestamp - origin - track.nextDts);
        const explicitOffset = kind === "video" ? options.compositionTimeOffset : undefined;
        const compositionTimeOffset = explicitOffset ?? timestampOffset;
        const isAv1 = sampleEntry.kind === "av01";
        // AV1 Codec ISO Media File Format Binding v1.3.0 §2.4 は、fMP4 の表示時刻オフセットを禁止する。
        // タイムスタンプを黙って変えず、ゼロの場合にもフィールドを出力しない。将来の改訂では変わり得る。
        if (isAv1 && (timestampOffset !== 0 || compositionTimeOffset !== 0)) {
            throw new Error(
                "AV1 chunk timestamp must match the accumulated durations with no compositionTimeOffset" +
                    `: expected ${origin + track.nextDts}, got ${timestamp} (offset ${compositionTimeOffset})`,
            );
        }
        const data = keyChunk ?? copyChunkData(chunk);
        this.#addSample(track, {
            sampleEntry,
            keyframe: kind === "audio" || chunk.type === "key",
            duration,
            compositionTimeOffset: isAv1 ? null : compositionTimeOffset,
            data,
        });
        // 拒否したチャンクの設定や時刻を、次のチャンクに引き継がない。
        track.sampleEntry = sampleEntry;
        this.#timestampOrigin ??= timestamp;
    }

    /** @param {boolean} withSidx */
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

    /**
     * @param {ConfiguredTrack} track
     * @param {object} sample
     * @param {SampleEntry} sample.sampleEntry
     * @param {boolean} sample.keyframe
     * @param {number | undefined} sample.duration
     * @param {number | null} sample.compositionTimeOffset
     * @param {Uint8Array} sample.data
     */
    #addSample(track, sample) {
        const duration = Number(sample.duration);
        if (!Number.isFinite(duration) || duration <= 0) {
            throw new Error("sample duration must be a positive finite number");
        }
        const compositionTimeOffset = sample.compositionTimeOffset === null
            ? null
            : Number(sample.compositionTimeOffset);
        if (compositionTimeOffset !== null && !Number.isInteger(compositionTimeOffset)) {
            throw new Error("compositionTimeOffset must be an integer");
        }
        if (sample.data.length === 0) {
            throw new Error("sample data must not be empty");
        }
        const roundedDuration = Math.round(duration);
        this.#samples.push({
            track_kind: track.kind,
            timescale: TIMESCALE,
            sample_entry: sample.sampleEntry,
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

/** @param {unknown} timestamp */
function normalizeTimestamp(timestamp) {
    const value = Number(timestamp);
    if (!Number.isFinite(value) || value < 0) {
        throw new Error("chunk timestamp must be a non-negative finite number");
    }
    return value;
}

/** @param {WebCodecsVideoTrackConfig} config */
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

/** @param {WebCodecsAudioTrackConfig} config */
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
