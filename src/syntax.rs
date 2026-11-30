//! The `syntax` rule kind: a data-only selector evaluated by a pinned
//! language parser. The selector names a node kind, an optional enclosing
//! node and field, and optional text filters that drop a node, so new rules need
//! no Rust changes. Node and field names are the grammar's own and are checked
//! against it when the policy loads. Matching is one pass over the tree, so
//! its cost grows with file size, not nesting depth.
use crate::operators::{Check, Hit};
use crate::policy::{Result, Span};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use tree_sitter::{Language, Node, Parser, Tree};

mod oxc;
mod ruff;

/// Parent entries precede their children. An edge may represent a parser field.
#[derive(Debug, Serialize)]
pub(super) struct ExperimentalNode {
    kind: &'static str,
    start: usize,
    end: usize,
    parent: Option<usize>,
    field: Option<&'static str>,
}

#[derive(Deserialize)]
struct WireNode {
    kind: String,
    start: usize,
    end: usize,
    parent: Option<usize>,
    field: Option<String>,
}

type AstSchema = (&'static [&'static str], &'static [&'static str]);

pub const PARSER_WORKER_COMMAND: &str = "__rulecheck_parser_worker";
const PARSER_INPUT_LIMIT: u64 = crate::policy::MAX_FILE as u64;
const PARSER_NODE_LIMIT: usize = 200_000;

/// Reuses this native executable as a process boundary for recursive parsers.
/// Some inputs can exhaust the parser stack; the parent reports an error
/// instead of losing every check in the run.
pub fn parser_worker(backend: &str, path: &str) -> Result<u8> {
    let parse = match backend {
        "oxc" => oxc::parse,
        "ruff" => ruff::parse,
        _ => return Err("invalid parser worker backend".into()),
    };
    let mut content = String::new();
    std::io::stdin()
        .lock()
        .take(PARSER_INPUT_LIMIT + 1)
        .read_to_string(&mut content)
        .map_err(|err| err.to_string())?;
    let path = path.to_owned();
    let parsed = if content.len() as u64 > PARSER_INPUT_LIMIT {
        Err("parser worker input exceeds the file size limit".into())
    } else {
        std::thread::Builder::new()
            .stack_size(512 * 1024 * 1024)
            .spawn(move || parse(&path, &content))
            .map_err(|err| format!("cannot start parser thread: {err}"))?
            .join()
            .map_err(|_| "parser thread panicked".to_owned())?
            .and_then(|nodes| {
                if nodes.len() > PARSER_NODE_LIMIT {
                    Err("parser worker exceeded the syntax node budget".into())
                } else {
                    Ok(nodes)
                }
            })
    };
    serde_json::to_writer(std::io::stdout().lock(), &parsed).map_err(|err| err.to_string())?;
    Ok(0)
}

