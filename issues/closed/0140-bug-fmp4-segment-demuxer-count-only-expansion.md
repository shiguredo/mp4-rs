# `Fmp4SegmentDemuxer` が件数だけの `trun` から入力のバイト数を超える数のサンプルを展開する

- Created: 2026-11-24
- Completed: 2026-12-20
- Branch: feature/fix-fmp4-segment-demuxer-count-only-expansion
- Polished: 2026-12-20
- Deps-Closed: 0126, 0176

## 目的

`Fmp4SegmentDemuxer` が 1 回の呼び出しで返すサンプルの数を、渡された入力のバイト数以下に制限する。これにより、細工した小さなメディアセグメントを渡されても、入力の大きさに見合わないメモリと CPU を消費しないようにする。

shiguredo-rust の規約は、入力バイナリのデコードで、サイズやカウントを示す値によってメモリ消費が膨らむことを避け、「メモリ消費量のオーダーは実際の入力データのサイズから大きく乖離することはない」状態を保つよう求めている。

## 現状

### 件数だけの `trun` とその展開

`src/boxes_fmp4.rs` の `TrunBox::decode` は、次の `trun` を `TrunSamples::CountOnly(sample_count)` として返し、サンプル行を実体化しない。

- サンプルごとのフィールドのフラグが 1 つも立っていない `trun`
- `sample_count` が 0 の `trun`

このときの件数の上限は `MAX_SAMPLES_WITHOUT_DATA`（16,777,216）である。この定数のコメントは、上限が `trun` 1 つあたりのものであり、デマルチプレクサーが出力するサンプル全体に対する資源の制限ではないと明記している。件数だけの `trun` は、通常ヘッダー（8 バイト）、FullBox ヘッダー（4 バイト）、`sample_count`（4 バイト）の 16 バイトで書ける。

`src/demux_fmp4_segment.rs` の `Fmp4SegmentDemuxer::handle_media_segment_inner` は、対応トラックの `traf` の各 `trun` を `trun_sample_rows` で 1 行ずつ処理する。

- `trun_sample_rows` は、`TrunSamples::CountOnly` に対して件数分の `None` を返す
- 各行について `PendingSample` を作り、`pending_samples` に積む
- 最後に `pending_samples` の全要素を `Sample` に変換し、`Vec` で返す

サンプル出力の件数を入力サイズで制限する処理はない。暗号化トラックには暗号化情報の件数上限（`MAX_PER_SAMPLE_AUX_INFO_SAMPLES` など）があるが、それはサンプル出力の件数の制限ではない。サンプルごとの境界検査は、各サンプルについて `sample_data_offset` にサイズを足した終端が `mdat` の終端を超えると `sample data range exceeds mdat boundary` を返す。

### 件数が入力の大きさで制限されない条件

条件は 2 つある。

1 つ目は、件数だけの `trun` のサンプルサイズが 0 に決まる場合である。

- サイズは `tfhd` の `default_sample_size`、なければ `trex` の `default_sample_size` で決まる
- サイズが 0 だとサンプルの終端が進まないため、開始位置が `mdat` の終端以内であれば境界検査は失敗しない
- その結果、16 バイトの `trun` 1 つから最大 16,777,216 個のサンプルが生まれる
- 上限は `trun` ごとなので、`trun` や `traf` を並べれば合計はさらに増える

`Fmp4SegmentMuxer` は `trex` の `default_sample_size` に 0 を書く（`src/mux_fmp4_segment.rs` の `TrexBox` の構築）。そのため、このクレートが出力した初期化セグメントに対しては、`default_sample_size` を持たない `tfhd` と、16 バイトの件数だけの `trun` があれば足りる。

2 つ目は、サイズが 1 以上で、複数のランが同じ範囲を指す場合である。

- 1 つのランの件数は、`mdat` の終端までのバイト数で抑えられる
- しかし、`data_offset` を持つ `trun` は `traf` の基準位置からの位置を指定でき、複数の `trun` が同じ範囲を指せる
- `default_base_is_moof` の `traf` も、それぞれ `moof` の先頭を基準にできる
- そのため、合計の件数は「ランの数 × 範囲のバイト数」まで増える

