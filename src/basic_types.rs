use alloc::{borrow::ToOwned, boxed::Box, format, string::String, vec::Vec};
use core::{
    ops::{BitAnd, Shl, Shr, Sub},
    time::Duration,
};

use crate::{
    Decode, Encode, Error, Result,
    boxes::{FtypBox, RootBox},
};

/// 全てのボックスが実装するトレイト
///
/// 本来なら `Box` という名前が適切だが、それだと標準ライブラリの [`alloc::boxed::Box`] と名前が
/// 衝突してしまうので、それを避けるために `BaseBox` としている
pub trait BaseBox {
    /// ボックスの種別
    fn box_type(&self) -> BoxType;

    /// 未知のボックスかどうか
    ///
    /// 基本的には `false` を返すデフォルト実装のままで問題ないが、
    /// [`UnknownBox`][crate::boxes::UnknownBox] を含む `enum` を定義する場合には、独自の実装が必要となる
    fn is_unknown_box(&self) -> bool {
        false
    }

    /// 子ボックスを走査するイテレーターを返す
    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>>;
}

pub(crate) fn as_box_object<T: BaseBox>(t: &T) -> &dyn BaseBox {
    t
}

/// フルボックスを表すトレイト
pub trait FullBox: BaseBox {
    /// フルボックスのバージョンを返す
    fn full_box_version(&self) -> u8;

    /// フルボックスのフラグを返す
    fn full_box_flags(&self) -> FullBoxFlags;
}

/// MP4 ファイルを表す構造体
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mp4File<B = RootBox> {
    /// MP4 ファイルの先頭に位置する `ftyp` ボックス
    pub ftyp_box: FtypBox,

    /// `ftyp` に続くボックス群
    pub boxes: Vec<B>,
}

impl<B: BaseBox> Mp4File<B> {
    /// ファイル内のトップレベルのボックス群を走査するイテレーターを返す
    pub fn iter(&self) -> impl Iterator<Item = &dyn BaseBox> {
        core::iter::empty()
            .chain(core::iter::once(&self.ftyp_box).map(as_box_object))
            .chain(self.boxes.iter().map(as_box_object))
    }
}

impl<B: BaseBox + Decode> Decode for Mp4File<B> {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;

        let ftyp_box = FtypBox::decode_at(buf, &mut offset)?;

        let mut boxes = Vec::new();
        while offset < buf.len() {
            boxes.push(B::decode_at(buf, &mut offset)?);
        }

        Ok((Self { ftyp_box, boxes }, offset))
    }
}

impl<B: BaseBox + Encode> Encode for Mp4File<B> {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let mut offset = 0;
        offset += self.ftyp_box.encode(&mut buf[offset..])?;
        for b in &self.boxes {
            offset += b.encode(&mut buf[offset..])?;
        }
        Ok(offset)
    }
}

/// [`BaseBox`] に共通のヘッダー
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BoxHeader {
    /// ボックスの種別
    pub box_type: BoxType,

    /// ボックスのサイズ
    ///
    /// 0 以外の値が、このヘッダー自身のバイト数（[`BoxHeader::external_size`]）に満たない場合、
    /// [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    /// 32-bit の `size` フィールドの 1（`BoxSize::U32(1)`）もこれに当たる。
    /// 0（[`BoxSize::VARIABLE_SIZE`] / [`BoxSize::LARGE_VARIABLE_SIZE`]）は
    /// `BoxType::Normal(*b"uuid")` を除いて書き込める。
    /// `box_type` が `BoxType::Normal(*b"uuid")` の場合は、サイズによらず
    /// [`Encode::encode`] が [`crate::ErrorKind::InvalidInput`] を返す。
    pub box_size: BoxSize,
}

impl BoxHeader {
    /// ボックスヘッダーの最小サイズ（バイト数）
    ///
    /// サイズフィールド（4バイト）とボックス種別フィールド（4バイト）で構成される
    pub const MIN_SIZE: usize = 8;

    /// ボックスヘッダーの最大サイズ（バイト数）
    ///
    /// サイズフィールド（4バイト）+ ボックス種別（4バイト）+ largesize（8バイト）+ usertype（16バイト）で構成される
    pub const MAX_SIZE: usize = 4 + 4 + 8 + 16;

    pub(crate) const fn new(box_type: BoxType, box_size: BoxSize) -> Self {
        Self { box_type, box_size }
    }

    pub(crate) const fn new_variable_size(box_type: BoxType) -> Self {
        Self::new(box_type, BoxSize::VARIABLE_SIZE)
    }

