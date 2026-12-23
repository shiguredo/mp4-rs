# `SencBox` がサンプルごとのデータがない場合も `sample_count` 件分の領域を確保する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-senc-zero-iv-sample-count-allocation
- Polished: 2026-12-22
- Deps-Closed: 0199

## 目的

`SencBox` がサンプルごとの IV やサブサンプルを持たない場合に、`sample_count` の値だけでサンプル数分の要素を確保しないようにし、入力サイズから大きく乖離したメモリ消費を防ぐ。

## 現状

ISO/IEC 23001-7:2023 7.2.1〜7.2.3 の `senc` の version 0 では、`Per_Sample_IV_Size` が 0 で `senc_use_subsamples` が立っていない場合、各サンプルの補助情報 (SAI) は 0 バイトになる。通常のヘッダー 8 バイト、version と flags の 4 バイト、`sample_count` の 4 バイトの計 16 バイトで件数を表せる。

`src/boxes_cenc.rs` の `SencBox::decode_with_iv_size` は、この場合も実装上の上限 `MAX_SAMPLES_WITHOUT_AUX_INFO` (1,048,576) まで `Vec<SencSample>` に 1 件ずつ追加する。`size_of::<SencSample>()` が 48 バイトの環境では、上限時の要素領域だけで 48 × 1,048,576 = 50,331,648 バイト (48 MiB) になる。さらに `src/demux_fmp4_segment.rs` の `resolve_traf_encryption` が `Vec<SampleEncryptionInfo>` に全件を変換する。

issue 0126 は `TrunBox` でサンプルごとのフィールドがないランを件数だけの形式にした。`senc` の件数だけの表現は本 issue、demux のサンプル総数検査の順序は 0179、サンプルごとにデータがある場合の表現は 0190 で扱う。

## 設計方針

- `SencBox::samples` を `SencSamples` に変更し、`src/boxes.rs` から公開する。本 issue では `CountOnly(u32)` と `PerSample(Vec<SencSample>)` を導入し、0190 で後者を `PerSample(SencSampleList)` に置き換える。
- デコードでは `per_sample_iv_size == 0` かつ flags が 0 の場合だけ、件数 0 も含めて `CountOnly` にする。件数上限と末尾の余分なバイトの検査を維持し、エンコードでは件数を直接書く。どちらもサンプル数分の走査や確保を行わない。単体のエンコードにはデコード専用の件数制限を追加しない。
- `CountOnly` に 0199 の `subsample_encryption` が true と指定された場合は `InvalidInput` とする。IV がある場合やフラグが立つ場合は `PerSample` を使う。ISO/IEC 23001-7:2023 7.2.3、9.1 では、存在する `subsample_count` は正でなければならない。値 0 の扱いは 0199 に従い、件数フィールドの省略と混同しない。
- `Fmp4SegmentMuxer` はサンプルごとの SAI がない場合に `CountOnly` を構築し、既存の件数上限を維持する。`saiz` は `default_sample_info_size` が 0 なので、従来どおり各サンプルの長さ 0 を件数分書く (ISO/IEC 14496-12:2022 8.7.8.2)。
- `resolve_traf_encryption` は `traf` との件数一致を確認した後、`CountOnly` なら空の IV とサブサンプルを持つ `TrafEncryptionInfos::Constant` に `apply_seig_sample_runs` を適用する。KID や constant IV が切り替わる場合も `Runs` を使い、件数分の中間配列に展開しない。返却するサンプル列の契約は変えない。
- `pbt/tests/prop_boxes_cenc.rs` の生成器は IV サイズとフラグに応じてデコードと同じ形式を選ぶ。ボックスとセグメントのテスト、`skills/shiguredo-mp4/SKILL.md` と、0199 で更新した `CHANGES.md` の `## develop` の既存の `[ADD]` を新しい型に合わせる。

## 完了条件

