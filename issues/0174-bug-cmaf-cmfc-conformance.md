# CMAF の `cmfc` 出力を ISO/IEC 23000-19:2024 の制約に適合させる

- Created: 2026-12-19
- Completed: 2026-12-19
- Branch: feature/fix-cmaf-cmfc-conformance
- Polished: {YYYY-MM-DD}

## 目的

`Fmp4SegmentMuxer` に `SegmentMuxerOptions::cmaf` を指定したときの出力を、ISO/IEC 23000-19:2024 の CMAF Track 制約に適合させる。現状は `cmfc` / `cmfs` のブランドと単一メディアトラックの構造しか検査しておらず、`tkhd`、`stss`、映像フラグメントの先頭 SAP、映像の composition offset と `elst`、音声・映像のサンプルエントリーなどの制約を満たさない入力でも、CMAF を名乗る出力を生成できる。あわせて、映像 CMAF トラック (9.2) と音声 CMAF トラック (10.2) の制約のうち、このライブラリが型付きで保持する範囲で検査できるものを満たす。

## 現状

- `Fmp4SegmentMuxer` は `cmaf: Some(CmafTrackFileBrand::Cmfc)` のとき、`ftyp` の `major_brand` を `cmfc`、`styp` の `major_brand` を `cmfs` にし、単一の `TrackKind`、1 `moof` 1 `traf`、1 `trak` だけを検査する。
- `tkhd` は全トラックで `flag_track_in_preview` が `false`、字幕トラックの `layer` が 0 のままで、映像・音声トラックの `flags` を 0x000007 にしていない。
- 非同期サンプルを含むトラックでも、初期化セグメントに空の `stss` を書き出さない。
- 映像 CMAF フラグメントの先頭サンプルが同期サンプルであることを検査しない。
- 映像の `composition_time_offset` と `elst` の整合を検査しない。負の composition offset と `elst` の併用、正の composition offset があるフラグメントに `elst` がない入力、`elst.media_time` が最早の presentation time と一致しない入力、後続フラグメントが `elst.media_time` を下回る入力を受理する。
- `elst` のエントリー数、`edit_duration`、`media_rate` を検査しない。
- 音声トラックの `AudioSampleEntry` の `samplesize` と、映像トラックの `VisualSampleEntry` の `pasp` を検査しない。`pasp` の重複、`box_size` の不一致、`hSpacing` / `vSpacing` が 0 の入力も受理する。
- `pasp` による `tkhd.width` の正規化を行わない。先頭の映像サンプルエントリーが他の映像サンプルエントリーより小さい寸法でも受理する。
- wasm と SKILL のドキュメントに、非同期サンプルを後から観測した場合に初期化セグメントを取得し直す必要があることを書いていない。

## 設計方針

- `cmaf` 指定時、映像・音声トラックの `tkhd.flags` を 0x000007、字幕トラックの `layer` を -1 にし、全トラックで `track_in_preview` を有効にする (9.2.3 / 10.2.2 / 7.5.4)。
- 非同期サンプルを観測したトラックの初期化セグメントに空の `stss` を書き出す (7.5.17)。非同期サンプルを観測した後に初期化セグメントを出力済みの場合は、呼び出し側が `init_segment_bytes()` を呼び直す。wasm / SKILL のドキュメントにも明記する。
- 映像 CMAF フラグメントの先頭サンプルが同期サンプルでなければ `MuxError::EncodeError` を返す (9.2.8 a))。
- 映像の composition offset と `elst` を整合させる (9.2.5 / 9.2.7)。
  - 負の composition offset と `elst` は併用しない。
  - 正の composition offset があるフラグメントには offset `elst` を要求する。
  - 映像トラックに `elst` がある場合は、composition offset の有無にかかわらず `elst.media_time` を最早の presentation time と一致させ、後続フラグメントが `elst.media_time` を下回らないことを検査する。
  - version 1 の `trun` を使う場合は、各フラグメントの最早の presentation time が `baseMediaDecodeTime` と一致することを検査する。
- `elst` は 1 エントリー、`edit_duration` 0、`media_rate` 1.0 に限る (7.5.13)。
- 音声トラックの全サンプルエントリーが、このライブラリが型付きで保持する `AudioSampleEntry` で `samplesize` が 16 であることを要求する (10.2.5)。音声以外のサンプルエントリーや `samplesize` を解釈できないエントリーは拒否する。
- 映像トラックの全サンプルエントリーが、このライブラリが型付きで保持する `VisualSampleEntry` であることを要求する。`pasp` の `box_size`、payload 長、`hSpacing` / `vSpacing` が 0 でないこと、重複がないことを検査する (9.2.3)。`pasp` を解釈できないサンプルエントリーは拒否する。
- 先頭の映像サンプルエントリーの `width` / `height` が、全映像サンプルエントリーの `width` / `height` の最大値と等しいことを検査する (9.2.4)。ここでは `VisualSampleEntryFields` の `width` / `height` を使い、codec 固有の cropping は扱わない。
- 先頭の映像サンプルエントリーに `pasp` があれば、その値で `tkhd.width` をピクセルアスペクト比で正規化する。正規化幅が `tkhd.width` の `i16` 上限を超える場合は初期化セグメント生成時にエラーにする (9.2.3)。`pasp` がない場合の codec 固有の SAR (AVC / HEVC の SPS VUI 等) は扱わない。
- サンプルエントリーの検査はメディアセグメント生成時に内部状態へ取り込む前に行い、エラー時は内部状態を変更しない。
- 音声・字幕トラックの `elst` は構造制約だけを検査し、`media_time` の意味は検査しない。音声トラックの composition offset と offset edit list の整合も検査しない。これらの制約はライブラリの責務外であることを doc に明記する。
- エンコード済みビットストリームや CMAF メディアプロファイルの制約は検査しない。doc に明記する。
- wasm / SKILL のドキュメントを更新する。
- `CHANGES.md` の `## develop` に `[FIX]` を追加する。

