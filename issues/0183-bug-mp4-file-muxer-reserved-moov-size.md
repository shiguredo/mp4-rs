# `Mp4FileMuxer` が `moov` の予約領域を初期化と確定時に何度もコピーする

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-mp4-file-muxer-reserved-moov-size
- Polished: 2026-12-22

## 目的

wasm の `Mp4FileMuxer` の予約上限 512 MiB と `initialBoxes(): Uint8Array` を維持し、予約領域の一時コピーと確定時の書き戻しを減らす。空きメモリの少ない環境でも必ず成功するという保証ではない。

## 現状

`wasm/src/mux_options.rs` の `MAX_RESERVED_MOOV_BOX_SIZE` は 512 MiB である。`wasm/src/mux.rs` の `Mp4FileMuxer::new` と `with_options` はこの値をそのまま受け取る。コアの `src/mux_mp4_file.rs` の `build_initial_boxes` は予約領域全体を `Vec<u8>` の free box として確保し、`build_head_boxes_bytes` は finalize 時に先頭領域を再構築する。`initial_boxes_bytes` は finalize 後も保持される。

wasm 側の `initialBoxes()` は `initial_boxes_bytes().to_vec()` を返し、`finalize()` は `offset_and_bytes_pairs()` の各値を `to_vec()` して `outputs` に保持する。

予約を N バイトとすると、通常サイズの `free` では初期出力は `ftyp` 28 + `free` (8 + 64 + N) + `mdat` ヘッダー 16 = N + 116 バイトになる。64 MiB の予約で `initialBoxes()` は 67,108,980 バイトを返した。下記の 1 サンプルの条件で `memory.buffer.byteLength` は初期化直後 1,179,648、構築後 337,444,864、確定後 404,619,264 バイト（予約量の約 6 倍）だった（`release-wasm`、wasm-bindgen 0.2.130、`wasm-opt` なし）。これは解放済みの領域も含み得る線形メモリのサイズであり、JS が保持する返却配列は含まない。

open / pending の issue に重複はない。

## 設計方針

- `build_initial_boxes` はヘッダーを含む全長を検査し、一度に容量を確保して `free` ヘッダーとゼロ埋めを出力先へ直接書く。ペイロードとエンコード結果の一時 `Vec` をなくす。`initial_boxes_bytes()` は確定後も同じ初期値を返すため保持し、`initialBoxes()` の返却用に 1 本のコピーを許容する。
- `build_head_boxes_bytes` は初期出力への上書きに必要な `ftyp`、先頭に置ける場合の `moov`、残余があればその全長を表す `free` ヘッダーまでを返す。`free` の残りは初期出力をそのまま使い、`build_free_box_bytes` で再生成しない。ISO/IEC 14496-12:2022 の 4.2.2、8.1.2 に従い、ヘッダー込みのサイズと 32 / 64 ビットの表現を維持する。先頭に `moov` を置いた残りが 1〜7 バイトなら従来どおり末尾に置く。
- `offset_and_bytes_pairs()` と `nextOutput()` の先頭の書き戻し長は短くなり得る。初期出力に対する各オフセットへの上書きであることを API コメントと `wasm/README.md` に明示する。`mdat` 位置、サンプル位置、末尾 `moov` の位置、出力順序は変えない。これにより `outputs` へのコピーも未使用の予約領域を含まなくなる。

## 完了条件

- `wasm/tests/wasm_web.test.mjs` から予約量ごとに別の Node.js プロセスで web 版を `initSync` し、`memory.buffer.byteLength` を構築前、構築後、`initialBoxes()` 後、`finalize()` 後、全 `takeData()` 後に記録する。`wasm_api.test.mjs` の `AVC1_ENTRY` と同じ設定で、初期出力の直後に 1 バイトの同期サンプルを 1 件追加する（タイムスケール 90,000、長さ 3,000）。N = 64 MiB と 512 MiB で構築前からの増分を各時点で 2N + 16 MiB 以下とする（初期出力と返却用の 2 本、固定費やアロケーター用の余裕）。512 MiB は十分なメモリのある環境で `MP4_TEST_LARGE_RESERVATION=1` を指定して実行し、結果を記録する。
- コンストラクターと `withOptions` で 0、上限ちょうど（大容量試験）、上限 + 1 バイトの受理・拒否を確認する。上限超過はコア構築前に例外にする。
- Rust と wasm で、先頭に `moov` を置くと残りが 0、1〜7、8 バイト、十分な余裕がある場合と予約なしを検証する。確定後も初期出力は変わらず、先頭の書き戻しに `free` ペイロードを含めず、初期出力に上書きしたファイルの faststart 判定・ブランド・ボックス位置・サンプルの読み戻しが従来どおりになる。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。
- `wasm/scripts/build-wasm.sh all` と `node --test wasm/tests/wasm_api.test.mjs wasm/tests/wasm_web.test.mjs` が成功する。

