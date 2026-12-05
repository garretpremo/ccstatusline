//! Assembling status lines from rendered widgets: separators, padding, merge
//! groups, flexible space and truncation, in the order the original applies
//! them.

use crate::ansi::{replace_spaces_for_output, restore_style_after_resets, sanitize, splits_a_character, strip_sgr, truncate, visible_text, visible_width};
use crate::color::{ansi_code, apply, chalk_gray, chalk_reset, Dim, Style};
use crate::jstext::trim;
use crate::settings::{Item, Merge, PaddingSide, Settings};
use crate::unsupported::{unsupported, Fast};
use crate::widgets::{check_item, colors_only_its_runs, default_color, preserves_colors, render, Context};

/// Columns kept free at the right edge for Claude Code's own padding.
const RESERVED_COLUMNS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Separator,
    Flex,
    Widget,
}

struct Element<'a> {
    content: String,
    kind: Kind,
    item: &'a Item,
    merges_with_next: bool,
}

/// How a separator character is spaced out.
fn format_separator(separator: &str) -> String {
    match separator {
        "|" => " | ".into(),
        " " => " ".into(),
        "," => ", ".into(),
        "-" => " - ".into(),
        other => other.into(),
    }
}

/// Whether the item is a separator that renders only whitespace.
fn is_spacing_separator(item: &Item, settings: &Settings) -> bool {
    item.kind == "separator" && item.character.as_deref().or(settings.default_separator.as_deref()).is_some_and(|character| trim(character).is_empty())
}

/// Applies a style with the global overrides on top.
fn styled(text: &str, style: Style<'_>, settings: &Settings) -> String {
    let style = Style {
        foreground: settings.override_foreground.as_deref().or(style.foreground),
        background: settings.override_background.as_deref().or(style.background),
        bold: settings.global_bold || style.bold,
        ..style
    };
    apply(text, style, settings.level)
}

fn item_default_color(item: &Item) -> &'static str {
    default_color(&item.kind).unwrap_or("white")
}

/// Empties decorative `custom-text` items that opted into hiding with the
/// widget they are merged with, when that widget rendered nothing.
fn apply_merge_target_hiding(items: &[Item], contents: &mut [String]) {
    let mut segment_start = 0;
    for boundary in 0..=items.len() {
        if boundary < items.len() && !items[boundary].is_separator_kind() {
            continue;
        }
        let mut chain_start = segment_start;
        for index in segment_start..boundary {
            let links_to_next = items[index].merge != Merge::No && index + 1 < boundary;
            if links_to_next {
                continue;
            }
            let chain = chain_start..=index;
            chain_start = index + 1;
            if chain.clone().count() < 2 {
                continue;
            }
            for position in chain.clone() {
                let item = &items[position];
                if item.kind != "custom-text" || !item.hides("merge-target-hidden") {
                    continue;
                }
                let is_target = |candidate: &usize| items[*candidate].kind != "custom-text";
                let target = (position + 1..=*chain.end()).find(is_target).or_else(|| (*chain.start()..position).rev().find(is_target));
                if target.is_some_and(|target| contents[target].is_empty()) {
                    contents[position].clear();
                }
            }
        }
        segment_start = boundary + 1;
    }
}

/// Whether the merge that starts at `index` stops at a widget that renders nothing.
fn merge_ends_at_empty_widget(items: &[Item], contents: &[String], index: usize) -> bool {
    for next in index + 1..items.len() {
        if items[next].is_separator_kind() || !contents[next].is_empty() {
            return false;
        }
        if items[next].merge == Merge::No {
            return true;
        }
    }
    false
}

/// Decides whether the separator at `index` renders, and whether it replaces
/// spacing separators left before an empty widget. Returns the index of the
/// content it follows.
fn separator_anchor(items: &[Item], contents: &[String], index: usize, settings: &Settings) -> Option<(usize, bool)> {
    let mut replaces_spacing = false;
    let mut follows_separator_in_run = false;
    let mut crossed_empty = false;
    let mut crossed_unmerged_empty = false;
    for previous in (0..index).rev() {
        let item = &items[previous];
        if item.kind == "separator" {
            if !crossed_empty {
                follows_separator_in_run = true;
                continue;
            }
            if !is_spacing_separator(item, settings) {
                return None;
            }
            replaces_spacing = true;
            continue;
        }
        if item.kind == "flex-separator" {
            return None;
        }
        if !contents[previous].is_empty() {
            let owns_boundary = item.merge == Merge::No || !crossed_empty || crossed_unmerged_empty;
            return owns_boundary.then_some((previous, replaces_spacing && !follows_separator_in_run));
        }
        crossed_empty = true;
        if item.merge == Merge::No {
            crossed_unmerged_empty = true;
        }
    }
    None
}

