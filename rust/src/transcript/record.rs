//! One transcript line, reduced to the fields the status line reads.
//!
//! Two parsers produce the same [`Record`]: [`parse`] here, which walks the
//! JSON once and keeps nothing it does not need, and
//! [`parse_reference`](super::reference::parse_reference), which builds the
//! whole document first. The second is the plain reading of what the original
//! does with `JSON.parse`; tests hold the first to it.

use std::fmt;

use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

/// Text that marks a transcript record as a possible effort change.
pub const EFFORT_MARKERS: [&str; 2] = ["<local-command-stdout>Set effort level to ", "<local-command-stdout>Set model to "];

/// A `timestamp` field.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Timestamp {
    /// Absent, or a value JavaScript treats as false.
    #[default]
    None,
    /// A non-empty string.
    Text(String),
    /// Some other truthy value, which the original would hand to `Date.parse`.
    Other,
}

/// A `stop_reason` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StopReason {
    /// The message has no such property.
    #[default]
    Absent,
    /// Present and `null`.
    Null,
    /// Present and truthy.
    Truthy,
    /// Present and falsy, but not `null`.
    Falsy,
}

/// Token counts of one `usage` object, each clamped to a non-negative number.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Usage {
    /// `input_tokens`
    pub input: f64,
    /// `output_tokens`
    pub output: f64,
    /// `cache_creation_input_tokens`
    pub creation: f64,
    /// `cache_read_input_tokens`
    pub read: f64,
    /// Whether `input_tokens` and `output_tokens` are both numbers.
    pub has_counts: bool,
}

/// The `message` object of a record.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Message {
    /// A non-empty string `id`.
    pub id: Option<String>,
    /// Whether `model` is the synthetic-response marker.
    pub is_synthetic: bool,
    /// `usage`, when truthy.
    pub usage: Option<Usage>,
    /// `stop_reason`
    pub stop_reason: StopReason,
    /// `content`, kept only when it is a string holding an effort marker.
    pub effort_text: Option<String>,
}

/// `compactMetadata` of a compaction boundary.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompactMeta {
    /// `trigger`, when a string.
    pub trigger: Option<String>,
    /// `preTokens`, when a number.
    pub pre_tokens: Option<f64>,
    /// `postTokens`, when a number.
    pub post_tokens: Option<f64>,
}

/// The parts of a transcript line the status line reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Record {
    /// `type`, when a string.
    pub kind: Option<String>,
    /// Whether `subtype` is `compact_boundary`.
    pub is_compact_subtype: bool,
    /// Whether `isSidechain` is exactly `true`.
    pub is_sidechain: bool,
    /// Whether `isApiErrorMessage` is truthy.
    pub is_api_error: bool,
    /// Whether `isApiErrorMessage` is exactly `true`.
    pub is_api_error_exact: bool,
    /// `timestamp`
    pub timestamp: Timestamp,
    /// `compactMetadata`, when an object.
    pub compact_meta: Option<CompactMeta>,
    /// `message`, when an object.
    pub message: Option<Message>,
}

impl Record {
    /// Whether this record marks a context compaction of the main conversation.
    pub fn is_compact_boundary(&self) -> bool {
        self.kind.as_deref() == Some("system") && self.is_compact_subtype && !self.is_sidechain
    }
}

pub(super) fn clamp(value: Option<f64>) -> f64 {
    value.filter(|number| number.is_finite()).map_or(0.0, |number| number.max(0.0))
}

/// Whether text holds one of the [`EFFORT_MARKERS`].
pub(super) fn has_effort_marker(text: &str) -> bool {
    EFFORT_MARKERS.iter().any(|marker| text.contains(marker))
}

/// What a JSON value looks like to JavaScript, without keeping its contents.
#[derive(Debug, Clone, PartialEq, Default)]
enum Seen {
    #[default]
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    /// A string not worth keeping: only whether it is empty.
    SkippedText(bool),
    Container,
}

impl Seen {
    fn truthy(&self) -> bool {
        match self {
            Seen::Null => false,
            Seen::Bool(flag) => *flag,
            Seen::Number(number) => *number != 0.0,
            Seen::Text(text) => !text.is_empty(),
            Seen::SkippedText(is_empty) => !is_empty,
            Seen::Container => true,
        }
    }
}

/// Reads any JSON value into a [`Seen`]. Strings are kept when `keep` says so.
struct Probe {
    keep: fn(&str) -> bool,
}

