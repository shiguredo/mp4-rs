//! MP4 ファイルのボックス構造を JSON に変換する WebAssembly のサンプル
//!
//! ブラウザーの JavaScript から呼び出す FFI 関数を公開する。入力バッファーは呼び出し側が
//! 確保・解放し、このクレートは長さと NULL を検証してから参照する。

use shiguredo_mp4::{BaseBox, Decode, Mp4File, boxes::RootBox};

/// 入力として受け付ける 1 ファイルの最大バイト数 (64 MiB)
///
/// このサンプルでは 1 ファイル分の JavaScript の `ArrayBuffer` と Wasm の入力 `Vec` の
/// データ長を合計 128 MiB 以内にするための入力制限である。
/// ISO/IEC 14496-12:2022 の 4.2.2 が定めるボックスサイズとは別の制限であり、解析結果や
/// 出力を含む総メモリの上限でも、領域の確保が成功することの保証でもない。
const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;

/// `i32` の長さを入力上限で検査し、範囲内なら `usize` に変換する
///
/// 負値と `MAX_INPUT_BYTES` を超える値は `None` を返す。
fn checked_len(len: i32) -> Option<usize> {
    // `usize::try_from` は負値で失敗するため、負値はここで拒否される。
    let len = usize::try_from(len).ok()?;
    (len <= MAX_INPUT_BYTES).then_some(len)
}

#[derive(Debug)]
struct BoxInfo {
    pub ty: String,
    pub unknown: Option<bool>,
    pub children: Vec<Self>,
}

impl BoxInfo {
    fn new(b: &dyn BaseBox) -> Self {
        Self {
            ty: b.box_type().to_string(),
            unknown: b.is_unknown_box().then_some(true),
            children: b.children().map(Self::new).collect(),
        }
    }
}

impl nojson::DisplayJson for BoxInfo {
    fn fmt(&self, f: &mut nojson::JsonFormatter<'_, '_>) -> std::fmt::Result {
        f.object(|f| {
            f.member("type", &self.ty)?;
            if let Some(unknown) = self.unknown {
                f.member("unknown", unknown)?;
            }
            if !self.children.is_empty() {
                f.member("children", &self.children)?;
            }
            Ok(())
        })
    }
}

/// 入力の MP4 バイト列をデコードし、JSON またはエラー文字列を格納した新しいハンドルを返す
///
/// 長さが負値または `MAX_INPUT_BYTES` を超える場合は、入力バッファーを参照せずに NULL を
/// 返す。長さが 0 の場合はポインタによらず空の入力をデコードし、正の長さで `bytes` が NULL の
/// 場合も NULL を返す。有効な入力のデコードに失敗した場合は、エラー文字列を格納した非 NULL の
/// ハンドルを返す。
///
/// 戻り値は [`vec_offset`] / [`vec_len`] で参照し、[`free_vec`] で 1 回だけ解放すること。
///
/// # Safety
///
/// `bytes_len` が 1 以上 `MAX_INPUT_BYTES` 以下かつ `bytes` が NULL でない場合、`bytes` は
/// 呼び出し中に変更されない単一の割り当て内の初期化済み領域を指し、その先頭から
/// `bytes_len` バイトを読み出せる必要がある。`bytes_len` が 0 または範囲外の場合、および
/// 正の長さで `bytes` が NULL の場合は `bytes` を参照しない。
#[unsafe(no_mangle)]
pub unsafe fn dump(bytes: *const u8, bytes_len: i32) -> *mut Vec<u8> {
    // 長さが不正な場合は、スライスを生成する前に拒否する。
    let Some(len) = checked_len(bytes_len) else {
        return std::ptr::null_mut();
    };

    // 長さ 0 の入力はポインタによらず空のスライスとして扱う。NULL ポインタのときも
    // `from_raw_parts` を呼ばないため、その安全性の前提を満たす。
    let input: &[u8] = if len == 0 {
        &[]
    } else if bytes.is_null() {
        // 正の長さで NULL の場合は参照を生成せずに拒否する。
        return std::ptr::null_mut();
    } else {
        // SAFETY: `bytes_len` が 1 以上 `MAX_INPUT_BYTES` 以下で `bytes` が非 NULL であることは
        // ここまでで確認済みであり、呼び出し側が保証する `len` バイトの初期化済み領域を
        // 読み出せる。
        unsafe { std::slice::from_raw_parts(bytes, len) }
    };

    let json = match Mp4File::<RootBox>::decode(input) {
        Ok((mp4, _)) => {
            let infos = mp4.iter().map(BoxInfo::new).collect::<Vec<_>>();
            nojson::json(|f| {
                f.set_indent_size(2);
                f.set_spacing(true);
                f.value(&infos)
            })
            .to_string()
        }
        Err(e) => e.to_string(),
    };

    Box::into_raw(Box::new(json.into_bytes()))
}

