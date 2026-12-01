use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell};
use std::cmp::Reverse;

use html5ever::interface::tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::tokenizer::TokenizerOpts;
use html5ever::{Attribute, ParseOpts, QualName, local_name, ns, parse_fragment};

use crate::model::{Failure, Result};

const MAX_DEPTH: usize = 64;
const CHUNK_BYTES: usize = 512;
const TREE_WORK: usize = 50_000_000;
const ATTRIBUTE_PAIRS: u64 = 1_000_000_000;
const ATTRIBUTE_COPY: usize = 32;
const NAME_BYTES_PER_UNIT: usize = 512;
const ADOPTION_COPY: usize = 2;
const FORMATTING_COMPARISON: usize = 2 * MAX_DEPTH;
const FORMATTING: [&str; 14] =
    ["a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u"];

#[derive(Debug)]
pub enum Data {
    Document,
    Fragment,
    Element { name: QualName, attrs: Vec<Attribute>, contents: Option<usize> },
    Text(String),
    Comment,
    Other,
}

#[derive(Debug)]
pub struct Dom {
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub data: Data,
    depth: usize,
}

#[derive(Debug)]
struct Sink {
    nodes: RefCell<Vec<Dom>>,
    limit: Cell<usize>,
    work_left: Cell<usize>,
    widest_formatting: Cell<usize>,
    refused: Cell<bool>,
}

impl Sink {
    fn spend(&self, units: usize) -> bool {
        if self.refused.get() {
            return false;
        }
        if let Some(remaining) = self.work_left.get().checked_sub(units) {
            self.work_left.set(remaining);
            true
        } else {
            self.refused.set(true);
            false
        }
    }

    fn push(&self, data: Data) -> usize {
        let mut nodes = self.nodes.borrow_mut();
        if nodes.len() >= self.limit.get() {
            self.refused.set(true);
        }
        nodes.push(Dom { parent: None, children: Vec::new(), data, depth: 0 });
        nodes.len() - 1
    }

    fn detach(&self, node: usize) {
        let mut nodes = self.nodes.borrow_mut();

        if let Some(parent) = nodes[node].parent
            && self.spend(nodes[parent].children.len())
        {
            nodes[node].parent = None;
            nodes[parent].children.retain(|child| *child != node);
        }
    }

    fn set_depth(&self, nodes: &mut [Dom], node: usize, depth: usize) {
        if depth > MAX_DEPTH {
            self.refused.set(true);
            return;
        }
        if !self.spend(nodes[node].children.len()) {
            return;
        }
        nodes[node].depth = depth;
        for index in 0..nodes[node].children.len() {
            let child = nodes[node].children[index];
            self.set_depth(nodes, child, depth + 1);
            if self.refused.get() {
                return;
            }
        }
    }

    fn insert(&self, parent: usize, index: usize, child: NodeOrText<usize>) {
        if !self.spend(1) {
            return;
        }
        let node = match child {
            NodeOrText::AppendText(text) => {
                let mut nodes = self.nodes.borrow_mut();
                let before = index.checked_sub(1).map(|at| nodes[parent].children[at]);

                if let Some(before) = before
                    && let Data::Text(value) = &mut nodes[before].data
                {
                    value.push_str(&text);
                    return;
                }

                drop(nodes);

                self.push(Data::Text(text.to_string()))
            }
            NodeOrText::AppendNode(node) => {
                self.detach(node);
                node
            }
        };
        let mut nodes = self.nodes.borrow_mut();
        let length = nodes[parent].children.len();
        let index = index.min(length);
        if self.spend(length - index) {
            let depth = if parent == 0 { 0 } else { nodes[parent].depth + 1 };
            self.set_depth(&mut nodes, node, depth);
            if !self.refused.get() {
                nodes[node].parent = Some(parent);
                nodes[parent].children.insert(index, node);
            }
        }
    }
}

impl TreeSink for Sink {
    type Handle = usize;
    type Output = Result<Vec<Dom>>;
    type ElemName<'a> = Ref<'a, QualName>;

    fn finish(self) -> Self::Output {
        if self.refused.get() { Err(Failure::Structure) } else { Ok(self.nodes.into_inner()) }
    }

