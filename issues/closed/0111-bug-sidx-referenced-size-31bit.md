# `SidxBox` が 31 ビットを超える `referenced_size` や 3 ビットを超える `sap_type` をマスクして書き、エラーにしない

- Created: 2026-09-29
- Completed: 2026-12-19
- Branch: feature/fix-sidx-referenced-size-31bit
- Polished: 2026-12-19

## 目的

`sidx` の `referenced_size` が 31 ビットに収まらないとき、または `sap_type` が 3 ビットに収まらないとき、上位ビットを捨てずにエンコードを失敗させる。2 GiB 以上 4 GiB 未満の `referenced_size` は bit 31 が立っているので、マスクすると書かれる長さは入力よりちょうど 2 GiB（2^31 バイト）小さい。

## 現状

ISO/IEC 14496-12:2022 の 8.16.3.2 では、`referenced_size` は `unsigned int(31)` である。`SAP_type` は `unsigned int(3)` である。

`src/boxes_fmp4.rs` の `SidxBox` の encode は、`referenced_size` を `& 0x7FFFFFFF` してから 31 ビットに置く。`0x8000_0000` は 0 として書かれる。`sap_type` は `& 0x7` で下位 3 ビットだけを書く。どちらもエラーにならない。デコードは 31 ビットと 3 ビットを読むので、この実装が書いた値は往復する。仕様上の幅を超えた入力だけが欠ける。同じワードの `sap_delta_time` も `& 0x0FFFFFFF` で 28 ビットに切る。この issue では `sap_delta_time` は変えない。

`src/mux_fmp4_segment.rs` の `Fmp4SegmentMuxer::create_media_segment_metadata_with_sidx` は、`moof` と `mdat` の合計長（`referenced_size` の元になる長さ。`styp` と `sidx` を含まない）を `u32::try_from` で検査する。`u32::MAX` までは通過し、その値が 31 ビットを超えていても `SidxReference.referenced_size` に入る。その後の `SidxBox` の encode で上位ビットが落ちる。

## 設計方針

- `SidxBox` の encode は、`referenced_size` が 31 ビットに収まらない、または `sap_type` が 3 ビットに収まらない参照があるとき `ErrorKind::InvalidInput` を返す。検査はヘッダーを書き込む前に全参照へ行い、バッファ長によってエラー種別が変わらないようにする。既存の `earliest_presentation_time` / `first_offset` / `reference_count` の `ErrorKind::InvalidData` は変更しない
- `referenced_size` は 31 ビット、`sap_type` は 3 ビットの幅だけを検査する。`sap_type` の 7 は予約値だが 3 ビットに収まるため受理し、8 以上をエラーにする。`sap_delta_time` の 28 ビットのマスクはこの issue では変えず、値の検査は追加しない
- muxer は `SidxBox` に渡す前に、既存の `u32` 超過検査を先に評価してその種別とメッセージを維持したうえで、`referenced_size` が 31 ビットに収まるか検査する。31 ビットを超える場合は既存の `u32` 超過と同じ `MuxError::EncodeError(Error::invalid_data(...))` を返し、理由に `referenced_size` と 31 ビット超過を示す文言を含める。この検査は現行の `u32` 変換と同じく `build_media_segment_bytes` の成功後に置き、build 前への移動は issue 0115 で行う
- muxer の上記の失敗時の内部状態は issue 0115 の範囲とし、この issue では値の検査だけを足す。31 ビット超えの失敗も 0115 で扱う
- `SidxBox`、`SidxReference`、`create_media_segment_metadata_with_sidx` の doc に、幅を超える値のエラー条件を追記する。muxer の doc では、既存の「エラー時は muxer の内部状態を変更しない」が PTS / 累積 DTS の `Overflow` の検査に限られることを明確にする。31 ビット超過エラーの状態は issue 0115 で扱う
- `CHANGES.md` の develop に `[FIX]` を追記する。公開 API のシグネチャは変わらず、範囲外の値が黙って切り捨てられる不具合を直す修正であるため

## 完了条件