/// ハンドルが保持するバッファーの先頭ポインタを返す
///
/// `v` が NULL の場合は NULL を返す。返したポインタは `v` を解放した後は参照できない。
///
/// # Safety
///
/// `v` は NULL またはこのインスタンスの [`allocate_vec`] や [`dump`] が返した未解放の
/// ハンドルでなければならない。また、呼び出し中に他の処理と同時に同じハンドルへアクセスしては
/// ならない。
#[unsafe(no_mangle)]
pub unsafe fn vec_offset(v: *mut Vec<u8>) -> *mut u8 {
    // NULL の判定は参照を生成する前に行う。
    if v.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: `v` が非 NULL の未解放ハンドルであることは呼び出し側の契約を満たしている。
    unsafe { &mut *v }.as_mut_ptr()
}

/// ハンドルが保持するバッファーの長さを返す
///
/// `v` が NULL の場合は `-1` を返す。長さが `i32` に収まらない場合も `-1` を返す。
///
/// # Safety
///
/// `v` は NULL またはこのインスタンスの [`allocate_vec`] や [`dump`] が返した未解放の
/// ハンドルでなければならない。また、呼び出し中に他の処理と同時に同じハンドルへアクセスしては
/// ならない。
#[unsafe(no_mangle)]
pub unsafe fn vec_len(v: *mut Vec<u8>) -> i32 {
    // NULL の判定は参照を生成する前に行う。
    if v.is_null() {
        return -1;
    }
    // SAFETY: `v` が非 NULL の未解放ハンドルであることは呼び出し側の契約を満たしている。
    let len = unsafe { &*v }.len();
    // 出力の長さは入力の上限では抑えられないため、`i32` に収まらない場合は NULL と同じ
    // `-1` で表す。
    i32::try_from(len).unwrap_or(-1)
}

/// 指定した長さのゼロ初期化された入力バッファーを確保し、そのハンドルを返す
///
/// 長さが負値または `MAX_INPUT_BYTES` を超える場合は確保せずに NULL を返す。
/// 長さが 0 の場合は空のバッファーの非 NULL ハンドルを返す。
///
/// 戻り値は [`vec_offset`] / [`vec_len`] で参照し、[`free_vec`] で 1 回だけ解放すること。
#[unsafe(no_mangle)]
pub fn allocate_vec(len: i32) -> *mut Vec<u8> {
    // 長さが不正な場合は、領域を確保する前に拒否する。
    let Some(len) = checked_len(len) else {
        return std::ptr::null_mut();
    };
    Box::into_raw(Box::new(vec![0; len]))
}

/// 入力として受け付ける MP4 ファイルの最大バイト数を返す
#[unsafe(no_mangle)]
pub fn max_input_bytes() -> i32 {
    // 定数は `i32` に収まるため、変換に失敗する場合は実装の不整合として扱う。
    i32::try_from(MAX_INPUT_BYTES).expect("MAX_INPUT_BYTES must fit in i32")
}