    pub(crate) fn finalize_box_size(mut self, box_bytes: &mut [u8]) -> Result<()> {
        if self.box_size != BoxSize::VARIABLE_SIZE {
            return Err(Error::invalid_input(
                "box_size must be VARIABLE_SIZE before finalization",
            ));
        }

        // NOTE: もし `box_bytes.len() < self.external_size()` の場合は後続の `self.encode()` でエラーになる
        let payload_size = box_bytes.len().saturating_sub(self.external_size());
        self.box_size = BoxSize::with_payload_size(self.box_type, payload_size as u64)?;
        if !matches!(self.box_size, BoxSize::U32(_)) {
            // ヘッダーのサイズに変更があると box_bytes 全体のレイアウトが変わってしまうのでエラーにする
            return Err(Error::invalid_input(
                "box payload too large: resulting box size exceeds U32 boundary (4GB), cannot update in-place",
            ));
        }

        // 正しいサイズでヘッダー部分を上書きする
        self.encode(box_bytes)?;

        Ok(())
    }

    /// ヘッダーをエンコードした際のバイト数を返す
    pub fn external_size(self) -> usize {
        self.box_type.external_size() + self.box_size.external_size()
    }

    /// ボックスヘッダーをデコードし、ヘッダーとペイロードスライスを返す
    ///
    /// バッファからボックスヘッダーを読み込み、対応するペイロード部分を抽出する。
    ///
    /// # ボックスサイズ 0 の扱いについて
    ///
    /// MP4 の仕様（ISO/IEC 14496-12）では、32-bit の `size` フィールドが 0 の場合は
    /// 「ファイルの最後まで」を意味する。本実装では、渡された `buf` の末尾までを
    /// ボックス全体として扱い、ヘッダー直後からバッファ末尾までをペイロードとして返す。
    ///
    /// この扱いは [`BoxSize::VARIABLE_SIZE`]（`BoxSize::U32(0)`）に限る。
    /// `size==1` + `largesize==0`（[`BoxSize::LARGE_VARIABLE_SIZE`] / `BoxSize::U64(0)`）は
    /// 仕様上意味が未定義のため、サイズ下限検査（`box_size < header_size`）でエラーとする。
    ///
    /// 親ボックスのペイロード残り（`&payload[offset..]` 等）を `buf` に渡した場合も、
    /// 「末尾」は渡したスライスの末尾を指す。ネストした `size==0` は後続の兄弟ボックスを
    /// 飲み込んで成功し得るため、呼び出し側はファイル末尾のボックスに限って使うこと。
    ///
    /// 前提:
    /// - `buf` がファイル末尾を含む完全なデータである（またはその前提を呼び出し側が保証する）
    /// - ストリーミングやチャンク読み込みには非対応
    ///
    /// ストリーミング対応が必要な場合は、呼び出し側で別途サイズ管理が必要となる。
    pub fn decode_header_and_payload(buf: &[u8]) -> Result<(Self, &[u8])> {
        let (header, header_size) = Self::decode(buf)?;

        let mut box_size = usize::try_from(header.box_size.get())
            .map_err(|_| Error::invalid_data("too large box size"))?;

        if header.box_size == BoxSize::VARIABLE_SIZE {
            box_size = buf.len();
        } else if box_size < header_size {
            // `BoxSize::U64(0)`（largesize=0）もここに落ちる（可変長としては扱わない）
            return Err(Error::invalid_data("box size is smaller than header size"));
        }

        Error::check_buffer_size(box_size, buf)?;

        Ok((header, &buf[header_size..box_size]))
    }
}

impl Encode for BoxHeader {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        // ISO/IEC 14496-12:2015 の 4.2 では、size はヘッダーを含むボックス全体のバイト数で、
        // 32-bit の size の 1 は largesize フィールドを使うことを、0 はボックスがファイルの末尾まで続くことを表す。
        // 0 以外でヘッダー自身の幅に満たない値（32-bit の size の 1 を含む）は正しいボックスのサイズにならないため、拒否する。
        // 検査は、バッファの長さによってエラー種別が変わらないよう、書き込む前に行う。
        // 0（`BoxSize::VARIABLE_SIZE` / `BoxSize::LARGE_VARIABLE_SIZE`）は、ファイル末尾の可変長のボックスや、
        // 後でサイズを確定するヘッダーのために、`BoxType::Normal(*b"uuid")` を除いて書き込めるようにする。
        // なお、ここでの扱いは ISO/IEC 14496-12:2015 の 4.2 と 2022 年版の 4.2.2 に基づくものであり、
        // 将来の改訂で変わる可能性がある。
        let box_size = self.box_size.get();
        let header_size = self.external_size() as u64;
        if box_size != 0 && box_size < header_size {
            return Err(Error::invalid_input(format!(
                "Too small box size: actual={box_size}, expected={header_size} or more"
            )));
        }
        // ISO/IEC 14496-12:2022 の 4.2.2 は、type が uuid のときは必ず 16 バイトの usertype が続くと定めている
        // （2015 年版の 4.2 も同様）。`BoxType::Normal(*b"uuid")` は usertype を持たないヘッダーを
        // 書き出してしまうため、サイズによらず拒否する。
        if self.box_type == BoxType::Normal(*b"uuid") {
            return Err(Error::invalid_input(
                "Box type `uuid` must use BoxType::Uuid with a 16-byte usertype",
            ));
        }

