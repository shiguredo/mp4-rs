# `MfraBox` の decode で未知の子ボックスを捨てずに保持する

- Created: 2026-11-24
- Completed: 2026-12-20
- Branch: feature/fix-mfra-unknown-boxes
- Polished: 2026-12-20
- Deps-Closed: 0125

## 目的

`mfra` の decode で、`tfra` と `mfro` 以外の子ボックスを `MfraBox` に保持する。decode → encode で `tfra` と `mfro` 以外の子ボックスが失われないようにし、ほかのコンテナのボックスと同じ扱いにそろえる。

## 現状

### `MfraBox` の扱い

`src/boxes_fmp4.rs` の `MfraBox::decode` は、子ボックスを順に読み、種別ごとに次のように扱う。

- `TfraBox::TYPE` のうち、このライブラリが対応しないバージョンのもの: `unsupported_version_child_size` で読み飛ばす
- それ以外の `TfraBox::TYPE`: `tfra_boxes` に入れる
- `MfroBox::TYPE`: `mfro_box` に入れる。複数ある場合は後のもので上書きする
- 上記以外: `BoxHeader::decode_header_and_payload` でサイズだけを求めて読み飛ばす（コメントは「未知のボックスはスキップ」）

`MfraBox` には未知の子ボックスを入れるフィールドがない。そのため、読み飛ばした子ボックスは encode で失われる。issue 0125 の再現例では、16 バイトの `free` を含む 75 バイトの `mfra` を decode → encode すると、出力は 59 バイトになった。

issue 0125 は `mfro.size` が出力の実サイズと食い違う不具合を直した。この食い違いの原因の 1 つが、子ボックスの消失だった。0125 の設計方針では、未知の子ボックスの保持を対象外としていた。

読み飛ばした子ボックスは、`BaseBox::children` を通じた走査にも現れない。そのため、`tests/test_decode_encode.rs` の `collect_unknown_box_types` は `mfra` の未知の子ボックスを検出できない。`examples/dump_wasm` の出力にも、`unknown` として現れない。

### ほかのコンテナの扱い

次のコンテナは `unknown_boxes: Vec<UnknownBox>` を持つ。

- fMP4 のコンテナ: `src/boxes_fmp4.rs` の `MoofBox`、`TrafBox`、`src/boxes_moov_tree.rs` の `MvexBox`
- `moov` 配下のコンテナ: `MoovBox`、`TrakBox`、`MdiaBox`、`MinfBox`、`StblBox` など

これらは、既知の種別に当たらない子ボックスを `UnknownBox::decode_at` で読んで `unknown_boxes` に入れる。encode では既知の子ボックスの後に書き、`children` でも最後に返す。`MfraBox` は必須の `mfro` を最後に置くため、未知の子ボックスは `mfro` の前になる。

`src/` の中で、子ボックスを走査して未知の種別を保持せずに読み飛ばすのは、`MfraBox::decode` だけである。`TrafBox::decode` も対応しないバージョンの `tfdt` は読み飛ばすが、未知の種別の子ボックスは `unknown_boxes` に保持する。

### 受理範囲にかかわる今の挙動

develop で次のことを確認した。

- 32 ビットの size=0 の未知の子ボックスを読み飛ばす
  - 読み飛ばしの処理は `BoxHeader::decode_header_and_payload` を使う。そのため、size=0 の未知の子ボックスは `mfra` のペイロードの末尾まで続くものとして読み飛ばされる
  - 確認では、`tfra`、`mfro`、size=0 の未知の子ボックスの順に並べた 71 バイトの `mfra` の decode が成功し、71 バイトを消費した
- `UnknownBox::decode` は、size=0 を `ErrorKind::InvalidData`（`UnknownBox does not accept size=0`）で拒否する
  - `UnknownBox::decode_top_level` の doc は、可変長のサイズが仕様上有効なのはファイル末尾のトップレベルボックスに限るとしている
- 対応しないバージョンの `tfra` は `tfra_boxes` にも入らず、捨てられる
  - これは `TrafBox` が対応しないバージョンの `tfdt` を `unknown_boxes` に入れないのと同じ扱いである
  - そうした `tfra` のサイズが 0 の場合は `ErrorKind::InvalidData` になる
- `mfro` が 2 つある場合は後のものが残る
  - 確認では、`size` が 111 と 222 の `mfro` を順に並べると、decode した `mfro_box.size` は 222 になった

## 設計方針

