# サブサンプル付き `SencBox` のサンプルごとの固定費がメモリを増幅する

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-senc-subsample-allocation
- Polished: 2026-12-22
- Deps-Closed: 0178, 0199

## 目的

サブサンプル暗号化フラグが立った `senc` で、サンプルごとに `SencSample` を実体化して IV とサブサンプル列の 2 個の `Vec` を持つ固定費を抑える。IV だけを持つ場合も同じ格納形式にする。

## 現状

ISO/IEC 23001-7:2023 7.2.1〜7.2.3 の `senc` の version 0 では、IV サイズを V バイトとすると、各サンプルの SAI 長は flags が 0 なら V、`0x000002` なら `V + 2 + 6c` バイトである。`c` は 16 ビットの `subsample_count` で、各範囲は 2 バイトと 4 バイトの組になる。9.1 は存在する `subsample_count` に正の値を要求するため、フラグあり、V = 0 の最小長は規格上 8 バイトである。

`src/boxes_cenc.rs` の `SencBox::decode_with_iv_size` は `c = 0` も受理するため、同じ条件で最小 2 バイトになる。現行では全件が空なら再エンコードでフラグと件数欄が失われる。0199 が互換性のために保持するこの入力も対象にする。

サンプル件数と各表の長さは既に入力の残量で検査されるが、`Vec<SencSample>` の要素だけで x86_64 Linux、rustc 1.95.0 では 48 バイト/件を使う。V = 0、フラグありで全件 `c = 0` なら SAI 部分の 24 倍、全件 `c = 1` でも 6 倍である。余剰容量と各 `Vec` の参照先を含まない。0178 は SAI が 0 バイトの場合だけを件数表現にするため、この固定費は残る。

## 設計方針

- 0178 の `SencSamples::PerSample(Vec<SencSample>)` を `PerSample(SencSampleList)` に置き換え、`src/boxes.rs` から新型を公開する。非公開フィールドは共通の IV サイズ、連結した `Vec<u8>`、サンプルごとの件数 `Vec<u16>`（フラグなしでは各値 0）、連結した `Vec<Subsample>` とする。件数列の長さがサンプル数 N、合計がサブサンプル数 M になる。開始位置は保持せず、順次走査で両方のスライスを切り出す。
- `SencSampleList::try_from_samples` には IV サイズと `SencSample` の反復子を渡す。IV サイズが 0 / 8 / 16 以外、各サンプルの `iv.len()` が指定サイズと異なる場合、N が `u32` を超える場合、各件数が `u16` を超える場合は構築時に `InvalidInput` とする。0 件でも指定した IV サイズを保持する。`iter()` は IV とサブサンプルの借用スライスの組を順に返す。`SencSample` は所有する 1 件の入出力用に残す。
- decode では `sample_count` の後の残量を R、`subsample_encryption` が true なら B = V + 2、false なら B = V とする。B = 0 は 0 件も含め 0178 の `CountOnly` とする。それ以外は `N <= R / B`、各件数の直後に `c <= 残量 / 6` を検査し、IV・件数欄・表の不足と末尾の余りは `InvalidData` とする。オフセットと長さは検査付きで計算し、`Vec::new()` から各列へ直接追加する。入力件数を使った先行確保や `Vec<SencSample>` の一時構築はしない。
- encode は 0199 のフラグを使い、true なら `c = 0` も 2 バイトで書く。false で M が正、または `PerSample` で B = 0 なら `InvalidInput` とする。`CountOnly` の制約は 0178 のままとする。`SencBox::sample_count()` と `SencBox::aux_info_sizes()` で件数と各 SAI 長の反復子を確保なしに取得できるようにし、`CountOnly` では長さ 0 を N 件分返す。0193 の照合もこの API を使う。
- `PerSample` の構築用に、IV サイズと `&[SampleEncryptionInfo]` を受け取る `pub(crate)` の `SencSampleList::try_from_encryption_infos` を用意する。`try_from_samples` と同じ非公開の行追加処理に `&[u8]` と `&[Subsample]` を渡して検査し、`SencSample` を複製せずに各列へ追加する。`Fmp4SegmentMuxer` はこの関数でリストを構築し、`SencBox` の件数と SAI 長から `saiz` を生成する。`u8` を超える SAI 長の拒否を維持する。
- `resolve_traf_encryption` は件数照合後に `PerSample` の `iter()` から `SampleEncryptionInfo` に変換し、`seig` の適用を維持する。返却用の所有データや `senc` がない経路の `parse_sample_aux_info` は対象外とする。

## 完了条件

