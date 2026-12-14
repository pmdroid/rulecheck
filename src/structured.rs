//! The `structured` rule kind: a data-only path and one assertion evaluated
//! over a parsed YAML or JSON document. Nothing in the file is executed or
//! expanded: Rulecheck builds a bounded tree from the input and the path
//! walks that tree. YAML comes from the pinned parser's events. JSON is first
//! validated by serde_json, strictly per RFC 8259, and then scanned once for
//! node spans, with every string decoded by serde_json.
//!
//! Semantics (also in docs/src/content/docs/authoring.md):
//! - Every document of a multi-document file is checked on its own.
//! - `key` selects a mapping value by its scalar key text, `index` a sequence
//!   item, `each` every mapping value or every sequence item. A step that does
//!   not fit the node (missing key, scalar, out-of-range index) selects nothing.
//! - `descendant` selects the value of every mapping entry whose scalar key
//!   text is the name, in the current node itself and at any depth below it,
//!   through mappings and sequences. A match nested inside another match is
//!   selected too, every match is selected once even when several current
//!   nodes contain it, and matches come in source order. The name is one exact
//!   key: no wildcards, patterns or JSONPath. The walk reads every node of the
//!   searched subtrees, so a `<<` merge key anywhere in them cannot be judged,
//!   since it could hide a match.
//! - A YAML alias (`*name`) stands for its anchored node in the same document.
//!   Every step, filter, assertion and walk follows it to that node without
//!   copying it, so one anchored node can be selected through several logical
//!   paths. Each is evaluated on its own: a finding about the node itself
//!   points at the authored node, and one about the key that selected it at
//!   that key. Identical findings are reported once.
//! - `each` with `where` keeps only the entries that are mappings whose `key`
//!   holds a scalar equal to `equals` or matching the `matches` regex. An
//!   entry without that key, or with a non-scalar value there, is dropped.
//! - `present` reports a document whose path selects nothing, at the deepest
//!   node the path reached. Every other assertion reports each selected node
//!   that breaks it, so a missing path reports nothing for them.
//! - `has-path` walks key and index steps from each selected node on its own
//!   and reports the entry when a step finds nothing. `matches` tests a
//!   selected scalar's text with a Rust regex. `not-matches` reports a
//!   selected scalar whose text the regex matches, once, at the first match
//!   when the source holds it verbatim and at the scalar otherwise; a JSON
//!   number, boolean or null never matches, and a mapping or a sequence is a
//!   finding. `exact-keys` reports a missing
//!   key at the entry and each extra key at that key. `contains` reports a
//!   sequence without a scalar item of that text. A node of the wrong kind is
//!   a finding for all four.
//! - YAML scalars compare by their text after unquoting; tags and quoting
//!   style are ignored and no type resolution happens (`true`, `"true"` and
//!   `'true'` are all the text "true"). A rule value must be a string there.
//! - JSON scalars keep their type. A string rule value matches only a JSON
//!   string with that decoded text, `true`/`false` only that boolean and
//!   `null` only null. Numbers never equal a rule value and never match a
//!   regex, because Rulecheck does not coerce them. Keys are always strings.
//!   A JSON file is one document, and `<<` is an ordinary JSON key.
//! - A file that does not parse (including an alias without an earlier anchor
//!   in its document), has a duplicate key in any mapping (for JSON, after
//!   decoding escapes), nests deeper or holds more nodes than the limits
//!   cannot be judged. So can a path, filter or assertion that looks up keys
//!   in a mapping with a YAML `<<` merge key, because Rulecheck does not
//!   expand merge keys, and one that follows an alias written inside the
//!   node its anchor names (a cycle: only such an alias can lead a logical
//!   path back to a node it passed), nests deeper than `MAX_DEPTH` through
//!   aliases, or reads more than `MAX_READS` nodes in the file.
mod hcl;

use crate::dialect;
use crate::policy::{Result, Span};
use regex::Regex;
use saphyr_parser::{Event, Parser};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

const MAX_SEGMENTS: usize = 16;
const MAX_VALUE: usize = 1024;
const MAX_KEYS: usize = 64;
pub const MAX_DEPTH: usize = 128;
pub const MAX_NODES: usize = 200_000;
/// Node reads a check may make in one file, counting a node again each time
/// a step, a filter, an assertion or a walk reads it, through an alias or
/// not. In a file without aliases a segment reads each node at most once,
/// its `where` filter at most once more, and `has-path` at most once per
/// segment, so such a file stays at or below 48 reads per node: the budget
/// only stops repeated references.
pub const MAX_READS: usize = 64 * MAX_NODES;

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
    Json,
    Hcl,
}

impl Format {
    fn applies(self, path: &str) -> bool {
        match self {
            Self::Yaml => path.ends_with(".yml") || path.ends_with(".yaml"),
            Self::Json => path.ends_with(".json"),
            Self::Hcl => [".tf", ".tfvars", ".hcl"]
                .iter()
                .any(|ext| path.ends_with(ext)),
        }
    }
}

#[derive(Deserialize)]
#[serde(try_from = "RawSegment")]
enum Segment {
    Key(String),
    Index(usize),
    Each(Each, Option<Where>),
    Descendant(String),
}

/// A segment as written: exactly one of `key`, `index`, `each` or
/// `descendant`, and a `where` filter only beside `each`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSegment {
    #[serde(default, deserialize_with = "crate::policy::present")]
    key: Option<String>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    index: Option<usize>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    each: Option<Each>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    descendant: Option<String>,
    #[serde(default, rename = "where", deserialize_with = "crate::policy::present")]
    filter: Option<Where>,
}

