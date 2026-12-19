# `Fmp4SegmentMuxer` の `tfra.time` が同期サンプルの presentation time ではない

- Created: 2026-09-29
- Completed: 2026-12-19
- Branch: feature/fix-tfra-sync-sample-presentation-time
- Polished: 2026-12-19

## 目的

`mfra` の `tfra` に、各セグメントの最初の同期サンプルの presentation time と、そのサンプルの位置を書く。同期サンプルが無いセグメントはエントリにしない。

## 現状

ISO/IEC 14496-12:2022 の 8.8.10.1 は、各エントリが同期サンプルの位置と presentation time だとしている。すべての同期サンプルを載せる必要はない。8.8.10.3 の `time` は、その同期サンプルの presentation time で、単位は該当トラックの media timescale である（通常の presentation time は movie timescale だが、`tfra` だけ media timescale）。8.8.10.3 の `sample_delta`（`TfraEntry.sample_number`）は、`trun` の最初のサンプルのサンプル番号を 1 として、対象サンプルの番号から最初のサンプルの番号を引き、1 を足した値である。この muxer は 1 トラック 1 `traf` 1 `trun` で書くため、`trun` 内の 1 始まり番号と一致する。8.8.10.3 では `number_of_entry` が 0 のとき全サンプルが同期サンプルで、テーブルエントリーが無いことを表す。`tfra` は任意で、トラックごとに 0 個または 1 個である。

`src/mux_fmp4_segment.rs` の `Fmp4SegmentMuxer::build_media_segment_bytes` は、セグメント先頭サンプルの累積 DTS（`TrackEntry::decode_time`）を `TfraSegmentEntry.time` に入れる。`keyframe` は見ない。`composition_time_offset` も足さない。`mfra_bytes` はその値を `TfraEntry.time` に写し、`trun_number` と `sample_number` を常に 1 にする。`length_size_of_sample_num` は値 0（1 バイト幅）固定で、`sample_number` が常に 1 であることを前提にしている。

先頭が非キーフレームのセグメントも 1 件入る。先頭の CTO が 0 でないと、DTS が PTS として書かれる。同期サンプルが 2 個目以降にあるとき、`sample_number` の 1 はそのサンプルを指さない。

`TfraEntry::time` の doc は presentation time と書いている。内部で入れている値はデコード時刻である。

`moof_offset` は、`mfra_bytes` が `init_segment_bytes()` のサイズを加えたファイル先頭からの絶対オフセットを書く。この issue ではオフセットの起点は変えない。

## 設計方針

- 各トラックについて、そのセグメントのデコード順で最初の `keyframe == true` のサンプルを 1 エントリにする
- `time` は、そのサンプルの PTS とする。DTS は、そのトラックのセグメント先頭時点の `TrackEntry::decode_time` に、そのサンプルより前に同じトラックで書くサンプルの duration の和を足した値である。PTS は DTS に `composition_time_offset.unwrap_or(0)` を足した値で、単位は今どおり media timescale とする
- `sample_number` は、この muxer が書く 1 個の `trun` の中での、そのサンプルの 1 始まり番号とする
- 同期サンプルが無いセグメントは、そのトラックのエントリを足さない。同期サンプルが無いセグメントでも、そのトラックの累積 DTS は次のセグメントのために進む
- あるトラックで全セグメントに同期サンプルが無く、エントリが 0 件になる場合は、そのトラックの `tfra` を書き出さない。`number_of_entry` が 0 の `tfra` は全サンプルが同期サンプルであることを意味するため書かない。全トラックのエントリが 0 件の場合は `tfra` を持たない `mfra` を返す
- `TfraSegmentEntry.time` は PTS を `i128` で保持し、`mfra_bytes` で `u64` に変換する。PTS が負、または `u64` に収まらない場合は `mfra_bytes` が `MuxError::Overflow` を返す（`compute_earliest_presentation_time` の PTS 計算と同じ種別）。セグメント生成時にはこの検査を行わないため、`create_media_segment_metadata` と `create_media_segment_metadata_with_sidx` の受理範囲は変わらない
- `mfra_bytes` は、そのトラックの `sample_number` の最大値に応じて `length_size_of_sample_num` を選ぶ。0〜255 は 0、256〜65535 は 1、65536〜16777215 は 2、それ以上は 3 とする。`length_size_of_trun_num` は 0 のままとする
- `mfra_bytes` の doc に、各トラックの各セグメントの最初の同期サンプルだけをエントリにすること、`time` がその同期サンプルの PTS で media timescale 単位であること、同期サンプルが無いセグメントとエントリが 0 件のトラックの扱い、PTS が負または `u64` に収まらない場合の `MuxError::Overflow`、`moof_offset` が init セグメントのサイズを加えたファイル先頭からの絶対オフセットのままであることを記載する。`TfraSegmentEntry` の private doc と `mfra_bytes` の「sample_number は常に 1」というコメントも更新する
- `pbt/tests/prop_fmp4_segment_mux_demux.rs` の `mfra_bytes_roundtrip`、`mfra_bytes_roundtrip_with_sidx_mix`、`mfra_bytes_roundtrip_with_sidx_mix_multi_track`、`mfra_moof_offset_with_styp` を、各セグメント・各トラックで最初のキーフレームを探し、その `sample_number` と PTS を期待値として組み立てる形に更新する。キーフレームが無いセグメントは期待エントリーを作らず、エントリーが 0 件のトラックでは `tfra` を期待しない。`composition_time_offset_roundtrip` は `mfra_bytes` を呼ばないため変更しない。必要なら PBT 以外の既存テストもサンプルの `keyframe` に合わせて更新する
- `CHANGES.md` の develop に `[FIX]` を追記する。`tfra` のエントリを最初の同期サンプルの PTS と `sample_number` にし、同期サンプルが無いセグメントを除外すること、`length_size_of_sample_num` を実際の値に合わせること、PTS が表現範囲外の場合は `mfra_bytes` がエラーにすることを記載する