- `referenced_size == 0x8000_0000` の `SidxBox` の encode が `ErrorKind::InvalidInput` でエラーになる。空のバッファに encode しても `InsufficientBuffer` ではなく `InvalidInput` になる
- `referenced_size == 0x7FFF_FFFF` の encode は成功し、デコードすると同じ値に戻る
- `sap_type == 8` の encode が `ErrorKind::InvalidInput` でエラーになる。空のバッファに encode しても `InsufficientBuffer` ではなく `InvalidInput` になる。`sap_type == 7` の encode は成功し、デコードすると 7 に戻る
- `create_media_segment_metadata_with_sidx` に `data_size` が `0x8000_0000` のサンプル 1 つを渡すと、`referenced_size` が 31 ビットを超えるため `MuxError::EncodeError`（`ErrorKind::InvalidData`、理由に `referenced_size` と 31 ビット超過を示す文言を含む）を返し、バイト列を返さない。この入力はサンプルのペイロードを保持しないため、2 GiB のメモリ確保は不要である
- `referenced_size` が `u32` を超える入力（64 ビット環境で `data_size` が `u32::MAX` のサンプル 1 つ）でエラーを返すとき、既存の `MuxError::EncodeError(Error::invalid_data(...))` と既存の理由文言が変わらない
- `SidxBox` と `SidxReference` の doc に、`referenced_size` の 31 ビットと `sap_type` の 3 ビットの幅、および範囲外の encode が `InvalidInput` になることを記載する。`create_media_segment_metadata_with_sidx` の doc に、`referenced_size` が 31 ビットを超える場合のエラーと、既存の「エラー時は muxer の内部状態を変更しない」が PTS / 累積 DTS の `Overflow` の検査に限られることを記載する
- `CHANGES.md` の develop に `[FIX]` エントリがある

## 解決方法

- `src/boxes_fmp4.rs`
  - `SidxBox` の encode の冒頭で全参照を検査し、`referenced_size` が 31 ビットを超える場合と `sap_type` が 3 ビットを超える場合に `ErrorKind::InvalidInput` を返すようにした。ヘッダーを書き込む前に検査するため、空のバッファでも `InsufficientBuffer` ではなく `InvalidInput` になる
  - 検査で範囲内であることを保証したため、`referenced_size` と `sap_type` を書くときのマスクを外した。`sap_delta_time` の 28 ビットマスクは変更していない
  - `sap_type == 7` は予約値だが 3 ビットに収まるため受理する
  - `SidxBox` と `SidxReference`、および `sap_type` の doc に、ISO/IEC 14496-12:2022 の 8.16.3.2 / 8.16.3.3 と範囲外の encode が `InvalidInput` になることを記載した
- `src/mux_fmp4_segment.rs`
  - 既存の `u32` 超過検査の後に、`referenced_size` が 31 ビットを超える場合の検査を追加し、`MuxError::EncodeError(Error::invalid_data(...))` と 31 ビット超過を示す理由を返すようにした。既存の `u32` 超過の種別と理由文言は変えていない
  - `create_media_segment_metadata_with_sidx` の doc に、31 ビット超過と `u32` 超過のエラー条件を追記した。31 ビット超過エラーの内部状態は issue 0115 の範囲とし、現状の挙動も doc に記載した
- `tests/test_boxes_fmp4.rs`
  - `referenced_size` の最大値と `sap_type == 7` の受理、`0x8000_0000` / `sap_type == 8` / `u8::MAX` の拒否、空のバッファでの `InvalidInput`、2 番目の参照だけが範囲外の場合の検査を追加した
- `tests/test_mux_fmp4_segment.rs`
  - `data_size` が `0x8000_0000` のサンプルで 31 ビット超過の `MuxError::EncodeError` になることと、64 ビット環境の `u32` 超過で既存の種別・理由文言が変わらないことを確認するテストを追加した
- `pbt/tests/prop_fmp4_boxes.rs`
  - `SidxBox` の往復で参照列を含む構造体全体を比較するようにした。`referenced_size` の生成範囲に最大値 `0x7FFF_FFFF` を含めた
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、`SidxBox` の encode と muxer の 31 ビット超過の挙動を記載した
