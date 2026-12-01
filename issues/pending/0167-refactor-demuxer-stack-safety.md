# `Mp4FileDemuxer` の再帰的なフェーズ遷移を末尾呼び出し最適化に依存しない形にする

- Created: 2026-12-01
- Completed: {YYYY-MM-DD}
- Branch: feature/refactor-demuxer-stack-safety
- Polished: {YYYY-MM-DD}
- Reporter: @melpon

## 目的

`Mp4FileDemuxer` のフェーズ遷移は相互末尾再帰で実装されており、再帰の深さが入力に比例する。Rust は末尾呼び出し最適化を言語仕様として保証していないため、最適化されないビルドでは入力次第でスタックオーバーフローにより abort する。この依存をなくし、入力の形によらずスタック消費が一定になるようにする。

## 現状

`src/demux_mp4_file.rs` の `Mp4FileDemuxer` は `Phase` による状態機械で `handle_input` を進める。`handle_input_inner` が `Phase` に応じて `read_ftyp_box_header` / `read_ftyp_box` / `read_moov_box_header` / `read_moov_box` を呼び、次の 3 箇所が末尾で `self.handle_input_inner(input)` を呼ぶ相互再帰になっている。

- `read_ftyp_box_header` の末尾
- `read_ftyp_box` の末尾
- `read_moov_box_header` の末尾

`read_moov_box` だけは `Phase::Initialized` を設定して `Ok(())` を返す終端で、再帰しない。

`read_moov_box_header` の再帰は、`moov` が出るまでトップレベルボックスを 1 個ずつスキップするループとして機能している。そのため再帰の深さは「`moov` までに現れるトップレベルボックスの数」に比例する。

`Fmp4FileDemuxer`（`src/demux_fmp4_file.rs`）と `Mp4FileKindDetector`（`src/demux_mp4_file_kind_detector.rs`）にも `handle_input_inner` があるが、`handle_input` から 1 回呼ばれるだけで再帰しない。対象外である。

計測結果は次のとおり。`ftyp` + 8 バイトの `free` ボックス N 個 + `moov` というファイルを作り、全体を一括で `handle_input` に渡した。

| ビルド | N = 1,000 | N = 5,000 | N = 10,000 | N = 1,000,000 |
| --- | --- | --- | --- | --- |
| debug | 成功 | 成功 | `has overflowed its stack` で abort | abort |
| release | 成功 | 成功 | 成功 | 成功 |

- N = 5,000 の入力サイズは 40,136 バイト、N = 10,000 は 80,136 バイト
- 測定環境は Linux x86_64、rustc 1.95.0、main スレッド（スタック 8 MB）。debug と release は同じツールチェーンで測った
- release で溢れないのは LLVM の sibling call optimization により再帰が畳まれているためで、言語仕様上の保証ではない。実際に debug ビルドでは 80 KB の入力で溢れる

## 設計方針

手段は未確定である。どちらの案を採るかはこの issue に着手する時点で決める。現時点では候補と判断材料を整理するところまでにする。

### 案 A: `handle_input_inner` をループにする

- `Phase` を進めながら `loop` で回し、`InputRequired` が返ったらループを抜ける形にする。各 `read_*` は末尾の再帰呼び出しを削除して `Ok(())` を返す
- 再帰がなくなるので、コンパイラの最適化に依存しない
- 今すぐ採用できる
- 変更範囲は `src/demux_mp4_file.rs` の `handle_input_inner` と 3 つの `read_*` に閉じる
- `Phase` による状態機械と遷移の順序は変えない

### 案 B: `explicit_tail_calls`（`become`）を使う

- 3 箇所の自己呼び出しを `become` にすると、末尾呼び出しであることをコンパイラが検証する。再帰構造を保ったまま、暗黙の最適化に依存しない形にできる
- 2026-12 時点では nightly のみの不安定機能であり、標準ライブラリのドキュメントにも "currently incomplete and may not work properly" と書かれている。本リポジトリの MSRV は 1.95 なので、stable になるまで採用できない
- 安定化の時期も、安定化したときの仕様や制約も確定していない

### 判断材料

- `become` の安定化の見通しと、stable になったときの制約（呼び出し側と被呼び出し側のシグネチャの一致など）
- 案 A の変更量と、`Phase` の追加・変更に対する将来の保守性
- どちらの案でも、外から見た挙動（フェーズ遷移、エラー、`InputRequired` の返し方）は変えない

## pending にした理由

- 案 A と案 B のどちらを採るかは設計判断であり、判断を保留した（2026-12-01）
- 現時点で実害は確認されていない。通常の MP4 ファイルでは `moov` までに現れるトップレベルボックスは数個であり、release ビルドでは最適化で畳まれる。問題になるのは、細工した多数のボックスを持つ入力を debug ビルドで一括供給した場合に限られる
- `become` の安定化を待つ間に案 A を採る余地もあるため、安定化の状況を見て判断する
- 採用する案が決まったら reopened にする。設計方針・完了条件・解決方法を採用した案だけに書き直し、採用した理由を残す

## 完了条件

- debug ビルドで、`ftyp` + 8 バイトの `free` ボックス 10,000 個 + `moov` を一括で `handle_input` に渡してもスタックオーバーフローしない
- 案 A を採る場合は、`src/demux_mp4_file.rs` の `handle_input_inner` からの再帰呼び出しがなくなっている
- 案 B を採る場合は、`explicit_tail_calls` が stable になり、`rust-toolchain.toml` の channel と `Cargo.toml` の `rust-version` がそのバージョン以上になっている
- 外から見た挙動が変わっていないことを既存のテストと PBT で確認する
- `cargo test --workspace` と `cargo test -p pbt` が成功する

## 解決方法

採用する案が決まった時点で書く。
