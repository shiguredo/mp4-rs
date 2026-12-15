# CENC の `seig` 解決で `sbgp` の `sample_count` 合計がトラックフラグメントのサンプル数と一致しない入力を拒否する

- Created: 2026-12-15
- Completed: 2026-12-15
- Branch: feature/fix-sbgp-sample-count-total
- Polished: 2026-12-15

## 目的

`Fmp4SegmentDemuxer` の `seig` サンプルグループ解決で、`sbgp` の `sample_count` 合計が `traf` のサンプル数と一致しない入力を `InvalidData` として拒否する。

一致しない入力を受理すると、8.9.4 が要求するサンプル数の一致を満たさないファイルを、8.9.2.3 のフォールバックで解釈して実効 KID や constant IV を解決してしまう。

## 現状

`src/demux_fmp4_segment.rs`:

- `resolve_seig_sample_group` は `sbgp` の各エントリーの `sample_count` を合計し、`total_sample_count > sample_count` のときだけエラーにする。`total_sample_count < sample_count` の場合はそのまま `Some(runs)` を返す
- `TrafEncryptionInfos::Runs` は `base` を持ち、`handle_media_segment_inner` のサンプル構築は run を使い切った後、`base` を使う。`apply_seig_sample_runs` は `Runs` を構築するときに `base` を設定する
- `resolve_seig_sample_group` の doc comment には、`sbgp` の合計がサンプル数より少ない場合の余りを `tenc` の既定値として扱うと書かれ、ISO/IEC 14496-12:2022 8.9.4 を根拠にしている。`TrafEncryptionInfos::Runs` の `base` のコメントも余りを前提にしている

ISO/IEC 14496-12:2022 8.9.2.3 は、一般に `sbgp` の `sample_count` 合計がサンプル数より少ない場合、その余りのサンプルを `default_group_description_index` が示すグループ (なければ無所属) として扱うと定めている。一方、8.9.4 は movie fragment 内の `sbgp` について「The total number of samples represented in any SampleToGroupBox in the track fragment shall match the total number of samples in all the track fragment runs.」と `shall` で要求しており、track fragment の `sbgp` にはこの個別要件が適用される。本 issue は track fragment の `sbgp` を対象とし、8.9.2.3 の一般的なフォールバックを適用しない。

8.9.2.3 の記述は、合計が一致しない `sbgp` に対するリーダーのフォールバック動作を定めるものであり、track fragment の `sbgp` が 8.9.4 に適合することを意味しない。8.9.4 の冒頭は 8.9.2 の定義・構文・意味論を参照しているが、8.9.4 は movie fragment 向けの追加要件として合計一致を `shall` で定めている。本ライブラリは track fragment の `sbgp` にこの追加要件を適用し、8.9.4 に違反する入力を `InvalidData` として拒否する。

この挙動は closed issue 0165 で「余りを index 0 / `tenc` の既定値として扱う」と決められ、0166 がその挙動を引き継いでテストで固定している。本 issue は 8.9.4 に合わせてこの判断を反転する。これまで受理していた合計不足の入力を `InvalidData` にする点が互換性への影響である。

`tests/test_demux_fmp4_segment.rs`:

- `remaining_samples_use_default_kid` は、3 サンプルの `traf` に 1 サンプル分の `sbgp` を入れて、残り 2 サンプルの KID が `None` になることを期待している
- `demuxes_kid_and_constant_iv_from_cbcs_seig` は、3 サンプルの `traf` に 2 サンプル分の `sbgp` を入れて、残り 1 サンプルが既定値になることを期待している

## 設計方針

- `resolve_seig_sample_group` で、`sbgp` の `sample_count` 合計が `traf` のサンプル数と等しくない場合は `ErrorKind::InvalidData` を返す。合計が少ない場合のエラーメッセージは、現在の「超える」場合と区別できるものにする
- `TrafEncryptionInfos::Runs` の `base` は `tenc` の既定値として残す。ただし、`sbgp` の範囲外を埋めるためではない。合計一致の検証後は run が全サンプルを覆うため通常は使われない、防御用の値であることをコメントに明記する
- `group_description_index == 0` のサンプルは、`sbgp` のエントリーとして `runs` に含まれ、`tenc` の既定値を使う。`base` を index 0 のサンプルのために使うという説明はしない
- `sbgp` が無いトラックフラグメントでは、従来どおり `tenc` の既定値を使う
- `handle_media_segment_inner` と `apply_seig_sample_runs` のコメントから「`sbgp` の範囲外は既定値」という記述を削除する
- `apply_seig_sample_runs` の `PerSample` 経路は、合計が一致していれば全サンプルに run を適用する。範囲外が生じた場合の防御的なエラーは残してよいが、通常の入力では到達しないことをコメントに書く
- 既存テストを仕様に合わせて更新する
  - `remaining_samples_use_default_kid` は、合計が少ない入力が `InvalidData` になることを確認するテストに置き換える
  - `demuxes_kid_and_constant_iv_from_cbcs_seig` は、3 サンプルすべてを `sbgp` で覆うようにエントリーを追加する
- 合計がサンプル数より多い入力の現在の拒否は維持する

## 完了条件

- `sbgp` の `sample_count` 合計が `traf` のサンプル数より少ない入力が、`Fmp4SegmentDemuxer::handle_media_segment` で `InvalidData` になる
- 合計がサンプル数と一致する入力は従来どおり成功し、サンプルごとの実効 KID と constant IV が正しく設定される
- 合計がサンプル数より多い入力は従来どおり `InvalidData` になる
- `group_description_index == 0` のサンプルが `tenc` の既定値を使う既存の動作は変わらない
- `sbgp` が無いトラックフラグメントで `tenc` の既定値を使う既存の動作は変わらない
- `tests/test_demux_fmp4_segment.rs` の該当テストが仕様に合わせて更新される
- コードのコメントから、`sbgp` の範囲外を既定値で埋めるという誤った記述がなくなる
- `cargo fmt --all --check` が成功する
- `cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz` が成功する
- `cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings` が成功する
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する

## 解決方法

- `src/demux_fmp4_segment.rs` の `resolve_seig_sample_group` で、`sbgp` の `sample_count` 合計が `traf` のサンプル数と一致しない場合に `ErrorKind::InvalidData` を返すようにした。少ない場合と多い場合でエラー理由を分けている
- `TrafEncryptionInfos::Runs` の `base` は、合計一致の検証後に到達しない防御用の `tenc` 既定値として扱い、範囲外を埋めるための説明を削除した。`apply_seig_sample_runs` の事前検証済みであることもコメントに追記した
- `tests/test_demux_fmp4_segment.rs` で、合計不足 1 の入力が `InvalidData` になるテストに置き換え、0 件 run と `group_description_index` 0 のテストを追加した。`demuxes_kid_and_constant_iv_from_cbcs_seig` は全サンプルを `sbgp` で覆うよう更新した
- `CHANGES.md` の `## develop` に `[FIX]` を追加した
