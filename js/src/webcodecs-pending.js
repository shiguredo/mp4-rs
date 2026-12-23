// @ts-check

/**
 * @import {
 *     MuxSample,
 *     SampleEntry,
 * } from "./mp4_wasm.js"
 */

import {
    MAX_I32,
    MAX_SAMPLE_COUNT,
    nextSamplesJsonBytes,
    parseCompositionTimeOffset,
    parseSampleDuration,
    sampleDataSourceSize,
    TIMESCALE,
    utf8ByteLength,
    WebCodecsPayloadBuffer,
} from "./webcodecs-pending-utils.js";

/** @typedef {"video" | "audio"} TrackKind */

/**
 * トラックごとの `sample_entry` の送信状態と、保留バッチの `composition_time_offset` の状態。
 * `sampleEntrySent` は成功したメディアセグメントで `sample_entry` を送信済みか、
 * `sampleEntryPending` は現在の保留バッチに `sample_entry` を含めたかである。
 * 両方を分けることで、失敗したバッチを再試行しても送信済みにしない。`hasNegativeOffset` /
 * `hasLargePositiveOffset` は、同じトラックのバッチに負値と `i32::MAX` 超の
 * `composition_time_offset` が混在していないかを判定するために使う。
 * @typedef {object} TrackState
 * @property {boolean} sampleEntrySent
 * @property {boolean} sampleEntryPending
 * @property {boolean} hasNegativeOffset 保留バッチに負の `composition_time_offset` があるか。
 * @property {boolean} hasLargePositiveOffset 保留バッチに `i32::MAX` 超の `composition_time_offset` があるか。
 */

/**
 * 保留バッチに追加するサンプルの共通メタデータ。
 * @typedef {object} PendingSampleMetadata
 * @property {TrackKind} trackKind
 * @property {SampleEntry} sampleEntry
 * @property {boolean} keyframe
 * @property {number | undefined} duration
 * @property {number | null} compositionTimeOffset
 */

/** @typedef {PendingSampleMetadata & { data: Uint8Array }} PendingSampleInput */

/**
 * WebCodecs のチャンクを渡して保留バッチに追加する入力。
 * @typedef {PendingSampleMetadata & {
 *     chunk: EncodedVideoChunk | EncodedAudioChunk,
 *     keyChunk: Uint8Array | undefined,
 * }} PendingChunkSampleInput
 */

/**
 * 保留バッチに入れるサンプルデータの取得元。
 * @typedef {{ kind: "data", data: Uint8Array } | {
 *     kind: "chunk",
 *     chunk: EncodedVideoChunk | EncodedAudioChunk,
 *     keyChunk: Uint8Array | undefined,
 * }} SampleDataSource
 */

/**
 * WebCodecs のサンプルをメディアセグメント用の保留バッチにする。
 * 公開 API にはサンプルエントリーを差し替える経路がないため、トラックごとの最初のサンプルにだけ
 * `sample_entry` を JSON に含め、以降はキーを省略する。コアの `Fmp4SegmentMuxer` は
 * `sample_entry` を省略したサンプルに同じトラックの直前のサンプルのエントリーを使うため、2 件目以降はキーを省略できる。
 * 入力の検証、同じトラックのバッチで表現できない `composition_time_offset` の混在の拒否、
 * 保留量とサンプル JSON 長の上限検査、JSON 化と、セグメント生成成功後の送信状態の更新を担当する。
 */
export class WebCodecsPendingBatch {
    /** @type {MuxSample[]} */
    #samples = [];
    #payload = new WebCodecsPayloadBuffer();
    #samplesJsonBytes = 0;
    /** @type {Map<TrackKind, TrackState>} */
    #trackStates = new Map();

    /**
     * チャンクを追加する前に、サンプル数とペイロード長の上限を検査する。
     * 上限を超える場合は例外を投げ、保留内容とバッファを変更しない。
     * サンプル JSON 長はここでは検査せず、サンプルエントリーの解決後に判定する。
     * `WebCodecsFmp4Muxer.#addChunk` がサンプルエントリーの解決とチャンクデータのコピーより前に呼ぶ。
     * @param {number} byteLength
     */
    assertCanAddChunk(byteLength) {
        this.#assertCanAddSample(byteLength);
    }

