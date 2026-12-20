# `Fmp4SegmentMuxer` がハンドラー種別とメディアヘッダーの組が違う字幕サンプルエントリーを同じトラックに入れる

- Created: 2026-09-29
- Completed: 2026-12-20
- Branch: feature/fix-fmp4-subtitle-handler-mix
- Polished: 2026-12-20

## 目的

`stpp` と `wvtt` のように、`hdlr` とメディアヘッダーの組が違う字幕を、同じ fMP4 トラックの `stsd` に並べない。トラックに 1 組しか書けない属性と、`stsd` の中身が矛盾した init セグメントを出さないようにする。

## 現状

`src/mux_fmp4_segment.rs` の `subtitle_trak_attributes` は、次の組を返す。

- `stpp`: `subt` + `sthd`
- `wvtt`: `text` + `sthd`
- `tx3g`: `text` + `nmhd`

同じ関数のコメントは、この組が 1 トラック内で混在すると `stsd` には両方が並び、トラック側の属性は片方に固定されるので、呼び出し側が戻り値を突き合わせて検出する、と書いている。

`Mp4FileMuxer::append_sample` は、字幕トラックに既にある先頭サンプルエントリーと新しいサンプルエントリーで `subtitle_trak_attributes` の組が違うとき、`MuxError::MixedSampleEntries` を返す。

`src/mux_fmp4_segment.rs` の `resolve_segment_tracks` は、既知でないサンプルエントリーを `track.sample_entries` に追加するとき、字幕トラックでも `subtitle_trak_attributes` の組を比較していない。`MixedSampleEntries` を返すのは、同一セグメント内でサンプルエントリーのインデックスが変わったときだけである。`build_init_trak` は `sample_entries` の先頭だけで `derive_trak_attributes` を呼び、`hdlr` とメディアヘッダーを決める。そのため、別セグメントで先頭が `stpp` のトラックに `wvtt` を足すと、両方が `sample_entries` に入り、`hdlr` は先頭の `subt` のまま `stsd` に `wvtt` が並ぶ。

`Fmp4SegmentMuxer` の `build_media_segment_bytes` は `&self` で、`self.tracks` の複製である `next_tracks` に `resolve_segment_tracks` を適用し、`create_media_segment_metadata` と `create_media_segment_metadata_with_sidx` の成功後にだけ状態をコミットする。`resolve_segment_tracks` がエラーを返した場合、`self` の状態は変更されない。

## 設計方針

