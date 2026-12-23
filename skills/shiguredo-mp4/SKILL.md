---
name: shiguredo-mp4
description: 時雨堂の Sans I/O MP4 ライブラリ shiguredo_mp4 の機能・API リファレンス。MP4 / fMP4 ファイルの mux/demux、ボックス群のエンコード・デコード、コーデック別サンプルエントリー、ISO/IEC 14496 系規格準拠に関する質問時に使用。
---

# shiguredo_mp4

Sans I/O 設計に基づく MP4 (ISO Base Media File Format) の mux/demux ライブラリ。

## 特徴

- **依存なし**: 外部依存ゼロ (`core` / `alloc` のみ)
- **`no_std` 対応**: `std` 非依存 (`alloc` クレートは必要)
- **Sans I/O**: I/O を完全に分離した設計。ファイル読み書きは利用側の責務
- **高レベル API**: `Mp4FileMuxer` / `Mp4FileDemuxer` / `Fmp4SegmentMuxer` / `Fmp4SegmentDemuxer` による mux/demux
- **ボックス単位の API**: 全ボックスが `Encode` / `Decode` を実装し、直接エンコード/デコード可能 (例外: `SencBox` は IV サイズを `tenc` から受け取る必要があるため `Decode` が常に `Unsupported` を返し、`SencBox::decode_with_iv_size()` を使う)
- **WebAssembly API**: `wasm/` でバインディングを生成し、`js/` で npm パッケージ `@shiguredo/mp4` にまとめる

## バージョン情報

- crate 名: `shiguredo_mp4`
- バージョン: 2026.5.0
- Rust Edition: 2024
- 最小 Rust バージョン: 1.95
- ライセンス: Apache-2.0

## 基本概念

MP4 ファイルは `ftyp` + 各種ボックス（`moov` / `mdat` / `moof` 等）で構成される。
すべてのボックスは `BaseBox` トレイトを実装し、`Encode` / `Decode` トレイトでバイト列と相互変換できる。

| 型 | 説明 |
|----|------|
| `BaseBox` | 全ボックスの共通トレイト (`box_type()` / `children()`) |
| `BoxHeader` | ボックスヘッダー (`box_type` + `box_size`)。`decode_header_and_payload()` でヘッダーとペイロードに分解 |
| `BoxSize` | ボックスのサイズ表現。`U32(u32)` / `U64(u64)`。`VARIABLE_SIZE` (`U32(0)`) は「ファイル末尾まで」を意味する |
| `BoxType` | ボックス種別。`Normal([u8; 4])` / `Uuid([u8; 16])` |
| `FullBox` / `FullBoxHeader` | version + flags を持つボックス用トレイト/ヘッダー |
| `Mp4File<B>` | ファイル全体 (`ftyp_box` + `boxes: Vec<B>`) の表現。`RootBox` がデフォルト |
| `Either<A, B>` | `stco`/`co64` のように 2 種のボックスのどちらかを持つ場合に使う |
| `Uint<T, BITS, OFFSET>` | 任意ビット幅の整数 (`Uint<u8, 2, 6>` 等) |
| `FixedPointNumber<I, F>` | 固定小数点数 (16.16 等) |
| `Utf8String` | null 終端 UTF-8 文字列 (`new()` は null を含む文字列を拒否) |
| `LanguageCode` | 3 文字言語コード (`from_ascii("eng")` 等。`0x60..=0x7F` の範囲のみ) |
| `Mp4FileTime` | MP4 時間 (1904/1/1 起点)。`from_unix_time()` で変換 |
| `TrackKind` | `Audio` / `Video` / `Subtitle` |
| `SampleFlags` | fMP4 のサンプルフラグ (`trun` 等で使用)。`from_fields()` / `sample_is_non_sync_sample()` 等 |

### Encode / Decode トレイト

```rust
use shiguredo_mp4::{Decode, Encode};

// エンコード: buf に書き込み、書き込んだバイト数を返す
let n = box.encode(&mut buf)?;

// バイト列に変換
let bytes = box.encode_to_vec()?;

// デコード: (値, 消費バイト数) を返す
let (decoded, size) = BoxType::decode(buf)?;

// オフセットを自動で進めるデコード
let value = u32::decode_at(buf, &mut offset)?;
```

### エラー型

- `Error`: エンコード/デコード時のエラー。`kind: ErrorKind` (`InvalidInput` / `InvalidData` / `InsufficientBuffer` / `Unsupported`) と `reason` / `location` / `box_type` を持つ。`Display` は発生箇所 (`at src/xxx.rs:NNN`) 付きで表示される
- `DemuxError`: デマルチプレックス時のエラー。`DecodeError` / `SampleTableError` / `InvalidState` / `InputRequired(RequiredInput)` (Sans I/O の入力要求)
- `MuxError`: マルチプレックス時のエラー。`EncodeError` / `EmptyTracks` / `EmptySamples` / `PositionMismatch` / `MissingSampleEntry` / `AlreadyFinalized` / `TimescaleMismatch` / `MixedSampleEntries` / `NoSyncSamples` / `Overflow`

## デマルチプレックス (demux)

### `Mp4FileDemuxer` - MP4 ファイルのデマルチプレックス

通常の MP4 ファイルからトラック情報とサンプルを時系列順に取得する。

| メソッド | 説明 |
|---------|------|
| `new()` | インスタンス生成 |
| `required_input()` | 次に必要な入力範囲 `Option<RequiredInput>` を返す (初期化済みなら `None`) |
| `handle_input(Input)` | ファイルデータを供給する。`required_input()` が要求した範囲を包含するデータを一度に渡すこと。部分的なデータ消費は行わない |
| `tracks()` | `&[TrackInfo]` を返す。I/O が必要な場合は `InputRequired` を返す |
| `next_sample()` | 全トラックから最も早いタイムスタンプのサンプルを返す。無ければ `None` |
| `prev_sample()` | 現在位置より前で最も遅いタイムスタンプのサンプルを返す |
| `seek(Duration)` | 指定時刻にシーク。次回 `next_sample()` は指定時刻を含むサンプルから開始 |

`Input` は `{ position: u64, data: &[u8] }`、`RequiredInput` は `{ position: u64, size: Option<usize> }`。
`required_input()` で要求された範囲を供給し、`DemuxError::InputRequired` が返るまで繰り返す。
ストリーミング用途は想定していない（大きな `mdat` は要求されないが、`moov` は全体を渡す必要がある）。

```rust
use shiguredo_mp4::demux::{Input, Mp4FileDemuxer};

let mut demuxer = Mp4FileDemuxer::new();
while let Some(required) = demuxer.required_input() {
    // required.position と required.size に基づいてデータを読み込む
    let data: &[u8] = read_data(required.position, required.size);
    demuxer.handle_input(Input { position: required.position, data });
}
let tracks = demuxer.tracks()?;
while let Ok(Some(sample)) = demuxer.next_sample() {
    // sample.track, sample.timestamp, sample.data_offset, sample.data_size
}
```

### `Fmp4SegmentDemuxer` - fMP4 セグメントのデマルチプレックス

初期化セグメント (`ftyp` + `moov`) とメディアセグメント (`moof` + `mdat`) を個別に処理する。

