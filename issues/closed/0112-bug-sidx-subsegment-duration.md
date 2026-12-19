# `Fmp4SegmentMuxer` の `sidx.references[0].subsegment_duration` がサンプル duration の和になっている

- Created: 2026-09-29
- Completed: 2026-12-19
- Branch: feature/fix-sidx-subsegment-duration
- Polished: 2026-12-19

## 目的

メディアを参照する `sidx` の `SidxReference::subsegment_duration` を、このセグメントの直後の DTS から、このサブセグメントの earliest presentation time を引いた値にする。EPT が先頭 DTS より後ろなら、今の duration の和より短くなる。

## 現状

ISO/IEC 14496-12:2022 の 8.16.3.3 では、メディアへの参照の `subsegment_duration` は、次に挙げる時刻から、このサブセグメントの earliest presentation time を引いた値である。次に挙げる時刻は、次サブセグメントの earliest presentation time、このセグメントの最後のサブセグメントなら次セグメントの先頭サブセグメントの earliest presentation time、ストリームの最後なら参照ストリームの終端の presentation time、である。

`src/mux_fmp4_segment.rs` の `Fmp4SegmentMuxer::create_media_segment_metadata_with_sidx` は、参照トラックの `Sample::duration` を `u64` で合計した値を `subsegment_duration` に書く。`earliest_presentation_time` は `compute_earliest_presentation_time` で PTS の最小値になっている。

このセグメントの CTO がすべて 0 なら、この EPT は先頭 DTS になる。このセグメントの EPT が先頭 DTS と一致し、かつ次の EPT が直後の DTS と一致するとき、和と差は一致する。次セグメントの先頭サンプルの CTO が 0 で、かつそのサブセグメント内にそれより早い PTS が無ければ、次の EPT は直後の DTS と一致する。これは十分条件であり、必要条件ではない。一致しない例（参照トラックだけ、セグメント先頭の累積 DTS は 0）:

| サンプル | duration | DTS | CTO | PTS |
| --- | --- | --- | --- | --- |
| 0 | 100 | 0 | +50 | 50 |
| 1 | 100 | 100 | -80 | 20 |

EPT は 20。サンプル duration の和は 200。次サブセグメントの先頭サンプルの DTS は 200 であり、その CTO が 0 で、かつ次サブセグメント内にそれより早い PTS が無ければ、次の EPT は 200 なので、仕様上の duration は 180 である。実装は 200 を書く。

このメソッドは、次のセグメントのサンプルをまだ受け取っていないため、次セグメント側の CTO で EPT が「次セグメントの先頭サンプルの DTS」より前になる場合は、書く時点では仕様の差を計算できない。

`subsegment_duration` については、今の実装がエラーにするのは参照トラックの duration の和が `u32` を超えるときだけであり、EPT が直後の DTS より後ろでも和を書いてしまう。なお、このメソッドには `referenced_size` の検査など別のエラー条件もある。

## 設計方針

- `subsegment_duration` を「このセグメントの直後の DTS」から「このセグメントの EPT」を引いた値にする。直後の DTS は、`TrackEntry::decode_time`（未登録トラックは 0）に参照トラックの duration の和を足した値である
- duration の和と直後の DTS は `checked_add` で計算し、`u64` を超える場合は `MuxError::Overflow` を返す。`earliest_presentation_time` は `compute_earliest_presentation_time` の結果をそのまま使う
- 差が負の場合は `MuxError::EncodeError(Error::invalid_data(...))` を返し、理由に `subsegment_duration` を含める。差が `u32` に収まらない場合も `MuxError::EncodeError(Error::invalid_data(...))` を返し、既存の `u32` 超過の `ErrorKind::InvalidData` と `subsegment_duration` を含む理由を維持する
- 差の計算と範囲検査は `build_media_segment_bytes` より前に行い、エラー時は内部状態を変更しない。既存の u32 超過エラーと新しい負の差エラーの両方で、失敗後の有効なセグメントの `mfhd.sequence_number`、`tfdt.base_media_decode_time`、`tfra.moof_offset` が、失敗を経験していない muxer と一致するようにする
- 次セグメントの EPT が直後の DTS と異なる場合は、この値が 8.16.3.3 の差と一致しない。その限界を `create_media_segment_metadata_with_sidx` の doc に書く。次セグメントの CTO や次サブセグメント内のより早い PTS を使わないこと、ストリーム最後では終端の presentation time ではなく直後の DTS を使うこと、差が負になる場合はエラーにすること、差のエラーでは内部状態を変更しないことを書く。`referenced_size` のエラーの状態は issue 0115 の範囲とし、この doc の記述には含めない
- `tests/test_mux_fmp4_segment.rs` に、表の入力、参照トラックの全サンプルの CTO が 0 で和が `u32` に収まる場合、EPT が先頭 DTS より前の場合、負の差、`u32` 超過、和が `u32` を超えても差が収まる場合のテストを追加する
- `pbt/tests/prop_fmp4_segment_mux_demux.rs` の `leading_boxes_before_moof_are_skipped` は、sidx を付けるとき参照トラックの各サンプルの CTO をサンプルの duration 以下に制限し、EPT が直後の DTS を超えないようにする
- `CHANGES.md` の develop に `[FIX]` を追記する。サンプル duration の和ではなく直後の DTS と EPT の差を書き、差が負または `u32` を超える場合はエラーにする。次セグメントの EPT が直後の DTS と異なる場合は仕様値と異なるため、その限界を doc に明記する