- `resolve_segment_tracks` で、字幕トラックに既知でないサンプルエントリーを `track.sample_entries` に追加する前に、既存の先頭サンプルエントリーと新しいサンプルエントリーの `subtitle_trak_attributes` の組（ハンドラー種別とメディアヘッダーの両方）を比較する。組が違うときは `MuxError::MixedSampleEntries` を返し、`sample_entries` に追加しない
- 既存の `sample_entries` が空の初回追加は比較せずに追加する。同じ組のサンプルエントリーが既に複数ある場合も、比較相手は常に先頭エントリーとする
- 検査は `create_media_segment_metadata` と `create_media_segment_metadata_with_sidx` の両方が使う `build_media_segment_bytes` の経路で行う。エラー時は `next_tracks` を破棄し、`self` の状態を変更しない。エラー直後の `init_segment_bytes()` と `mfra_bytes()` はエラー前と同じ結果になり、同じ入力の再試行でも同じエラーになる
- 字幕トラックだけを対象にし、映像トラックと音声トラックの複数サンプルエントリーはこれまでどおり許可する
- `subtitle_trak_attributes` の対応表にない字幕サンプルエントリーは、既存のフォールバックどおり `subt` + `sthd` として扱う。そのため別セグメントで `stpp` と未知の字幕エントリーを並べる場合は同じ組として成功し、`wvtt` や `tx3g` との別セグメントの混在は拒否される。未知の字幕エントリーの対応表の妥当性はこの issue の対象外とする
- 同一セグメント内でサンプルエントリーが変わる場合の既存の検査は維持する。字幕で同じ組の異なるサンプルエントリーを同一セグメントに並べた場合は、従来どおり `MixedSampleEntries` になる
- 同じ `resolve_segment_tracks` の追加地点を変更する 0160（エンコード可否の検査）と実装順が前後しても、それぞれの検査を `sample_entries` への追加前に行う。0160 を先に実装すると、エンコードできないサンプルエントリーは 0160 の検査が `MuxError::EncodeError` で拒否するため、この issue の未知の字幕エントリーの成功ケースはエンコードできる `UnknownBox`（`box_size` と `payload` の長さが整合するもの）で確認する。0160 の検査のテストは 0160 の完了条件で行い、この issue ではエラー種別の優先順位をテストで固定しない
- 公開 doc とコメントを更新する。`MuxError::MixedSampleEntries` の doc に、`Fmp4SegmentMuxer` では同一セグメント内のサンプルエントリーの変化に加え、別セグメントで字幕トラックの既存の先頭サンプルエントリーとハンドラー種別・メディアヘッダーの組が異なるサンプルエントリーを受け取った場合にも返すことを記載する。`create_media_segment_metadata` と `create_media_segment_metadata_with_sidx` の doc に、字幕の組が異なる場合の `MuxError::MixedSampleEntries` とエラー時に内部状態を変更しないことを追記する。`resolve_segment_tracks` の検査理由、`TrackEntry::sample_entries` の字幕トラックの不変条件、`subtitle_trak_attributes` の両 muxer での利用をコメントに記載する
- テストを `tests/test_mux_fmp4_segment.rs` に追加する
  - `stpp` のセグメントのあと、別セグメントで `wvtt` を渡すと `MixedSampleEntries { track_kind: Subtitle }` になり、init セグメントの `stsd` には `stpp` だけが残り、`hdlr` が `subt`、メディアヘッダーが `sthd` のままであることを確認する
  - `wvtt` のあとに `tx3g`、`stpp` のあとに `tx3g` を別セグメントで渡した場合も `MixedSampleEntries` になることを確認する。`wvtt` と `tx3g` はハンドラー種別が同じ `text` でメディアヘッダーだけが違うため、組の両方を比較していることを確認する
  - エラー前後で `init_segment_bytes()` と `mfra_bytes()` が一致し、同じ入力の再試行でも同じエラーになり、その後の有効なセグメントとその後の init セグメント・mfra が、失敗を経験していない muxer と一致することを確認する
  - `create_media_segment_metadata_with_sidx` でも同じ入力で `MixedSampleEntries` になることを確認する
  - 別セグメントで同じ組の `stpp` サンプルエントリーを 2 種類渡すと成功し、init セグメントの `stsd` に 2 件並び、`hdlr` が `subt`、メディアヘッダーが `sthd` であることを確認する
  - 同じ組の異なる `stpp` サンプルエントリーを同一セグメントに並べると、従来どおり `MixedSampleEntries` になることを確認する
  - 別セグメントで `stpp` のあとにエンコードできる未知の字幕サンプルエントリー（`UnknownBox` の `box_size` と `payload` の長さが整合するもの）を渡すと成功し、その未知の字幕サンプルエントリーのあとに `wvtt` または `tx3g` を渡すと `MixedSampleEntries` になることを確認する
  - 映像トラックの複数サンプルエントリーを別セグメントで渡す既存のテストと PBT が成功し、字幕以外が検査対象外であることを確認する
  - `Mp4FileMuxer` の既存の `test_mixed_subtitle_sample_entries_error` と `test_same_group_subtitle_sample_entries_are_accepted` が変更なしで成功することを確認する
  - CMAF 指定時も同じ `MixedSampleEntries` になることを確認する。PBT は字幕に `stpp` を 1 種類だけ使い、wasm はエラーをそのまま返すだけなので、変更は不要である
- `CHANGES.md` の develop に `[FIX]` を追記する。`Fmp4SegmentMuxer` が字幕トラックにハンドラー種別とメディアヘッダーの組が異なるサンプルエントリーを別セグメントで追加すると `MuxError::MixedSampleEntries` を返し、`stsd` とトラック属性が食い違う init セグメントを生成しないことを記載する

## 完了条件

