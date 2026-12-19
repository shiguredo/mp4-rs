# `create_media_segment_metadata_with_sidx` が失敗したあとにシーケンス番号と DTS が進んでいる

- Created: 2026-09-29
- Completed: 2026-12-19
- Branch: feature/fix-fmp4-sidx-error-advances-state
- Polished: 2026-12-19
- Deps-Closed: 0111, 0112, 0114

## 目的

`Fmp4SegmentMuxer::create_media_segment_metadata_with_sidx` がエラーを返したとき、muxer の内部状態を呼び出し前のままにする。同じ入力の再試行で、シーケンス番号とデコード時刻が二重に進まないようにする。

## 現状

`src/mux_fmp4_segment.rs` の `create_media_segment_metadata_with_sidx` の doc は、PTS が負、または PTS か累積 DTS が `u64` に収まらないときに `MuxError::Overflow` を返し、そのエラーでは内部状態を変えない、と書いている。この検査は `compute_earliest_presentation_time` にあり、`build_media_segment_bytes` より前である。

`subsegment_duration` は `build_media_segment_bytes` より前に、直後の DTS と EPT の差が負でないことと `u32` に収まることを検査される。差が負の場合も `u32` を超える場合も、この経路では状態が変わらない。

`referenced_size` は `build_media_segment_bytes` が成功した後に、`moof` と `mdat` の合計長（`referenced_size` の元になる長さ。`styp` と `sidx` を含まない）から `u32` に変換され、収まらないとエラーになる。issue 0111 で追加した 31 ビット検査も、この変換と同じく build の成功後に行われている。本 issue では、これらの検査を build の成功後かつ状態の更新前に移す。

`referenced_size` の検査でエラーになると、`build_media_segment_bytes` が更新した `sequence_number`、`media_bytes_written`、`tfra_entries`、`self.tracks` 全体は呼び出し前に戻らない。`self.tracks` には各トラックの `decode_time`、sample entry、`current_sample_entry_index`、`has_non_sync_sample`、`has_negative_composition_time_offset`、`earliest_presentation_time` と、新しく追加されたトラックが含まれる。バイト列は呼び出し側に渡らない。同じサンプル列でもう一度呼ぶと、シーケンス番号と DTS はもう一度進む。

`build_media_segment_bytes` の成功後には、`create_media_segment_metadata_with_sidx` が `sidx` をエンコードし、そのサイズを `media_bytes_written` と今回追加された `tfra_entries` の `moof_relative_offset` に加算する。`media_bytes_written` に `sidx` のサイズを足せない場合は `MuxError::Overflow` になるが、現在はこのエラーでも状態が進む。32 ビット環境でメディアセグメント長の `usize` 計算がオーバーフローする場合も、build 成功後のエラーになるため状態が進む。

`referenced_size` が `u32` に収まらないのは、`moof` と `mdat` の合計長が `u32::MAX` を超えるとき（4 GiB、つまり 2^32 バイト以上）である。`referenced_size` が 31 ビットを超えるのは、その合計長が `0x7FFF_FFFF` を超えるとき（2 GiB 以上 4 GiB 未満）である。

## 設計方針