        // ボックスヘッダーのフィールド順は ISO/IEC 14496-12:2022 の 4.2.2 にある
        // `aligned(8) class BoxHeader` の構文に従い、size、type、size が 1 の場合は largesize、
        // type が uuid の場合は usertype の順に書く。将来の改訂で変わる可能性がある。
        let mut offset = 0;

        let large_size = match self.box_size {
            BoxSize::U32(size) => {
                offset += size.encode(&mut buf[offset..])?;
                None
            }
            BoxSize::U64(size) => {
                offset += 1u32.encode(&mut buf[offset..])?;
                Some(size)
            }
        };

        match self.box_type {
            BoxType::Normal(ty) => {
                offset += ty.encode(&mut buf[offset..])?;
            }
            BoxType::Uuid(_) => {
                offset += b"uuid".encode(&mut buf[offset..])?;
            }
        }

        if let Some(large_size) = large_size {
            offset += large_size.encode(&mut buf[offset..])?;
        }

        // type が uuid の場合は usertype を largesize の後ろに書く
        if let BoxType::Uuid(ty) = self.box_type {
            offset += ty.encode(&mut buf[offset..])?;
        }

        Ok(offset)
    }
}

impl Decode for BoxHeader {
    #[track_caller]
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;

        let box_size = u32::decode_at(buf, &mut offset)?;
        Error::check_buffer_size(offset + 4, buf)?;

        let mut box_type = [0; 4];
        box_type.copy_from_slice(&buf[offset..offset + 4]);
        offset += 4;

        // ボックスヘッダーのフィールド順は ISO/IEC 14496-12:2022 の 4.2.2 にある
        // `aligned(8) class BoxHeader` の構文に従い、size、type、size が 1 の場合は largesize、
        // type が uuid の場合は usertype の順に読む。将来の改訂で変わる可能性がある。
        let box_size = if box_size == 1 {
            let size = u64::decode_at(buf, &mut offset)?;
            BoxSize::U64(size)
        } else {
            BoxSize::U32(box_size)
        };

        let box_type = if box_type == *b"uuid" {
            Error::check_buffer_size(offset + 16, buf)?;

            let mut uuid = [0; 16];
            uuid.copy_from_slice(&buf[offset..offset + 16]);
            offset += 16;
            BoxType::Uuid(uuid)
        } else {
            BoxType::Normal(box_type)
        };

        if box_size.get() != 0
            && box_size.get() < (box_size.external_size() + box_type.external_size()) as u64
        {
            return Err(Error::invalid_input(format!(
                "Too small box size: actual={}, expected={} or more",
                box_size.get(),
                box_size.external_size() + box_type.external_size()
            )));
        }

        Ok((Self { box_type, box_size }, offset))
    }
}

/// [`FullBox`] に共通のヘッダー
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FullBoxHeader {
    /// バージョン
    pub version: u8,

    /// フラグ
    pub flags: FullBoxFlags,
}

impl FullBoxHeader {
    /// フルボックスへの参照を受け取って、対応するヘッダーを作成する
    pub fn from_box<B: FullBox>(b: &B) -> Self {
        Self {
            version: b.full_box_version(),
            flags: b.full_box_flags(),
        }
    }
}

impl Encode for FullBoxHeader {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let mut offset = 0;
        offset += self.version.encode(&mut buf[offset..])?;
        offset += self.flags.encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for FullBoxHeader {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;
        let version = u8::decode_at(buf, &mut offset)?;
        let flags = FullBoxFlags::decode_at(buf, &mut offset)?;
        Ok((Self { version, flags }, offset))
    }
}

/// [`FullBox`] のヘッダー部分に含まれるビットフラグ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FullBoxFlags(u32);

impl FullBoxFlags {
    /// 空のビットフラグを作成する
    pub const fn empty() -> Self {
        Self(0)
    }

    /// [`u32`] を受け取って、対応するビットフラグを作成する
    pub const fn new(flags: u32) -> Self {
        Self(flags)
    }

    /// `(ビット位置、フラグがセットされているかどうか)` のイテレーターを受け取って、対応するビットフラグを作成する
    ///
    /// ビット位置が `u32` の型幅（32 bit）以上の場合、そのビットは 0 として無視する。
    /// 同じビット位置が複数回渡された場合は OR で合成される（冪等）。
    pub fn from_flags<I>(iter: I) -> Self
    where
        I: IntoIterator<Item = (usize, bool)>,
    {
        let flags: u32 = iter
            .into_iter()
            .filter(|x| x.1 && x.0 < u32::BITS as usize)
            .map(|x| 1u32 << x.0)
            .fold(0u32, |acc, bit| acc | bit);
        Self(flags)
    }