fn parse_isolated(backend: Backend, path: &str, content: &str) -> Result<Vec<ExperimentalNode>> {
    let err = |error| {
        format!(
            "{} parser worker could not judge {path}: {error}",
            backend.name()
        )
    };
    let exe = std::env::current_exe().map_err(|e| err(e.to_string()))?;
    let mut worker = Command::new(exe)
        .args([PARSER_WORKER_COMMAND, backend.name(), path])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| err(e.to_string()))?;
    let fed = worker
        .stdin
        .take()
        .expect("parser worker stdin is piped")
        .write_all(content.as_bytes());
    let result = worker.wait_with_output().map_err(|e| err(e.to_string()))?;
    if !result.status.success() {
        return Err(err("terminated before returning a result".into()));
    }
    fed.map_err(|e| err(e.to_string()))?;
    let results: std::result::Result<Vec<WireNode>, String> =
        serde_json::from_slice(&result.stdout).map_err(|e| err(e.to_string()))?;
    let (kinds, fields) = backend.ast_schema().expect("worker backend has schema");
    let kinds: Vec<_> = kinds
        .iter()
        .copied()
        .chain(["__comment_context", "__string_context"])
        .collect();
    results?
        .into_iter()
        .enumerate()
        .map(|(index, n)| {
            let kind = kinds
                .iter()
                .copied()
                .find(|kind| *kind == n.kind)
                .ok_or_else(|| err("emitted an unsupported syntax kind".into()))?;
            let field = n
                .field
                .map(|field| {
                    fields
                        .iter()
                        .copied()
                        .find(|name| *name == field)
                        .ok_or_else(|| err("emitted an unsupported field".into()))
                })
                .transpose()?;
            if content.get(n.start..n.end).is_none()
                || n.parent.is_some_and(|parent| parent >= index)
            {
                return Err(err("emitted an invalid syntax node".into()));
            }
            Ok(ExperimentalNode {
                kind,
                start: n.start,
                end: n.end,
                parent: n.parent,
                field,
            })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Backend {
    #[default]
    TreeSitter,
    Gaijin,
    Oxc,
    Ruff,
}

impl Backend {
    fn ast_schema(self) -> Option<AstSchema> {
        match self {
            Self::Oxc => Some((oxc::KINDS, oxc::FIELDS)),
            Self::Ruff => Some((ruff::KINDS, ruff::FIELDS)),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::TreeSitter => "tree-sitter",
            Self::Gaijin => "gaijin",
            Self::Oxc => "oxc",
            Self::Ruff => "ruff",
        }
    }
}

const MAX_NAMES: usize = 16;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selector {
    language: LanguageName,
    #[serde(default, deserialize_with = "crate::policy::present")]
    backend: Option<Backend>,
    node: String,
    #[serde(default, deserialize_with = "crate::policy::present")]
    inside: Option<Inside>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    ignore: Option<Vec<TextFilter>>,
    /// `"all"` opts the rule in to counting: `--all-matches`, baselines and
    /// `expectAll` see every selected node. Without it a syntax rule keeps the
    /// v1 behaviour of one finding per file and cannot be counted.
    #[serde(default, deserialize_with = "crate::policy::present")]
    matches: Option<Counting>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    condition: Option<NodeCondition>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    reference: Option<Reference>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Counting {
    All,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum LanguageName {
    Typescript,
    Rust,
    Go,
    Python,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inside {
    kinds: Vec<String>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    field: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum TextFilter {
    Literal { value: String },
    Regex { value: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NodeCondition {
    when: DescendantTest,
    require: DescendantTest,
    stop_at: Vec<String>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    capture_field: Option<String>,
    #[serde(default, deserialize_with = "crate::policy::present")]
    message: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DescendantTest {
    node: String,
    field: String,
    equals: String,
}

struct CompiledCondition {
    when: DescendantTest,
    require: DescendantTest,
    stop_at: Vec<String>,
    capture_field: Option<String>,
    check: Check,
}

impl DescendantTest {
    fn matches(&self, node: Node, text: &str, language: LanguageName) -> bool {
        node.is_named()
            && kind_matches(language, node, &self.node)
            && node
                .child_by_field_name(field_name(language, node, &self.field))
                .is_some_and(|child| text[child.byte_range()] == self.equals)
    }
}

const MAX_CONDITION_VISITS: usize = 1_000_000;

impl CompiledCondition {
    fn judge(
        &self,
        scope: Node,
        text: &str,
        visits: &mut usize,
        language: LanguageName,
    ) -> Result<Option<Hit>> {
        let mut cursor = scope.walk();
        let (mut when, mut required) = (false, false);
        if cursor.goto_first_child() {
            loop {
                let current = cursor.node();
                *visits += 1;
                if *visits > MAX_CONDITION_VISITS {
                    return Err("syntax condition exceeded its per-file node visit budget".into());
                }
                if !self
                    .stop_at
                    .iter()
                    .any(|kind| kind_matches(language, current, kind))
                {
                    when |= self.when.matches(current, text, language);
                    required |= self.require.matches(current, text, language);
                    if required {
                        return Ok(None);
                    }
                    if cursor.goto_first_child() {
                        continue;
                    }
                }
                while !cursor.goto_next_sibling() {
                    if !cursor.goto_parent() || cursor.node() == scope {
                        break;
                    }
                }
                if cursor.node() == scope {
                    break;
                }
            }
        }
        if !when {
            return Ok(None);
        }
        let capture = self
            .capture_field
            .as_ref()
            .and_then(|name| scope.child_by_field_name(field_name(language, scope, name)))
            .map(|child| &text[child.byte_range()]);
        self.check.judge(span(scope), |_| capture, || Ok(required))
    }
}

fn ast_children(nodes: &[ExperimentalNode]) -> Vec<Vec<usize>> {
    let mut children = vec![Vec::new(); nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            children[parent].push(index);
        }
    }
    children
}

impl CompiledCondition {
    fn judge_ast(
        &self,
        scope: usize,
        nodes: &[ExperimentalNode],
        children: &[Vec<usize>],
        text: &str,
        visits: &mut usize,
    ) -> Result<Option<Hit>> {
        let field = |index: usize, name: &str| {
            children[index]
                .iter()
                .map(|&i| &nodes[i])
                .find(|node| node.field == Some(name))
                .map(|node| &text[node.start..node.end])
        };
        let check = |index: usize, test: &DescendantTest| {
            nodes[index].kind == test.node
                && field(index, &test.field) == Some(test.equals.as_str())
        };
        let mut pending: Vec<_> = children[scope].iter().rev().copied().collect();
        let mut when = false;
        while let Some(index) = pending.pop() {
            *visits += 1;
            if *visits > MAX_CONDITION_VISITS {
                return Err("syntax condition exceeded its per-file node visit budget".into());
            }
            if self.stop_at.iter().any(|kind| kind == nodes[index].kind) {
                continue;
            }
            if check(index, &self.require) {
                return Ok(None);
            }
            when |= check(index, &self.when);
            pending.extend(children[index].iter().rev().copied());
        }
        if !when {
            return Ok(None);
        }
        let n = &nodes[scope];
        let capture = self
            .capture_field
            .as_deref()
            .and_then(|name| field(scope, name));
        self.check.judge(
            Span {
                start: n.start,
                end: n.end,
            },
            |_| capture,
            || Ok(false),
        )
    }
}

pub struct SyntaxMatcher {
    language: LanguageName,
    backend: Backend,
    node: String,
    inside: Option<(Vec<String>, Option<String>)>,
    ignore: Vec<Filter>,
    dialect_note: Option<String>,
    counted: bool,
    condition: Option<Box<CompiledCondition>>,
    reference: Option<Box<CompiledReference>>,
}

enum Filter {
    Literal(String),
    Regex(Regex),
}

type Dialect = (&'static str, Language, &'static [&'static str]);

/// The grammars a language name covers, with the file extensions each parses.
fn dialects(language: LanguageName) -> Vec<Dialect> {
    match language {
        LanguageName::Rust => vec![("Rust", tree_sitter_rust::LANGUAGE.into(), &[".rs"])],
        LanguageName::Go => vec![("Go", crate::go_gaijin::language(), &[".go"])],
        LanguageName::Typescript | LanguageName::Python => vec![],
    }
}

impl LanguageName {
    fn describe(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Typescript => ("typescript", "TypeScript", ".ts, .mts, .cts and .tsx"),
            Self::Rust => ("rust", "Rust", ".rs"),
            Self::Go => ("go", "Go", ".go"),
            Self::Python => ("python", "Python", ".py and .pyi"),
        }
    }

    fn backend(self) -> Backend {
        match self {
            Self::Typescript => Backend::Oxc,
            Self::Python => Backend::Ruff,
            Self::Go => Backend::Gaijin,
            Self::Rust => Backend::TreeSitter,
        }
    }

    fn accepts_path(self, path: &str) -> bool {
        let extensions: &[_] = match self {
            Self::Typescript => &[".ts", ".mts", ".cts", ".tsx"],
            Self::Rust => &[".rs"],
            Self::Go => &[".go"],
            Self::Python => &[".py", ".pyi"],
        };
        extensions.iter().any(|ext| path.ends_with(ext))
    }
}

fn known_kind(language: &Language, name: &str) -> bool {
    language.id_for_node_kind(name, true) != 0
}

fn kind_matches(language: LanguageName, node: Node<'_>, name: &str) -> bool {
    if matches!(language, LanguageName::Go) {
        crate::go_compat::kind_matches(node, name)
    } else {
        node.kind() == name
    }
}

fn field_name<'a>(language: LanguageName, node: Node<'_>, name: &'a str) -> &'a str {
    if matches!(language, LanguageName::Go) {
        crate::go_compat::field_name(node, name)
    } else {
        name
    }
}

fn validation_kind(language: LanguageName, name: &str) -> &str {
    if matches!(language, LanguageName::Go) {
        crate::go_compat::validation_kind(name)
    } else {
        name
    }
}

fn known_field(language: LanguageName, grammar: &Language, name: &str) -> bool {
    grammar.field_id_for_name(name).is_some()
        || (matches!(language, LanguageName::Go)
            && grammar
                .field_id_for_name(crate::go_compat::validation_field(name))
                .is_some())
}

impl Selector {
    pub fn compile(self) -> Result<SyntaxMatcher> {
        let backend = self.language.backend();
        let explicit = self.backend.is_some();
        let (language, family, _) = self.language.describe();
        if let Some(requested) = self.backend
            && requested != backend
        {
            return Err(format!(
                "selector backend {} does not support {language}; use {}",
                requested.name(),
                backend.name()
            ));
        }
        let grammars = dialects(self.language);
        let ast_schema = backend.ast_schema();
        let check_kind = |label: &str, name: &str| {
            if let Some((kinds, _)) = ast_schema {
                return if !name.starts_with("__") && kinds.contains(&name) {
                    Ok(())
                } else if explicit {
                    Err(format!(
                        "selector {label} {name:?} is not supported by backend {}",
                        backend.name()
                    ))
                } else {
                    Err(format!(
                        "selector {label} {name:?} is not a named node kind in every {family} grammar; migrate to {}",
                        backend.name()
                    ))
                };
            }
            if matches!(self.language, LanguageName::Go) && name == "type_arguments" {
                return Err("Go type_arguments selectors require migration: generic calls are represented as index expressions by Gaijin".into());
            }
            if grammars
                .iter()
                .all(|(_, grammar, _)| known_kind(grammar, validation_kind(self.language, name)))
            {
                Ok(())
            } else if explicit {
                Err(format!(
                    "selector {label} {name:?} is not supported by backend {}",
                    backend.name()
                ))
            } else {
                Err(format!(
                    "selector {label} {name:?} is not a named node kind in every {family} grammar"
                ))
            }
        };
        check_kind("node", &self.node)?;

        let inside = match self.inside {
            None => None,
            Some(Inside { kinds, field }) => {
                if !(1..=MAX_NAMES).contains(&kinds.len()) {
                    return Err("provide 1 to 16 selector inside.kinds".into());
                }
                for kind in &kinds {
                    check_kind("inside kind", kind)?;
                }
                if let Some(field) = &field
                    && !ast_schema.map_or_else(
                        || {
                            grammars
                                .iter()
                                .all(|(_, language, _)| known_field(self.language, language, field))
                        },
                        |(_, fields)| fields.contains(&field.as_str()),
                    )
                {
                    if explicit {
                        return Err(format!(
                            "selector inside.field {field:?} is not supported by backend {}",
                            backend.name()
                        ));
                    }
                    return Err(format!(
                        "selector inside.field {field:?} is not a field in every {family} grammar"
                    ));
                }
                Some((kinds, field))
            }
        };

        let reference = self.reference.map(|r| -> Result<_> {
            let Reference::RelativeImport { forbid, message } = r;
            if !matches!(self.language, LanguageName::Typescript) || self.node != "string" || self.condition.is_some() {
                return Err("selector reference requires TypeScript node string and cannot be combined with condition".into());
            }
            Ok(Box::new(CompiledReference {
                target: crate::policy::globs("reference.forbid", &[forbid])?,
                check: Check::new(message.as_deref(), &["specifier", "target"])?
            }))
        }).transpose()?;
        let condition = if let Some(mut condition) = self.condition {
            let check_field = |name: &str| {
                if ast_schema.map_or_else(
                    || {
                        grammars
                            .iter()
                            .all(|(_, grammar, _)| grammar.field_id_for_name(name).is_some())
                    },
                    |(_, fields)| fields.contains(&name),
                ) {
                    Ok(())
                } else {
                    Err(format!(
                        "selector condition field {name:?} is not a field in every {family} grammar"
                    ))
                }
            };
            for test in [&condition.when, &condition.require] {
                check_kind("condition kind", &test.node)?;
                check_field(&test.field)?;
                if test.equals.is_empty() || test.equals.len() > 4096 {
                    return Err("selector condition equals must be 1 to 4096 bytes".into());
                }
            }
            if condition.stop_at.len() >= MAX_NAMES {
                return Err("provide at most 15 extra selector condition stopAt kinds".into());
            }
            for kind in &condition.stop_at {
                check_kind("condition stopAt kind", kind)?;
            }
            if !condition.stop_at.contains(&self.node) {
                condition.stop_at.push(self.node.clone());
            }
            if let Some(field) = &condition.capture_field {
                check_field(field)?;
            }
            let names: &[&str] = if condition.capture_field.is_some() {
                &["node"]
            } else {
                &[]
            };
            Some(Box::new(CompiledCondition {
                when: condition.when,
                require: condition.require,
                stop_at: condition.stop_at,
                capture_field: condition.capture_field,
                check: Check::new(condition.message.as_deref(), names)?,
            }))
        } else {
            None
        };
        let mut dialect_note = None;
        let ignore = match self.ignore {
            None => Vec::new(),
            Some(filters) if (1..=MAX_NAMES).contains(&filters.len()) => filters
                .into_iter()
                .map(|filter| {
                    let (filter, note) = filter.compile()?;
                    dialect_note = dialect_note.take().or(note);
                    Ok(filter)
                })
                .collect::<Result<_>>()?,
            Some(_) => return Err("provide 1 to 16 selector ignore filters or omit ignore".into()),
        };

        Ok(SyntaxMatcher {
            language: self.language,
            backend,
            node: self.node,
            inside,
            ignore,
            dialect_note,
            counted: matches!(self.matches, Some(Counting::All)),
            condition,
            reference,
        })
    }
}

impl TextFilter {
    fn compile(self) -> Result<(Filter, Option<String>)> {
        let value = match &self {
            Self::Literal { value } | Self::Regex { value } => value,
        };
        if value.is_empty() || value.len() > 4096 {
            return Err("use a selector ignore value of 1 to 4096 bytes".into());
        }
        match self {
            Self::Literal { value } => Ok((Filter::Literal(value), None)),
            Self::Regex { value } => crate::dialect::compile(&value)
                .map(|compiled| (Filter::Regex(compiled.regex), compiled.note))
                .map_err(|err| format!("invalid selector ignore regex: {err}")),
        }
    }
}

impl Filter {
    fn matches(&self, text: &str) -> bool {
        match self {
            Self::Literal(value) => text.contains(value.as_str()),
            Self::Regex(regex) => regex.is_match(text),
        }
    }
}

impl SyntaxMatcher {
    /// How JavaScript would read the first ignore regex that it reads differently.
    pub fn dialect_note(&self) -> Option<&str> {
        self.dialect_note.as_deref()
    }

    /// Whether the rule opted in to counting with `matches: "all"`.
    pub fn counted(&self) -> bool {
        self.counted
    }

    /// The byte range of the first selected node in document order. A file the
    /// grammar cannot parse without errors cannot be judged.
    ///
    /// `trees` holds the file's parse trees by grammar, so every syntax rule
    /// that applies to one file shares a single parse. Pass a fresh cache for
    /// each file.
    pub fn find(&self, path: &str, content: &str, trees: &mut Trees) -> Result<Option<Hit>> {
        Ok(self.find_all(path, content, trees, 1)?.into_iter().next())
    }

    /// Up to `limit` selected nodes, in document order: ascending start byte,
    /// an enclosing node before the nodes inside it. The walk visits each node
    /// once, so a node enclosed by several `inside` ancestors is still one
    /// match. Distinct nodes with the same byte range, such as a node and a
    /// same-kind child that spans all of it, are one match too: a finding is
    /// its rule, path and byte range, so two would be indistinguishable.
    /// Nested nodes with different ranges are separate matches.
    pub fn find_all(
        &self,
        path: &str,
        content: &str,
        trees: &mut Trees,
        limit: usize,
    ) -> Result<Vec<Hit>> {
        if !self.language.accepts_path(path) {
            let (language, _, extensions) = self.language.describe();
            return Err(format!(
                "syntax rules for {language} apply to {extensions} files; narrow the path scope"
            ));
        }
        if self.backend.ast_schema().is_some() {
            return self.find_ast(path, content, trees, limit);
        }
        let (name, language, _) = dialects(self.language).pop().expect("tree-sitter dialect");
        let tree = trees.parse(name, &language, content)?;
        let root = tree.root_node();
        let mut found: Vec<Hit> = Vec::new();
        let mut visits = 0;
        if limit == 0 {
            return Ok(found);
        }

        // One pass in document order. Each frame on `path` records whether
        // its node lies inside a selected ancestor field, so a node's
        // ancestors are never walked again and deep trees stay linear.
        let mut cursor = root.walk();
        let mut path = vec![self.frame(root, self.inside.is_none())];
        loop {
            let node = cursor.node();
            let frame = path.last().expect("the path holds the current node");
            if frame.enclosed
                && node.is_named()
                && kind_matches(self.language, node, &self.node)
                && self.kept(node, content)
            {
                let span = span(node);
                // Preorder visits a same-range node right after its ancestor
                // or after other same-range nodes, so the last one suffices.
                let hit = if let Some(condition) = &self.condition {
                    condition.judge(node, content, &mut visits, self.language)?
                } else {
                    Some(span.into())
                };
                if let Some(hit) = hit
                    && found.last().is_none_or(|prior| prior.span != hit.span)
                {
                    found.push(hit);
                    if found.len() >= limit {
                        return Ok(found);
                    }
                }
            }
            if cursor.goto_first_child() {
                let child = self.child_frame(&path, cursor.node());
                path.push(child);
                continue;
            }
            loop {
                if cursor.goto_next_sibling() {
                    path.pop();
                    let sibling = self.child_frame(&path, cursor.node());
                    path.push(sibling);
                    break;
                }
                if !cursor.goto_parent() {
                    return Ok(found);
                }
                path.pop();
            }
        }
    }

    fn find_ast(
        &self,
        path: &str,
        content: &str,
        trees: &mut Trees,
        limit: usize,
    ) -> Result<Vec<Hit>> {
        let nodes = trees.experimental(self.backend, path, content)?;
        let children = self.condition.as_ref().map(|_| ast_children(nodes));
        let mut enclosed = Vec::with_capacity(nodes.len());
        let mut hits = Vec::new();
        let mut visits = 0;
        for (index, node) in nodes.iter().enumerate() {
            let inside = match &self.inside {
                None => true,
                Some((kinds, field)) => node.parent.is_some_and(|parent| {
                    enclosed[parent]
                        || (kinds.iter().any(|kind| kind == nodes[parent].kind)
                            && field
                                .as_deref()
                                .is_none_or(|field| node.field == Some(field)))
                }),
            };
            enclosed.push(inside);
            if inside
                && node.kind == self.node
                && !self
                    .ignore
                    .iter()
                    .any(|filter| filter.matches(&content[node.start..node.end]))
            {
                let span = Span {
                    start: node.start,
                    end: node.end,
                };
                let hit = if let Some(reference) = &self.reference {
                    if node.field == Some("source")
                        && node.parent.is_some_and(|i| {
                            matches!(
                                nodes[i].kind,
                                "import_statement"
                                    | "export_statement"
                                    | "import_require_clause"
                                    | "import_expression"
                                    | "import_type"
                            )
                        })
                    {
                        reference.judge_specifier(span, content, path)?
                    } else {
                        None
                    }
                } else if let (Some(condition), Some(children)) = (&self.condition, &children) {
                    condition.judge_ast(index, nodes, children, content, &mut visits)?
                } else {
                    Some(span.into())
                };
                if let Some(hit) = hit {
                    hits.push(hit);
                }
            }
        }
        hits.sort_by_key(|hit| (hit.span.start, std::cmp::Reverse(hit.span.end)));
        hits.dedup_by_key(|hit| hit.span);
        hits.truncate(limit);
        Ok(hits)
    }

    /// The frame of a node whose own enclosure is already known. A node of an
    /// `inside` kind encloses all its children, or with a field only the
    /// children in that field.
    fn frame(&self, node: Node, enclosed: bool) -> Frame {
        let children = match &self.inside {
            Some((kinds, field))
                if !enclosed
                    && kinds
                        .iter()
                        .any(|kind| kind_matches(self.language, node, kind)) =>
            {
                match field {
                    None => Children::All,
                    Some(field) => Children::Field(
                        node.children_by_field_name(
                            field_name(self.language, node, field),
                            &mut node.walk(),
                        )
                        .map(|child| child.id())
                        .collect(),
                    ),
                }
            }
            _ => Children::None,
        };
        Frame { enclosed, children }
    }

    fn child_frame(&self, path: &[Frame], child: Node) -> Frame {
        let parent = path.last().expect("a child has a parent frame");
        let enclosed = parent.enclosed
            || match &parent.children {
                Children::None => false,
                Children::All => true,
                Children::Field(ids) => ids.contains(&child.id()),
            };
        self.frame(child, enclosed)
    }

    fn kept(&self, node: Node, content: &str) -> bool {
        let text = &content[node.byte_range()];
        !self.ignore.iter().any(|filter| filter.matches(text))
    }
}

/// The parse trees of one file, by grammar name. A tree with errors is kept as
/// its error, so later rules report the same position without parsing again.
#[derive(Default)]
pub struct Trees {
    trees: Vec<(&'static str, std::result::Result<Tree, String>)>,
    asts: Vec<(Backend, Result<Vec<ExperimentalNode>>)>,
}

impl Trees {
    fn parse(&mut self, name: &'static str, language: &Language, content: &str) -> Result<&Tree> {
        let index = match self.trees.iter().position(|(cached, _)| *cached == name) {
            Some(index) => index,
            None => {
                self.trees.push((name, parse(name, language, content)));
                self.trees.len() - 1
            }
        };
        self.trees[index].1.as_ref().map_err(Clone::clone)
    }

    fn experimental(
        &mut self,
        backend: Backend,
        path: &str,
        content: &str,
    ) -> Result<&[ExperimentalNode]> {
        let index = match self.asts.iter().position(|(cached, _)| *cached == backend) {
            Some(index) => index,
            None => {
                let parsed = parse_isolated(backend, path, content);
                self.asts.push((backend, parsed));
                self.asts.len() - 1
            }
        };
        self.asts[index].1.as_deref().map_err(Clone::clone)
    }
}

fn parse(name: &str, language: &Language, content: &str) -> Result<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(language)
        .map_err(|err| format!("cannot load the {name} grammar: {err}"))?;
    let tree = parser
        .parse(content, None)
        .ok_or_else(|| format!("{name} parser returned no tree"))?;
    let root = tree.root_node();
    if root.has_error() {
        let at = first_error(root).unwrap_or(root).start_position();
        return Err(format!(
            "cannot parse as {name} near {}:{}; fix the syntax or narrow the path scope",
            at.row + 1,
            at.column + 1
        ));
    }
    Ok(tree)
}

struct Frame {
    /// The node lies within an `inside` ancestor (always, without `inside`).
    enclosed: bool,
    /// Which of the node's children an `inside` match encloses.
    children: Children,
}

enum Children {
    None,
    All,
    Field(HashSet<usize>),
}

/// The first error or missing node in document order, found without
/// recursion so a deeply nested file cannot exhaust the stack.
fn first_error(root: Node) -> Option<Node> {
    let mut node = root;
    'descend: loop {
        if node.is_error() || node.is_missing() {
            return Some(node);
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.has_error() {
                node = child;
                continue 'descend;
            }
        }
        return None;
    }
}

/// `ignoreInside` on a text rule: skip a match that lies wholly inside a
/// parsed context, such as a comment or string literal. Each match is judged
/// on its own, so an ignored occurrence never hides a later one, and the file
/// is parsed only once a candidate needs classifying.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IgnoreInside {
    language: ContextLanguage,
    contexts: Vec<ContextName>,
}

/// Languages whose contexts `ignoreInside` can classify.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum ContextLanguage {
    Typescript,
    /// Bash scripts. Only constructs whose reading by the pinned grammar is
    /// known to agree with bash are classified; see `bash_ranges`.
    Bash,
    /// Go source; see `go_ranges`.
    Go,
    /// Python source; see `python_ranges` and `python_source`.
    Python,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum ContextName {
    /// TypeScript `//` and `/* */` comments; shell and Python `#` comments;
    /// Go `//` and `/* */` comments other than directives such as `//go:`.
    Comment,
    /// Quoted strings, and the literal parts of template strings. A `${...}`
    /// substitution is code, not string. In shell, `'...'`, `$'...'` and the
    /// literal parts of `"..."`; expansions and `$(...)` inside are code. In
    /// Go, interpreted, raw and rune literals, struct tags included. In
    /// Python, every string literal, docstrings included, but only the
    /// literal parts of an f-string or t-string: `{...}` is code.
    String,
}

pub struct ContextFilter {
    language: ContextLanguage,
    comments: bool,
    strings: bool,
}

impl IgnoreInside {
    pub fn compile(self) -> Result<ContextFilter> {
        if !(1..=2).contains(&self.contexts.len()) {
            return Err("provide 1 or 2 ignoreInside contexts: \"comment\", \"string\"".into());
        }
        if self.contexts.len() == 2 && self.contexts[0] == self.contexts[1] {
            return Err("ignoreInside lists a context twice".into());
        }
        Ok(ContextFilter {
            language: self.language,
            comments: self.contexts.contains(&ContextName::Comment),
            strings: self.contexts.contains(&ContextName::String),
        })
    }
}

impl ContextLanguage {
    fn describe(self) -> (&'static str, &'static str) {
        match self {
            Self::Typescript => ("typescript", LanguageName::Typescript.describe().2),
            Self::Bash => ("bash", ".sh and .bash"),
            Self::Go => ("go", LanguageName::Go.describe().2),
            Self::Python => ("python", LanguageName::Python.describe().2),
        }
    }
}

impl ContextFilter {
    /// The disjoint byte ranges of the file's ignored contexts, sorted by
    /// start. A file outside the grammar's extensions, or one that does not
    /// parse without errors, cannot be classified, so the match cannot be
    /// judged: that is an error, never a silent skip or a silent finding.
    pub fn ranges(&self, path: &str, content: &str, trees: &mut Trees) -> Result<Vec<Span>> {
        let unclassified = |err: String| format!("ignoreInside cannot classify the match: {err}");
        let wrong_extension = || {
            let (language, extensions) = self.language.describe();
            format!(
                "ignoreInside for {language} classifies {extensions} files only; narrow the path scope"
            )
        };
        let mut ranges = match self.language {
            ContextLanguage::Bash => {
                if !path.ends_with(".sh") && !path.ends_with(".bash") {
                    return Err(wrong_extension());
                }
                bash_blanks(content).map_err(unclassified)?;
                let tree = trees
                    .parse("Bash", &tree_sitter_bash::LANGUAGE.into(), content)
                    .map_err(unclassified)?;
                self.bash_ranges(tree, content).map_err(unclassified)?
            }
            ContextLanguage::Go => {
                if !LanguageName::Go.accepts_path(path) {
                    return Err(wrong_extension());
                }
                let tree = trees
                    .parse("Go", &crate::go_gaijin::language(), content)
                    .map_err(unclassified)?;
                self.go_ranges(tree, content).map_err(unclassified)?
            }
            ContextLanguage::Typescript | ContextLanguage::Python => {
                let language = match self.language {
                    ContextLanguage::Typescript => LanguageName::Typescript,
                    _ => LanguageName::Python,
                };
                if !language.accepts_path(path) {
                    return Err(wrong_extension());
                }
                if matches!(language, LanguageName::Python) {
                    python_source(content).map_err(unclassified)?;
                }
                trees
                    .experimental(language.backend(), path, content)
                    .map_err(unclassified)?
                    .iter()
                    .filter(|node| {
                        (self.comments && node.kind == "__comment_context")
                            || (self.strings && node.kind == "__string_context")
                    })
                    .map(|node| Span {
                        start: node.start,
                        end: node.end,
                    })
                    .collect()
            }
        };
        ranges.sort();
        Ok(ranges)
    }

    /// The contexts of a Bash file. tree-sitter-bash is close to bash but not
    /// identical, and where they disagree the grammar can read code as a
    /// comment or string. Each construct where a disagreement was found is
    /// checked, and a file that has one cannot be classified:
    ///
    /// - a heredoc whose closing line bash would not accept (` EOF`, `EOF `,
    ///   a delimiter with `;` or other characters), which the grammar ends
    ///   early and reads the rest of the body as code;
    /// - a `#` that does not start a word for bash, such as one right after
    ///   a `\`-newline continuation, which the grammar reads as a comment;
    /// - a backquoted `` `...` `` substitution, which the grammar parses into
    ///   the same `command_substitution` node as `$(...)` although bash
    ///   re-reads its text with different quoting and escaping rules.
    ///
    /// Heredoc bodies are data, never contexts, so matches in them count.
    fn bash_ranges(&self, tree: &Tree, content: &str) -> Result<Vec<Span>> {
        let mut ranges = Vec::new();
        let mut last_comment_end = None;
        let mut cursor = tree.root_node().walk();
        'walk: loop {
            let node = cursor.node();
            let mut descend = true;
            if node.is_named() {
                match node.kind() {
                    "comment" => {
                        comment_starts_word(node, content, last_comment_end)?;
                        last_comment_end = Some(node.end_byte());
                        if self.comments {
                            ranges.push(span(node));
                        }
                        descend = false;
                    }
                    "raw_string" | "ansi_c_string" => {
                        if self.strings {
                            ranges.push(span(node));
                        }
                        descend = false;
                    }
                    "string" | "translated_string" if self.strings => {
                        carve(node, &mut ranges, |child| {
                            child.is_named() && child.kind() != "string_content"
                        });
                    }
                    "command_substitution" if content[node.byte_range()].starts_with('`') => {
                        return Err(format!(
                            "bash re-reads a backquoted `...` substitution with its own quoting rules near {}; write $(...) or narrow the path scope",
                            position(node)
                        ));
                    }
                    "heredoc_redirect" => heredoc_delimited(node, content)?,
                    _ => {}
                }
            }
            if descend && cursor.goto_first_child() {
                continue;
            }
            loop {
                if cursor.goto_next_sibling() {
                    continue 'walk;
                }
                if !cursor.goto_parent() {
                    break 'walk;
                }
            }
        }
        Ok(ranges)
    }

    /// The contexts of a Go file. Comments are `//` and `/* */` comments,
    /// except directives, which instruct the toolchain and so are never
    /// skipped: see `go_directive`. Strings are interpreted `"..."`, raw
    /// `` `...` `` and rune `'x'` literals; a struct tag is a raw or
    /// interpreted literal, so it is a string. Go has no interpolation.
    ///
    /// The comment right before `import "C"` is a cgo preamble, which cgo
    /// compiles as C. Reading C is out of scope, so a file that imports "C"
    /// cannot be classified when comments are ignored.
    fn go_ranges(&self, tree: &Tree, content: &str) -> Result<Vec<Span>> {
        let mut ranges = Vec::new();
        let mut cursor = tree.root_node().walk();
        'walk: loop {
            let node = cursor.node();
            let mut descend = true;
            if node.is_named() {
                match node.kind() {
                    "comment" => {
                        if self.comments && !go_directive(&content[node.byte_range()]) {
                            ranges.push(span(node));
                        }
                        descend = false;
                    }
                    "interpreted_string_literal" | "raw_string_literal" | "rune_literal" => {
                        if self.strings {
                            ranges.push(span(node));
                        }
                        descend = false;
                    }
                    "import_spec" if self.comments => {
                        let path = node
                            .child_by_field_name("path")
                            .map(|path| &content[path.byte_range()]);
                        if matches!(path, Some("\"C\"" | "`C`")) {
                            return Err(format!(
                                "Go file imports \"C\" near {}, and cgo compiles the comment before it as C; narrow the path scope",
                                position(node)
                            ));
                        }
                    }
                    _ => {}
                }
            }
            if descend && cursor.goto_first_child() {
                continue;
            }
            loop {
                if cursor.goto_next_sibling() {
                    continue 'walk;
                }
                if !cursor.goto_parent() {
                    break 'walk;
                }
            }
        }
        Ok(ranges)
    }
}

/// Whether a Go comment is a directive: a build constraint (`//go:build`,
/// `// +build`), a line directive (`//line `, `/*line `), a cgo or gccgo
/// directive (`//export `, `//extern `), or any `//name:arg` comment with
/// no space after `//`, as go/ast defines it (`//go:generate`,
/// `//go:linkname`, `//go:embed`, `//nolint:...`).
fn go_directive(comment: &str) -> bool {
    if comment.starts_with("/*line ") || comment.starts_with("// +build") {
        return true;
    }
    let Some(text) = comment.strip_prefix("//") else {
        return false;
    };
    if ["line ", "extern ", "export "]
        .iter()
        .any(|prefix| text.starts_with(prefix))
    {
        return true;
    }
    let bytes = text.as_bytes();
    let lower = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    match text.find(':') {
        Some(colon) if colon > 0 && colon + 1 < bytes.len() => {
            bytes[..colon].iter().all(lower) && lower(&bytes[colon + 1])
        }
        _ => false,
    }
}

/// Python source the pinned grammar reads differently from Python cannot be
/// classified:
///
/// - a carriage return not followed by a newline, which Python reads as a
///   line end but the grammar keeps inside a `#` comment, so `# x\rrun()`
///   runs `run()`;
/// - a PEP 263 coding declaration for an encoding other than UTF-8, which
///   makes Python decode the bytes differently (UTF-7 turns `+AAo-` into a
///   newline, so text in a comment can become code).
fn python_source(content: &str) -> Result<()> {
    let bytes = content.as_bytes();
    if let Some(at) =
        (0..bytes.len()).find(|&at| bytes[at] == b'\r' && bytes.get(at + 1) != Some(&b'\n'))
    {
        let (line, column) = line_column(content, at);
        return Err(format!(
            "Python reads a carriage return without a newline as a line end near {line}:{column}; convert the file to LF or CRLF line ends or narrow the path scope"
        ));
    }
    for (index, line) in content.split('\n').take(2).enumerate() {
        if let Some(encoding) = coding(line) {
            let name = encoding.to_ascii_lowercase().replace('_', "-");
            if !(name == "utf-8" || name == "utf8" || name.starts_with("utf-8-")) {
                return Err(format!(
                    "Python decodes this file as {encoding}, declared near {}:1, not as UTF-8; remove the coding declaration or narrow the path scope",
                    index + 1
                ));
            }
        }
    }
    Ok(())
}

/// The encoding a PEP 263 coding line declares:
/// `^[ \t\f]*#.*?coding[:=][ \t]*([-\w.]+)`.
fn coding(line: &str) -> Option<&str> {
    let comment = line
        .trim_start_matches([' ', '\t', '\u{c}'])
        .strip_prefix('#')?;
    let at = comment
        .match_indices("coding")
        .map(|(at, _)| at + "coding".len())
        .find(|&at| matches!(comment.as_bytes().get(at), Some(b':' | b'=')))?;
    let rest = comment[at + 1..].trim_start_matches([' ', '\t']);
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

fn line_column(content: &str, at: usize) -> (usize, usize) {
    let line = content[..at].bytes().filter(|byte| *byte == b'\n').count() + 1;
    let column = at - content[..at].rfind('\n').map_or(0, |newline| newline + 1) + 1;
    (line, column)
}

fn span(node: Node) -> Span {
    Span {
        start: node.start_byte(),
        end: node.end_byte(),
    }
}

fn position(node: Node) -> String {
    let at = node.start_position();
    format!("{}:{}", at.row + 1, at.column + 1)
}

/// Push the parts of `node` between the children that `code` selects. The
/// walk still descends into those children, which may hold more contexts.
fn carve(node: Node, ranges: &mut Vec<Span>, code: impl Fn(&Node) -> bool) {
    let mut start = node.start_byte();
    for child in node.children(&mut node.walk()) {
        if code(&child) {
            ranges.push(Span {
                start,
                end: child.start_byte(),
            });
            start = child.end_byte();
        }
    }
    ranges.push(Span {
        start,
        end: node.end_byte(),
    });
}

/// The grammar reads a carriage return, vertical tab or form feed as a blank,
/// but bash reads it as part of a word: `true\r# x; rm y` runs `rm y` while
/// the grammar sees a comment. A file with one cannot be classified.
fn bash_blanks(content: &str) -> Result<()> {
    match content.find(['\r', '\u{b}', '\u{c}']) {
        None => Ok(()),
        Some(at) => {
            let (line, column) = line_column(content, at);
            Err(format!(
                "bash reads a carriage return, vertical tab or form feed as part of a word near {line}:{column}; remove it or narrow the path scope"
            ))
        }
    }
}

/// Bash starts a comment only at a `#` that begins a word: at the start of
/// the file or after a blank, newline or one of `;&|()`. A blank escaped
/// with `\`, or a newline removed as a `\`-newline continuation, does not
/// end the word before it. A `\` at the end of a comment is part of the
/// comment, so the newline after it still ends a word.
fn comment_starts_word(node: Node, content: &str, last_comment_end: Option<usize>) -> Result<()> {
    let start = node.start_byte();
    let bytes = content.as_bytes();
    let starts = match start.checked_sub(1).map(|at| bytes[at]) {
        None => true,
        Some(b';' | b'&' | b'|' | b'(' | b')') => true,
        Some(b' ' | b'\t' | b'\n') => {
            start < 2 || bytes[start - 2] != b'\\' || last_comment_end == Some(start - 1)
        }
        Some(_) => false,
    };
    if starts {
        Ok(())
    } else {
        Err(format!(
            "bash does not start a comment at the # near {}; fix the line or narrow the path scope",
            position(node)
        ))
    }
}

/// A heredoc the grammar ends where bash ends it: a delimiter word of
/// letters, digits and `_` (bare, `\`-escaped, or in one pair of quotes),
/// closed by a line that is exactly the delimiter, after tabs only with
/// `<<-`, and no earlier body line equal to it. The grammar also ends a
/// heredoc at ` EOF`, `EOF ` or `EOF;`, which bash does not.
fn heredoc_delimited(node: Node, content: &str) -> Result<()> {
    let refuse = || {
        Err(format!(
            "bash may end this heredoc elsewhere than the bash grammar near {}; close it with a line that is exactly its delimiter (letters, digits, _) or narrow the path scope",
            position(node)
        ))
    };
    let mut strip_tabs = false;
    let (mut start, mut end) = (None, None);
    for child in node.children(&mut node.walk()) {
        match child.kind() {
            "<<-" => strip_tabs = true,
            "heredoc_start" => start = start.or(Some(child)),
            "heredoc_end" => end = Some(child),
            _ => {}
        }
    }
    let (Some(start), Some(end)) = (start, end) else {
        return refuse();
    };
    let quoted = &content[start.byte_range()];
    let word = quoted
        .strip_prefix('\\')
        .or_else(|| {
            quoted
                .strip_prefix('\'')
                .and_then(|word| word.strip_suffix('\''))
        })
        .or_else(|| {
            quoted
                .strip_prefix('"')
                .and_then(|word| word.strip_suffix('"'))
        })
        .unwrap_or(quoted);
    let bytes = content.as_bytes();
    let line_start = content[..end.start_byte()].rfind('\n').map(|at| at + 1);
    let closed = !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !end.is_missing()
        && &content[end.byte_range()] == word
        && matches!(bytes.get(end.end_byte()), None | Some(b'\n'))
        && line_start.is_some_and(|line_start| {
            let indent = &content[line_start..end.start_byte()];
            indent.is_empty() || (strip_tabs && indent.bytes().all(|byte| byte == b'\t'))
        });
    if !closed {
        return refuse();
    }
    // The body runs from the line after the redirection to the closing line.
    let body_start = content[start.end_byte()..]
        .find('\n')
        .map_or(content.len(), |at| start.end_byte() + at + 1);
    let body_end = line_start.unwrap_or_default();
    if body_start < body_end
        && content[body_start..body_end].lines().any(|line| {
            let line = if strip_tabs {
                line.trim_start_matches('\t')
            } else {
                line
            };
            line == word
        })
    {
        return refuse();
    }
    Ok(())
}

/// Whether `span` lies wholly inside one of the sorted, disjoint `ranges`. A
/// match that starts in a context and ends outside it is not ignored.
pub fn inside(ranges: &[Span], span: Span) -> bool {
    let after = ranges.partition_point(|range| range.start <= span.start);
    after > 0 && span.end <= ranges[after - 1].end
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum Reference {
    RelativeImport {
        forbid: String,
        #[serde(default, deserialize_with = "crate::policy::present")]
        message: Option<String>,
    },
}

struct CompiledReference {
    target: globset::GlobSet,
    check: Check,
}

impl CompiledReference {
    fn judge_specifier(&self, source: Span, content: &str, path: &str) -> Result<Option<Hit>> {
        let raw = content
            .get(source.start + 1..source.end.saturating_sub(1))
            .ok_or("invalid module specifier span")?;
        let specifier = decode_specifier(raw)?;
        if !matches!(specifier.as_str(), "." | "..")
            && !specifier.starts_with("./")
            && !specifier.starts_with("../")
        {
            return Ok(None);
        }
        if specifier.chars().any(|c| c == '\\' || c.is_control()) {
            return Err("relative module specifier has a backslash or control character".into());
        }
        let mut parts: Vec<_> = path.split('/').collect();
        parts.pop();
        for part in specifier.split('/') {
            match part {
                "" | "." => {}
                ".." if parts.pop().is_none() => return Ok(None),
                ".." => {}
                part => parts.push(part),
            }
        }
        let target = parts.join("/");
        self.check.judge(
            source,
            |name| match name {
                "specifier" => Some(specifier.as_str()),
                "target" => Some(target.as_str()),
                _ => None,
            },
            || Ok(!self.target.is_match(&target)),
        )
    }
}

fn decode_specifier(text: &str) -> Result<String> {
    if !text.contains('\\') {
        return Ok(text.to_owned());
    }
    let invalid = || "cannot decode the TypeScript module specifier".to_string();
    let mut chars = text.chars().peekable();
    let mut out = Vec::new();
    while let Some(mut c) = chars.next() {
        if c == '\\' {
            c = match chars.next().ok_or_else(invalid)? {
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    continue;
                }
                '\n' | '\u{2028}' | '\u{2029}' => continue,
                'b' => '\u{8}',
                'f' => '\u{c}',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'v' => '\u{b}',
                '0' if !chars.peek().is_some_and(char::is_ascii_digit) => '\0',
                escape @ ('x' | 'u') => {
                    if escape == 'u' && chars.peek() == Some(&'{') {
                        chars.next();
                        let mut value = 0u32;
                        let mut digits = 0;
                        loop {
                            let c = chars.next().ok_or_else(invalid)?;
                            if c == '}' {
                                break;
                            }
                            let digit = c.to_digit(16).ok_or_else(invalid)?;
                            value = value
                                .checked_mul(16)
                                .and_then(|v| v.checked_add(digit))
                                .ok_or_else(invalid)?;
                            digits += 1;
                        }
                        if digits == 0 || value > 0x10ffff {
                            return Err(invalid());
                        }
                        if let Ok(unit) = u16::try_from(value) {
                            out.push(unit);
                        } else {
                            let c = char::from_u32(value).ok_or_else(invalid)?;
                            out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
                        }
                    } else {
                        let mut value = 0u16;
                        for _ in 0..if escape == 'x' { 2 } else { 4 } {
                            value = value * 16
                                + chars
                                    .next()
                                    .and_then(|c| c.to_digit(16))
                                    .ok_or_else(invalid)? as u16;
                        }
                        out.push(value);
                    }
                    continue;
                }
                '0'..='9' => return Err(invalid()),
                other => other,
            };
        }
        out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
    String::from_utf16(&out).map_err(|_| invalid())
}

#[cfg(test)]
mod corpus {
    use serde::Deserialize;
    use std::{env, fs};

    #[derive(Deserialize)]
    struct Input {
        id: String,
        file: String,
    }

    #[test]
    fn jsx_attribute_ampersands_preserve_entity_spans() {
        let source = r#"<p title="raw &x &&amp; end &" label='&#x26; &'></p>"#;
        let mut spans: Vec<_> = super::oxc::parse("a.tsx", source)
            .unwrap()
            .into_iter()
            .filter(|node| node.kind == "__jsx_entity")
            .map(|node| (node.start, &source[node.start..node.end]))
            .collect();
        spans.sort_unstable_by_key(|entry| entry.0);
        assert_eq!(
            spans.into_iter().map(|entry| entry.1).collect::<Vec<_>>(),
            ["&amp;", "&#x26;"]
        );
    }

    #[test]
    #[ignore = "run via node tools/check-typescript-corpus.mjs"]
    fn public_typescript_corpus() {
        let path = env::var_os("RULECHECK_TS_CORPUS_MANIFEST").expect("corpus manifest path");
        let inputs: Vec<Input> =
            serde_json::from_slice(&fs::read(path).expect("read corpus manifest"))
                .expect("decode corpus manifest");
        assert!(!inputs.is_empty(), "empty parser corpus");
        let mut failures = Vec::new();
        for input in &inputs {
            let text = fs::read_to_string(&input.file).expect("read corpus input as UTF-8");
            if let Err(error) = super::oxc::parse(&input.id, &text) {
                failures.push((&input.id, error));
            }
        }
        assert!(failures.is_empty(), "Oxc parse diagnostics: {failures:#?}");
        println!("Compared {} files; no Oxc parse mismatches", inputs.len());
    }
}