サンプル行を持つ `trun`（`TrunSamples::PerSample`）は、1 行あたり 4 バイト以上の入力を必要とし、`TrunBox::decode` の時点で行を実体化する。そのため、サンプル数は入力のバイト数に比例する。

### 再現と測定

いずれも 2026-09 時点の develop の release ビルドで確認した当時の値である。初期化セグメントのサイズは、その後 `mehd` を出力しなくなったため現在は 614 バイト、メディアセグメントの書き換え後の 104 バイトは現在も同じ、ファイル全体は 718 バイトになる。`size_of::<demux::Sample>()` は、その後 `encryption_info` が追加されたため現在は 160 バイトである（`mux::Sample` は 360 バイト）。

1 つ目の条件は次の入力で確認した。

- 初期化セグメント（当時 630 バイト、現在 614 バイト）: `Fmp4SegmentMuxer` が出力したもの。SPS / PPS を持たない avc1 のサンプルエントリーを使い、`trex.default_sample_size` は 0
- メディアセグメント（104 バイト）: 80 バイトの `moof` と 24 バイトの `mdat` からなる
  - `moof` の唯一の `traf` の `trun` を、`data_offset` なしの `TrunSamples::CountOnly(16_777_216)`（16 バイト）に置き換えた
  - `tfhd` に `default_sample_size` はない

測定値は次のとおり。ピークのメモリは、macOS の `/usr/bin/time -l` が出力する maximum resident set size である。

| 対象 | 結果 | 時間 | ピークのメモリ |
| --- | --- | --- | --- |
| `Fmp4SegmentDemuxer::handle_media_segment`（104 バイトのメディアセグメント） | 16,777,216 個のサンプルを返す | 約 0.2 秒 | 約 1.08 GB |
| `Fmp4FileDemuxer`（初期化セグメントとメディアセグメントを連結した当時 734 バイトのファイル） | 16,777,216 個のサンプルを返す | 最初のサンプルまで約 2.1 秒 | 約 8.6 GB |

2 つ目の条件は次の入力で確認した。結果は 4,194,304 個のサンプルになった。

- 66,892 バイトのメディアセグメント
- `tfhd` の `default_sample_size` を 1 にする
- `mdat` のペイロード（65,536 バイト）の先頭を `data_offset` で指す `TrunSamples::CountOnly(65_536)` の `trun` を 64 個並べる

### `Fmp4FileDemuxer` の扱い

`src/demux_fmp4_file.rs` の `Fmp4FileDemuxer::read_media_segment` は、`moof` の先頭から `mdat` の末尾までの範囲を内部の `Fmp4SegmentDemuxer::handle_media_segment_with_file_offset` に渡す。そのため、同じ展開がそのまま起きる。

その後、`build_pending_samples` が返されたサンプルごとに `PendingSample` を作り直し、並べ替えたうえで `pending_samples`（`VecDeque`）に積む。`PendingSample` にはトラックの `SampleEntry` と `encryption_info` を clone して入れる。`next_sample` は 1 個ずつ取り出すが、メディアセグメント 1 つ分のサンプルは `handle_input` の時点ですべて実体化される。上の測定で `Fmp4SegmentDemuxer` よりピークが大きいのはこのためである。

`SampleEntry` をサンプルごとに clone する処理は、サンプル行を持つ `trun` でも行われる。その量は入力に比例するため、本 issue では扱わない。

### wasm

次の 3 つの経路から、この展開に到達する。

- `wasm/src/fmp4_segment_demux.rs` の `handleMediaSegment`: 返されたサンプル全体を 1 つの JSON 文字列にする
- `wasm/src/fmp4_segment_demux.rs` の `handleMediaSegmentWithFileOffset`: 同じく返されたサンプル全体を 1 つの JSON 文字列にする
- `wasm/src/fmp4_file_demux.rs`: `Fmp4FileDemuxer` を包む

### 既存の issue との関係

