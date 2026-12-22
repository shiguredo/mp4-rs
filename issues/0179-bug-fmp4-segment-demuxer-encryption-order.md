# `Fmp4SegmentDemuxer` が暗号化情報の解決をサンプル総数検査より先に行う

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-fmp4-segment-demuxer-encryption-order
- Polished: {YYYY-MM-DD}

## 目的

`Fmp4SegmentDemuxer` が `senc` をデコードして暗号化情報を構築する前に、返すサンプル総数が入力長に収まるかを検査し、サンプル数が過大な入力で不要なメモリを確保しないようにする。

## 現状

`src/demux_fmp4_segment.rs` の `handle_media_segment_inner` は、各 `traf` で `resolve_traf_encryption` を呼んだ後、各 `trun` で `pending_samples.len() + trun_sample_count(trun) <= data.len()` を検査する。`resolve_traf_encryption` は `senc` を `SencBox::decode_with_iv_size` でデコードし、`Vec<SencSample>` から `Vec<SampleEncryptionInfo>` をサンプル数分作る。

IV なし・サブサンプルなしの `senc` は、16 バイトで 1,048,576 サンプルを宣言できる。この場合、`resolve_traf_encryption` は `SencBox` の 48 MiB と `Vec<SampleEncryptionInfo>` の 96 MiB を確保してから、サンプル総数が入力長を超えていることを検知してエラーを返す。

`MAX_PER_SAMPLE_AUX_INFO_SAMPLES` は `senc` がない `saiz` / `saio` の経路でだけ使われ、`senc` 経路には適用されない。ソースのコメントには「`senc` を持つ場合は `SencBox` のデコードが入力サイズから `sample_count` を制約する」とあるが、IV なし・サブサンプルなしの場合は `SencBox` の件数上限が入力長から導かれず、1,048,576 である。

open / pending の issue に重複はない。

## 設計方針

- `senc` のデコードを始める前に、その `traf` のサンプル総数と `pending_samples.len()` の和が `data.len()` 以下であることを検査する。`checked_traf_sample_count` の結果を使い、複数 `trun` をまたいだ合計も先に求められるようにする。
- 検査に失敗した場合は `DemuxError::DecodeError(Error::invalid_data(...))` を返し、`resolve_traf_encryption` を呼ばない。
- 既存のエラー優先順位が変わる場合は、テストで期待するエラー理由を明示する。暗号化情報そのものの件数だけの表現は issue 0178 で扱う。
- サンプル総数検査を先に実行すると、既存の `per_sample_sai_with_huge_sample_count_is_invalid_data` の期待エラーが変わる。テストを新しい検査順に合わせて更新し、`saiz` 側の上限検査を引き続き検証する入力も残す。

## 完了条件

- `pending_samples.len() + traf_sample_count > data.len()` の入力では、`resolve_traf_encryption` のサンプル単位の確保より前に `InvalidData` を返す。
- IV なし・サブサンプルなしで 1,048,576 サンプルを宣言する `senc` と、それより短いメディアセグメントを持つ入力で、サンプル数分の `Vec` を確保しない。
- 既存の `saiz` / `saio`、`senc`、`seig`、サンプル総数上限のテストが成功する。
- 既存の `per_sample_sai_with_huge_sample_count_is_invalid_data` を含むテストの期待エラーが新しい検査順に合わせて更新され、`saiz` 側の上限検査も別の入力で検証される。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
