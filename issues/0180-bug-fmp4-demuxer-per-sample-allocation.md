# `Fmp4SegmentDemuxer` の件数上限後もサンプルごとの固定費がメモリを増幅する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-fmp4-demuxer-per-sample-allocation
- Polished: 2026-12-22
- Deps-Closed: 0177, 0179

## 目的

`Fmp4SegmentDemuxer` と `Fmp4FileDemuxer` が 1 メディアセグメントから展開するサンプルの固定費を制限し、出力用の配列を二重に持たないようにする。

## 現状

issue 0140 は 1 回の呼び出しで返すサンプル総数を `data.len()` 以下に制限したが、1 サンプル当たりの固定費は制限していない。

`moof` 先頭から `mdat` 末尾までが 1 MiB で、既定サイズ 0 の `CountOnly(1_048_576)` を展開する場合を考える。ファイル側でも上限の基準は内部 demuxer に渡すこの範囲で、初期化セグメントは含まない。以下は 0177 適用前の x86_64 Linux、rustc 1.95.0 での型サイズ × 件数であり、可変長データ、余剰容量、並べ替えの作業領域を含まず、ピーク RSS ではない。

- `src/demux_fmp4_segment.rs` の `PendingSample` と出力の `Sample` は各 160 バイトで、配列 1 本で 160 MiB になる。`handle_media_segment_inner` の `into_iter().map(...).collect()` はこの環境では領域を再利用するため、2 本分の 320 MiB が必要とは限らない。
- `src/demux_fmp4_file.rs` の `build_pending_samples` は内部の `Vec<Sample>` を消費しながら、1 件 368 バイトの `Vec<PendingSample>` を構築する。両領域で 160 + 368 = 528 MiB となる。その後の `read_media_segment` の `extend` では、元の `Vec` と転送先の `VecDeque` が別領域なら 368 × 2 = 736 MiB となる。

0177 でエントリーをインデックス化するとファイル側の要素サイズは変わるが、出力件数の問題は残る。0179 は既存の上限の検査順、0191 は取り出し後の容量を扱う。

## 設計方針

- `L = data.len()` とし、返す総数の上限を `min(L, max(65_536, L / 4))` 件とする（整数除算）。係数は定数化する。出力 160 バイトと別途解決する `SampleEncryptionInfo` 96 バイトを合わせた 256 バイトを目安に、小規模な入力では 16 MiB 相当の 65,536 件まで従来の上限を保ち、それ以上は入力の 64 倍相当までとする。これは固定費から決める共通の件数制限であり、環境別の型サイズで受理範囲を変えたり、総メモリ量を保証したりしない。
- ISO/IEC 14496-12:2022 8.8.8.2〜8.8.8.3 では `trun` の行は空でもよく、フィールドがある行は最小 4 バイトである。全行にフィールドがある場合の件数は `L / 4` 以下だが、件数だけの `trun` を含む場合には、規格に適合する小さなサンプルの列も新たに拒否し得る。`TrunBox::decode` 自体の制限は変えない。
- 0179 の読み飛ばすトラックを除いた `traf` ごとの累積件数検査に追加する。従来の加算失敗と `L` 超過の判定を優先し、新しい上限だけを超える場合は `resolve_traf_encryption` とその `traf` のサンプル展開より前に、理由 `total sample count exceeds sample budget` の `DemuxError::DecodeError`（`ErrorKind::InvalidData`）とする。
- 公開 API は変えず、共通の展開処理から、セグメント側は `traf` / `trun` 順に直接 `Sample` を、ファイル側は 0177 の解決済みインデックスを持つ保留要素を直接作る。ファイル側では全件の `Vec<Sample>` を経由せず、従来の安定した取り出し順に並べた `Vec` の領域をそのままキューに引き渡す。暗号化情報は出力間で複製せず移動する。

## 完了条件

- 両経路で上記の 1 MiB のセグメントの 262,144 件は通り、262,145 件と 1,048,576 件は新しい理由で拒否する。ファイル側では `handle_input` が保持したエラーを `last_error` と `next_sample` で確認する。テスト時に展開件数と出力用の配列の容量を記録し、単一 `traf` の超過時に展開が始まらず、成功時に全件分の出力配列を二重に確保しないことを確認する。
- 65,536 件の境界、複数の `trun` / `traf`、読み飛ばし、従来の `L` 超過の理由とエラー時の内部状態を検証する。0179 の SAI 上限を単独で検査する入力は `L` を 1,048,577 × 4 = 4,194,308 バイト以上とする。
- 取り出し順、オフセット、エントリー変更の通知、暗号化情報が従来どおりであることを既存テストで確認する。両セグメント処理メソッドとファイル側の公開 doc、`CHANGES.md` の `## develop` の総数制限に関する `[FIX]` に、追加の上限と受理範囲の変更を明記する。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/demux_fmp4_segment.rs` に `sample_budget()` を追加し、`L = data.len()` に対して `min(L, max(65_536, L / 4))` 件の予算を導入した。0179 の累積サンプル数検査で、加算失敗と `L` 超過を先に判定し、予算超過だけの場合は `resolve_traf_encryption` と展開より前に `total sample count exceeds sample budget` の `InvalidData` を返す。`Fmp4FileDemuxer` では基準を `moof` 先頭から `mdat` 末尾までの長さとする。
- 読み取り専用の `sample_entries` を `TrackRuntime` から分離し、共通の `handle_media_segment_into` が `map_sample` で変換した値を `Vec` に直接格納するようにした。`Fmp4SegmentDemuxer` は公開 `Sample`、`Fmp4FileDemuxer` は解決済み添字を持つ保留サンプルを直接構築し、暗号化情報を複製せず移動する。ファイル側はソート後の `Vec` を `VecDeque::from` で移し、既存の取り出し順と状態不変を維持した。
- `tests/test_demux_fmp4_segment/sample_budget.rs` と `tests/test_demux_fmp4_file/sample_budget.rs` を追加し、1 MiB の 262,144 件成功と 262,145 / 1,048,576 件拒否、65,536 件、整数除算、複数 `trun` / `traf`、暗号化解決より前の判定、`L` の定義、`last_error` / `next_sample`、単一 `traf` の未展開、出力配列の容量とピーク割り当てを確認する。テスト用の割り当て計測と `mdat` 長調整は `tests/helpers/` に共有し、0179 の SAI / `SencBox` 上限テストの入力長を `SAMPLE_COUNT * 4` にした。
- `handle_media_segment`、`handle_media_segment_with_file_offset`、`Fmp4FileDemuxer` の公開 doc、`TrunSamples` の doc、`CHANGES.md` の総数制限の `[FIX]` に、上限、受理範囲の変更、固定費の免責、ファイル側のエラー返却を記載した。