- issue 0126 の設計方針には、「この課題はボックスの空行の実体化をなくすことに限定する。デマルチプレクサーの一括出力の契約や、出力全体に対する資源制限は変更しない」とある
- 本 issue は、そこで対象外とした出力全体に対する資源の制限を扱う
- 0126 の件数上限の根拠に `trun` や `moof` のバイト長を使わないという方針は `TrunBox::decode` の受理範囲の話であり、本 issue の demuxer 側の資源制限とは両立する。本 issue は `TrunBox::decode` の受理範囲を変えない
- issue 0176 が追加した `checked_traf_sample_count` のサンプル数オーバーフローの検査は、本 issue の新しい上限の判定より前に評価する

## 設計方針

- `Fmp4SegmentDemuxer::handle_media_segment_inner` で、1 回の呼び出しで返すサンプルの総数を、渡された `data` のバイト数以下に制限する
  - 超える場合は `DemuxError::DecodeError`（`ErrorKind::InvalidData`）を返し、エラーの理由は英語で `"total sample count exceeds data size"` とする
  - 判定は、各 `trun` のサンプルを `pending_samples` に積む前に、それまでの件数（`pending_samples.len()`）とその `trun` の件数（`trun_sample_count`）の和で行う。`checked_add` を使い、オーバーフロー時も同じエラーにする
  - 判定は `checked_traf_sample_count` と `resolve_traf_encryption` の後、`for trun` の内側で `trun_sample_rows` のループの直前に行う。これにより、既存のサンプル数オーバーフローと暗号化情報の件数上限の検査が先に評価される
  - `pending_samples.len()` は `traf` をまたいで積まれたサンプル数を表すため、複数の `traf` にわたる総数も判定できる
  - これにより、上限を超える入力でも、`data` のバイト数に比例する量しかサンプルを実体化しない
- この上限は資源の制限であり、サイズ 0 のサンプルが仕様上許されるかを判断するものではない
- 正当な入力が上限に当たらない根拠は次のとおり
  - すべてのサンプルのサイズが 1 以上で、データ範囲が重ならず、`mdat` のペイロード内にある場合、サンプルの総数は `mdat` のペイロードのバイト数以下である
  - サンプル行を持つ `trun` のサンプル数は、その行のバイト数の 4 分の 1 以下である
  - 上限は、サイズ 0 のサンプルを宣言する `trun` を含む入力や、複数のランが同じ範囲を指す入力で発動する。サイズ 0 のサンプルとサイズ 1 以上のサンプルを混ぜた入力でも、総数が `data` のバイト数を超えれば発動する
- 読み飛ばすトラックの `traf` はサンプルを返さないため、件数に数えない
  - `skipped_traf_data_end` は、件数だけの `trun` のデータ末尾を既定サイズと件数の積で求めており、件数に比例する処理をしない
- `Fmp4FileDemuxer` はメディアセグメントの範囲を内部の `Fmp4SegmentDemuxer` に渡すので、同じ上限がそのまま効く。`Fmp4FileDemuxer` 側には実装の変更を加えず、テストだけを追加する
- wasm の 2 メソッドと `Fmp4FileDemuxer` もコアの同じ上限を受ける。wasm 側のコード変更は不要で、既存の wasm テストへの影響もない
- `TrunBox::decode` の `MAX_SAMPLES_WITHOUT_DATA` は、ボックス単位の受理範囲として変えない
  - 0126 の受理範囲を維持するためである。`tests/test_boxes_fmp4.rs` が上限ちょうどと超過を固定している
  - 定数のコメントの「デマルチプレクサーが出力するサンプル全体に対する資源の制限ではない」は、demultiplexer 側に新しい上限が入ると誤解を招くため、「この定数は `trun` 1 つあたりの受理範囲であり、デマルチプレクサーは別途、1 回の呼び出しで返すサンプルの総数を入力のバイト数以下に制限する」に更新する。`TrunSamples` の doc にも必要なら同じ内容を追記する
- 公開 doc を更新する
  - `handle_media_segment` の doc の「次の入力もエラーになる」に、返すサンプルの総数が `data` のバイト数を超える場合を追加する
  - `handle_media_segment_with_file_offset` の doc に、`handle_media_segment` と同じ上限とエラー条件を受けることを追記する
