//! Property tests: invariants of the text layer, and agreement between the
//! selective transcript parser and the reference one on generated input.

use ccstatusline_rust::ansi::{strip_sgr, truncate, visible_text, visible_width};
use ccstatusline_rust::jsnum::{number_to_string, parse_int, to_fixed};
use ccstatusline_rust::transcript::record::parse;
use ccstatusline_rust::transcript::reference::parse_reference;
use ccstatusline_rust::transcript::{analyze, Options, Parser};
use ccstatusline_rust::width::grapheme;
use proptest::prelude::*;
use serde_json::{json, Value};

/// `Number.prototype.toFixed` results computed by Node, one `value<TAB>digits<TAB>expected` per line.
const TO_FIXED_GOLDEN: &str = include_str!("data/to_fixed.tsv");

fn unhex(hex: &str) -> String {
    let bytes = (0..hex.len()).step_by(2).map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap()).collect();
    String::from_utf8(bytes).unwrap()
}

/// Widths and cuts computed by the original's own code, and graphemes by its
/// runtime: one `W<TAB>text<TAB>width`, `T<TAB>text<TAB>max width<TAB>ellipsis<TAB>result`
/// or `G<TAB>text<TAB>byte length of each grapheme` per line, text in hex.
/// `CCSTATUSLINE_RS_WIDTH_VECTORS` names another file of them to check instead.
#[test]
fn widths_cuts_and_graphemes_match_the_original_on_recorded_vectors() {
    let mut checked = 0;
    let vectors = std::env::var("CCSTATUSLINE_RS_WIDTH_VECTORS")
        .map_or_else(|_| include_str!("data/width.tsv").to_string(), |path| std::fs::read_to_string(path).unwrap());
    for line in vectors.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let text = unhex(fields[1]);
        match fields[0] {
            "W" => assert_eq!(visible_width(&text), fields[2].parse::<usize>().unwrap(), "width of {text:?}"),
            "G" => {
                let mut lengths = Vec::new();
                let mut rest = text.as_str();
                while !rest.is_empty() {
                    lengths.push(grapheme(rest).len().to_string());
                    rest = &rest[grapheme(rest).len()..];
                }
                assert_eq!(lengths.join(","), fields[2], "graphemes of {text:?}");
            }
            _ => assert_eq!(truncate(&text, fields[2].parse().unwrap(), fields[3] == "1"), unhex(fields[4]), "{text:?} cut to {}", fields[2]),
        }
        checked += 1;
    }
    assert!(checked > 18000);
}

#[test]
fn number_to_string_matches_node_on_recorded_vectors() {
    let mut checked = 0;
    for line in include_str!("data/number_to_string.tsv").lines() {
        let (bits, expected) = line.split_once('\t').unwrap();
        let value = f64::from_bits(u64::from_str_radix(bits, 16).unwrap());
        assert_eq!(number_to_string(value), expected, "String({value:e})");
        checked += 1;
    }
    assert!(checked > 6000);
}

#[test]
fn to_fixed_matches_node_on_recorded_vectors() {
    let mut checked = 0;
    for line in TO_FIXED_GOLDEN.lines() {
        let mut fields = line.split('\t');
        let (value, digits, expected) = (fields.next().unwrap(), fields.next().unwrap(), fields.next().unwrap());
        let value: f64 = value.parse().unwrap();
        assert_eq!(to_fixed(value, digits.parse().unwrap()), expected, "({value}).toFixed({digits})");
        checked += 1;
    }
    assert!(checked > 6000);
}

/// Printable text with color codes and hyperlinks mixed in.
fn styled_text() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        4 => "[ -~]{0,6}",
        1 => (0u8..108).prop_map(|code| format!("\x1b[{code}m")),
        1 => (0u8..=255).prop_map(|code| format!("\x1b[38;5;{code}m")),
        1 => "[a-z]{1,8}".prop_map(|host| format!("\x1b]8;;https://{host}\x1b\\")),
        1 => Just("\x1b]8;;\x1b\\".to_string()),
    ];
    proptest::collection::vec(piece, 0..12).prop_map(|pieces| pieces.concat())
}

