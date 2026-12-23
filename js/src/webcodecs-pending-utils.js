// @ts-check

// WebCodecs の timestamp / duration はマイクロ秒なので、fMP4 の timescale も
// マイクロ秒に揃える。これにより duration をそのままサンプルに写せる。
export const TIMESCALE = 1_000_000;

// ISO/IEC 14496-12:2022 8.8.8 の trun の sample_duration は unsigned 32-bit であり、
// コアの Wasm は JSON の duration を u32、composition_time_offset を
// i32::MIN..=u32::MAX として読む。JS 側では duration を四捨五入して 1 以上
// u32::MAX 以下にし、composition_time_offset は i32::MIN..=u32::MAX の整数にする。
// これらを先に検証し、失敗したバッチが再試行できなくなるのを防ぐ。
// なお、ここでの扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
const MAX_U32 = 4_294_967_295;
export const MAX_I32 = 2_147_483_647;
const MIN_COMPOSITION_TIME_OFFSET = -2_147_483_648;

// 1 つのメディアセグメントで保留するサンプル数、ペイロード長、サンプル JSON 長の上限。
// 件数は 1 件 256 バイトで約 8 MiB の JSON、ペイロードは生成時に 3 本のコピーを作る前提で
// 32 MiB を目安にしたライブラリ独自の予算であり、ISO/IEC 14496-12:2022 8.1.1 の mdat や
// 8.16.3.2 の sidx.referenced_size の制約ではない。
// Wasm 側のサンプル数や sample_data の上限がこれより小さくなった場合は、この値もその上限以下に合わせる。
// MAX_SAMPLES_JSON_BYTES は wasm/src/json_limit.rs の MAX_LENGTH と同じ 8 MiB に揃える。
export const MAX_SAMPLE_COUNT = 32_768;
const MAX_PAYLOAD_BYTES = 32 * 1024 * 1024;
const MAX_SAMPLES_JSON_BYTES = 8 * 1024 * 1024;

/**
 * duration を検証し、四捨五入した値を返す。
 *
 * @param {number | undefined} durationValue
 * @returns {number}
 */
export function parseSampleDuration(durationValue) {
    const duration = Number(durationValue);
    if (!Number.isFinite(duration) || duration <= 0) {
        throw new Error(
            `sample duration must be a positive finite number, got ${String(durationValue)}`,
        );
    }
    const roundedDuration = Math.round(duration);
    if (roundedDuration <= 0) {
        throw new Error(
            `sample duration must round to a positive integer, got ${String(durationValue)}`,
        );
    }
    if (roundedDuration > MAX_U32) {
        throw new Error(
            `sample duration must round to at most ${MAX_U32}, ` +
                `got ${String(durationValue)}`,
        );
    }
    return roundedDuration;
}

/**
 * compositionTimeOffset を検証し、整数または null を返す。
 *
 * @param {number | null} compositionTimeOffsetValue
 * @returns {number | null}
 */
export function parseCompositionTimeOffset(compositionTimeOffsetValue) {
    if (compositionTimeOffsetValue === null) {
        return null;
    }
    const compositionTimeOffset = Number(compositionTimeOffsetValue);
    if (!Number.isInteger(compositionTimeOffset)) {
        throw new Error(
            `compositionTimeOffset must be an integer, got ${String(compositionTimeOffsetValue)}`,
        );
    }
    if (
        compositionTimeOffset < MIN_COMPOSITION_TIME_OFFSET ||
        compositionTimeOffset > MAX_U32
    ) {
        throw new Error(
            `compositionTimeOffset must be between ${MIN_COMPOSITION_TIME_OFFSET} and ${MAX_U32}, ` +
                `got ${String(compositionTimeOffsetValue)}`,
        );
    }
    return compositionTimeOffset;
}

/**
 * 文字列の UTF-8 バイト長を返す。
 *
 * サンプル JSON にはサンプルエントリー内の文字列が含まれるため、JS の文字数ではなく
 * Wasm の JSON 長検査と同じ UTF-8 のバイト数で数える。文字列全体の一時バッファを
 * 作らず、UTF-16 のコード単位を走査して数える。
 *
 * @param {string} text
 * @returns {number}
 */
export function utf8ByteLength(text) {
    let bytes = 0;
    for (let index = 0; index < text.length; index += 1) {
        const codeUnit = text.charCodeAt(index);
        if (codeUnit < 0x80) {
            bytes += 1;
        } else if (codeUnit < 0x800) {
            bytes += 2;
        } else if (codeUnit >= 0xd800 && codeUnit <= 0xdbff && index + 1 < text.length) {
            const next = text.charCodeAt(index + 1);
            if (next >= 0xdc00 && next <= 0xdfff) {
                bytes += 4;
                index += 1;
            } else {
                bytes += 3;
            }
        } else {
            bytes += 3;
        }
    }
    return bytes;
}

