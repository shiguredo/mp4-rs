# `DflaBox::encode` で最終ブロックフラグが末尾のブロックだけに立っていないメタデータ列を拒否する

- Created: 2026-11-24
- Completed: 2026-12-20
- Branch: feature/fix-dfla-last-metadata-block-flag
- Polished: 2026-12-20
- Deps-Closed: 0131

## 目的

`DflaBox::encode` で、最終ブロックフラグ（`FlacMetadataBlock::last_metadata_block_flag`）が末尾のブロックだけに立っていないメタデータ列を拒否する。

[Xiph.Org の Encapsulation of FLAC in ISO Base Media File Format 0.0.4](https://raw.githubusercontent.com/xiph/flac/1.5.0/doc/isoflac.txt) の 3.3.2 は、`FLACMetadataBlock` の `LastMetadataBlockFlag` について「`FLACSpecificBox` の最後のメタデータブロックなら 1、それ以外は 0」と定めている（"The LastMetadataBlockFlag is set to 1 if this MetadataBlock is the last metadata block in the FLACSpecificBox. It is set to 0 otherwise."）。[RFC 9639](https://www.rfc-editor.org/rfc/rfc9639.html) の 8.1 Metadata Block Header も、このフラグを「後ろに他のメタデータブロックが続くときは 0、そうでなければ 1」と定めている（"It is 0 when other metadata blocks follow; otherwise, it is 1."）。

## 現状

`src/boxes_sample_entry.rs`:

- `FlacMetadataBlock` は最終ブロックフラグを公開フィールド `last_metadata_block_flag` として持つ。`FlacMetadataBlock::encode` はこの値をそのまま先頭バイトに書き、`DflaBox::encode` は各ブロックのフラグを検査しない。encode がフラグを位置に合わせて付け直すこともない
  - `DflaBox::metadata_blocks` の doc と `DflaBox::encode` のコメントには、フラグの位置を検査せず指定された値のまま書き出すことが明記されている（0131 で、対象外として残した）
- `DflaBox::decode` は先頭からブロックを読み、フラグが立ったブロックで読むのをやめる。その後ろにデータが残っていれば `ErrorKind::InvalidData` を返す。どのブロックにもフラグが立っていない場合は、ペイロードの末尾まで読んで受理する

`wasm/src/sample_entry/flac.rs` の `validate_metadata_blocks` は、JSON の `metadataBlocks` を受け取る時点で、末尾のブロックだけにフラグが立っていることを検査している。コアの `DflaBox::encode` は、このフラグの位置を検査していない。

このため、仕様に合わない列が 2 通り書き出される。

1. 末尾以外のブロックにフラグが立った列（複数のブロックに立った列を含む）: encode は成功し、その出力を自身の `DflaBox::decode` が `InvalidData` で拒否する
2. どのブロックにもフラグが立っていない列: encode は成功し、`DflaBox::decode` も受理するが、3.3.2 の「最後なら 1」に反する

`FlacBox` / `SampleEntry::Flac` の encode も `DflaBox::encode` を経由するため、同じ `dfLa` を書き出す（`SampleEntry::Flac` で 1 の列を encode し、`SampleEntry::decode` が `InvalidData` を返すことを確認した）。`Mp4FileMuxer` / `Fmp4SegmentMuxer` に 1 の列の `dfLa` を持つサンプルエントリーを渡すと、これまでは `finalize` / `init_segment_bytes` が decode で読めない出力を返していた。2 の列はこれまで decode できる出力を返していた。変更後は 1 と 2 の両方で `finalize` / `init_segment_bytes` が `MuxError::EncodeError` を返すようになる。

再現手順（develop で確認）:

```rust
let block = |last: u8, block_type: u8, len: usize| FlacMetadataBlock {
    last_metadata_block_flag: Uint::new(last),
    block_type: Uint::new(block_type),
    block_data: vec![0; len],
};

// 1. 先頭の STREAMINFO にフラグを立て、フラグのない PADDING を続ける
let dfla = DflaBox { metadata_blocks: vec![block(1, 0, 34), block(0, 1, 4)] };
let bytes = dfla.encode_to_vec().expect("現行のエンコーダーは書き出す");
let err = DflaBox::decode(&bytes).expect_err("自身の decode は拒否する");
assert_eq!(err.kind, ErrorKind::InvalidData);

// 2. どのブロックにもフラグを立てない
let dfla = DflaBox { metadata_blocks: vec![block(0, 0, 34), block(0, 1, 4)] };
let bytes = dfla.encode_to_vec().expect("現行のエンコーダーは書き出す");
let (decoded, _) = DflaBox::decode(&bytes).expect("decode も受理する");
assert_eq!(decoded, dfla);
```

確認結果:

```text
1: encode ok (58 bytes), decode: InvalidData "Unexpected data after last metadata block (8 bytes remaining)"
1 の両方のブロックにフラグを立てた列: encode ok, decode: InvalidData（同じ理由）
2: encode ok, decode ok（元の値と一致）。STREAMINFO 1 個だけでフラグを立てない列も同じ
```

既存のテストと生成器は、いずれも末尾のブロックだけにフラグを立てている（`pbt/tests/prop_additional_boxes.rs` の `arb_dfla_box`、`tests/test_boxes_sample_entry.rs` の `dfla_error_tests` など）。`tests/testdata/beep-flac-audio.mp4` の `dfLa` も、フラグを立てた STREAMINFO 1 個だけである。

## 設計方針

- `DflaBox::encode` は、既存の 2 つの検査（列が空でないこと、先頭が STREAMINFO であること）の後、ヘッダーを書き込む前に、末尾のブロックの `last_metadata_block_flag` が 1 で、それ以外のブロックが 0 であることを検査する。満たさない場合は `ErrorKind::InvalidInput` を返す。上の 1 と 2 の両方を拒否する
  - 既存の 2 つの検査の後に置き、それらに当たる列の拒否の理由は変えない
  - 既存の検査と同じく、バッファの長さによってエラー種別が変わらないよう、ヘッダーを書き込む前に行う
  - `last_metadata_block_flag` は `get() == 1` / `get() == 0` で比較する。`Uint::new` は範囲を検証しないため、`as_bool()` では `Uint::new(2)` のような不変条件違反の値をフラグが立っていると判定してしまう
- フラグを位置に合わせて付け直すことはしない。公開フィールドの値を黙って書き換えず、既存の検査と同じく拒否する
- 2 の列は `DflaBox::decode` が受理するため、そうした `dfLa` を decode した値は、フラグを直さない限り encode し直せなくなる。decode の受理条件を厳しくすることは本 issue の対象外とする
- 仕様の根拠（Encapsulation of FLAC in ISO Base Media File Format 0.0.4 の 3.3.2）と、将来の改訂で変わる可能性があることをコードコメントに書く。フラグの位置を検査しないと書いている `DflaBox::metadata_blocks` の doc と `DflaBox::encode` のコメントは、新しい検査に合わせて書き直す。書き直しでは、encode が末尾以外のフラグとフラグなしの列を拒否することと、decode はフラグが立っていない列を受理したままであることを併記する
- 公開フィールドと API、`DflaBox::decode` の受理条件、`FlacMetadataBlock::encode` / `FlacMetadataBlock::decode` は変えない
- wasm の `FlacBox` 構築経路（JSON の `metadataBlocks` と WebCodecs の FLAC description）はいずれも末尾のブロックだけにフラグが立った列しか作らないため、挙動は変わらない
  - `wasm/src/sample_entry/flac.rs` の `validate_metadata_blocks` は JSON の `metadataBlocks` を受け取る時点で同じ条件を検査する。`parse_json` は `metadataBlocks` がない場合にフラグを立てた STREAMINFO 1 個の列を組み立てる
  - `wasm/src/webcodecs/audio.rs` の `parse_flac_description` は最後のフラグで読み取りを止め、末尾の余りを拒否するため、末尾だけにフラグが立った列しか作らない
  - `validate_metadata_blocks` の「コアの `DflaBox::decode` と同じ制約」というコメントは、コアの `DflaBox::encode` が同じ条件を検査するようになることに合わせて更新する

## 完了条件

- `tests/test_boxes_sample_entry.rs` の `dfla_error_tests` で、次の列について、`encode_to_vec` と空のバッファへの `encode` の両方が `ErrorKind::InvalidInput` を返す
  - すべての列の先頭は STREAMINFO にする。先頭が STREAMINFO でないと、既存の先頭種別検査で `InvalidInput` になり、新しい検査を通過しないままテストが成功する
  - 末尾以外のブロックにフラグが立った列。先頭だけにフラグが立った 2 ブロック列に加えて、中間ブロックにフラグが立った 3 ブロック列（STREAMINFO フラグ 0、PADDING フラグ 1、PADDING フラグ 0）を含める
  - 複数のブロックにフラグが立った列。末尾のフラグが正しくても末尾以外にフラグが立っていることを検出できるよう、末尾もフラグ 1 の 3 ブロック列（STREAMINFO フラグ 0、PADDING フラグ 1、PADDING フラグ 1）を含める
  - どのブロックにもフラグが立っていない列（STREAMINFO 1 個だけの場合と、後続のブロックがある場合）
  - 末尾のブロックのフラグを `Uint::new(2)` にした列。`get() == 1` / `get() == 0` で比較していない実装を検出する
- 既存の `dfla_box_encode_rejects_empty_metadata_blocks` / `dfla_box_encode_rejects_non_streaminfo_first_block` が引き続き成功する
- 正常系は既存の `dfla_box_roundtrip` / `flac_box_roundtrip` の PBT と、`tests/test_decode_encode.rs` の `decode_encode_beep_flac_audio_mp4` が引き続き成功する
- `CHANGES.md` の `## develop` の既存の `DflaBox::encode` の `[FIX]` エントリを更新し、最終ブロックフラグの位置検査も含める。既存の「`DflaBox::decode` が拒否する `dfLa`」「decode で読めない出力」「どちらの場合も」「その出力は `DflaBox::decode` が `ErrorKind::InvalidData` で拒否する」という記述は、フラグなし列が decode で受理されることに合わせて見直す。「この 2 条件」も 3 条件に合わせる
- `DflaBox::metadata_blocks` の doc、`DflaBox::encode` のコメント、`pbt/tests/prop_additional_boxes.rs` の `arb_dfla_box` の doc コメント、`wasm/src/sample_entry/flac.rs` の `validate_metadata_blocks` のコメントが新しい検査に合わせて更新されている
- `cargo test --workspace` が成功する

## 解決方法

- `src/boxes_sample_entry.rs`
  - `DflaBox::encode` で、既存の 2 検査（列が空でないこと、先頭が STREAMINFO であること）の後、ヘッダーを書き込む前に、最終ブロックフラグが末尾のブロックだけに 1 で、それ以外のブロックが 0 であることを `get()` で期待値と比較して検査し、満たさない場合は `ErrorKind::InvalidInput` を返すようにした。`as_bool()` は使わず、`Uint::new` の範囲外の値も拒否する
  - `DflaBox::metadata_blocks` の doc と `DflaBox::encode` のコメントを新しい検査に合わせて更新し、decode がフラグの立っていない列も受理することを併記した
- `tests/test_boxes_sample_entry.rs`
  - `dfla_error_tests` に `dfla_box_encode_rejects_invalid_last_metadata_block_flags` を追加した。すべての列の先頭を STREAMINFO にし、末尾以外のブロックにフラグが立った列、複数のブロックにフラグが立った列、どのブロックにもフラグが立っていない列（STREAMINFO 1 個と 2 ブロック列）、末尾のブロックのフラグが 2 の列、非末尾のブロックのフラグが 2 や 3 の列について、`encode_to_vec` と空のバッファへの `encode` の両方が `InvalidInput` を返すことを確認する
  - 範囲外のフラグ値を持つブロックを組み立てる `make_metadata_block_with_last_flag` ヘルパーを追加した
- `pbt/tests/prop_additional_boxes.rs`
  - `arb_dfla_box` の doc コメントを、encode が先頭のブロックの種別と最終ブロックフラグの位置を検査する内容に更新した
- `wasm/src/sample_entry/flac.rs`
  - `validate_metadata_blocks` のコメントの参照先を `DflaBox::encode` に合わせた
- `CHANGES.md`
  - `## develop` の既存の `DflaBox::encode` の `[FIX]` エントリを更新し、最終ブロックフラグの位置検査も含める内容にした。フラグが立っていない列は decode が受理することも記載した
