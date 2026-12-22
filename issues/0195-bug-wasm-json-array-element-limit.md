# wasm の JSON 入力で配列要素数の上限を設定する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-wasm-json-array-element-limit
- Polished: {YYYY-MM-DD}

## 目的

wasm の JSON 入力で、文字列長とネストの上限だけに依存せず、配列要素数にも上限を設けて、入力長の数倍のオブジェクトを確保しないようにする。

## 現状

`wasm/src/json_limit.rs` の `check` は、文字列長 8 MiB とネスト深さ 128 だけを検査する。`wasm/src/sample_entry.rs` の `parse_unknown_boxes` の `unknownBoxes`、`wasm/src/cenc.rs` の `subsamples` と `compatibilityBrands`、`parse_pssh_boxes` の `psshBoxes`、`parse_pssh_box` の `kids`、`wasm/src/sample_entry/flac.rs` の `metadataBlocks`、`wasm/src/mux_options.rs` の `edit_list.entries`、`wasm/src/fmp4_segment_mux.rs` の `parse_json_samples` のトップレベル配列などに件数上限がない。`wasm/src/sample_entry/avc1.rs` の `sps` / `pps` / `spsExt` は件数検査が `Vec` の構築後にあり、上限超過でも先に要素分の `Vec` を確保する。

一時クレートで、`kind: "vp08"` のサンプルエントリーに 200,000 個の `unknownBoxes` を入れ、5,200,294 バイトの JSON を渡すと、wasm メモリが 1,245,184 バイトから 40,435,712 バイトに増加した。増分は入力 JSON の約 7.5 倍である。8 MiB の JSON では約 310,000 個、約 60 MB の試算になる。

issue 0123 は数値配列の要素数を文字列長の上限で間接的に制限し、要素数専用の上限は別途追加する方針としている。open / pending の issue に重複はない。

## 設計方針

- `wasm/src/json_limit.rs` に配列要素数を要素の構築前に検査するヘルパーを追加し、配列を `Vec` に変換する各パーサーに件数上限を設ける。上限値はパーサーごとの定数とし、フォーマット仕様から最大値が決まるものはそれに合わせ、決まらないものは 8 MiB の JSON 長と 1 要素の最小長から決める。
- 対象は `unknownBoxes`、`psshBoxes`、`kids`、`compatibleBrands`、`subsamples`、`metadataBlocks`、`edit_list.entries`、トップレベル `samples` の各配列とする。既存の `avc1` の `sps` / `pps` / `spsExt`、`hevc` の `naluArrays` / `units`、`tx3g` の `ftab` の件数上限も、要素を構築する前に判定するよう統一する。
- 数値のバイト列のように 1 要素のメモリ使用量が入力長にほぼ比例する配列は、既存の 8 MiB 長上限で抑えられるため、この issue では対象外とする。
- 上限超過時は `nojson::JsonParseError` を返し、配列要素を確保し続けない。上限値は定数として README に記載する。
- 文字列長 8 MiB かつ要素数上限内の正常な入力は従来どおり受理する。
- 200,000 個の `unknownBoxes` を含む入力を境界値として、受理・拒否とメモリ使用量をテストする。

## 完了条件

- `unknownBoxes`、`psshBoxes`、`kids`、`compatibleBrands`、`subsamples`、`metadataBlocks`、`edit_list.entries`、トップレベル `samples` の各配列パーサーが、定義した要素数を超える入力で `JsonParseError` を返す。
- 既存の `avc1` / `hevc` / `tx3g` の配列上限も、要素の構築前に判定される。
- 上限内の配列はこれまでどおりデコード・エンコードできる。
- 配列要素数による wasm メモリ増幅の回帰テストが追加される。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
- `wasm/scripts/build-wasm.sh node` と `node --test wasm/tests/wasm_api.test.mjs` が成功する。