/**
 * サンプル JSON 配列の長さをサンプル 1 件分加算し、上限を検査する。
 *
 * 配列は `[` と `]` の 2 バイトで囲み、2 件目以降は要素の前に `,` の 1 バイトを加える。
 *
 * @param {number} currentBytes 現在のサンプル JSON 配列の UTF-8 バイト長。
 * @param {number} sampleCount 追加前のサンプル数。
 * @param {number} sampleJsonBytes 追加するサンプル JSON の UTF-8 バイト長。
 * @returns {number} 追加後のサンプル JSON 配列の UTF-8 バイト長。
 */
export function nextSamplesJsonBytes(currentBytes, sampleCount, sampleJsonBytes) {
    let nextBytes = currentBytes + 1 + sampleJsonBytes;
    if (sampleCount === 0) {
        // 最初の要素では区切り文字ではなく、配列の `[` と `]` の 2 バイトを加える
        nextBytes = 2 + sampleJsonBytes;
    }
    if (nextBytes > MAX_SAMPLES_JSON_BYTES) {
        throw new Error(
            `samples JSON exceeds limit: at most ${MAX_SAMPLES_JSON_BYTES} bytes ` +
                `per media segment, got ${nextBytes}`,
        );
    }
    return nextBytes;
}

/**
 * サンプルデータの取得元のバイト長を返す。
 *
 * @param {{ kind: "data", data: Uint8Array } | {
 *     kind: "chunk",
 *     chunk: EncodedVideoChunk | EncodedAudioChunk,
 *     keyChunk: Uint8Array | undefined,
 * }} source
 * @returns {number}
 */
export function sampleDataSourceSize(source) {
    if (source.kind === "data") {
        return source.data.length;
    }
    if (source.keyChunk === undefined) {
        return source.chunk.byteLength;
    }
    return source.keyChunk.length;
}

/**
 * 1 メディアセグメント分のサンプルデータを保持する単一バッファ。
 */
export class WebCodecsPayloadBuffer {
    /** @type {Uint8Array} */
    #buffer = new Uint8Array(0);
    #length = 0;

    /**
     * 追加後のペイロード長が上限を超えないか検査する。
     *
     * @param {number} byteLength
     */
    assertCanAdd(byteLength) {
        const nextLength = this.#length + byteLength;
        if (nextLength > MAX_PAYLOAD_BYTES) {
            throw new Error(
                `sample payload exceeds limit: at most ${MAX_PAYLOAD_BYTES} bytes ` +
                    `per media segment, got ${nextLength}`,
            );
        }
    }

    /**
     * サンプルデータの配列をバッファへ追加する。
     *
     * @param {Uint8Array} data
     */
    writeData(data) {
        this.assertCanAdd(data.length);
        this.#ensureCapacity(data.length);
        this.#buffer.set(data, this.#length);
        this.#length += data.length;
    }

    /**
     * WebCodecs のチャンクをバッファへ追加する。
     *
     * AV1 の設定取得でコピー済みのキーチャンクがある場合はそのデータを使い、
     * ない場合はチャンクの `copyTo` で追加先のバッファへ直接書く。
     *
     * @param {EncodedVideoChunk | EncodedAudioChunk} chunk
     * @param {Uint8Array | undefined} keyChunk
     */
    writeChunk(chunk, keyChunk) {
        if (keyChunk === undefined) {
            const dataSize = chunk.byteLength;
            this.assertCanAdd(dataSize);
            this.#ensureCapacity(dataSize);
            const end = this.#length + dataSize;
            chunk.copyTo(this.#buffer.subarray(this.#length, end));
            this.#length = end;
            return;
        }
        this.writeData(keyChunk);
    }

    /**
     * 使用中の範囲のビューを返す。
     *
     * 返したビューは内部バッファを参照する。呼び出し側で変更せず、次の追加や
     * `reset()` をまたいで保持せず、その場で消費すること。
     *
     * @returns {Uint8Array}
     */
    view() {
        return this.#buffer.subarray(0, this.#length);
    }

    /**
     * バッファへの参照と使用長をリセットする。
     */
    reset() {
        this.#buffer = new Uint8Array(0);
        this.#length = 0;
    }

    /**
     * ペイロードを追加できる容量を確保する。
     *
     * 初回は必要な長さ、以降は必要な長さと現在の容量の倍の大きい方を上限で打ち切る。
     *
     * @param {number} additionalBytes
     */
    #ensureCapacity(additionalBytes) {
        const required = this.#length + additionalBytes;
        if (required <= this.#buffer.length) {
            return;
        }
        let nextLength = required;
        if (this.#buffer.length > 0) {
            nextLength = Math.min(
                MAX_PAYLOAD_BYTES,
                Math.max(required, this.#buffer.length * 2),
            );
        }
        const nextBuffer = new Uint8Array(nextLength);
        nextBuffer.set(this.#buffer.subarray(0, this.#length), 0);
        this.#buffer = nextBuffer;
    }
}
