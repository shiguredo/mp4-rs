# `senc` と `saiz` / `saio` の共存時の整合検査を追加する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-senc-saiz-consistency
- Polished: 2026-12-22
- Deps-Closed: 0179, 0190, 0199

## 目的

`senc` と `saiz` / `saio` が同じ `traf` に存在する場合に、サンプル数、SAI 長、SAI 位置の不一致を受理しないようにし、実装間で解釈がずれる入力を防ぐ。

## 現状

`src/demux_fmp4_segment.rs` の `resolve_traf_encryption` は、`senc` がある場合も `saiz` / `saio` の `aux_info_type` と `saio` の基準位置を検査する。しかし、その後の `senc` 優先分岐では `senc_box.samples.len() == sample_count` だけを確認し、`saiz.sample_count` と `senc` のサンプル数、`saiz` の SAI 長と `senc` の各サンプルの SAI 長、`saio.offsets` と `senc` の SAI 位置を照合せずに返る。

本ライブラリは `senc` を正として受理するが、`saiz` / `saio` を参照する別の実装は異なる件数や位置で SAI を読む可能性がある。open / pending の issue に重複はない。

ISO/IEC 14496-12:2022 8.7.8.1 は `saiz` に対応する `saio` を要求するが、8.7.8.3 は末尾に SAI のないサンプルがある場合に短い `saiz` を許す。8.7.9.3 と 8.8.14 は `saio` の個数と基準位置を定める。ISO/IEC 23001-7:2023 7.2.1 の `senc` は SAI の格納先の一つである。件数の完全一致と `senc` 内の位置への限定は、同じ SAI を参照することを保証するための本ライブラリの受理条件とする。

## 設計方針

- `handle_media_segment_inner` で入力 `data` の `moof_offset` から `moof_size` バイトの範囲を `BoxHeader` で一度走査し、各 `traf` 直下の `senc` の位置を出現順に対応付ける。`senc` のない `traf` と読み飛ばすトラックも順番に含める。`TrafBox` は子の入力順を保持しないので、再エンコード結果や mux 用の `compute_senc_sai_offsets` から位置を推定しない。
- `resolve_traf_encryption` に入力スライス先頭基準の位置を渡す。0179 の出力総数検査、既存の重複・型・基準位置の検査、`senc` のデコードと `SencBox::sample_count()` による `traf` との件数照合を通ってから、暗号化情報への変換前に以下を検査する。`senc` 単独と `senc` のない経路は変えない。片方だけ併存する場合も存在する箱を照合し、対の欠落自体の扱いは変更しない。
- `saiz` があれば、まず `saiz.sample_count` と `senc` の件数の一致を確認する。0190 の `SencBox::aux_info_sizes()` を順に読み、`saiz.default_sample_info_size` が 0 でなければ既定長、0 なら `saiz.sample_info_sizes` の各値と `usize` で比較する。0199 のフラグを使い、`CountOnly` は全件 0 バイトとする。
- `saio` があれば `saio_base_offset` と `saio_offset_position` で各 offset を同じスライス先頭基準に直す。期待位置 P は入力の `senc` 先頭 + 実際のヘッダー長（8 または 16 バイト）+ FullBox の 4 バイト + `sample_count` の 4 バイト。offset が 1 個なら P と照合する。それ以外は `trun` 数と同数を要求し、各 `trun` について P に先行する全 `trun` の SAI 長を加えた位置と照合する。空の `trun` や全件 0 バイトでも同じ規則を使い、位置を進めない。`trun` がなければ offset は 0 個または P を指す 1 個とする。
- サンプルごとの配列を追加せず、長さの比較と位置の累積は 1 回の走査で行う。範囲外、算術オーバーフロー、件数・長さ・位置の不一致は `DemuxError::DecodeError(Error::invalid_data(...))` とする。
- 入力の受理条件が変わるため、`CHANGES.md` の `## develop` に `[FIX]` を記載する。

## 完了条件