| メソッド | 説明 |
|---------|------|
| `new()` | インスタンス生成 |
| `handle_init_segment(&[u8])` | 初期化セグメントを処理する (2 回目以降は `InvalidState`) |
| `tracks()` | 初期化済みトラック情報 `&[TrackInfo]` を返す |
| `handle_media_segment(&[u8])` | メディアセグメントを処理し `Vec<Sample>` を返す。`moof` より前、`moof` と `mdat` の間、`mdat` の後ろのトップレベルボックス (`sidx` / `ssix` / `prft` / `free` 等) は中身を解釈せずに読み飛ばす。ただし、先頭の `styp` だけは型付きで読む。1 回の呼び出しで 1 つの `moof` + `mdat` ペアのみ (`moof` の後ろで `mdat` より先に別の `moof` が出る場合や、`mdat` の後ろの `moof` はエラー)。エラー時は内部状態が変わらない (同じインスタンスを使い続けられる) |
| `styp()` | 直前の成功したメディアセグメントの先頭にあった `styp` ボックスを `Option<&StypBox>` で返す。`styp` がない場合、2 個目以降の `styp`、`mdat` の後ろの `styp`、デコードに失敗した `styp` は返さない。処理前は `None` |
| `pssh_boxes()` | 初期化セグメントの `moov` に含まれる `pssh` ボックス群を `&[PsshBox]` で返す。処理前は空 |

`Sample.data_offset` は `handle_media_segment()` に渡したバッファ先頭からの相対位置。

`traf` に `senc` があれば `tenc` の `default_per_sample_iv_size` を使って SAI を復元し、`senc` が無ければ `saiz` / `saio` から復元して `Sample.encryption_info` に設定する。`senc` の version 0 以外と選択的暗号化は非対応でエラーになる。`senc` が `SencSamples::CountOnly` の場合は件数分の `Vec<SampleEncryptionInfo>` (中間配列) を確保せず、空の IV とサブサンプルを持つ暗号化情報に `seig` の run を適用して実効 KID / constant IV を解決する。`tenc.default_per_sample_iv_size == 0` の constant IV トラックは、SAI が無ければ `tenc` の既定 KID / constant IV によるサンプル全体暗号化として扱う。

`senc` と `saiz` / `saio` が同じ `traf` に併存する場合は、`senc` を正として受理する前に整合を検査する。`saiz` があれば `saiz.sample_count` が `senc` の件数と一致し、各サンプルの SAI 長が `senc` の SAI 長と一致しなければならない。`saiz` の SAI 長は `default_sample_info_size` が 0 でなければ既定長、0 なら `sample_info_sizes` の各値と比較し、`senc` が `CountOnly` の場合は全サンプル 0 バイトとして扱う。`saio` があれば、その offset は `senc` の SAI の位置を指さなければならない。offset が 1 個なら `senc` の SAI 先頭と照合し、それ以外は `trun` の数と同数を要求して、各 `trun` の offset を `senc` の SAI 先頭に先行するすべての `trun` の SAI 長を加えた位置と照合する。`trun` が無い場合は offset が 0 個、または `senc` の SAI 先頭を指す 1 個でなければならない。`senc` の位置は、`senc` と `saio` が併存する場合だけ入力の `moof` の生バイト列を `BoxHeader` で走査し、`senc` の実際のボックスヘッダー長を使って求める。この走査では `moof` と `traf` の直下に size=0 のボックスがあると `InvalidData` になる。`saiz` だけ、または `saio` だけが併存する場合は存在する箱だけを照合し、対の欠落自体の扱いは変えない。不一致、範囲外、算術オーバーフロー、`trun` のサンプル数の合計と `senc` の件数の不一致は `InvalidData` になる。`senc` 単独の入力と `senc` の無い入力の扱いは変えず、`senc` + `saiz` のみの場合は生バイト列を走査せずに `saiz` の整合検査だけを行う。

鍵ローテーション (`seig` サンプルグループ) にも対応する。`traf` の `sbgp` の `group_description_index` を、track-level (`1..=0x10000`) または fragment-local (`0x10001` 以上) の `sgpd` のエントリーに解決し、サンプルごとの実効 KID と実効 constant IV を `Sample.encryption_info.kid` / `Sample.encryption_info.constant_iv` に設定する。`kid: None` / `constant_iv: None` は `tenc` の既定値を使うことを表し、既定値と同じ実効値は `None` に正規化される。track-level の `sbgp` は対象外でエラーになる。track fragment の `sbgp` は、`sample_count` の合計が `traf` のサンプル数と一致しなければならず、一致しない場合は `InvalidData` になる。

`seig` による `is_protected` / IV サイズ / パターン暗号化パラメーターの上書きは対象外でエラーになる。`seig` のパターン値は `tenc` と一致しなければならない。`seig` の constant IV は `cbcs` のときだけ受け付け、長さは 16 バイトでなければならない。`sbgp` から参照された保護ありの `cbcs` の `seig` では `Per_Sample_IV_Size` が 0 でなければならず、8 / 16 の場合は `tenc` との IV サイズ比較より前に `DemuxError::DecodeError` の `ErrorKind::InvalidData` を返す。`cbcs` の constant IV トラックでは KID と constant IV の切り替えに対応する。`cbcs` 以外のスキームの constant IV と、per-sample IV かつ `tenc` にパターン値を持つトラックの KID の切り替えは対象外でエラーになる。

```rust
use shiguredo_mp4::demux::Fmp4SegmentDemuxer;

let mut demuxer = Fmp4SegmentDemuxer::new();
demuxer.handle_init_segment(&init_segment)?;
let tracks = demuxer.tracks()?;
let samples = demuxer.handle_media_segment(&media_segment)?;
```

### box 構造検証

`Fmp4SegmentDemuxer` は汎用の fMP4 デマルチプレクサであり、`moof` の前後や `mdat` の後ろにあるトップレベル box を型付きで検証せずに読み飛ばす。LOCMAF の受信側のように、再構成した box を利用者に渡す前に構造を検証する必要がある場合は、`boxes::validate_box` または `boxes::validate_top_level_boxes` を使う。

| 関数 | 説明 |
|------|------|
| `boxes::validate_box(&[u8])` | 1 個の完全な box を検証する。既知の box type は型付きデコーダで検証し、未知の box type と未対応の FullBox version はヘッダーとサイズだけを確認して成功とする |
| `boxes::validate_top_level_boxes(&[u8])` | 完全なトップレベル box 列を検証する。空のスライスは成功し、32 ビット size が 0 の最終 box は入力の末尾まで続くものとして扱う |

`moof` と `traf` の子 box は 1 個ずつ読み、単体で検証できるものを再帰的に検証する。未知の FullBox version は読み飛ばし、子 box の size=0 は拒否する。`senc` のように `tenc` などのトラック文脈がないと構造を決められない box は、これらの関数では内部構造を検証しない。`Fmp4SegmentDemuxer` は暗号化されたトラックの `senc` をトラック文脈付きで検証する。

`moof` の `mfhd` と `traf` の `tfhd` が未対応の FullBox version の場合は、必須の box がないものとしてエラーになる。`moov` / `mfra` などのコンテナの内部は、それぞれの型付きデコーダが対応する範囲で検証するため、それらの子 box には未知の FullBox version の読み飛ばしや size=0 の拒否が適用されない場合がある。既存の型付きデコーダの一部は、宣言サイズ内の末尾に余分なバイトがある入力を受理する。

