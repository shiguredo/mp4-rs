# `TrunBox` が 4 バイトのサンプル行にも 10 倍の要素領域を使う

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-trun-per-sample-allocation
- Polished: 2026-12-22

## 目的

`trun` のデコードで、サンプル行にないフィールドのための領域を行数分確保しない。既存の入出力の値と件数の扱いは変えない。

## 現状

ISO/IEC 14496-12:2022 8.8.8.1〜8.8.8.3 では、`duration` / `size` / `flags` / `composition_time_offset` の有無は run 共通の `tr_flags` で決まり、各フィールドは 32 ビットである。空行を除くと 1 行は 4〜16 バイトになる。

`src/boxes_fmp4.rs` の `TrunBox::decode` は、行がペイロードに収まることを確認後、`Vec::new()` に `TrunSample` を 1 行ずつ追加する。x86_64 Linux、rustc 1.95.0 では `Option<u32>` が 2 個、`Option<SampleFlags>` が 1 個、`Option<i64>` が 1 個で 8 + 8 + 8 + 16 = 40 バイトになる。1 列なら行データの 10 倍、4 列なら 2.5 倍の要素領域である。例えば 1 列 4,097 行は通常ヘッダーで run 単位の任意フィールドがない場合、ボックス全体で 16 + 4 × 4,097 = 16,404 バイト。実測では要素の合計は 163,880 バイトだが、容量は 8,192 行分の 327,680 バイトだった。10 倍は余剰容量やヘッダーを含む比率でも、プロセスのメモリ使用量でもない。

issue 0126 は空行と 0 件を `CountOnly` にしたが、値を持つ行は `PerSample(Vec<TrunSample>)` のままである。issue 0140 / 0180 の対象はデマルチプレクサーの出力件数や展開後の領域であり、先に行うボックスのデコードとは別である。open / pending の issue に重複はない。

## 設計方針

- `TrunSamples::PerSample` を公開型 `TrunSampleColumns` に変更し、`src/boxes.rs` で再エクスポートする。非公開の行数と、存在する列だけに `Vec<u32>`（尺・サイズ）、`Vec<SampleFlags>`、`Vec<i64>`（時刻差）を持たせる。1 列以上、各列の長さは同じ正の行数とし、外部から長さを変更できないようにする。`len()` と `iter()` で件数と 1 行ずつ復元した `TrunSample` の値を取得できるようにする。
- `TrunSamples::try_from_rows` で `TrunSample` の列挙から構築できるようにする。行ごとの `Option` の有無の不一致は encode 時ではなく構築時に、従来の `InvalidInput` と最初の不一致位置・フィールド名を含む理由で拒否する。件数が `u32` を超える場合の `InvalidData` も構築時に移す。空列挙と全行の全フィールドが `None` の場合は `CountOnly` とする。
- decode では従来の残りペイロード検査を列の確保前に行い、要素数と要素幅から計算した容量を表現できない場合も `InvalidData` とする。有効な列にだけ行数分の容量を予約して直接読み込み、一時的にも全行の `Vec<TrunSample>` を作らない。フィールドなしまたは 0 件では `CountOnly` とし、従来のデコード上限 16,777,216 件はこの形式だけに適用する。encode にこの上限を新設しない。
- encode は列の有無からフラグを決め、行順に書き出す。issue 0014 の時刻差の版選択と範囲検査、issue 0116 の `first_sample_flags` と行ごとの `flags` の同時指定の扱いは維持する。`CountOnly` では行を走査しない。
- `Fmp4SegmentMuxer::build_moof` は行を直接列に格納し、`Fmp4SegmentDemuxer` は `trun_sample_rows` で値を返す。`trun_sample_count` と `skipped_traf_data_end` も同じ行数・列を使い、既定値・先頭フラグの優先順位と後続データの位置を変えない。
- 公開 Rust API の変更として、型の doc、`skills/shiguredo-mp4/SKILL.md` と `CHANGES.md` の `## develop` にある `TrunBox::samples` の既存 `[CHANGE]` を更新する。旧 `Vec` の直接指定・スライス参照・行の直接変更から、検査付き構築・値での反復・再構築への移行と、エラーの発生時点の変更を示す。

## 完了条件

