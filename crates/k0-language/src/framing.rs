//! LSP base-protocol message framing (`Content-Length` headers).

use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum FrameError {
    #[error("incomplete frame")]
    Incomplete,
    #[error("invalid frame: {0}")]
    Invalid(String),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Encode a JSON-RPC value as an LSP `Content-Length` frame.
pub fn encode_message(value: &Value) -> Result<Vec<u8>, serde_json::Error> {
    let body = serde_json::to_vec(value)?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut out = Vec::with_capacity(header.len() + body.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Parse a single frame from `bytes`. Returns the value and the number of bytes
/// consumed, or `Ok(None)` if more data is needed.
pub fn decode_message(bytes: &[u8]) -> Result<Option<(Value, usize)>, FrameError> {
    let Some(header_end) = find_header_end(bytes) else {
        return Ok(None);
    };
    let header = std::str::from_utf8(&bytes[..header_end])
        .map_err(|_| FrameError::Invalid("headers are not utf-8".into()))?;

    let mut content_length = None;
    for line in header.split("\r\n") {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("Content-Length") {
            content_length = value.trim().parse::<usize>().ok();
        }
    }
    let length = content_length.ok_or_else(|| FrameError::Invalid("missing Content-Length".into()))?;
    let body_start = header_end + 4;
    let body_end = body_start + length;
    if bytes.len() < body_end {
        return Ok(None);
    }
    let value: Value = serde_json::from_slice(&bytes[body_start..body_end])?;
    Ok(Some((value, body_end)))
}

fn find_header_end(bytes: &[u8]) -> Option<usize> {
    bytes.windows(4).position(|window| window == b"\r\n\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trips_a_frame() {
        let value = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"});
        let encoded = encode_message(&value).unwrap();
        let (decoded, consumed) = decode_message(&encoded).unwrap().unwrap();
        assert_eq!(decoded, value);
        assert_eq!(consumed, encoded.len());
    }

    #[test]
    fn waits_for_complete_body() {
        let encoded = encode_message(&json!({"jsonrpc": "2.0"})).unwrap();
        assert!(decode_message(&encoded[..encoded.len() - 1]).unwrap().is_none());
    }

    #[test]
    fn parses_back_to_back_frames() {
        let mut buffer = Vec::new();
        buffer.extend(encode_message(&json!({"id": 1})).unwrap());
        buffer.extend(encode_message(&json!({"id": 2})).unwrap());
        let (first, consumed) = decode_message(&buffer).unwrap().unwrap();
        assert_eq!(first["id"], 1);
        let (second, _) = decode_message(&buffer[consumed..]).unwrap().unwrap();
        assert_eq!(second["id"], 2);
    }

    #[test]
    fn header_names_are_case_insensitive() {
        let body = b"{\"ok\":true}";
        let mut frame = format!("content-length: {}\r\n\r\n", body.len()).into_bytes();
        frame.extend_from_slice(body);
        let (value, _) = decode_message(&frame).unwrap().unwrap();
        assert_eq!(value["ok"], true);
    }
}