/// A widget's text when it carries its own colors: cut to the item's width,
/// stripped of those colors under a global foreground, and with the item's
/// background, bold and dim put back after each reset the text makes.
fn preserved_text(item: &Item, content: &str, settings: &Settings) -> String {
    let mut text = match item.max_width.filter(|max_width| *max_width > 0.0) {
        Some(max_width) if visible_width(content) as f64 > max_width => truncate(content, max_width, false),
        _ => content.to_string(),
    };
    if settings.override_foreground.is_some() {
        text = strip_sgr(&text);
    }
    let background =
        settings.override_background.as_deref().or(item.background.as_deref()).map(|spec| ansi_code(spec, settings.level, true)).unwrap_or_default();
    restore_style_after_resets(&text, &background, settings.global_bold || item.bold, item.dim == Dim::On)
}

fn build_elements<'a>(items: &'a [Item], contents: &[String], settings: &Settings) -> Vec<Element<'a>> {
    let mut elements: Vec<Element<'a>> = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        if item.kind == "separator" {
            let Some((anchor, drop_spacing)) = separator_anchor(items, contents, index, settings) else {
                continue;
            };
            if drop_spacing {
                while elements.last().is_some_and(|last| is_spacing_separator(last.item, settings)) {
                    elements.pop();
                }
            }
            let character = item.character.as_deref().or(settings.default_separator.as_deref()).unwrap_or("|");
            let mut style = Style {
                foreground: Some(item.color.as_deref().unwrap_or("brightBlack")),
                background: item.background.as_deref(),
                bold: item.bold,
                dim: item.dim,
                keep_colored_runs: false,
            };
            if settings.inherit_separator_colors && item.color.is_none() && item.background.is_none() {
                let source = &items[anchor];
                style = Style {
                    foreground: Some(source.color.as_deref().unwrap_or_else(|| item_default_color(source))),
                    background: source.background.as_deref(),
                    bold: source.bold,
                    dim: source.dim,
                    keep_colored_runs: false,
                };
            }
            elements.push(Element { content: styled(&format_separator(character), style, settings), kind: Kind::Separator, item, merges_with_next: false });
            continue;
        }
        if item.kind == "flex-separator" {
            elements.push(Element { content: String::new(), kind: Kind::Flex, item, merges_with_next: false });
            continue;
        }
        if contents[index].is_empty() {
            continue;
        }
        let colors_own_runs = colors_only_its_runs(item);
        let keeps_colors = preserves_colors(item);
        let style = Style {
            foreground: (!keeps_colors).then(|| item.color.as_deref().unwrap_or_else(|| item_default_color(item))),
            background: item.background.as_deref(),
            bold: item.bold,
            dim: item.dim,
            keep_colored_runs: colors_own_runs,
        };
        // A global foreground override owns the foreground: the widget's own runs lose their colors.
        let text = if keeps_colors {
            preserved_text(item, &contents[index], settings)
        } else if colors_own_runs && settings.override_foreground.is_some() {
            strip_sgr(&contents[index])
        } else {
            contents[index].clone()
        };
        elements.push(Element {
            content: styled(&text, style, settings),
            kind: Kind::Widget,
            item,
            merges_with_next: item.merge != Merge::No && !merge_ends_at_empty_widget(items, contents, index),
        });
    }
    elements
}

