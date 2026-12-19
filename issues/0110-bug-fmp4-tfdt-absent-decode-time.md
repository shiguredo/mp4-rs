# `Fmp4SegmentDemuxer` が `tfdt` の無いフラグメントの先頭 DTS を 0 にする

- Created: 2026-09-29
- Completed: 2026-12-19
- Branch: feature/fix-fmp4-tfdt-absent-decode-time
- Polished: 2026-12-19

## 目的

`tfdt` が無いトラックフラグメントの先頭サンプルの DTS を、それより前のサンプルの decode duration の和にする。2 個目以降のフラグメントで時刻が 0 に戻らないようにする。

## 現状

ISO/IEC 14496-12:2022 の 8.8.12.1 では、`tfdt` は必須ではない。ボックスがあるとき、その値はトラックフラグメントのデコード順で最初のサンプルの絶対デコード時刻であり、先行サンプルの duration を全部足さなくてよい、とある。8.8.12.3 の `baseMediaDecodeTime` は、それより前の全サンプルの decode duration の和（このフラグメントで足す分は含まない）である。

`src/demux_fmp4_segment.rs` の `Fmp4SegmentDemuxer::handle_media_segment` は、`traf.tfdt_box` が無いとき `base_media_decode_time` を 0 にする。トラックごとの累積 duration は、呼び出しをまたいで持たない。先行フラグメントにサンプルがあるトラックでは、`tfdt` の無い次のフラグメントの `Sample::timestamp` が 0 から再開する。

`src/mux_fmp4_segment.rs` の `Fmp4SegmentMuxer::build_moof` は常に `tfdt` を書く。この muxer の出力を同じ demuxer で読む往復では、この経路に入らない。

最初のフラグメントで、先行サンプルが無く `tfdt` も無いときは、和は 0 なので今の結果と一致する。

## 設計方針

- トラックごとに、次に `tfdt` の無いフラグメントが始まるデコード時刻（累積 DTS）を初期値 0 で demuxer が持つ
- `tfdt` があるフラグメントは、その `base_media_decode_time` を先頭 DTS にし、処理後の累積を「その値 + このフラグメントの duration の和」で更新する
- `tfdt` が無いフラグメントは、保持している累積を先頭 DTS にする
- ISO/IEC 14496-12:2022 の 8.8.7.1 の `duration-is-empty` を持つ `traf` は、`tfhd` または `trex` の既定 duration を空き時間として累積 DTS に含める。`duration-is-empty` の `traf` は 8.8.8.1 により `trun` を持たない
- 累積は呼び出し内の作業用コピーとして持ち、`traf` を 1 つ処理するごとに更新する。同じ `moof` に同じトラックの `traf` が複数ある場合（ISO/IEC 14496-12:2022 の 8.8.6.1 で許容される）、2 番目以降の `tfdt` の無い `traf` の先頭 DTS は、同じ呼び出しで先に処理した `traf` の分を含む
- エラーで戻る呼び出しでは、この累積を更新しない（`handle_media_segment` がエラーのとき他の内部状態を変えない既存の契約に合わせる）
- 既に返したサンプルの `duration` は書き戻さない。8.8.12.1 は、後続の `tfdt` が先行サンプルの duration の和を超えるとき、直前サンプルの尺を、和がその `tfdt` と一致するまで延ばす。この延長は、この issue の対象外とする
- `CHANGES.md` の develop に `[FIX]` を追記する。公開 API のシグネチャは変わらず、`tfdt` の無いフラグメントの先頭 `timestamp` が 0 に戻る不具合を直す修正であるため

## 完了条件

- 同一トラックで、1 個目のフラグメントに `tfdt` があり、2 個目に `tfdt` が無いとき、2 個目の先頭 `timestamp` が、1 個目の `base_media_decode_time` に 1 個目の duration の和を足した値と一致する
- `tfdt` の無いフラグメントが 2 個以上続くときも、各フラグメントの先頭 `timestamp` が直前までのサンプル duration の和になり、0 に戻らない
- `duration-is-empty` の `traf` の空き時間が、次の `tfdt` の無いフラグメントの先頭 `timestamp` に含まれる
- 両方に `tfdt` があるときの `timestamp` は今と変わらない
- 先行サンプルが無いトラックの、`tfdt` の無い最初のフラグメントの先頭 `timestamp` は 0 のままである
- 同じ `moof` に同一トラックの `traf` が 2 つあり、1 つ目に `tfdt`、2 つ目に `tfdt` が無いとき、2 つ目の先頭 `timestamp` が、1 つ目の `base_media_decode_time` に 1 つ目の duration の和を足した値と一致する
- 有効な `traf` を処理した後にエラーを返すメディアセグメントを渡したあと、`tfdt` の無い正しいメディアセグメントを渡したときの `timestamp` が、そのエラーを返した呼び出しが無かった場合と一致する。同じエラー入力を再試行しても同じエラーを返し、累積は進まない
- `CHANGES.md` の develop に `[FIX]` エントリがある

## 解決方法

- `src/demux_fmp4_segment.rs`
  - `TrackRuntime` にトラックごとの累積 DTS を持つ `next_decode_time` を追加し、`handle_init_segment` で初期値 0 にした
  - `handle_media_segment_inner` で累積 DTS を作業用に複製し、`traf` を処理するたびに更新した。`tfdt` がある `traf` は `base_media_decode_time` を先頭 DTS にし、ない `traf` は作業用の累積 DTS を使う
  - 同じ `moof` に同じトラックの `traf` が複数ある場合も、先に処理した `traf` のサンプル duration の和を含めるようにした
  - 累積 DTS の書き戻しは、`mdat` の後ろのボックス検査を含むすべての検証が通った後に行い、エラーを返す呼び出しでは状態を更新しないようにした
  - レビューで見つかった `duration-is-empty` の扱いを追加した。8.8.7.1 に従い、`traf` に `trun` が無い場合は `tfhd` または `trex` の既定 duration を空き時間として累積 DTS に足し、8.8.8.1 で `duration-is-empty` のとき `trun` を持たないことをコメントに残した
  - `handle_media_segment` と `TrackRuntime` の doc に、`tfdt` あり/なしの先頭 DTS、初期値 0、同一 `moof` 内の複数 `traf`、`duration-is-empty` の空き時間、8.8.12.1 の直前サンプル延長を扱わない制限を記載した
- `src/demux_mp4_file.rs`
  - `Sample::timestamp` の doc を、非 fragmented MP4 と fMP4 の `tfdt` あり/なしの扱いが分かるように修正した
- `src/demux_fmp4_file.rs`
  - モジュール doc の制限事項に、8.8.12.1 の直前サンプル延長を扱わないことを追記した
- `src/boxes_fmp4.rs`
  - `TfhdBox::duration_is_empty` の doc に、8.8.7.1 / 8.8.8.1 の意味を追記した
- `tests/test_demux_fmp4_segment.rs`
  - `tfdt` の無いフラグメントの累積 DTS、連続する `tfdt` 無しフラグメント、複数サンプルの duration の和、トラックごとの独立、最初のフラグメントの 0、`tfdt` による累積の上書き、同一 `moof` 内の複数 `traf`、空の `traf`、`duration-is-empty` と `trex` の既定 duration、エラー後の再試行と累積不変を確認するテストを追加した
- `tests/test_demux_fmp4_file.rs`
  - `Fmp4FileDemuxer` 経由で `tfdt` の無いセグメントの `timestamp` が累積 DTS になることを確認するテストを追加した
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、`Fmp4SegmentDemuxer` と `Fmp4FileDemuxer` の timestamp が直ることを記載した