## 完了条件

- 映像・音声トラックの `tkhd.flags` が 0x000007、字幕トラックの `layer` が -1、全トラックの `track_in_preview` が有効になる。
- 非同期サンプルを観測したトラックの初期化セグメントに空の `stss` が含まれ、同期サンプルだけのトラックには含まれない。
- 映像 CMAF フラグメントの先頭サンプルが同期サンプルでない場合に `MuxError::EncodeError` になる。
- 映像の composition offset と `elst` の不正な組み合わせが `MuxError::EncodeError` / `TimescaleMismatch` / `Overflow` になる。正しい組み合わせは出力できる。
- `elst` のエントリー数、`edit_duration`、`media_rate` の違反がエラーになる。
- 音声トラックの全サンプルエントリーが型付き `AudioSampleEntry` で `samplesize` 16 でない場合、映像トラックの全サンプルエントリーが型付き `VisualSampleEntry` でない場合、`pasp` の形式が不正な場合に `MuxError::EncodeError` になる。
- 先頭の映像サンプルエントリーの `width` / `height` が他の映像サンプルエントリーより小さい場合に `MuxError::EncodeError` になる。
- `pasp` による `tkhd.width` の正規化と、`i16` 上限を超える場合のエラーがテストされている。
- 制約検査でエラーを返した場合に、muxer の内部状態が変わらない。
- wasm / SKILL のドキュメントに、非同期サンプルを観測した後に初期化セグメントを取得し直す条件と、既知の未検査制約が書かれている。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `validate_cmaf_sample_entries` で、音声トラックの全サンプルエントリーが型付きの AudioSampleEntry で `samplesize` が 16 であること、映像トラックの全サンプルエントリーが型付きの VisualSampleEntry で `pasp` の形式が正しいこと、先頭の映像サンプルエントリーの `width` / `height` が全映像サンプルエントリーの最大値と等しいことを検査するようにした。検査は `resolve_segment_tracks` の結果を内部状態へ反映する前に行う。
- `build_init_trak` で、CMAF 指定時に映像・音声トラックの `tkhd.flags` を 0x000007、字幕トラックの `layer` を -1 にし、全トラックで `track_in_preview` を有効にした。非同期サンプルを観測したトラックには空の `stss` を書き出す。
- `resolve_segment_tracks` で、非同期サンプルの観測、負の composition offset の観測、最早の presentation time をトラックごとに記録するようにした。
- `validate_cmaf_segment_constraints` で、映像 CMAF フラグメントの先頭サンプルが同期サンプルであること、負の composition offset と `elst` の併用禁止、正の composition offset に offset `elst` を要求すること、version 1 `trun` の最早 presentation time が `baseMediaDecodeTime` と一致すること、映像 `elst` の `media_time` が最早 presentation time と一致し後続フラグメントがそれを下回らないことを検査するようにした。
- `validate_cmaf_edit_list_structure` / `validate_cmaf_edit_list_for_track` で、`elst` のエントリー数、`edit_duration`、`media_rate`、映像の `media_time` を検査するようにした。
- `extract_video_dimensions` / `find_pixel_aspect_ratio` / `normalize_tkhd_width` で、先頭の映像サンプルエントリーの `pasp` による `tkhd.width` の正規化と、正規化幅が `i16` の上限を超える場合のエラーを追加した。
- `SegmentMuxerOptions::cmaf`、`init_segment_bytes`、`create_media_segment_metadata` の doc と、`skills/shiguredo-mp4/SKILL.md`、`wasm/README.md`、`wasm/src/fmp4_segment_mux.rs` に、制約の内容、非同期サンプルを観測した後に初期化セグメントを取得し直す条件、既知の未検査制約 (音声の composition offset と offset edit list の整合、`pasp` がない場合のコーデック固有の SAR、音声・字幕の `elst.media_time`、ビットストリームと CMAF メディアプロファイルの制約) を明記した。
- `tests/test_mux_fmp4_segment/cmaf_output_constraints.rs` に、`tkhd`、空の `stss`、音声・映像サンプルエントリー、`pasp`、9.2.4 の最大寸法、`elst`、composition offset、正規化幅、状態が変わらないことのテストを追加した。既存の `cmaf_audio_valid_edit_list_is_accepted_without_media_time_check` の入力を、音声の `media_time` を検査しないことを実際に確認できる値に修正した。
- `validate_cmaf_segment_constraints` の累積時間の `checked_add` は `resolve_segment_tracks` と同じサンプル列を二重に検査していたため削除した。
- `CHANGES.md` の `## develop` に `[FIX]` を追加した。`cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功することを確認した。