```rust
use shiguredo_mp4::boxes::validate_top_level_boxes;

validate_top_level_boxes(&chunk)?;
```

### `Fmp4FileDemuxer` - fMP4 ファイルのインクリメンタルデマルチプレックス

1 つのファイル内に並んだ複数セグメントを順番に処理する。`Mp4FileDemuxer` と同様に
`required_input()` / `handle_input()` の Sans I/O ループで使う。

`Mp4FileDemuxer` と同様に、要求された範囲より多いデータ (ファイル全体など) を渡してもよい。
ただし `Mp4FileDemuxer` と異なり、ファイル全体を渡す場合も `required_input()` が `Some` を返す間は
`handle_input()` を繰り返し呼ぶ必要がある。
入力が要求された範囲の終端より手前で終わっている場合は、入力の終端をファイルの終端とみなす。

| メソッド | 説明 |
|---------|------|
| `new()` | インスタンス生成 |
| `required_input()` | 次に必要な入力範囲を返す |
| `handle_input(Input)` | ファイルデータを供給する |
| `tracks()` | トラック情報を返す |
| `next_sample()` | 次のサンプルを返す (全トラック時系列順) |
| `pssh_boxes()` | 初期化セグメントの `pssh` ボックス群を `&[PsshBox]` で返す。処理前は空 |

制限: `tfhd` の `base_data_offset` がメディアセグメントの先頭より前を指す場合はエラーになる。

取り出せるサンプルが残っている間は `required_input()` が `None` を返すため、`handle_input()` を呼ばずに `next_sample()` でサンプルを取り出す。
`sample_entry` は同じトラックの直前のサンプルと値を比較し、変わったときだけ付く。
メディアセグメントから展開したサンプルを保持するキューの領域は、各メディアセグメントの最後の保留サンプルを `next_sample()` で取り出した直後に解放される。

### `Mp4FileKindDetector` - MP4 / fMP4 の種別判定

`moov` 内の `mvex` ボックスの有無で MP4 か fragmented MP4 かを incremental に判定する。

```rust
use shiguredo_mp4::demux::{Mp4FileKind, Mp4FileKindDetector};

let mut detector = Mp4FileKindDetector::new();
while let Some(required) = detector.required_input() {
    // データを読み込んで供給
    detector.handle_input(Input { position: required.position, data });
    if let Some(kind) = detector.file_kind()? {
        match kind {
            Mp4FileKind::Mp4 => { /* 通常 MP4 */ }
            Mp4FileKind::FragmentedMp4 => { /* fMP4 */ }
        }
        break;
    }
}
```

### demux の共通型

- `TrackInfo`: `{ track_id: u32, kind: TrackKind, duration: u64, timescale: NonZeroU32, movie_timescale: NonZeroU32, edit_list: Option<ElstBox> }`
  - `duration` / `timestamp` はタイムスケール単位。秒は `timescale` で割る
  - fMP4 では `duration` は init segment 由来で 0 になることが多い
  - `movie_timescale` は `mvhd` のタイムスケール。`edit_list` の `edit_duration` はこの単位
  - `edit_list` は demux のタイムスタンプには反映されない。mux するときは `EditList` に詰め替えて `TrackMetadata.edit_list` に渡すと保持できる
- `Sample<'a>`: `{ track: &'a TrackInfo, sample_entry: Option<&'a SampleEntry>, keyframe: bool, timestamp: u64, duration: u32, data_offset: u64, data_size: usize, composition_time_offset: Option<i64>, encryption_info: Option<SampleEncryptionInfo> }`
  - `sample_entry` は前のサンプルから変更がない場合 `None` (最初のサンプルは常に `Some`)
  - `timestamp` は DTS。PTS は `timestamp + composition_time_offset`
  - `data_offset` は file demuxer ではファイル先頭からの絶対位置、segment demuxer では入力バッファ先頭からの相対位置
  - `encryption_info` は fMP4 の `senc` / `saiz` / `saio` から復元した CENC の SAI。`iv` は constant IV を使う場合は空、`subsamples` は空ならサンプル全体を暗号化する。`kid` / `constant_iv` は `seig` サンプルグループから解決した実効値であり、`None` は `tenc` の `default_kid` / `default_constant_iv` を使うことを表す。暗号化されていないサンプルと `Mp4FileDemuxer` のサンプルは `None`

## マルチプレックス (mux)

### `Mp4FileMuxer` - MP4 ファイルのマルチプレックス

複数トラックのサンプルを統合して MP4 ファイルを生成する。

基本的な使用フロー:

1. `new()` または `with_options(Mp4FileMuxerOptions)` でインスタンス生成
2. `initial_boxes_bytes()` のバイト列をファイルに書き込む (ftyp + 予約領域 + mdat ヘッダー)
3. サンプルデータをファイルに追記し、`append_sample(&Sample)` でメタデータを通知
4. `finalize()` で完了し、`FinalizedBoxes::offset_and_bytes_pairs()` の内容をファイルの該当オフセットに書き込む

| メソッド | 説明 |
|---------|------|
| `new()` / `with_options(options)` | インスタンス生成 |
| `initial_boxes_bytes()` | 初期ボックス群のバイト列 (ファイル先頭に書く) |
| `append_sample(&Sample)` | サンプルを追加。エラー時は内部状態が変わらない (再呼び出し可能) |
| `advance_position(u64)` | サンプルデータ以外のバイト列 (moof / mdat ヘッダ等) 分だけ書き込み位置を進める。OBS の Hybrid MP4 用 |
| `finalize()` | マルチプレックス完了。`&FinalizedBoxes` を返す |
| `finalized_boxes()` | ファイナライズ結果を後から取得 (`finalize()` 前は `None`) |

`Sample` のフィールド (`mux::Sample`):

| フィールド | 説明 |
|-----------|------|
| `track_kind: TrackKind` | トラック種別 |
| `sample_entry: Option<SampleEntry>` | コーデック情報。最初のサンプルでは必須、以降は省略可 (前のサンプルを引き継ぐ) |
| `keyframe: bool` | キーフレームか。`stss` ボックスの生成に使われる |
| `timescale: NonZeroU32` | タイムスケール。同一トラック内で統一必須 (不一致は `TimescaleMismatch`) |
| `duration: u32` | サンプルの尺 (タイムスケール単位) |
| `composition_time_offset: Option<i64>` | PTS - DTS。負値は `i32::MIN..=-1`、非負値は `0..=u32::MAX` の範囲のみ |
| `data_offset: u64` | ファイル内でのサンプルデータの開始位置。直前の `append_sample()` の位置と一致必須 (`PositionMismatch`) |
| `data_size: usize` | サンプルデータのサイズ |
| `encryption_info: Option<SampleEncryptionInfo>` | サンプル単位の CENC 暗号化情報。`Fmp4SegmentMuxer` は `tenc.default_is_protected = 1` のトラックで全サンプルに `Some` を要求して `senc` / `saiz` / `saio` を書き出し、`default_is_protected = 0` のトラックは `Some` を拒否する。`kid: Some` は実効 KID が `tenc.default_kid` と異なる場合だけ指定し、`Some(tenc.default_kid)` は `None` に正規化される。`constant_iv: Some` は実効 constant IV が `tenc.default_constant_iv` と異なる場合だけ指定し、同じ値は `None` に正規化される。KID または constant IV が切り替わるサンプルには、`tenc` と同じパターン値と実効 constant IV を持つ `sgpd` / `sbgp` を書き出す。KID の切り替えは per-sample IV かつ `tenc` にパターン値を持たないトラックと `cbcs` の constant IV トラックだけで許可する (`tenc` version 1 で 0 / 0 の場合はパターン値なしとして扱う)。`constant_iv: Some` は `cbcs` の constant IV トラックだけで許可し、長さは 16 バイトに限る。それ以外は `MuxError::EncodeError` になる。`Mp4FileMuxer` は `Some` を拒否し、`tenc.default_is_protected` の値にかかわらず `Encv` / `Enca` のサンプルエントリー (同じ 4CC の `Unknown` を含む) は `encryption_info` が `None` でも拒否する。平文トラックには保護されていないサンプルエントリーを使う |