    /// このビットフラグに対応する [`u32`] 値を返す
    pub const fn get(self) -> u32 {
        self.0
    }

    /// 指定されたビット位置のフラグがセットされているかどうかを判定する
    ///
    /// ビット位置が `u32` の型幅（32 bit）以上の場合は常に `false` を返す。
    pub const fn is_set(self, i: usize) -> bool {
        if i >= u32::BITS as usize {
            return false;
        }
        (self.0 & (1u32 << i)) != 0
    }
}

impl Encode for FullBoxFlags {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        self.0.to_be_bytes()[1..].encode(buf)
    }
}

impl Decode for FullBoxFlags {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        Error::check_buffer_size(3, buf)?;
        let mut full_buf = [0; 4];
        full_buf[1..].copy_from_slice(&buf[..3]);
        Ok((Self(u32::from_be_bytes(full_buf)), 3))
    }
}

/// [`BaseBox`] のサイズ
///
/// ボックスのサイズは原則として、ヘッダー部分とペイロード部分のサイズを足した値となる。
/// ただし、MP4 ファイルの末尾にあるボックスについては 32-bit の `size` を 0
/// （[`BoxSize::VARIABLE_SIZE`]）とすることで、ペイロードが可変長（追記可能）なボックスとして
/// 扱うことが可能となっている。デコード時の末尾拡張は [`BoxHeader::decode_header_and_payload`]
/// が行い、`size==1` + `largesize==0`（[`BoxSize::LARGE_VARIABLE_SIZE`]）は可変長としては扱わない。
///
/// 仕様上、ボックスヘッダーの `size` フィールドが 1 のときは 32-bit サイズを 64-bit の
/// `largesize` フィールドで拡張表現する（ISO/IEC 14496-12:2022 の 4.2.2 の
/// `aligned(8) class BoxHeader` を参照）。仕様の `BoxHeader` クラスのフィールドは `size`、`type`、
/// `size` が 1 の場合は `largesize`、`type` が `uuid` の場合は `usertype` の順に並ぶ。
/// 将来の改訂で変わる可能性がある。
/// Rust 側では size の符号化の分岐を `BoxSize` の variant で、type が `uuid` かどうかを
/// `BoxType` の variant で区別する
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BoxSize {
    /// 32-bit の `size` フィールドで表される場合
    U32(u32),

    /// `size==1` として 64-bit の `largesize` フィールドが後続する場合
    U64(u64),
}

impl BoxSize {
    /// ファイル末尾に位置する可変長のボックスを表すための特別な値（32-bit `size==0`）
    ///
    /// [`BoxHeader`] の `Decode` は値として許容するだけであり、バッファ末尾までの拡張は
    /// [`BoxHeader::decode_header_and_payload`] が行う。
    pub const VARIABLE_SIZE: Self = Self::U32(0);

    /// エンコード用の特別な値（`size==1` + `largesize==0`）。64-bit サイズ符号化でヘッダー幅を確保する
    ///
    /// 後でサイズを確定するヘッダーとして [`BoxHeader`] の encode で書き込むための値であり、
    /// 完成したボックスのサイズではない。`BoxType::Normal(*b"uuid")` の場合は書き込めない。
    /// [`UnknownBox`][crate::boxes::UnknownBox] の `box_size` に指定すると、
    /// [`Encode::encode`] は [`crate::ErrorKind::InvalidInput`] を返す。
    ///
    /// デコードでは [`BoxHeader::decode_header_and_payload`] が可変長としては扱わずエラーにする
    /// （詳細は同関数のドキュメントを参照）。
    pub const LARGE_VARIABLE_SIZE: Self = Self::U64(0);

    /// ボックス種別とペイロードサイズを受け取って、対応する [`BoxSize`] インスタンスを作成する
    ///
    /// 32-bit の `size` フィールドを使うヘッダーを加えた総サイズが `u32` に収まる場合は [`BoxSize::U32`] を返す。
    /// 収まらない場合は、64-bit の `largesize` フィールドの 8 バイトも加えた総サイズを [`BoxSize::U64`] で返す。
    ///
    /// 総サイズが `u64` に収まらない場合は [`crate::ErrorKind::InvalidInput`] を返す。
    pub fn with_payload_size(box_type: BoxType, payload_size: u64) -> Result<Self> {
        // ISO/IEC 14496-12:2015 の 4.2 では、size はヘッダーを含むボックス全体のバイト数で、
        // size が 1 のときは実際のサイズを 64-bit の largesize フィールドに置く。
        // どちらの加算も、飽和やラップで別のサイズを返さないよう検査する。
        // なお、ここでの扱いは ISO/IEC 14496-12:2015 に基づくものであり、将来の改訂で変わる可能性がある。
        let compact_header_size = 4 + box_type.external_size() as u64;
        let size = payload_size
            .checked_add(compact_header_size)
            .ok_or_else(|| {
                Error::invalid_input(format!(
                    "Box size overflows u64: payload_size={payload_size}, header_size={compact_header_size}"
                ))
            })?;
        if let Ok(size) = u32::try_from(size) {
            return Ok(Self::U32(size));
        }

        // largesize フィールドの 8 バイトの分だけヘッダーが増えるため、総サイズに 8 を足す
        let size = size.checked_add(8).ok_or_else(|| {
            Error::invalid_input(format!(
                "Box size overflows u64 with largesize: payload_size={payload_size}, header_size={}",
                compact_header_size + 8
            ))
        })?;
        Ok(Self::U64(size))
    }

