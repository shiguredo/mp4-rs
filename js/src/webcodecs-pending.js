// @ts-check

/**
 * @import {
 *     MuxSample,
 *     SampleEntry,
 * } from "./mp4_wasm.js"
 */

/** @typedef {"video" | "audio"} TrackKind */

// WebCodecs の timestamp / duration はマイクロ秒なので、fMP4 の timescale も
// マイクロ秒に揃える。これにより duration をそのままサンプルに写せる。
const TIMESCALE = 1_000_000;

// ISO/IEC 14496-12:2022 8.8.8 の trun の sample_duration は unsigned 32-bit であり、
// コアの Wasm は JSON の duration を u32、composition_time_offset を
// i32::MIN..=u32::MAX として読む。JS 側では duration を四捨五入して 1 以上
// u32::MAX 以下にし、composition_time_offset は i32::MIN..=u32::MAX の整数にする。
// これらを先に検証し、失敗したバッチが再試行できなくなるのを防ぐ。
// なお、ここでの扱いは ISO/IEC 14496-12:2022 に基づくものであり、将来の改訂で変わる可能性がある。
const MAX_U32 = 4_294_967_295;
const MAX_I32 = 2_147_483_647;
const MIN_COMPOSITION_TIME_OFFSET = -2_147_483_648;

/**
 * トラックごとの `sample_entry` の送信状態と、保留バッチの `composition_time_offset` の状態。
 *
 * `sampleEntrySent` は成功したメディアセグメントで `sample_entry` を送信済みか、
 * `sampleEntryPending` は現在の保留バッチに `sample_entry` を含めたかである。
 * 両方を分けることで、失敗したバッチを再試行しても送信済みにしない。
 * `hasNegativeOffset` / `hasLargePositiveOffset` は、同じトラックのバッチに
 * 負値と `i32::MAX` 超の `composition_time_offset` が混在していないかを判定するために使う。
 *
 * @typedef {object} TrackState
 * @property {boolean} sampleEntrySent
 * @property {boolean} sampleEntryPending
 * @property {boolean} hasNegativeOffset 保留バッチに負の `composition_time_offset` があるか。
 * @property {boolean} hasLargePositiveOffset 保留バッチに `i32::MAX` 超の `composition_time_offset` があるか。
 */

/**
 * 保留バッチに追加するサンプル。
 *
 * @typedef {object} PendingSampleInput
 * @property {TrackKind} trackKind
 * @property {SampleEntry} sampleEntry
 * @property {boolean} keyframe
 * @property {number | undefined} duration
 * @property {number | null} compositionTimeOffset
 * @property {Uint8Array} data
 */

/**
 * WebCodecs のサンプルをメディアセグメント用の保留バッチにする。
 *
 * 公開 API にはサンプルエントリーを差し替える経路がないため、トラックごとの
 * 最初のサンプルにだけ `sample_entry` を JSON に含め、以降はキーを省略する。
 * コアの `Fmp4SegmentMuxer` は `sample_entry` を省略したサンプルに、同じトラックの
 * 直前のサンプルのエントリーを使うため、2 件目以降はキーを省略できる。
 * 入力の検証、同じトラックのバッチで表現できない `composition_time_offset` の混在の拒否、
 * 保留バッチの JSON 化と、セグメント生成成功後の送信状態の更新を担当する。
 */
export class WebCodecsPendingBatch {
    /** @type {MuxSample[]} */
    #samples = [];
    /** @type {Uint8Array[]} */
    #chunks = [];
    #chunkSize = 0;
    /** @type {Map<TrackKind, TrackState>} */
    #trackStates = new Map();