- 「エラーを返した場合も内部状態は変わらない」という今の契約を保つ
  - この判定は作業用の状態を `track_runtimes` に書き戻す前に行われる

## テスト方針

新しいエラーのテストでは、`ErrorKind::InvalidData` に加えて、エラーの理由が `"total sample count exceeds data size"` を含むことも確認する。既存の境界エラーと区別するためである。

- `tests/test_demux_fmp4_segment.rs` に次の単体テストを追加する
  - 1 つ目の条件の入力（`Fmp4SegmentMuxer` の出力の `trun` を `CountOnly(16_777_216)` に置き換えたもの）に対して `handle_media_segment` が `ErrorKind::InvalidData` の `DemuxError::DecodeError` を返す。`rewrite_media_segment_moof` を使う場合は `trun` の `data_offset` を残す（同ヘルパーは `data_offset` が `Some` であることを要求する）。`data_offset` を外した再現どおりの入力にするなら専用の書き換えを書く
  - サイズ 0 の件数だけの `trun` について、境界を確認する。`CountOnly(0)` に置き換えた後の `data.len()` を L として、`CountOnly(L)` では成功し、`CountOnly(L + 1)` ではエラーになる。`rewrite_media_segment_moof` を使い、`trun` の `data_offset` は残す
  - 2 つ目の条件（`default_sample_size` を 1 にし、`mdat` のペイロードの先頭を `data_offset` で指す `CountOnly(65_536)` の `trun` を 64 個並べる）で、総数が `data` のバイト数を超える入力がエラーになる
  - 対応トラックの `traf` を 2 つ持ち、それぞれの `trun` が `CountOnly(65_536)` を宣言する入力で、`traf` をまたいだ総数が `data` のバイト数を超えるとエラーになる
  - 読み飛ばすトラックの `CountOnly(16_777_216)` は件数に数えず、対応トラックのサンプルが成功する。読み飛ばすトラックを誤って数える実装では新しい上限に当たるよう、読み飛ばすトラックの `tfhd` の `default_sample_size` を 0 にして `mdat` に読み飛ばすデータを入れず、`data.len()` を 16,777,216 未満にする。既存の `build_skipped_track_segment` を使う場合は `skipped_data_size` を実サイズに合わせるか、専用の組み立てを書く
  - エラーを返した後に正当なメディアセグメントを渡すと、エラーがなかった場合と同じサンプルを返す。1 つ目の条件ではなく、2 つ目の条件または複数 `traf` の入力を使う。サンプルを一部積んだ後にエラーになるため、作業用の状態を破棄して `track_runtimes` に書き戻さないことも検証できる
  - `constant_iv_with_huge_sample_count_is_invalid_data` の期待理由、doc、テスト内のコメント（「最初のサンプルの範囲検査でエラー」）、アサーションメッセージ（「サンプルデータの範囲検査とは別のエラーである」）を、新しい上限のエラーに合わせて更新する（`default_sample_size` は 1,000,000 のまま）。`per_sample_sai_with_huge_sample_count_is_invalid_data` は `resolve_traf_encryption` が先に `sample auxiliary information sample count` のエラーを返すことを確認する
- `tests/test_demux_fmp4_file.rs` に次の単体テストを追加する
  - 1 つ目の条件のメディアセグメントを含むファイルを `feed_required_input` で供給し、`tracks()` より先に `next_sample()` を呼ぶと、`ErrorKind::InvalidData` の `DemuxError::DecodeError` を返し、理由に `"total sample count exceeds data size"` を含む
- `tests/test_demux_fmp4_segment.rs` と `tests/test_demux_fmp4_file.rs` のモジュール doc のエラー一覧に、新しいエラー条件を追加する。`tests/test_demux_fmp4_file.rs` の「意図的なエラーパスの対象は次の 4 つである」は、追加したテストに合わせて件数と内容を更新する
- 既存の単体テストと PBT が成功する
  - `pbt/tests/prop_fmp4_segment_mux_demux.rs` の `count_only_trun_matches_explicit_rows_on_supported_track` と `count_only_trun_data_end_is_used_by_next_traf_on_skipped_track` を含む
  - `tests/test_boxes_fmp4.rs` の `MAX_SAMPLES_WITHOUT_DATA` の上限ちょうどと超過のテストを含む
