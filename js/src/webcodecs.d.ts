import type { Fmp4SegmentMuxerOptions } from "./mp4_wasm.js";

/**
 * WebCodecs の `decoderConfig.description` に指定できる値。
 */
export type WebCodecsDescription = ArrayBuffer | ArrayBufferView | number[];

/**
 * WebCodecs の映像エンコーダー設定。
 */
export interface WebCodecsVideoTrackConfig {
    /** WebCodecs の codec 文字列 (`avc1.42E01E` など)。 */
    codec: string;
    /** 映像の幅 (ピクセル)。 */
    width: number;
    /** 映像の高さ (ピクセル)。 */
    height: number;
    /** `VideoEncoder` の `output` が返す `decoderConfig.description`。 */
    description?: WebCodecsDescription;
}

/**
 * WebCodecs の音声エンコーダー設定。
 */
export interface WebCodecsAudioTrackConfig {
    /** WebCodecs の codec 文字列 (`mp4a.40.2` など)。 */
    codec: string;
    /** サンプリング周波数 (Hz)。 */
    sampleRate?: number;
    /** チャンネル数。 */
    channelCount?: number;
    /** `AudioEncoder` の `output` が返す `decoderConfig.description`。 */
    description?: WebCodecsDescription;
}

/**
 * `WebCodecsFmp4Muxer` のオプション。
 */
export interface WebCodecsFmp4MuxerOptions {
    /** セグメントの作成時刻 (UNIX エポックからの秒数)。 */
    creationTimestampSecs?: number;
    /** `Fmp4SegmentMuxer` にそのまま渡すオプション。 */
    muxerOptions?: Omit<
        Fmp4SegmentMuxerOptions,
        "creationTimestampSecs" | "video" | "audio" | "subtitle"
    >;
    /** 映像トラックの設定。 */
    video?: WebCodecsVideoTrackConfig;
    /** 音声トラックの設定。 */
    audio?: WebCodecsAudioTrackConfig;
}

/**
 * `addVideoChunk()` のオプション。
 */
export interface WebCodecsVideoChunkOptions {
    /**
     * `EncodedVideoChunk.duration` が null の場合に使う duration (マイクロ秒)。
     * 実際に使う duration (`EncodedVideoChunk.duration` またはこの値) は、四捨五入して
     * 1 以上 4294967295 以下にする。
     */
    duration?: number;
    /**
     * PTS と DTS の差 (マイクロ秒)。省略時は timestamp とデコード順から計算する。AV1 では非ゼロを指定できない。
     * 指定値も省略時に計算した値も、-2147483648 以上 4294967295 以下の整数にする。
     * 同じトラックのサンプルを同じ `createMediaSegment()` / `createMediaSegmentWithSidx()` に渡すときは、
     * 負値と 2147483647 を超える値を混在させない。
     */
    compositionTimeOffset?: number;
    /** `VideoEncoder` の `output` が返す `decoderConfig`。description と VP9 の色空間を取得する。 */
    decoderConfig?: Pick<VideoDecoderConfig, "description" | "codedWidth" | "codedHeight" | "colorSpace">;
}

/**
 * `addAudioChunk()` のオプション。
 */
export interface WebCodecsAudioChunkOptions {
    /**
     * `EncodedAudioChunk.duration` が null の場合に使う duration (マイクロ秒)。
     * 実際に使う duration (`EncodedAudioChunk.duration` またはこの値) は、四捨五入して
     * 1 以上 4294967295 以下にする。
     */
    duration?: number;
    /** `AudioEncoder` の `output` が返す `decoderConfig`。description の遅延取得に使う。 */
    decoderConfig?: Pick<AudioDecoderConfig, "description">;
}

/**
 * WebCodecs の EncodedVideoChunk / EncodedAudioChunk から fMP4 を生成する。
 *
 * ブラウザーではインスタンスを作る前に wasm の `init()` を完了させてください。
 * Node.js ではインスタンスを作る前に `@shiguredo/mp4` を読み込んでください。
 *
 * 1 つのメディアセグメントに保留できる量には、映像と音声の合計で次の上限があります。
 *
 * - サンプル数: 32,768 件
 * - サンプルデータ: 32 MiB (33,554,432 バイト)
 * - サンプル JSON: 8 MiB (8,388,608 バイト、UTF-8 で配列の括弧と区切りを含む)
 *
 * 上限を超えるチャンクを `addVideoChunk()` / `addAudioChunk()` に渡すと `Error` が発生し、
 * 保留中のサンプル、トラック設定、時刻原点、次の DTS は変更されません。
 * サンプルエントリーをまだ送っていないトラックの最初のサンプルには、サンプルエントリーも含まれます。
 * `decoderConfig.description` は `webCodecsSampleEntry()` に数値配列の JSON として渡され、
 * Wasm の JSON 長 8 MiB の上限を受けます。
 * 上限に達したら、それ以上追加する前に `createMediaSegment()` または
 * `createMediaSegmentWithSidx()` を呼んでセグメントを区切ってください。生成に成功するか
 * `free()` を呼ぶと、保留バッファと、保留サンプル数、ペイロード長、サンプル JSON 長の
 * カウンターはリセットされます。
 */
export class WebCodecsFmp4Muxer {
    /**
     * @param options 映像または音声のトラック設定。
     */
    constructor(options: WebCodecsFmp4MuxerOptions);

    /**
     * `EncodedVideoChunk` を 1 つ追加する。
     * AV1 で description を省略した場合は、最初のチャンクにキーフレームを渡す。
     * 保留量の上限を超える場合は `Error` を投げる。
     */
    addVideoChunk(chunk: EncodedVideoChunk, options?: WebCodecsVideoChunkOptions): void;

    /**
     * `EncodedAudioChunk` を 1 つ追加する。
     * 保留量の上限を超える場合は `Error` を投げる。
     */
    addAudioChunk(chunk: EncodedAudioChunk, options?: WebCodecsAudioChunkOptions): void;

    /**
     * 保留中のサンプルからメディアセグメントを生成する。サンプルが 1 つ以上必要。
     */
    createMediaSegment(): Uint8Array;

    /**
     * 保留中のサンプルから `sidx` 付きメディアセグメントを生成する。サンプルが 1 つ以上必要。
     */
    createMediaSegmentWithSidx(): Uint8Array;

    /**
     * 初期化セグメント (`ftyp` + `moov`) を返す。
     *
     * メディアセグメントを 1 つ以上生成した後に呼ぶ必要がある。
     */
    initSegment(): Uint8Array;

    /**
     * ランダムアクセス用の `mfra` ボックスを返す。
     * メディアセグメントを 1 つ以上生成し、ファイルの先頭に置く初期化セグメントを確定してから呼ぶ。
     */
    mfra(): Uint8Array;

    /**
     * wasm 側のメモリを解放する。
     */
    free(): void;
}