注意点:

- MP4 はサンプルのタイムスタンプを直接指定できず、累積尺で表現する。タイムスタンプのギャップは利用側で補完する (映像: 黒画像や尺調整 / 音声: 無音補完)
- 映像トラックの全サンプルが `keyframe = false` だと `finalize()` が `NoSyncSamples` を返す
- `composition_time_offset` は `ctts` ボックスに書き出される
- `encryption_info: Some` を渡すと `MuxError::EncodeError` (`ErrorKind::InvalidInput`) になる。`sample_entry` に `Encv` / `Enca` (同じ 4CC の `Unknown` を含む) を指定した場合も、`encryption_info` が `None` でも `tenc.default_is_protected` の値にかかわらず同じ `MuxError::EncodeError` (`ErrorKind::InvalidInput`) になる。平文のサンプルエントリー (`Avc1` / `Mp4a` など) を使用する。非 fragmented MP4 の CENC には対応しない
- 新しいチャンクで `sample_entry` を指定した場合、そのサンプルエントリーをエンコードできないと `append_sample()` が `MuxError::EncodeError` を返す
- 詳細な制御が必要な場合は muxer を使わずボックスを直接構築する

```rust
use shiguredo_mp4::mux::{Mp4FileMuxer, Sample};

let mut muxer = Mp4FileMuxer::new()?;
let initial_bytes = muxer.initial_boxes_bytes();
// file.write_all(initial_bytes)?;

let sample = Sample {
    track_kind: TrackKind::Video,
    sample_entry: Some(sample_entry),
    keyframe: true,
    timescale: NonZeroU32::MIN.saturating_add(30 - 1),
    duration: 1,
    composition_time_offset: None,
    data_offset: initial_bytes.len() as u64,
    data_size: 1024,
    encryption_info: None,
};
muxer.append_sample(&sample)?;

let finalized = muxer.finalize()?;
for (offset, bytes) in finalized.offset_and_bytes_pairs() {
    // file.seek(SeekFrom::Start(offset))?;
    // file.write_all(bytes)?;
}
```

#### faststart 対応

`Mp4FileMuxerOptions::reserved_moov_box_size` に予約サイズを指定すると、moov をファイル先頭付近に配置する
faststart 形式になる (`FinalizedBoxes::is_faststart_enabled()` で判定)。
`estimate_maximum_moov_box_size(&[sample_count_per_track])` で概算サイズを計算できる。
予約サイズより moov が大きい場合は moov はファイル末尾に配置され、faststart は無効になる。

`Mp4FileMuxerOptions` のフィールド:

- `reserved_moov_box_size: usize` - faststart 用の moov 予約サイズ (デフォルト 0 = 無効)
- `creation_timestamp: Duration` - 作成時刻 (デフォルト UNIX エポック)
- `audio_track` / `video_track` / `subtitle_track: TrackMetadata` - `mdhd.language` / `hdlr.name` のメタデータ

`TrackMetadata` は `{ language: LanguageCode, name: Utf8String, edit_list: Option<EditList> }`。

`EditList` は `{ movie_timescale: NonZeroU32, media_timescale: NonZeroU32, elst_box: ElstBox }`。
`edit_list` を指定すると muxer が `trak` に `edts` を書き出し、`edit_duration` を出力ファイルの movie timescale に換算する。
`media_timescale` は mux するトラックの `timescale` と一致させる必要がある。

### `Fmp4SegmentMuxer` - fMP4 セグメントのマルチプレックス

初期化セグメント (`ftyp` + `moov`) とメディアセグメント (`moof` + `mdat`) を生成する。

| メソッド | 説明 |
|---------|------|
| `new()` / `with_options(SegmentMuxerOptions)` | インスタンス生成 |
| `create_media_segment_metadata(&[Sample])` | メディアセグメントの先頭メタデータ (`styp` 指定時は `styp` + `moof` + `mdat` ヘッダー) を生成。`mdat` ペイロードは含まない。サンプルの track 情報と sample entry を内部に蓄積する |
| `create_media_segment_metadata_with_sidx(&[Sample])` | 先頭に `sidx` ボックスを付加したメディアセグメントを生成 (DASH 等向け)。`styp` 指定時は `styp` + `sidx` + `moof` + `mdat` ヘッダーの順になる |
| `init_segment_bytes()` | その時点までに観測した内容を反映した初期化セグメントを返す。未観測なら `EmptyTracks` |
| `mfra_bytes()` | ランダムアクセスインデックス (`mfra`) のバイト列を生成。ファイル末尾に付加 |

注意点:

