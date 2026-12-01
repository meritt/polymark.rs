#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod chars;
mod clean;
mod dom;
mod html;
mod markdown;
mod model;
mod normalize;
mod signs;
mod telegram;
mod write;

use std::fmt::Write;

use chars::{is_blank, line_feeds, utf16_len};
use clean::{clean_plain, clean_tree, plain_tree, trim_lines, unicode_warnings, unlink_addresses};
use normalize::{losses, normalize, prepare_markdown, repair_marks, unmark};
use write::{Format, serialize};

pub use model::{Failure, LIMIT, Result, Warnings};
use model::{Kind, Node, Wrapping};

/// The format in which the source is supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    /// Unformatted text.
    Plain,
    /// Markdown with supported GFM extensions.
    Markdown,
    /// An HTML fragment.
    Html,
    /// An editor HTML fragment, limited by its decoded text with `style` and
    /// `script` contents included. Pass clipboard HTML through [`clean`] first.
    Rich,
}

/// The requested representation of the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Unformatted text.
    Plain,
    /// Markdown verified by reading it back.
    Markdown,
    /// An HTML fragment.
    Html,
    /// Both an HTML fragment and a plain-text representation.
    Rich,
    /// Telegram `MarkdownV2` with counted formatting losses.
    Telegram,
}

impl Input {
    /// Parses the lowercase name used by the bindings.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "plain" => Some(Input::Plain),
            "markdown" => Some(Input::Markdown),
            "html" => Some(Input::Html),
            "rich" => Some(Input::Rich),
            _ => None,
        }
    }
}

impl Output {
    /// Parses the lowercase name used by the bindings.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "plain" => Some(Output::Plain),
            "markdown" => Some(Output::Markdown),
            "html" => Some(Output::Html),
            "rich" => Some(Output::Rich),
            "telegram" => Some(Output::Telegram),
            _ => None,
        }
    }
}

/// The output and counted warnings from a successful operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    /// Text serialized in the requested format.
    pub result: String,
    /// Plain-text twin provided by [`clean`] and [`Output::Rich`].
    pub plain: Option<String>,
    /// Losses and special characters found during conversion.
    pub warnings: Warnings,
}

const CLIPBOARD_LIMIT: usize = 2_000_000;
const OUTPUT_LIMIT: usize = LIMIT * 5;

fn validate(source: &str, limit: usize) -> Result<()> {
    if source.len() > 3 * limit || utf16_len(source) > limit {
        return Err(Failure::Length);
    }

    if source.contains('\0') {
        return Err(Failure::Unicode);
    }

    Ok(())
}

fn found(tree: &Node, warnings: &mut Warnings) {
    let mut stack = vec![tree];

    while let Some(node) = stack.pop() {
        if !node.kind.is_container() && node.kind != Kind::Break && node.kind != Kind::ThematicBreak {
            unicode_warnings(&node.value, warnings);
        }

        stack.extend(&node.children);
    }
}

fn comparable(tree: &Node) -> Node {
    let mut copy = tree.clone();

    unlink_addresses(&mut copy);
    normalize(&mut copy, &mut Warnings::default());
    copy
}

fn markdown(document: &mut Node, warnings: &mut Warnings) -> Result<String> {
    for plain in [false, true] {
        if plain {
            unmark(document);
            warnings.count("unmarked");
        }

        let expected = comparable(document);

        for strict in [false, true] {
            let mut written = Warnings::default();
            let result = serialize(document, Format::Markdown, &mut written, strict)?;

            if utf16_len(&result) > OUTPUT_LIMIT {
                return Err(Failure::Output);
            }

            if comparable(&markdown::parse(&result, &mut Warnings::default())?) == expected {
                warnings.merge(written);
                return Ok(result);
            }
        }
    }

    Err(Failure::Representation)
}

fn html_tree(source: &str, bounds: html::Bounds, warnings: &mut Warnings) -> Result<Node> {
    let mut document = html::parse(source, bounds, warnings)?;
    found(&document, warnings);
    clean_tree(&mut document);
    normalize(&mut document, warnings);
    clean_tree(&mut document);
    Ok(document)
}

fn render(mut document: Node, to: Output, mut warnings: Warnings) -> Result<Converted> {
    if to == Output::Markdown {
        prepare_markdown(&mut document, &mut warnings, &mut Wrapping::default())?;
    }

    normalize(&mut document, &mut warnings);

    if to == Output::Markdown {
        trim_lines(&mut document);
        normalize(&mut document, &mut warnings);
        repair_marks(&mut document, &mut warnings);
    }

    losses(&document, to == Output::Plain, &mut warnings);

    let plain = (to == Output::Rich)
        .then(|| serialize(&document, Format::Plain, &mut Warnings::default(), false))
        .transpose()?;
    let result = match to {
        Output::Telegram => telegram::telegram(&document, &mut warnings)?,
        Output::Markdown => markdown(&mut document, &mut warnings)?,
        Output::Plain => serialize(&document, Format::Plain, &mut warnings, false)?,
        Output::Html | Output::Rich => serialize(&document, Format::Html, &mut warnings, false)?,
    };

    Ok(Converted { result, plain, warnings })
}

