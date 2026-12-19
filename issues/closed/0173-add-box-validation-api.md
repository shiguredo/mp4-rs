# ISO BMFF の box 構造検証 API と prft / ssix モデルを追加する

- Created: 2026-12-15
- Completed: 2026-12-15
- Branch: feature/add-box-validation-api
- Polished: {YYYY-MM-DD}

## 目的

LOCMAF の受信側は、再構成した genBox の wrapped box と rawBoxes の各 box を box_name ごとの構造規則で検証しなければならない (draft-einarsson-moq-locmaf-02 §18)。現在の `Fmp4SegmentDemuxer` は `moof` の前後にあるトップレベル box を型付きで検証せず、`MoofBox` / `TrafBox` は既知でない子 box を `UnknownBox` のまま保持する。mp4-rs が公開の検証 API と不足している box model を提供し、moq-sub が LOCMAF の受信経路でそれを無条件に呼べるようにする。

`Fmp4SegmentDemuxer` の既定の読み飛ばしは、ISO/IEC 14496-12:2022 4.2.2 が未知の box type と未知の FullBox version に求める挙動であり、変更しない。strict モードや opt-in フラグも追加しない。

## 現状

- `Fmp4SegmentDemuxer::handle_media_segment` は、`moof` より前、`moof` と `mdat` の間、`mdat` の後ろのトップレベル box を `BoxHeader` だけで読み飛ばす。型付きで読むのは先頭の `styp` だけで、デコード失敗も無視する。
- `MoofBox::decode` / `TrafBox::decode` は、対応する型付き子 box だけを decode し、それ以外は `UnknownBox` に保持する。CENC 系の一部は暗号化解決の経路で条件付きに decode されるが、すべての既知子 box が常に検証されるわけではない。
- `PrftBox` と `SsixBox` がない。`ssix` と `prft` は ISO/IEC 14496-12:2022 の 8.16.4 / 8.16.5 に構造が定義されている。
- `shiguredo_moqt::locmaf` は LOCMAF の要素列、box_size、size escape、rawBoxes のサイズ合計、サンプルリスト、CENC の幅と合計などを検証しているが、box_name ごとの ISO BMFF 構造検証は呼び出し側の責務としている。
- LOCMAF の genBox が運べる box 種別は open set であり、未知の box_name を拒否する MUST はない。

## 設計方針

- `boxes` モジュールに、次の公開関数を追加する。
  - `validate_box(data: &[u8]) -> Result<()>`: 入力が 1 個の完全な box であることを確認し、構造を検証する。
  - `validate_top_level_boxes(data: &[u8]) -> Result<()>`: 入力が完全なトップレベル box の列であることを確認し、各 box を検証する。
- 既知の box type は型付きデコーダで構造を検証する。未知の box type と未知の FullBox version は ISO/IEC 14496-12:2022 4.2.2 に従い、エラーにせずヘッダーとサイズの整合だけを確認する。
- `PrftBox` と `SsixBox` を追加し、`boxes` モジュールから公開する。
- `moof` / `traf` の子 box は 1 個ずつ読み、既知の型で単体検証できるものを再帰的に検証する。未知の FullBox version は読み飛ばし、子 box の size=0 は拒否する。`senc` のように `tenc` などのトラック文脈がないと構造を決められない box は対象外とし、その旨を公開 API のドキュメントに明記する。`Fmp4SegmentDemuxer` の暗号化解決による検証は維持する。
- `emsg` は ISO/IEC 23009-1 の参照資料が手元にないため、今回のモデル追加の対象外とする。未知の box として汎用検証だけを行う。
- `Fmp4SegmentDemuxer` の API と既定動作、`styp()`、`Sample::data_offset` の基準は変更しない。moq-sub が LOCMAF の受信経路で検証 API を無条件に呼ぶ。
- 既存の `BoxHeader` の `uuid` + largesize の不具合 (issue 0095) と `BoxType::Normal(*b"uuid")` の encode (issue 0152) はこの issue の対象外とする。LOCMAF の genBox は常に 32 bit size で再構成され、rawBoxes は size escape 0/1 を禁止しているため、今回の LOCMAF 経路では largesize uuid は入力にならない。

## 完了条件

- `validate_box` と `validate_top_level_boxes` が公開され、doc に検証範囲、未知 type/version の扱い、`senc` などのトラック文脈依存 box の扱いが書かれている。
- `PrftBox` と `SsixBox` が `boxes` モジュールから公開され、decode / encode のテストがある。
- トップレベルの `ftyp` / `styp` / `sidx` / `ssix` / `prft` / `free` / `skip` / `uuid` / `moov` / `moof` / `mdat` と未知 box について、正常な入力は成功し、既知 box の壊れた構造はエラーになるテストがある。
- `moof` / `traf` の子 box の構造検証についてテストがある。
- 未知の box type と未知の FullBox version がエラーにならないことをテストで確認する。
- `Fmp4SegmentDemuxer` の既存の読み飛ばし、`styp()`、`Sample::data_offset` のテストが変更なく成功する。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
- `CHANGES.md` の `## develop` に `[ADD]` を追加する。

## 解決方法

- `src/box_validation.rs` を追加し、`boxes::validate_box()` と `boxes::validate_top_level_boxes()` を公開した。既知の box type は型付きデコーダで検証し、未知の box type と未対応の FullBox version は ISO/IEC 14496-12:2022 4.2.2 に従って読み飛ばす
- `moof` / `traf` の子 box は 1 個ずつ検証し、未知の FullBox version は読み飛ばし、子 box の size=0 は拒否する。再帰の深さには上限を設け、`senc` のように `tenc` の文脈が必要な box は対象外としてドキュメントに明記した。`Fmp4SegmentDemuxer` の既定動作は変更していない
- `PrftBox` と `SsixBox` / `SsixSubsegment` / `SsixRange` を追加し、decode / encode のテストと、トップレベル box 列・未知 type / version・入れ子の子 box の検証テストを追加した。`moof` / `traf` の子 box の検証、異常な入力でのエラー、再帰の深さ制限をテストで確認している
- `CHANGES.md` に `[ADD]` を追加し、`skills/shiguredo-mp4/SKILL.md` に検証 API と新しい box の説明を追加した