- 初期化セグメントの `moov` に `pssh` を書き出す場合は `SegmentMuxerOptions::pssh_boxes` に指定する
- メディアセグメントの先頭に `styp` を書き出す場合は `SegmentMuxerOptions::styp` に `StypBox` を指定する。`styp` を指定しない場合の出力バイト列は変わらない。`sidx` を付ける場合も `styp` は `sidx` より前に置くため、`sidx.referenced_size` は `moof` と `mdat` の合計のままである
- CMAF の構造ブランドとして出力する場合は `SegmentMuxerOptions::cmaf` に `CmafTrackFileBrand::Cmfc` を指定する。初期化セグメントの `ftyp` は `major_brand = cmfc`、メディアセグメントの `styp` は `major_brand = cmfs` になり、`ftyp` の互換 brand は映像コーデックブランドも含めた集合、`styp` の互換 brand はそれに `cmfs` を加えた集合になる。`styp` の互換 brand は各メディアセグメントの生成時点で観測済みのトラックから組み立てる
- CMAF の構造ブランドは 1 ファイル 1 メディアトラックを前提とする。複数の `TrackKind` を観測した場合、1 つの `moof` に複数の `traf` を書く場合、初期化セグメントの `trak` が複数になる場合は `MuxError::EncodeError` を返す。`SegmentMuxerOptions::styp` とは同時に指定できない
- CMAF 指定時は ISO/IEC 23000-19:2024 の制約に適合するように出力する。出力を調整するものと、入力を検査して拒否するものがある
  - 映像・音声トラックの `tkhd.flags` を 0x000007、字幕トラックの `layer` を -1 にし、いずれのトラックも `tkhd.flags` の track_in_preview を有効にする
  - 非同期サンプルを観測したトラックの初期化セグメントに空の `stss` を書き出す
  - 非同期サンプルを観測した後に初期化セグメントを出力済みの場合は、`init_segment_bytes()` を呼び直して空の `stss` を反映した初期化セグメントを取得する
  - 映像 CMAF フラグメントの先頭サンプルが同期サンプルでない場合、`MuxError::EncodeError` を返す
  - 映像の `composition_time_offset` と `elst` を整合させる。負の composition offset と `elst` は併用せず、正の composition offset があるフラグメントには offset `elst` を要求する。映像トラックに `elst` がある場合は、composition offset の有無にかかわらず `elst.media_time` が最早の presentation time と一致することを要求する
  - `elst` を 1 エントリー、`segment_duration` 0、`media_rate` 1.0 に限る
  - 音声トラックのすべてのサンプルエントリーが、このライブラリが型付きで保持する AudioSampleEntry でない、または `samplesize` が 16 でない場合、`MuxError::EncodeError` を返す
  - 映像トラックのすべてのサンプルエントリーが、このライブラリが型付きで保持する VisualSampleEntry でない場合、`MuxError::EncodeError` を返す
  - 先頭の映像サンプルエントリーの `width` / `height` が全映像サンプルエントリーの最大値でない場合、`MuxError::EncodeError` を返す
  - 映像トラックのすべてのサンプルエントリーで `pasp` の形式を検査し、先頭エントリーに `pasp` があれば `tkhd.width` をピクセルアスペクト比で正規化する。`pasp` の形式が不正な場合はエラーにする
  - 上記の制約違反によるエラーは原則 `MuxError::EncodeError` だが、`elst.media_timescale` の不一致は `MuxError::TimescaleMismatch`、累積時間のオーバーフローは `MuxError::Overflow` になる
  - サンプルエントリーの種別、`samplesize`、`pasp`、先頭映像の最大寸法の制約はメディアセグメント生成時に検査する
  - 音声・字幕トラックの `elst` は構造だけを検査し、`media_time` の意味は検査しない。音声トラックの composition offset と offset edit list の整合も検査しない
  - `pasp` がない場合のコーデック固有の SAR (AVC / HEVC の SPS VUI 等) は扱わない
- wasm の JSON API でも `psshBoxes` / `styp` / `cmaf` を指定できる。`cmaf` に指定できる値は `"cmfc"` だけで、`styp` と `cmaf` は同時に指定できない
- wasm の JSON API は、文字列長 8 MiB とネスト 128 段に加えて配列ごとの要素数を検査し、上限超過は例外にする。`createMediaSegment()` / `createMediaSegmentWithSidx()` に渡す JSON 配列 (`samplesJson`) は全トラック合計 32,768 件、`subsamples`、`unknownBoxes`、`psshBoxes`、各 `kids`、`styp.compatibleBrands`、`metadataBlocks`、各トラックの `edit_list.entries` は 65,535 件までである
- npm パッケージでは WebCodecs の `EncodedVideoChunk` / `EncodedAudioChunk` から fMP4 を生成する `WebCodecsFmp4Muxer` を `@shiguredo/mp4/webcodecs` で提供する
- サンプルエントリーが `Encv` / `Enca` のトラックでは `Sample.encryption_info` の有無と `tenc` の `default_is_protected` を一致させる。`default_is_protected = 1` のトラックでは全サンプルに `Some` が必要で、`iv` の長さは `tenc` の `default_per_sample_iv_size` と一致させる。選択的暗号化 (`default_is_protected = 0` のトラックに `Some`) は拒否する。`kid` / `constant_iv` の切り替えを許可する構成は `Sample` の `encryption_info` の説明を参照
- 暗号化されたサンプルのある `traf` には `senc` / `saiz` / `saio` を書き出す。サンプルごとの SAI (IV とサブサンプル) を持たない場合は `senc` を `SencSamples::CountOnly` で書き出し、`saiz` は `default_sample_info_size` 0 のまま各サンプルの長さ 0 を件数分並べる。SAI がある場合は `SencSampleList` を構築して `SencSamples::PerSample` で書き出し、`saiz` は `SencBox::sample_count()` と `SencBox::aux_info_sizes()` から生成する。`senc` のサブサンプル暗号化フラグは、空でないサブサンプル表を持つサンプルが 1 件でもある場合だけ立て、同じ値を `saiz` の SAI 長の計算に使う。`saio` の offset は `moof` 先頭から `senc` 内の最初の SAI 先頭まで。サンプルごとの SAI がないため `CountOnly` を書き出す場合に、件数が 1,048,576 件を超える場合は `MuxError::EncodeError` を返す
- `Sample.data_offset` は「ファイル全体の絶対位置」ではなく「今回のセグメントの `mdat` payload 領域の先頭からの相対位置」
- 同一セグメント内の同一トラックのサンプルは `data_offset` 昇順で連続配置する必要がある (1 track = 1 traf = 1 trun 前提)
- `composition_time_offset` は `trun` に書くため `i32::MIN..=i32::MAX` の範囲に限られる。負値と `> i32::MAX` の値の混在はエラー
- 映像トラックの全サンプルが `keyframe = false` でも `NoSyncSamples` にはならない (`trun` の `SampleFlags`、`sidx` の SAP 判定、`mfra` の `tfra` エントリー選択、CMAF の空 `stss` を書くかの判定に使われる)
- 新しいサンプルエントリーをエンコードできない場合は、`create_media_segment_metadata()` / `create_media_segment_metadata_with_sidx()` が `MuxError::EncodeError` を返し、内部状態を変更しない
- `mfra_bytes()` は、実際にファイル先頭に配置する init segment を確定させた後で呼ぶこと (tfra の `moof_offset` は init segment のサイズ基準で計算される)

```rust
use shiguredo_mp4::mux::{Fmp4SegmentMuxer, Sample};

let mut muxer = Fmp4SegmentMuxer::new()?;
let segment = muxer.create_media_segment_metadata(&samples)?;
let init_segment = muxer.init_segment_bytes()?;
let mfra = muxer.mfra_bytes()?;
```

## ボックス群 (boxes)

`shiguredo_mp4::boxes` モジュールに全ボックスが定義されている。
各ボックスは `Encode` / `Decode` / `BaseBox` を実装し、フィールドがすべて `pub` なので直接構築・参照できる。

### トップレベルボックス

| ボックス | 説明 |
|---------|------|
| `RootBox` | トップレベルボックスの enum (`Free` / `Mdat` / `Moov` / `Moof` / `Mfra` / `Sidx` / `Unknown`) |
| `FtypBox` | ファイル種別 (`major_brand` / `minor_version` / `compatible_brands`) |
| `MdatBox` | メディアデータ本体 (`payload: Vec<u8>`) |
| `FreeBox` | 空き領域 (`payload: Vec<u8>`) |
| `UnknownBox` | 未知のボックスの受け皿 |
| `Brand` | ブランド定数 (`ISOM` / `ISO2` / `MP41` / `AVC1` / `HEV1` / `HVC1` / `AV01` / `CMFC` / `CMFS` 等) |

### moov ツリー (`boxes_moov_tree`)