/// Cleans clipboard HTML, returning both HTML and plain text with the source warnings.
pub fn clean(source: &str) -> Result<Converted> {
    validate(source, CLIPBOARD_LIMIT)?;
    let mut warnings = Warnings::default();
    let tree = html_tree(source, html::CLEAN_BOUNDS, &mut warnings)?;
    render(tree, Output::Rich, warnings)
}

/// Converts text between supported formats. An empty input produces an empty result.
pub fn cast(source: &str, from: Input, to: Output) -> Result<Converted> {
    let mut warnings = Warnings::default();
    validate(source, if from == Input::Rich { CLIPBOARD_LIMIT } else { LIMIT })?;
    let converted = match from {
        Input::Plain => {
            let text = clean_plain(&line_feeds(source));
            unicode_warnings(&text, &mut warnings);
            if to == Output::Plain {
                Converted { result: text, plain: None, warnings }
            } else {
                render(plain_tree(&text, &mut warnings)?, to, warnings)?
            }
        }
        Input::Markdown => {
            let document = markdown::parse(&line_feeds(source), &mut warnings)?;
            found(&document, &mut warnings);
            render(document, to, warnings)?
        }
        Input::Html | Input::Rich => {
            let bounds = if from == Input::Rich { html::RICH_BOUNDS } else { html::BOUNDS };
            render(html_tree(source, bounds, &mut warnings)?, to, warnings)?
        }
    };
    finish(converted)
}

fn finish(mut converted: Converted) -> Result<Converted> {
    if utf16_len(&converted.result) > OUTPUT_LIMIT
        || converted.plain.as_ref().is_some_and(|plain| utf16_len(plain) > OUTPUT_LIMIT)
    {
        return Err(Failure::Output);
    }

    if is_blank(&converted.result) {
        converted.result.clear();
    }

    Ok(converted)
}

fn quote(value: &str, out: &mut String) {
    out.push('"');

    for char in value.chars() {
        match char {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            char if (char as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", char as u32);
            }
            char => out.push(char),
        }
    }

    out.push('"');
}

