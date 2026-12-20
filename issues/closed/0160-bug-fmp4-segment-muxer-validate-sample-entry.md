# `Fmp4SegmentMuxer::create_media_segment_metadata` でエンコードできないサンプルエントリーを拒否する

- Created: 2026-11-24
- Completed: 2026-12-20
- Branch: feature/fix-fmp4-segment-muxer-validate-sample-entry
- Polished: 2026-12-20
- Deps-Closed: 0115, 0118, 0131, 0132, 0150, 0152, 0155, 0164, 0174

## 目的

`Fmp4SegmentMuxer::create_media_segment_metadata` / `create_media_segment_metadata_with_sidx` で、エンコードできないサンプルエントリーを受け取った時点で `MuxError::EncodeError` を返す。

CMAF を指定しない場合、または CMAF のサンプルエントリー検査を通る場合は、今はエラーが `init_segment_bytes` / `mfra_bytes` まで遅れる。利用側はメディアセグメントを出力した後で、初めて失敗を知る。しかも、取り込んだサンプルエントリーを取り除く手段がないため、その muxer では以降ずっと init segment と `mfra` を作れない。

本 issue の対象は、サンプルエントリーのエンコードに由来するエラーに限る。サンプルエントリーのエンコードに由来しない他のエラー（映像寸法の `i16` 上限、CMAF の `elst` 検査など）は対象外とする。

## 現状

`src/mux_fmp4_segment.rs`:

- `build_media_segment_bytes` は `self` を変更せず、`self.tracks` の複製 `next_tracks` に `resolve_segment_tracks` を適用したコミット候補を返す。`create_media_segment_metadata` / `create_media_segment_metadata_with_sidx` がすべての検査に成功した後にだけ `commit_media_segment_state` で状態をコミットする。そのため、エラーを返した場合は muxer の内部状態が変わらない（`create_media_segment_metadata_with_sidx` の doc にもこの契約がある）
- `resolve_segment_tracks` は、サンプルの `sample_entry` が既知のものと異なれば `TrackEntry::sample_entries` に加えるだけで、エンコードできるかは確かめない。字幕トラックでは、`sample_entries` に追加する前に、既存の先頭エントリーとハンドラー種別・メディアヘッダーの組が異なる場合に `MuxError::MixedSampleEntries` を返す検査がある。返す `moof` と `mdat` のヘッダーにはサンプルエントリーが含まれないため、CMAF を指定しない場合は `create_media_segment_metadata` は成功する
- `init_segment_bytes` は `build_init_moov` で組み立てた `moov` をエンコードし、サンプルエントリーはここで初めてエンコードされる。失敗すると `MuxError::EncodeError` を返す
- `mfra_bytes` は内部で `init_segment_bytes` を呼ぶため、同じエラーになる
- 取り込んだサンプルエントリーは `sample_entries` に残るため、`init_segment_bytes` と `mfra_bytes` はその後ずっと失敗する。公開 API に、取り込んだサンプルエントリーを取り除く手段はない

エンコード時に検査されるサンプルエントリーの例:

- 宣言サイズが、ヘッダーとペイロードの長さの合計と食い違う `UnknownBox`、または `BoxType::Normal(*b"uuid")` の `UnknownBox` を含むもの。`UnknownBox::encode` や `BoxHeader::encode` が `ErrorKind::InvalidInput` を返す
- `metadata_blocks` が空か、先頭が STREAMINFO でないか、最終ブロックフラグが末尾のブロックだけに立っていない `DflaBox` を持つ `SampleEntry::Flac`。`DflaBox::encode` が `ErrorKind::InvalidInput` を返す

`CHANGES.md` の `## develop` にある `UnknownBox::encode` と `DflaBox::encode` の検査の項目は、こうしたサンプルエントリーを渡した場合に `Fmp4SegmentMuxer::init_segment_bytes` が `MuxError::EncodeError` を返す、と書いている。`mfra_bytes` も内部で `init_segment_bytes` を呼ぶため同じエラーになる、というサブ項目もある。

`Mp4FileMuxer::append_sample` の同種の問題は 0155 で対応済みである。投入の経路（`resolve_segment_tracks`）とエラーの出る API（`init_segment_bytes` / `mfra_bytes`）が異なるため、本 issue で Fmp4 側を別に扱う。