| ボックス | 説明 |
|---------|------|
| `MoovBox` | movie ボックス (`mvhd_box` + `trak_boxes` + `mvex_box: Option` + `pssh_boxes` + `unknown_boxes`) |
| `MvhdBox` | movie ヘッダー。`DEFAULT_RATE` / `DEFAULT_VOLUME` / `DEFAULT_MATRIX` 定数あり |
| `TrakBox` | トラック (`tkhd_box` + `edts_box: Option` + `mdia_box`) |
| `TkhdBox` | トラックヘッダー (`track_id` / `duration` / `width` / `height` 等) |
| `EdtsBox` / `ElstBox` / `ElstEntry` | 編集リスト |
| `MdiaBox` | メディア情報 (`mdhd_box` + `hdlr_box` + `minf_box`) |
| `MdhdBox` | メディアヘッダー (`timescale` / `duration` / `language` / `creation_time`) |
| `HdlrBox` | ハンドラー (`HANDLER_TYPE_VIDE` / `HANDLER_TYPE_SOUN` / `HANDLER_TYPE_SUBT` / `HANDLER_TYPE_TEXT` 定数あり) |
| `MinfBox` | メディア情報ボックス (`media_header: Option<MediaHeader>` + `dinf_box` + `stbl_box`) |
| `MediaHeader` | enum (`Smhd` / `Vmhd` / `Sthd` / `Nmhd`) |
| `DinfBox` / `DrefBox` / `UrlBox` | データ参照 (`DinfBox::LOCAL_FILE` 定数あり) |
| `StblBox` | サンプルテーブル |
| `StsdBox` | サンプル説明 (`entries: Vec<SampleEntry>`) |
| `SttsBox` / `SttsEntry` | デコード時間テーブル (`from_sample_deltas()` で構築可能) |
| `CttsBox` / `CttsEntry` | コンポジション時間オフセット |
| `CslgBox` | コンポジション時間シフト |
| `SdtpBox` / `SdtpSampleFlags` | 独立/再利用可能サンプル |
| `StscBox` / `StscEntry` | サンプル-チャンクマッピング |
| `StszBox` | サンプルサイズ。`Fixed { sample_size }` / `Variable { entry_sizes }` の enum |
| `StcoBox` / `Co64Box` | チャンクオフセット (32bit / 64bit)。`Either::A` / `Either::B` で使い分ける |
| `StssBox` | 同期サンプル (不在 = 全サンプル同期) |
| `MvexBox` / `MehdBox` / `TrexBox` | ムービー拡張 (fMP4 用) |
| `EsdsBox` | ES 記述子 (AAC 用) |

### fMP4 ボックス (`boxes_fmp4`)

| ボックス | 説明 |
|---------|------|
| `MoofBox` | ムービーフラグメント (`mfhd_box` + `traf_boxes`) |
| `MfhdBox` | フラグメントヘッダー (`sequence_number`) |
| `TrafBox` | トラックフラグメント (`tfhd_box` + `tfdt_box: Option` + `trun_boxes`) |
| `TfhdBox` | トラックフラグメントヘッダー。`FLAG_BASE_DATA_OFFSET_PRESENT` 等のフラグ定数あり。`default_base_is_moof` / `base_data_offset` / `default_sample_*` フィールド |
| `TfdtBox` | フラグメントデコード時間 (`base_media_decode_time`) |
| `TrunBox` | トラックフラグメントラン (`data_offset: Option<i32>` + `first_sample_flags: Option<SampleFlags>` + `samples: TrunSamples`) |
| `TrunSamples` | `CountOnly(u32)` (サンプルごとのフィールドがない run の件数だけ) / `PerSample(TrunSampleColumns)` (サンプル行の列) |
| `TrunSampleColumns` | `TrunSamples::PerSample` のサンプル行を、存在するフィールドの列だけ保持する。`len()` / `iter()` で件数と各行の `TrunSample` を取得する |
| `TrunSample` | `duration` / `size` / `flags` / `composition_time_offset` (すべて `Option`) |
| `StypBox` | セグメント種別 (`major_brand` / `minor_version` / `compatible_brands`)。`ftyp` と同じ構造で、`SegmentMuxerOptions::styp` からメディアセグメント先頭に書き出せる |
| `SidxBox` / `SidxReference` | セグメントインデックス (DASH 用) |
| `PrftBox` | プロデューサー参照時刻 (version 0 / 1、flags、`reference_track_id` / `ntp_timestamp` / `media_time`) |
| `SsixBox` / `SsixSubsegment` / `SsixRange` | サブセグメントインデックス (レベルごとのバイト範囲) |
| `MfraBox` / `TfraBox` / `TfraEntry` / `MfroBox` | ムービーフラグメントランダムアクセス |

`TrunBox` のフィールドに `Option` を渡すと、対応するフラグが立っていない場合はフィールドが省略される。
サンプル行は `TrunSamples::try_from_rows` で `TrunSample` の列挙から構築する。`try_from_rows` は `Result<TrunSamples>` を返すため、呼び出し側で `?` や `expect` などにより `Result` を扱う。空の列挙と、全行の全フィールドが `None` の行の列挙は `TrunSamples::CountOnly` に正規化する。行間で per-sample フィールドの `Option` 有無が一致しない入力は構築時に `ErrorKind::InvalidInput` を返し、エラー理由に最初の不一致位置とフィールド名を含む。件数が `u32::MAX` を超える入力は構築時に `ErrorKind::InvalidData` を返す。
サンプルごとのフィールドが 1 つもない `trun` と `sample_count` が 0 の `trun` は、decode すると `TrunSamples::CountOnly` で件数だけを持つ。各サンプルの尺・サイズ・フラグは `tfhd`、次いで `trex` の既定値を使い、先頭サンプルのフラグは `first_sample_flags` があればそれを使う。
decode は残りのペイロードに収まることを確認してから、存在する列だけ行数分の領域を確保する。残りのペイロードに収まらない場合、要素数と要素幅から計算した容量を表現できない場合、列の領域を確保できない場合は `ErrorKind::InvalidData` を返す。サンプルごとのフィールドのフラグがない `trun` の `sample_count` は 16,777,216 件までで、超える場合は `ErrorKind::InvalidData` を返す。encode はこの上限を検査しない。
`first_sample_flags` とサンプルごとの `flags` の列は同時に指定できず、encode は `ErrorKind::InvalidInput` を返す。decode は両方のフラグを持つ `trun` を受理し、サンプルごとの `flags` を保持する。
旧 `samples: vec![...]` や `TrunSamples::PerSample(Vec<TrunSample>)` を直接構築・スライス参照・行の直接変更していたコードは、`TrunSamples::try_from_rows` で構築し、`TrunSamples::PerSample(columns)` の `columns.iter()` で行の値を取得し、変更後は再構築する。

### CENC / DRM ボックス (`boxes_cenc`)