/// ハンドルとそのバッファーを解放する
///
/// `v` が NULL の場合は何もしない。
///
/// # Safety
///
/// `v` は NULL またはこのインスタンスの [`allocate_vec`] や [`dump`] が返した未解放の
/// ハンドルでなければならない。解放済みのハンドルや、同じハンドルを 2 回渡してはならない。
#[unsafe(no_mangle)]
pub unsafe fn free_vec(v: *mut Vec<u8>) {
    // NULL の判定は `Box::from_raw` を呼ぶ前に行う。
    if v.is_null() {
        return;
    }
    // SAFETY: `v` が非 NULL の未解放ハンドルであることは呼び出し側の契約を満たしている。
    drop(unsafe { Box::from_raw(v) });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テストデータのパスを `CARGO_MANIFEST_DIR` 基準で組み立てる
    fn testdata_path(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tests")
            .join("testdata")
            .join(name)
    }

    /// 未解放のハンドルが保持するバイト列を UTF-8 文字列として複製する
    ///
    /// # Safety
    ///
    /// `handle` はこのインスタンスが返した未解放の非 NULL ハンドルであり、呼び出し中に
    /// 他の処理からアクセスされていない必要がある。
    unsafe fn handle_to_string(handle: *mut Vec<u8>) -> String {
        assert!(!handle.is_null(), "ハンドルが NULL であってはならない");
        // SAFETY: 呼び出し側が未解放の非 NULL ハンドルを渡す契約を満たしている。
        let bytes = unsafe { &*handle };
        String::from_utf8(bytes.clone()).expect("出力は UTF-8 の文字列であるはず")
    }

    /// ヘルパーが 0、1、上限ちょうどを受理し、範囲外の長さを拒否することを確認する
    #[test]
    fn checked_len_accepts_and_rejects_boundaries() {
        let max = max_input_bytes();
        assert_eq!(max, 67_108_864, "上限は 64 MiB である");
        assert_eq!(checked_len(0), Some(0), "長さ 0 は受理する");
        assert_eq!(checked_len(1), Some(1), "長さ 1 は受理する");
        assert_eq!(
            checked_len(max),
            Some(MAX_INPUT_BYTES),
            "上限ちょうどは受理する"
        );

        // 負値と上限超過は、確保やスライス生成に進まず拒否する。
        for len in [i32::MIN, -1, max + 1, i32::MAX] {
            assert_eq!(checked_len(len), None, "範囲外の長さ {len} は拒否する");
        }
    }

    /// 不正な長さでは `allocate_vec` が領域を確保せず NULL を返すことを確認する
    #[test]
    fn allocate_vec_rejects_invalid_lengths() {
        let max = max_input_bytes();
        for len in [i32::MIN, -1, max + 1, i32::MAX] {
            let handle = allocate_vec(len);
            assert!(handle.is_null(), "不正な長さ {len} では NULL を返す");
        }
    }

    /// `allocate_vec(0)` が非 NULL の空ハンドルを返すことを確認する
    #[test]
    fn allocate_vec_zero_returns_empty_handle() {
        let handle = allocate_vec(0);
        assert!(!handle.is_null(), "長さ 0 でも非 NULL のハンドルを返す");
        // SAFETY: `handle` は `allocate_vec(0)` が返した未解放のハンドルであり、
        // このテスト内で他の処理からアクセスされない。
        assert_eq!(
            unsafe { vec_len(handle) },
            0,
            "空のハンドルの長さは 0 である"
        );
        // SAFETY: 同上。空のハンドルでも先頭ポインタは非 NULL である。
        assert!(
            !unsafe { vec_offset(handle) }.is_null(),
            "空のハンドルの先頭ポインタは非 NULL である"
        );
        // SAFETY: `handle` はまだ解放していない。
        unsafe { free_vec(handle) };
    }

    /// 不正な長さでは `dump` が入力を参照せず NULL を返すことを確認する
    #[test]
    fn dump_rejects_invalid_lengths() {
        let max = i32::try_from(MAX_INPUT_BYTES).expect("MAX_INPUT_BYTES は i32 に収まる");
        // 非 NULL の有効なポインタを渡し、範囲外の長さでは参照に進まないことを確認する。
        let byte = 0u8;
        let ptr = std::ptr::addr_of!(byte);
        for len in [i32::MIN, -1, max + 1, i32::MAX] {
            // SAFETY: `ptr` は 1 バイトの初期化済み領域を指す。範囲外の長さは
            // `dump` が参照前に拒否する契約であり、読み出しは行われない。
            let handle = unsafe { dump(ptr, len) };
            assert!(handle.is_null(), "不正な長さ {len} では NULL を返す");
        }
    }

    /// 正の長さと NULL ポインタの `dump` が NULL を返すことを確認する
    #[test]
    fn dump_rejects_null_pointer_with_positive_length() {
        // SAFETY: 長さが正でポインタが NULL の場合は参照を生成せず NULL を返す契約である。
        let handle = unsafe { dump(std::ptr::null(), 1) };
        assert!(handle.is_null(), "NULL ポインタと正の長さでは NULL を返す");
    }

    /// 空の入力の `dump` が `InsufficientBuffer` を含むエラー文字列を返すことを確認する
    #[test]
    fn dump_empty_input_returns_insufficient_buffer_error() {
        // NULL と長さ 0 の組み合わせは、ポインタによらず空の入力として扱われる。
        // SAFETY: 長さ 0 の場合はポインタを参照しない契約である。
        let null_handle = unsafe { dump(std::ptr::null(), 0) };
        assert!(
            !null_handle.is_null(),
            "NULL と長さ 0 でもエラーのハンドルを返す"
        );
        // SAFETY: `null_handle` は `dump` が返した未解放の非 NULL ハンドルである。
        let null_text = unsafe { handle_to_string(null_handle) };
        // SAFETY: `null_handle` はまだ解放していない。
        unsafe { free_vec(null_handle) };
        assert!(
            null_text.contains("InsufficientBuffer"),
            "NULL と長さ 0 のエラー文字列に InsufficientBuffer が含まれる: {null_text}"
        );

        // 非 NULL のポインタと長さ 0 の組み合わせも同じく空の入力として扱われる。
        let byte = 0u8;
        let ptr = std::ptr::addr_of!(byte);
        // SAFETY: 長さ 0 の場合はポインタを参照しない契約である。
        let empty_handle = unsafe { dump(ptr, 0) };
        assert!(
            !empty_handle.is_null(),
            "空の入力でもエラーのハンドルを返す"
        );
        // SAFETY: `empty_handle` は `dump` が返した未解放の非 NULL ハンドルである。
        let empty_text = unsafe { handle_to_string(empty_handle) };
        // SAFETY: `empty_handle` はまだ解放していない。
        unsafe { free_vec(empty_handle) };
        assert!(
            empty_text.contains("InsufficientBuffer"),
            "空の入力のエラー文字列に InsufficientBuffer が含まれる: {empty_text}"
        );
    }

    /// NULL ハンドルに対する `vec_offset`、`vec_len`、`free_vec` の動作を確認する
    #[test]
    fn null_handle_operations_are_safe() {
        let null = std::ptr::null_mut::<Vec<u8>>();
        // SAFETY: NULL ハンドルは参照を生成せず NULL を返す契約である。
        assert!(
            unsafe { vec_offset(null) }.is_null(),
            "NULL の vec_offset は NULL を返す"
        );
        // SAFETY: NULL ハンドルは参照を生成せず -1 を返す契約である。
        assert_eq!(unsafe { vec_len(null) }, -1, "NULL の vec_len は -1 を返す");
        // SAFETY: NULL ハンドルは何もしない契約である。
        unsafe { free_vec(null) };
    }

    /// テストデータを確保した入力にコピーして `dump` すると ftyp の JSON を返すことを確認する
    #[test]
    fn dump_testdata_returns_ftyp_json() {
        let input_bytes = std::fs::read(testdata_path("black-h264-video.mp4"))
            .expect("テストデータの MP4 ファイルを読めるはず");
        let input_len =
            i32::try_from(input_bytes.len()).expect("テストデータの長さは i32 に収まる");

        let input_handle = allocate_vec(input_len);
        assert!(!input_handle.is_null(), "入力バッファーを確保できる");
        // SAFETY: `input_handle` は `allocate_vec(input_len)` が返した未解放のハンドルで、
        // `input_len` バイトの書き込み可能な領域を持つ。
        let input_offset = unsafe { vec_offset(input_handle) };
        assert!(
            !input_offset.is_null(),
            "入力バッファーの先頭ポインタは非 NULL である"
        );
        // SAFETY: `input_offset` は `input_len` バイトの領域を指し、`input_bytes` は
        // `input_len` バイトの初期化済みデータを持つ。2 つの領域は重ならない。
        unsafe {
            std::ptr::copy_nonoverlapping(input_bytes.as_ptr(), input_offset, input_bytes.len());
        }

        // SAFETY: `input_offset` は `input_len` バイトの初期化済み領域を指し、
        // `dump` の呼び出し中に変更されない。
        let output_handle = unsafe { dump(input_offset, input_len) };
        assert!(
            !output_handle.is_null(),
            "有効な入力の dump は非 NULL のハンドルを返す"
        );
        // SAFETY: `output_handle` は `dump` が返した未解放の非 NULL ハンドルである。
        let output_text = unsafe { handle_to_string(output_handle) };
        // SAFETY: `output_handle` は未解放の非 NULL ハンドルである。
        assert_eq!(
            unsafe { vec_len(output_handle) },
            i32::try_from(output_text.len()).expect("出力は i32 に収まる"),
            "出力ハンドルの長さが文字列の長さと一致する"
        );

        // 入力と出力のハンドルを各 1 回だけ解放する。
        // SAFETY: `output_handle` と `input_handle` はどちらも未解放のハンドルである。
        unsafe {
            free_vec(output_handle);
            free_vec(input_handle);
        }

        // 先頭のトップレベルボックスは ftyp であり、JSON の最初の type が ftyp になる。
        let first_type = output_text
            .lines()
            .find(|line| line.contains("\"type\""))
            .expect("出力 JSON に type が含まれるはず");
        assert!(
            first_type.contains("\"ftyp\""),
            "先頭のボックスが ftyp の JSON を返す: {output_text}"
        );
    }
}
