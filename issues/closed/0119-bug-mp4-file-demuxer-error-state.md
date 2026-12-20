# `Mp4FileDemuxer` のエラー状態が、一度エラーを返すと解除される

- Created: 2026-09-29
- Completed: 2026-12-20
- Branch: feature/fix-mp4-file-demuxer-error-state
- Polished: 2026-12-20

## 目的

不正な入力でエラー状態になった `Mp4FileDemuxer` を、そのエラーを 1 回返しただけでは通常状態に戻さない。エラー状態のあいだは `required_input` が `None` のままで、`handle_input` は入力を処理せず、`tracks`・`next_sample`・`prev_sample`・`seek` は呼び出すたびに同じエラーを返し続ける。`last_error` も同じエラーを保持する。

## 現状

`src/demux_mp4_file.rs` の `Mp4FileDemuxer`:

- `ensure_initialized` は `handle_input_error.take()` でエラーを取り出して返す。`tracks`・`next_sample`・`prev_sample`・`seek` のいずれかが 1 回エラーを返すと、`handle_input_error` は `None` に戻り、エラー状態が解除される。
- 解除後の `required_input` はフェーズの要求を返し、`None` ではない。次の `tracks` は、保存していたエラーではなく `InputRequired` を返す。ただし `handle_input_inner` が先にフェーズを `Initialized` まで進めていた場合は、`required_input` は `None` を返し、次の `tracks` は `Ok` を返す。
- `handle_input` は、`handle_input_error` が既に `Some` のとき、入力が要求を満たすかの検査をしない。`handle_input_inner` が成功しても古いエラーは残る。`handle_input_inner` が `InputRequired` 以外のエラーを返すと、`handle_input_error` を新しいエラーで上書きする。
- `required_input` は `handle_input_error` が `Some` のとき `None` を返す。ここまでは doc と一致する。

doc:

- `handle_input` の doc は、要求範囲を満たさない入力のあとエラー状態になり、そのあと `required_input` は常に `None` を返し、`tracks` と `next_sample` の次の呼び出しはエラーを返す、と書いている。ただし「次の呼び出し」であり、エラーが保持されて呼び出すたびに同じエラーを返すことや、エラー状態で入力を処理しないことは書いていない。また同じ段落の rustdoc リンクは `tracks` と `next_sample` の閉じバッククォートが無く、リンクになっていない。
- `last_error` の doc は「エラーは [`Self::tracks`] などの呼び出しで消費される」と書いており、エラーが保持される挙動と矛盾する。
- `required_input` の doc は「初期化済みの場合は `None` を返す」とだけ書いており、エラー状態では初期化前でも `None` を返すことが抜けている。

## 設計方針

- `ensure_initialized` は `handle_input_error` を `take` せず、保持しているエラーを clone して返す。`DemuxError` は `Clone` なので公開 API の変更は不要。これにより `ensure_initialized` を通る `tracks`・`next_sample`・`prev_sample`・`seek` のすべてが、エラー状態のあいだ呼び出すたびに同じエラーを返す
- エラーが残っているあいだ `handle_input` は先頭で return し、要求範囲の検査も `handle_input_inner` も呼ばない。フェーズを進めず、入力を捨て、保存済みエラーを新しいエラーで上書きしない
- `required_input` は、エラーが残っているあいだ `None` を返す今の条件を維持する
- 公開 doc を新しい挙動に合わせる
  - `last_error` の doc を、エラーは消費されず保持され、`tracks` などの呼び出しは同じエラーを返し続ける、という内容に直す
  - `handle_input` の doc のエラー状態の段落を書き直し、`required_input` は常に `None`、`tracks`・`next_sample`・`prev_sample`・`seek` は呼び出すたびに同じエラーを返し、`handle_input` は入力を処理せず保存済みエラーも上書きしない、と書く。リンクは [`Mp4FileDemuxer::required_input()`] と同じ正しい形式で書く
  - `required_input` の doc に、エラー状態では初期化前でも `None` を返すことを追記する
  - 0156 が扱う `handle_input` の doc の閉じバッククォートの抜けは、この段落の書き直しで正しい形式になる。0156 の他の項目はこの issue では扱わず、完了条件にもリンク修正単独の項目は置かない
- `CHANGES.md` の `## develop` に `[FIX]` を追記する。`Mp4FileDemuxer` のエラー状態が 1 回の呼び出しで解除されていたのを修正し、`required_input` は `None`、`tracks`・`next_sample`・`prev_sample`・`seek` は同じエラーを返し続け、`handle_input` は入力を処理しないことを記載する
- `Fmp4FileDemuxer` と `Mp4FileKindDetector` はこの issue の対象外とし、変更しない

## テスト方針

`DemuxError` は `PartialEq` を持たないため、テストでは `to_string()` の一致で同じエラーであることを確認し、比較のためだけに `PartialEq` を追加しない。