impl TryFrom<RawSegment> for Segment {
    type Error = &'static str;
    fn try_from(raw: RawSegment) -> std::result::Result<Self, Self::Error> {
        match (raw.key, raw.index, raw.each, raw.descendant, raw.filter) {
            (Some(key), None, None, None, None) => Ok(Self::Key(key)),
            (None, Some(index), None, None, None) => Ok(Self::Index(index)),
            (None, None, Some(each), None, filter) => Ok(Self::Each(each, filter)),
            (None, None, None, Some(key), None) => Ok(Self::Descendant(key)),
            (_, _, None, _, Some(_)) => {
                Err("a structure path where filter belongs to an each segment")
            }
            _ => Err("a structure path segment has exactly one of key, index, each or descendant"),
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
    equals: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    matches: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum Assert {
    #[serde(rename_all = "camelCase")]
    EqualsKeyTemplate {
        key_pattern: String,
        value_template: String,
        #[serde(default, deserialize_with = "crate::policy::present")]
        value_path: Option<Vec<Segment>>,
        #[serde(default, deserialize_with = "crate::policy::present")]
        require_match: Option<bool>,
        message: Option<String>,
    },
    Present {},
    Absent {},
    Equals {
        value: serde_json::Value,
    },
    NotEquals {
        value: serde_json::Value,
    },
    HasKey {
        key: String,
    },
    HasPath {
        path: Vec<Segment>,
    },
    Matches {
        pattern: String,
    },
    NotMatches {
        pattern: String,
    },
    ExactKeys {
        keys: Vec<String>,
    },
    Contains {
        value: serde_json::Value,
    },
}

/// Expected scalar. Only HCL accepts an integer in the rule.
enum Expected {
    Text(String),
    Integer(i64),
    Boolean(bool),
    Null,
}

impl Expected {
    /// Whether a node is a scalar equal to this value. A YAML scalar has only
    /// text; a JSON scalar must also have the same type.
    /// None means that the value could still match at runtime.
    fn test(&self, node: &Node) -> Option<bool> {
        Some(match (&node.value, self) {
            (Value::Opaque(_), _) => return None,
            (Value::Partial(parts), Self::Text(want)) => return parts.equals(want),
            (
                Value::Scalar(text, Type::Plain | Type::String | Type::HclString),
                Self::Text(want),
            ) => text == want,
            (Value::Scalar(_, Type::Boolean(value)), Self::Boolean(want)) => value == want,
            (Value::Scalar(n, Type::Number), Self::Integer(want)) => {
                n.parse::<i64>().ok() == Some(*want)
            }
            (Value::Scalar(_, Type::Null), Self::Null) => true,
            _ => false,
        })
    }
}

/// Complete strings always use the compiled regex. On a partial HCL
/// string only a literal with optional anchors can be tested.
struct Pattern {
    regex: Regex,
    literal: Option<hcl::LiteralPattern>,
}

impl Pattern {
    fn compile(pattern: &str, format: Format, what: &str) -> Result<Self> {
        let regex = regex(pattern, what)?;
        let literal = match format {
            Format::Hcl => hcl::LiteralPattern::parse(pattern),
            _ => None,
        };
        Ok(Self { regex, literal })
    }
}

/// A scalar test, compiled when the policy loads.
enum Text {
    Equals(Expected),
    Matches(Pattern),
}

impl Text {
    fn test(&self, node: &Node) -> Result<bool> {
        match self {
            Self::Equals(value) => value.test(node).ok_or_else(|| node.unknown()),
            Self::Matches(pattern) => node.matches(pattern),
        }
    }
}

/// A concrete step of a path or a `has-path` assertion.
enum Step {
    Key(String),
    Index(usize),
    Each(Each, Option<(String, Text)>),
    Descendant(String),
}

struct DerivedValue {
    path: Vec<Step>,
    require_match: bool,
    key: Regex,
    value: crate::message::Template,
    check: crate::operators::Check,
}

enum Check {
    Derived(DerivedValue),
    Present,
    Absent,
    Equals(Expected),
    NotEquals(Expected),
    HasKey(String),
    HasPath(Vec<Step>),
    Matches(Pattern),
    NotMatches(Pattern),
    ExactKeys(HashSet<String>),
    Contains(Expected),
}

pub struct StructuredMatcher {
    format: Format,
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

/// A rule value as written: a string of at most `MAX_VALUE` bytes without
/// control characters, or for JSON `true`, `false` or `null`.
fn expected(value: serde_json::Value, format: Format, what: &str) -> Result<Expected> {
    use serde_json::Value as Json;
    match (value, format) {
        (Json::String(text), _) if text_ok(&text) => Ok(Expected::Text(text)),
        (Json::String(_), _) => Err(format!(
            "{what} must be at most {MAX_VALUE} bytes without control characters"
        )),
        (Json::Number(value), Format::Hcl) => value
            .as_i64()
            .filter(|n| n.unsigned_abs() <= 9_007_199_254_740_991)
            .map(Expected::Integer)
            .ok_or_else(|| format!("{what} must be a safe integer for HCL")),
        (Json::Bool(value), Format::Json | Format::Hcl) => Ok(Expected::Boolean(value)),
        (Json::Null, Format::Json | Format::Hcl) => Ok(Expected::Null),
        (value @ (Json::Bool(_) | Json::Null), Format::Yaml) => Err(format!(
            "{what} {value} needs format: \"json\"; YAML scalars compare by text, so write \"{value}\""
        )),
        _ => Err(format!(
            "{what} must be a string, or with format: \"json\" a boolean or null"
        )),
    }
}

/// Checks the length and text of every segment and compiles `where` filters.
fn steps(path: Vec<Segment>, format: Format, what: &str) -> Result<Vec<Step>> {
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
            Segment::Descendant(key) if key.is_empty() || !text_ok(&key) => Err(format!(
                "{what} descendant key must be 1 to {MAX_VALUE} bytes without control characters"
            )),
            Segment::Descendant(key) => Ok(Step::Descendant(key)),
            Segment::Each(each, None) => Ok(Step::Each(each, None)),
            Segment::Each(each, Some(filter)) => {
                if filter.key.is_empty() || !text_ok(&filter.key) {
                    return Err(format!(
                        "{what} where key must be 1 to {MAX_VALUE} bytes without control characters"
                    ));
                }
                let test = match (filter.equals, filter.matches) {
                    (Some(value), None) => {
                        Text::Equals(expected(value, format, &format!("{what} where equals"))?)
                    }
                    (None, Some(pattern)) => Text::Matches(Pattern::compile(
                        &pattern,
                        format,
                        &format!("{what} where matches"),
                    )?),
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

fn relative_steps(path: Vec<Segment>, format: Format, field: &str) -> Result<Vec<Step>> {
    if path.is_empty() {
        return Err(format!(
            "a {field} assertion needs at least one path segment"
        ));
    }
    if path
        .iter()
        .any(|segment| matches!(segment, Segment::Each(..) | Segment::Descendant(_)))
    {
        return Err(format!(
            "{field} segments are key or index steps; move each or descendant into the structure path"
        ));
    }
    steps(path, format, field)
}

impl Structure {
    pub fn compile(self) -> Result<StructuredMatcher> {
        let format = self.format;
        let empty = self.path.is_empty();
        let path = steps(self.path, format, "structure path")?;
        let value = |value| expected(value, format, "structure assert value");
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
            Assert::EqualsKeyTemplate {
                key_pattern,
                value_template,
                value_path,
                require_match,
                message,
            } => {
                if !matches!(format, Format::Json)
                    || !matches!(
                        path.last(),
                        Some(Step::Key(_) | Step::Each(Each::Mapping, _) | Step::Descendant(_))
                    )
                {
                    return Err(
                        "equals-key-template requires JSON and a path selecting mapping entries"
                            .into(),
                    );
                }
                let key = regex(&key_pattern, "structure assert keyPattern")?;
                let names: Vec<_> = key.capture_names().flatten().collect();
                let value = crate::message::Template::parse_names(&value_template, &names)?;
                let check = crate::operators::Check::new(message.as_deref(), &names)?;
                let path = match value_path {
                    Some(path) => relative_steps(path, format, "equals-key-template valuePath")?,
                    None => Vec::new(),
                };
                Check::Derived(DerivedValue {
                    key,
                    value,
                    check,
                    path,
                    require_match: require_match.unwrap_or(false),
                })
            }
            Assert::Present {} | Assert::Absent {} if empty => {
                return Err("present and absent assertions need at least one path segment".into());
            }
            Assert::Present {} => Check::Present,
            Assert::Absent {} => Check::Absent,
            Assert::Equals { value: v } => Check::Equals(value(v)?),
            Assert::NotEquals { value: v } => Check::NotEquals(value(v)?),
            Assert::Contains { value: v } => Check::Contains(value(v)?),
            Assert::HasKey { key: k } => Check::HasKey(key(k)?),
            Assert::HasPath { path } => Check::HasPath(relative_steps(path, format, "has-path")?),
            Assert::Matches { pattern } => Check::Matches(Pattern::compile(
                &pattern,
                format,
                "structure assert pattern",
            )?),
            Assert::NotMatches { pattern } => Check::NotMatches(Pattern::compile(
                &pattern,
                format,
                "structure assert pattern",
            )?),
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
        Ok(StructuredMatcher {
            format,
            path,
            check,
        })
    }
}

/// A consistency scope's structured extract as written: a structure path
/// and which text of each selected node becomes a value.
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

/// A compiled structured extract.
pub struct Extractor {
    format: Format,
    path: Vec<Step>,
    take: Take,
}

/// The type of a scalar that a consistency value cannot come from.
fn untaken(kind: Type) -> Option<&'static str> {
    match kind {
        Type::Plain | Type::String | Type::HclString => None,
        Type::Boolean(_) => Some("a boolean"),
        Type::Null => Some("null"),
        Type::Number => Some("a number"),
    }
}

impl ExtractSource {
    /// Compiles a `from: "yaml"` extract.
    pub fn compile(self) -> Result<Extractor> {
        self.compile_as(Format::Yaml)
    }

    /// Compiles a `from: "json"` extract. Its `where` filters keep JSON
    /// types, like a structured JSON rule's.
    pub fn compile_json(self) -> Result<Extractor> {
        self.compile_as(Format::Json)
    }

    pub fn compile_hcl(self) -> Result<Extractor> {
        self.compile_as(Format::Hcl)
    }

    fn compile_as(self, format: Format) -> Result<Extractor> {
        if let Take::Key = self.take
            && !matches!(
                self.path.last(),
                Some(Segment::Key(_) | Segment::Each(Each::Mapping, _) | Segment::Descendant(_))
            )
        {
            return Err(
                "take: \"key\" needs a path that ends in a key, an each: \"mapping\" or a \
                 descendant segment"
                    .into(),
            );
        }
        Ok(Extractor {
            format,
            path: steps(self.path, format, "extract path")?,
            take: self.take,
        })
    }
}

impl Extractor {
    /// Every extracted text and the byte range of the node it came from, in
    /// document order. A file that cannot be parsed, or a selected node that
    /// has no text to take, cannot be judged.
    ///
    /// Values are compared as text with values of any other extract, so a
    /// JSON or HCL extract takes only keys and complete strings, exactly as decoded. A
    /// selected boolean, null or number, and a string that is empty or has
    /// surrounding whitespace (which other extracts trim), cannot be judged
    /// rather than being turned into text.
    pub fn extract(&self, path: &str, content: &str) -> Result<Vec<(String, Span)>> {
        if !self.format.applies(path) {
            return Err(match self.format {
                Format::Yaml => {
                    "yaml extracts apply to .yml and .yaml files; narrow the scope's paths"
                }
                Format::Hcl => {
                    "hcl extracts apply to .tf, .tfvars and .hcl files; narrow the scope's paths"
                }
                Format::Json => "json extracts apply to .json files; narrow the scope's paths",
            }
            .into());
        }
        let documents = match self.format {
            Format::Yaml => parse(content)?,
            Format::Json => parse_json(content)?,
            Format::Hcl => hcl::parse(path, content)?,
        };
        let what = match self.take {
            Take::Key => "key",
            Take::Value => "value",
        };
        let language = if matches!(self.format, Format::Hcl) {
            "HCL"
        } else {
            "JSON"
        };
        let mut values = Vec::new();
        // A node reached through several aliases is one authored value.
        let mut taken = HashSet::new();
        let mut reads = 0;
        for document in &documents {
            let nodes = &document.nodes;
            let mut walk = Walk::new(document, &mut reads);
            for selected in select(&mut walk, &self.path)?.0 {
                let index = match self.take {
                    // An alias key takes the text of its anchored scalar.
                    Take::Key => resolved(nodes, selected.at),
                    Take::Value => selected.node,
                };
                let node = &nodes[index];
                match &node.value {
                    Value::Partial(_) | Value::Opaque(_) => return Err(node.unknown()),
                    Value::Scalar(_, kind) if untaken(*kind).is_some() => {
                        let kind = untaken(*kind).unwrap_or_default();
                        return Err(format!(
                            "the extract path selects {} at {}:{} where a {language} string {what} is \
                             taken; Rulecheck compares extracted values as text and does not \
                             turn {language} booleans, null or numbers into text, so select strings \
                             or keys",
                            kind, node.line, node.column
                        ));
                    }
                    Value::Scalar(text, Type::String | Type::HclString)
                        if text.is_empty() || text.trim() != text =>
                    {
                        return Err(format!(
                            "the extract path selects the {language} string \"{}\" at {}:{}, which is \
                             empty or has surrounding whitespace; {language} values compare exactly as \
                             decoded and are not trimmed, so fix the {what} or narrow the path",
                            crate::message::shown(text),
                            node.line,
                            node.column
                        ));
                    }
                    Value::Scalar(text, _) => {
                        if taken.insert(index) {
                            values.push((
                                text.clone(),
                                Span {
                                    start: node.start,
                                    end: node.end,
                                },
                            ));
                        }
                    }
                    value => {
                        let kind = match value {
                            Value::Sequence(_) => "a sequence",
                            _ => "a mapping",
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

/// What a scalar is. YAML scalars are untyped text; JSON scalars keep their
/// type, and the text of a boolean, null or number is its source text.
#[derive(Clone, Copy)]
enum Type {
    Plain,
    String,
    HclString,
    Boolean(bool),
    Null,
    Number,
}

enum Value {
    Scalar(String, Type),
    Sequence(Vec<usize>),
    /// Key and value node pairs, in source order.
    Mapping(Vec<(usize, usize)>),
    /// A YAML alias and the node its anchor names, earlier in the same
    /// document. The anchored node is shared, never copied.
    Alias(usize),
    Partial(hcl::PartialString),
    Opaque(&'static str),
}

struct Node {
    value: Value,
    start: usize,
    end: usize,
    /// One-based line and column of `start`, for messages.
    line: usize,
    column: usize,
    /// Containers around the node in the document as written.
    depth: usize,
    /// The last node index of the node's subtree. Nodes are numbered in
    /// source order, so the subtree is `index..=last`.
    last: usize,
}

impl Node {
    fn unknown(&self) -> String {
        let kind = match self.value {
            Value::Opaque(kind) => kind,
            Value::Partial(_) => "interpolated template",
            _ => unreachable!("only HCL expressions can be unknown"),
        };
        format!(
            "unsupported HCL {kind} at {}:{}; the rule needs a static value",
            self.line, self.column
        )
    }

    fn matches(&self, pattern: &Pattern) -> Result<bool> {
        match &self.value {
            Value::Partial(parts) => pattern
                .literal
                .as_ref()
                .and_then(|literal| parts.matches(literal))
                .ok_or_else(|| self.unknown()),
            Value::Opaque(_) => Err(self.unknown()),
            _ => Ok(text(self).is_some_and(|text| pattern.regex.is_match(text))),
        }
    }

    // An unresolved dynamic block might generate zero entries. Even
    // its presence is unknown, unlike an attribute with an opaque value.
    fn check_presence(&self) -> Result<()> {
        if matches!(self.value, Value::Opaque("dynamic block")) {
            return Err(self.unknown());
        }
        Ok(())
    }

    fn judgeable(&self) -> Result<()> {
        if let Value::Opaque(_) = self.value {
            return Err(self.unknown());
        }
        Ok(())
    }
}

/// One parsed document: its nodes and the index of its root node.
struct Document {
    nodes: Vec<Node>,
    root: usize,
}

/// The latest alias a selection followed. The logical path from the
/// document root runs down the authored tree to the first alias, continues
/// from its anchored node down to the next alias, and so on; the latest
/// alias fixes the logical depth of every node below its anchored node.
struct Frame {
    /// The alias node.
    site: usize,
    /// The anchored node it names.
    target: usize,
    /// The logical depth of the alias, which the anchored node takes.
    depth: usize,
}

/// The latest alias a selection followed; `None` for a node reached
/// without any.
type Trail = Option<Rc<Frame>>;

/// A selected node and where a finding about it points: the key that
/// selected it, or the node itself. `node` is never an alias: steps follow
/// aliases to the authored node, and `trail` records the latest one.
#[derive(Clone)]
struct Selected {
    node: usize,
    at: usize,
    trail: Trail,
}

/// The node an alias names, or the node itself.
fn resolved(nodes: &[Node], index: usize) -> usize {
    match nodes[index].value {
        Value::Alias(target) => target,
        _ => index,
    }
}

/// One document being checked, with the file's shared read budget.
struct Walk<'a> {
    nodes: &'a [Node],
    root: usize,
    reads: &'a mut usize,
}

impl<'a> Walk<'a> {
    fn new(document: &'a Document, reads: &'a mut usize) -> Self {
        Self {
            nodes: &document.nodes,
            root: document.root,
            reads,
        }
    }

    /// Charges `count` node reads to the file's budget.
    fn read(&mut self, count: usize) -> Result<()> {
        *self.reads += count;
        if *self.reads > MAX_READS {
            return Err(format!(
                "the structure check reads more than {MAX_READS} nodes in the file, counting a \
                 node again each time a YAML alias leads to it; reference large anchors less \
                 often or narrow the path scope"
            ));
        }
        Ok(())
    }

    /// Whether `inner` is `outer` or below it in the authored tree.
    fn holds(&self, outer: usize, inner: usize) -> bool {
        outer <= inner && inner <= self.nodes[outer].last
    }

    /// The node in the child slot `index` on the logical path `trail`: the
    /// node itself, or for an alias the anchored node, with the alias added
    /// to the trail. Following an alias inside the node it names is a cycle,
    /// and a node deeper than `MAX_DEPTH` on its logical path cannot be
    /// judged.
    fn enter(&self, index: usize, trail: &Trail) -> Result<(usize, Trail)> {
        let nodes = self.nodes;
        let depth = match trail {
            None => nodes[index].depth,
            Some(frame) => frame.depth + nodes[index].depth - nodes[frame.target].depth,
        };
        if depth > MAX_DEPTH {
            let site = match (&nodes[index].value, trail) {
                (Value::Alias(_), _) | (_, None) => &nodes[index],
                (_, Some(frame)) => &nodes[frame.site],
            };
            return Err(format!(
                "the structure path nests deeper than {MAX_DEPTH} levels through the YAML alias \
                 at {}:{}; write the value out or narrow the path scope",
                site.line, site.column
            ));
        }
        nodes[index].check_presence()?;
        let Value::Alias(target) = nodes[index].value else {
            return Ok((index, trail.clone()));
        };
        // A logical path can only come back to a node it has passed by
        // following an alias written inside the node its anchor names: every
        // other alias names a node that ended before the alias, so each jump
        // lands on a node that ends earlier than the last. Such an alias
        // makes the node contain itself, so following it is the cycle.
        if self.holds(target, index) {
            let (alias, anchor) = (&nodes[index], &nodes[target]);
            return Err(format!(
                "the structure path follows the YAML alias at {}:{} into its anchored node at \
                 {}:{}, which contains the alias, so the structure is cyclic; break the cycle \
                 or narrow the path scope",
                alias.line, alias.column, anchor.line, anchor.column
            ));
        }
        Ok((
            target,
            Some(Rc::new(Frame {
                site: index,
                target,
                depth,
            })),
        ))
    }

    /// The first entry of a mapping whose key text is `key`, charging every
    /// pair to the budget.
    fn lookup(&mut self, pairs: &[(usize, usize)], key: &str) -> Result<Option<(usize, usize)>> {
        self.read(pairs.len())?;
        let nodes = self.nodes;
        let found = pairs
            .iter()
            .copied()
            .find(|&(k, _)| key_text(nodes, k) == Some(key));
        if let Some((_, id)) = found {
            nodes[id].check_presence()?;
        }
        Ok(found)
    }

    /// Applies one fixed step to a selected node, adding what it selects.
    fn step(&mut self, step: &Step, selected: &Selected, next: &mut Vec<Selected>) -> Result<()> {
        let nodes = self.nodes;
        let node = &nodes[selected.node];
        let trail = &selected.trail;
        node.judgeable()?;
        match (step, &node.value) {
            (Step::Key(key), Value::Mapping(pairs)) => {
                no_merge(nodes, pairs, node)?;
                if let Some((k, v)) = self.lookup(pairs, key)? {
                    let (node, trail) = self.enter(v, trail)?;
                    next.push(Selected { node, at: k, trail });
                }
            }
            (Step::Index(index), Value::Sequence(items)) => {
                self.read(1)?;
                if let Some(&item) = items.get(*index) {
                    let (node, trail) = self.enter(item, trail)?;
                    next.push(Selected {
                        node,
                        at: node,
                        trail,
                    });
                }
            }
            (Step::Each(Each::Mapping, filter), Value::Mapping(pairs)) => {
                no_merge(nodes, pairs, node)?;
                self.read(pairs.len())?;
                for &(k, v) in pairs {
                    let (node, trail) = self.enter(v, trail)?;
                    if self.kept(node, &trail, filter)? {
                        next.push(Selected { node, at: k, trail });
                        selections(next)?;
                    }
                }
            }
            (Step::Each(Each::Sequence, filter), Value::Sequence(items)) => {
                self.read(items.len())?;
                for &item in items {
                    let (node, trail) = self.enter(item, trail)?;
                    if self.kept(node, &trail, filter)? {
                        next.push(Selected {
                            node,
                            at: node,
                            trail,
                        });
                        selections(next)?;
                    }
                }
            }
            _ => {}
        }
        selections(next)
    }

    /// Whether an `each` entry passes its `where` filter: a mapping whose key
    /// holds a scalar that passes the test.
    fn kept(
        &mut self,
        index: usize,
        trail: &Trail,
        filter: &Option<(String, Text)>,
    ) -> Result<bool> {
        let Some((key, test)) = filter else {
            return Ok(true);
        };
        let nodes = self.nodes;
        let node = &nodes[index];
        node.judgeable()?;
        let Value::Mapping(pairs) = &node.value else {
            return Ok(false);
        };
        no_merge(nodes, pairs, node)?;
        let Some((_, v)) = self.lookup(pairs, key)? else {
            return Ok(false);
        };
        let (value, _) = self.enter(v, trail)?;
        let value = &nodes[value];
        test.test(value)
    }

    /// Whether the key and index steps of `path` all find a node from a
    /// selected node.
    fn relative(&mut self, selected: &Selected, path: &[Step]) -> Result<Option<usize>> {
        let nodes = self.nodes;
        let (mut index, mut trail) = (selected.node, selected.trail.clone());
        for step in path {
            let node = &nodes[index];
            node.judgeable()?;
            let child = match (step, &node.value) {
                (Step::Key(key), Value::Mapping(pairs)) => {
                    no_merge(nodes, pairs, node)?;
                    self.lookup(pairs, key)?.map(|(_, v)| v)
                }
                (Step::Index(at), Value::Sequence(items)) => {
                    self.read(1)?;
                    items.get(*at).copied()
                }
                _ => None,
            };
            let Some(child) = child else {
                return Ok(None);
            };
            (index, trail) = self.enter(child, &trail)?;
        }
        Ok(Some(index))
    }
}

/// A segment may hold at most `MAX_NODES` selections, as many as a file
/// without aliases can give it, so repeated references cannot fill memory.
fn selections(next: &[Selected]) -> Result<()> {
    if next.len() > MAX_NODES {
        return Err(format!(
            "the structure path selects more than {MAX_NODES} nodes in one segment through YAML \
             aliases; reference large anchors less often or narrow the path scope"
        ));
    }
    Ok(())
}

impl StructuredMatcher {
    /// Every finding in ascending byte order, at most `limit`.
    pub fn find_all(
        &self,
        path: &str,
        content: &str,
        limit: usize,
    ) -> Result<Vec<crate::operators::Hit>> {
        if !self.format.applies(path) {
            return Err(match self.format {
                Format::Yaml => {
                    "structured yaml rules apply to .yml and .yaml files; narrow the path scope"
                }
                Format::Hcl => "structured hcl rules apply to .tf, .tfvars and .hcl files; narrow the path scope",
                Format::Json => "structured json rules apply to .json files; narrow the path scope",
            }
            .into());
        }
        let documents = match self.format {
            Format::Yaml => parse(content)?,
            Format::Json => parse_json(content)?,
            Format::Hcl => hcl::parse(path, content)?,
        };
        if let Check::Derived(derived) = &self.check {
            let mut hits = std::collections::BTreeMap::new();
            let mut reads = 0;
            for document in &documents {
                let mut walk = Walk::new(document, &mut reads);
                let (current, deepest) = select(&mut walk, &self.path)?;
                let mut matched = false;
                for selected in current {
                    let Some(key) = key_text(walk.nodes, selected.at) else {
                        continue;
                    };
                    let Some(captures) = derived.key.captures(key) else {
                        continue;
                    };
                    matched = true;
                    let get = |name: &str| captures.name(name).map(|value| value.as_str());
                    let target = walk.relative(&selected, &derived.path)?;
                    // A missing field is reported at its parent entry.
                    let node = &walk.nodes[target.unwrap_or(selected.node)];
                    let at = Span {
                        start: node.start,
                        end: node.end,
                    };
                    if let Some(hit) = derived.check.judge(at, get, || {
                        let actual = match (target, &node.value) {
                            (Some(_), Value::Scalar(value, Type::String)) => value.as_str(),
                            _ => "",
                        };
                        let equals = derived.value.equals_with(actual, get)?;
                        Ok(target.is_some()
                            && matches!(node.value, Value::Scalar(_, Type::String))
                            && equals)
                    })? {
                        hits.entry(at).or_insert(hit);
                        if hits.len() > limit {
                            hits.pop_last();
                        }
                    }
                }
                if !matched && derived.require_match {
                    let node = &walk.nodes[deepest];
                    let span = Span {
                        start: node.start,
                        end: node.end,
                    };
                    hits.insert(
                        span,
                        crate::operators::Hit {
                            span,
                            message: Some("No selected key matched keyPattern.".into()),
                        },
                    );
                    if hits.len() > limit {
                        hits.pop_last();
                    }
                }
            }
            return Ok(hits.into_values().collect());
        }
        // A node reached through several aliases is one authored finding.
        let mut spans = BTreeSet::new();
        if documents.is_empty() && matches!(self.check, Check::Present) {
            spans.insert(Span { start: 0, end: 0 });
        }
        let mut reads = 0;
        for document in &documents {
            self.check(content, &mut Walk::new(document, &mut reads), &mut spans)?;
        }
        Ok(spans.into_iter().take(limit).map(Into::into).collect())
    }

    fn check(&self, content: &str, walk: &mut Walk, spans: &mut BTreeSet<Span>) -> Result<()> {
        let nodes = walk.nodes;
        let (current, deepest) = select(walk, &self.path)?;

        let span = |index: usize| Span {
            start: nodes[index].start,
            end: nodes[index].end,
        };
        // Each logical selection is evaluated on its own, in its context.
        'selection: for selected in &current {
            let node = &nodes[selected.node];
            if !matches!(&self.check, Check::Present | Check::Absent) {
                node.judgeable()?;
            }
            match (&self.check, &node.value) {
                (Check::Derived(_), _) => {
                    unreachable!("derived comparisons are evaluated separately")
                }
                (Check::Present, _) => {}
                (Check::Absent, _) => {
                    spans.insert(span(selected.at));
                }
                (Check::Equals(value), _) => {
                    if !value.test(node).ok_or_else(|| node.unknown())? {
                        spans.insert(span(selected.node));
                    }
                }
                (Check::NotEquals(value), _) => {
                    if value.test(node).ok_or_else(|| node.unknown())? {
                        spans.insert(span(selected.node));
                    }
                }
                (Check::Matches(pattern), _) => {
                    if !node.matches(pattern)? {
                        spans.insert(span(selected.node));
                    }
                }
                // A string-like scalar reports its first match; a JSON number,
                // boolean or null has no text to match, and a mapping or a
                // sequence is the wrong kind.
                (Check::NotMatches(pattern), Value::Scalar(..)) => {
                    if let Some(text) = text(node)
                        && let Some(found) = pattern.regex.find(text)
                    {
                        spans.insert(locate(content, node, text, found.start(), found.end()));
                    }
                }
                (Check::NotMatches(pattern), Value::Partial(_)) => {
                    if node.matches(pattern)? {
                        spans.insert(span(selected.node));
                    }
                }
                (Check::NotMatches(_), _) => {
                    spans.insert(span(selected.node));
                }
                (Check::HasKey(key), Value::Mapping(pairs)) => {
                    no_merge(nodes, pairs, node)?;
                    if walk.lookup(pairs, key)?.is_none() {
                        spans.insert(span(selected.at));
                    }
                }
                (Check::HasPath(path), _) => {
                    if walk.relative(selected, path)?.is_none() {
                        spans.insert(span(selected.at));
                    }
                }
                (Check::ExactKeys(keys), Value::Mapping(pairs)) => {
                    no_merge(nodes, pairs, node)?;
                    walk.read(pairs.len())?;
                    let mut seen = 0;
                    for &(k, v) in pairs {
                        nodes[v].check_presence()?;
                        match key_text(nodes, k) {
                            Some(text) if keys.contains(text) => seen += 1,
                            _ => {
                                spans.insert(span(k));
                            }
                        }
                    }
                    // Keys are unique in the file and in the assertion, so
                    // fewer matches than keys means one is missing.
                    if seen < keys.len() {
                        spans.insert(span(selected.at));
                    }
                }
                (Check::Contains(value), Value::Sequence(items)) => {
                    walk.read(items.len())?;
                    // A known match settles contains even if an earlier
                    // item is unknown. Walk and alias errors still propagate.
                    let mut unknown = None;
                    for &item in items {
                        let (item, _) = walk.enter(item, &selected.trail)?;
                        match value.test(&nodes[item]) {
                            Some(true) => continue 'selection,
                            None if unknown.is_none() => unknown = Some(item),
                            _ => {}
                        }
                    }
                    if let Some(item) = unknown {
                        return Err(nodes[item].unknown());
                    }
                    spans.insert(span(selected.at));
                }
                (Check::HasKey(_) | Check::ExactKeys(_) | Check::Contains(_), _) => {
                    spans.insert(span(selected.at));
                }
            }
        }
        if let Check::Present = self.check
            && current.is_empty()
        {
            spans.insert(span(deepest));
        }
        Ok(())
    }
}

/// Walks `path` from the document root. Returns the selected nodes and the
/// deepest node the walk reached, for a `present` finding.
fn select(walk: &mut Walk, path: &[Step]) -> Result<(Vec<Selected>, usize)> {
    let root = walk.root;
    let mut current = vec![Selected {
        node: root,
        at: root,
        trail: None,
    }];
    let mut deepest = root;
    for step in path {
        let next = match step {
            Step::Descendant(key) => descend(walk, &current, key)?,
            _ => {
                let mut next = Vec::new();
                for selected in &current {
                    walk.step(step, selected, &mut next)?;
                }
                next
            }
        };
        if next.is_empty() {
            return Ok((next, deepest));
        }
        deepest = next[0].node;
        current = next;
    }
    Ok((current, deepest))
}

/// Every mapping value under a key named `key`, at any depth of the subtrees
/// of `starts` and in those nodes themselves, selected at its key, in source
/// order. The walk is iterative and follows aliases like any other step, so
/// an anchored node is read again each time an alias leads to it, and each
/// read is charged to the budget. A node reached without an alias is read
/// once, with its whole subtree, however the starts overlap.
fn descend(walk: &mut Walk, starts: &[Selected], key: &str) -> Result<Vec<Selected>> {
    let nodes = walk.nodes;
    let mut seen = vec![false; nodes.len()];
    let mut found = Vec::new();
    // Entries are already resolved: never an alias.
    let mut stack: Vec<(usize, Trail)> = Vec::new();
    for start in starts {
        stack.push((start.node, start.trail.clone()));
        while let Some((index, trail)) = stack.pop() {
            if trail.is_none() && std::mem::replace(&mut seen[index], true) {
                continue;
            }
            walk.read(1)?;
            let node = &nodes[index];
            match &node.value {
                Value::Mapping(pairs) => {
                    no_merge(nodes, pairs, node)?;
                    let mut children = Vec::with_capacity(pairs.len() * 2);
                    for &(k, v) in pairs {
                        let (value, inner) = walk.enter(v, &trail)?;
                        if key_text(nodes, k) == Some(key) {
                            found.push(Selected {
                                node: value,
                                at: k,
                                trail: inner.clone(),
                            });
                            selections(&found)?;
                        }
                        children.push(walk.enter(k, &trail)?);
                        children.push((value, inner));
                    }
                    stack.extend(children.into_iter().rev());
                }
                Value::Sequence(items) => {
                    let mut children = Vec::with_capacity(items.len());
                    for &item in items {
                        children.push(walk.enter(item, &trail)?);
                    }
                    stack.extend(children.into_iter().rev());
                }
                Value::Opaque(_) => node.judgeable()?,
                Value::Scalar(..) | Value::Partial(_) | Value::Alias(_) => {}
            }
        }
    }
    // Source order of the selecting keys. A match reached again through the
    // same followed alias, from a start inside another, is the same logical
    // selection; a match reached through another alias is not.
    found.sort_by_key(|selected| selected.at);
    let mut unique = HashSet::new();
    found.retain(|selected| {
        unique.insert((
            selected.at,
            selected
                .trail
                .as_ref()
                .map(|frame| Rc::as_ptr(frame) as usize),
        ))
    });
    Ok(found)
}

/// The source range of the decoded bytes `start..end` of a scalar's `text`,
/// when the source holds both ends verbatim, else the scalar's own range.
fn locate(content: &str, node: &Node, text: &str, start: usize, end: usize) -> Span {
    let runs = verbatim(content, node, text);
    let source = |at: usize, starts: bool| {
        runs.iter().find_map(|&(from, source, len)| {
            let inside = match (starts, start == end) {
                (_, true) => from <= at && at <= from + len,
                (true, false) => from <= at && at < from + len,
                (false, false) => from < at && at <= from + len,
            };
            inside.then(|| source + at - from)
        })
    };
    match (source(start, true), source(end, false)) {
        (Some(start), Some(end)) => Span { start, end },
        _ => Span {
            start: node.start,
            end: node.end,
        },
    }
}

/// Runs of a scalar's decoded text that appear byte for byte in the source,
/// as (text offset, source offset, length), in order. Every run is checked
/// against the source, and the list stops at the first one that differs, so
/// a run is never guessed. A plain scalar maps up to its first line break and
/// a YAML quoted one up to its first escape or line break, because folding
/// and escapes change the text. A literal block maps line by line, and a JSON
/// string between its escapes. A folded block maps nothing.
fn verbatim(content: &str, node: &Node, text: &str) -> Vec<(usize, usize, usize)> {
    let raw = &content.as_bytes()[node.start..node.end];
    let at = node.start;
    let mut runs = Vec::new();
    let line = |from: usize, stop: &[u8]| {
        raw[from..]
            .iter()
            .position(|byte| stop.contains(byte))
            .unwrap_or(raw.len() - from)
    };
    match (&node.value, raw.first()) {
        (Value::Scalar(_, Type::HclString), Some(b'"'))
            if raw.get(1..raw.len().saturating_sub(1)) == Some(text.as_bytes()) =>
        {
            runs.push((0, at + 1, text.len()));
        }
        (Value::Scalar(_, Type::HclString), _) => {}
        (Value::Scalar(_, Type::String), Some(b'"')) => {
            // A JSON string: verbatim runs between escapes. Each escape
            // decodes to one byte, or a \u escape (a surrogate pair counts
            // as one) to its character's UTF-8 length.
            let (mut from, mut i) = (0, 1);
            while i < raw.len() {
                let len = line(i, b"\\\"");
                runs.push((from, at + i, len));
                from += len;
                i += len;
                if raw.get(i) != Some(&b'\\') {
                    break;
                }
                let hex = |i: usize| {
                    std::str::from_utf8(raw.get(i..i + 4)?)
                        .ok()
                        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                };
                let decoded = match raw.get(i + 1) {
                    Some(b'u') => {
                        let Some(high) = hex(i + 2) else { break };
                        match (high, raw.get(i + 6..i + 8), hex(i + 8)) {
                            (0xD800..=0xDBFF, Some(b"\\u"), Some(0xDC00..=0xDFFF)) => {
                                i += 12;
                                4
                            }
                            _ => {
                                i += 6;
                                char::from_u32(high).map_or(3, char::len_utf8)
                            }
                        }
                    }
                    _ => {
                        i += 2;
                        1
                    }
                };
                from += decoded;
            }
        }
        (Value::Scalar(_, Type::Plain), Some(b'"')) => runs.push((0, at + 1, line(1, b"\\\"\n"))),
        (Value::Scalar(_, Type::Plain), Some(b'\'')) => {
            // '' is one quote, and its second quote is the decoded one, so
            // a run after it starts there. A line break folds.
            let (mut from, mut i, mut quote) = (0, 1, 0);
            loop {
                let len = quote + line(i + quote, b"'\n");
                runs.push((from, at + i, len));
                from += len;
                i += len;
                if raw.get(i..i + 2) != Some(b"''") {
                    break;
                }
                (i, quote) = (i + 1, 1);
            }
        }
        (Value::Scalar(_, Type::Plain), Some(b'|')) => {
            // Each line after the header, less the block's indentation,
            // with its line break.
            let Some(header) = raw.iter().position(|&byte| byte == b'\n') else {
                return runs;
            };
            let lines: Vec<&[u8]> = raw[header + 1..].split_inclusive(|&b| b == b'\n').collect();
            let lead = |line: &[u8]| line.iter().take_while(|&&byte| byte == b' ').count();
            let Some(indent) = lines
                .iter()
                .zip(text.split('\n'))
                .find(|(line, _)| line.iter().any(|&byte| !matches!(byte, b' ' | b'\n')))
                .and_then(|(line, decoded)| lead(line).checked_sub(lead(decoded.as_bytes())))
            else {
                return runs;
            };
            let (mut from, mut i) = (0, header + 1);
            // The line break is a run of its own, because chomping can drop
            // the last one from the text.
            for line in lines {
                let skip = lead(line).min(indent);
                let body = line.len() - skip - usize::from(line.ends_with(b"\n"));
                runs.push((from, at + i + skip, body));
                if body + skip < line.len() {
                    runs.push((from + body, at + i + skip + body, 1));
                }
                from += line.len() - skip;
                i += line.len();
            }
        }
        (Value::Scalar(_, Type::Plain), Some(b'>')) => {}
        (Value::Scalar(_, Type::Plain), _) => runs.push((0, at, line(0, b"\n"))),
        _ => {}
    }
    let source = content.as_bytes();
    let text = text.as_bytes();
    let kept = runs
        .iter()
        .take_while(|&&(from, at, len)| {
            text.get(from..from + len)
                .is_some_and(|decoded| source.get(at..at + len) == Some(decoded))
        })
        .count();
    runs.truncate(kept);
    runs
}

/// The text of a string-like scalar: any YAML scalar or a JSON string.
fn text(node: &Node) -> Option<&str> {
    match &node.value {
        Value::Scalar(text, Type::Plain | Type::String | Type::HclString) => Some(text),
        _ => None,
    }
}

/// The text of a mapping key; an alias key has the text of its anchored
/// scalar.
fn key_text(nodes: &[Node], index: usize) -> Option<&str> {
    text(&nodes[resolved(nodes, index)])
}

fn no_merge(nodes: &[Node], pairs: &[(usize, usize)], node: &Node) -> Result<()> {
    // Only YAML has merge keys; `<<` is an ordinary JSON key.
    if pairs.iter().any(|&(k, _)| {
        matches!(&nodes[resolved(nodes, k)].value, Value::Scalar(text, Type::Plain) if text == "<<")
    }) {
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

/// A document being built from YAML events or JSON tokens, with the node,
/// depth and duplicate-key limits shared by both formats.
struct Tree {
    /// "YAML" or "JSON", for messages.
    format: &'static str,
    nodes: Vec<Node>,
    open: Vec<Open>,
    root: Option<usize>,
    /// Nodes in every document of the file so far.
    total: usize,
}

impl Tree {
    fn new(format: &'static str) -> Self {
        Self {
            format,
            nodes: Vec::new(),
            open: Vec::new(),
            root: None,
            total: 0,
        }
    }

    /// Adds a node under the innermost open container, or as the root.
    fn push(
        &mut self,
        value: Value,
        start: usize,
        end: usize,
        line: usize,
        column: usize,
    ) -> Result<()> {
        let format = self.format;
        self.total += 1;
        if self.total > MAX_NODES {
            return Err(format!(
                "the {format} file has more than {MAX_NODES} nodes; narrow the path scope"
            ));
        }
        let is_container = matches!(value, Value::Sequence(_) | Value::Mapping(_));
        let is_mapping = matches!(value, Value::Mapping(_));
        let index = self.nodes.len();
        self.nodes.push(Node {
            value,
            start,
            end,
            line,
            column,
            depth: self.open.len(),
            last: index,
        });

        match self.open.last_mut() {
            None => self.root = Some(index),
            Some(parent) => match &mut self.nodes[parent.node].value {
                Value::Sequence(items) => items.push(index),
                Value::Mapping(pairs) => match parent.key.take() {
                    None => {
                        // An alias key is the scalar its anchor names.
                        if let Value::Scalar(text, _) =
                            &self.nodes[resolved(&self.nodes, index)].value
                        {
                            let keys = parent.keys.as_mut().expect("mappings track keys");
                            if !keys.insert(text.clone()) {
                                return Err(format!(
                                    "duplicate {format} key {text:?} at {line}:{column}; remove one \
                                     of them, since a tool may read either value"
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
            if self.open.len() >= MAX_DEPTH {
                return Err(format!(
                    "the {format} file nests deeper than {MAX_DEPTH} levels; narrow the path scope"
                ));
            }
            self.open.push(Open {
                node: index,
                keys: is_mapping.then(HashSet::new),
                key: None,
            });
        }
        Ok(())
    }

    /// Closes the innermost open container and returns its node index.
    fn close(&mut self) -> Result<usize> {
        let closed = self
            .open
            .pop()
            .ok_or_else(|| format!("unbalanced {} input", self.format))?;
        self.nodes[closed.node].last = self.nodes.len() - 1;
        Ok(closed.node)
    }

    /// Takes the finished document, if it has a root.
    fn document(&mut self) -> Option<Document> {
        self.root.take().map(|root| Document {
            nodes: std::mem::take(&mut self.nodes),
            root,
        })
    }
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
    let mut tree = Tree::new("YAML");
    // The parser numbers anchors and resolves each alias to the latest
    // anchor of that name in the same document; this maps the numbers to
    // the anchored nodes of the current document.
    let mut anchors = HashMap::new();

    for event in Parser::new_from_str(content) {
        let (event, span) = event.map_err(|err| {
            let at = err.marker();
            let hint = if err.info().contains("unknown anchor") {
                " (an alias needs an anchor earlier in the same document)"
            } else {
                ""
            };
            format!(
                "cannot parse as YAML near {}:{}: {}{hint}; fix the syntax or narrow the path scope",
                at.line(),
                at.col() + 1,
                err.info()
            )
        })?;
        let (start, end) = (byte(span.start.index()), byte(span.end.index()));
        let value = match event {
            Event::DocumentStart(_) => {
                tree.nodes.clear();
                tree.root = None;
                anchors.clear();
                continue;
            }
            Event::DocumentEnd => {
                // A document without content still has an empty plain scalar
                // root from the parser, so the root is always set here.
                documents.extend(tree.document());
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let closed = tree.close()?;
                let nodes = &tree.nodes;
                let last_end = match &nodes[closed].value {
                    Value::Sequence(items) => items.last().map(|&i| nodes[i].end),
                    Value::Mapping(pairs) => pairs.last().map(|&(_, v)| nodes[v].end),
                    _ => None,
                };
                let node = &mut tree.nodes[closed];
                node.end = last_end.unwrap_or(end).max(node.start);
                continue;
            }
            Event::Scalar(text, _, anchor, _) => {
                (Value::Scalar(text.into_owned(), Type::Plain), anchor)
            }
            Event::Alias(anchor) => {
                let Some(&target) = anchors.get(&anchor) else {
                    return Err(format!(
                        "the YAML alias near {}:{} names no anchor earlier in its document; \
                         anchors are local to their document, so define it there or narrow the \
                         path scope",
                        span.start.line(),
                        span.start.col() + 1
                    ));
                };
                (Value::Alias(target), 0)
            }
            Event::SequenceStart(anchor, _) => (Value::Sequence(Vec::new()), anchor),
            Event::MappingStart(anchor, _) => (Value::Mapping(Vec::new()), anchor),
            Event::StreamStart | Event::StreamEnd | Event::Nothing => continue,
        };
        let (value, anchor) = value;
        tree.push(value, start, end, span.start.line(), span.start.col() + 1)?;
        // Anchor ids start at 1; a container's anchor is set before its
        // content, so an alias inside it names it (a cycle).
        if anchor > 0 {
            anchors.insert(anchor, tree.nodes.len() - 1);
        }
    }
    Ok(documents)
}

/// Parses a JSON file into one bounded tree, without recursion. serde_json
/// validates the whole file first, so the scanner below only meets valid
/// RFC 8259 JSON: no comments, trailing commas, byte order mark, single
/// quotes, leading zeros, NaN or trailing content. Strings are decoded by
/// serde_json too, which rejects a lone surrogate escape.
fn parse_json(content: &str) -> Result<Vec<Document>> {
    if let Err(err) = serde_json::from_str::<serde::de::IgnoredAny>(content) {
        let (line, column) = char_column(content, err.line(), err.column());
        let message = err.to_string();
        let reason = message
            .rsplit_once(" at line ")
            .map_or(message.as_str(), |(reason, _)| reason);
        return Err(format!(
            "cannot parse as JSON near {line}:{column}: {reason}; fix the syntax or narrow the path scope"
        ));
    }

    let bytes = content.as_bytes();
    let mut tree = Tree::new("JSON");
    // One-based line and Unicode scalar column of `cursor`, advanced forward
    // only, so locating every node costs one pass over the file.
    let (mut cursor, mut line, mut column) = (0usize, 1usize, 1usize);
    let mut i = 0;
    let truncated = || "unbalanced JSON input".to_string();
    while i < bytes.len() {
        let start = i;
        let value = match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' | b',' | b':' => {
                i += 1;
                continue;
            }
            b'}' | b']' => {
                let closed = tree.close()?;
                tree.nodes[closed].end = i + 1;
                i += 1;
                continue;
            }
            b'{' => {
                i += 1;
                Value::Mapping(Vec::new())
            }
            b'[' => {
                i += 1;
                Value::Sequence(Vec::new())
            }
            b'"' => {
                i += 1;
                loop {
                    match bytes.get(i).ok_or_else(truncated)? {
                        b'"' => break,
                        b'\\' => i += 2,
                        _ => i += 1,
                    }
                }
                i += 1;
                let raw = content.get(start..i).ok_or_else(truncated)?;
                match serde_json::from_str::<String>(raw).map_err(|err| err.to_string()) {
                    Ok(text) => Value::Scalar(text, Type::String),
                    Err(err) => {
                        advance(bytes, &mut cursor, &mut line, &mut column, start);
                        let reason = err
                            .rsplit_once(" at line ")
                            .map_or(err.as_str(), |(reason, _)| reason)
                            .to_owned();
                        // The validation pass checks every other escape, so
                        // this is a \u escape of an unpaired UTF-16 surrogate.
                        return Err(format!(
                            "cannot decode the JSON string at {line}:{column}: {reason}, such as \
                             an unpaired surrogate \\ud800; fix the escape or narrow the path scope"
                        ));
                    }
                }
            }
            b't' => {
                i += 4;
                Value::Scalar("true".into(), Type::Boolean(true))
            }
            b'f' => {
                i += 5;
                Value::Scalar("false".into(), Type::Boolean(false))
            }
            b'n' => {
                i += 4;
                Value::Scalar("null".into(), Type::Null)
            }
            _ => {
                while i < bytes.len()
                    && matches!(bytes[i], b'-' | b'+' | b'.' | b'0'..=b'9' | b'e' | b'E')
                {
                    i += 1;
                }
                if i == start {
                    return Err(truncated());
                }
                Value::Scalar(content[start..i].to_owned(), Type::Number)
            }
        };
        advance(bytes, &mut cursor, &mut line, &mut column, start);
        tree.push(value, start, i, line, column)?;
    }
    if !tree.open.is_empty() {
        return Err(truncated());
    }
    Ok(tree.document().into_iter().collect())
}

/// Moves a line and column forward from `cursor` to the byte `to`.
fn advance(bytes: &[u8], cursor: &mut usize, line: &mut usize, column: &mut usize, to: usize) {
    for &byte in &bytes[*cursor..to] {
        if byte == b'\n' {
            *line += 1;
            *column = 1;
        } else if byte & 0xC0 != 0x80 {
            *column += 1;
        }
    }
    *cursor = to;
}

/// Converts serde_json's one-based line and byte column to a one-based line
/// and Unicode scalar column, as every other Rulecheck position uses.
fn char_column(content: &str, line: usize, column: usize) -> (usize, usize) {
    let line = line.max(1);
    let start = match line {
        1 => 0,
        _ => content
            .match_indices('\n')
            .nth(line - 2)
            .map_or(content.len(), |(at, _)| at + 1),
    };
    let mut end = (start + column.saturating_sub(1)).min(content.len());
    while !content.is_char_boundary(end) {
        end -= 1;
    }
    (line, content[start..end].chars().count() + 1)
}
