//! Typed reads from parsed JSON that decline on any shape the original's
//! schema would reject, instead of guessing how it would fail.

use serde_json::{Map, Value};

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