- 復号直後の各列の `capacity() × size_of::<要素型>()` の合計を内部テストで検査する。4 フィールドの有無 16 通りと行数 `N` が 0、1、4,096、4,097 の組み合わせで、`CountOnly` は列確保なし、それ以外は最初の 3 フィールドのうち存在する数を `k`、時刻差の有無を `t`（0 または 1）として `N × (4k + 8t)` バイトとする。列の管理情報とアロケーターの内部領域は含めない。
- `tests/test_boxes_fmp4.rs` で 16 通りの正規形の値と再エンコードのバイト列を確認する。0 件の行フラグは落ち、負値のない version 1 は version 0 になる。version 0 の `u32::MAX`、version 1 の `i32::MIN`、両者の混在時の encode 拒否、先頭と各行のフラグ併記時の decode 受理・encode 拒否、ペイロード不足と `CountOnly` の件数境界も確認する。
- 行間の `Option` 不一致の単体テストと `pbt/tests/prop_fmp4_boxes.rs` の PBT は構築時の拒否に移し、構築不能な行列へのフラグ検査は有効な列構成の検査に置き換える。`tests/test_demux_fmp4_segment.rs` と `pbt/tests/prop_fmp4_segment_mux_demux.rs` の行の参照・書き換えを移行し、mux の出力、通常・読み飛ばしトラックの位置と件数の回帰試験が成功する。上記の doc・利用者向けスキル・変更履歴が更新されている。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/boxes_fmp4.rs` の `TrunSamples::PerSample` のペイロードを公開型 `TrunSampleColumns` に変更し、`src/boxes.rs` から再エクスポートした。非公開フィールドとして行数と、存在するフィールドだけの列 (`Vec<u32>` の尺・サイズ、`Vec<SampleFlags>`、`Vec<i64>` の時刻差) を持ち、1 列以上、各列は同じ正の行数で、外部から長さを変更できない。`len()` と、1 行ずつ `TrunSample` の値を返す `iter()` を公開し、内部構築用の `new` は `pub(crate)` にした。`len()` のみで空状態を表せないため `is_empty()` は提供しない。
- `TrunSamples::try_from_rows` を追加し、`TrunSample` の列挙から構築できるようにした。空の列挙と全行の全フィールドが `None` の列挙は `CountOnly` に正規化し、行間の `Option` 有無の不一致は構築時に `ErrorKind::InvalidInput` (最初の不一致位置とフィールド名を含む理由) で拒否する。件数が `u32::MAX` を超える場合は構築時に `ErrorKind::InvalidData` を返す。
- `TrunBox::decode` は残りのペイロードに収まることを列の確保前に確認し、`checked_mul` で要素数と要素幅の積を検査したうえで、存在する列だけ `try_reserve_exact` により行数分の容量を確保して直接読み込むようにした。全行の `Vec<TrunSample>` は作らない。残りのペイロード不足、容量表現不能、列の確保失敗は `ErrorKind::InvalidData` を返す。`CountOnly` になる形式だけに従来の 16,777,216 件上限を適用し、encode はこの上限を検査しない。encode は列の有無からフラグを決め、時刻差の version 選択と範囲検査、`first_sample_flags` と行の `flags` の同時指定の decode 受理 / encode 拒否を維持する。
- `Fmp4SegmentMuxer::build_moof` は `Vec<TrunSample>` を経由せず列へ直接格納し、`Fmp4SegmentDemuxer` の `trun_sample_rows`、`trun_sample_count`、`skipped_traf_data_end` は行数・列を使う形に更新した。既定値と先頭フラグの優先順位、後続データの位置、サンプル数予算、読み飛ばしトラックの挙動は変えていない。
- `src/boxes_fmp4.rs` の内部テストで、復号直後の各列の `capacity() × size_of::<要素型>()` の合計を 4 フィールドの有無 16 通り × 行数 0 / 1 / 4,096 / 4,097 で検査し、`CountOnly` は列確保なし、それ以外は `N × (4k + 8t)` バイトになることを確認した。容量オーバーフローと `try_reserve_exact` 失敗の `InvalidData` 経路も確認した。
- `tests/test_boxes_fmp4.rs` で 16 通りの正規形の値と再エンコード結果、0 件の行フラグが落ちること、負値のない version 1 が version 0 になること、version 0 の `u32::MAX`、version 1 の `i32::MIN`、両者の混在時の encode 拒否、先頭と各行のフラグ併記時の decode 受理・encode 拒否、ペイロード不足、`CountOnly` の件数境界と encode が上限を検査しないことを確認した。行間の `Option` 不整合の単体テストと `pbt/tests/prop_fmp4_boxes.rs` の PBT を構築時拒否へ移行し、`tests/test_demux_fmp4_segment.rs` と `pbt/tests/prop_fmp4_segment_mux_demux.rs` の行の参照・書き換えを新しい API へ移行した。
- 型の doc、`skills/shiguredo-mp4/SKILL.md`、`CHANGES.md` の `## develop` にある `TrunBox::samples` の既存 `[CHANGE]` に、新しい公開型、構築時のエラー、decode の `InvalidData` 条件、encode 上限なし、旧 API からの移行方法を記載した。
