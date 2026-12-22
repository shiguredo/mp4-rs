# `WebCodecsFmp4Muxer` が同一 `sample_entry` を毎サンプル JSON 化して 8 MiB 上限に達する

- Created: 2026-12-21
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-webcodecs-fmp4-muxer-sample-entry-json
- Polished: {YYYY-MM-DD}

## 目的

同じサンプルエントリーをサンプルごとに JSON へ繰り返し含めず、8 MiB の JSON 上限で正当なセグメント生成が失敗しないようにする。

## 現状

`js/src/webcodecs.js` の `WebCodecsFmp4Muxer.#addSample` は、すべてのサンプルに `sample_entry: sample.sampleEntry` を設定する。`#createMediaSegment` は `JSON.stringify(this.#samples)` で全サンプルを 1 つの JSON にし、wasm の `json_limit::check` が 8 MiB を上限としている。

AV1 の設定を 1,000,004 バイトにすると、各 `sample_entry` の JSON が 2,000,345 バイトになり、1 バイトのチャンクを 5 個追加しただけで `samplesJson` が 10,002,396 バイトになった。`createMediaSegment()` は例外を返し、`#samples` と `#chunks` が残るため再試行しても同じエラーになる。

コアの `Fmp4SegmentMuxer` は、`sample_entry` が省略されたサンプルについて、そのトラックで直前のサンプルエントリーを使う。JS 側はこの仕組みを使わず、同じサンプルエントリーを毎回送っている。open / pending の issue に重複はない。

## 設計方針

- 各トラックで最後に送った `sample_entry` を JS 側で保持し、そのトラックの最初のサンプルにだけ `sample_entry` を含める。`WebCodecsFmp4Muxer` の公開 API にはサンプルエントリーを差し替える経路がないため、変化検知は追加しない。
- トラックごとに、`sample_entry` を送信済みかという状態と、現在の保留バッチで `sample_entry` を含めたかという状態を別々に保持する。サンプル追加時は、送信済みでなく、かつ現在の保留バッチでまだ含めていない場合にだけ `sample_entry` を含める。セグメント生成が成功したら送信済みにし、保留バッチの包含状態を戻す。失敗時はどちらの状態も更新せず、保留中のサンプルと `sample_entry` を保持したままにして、再試行で `MissingSampleEntry` にならないようにする。セグメントを跨いでも、直前のセグメントで確定したサンプルエントリーを正しく引き継ぐ。
- 回帰テストとして、1 MB の AV1 設定と複数サンプルを追加し、8 MiB 未満の JSON でセグメントを生成できることを確認する。2 つ目のセグメントでは同じ `sample_entry` が再送されないことを確認する。

## 完了条件

- `WebCodecsFmp4Muxer` が、同一トラックで変化しない `sample_entry` をサンプルごとに JSON へ含めない。
- 同じ保留バッチに複数サンプルを追加しても、`sample_entry` は各トラックで 1 回だけ含まれる。
- 大きな AV1 設定を持つ複数サンプルで、8 MiB の JSON 上限に達せずに `createMediaSegment()` が成功する。
- 2 つ目以降のセグメントでは、同じ `sample_entry` が再送されない。
- `createMediaSegment()` が失敗した場合はサンプルエントリーの送信済み状態が更新されず、保留中のサンプルに `sample_entry` が残ったまま再試行できる。
- `pnpm test` と TypeScript の型検査が成功する。