- wasm の Node.js テスト（`wasm/tests/wasm_api.test.mjs` と `wasm/tests/wasm_web.test.mjs`）は、新しいエラーを期待するテストがないため変更しない

## 完了条件

- `tests/test_demux_fmp4_segment.rs` の単体テストで、1 つ目の条件の入力に対して `handle_media_segment` が `ErrorKind::InvalidData` の `DemuxError::DecodeError` を返し、理由に `"total sample count exceeds data size"` を含むことを確認する
  - 入力は、再現と同じく、サイズ 0 の `TrunSamples::CountOnly(16_777_216)` を持つメディアセグメントとする
- サイズ 0 の件数だけの `trun` について、境界を単体テストで確認する
  - サンプルの総数が `data` のバイト数と等しい場合は成功する
  - 1 多い場合はエラーになる
  - 件数だけの `trun` のバイト数は件数によらないので、`data` のバイト数を固定したまま件数だけを変えられる
- 2 つ目の条件（サイズが 1 以上で、複数の `trun` が同じ範囲を指す）で、総数が `data` のバイト数を超える入力がエラーになることを単体テストで確認する
- 対応トラックの `traf` を 2 つ持ち、`traf` をまたいだ総数が `data` のバイト数を超える入力がエラーになることを単体テストで確認する。1 つの `traf` に 1 つの `CountOnly(65_536)` の `trun` を置き、`65_536 <= data.len() < 131_072` とする（2 つ目の条件の `trun` を 2 個に減らして 2 つの `traf` に 1 個ずつ置くと 65,696 バイトになる）
- 読み飛ばすトラックの `CountOnly(16_777_216)` は件数に数えず、対応トラックのサンプルが成功することを単体テストで確認する。読み飛ばすトラックの `default_sample_size` を 0 にして `data.len()` を 16,777,216 未満にし、読み飛ばすトラックを誤って数える実装では新しい上限に当たる入力にする
- エラーを返した後に正当なメディアセグメントを渡すと、エラーがなかった場合と同じサンプルを返すことを確認する。2 つ目の条件または複数 `traf` の入力を使い、作業用の状態を破棄して `track_runtimes` に書き戻さないことも確認する
- `Fmp4FileDemuxer` に 1 つ目の条件のメディアセグメントを含むファイルを渡すと、`next_sample` が `ErrorKind::InvalidData` の `DemuxError::DecodeError` を返し、理由に `"total sample count exceeds data size"` を含むことを確認する
- `constant_iv_with_huge_sample_count_is_invalid_data` の期待理由と doc が新しい上限のエラーに合っており、`per_sample_sai_with_huge_sample_count_is_invalid_data` は `resolve_traf_encryption` のエラーのまま成功する
- `handle_media_segment` と `handle_media_segment_with_file_offset` の doc に、返すサンプルの総数が `data` のバイト数を超える場合のエラーが記載されている
- `MAX_SAMPLES_WITHOUT_DATA` のコメントが、`trun` 1 つあたりの受理範囲であり、demultiplexer 側の上限と別であることを記載している
- `tests/test_demux_fmp4_segment.rs` と `tests/test_demux_fmp4_file.rs` のモジュール doc のエラー一覧に新しいエラー条件が追加されている。`tests/test_demux_fmp4_file.rs` の「意図的なエラーパスの対象は次の 4 つである」の件数と内容も更新されている
- `CHANGES.md` の `## develop` に `[FIX]` を追加する。`Fmp4SegmentDemuxer` が 1 回の呼び出しで返すサンプルの総数を `data` のバイト数以下に制限し、超える場合は `ErrorKind::InvalidData` の `DemuxError::DecodeError` を返すことを記載する
- 既存の単体テストと PBT が成功する
  - 件数だけの `trun` を扱う `count_only_trun_matches_explicit_rows_on_supported_track` と `count_only_trun_data_end_is_used_by_next_traf_on_skipped_track` を含む