## 解決方法

- `src/mux_mp4_file.rs` の `build_initial_boxes` は、ヘッダーを含む初期出力の全長を `checked_add` で検査し、`ftyp`、共有 `free` ボックスのヘッダー、ゼロ埋めした予約ペイロード、`mdat` ヘッダーを一度の `try_reserve_exact` で確保した出力へ直接書き込むようにした。予約領域のペイロード用の一時 `Vec` と `free` ボックス全体のエンコード結果を作らない。長さの計算がオーバーフローする場合や容量確保に失敗した場合は `MuxError::Overflow` を返し、初期出力の内容は確定後も変更しない。
- 確定時の `build_head_boxes_bytes` は、`ftyp`、先頭に置ける場合の `moov`、残余がある場合の `free` ヘッダーだけを `build_head_writeback_bytes` で組み立てて返す。`free` のペイロードは再生成せず、初期出力の残り領域をそのまま使う。残余が 1〜7 バイトなら従来どおり `moov` を末尾に置く。`free` ヘッダーは全長が 32 ビットに収まるかどうかで 32 / 64 ビットの表現を切り替える。
- `FinalizedBoxes::offset_and_bytes_pairs()` と wasm の `nextOutput()` が返す先頭の書き戻しは、初期出力より短くなることがある。オフセットは出力ファイル内の書き込み位置であり、オフセット 0 は初期出力の先頭への上書き、末尾に置く `moov` はサンプルデータの後ろへの書き込みであることを core と wasm の API ドキュメント、`wasm/README.md` に明記した。`initialBoxes()` は返却用に初期出力を 1 回コピーし、確定後も同じ内容を返すが、確定後に先頭へ書き戻すと確定結果を上書きするため初期化時のみ使う。
- wasm の `Mp4FileMuxer` は 512 MiB の予約上限を維持し、`constructor` と `withOptions` で上限超過をコア構築前に拒否する。上限ちょうどは大容量試験で受理を確認した。`new` / `with_options` / `finalize` と README に、予約領域の初期化や先頭の書き戻しのメモリ確保に失敗した場合は例外になることを記載した。
- Rust の単体テストで、初期出力のレイアウトとゼロ埋め、予約サイズ最大値付近の長さ計算オーバーフローと容量確保失敗、先頭の `moov` 残余 0 / 1〜7 / 8 / 4096 バイトと予約なしの配置、32 / 64 ビットの `free` ヘッダー、初期出力に確定結果を上書きしたファイルの faststart 判定・ブランド・ボックス位置・サンプルの読み戻しを確認した。wasm のテストで、予約 0 と上限 + 1 の事前拒否、残余境界ごとの書き戻しと再構築・demux、確定後の `initialBoxes()` 不変性、出力順、64 MiB のメモリ計測を確認した。
- 大容量試験を `MP4_TEST_LARGE_RESERVATION=1` で実行し、64 MiB は構築前 1,179,648、構築後 68,419,584、`initialBoxes()` 後 135,593,984、`finalize()` 後 135,593,984、全 `takeData()` 後 135,593,984 バイト、512 MiB は構築前 1,179,648、構築後 538,181,632、`initialBoxes()` 後 1,075,118,080、`finalize()` 後 1,075,118,080、全 `takeData()` 後 1,075,118,080 バイトで、いずれも構築前からの増分が 2N + 16 MiB 以下だった。構築後は N + 16 MiB 以下であることも確認した。
- `CHANGES.md` と `wasm/README.md` に新しい書き戻しの契約、エラー条件、大容量試験の実行方法を追記した。
