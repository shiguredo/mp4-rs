# `TfraBox` の可変長整数が、宣言した幅に収まらない値を切り詰めて書く

- Created: 2026-09-29
- Completed: 2026-12-19
- Branch: feature/fix-tfra-variable-uint-truncation
- Polished: 2026-12-19

## 目的

`TfraBox` の `traf_number`、`trun_number`、`sample_number` が、対応する `length_size_of_*` から決まるバイト幅に収まらないとき、値を切り詰めずにエンコードを失敗させる。

## 現状

ISO/IEC 14496-12:2022 の 8.8.10.2 では、これらのフィールドの幅は `(length_size_of_* + 1)` バイトである。`length_size_of_*` は 2 ビットなので、幅は 1 から 4 バイトである。3 番目の可変長フィールドは仕様上 `sample_delta` であり、API では `TfraEntry::sample_number` が対応する。

`src/boxes_fmp4.rs` の `encode_variable_uint` は、幅 1 から 3 バイトのとき、その幅に収まらない上位ビットを捨てる。1 バイト幅は `value as u8` なので、256 以上は下位 8 ビットだけが残る。2 バイト幅は 16 ビットより上を、3 バイト幅は 24 ビットより上を捨てる。4 バイト幅は `u32` 全体を書く。バッファ長の不足は `Error::check_buffer_size` で返す。値の幅は見ていない。

`TfraBox::encode` は、version と `length_size_of_*` が 0..=3 であることをヘッダ書き込み前に検査するが、エントリーの番号が対応する幅に収まることは検査していない。公開の `TfraBox` を直接 encode すると、例えば `length_size_of_traf_num == 0`（1 バイト）かつ `traf_number == 256` のとき、値が 0 に変わって書き出される。デコードすると元の値とは異なる切り詰めた値になり、そのままラウンドトリップする。`MfraBox::encode` と `RootBox::Mfra` 経由でも同じ `TfraBox::encode` を通る。

`Fmp4SegmentMuxer::mfra_bytes` は、エントリーの `traf_number` の最大値から `length_size_of_traf_num` を、`sample_number` の最大値から `length_size_of_sample_num` を選ぶ。`trun_number` は 1 固定で `length_size_of_trun_num` は 0 である。`sample_number` は 1 とは限らないが、幅は最大値から選ぶため、この経路では幅を超えない。

既存の `tests/test_mux_fmp4_segment.rs` の `tfra_sample_number_width_matches_maximum` は、255 サンプルで `length_size_of_sample_num == 0`、256 サンプルで 1 を確認している。`tests/test_boxes_fmp4.rs` の `encode_variable_uint_insufficient_buffer` は値 1 で `InsufficientBuffer` を確認しており、値 1 はすべての幅に収まる。`pbt/tests/prop_fmp4_boxes.rs` の `arb_tfra_box` は、`length_size_of_*` に応じた上限で値を絞っているため、新しい検査を通過する。

## 設計方針

- `TfraBox::encode` は、既存の version と `length_size_of_*` の検査の後、ヘッダを書き込む前に、全エントリーの `traf_number`、`trun_number`、`sample_number` がそれぞれ `length_size_of_* + 1` バイトに収まることを検査する。収まらない場合は `ErrorKind::InvalidInput` を返す。単体の `TfraBox::encode` では、空のバッファでも `InsufficientBuffer` ではなく `InvalidInput` を返す
- エラー理由には、対象フィールド名、エントリーの index、値、幅のバイト数を含める。例: `TfraBox entry 0 traf_number=256 exceeds 1-byte width`
- 4 バイト幅は `u32::MAX` まで常に成功する。1 から 3 バイト幅の上限はそれぞれ `u8::MAX`、`u16::MAX`、`0x00FF_FFFF` とする
- `encode_variable_uint` は、値が `byte_count` バイトに収まらないときにも `ErrorKind::InvalidInput` を返す。値の幅検査はバッファ長の検査より前に置く。`byte_count` が 1..=4 の範囲外のときの既存の `InvalidData` は変えない
- `TfraBox::encode` の事前検査と `encode_variable_uint` の検査は同じ上限を使い、二重の検査になってもよい。事前検査を通った値では、書き込み時の検査が失敗しないことを保証する
- `Fmp4SegmentMuxer::mfra_bytes` の幅の選択は変えない。`traf_number` と `sample_number` の最大値からの選択は新しい検査を通過し、出力バイト列も変わらない
- 公開 doc を更新する。`TfraBox` の「事前条件」に、各エントリーの番号が対応する幅に収まる必要があることと、収まらない場合に `Encode::encode` が `ErrorKind::InvalidInput` を返すことを記載する。`TfraEntry` の `traf_number`、`trun_number`、`sample_number` の doc にも、対応する `length_size_of_* + 1` バイトに収まる必要があることを記載する。`encode_variable_uint` と `TfraBox::encode` のコメントには、ISO/IEC 14496-12:2022 8.8.10.2 の幅の根拠と、将来の改訂で仕様が変わる可能性を記載する
- テストを次のように追加・維持する
  - `tests/test_boxes_fmp4.rs` に、`TfraBox` の公開 API で、`traf_number`、`trun_number`、`sample_number` の 3 フィールドそれぞれについて、1 バイト幅の 0xFF 成功と 0x100 失敗、2 バイト幅の 0xFFFF 成功と 0x10000 失敗、3 バイト幅の 0xFF_FFFF 成功と 0x100_0000 失敗、4 バイト幅の `u32::MAX` 成功とラウンドトリップを確認するテストを追加する
  - 複数エントリーの 2 件目以降に範囲外の値がある場合も `ErrorKind::InvalidInput` になり、理由にフィールド名とエントリーの index が含まれることを確認する
  - 範囲外の値を持つ `TfraBox` を空のバッファで encode したとき、`InvalidInput` になることを確認する
  - 既存の `encode_variable_uint_insufficient_buffer` は値 1 で `InsufficientBuffer` のまま、`tfra_length_size_out_of_range`、`tfra_box_roundtrip`、`arb_tfra_box` は変更せずに成功することを確認する
  - 既存の `tfra_sample_number_width_matches_maximum` と `mfra_bytes` 系の PBT が成功し、`mfra_bytes` の出力バイト列が変わらないことを確認する
