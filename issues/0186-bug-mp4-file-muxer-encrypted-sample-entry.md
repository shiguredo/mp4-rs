# `Mp4FileMuxer` が保護されたサンプルエントリーを暗号化情報なしのサンプルとして受理する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-mp4-file-muxer-encrypted-sample-entry
- Polished: {YYYY-MM-DD}

## 目的

`Mp4FileMuxer` が非対応の非 fragmented CENC を黙って通さないようにする。`Encv` / `Enca` のサンプルエントリーは、`tenc.default_is_protected` の値にかかわらず受理せず、保護トラックの書き出しは未対応としてエラーにする。

## 現状

`src/mux_mp4_file.rs` の `Mp4FileMuxer::append_sample` は、`sample.encryption_info.is_some()` のときだけ「Mp4FileMuxer does not support encrypted samples」で拒否する。一方、`sample.encryption_info` が `None` のサンプルは、`SampleEntry::Encv` / `SampleEntry::Enca` であってもそのまま受理し、`build_moov_box` で保護されたサンプルエントリーを書き出す。`tenc.default_is_protected == 0` の保護サンプルエントリーも受理される。

per-sample IV を使う保護トラックでは、非 fragmented MP4 に `senc` / `saiz` / `saio` を書き出さないため、復号に必要な IV や subsample 情報を持たないファイルになる。`tenc.default_is_protected == 0` の `Encv` / `Enca` は per-sample IV が不要だが、この issue では保護サンプルエントリー自体を非対応として拒否する。`Mp4FileDemuxer` が非 fragmented MP4 の暗号化情報を常に `None` にする制限は issue 0162 で明記されている。

open / pending の issue に重複はない。

## 設計方針

- `Mp4FileMuxer::append_sample` で、新しいサンプルエントリーとして `Encv` / `Enca` を受け取る場合は、その `tenc.default_is_protected` の値にかかわらず非対応としてエラーを返す。初回サンプルと、`sample_entry` を差し替えるサンプルの両方で検査する。
- `Mp4FileMuxer` は非 fragmented CENC をサポートしないため、`tenc.default_is_protected == 0` の `Encv` / `Enca` も拒否する。平文トラックは `avc1` / `mp4a` など保護されていないサンプルエントリーを使うことを仕様として明文化する。
- 既存の `avc1` / `mp4a` などの平文サンプルエントリーと `encryption_info: None` の組み合わせは従来どおり受理する。
- 将来的に非 fragmented CENC に対応する場合は、この拒否を外す形で別 issue とする。
- `Sample::encryption_info` の doc、README、`CHANGES.md` の `## develop` を更新する。`CHANGES.md` には `[CHANGE]` として、`Encv` / `Enca` を `encryption_info` が `None` の場合も受理しなくなったことと、非 fragmented CENC が未対応であることを記載する。

## 完了条件

- `Mp4FileMuxer::append_sample` に `SampleEntry::Encv` / `SampleEntry::Enca` のサンプルを渡すと、`tenc.default_is_protected` が 1 でも 0 でも、`encryption_info` が `None` の場合にエラーになる。
- `encryption_info` が `Some` のサンプルは従来どおり拒否される。
- `encryption_info` が `None` の `avc1` / `mp4a` などの平文サンプルは、従来どおり受理される。
- `Encv` / `Enca` を拒否するテストと、既存の MP4 生成テストが成功する。
- `Sample::encryption_info` の doc、README、`CHANGES.md` の `## develop` に `[CHANGE]` が追加されている。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
