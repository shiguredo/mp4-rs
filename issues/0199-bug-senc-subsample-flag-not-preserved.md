# `SencBox` が `senc` のサブサンプル暗号化フラグを保持しない

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-senc-subsample-flag-not-preserved
- Polished: 2026-12-22

## 目的

`SencBox` 単体のデコードと再エンコードで、`senc` の flags `0x000002` と各サンプルの `subsample_count` 欄の有無を保持する。サンプルが 0 件の場合と、全サンプルのサブサンプル数が 0 の場合も区別して扱う。

## 現状

`src/boxes_cenc.rs` の `SencBox::decode_with_iv_size` は、`FullBoxHeader` の flags から `subsample_encryption` を読み取るが、`SencBox` は `samples: Vec<SencSample>` だけを保持し、フラグを保存しない。エンコード時の `SencBox::uses_subsample_encryption` は、`samples` のいずれかに空でない `subsamples` があるかを調べてフラグを決める。`FullBox::full_box_flags` と `Encode for SencBox` もこの結果を使う。

そのため、flags `0x000002` が立っていて各サンプルの `subsample_count` が 0 の `senc` をデコードして再エンコードすると、flags は 0 になり、各サンプルの `subsample_count` の 2 バイトも書き出されない。`SencSample::aux_info_size` は呼び出し側が渡す `subsample_encryption` を必要とするが、`SencBox` はデコード時のフラグを返せない。

ISO/IEC 23001-7:2023 7.2.1〜7.2.3 では、version 0 の `senc` は `senc_use_subsamples` (`0x000002`) が立つ場合だけ、各サンプルの IV の後に 16 ビットの `subsample_count` を持つ。9.1 はこの欄があれば正の値を要求する。現行のデコーダーは 0 も受理し、`tests/test_boxes_cenc.rs` の `senc_box_encode_known_bytes` もサブサンプル数 `[1, 0]` を書き出す。0 の受理と再出力は既存の入出力との互換性のためであり、規格に適合する値として扱うものではない。

本 issue はフラグの保持を扱う。サンプル列の格納形式は 0178 と 0190、`senc` と `saiz` / `saio` の照合は 0193 で扱う。

## 設計方針

- `SencBox` に `pub subsample_encryption: bool` を追加し、`decode_with_iv_size` で読み取った値を保存する。`uses_subsample_encryption()` はこの値を返し、`FullBox::full_box_flags` と `Encode for SencBox` で共用する。ここでは `samples: Vec<SencSample>` を維持する。0178 で導入する `CountOnly` は false の場合に限り、true なら 0 件でも `PerSample` を使う。
- true なら各サンプルに件数欄を書き、`subsamples` が空なら 0 を書く。`sample_count` が 0 ならフラグだけを保持し、件数欄は書かない。false なら件数欄を省略し、空でない `subsamples` が 1 件でもあれば書き込み前に `InvalidInput` を返す。
- `src/mux_fmp4_segment.rs` で新規に構築するときは、従来どおり空でない `subsamples` が 1 件でもある場合だけ true とする。この値を `SencBox` と `saiz` 用の `SencSample::aux_info_size` に共通で使う。`SampleEncryptionInfo` にフラグは追加せず、demux から mux への受け渡しで元のフラグを再現することは求めない。
- テストの `SencBox` リテラルにフラグを指定する。`pbt/tests/prop_boxes_cenc.rs` の `arb_senc_box` は非空の表があれば true、全件空または 0 件なら true と false の両方を生成できるようにする。
- 公開フィールドの指定方法と 0 の互換動作を型の doc と `skills/shiguredo-mp4/SKILL.md` に示す。`SencBox` は今回の開発サイクルで追加した型なので、`CHANGES.md` の `## develop` にある CENC の既存の `[ADD]` を更新する。

## 完了条件

