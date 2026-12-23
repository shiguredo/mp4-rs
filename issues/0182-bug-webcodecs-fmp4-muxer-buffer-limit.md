# `WebCodecsFmp4Muxer` の保留量に上限がなく、セグメント生成時にペイロード全体を多重にコピーする

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-webcodecs-fmp4-muxer-buffer-limit
- Polished: 2026-12-22
- Deps-Closed: 0181

## 目的

`WebCodecsFmp4Muxer` が 1 セグメント分として保留するデータ量をチャンク追加時に制限し、生成時に JS と Wasm でそれぞれ 1 回ずつペイロード全体のコピーを減らす。プロセス全体のメモリ上限を保証するものではない。

## 現状

`js/src/webcodecs-pending.js` の `WebCodecsPendingBatch` が持つ `#chunks` と `#samples` には、累積バイト数とサンプル数の上限がない。`#chunks` は `createMediaSegment()` / `createMediaSegmentWithSidx()` が成功するまで全チャンクを保持する。

生成時は `WebCodecsPendingBatch.buildSegmentInputs()` が累積 N バイトの新しい `Uint8Array` を作り、`WebCodecsFmp4Muxer` から Wasm の `createMediaSegment` / `createMediaSegmentWithSidx` へ渡す。wasm-bindgen が入力を Wasm メモリへコピーし、`wasm/src/fmp4_segment_mux.rs` の `arrange_payload` が全ペイロードを `arranged_payload` にコピーし、`concat` がメタデータの `Vec` にペイロードをコピーして追記する。返却時に生成 JS が出力を `slice()` でコピーする。

`concat` 時点に着目すると、JS の保留分と連結分が 2N、Wasm の入力・並べ替え分・出力が 3N で、ペイロードの論理長の合計は 5N になる。N が 64 MiB なら 320 MiB、256 MiB なら 1.25 GiB に相当する。これは最大使用量でも RSS でもない。メタデータ、`Vec` の余剰容量や再確保、返却時のコピー、GC の影響を含まず、Wasm の線形メモリは解放後も縮小しない。

0181 は `sample_entry` の JSON の重複を取り除く。0185 の `sample_data` / `key_chunk` と 0195 の `samples` の制限は Wasm 側であり、JS での保留を制限しない。

## 設計方針

- 映像と音声の合計を 32,768 件、ペイロードを 32 MiB までとする案を採る。1 件あたり 256 バイトで 8 MiB の JSON、生成時のペイロード 3 本で 96 MiB を目安にしたライブラリ独自の予算で、ISO/IEC 14496-12:2022 の 8.1.1 の `mdat` や 8.16.3.2 の `sidx.referenced_size` の制約ではない。0185 / 0195 で対応する上限がこれより小さくなる場合は JS 側もその値以下に合わせる。
- `#addChunk` で解放済み・トラック未設定を検査後、`resolveSampleEntry` より前に、件数が上限に達しているか `chunk.byteLength` が残量を超える場合は `Error` を投げる。AV1 の初回キーチャンクを含め、この拒否ではコピーしない。件数だけでは JSON 長を保証できないため、`WebCodecsPendingBatch` の保留処理で各サンプルの JSON の UTF-8 長を加算し、括弧と区切りを含め 8 MiB を超える追加も確定前に拒否する。こちらは設定の解決後に判定する。
- `WebCodecsPendingBatch` の `#chunks` と `buildSegmentInputs()` の連結処理の代わりに、必要時のみ容量を倍増する単一の `Uint8Array` に追加する。初回は必要長、以降は必要長と倍増値の大きい方をバイト上限で打ち切る。通常は `copyTo` で追加先に直接書き、設定取得でコピー済みの AV1 はそのデータを使う。生成時は使用範囲の `subarray` を渡す。拡張時のコピーと wasm-bindgen の入出力コピーは残る。
- Wasm の公開シグネチャは変えない。`arrange_payload` は入力長の過不足とオーバーフローをコア呼び出し前に検査し、トラック初出順・同一トラック内の追加順で `Sample` と入力の範囲を返す。`data_offset` は並べ替え後の累積長とする。両生成経路でコアが返すメタデータの `Vec` に N バイト分を予約し、入力の各範囲から直接追記する。中間の `arranged_payload` を作らない。

## 完了条件

- 各上限ちょうどを受理し、1 件または 1 バイト超過を拒否する。映像と音声を混ぜた場合も、拒否時は保留内容、設定、時刻原点、次の DTS を変えず、直前までの分を生成できる。生成失敗時は保留分を再試行でき、成功時と `free()` 時に保留バッファへの参照と各カウンターをリセットする。
- 0181 の内部テストで生成用の入力が保留バッファを共有することを、Rust のテストで入力範囲と出力順を検査する。通常版と `sidx` 付きで映像・音声を交互に追加し、生成物から各サンプルのデータと時刻を読み戻せる。
- 新しい Wasm インスタンスごとに、映像のみで 32 MiB を 1 件と 1 MiB × 32 件にした場合の生成前後の `memory.buffer.byteLength` の差を同じビルド条件で変更前後に測り、削減を確認する。`js/README.md` に条件と結果、`js/src/webcodecs.d.ts` と同 README に上限・エラー・分割方法を記載する。テストでは環境依存の増分を固定値にしない。
- `cargo test -p wasm --lib`、`wasm/scripts/build-wasm.sh all` 後の `node --test wasm/tests/wasm_api.test.mjs`、`js/` での `pnpm build`、`pnpm test` と `pnpm typecheck` が成功する。