- `build_media_segment_bytes` は `self` の状態を更新せず、組み立てたバイト列と、コミット候補の `sequence_number`、`media_bytes_written`、`tracks`、`tfra_entries` を返す。`media_bytes_written` はこの時点では `styp`、`moof`、`mdat` ヘッダー、`mdat` payload の合計で、`sidx` のサイズを含まない
- `create_media_segment_metadata` は build が成功した直後にコミット候補をまとめてコミットする。build は成功後に失敗し得る処理を持たないため、エラー時の状態不変と、成功時の出力バイト列は変わらない
- `create_media_segment_metadata_with_sidx` は、build が成功した後に次の処理をすべて成功させてからコミットする
  - コミット候補の `metadata` と `mdat_payload_size` から `media_segment_size` を計算し、32 ビット環境の `usize` 超過を検査する
  - `referenced_size` の `u32` 超過検査を先に評価し、その後に 31 ビット超過を検査する。エラー種別と理由文言は既存のものを維持する
  - 参照トラックはコミット候補の `tracks` から探す
  - `SidxBox` をエンコードし、`sidx` のサイズをコミット候補の `media_bytes_written` に足せるか検査する
  - build 前に記録したトラックごとの `tfra_entries` の長さとコミット候補を比較し、今回追加されたエントリーの `moof_relative_offset` に `sidx` のサイズを足せるか検査する。新規トラックは build 前に長さが無いため 0 件として扱う
  - すべての検査が成功したら、`sidx` のサイズを加えた `media_bytes_written`、`sequence_number`、コミット候補の `tracks`、`sidx` のサイズを新規エントリーに加えた `tfra_entries` をまとめてコミットする
- 状態を戻す方式は採らない。`referenced_size` の検査順と、既存の `u32` 超過の `ErrorKind::InvalidData` と理由文言を維持する。31 ビット超過の理由には、31 ビット超過であることが分かる文言を含める
- PTS / 累積 DTS の `Overflow`、`subsegment_duration` の負差と `u32` 超過の検査は、これまでどおり build より前にあり、状態を変更しない
- `create_media_segment_metadata_with_sidx` の doc で、`referenced_size` の `u32` 超過、31 ビット超過、32 ビット環境でのメディアセグメント長の `Overflow`、および `sidx` サイズの加算の `Overflow` が、すべて状態を更新する前に検査され、内部状態を変更しないことを記載する。現在の「build 成功後に行うため内部状態を変更する」という段落は置き換える
- `mfra_bytes` の PTS エラーは `&self` で状態を変更しない。0114 で追加されたこの挙動は、この issue の対象外として維持する
- `tests/test_mux_fmp4_segment.rs` の既存の `sidx_rejects_referenced_size_over_31_bits`、`sidx_preserves_referenced_size_u32_overflow_error`、`sidx_ept_rejects_negative_pts` に、エラー後の状態を検証するテストを追加する。既存の `assert_subsegment_duration_error_does_not_change_state` の状態比較部分を共通ヘルパーとして切り出し、`init_segment_bytes()`、`mfra_bytes()`、同じ入力の再試行、失敗を経験していない muxer との比較を検証する。subsegment_duration の状態テストも共通ヘルパーを使い、同じ入力の再試行を検証する。有効な比較用セグメントには同期サンプルを含める
- `CHANGES.md` の develop に `[FIX]` を追記する。エラーを返した呼び出しで内部状態が進まなくなり、同じ入力の再試行や後続セグメントのシーケンス番号・デコード時刻・`tfra.moof_offset` が正しくなることを記載する

## 完了条件

- 次のすべてのエラー入力で、共通の状態不変条件を満たす
  - `subsegment_duration` が `u32` に収まらない入力
  - `subsegment_duration` の差が負になる入力
  - `referenced_size` が `u32` に収まらない入力（64 ビット環境で `data_size` が `u32::MAX` のサンプル 1 つ。`MuxError::EncodeError` の `ErrorKind::InvalidData` で、理由が既存の `u32` 超過文言と一致する）
  - `referenced_size` が 31 ビットを超える入力（`data_size` が `0x8000_0000` のサンプル 1 つ。`MuxError::EncodeError` の `ErrorKind::InvalidData` で、理由が 31 ビット超過であることを示す）
  - PTS が負の入力
- 共通の状態不変条件は次のとおりとする
  - エラー直後の `init_segment_bytes()` と `mfra_bytes()` が、失敗前と同じ結果になる（トラック未登録なら `Err(MuxError::EmptyTracks)` のまま）
  - 同じ入力をもう一度呼んでも同じエラーになり、状態はさらに進まない
  - エラー後に同期サンプルを含む有効なセグメントを作ったときの `mfhd.sequence_number`、`tfdt.base_media_decode_time`、`tfra.moof_offset` が、失敗を経験していない muxer が同じ操作をした結果と一致する
