# `Fmp4SegmentDemuxer` の wasm API が全サンプルを一括 JSON 化する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-wasm-fmp4-segment-demuxer-json-output
- Polished: 2026-12-22

## 目的

wasm の `Fmp4SegmentDemuxer` が一括で返すサンプルの件数と出力 JSON のバイト数に上限を設ける。超過時は出力用の文字列を確保せず、次のセグメントの読み取りに影響を残さない。

## 現状

`wasm/src/fmp4_segment_demux.rs` の `handle_media_segment` と `handle_media_segment_with_file_offset` は、`fmt_sample_array(&samples)` の結果を 1 本の JSON 文字列で返す。`wasm/src/track.rs` の `fmt_sample_array` はサンプルごとに JSON オブジェクトを配列化し、サンプル数と出力長の上限はない。

コアの `Fmp4SegmentDemuxer` は issue 0140 で返すサンプル総数を `data.len()` 以下に制限しているが、1 MiB の入力で既定サイズ 0 の `CountOnly(1_048_576)` を展開できる。1 件平均 130 バイトと仮定すると、出力だけで 130 MiB になる。0180 の上限案では同じ入力はコアで拒否されるが、1 MiB で最大 262,144 件、同じ仮定で 32.5 MiB になる。`sample_entry` や `encryption_info` によって長さは変わるため、件数だけでは出力長を制限できない。

`src/demux_fmp4_segment.rs` の `handle_media_segment_inner` は成功時にトラックごとの sample description index、累積 DTS とセグメントの `styp` を更新する。その後の JSON 変換で単にエラーを返すと、受け取れなかったサンプルの `sample_entry` が次回省略されるなど、状態だけが進む。

open / pending の issue に重複はない。

## 設計方針

- `handleMediaSegment` と `handleMediaSegmentWithFileOffset` の 1 回の出力を 32,768 件、UTF-8 で 8 MiB までとする。入力 JSON と同じバイト数を予算とし、1 件 256 バイトを目安に件数を決める。ISO/IEC 14496-12:2022 の 8.8.8.2〜8.8.8.3 は `trun` の行が空でもよく、この上限は規格に適合する入力も拒否し得る wasm 独自の制限である。成功時の返却形式は変えず、ページングや逐次返却 API は追加しない。
- `fileOffset` がある場合は従来どおり先に検証する。`inner` の作業用コピーに対してコアの対応するメソッドを呼び、JSON 変換まで成功してから元の `inner` と入れ替える。コアのエラーを優先する。初期化情報の複製とコアでの `Vec<Sample>` の確保は残る。コアの展開量は 0180 で扱い、この issue では変更しない。
- `wasm/src/track.rs` の `fmt_sample_array` は件数超過時に整形せず失敗させる。件数内なら既存の `nojson::json` を `fmt::Write` の計数用出力先に書き、括弧、区切り、エスケープ後の文字を含め `str::len()` を `checked_add` で累積する。加算失敗または上限超過で中断し、収まった場合だけ計数した容量で `String` を確保して同じ内容を書き出す。両 API で件数超過は `sample count exceeds output limit`、長さ超過は `sample JSON exceeds output limit` の `JsError` とする。

## 完了条件

- Rust のテストで件数超過時は計数を開始せず、バイト数超過時は途中で中断し、いずれも出力文字列を作る 2 回目の整形に進まないことを確認する。空配列は `[]`、上限内は `sample_entry` の省略や暗号化情報を含め従来と同じ JSON になる。
- `wasm/tests/wasm_api.test.mjs` で両 API の各上限ちょうどの成功と 1 件または 1 バイト超過の例外を検査する。件数は `AVC1_ENTRY` を先頭だけに指定し、映像のみ、タイムスケール 90,000、長さ 3,000、キーフレーム、各 1 バイトで生成する。バイト数は字幕 1 件の `wvtt` の `config` に改行、引用符、日本語を含め、ASCII 文字で出力長を調整する。
- 先頭に `styp` のあるセグメントで各例外を起こし、直後の `styp()` と次の正常な `tfdt` なしのセグメントの `timestamp`、`sample_entry` を、失敗する呼び出しを省いた場合と比較する。字幕の再試行では同じ初期化情報でも上限内になるよう、`duration` を 1,000 から 1 に短くする。
- `wasm/tests/wasm_web.test.mjs` から件数ごとに別の Node プロセスを起動し、上記の 32,768 件と 32,769 件を別インスタンスで生成してから、web 版の `initSync` で読み取り用の wasm を初期化する。メディアセグメント処理前後の `memory.buffer.byteLength` の差と、成功時のみ出力の UTF-8 バイト数を記録する。差は線形メモリの増分であり、出力用の確保有無は Rust 側で判定する。
- `wasm/README.md`、両メソッドの doc と `CHANGES.md` の `## develop` の wasm API の項目に、上限と新たに例外になる条件、失敗時の状態不変を記載する。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
- `wasm/scripts/build-wasm.sh all` と `node --test wasm/tests/wasm_api.test.mjs wasm/tests/wasm_web.test.mjs` が成功する。

