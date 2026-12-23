# wasm の JSON 入力で配列要素数の上限を設定する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-wasm-json-array-element-limit
- Polished: 2026-12-22

## 目的

wasm の JSON 入力で、文字列長とネストの上限に収まる配列でも、件数が上限を超えた場合はその配列を Rust の型付き `Vec` に展開する前に拒否する。

## 現状

`wasm/src/json_limit.rs` の `check` は、文字列長 8 MiB とネスト深さ 128 だけを検査する。`wasm/src/sample_entry.rs` の `unknownBoxes`、`wasm/src/cenc.rs` の `subsamples` / `compatibleBrands` / `psshBoxes` / `kids`、`wasm/src/sample_entry/flac.rs` の `metadataBlocks`、`wasm/src/mux_options.rs` の `edit_list.entries`、`wasm/src/fmp4_segment_mux.rs` の `parse_json_samples` のトップレベル配列に件数上限がない。`wasm/src/sample_entry/avc1.rs` の `sps` / `pps` / `spsExt` は `try_into()` で `Vec` を構築した後に件数を検査する。

`Mp4FileMuxer(0)` に映像のキーフレーム 1 件（`timescale` 90,000、`duration` 3,000、`data_offset` は `initialBoxes().length` の 116、`data_size` 1）を渡した。`wasm/tests/wasm_api.test.mjs` の `VP08_ENTRY` に `unknownBoxes` として `{"type":"test","data":[]}` を N 件追加すると、空白なしの JSON は `309 + 26N` バイト（N > 0）。8 MiB だけでは 322,626 件まで入る。

Node.js 26.13.1、Rust 1.95、`release-wasm`、wasm-bindgen 0.2.130 の web 版（`wasm-opt` なし）で、200,000 件、5,200,309 バイトの入力を受理した。`appendSample` 前後で線形メモリは 1,245,184 バイトから 40,435,712 バイトに増加したが、フィールド名を同じ長さの未使用の `ignoredBoxes` に替えても増分は同じ 39,190,528 バイトだった。`nojson` 0.3.16 の `RawJson::parse` は型変換より前に JSON 全体の値の索引を作る。増分は `Vec<UnknownBox>` 単体の使用量ではなく、件数検査で索引の確保は防げない。

issue 0123 は数値配列の要素数を文字列長の上限で間接的に制限し、要素数専用の上限は別途追加する方針としている。open / pending の issue に重複はない。

## 設計方針

- `wasm/src/json_limit.rs` に件数の定数と検査ヘルパーを追加する。従来の UTF-8 長・深さの検査と `RawJson::parse` の後、対象配列ごとに `to_array()?.take(limit + 1).count()` で直下の件数を検査する。上限内の場合だけ再走査して要素を変換する。同名の配列を合算せず、バイト列の各数値には新しい件数制限を設けない。省略・`null`・空配列の扱いは変えない。
- `createMediaSegment` / `createMediaSegmentWithSidx` のトップレベルの `samples` は全トラック合計 32,768 件まで。0182 / 0184 と同じく 8 MiB を 1 件 256 バイトで割った実装上の予算とする。
- `subsamples` は `senc` version 0 の `subsample_count` が 16 ビットなので 65,535 件まで（ISO/IEC 23001-7:2023 7.2.2）。`unknownBoxes`、`psshBoxes`、各 `kids`、`styp.compatibleBrands`、`metadataBlocks`、各トラックの `edit_list.entries` にも同じ 16 ビット分の件数を実装上の上限として採用する。後者は規格上の件数制限ではない。`pssh` version 1 の `KID_count` と `elst` の `entry_count` は 32 ビットで、`compatible_brands` はボックス末尾まで続く（同 8.1.2、ISO/IEC 14496-12:2022 8.6.6.2、4.3.2、8.16.2.2）。
- `avc1` の `sps` は 31 件、`pps` / `spsExt` は各 255 件の既存検査をそれぞれの `try_into()` より前に移す。`hevc.rs` の `naluArrays` は 255 件、各 `units` は 65,535 件、`tx3g.rs` の `ftab` は 65,535 件で既に構築前に検査しているため維持する。AVC / HEVC の幅は ISO/IEC 14496-15:2022 5.3.2.1.2、8.3.2.1.2 による。HEVC の全配列合計は 0188 で扱う。
- 超過時は対象と上限が分かる `nojson::JsonParseError` を返す。`parse_edit_list` は既存の `map_err(js_error)` で `JsError` に変換し、他のパーサーも従来の公開 API 境界で例外にする。

## 完了条件