/// Serializes a success or refusal to the JSON representation shared by the bindings.
#[must_use]
pub fn report(outcome: &Result<Converted>) -> String {
    let mut out = String::new();

    match outcome {
        Err(failure) => {
            out.push_str("{\"error\":");
            quote(failure.code(), &mut out);
        }
        Ok(converted) => {
            out.push_str("{\"result\":");
            quote(&converted.result, &mut out);

            if let Some(plain) = &converted.plain {
                out.push_str(",\"plain\":");
                quote(plain, &mut out);
            }

            out.push_str(",\"warnings\":{");

            for (index, (key, amount)) in converted.warnings.0.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }

                quote(key, &mut out);
                let _ = write!(out, ":{amount}");
            }

            out.push('}');
        }
    }

    out.push('}');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(source: &str, from: &str, to: &str) -> String {
        cast(source, Input::parse(from).unwrap(), Output::parse(to).unwrap())
            .map_or_else(|failure| format!("!{}", failure.code()), |converted| converted.result)
    }

    #[test]
    fn markdown_round_trips() {
        assert_eq!(
            run("**a** _b_ ~~c~~ `d`\n\n- [x] e\n\n1. f", "markdown", "markdown"),
            "**a** *b* ~~c~~ `d`\n\n- [x] e\n\n1. f"
        );
    }

    #[test]
    fn html_to_markdown() {
        assert_eq!(
            run(
                "<h2>T</h2><p>a <b>b</b> <a href=\"https://e.com\">e</a></p><table><tr><th>x</th></tr><tr><td>1</td></tr></table>",
                "html",
                "markdown"
            ),
            "## T\n\na **b** [e](https://e.com)\n\n| x |\n| --- |\n| 1 |"
        );
    }

    #[test]
    fn markdown_to_html() {
        assert_eq!(
            run("# T\n\na\nb https://e.com\n\n```js\nx\n```", "markdown", "html"),
            "<h1>T</h1>\n<p>a<br>b <a href=\"https://e.com\">https://e.com</a></p>\n<pre><code class=\"language-js\">x</code></pre>"
        );
    }

    #[test]
    fn plain_and_telegram() {
        assert_eq!(run("a  b\n\n\n\nc ", "plain", "plain"), "a b\n\nc");
        assert_eq!(run("**a.b** [c](https://e.com)", "markdown", "telegram"), "*a\\.b* [c](https://e.com)");
    }

    #[test]
    fn raw_text_limits() {
        let text = "a".repeat(LIMIT);
        assert_eq!(cast(&text, Input::Plain, Output::Plain).unwrap().result, text);
        assert_eq!(cast(&(text + "b"), Input::Plain, Output::Plain), Err(Failure::Length));
        let comment = format!("<!--{}-->", "a".repeat(CLIPBOARD_LIMIT - 7));
        assert_eq!(clean(&comment).unwrap().result, "");
        assert_eq!(clean(&(comment + "x")), Err(Failure::Length));
    }

    #[test]
    fn bounds_the_link_copies_around_code_blocks() {
        let link = |title: usize| {
            format!("<a href='/' title='{}'>{}</a>", "t".repeat(title), "x<code>a\nb</code>".repeat(500))
        };
        assert_eq!(cast(&link(200_000), Input::Rich, Output::Markdown), Err(Failure::Structure));
        assert_eq!(cast(&link(1000), Input::Rich, Output::Markdown), Err(Failure::Output));
        assert!(cast(&link(20), Input::Rich, Output::Markdown).is_ok());
    }

    #[test]
    fn rich_counts_text_before_normalization() {
        let text = "😀".repeat(LIMIT / 2);
        let markup = format!("<p><strong>{text}</strong></p><br>");
        assert_eq!(cast(&markup, Input::Rich, Output::Plain).unwrap().result, text);
        assert_eq!(cast(&(markup + " "), Input::Rich, Output::Plain), Err(Failure::Length));
    }

    #[test]
    fn plain_model_budget_counts_paragraphs_and_breaks() {
        for separator in ["\n\n", "\n"] {
            let mut input = format!("{}a", format!("a{separator}").repeat(2498));
            assert!(cast(&input, Input::Plain, Output::Html).is_ok());
            input.push_str(separator);
            input.push('a');
            assert_eq!(cast(&input, Input::Plain, Output::Html), Err(Failure::Structure));
            assert_eq!(cast(&input, Input::Plain, Output::Plain).unwrap().result, input);
        }
    }

    #[test]
    fn markdown_preserves_the_formatted_address_and_other_paragraphs() {
        let html =
            "<p><a href=\"https://example.org\"><strong>https://example.org</strong></a></p>\n<p><em>важно</em></p>";
        let written = cast(html, Input::Html, Output::Markdown).unwrap();
        assert!(!written.warnings.has("unmarked"));
        assert_eq!(cast(&written.result, Input::Markdown, Output::Html).unwrap().result, html);
    }

    #[test]
    fn clipboard_counts_special_characters_once() {
        let fragment = "<p><em>a\u{200b}</em></p>";
        let cleaned = clean(fragment).unwrap();
        assert_eq!(cleaned.warnings.0, [("zeroWidth", 1)]);
        let converted = cast(fragment, Input::Rich, Output::Plain).unwrap();
        assert_eq!(converted.warnings.0, [("zeroWidth", 1), ("formatting", 1)]);
    }

    #[test]
    fn html_table_dimensions() {
        let table = |rows: usize, columns: usize| {
            let row = format!("<tr>{}</tr>", "<td>x</td>".repeat(columns));
            format!("<table>{}</table>", row.repeat(rows))
        };
        for (rows, columns) in [(100, 1), (1, 20)] {
            assert!(cast(&table(rows, columns), Input::Html, Output::Plain).is_ok());
        }
        for (rows, columns) in [(101, 1), (1, 21)] {
            assert_eq!(cast(&table(rows, columns), Input::Html, Output::Plain), Err(Failure::Table));
        }
    }

    #[test]
    fn cast_output_limit_is_inclusive() {
        let text = format!("{}<<", "&".repeat(29_997));
        assert_eq!(cast(&text, Input::Plain, Output::Html).unwrap().result.len(), LIMIT * 5);
        assert_eq!(cast(&(text + "x"), Input::Plain, Output::Html), Err(Failure::Output));
    }

    #[test]
    fn unsupported_model() {
        let tree = Node::parent(Kind::Document, vec![Node::text("outside a paragraph")]);
        assert_eq!(model::check(&tree), Err(Failure::Unsupported));
    }

    #[test]
    fn reports_failures() {
        assert_eq!(run("", "plain", "html"), "");
        assert_eq!(report(&Err(Failure::Table)), "{\"error\":\"table\"}");
    }
}