- 成功した `create_media_segment_metadata` と `create_media_segment_metadata_with_sidx` のバイト列と、その後のデコード時刻が変わらない。`create_media_segment_metadata_with_sidx` の成功時は、`tfra.moof_offset` が `sidx` のサイズを含む実際の `moof` 位置と一致する
- `create_media_segment_metadata_with_sidx` の doc で、`referenced_size` の `u32` 超過、31 ビット超過、32 ビット環境でのメディアセグメント長の `Overflow`、`sidx` サイズの加算の `Overflow` が状態を更新する前に検査され、内部状態を変更しないことを記載する。既存の「build 成功後に行うため内部状態を変更する」という記述を置き換える
- `create_media_segment_metadata` の doc の「エラー時は muxer の内部状態を変更しない」は維持される
- `CHANGES.md` の develop に `[FIX]` エントリがある

## 解決方法

- `src/mux_fmp4_segment.rs`
  - `build_media_segment_bytes` を `&self` にし、`self` の状態を更新せず、組み立てたバイト列とコミット候補の `sequence_number`、`media_bytes_written`、`tracks`、`tfra_entries` を返すようにした
  - `commit_media_segment_state` を追加し、コミット候補をまとめて `self` に反映するようにした
  - `create_media_segment_metadata` は build 成功直後にコミットするようにした
  - `create_media_segment_metadata_with_sidx` は、build 成功後に `media_segment_size` の計算、`referenced_size` の `u32` 超過と 31 ビット超過の検査、参照トラックの探索、`SidxBox` のエンコード、`sidx` サイズの `media_bytes_written` への加算とオーバーフロー検査、新規 `tfra` エントリーの `moof_relative_offset` への加算をすべて成功させてからコミットするようにした
  - 参照トラックはコミット候補の `tracks` から探し、新規トラックの `tfra` エントリー数は build 前に長さが無いため 0 件として扱う
  - `create_media_segment_metadata_with_sidx` の doc を更新し、`referenced_size` の `u32` 超過、31 ビット超過、32 ビット環境でのメディアセグメント長の `Overflow`、`sidx` サイズ加算の `Overflow` が状態を更新する前に検査され、エラー時に内部状態を変更しないことを記載した
- `tests/test_mux_fmp4_segment.rs`
  - `assert_referenced_size_error_does_not_change_state` を追加し、先行セグメントがある状態で `referenced_size` の 31 ビット超過と `u32` 超過を起こし、エラー直後と再試行後の `init_segment_bytes()` / `mfra_bytes()`、失敗後の有効セグメント、その後の init セグメントと mfra が、失敗を経験していない muxer と一致することを確認した
  - `sidx_subsegment_duration_rejects_u32_overflow_when_duration_sum_fits` に、エラー直後の init セグメントと mfra の比較、同じ入力の再試行を追加した
  - `sidx_ept_rejects_negative_pts` に、エラー直後の init セグメントと mfra の比較、同じ入力の再試行、有効なセグメントとその後の init セグメント・mfra の比較を追加した
  - 既存の `sidx_rejects_referenced_size_over_31_bits` と `sidx_preserves_referenced_size_u32_overflow_error` に、エラー後の `EmptyTracks` と同じ入力の再試行を追加した
  - 既存の `assert_subsegment_duration_error_does_not_change_state` に、同じ入力の再試行と `mfra_bytes()` の状態確認を追加した
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、セグメントの組み立てと状態のコミットの分離、`referenced_size` 検査と `sidx` サイズ加算の成功後に状態を更新すること、再試行や後続セグメントのシーケンス番号・デコード時刻・`tfra.moof_offset` が正しくなることを記載した
