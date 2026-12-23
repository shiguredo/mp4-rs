# `SgpdBox` が空または短い `Unknown` エントリーを件数の上限なく展開する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-sgpd-empty-entry-allocation
- Polished: 2026-12-22

## 目的

`sgpd` 1 個で保持する `SgpdEntry::Unknown` の件数を制限し、空や短いエントリーが多い場合に、外側の `Vec<SgpdEntry>` の要素領域が入力に比例して増え続けるのを防ぐ。

## 現状

ISO/IEC 14496-12:2022 8.9.3.2〜8.9.3.3 では `entry_count` は 32 ビットで、version 1 の `default_length` が 0 なら各エントリーの前に 32 ビットの `description_length` があり、非 0 なら指定された固定長の本体だけが並ぶ。`src/boxes_cenc.rs` の `SgpdBox::decode` はそれぞれ件数と 4 バイトまたは固定長との積が残りに収まるか検査するが、件数自体に独自の上限はない。

`grouping_type` が `seig` 以外なら本体を `SgpdEntry::Unknown(Vec<u8>)` に保持する。x86_64 Linux、rustc 1.95.0 では `SgpdEntry` は 48 バイト。通常ヘッダーの version 1 で空の可変長エントリーが N 件なら入力は `24 + 4N` バイト、固定長 1 バイトなら `24 + N` バイトに対し、要素領域はどちらも `48N` バイトとなる。エントリー部分に対してそれぞれ 12 倍、48 倍であり、余剰容量や本体の確保は含めない。空の本体自体には確保がなく、共有バッファに替えるだけではこの問題は解消しない。これらは現行実装の受理例であり、任意のグループ種別で空の記述が規格に適合することを意味しない。

`validate_box` などの構造検証も対応版の `SgpdBox::decode` を呼ぶ。一方、`Fmp4SegmentDemuxer` が型付きで解釈するのは `seig` だけで、`Fmp4SegmentMuxer` が作る `sgpd` も `seig` である。issue 0172 の `seig` 解釈や既存の encode 時の一時領域削減とは別の問題である。

## 設計方針

- version 1 かつ `grouping_type != seig` に限り、固定長・可変長ともに `SgpdBox::MAX_UNKNOWN_ENTRIES` を 65,535 件とする。8.9.4 のフラグメント利用時の `stbl` 内の同一トラック・同一種別の定義数（65,536 未満）を目安とし、上記環境で要素分を約 3 MiB に抑える。これは `traf` 内を含めて適用する本ライブラリの制限であり、規格がすべての `sgpd` に課す上限ではない。従来読めた入力も超過時は拒否する。
- decode は `entry_count` を読んだ直後、残量計算とエントリーの展開より前に超過を `InvalidData` とする。上限内は既存の長さ・末尾検査と `Vec::new()` からの追加を維持する。encode も version と `default_length` の組を検査した後、`entry_sizes` の確保前に同じ上限を検査し、超過を `InvalidInput` とする。
- 公開型は変えず、`seig` の version 0 / 1 と未対応形式の扱いは維持する。`SgpdBox` の doc と `skills/shiguredo-mp4/SKILL.md` に対象と制限を明記し、`CHANGES.md` の `## develop` に `[FIX]` で受理範囲の変更と公開定数を記載する。

## 完了条件

- `tests/test_boxes_cenc.rs` で空の可変長と固定長 1 バイトの `Unknown` が各 0 件、65,535 件なら往復し、65,536 件なら本体が揃っていても decode は `InvalidData`、encode は `InvalidInput` になる。件数欄で終わる超過入力でも切り詰めより先に件数超過を報告する。`tests/test_boxes.rs` で `validate_box` からも超過を検出する。
- 上限時の要素分は上記環境で `65,535 × 48` = 3,145,680 バイト。`entries.capacity()` と要素サイズの積も別途記録する。容量と件数の一致や、上限内の 1 件当たりのサイズ削減は要求しない。
- 可変長で空と非空が混在する場合の順序・内容を保持する。上限内の切り詰め、末尾の余分なデータ、固定長不一致のエラーと、`seig` の既知バイト列・`pbt/tests/prop_boxes_cenc.rs` の往復試験を維持する。`seig` には上記件数制限を適用しないことを確認し、上記の doc・利用者向けスキル・変更履歴を更新する。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/boxes_cenc.rs` に公開定数 `SgpdBox::MAX_UNKNOWN_ENTRIES = 65_535` を追加した。version 1 かつ `grouping_type` が `seig` 以外の `SgpdBox` について、固定長・可変長のどちらでも全エントリーの合計を上限とする。`seig` の version 0 / 1 には適用しない。doc に、ISO/IEC 14496-12:2022 8.9.4 のフラグメント利用時の `stbl` 内の同一トラック・同一種別の定義数 (65,536 未満) を目安にした本ライブラリ独自の制限であり、規格がすべての `sgpd` に課す上限ではないこと、`traf` 内にも適用し従来読めていた入力も拒否することを記載した。
- `SgpdBox::decode` は `entry_count` を読んだ直後、残量計算とエントリー展開より前に上記条件で上限を検査し、超過時は実際の件数と上限値を含む `ErrorKind::InvalidData` を返すようにした。件数欄の直後で終わる切り詰め入力でも件数超過を先に報告する。上限内の長さ・末尾・固定長不一致の検査と `Vec::new()` からの追加は維持している。
- `SgpdBox::encode` は version と `default_length` の組を検査した直後、`entry_sizes` の確保とエントリー型検査・長さ計算より前に同じ上限を検査し、超過時は `ErrorKind::InvalidInput` を返す。既存の version 不整合、variant 不一致、`default_length` 不一致、`seig` のエラーは維持している。
- `SgpdEntry::Unknown` の書き出しでバッファ残量を検査せず `copy_from_slice` していた既存の不具合を修正し、`bytes.as_slice().encode(&mut buf[offset..])?` で `InsufficientBuffer` を返して `encode_to_vec()` が拡張できるようにした。`Unknown` の本体がバッファの残りを超えると panic することがあったため、これを修正した旨も `CHANGES.md` に記載した。
- `tests/test_boxes_cenc.rs` で、空の可変長 (`default_length = 0`) と固定長 1 バイトの `Unknown` が 0 件・65,535 件で往復すること、65,536 件は本体が揃っていても decode が `InvalidData` / encode が `InvalidInput` になること、件数欄直後・1 件分・固定長 1 バイトのみの切り詰めで件数超過が先に報告されること、encode が version / `default_length` 組検査の後に件数上限を検査することを確認した。上限時の要素領域は 65,535 × 48 = 3,145,680 バイト、容量は 65,536 要素 × 48 = 3,145,728 バイトを記録した。可変長で空と非空を混在させた順序・内容、256 バイトを超える可変長の往復と `InsufficientBuffer`、`seig` の version 0 / 1 (固定長・可変長) に 65,536 件の上限が適用されないこと、上限内の切り詰め・末尾余分データ・固定長不一致の既存エラーを確認した。
- `tests/test_boxes.rs` で `boxes::validate_box()` も version 1 の `seig` 以外の超過 `sgpd` を `InvalidData` として検出し、上限内は受理することを確認した。`skills/shiguredo-mp4/SKILL.md` と `CHANGES.md` の `## develop` にある `[FIX]` に、制限の対象・上限値・公開定数・`validate_box()`・`Unknown` 書き出しの修正を記載した。