- `cargo fmt --all --check`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する

## 解決方法

- `src/demux_fmp4_segment.rs`
  - `handle_media_segment_inner` の `for trun` の内側で、`resolve_trun_data_start` の後、`trun_sample_rows` のループの直前に、`pending_samples.len()` と `trun_sample_count(trun)` の和を `checked_add` で計算し、`data.len()` を超える場合は `ErrorKind::InvalidData` の `DemuxError::DecodeError`（理由 `"total sample count exceeds data size"`）を返す判定を追加した。`pending_samples.len()` は `traf` をまたいで累積し、読み飛ばすトラックの `traf` は判定の前に `continue` する
  - 判定は `checked_traf_sample_count` と `resolve_traf_encryption` の後なので、既存のサンプル数オーバーフローと暗号化情報の件数上限の検査が先に評価される
  - `handle_media_segment` の doc の「次の入力もエラーになる」に、返すサンプルの総数が `data` のバイト数を超える場合を追加し、`handle_media_segment_with_file_offset` の doc に同じ上限とエラー条件を受けることを追記した
- `src/boxes_fmp4.rs`
  - `MAX_SAMPLES_WITHOUT_DATA` のコメントを、`trun` 1 つあたりの受理範囲であり、デマルチプレクサーは別途、1 回の呼び出しで返すサンプルの総数を入力のバイト数以下に制限する内容に更新した
  - `TrunSamples` の doc に、この上限が `Fmp4SegmentDemuxer` の上限とは別であることを追記した
- `tests/test_demux_fmp4_segment.rs`
  - `count_only_trun_with_huge_sample_count_is_invalid_data`: サイズ 0 の `CountOnly(16_777_216)` を持つメディアセグメントが `InvalidData` になることを確認する
  - `count_only_trun_sample_count_boundary_matches_data_size`: サンプル総数が `data` のバイト数と等しい場合は成功し、1 多い場合はエラーになることを確認する
  - `multiple_count_only_truns_sharing_mdat_range_exceed_data_size`: 64 個の `CountOnly(65_536)` の `trun` が同じ範囲を指す入力がエラーになることを確認する
  - `multiple_trafs_count_only_truns_exceed_data_size`: 対応トラックの `traf` を 2 つ持ち、`traf` をまたいだ総数が上限を超えるとエラーになることを確認する
  - `skipped_track_count_only_trun_is_not_counted`: 読み飛ばすトラックの `CountOnly(16_777_216)` は件数に数えず、対応トラックのサンプルが成功することを確認する
  - `count_only_trun_error_does_not_change_state`: 2 つの `traf` のうち 1 つ目を正常に完了させてから 2 つ目でエラーにし、`tfdt` の無い正当なセグメントの `timestamp` が control と同じになることを確認する
  - `constant_iv_with_huge_sample_count_is_invalid_data` の期待理由、doc、テスト内のコメント、アサーションメッセージを新しい上限のエラーに更新した
  - `assert_demux_decode_error` ヘルパーを使い、65,536 バイトのセグメントを組み立てる `build_large_payload_segments` ヘルパーを追加した
  - モジュール doc のエラー一覧に新しいエラー条件を追加した
- `tests/test_demux_fmp4_file.rs`
  - `count_only_trun_exceeding_data_size_is_decode_error`: 1 つ目の条件のメディアセグメントを含むファイルで `next_sample` が `InvalidData` の `DecodeError` を返すことを確認する
  - モジュール doc のエラー一覧を「次の 5 つ」に更新し、新しいテストのセクション見出しを追加した
- `CHANGES.md`
  - `## develop` に `[FIX]` を追加し、`Fmp4SegmentDemuxer` が 1 回の呼び出しで返すサンプルの総数を入力のバイト数以下に制限すること、上限を超える場合は `ErrorKind::InvalidData` の `DemuxError::DecodeError` を返して内部状態を変更しないことを記載した