- 内部テストで V = 0、フラグあり、N = 4,096 / 4,097、全件 `c = 0` / 全件 `c = 1` の 4 通りをデコードする。3 列の要素分は `2N + M × size_of::<Subsample>()` バイト（上記環境では `2N + 8M`）。デコード直後の `capacity() × size_of::<要素型>()` の合計はその 2 倍以下、空の列の容量は 0 とする。列の管理情報とアロケーターの内部領域は含めない。
- `tests/test_boxes_cenc.rs` と `pbt/tests/prop_boxes_cenc.rs` を移行する。V = 0 / 8 / 16、フラグの有無、0 件、全件空、空と非空の混在、`c = 65,535` の適用可能な組で、通常ヘッダーの既知バイト列、各行の内容・順序と SAI 長が往復で維持される。切り詰め・末尾余り、IV 不一致、`c = 65,536`、フラグや表現の矛盾を上記の段階と種別で拒否する。
- セグメントの mux / demux テストで V = 16、件数列 `[1, 0]` の `saiz` の各値が `[24, 18]` になり、IV、範囲、実効 KID が復元される。`skills/shiguredo-mp4/SKILL.md` と 0178 で更新した `CHANGES.md` の `## develop` の既存の `[ADD]` に、`SencSampleList` を使う公開 API の最終形が記載されている。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/boxes_cenc.rs` に公開型 `SencSampleList` を追加し、`SencSamples::PerSample` のペイロードを `Vec<SencSample>` から `SencSampleList` に置き換えた。`src/boxes.rs` から再公開している。非公開フィールドは共通の IV サイズ (`u8`)、連結した IV (`Vec<u8>`)、サンプルごとのサブサンプル件数 (`Vec<u16>`、フラグなしでは各値 0)、連結したサブサンプル (`Vec<Subsample>`) で、開始位置は保持しない。`iter()` は件数列を順にたどり、IV とサブサンプルの借用スライスの組を返す。
- `SencSampleList::try_from_samples(iv_size, samples)` を公開し、IV サイズが 0 / 8 / 16 以外、各サンプルの IV 長が指定サイズと異なる、サンプル数が `u32` を超える、各件数が `u16` を超える場合は構築時に `ErrorKind::InvalidInput` を返すようにした。0 件でも `iv_size` を保持し、`len()` / `is_empty()` を提供する。`SencSample` は所有する 1 件分の入出力用に残した。mux 用に `pub(crate) SencSampleList::try_from_encryption_infos(iv_size, infos)` を用意し、`SencSample` を複製せずに同じ列追加処理を使う。
- `SencBox::decode_with_iv_size` は `sample_count` の後の残量 R、`B = V + 2` (フラグあり) または `B = V` (フラグなし) とし、B = 0 は 0 件も含め `CountOnly` とする。1,048,576 件上限と末尾余分バイトの `InvalidData` を維持する。B > 0 では `N <= R / B` を確認し、各サンプルの件数欄直後に `c <= 残量 / 6` を検査し、IV・件数欄・表の不足と末尾の余りを `InvalidData` にする。V = 0 でフラグありの場合も `PerSample` とし、`c = 0` を保持する。オフセットと長さは checked 計算し、入力件数を使った先行確保や `Vec<SencSample>` の一時構築をせず、空の列へ直接追加する。
- `SencBox::encode` はフラグ true で `c = 0` も含め件数欄を書き、false でサブサンプル表が空でない場合、または IV サイズ 0 かつ false の `PerSample` の場合は書き込み前に `InvalidInput` を返す。`CountOnly` の制約は維持する。`SencBox::sample_count()` と `SencBox::aux_info_sizes()` を追加し、件数と各 SAI 長 (CountOnly は長さ 0 を N 件分、PerSample はフラグに応じて V または V + 2 + 6c) を領域確保なしに取得できるようにした。
- `Fmp4SegmentMuxer` はトラックの `tenc.default_per_sample_iv_size` を使い、`try_from_encryption_infos` でリストを構築し、`sample_count()` と `aux_info_sizes()` から `saiz` を生成する。`u8` を超える SAI 長は `MuxError::EncodeError` (`sample auxiliary information size exceeds u8::MAX`) で拒否し、`CountOnly` の件数上限も維持する。`resolve_traf_encryption` は `sample_count()` で件数を照合し、`PerSample` の `iter()` から所有する `SampleEncryptionInfo` に変換して `seig` の適用を維持する。`CountOnly` の `Constant` から `Runs` への経路は 0178 のままである。
- `src/boxes_cenc.rs` の内部テストで V = 0、フラグあり、N = 4,096 / 4,097、全件 c = 0 / c = 1 の 4 通りをデコードし、3 列の要素領域 `2N + M × size_of::<Subsample>()` に対して `capacity() × size_of::<要素型>()` の合計が 2 倍以下であること、空列の容量が 0 であることを確認した。容量は N = 4,096 の c = 0 で 8,192 バイト、c = 1 で 40,960 バイト、N = 4,097 の c = 0 で 16,384 バイト、c = 1 で 81,920 バイトだった。
- `tests/test_boxes_cenc.rs` を新しい型へ移行し、V = 0 / 8 / 16、フラグの有無、0 件、全件空、空と非空の混在、c = 65,535 の既知バイト列と往復、切り詰め・末尾余り、IV 不一致、c = 65,536、フラグ・表現の矛盾を確認した。`tests/test_mux_fmp4_segment.rs` で SAI 長 252 バイトの受理と 258 バイトの拒否、`saiz` `[24, 18]`、IV / 範囲 / 実効 KID の復元を確認し、`pbt/tests/prop_boxes_cenc.rs` の生成器を `try_from_samples` に移行した。`SencSamples` / `SencSampleList` / `SencBox` の doc、`skills/shiguredo-mp4/SKILL.md`、`CHANGES.md` の既存 `[ADD]` を最終形に合わせて更新した。
