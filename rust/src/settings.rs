//! The ccstatusline `settings.json` (schema version 4), read with the same
//! strictness as the original's validation: any value its schema would reject,
//! and any feature this port does not render, declines.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::color::{check_spec, Dim, Level};
use crate::json::{object, opt_array_of, opt_bool, opt_number, opt_object, opt_str, Object};
use crate::jstext::trim;
use crate::unsupported::{unsupported, Fast};

/// The settings schema version this port reads.
pub const CURRENT_VERSION: i64 = 4;

/// How an item joins the one after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Merge {
    /// Not merged.
    #[default]
    No,
    /// Merged: no separator between the two.
    Yes,
    /// Merged, and without padding between the two.
    NoPadding,
}

/// One configured widget or separator.
#[derive(Debug, Clone, Default)]
pub struct Item {
    /// Widget type, such as `git-branch` or `separator`.
    pub kind: String,
    /// Foreground color override.
    pub color: Option<String>,
    /// Background color.
    pub background: Option<String>,
    /// Bold text.
    pub bold: bool,
    /// Dimming.
    pub dim: Dim,
    /// Separator character, or a widget's symbol override.
    pub character: Option<String>,
    /// Render the bare value without its label.
    pub raw_value: bool,
    /// Text of a `custom-text` item.
    pub custom_text: Option<String>,
    /// Merge with the next item.
    pub merge: Merge,
    /// Per-widget options.
    pub metadata: BTreeMap<String, String>,
    /// Shell command of a `custom-command` item.
    pub command_path: Option<String>,
    /// Columns a `custom-command` item's output is cut to.
    pub max_width: Option<f64>,
    /// A `custom-command` item keeps the colors its command prints.
    pub preserve_colors: bool,
    /// Milliseconds a `custom-command` item's command may run.
    pub timeout: Option<f64>,
}

impl Item {
    /// A metadata value.
    pub fn meta(&self, key: &str) -> Option<&str> {
        self.metadata.get(key).map(String::as_str)
    }

    /// Whether a metadata flag is the string `"true"`.
    pub fn flag(&self, key: &str) -> bool {
        self.meta(key) == Some("true")
    }

    /// Whether a hide state is enabled: `metadata.hide` lists the enabled keys.
    pub fn hides(&self, key: &str) -> bool {
        self.meta("hide").is_some_and(|list| list.split(',').any(|entry| trim(entry) == key))
    }

    /// The foreground color the item names. An empty setting names none: where
    /// the original asks whether an item has a color, it has not.
    pub fn own_color(&self) -> Option<&str> {
        self.color.as_deref().filter(|spec| !spec.is_empty())
    }

    /// The background color the item names; an empty setting names none.
    pub fn own_background(&self) -> Option<&str> {
        self.background.as_deref().filter(|spec| !spec.is_empty())
    }

    /// Whether this is a `custom-command` item.
    pub fn is_command(&self) -> bool {
        self.kind == COMMAND_KIND
    }

    /// Whether this is a `separator` or `flex-separator`.
    pub fn is_separator_kind(&self) -> bool {
        self.kind == "separator" || self.kind == "flex-separator"
    }
}

/// Which sides of a widget the default padding goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaddingSide {
    /// Both sides.
    #[default]
    Both,
    /// Leading side only.
    Left,
    /// Trailing side only.
    Right,
}

/// The settings a render uses.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Status lines, each a row of items.
    pub lines: Vec<Vec<Item>>,
    /// Color level.
    pub level: Level,
    /// Separator placed between every two items.
    pub default_separator: Option<String>,
    /// Padding placed around every widget.
    pub default_padding: Option<String>,
    /// Sides the default padding applies to.
    pub padding_side: PaddingSide,
    /// Separators take the colors of the widget before them.
    pub inherit_separator_colors: bool,
    /// Background applied to everything (never `none` or empty).
    pub override_background: Option<String>,
    /// Foreground applied to everything (never `none` or empty).
    pub override_foreground: Option<String>,
    /// Bold applied to everything.
    pub global_bold: bool,
    /// Seconds a git result is reused.
    pub git_cache_ttl_seconds: f64,
    /// Seconds a "no terminal" width result is reused.
    pub width_cache_ttl_seconds: f64,
    /// Every widget renders its raw value.
    pub minimalist: bool,
    /// Seconds a custom command's result is reused.
    pub command_cache_ttl_seconds: f64,
}