    /// ボックスのサイズの値を取得する
    pub const fn get(self) -> u64 {
        match self {
            BoxSize::U32(v) => v as u64,
            BoxSize::U64(v) => v,
        }
    }

    /// [`BoxHeader`] 内のサイズフィールドをエンコードする際に必要となるバイト数を返す
    pub const fn external_size(self) -> usize {
        match self {
            BoxSize::U32(_) => 4,
            BoxSize::U64(_) => 4 + 8,
        }
    }
}

/// [`BaseBox`] の種別
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BoxType {
    /// 四文字で表現される通常のボックス種別
    ///
    /// `uuid` の種別は [`BoxType::Uuid`] で表す。`BoxType::Normal(*b"uuid")` は構築できるが、
    /// usertype を持たない `uuid` のヘッダーを書き出さないよう、`BoxHeader` と
    /// [`crate::boxes::UnknownBox`] の [`crate::Encode::encode`] は
    /// [`crate::ErrorKind::InvalidInput`] を返す。
    Normal([u8; 4]),

    /// UUID 形式のボックス種別
    Uuid([u8; 16]),
}

impl BoxType {
    /// 種別を表すバイト列を返す
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            BoxType::Normal(ty) => &ty[..],
            BoxType::Uuid(ty) => &ty[..],
        }
    }

    /// [`BoxHeader`] 内のボックス種別フィールドをエンコードする際に必要となるバイト数を返す
    pub const fn external_size(self) -> usize {
        if matches!(self, Self::Normal(_)) {
            4
        } else {
            4 + 16
        }
    }

    /// 自分が `expected` と同じ種別であるかをチェックする
    pub fn expect(self, expected: Self) -> Result<()> {
        if self == expected {
            Ok(())
        } else {
            Err(Error::invalid_data(format!(
                "Expected box type `{expected}`, but got `{self}`"
            )))
        }
    }
}

impl core::fmt::Debug for BoxType {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            BoxType::Normal(ty) => {
                if let Ok(ty) = core::str::from_utf8(ty) {
                    f.debug_tuple("BoxType").field(&ty).finish()
                } else {
                    f.debug_tuple("BoxType").field(ty).finish()
                }
            }
            BoxType::Uuid(ty) => f.debug_tuple("BoxType").field(ty).finish(),
        }
    }
}

impl core::fmt::Display for BoxType {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if let BoxType::Normal(ty) = self
            && let Ok(ty) = core::str::from_utf8(&ty[..])
        {
            return write!(f, "{ty}");
        }
        write!(f, "{:?}", self.as_bytes())
    }
}

/// MP4 ファイル内で使われる時刻形式（1904/1/1 からの経過秒数）
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mp4FileTime(u64);

impl Mp4FileTime {
    /// 1904/1/1 からの経過秒数を引数にとって [`Mp4FileTime`] インスタンスを作成する
    pub const fn from_secs(secs: u64) -> Self {
        Self(secs)
    }

    /// 1904/1/1 からの経過秒数を返す
    pub const fn as_secs(self) -> u64 {
        self.0
    }

    /// UNIX EPOCH (1970-01-01 00:00:00 UTC) を起点とした経過時間を受け取って、対応する [`Mp4FileTime`] インスタンスを作成する
    pub const fn from_unix_time(unix_time: Duration) -> Self {
        let delta = 2082844800; // 1904/1/1 から 1970/1/1 までの経過秒数
        let unix_time_secs = unix_time.as_secs();
        Self::from_secs(unix_time_secs + delta)
    }
}

/// 固定小数点数
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FixedPointNumber<I, F = I> {
    /// 整数部
    pub integer: I,

    /// 小数部
    pub fraction: F,
}

impl<I, F> FixedPointNumber<I, F> {
    /// 整数部と小数部を受け取って固定小数点数を返す
    pub const fn new(integer: I, fraction: F) -> Self {
        Self { integer, fraction }
    }
}

impl<I: Encode, F: Encode> Encode for FixedPointNumber<I, F> {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let mut offset = 0;
        offset += self.integer.encode(&mut buf[offset..])?;
        offset += self.fraction.encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl<I: Decode, F: Decode> Decode for FixedPointNumber<I, F> {
    #[track_caller]
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;
        let integer = I::decode_at(buf, &mut offset)?;
        let fraction = F::decode_at(buf, &mut offset)?;
        Ok((Self { integer, fraction }, offset))
    }
}