- `MfraBox` に公開フィールド `unknown_boxes: Vec<UnknownBox>` を追加する
  - field doc は「`tfra` と `mfro` 以外の子ボックス群（未知の box_type を含む）。対応しないバージョンの `tfra` は含まない」とする（`unknown_boxes` のフィールド位置に依存しない表現にする）
  - `MfraBox` の型 doc を、`TrafBox` と同じく「対応しないバージョンの `tfra` は `tfra_boxes` にも `unknown_boxes` にも含めない」に更新する
  - `MfraBox` には `#[non_exhaustive]` が付いていないため、フィールドの追加は構造体リテラルで組み立てるコードを壊す。このクレートでは `Fmp4SegmentMuxer::mfra_bytes` がそれにあたり、空の `Vec` を入れる
  - 後方互換のない変更なので、`CHANGES.md` には `[CHANGE]` として書く。あわせて、`MfraBox` に `unknown_boxes` を追加する変更であること、構造体リテラルを組む箇所に `unknown_boxes: Vec::new()` の追加が必要になること、未知の子ボックスを保持するようになること、32 ビットの size=0 の未知の子ボックスが `ErrorKind::InvalidData` になることを書く
- decode では、`tfra`（対応するバージョンのもの）と `mfro` 以外の子ボックスを、ほかのコンテナと同じく `UnknownBox::decode_at` で読んで `unknown_boxes` に入れる
  - このため、これまで読み飛ばしていた 32 ビットの size=0 の未知の子ボックスは `ErrorKind::InvalidData` になる
  - size=0 のまま保持すると、encode でその子ボックスが `mfro` より前に size=0 で書かれる。読み手はそれを末尾まで続くボックスとして読むため、`mfro` を見つけられなくなる
  - サイズ 0 の対応しないバージョンの `tfra` を `ErrorKind::InvalidData` にする今の扱いとも整合する
- 次の扱いは変えない
  - 対応しないバージョンの `tfra` は読み飛ばし、`unknown_boxes` にも入れない
  - `mfro` は `unknown_boxes` に入れない。`mfro` が複数ある場合に後のものを採る扱いも変えない
    - 前の `mfro` を `unknown_boxes` に入れると、encode でそれが入力の `size` のまま最後の `mfro` より前に書かれ、実サイズと異なる `mfro.size` が出力に残る
- encode では、通常ヘッダー、`tfra_boxes`、`unknown_boxes`、`mfro` の順に書く
  - `mfro` を最後に書き、末尾 4 バイトを `mfra` 全体のバイト数で上書きする今の処理は変えない
  - 入力で `mfro` の後ろにあった子ボックスは、encode では `mfro` の前に移る
  - `tfra` と未知の子ボックスの間の相対的な順序は保たない。これは既知の子ボックスの後に `unknown_boxes` を書く `MoofBox` や `TrafBox` と同じ扱いである
- `impl BaseBox for MfraBox` の `children` は、`tfra_boxes`、`unknown_boxes`、`mfro` の順に返す
- 未知の子ボックスを読み飛ばす前提で書かれた記述を直す
  - `MfraBox::encode` のコメントにある、`mfro_box.size` を使わない理由から「decode で読み飛ばした未知の子ボックス」を外す。代わりに、未対応バージョンの `tfra` を読み飛ばした場合、複数ある `mfro` の先頭を捨てた場合、64 ビットサイズのヘッダーの 32 ビット化で出力が短くなることを書く
  - `MfraBox::decode` の「未知のボックスはスキップ」というコメントを、`unknown_boxes` に保持する内容に合わせて書き換える
  - `MfraBox::mfro_box` の doc は、未知の子ボックスの消失を前提にしていないため変更不要とする。0136 が先に入った場合はフィールドごと消えるため、見直しは不要になる
- 0125 の `[FIX]` エントリが「`MfraBox::decode` は `tfra` と `mfro` 以外の子ボックスを読み飛ばすため、そのような子ボックスを含む `mfra` を decode して encode し直すと、出力は短くなる」と書いており、0137 後の最終状態と矛盾する。この説明を、入力の `mfro.size` が実サイズと異なる場合、未対応バージョンの `tfra` を読み飛ばした場合、複数ある `mfro` の先頭を捨てた場合、64 ビットサイズのヘッダーを 32 ビットに書き直して出力が短くなる場合など、残る原因に合わせて書き換える
- wasm クレートと js は `mfra_bytes` のバイト列だけを扱い、`fuzz` は `MfraBox::decode` と `encode_to_vec` を呼ぶが、いずれも `MfraBox` のフィールドや構造体リテラルを参照しないため、この issue では変更しない

### 関連 issue