const UNPORTED_ITEM_KEYS: &[&str] = &["numberFormat", "customSymbol"];
/// Options this port reads on a `custom-command` item only.
const COMMAND_ITEM_KEYS: &[&str] = &["commandPath", "maxWidth", "preserveColors", "timeout"];
const COMMAND_KIND: &str = "custom-command";

fn color(object: &Object, key: &str) -> Fast<Option<String>> {
    let spec = opt_str(object, key)?;
    if let Some(spec) = spec {
        check_spec(spec)?;
    }
    Ok(spec.map(str::to_string))
}

fn parse_item(value: &Value) -> Fast<Item> {
    let object = object(value, "widget item")?;
    if !object.get("id").is_some_and(Value::is_string) {
        return unsupported("widget item without a string id");
    }
    let Some(kind) = opt_str(object, "type")? else {
        return unsupported("widget item without a type");
    };
    let is_read = |key: &str| kind == COMMAND_KIND || (key == "maxWidth" && kind == "git-branch");
    let unported = UNPORTED_ITEM_KEYS.iter().chain(COMMAND_ITEM_KEYS.iter().filter(|key| !is_read(key)));
    if let Some(key) = unported.into_iter().find(|key| object.contains_key(**key)) {
        return unsupported(format!("item option {key}"));
    }
    opt_bool(object, "excludeFromAutoAlign")?;
    let dim = match object.get("dim") {
        None | Some(Value::Bool(false)) => Dim::Off,
        Some(Value::Bool(true)) => Dim::On,
        Some(Value::String(text)) if text == "parens" => Dim::Parens,
        Some(_) => return unsupported("item dim is invalid"),
    };
    let merge = match object.get("merge") {
        None | Some(Value::Bool(false)) => Merge::No,
        Some(Value::Bool(true)) => Merge::Yes,
        Some(Value::String(text)) if text == "no-padding" => Merge::NoPadding,
        Some(_) => return unsupported("item merge is invalid"),
    };
    let mut metadata = BTreeMap::new();
    if let Some(entries) = opt_object(object, "metadata", false)? {
        for (key, value) in entries {
            let Some(text) = value.as_str() else {
                return unsupported("item metadata value is not a string");
            };
            metadata.insert(key.clone(), text.to_string());
        }
    }
    Ok(Item {
        kind: kind.to_string(),
        color: color(object, "color")?,
        background: color(object, "backgroundColor")?,
        bold: opt_bool(object, "bold")?.unwrap_or(false),
        dim,
        character: opt_str(object, "character")?.map(str::to_string),
        raw_value: opt_bool(object, "rawValue")?.unwrap_or(false),
        custom_text: opt_str(object, "customText")?.map(str::to_string),
        merge,
        metadata,
        command_path: opt_str(object, "commandPath")?.map(str::to_string),
        max_width: opt_number(object, "maxWidth", f64::MIN, f64::MAX)?,
        preserve_colors: opt_bool(object, "preserveColors")?.unwrap_or(false),
        timeout: opt_number(object, "timeout", f64::MIN, f64::MAX)?,
    })
}

/// A global color override: absent, empty and `none` all mean no override.
fn color_override(root: &Object, key: &str) -> Fast<Option<String>> {
    match opt_str(root, key)? {
        None | Some("" | "none") => Ok(None),
        Some(spec) => check_spec(spec).map(|()| Some(spec.to_string())),
    }
}

fn check_powerline(root: &Object) -> Fast<()> {
    let Some(powerline) = opt_object(root, "powerline", false)? else {
        return Ok(());
    };
    if opt_bool(powerline, "enabled")? == Some(true) {
        return unsupported("powerline mode");
    }
    opt_array_of(powerline, "separators", Value::is_string)?;
    opt_array_of(powerline, "separatorInvertBackground", Value::is_boolean)?;
    opt_array_of(powerline, "startCaps", Value::is_string)?;
    opt_array_of(powerline, "endCaps", Value::is_string)?;
    opt_str(powerline, "theme")?;
    opt_bool(powerline, "autoAlign")?;
    opt_bool(powerline, "continueThemeAcrossLines")?;
    Ok(())
}