## 設計方針

- `resolve_segment_tracks` で、新しいサンプルエントリーを `sample_entries` に加える前に、`sample_entry.encode_to_vec()?` でエンコードできるか確かめる。できなければ `MuxError::EncodeError` を返す。理由には、エンコードが返したエラー（これまで `init_segment_bytes` が返していたもの）をそのまま使う
- 検査は既存の字幕トラックの `MixedSampleEntries` 検査の後、`sample_entries` への追加の前に置く。既存検査を維持し、字幕の `MixedSampleEntries` と新しい検査の間のエラー種別の優先順位はテストで固定しない
- 検査は `next_tracks` に対して行うため、エラーを返した場合も muxer の内部状態は変わらない。この契約を崩さない
- 既知のサンプルエントリーと同じものや、`sample_entry` を省略したサンプルは、取り込み時に検査済みなので改めて検査しない
- CMAF を指定した場合は、既存の CMAF のトラック構造の検査が新しい検査より先に失敗することがある。CMAF のサンプルエントリーの検査は新しい検査より後に実行されるため、エンコードできない新しいサンプルエントリーでは新しい検査のエラーが返る。エンコードできるが CMAF の制約に反するエントリーでは CMAF の検査のエラーが返る
- `create_media_segment_metadata` / `create_media_segment_metadata_with_sidx` の doc に、このエラー条件を書く
- `init_segment_bytes` / `mfra_bytes` の公開挙動とエラー条件は変えない。不正なサンプルエントリーは create 側で拒否されるため、そのエンコードエラーは `init_segment_bytes` / `mfra_bytes` では返らない
- `CHANGES.md` の `## develop` に `[FIX]` を追加し、`Fmp4SegmentMuxer::create_media_segment_metadata` / `create_media_segment_metadata_with_sidx` がエンコードできないサンプルエントリーを投入時に `MuxError::EncodeError` で拒否し、内部状態を変更しないことを書く。あわせて既存の `UnknownBox::encode` と `DflaBox::encode` の 2 エントリの Fmp4 側を `Fmp4SegmentMuxer::create_media_segment_metadata` に更新し、`UnknownBox::encode` のエントリにある `Fmp4SegmentMuxer::mfra_bytes` のサブ項目を削除または修正する
- 既存の `tests/test_mux_fmp4_segment/cmaf_output_constraints.rs` の `cmaf_video_pasp_values_and_box_size_are_validated` は、`pasp` のサイズ不一致を `"pasp box size mismatch"` として確かめている。新しい検査が先に返るため、このケースは新しいエラー理由（`UnknownBox size mismatch`）に合わせて更新するか削除する。`find_pixel_aspect_ratio` のサイズ不一致検査は到達不能になるため、削除するか、到達しない理由をコメントに書く

## 完了条件

- `tests/test_mux_fmp4_segment/sample_entry_validation.rs` に次のテストを追加し、`tests/test_mux_fmp4_segment.rs` から `#[path = ...] mod sample_entry_validation;` で読み込む。テストでは `Fmp4SegmentMuxer::new()`（CMAF なし）を使う
  - `create_media_segment_metadata` にエンコードできないサンプルエントリーを渡すと、`MuxError::EncodeError` を返し、`ErrorKind::InvalidInput` と理由の文字列まで照合する。宣言サイズとペイロード長が食い違う `UnknownBox` を含むものと、`metadata_blocks` が空の `dfLa` を持つ `SampleEntry::Flac` の両方で確かめる
  - 既存トラックの途中でエンコードできない新しいサンプルエントリーを渡しても、`MuxError::EncodeError` を返す。字幕トラックで属性の異なるエントリーを使うと `MixedSampleEntries` が先に返るため、映像または音声トラックのエントリーを使う
  - `create_media_segment_metadata_with_sidx` でも同じエラーを返す。PTS と `subsegment_duration` の検査を満たすサンプル（`duration` が正、`composition_time_offset` なし、`keyframe = true` など）を使う
  - 同じ不正な入力を再試行しても同じエラーになる
  - トラックがまだ登録されていない最初のサンプルでエラーになった直後、`init_segment_bytes()` が `Err(MuxError::EmptyTracks)` のままである
  - エラーの後、正しいサンプルエントリーのサンプルで `create_media_segment_metadata` を呼ぶと成功し、`init_segment_bytes` と `mfra_bytes` も成功する。init segment の `stsd` には拒否したエントリーが含まれない
  - エラー後の `init_segment_bytes` / `mfra_bytes` と、その後の同期サンプルを含む有効なセグメントの `mfhd.sequence_number` / `tfdt.base_media_decode_time` / `tfra.moof_offset` が、失敗を経験していない muxer と一致する
  - `create_media_segment_metadata_with_sidx` のエラー後も内部状態が変わらない