- issue 0136（`MfraBox` から `mfro_box` フィールドを外す）は、同じ `MfraBox` の公開フィールドを変える
- どちらも単独で成立し、先に入った方に後の方を合わせればよい
- 0136 が先に入った場合、0136 側の `mfro_box` の doc の扱いに加えて、`MfraBox::encode` のコメントと `mfra_box_decode_encode_rewrites_mfro_size`・`mfra_box_skips_unsupported_version_tfra`・`mfra_bytes_roundtrip` 系 3 テスト・`mfra_moof_offset_with_styp` の書き換えも 0136 後の状態に合わせる。`mfro` が複数ある場合に後のものを採る扱いの記述は不要になるが、`unknown_boxes` に `mfro` が入らないことの検証は 0136 後も必要である。0136 側のテスト列挙も `pbt/tests/prop_fmp4_segment_mux_demux.rs` の 4 件に合わせる必要がある
- 0125 の `[FIX]` エントリには `mfro_box.size` の参照が 3 箇所（「これまでは `mfro_box.size` の値をそのまま書き出していた」「`mfro_box.size` に実サイズと異なる値を入れて encode していた場合」「decode ではこれまでどおり入力の値を `mfro_box.size` に保持する」）ある。0136 でフィールドが消えるため、0136 の順序にかかわらず 0136 側で 0125 の `[FIX]` エントリ全体を最終状態に合わせて書き換える必要がある
- 0136 が後に入る場合も、`MfraBox::encode` のコメントにある `self.mfro_box.size` の参照と、この issue で追加する `mfro_box` を参照するテスト（`mfro` を 2 つ含む単体テストの後の `mfro` が採用されることの確認）を 0136 側で直す必要がある。0136 の完了条件にも、`pbt/tests/prop_fmp4_segment_mux_demux.rs` の 4 件へのテスト列挙の修正と 0125 の `[FIX]` エントリの書き換えを反映する必要がある
- issue 0138（fuzz で `mfro.size` の不変条件を検査する）の現状の例示は、0137 後に size=0 の未知の子ボックスが拒否されるようになるため、0138 側で見直す

## 完了条件

- `pbt/tests/prop_fmp4_boxes.rs` の `mfra_box_decode_encode_rewrites_mfro_size` を書き換える
  - 今は「`free` が decode で読み飛ばされ、出力が `free` のバイト数だけ短くなる」ことを確かめている
  - 書き換え後は、`free` が `unknown_boxes` に入り、出力の長さが入力の長さと等しくなることを確かめる
  - 出力が `tfra` 列、`free`、`mfro` の順に並び、末尾の `mfro.size` が出力のバイト数と一致することも確かめる
  - 入力の `mfro.size` が出力のバイト数と異なるケースを残す（`free` なしのケースを維持するか、`free` ありでも誤った値を入れる）。テストの doc コメントとインラインコメントも 0137 後の挙動に合わせて更新する
- `pbt/tests/prop_fmp4_boxes.rs` に次の PBT を追加する
  - `tfra` 列の任意の位置に、`tfra` と `mfro` 以外の種別の子ボックスを 0 個以上挟んだ `mfra` を decode すると、挟んだ子ボックスが入力の順で `unknown_boxes` に入る
  - その `MfraBox` を encode して decode すると、`tfra_boxes` と `unknown_boxes` が元と等しい
  - 未知の子ボックスは `free` だけに限らず、`tfra` / `mfro` 以外の複数種別を使う。`uuid` は `BoxHeader` が 16 バイトの usertype を読むため使わない。`BoxSize::with_payload_size` などでサイズと payload を整合させ、32 ビットと largesize の両方のヘッダーを混ぜる（小さな payload では `BoxSize::with_payload_size` が `U32` を返すため、largesize は `BoxSize::U64` を直接指定する）
- `tests/test_boxes_fmp4.rs` に次の単体テストを追加する
  - 入力で `mfro` の後ろにある未知の子ボックスについて、decode では `unknown_boxes` に入り、encode では `mfro` の前に書かれ、出力の末尾の `mfro.size` が出力のバイト数と一致する
  - 32 ビットの size=0 の未知の子ボックスを `mfro` の後ろに置いた `mfra` の decode が `ErrorKind::InvalidData` を返す（`mfro` の前に置くと修正前でも `Missing mandatory 'mfro'` で `InvalidData` になるため、後ろに置く）
  - `mfro` を 2 つ含む `mfra` の decode で、`unknown_boxes` に `mfro` が入らず、後の `mfro` が採用される（0136 が先に入った場合は、`unknown_boxes` に `mfro` が入らないことだけを確認する）
  - `MfraBox::children` が `tfra_boxes`、`unknown_boxes`、`mfro` の順に返し、`unknown_boxes` の子が `is_unknown_box()` で `true` になる