fn check_update_message(root: &Object) -> Fast<()> {
    let Some(update) = opt_object(root, "updatemessage", false)? else {
        return Ok(());
    };
    let message = match update.get("message") {
        None | Some(Value::Null) => "",
        Some(Value::String(text)) => text.as_str(),
        Some(_) => return unsupported("updatemessage is invalid"),
    };
    let remaining = match update.get("remaining") {
        None | Some(Value::Null) => 0.0,
        Some(Value::Number(number)) => number.as_f64().unwrap_or(0.0),
        Some(_) => return unsupported("updatemessage is invalid"),
    };
    if !trim(message).is_empty() && remaining > 0.0 {
        return unsupported("pending update message");
    }
    Ok(())
}

fn check_installation(root: &Object) -> Fast<()> {
    let Some(installation) = opt_object(root, "installation", false)? else {
        return Ok(());
    };
    let manager = opt_str(installation, "packageManager")?;
    let valid = match opt_str(installation, "method")? {
        Some("auto-update") => matches!(manager, Some("npm" | "bun")),
        Some("pinned") => opt_str(installation, "installedVersion").is_ok(),
        Some("self-managed" | "unknown") => matches!(manager, None | Some("npm" | "bun" | "unknown")),
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        unsupported("installation metadata is invalid")
    }
}