- 各対象配列で上限ちょうどなら件数検査を通り、1 件超過ならその配列の要素を 1 件も変換せずに拒否する。先頭要素だけ型が不正な構文上有効な JSON で、上限内は要素のエラー、超過時は件数のエラーになることを確認する。`edit_list.entries` の例外は `withOptions` から検査する。`saiz` のサイズなど後段の制約は緩和しない。
- `wasm/tests/wasm_api.test.mjs` で、上記の `unknownBoxes` が 65,535 件なら受理し、65,536 件と 200,000 件なら例外になる。拒否後も `version()` と同じ muxer での正常な `appendSample` が成功する。両セグメント生成 API でも `samples` の境界を検査し、上限内の正常な入力で従来の結果を保つ。
- `wasm/tests/wasm_web.test.mjs` では条件ごとに異なるクエリを付けて web 版を動的に import し、`initSync` で新しいインスタンスを初期化する。上記 3 通りの件数で `appendSample` 前後の `memory.buffer.byteLength` の差を `ignoredBoxes` の対照とともに記録する。変更前後を同じビルド条件で比較し、増分の減少や固定値を合否条件にしない。
- `wasm/README.md` の上限表と `CHANGES.md` の `## develop` の wasm API の項目に、対象と上限、8 MiB 以内でも従来受理した入力が例外になり得ることを記載する。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
- `wasm/scripts/build-wasm.sh all` と `node --test wasm/tests/wasm_api.test.mjs wasm/tests/wasm_web.test.mjs` が成功する。

## 解決方法

- `wasm/src/json_limit.rs` に上限値 (`MAX_ARRAY_ELEMENTS = 65_535`、`MAX_SAMPLE_COUNT = 32_768`、`MAX_AVC_SPS_COUNT = 31`、`MAX_AVC_PPS_COUNT = 255`、`MAX_AVC_SPS_EXT_COUNT = 255`) と `check_array_count(value, limit, name)` を追加した。`RawJson::parse` の後、対象配列を `to_array()?.take(limit.saturating_add(1)).count()` で直下の件数だけ検査し、超過時は対象と上限を含む `nojson::JsonParseError` (`{name} must contain at most {limit} entries`) を返す。上限内の場合だけ再走査して要素を変換し、省略・`null`・空配列の扱い、同名配列の非合算、バイト列の数値制限は変えていない。
- 件数検査を `wasm/src/sample_entry.rs` の `unknownBoxes`、`wasm/src/cenc.rs` の `subsamples` / `compatibleBrands` / `psshBoxes` / 各 `kids`、`wasm/src/sample_entry/flac.rs` の `metadataBlocks`、`wasm/src/mux_options.rs` の `edit_list.entries` に 65,535 件で追加し、`wasm/src/fmp4_segment_mux.rs` の `createMediaSegment` / `createMediaSegmentWithSidx` に渡す JSON 配列に全トラック合計 32,768 件で追加した。`avc1` の `sps` 31 件、`pps` / `spsExt` 各 255 件は `try_into()` の前に検査するように移動した。`hevc` の `naluArrays` 255 件・各 `units` 65,535 件と `tx3g` の `ftab` 65,535 件の既存検査は維持している。`MAX_SAMPLE_COUNT` は `wasm/src/track.rs` と共有し、出力側の上限と一致させた。
- `wasm/src` の各パーサーに単体テストを追加し、各対象配列で上限ちょうどを受理し、1 件超過を要素変換前に拒否すること、先頭要素の型エラーより件数エラーが優先されること、上限内では要素のエラーになること、省略・`null`・空配列と `saiz` のサイズや `subsample` の値範囲などの後段制約を維持することを確認した。65,536 要素の JSON を構築するテストは Miri では実行しない理由をコメントに残している。`edit_list.entries` は JS の `withOptions` から検査した。
- `wasm/tests/wasm_json_limit_tests.mjs` を `wasm/tests/wasm_api.test.mjs` から読み込み、`unknownBoxes` が 65,535 件なら受理されて `finalize()` まで成功し、65,536 件と 200,000 件なら例外になること、拒否後も `version()` と同じ muxer での正常な `appendSample()` と `finalize()` が成功することを確認した。`createMediaSegment` / `createMediaSegmentWithSidx` の両方で 32,768 件受理・32,769 件拒否と拒否後の正常入力を確認し、`sidx` 付き出力が `sidx` なしと同じ `moof` / `mdat` を持つことも確認した。`withOptions` では `edit_list.entries` が 65,535 件で受理、65,536 件で拒否、先頭要素の型エラーより件数エラーが優先されることを確認した。既存の demux 出力上限テストは、入力 `samples` の上限追加で 32,769 件のセグメントを生成できなくなったため、件数だけの有効な `trun` を持つセグメントを組み立てる `buildCountOnlyVideoSegment` を追加して検証を維持した。
- `wasm/tests/wasm_web_json_limit_tests.mjs` を `wasm/tests/wasm_web.test.mjs` から読み込み、条件ごとに異なるクエリで web 版を動的 import し、`initSync` で初期化した新しいインスタンスで、`unknownBoxes` と `ignoredBoxes` の 65,535 / 65,536 / 200,000 件について `appendSample` 前後の `memory.buffer.byteLength` の差を記録した。差は 65,535 / 65,536 件で 18,874,368 バイト、200,000 件で 39,190,528 バイトで、メモリ増分の減少や固定値は合否条件にしていない。
- `wasm/README.md` の上限表、`CHANGES.md` の `## develop` の wasm API の項目、`skills/shiguredo-mp4/SKILL.md` に、対象配列と上限、8 MiB 以内でも上限超過の入力は例外になることを記載した。