- `CHANGES.md` の develop に `[FIX]` を追記する。`TfraBox::encode` が幅に収まらない `traf_number`、`trun_number`、`sample_number` を切り詰めずに `ErrorKind::InvalidInput` を返すことと、`Fmp4SegmentMuxer::mfra_bytes` の出力が変わらないことを記載する

## 完了条件

- `TfraBox` の 3 フィールドそれぞれについて、1 バイト幅は 0xFF が成功し 0x100 が `ErrorKind::InvalidInput`、2 バイト幅は 0xFFFF が成功し 0x10000 が `InvalidInput`、3 バイト幅は 0xFF_FFFF が成功し 0x100_0000 が `InvalidInput`、4 バイト幅は `u32::MAX` が成功してデコードすると同じ値に戻る
- 複数エントリーの 2 件目以降に範囲外の値がある場合も `InvalidInput` になる。理由にフィールド名とエントリーの index が含まれる
- 範囲外の値を持つ `TfraBox` を空のバッファで encode すると、`InsufficientBuffer` ではなく `InvalidInput` になる
- 既存の `encode_variable_uint_insufficient_buffer` は値 1 で `InsufficientBuffer` のまま成功し、`tfra_length_size_out_of_range`、`tfra_box_roundtrip`、`arb_tfra_box` は変更なしで成功する
- `Fmp4SegmentMuxer::mfra_bytes` が `traf_number` と `sample_number` の最大値に応じて今どおり幅を選び、`trun_number` は 1 バイトで、出力バイト列が変わらず成功する。`tfra_sample_number_width_matches_maximum` と `mfra_bytes` 系の PBT が成功する
- `TfraBox` の「事前条件」、`TfraEntry` の番号フィールドの doc、`encode_variable_uint` と `TfraBox::encode` のコメントが新しい契約と仕様の根拠を記載している
- `CHANGES.md` の develop に `[FIX]` エントリがある

## 解決方法

- `src/boxes_fmp4.rs`
  - `TfraBox::validate_entry_numbers` を追加し、全エントリーの `traf_number`、`trun_number`、`sample_number` が対応する `length_size_of_* + 1` バイトの幅に収まることをヘッダ書き込み前に検査するようにした
  - 収まらない場合は `ErrorKind::InvalidInput` を返し、理由にエントリーの index、フィールド名、値、幅を含める。単体の `TfraBox::encode` では空のバッファでも `InvalidInput` になる
  - `variable_uint_max` を追加し、1〜4 バイト幅の上限を `validate_entry_numbers` と `encode_variable_uint` で共有した
  - `encode_variable_uint` は値の幅検査をバッファ長の検査より前に置き、切り詰めずに `ErrorKind::InvalidInput` を返すようにした。`byte_count` が 1..=4 の範囲外のときの既存の `InvalidData` は変えていない
  - `TfraBox` の「事前条件」、`TfraEntry` の各番号フィールド、`TfraBox::encode` と `encode_variable_uint` のコメントを更新し、ISO/IEC 14496-12:2022 8.8.10.2 の幅の根拠と将来改訂の可能性を記載した
- `tests/test_boxes_fmp4.rs`
  - 3 フィールドそれぞれについて、1 バイト幅の 0xFF 成功と 0x100 失敗、2 バイト幅の 0xFFFF 成功と 0x10000 失敗、3 バイト幅の 0xFF_FFFF 成功と 0x100_0000 失敗、4 バイト幅の `u32::MAX` 成功とラウンドトリップを確認するテストを追加した
  - 複数エントリーの 2 件目が幅を超える場合の index・フィールド名・値・幅の理由、空バッファでの `InvalidInput` を確認するテストを追加した
  - 既存の `encode_variable_uint_insufficient_buffer`、`tfra_length_size_out_of_range`、`tfra_box_roundtrip`、`arb_tfra_box` は変更せず、成功を確認した
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、`TfraBox::encode` が幅に収まらない番号を切り詰めずに `ErrorKind::InvalidInput` を返すこと、`Fmp4SegmentMuxer::mfra_bytes` の出力が変わらないことを記載した