    /**
     * サンプルデータの配列を保留バッチに追加し、`sample_entry` を含めるかを決める。
     * 入力を検証してから状態を更新する。拒否したサンプルでは、保留バッチのサンプル、
     * 保留データ、トラックの `sample_entry` の送信状態と混在判定フラグを変更しない。
     * @param {PendingSampleInput} sample
     * @returns {number} 丸めた duration。
     */
    addSample(sample) {
        return this.#appendSample(sample, {
            kind: "data",
            data: sample.data,
        });
    }

    /**
     * WebCodecs のチャンクを保留バッチに追加し、`sample_entry` を含めるかを決める。
     * 通常はチャンクの `copyTo` で保留バッファへ直接コピーし、AV1 の設定取得で
     * コピー済みのキーチャンクがある場合はそのデータを使う。拒否したサンプルでは保留内容、
     * 送信状態、混在判定フラグを変更しない。
     * @param {PendingChunkSampleInput} sample
     * @returns {number} 丸めた duration。
     */
    addChunkSample(sample) {
        return this.#appendSample(sample, {
            kind: "chunk",
            chunk: sample.chunk,
            keyChunk: sample.keyChunk,
        });
    }

    /**
     * muxer に渡すサンプル JSON と、保留バッファの使用範囲のビューを返す。
     * 返り値の `data` は内部バッファを参照するため、呼び出し側で変更しないこと。
     * 追加や commit / clear をまたいで保持せず、その場で消費すること。セグメント生成に失敗しても状態を変更しないため、同じ結果で再試行できる。
     * サンプルが 1 件もない場合は例外を投げる。
     * @returns {{ samplesJson: string, data: Uint8Array }}
     */
    buildSegmentInputs() {
        if (this.#samples.length === 0) {
            throw new Error("no samples have been added");
        }
        return {
            samplesJson: JSON.stringify(this.#samples),
            data: this.#payload.view(),
        };
    }

    /**
     * メディアセグメント生成に成功したときに、送信状態と保留バッチを更新する。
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
     * 保留バッファへの参照と各カウンターをリセットする。送信済みの状態は変更しない。
     */
    clear() {
        for (const trackState of this.#trackStates.values()) {
            trackState.sampleEntryPending = false;
        }
        this.#resetBatchState();
    }

    /**
     * 保留バッチの状態と入力を検証し、バッファへ追加して状態を更新する。
     * @param {PendingSampleMetadata} metadata
     * @param {SampleDataSource} source
     * @returns {number} 丸めた duration。
     */
    #appendSample(metadata, source) {
        const roundedDuration = parseSampleDuration(metadata.duration);
        const compositionTimeOffset = parseCompositionTimeOffset(metadata.compositionTimeOffset);
        const dataSize = sampleDataSourceSize(source);
        if (dataSize === 0) {
            throw new Error(`sample data must not be empty, got ${dataSize} bytes`);
        }
        this.#assertCanAddSample(dataSize);
        const existingTrackState = this.#trackStates.get(metadata.trackKind);
        // ISO/IEC 14496-12:2022 8.8.8 では trun の version 0 が unsigned 32-bit、
        // version 1 が signed 32-bit の composition time offset を持つ。コアは同じトラックの
        // バッチに負値があると version 1 を選び、i32::MAX 超の値と混在できないため、
        // trun のエンコードで失敗する前にここで拒否する。将来の改訂で変わる可能性がある。
        const hasNegativeOffset = compositionTimeOffset !== null && compositionTimeOffset < 0;
        const hasLargePositiveOffset = compositionTimeOffset !== null &&
            compositionTimeOffset > MAX_I32;
        let includeSampleEntry = true;
        if (existingTrackState) {
            if (
                (hasNegativeOffset && existingTrackState.hasLargePositiveOffset) ||
                (hasLargePositiveOffset && existingTrackState.hasNegativeOffset)
            ) {
                throw new Error(
                    `compositionTimeOffset cannot mix negative values and values greater than ${MAX_I32} ` +
                        `in the same track batch, got ${String(metadata.compositionTimeOffset)}`,
                );
            }
            includeSampleEntry = existingTrackState.sampleEntrySent === false &&
                existingTrackState.sampleEntryPending === false;
        }
        /** @type {MuxSample} */
        const muxSample = {
            track_kind: metadata.trackKind,
            timescale: TIMESCALE,
            ...(includeSampleEntry ? { sample_entry: metadata.sampleEntry } : {}),
            duration: roundedDuration,
            keyframe: metadata.keyframe,
            composition_time_offset: compositionTimeOffset,
            data_size: dataSize,
        };
        const nextBytes = nextSamplesJsonBytes(
            this.#samplesJsonBytes,
            this.#samples.length,
            utf8ByteLength(JSON.stringify(muxSample)),
        );
        if (source.kind === "data") {
            this.#payload.writeData(source.data);
        } else {
            this.#payload.writeChunk(source.chunk, source.keyChunk);
        }
        this.#samplesJsonBytes = nextBytes;
        this.#samples.push(muxSample);
        const trackState = this.#getTrackState(metadata.trackKind);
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
     * サンプル数とペイロード長の上限を検査する。
     * @param {number} additionalBytes
     */
    #assertCanAddSample(additionalBytes) {
        if (this.#samples.length >= MAX_SAMPLE_COUNT) {
            throw new Error(
                `sample count exceeds limit: at most ${MAX_SAMPLE_COUNT} samples ` +
                    `per media segment, got ${this.#samples.length + 1}`,
            );
        }
        this.#payload.assertCanAdd(additionalBytes);
    }

    /**
     * 保留中のサンプル、データ、カウンター、`composition_time_offset` の混在判定フラグを空にする。
     */
    #resetBatchState() {
        for (const trackState of this.#trackStates.values()) {
            trackState.hasNegativeOffset = false;
            trackState.hasLargePositiveOffset = false;
        }
        this.#samples = [];
        this.#payload.reset();
        this.#samplesJsonBytes = 0;
    }

    /**
     * トラックの状態を取得し、なければ作る。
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