/// Parses `settings.json` text.
///
/// ```
/// use ccstatusline_rust::settings::parse;
/// let settings = parse(r#"{"version":4,"lines":[[{"id":"1","type":"model"}]]}"#).unwrap();
/// assert_eq!(settings.lines[0][0].kind, "model");
/// assert!(parse(r#"{"version":3,"lines":[[]]}"#).is_err());
/// ```
pub fn parse(text: &str) -> Fast<Settings> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return unsupported("settings.json is not valid JSON");
    };
    let root = object(&value, "settings")?;
    if root.get("version").and_then(Value::as_i64) != Some(CURRENT_VERSION) {
        return unsupported("settings version is not 4");
    }
    let Some(Value::Array(raw_lines)) = root.get("lines") else {
        return unsupported("settings without lines");
    };
    if raw_lines.is_empty() {
        return unsupported("settings with no lines");
    }
    let mut lines = Vec::with_capacity(raw_lines.len());
    for raw_line in raw_lines {
        let Value::Array(raw_items) = raw_line else {
            return unsupported("settings line is not an array");
        };
        lines.push(raw_items.iter().map(parse_item).collect::<Fast<Vec<Item>>>()?);
    }
    let level = match root.get("colorLevel") {
        None => 2,
        Some(value) => match value.as_u64() {
            Some(level @ 0..=3) if value.is_u64() => level,
            _ => return unsupported("colorLevel is invalid"),
        },
    };
    let padding_side = match opt_str(root, "defaultPaddingSide")? {
        None | Some("both") => PaddingSide::Both,
        Some("left") => PaddingSide::Left,
        Some("right") => PaddingSide::Right,
        Some(_) => return unsupported("defaultPaddingSide is invalid"),
    };
    if root.contains_key("numberFormat") {
        return unsupported("global numberFormat");
    }
    check_powerline(root)?;
    check_update_message(root)?;
    check_installation(root)?;
    Ok(Settings {
        lines,
        level: Level(u8::try_from(level).unwrap_or(2)),
        default_separator: opt_str(root, "defaultSeparator")?.map(str::to_string),
        default_padding: opt_str(root, "defaultPadding")?.map(str::to_string),
        padding_side,
        inherit_separator_colors: opt_bool(root, "inheritSeparatorColors")?.unwrap_or(false),
        override_background: color_override(root, "overrideBackgroundColor")?,
        override_foreground: color_override(root, "overrideForegroundColor")?,
        global_bold: opt_bool(root, "globalBold")?.unwrap_or(false),
        git_cache_ttl_seconds: opt_number(root, "gitCacheTtlSeconds", 0.0, 60.0)?.unwrap_or(5.0),
        width_cache_ttl_seconds: opt_number(root, "terminalWidthCacheTtlSeconds", 0.0, 300.0)?.unwrap_or(5.0),
        minimalist: opt_bool(root, "minimalistMode")?.unwrap_or(false),
        command_cache_ttl_seconds: opt_number(root, "customCommandCacheTtlSeconds", 0.0, 60.0)?.unwrap_or(0.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(extra: &str) -> Fast<Settings> {
        parse(&format!(r#"{{"version":4,"lines":[[{{"id":"1","type":"model"}}]]{extra}}}"#))
    }

    fn item(extra: &str) -> Fast<Settings> {
        parse(&format!(r#"{{"version":4,"lines":[[{{"id":"1","type":"model"{extra}}}]]}}"#))
    }

    #[test]
    fn defaults_match_the_schema() {
        let settings = with("").unwrap();
        assert_eq!(settings.level, Level(2));
        assert_eq!(settings.git_cache_ttl_seconds, 5.0);
        assert_eq!(settings.width_cache_ttl_seconds, 5.0);
        assert_eq!(settings.padding_side, PaddingSide::Both);
        assert!(!settings.minimalist && !settings.global_bold && !settings.inherit_separator_colors);
    }

    #[test]
    fn unported_features_decline() {
        for extra in [
            r#","powerline":{"enabled":true}"#,
            r#","numberFormat":{}"#,
            r#","updatemessage":{"message":"hi","remaining":2}"#,
            r#","overrideForegroundColor":"gradient:rainbow""#,
            r#","colorLevel":4"#,
            r#","colorLevel":2.5"#,
            r#","defaultPaddingSide":"top""#,
            r#","gitCacheTtlSeconds":90"#,
            r#","globalBold":"yes""#,
            r#","powerline":{"separators":[1]}"#,
            r#","powerline":[]"#,
            r#","installation":{"method":"auto-update"}"#,
            r#","installation":{"method":"other"}"#,
            r#","updatemessage":{"message":5}"#,
            r#","updatemessage":{"remaining":"x"}"#,
        ] {
            assert!(with(extra).is_err(), "{extra}");
        }
        for extra in [r#","maxWidth":10"#, r#","dim":"half""#, r#","merge":"x""#, r#","metadata":{"a":1}"#, r#","color":"gradient:x""#, r#","timeout":5"#] {
            assert!(item(extra).is_err(), "{extra}");
        }
        assert!(parse("not json").is_err());
        assert!(parse(r#"{"version":4}"#).is_err());
        assert!(parse(r#"{"version":4,"lines":[]}"#).is_err());
        assert!(parse(r#"{"version":4,"lines":[{}]}"#).is_err());
        assert!(parse(r#"{"version":4,"lines":[[{"type":"model"}]]}"#).is_err());
        assert!(parse(r#"{"version":4,"lines":[[{"id":"1"}]]}"#).is_err());
    }

    #[test]
    fn accepted_options_are_read() {
        let settings = with(
            r#","colorLevel":3,"defaultPaddingSide":"left","overrideBackgroundColor":"none","overrideForegroundColor":"red","powerline":{"enabled":false,"separators":[""]},"updatemessage":{"message":" ","remaining":3},"installation":{"method":"pinned","installedVersion":"2.2.19"},"unknownKey":1"#,
        )
        .unwrap();
        assert_eq!(settings.level, Level(3));
        assert_eq!(settings.padding_side, PaddingSide::Left);
        assert_eq!(settings.override_background, None);
        assert_eq!(settings.override_foreground.as_deref(), Some("red"));
        assert_eq!(with(r#","defaultPaddingSide":"right""#).unwrap().padding_side, PaddingSide::Right);
        assert!(with(r#","installation":{"method":"self-managed"}"#).is_ok());
        assert!(with(r#","installation":{"method":"auto-update","packageManager":"bun"}"#).is_ok());

        let settings = item(
            r#","dim":"parens","merge":"no-padding","bold":true,"rawValue":true,"metadata":{"hide":"no-git, zero","x":"true"},"excludeFromAutoAlign":false"#,
        )
        .unwrap();
        let first = &settings.lines[0][0];
        assert_eq!((first.dim, first.merge, first.bold, first.raw_value), (Dim::Parens, Merge::NoPadding, true, true));
        assert!(first.hides("zero") && first.hides("no-git") && !first.hides("no-upstream"));
        assert!(first.flag("x") && !first.flag("hide") && !first.is_separator_kind());
        let plain = item(r#","dim":true,"merge":true"#).unwrap().lines[0][0].clone();
        assert_eq!((plain.dim, plain.merge), (Dim::On, Merge::Yes));
    }
}
