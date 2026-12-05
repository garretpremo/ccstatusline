//! The plain reading of a transcript line: build the whole JSON document, then
//! pick out what a [`Record`] holds. Slower than [`super::record::parse`] and
//! kept as the standard that parser is tested against.

use serde_json::Value;

use super::record::{clamp, has_effort_marker, CompactMeta, Message, Record, StopReason, Timestamp, Usage};

fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|number| number != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Parses a line by building the whole document. `Err` when it is not JSON
/// this parser accepts; see [`parse`] for how that is treated.
pub fn parse_reference(line: &str) -> Result<Record, serde_json::Error> {
    let value: Value = serde_json::from_str(line)?;
    let Some(object) = value.as_object() else {
        return Ok(Record::default());
    };
    let text = |key: &str| object.get(key).and_then(Value::as_str).map(str::to_string);
    let number = |object: &serde_json::Map<String, Value>, key: &str| object.get(key).and_then(Value::as_f64);
    let message = object.get("message").and_then(Value::as_object).map(|message| Message {
        id: message.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()).map(str::to_string),
        is_synthetic: message.get("model").and_then(Value::as_str) == Some("<synthetic>"),
        usage: message.get("usage").filter(|usage| is_truthy(usage)).map(|usage| match usage.as_object() {
            Some(usage) => Usage {
                input: clamp(number(usage, "input_tokens")),
                output: clamp(number(usage, "output_tokens")),
                creation: clamp(number(usage, "cache_creation_input_tokens")),
                read: clamp(number(usage, "cache_read_input_tokens")),
                has_counts: number(usage, "input_tokens").is_some() && number(usage, "output_tokens").is_some(),
            },
            None => Usage::default(),
        }),
        stop_reason: match message.get("stop_reason") {
            None => StopReason::Absent,
            Some(Value::Null) => StopReason::Null,
            Some(value) if is_truthy(value) => StopReason::Truthy,
            Some(_) => StopReason::Falsy,
        },
        effort_text: message.get("content").and_then(Value::as_str).filter(|content| has_effort_marker(content)).map(str::to_string),
    });
    Ok(Record {
        kind: text("type"),
        is_compact_subtype: object.get("subtype").and_then(Value::as_str) == Some("compact_boundary"),
        is_sidechain: object.get("isSidechain") == Some(&Value::Bool(true)),
        is_api_error: object.get("isApiErrorMessage").is_some_and(is_truthy),
        is_api_error_exact: object.get("isApiErrorMessage") == Some(&Value::Bool(true)),
        timestamp: match object.get("timestamp") {
            Some(Value::String(text)) if !text.is_empty() => Timestamp::Text(text.clone()),
            Some(value) if is_truthy(value) => Timestamp::Other,
            _ => Timestamp::None,
        },
        compact_meta: object.get("compactMetadata").and_then(Value::as_object).map(|meta| CompactMeta {
            trigger: meta.get("trigger").and_then(Value::as_str).map(str::to_string),
            pre_tokens: number(meta, "preTokens"),
            post_tokens: number(meta, "postTokens"),
        }),
        message,
    })
}