## 完了条件

- 先頭が非キーフレームで、2 個目がキーフレームのセグメントでは、`mfra_bytes` の `tfra.time` が 2 個目の PTS になり、`sample_number` が 2 になる
- 先頭がキーフレームで CTO が 0 でない（PTS が非負）とき、`tfra.time` が先頭の PTS になる
- 同期サンプルが無いセグメントは、そのトラックの `tfra` エントリを増やさない
- あるトラックの全セグメントに同期サンプルが無いとき、そのトラックの `tfra` を出力しない。全トラックのエントリが 0 件のとき、`mfra` は `tfra` を持たない
- 最初のキーフレームの `sample_number` が 255 のとき `length_size_of_sample_num` が 0、256 のとき 1 であり、デコードした `sample_number` が元の値と一致する
- 最初のキーフレームの PTS が負になる入力（例: 先頭がキーフレームで CTO が -1、decode_time が 0）で、`mfra_bytes` が `MuxError::Overflow` を返す。sidx なしの `create_media_segment_metadata` は成功する
- `pbt/tests/prop_fmp4_segment_mux_demux.rs` の `mfra_bytes_roundtrip`、`mfra_bytes_roundtrip_with_sidx_mix`、`mfra_bytes_roundtrip_with_sidx_mix_multi_track`、`mfra_moof_offset_with_styp` が成功し、各エントリの `time` と `sample_number` を期待値と比較している
- `composition_time_offset_roundtrip` と `leading_boxes_before_moof_are_skipped` が既存のまま成功する
- `mfra_bytes` の doc と `TfraSegmentEntry` / `mfra_bytes` のコメントが、エントリの選択、`time`、`sample_number`、エントリが 0 件のトラック、PTS エラー、`moof_offset` の絶対オフセットを記載している
- `moof_offset` が init セグメントのサイズを加えたファイル先頭からの絶対オフセットのままである
- `CHANGES.md` の develop に `[FIX]` エントリがある

## 解決方法

- `src/mux_fmp4_segment.rs`
  - `build_media_segment_bytes` で、各トラックのデコード順のサンプルから最初の `keyframe == true` を探し、その PTS と `trun` 内の 1 始まり番号を `TfraSegmentEntry` に記録するようにした
  - PTS は、そのトラックのセグメント先頭時点の `TrackEntry::decode_time` に、そのサンプルより前の同じトラックのサンプルの duration の和を足した DTS に、`composition_time_offset.unwrap_or(0)` を足して求める
  - 同期サンプルが無いセグメントではエントリーを追加しない。同期サンプルが無いセグメントでも累積 DTS は次のセグメントのために進む
  - エントリーが 0 件のトラックでは `tfra` を書き出さず、全トラックのエントリーが 0 件なら `tfra` を持たない `mfra` を返す
  - `TfraSegmentEntry.time` を `i128` で保持し、`mfra_bytes` で `u64` に変換する。負の PTS や `u64` を超える PTS では `MuxError::Overflow` を返す。セグメント生成時には検査しないため、sidx なしの `create_media_segment_metadata` の受理範囲は変わらない
  - `length_size_of_sample_num` を `sample_number` の最大値に応じて選ぶようにした。幅の計算は `variable_uint_length_size` にまとめ、`traf_number` の幅選択と共用した
  - `mfra_bytes` の doc に、エントリーの選択、`time` の意味と単位、0 件のトラック、PTS エラー、`sample_number` の幅、`moof_offset` が init セグメントのサイズを加えたファイル先頭からの絶対オフセットであることを記載した。`TfraSegmentEntry` と `mfra_bytes` のコメントも更新した
- `src/boxes_fmp4.rs`
  - `TfraEntry.time` を同期サンプルの presentation time と明記し、`TfraBox.entries` と `MfraBox.tfra_boxes` に、空のエントリー列や `tfra` が無いことの意味、0 個または 1 個の `tfra` を記載した
- `src/mux_mp4_file.rs` と `skills/shiguredo-mp4/SKILL.md`
  - `Sample.keyframe` の `Fmp4SegmentMuxer` での用途に、`tfra` エントリーの選択を追加した
- `tests/test_mux_fmp4_segment.rs`
  - 最初の同期サンプルが 2 個目のときの PTS と `sample_number`、先頭キーフレームの CTO 反映、同期サンプルが無いセグメントの除外、全セグメントに同期サンプルが無い場合の `tfra` 非出力、`sample_number` が 255 / 256 のときの幅とデコード値、負の PTS で `mfra_bytes` が `MuxError::Overflow` を返すことをテストした
- `pbt/tests/prop_fmp4_segment_mux_demux.rs`
  - `mfra_bytes_roundtrip`、`mfra_bytes_roundtrip_with_sidx_mix`、`mfra_bytes_roundtrip_with_sidx_mix_multi_track`、`mfra_moof_offset_with_styp` で、各セグメント・各トラックの最初の同期サンプルの `time` と `sample_number`、エントリーが 0 件のトラックの `tfra` 非出力、`moof_offset` を期待値と比較するようにした
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、最初の同期サンプルの PTS と `sample_number`、同期サンプルが無いセグメントの除外、`length_size_of_sample_num` の選択、PTS が表現範囲外の場合の `MuxError::Overflow` を記載した