- IV サイズ 0、flags 0 の 16 バイトの `senc` を件数 0、1、1,048,576 でデコードすると `CountOnly` になり、再エンコードで元のバイト列と一致する。1,048,577 件、またはボックス内に余分なバイトがある入力は `InvalidData` になる。
- フラグを立てた `CountOnly` のエンコードは `InvalidInput` になる。IV またはサブサンプルを持つ入力は `PerSample` で往復し、0199 適用後の拒否条件を変えない。
- mux と demux の往復で `saiz` の件数と各 SAI 長、各サンプルの実効 KID と constant IV を維持する。`senc` と `traf` の件数不一致は従来どおり拒否する。
- 利用者向けスキルと既存の `[ADD]` に `SencSamples` の両形式と使い分けが記載されている。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/boxes_cenc.rs` に公開 enum `SencSamples` (`CountOnly(u32)` / `PerSample(Vec<SencSample>)`) を追加し、`SencBox::samples` の型を変更、`src/boxes.rs` から再公開した。`len()` と `is_empty()` を提供する。0190 で `PerSample` のペイロードを差し替える前提だが、ここでは `Vec<SencSample>` を維持している。
- `SencBox::decode_with_iv_size` は `per_sample_iv_size == 0` かつ `subsample_encryption == false` の場合だけ、件数 0 も含めて `SencSamples::CountOnly` を返すようにした。従来の 1,048,576 件上限と末尾余分バイトの `InvalidData` を維持し、サンプル数分の走査と確保は行わない。IV がある場合とフラグが立つ場合は `PerSample` で、IV・サブサンプル境界・末尾検査を維持する。
- `Encode for SencBox` は `CountOnly` で件数を直接書き、`subsample_encryption == true` の `CountOnly` は書き込み前に `InvalidInput` を返す。単体の encode にはデコード専用の件数上限を追加していない。`PerSample` は 0199 の true / false の拒否条件、IV 長一致、サブサンプル件数 `u16` 超拒否を維持する。
- `Fmp4SegmentMuxer` はサンプルごとの SAI (IV とサブサンプル) を持たない場合に `SencSamples::CountOnly` を構築し、デコード側と同じ件数上限を維持する。`saiz` は `default_sample_info_size == 0` のまま各サンプルの長さ 0 を件数分並べる。SAI がある場合は `PerSample` とし、0199 のフラグと `saiz` 長計算を維持する。
- `resolve_traf_encryption` は `senc` と `traf` の件数一致を `SencSamples::len()` で確認した後、`CountOnly` を空の IV とサブサンプルを持つ `TrafEncryptionInfos::Constant` にして `apply_seig_sample_runs` を適用する。KID や constant IV が切り替わる場合は `Runs` を使い、件数分の中間 `Vec<SampleEncryptionInfo>` を確保しない。`PerSample` は従来どおり変換して適用し、件数不一致は `InvalidData` で拒否する。
- `tests/test_boxes_cenc.rs` で IV サイズ 0・flags 0 の 16 バイト `senc` が件数 0 / 1 / 1,048,576 で `CountOnly` となり再エンコードで一致すること、1,048,577 件と末尾余分バイトが `InvalidData` になること、flag true の `CountOnly` が `InvalidInput` になること、IV / サブサンプルありの `PerSample` 往復と 0199 の拒否条件維持を確認した。`pbt/tests/prop_boxes_cenc.rs` の生成器は IV サイズとフラグに応じてデコードと同じ形式を選ぶ。
- `tests/test_mux_fmp4_segment.rs` で CountOnly の 16 バイト `senc` と `saiz` の長さ 0 列、constant IV + サブサンプルの `PerSample`・flags true・`saiz` `[14, 2]`・mux→demux のサブサンプル復元を確認した。`tests/test_demux_fmp4_segment.rs` と `sample_budget.rs` で CountOnly の `senc` / `traf` 件数不一致の `InvalidData` と、65,536 件で件数分の中間配列を同時に保持しないことを確認した。
- `SencSamples` / `SencBox` の doc、`skills/shiguredo-mp4/SKILL.md`、`docs/robustness.md`、`CHANGES.md` の `## develop` にある既存の `SencBox` の `[ADD]` を新しい型と上限の扱いに合わせて更新した。
