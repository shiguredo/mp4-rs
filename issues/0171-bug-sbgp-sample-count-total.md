# CENC の `seig` 解決で `sbgp` の `sample_count` 合計がトラックフラグメントのサンプル数と一致しない入力を拒否する

- Created: 2026-12-15
- Completed: {YYYY-MM-DD}
- Branch: feature/fix-sbgp-sample-count-total
- Polished: {YYYY-MM-DD}

## 目的

`Fmp4SegmentDemuxer` の `seig` サンプルグループ解決で、`sbgp` の `sample_count` 合計が `traf` のサンプル数と一致しない入力を `InvalidData` として拒否する。

一致しない入力を受理すると、サンプルごとの実効 KID や constant IV を誤って解決し、暗号化情報を壊すおそれがある。

## 現状

`src/demux_fmp4_segment.rs`:

- `resolve_seig_sample_group` は `sbgp` の各エントリーの `sample_count` を合計し、`total_sample_count > sample_count` のときだけエラーにする。`total_sample_count < sample_count` の場合はそのまま `Some(runs)` を返す
- `TrafEncryptionInfos::Runs` は `base` を持ち、`apply_seig_sample_runs` は `sbgp` の範囲外のサンプルに `base` を使う。`handle_media_segment_inner` のサンプル構築も、run を使い切った後は `base` を使う
- `resolve_seig_sample_group` と `TrafEncryptionInfos::Runs` のコメントには、`sbgp` の合計がサンプル数より少ない場合の余りを `tenc` の既定値として扱うと書かれ、ISO/IEC 14496-12:2022 8.9.4 を根拠にしている

しかし ISO/IEC 14496-12:2022 8.9.4 は「The total number of samples represented in any SampleToGroupBox in the track fragment shall match the total number of samples in all the track fragment runs.」と定めており、合計は一致しなければならない。余りを既定値で埋める現在の挙動は仕様に反する。

`tests/test_demux_fmp4_segment.rs`:

- `remaining_samples_use_default_kid` は、3 サンプルの `traf` に 1 サンプル分の `sbgp` を入れて、残り 2 サンプルの KID が `None` になることを期待している
- `demuxes_kid_and_constant_iv_from_cbcs_seig` は、3 サンプルの `traf` に 2 サンプル分の `sbgp` を入れて、残り 1 サンプルが既定値になることを期待している

## 設計方針

- `resolve_seig_sample_group` で、`sbgp` の `sample_count` 合計が `traf` のサンプル数と等しくない場合は `ErrorKind::InvalidData` を返す。合計が少ない場合のエラーメッセージは、現在の「超える」場合と区別できるものにする
- `TrafEncryptionInfos::Runs` の `base` は `tenc` の既定値として残す。ただし、`sbgp` の範囲外を埋めるためではない。合計一致の検証後は run が全サンプルを覆うため通常は使われない、防御用の値であることをコメントに明記する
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
- `tests/test_demux_fmp4_segment.rs` の該当テストが仕様に合わせて更新され、`cargo test --workspace` が成功する
- コメントとドキュメントから、`sbgp` の範囲外を既定値で埋めるという誤った記述がなくなる