- `stpp` のセグメントのあと、別セグメントで `wvtt` を渡すと `MixedSampleEntries { track_kind: Subtitle }` になり、init セグメントの `stsd` には `stpp` だけが残り、`hdlr` が `subt`、メディアヘッダーが `sthd` のままである
- `wvtt` のあとに `tx3g`、`stpp` のあとに `tx3g` を別セグメントで渡した場合も `MixedSampleEntries` になる
- 上記のエラーについて、エラー前後で `init_segment_bytes()` と `mfra_bytes()` が一致し、同じ入力の再試行でも同じエラーになり、その後の有効なセグメントとその後の init セグメント・mfra が、失敗を経験していない muxer と一致する
- `create_media_segment_metadata_with_sidx` でも字幕の組が異なる入力で `MixedSampleEntries` になる
- 別セグメントで同じ組の `stpp` サンプルエントリーを 2 種類渡すと成功し、init セグメントの `stsd` に 2 件並び、`hdlr` が `subt`、メディアヘッダーが `sthd` である
- 同じ組の異なる `stpp` サンプルエントリーを同一セグメントに並べると、従来どおり `MixedSampleEntries` になる
- 別セグメントで `stpp` のあとにエンコードできる未知の字幕サンプルエントリー（`UnknownBox` の `box_size` と `payload` の長さが整合するもの）を渡すと成功し、その未知の字幕サンプルエントリーのあとに `wvtt` または `tx3g` を渡すと `MixedSampleEntries` になる
- 映像トラックの複数サンプルエントリーを別セグメントで渡す既存のテストと PBT が成功し、字幕以外が検査対象外である
- `Mp4FileMuxer` の既存の `test_mixed_subtitle_sample_entries_error` と `test_same_group_subtitle_sample_entries_are_accepted` が変更なしで成功する
- CMAF 指定時も同じ `MixedSampleEntries` になる
- `MuxError::MixedSampleEntries` の doc、`create_media_segment_metadata` と `create_media_segment_metadata_with_sidx` の doc、`resolve_segment_tracks`・`TrackEntry::sample_entries`・`subtitle_trak_attributes` のコメントが新しい契約と不変条件を記載している。`docs/subtitle.md` はこの issue では変更しない
- `CHANGES.md` の develop に `[FIX]` エントリがある

## 解決方法

- `src/mux_fmp4_segment.rs`
  - `resolve_segment_tracks` で、字幕トラックに既知でないサンプルエントリーを `track.sample_entries` に追加する前に、既存の先頭サンプルエントリーと `subtitle_trak_attributes` の組を比較し、異なる場合は `MuxError::MixedSampleEntries` を返して追加しないようにした
  - `sample_entries` が空の初回追加と、既知のサンプルエントリーは従来どおり処理する
  - 検査は `build_media_segment_bytes` の `next_tracks` 上で行うため、エラー時に `self` の状態が変更されず、`create_media_segment_metadata` と `create_media_segment_metadata_with_sidx` の両方で同じ挙動になる
  - `TrackEntry::sample_entries` の不変条件、`resolve_segment_tracks` の検査理由、`subtitle_trak_attributes` の呼び出し側のコメント、`create_media_segment_metadata` と `create_media_segment_metadata_with_sidx` の doc を更新した
- `src/mux_mp4_file.rs`
  - `MuxError::MixedSampleEntries` の doc に、`Fmp4SegmentMuxer` が別セグメントで字幕の組が異なるサンプルエントリーを追加しようとした場合にも返すことを追記した
- `tests/test_mux_fmp4_segment.rs` と `tests/test_mux_fmp4_segment/subtitle_sample_entries.rs`
  - `stpp` → `wvtt`、`stpp` → `tx3g`、`wvtt` → `tx3g`、`tx3g` → `wvtt` の別セグメント追加が `MixedSampleEntries(Subtitle)` になることを確認するテストを追加した
  - エラー前後の `init_segment_bytes()` / `mfra_bytes()` の一致、同じ入力の再試行、エラー後の有効なセグメント・init セグメント・mfra が失敗を経験していない muxer と一致することを確認するテストを追加した
  - `create_media_segment_metadata_with_sidx` でも同じエラーになり、エラー後の有効なセグメントと init セグメント・mfra が control と一致することを確認した
  - 別セグメントで同じ組の異なる `stpp` サンプルエントリーを渡すと成功し、`stsd` に 2 件並び `hdlr` が `subt`、メディアヘッダーが `sthd` であることを確認した
  - 同じ組の異なる `stpp` サンプルエントリーを同一セグメントに並べると `MixedSampleEntries` になること、別セグメントで `stpp` のあとの未知の字幕サンプルエントリーは成功し、未知のあとに `wvtt` または `tx3g` を渡すと `MixedSampleEntries` になることを確認した
  - CMAF 指定時も同じ `MixedSampleEntries` になることを確認した
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、別セグメントで字幕の組が異なるサンプルエントリーを追加しようとすると `MuxError::MixedSampleEntries` を返し、`stsd` とトラック属性が食い違う init セグメントを生成しないことを記載した
