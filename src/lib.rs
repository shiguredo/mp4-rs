//! MP4 のボックスのエンコードおよびデコードを行うためのライブラリ
#![no_std]
#![warn(missing_docs)]
// MP4 データの処理を安全な Rust に限定する。
#![forbid(unsafe_code)]

extern crate alloc;

mod auxiliary;
mod basic_types;
pub mod bitstream;
mod box_validation;
pub mod boxes;
mod boxes_cenc;
mod boxes_fmp4;
mod boxes_moov_tree;
mod boxes_sample_entry;
mod codec;
pub mod codec_string;
pub mod demux;
mod demux_fmp4_file;
mod demux_fmp4_segment;
mod demux_mp4_file;
mod demux_mp4_file_kind_detector;
pub mod descriptors;
pub mod docs;
pub mod mux;
mod mux_fmp4_segment;
mod mux_mp4_file;

pub use basic_types::{
    BaseBox, BoxHeader, BoxSize, BoxType, Either, FixedPointNumber, FullBox, FullBoxFlags,
    FullBoxHeader, LanguageCode, Mp4File, Mp4FileTime, SampleFlags, TrackKind, Uint, Utf8String,
};
pub use codec::{Decode, Encode, Error, ErrorKind, Result};

// [NOTE]
// Windows 環境では aux.rs というファイル名が予約語で、リポジトリに含まれていると git clone に失敗するため、
// ファイル名自体は auxiliary.rs にして lib.rs の中で aux モジュール以下に再エクスポートしている。
pub mod aux {
    //! MP4 の仕様とは直接は関係がない、実装上便利な補助的なコンポーネントを集めたモジュール

    pub use crate::auxiliary::{
        ChunkAccessor, SampleAccessor, SampleTableAccessor, SampleTableAccessorError,
    };
}