| ボックス | 説明 |
|---------|------|
| `PsshBox` | DRM システム固有の初期化データ (`system_id` / `kids` / `data`)。`version` 0 / 1 |
| `SinfBox` | 保護スキームの情報を保持するコンテナ (`frma` + `schm` + `schi`) |
| `FrmaBox` | 保護される前のサンプルエントリーの 4CC (`data_format`) |
| `SchmBox` | 保護スキームの種類とバージョン (`scheme_type` / `scheme_version` / `scheme_uri`) |
| `SchiBox` | 保護スキーム固有の情報を保持するコンテナ (`tenc` + 未知ボックス) |
| `TencBox` | トラック暗号化の既定値 (`default_is_protected` / `default_per_sample_iv_size` / `default_kid` / constant IV / パターン暗号化パラメーター) |
| `SencBox` | サンプルごとの CENC SAI (ISO/IEC 23001-7 7.2.1)。version 0 と flags `0x000002` のみ対応。`subsample_encryption` フィールドでフラグを保持し、IV サイズを `tenc` から受け取る `decode_with_iv_size()` でデコードする。`samples` は `SencSamples`。`sample_count()` でサンプル数、`aux_info_sizes()` で各サンプルの SAI 長を取得する |
| `SencSamples` | `SencBox::samples` の形式。`CountOnly(u32)` は IV もサブサンプルも持たないサンプルの件数だけを保持し、`PerSample(SencSampleList)` はサンプルごとの SAI を保持する。`len()` で件数、`is_empty()` で 0 件かどうかを取得する |
| `SencSampleList` | `SencSamples::PerSample` が保持するサンプルごとの SAI。共通の IV サイズ、連結した IV、サンプルごとのサブサンプル件数 (フラグなしでは各値 0)、連結したサブサンプルを列ごとに保持し、サンプルごとに `Vec` を持たない。`try_from_samples(iv_size, samples)` で構築し、`iter()` で IV とサブサンプルの借用スライスの組を順に取得する。`len()` / `is_empty()` で件数を取得する。IV サイズが 0 / 8 / 16 以外、各サンプルの IV の長さが指定サイズと異なる、サンプル数が `u32` を超える、サブサンプル数が `u16` を超える入力は構築時に `ErrorKind::InvalidInput` を返す |
| `SencSample` | `senc` の 1 サンプル分の SAI (`iv` / `subsamples`)。1 サンプル分の入出力用であり、`SencSampleList::try_from_samples()` に渡して構築する |
| `SaizBox` | SAI のサイズ (ISO/IEC 14496-12 8.7.8)。version 0 固定 |
| `SaioBox` | SAI の位置 (ISO/IEC 14496-12 8.7.9 / 8.8.14)。version 0 / 1 |
| `Subsample` | サブサンプル暗号化の 1 範囲 (`bytes_of_clear_data` / `bytes_of_protected_data`) |
| `SampleEncryptionInfo` | サンプル単位の暗号化情報 (`iv` / `subsamples` / `kid` / `constant_iv`)。`Sample.encryption_info` で使う。`kid: None` / `constant_iv: None` は `tenc` の `default_kid` / `default_constant_iv` を使うことを表す |
| `SbgpBox` / `SbgpEntry` | サンプルとサンプルグループの対応 (ISO/IEC 14496-12 8.9.2)。version 0 / 1 |
| `SgpdBox` / `SgpdEntry` / `SeigEntry` | サンプルグループのエントリー (ISO/IEC 14496-12 8.9.3)。`seig` グループのエントリーが `SeigEntry` で、KID / constant IV / パターン暗号化パラメーターを持つ。version 0 / 1 |

`PsshBox` は `MoovBox::pssh_boxes` に保持され、`Fmp4SegmentMuxer` の `SegmentMuxerOptions::pssh_boxes` から init segment に書き出せる。
`SencBox` は IV サイズを持たないため、`Decode` は常に `ErrorKind::Unsupported` を返す。`tenc` の `default_per_sample_iv_size` (0 / 8 / 16) を渡す `SencBox::decode_with_iv_size(&bytes, iv_size)` を使う。`SencBox::samples` の型は `SencSamples` であり、`SencSamples::CountOnly(u32)` (サンプルごとの SAI を持たない場合の件数だけ) と `SencSamples::PerSample(SencSampleList)` (サンプルごとの SAI) の 2 形式を持つ。KID は持たない。
`SencSampleList` はサンプルごとの IV とサブサンプルを列ごとに連結して保持し、サンプルごとに `Vec` を持たない。`SencSampleList::try_from_samples(iv_size, samples)` で構築し、`iter()` で IV とサブサンプルの借用スライスの組を順に取得する。`len()` / `is_empty()` で件数を取得する。0 件でも IV サイズを保持し、IV サイズが 0 / 8 / 16 以外、各サンプルの IV の長さが指定サイズと異なる、サンプル数が `u32` を超える、サブサンプル数が `u16` を超える入力は構築時に `ErrorKind::InvalidInput` を返す。
`SencBox::sample_count()` はサンプル数を返し、`SencBox::aux_info_sizes()` は各サンプルの SAI 長を返す反復子で、確保を行わない。`PerSample` の SAI 長は `subsample_encryption` が true なら IV サイズ + 2 + 6 × サブサンプル数、false なら IV サイズであり、`CountOnly` は長さ 0 を件数分返す。
`decode_with_iv_size()` は `sample_count` の後の残量を R、`subsample_encryption` が true なら B = IV サイズ + 2、false なら B = IV サイズとして、B = 0 の場合だけ `sample_count` が 0 の箱も含めて `SencSamples::CountOnly` を返す。B > 0 の場合は `sample_count <= R / B` を確認してから各サンプルの IV、件数欄、サブサンプル表を読み、`SencSamples::PerSample` を返す。IV サイズ 0 でフラグが立つ場合も `PerSample` になり、`subsample_count` が 0 のサンプルを保持する。`CountOnly` になる形式の `sample_count` が 1,048,576 を超える入力と、末尾に余分なバイトがある入力は `ErrorKind::InvalidData` を返す。この上限は従来の受理範囲を維持し、宣言件数だけが過大な入力を拒否するための実装上の制限であり、仕様から決まる値ではない。IV、件数欄、サブサンプル表の不足と末尾の余りは `ErrorKind::InvalidData` を返し、入力の件数を使った先行確保や `Vec<SencSample>` の一時構築は行わない。
`SencSamples::CountOnly` のエンコードはサンプル数だけを書き、サンプル数分の走査や確保を行わない。`SencBox::subsample_encryption` が true の場合は書き込み前に `ErrorKind::InvalidInput` を返す。エンコードはこの上限を検査しない。`SencSamples::PerSample` のエンコードは `SencBox::subsample_encryption` に応じて各サンプルの IV とサブサンプル表を書く。false で空でないサブサンプル表がある場合、または IV サイズ 0 かつ false の場合は書き込み前に `ErrorKind::InvalidInput` を返す。
`SencBox::subsample_encryption` は `senc` の flags `0x000002` を保持する。`decode_with_iv_size()` は flags をそのまま保持し、`sample_count` が 0 の箱でもフラグを保持する。エンコードは `subsample_encryption` が `true` なら各サンプルの IV の後に `subsample_count` (16 ビット) を書き、`subsamples` が空でも 0 を書く。`false` なら `subsample_count` を書かず、空でないサブサンプル表があると `ErrorKind::InvalidInput` を返す。デコーダーはサブサンプル数 0 を受理し、エンコードでも 0 をそのまま出力する。これは既存の入出力との互換性のための扱いであり、ISO/IEC 23001-7:2023 9.1 が求める正の値ではない。節番号は将来の改訂で変わる可能性がある。
`SgpdBox` の version 2 と、version 0 で `seig` 以外の `grouping_type` は `ErrorKind::Unsupported` を返す。`seig` 以外のサンプルグループのエントリーは、version 1 の `default_length` / `description_length` で切り出した生バイトとして `SgpdEntry::Unknown` に保持する。
`SgpdBox` は version 1 かつ `grouping_type` が `seig` 以外の場合、固定長・可変長のどちらでも全エントリーの合計を `SgpdBox::MAX_UNKNOWN_ENTRIES` (65,535 件) までに制限し、上限を超える入力は decode で `ErrorKind::InvalidData`、encode で `ErrorKind::InvalidInput` を返す。`seig` には適用しない。この上限は ISO/IEC 14496-12:2022 8.9.4 のフラグメント利用時の `stbl` 内の同一トラック・同一種別の定義数 (65,536 未満) を目安にした本ライブラリ独自の制限であり、規格がすべての `sgpd` に課す上限ではない。`traf` 内の `sgpd` にも適用する。なお、節番号は将来の改訂で変わる可能性がある。
`TrafBox` は `senc` / `saiz` / `saio` / `sbgp` / `sgpd` の型付きフィールドを持たず、`unknown_boxes` に保持する。`Fmp4SegmentDemuxer` がこれらを解釈して `Sample.encryption_info` に反映する。
`sinf` / `tenc` は `EncvBox` / `EncaBox` (`SampleEntry::Encv` / `SampleEntry::Enca`) の `sinf_box` から型付きで参照できる。
`EncvBox` / `EncaBox` のエンコードには `schm` と `schi` 内の `tenc` が必要で、コーデック設定ボックスは `unknown_boxes` に保持される。
`codec_string::from_sample_entry` は `Encv` / `Enca` でも `frma` と `unknown_boxes` から元のコーデック文字列を生成する。
保護ありの `cbcs` の `tenc` は `default_per_sample_iv_size == 0` と 16 バイトの `default_constant_iv` を要求する。`SinfBox` の decode は `ErrorKind::InvalidData`、encode は `ErrorKind::InvalidInput` を返す。保護なしの `cbcs` は `default_per_sample_iv_size == 0` と constant IV なしを維持する。

