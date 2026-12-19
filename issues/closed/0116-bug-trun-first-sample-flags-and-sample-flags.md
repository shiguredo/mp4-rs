# `TrunBox` が `first_sample_flags` とサンプルごとの `flags` を同時に書ける

- Created: 2026-09-29
- Completed: 2026-12-19
- Branch: feature/fix-trun-first-sample-flags-and-sample-flags
- Polished: 2026-12-19

## 目的

`first_sample_flags` とサンプルごとの `flags` が両方ある `TrunBox` をエンコードしない。ISO/IEC 14496-12:2022 が同時指定を禁止している組み合わせのファイルを、公開 API から書けないようにする。

## 現状

ISO/IEC 14496-12:2022 の 8.8.8.1 は、`first-sample-flags-present` と `first_sample_flags` を使うなら `sample-flags-present` を立ててはならない、としている。このフラグは、先頭サンプルについて既定のフラグを上書きする。

`src/boxes_fmp4.rs` の `TrunBox::compute_flags` は、`first_sample_flags` が `Some` なら `FLAG_FIRST_SAMPLE_FLAGS_PRESENT` を立て、いずれかのサンプルの `flags` が `Some` なら `FLAG_SAMPLE_FLAGS_PRESENT` を立てる。両方立つ。`validate_sample_option_consistency` が見るのは、サンプル間で `Option` の有無が揃っているかだけである。`Encode for TrunBox` はその検証のあとで両方のフィールドを書く。

デコード側の `Fmp4SegmentDemuxer` は、各 `trun` の先頭サンプルでは `first_sample_flags` を優先する。両方書かれたファイルは、その `trun` の先頭サンプルの per-sample `flags` を読まない。

`Fmp4SegmentMuxer::build_moof` は `first_sample_flags: None` で、サンプルの `flags` は `Some` にする。この muxer の出力はこの組み合わせにならない。公開の `TrunBox` を直接 encode する経路で書ける。

この組み合わせを前提にした既存テストがある。`tests/test_boxes_fmp4.rs` の `trun_box_multiple_samples` は `first_sample_flags` とサンプルごとの `flags` を両方 `Some` にして encode の成功と roundtrip を検証しており、`pbt/tests/prop_fmp4_boxes.rs` の `arb_trun_box` も両者を独立に抽選するため、`trun_box_roundtrip` をはじめとする PBT がこの組み合わせを生成する。今回の変更後は、これらのテストを新しい規則（両方 `Some` は `InvalidInput`）に合わせるか、この組み合わせを生成しないようにする必要がある。

## 設計方針

- `first_sample_flags` が `Some` で、かつ `TrunSamples::PerSample` のいずれかのサンプルの `flags` が `Some` のとき、`Encode for TrunBox` が `ErrorKind::InvalidInput` を返す
- 検証は既存の `validate_sample_option_consistency` の後、ヘッダを書く前に置く。エラー理由には `first_sample_flags` とサンプルごとの `flags` を同時に指定できないことを含める
- `TrunSamples::CountOnly` と空の `PerSample` はサンプルごとの `flags` を持たないため、`first_sample_flags` が `Some` でも成功する。サンプル間で `flags` の有無が混在する入力は、既存の `validate_sample_option_consistency` が `InvalidInput` で拒否する
- `compute_flags` と `FullBox::full_box_flags` の読み取り用の挙動は変えない。不整合な入力では従来どおり `first_sample_flags` と `sample_flags` の両方のビットを立てる。エンコード時の拒否は `Encode::encode` が担当する
- デコードは、既存ファイルを読むために今の優先順のままにする。この issue では demux の解釈は変えない。両方のフラグが立った `trun` のバイト列を `TrunBox::decode` が受理し、両フィールドを保持することをテストで固定する
- `TrunBox` の公開 doc の「事前条件」に、ISO/IEC 14496-12:2022 8.8.8.1 の同時指定禁止と `ErrorKind::InvalidInput` を記載する。`first_sample_flags` の doc に、`Some` のときは `TrunSample::flags` を同時に指定できず、残りのサンプルは `TfhdBox` / `TrexBox` の既定値を使うことを記載する。`compute_flags` のコメントも、新しい検証を `Encode::encode` が行うことに合わせる
- テストを次のように更新・追加する
  - `tests/test_boxes_fmp4.rs` の `trun_box_multiple_samples` は、成功と roundtrip を維持するため `first_sample_flags` またはサンプルごとの `flags` の一方だけを `Some` にする
  - `pbt/tests/prop_fmp4_boxes.rs` の `arb_trun_box` は、`first_sample_flags` とサンプルごとの `flags` を同時に `Some` にしない。`first_sample_flags` だけのケースとサンプルごとの `flags` だけのケースは引き続き生成する
  - 両方 `Some` の `TrunBox` の encode が `ErrorKind::InvalidInput` になる単体テストを追加する。空のバッファへの encode でも `InsufficientBuffer` ではなく `InvalidInput` になることを確認する
    - 拒否テストは、すべてのサンプルで `flags` が `Some` の整合入力を使用し、既存の `validate_sample_option_consistency` の理由文言と混同しない
  - `first_sample_flags` だけが `Some`、サンプルごとの `flags` だけが `Some`、`TrunSamples::CountOnly` と `first_sample_flags`、空の `PerSample` と `first_sample_flags` が成功することを確認する
  - 両方のフラグが立った `trun` の固定バイトを `TrunBox::decode` でデコードし、`first_sample_flags` とサンプルごとの `flags` の両方が保持されることを確認する
  - `Fmp4SegmentDemuxer` の各 `trun` の先頭サンプルで `first_sample_flags` が優先されることを、両方のフラグを持つ入力でも確認する。新しい検証により、型付きの `TrunBox` と `TrafBox::trun_boxes` を通る `MoofBox::encode` は両方のフラグを拒否するため、このテストは既存の `rewrite_media_segment_moof` を使わず、`trun` の生バイト列を組み立てた固定入力で `moof` を作る。`sample_count` は 2 以上にし、`first_sample_flags` とサンプルごとの `flags` は `sample_is_non_sync_sample` が反転する値にして、`Fmp4SegmentDemuxer` が返す `Sample::keyframe` で先頭サンプルと後続サンプルの差を確認する