/// Adds the default separator and padding around each element. A flex
/// separator comes out as `None`.
fn finish_elements(elements: &[Element<'_>], settings: &Settings) -> Vec<Option<String>> {
    let padding = settings.default_padding.as_deref().unwrap_or("");
    let (leading, trailing) = match settings.padding_side {
        PaddingSide::Left => (padding, ""),
        PaddingSide::Right => ("", padding),
        PaddingSide::Both => (padding, padding),
    };
    let default_separator = settings.default_separator.as_deref().filter(|separator| !separator.is_empty()).map(format_separator).unwrap_or_default();
    let has_override = settings.override_background.is_some() || settings.override_foreground.is_some();
    let mut finished = Vec::with_capacity(elements.len() * 2);

    for (index, element) in elements.iter().enumerate() {
        let previous = index.checked_sub(1).map(|previous| &elements[previous]);
        let add_separator = !default_separator.is_empty()
            && element.kind != Kind::Flex
            && previous.is_some_and(|previous| previous.kind != Kind::Flex && !previous.merges_with_next);
        if let (true, Some(previous)) = (add_separator, previous) {
            finished.push(Some(if settings.inherit_separator_colors {
                let own_color = previous.item.color.as_deref();
                let foreground = own_color.or_else(|| (previous.kind == Kind::Widget).then(|| item_default_color(previous.item)));
                let style = Style {
                    foreground,
                    background: previous.item.background.as_deref(),
                    bold: previous.item.bold,
                    dim: previous.item.dim,
                    keep_colored_runs: false,
                };
                styled(&default_separator, style, settings)
            } else if has_override {
                styled(&default_separator, Style::default(), settings)
            } else {
                default_separator.clone()
            }));
        }

        match element.kind {
            Kind::Flex => finished.push(None),
            Kind::Separator => finished.push(Some(element.content.clone())),
            Kind::Widget => {
                let next = elements.get(index + 1);
                let omit_leading = previous.is_some_and(|previous| previous.item.merge == Merge::NoPadding && previous.merges_with_next);
                let omit_trailing = element.item.merge == Merge::NoPadding && element.merges_with_next && next.is_some_and(|next| next.kind == Kind::Widget);
                let background = element.item.background.as_deref();
                let pad = |side: &str, omit: bool| -> String {
                    if omit || side.is_empty() {
                        String::new()
                    } else if background.is_some() || has_override {
                        styled(side, Style { background, dim: Dim::Off, ..Style::default() }, settings)
                    } else {
                        chalk_reset(side, settings.level)
                    }
                };
                finished.push(Some(if padding.is_empty() {
                    element.content.clone()
                } else {
                    format!("{}{}{}", pad(leading, omit_leading), element.content, pad(trailing, omit_trailing))
                }));
            }
        }
    }
    finished
}

/// Joins the finished elements, spreading the free width over the flex separators.
fn join_with_flex(finished: &[Option<String>], width: Option<usize>, settings: &Settings) -> String {
    let has_flex = finished.iter().any(Option::is_none);
    let Some(width) = width.filter(|_| has_flex) else {
        let fallback = chalk_gray(" | ", settings.level);
        return finished.iter().map(|element| element.as_deref().unwrap_or(&fallback)).collect();
    };
    let parts: Vec<String> = finished.split(Option::is_none).map(|part| part.iter().flatten().map(String::as_str).collect()).collect();
    let mut content_width = 0;
    for part in &parts {
        content_width += visible_width(part);
    }
    let flex_count = parts.len() - 1;
    let free = width.saturating_sub(content_width);
    let mut line = String::new();
    for (index, part) in parts.iter().enumerate() {
        line.push_str(part);
        if index < flex_count {
            line.push_str(&" ".repeat(free / flex_count + usize::from(index < free % flex_count)));
        }
    }
    line
}

/// Renders one line of items from their already-rendered contents.
fn render_line(items: &[Item], contents: &[String], settings: &Settings, width: Option<usize>) -> String {
    let mut elements = build_elements(items, contents, settings);
    if elements.is_empty() {
        return String::new();
    }
    while elements.last().is_some_and(|last| last.kind == Kind::Separator) {
        elements.pop();
    }
    if width.is_none() {
        // Without a width a flex separator falls back to " | "; a spacing-only
        // separator beside it would double the gap.
        let mut index = elements.len();
        while index > 0 {
            index -= 1;
            let beside_flex = (index > 0 && elements[index - 1].kind == Kind::Flex) || elements.get(index + 1).is_some_and(|next| next.kind == Kind::Flex);
            if elements[index].kind == Kind::Separator && is_spacing_separator(elements[index].item, settings) && beside_flex {
                elements.remove(index);
            }
        }
    }
    let line = join_with_flex(&finish_elements(&elements, settings), width, settings);
    match width {
        Some(width) if visible_width(&line) > width => truncate(&line, width as f64, true),
        _ => line,
    }
}

/// The original cuts a two-character escape sequence after one UTF-16 unit,
/// leaving half a character behind, which only it can print.
fn declines_split_character(text: &str) -> Fast<()> {
    if splits_a_character(text) {
        return unsupported("escape sequence the original cuts mid-character");
    }
    Ok(())
}

/// Renders every configured line into the text the status line prints.
pub fn render_lines(context: &Context<'_>) -> Fast<String> {
    let settings = context.settings;
    let width = context.terminal_width.filter(|width| *width > 0).map(|width| width.saturating_sub(RESERVED_COLUMNS));
    settings.lines.iter().flatten().try_for_each(check_item)?;
    // Usage is the likeliest reason to decline (a stale shared cache), so settle
    // it before paying for git or a transcript scan the original would repeat.
    let needs_usage = settings.lines.iter().flatten().any(|item| matches!(item.kind.as_str(), "session-usage" | "weekly-usage" | "reset-timer"));
    if needs_usage {
        context.usage()?;
    }
    let mut all_contents: Vec<Vec<String>> = settings.lines.iter().map(|items| vec![String::new(); items.len()]).collect();
    // Custom commands run last: were another widget to decline after one ran,
    // the original would run it a second time.
    for commands in [false, true] {
        for (items, contents) in settings.lines.iter().zip(&mut all_contents) {
            for (item, content) in items.iter().zip(contents) {
                if item.is_separator_kind() || item.is_command() != commands {
                    continue;
                }
                let text = if settings.minimalist { render(&Item { raw_value: true, ..item.clone() }, context)? } else { render(item, context)? };
                // Only colors and safe links may reach the terminal.
                let text = text.unwrap_or_default();
                declines_split_character(&text)?;
                *content = sanitize(&text);
            }
        }
    }
    for (items, contents) in settings.lines.iter().zip(&mut all_contents) {
        apply_merge_target_hiding(items, contents);
    }

    let mut output = String::new();
    for (items, contents) in settings.lines.iter().zip(&all_contents) {
        if items.is_empty() {
            continue;
        }
        let line = render_line(items, contents, settings, width);
        declines_split_character(&line)?;
        if !trim(&visible_text(&line)).is_empty() {
            output.push_str("\x1b[0m");
            output.push_str(&replace_spaces_for_output(&sanitize(&line)));
            output.push('\n');
        }
    }
    Ok(output)
}
