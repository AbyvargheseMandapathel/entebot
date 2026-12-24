//! The MCP `tools/call` result shapes KochuKunj's own tools answer with, and argument helpers they share.
use serde_json::{json, Value};

pub fn ok(text: impl Into<String>) -> Value { json!({"content":[{"type":"text","text":text.into()}]}) }
pub fn fail(text: impl Into<String>) -> Value { json!({"isError":true,"content":[{"type":"text","text":text.into()}]}) }
/// A JSON array of strings, trimmed, empty ones dropped (anything else: empty).
pub fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}
