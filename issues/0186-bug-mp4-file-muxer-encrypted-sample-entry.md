# `Mp4FileMuxer` が保護されたサンプルエントリーを暗号化情報なしのサンプルとして受理する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-mp4-file-muxer-encrypted-sample-entry
- Polished: 2026-12-22

## 目的

`Mp4FileMuxer` が非対応の非 fragmented CENC を黙って通さないようにする。`Encv` / `Enca` のサンプルエントリーは、`tenc.default_is_protected` の値にかかわらず受理せず、保護トラックの書き出しは未対応としてエラーにする。

## 現状

`src/mux_mp4_file.rs` の `Mp4FileMuxer::append_sample` は、`sample.encryption_info.is_some()` のときだけ「Mp4FileMuxer does not support encrypted samples」で拒否する。一方、`encryption_info: None` でほかの検査を通る場合、issue 0155 の `encode_to_vec()` に成功する `SampleEntry::Encv` / `SampleEntry::Enca` を受理する。`finalize` では `build_moov_box` から呼ばれる `build_stbl_box` がこれらを `stsd` に含めるが、`senc` / `saiz` / `saio` は生成しない。`SampleEntry::Unknown` に同じ 4CC とペイロードを指定しても同じエントリーが書かれる。

ISO/IEC 14496-12:2022 8.12.1 の表 5 では `encv` / `enca` は映像 / 音声の保護サンプルエントリーである。ISO/IEC 23001-7:2023 7.1、8.2.1、9.1 によれば、保護サンプルに per-sample IV を使う場合、現在の出力では必要な IV が欠落する。一方、`seig` による上書きがなく `tenc.default_is_protected == 0` なら IV は不要で、constant IV を使う全体暗号化でもサンプルごとの IV は不要である。これらも一律に拒否するのは規格の要求ではなく、この muxer の対応範囲による。`Mp4FileDemuxer` が非 fragmented MP4 の暗号化情報を常に `None` にする制限は issue 0162 で明記されている。

open / pending の issue に重複はない。

## 設計方針

- `Mp4FileMuxer::append_sample` の `AlreadyFinalized` と `encryption_info: Some` の検査はそのまま先に行う。次に位置検査やエントリーの複製より前に、明示された `sample_entry` の `BaseBox::box_type()` が `EncvBox::TYPE` / `EncaBox::TYPE` なら、初回・差し替えとも `MuxError::EncodeError`（`ErrorKind::InvalidInput`、理由 `Mp4FileMuxer does not support protected sample entries`）を返す。これで同じ 4CC の `Unknown` も拒否する。それ以外の型と `sample_entry: None` の引き継ぎは変更しない。
- `Mp4FileMuxer` は非 fragmented CENC をサポートしないため、`tenc.default_is_protected == 0` の `Encv` / `Enca` も拒否する。平文トラックは `avc1` / `mp4a` など保護されていないサンプルエントリーを使うことを仕様として明文化する。
- 既存の `avc1` / `mp4a` などの平文サンプルエントリーと `encryption_info: None` の組み合わせは従来どおり受理する。
- 将来的に非 fragmented CENC に対応する場合は、この拒否を外す形で別 issue とする。
- `mux::Sample::encryption_info` と `Mp4FileMuxer::append_sample` の doc、`README.md` の CENC 対応範囲、`wasm/README.md` の `appendSample()`、`skills/shiguredo-mp4/SKILL.md` のサンプル表と `Mp4FileMuxer` の説明に、平文で使うエントリーと拒否条件を明記する。非 fragmented MP4 自体の制約と読める実装・テストのコメントもこの muxer の制約に直す。`CHANGES.md` の `## develop` にある `encryption_info` 追加の `[CHANGE]` に `None` でも `encv` / `enca` は拒否することを追記する。

## 完了条件

- `tests/test_mux_mp4_file.rs` で単体のエンコードに成功する `Encv` / `Enca` を使い、`cenc` の `(default_is_protected, default_per_sample_iv_size)` が `(1, 8)` と `(0, 0)` の双方で `encryption_info: None` を初回・平文からの差し替え時に渡し、上記の種別と理由で拒否される。両 4CC のエンコード結果を `UnknownBox` として渡しても同じエラーになる。
- 拒否後、同じ `data_offset` で初回なら平文のエントリーを指定、差し替えなら `sample_entry: None` で再投入できる。`finalize` 後に読み戻したサンプル数・エントリー・位置が拒否対象を渡さなかった場合と一致する。
- `encryption_info` が `Some` のサンプルは従来どおり拒否される。
- `encryption_info` が `None` の `avc1` / `mp4a` などの平文サンプルは、従来どおり受理される。
- `wasm/tests/wasm_api.test.mjs` で `Mp4FileMuxer.appendSample()` が上記の拒否理由を含む例外を返し、平文で再投入できる。再ビルドした Wasm で同テストを実行し、既存の fMP4 の `encv` / `enca` 往復も成功する。
- 上記の doc・コメント・両 README・利用者向けスキルと `CHANGES.md` の既存の `[CHANGE]` が更新されている。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
