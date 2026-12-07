//! WebCodecs のコーデック設定から fMP4 のサンプルエントリーを構築する
//!
//! コーデックに応じて、`decoderConfig`、コーデック文字列、キーチャンクから設定を読み取り、
//! Wasm のマルチプレクサーが受け取るサンプルエントリーの JSON に変換する。
mod audio;
mod video;

#[cfg(test)]
mod tests;

use shiguredo_mp4::Decode;
use wasm_bindgen::prelude::*;

/// WebCodecs のコーデック設定からサンプルエントリー JSON を生成する
///
/// これは `@shiguredo/mp4/webcodecs` の `WebCodecsFmp4Muxer` が使う低レベル API である。
/// 通常は `WebCodecsFmp4Muxer` を使うこと。
///
/// 入力 JSON の形式は `wasm/README.md` に記載している。
/// コーデックが `decoderConfig.description` を返す場合は、そのバイト列を `description` に指定する。
/// AV1 で `description` がない場合は、最初のキーフレームの `EncodedVideoChunk` のバイト列を
/// `key_chunk` に指定する。VP9 では `decoderConfig.colorSpace` を `colorSpace` に指定できる。
#[wasm_bindgen(js_name = webCodecsSampleEntry)]
pub fn web_codecs_sample_entry(
    config_json: &str,
    key_chunk: Option<Vec<u8>>,
) -> Result<String, JsError> {
    build_sample_entry(config_json, key_chunk.as_deref()).map_err(|error| JsError::new(&error))
}

/// WebCodecs の設定 JSON を検証し、サンプルエントリー JSON を組み立てる
///
/// `JsError` をテストから直接生成できないため、エラーを文字列で返す内部関数に分離する。
fn build_sample_entry(config_json: &str, key_chunk: Option<&[u8]>) -> Result<String, String> {
    crate::json_limit::check(config_json)
        .map_err(|error| format!("failed to parse config JSON: {error}"))?;
    let raw_json = nojson::RawJson::parse(config_json)
        .map_err(|error| format!("failed to parse config JSON: {error}"))?;
    let value = raw_json.value();

    let kind: String = value
        .to_member("kind")
        .map_err(|error| error.to_string())?
        .required()
        .map_err(|error| error.to_string())?
        .try_into()
        .map_err(|error: nojson::JsonParseError| error.to_string())?;
    let codec: String = value
        .to_member("codec")
        .map_err(|error| error.to_string())?
        .required()
        .map_err(|error| error.to_string())?
        .try_into()
        .map_err(|error: nojson::JsonParseError| error.to_string())?;
    // WebCodecs の codec 文字列は `avc1.42E01E` や `vp09.00.10.08` のように
    // ドット区切りの先頭がサンプルエントリーの種類になる。
    let codec_prefix = codec
        .split('.')
        .next()
        .unwrap_or(codec.as_str())
        .to_ascii_lowercase();

    match kind.as_str() {
        "video" => video::build(value, &codec, &codec_prefix, key_chunk),
        "audio" => audio::build(value, &codec, &codec_prefix),
        _ => Err(format!("unsupported WebCodecs kind: {kind}")),
    }
}

/// `description` を読み取る
pub(super) fn parse_description(
    value: nojson::RawJsonValue<'_, '_>,
    required: bool,
) -> Result<Vec<u8>, String> {
    match parse_optional_description(value)? {
        Some(description) => Ok(description),
        None if required => Err(
            "description is required for this codec; pass decoderConfig.description".to_string(),
        ),
        None => Ok(Vec::new()),
    }
}

/// `description` が明示されている場合だけそのバイト列を返す
///
/// キーが無い場合と `null` の場合は `None` を返す。空配列は「明示された空の
/// 設定」として `Some(Vec::new())` を返す。AV1 の場合はこの区別を使い、明示された
/// 空配列をキーフレームからの自動生成で補わない。
pub(super) fn parse_optional_description(
    value: nojson::RawJsonValue<'_, '_>,
) -> Result<Option<Vec<u8>>, String> {
    match value
        .to_member("description")
        .map_err(|error| error.to_string())?
        .optional()
    {
        Some(member) if member.kind() != nojson::JsonValueKind::Null => {
            let description: Vec<u8> = member
                .try_into()
                .map_err(|error: nojson::JsonParseError| error.to_string())?;
            Ok(Some(description))
        }
        _ => Ok(None),
    }
}

/// MP4 の設定ボックスを、ボックスのペイロードだけからデコードする
pub(super) fn decode_description<T: Decode>(
    box_type: &[u8; 4],
    payload: &[u8],
) -> Result<T, String> {
    let payload_size = u32::try_from(payload.len()).map_err(|_| "description is too large")?;
    let box_size = payload_size
        .checked_add(8)
        .ok_or("description is too large")?;
    let capacity = usize::try_from(box_size).map_err(|_| "description is too large")?;
    let mut bytes = Vec::with_capacity(capacity);
    bytes.extend_from_slice(&box_size.to_be_bytes());
    bytes.extend_from_slice(box_type);
    bytes.extend_from_slice(payload);
    let (value, consumed) = T::decode(&bytes).map_err(|error| error.to_string())?;
    if consumed != bytes.len() {
        return Err(format!(
            "description has trailing bytes: consumed={consumed}, total={}",
            bytes.len()
        ));
    }
    Ok(value)
}

/// サンプルエントリーを JSON 文字列に変換する
pub(super) fn format_sample_entry(
    formatter: impl Fn(&mut nojson::JsonFormatter<'_, '_>) -> std::fmt::Result,
) -> String {
    nojson::json(formatter).to_string()
}