/// null 終端の UTF-8 文字列
///
/// [`Default`] の実装は空文字列を返し、[`Self::EMPTY`] と同値になる。
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Utf8String(String);

impl Utf8String {
    /// 空文字列
    ///
    /// [`Self::default()`] と同値
    pub const EMPTY: Self = Utf8String(String::new());

    /// 終端の null を含まない文字列を受け取って [`Utf8String`] インスタンスを作成する
    ///
    /// 引数の文字列内の null 文字が含まれている場合には [`None`] が返される
    pub fn new(s: &str) -> Option<Self> {
        if s.as_bytes().contains(&0) {
            return None;
        }
        Some(Self(s.to_owned()))
    }

    /// このインスタンスが保持する、null 終端部分を含まない文字列を返す
    pub fn get(&self) -> &str {
        &self.0
    }

    /// このインスタンスを、null 終端部分を含むバイト列へと変換する
    pub fn into_null_terminated_bytes(self) -> Vec<u8> {
        let mut v = self.0.into_bytes();
        v.push(0);
        v
    }
}

impl Encode for Utf8String {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        let mut offset = 0;
        offset += self.0.as_bytes().encode(&mut buf[offset..])?;
        offset += 0u8.encode(&mut buf[offset..])?;
        Ok(offset)
    }
}

impl Decode for Utf8String {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let mut offset = 0;
        let mut bytes = Vec::new();

        while offset < buf.len() {
            if buf[offset] == 0 {
                offset += 1;
                break;
            }
            bytes.push(buf[offset]);
            offset += 1;
        }

        if offset == 0 || (offset > 0 && buf[offset - 1] != 0) {
            return Err(Error::invalid_input("Null-terminated string not found"));
        }

        let s = String::from_utf8(bytes).map_err(|e| {
            Error::invalid_input(format!("Invalid UTF-8 string: {:?}", e.as_bytes()))
        })?;

        Ok((Self(s), offset))
    }
}

/// `A` か `B` のどちらかの値を保持する列挙型
///
/// 各 variant は保持する型引数以外に意味を持たない汎用ラッパーで、
/// 具体的な用途は利用側の型定義（例: [`crate::boxes::StblBox::stco_or_co64_box`]）が決める
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Either<A, B> {
    /// 型引数 `A` に対応する variant
    A(A),

    /// 型引数 `B` に対応する variant
    B(B),
}

impl<A: BaseBox, B: BaseBox> Either<A, B> {
    fn inner_box(&self) -> &dyn BaseBox {
        match self {
            Self::A(x) => x,
            Self::B(x) => x,
        }
    }
}

impl<A: BaseBox, B: BaseBox> BaseBox for Either<A, B> {
    fn box_type(&self) -> BoxType {
        self.inner_box().box_type()
    }

    fn is_unknown_box(&self) -> bool {
        self.inner_box().is_unknown_box()
    }

    fn children<'a>(&'a self) -> Box<dyn 'a + Iterator<Item = &'a dyn BaseBox>> {
        self.inner_box().children()
    }
}

/// 任意のビット数の非負の整数を表現するための型
///
/// - `T`: 数値の内部的な型。 最低限 `BITS` 分の数値を表現可能な型である必要がある。
/// - `BITS`: 数値のビット数
/// - `OFFSET`: 一つの `T` に複数の [`Uint`] 値がパックされる場合の、この数値のオフセット位置（ビット数）
///
/// 本型の不変条件として、保持する値は常に `BITS` ビットで表現できる範囲
/// （`0..=2^BITS - 1`）に収まっている必要がある。
/// [`Uint::from_bits()`] 経由で作られた値は常にこの条件を満たすが、
/// [`Uint::new()`] は検証しないため、呼び出し側が範囲を保証すること。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Uint<T, const BITS: u32, const OFFSET: u32 = 0>(T);

impl<T, const BITS: u32, const OFFSET: u32> Uint<T, BITS, OFFSET> {
    /// 指定された数値を受け取ってインスタンスを作成する
    ///
    /// `v` は `BITS` ビットで表現できる範囲（`0..=2^BITS - 1`）に収まっている必要がある。
    /// 収まらない値を渡した場合、[`Uint::to_bits()`] が隣接フィールドのビットを侵食するなど
    /// 不正なエンコード結果になるため、呼び出し側が範囲を保証すること。
    pub const fn new(v: T) -> Self {
        Self(v)
    }

    /// このインスタンスが表現する整数値を返す
    pub fn get(self) -> T {
        self.0
    }
}