## 完了条件

- 上の表の入力で、EPT が 20、`subsegment_duration` が 180 になる
- 参照トラックの全サンプルの CTO が 0 で、参照トラックの duration の和が `u32` に収まるとき、`subsegment_duration` は duration の和のままである
- 参照トラックの EPT が先頭 DTS より前になる入力（例: 先行セグメントの直後で decode_time=1000、duration=100、CTO=-50）で、`subsegment_duration` が duration の和より長い 150 になる
- 差が負になる入力（例: 1 サンプル、duration=100、CTO=+150）で `MuxError::EncodeError`（`ErrorKind::InvalidData`、理由に `subsegment_duration` を含む）を返し、内部状態を変更しない。失敗後に有効なセグメントを作ったときの `mfhd.sequence_number`、`tfdt.base_media_decode_time`、`tfra.moof_offset` が、失敗を経験していない muxer と一致する
- 差が `u32` に収まらない入力（例: duration が `u32::MAX` のサンプル 2 つ、CTO なし）で `MuxError::EncodeError`（`ErrorKind::InvalidData`、理由に `subsegment_duration` を含む）を返し、内部状態を変更しない。失敗後に有効なセグメントを作ったときの `mfhd.sequence_number`、`tfdt.base_media_decode_time`、`tfra.moof_offset` が、失敗を経験していない muxer と一致する
- 参照トラックの duration の和が `u32` を超えても、直後の DTS と EPT の差が `u32` に収まる入力（例: duration が `u32::MAX` のサンプル 2 つ、各 CTO が `u32::MAX`）でエラーにならず、`subsegment_duration` が `u32::MAX` になる
- `pbt/tests/prop_fmp4_segment_mux_demux.rs` の `leading_boxes_before_moof_are_skipped` が成功する
- `create_media_segment_metadata_with_sidx` の doc に、次セグメントの CTO と次サブセグメント内のより早い PTS を使わないこと、ストリーム最後では終端の presentation time ではなく直後の DTS を使うこと、差が負の場合と `u32` を超える場合のエラー、差のエラーでは内部状態を変更しないことを記載する。`referenced_size` のエラーの状態は issue 0115 の範囲とし、この doc の記述に含めない
- 既存の wasm テスト `sidx の時間があふれる場合は内部状態を進めない` の `/subsegment_duration/` と状態不変の契約が維持される
- `CHANGES.md` の develop に `[FIX]` エントリがある

## 解決方法

- `src/mux_fmp4_segment.rs`
  - `subsegment_duration` を、参照トラックのこのセグメントの直後の DTS から `earliest_presentation_time` を引いた値に変更した
  - `compute_earliest_presentation_time` が EPT と SAP の情報に加えて直後の DTS を返すようにし、参照トラックの duration の和の二重計算をなくした。累積 DTS の加算は `checked_add` で行い、`u64` を超える場合は `MuxError::Overflow` を返す
  - 直後の DTS と EPT の差が負の場合は `MuxError::EncodeError(Error::invalid_data(...))` を返し、差を `u32` に変換できない場合も `MuxError::EncodeError(Error::invalid_data(...))` を返す。どちらも理由に `subsegment_duration` を含める
  - 差の計算と範囲検査は `build_media_segment_bytes` より前に行い、エラー時に内部状態を変更しない
  - `create_media_segment_metadata_with_sidx` の doc に、直後の DTS と EPT の差であること、8.16.3.3 の次サブセグメントの EPT や終端の presentation time ではなく直後の DTS を使う近似であること、次セグメントの CTO や次サブセグメント内のより早い PTS により仕様値と一致しないこと、差が負または `u32` を超える場合はエラーにし内部状態を変更しないことを記載した
- `tests/test_mux_fmp4_segment.rs`
  - 表の入力で EPT 20、`subsegment_duration` 180 になること、CTO が 0 の場合は duration の和のままであること、負 CTO で EPT が先頭 DTS より前なら duration の和より長くなることを確認するテストを追加または更新した
  - 差が 0 の成功、差が負の場合の `EncodeError`、差が `u32` を超える場合の `EncodeError`、和が `u32` に収まるが差が `u32` を超える場合の `EncodeError`、和が `u32` を超えても差が収まる場合の成功をテストした
  - 差のエラーでは、失敗直後に track が登録されていないことと、失敗後に作ったセグメント、init セグメント、mfra が失敗を経験していない muxer と一致することを確認した
  - 参照トラック以外の duration が `subsegment_duration` に混入しないことを確認した
- `pbt/tests/prop_fmp4_segment_mux_demux.rs`
  - `leading_boxes_before_moof_are_skipped` で、sidx を付けるときは参照トラックの CTO を `0..=duration` に制限し、EPT が直後の DTS を超えないようにした。sidx を付けないときは従来の範囲を維持した
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、直後の DTS と EPT の差への変更、近似の限界、差のエラーと状態不変を記載した
