# `WebCodecsFmp4Muxer` が同一 `sample_entry` を毎サンプル JSON 化して 8 MiB 上限に達する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-webcodecs-fmp4-muxer-sample-entry-json
- Polished: 2026-12-22

## 目的

同じサンプルエントリーをサンプルごとに JSON へ繰り返し含めず、重複分だけが原因でセグメント生成が失敗しないようにする。Wasm の JSON 入力上限は 8 MiB のままとする。

## 現状

`js/src/webcodecs.js` の `WebCodecsFmp4Muxer.#addSample` は、すべてのサンプルに `sample_entry: sample.sampleEntry` を設定する。`#createMediaSegment` は `JSON.stringify(this.#samples)` で全サンプルを 1 つの JSON にし、wasm の `json_limit::check` が 8 MiB を上限としている。

JSON 長の再現には、映像のみ、`av01.0.01M.08`、640 × 360、明示した `description` が `[129, 0, 12, 0]` に 0 を 1,000,000 バイト続けた入力を使う。これはシリアライズの試験用で、再生可能な AV1 データを想定しない。`type: "delta"`、`duration: 1`、`timestamp` が 0 から 1 ずつ増える 1 バイトのチャンクを 5 個追加すると、各 `sample_entry` の JSON は 2,000,345 バイト、`samplesJson` は 10,002,396 バイトになる。`createMediaSegment()` は例外を投げ、`#samples` と `#chunks` が残るため再試行しても同じエラーになる。

コアの `Fmp4SegmentMuxer` は、`sample_entry` が省略されたサンプルについて、そのトラックで直前のサンプルエントリーを使う。JS 側はこの仕組みを使わず、同じサンプルエントリーを毎回送っている。open / pending の issue に重複はない。

## 設計方針

- 各トラックで最後に送った `sample_entry` を JS 側で保持し、そのトラックの最初のサンプルにだけ `sample_entry` を含める。`WebCodecsFmp4Muxer` の公開 API にはサンプルエントリーを差し替える経路がないため、変化検知は追加しない。
- トラックごとに、送信済みかどうかと、保留バッチに含めたかどうかを別々に管理する。両方とも偽なら追加に成功したサンプルに `sample_entry` を含め、それ以外はキーを省略する。`createMediaSegment()` / `createMediaSegmentWithSidx()` が成功したときだけ、今回 `sample_entry` を含めたトラックを送信済みにし、保留状態を解除する。失敗時はどちらの状態も更新せず、保留中のサンプルとチャンクを残す。
- コアは同じ値を再送しても既存のエントリーを使うため、出力 MP4 からは再送の有無を判別できない。保留バッチの組み立て、JSON 化と成功時の状態更新を公開 API に含めない内部モジュールに切り出し、本番で使う処理を直接テストする。`js/scripts/build.mjs` でそのモジュールも `dist` に配置する。ブラウザーテストは実際の WebCodecs と Wasm を使う。

## 完了条件

- `WebCodecsFmp4Muxer` が、同一トラックで変化しない `sample_entry` をサンプルごとに JSON へ含めない。
- 内部テストで、映像のみの初回、映像と音声が混在する次回、その次の両トラックのバッチを順に成功させる。実際に渡す JSON で、各トラックの初登場時の先頭 1 件にだけ `sample_entry` キーがあり、以降はないことを確認する。追加を拒否したチャンクでは状態を進めない。
- 上記の 5 件の `samplesJson` は現行の他のフィールドを変えなければ 2,000,952 バイトになり、`createMediaSegment()` が成功する。
- 生成失敗時は送信済みとせず、同じ JSON で再試行できる。例えば、映像 2 件の `duration` を各 2,147,483,648、表示時刻オフセットをなしとし、合計が `u32::MAX` を超えるため `createMediaSegmentWithSidx()` が失敗した後、追加し直さずに `createMediaSegment()` が成功することを確認する。
- `js/` で `pnpm build` 後に `pnpm test` と `pnpm typecheck` が成功する。

## 解決方法

- `js/src/webcodecs-pending.js` に内部モジュール `WebCodecsPendingBatch` を追加し、保留サンプル、チャンク、トラックごとの `sample_entry` の送信状態と保留状態、`composition_time_offset` の混在判定を集約した。`js/src/webcodecs.js` の `WebCodecsFmp4Muxer` は公開 API を変えずにこのモジュールを使い、セグメント生成に成功した場合だけ `commit()` する。
- 各トラックの最初のサンプルにだけ `sample_entry` をサンプル JSON に含め、2 件目以降はキーを省略する。生成失敗時は送信済みにせず、保留サンプルを保持したまま同じ入力で再試行できる。`duration` は四捨五入して 1 以上 `4294967295` 以下、`composition_time_offset` は `-2147483648` 以上 `4294967295` 以下の整数とし、同じトラックの同じメディアセグメントで負値と `2147483647` を超える値を混在させない。
- `js/tests/node/webcodecs-pending.test.ts`、`webcodecs-pending-state.test.ts`、`webcodecs-pending-offset.test.ts` で、実際の Wasm の `webCodecsSampleEntry` と `Fmp4SegmentMuxer` を使って複数バッチの JSON を確認し、5 件で 2,000,952 バイトになること、拒否チャンクや `sidx` 失敗後の状態と再試行、数値範囲と混在の境界を確認した。`js/tests/browser/webcodecs-large-description.test.ts`、`webcodecs-sidx.test.ts`、`webcodecs-multiple-batches.test.ts` で実際の WebCodecs と Wasm を使って 8 MiB 上限回避、`sidx` 成功、失敗再試行、拒否チャンク後の継続、`sample_entry` 固定を確認した。
- `js/scripts/build.mjs` で内部モジュールを `dist` に配置し、`js/tsconfig.json` の型検査対象と `js/src/webcodecs.d.ts` の数値範囲の説明、`CHANGES.md` の WebCodecs API 追加エントリを更新した。