- `tests/test_demux_fmp4_segment.rs` で `senc` を残し、IV 16 バイト、サブサンプル数 `[1, 0]` の 2 件に対し、`saiz` の件数 1、既定長 24、個別長 `[18, 24]` をそれぞれ `InvalidData` とする。正しい長さは `[24, 18]`。フラグありで全件空なら `[18, 18]` とする（ISO/IEC 23001-7:2023 9.1 では件数欄があれば正の値が必要だが、0 の扱いは 0199 の互換方針に従う）。
- 上記 `[24, 18]` を各 1 件の 2 つの `trun` に分け、解決後の位置 `[P]` と `[P, P + 24]` で成功し、個数違い、先頭または後続の 1 バイトのずれで `InvalidData` になる。空の `trun`、`CountOnly`、0 件でも上記の位置規則を確認する。
- `moof` より前に別のボックスがある場合、複数の `traf`、子の順番が mux と異なる場合、`largesize` の `senc`、明示的な `base_data_offset` と非ゼロの `file_offset` でも、整合する入力から従来どおり暗号化情報が返る。`senc` のない経路と `seig` 適用の既存テストも成功する。
- `CHANGES.md` の `## develop` に `[FIX]` がある。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/demux_fmp4_segment.rs` の `handle_media_segment_into` で、いずれかの `traf` が `senc` と `saio` の両方を持つ場合だけ、`moof_offset` から `moof_size` バイトの生バイト列を `BoxHeader` で走査する `scan_traf_senc_locations` を呼ぶようにした。各 `traf` 直下の `senc` の入力スライス先頭基準の位置と実際のボックスヘッダー長 (8 または 16 バイト) を出現順に `Vec<Option<SencLocation>>` へ記録し、`senc` のない `traf` と読み飛ばすトラックも順番に含める。境界は `checked_add` で計算し、生走査では size=0 のボックス、範囲外、オーバーフローを `InvalidData` とする。`senc` 単独、`senc` + `saiz` のみ、`senc` のない入力では生走査を行わない。
- `resolve_traf_encryption` に `EncryptionInput { data, moof_offset, file_offset }` と `senc_location` を渡し、既存の重複・型・基準位置の検査、`senc` のデコードと `SencBox::sample_count()` による `traf` との件数照合の後、暗号化情報へ変換する前に `saiz` / `saio` の整合を検査するようにした。`senc` 単独と `senc` のない経路の扱いは変えていない。片方だけ併存する場合は存在する箱だけを照合する。
- `saiz` がある場合は、`saiz.sample_count` と `senc` の件数の一致、`default_sample_info_size` が 0 なら `sample_info_sizes` の長さと各値、非 0 なら全サンプルの SAI 長と既定長の一致を確認する。`senc` が `CountOnly` の場合は全サンプル 0 バイトとして扱う。
- `saio` がある場合は、`saio_base_offset` と `saio_offset_position` で各 offset を入力スライス先頭基準に直し、`senc` 先頭 + 実ヘッダー長 + FullBox 4 バイト + `sample_count` 4 バイトを SAI 先頭 P として照合する。offset が 1 個なら P、それ以外は `trun` 数と同数を要求して、各 `trun` の offset を P に先行する全 `trun` の SAI 長を加えた位置と照合する。`trun` がなければ offset は 0 個または P を指す 1 個とする。空の `trun` や全件 0 バイトでも位置を進めず、`trun` のサンプル数合計と `senc` 件数の不一致やサンプル長・位置の不足・オーバーフロー、`senc` の SAI 範囲を指さない offset は `InvalidData` にする。`saiz` と `saio` が両方ある場合も `SencBox::aux_info_sizes()` は 1 回だけ走査し、サンプルごとの配列や開始位置の `Vec` は追加しない。
- `tests/test_demux_fmp4_segment/senc_consistency.rs` を追加して `tests/test_demux_fmp4_segment.rs` から読み込み、IV 16 バイト・サブサンプル数 `[1, 0]` の 2 件で `saiz` の件数 1、既定長 24、個別長 `[18, 24]` を `InvalidData` とし、正しい `[24, 18]`、既定長 16、フラグありで全件空の `[18, 18]` が成功することを確認した。`[24, 18]` を各 1 件の 2 つの `trun` に分け、`[P]` と `[P, P + 24]` で成功し、個数違い、先頭・後続の 1 バイトのずれ、空 `trun`、`CountOnly`、0 件の位置規則も確認した。
- 同じテストで、`moof` より前の `free`、複数の `traf`、`senc` を持たない `traf`、生バイト列で子ボックスの順番が mux と異なる入力、`largesize` の `senc`、明示的な `base_data_offset` と非ゼロの `file_offset`、読み飛ばすトラックが暗号化トラックより前にある入力、`senc` 単独、`senc` + `saiz` のみ、`senc` + `saio` のみ、`CountOnly` + 非 0 既定長の不一致を確認した。`senc` + `saio` の生走査では size=0 の `trun` を拒否し、`senc` 単独と `senc` + `saiz` のみでは従来どおり受理することも確認した。`tests/test_demux_fmp4_segment/sample_budget.rs` などの既存テストの `saio` 位置を整合する入力に更新した。
- `Fmp4SegmentDemuxer::handle_media_segment` / `resolve_traf_encryption` の doc、`skills/shiguredo-mp4/SKILL.md`、`CHANGES.md` の `## develop` に `senc` と `saiz` / `saio` の整合検査、生走査の条件、size=0 の拒否、`senc` 単独と `senc` のない入力の扱いを記載した。