- `tests/test_boxes_cenc.rs` で、実サイズを 32 ビットで記した通常ヘッダーの既知バイト列を `decode_with_iv_size` で読み、保持したフラグと再エンコード結果の全バイトを確認する。`largesize` やサイズ 0 のヘッダー表現の保持は対象外とする。
- IV サイズ 0 / 8 / 16 バイトのそれぞれで、サンプル 0 件なら flags 0 と `0x000002` のどちらも 16 バイトでフラグが区別される。2 件とも表が空なら、flags 0 では順に 16 / 32 / 48 バイト、`0x000002` では各 IV の後に 0 の 2 バイトがあり 20 / 36 / 52 バイトになる。
- false で非空の表を持つ場合は `InvalidInput` になる。true で IV が 8 バイト、件数が `[1, 0]` の既知の 42 バイトは変わらず、`u16` を超える件数の拒否も維持する。`senc_box_roundtrip` はフラグを含めた値の一致を確認する。
- `tests/test_mux_fmp4_segment.rs` で IV が 16 バイト、件数が `[1, 0]` なら flags `0x000002` と `saiz` の `[24, 18]`、両方空なら flags 0 と `[16, 16]` を確認する。型の doc、利用者向けスキル、既存の `[ADD]` が更新されている。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/boxes_cenc.rs` の `SencBox` に公開フィールド `pub subsample_encryption: bool` を追加した。`decode_with_iv_size()` は flags の `0x000002` をこのフィールドに保存し、`sample_count` が 0 の箱でも保持する。`uses_subsample_encryption()` はこのフィールドを返し、`full_box_flags()` と encode は同じ値からフラグを書く。`samples: Vec<SencSample>` の形式は変えていない。
- `subsample_encryption` が `true` の encode は、各サンプルの IV の後に `subsample_count` (16 ビット) を書き、`subsamples` が空でも 0 を書く。`sample_count` が 0 ならフラグだけを書き、サンプルごとの欄は書かない。`false` の encode は件数欄を書かず、空でない `subsamples` を持つサンプルがあれば書き込み前に `ErrorKind::InvalidInput` を返す。`resolve_iv_size()` の IV 長一致・0 / 8 / 16、`subsample_count` の `u16` 超拒否、既存の version / flags / 末尾検査は維持している。doc には、ISO/IEC 23001-7:2023 9.1 が `subsample_count` に正の値を要求するが既存の入出力との互換性のため 0 を受理・出力することも記載した。
- `Fmp4SegmentMuxer` の `senc` 新規構築では、空でないサブサンプル表を持つサンプルが 1 件でもある場合だけ `subsample_encryption` を `true` にし、その同じ値を `senc` の flags と `saiz` の `SencSample::aux_info_size()` に使うようにした。`SampleEncryptionInfo` にフラグは追加せず、demux から mux へのフラグ再現も行わない。
- `tests/test_boxes_cenc.rs` で、`sample_count` 0 の 16 バイトの既知箱 (flags 0 と `0x000002`) を IV サイズ 0 / 8 / 16 で往復すること、2 サンプルでサブサンプル表が空のとき false が 16 / 32 / 48 バイト、true が 20 / 36 / 52 バイトになること、`subsample_encryption = true` + IV 8 + サブサンプル件数 `[1, 0]` の既知 42 バイト列、false で空でない表がある場合の `InvalidInput`、`u16` 超の拒否、roundtrip でフラグを含めて一致することを確認した。
- `tests/test_mux_fmp4_segment.rs` で、IV 16 とサブサンプル件数 `[1, 0]` から `senc` の flags が `0x000002`、`saiz` が `[24, 18]` になること、両方空の 2 サンプルでは flags 0、`saiz` が `[16, 16]` になることを確認した。`pbt/tests/prop_boxes_cenc.rs` の `arb_senc_box` は、非空のサブサンプル表があれば true、すべて空または 0 件なら true / false の両方を生成し、roundtrip でフラグを含めて一致を確認する。
- `SencBox` の doc、`skills/shiguredo-mp4/SKILL.md`、`CHANGES.md` の `## develop` にある既存の `SencBox` の `[ADD]` に、フラグを保持する公開フィールド、true / false の encode と decode、mux の決め方、サブサンプル数 0 の互換扱いを記載した。