    fn parse_error(&self, _message: Cow<'static, str>) {}

    fn get_document(&self) -> usize {
        0
    }

    fn elem_name<'a>(&'a self, target: &'a usize) -> Ref<'a, QualName> {
        self.spend(1);
        Ref::map(self.nodes.borrow(), |nodes| match &nodes[*target].data {
            Data::Element { name, .. } => name,
            _ => panic!("only elements have names"),
        })
    }

    fn create_element(&self, name: QualName, mut attrs: Vec<Attribute>, flags: ElementFlags) -> usize {
        if FORMATTING.contains(&&*name.local) {
            let width = attrs.iter().map(|attribute| 1 + attribute.name.local.len() / NAME_BYTES_PER_UNIT).sum();
            self.widest_formatting.set(self.widest_formatting.get().max(width));
            self.spend(self.widest_formatting.get() * FORMATTING_COMPARISON);
        }
        let copied = |attribute: &Attribute| ATTRIBUTE_COPY + attribute.name.local.len() + attribute.value.len();
        if !self.spend(attrs.iter().map(copied).sum()) {
            attrs = Vec::new();
        }
        let contents = flags.template.then(|| self.push(Data::Fragment));

        self.push(Data::Element { name, attrs, contents })
    }

    fn create_comment(&self, _text: StrTendril) -> usize {
        self.push(Data::Comment)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> usize {
        self.push(Data::Other)
    }

    fn append(&self, parent: &usize, child: NodeOrText<usize>) {
        let index = self.nodes.borrow()[*parent].children.len();

        self.insert(*parent, index, child);
    }

    fn append_based_on_parent_node(&self, element: &usize, previous: &usize, child: NodeOrText<usize>) {
        if self.nodes.borrow()[*element].parent.is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(previous, child);
        }
    }

    fn append_doctype_to_document(&self, _name: StrTendril, _public: StrTendril, _system: StrTendril) {}

    fn get_template_contents(&self, target: &usize) -> usize {
        match &self.nodes.borrow()[*target].data {
            Data::Element { contents: Some(contents), .. } => *contents,
            _ => panic!("only templates have contents"),
        }
    }

    fn same_node(&self, x: &usize, y: &usize) -> bool {
        self.spend(1);
        x == y
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &usize, child: NodeOrText<usize>) {
        if let NodeOrText::AppendNode(node) = &child {
            self.detach(*node);
        }

        let nodes = self.nodes.borrow();
        let Some(parent) = nodes[*sibling].parent else {
            return;
        };
        if !self.spend(nodes[parent].children.len()) {
            return;
        }
        let index = nodes[parent].children.iter().position(|child| child == sibling).unwrap_or(0);

        drop(nodes);
        self.insert(parent, index, child);
    }

    fn add_attrs_if_missing(&self, target: &usize, extra: Vec<Attribute>) {
        if let Data::Element { attrs, .. } = &mut self.nodes.borrow_mut()[*target].data {
            for attribute in extra {
                if !self.spend(attrs.len()) {
                    return;
                }
                if !attrs.iter().any(|known| known.name == attribute.name) {
                    attrs.push(attribute);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &usize) {
        self.detach(*target);
    }

    fn reparent_children(&self, node: &usize, parent: &usize) {
        if !self.spend(self.nodes.borrow()[*node].children.len()) {
            return;
        }
        let children = std::mem::take(&mut self.nodes.borrow_mut()[*node].children);

        for child in children {
            if self.refused.get() {
                return;
            }
            self.nodes.borrow_mut()[child].parent = None;
            self.append(parent, NodeOrText::AppendNode(child));
        }
    }
}

fn parse_chunks<'a>(
    mut next: impl FnMut(bool) -> Option<&'a str>,
    max_nodes: usize,
    work: usize,
    mut pairs: u64,
) -> Result<(Vec<Dom>, usize)> {
    let sink = Sink {
        nodes: RefCell::new(vec![Dom { parent: None, children: Vec::new(), data: Data::Document, depth: 0 }]),
        limit: Cell::new(usize::MAX),
        work_left: Cell::new(work),
        widest_formatting: Cell::new(0),
        refused: Cell::new(false),
    };
    let context = QualName::new(None, ns!(html), local_name!("template"));
    let options = ParseOpts {
        tokenizer: TokenizerOpts { discard_bom: false, ..TokenizerOpts::default() },
        ..ParseOpts::default()
    };
    let mut parser = parse_fragment(sink, options, context, Vec::new(), false);
    let sink = &parser.tokenizer.sink.sink;
    let uncounted_scaffold = sink.nodes.borrow().len() - 1;
    sink.limit.set(uncounted_scaffold + max_nodes);
    let mut tags = PossibleTags::default();
    while let Some(chunk) = next(!tags.0.is_empty()) {
        let work_before = parser.tokenizer.sink.sink.work_left.get();
        parser.process(chunk.into());
        let sink = &parser.tokenizer.sink.sink;
        if sink.refused.get() {
            return Err(Failure::Structure);
        }
        let reached_tree = sink.work_left.get() != work_before;
        if chunk.contains('<') && !sink.spend(sink.widest_formatting.get() * ADOPTION_COPY) {
            return Err(Failure::Structure);
        }
        if reached_tree {
            tags.0.clear();
        }
        let before = tags.pairs();
        tags.extend(chunk);
        if !reached_tree {
            pairs = pairs.checked_sub(tags.pairs().saturating_sub(before)).ok_or(Failure::Structure)?;
        }
    }
    let nodes = parser.finish()?;
    let root = nodes[0].children.first().copied().unwrap_or(0);
    Ok((nodes, root))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagState {
    Open,
    Close,
    Name,
    Gap,
    Attribute,
    AfterAttribute,
    Value,
    DoubleQuoted,
    SingleQuoted,
    Unquoted,
}

impl TagState {
    fn next(self, byte: u8) -> Option<Self> {
        let space = byte.is_ascii_whitespace();
        Some(match (self, byte) {
            (Self::Open, b'/') => Self::Close,
            (Self::Open | Self::Close, _) => return byte.is_ascii_alphabetic().then_some(Self::Name),
            (Self::DoubleQuoted, b'"') | (Self::SingleQuoted, b'\'') => Self::Gap,
            (Self::DoubleQuoted | Self::SingleQuoted, _) => self,
            (_, b'>') => return None,
            (Self::Value, b'"') => Self::DoubleQuoted,
            (Self::Value, b'\'') => Self::SingleQuoted,
            (Self::Value, _) if space => self,
            (Self::Attribute | Self::AfterAttribute, _) if space => Self::AfterAttribute,
            _ if space => Self::Gap,
            (Self::Value | Self::Unquoted, _) => Self::Unquoted,
            (_, b'/') => Self::Gap,
            (Self::Attribute | Self::AfterAttribute, b'=') => Self::Value,
            (Self::Gap | Self::AfterAttribute, _) => Self::Attribute,
            (Self::Name | Self::Attribute, _) => self,
        })
    }
}

#[derive(Debug, Default)]
struct PossibleTags(Vec<(TagState, u64)>);

impl PossibleTags {
    fn extend(&mut self, chunk: &str) {
        let tags = &mut self.0;
        let start = if tags.is_empty() { chunk.find('<').unwrap_or(chunk.len()) } else { 0 };
        for byte in chunk[start..].bytes() {
            tags.retain_mut(|(state, count)| {
                let Some(next) = state.next(byte) else {
                    return false;
                };
                *count += u64::from(next == TagState::Attribute && *state != next);
                *state = next;
                true
            });
            if byte == b'<' {
                tags.sort_unstable_by_key(|&(state, count)| (state as u8, Reverse(count)));
                tags.dedup_by_key(|(state, _)| *state as u8);
                tags.push((TagState::Open, 0));
            }
        }
    }

    fn pairs(&self) -> u64 {
        let attributes = self.0.iter().map(|(_, count)| *count).max().unwrap_or(0);
        attributes * attributes / 2
    }
}

fn chunks<'a>(mut rest: &'a str) -> impl FnMut(bool) -> Option<&'a str> {
    move |tag_possible| {
        if rest.is_empty() {
            return None;
        }
        let window = &rest[..rest.floor_char_boundary(CHUNK_BYTES)];
        let text = if tag_possible { "" } else { window.split('<').next().unwrap_or_default() };
        let end = text.rfind('>').or_else(|| window.find('>')).map_or(window.len(), |at| at + 1);
        let (chunk, tail) = rest.split_at(end);
        rest = tail;
        Some(chunk)
    }
}

pub fn fragment(source: &str, max_nodes: usize) -> Result<(Vec<Dom>, usize)> {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    parse_chunks(chunks(source), max_nodes, TREE_WORK, ATTRIBUTE_PAIRS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_feeding_as_soon_as_a_chunk_exceeds_the_node_limit() {
        let feeds = Cell::new(0);
        let mut chunks =
            ["<p>", "one paragraph", "</p>", "<p>unread</p>"].into_iter().inspect(|_| feeds.set(feeds.get() + 1));
        assert!(matches!(parse_chunks(|_| chunks.next(), 2, 1000, 0), Err(Failure::Structure)));
        assert_eq!(feeds.get(), 2);
        assert!(fragment("<p>one paragraph</p>", 3).is_ok());
    }

    #[test]
    fn checks_nodes_emitted_at_end_of_input() {
        assert!(matches!(fragment("<", 1), Err(Failure::Structure)));
        assert!(fragment("<", 2).is_ok());
    }

    #[test]
    fn stops_after_a_chunk_exhausts_the_work_budget() {
        let chunks = ["<p>", "<b>", "hello", "</b>", "</p>"];
        let feeds = Cell::new(0);
        let mut counted = chunks.into_iter().inspect(|_| feeds.set(feeds.get() + 1));
        assert!(matches!(parse_chunks(|_| counted.next(), 1000, 2, 0), Err(Failure::Structure)));
        assert!(feeds.get() < chunks.len());
        let mut chunks = chunks.into_iter();
        assert!(parse_chunks(|_| chunks.next(), 1000, 1000, 0).is_ok());
    }

    #[test]
    fn stops_inside_a_tag_with_too_many_attributes() {
        let names = "ab cd ef gh ".repeat(1000);
        for start in
            ["<p ", "</p ", "&am<p x=\"<!--\" ", "<p x='>' ", "<!doctype><p ", "<p \"\" ' ", "<p a=b/", "<p x=\"y\""]
        {
            let source = format!("{start}{names}>");
            assert!(matches!(parse_chunks(chunks(&source), 100, 1000, 100_000), Err(Failure::Structure)), "{start}");
            assert!(parse_chunks(chunks(&source), 100, 1000, 20_000_000).is_ok(), "{start}");
        }
    }

    #[test]
    fn markup_like_text_and_long_values_are_not_tags() {
        let script = "for(i=0;i<n;i++){x = a[i] + 1;} ".repeat(300);
        let words = "ab/cd ef\n".repeat(3000);
        for source in [
            format!("<script>{script}</script><p>x</p>"),
            format!("<textarea>{script}</textarea><p>x</p>"),
            format!("<!-- {words} --><p>x</p>"),
            format!("<img src=\"data:image/png;base64,{words}\"><p title='{words}'>x</p>"),
            format!("<p>{words}</p>"),
        ] {
            assert!(parse_chunks(chunks(&source), 100, 100_000, 10_000).is_ok(), "{}", &source[..20]);
        }
    }

    #[test]
    fn charges_copies_and_comparisons_of_attributes() {
        let names = "ab cd ef gh ij kl mn op";
        let copies = format!("<p {names}></p>").repeat(100);
        assert!(matches!(parse_chunks(chunks(&copies), 1000, 10_000, 1000), Err(Failure::Structure)));
        assert!(parse_chunks(chunks(&copies), 1000, 100_000, 1000).is_ok());
        let comparisons = format!("<font {names}>{}", "<b></b>".repeat(100));
        assert!(matches!(parse_chunks(chunks(&comparisons), 1000, 50_000, 1000), Err(Failure::Structure)));
        assert!(parse_chunks(chunks(&comparisons), 1000, 200_000, 1000).is_ok());
        let adoptions = format!("<b {names}><table>{}", "</b>".repeat(1000));
        assert!(matches!(parse_chunks(chunks(&adoptions), 1000, 18_000, 1000), Err(Failure::Structure)));
        assert!(parse_chunks(chunks(&adoptions), 1000, 100_000, 1000).is_ok());
        for attribute in [format!("title=\"{}\"", "y".repeat(1000)), "y".repeat(1000)] {
            let long = format!("<p><a {attribute}>x{}", "<p>x".repeat(100));
            assert!(matches!(parse_chunks(chunks(&long), 1000, 100_000, 1000), Err(Failure::Structure)));
            assert!(parse_chunks(chunks(&long), 1000, 200_000, 1000).is_ok());
        }
    }

    #[test]
    fn accepts_paragraphs_under_deep_nesting() {
        let source = format!("{}{}", "<div>".repeat(60), "<p>x</p>".repeat(900));
        assert!(fragment(&source, 5000).is_ok());
    }

    #[test]
    fn depth_counts_the_fragment_root_at_zero() {
        let accepted = "<div>".repeat(MAX_DEPTH);
        assert!(fragment(&accepted, 1000).is_ok());
        assert!(matches!(fragment(&format!("{accepted}x"), 1000), Err(Failure::Structure)));
    }
}
