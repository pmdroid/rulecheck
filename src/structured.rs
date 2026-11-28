//! The `structured` rule kind: a data-only path and one assertion evaluated
//! over a parsed YAML document. Nothing in the file is executed or expanded:
//! the pinned parser emits events, Rulecheck builds a bounded tree from them,
//! and the path walks that tree.
//!
//! Semantics (also in docs/src/content/docs/authoring.md):
//! - Every document of a multi-document file is checked on its own.
//! - `key` selects a mapping value by its scalar key text, `index` a sequence
//!   item, `each` every mapping value or every sequence item. A step that does
//!   not fit the node (missing key, scalar, out-of-range index) selects nothing.
//! - `each` with `where` keeps only the entries that are mappings whose `key`
//!   holds a scalar equal to `equals` or matching the `matches` regex. An
//!   entry without that key, or with a non-scalar value there, is dropped.
//! - `present` reports a document whose path selects nothing, at the deepest
//!   node the path reached. Every other assertion reports each selected node
//!   that breaks it, so a missing path reports nothing for them.
//! - `has-path` walks key and index steps from each selected node on its own
//!   and reports the entry when a step finds nothing. `matches` tests a
//!   selected scalar's text with a Rust regex. `exact-keys` reports a missing
//!   key at the entry and each extra key at that key. `contains` reports a
//!   sequence without a scalar item of that text. A node of the wrong kind is
//!   a finding for all four.
//! - Scalars compare by their text after unquoting; tags and quoting style are
//!   ignored and no type resolution happens (`true`, `"true"` and `'true'` are
//!   all the text "true").
//! - A file that does not parse, has a duplicate key in any mapping, nests
//!   deeper or holds more nodes than the limits cannot be judged. So can a
//!   path, filter or assertion that reaches an alias or looks up keys in a
//!   mapping with a `<<` merge key, because Rulecheck does not expand either.
use crate::dialect;
use crate::policy::{Result, Span};
use regex::Regex;
use saphyr_parser::{Event, Parser};
use serde::Deserialize;
use std::collections::HashSet;

const MAX_SEGMENTS: usize = 16;
const MAX_VALUE: usize = 1024;
const MAX_KEYS: usize = 64;
pub const MAX_DEPTH: usize = 128;
pub const MAX_NODES: usize = 200_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Structure {
    format: Format,
    path: Vec<Segment>,
    assert: Assert,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Format {
    Yaml,
}

#[derive(Deserialize)]
#[serde(try_from = "RawSegment")]
enum Segment {
    Key(String),
    Index(usize),
    Each(Each, Option<Where>),
}

/// A segment as written: exactly one of `key`, `index` or `each`, and a
/// `where` filter only beside `each`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSegment {
    #[serde(default, deserialize_with = "crate::policy::present")]
    key: Option<String>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    index: Option<usize>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    each: Option<Each>,
    #[serde(default, rename = "where", deserialize_with = "crate::policy::present")]
    filter: Option<Where>,
}