/// A JSON value shaped like parts of a transcript record, with the keys the
/// status line reads and values of every type in every position.
fn json_value(depth: u32) -> BoxedStrategy<Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        (-5i64..2_000_000).prop_map(Value::from),
        (-10.0f64..1e7).prop_map(|number| json!(number)),
        prop_oneof![
            Just("system"),
            Just("assistant"),
            Just("user"),
            Just("compact_boundary"),
            Just("auto"),
            Just("manual"),
            Just("<synthetic>"),
            Just(""),
            Just("end_turn"),
            Just("2026-01-01T00:00:10.000Z"),
            Just("2026-01-01T02:30:00.500Z"),
            Just("<local-command-stdout>Set effort level to high"),
            Just("m1"),
            Just("m2"),
        ]
        .prop_map(Value::from),
    ];
    if depth == 0 {
        return leaf.boxed();
    }
    let key = prop_oneof![
        Just("type"),
        Just("subtype"),
        Just("isSidechain"),
        Just("isApiErrorMessage"),
        Just("timestamp"),
        Just("compactMetadata"),
        Just("message"),
        Just("usage"),
        Just("id"),
        Just("model"),
        Just("stop_reason"),
        Just("content"),
        Just("input_tokens"),
        Just("output_tokens"),
        Just("cache_creation_input_tokens"),
        Just("cache_read_input_tokens"),
        Just("trigger"),
        Just("preTokens"),
        Just("postTokens"),
        Just("other"),
    ];
    prop_oneof![
        2 => leaf,
        3 => proptest::collection::vec((key, json_value(depth - 1)), 0..6).prop_map(|entries| Value::Object(entries.into_iter().map(|(key, value)| (key.to_string(), value)).collect())),
        1 => proptest::collection::vec(json_value(depth - 1), 0..3).prop_map(Value::Array),
    ]
    .boxed()
}

/// A transcript line: mostly well-formed records, sometimes anything at all.
fn transcript_line() -> impl Strategy<Value = String> {
    let record = (
        json_value(2),
        json_value(1),
        prop_oneof![Just("system"), Just("assistant"), Just("user")],
        prop_oneof![Just("compact_boundary"), Just("other")],
        any::<bool>(),
    )
        .prop_map(|(message, meta, kind, subtype, timed)| {
            let mut record = json!({"type": kind, "subtype": subtype, "message": message, "compactMetadata": meta});
            if timed {
                record["timestamp"] = json!("2026-01-01T00:00:10.000Z");
            }
            record.to_string()
        });
    prop_oneof![3 => record, 1 => json_value(3).prop_map(|value| value.to_string())]
}

proptest! {
    #[test]
    fn truncation_never_exceeds_the_width(text in styled_text(), width in 0usize..40) {
        let cut = truncate(&text, width as f64, true);
        prop_assert!(visible_width(&cut) <= width);
        if visible_width(&text) <= width && width > 0 {
            prop_assert_eq!(&cut, &text);
        }
        let plain_cut = truncate(&text, width as f64, false);
        prop_assert!(visible_text(&text).starts_with(&visible_text(&plain_cut)));
    }

    #[test]
    fn visible_text_ignores_color_codes(text in styled_text()) {
        prop_assert_eq!(visible_text(&strip_sgr(&text)), visible_text(&text));
        prop_assert!(!visible_text(&text).contains('\x1b'));
    }

    #[test]
    fn parse_int_reads_what_it_printed(number in any::<i32>(), suffix in "[a-z ]{0,4}") {
        prop_assert_eq!(parse_int(&format!("  {number}{suffix}")), Some(i64::from(number)));
    }

    #[test]
    fn selective_parser_agrees_with_the_reference(line in transcript_line()) {
        let reference = parse_reference(&line).unwrap();
        prop_assert_eq!(parse(line.as_bytes()).unwrap(), reference);
    }

    #[test]
    fn selective_scan_agrees_with_the_reference(lines in proptest::collection::vec(transcript_line(), 0..12), duration in any::<bool>(), effort in any::<bool>()) {
        let transcript = lines.join("\n");
        let options = Options { session_duration: duration, effort };
        let selective = analyze(transcript.as_bytes(), options, Parser::Selective);
        let reference = analyze(transcript.as_bytes(), options, Parser::Reference);
        prop_assert_eq!(selective, reference);
    }
}