- `Fmp4SegmentMuxer` が書く `trun` のバイト列が変わらないことを、既存の mux / demux テストと PBT で確認する
- `CHANGES.md` の develop に `[FIX]` を追記する。`first_sample_flags` とサンプルごとの `flags` を同時に指定した `TrunBox` の encode が `ErrorKind::InvalidInput` を返すこと、`Fmp4SegmentMuxer` の出力は変わらないことを記載する

## 完了条件

- `first_sample_flags` とサンプルの `flags` が両方 `Some` の `TrunBox` の encode が `ErrorKind::InvalidInput` になる。理由に `first_sample_flags` とサンプルごとの `flags` の同時指定が含まれる。空のバッファへの encode でも `InsufficientBuffer` ではなく `InvalidInput` になる
- `first_sample_flags` だけが `Some` の encode と、サンプルの `flags` だけが `Some` の encode は成功する
- `TrunSamples::CountOnly` と `first_sample_flags` の組み合わせ、および空の `TrunSamples::PerSample` と `first_sample_flags` の組み合わせの encode は成功する
- 両方のフラグが立った `trun` の固定バイトを `TrunBox::decode` が受理し、`first_sample_flags` とサンプルごとの `flags` の両方を保持する。`Fmp4SegmentDemuxer` は、型付きの `TrunBox` と `TrafBox::trun_boxes` を通る `MoofBox::encode` を使わずに、`trun` の生バイト列から組み立てた固定入力で、`sample_count` が 2 以上のときの先頭サンプルに `first_sample_flags` を使い、後続サンプルにサンプルごとの `flags` を使う。先頭と後続で `Sample::keyframe` が反転するフラグ値を使って確認する
- `tests/test_boxes_fmp4.rs` の `trun_box_multiple_samples` が新しい規則に合う入力で成功し、`pbt/tests/prop_fmp4_boxes.rs` の `arb_trun_box` が両方 `Some` を生成しない。新しい拒否テストと成功ケースのテストが追加されている
- `Fmp4SegmentMuxer` が書く `trun` のバイト列が変わらず、既存の mux / demux テストと PBT が成功する
- `TrunBox` の「事前条件」、`first_sample_flags` の doc、`compute_flags` のコメントが新しい契約を記載している
- `CHANGES.md` の develop に `[FIX]` エントリがある

## 解決方法

- `src/boxes_fmp4.rs`
  - `TrunBox::validate_first_sample_flags` を追加し、`first_sample_flags` が `Some` で `TrunSamples::PerSample` のいずれかのサンプルの `flags` が `Some` のとき `ErrorKind::InvalidInput` を返すようにした
  - `Encode for TrunBox` で既存の `validate_sample_option_consistency` の直後、ヘッダを書く前に新しい検証を呼ぶようにした
  - `compute_flags` と `FullBox::full_box_flags` の読み取り用の挙動は変えなかった
  - `TrunBox` の「事前条件」、`first_sample_flags` の doc、`TrunSample::flags` の doc、`compute_flags` のコメントを更新し、同時指定の禁止とデコード互換の非対称性を記載した
- `tests/test_boxes_fmp4.rs`
  - `trun_box_multiple_samples` を `first_sample_flags: None` に変更し、サンプルごとの `flags` の成功・roundtrip を維持した
  - 両方 `Some` の encode が `ErrorKind::InvalidInput` になり、空バッファでも `InvalidInput` になるテストを追加した
  - `first_sample_flags` だけが `Some` の場合、`TrunSamples::CountOnly` と空の `PerSample` の成功テストを追加した
  - 両方のフラグが立った固定バイトを `TrunBox::decode` が受理し、両フィールドを保持するテストを追加した
  - `full_box_flags` が読み取り用に両方のビットを立てることと、`first_sample_flags` と混在した `flags` では既存の整合性検査が先に返ることをテストで固定した
- `pbt/tests/prop_fmp4_boxes.rs`
  - `arb_trun_box` が `first_sample_flags` とサンプルごとの `flags` を同時に `Some` にしないようにした
- `tests/test_demux_fmp4_segment.rs`
  - `TrunBox::encode` で両方のフラグを持つ `trun` を作れないため、`TrafBox::unknown_boxes` に生の `trun` を入れて `moof` を組み立てるヘルパーを追加した
  - 先頭サンプルだけ `first_sample_flags` に従い、後続サンプルはサンプルごとの `flags` に従うことを `Sample::keyframe` で確認した
- `CHANGES.md` と `skills/shiguredo-mp4/SKILL.md`
  - `## develop` に `[FIX]` を追加し、同時指定の encode が `ErrorKind::InvalidInput` を返すことと、`Fmp4SegmentMuxer` の出力が変わらないことを記載した
  - `TrunBox` の説明に同時指定の禁止を追記した
