# `Fmp4SegmentDemuxer` が暗号化情報の解決をサンプル総数検査より先に行う

- Created: 2026-12-21
- Completed: 2026-12-23
- Branch: feature/fix-fmp4-segment-demuxer-encryption-order
- Polished: 2026-12-22

## 目的

`Fmp4SegmentDemuxer` が対応トラックの `traf` ごとに、そこまでに返すサンプル総数が入力のバイト数に収まるかを検査する。上限を超える `traf` では `senc` や `saiz` / `saio` から暗号化情報を構築しない。

## 現状

`src/demux_fmp4_segment.rs` の `handle_media_segment_inner` は、各 `traf` で `resolve_traf_encryption` を呼んだ後、各 `trun` で `pending_samples.len() + trun_sample_count(trun) <= data.len()` を検査する。`resolve_traf_encryption` は `senc` を `SencBox::decode_with_iv_size` でデコードし、`Vec<SencSample>` から `Vec<SampleEncryptionInfo>` をサンプル数分作る。

ISO/IEC 14496-12:2022 8.8.6.1、8.8.8.2〜8.8.8.3 では、`traf` は複数の `trun` を持つことができ、各 `trun` のサンプル行は空でもよい。返すサンプル総数を入力のバイト数以下にするのは issue 0140 で導入した本ライブラリの制限である。

例えば constant IV でサブサンプルのない version 0 の `senc` は、通常のヘッダーなら 8 + 4 + 4 = 16 バイトで 1,048,576 件を表せる (ISO/IEC 23001-7:2023 7.2.1〜7.2.3)。`traf` の `trun` の合計も同じ件数で、暗号化情報の解決が成功すると、呼び出し元が入力長超過を判定する前に両方の配列が作られる。`SencSample` が 48 バイト、`SampleEncryptionInfo` が 96 バイトの環境での要素領域は、それぞれ 48 MiB、96 MiB となる。

`MAX_PER_SAMPLE_AUX_INFO_SAMPLES` は `senc` がない `saiz` / `saio` の経路でだけ使われ、`senc` 経路には適用されない。ソースのコメントには「`senc` を持つ場合は `SencBox` のデコードが入力サイズから `sample_count` を制約する」とあるが、IV なし・サブサンプルなしの場合は `SencBox` の件数上限が入力長から導かれず、1,048,576 である。

0178 はこの形式の `senc` を件数だけで保持する変更である。実装順は問わない。0178 の適用後も、例えば `senc` がなく `saiz` の `default_sample_info_size` が非 0 なら、`saiz` に個別の長さを並べずに件数を指定できる (ISO/IEC 14496-12:2022 8.7.8.2)。`traf` と件数が一致し、上限 1,048,576 件以下なら、総数超過の判定前に `sample_info_sizes` を件数分確保する経路が残る。

## 設計方針

- 各 `trun` の総数検査を、読み飛ばすトラックを除外し、既存の `checked_traf_sample_count(traf)?` で全 `trun` の件数を合計した直後に移す。`traf` 内の合計のオーバーフローは従来どおり `traf sample count total overflow` とする。
- `pending_samples.len().checked_add(traf_sample_count)` が `None` または合計が `data.len()` を超える場合は `resolve_traf_encryption` を呼ばず、`ErrorKind::InvalidData` の `DemuxError::DecodeError` を理由 `total sample count exceeds data size` で返す。等しい場合は後続の検査に進む。
- この検査の対象は `trun` から求めた出力件数であり、`senc` の宣言件数だけが過大な場合は対象外とする。既存の暗号化情報の件数照合と独自上限は維持し、`senc` の件数が常に入力長で制約されるとするコメントを修正する。

## 完了条件

- `tests/test_demux_fmp4_segment.rs` で、対応トラックの出力総数が入力長を超え、かつ `senc` と `traf` の件数が一致しない場合に、件数不一致より先に総数超過の理由で `InvalidData` を返すことを確認する。両方が 1,048,576 件でそれより短い入力でも、当該 `traf` の暗号化情報の解決前に同じ理由で拒否する。
- `per_sample_sai_with_huge_sample_count_is_invalid_data` の期待理由を `total sample count exceeds data size` に変更する。別に `senc` なしで `trun` と `saiz` を 1,048,577 件、`default_sample_info_size` を 1 とし、`moof` の前に `free` を置くなどして `data.len()` を件数以上にする。こちらは `InvalidData` の理由に `sample auxiliary information sample count` を含むことを確認する。
- 複数の `trun` / `traf` の累積、総数の境界、読み飛ばすトラックの除外、エラー時の内部状態、`saiz` / `saio`、`senc`、`seig` と `Fmp4FileDemuxer` の既存テストが成功する。
- `CHANGES.md` の `## develop` の総数制限に関する `[FIX]` に、暗号化情報の解決より先に総数超過を判定することを記載する。
- `cargo fmt --all --check`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する。

## 解決方法

- `src/demux_fmp4_segment.rs` の `handle_media_segment_pending` で、対応トラックの `traf` ごとに `checked_traf_sample_count` の合計と `pending_samples.len()` の累積を `checked_add` し、合計が入力のバイト数を超える場合は `resolve_traf_encryption` を呼ぶ前に `total sample count exceeds data size` の `InvalidData` を返すようにした。読み飛ばすトラックは従来どおり除外し、等号は受理する。
- 各 `trun` のループ内にあった総数検査を削除し、`traf` 単位に移した。既存の暗号化情報の件数照合と独自上限は維持し、`senc` の件数制約に関するコメントを実際の上限条件に合わせて修正した。
- `tests/test_demux_fmp4_segment.rs` で、`senc` と `traf` の件数不一致より先に総数超過を返すこと、件数が一致し入力が短い `senc` のデコードより前に拒否すること、constant IV の `SencBox` 独自上限より前に拒否すること、複数の `trun` の合計と複数の `traf` の累積で暗号化情報を解決しないこと、総数内での `senc` / `saiz` の件数照合と独自上限、`senc` の宣言件数だけが過大な場合の扱いを確認するテストを追加・更新した。既存の SAI 上限のテストは総数検査の期待理由に更新し、SAI 上限は `free` を前に置いた別テストで確認した。
- `CHANGES.md` の `## develop` の総数制限に関する `[FIX]` に、暗号化情報の解決前に累積件数で判定することを追記した。