- `tests/test_demux_mp4_file.rs` を新設し、公開 API の契約を確認する
  - `tests/testdata/beep-aac-audio.mp4` の先頭 4 バイトなど、最初の `required_input` を満たさない入力を `handle_input` に渡すと、`required_input` が `None` になる
  - そのあと `tracks` を 2 回呼んでも両方とも同じ `DecodeError` になり、2 回目のあとも `required_input` が `None` で、`last_error` が最初のエラーを保持している
  - 同じエラー状態で `next_sample`・`prev_sample`・`seek` を呼んでも、それぞれ同じエラーになる
  - エラー状態で `tests/testdata/beep-aac-audio.mp4` の全体を `Input { position: 0, data: .. }` として `handle_input` に渡しても、`last_error` とその後の `tracks` 2 回が最初のエラーのままである
  - エラー状態で、範囲は満たすが `ftyp` 以外のボックスヘッダーになる入力（例: `size=8`、type=`free` の 8 バイトヘッダーに 24 バイトの `0` を足した 32 バイト。`BoxHeader::MAX_SIZE` が 32 バイトのため、これで最初の `required_input` の範囲を満たす）を `handle_input` に渡しても、`last_error` が最初のエラーのままである（新しいエラーで上書きされない）
- `src/demux_mp4_file.rs` の `#[cfg(test)] mod tests` に、フェーズが進まないことを確認する単体テストを追加する
  - エラー状態で全体の `handle_input` を呼んだ直後も、private な `phase` が `Phase::ReadFtypBoxHeader` のままであること（公開 API だけではフェーズの前進を観測できないため）
- 既存テストへの影響を確認する
  - `pbt/tests/prop_demux.rs` の `wrong_position_input_is_rejected` と `insufficient_initial_input_is_rejected` は `tracks` を 1 回だけ呼ぶため、`DecodeError` のまま成功する
  - `pbt/tests/prop_demux.rs` の無限ループ検出は、エラー時に `required_input` が `None` になってループを抜ける挙動のままで成功する
  - `tests/test_mux_mp4_file.rs` と `tests/test_boxes_moov_tree.rs` の正常系、wasm の `handleInput` 初回失敗テストは変更なしで成功する。wasm の `handleInput` はエラー後に同じ例外を返し続けるが、`wasm/README.md` の「エラーになったインスタンスは再利用できない」と整合し、既存テストは初回失敗のみを確認するため変更不要

## 完了条件

- 要求を満たさない `handle_input` のあと、`required_input` が `None` である
- そのあと `tracks` を 2 回呼んでも両方とも同じエラーになり、2 回目のあとでも `required_input` は `None` で、`last_error` が最初のエラーを保持している
- `tracks` が同じエラーを返すあいだ、`next_sample`・`prev_sample`・`seek` も同じエラーを返す
- エラーが残っている状態で、正しい範囲の `handle_input` を呼んでもフェーズは進まず、`last_error` とその後の `tracks` は最初のエラーを返す
- エラーが残っている状態で、範囲は満たすが `InputRequired` 以外のエラーになる `handle_input`（32 バイトの `ftyp` 以外のボックスヘッダー入力）を呼んでも、`last_error` は最初のエラーのままである（上書きされない）
- `last_error`・`handle_input`・`required_input` の doc が新しい挙動を記載している
- `src/demux_mp4_file.rs` の単体テストで、エラー状態の `handle_input` のあとも `phase` が `Phase::ReadFtypBoxHeader` のままである
- `CHANGES.md` の develop に `[FIX]` エントリがある
- 既存の PBT（`prop_demux` の `handle_input_validation_tests` を含む）と wasm テストが変更なしで成功する

## 解決方法

- `src/demux_mp4_file.rs`
  - `ensure_initialized` を `&self` にし、`handle_input_error` を `take` せず clone して返すようにした。これにより `tracks`・`next_sample`・`prev_sample`・`seek` がエラー状態のあいだ呼び出しごとに同じエラーを返す
  - `handle_input` は先頭で `handle_input_error.is_some()` なら return し、要求範囲の検査も `handle_input_inner` も呼ばないようにした。フェーズを進めず、入力を捨て、保存済みエラーを新しいエラーで上書きしない
  - `last_error` の doc をエラーが保持される内容に更新し、`required_input` の doc にエラー状態では初期化前でも `None` を返すことを追記した
  - `handle_input` の doc のエラー状態の段落を書き直し、`required_input` は常に `None`、`tracks`・`next_sample`・`prev_sample`・`seek` は同じエラーを返し、`handle_input` は入力を処理せず保存済みエラーも上書きしないことを記載した。rustdoc リンクも正しい形式にした
  - `#[cfg(test)] mod tests` に、エラー状態で全体の `handle_input` を呼んでも private な `phase` が `Phase::ReadFtypBoxHeader` のままであることを確認する単体テストを追加した
- `tests/test_demux_mp4_file.rs`
  - `error_state_persists_across_calls`: 要求を満たさない入力のあと `required_input` が `None` で、`tracks` を 2 回呼んでも同じエラーになり、`last_error` が最初のエラーを保持し、`next_sample`・`prev_sample`・`seek` も同じエラーを返すことを確認するテストを追加した
  - `error_state_ignores_handle_input`: エラー状態でファイル全体の入力を渡しても `last_error` とその後の `tracks` 2 回が最初のエラーのままであることを確認するテストを追加した
  - `error_state_does_not_overwrite_error_with_handle_input`: エラー状態で範囲を満たす `ftyp` 以外のボックスヘッダー入力（32 バイト）を渡しても `last_error` と `tracks` が最初のエラーのままであることを確認するテストを追加した
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、エラー状態のあいだ `required_input` は `None`、`tracks`・`next_sample`・`prev_sample`・`seek` は同じエラーを返し、`handle_input` は入力を処理しないことを記載した