## 解決方法

- `wasm/src/track.rs` の `fmt_sample_array` は、1 回の出力を 32,768 件、UTF-8 のバイト数で 8 MiB (配列の括弧と区切り、JSON のエスケープ後を含む) までに制限するようにした。8 MiB は `wasm/src/json_limit.rs` の入力 JSON 上限と共有する。サンプル数超過は整形を始めず `sample count exceeds output limit`、出力長超過は計数の途中で中断して `sample JSON exceeds output limit` を返す。上限内では `fmt::Write` の計数用出力先へ `nojson` で書き、`str::len()` を `checked_add` で累積し、収まった場合だけ計数した容量で `String` を確保して同じ内容を書き出す。2 回目の整形は成功時のみ行う。
- `wasm/src/fmp4_segment_demux.rs` の `handleMediaSegment` と `handleMediaSegmentWithFileOffset` は、`fileOffset` を先に検証し、`self.inner` の作業用コピーでコアの処理と JSON 変換を完了してから元の `inner` と入れ替えるようにした。コアの解析エラーを出力上限より先に返し、JSON 変換で失敗した場合は元の内部状態を変更しない。これにより失敗後の `styp()` と、次の正常な `tfdt` なしセグメントの `timestamp`、`sample_entry` が失敗のなかった場合と同じになる。
- Rust の単体テストで、空配列 `[]`、UTF-8 長の上限ちょうどと 1 バイト超過、計数途中の中断、件数上限ちょうどと 1 件超過、2 回目の整形に進まないこと、`sample_entry` の省略と暗号化情報を含む従来と同じ JSON を確認した。wasm のテストで両 API の件数 32,768 件成功 / 32,769 件拒否、出力 8 MiB ちょうど成功 / 1 バイト超過拒否、`styp` 付きの失敗セグメント後の状態保持、`fileOffset` の先行検証、コアエラー優先を実際の Wasm で確認した。
- 出力 8 MiB の境界テストでは、wvtt の `config` に改行、引用符、日本語を含め、ASCII パディングで長さを調整した。`js/tests/browser/webcodecs-buffer-limit.test.ts` は、WebCodecs の入力 JSON 上限の検証を Node.js テストに委ね、ブラウザーの状態不変テストは入力 JSON が 8 MiB 未満で demux 出力がちょうど 8 MiB になる description に調整し、出力長も断言するようにした。
- `wasm/tests/wasm_web.test.mjs` から件数ごとに別の Node.js プロセスを起動し、Node.js 向け muxer の別インスタンスで 32,768 件と 32,769 件のセグメントを生成してから web 版を `initSync` し、`handleMediaSegment` 前後の `memory.buffer.byteLength` の差と成功時のみの UTF-8 出力バイト数を記録した。32,768 件は処理前 1,245,184、処理後 14,417,920、増分 13,172,736、成功、出力 4,387,541 バイト、32,769 件は処理前 1,245,184、処理後 18,219,008、増分 16,973,824、失敗 (`sample count exceeds output limit`)、出力なしだった。失敗時の増分はコアのサンプル展開を含むため合否判定には使わない。
- `wasm/README.md`、両メソッドの doc、`CHANGES.md` に上限、例外メッセージ、コアエラー優先、状態不変、muxer の入力 JSON が 8 MiB ちょうどでも demux 出力が 8 MiB を超え得ることを記載した。web テストは node と web 両ターゲットの生成が必要であることも README に記載した。