impl TryFrom<RawSegment> for Segment {
    type Error = &'static str;
    fn try_from(raw: RawSegment) -> std::result::Result<Self, Self::Error> {
        match (raw.key, raw.index, raw.each, raw.filter) {
            (Some(key), None, None, None) => Ok(Self::Key(key)),
            (None, Some(index), None, None) => Ok(Self::Index(index)),
            (None, None, Some(each), filter) => Ok(Self::Each(each, filter)),
            (_, _, None, Some(_)) => {
                Err("a structure path where filter belongs to an each segment")
            }
            _ => Err("a structure path segment has exactly one of key, index or each"),
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Each {
    Mapping,
    Sequence,
}

/// An `each` filter as written: a key of the entry and exactly one test of
/// its scalar value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Where {
    key: String,
    #[serde(default, deserialize_with = "crate::policy::present")]
    equals: Option<String>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    matches: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum Assert {
    Present {},
    Absent {},
    Equals { value: String },
    NotEquals { value: String },
    HasKey { key: String },
    HasPath { path: Vec<Segment> },
    Matches { pattern: String },
    ExactKeys { keys: Vec<String> },
    Contains { value: String },
}

/// A scalar test, compiled when the policy loads.
enum Text {
    Equals(String),
    Matches(Regex),
}

impl Text {
    fn test(&self, text: &str) -> bool {
        match self {
            Self::Equals(value) => text == value,
            Self::Matches(regex) => regex.is_match(text),
        }
    }
}

/// A concrete step of a path or a `has-path` assertion.
enum Step {
    Key(String),
    Index(usize),
    Each(Each, Option<(String, Text)>),
}

enum Check {
    Present,
    Absent,
    Equals(String),
    NotEquals(String),
    HasKey(String),
    HasPath(Vec<Step>),
    Matches(Regex),
    ExactKeys(HashSet<String>),
    Contains(String),
}

pub struct StructuredMatcher {
    path: Vec<Step>,
    check: Check,
}

fn text_ok(text: &str) -> bool {
    text.len() <= MAX_VALUE && !text.chars().any(char::is_control)
}

fn regex(pattern: &str, what: &str) -> Result<Regex> {
    if pattern.is_empty() || !text_ok(pattern) {
        return Err(format!(
            "{what} must be 1 to {MAX_VALUE} bytes without control characters"
        ));
    }
    dialect::compile(pattern)
        .map(|compiled| compiled.regex)
        .map_err(|err| format!("{what} {pattern:?} is not a valid Rust regex: {err}"))
}

/// Checks the length and text of every segment and compiles `where` filters.
fn steps(path: Vec<Segment>, what: &str) -> Result<Vec<Step>> {
    if path.len() > MAX_SEGMENTS {
        return Err(format!("provide at most {MAX_SEGMENTS} {what} segments"));
    }
    path.into_iter()
        .map(|segment| match segment {
            Segment::Key(key) if !text_ok(&key) => Err(format!(
                "{what} key {key:?} must be at most {MAX_VALUE} bytes without control characters"
            )),
            Segment::Key(key) => Ok(Step::Key(key)),
            Segment::Index(index) => Ok(Step::Index(index)),
            Segment::Each(each, None) => Ok(Step::Each(each, None)),
            Segment::Each(each, Some(filter)) => {
                if filter.key.is_empty() || !text_ok(&filter.key) {
                    return Err(format!(
                        "{what} where key must be 1 to {MAX_VALUE} bytes without control characters"
                    ));
                }
                let test = match (filter.equals, filter.matches) {
                    (Some(value), None) if text_ok(&value) => Text::Equals(value),
                    (Some(_), None) => {
                        return Err(format!(
                            "{what} where equals must be at most {MAX_VALUE} bytes without control characters"
                        ));
                    }
                    (None, Some(pattern)) => {
                        Text::Matches(regex(&pattern, &format!("{what} where matches"))?)
                    }
                    _ => {
                        return Err(format!(
                            "a {what} where filter has exactly one of equals or matches"
                        ));
                    }
                };
                Ok(Step::Each(each, Some((filter.key, test))))
            }
        })
        .collect()
}

impl Structure {
    pub fn compile(self) -> Result<StructuredMatcher> {
        let Format::Yaml = self.format;
        let empty = self.path.is_empty();
        let path = steps(self.path, "structure path")?;
        let value = |value: String| {
            if text_ok(&value) {
                Ok(value)
            } else {
                Err(format!(
                    "structure assert value must be at most {MAX_VALUE} bytes without control characters"
                ))
            }
        };
        let key = |key: String| {
            if key.is_empty() || !text_ok(&key) {
                Err(format!(
                    "structure assert key must be 1 to {MAX_VALUE} bytes without control characters"
                ))
            } else {
                Ok(key)
            }
        };
        let check = match self.assert {
            Assert::Present {} | Assert::Absent {} if empty => {
                return Err("present and absent assertions need at least one path segment".into());
            }
            Assert::Present {} => Check::Present,
            Assert::Absent {} => Check::Absent,
            Assert::Equals { value: v } => Check::Equals(value(v)?),
            Assert::NotEquals { value: v } => Check::NotEquals(value(v)?),
            Assert::Contains { value: v } => Check::Contains(value(v)?),
            Assert::HasKey { key: k } => Check::HasKey(key(k)?),
            Assert::HasPath { path } => {
                if path.is_empty() {
                    return Err("a has-path assertion needs at least one path segment".into());
                }
                if path
                    .iter()
                    .any(|segment| matches!(segment, Segment::Each(..)))
                {
                    return Err(
                        "has-path segments are key or index steps; move each into the structure path"
                            .into(),
                    );
                }
                Check::HasPath(steps(path, "has-path")?)
            }
            Assert::Matches { pattern } => {
                Check::Matches(regex(&pattern, "structure assert pattern")?)
            }
            Assert::ExactKeys { keys } => {
                if keys.is_empty() || keys.len() > MAX_KEYS {
                    return Err(format!(
                        "an exact-keys assertion lists 1 to {MAX_KEYS} keys"
                    ));
                }
                let mut set = HashSet::new();
                for k in keys {
                    let k = key(k)?;
                    if set.contains(&k) {
                        return Err(format!("exact-keys lists the key {k:?} twice"));
                    }
                    set.insert(k);
                }
                Check::ExactKeys(set)
            }
        };
        Ok(StructuredMatcher { path, check })
    }
}

/// A consistency scope's YAML extract as written: a structure path and which
/// text of each selected node becomes a value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractSource {
    path: Vec<Segment>,
    take: Take,
}

/// `key` takes the mapping key that selected each node, `value` the text of
/// each selected scalar.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Take {
    Key,
    Value,
}

/// A compiled YAML extract.
pub struct Extractor {
    path: Vec<Step>,
    take: Take,
}

impl ExtractSource {
    pub fn compile(self) -> Result<Extractor> {
        if let Take::Key = self.take
            && !matches!(
                self.path.last(),
                Some(Segment::Key(_) | Segment::Each(Each::Mapping, _))
            )
        {
            return Err(
                "take: \"key\" needs a path that ends in a key or an each: \"mapping\" segment"
                    .into(),
            );
        }
        Ok(Extractor {
            path: steps(self.path, "extract path")?,
            take: self.take,
        })
    }
}

impl Extractor {
    /// Every extracted text and the byte range of the node it came from, in
    /// document order. A file that cannot be parsed, or a selected node that
    /// has no text to take, cannot be judged.
    pub fn extract(&self, path: &str, content: &str) -> Result<Vec<(String, Span)>> {
        if !(path.ends_with(".yml") || path.ends_with(".yaml")) {
            return Err(
                "yaml extracts apply to .yml and .yaml files; narrow the scope's paths".into(),
            );
        }
        let mut values = Vec::new();
        for document in &parse(content)? {
            let nodes = &document.nodes;
            for selected in select(document, &self.path)?.0 {
                let index = match self.take {
                    Take::Key => selected.at,
                    Take::Value => selected.node,
                };
                let node = &nodes[index];
                match &node.value {
                    Value::Scalar(text) => values.push((
                        text.clone(),
                        Span {
                            start: node.start,
                            end: node.end,
                        },
                    )),
                    Value::Alias => return Err(alias(node)),
                    value => {
                        let kind = match value {
                            Value::Sequence(_) => "a sequence",
                            _ => "a mapping",
                        };
                        let what = match self.take {
                            Take::Key => "key",
                            Take::Value => "value",
                        };
                        return Err(format!(
                            "the extract path selects {kind} at {}:{} where a scalar {what} is \
                             taken; extend the path to a scalar or narrow the scope's paths",
                            node.line, node.column
                        ));
                    }
                }
            }
        }
        Ok(values)
    }
}

enum Value {
    Scalar(String),
    Sequence(Vec<usize>),
    /// Key and value node pairs, in source order.
    Mapping(Vec<(usize, usize)>),
    Alias,
}

struct Node {
    value: Value,
    start: usize,
    end: usize,
    /// One-based line and column of `start`, for messages.
    line: usize,
    column: usize,
}

/// One parsed document: its nodes and the index of its root node.
struct Document {
    nodes: Vec<Node>,
    root: usize,
}

/// A selected node and where a finding about it points: the key that
/// selected it, or the node itself.
#[derive(Clone, Copy)]
struct Selected {
    node: usize,
    at: usize,
}

impl StructuredMatcher {
    /// Every finding in ascending byte order, at most `limit`.
    pub fn find_all(&self, path: &str, content: &str, limit: usize) -> Result<Vec<Span>> {
        if !(path.ends_with(".yml") || path.ends_with(".yaml")) {
            return Err(
                "structured yaml rules apply to .yml and .yaml files; narrow the path scope".into(),
            );
        }
        let documents = parse(content)?;
        let mut spans = Vec::new();
        if documents.is_empty() && matches!(self.check, Check::Present) {
            spans.push(Span { start: 0, end: 0 });
        }
        for document in &documents {
            self.check(document, &mut spans)?;
        }
        spans.sort();
        spans.dedup();
        spans.truncate(limit);
        Ok(spans)
    }

