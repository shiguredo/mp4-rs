//! shiguredo_mp4 の WebAssembly バインディング
//!
//! `shiguredo_mp4` の mux / demux 機能を JavaScript / TypeScript から利用できる形で公開する。
//! 生ポインタの受け渡しは行わず、文字列・バイト列・ハンドル型のみを境界に出す。
//!
//! # データ表現
//!
//! トラック情報・サンプル情報・サンプルエントリーは JSON 文字列として受け渡す。
//! バイナリデータ（SPS / PPS / NALU 等）は数値配列として表現する。
//! JSON のスキーマは `wasm/README.md` に記載している。
#![warn(missing_docs)]
// 生ポインタを扱わないため、unsafe の混入を禁止する
#![forbid(unsafe_code)]

use wasm_bindgen::prelude::*;

pub use webcodecs::web_codecs_sample_entry;

mod boxes;
mod boxes_av01;
mod boxes_avc1;
mod boxes_cenc_entry;
mod boxes_enca;
mod boxes_encv;
mod boxes_flac;
mod boxes_hev1;
mod boxes_hevc;
mod boxes_hvc1;
mod boxes_mp4a;
mod boxes_opus;
mod boxes_stpp;
mod boxes_tx3g;
mod boxes_vp08;
mod boxes_vp09;
mod boxes_wvtt;
mod cenc;
mod convert;
mod demux;
mod fmp4_file_demux;
mod fmp4_segment_demux;
mod fmp4_segment_mux;
mod json_limit;
mod mp4_file_kind_detector;
mod mux;
mod mux_options;
mod mux_sample;
mod track;
mod webcodecs;

/// ライブラリのバージョンを返す
///
/// 返り値はルートの `Cargo.toml` の `version` と同じ値になる。
/// npm パッケージのバージョンと一致しているかを利用側で検証できる。
///
/// wasm-bindgen は借用文字列を返せないため `String` を返す。
#[wasm_bindgen]
pub fn version() -> String {
    env!("SHIGUREDO_MP4_VERSION").to_string()
}

/// JSON API の型定義
///
/// wasm-bindgen が生成する `.d.ts` に追記される。
/// 各メソッドは JSON 文字列を返すため、利用側で `JSON.parse()` した結果に
/// これらの型を付けることで補完が効く。
#[wasm_bindgen(typescript_custom_section)]
const TS_TYPES: &'static str = r#"
export type TrackKind = "audio" | "video" | "subtitle";
export type Mp4FileKind = "mp4" | "fragmented-mp4";

export interface RequiredInput {
    position: number;
    size: number | null;
}

export interface EditListEntry {
    segment_duration: number;
    media_time: number;
    media_rate: number;
}

export interface EditList {
    movie_timescale: number;
    media_timescale: number;
    entries: EditListEntry[];
}

export interface TrackInfo {
    track_id: number;
    kind: TrackKind;
    duration: number;
    timescale: number;
    movie_timescale: number;
    edit_list?: EditList;
}

export interface Subsample {
    bytesOfClearData: number;
    bytesOfProtectedData: number;
}

export interface EncryptionInfo {
    iv: number[];
    subsamples: Subsample[];
    kid: number[] | null;
    constantIv: number[] | null;
}

export interface SampleEntry {
    kind: string;
    [key: string]: unknown;
}

export interface Sample {
    track_id: number;
    sample_entry?: SampleEntry;
    keyframe: boolean;
    timestamp: number;
    duration: number;
    composition_time_offset: number | null;
    data_offset: number;
    data_size: number;
    encryption_info?: EncryptionInfo;
}

export interface PsshBox {
    version: number;
    systemId: number[];
    kids: number[][];
    data: number[];
}

export interface StypBox {
    majorBrand: string;
    minorVersion: number;
    compatibleBrands: string[];
}

export interface MuxSample {
    track_kind: TrackKind;
    timescale: number;
    duration: number;
    keyframe: boolean;
    composition_time_offset?: number | null;
    data_offset?: number;
    data_size: number;
    sample_entry?: SampleEntry | null;
    encryption_info?: EncryptionInfo | null;
}

export interface TrackMuxOptions {
    edit_list?: EditList;
}

export interface Mp4FileMuxerOptions {
    reservedMoovBoxSize?: number;
    creationTimestampSecs?: number;
    video?: TrackMuxOptions;
    audio?: TrackMuxOptions;
    subtitle?: TrackMuxOptions;
}

export interface Fmp4SegmentMuxerOptions {
    creationTimestampSecs?: number;
    video?: TrackMuxOptions;
    audio?: TrackMuxOptions;
    subtitle?: TrackMuxOptions;
    psshBoxes?: PsshBox[];
    styp?: StypBox | null;
    cmaf?: "cmfc" | null;
}

export interface WebCodecsSampleEntryConfig {
    kind: "video" | "audio";
    codec: string;
    description?: number[] | null;
    colorSpace?: {
        primaries?: string | null;
        transfer?: string | null;
        matrix?: string | null;
        fullRange?: boolean | null;
    } | null;
    width?: number;
    height?: number;
    sampleRate?: number;
    channelCount?: number;
}
"#;