impl<'de> Visitor<'de> for Probe {
    type Value = Seen;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any JSON value")
    }
    fn visit_unit<E>(self) -> Result<Seen, E> {
        Ok(Seen::Null)
    }
    fn visit_bool<E>(self, flag: bool) -> Result<Seen, E> {
        Ok(Seen::Bool(flag))
    }
    fn visit_u64<E>(self, number: u64) -> Result<Seen, E> {
        Ok(Seen::Number(number as f64))
    }
    fn visit_i64<E>(self, number: i64) -> Result<Seen, E> {
        Ok(Seen::Number(number as f64))
    }
    fn visit_f64<E>(self, number: f64) -> Result<Seen, E> {
        Ok(Seen::Number(number))
    }
    fn visit_str<E>(self, text: &str) -> Result<Seen, E> {
        Ok(if (self.keep)(text) { Seen::Text(text.to_string()) } else { Seen::SkippedText(text.is_empty()) })
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Seen, A::Error> {
        while items.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Seen::Container)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Seen, A::Error> {
        while entries.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(Seen::Container)
    }
}

fn keep_short(text: &str) -> bool {
    text.len() <= 256
}

/// Any value, keeping short strings.
struct Loose(Seen);

impl<'de> Deserialize<'de> for Loose {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Probe { keep: keep_short }).map(Loose)
    }
}

impl Loose {
    fn text(self) -> Option<String> {
        match self.0 {
            Seen::Text(text) => Some(text),
            _ => None,
        }
    }
    fn number(&self) -> Option<f64> {
        match self.0 {
            Seen::Number(number) => Some(number),
            _ => None,
        }
    }
}

/// A `content` value: kept only when it is a string holding an effort marker.
struct EffortText(Option<String>);

impl<'de> Deserialize<'de> for EffortText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let seen = deserializer.deserialize_any(Probe { keep: has_effort_marker })?;
        Ok(EffortText(Loose(seen).text()))
    }
}

/// Reads an object's entries through `on_entry`, or returns `None` for any
/// value that is not an object. A repeated key overwrites, as `JSON.parse` does.
struct ObjectReader<T, F> {
    start: T,
    on_entry: F,
}