    fn check(&self, document: &Document, spans: &mut Vec<Span>) -> Result<()> {
        let nodes = &document.nodes;
        let (current, deepest) = select(document, &self.path)?;

        let span = |index: usize| Span {
            start: nodes[index].start,
            end: nodes[index].end,
        };
        // Every assertion but present reads the selected node itself, so an
        // alias there cannot be judged.
        if !matches!(self.check, Check::Present | Check::Absent) {
            for selected in &current {
                let node = &nodes[selected.node];
                if let Value::Alias = node.value {
                    return Err(alias(node));
                }
            }
        }
        for selected in &current {
            let node = &nodes[selected.node];
            match (&self.check, &node.value) {
                (Check::Present, _) => {}
                (Check::Absent, _) => spans.push(span(selected.at)),
                (Check::Equals(value), _) => {
                    if !is_text(nodes, selected.node, value) {
                        spans.push(span(selected.node));
                    }
                }
                (Check::NotEquals(value), _) => {
                    if is_text(nodes, selected.node, value) {
                        spans.push(span(selected.node));
                    }
                }
                (Check::Matches(regex), Value::Scalar(text)) => {
                    if !regex.is_match(text) {
                        spans.push(span(selected.node));
                    }
                }
                (Check::Matches(_), _) => spans.push(span(selected.node)),
                (Check::HasKey(key), Value::Mapping(pairs)) => {
                    no_merge(nodes, pairs, node)?;
                    if lookup(nodes, pairs, key).is_none() {
                        spans.push(span(selected.at));
                    }
                }
                (Check::HasPath(path), _) => {
                    if !reaches(nodes, selected.node, path)? {
                        spans.push(span(selected.at));
                    }
                }
                (Check::ExactKeys(keys), Value::Mapping(pairs)) => {
                    no_merge(nodes, pairs, node)?;
                    let mut seen = 0;
                    for &(k, _) in pairs {
                        match &nodes[k].value {
                            Value::Scalar(text) if keys.contains(text) => seen += 1,
                            _ => spans.push(span(k)),
                        }
                    }
                    // Keys are unique in the file and in the assertion, so
                    // fewer matches than keys means one is missing.
                    if seen < keys.len() {
                        spans.push(span(selected.at));
                    }
                }
                (Check::Contains(value), Value::Sequence(items)) => {
                    if !items.iter().any(|&item| is_text(nodes, item, value)) {
                        if let Some(&item) = items
                            .iter()
                            .find(|&&item| matches!(nodes[item].value, Value::Alias))
                        {
                            return Err(alias(&nodes[item]));
                        }
                        spans.push(span(selected.at));
                    }
                }
                (Check::HasKey(_) | Check::ExactKeys(_) | Check::Contains(_), _) => {
                    spans.push(span(selected.at))
                }
            }
        }
        if let Check::Present = self.check
            && current.is_empty()
        {
            spans.push(span(deepest));
        }
        Ok(())
    }
}

/// Walks `path` from the document root. Returns the selected nodes and the
/// deepest node the walk reached, for a `present` finding.
fn select(document: &Document, path: &[Step]) -> Result<(Vec<Selected>, usize)> {
    let nodes = &document.nodes;
    let mut current = vec![Selected {
        node: document.root,
        at: document.root,
    }];
    let mut deepest = document.root;
    for step in path {
        let mut next = Vec::new();
        for selected in &current {
            let node = &nodes[selected.node];
            match (step, &node.value) {
                (_, Value::Alias) => return Err(alias(node)),
                (Step::Key(key), Value::Mapping(pairs)) => {
                    no_merge(nodes, pairs, node)?;
                    if let Some(v) = lookup(nodes, pairs, key) {
                        next.push(v);
                    }
                }
                (Step::Index(index), Value::Sequence(items)) => {
                    if let Some(&item) = items.get(*index) {
                        next.push(Selected {
                            node: item,
                            at: item,
                        });
                    }
                }
                (Step::Each(Each::Mapping, filter), Value::Mapping(pairs)) => {
                    no_merge(nodes, pairs, node)?;
                    for &(k, v) in pairs {
                        if kept(nodes, v, filter)? {
                            next.push(Selected { node: v, at: k });
                        }
                    }
                }
                (Step::Each(Each::Sequence, filter), Value::Sequence(items)) => {
                    for &item in items {
                        if kept(nodes, item, filter)? {
                            next.push(Selected {
                                node: item,
                                at: item,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        if next.is_empty() {
            return Ok((next, deepest));
        }
        deepest = next[0].node;
        current = next;
    }
    Ok((current, deepest))
}

/// The value under `key` in a mapping, selected at its key.
fn lookup(nodes: &[Node], pairs: &[(usize, usize)], key: &str) -> Option<Selected> {
    pairs
        .iter()
        .find(|(k, _)| is_text(nodes, *k, key))
        .map(|&(k, v)| Selected { node: v, at: k })
}

/// Whether an `each` entry passes its `where` filter: a mapping whose key
/// holds a scalar that passes the test.
fn kept(nodes: &[Node], index: usize, filter: &Option<(String, Text)>) -> Result<bool> {
    let Some((key, test)) = filter else {
        return Ok(true);
    };
    let node = &nodes[index];
    match &node.value {
        Value::Alias => Err(alias(node)),
        Value::Mapping(pairs) => {
            no_merge(nodes, pairs, node)?;
            let Some(selected) = lookup(nodes, pairs, key) else {
                return Ok(false);
            };
            match &nodes[selected.node].value {
                Value::Scalar(text) => Ok(test.test(text)),
                Value::Alias => Err(alias(&nodes[selected.node])),
                _ => Ok(false),
            }
        }
        _ => Ok(false),
    }
}

/// Whether the key and index steps of `path` all find a node from `index`.
fn reaches(nodes: &[Node], mut index: usize, path: &[Step]) -> Result<bool> {
    for step in path {
        let node = &nodes[index];
        index = match (step, &node.value) {
            (_, Value::Alias) => return Err(alias(node)),
            (Step::Key(key), Value::Mapping(pairs)) => {
                no_merge(nodes, pairs, node)?;
                match lookup(nodes, pairs, key) {
                    Some(selected) => selected.node,
                    None => return Ok(false),
                }
            }
            (Step::Index(at), Value::Sequence(items)) => match items.get(*at) {
                Some(&item) => item,
                None => return Ok(false),
            },
            _ => return Ok(false),
        };
    }
    Ok(true)
}

fn is_text(nodes: &[Node], index: usize, text: &str) -> bool {
    matches!(&nodes[index].value, Value::Scalar(value) if value == text)
}

fn alias(node: &Node) -> String {
    format!(
        "the structure path reaches a YAML alias at {}:{}; Rulecheck does not expand aliases, \
         so write the value out or narrow the path scope",
        node.line, node.column
    )
}

fn no_merge(nodes: &[Node], pairs: &[(usize, usize)], node: &Node) -> Result<()> {
    if pairs.iter().any(|(k, _)| is_text(nodes, *k, "<<")) {
        return Err(format!(
            "the structure path reaches a mapping with a << merge key at {}:{}; Rulecheck does \
             not expand merge keys, so write the keys out or narrow the path scope",
            node.line, node.column
        ));
    }
    Ok(())
}

/// A container being built: its node index and, for a mapping, the key
/// texts seen so far, so a duplicate key is found as soon as it appears.
struct Open {
    node: usize,
    keys: Option<HashSet<String>>,
    /// A mapping's pending key node, waiting for its value.
    key: Option<usize>,
}

/// Parses every document into a bounded tree, without recursion.
fn parse(content: &str) -> Result<Vec<Document>> {
    // The parser reports character offsets; findings use byte offsets.
    let bytes: Vec<usize> = content
        .char_indices()
        .map(|(byte, _)| byte)
        .chain([content.len()])
        .collect();
    let byte = |chars: usize| bytes[chars.min(bytes.len() - 1)];

    let mut documents = Vec::new();
    let mut nodes: Vec<Node> = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut root = None;
    let mut total = 0usize;

    for event in Parser::new_from_str(content) {
        let (event, span) = event.map_err(|err| {
            let at = err.marker();
            format!(
                "cannot parse as YAML near {}:{}: {}; fix the syntax or narrow the path scope",
                at.line(),
                at.col() + 1,
                err.info()
            )
        })?;
        let (start, end) = (byte(span.start.index()), byte(span.end.index()));
        let value = match event {
            Event::DocumentStart(_) => {
                nodes.clear();
                root = None;
                continue;
            }
            Event::DocumentEnd => {
                // A document without content still has an empty plain scalar
                // root from the parser, so `root` is always set here.
                if let Some(root) = root.take() {
                    documents.push(Document {
                        nodes: std::mem::take(&mut nodes),
                        root,
                    });
                }
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let closed = open.pop().ok_or("unbalanced YAML events")?;
                let last_end = match &nodes[closed.node].value {
                    Value::Sequence(items) => items.last().map(|&i| nodes[i].end),
                    Value::Mapping(pairs) => pairs.last().map(|&(_, v)| nodes[v].end),
                    _ => None,
                };
                let node = &mut nodes[closed.node];
                node.end = last_end.unwrap_or(end).max(node.start);
                continue;
            }
            Event::Scalar(text, ..) => Value::Scalar(text.into_owned()),
            Event::Alias(_) => Value::Alias,
            Event::SequenceStart(..) => Value::Sequence(Vec::new()),
            Event::MappingStart(..) => Value::Mapping(Vec::new()),
            Event::StreamStart | Event::StreamEnd | Event::Nothing => continue,
        };

        total += 1;
        if total > MAX_NODES {
            return Err(format!(
                "the YAML file has more than {MAX_NODES} nodes; narrow the path scope"
            ));
        }
        let is_container = matches!(value, Value::Sequence(_) | Value::Mapping(_));
        let is_mapping = matches!(value, Value::Mapping(_));
        let index = nodes.len();
        nodes.push(Node {
            value,
            start,
            end,
            line: span.start.line(),
            column: span.start.col() + 1,
        });

        match open.last_mut() {
            None => root = Some(index),
            Some(parent) => match &mut nodes[parent.node].value {
                Value::Sequence(items) => items.push(index),
                Value::Mapping(pairs) => match parent.key.take() {
                    None => {
                        if let Value::Scalar(text) = &nodes[index].value {
                            let keys = parent.keys.as_mut().expect("mappings track keys");
                            if !keys.insert(text.clone()) {
                                return Err(format!(
                                    "duplicate YAML key {text:?} at {}:{}; remove one of them, \
                                     since a tool may read either value",
                                    span.start.line(),
                                    span.start.col() + 1
                                ));
                            }
                        }
                        parent.key = Some(index);
                    }
                    Some(key) => pairs.push((key, index)),
                },
                _ => unreachable!("only containers are open"),
            },
        }
        if is_container {
            if open.len() >= MAX_DEPTH {
                return Err(format!(
                    "the YAML file nests deeper than {MAX_DEPTH} levels; narrow the path scope"
                ));
            }
            open.push(Open {
                node: index,
                keys: is_mapping.then(HashSet::new),
                key: None,
            });
        }
    }
    Ok(documents)
}