### サンプルエントリー (`boxes_sample_entry`)

`SampleEntry` は以下の enum:

| variant | ボックス種別 | コーデック |
|---------|-------------|-----------|
| `Avc1(Avc1Box)` | `avc1` | H.264 / AVC |
| `Hev1(Hev1Box)` | `hev1` | H.265 / HEVC (パラメータセット in-band) |
| `Hvc1(Hvc1Box)` | `hvc1` | H.265 / HEVC (パラメータセット out-of-band) |
| `Vp08(Vp08Box)` | `vp08` | VP8 |
| `Vp09(Vp09Box)` | `vp09` | VP9 |
| `Av01(Av01Box)` | `av01` | AV1 |
| `Opus(OpusBox)` | `Opus` | Opus |
| `Mp4a(Mp4aBox)` | `mp4a` | AAC |
| `Flac(FlacBox)` | `fLaC` | FLAC |
| `Stpp(StppBox)` | `stpp` | XML 字幕 (TTML / IMSC) |
| `Wvtt(WvttBox)` | `wvtt` | WebVTT 字幕 |
| `Tx3g(Tx3gBox)` | `tx3g` | 3GPP タイムドテキスト |
| `Encv(EncvBox)` | `encv` | CENC で保護された映像 |
| `Enca(EncaBox)` | `enca` | CENC で保護された音声 |
| `Unknown(UnknownBox)` | - | 未知のサンプルエントリー |

`Mp4FileMuxer` は `Encv` / `Enca` と、同じ 4CC を持つ `Unknown` のサンプルエントリーを拒否します。平文トラックには `Avc1` / `Mp4a` など保護されていないサンプルエントリーを使ってください。

`SampleEntry` のヘルパー:

- `audio_channel_count()` / `audio_sample_rate()` / `audio_sample_size()` - 音声のチャンネル数 / サンプリングレート / ビット深度
- `video_resolution()` - `(幅, 高さ)` を返す

コーデック設定ボックス (`avcC` / `hvcC` / `vpcC` / `av1C` / `dOps` / `dfLa` 等) も同モジュールで提供される。
`Avc1Box` 等の映像系は `VisualSampleEntryFields` (幅・高さ・解像度等)、音声系は `AudioSampleEntryFields` を持つ。

## 補助モジュール

### aux (サンプルテーブルアクセサ)

`StblBox` をラップしてサンプル情報を簡単に取り出すための構造体。

- `SampleTableAccessor<T>`: `new(stbl_box)` / `sample_count()` / `chunk_count()` / `get_sample(NonZeroU32)` / `get_sample_by_timestamp(u64)` / `get_chunk(NonZeroU32)` / `samples()` / `chunks()` / `stbl_box()`
- `SampleAccessor<'a, T>`: `index()` / `duration()` / `timestamp()` / `data_size()` / `data_offset()` / `is_sync_sample()` / `sync_sample()` / `composition_time_offset()` / `chunk()`
- `ChunkAccessor<'a, T>`: `index()` / `offset()` / `sample_entry()` / `sample_entry_index()` / `sample_count()` / `samples()`

`SampleTableAccessor::new()` は stts / stsz / stsc / stco(または co64) / stss / ctts の整合性を検証し、
不整合 (`InconsistentSampleCount` / `FirstChunkIndexIsNotOne` / `ChunkIndicesNotMonotonicallyIncreasing` 等) を
`SampleTableAccessorError` で報告する。

```rust
use shiguredo_mp4::aux::{SampleTableAccessor, SampleAccessor};

let table = SampleTableAccessor::new(&stbl_box)?;
for sample in table.samples() {
    println!(
        "sample {}: ts={}, duration={}, offset={}, size={}",
        sample.index(),
        sample.timestamp(),
        sample.duration(),
        sample.data_offset(),
        sample.data_size(),
    );
}
```

### descriptors (ES 記述子)

`EsDescriptor` / `DecoderConfigDescriptor` / `DecoderSpecificInfo` / `SlConfigDescriptor` を提供。
`OBJECT_TYPE_INDICATION_AUDIO_ISO_IEC_14496_3` (0x40) 等の定数あり。

### docs

- `docs::hybrid_mp4` - OBS の Hybrid MP4 の取り扱い
- `docs::subtitle` - 字幕トラックの取り扱い

## 対応コーデック

- 音声: AAC (`mp4a`) / Opus (`Opus`) / FLAC (`fLaC`)
- 映像: VP8 (`vp08`) / VP9 (`vp09`) / AV1 (`av01`) / H.264 (`avc1`) / H.265 (`hev1`, `hvc1`)
- 字幕: `stpp` / `wvtt` / `tx3g`

## 規格書

- ISO/IEC 14496-1 (MPEG-4 システム)
- ISO/IEC 14496-12 (ISO Base Media File Format)
- ISO/IEC 14496-14 (MP4 ファイル形式)
- ISO/IEC 14496-15 (AVC / HEVC のファイル形式)
- ISO/IEC 14496-30 (Timed Text 系)
- ISO/IEC 23000-19 (CMAF)
- 3GPP TS 26.245 (タイムドテキスト)
- VP Codec ISO Media File Format Binding
- RFC 6386: VP8 Data Format and Decoding Guide
- VP9 Bitstream and Decoding Process Specification
- AV1 Codec ISO Media File Format Binding
- AV1 Bitstream & Decoding Process Specification
- Encapsulation of Opus in ISO Base Media File Format
- Encapsulation of FLAC in ISO Base Media File Format
