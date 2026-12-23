//! JSON 入力の事前検査と、サンプル配列出力の上限
//!
//! `nojson` のパーサは再帰実装であり、ネストの深さに上限を持たない。
//! 深くネストした JSON を渡すと wasm のスタックが枯渇して trap し、
//! 同じインスタンス上の他のオブジェクトも操作できなくなる。
//! UTF-8 長と深さはパース前に線形走査で検査し、trap ではなく例外として返す。
//! 同じ 8 MiB をサンプル配列出力の UTF-8 バイト数の上限にも使う。
//! さらに、`RawJson::parse` の後、JSON の対象配列ごとに直下の要素数の上限を検査し、
//! 上限を超える配列を Rust の型付きの `Vec` に展開する前に拒否する。
/// JSON のネストの上限
///
/// このクレートが扱うスキーマの深さは数段であり、128 でも十分に余裕がある。
const MAX_DEPTH: usize = 128;

/// JSON 文字列の長さの上限（8 MiB）
///
/// 入力 JSON の検査と、サンプル配列出力の UTF-8 バイト数の上限で共有する。
/// wasm32 の線形メモリは 4 GiB であり、巨大な入力をそのままパースすると
/// メモリ不足で abort してオブジェクトを解放できなくなる。また、サンプル配列の
/// 出力でも上限を超える文字列を一括で確保しないために使う。
pub(crate) const MAX_LENGTH: usize = 8 * 1024 * 1024;

/// JSON 配列の直下の要素数の上限（65,535 件）
///
/// `senc` version 0 の `subsample_count` は 16 ビットなので 65,535 件までである
/// (ISO/IEC 23001-7:2023 7.2.2)。`unknownBoxes`、`psshBoxes`、各 `kids`、
/// `styp.compatibleBrands`、`metadataBlocks`、各トラックの `edit_list.entries` にも
/// 同じ 16 ビット分の件数を実装上の上限として採用する。
/// これらのうち `pssh` version 1 の `KID_count` と `elst` の `entry_count` は 32 ビットであり、
/// `compatible_brands` はボックス末尾まで続く (ISO/IEC 23001-7:2023 8.1.2、
/// ISO/IEC 14496-12:2022 8.6.6.2、4.3.2、8.16.2.2)。
/// そのため、規格上の件数上限ではなく、全 JSON 配列に共通の上限でもない。
/// 16 ビットの欄の幅と節番号は将来の改訂で変わる可能性がある。
pub(crate) const MAX_ARRAY_ELEMENTS: usize = 65_535;

/// メディアセグメントのトップレベル `samples` の件数上限（32,768 件）
///
/// 8 MiB の予算を 1 件 256 バイト目安で割った wasm 独自の上限である。
/// 全トラックの合計で判定し、同名の配列を合算しない。
pub(crate) const MAX_SAMPLE_COUNT: usize = 32_768;

/// `avc1` の `sps` の件数上限（31 件）
///
/// `avcC` の SPS の個数は 5 ビットで表現される
/// (ISO/IEC 14496-15:2022 5.3.2.1.2)。将来の改訂で変わる可能性がある。
pub(crate) const MAX_AVC_SPS_COUNT: usize = 31;

/// `avc1` の `pps` の件数上限（255 件）
///
/// `avcC` の PPS の個数は 8 ビットで表現される
/// (ISO/IEC 14496-15:2022 5.3.2.1.2)。将来の改訂で変わる可能性がある。
pub(crate) const MAX_AVC_PPS_COUNT: usize = 255;

/// `avc1` の `spsExt` の件数上限（255 件）
///
/// `avcC` の SPS 拡張の個数は 8 ビットで表現される
/// (ISO/IEC 14496-15:2022 5.3.2.1.2)。将来の改訂で変わる可能性がある。
pub(crate) const MAX_AVC_SPS_EXT_COUNT: usize = 255;

/// JSON 文字列が上限に収まっているか検査する
///
/// 文字列リテラルの中の括弧は深さに数えない。
pub(crate) fn check(text: &str) -> Result<(), String> {
    if text.len() > MAX_LENGTH {
        return Err(format!("JSON must be at most {MAX_LENGTH} bytes"));
    }

    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for byte in text.bytes() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(format!("JSON nesting depth must be at most {MAX_DEPTH}"));
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

/// JSON 配列の直下の要素数が上限以内か検査する
///
/// 上限を 1 件超えた時点で走査を打ち切り、上限内の場合だけ呼び出し側が
/// 再走査して要素を変換する。エラーには対象の配列名と上限を含める。
pub(crate) fn check_array_count(
    value: nojson::RawJsonValue<'_, '_>,
    limit: usize,
    name: &str,
) -> Result<(), nojson::JsonParseError> {
    let count = value.to_array()?.take(limit.saturating_add(1)).count();
    if count > limit {
        let message = format!("{name} must contain at most {limit} entries");
        return Err(value.invalid(message));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_accepts_normal_json() {
        check(r#"{"track_kind":"video","sample_entry":{"kind":"avc1"}}"#).expect("通常の JSON");
    }

    #[test]
    fn test_rejects_deep_nesting() {
        let deep = format!(
            "{}1{}",
            "[".repeat(MAX_DEPTH + 1),
            "]".repeat(MAX_DEPTH + 1)
        );
        let error = check(&deep).expect_err("深すぎる JSON は拒否されること");
        assert!(error.contains("nesting depth"), "{error}");
    }

    #[test]
    fn test_accepts_depth_at_limit() {
        let text = format!("{}1{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        check(&text).expect("上限ちょうどは受理されること");
    }

    #[test]
    fn test_ignores_brackets_in_string_literal() {
        // 文字列リテラルの中の括弧は深さに数えない
        let text = format!(r#"{{"x":"{}"}}"#, "[".repeat(1000));
        check(&text).expect("文字列内の括弧は無視されること");
    }

    #[test]
    fn test_ignores_escaped_quote() {
        // エスケープされた引用符で文字列の状態を誤らないこと
        let text = format!(r#"{{"x":"a\"{}"}}"#, "[".repeat(1000));
        check(&text).expect("エスケープを考慮すること");
    }

    #[test]
    fn test_rejects_too_long_json() {
        let text = " ".repeat(MAX_LENGTH + 1);
        let error = check(&text).expect_err("長すぎる JSON は拒否されること");
        assert!(error.contains("at most"), "{error}");
    }

    #[test]
    fn test_check_array_count_accepts_at_limit() {
        // 上限ちょうどは受理し、要素数は上限を 1 件超えた時点で数える
        let json = nojson::RawJson::parse("[1,2,3]").expect("有効な JSON であること");
        check_array_count(json.value(), 3, "items").expect("上限ちょうどは受理されること");
    }

    #[test]
    fn test_check_array_count_rejects_over_limit() {
        let json = nojson::RawJson::parse("[1,2,3,4]").expect("有効な JSON であること");
        let error = check_array_count(json.value(), 3, "items")
            .expect_err("上限を 1 件超えると拒否されること");
        assert!(
            error
                .to_string()
                .contains("items must contain at most 3 entries"),
            "対象の配列名と上限がエラーに含まれること: {error}"
        );
    }

    #[test]
    fn test_check_array_count_rejects_non_array() {
        let json = nojson::RawJson::parse(r#"{"items":[]}"#).expect("有効な JSON であること");
        assert!(
            check_array_count(json.value(), 3, "items").is_err(),
            "配列でない値は拒否されること"
        );
    }
}
