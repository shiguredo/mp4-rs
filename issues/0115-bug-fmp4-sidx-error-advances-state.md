# `create_media_segment_metadata_with_sidx` が失敗したあとにシーケンス番号と DTS が進んでいる

- Created: 2026-09-29
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-fmp4-sidx-error-advances-state
- Polished: 2026-10-06
- Deps-Closed: 0112
- Deps-Closed: 0111

## 目的

`Fmp4SegmentMuxer::create_media_segment_metadata_with_sidx` がエラーを返したとき、muxer の内部状態を呼び出し前のままにする。同じ入力の再試行で、シーケンス番号とデコード時刻が二重に進まないようにする。

## 現状

`src/mux_fmp4_segment.rs` の `create_media_segment_metadata_with_sidx` の doc は、PTS が負、または PTS か累積 DTS が `u64` に収まらないときに `MuxError::Overflow` を返し、そのエラーでは内部状態を変えない、と書いている。この検査は `compute_earliest_presentation_time` にあり、`build_media_segment_bytes` より前である。

`subsegment_duration` は `build_media_segment_bytes` より前に `u32` に収まるか検査される。`referenced_size` は `build_media_segment_bytes` が成功した後に、`moof` と `mdat` の合計長（`referenced_size` の元になる長さ。`styp` と `sidx` を含まない）から `u32` に変換され、収まらないとエラーになる。issue 0111 で追加した 31 ビット検査も、この変換と同じく build の成功後に行われており、本 issue で build 前に移す。

`subsegment_duration` の検査は状態を更新する前に失敗するため、この経路では状態が変わらない。`referenced_size` の検査でエラーになると、`build_media_segment_bytes` が更新した `sequence_number`、`media_bytes_written`、`tfra_entries`、`self.tracks` 全体は呼び出し前に戻らない。`self.tracks` には各トラックの `decode_time`、sample entry、`current_sample_entry_index`、`has_non_sync_sample`、`has_negative_composition_time_offset`、`earliest_presentation_time` と、新しく追加されたトラックが含まれる。バイト列は呼び出し側に渡らない。同じサンプル列でもう一度呼ぶと、シーケンス番号と DTS はもう一度進む。

`referenced_size` が `u32` に収まらないのは、`moof` と `mdat` の合計長が `u32::MAX` を超えるとき（4 GiB、つまり 2^32 バイト以上）である。`referenced_size` が 31 ビットを超えるのは、その合計長が `0x7FFF_FFFF` を超えるとき（2 GiB 以上 4 GiB 未満）である。`subsegment_duration` は issue 0112 の変更後、直後の DTS と EPT の差が `u32` を超えるときにエラーになる。差が負になる場合も 0112 でエラーになる。

## 設計方針

- `subsegment_duration` は `u32` に、`referenced_size` は 31 ビットに収まると分かってから状態をコミットする。`subsegment_duration` は直後の DTS と EPT から build 前に計算できる。`referenced_size` は `moof` と `mdat` の合計長から求まるため、状態の更新を `build_media_segment_bytes` から分離し、検査後にコミットする。状態を戻す方式は採らない
- `referenced_size` の検査では、既存の `u32` 超過検査を先に評価してその種別とメッセージを維持する。31 ビット超過はその後に検査し、31 ビット超過であることが分かる文言を含める
- 状態の更新は、値の検査とセグメントの組み立てがすべて成功した後にまとめて行う。コミットする状態は `sequence_number`、`media_bytes_written`、`tfra_entries`、`self.tracks` 全体である。どの関数がどの状態を更新しているかをコードで確認してから分離する
- PTS 検査で状態が変わらないことは維持する

## 完了条件

- `subsegment_duration` が `u32` に収まらない入力でエラーを返したあと、`init_segment_bytes()` と `mfra_bytes()` が失敗前と一致し、その後の有効なセグメントの `mfhd.sequence_number`、`tfdt.base_media_decode_time`、`tfra.moof_offset` が、失敗を経験していない muxer と一致する。同じ入力でもう一度呼んでも、エラーであり、状態はさらに進まない
- `subsegment_duration` の差が負になる入力でエラーを返したあとも、`init_segment_bytes()` と `mfra_bytes()` が失敗前と一致し、その後の有効なセグメントの `mfhd.sequence_number`、`tfdt.base_media_decode_time`、`tfra.moof_offset` が、失敗を経験していない muxer と一致する
- `referenced_size` が `u32` に収まらない入力（`moof` と `mdat` の合計長が `u32::MAX` を超える。64 ビット環境で `data_size` が `u32::MAX` のサンプル 1 つで再現できる）でエラーを返したとき、`MuxError::EncodeError` の理由が既存の `u32` 超過文言と一致する。エラーのあとでも、`init_segment_bytes()` と `mfra_bytes()` が失敗前と一致し、その後の有効なセグメントの `mfhd.sequence_number`、`tfdt.base_media_decode_time`、`tfra.moof_offset` が、失敗を経験していない muxer と一致する
- `referenced_size` が 31 ビットを超える入力（`moof` と `mdat` の合計長が `0x7FFF_FFFF` を超える。`data_size` が `0x8000_0000` のサンプル 1 つで再現できる）でエラーを返したとき、`MuxError::EncodeError` の理由が 31 ビット超過であることを示す。エラーのあとでも、`init_segment_bytes()` と `mfra_bytes()` が失敗前と一致し、その後の有効なセグメントの `mfhd.sequence_number`、`tfdt.base_media_decode_time`、`tfra.moof_offset` が、失敗を経験していない muxer と一致する
- `create_media_segment_metadata_with_sidx` の doc で、`referenced_size` の `u32` 超過と 31 ビット超過のエラーが状態を更新する前に検査され、内部状態を変更しないことを記載する
- PTS が負の入力でエラーを返したときの状態は、今どおり呼び出し前と一致する
- 成功した呼び出しのバイト列と、その後のデコード時刻は今と変わらない