impl<'de, T, F> Visitor<'de> for ObjectReader<T, F>
where
    F: FnMut(&mut T, &str, Reader<'_>) -> Result<(), ()>,
{
    type Value = Option<T>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any JSON value")
    }
    fn visit_unit<E>(self) -> Result<Option<T>, E> {
        Ok(None)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Option<T>, E> {
        Ok(None)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Option<T>, E> {
        Ok(None)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Option<T>, E> {
        Ok(None)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Option<T>, E> {
        Ok(None)
    }
    fn visit_str<E>(self, _: &str) -> Result<Option<T>, E> {
        Ok(None)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Option<T>, A::Error> {
        while items.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }
    fn visit_map<A: MapAccess<'de>>(mut self, mut entries: A) -> Result<Option<T>, A::Error> {
        let mut failure: Option<A::Error> = None;
        while let Some(key) = entries.next_key::<std::borrow::Cow<'de, str>>()? {
            let mut consumed = false;
            let mut read = |field: Field| -> Result<Seen, ()> {
                consumed = true;
                let result = match field {
                    Field::Loose => entries.next_value::<Loose>().map(|value| value.0),
                    Field::Effort => entries.next_value::<EffortText>().map(|value| value.0.map_or(Seen::Null, Seen::Text)),
                    Field::Nested(slot) => entries.next_value_seed(slot).map(|()| Seen::Container),
                };
                result.map_err(|error| failure = Some(error))
            };
            let outcome = (self.on_entry)(&mut self.start, &key, &mut read);
            if let Some(error) = failure.take() {
                return Err(error);
            }
            if outcome.is_err() || !consumed {
                entries.next_value::<IgnoredAny>()?;
            }
        }
        Ok(Some(self.start))
    }
}

/// Reads the current entry's value in the way the caller asks.
type Reader<'r> = &'r mut dyn FnMut(Field) -> Result<Seen, ()>;

/// How an object entry's value should be read.
enum Field<'s> {
    /// As a [`Loose`] value.
    Loose,
    /// As `content`.
    Effort,
    /// As a nested object written into a slot.
    Nested(NestedSlot<'s>),
}

/// Destination for a nested object.
enum NestedSlot<'s> {
    Message(&'s mut Option<Message>),
    Meta(&'s mut Option<CompactMeta>),
    Usage(&'s mut Option<Usage>),
}

impl<'de> serde::de::DeserializeSeed<'de> for NestedSlot<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        match self {
            NestedSlot::Message(slot) => *slot = deserializer.deserialize_any(ObjectReader { start: Message::default(), on_entry: read_message_entry })?,
            NestedSlot::Meta(slot) => *slot = deserializer.deserialize_any(ObjectReader { start: CompactMeta::default(), on_entry: read_meta_entry })?,
            NestedSlot::Usage(slot) => {
                // A truthy value that is not an object still counts as usage, with every count zero.
                let mut truthy_other = false;
                let object = deserializer.deserialize_any(UsageReader { truthy_other: &mut truthy_other })?;
                *slot = object.or(truthy_other.then(Usage::default));
            }
        }
        Ok(())
    }
}

fn read_meta_entry(meta: &mut CompactMeta, key: &str, read: Reader<'_>) -> Result<(), ()> {
    match key {
        "trigger" => meta.trigger = Loose(read(Field::Loose)?).text(),
        "preTokens" => meta.pre_tokens = Loose(read(Field::Loose)?).number(),
        "postTokens" => meta.post_tokens = Loose(read(Field::Loose)?).number(),
        _ => {}
    }
    Ok(())
}

fn read_message_entry(message: &mut Message, key: &str, read: Reader<'_>) -> Result<(), ()> {
    match key {
        "id" => message.id = Loose(read(Field::Loose)?).text().filter(|id| !id.is_empty()),
        "model" => message.is_synthetic = Loose(read(Field::Loose)?).text().as_deref() == Some("<synthetic>"),
        "usage" => {
            message.usage = None;
            read(Field::Nested(NestedSlot::Usage(&mut message.usage)))?;
        }
        "stop_reason" => {
            let seen = read(Field::Loose)?;
            message.stop_reason = if seen == Seen::Null {
                StopReason::Null
            } else if seen.truthy() {
                StopReason::Truthy
            } else {
                StopReason::Falsy
            };
        }
        "content" => message.effort_text = Loose(read(Field::Effort)?).text(),
        _ => {}
    }
    Ok(())
}

fn read_record_entry(record: &mut Record, key: &str, read: Reader<'_>) -> Result<(), ()> {
    match key {
        "type" => record.kind = Loose(read(Field::Loose)?).text(),
        "subtype" => record.is_compact_subtype = Loose(read(Field::Loose)?).text().as_deref() == Some("compact_boundary"),
        "isSidechain" => record.is_sidechain = read(Field::Loose)? == Seen::Bool(true),
        "isApiErrorMessage" => {
            let seen = read(Field::Loose)?;
            record.is_api_error = seen.truthy();
            record.is_api_error_exact = seen == Seen::Bool(true);
        }
        "timestamp" => {
            record.timestamp = match read(Field::Loose)? {
                Seen::Text(text) if !text.is_empty() => Timestamp::Text(text),
                seen if seen.truthy() => Timestamp::Other,
                _ => Timestamp::None,
            };
        }
        "compactMetadata" => {
            record.compact_meta = None;
            read(Field::Nested(NestedSlot::Meta(&mut record.compact_meta)))?;
        }
        "message" => {
            record.message = None;
            read(Field::Nested(NestedSlot::Message(&mut record.message)))?;
        }
        _ => {}
    }
    Ok(())
}

/// Reads a `usage` value: an object's counts, or whether another value is truthy.
struct UsageReader<'s> {
    truthy_other: &'s mut bool,
}

impl<'de> Visitor<'de> for UsageReader<'_> {
    type Value = Option<Usage>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any JSON value")
    }
    fn visit_unit<E>(self) -> Result<Option<Usage>, E> {
        Ok(None)
    }
    fn visit_bool<E>(self, flag: bool) -> Result<Option<Usage>, E> {
        *self.truthy_other = flag;
        Ok(None)
    }
    fn visit_u64<E>(self, number: u64) -> Result<Option<Usage>, E> {
        *self.truthy_other = number != 0;
        Ok(None)
    }
    fn visit_i64<E>(self, number: i64) -> Result<Option<Usage>, E> {
        *self.truthy_other = number != 0;
        Ok(None)
    }
    fn visit_f64<E>(self, number: f64) -> Result<Option<Usage>, E> {
        *self.truthy_other = number != 0.0;
        Ok(None)
    }
    fn visit_str<E>(self, text: &str) -> Result<Option<Usage>, E> {
        *self.truthy_other = !text.is_empty();
        Ok(None)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Option<Usage>, A::Error> {
        while items.next_element::<IgnoredAny>()?.is_some() {}
        *self.truthy_other = true;
        Ok(None)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Option<Usage>, A::Error> {
        let mut raw: [Option<f64>; 4] = [None; 4];
        while let Some(key) = entries.next_key::<std::borrow::Cow<'de, str>>()? {
            let slot = match &*key {
                "input_tokens" => 0,
                "output_tokens" => 1,
                "cache_creation_input_tokens" => 2,
                "cache_read_input_tokens" => 3,
                _ => {
                    entries.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            raw[slot] = entries.next_value::<Loose>()?.number();
        }
        Ok(Some(Usage {
            input: clamp(raw[0]),
            output: clamp(raw[1]),
            creation: clamp(raw[2]),
            read: clamp(raw[3]),
            has_counts: raw[0].is_some() && raw[1].is_some(),
        }))
    }
}

/// Parses a line, keeping only what a [`Record`] holds.
///
/// `Err` means the line is not JSON this parser accepts. A line cut short is
/// one `JSON.parse` rejects too; for any other error the two may differ, so
/// callers decline rather than guess.
pub fn parse(line: &[u8]) -> Result<Record, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_slice(line);
    let record = deserializer.deserialize_any(ObjectReader { start: Record::default(), on_entry: read_record_entry })?;
    deserializer.end()?;
    Ok(record.unwrap_or_default())
}