impl<T, const BITS: u32, const OFFSET: u32> Uint<T, BITS, OFFSET>
where
    T: Shr<u32, Output = T>
        + Shl<u32, Output = T>
        + BitAnd<Output = T>
        + Sub<Output = T>
        + From<u8>,
{
    /// `T` が保持するビット列の `OFFSET` 位置から `BITS` 分のビット列に対応する整数値を返す
    pub fn from_bits(v: T) -> Self {
        Self((v >> OFFSET) & ((T::from(1) << BITS) - T::from(1)))
    }

    /// このインスタンスに対応する `T` 内のビット列を返す
    ///
    /// なお `OFFSET` が `0` の場合には、このメソッドは [`Uint::get()`] と等価である
    ///
    /// 保持する値が `BITS` ビットに収まっていない場合（[`Uint::new()`] に範囲外の値を
    /// 渡した場合など）、ビット列が隣接フィールドを侵食するなど不正な結果になるため、
    /// 呼び出し側が不変条件（本構造体のドキュメントを参照）を保証すること。
    pub fn to_bits(self) -> T {
        self.0 << OFFSET
    }
}

impl<T, const OFFSET: u32> Uint<T, 1, OFFSET>
where
    T: From<u8> + Eq,
{
    /// このインスタンスの値を対応する boolean 値に変換する
    pub fn as_bool(self) -> bool {
        self.get() != T::from(0)
    }
}

impl<T, const OFFSET: u32> From<bool> for Uint<T, 1, OFFSET>
where
    T: From<bool>,
{
    fn from(value: bool) -> Self {
        Self::new(T::from(value))
    }
}

/// [`crate::boxes::MdhdBox::language`] 用の 3 文字言語コード
///
/// 各バイトは `0x60..=0x7F` の範囲に収まる必要がある
/// （ISO/IEC 14496-12 の `unsigned int(5)[3]` パック規約に由来）。
/// この規約は「各文字を `char - 0x60` した値を 5 ビットにパックする」と定めており、
/// `0x60..=0x7F` の外側の値を受理してしまうと encode 時に隣接ビットを破壊するため
/// [`Self::new`] / [`Self::from_ascii`] で入り口で弾く。
///
/// 一方、ISO-639-2/T が定義する文字集合（`a-z`）まで絞る厳格化は行わない。
/// `0x7B..=0x7F`（`{|}~<DEL>`）などは 5 ビット的には有効に符号化できるため、
/// エンコーダとして書ける MP4 は受理する。プレイヤーが表示できるかは呼び出し側の責任。
///
/// なお本ライブラリの [`crate::boxes::MdhdBox::decode`] は 5 ビットマスクで
/// 防御的に読み取るため、decode 直後の値は必ず `0x60..=0x7F` に収まる。
/// したがって decode 結果を [`Self::new`] に通す経路（crate 内の `expect`）は
/// 理論上必ず `Some` を返す。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LanguageCode([u8; 3]);

impl LanguageCode {
    /// 未定義言語（`*b"und"`）
    ///
    /// ISO 639-2 で「未定義」を意味する 3 文字コード。
    ///
    /// なお本型は「未指定」と「利用者が明示的に `und` を指定」を型上で区別しない。
    /// 両者は同じ値になる。将来この区別が必要になった場合は
    /// [`crate::mux::TrackMetadata::language`] の型を `Option<LanguageCode>` に変える
    /// 破壊的変更を伴うため、その時点で改めて設計する
    pub const UNDEFINED: Self = Self(*b"und");

    /// 3 バイト配列から作る
    ///
    /// 各バイトが `0x60..=0x7F` の範囲外なら [`None`] を返す
    pub fn new(code: [u8; 3]) -> Option<Self> {
        if code.iter().all(|&b| (0x60..=0x7F).contains(&b)) {
            Some(Self(code))
        } else {
            None
        }
    }

    /// 3 バイトの文字列から作る（例: `"eng"`, `"jpn"`）
    ///
    /// 受理するのは各バイトが `0x60..=0x7F` の範囲に収まる 3 バイトの文字列だけである。
    /// ASCII 全域を受理するわけではない（大文字 `"ENG"` のように範囲外のバイトを含む場合は
    /// [`None`] を返す）。バイト長が 3 でない場合（マルチバイト UTF-8 の 1 文字などを含む）も
    /// [`None`] を返す。
    ///
    /// 命名は「ISO/IEC 14496-12 の unsigned int(5)\[3\] パック用の ASCII サブセット」の意で、
    /// ASCII 全域受理を意味しない。
    pub fn from_ascii(s: &str) -> Option<Self> {
        let bytes = s.as_bytes();
        if bytes.len() != 3 {
            return None;
        }
        Self::new([bytes[0], bytes[1], bytes[2]])
    }

    /// 内部の 3 バイト配列を返す
    pub const fn as_bytes(self) -> [u8; 3] {
        self.0
    }
}

impl Default for LanguageCode {
    fn default() -> Self {
        Self::UNDEFINED
    }
}