- `create_media_segment_metadata` / `create_media_segment_metadata_with_sidx` の doc に、エンコードできないサンプルエントリーで `MuxError::EncodeError` を返し、内部状態を変更しないことが記載されている
- `tests/test_mux_fmp4_segment.rs` の `//!` の対象一覧に、エンコードできないサンプルエントリーの拒否を追加する
- `CHANGES.md` の `## develop` に `[FIX]` を追加し、既存 2 エントリの Fmp4 側を `Fmp4SegmentMuxer::create_media_segment_metadata` に更新する。`UnknownBox::encode` のエントリにある `Fmp4SegmentMuxer::mfra_bytes` のサブ項目を削除または修正する
- 既存の `tests/test_mux_fmp4_segment/cmaf_output_constraints.rs` の `cmaf_video_pasp_values_and_box_size_are_validated` の `pasp` サイズ不一致ケースを、新しいエラー理由に合わせて更新するか削除する。`find_pixel_aspect_ratio` のサイズ不一致検査は到達不能になるため、削除するか、到達しない理由をコメントに書く
- `skills/shiguredo-mp4/SKILL.md` の `Fmp4SegmentMuxer` の注意点に、新しいサンプルエントリーをエンコードできない場合は `create_media_segment_metadata()` 系が `MuxError::EncodeError` を返すことを追加する
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する

## 解決方法

- `src/mux_fmp4_segment.rs`
  - `resolve_segment_tracks` で、新しいサンプルエントリーを `sample_entries` に加える前に `sample_entry.encode_to_vec()?` で検査し、失敗したら `MuxError::EncodeError` を返すようにした
  - 検査は字幕トラックの `MixedSampleEntries` 検査の後、`sample_entries` への追加の前に置いた
  - 検査は `self.tracks` の複製 `next_tracks` に対して行うため、エラー時に内部状態は変わらない
  - `create_media_segment_metadata` / `create_media_segment_metadata_with_sidx` の doc に、新しいサンプルエントリーをエンコードできない場合は `MuxError::EncodeError` を返し、内部状態を変更しないことを追記した
  - `find_pixel_aspect_ratio` の `box_size` のサイズ不一致検査を削除した。投入時のエンコード検査で同じ条件を拒否するため
- `tests/test_mux_fmp4_segment/sample_entry_validation.rs`（新規）
  - 7 件のテストを追加した。`UnknownBox` と空の `dfLa` の拒否、既存トラックの途中での拒否、`with_sidx` での拒否、再試行、エラー直後の `EmptyTracks` と `stsd` への非混入、失敗を経験していない muxer とのバイト一致、`with_sidx` の状態不変
- `tests/test_mux_fmp4_segment/cmaf_output_constraints.rs`
  - `cmaf_video_pasp_values_and_box_size_are_validated` の `pasp` サイズ不一致ケースの期待理由を `UnknownBox size mismatch` に更新した
- `tests/test_mux_fmp4_segment.rs`
  - `//!` の対象一覧に、エンコードできないサンプルエントリーの拒否を追加した
  - `sample_entry_validation` サブモジュールを追加した
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、既存 2 エントリの Fmp4 側を `Fmp4SegmentMuxer::create_media_segment_metadata` に更新し、`UnknownBox::encode` のエントリの `mfra_bytes` のサブ項目を `create_media_segment_metadata_with_sidx` に置き換えた
- `skills/shiguredo-mp4/SKILL.md`
  - `Fmp4SegmentMuxer` の注意点に、新しいサンプルエントリーをエンコードできない場合は `create_media_segment_metadata()` / `create_media_segment_metadata_with_sidx()` が `MuxError::EncodeError` を返し、内部状態を変更しないことを追加した
