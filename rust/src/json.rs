//! Typed reads from parsed JSON that decline on any shape the original's
//! schema would reject, instead of guessing how it would fail.

use serde_json::{Map, Value};

use crate::jsnum::number_to_string;
use crate::unsupported::{unsupported, Fast};

/// A JSON object.
pub type Object = Map<String, Value>;

/// The value as an object.
pub fn object<'a>(value: &'a Value, what: &str) -> Fast<&'a Object> {
    value.as_object().map_or_else(|| unsupported(format!("{what} is not an object")), Ok)
}

/// An optional string: absent is `None`, any other type declines.
pub fn opt_str<'a>(object: &'a Object, key: &str) -> Fast<Option<&'a str>> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => unsupported(format!("{key} is not a string")),
    }
}

/// An optional boolean: absent is `None`, any other type declines.
pub fn opt_bool(object: &Object, key: &str) -> Fast<Option<bool>> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Bool(flag)) => Ok(Some(*flag)),
        Some(_) => unsupported(format!("{key} is not a boolean")),
    }
}

/// An optional number within `min..=max`: absent is `None`, anything else declines.
pub fn opt_number(object: &Object, key: &str, min: f64, max: f64) -> Fast<Option<f64>> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Number(number)) => match number.as_f64() {
            Some(value) if (min..=max).contains(&value) => Ok(Some(value)),
            _ => unsupported(format!("{key} is out of range")),
        },
        Some(_) => unsupported(format!("{key} is not a number")),
    }
}

/// An optional array whose every element passes `check`.
pub fn opt_array_of(object: &Object, key: &str, check: fn(&Value) -> bool) -> Fast<()> {
    match object.get(key) {
        None => Ok(()),
        Some(Value::Array(items)) if items.iter().all(check) => Ok(()),
        Some(_) => unsupported(format!("{key} is not a valid array")),
    }
}

/// A field that may be absent or, when `nullable`, null; otherwise an object.
pub fn opt_object<'a>(object: &'a Object, key: &str, nullable: bool) -> Fast<Option<&'a Object>> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::Null) if nullable => Ok(None),
        Some(Value::Object(inner)) => Ok(Some(inner)),
        Some(_) => unsupported(format!("{key} is not an object")),
    }
}

/// A key JavaScript treats as an array index, which it lists before every
/// other key and in numeric order.
fn array_index(key: &str) -> Option<u32> {
    let canonical = key == "0" || (!key.starts_with('0') && !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_digit()));
    key.parse().ok().filter(|index| canonical && *index < u32::MAX)
}

fn write_json(value: &Value, output: &mut String) {
    match value {
        Value::Number(number) => match number.as_f64() {
            Some(number) if number.is_finite() => output.push_str(&number_to_string(number)),
            _ => output.push_str("null"),
        },
        Value::Array(items) => {
            output.push('[');
            for (position, item) in items.iter().enumerate() {
                if position > 0 {
                    output.push(',');
                }
                write_json(item, output);
            }
            output.push(']');
        }
        Value::Object(entries) => {
            let mut indexed: Vec<(u32, &String, &Value)> = entries.iter().filter_map(|(key, value)| Some((array_index(key)?, key, value))).collect();
            indexed.sort_by_key(|entry| entry.0);
            let named = entries.iter().filter(|(key, _)| array_index(key).is_none());
            output.push('{');
            for (position, (key, value)) in indexed.into_iter().map(|(_, key, value)| (key, value)).chain(named).enumerate() {
                if position > 0 {
                    output.push(',');
                }
                output.push_str(&Value::from(key.as_str()).to_string());
                output.push(':');
                write_json(value, output);
            }
            output.push('}');
        }
        other => output.push_str(&other.to_string()),
    }
}

/// `JSON.stringify(value)` for a value `JSON.parse` produced: numbers as
/// JavaScript prints them, and keys in JavaScript's property order.
///
/// ```
/// use ccstatusline_rust::json::stringify;
/// let value = serde_json::from_str(r#"{"b":1.0,"10":2,"a":1e21,"9":[-0.0]}"#).unwrap();
/// assert_eq!(stringify(&value), r#"{"9":[0],"10":2,"b":1,"a":1e+21}"#);
/// ```
pub fn stringify(value: &Value) -> String {
    let mut output = String::new();
    write_json(value, &mut output);
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stringify_follows_javascript() {
        let value =
            serde_json::from_str(r#"{"z":"x","01":1,"4294967295":2,"4294967294":3,"0":null,"z":true,"n":[1e-7,123456789012345678901234567890,0.000001]}"#)
                .unwrap();
        assert_eq!(stringify(&value), r#"{"0":null,"4294967294":3,"z":true,"01":1,"4294967295":2,"n":[1e-7,1.2345678901234568e+29,0.000001]}"#);
        assert_eq!(stringify(&json!("a\"b\\\x01\n\u{e9}\u{2028}\x7f")), "\"a\\\"b\\\\\\u0001\\n\u{e9}\u{2028}\x7f\"");
    }

    #[test]
    fn typed_reads_accept_absent_and_decline_wrong_types() {
        let value = json!({"s": "x", "b": true, "n": 5, "a": ["x"], "o": {}, "z": null});
        let object = object(&value, "root").unwrap();
        assert_eq!(opt_str(object, "s").unwrap(), Some("x"));
        assert_eq!(opt_str(object, "missing").unwrap(), None);
        assert!(opt_str(object, "b").is_err());
        assert_eq!(opt_bool(object, "b").unwrap(), Some(true));
        assert!(opt_bool(object, "s").is_err());
        assert_eq!(opt_number(object, "n", 0.0, 10.0).unwrap(), Some(5.0));
        assert!(opt_number(object, "n", 0.0, 4.0).is_err());
        assert!(opt_number(object, "s", 0.0, 4.0).is_err());
        assert!(opt_array_of(object, "a", Value::is_string).is_ok());
        assert!(opt_array_of(object, "a", Value::is_boolean).is_err());
        assert!(opt_object(object, "o", false).unwrap().is_some());
        assert!(opt_object(object, "z", true).unwrap().is_none());
        assert!(opt_object(object, "z", false).is_err());
        assert!(super::object(&json!(3), "root").is_err());
    }
}
