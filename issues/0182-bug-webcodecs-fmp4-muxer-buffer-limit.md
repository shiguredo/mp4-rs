# `WebCodecsFmp4Muxer` の保留バッファとコピーがセグメントサイズの約 5 倍のメモリを使う

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-webcodecs-fmp4-muxer-buffer-limit
- Polished: {YYYY-MM-DD}

## 目的

`WebCodecsFmp4Muxer` の保留バッファを上限で制限し、セグメント生成時のコピー回数を減らして、wasm32 とブラウザのメモリ上限で停止しないようにする。

## 現状

`js/src/webcodecs.js` の `#chunks` と `#samples` には、累積バイト数とサンプル数の上限がない。`#chunks` は `createMediaSegment` が成功するまで全チャンクを保持する。

生成時は `concatChunks` が累積 N バイトの新しい `Uint8Array` を作り、wasm の `Fmp4SegmentMuxer.createMediaSegment(samplesJson, data)` へ渡す。wasm-bindgen が入力を wasm メモリへコピーし、`wasm/src/fmp4_segment_mux.rs` の `arrange_payload` が全ペイロードを `arranged_payload` にコピーし、`concat` がメタデータとペイロードの新しい `Vec` を作る。返却時の `Vec<u8>` も生成 JS で JS 側へコピーされる。

呼び出し中は、累積 N バイトに対して JS 側の元チャンクと `concatChunks` の 2N、wasm 側の入力コピー・`arranged_payload`・`concat` の出力の約 3N が重なり、最大で約 5N のメモリになる。64 MiB のセグメントでは約 320 MiB、256 MiB では約 1.25 GiB になる。wasm の線形メモリは縮小されないため、一度増えた高水位は後続の処理にも残る。

open / pending の issue に重複はない。

## 設計方針

- `WebCodecsFmp4Muxer` に保留サンプル数と累積バイト数の上限を設け、上限を超えた場合はコピーを始める前に `Error` を投げる。上限値は README と型定義に記載する。
- `concatChunks` のコピーと wasm 入力コピーを重ねないよう、チャンク配列を直接 wasm に渡すか、事前に 1 本のバッファへまとめる処理を 1 回にする。`arrange_payload` と `concat` は所有権の移動や事前容量計算でコピーを減らす。
- 上限超過と境界値、セグメント生成後のバッファ解放をテストする。

## 完了条件

- 保留サンプル数または累積バイト数が上限を超えた場合に、セグメント生成のコピーを始める前にエラーを返す。
- セグメント生成中の同時保持メモリが、累積 N バイトに対するコピー回数を減らして削減される。
- 上限値とメモリ使用量の計測結果が README とテストに反映される。
- `pnpm test` と TypeScript の型検査が成功する。