impl core::fmt::Debug for LanguageCode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // 内部の 3 バイトは常に `0x60..=0x7F`（ASCII サブセット）に収まるため
        // `from_utf8` は基本的に成功する。防御的に失敗時はバイト列で表示する
        if let Ok(s) = core::str::from_utf8(&self.0) {
            f.debug_tuple("LanguageCode").field(&s).finish()
        } else {
            f.debug_tuple("LanguageCode").field(&self.0).finish()
        }
    }
}

impl core::fmt::Display for LanguageCode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if let Ok(s) = core::str::from_utf8(&self.0) {
            return write!(f, "{s}");
        }
        write!(f, "{:?}", self.0)
    }
}

/// トラックの種類を表す列挙型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackKind {
    /// 音声トラック
    Audio,

    /// 映像トラック
    Video,

    /// 字幕トラック
    ///
    /// ISO/IEC 14496-30 の `stpp` / `wvtt` や 3GPP TS 26.245 の `tx3g` などの
    /// Timed Text 系サンプルエントリーを持つトラックを表す。
    /// 対応するハンドラー種別は `subt`（`stpp` 用）または `text`（`wvtt` / `tx3g` 用）で、
    /// どちらもこのバリアントにマップされる。
    Subtitle,
}

/// [ISO/IEC 14496-12] Sample Flags
///
/// fMP4 で使用されるサンプルフラグ（32 ビット）。
/// TrexBox, TfhdBox, TrunBox で使用される。
///
/// ビットレイアウト:
/// - ビット 31-28: reserved (4 bits)
/// - ビット 27-26: is_leading (2 bits)
/// - ビット 25-24: sample_depends_on (2 bits)
/// - ビット 23-22: sample_is_depended_on (2 bits)
/// - ビット 21-20: sample_has_redundancy (2 bits)
/// - ビット 19-17: sample_padding_value (3 bits)
/// - ビット 16: sample_is_non_sync_sample (1 bit)
/// - ビット 15-0: sample_degradation_priority (16 bits)
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SampleFlags(u32);

impl SampleFlags {
    /// 空のサンプルフラグを作成する
    pub const fn empty() -> Self {
        Self(0)
    }

    /// [`u32`] を受け取って、対応するサンプルフラグを作成する
    pub const fn new(flags: u32) -> Self {
        Self(flags)
    }

    /// このサンプルフラグに対応する [`u32`] 値を返す
    pub const fn get(self) -> u32 {
        self.0
    }

    /// is_leading フィールドを取得する（2 bits、ビット 27-26）
    pub const fn is_leading(self) -> u8 {
        ((self.0 >> 26) & 0b11) as u8
    }

    /// sample_depends_on フィールドを取得する（2 bits、ビット 25-24）
    pub const fn sample_depends_on(self) -> u8 {
        ((self.0 >> 24) & 0b11) as u8
    }

    /// sample_is_depended_on フィールドを取得する（2 bits、ビット 23-22）
    pub const fn sample_is_depended_on(self) -> u8 {
        ((self.0 >> 22) & 0b11) as u8
    }

    /// sample_has_redundancy フィールドを取得する（2 bits、ビット 21-20）
    pub const fn sample_has_redundancy(self) -> u8 {
        ((self.0 >> 20) & 0b11) as u8
    }

    /// sample_padding_value フィールドを取得する（3 bits、ビット 19-17）
    pub const fn sample_padding_value(self) -> u8 {
        ((self.0 >> 17) & 0b111) as u8
    }

    /// sample_is_non_sync_sample フィールドを取得する（1 bit、ビット 16）
    pub const fn sample_is_non_sync_sample(self) -> bool {
        ((self.0 >> 16) & 1) != 0
    }

    /// sample_degradation_priority フィールドを取得する（16 bits、ビット 15-0）
    pub const fn sample_degradation_priority(self) -> u16 {
        (self.0 & 0xFFFF) as u16
    }

    /// 各フィールドからサンプルフラグを構築する
    pub const fn from_fields(
        is_leading: u8,
        sample_depends_on: u8,
        sample_is_depended_on: u8,
        sample_has_redundancy: u8,
        sample_padding_value: u8,
        sample_is_non_sync_sample: bool,
        sample_degradation_priority: u16,
    ) -> Self {
        let flags = ((is_leading as u32 & 0b11) << 26)
            | ((sample_depends_on as u32 & 0b11) << 24)
            | ((sample_is_depended_on as u32 & 0b11) << 22)
            | ((sample_has_redundancy as u32 & 0b11) << 20)
            | ((sample_padding_value as u32 & 0b111) << 17)
            | ((sample_is_non_sync_sample as u32) << 16)
            | (sample_degradation_priority as u32);
        Self(flags)
    }
}

impl Encode for SampleFlags {
    fn encode(&self, buf: &mut [u8]) -> Result<usize> {
        self.0.encode(buf)
    }
}

impl Decode for SampleFlags {
    fn decode(buf: &[u8]) -> Result<(Self, usize)> {
        let (flags, size) = u32::decode(buf)?;
        Ok((Self(flags), size))
    }
}