- `pbt/tests/prop_fmp4_boxes.rs` の `mfra_box_skips_unsupported_version_tfra` に `decoded.unknown_boxes.is_empty()` の assert を追加し、成功する
- `Fmp4SegmentMuxer::mfra_bytes` の出力のバイト列が変わらず、`pbt/tests/prop_fmp4_segment_mux_demux.rs` の `mfra_bytes_roundtrip`・`mfra_bytes_roundtrip_with_sidx_mix`・`mfra_bytes_roundtrip_with_sidx_mix_multi_track` が成功する
- `MfraBox` の型 doc、`unknown_boxes` の field doc、`MfraBox::encode` と `MfraBox::decode` のコメントが新しい契約を記載している
- `CHANGES.md` の `## develop` に `[CHANGE]` を追加し、0125 の `[FIX]` エントリの説明を最終状態に合わせて書き換える
- `cargo fmt --all --check`、`cargo clippy --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --all-targets -- -D warnings`、`cargo test --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz`、`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude dump_wasm --exclude transcode_wasm --exclude fuzz --no-deps` が成功する

## 解決方法

- `src/boxes_fmp4.rs`
  - `MfraBox` に `unknown_boxes: Vec<UnknownBox>` を追加した。field doc は「`tfra` と `mfro` 以外の子ボックス群（未知の box_type を含む）。対応しないバージョンの `tfra` は含まない」とし、型 doc に `tfra_boxes` にも `unknown_boxes` にも含めないことと、size=0 の未知の子ボックスを `InvalidData` で拒否することを記載した
  - `MfraBox::decode` で、`tfra`（対応するバージョンのもの）と `mfro` 以外の子ボックスを `UnknownBox::decode_at` で読んで `unknown_boxes` に入れるようにした。未対応バージョンの `tfra` の読み飛ばしと、`mfro` が複数ある場合に後のものを採る扱いは変えていない
  - `MfraBox::encode` を通常ヘッダー、`tfra_boxes`、`unknown_boxes`、`mfro` の順に変更し、`mfro.size` の末尾上書きは維持した。`MfraBox::encode` のコメントの短縮理由から未知の子ボックスの読み飛ばしを外し、未対応バージョンの `tfra` の読み飛ばし、複数ある `mfro` の先頭の破棄、64 ビットヘッダーの 32 ビット化に置き換えた
  - `BaseBox::children` を `tfra_boxes`、`unknown_boxes`、`mfro` の順に変更した
- `src/mux_fmp4_segment.rs`
  - `Fmp4SegmentMuxer::mfra_bytes` の `MfraBox` の構造体リテラルに `unknown_boxes: Vec::new()` を追加した。出力のバイト列は変わらない
- `pbt/tests/prop_fmp4_boxes.rs`
  - `mfra_box_decode_encode_rewrites_mfro_size` を、`free` が `unknown_boxes` に保持され、出力が `tfra` 列、`free`、`mfro` の順になり、出力の長さが入力と同じになることを確認する内容に書き換えた。入力の `mfro.size` は free の有無にかかわらず出力のバイト数と異なる値にし、書き換えを検証できるようにした
  - `mfra_box_preserves_unknown_children` を追加した。`tfra` 列の任意の位置に `tfra` / `mfro` / `uuid` 以外の種別の子ボックスを 0〜3 個挟み、32 ビットと largesize の両方のヘッダーを混ぜて、入力順の保持と encode → decode の等価性を確認する
  - `mfra_box_skips_unsupported_version_tfra` に `decoded.unknown_boxes.is_empty()` の assert を追加した
- `tests/test_boxes_fmp4.rs`
  - `wrap_box` テストヘルパーを親モジュールへ移し、`tfdt_tfra_unsupported_version` と `mfra_unknown_boxes` で共有した
  - `mfro` の後ろにある未知の子ボックスの decode での保持、encode での `mfro` の前への移動、`mfro.size` の書き換えを確認するテストを追加した
  - `mfro` の後ろにある 32 ビットの size=0 の未知の子ボックスが `InvalidData` になること、`mfro` を 2 つ含む場合に後のものが採用され `unknown_boxes` に `mfro` が入らないこと、`children` の順序と `is_unknown_box()` を確認するテストを追加した
- `CHANGES.md`
  - `## develop` に `MfraBox` の `unknown_boxes` 追加の `[CHANGE]` を追加し、構造体リテラルへの `unknown_boxes: Vec::new()` の追加、未知の子ボックスの保持、size=0 の未知の子ボックスの拒否、encode の順序と `children` の変更を記載した
  - 0125 の `[FIX]` エントリの説明を、未知の子ボックスの読み飛ばしを原因としない内容に書き換えた