    /**
     * サンプルを保留バッチに追加し、`sample_entry` を含めるかを決める。
     *
     * 入力を検証してから状態を更新する。拒否したサンプルでは、保留バッチの
     * サンプル、チャンク、トラックの `sample_entry` の送信状態と、
     * `composition_time_offset` の混在判定フラグを変更しない。
     *
     * @param {PendingSampleInput} sample
     * @returns {number} 丸めた duration。
     */
    addSample(sample) {
        const duration = Number(sample.duration);
        if (!Number.isFinite(duration) || duration <= 0) {
            throw new Error(
                `sample duration must be a positive finite number, got ${String(sample.duration)}`,
            );
        }
        const roundedDuration = Math.round(duration);
        if (roundedDuration <= 0) {
            throw new Error(
                `sample duration must round to a positive integer, got ${String(sample.duration)}`,
            );
        }
        if (roundedDuration > MAX_U32) {
            throw new Error(
                `sample duration must round to at most ${MAX_U32}, ` +
                    `got ${String(sample.duration)}`,
            );
        }
        const compositionTimeOffset = sample.compositionTimeOffset === null
            ? null
            : Number(sample.compositionTimeOffset);
        if (compositionTimeOffset !== null && !Number.isInteger(compositionTimeOffset)) {
            throw new Error(
                `compositionTimeOffset must be an integer, got ${String(sample.compositionTimeOffset)}`,
            );
        }
        if (
            compositionTimeOffset !== null &&
            (compositionTimeOffset < MIN_COMPOSITION_TIME_OFFSET || compositionTimeOffset > MAX_U32)
        ) {
            throw new Error(
                `compositionTimeOffset must be between ${MIN_COMPOSITION_TIME_OFFSET} and ${MAX_U32}, ` +
                    `got ${String(sample.compositionTimeOffset)}`,
            );
        }
        if (sample.data.length === 0) {
            throw new Error(`sample data must not be empty, got ${sample.data.length} bytes`);
        }
        const trackState = this.#getTrackState(sample.trackKind);
        // ISO/IEC 14496-12:2022 8.8.8 では trun の version 0 が unsigned 32-bit、
        // version 1 が signed 32-bit の composition time offset を持つ。コアは同じトラックの
        // バッチに負値があると version 1 を選び、i32::MAX 超の値と混在できないため、
        // trun のエンコードで失敗する前にここで拒否する。将来の改訂で変わる可能性がある。
        const hasNegativeOffset = compositionTimeOffset !== null && compositionTimeOffset < 0;
        const hasLargePositiveOffset = compositionTimeOffset !== null &&
            compositionTimeOffset > MAX_I32;
        if (
            (hasNegativeOffset && trackState.hasLargePositiveOffset) ||
            (hasLargePositiveOffset && trackState.hasNegativeOffset)
        ) {
            throw new Error(
                `compositionTimeOffset cannot mix negative values and values greater than ${MAX_I32} ` +
                    `in the same track batch, got ${String(sample.compositionTimeOffset)}`,
            );
        }
        const includeSampleEntry = !trackState.sampleEntrySent && !trackState.sampleEntryPending;
        /** @type {MuxSample} */
        const muxSample = {
            track_kind: sample.trackKind,
            timescale: TIMESCALE,
            ...(includeSampleEntry ? { sample_entry: sample.sampleEntry } : {}),
            duration: roundedDuration,
            keyframe: sample.keyframe,
            composition_time_offset: compositionTimeOffset,
            data_size: sample.data.length,
        };
        this.#samples.push(muxSample);
        this.#chunks.push(sample.data);
        this.#chunkSize += sample.data.length;
        if (includeSampleEntry) {
            trackState.sampleEntryPending = true;
        }
        if (hasNegativeOffset) {
            trackState.hasNegativeOffset = true;
        }
        if (hasLargePositiveOffset) {
            trackState.hasLargePositiveOffset = true;
        }
        return roundedDuration;
    }

    /**
     * muxer に渡すサンプル JSON と連結済みのサンプルデータを返す。
     *
     * セグメント生成に失敗しても状態を変更しないため、同じ結果で再試行できる。
     * サンプルが 1 件もない場合は例外を投げる。
     *
     * @returns {{ samplesJson: string, data: Uint8Array }}
     */
    buildSegmentInputs() {
        if (this.#samples.length === 0) {
            throw new Error("no samples have been added");
        }
        const data = new Uint8Array(this.#chunkSize);
        let offset = 0;
        for (const chunk of this.#chunks) {
            data.set(chunk, offset);
            offset += chunk.length;
        }
        return { samplesJson: JSON.stringify(this.#samples), data };
    }

    /**
     * メディアセグメント生成に成功したときに、送信状態と保留バッチを更新する。
     *
     * `sample_entry` を含めたトラックだけを送信済みにし、保留状態を解除する。
     * `buildSegmentInputs()` の直後に、その入力でセグメント生成が成功した場合だけ呼ぶ。
     */
    commit() {
        for (const trackState of this.#trackStates.values()) {
            if (trackState.sampleEntryPending) {
                trackState.sampleEntrySent = true;
                trackState.sampleEntryPending = false;
            }
        }
        this.#resetBatchState();
    }

    /**
     * 保留中のサンプルとデータを破棄し、各トラックの保留状態を解除する。
     *
     * 送信済みの状態は変更しない。
     */
    clear() {
        for (const trackState of this.#trackStates.values()) {
            trackState.sampleEntryPending = false;
        }
        this.#resetBatchState();
    }

    /**
     * 保留中のサンプル、データ、`composition_time_offset` の混在判定フラグを空にする。
     */
    #resetBatchState() {
        for (const trackState of this.#trackStates.values()) {
            trackState.hasNegativeOffset = false;
            trackState.hasLargePositiveOffset = false;
        }
        this.#samples = [];
        this.#chunks = [];
        this.#chunkSize = 0;
    }

    /**
     * トラックの状態を取得し、なければ作る。
     *
     * @param {TrackKind} trackKind
     * @returns {TrackState}
     */
    #getTrackState(trackKind) {
        let trackState = this.#trackStates.get(trackKind);
        if (trackState === undefined) {
            trackState = {
                sampleEntrySent: false,
                sampleEntryPending: false,
                hasNegativeOffset: false,
                hasLargePositiveOffset: false,
            };
            this.#trackStates.set(trackKind, trackState);
        }
        return trackState;
    }
}
