//! Bounded cross-file consistency rules. A consistency rule reads a selected
//! inventory (the rule's `paths`, `exclude` and `excludeSets`), extracts
//! values from the files of one or two named scopes inside it, and relates
//! them in one of three fixed forms:
//!
//! - `same-values`: the values extracted from scope `left` and from scope
//!   `right` must be the same set.
//! - `subset`: every value extracted from scope `left` must also be extracted
//!   from scope `right`; extra values on the right are allowed.
//! - `path-exists`: every value extracted from scope `source` is a relative
//!   path that must name a file in the selected inventory.
//!
//! A scope extracts with a regex over each file's text, a regex over each
//! file's repository-relative path (`from: "path"`), or a structure path over
//! YAML (`from: "yaml"`), strict JSON (`from: "json"`) or static HCL
//! (`from: "hcl"`), taking
//! the selected keys or scalar values.
//!
//! Every value is compared as text, so the cross-format value policy is: a
//! regex capture, a path capture and a YAML scalar (untyped, after unquoting)
//! give their text; JSON and HCL extracts give only mapping keys and complete strings,
//! as decoded, and a selected JSON boolean, null or number cannot be judged
//! instead of being turned into text. A missing key selects nothing, which is
//! not the same as a null value. Nothing else is joined, no snippet is evaluated and no repository code
//! runs. Every input is bounded, and findings depend only on the inventory
//! paths and file contents, so a working-tree check and an exact-commit check
//! of the same files report the same findings.
use crate::policy::{self, Location, Result, Span};
use crate::structured::{ExtractSource, Extractor};
use globset::GlobSet;
use regex::Regex;
use serde::{Deserialize, Deserializer};
use std::collections::{BTreeMap, BTreeSet};

/// Distinct values a `same-values` or `subset` scope may extract across all
/// its files, and references a `path-exists` scope may extract.
pub const MAX_VALUES: usize = 10_000;
/// Extraction attempts a `same-values` or `subset` scope may make across all
/// its files, each repeat of a value included: its work budget.
pub const MAX_EXTRACTIONS: usize = 1_000_000;
/// The longest extracted value, in bytes, after trimming.
pub const MAX_VALUE: usize = 1024;
const MAX_SCOPE_GLOBS: usize = 64;

#[derive(Deserialize)]
#[serde(tag = "form", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Source {
    SameValues {
        left: ScopeSource,
        right: ScopeSource,
    },
    Subset {
        left: ScopeSource,
        right: ScopeSource,
    },
    PathExists {
        source: ScopeSource,
        base: Base,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeSource {
    name: String,
    paths: Vec<String>,
    #[serde(default, deserialize_with = "policy::present")]
    exclude: Option<Vec<String>>,
    extract: ExtractSpec,
}

/// A scope's extract as written: a regex string over file text, or an
/// object naming another source with `from`.
enum ExtractSpec {
    Text(String),
    Tagged(Tagged),
}

#[derive(Deserialize)]
#[serde(tag = "from", rename_all = "kebab-case", deny_unknown_fields)]
enum Tagged {
    Path { pattern: String },
    Yaml(ExtractSource),
    Json(ExtractSource),
    Hcl(ExtractSource),
}

impl<'de> Deserialize<'de> for ExtractSpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        // Read the value whole so an object's own errors (an unknown field,
        // a bad segment) are reported instead of a generic variant mismatch.
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::String(text) => Ok(Self::Text(text)),
            value @ serde_json::Value::Object(_) => serde_json::from_value(value)
                .map(Self::Tagged)
                .map_err(|err| D::Error::custom(format!("extract: {err}"))),
            _ => Err(D::Error::custom(
                "extract must be a regex string, or an object with from: \"path\", \"yaml\", \"json\" or \"hcl\"",
            )),
        }
    }
}

/// How a scope extracts values from each of its files.
enum Extract {
    /// A regex over the file's text; its capture group is the value.
    Text(Regex),
    /// A regex over the repository-relative path; it must match every file
    /// in the scope, and its capture group is the value.
    Path(Regex),
    /// A structure path over the file's YAML or strict JSON.
    Structured(Extractor),
}

/// What a `path-exists` reference is relative to: the repository root, or the
/// directory of the file it was extracted from.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Base {
    Root,
    File,
}

pub struct Scope {
    pub name: String,
    paths: GlobSet,
    exclude: Option<GlobSet>,
    extract: Extract,
}

pub enum Consistency {
    SameValues { left: Scope, right: Scope },
    Subset { left: Scope, right: Scope },
    PathExists { source: Scope, base: Base },
}

impl Source {
    /// Compiles the scopes and returns how many globs they add to the policy.
    pub fn compile(self) -> Result<(Consistency, usize)> {
        match self {
            Self::SameValues { left, right } => {
                let (left, right, count) = pair(left, right)?;
                Ok((Consistency::SameValues { left, right }, count))
            }
            Self::Subset { left, right } => {
                let (left, right, count) = pair(left, right)?;
                Ok((Consistency::Subset { left, right }, count))
            }
            Self::PathExists { source, base } => {
                let (source, count) = source.compile("source")?;
                Ok((Consistency::PathExists { source, base }, count))
            }
        }
    }
}

/// Compiles the two scopes of a `same-values` or `subset` rule.
fn pair(left: ScopeSource, right: ScopeSource) -> Result<(Scope, Scope, usize)> {
    let (left, a) = left.compile("left")?;
    let (right, b) = right.compile("right")?;
    if left.name == right.name {
        return Err(format!(
            "consistency.left and consistency.right are both named {:?}; give each scope its own name",
            left.name
        ));
    }
    Ok((left, right, a + b))
}

/// Compiles an extract regex that must have exactly one capture group.
fn capture(pattern: &str, what: &str) -> Result<Regex> {
    if pattern.is_empty() || pattern.len() > 4096 {
        return Err(format!("use an {what} regex of 1 to 4096 bytes"));
    }
    let regex = crate::dialect::compile(pattern)
        .map_err(|err| format!("invalid {what} regex: {err}"))?
        .regex;
    if regex.captures_len() != 2 {
        return Err(format!(
            "the {what} regex must have exactly one capture group, around the value; \
             write other groups as (?:...)"
        ));
    }
    Ok(regex)
}

impl ScopeSource {
    fn compile(self, field: &str) -> Result<(Scope, usize)> {
        let context = |err: String| format!("consistency.{field}: {err}");
        if !policy::valid_name(&self.name) {
            return Err(context(format!(
                "invalid scope name {:?}; use lowercase letters, digits, hyphens and slashes",
                self.name
            )));
        }
        if !(1..=MAX_SCOPE_GLOBS).contains(&self.paths.len()) {
            return Err(context(format!(
                "provide 1 to {MAX_SCOPE_GLOBS} path globs"
            )));
        }
        let mut count = self.paths.len();
        let paths = policy::globs("path", &self.paths).map_err(context)?;
        let exclude = match &self.exclude {
            None => None,
            Some(exclude) if (1..=MAX_SCOPE_GLOBS).contains(&exclude.len()) => {
                count += exclude.len();
                Some(policy::globs("exclude", exclude).map_err(context)?)
            }
            Some(_) => {
                return Err(context(format!(
                    "provide 1 to {MAX_SCOPE_GLOBS} exclude globs or omit exclude"
                )));
            }
        };
        let extract = match self.extract {
            ExtractSpec::Text(pattern) => {
                Extract::Text(capture(&pattern, "extract").map_err(context)?)
            }
            ExtractSpec::Tagged(Tagged::Path { pattern }) => {
                Extract::Path(capture(&pattern, "extract path pattern").map_err(context)?)
            }
            ExtractSpec::Tagged(Tagged::Yaml(source)) => Extract::Structured(
                source
                    .compile()
                    .map_err(|err| context(format!("extract: {err}")))?,
            ),
            ExtractSpec::Tagged(Tagged::Json(source)) => Extract::Structured(
                source
                    .compile_json()
                    .map_err(|err| context(format!("extract: {err}")))?,
            ),
            ExtractSpec::Tagged(Tagged::Hcl(source)) => Extract::Structured(
                source
                    .compile_hcl()
                    .map_err(|err| context(format!("extract: {err}")))?,
            ),
        };
        let scope = Scope {
            name: self.name,
            paths,
            exclude,
            extract,
        };
        Ok((scope, count))
    }
}

impl Scope {
    fn contains(&self, path: &str) -> bool {
        self.paths.is_match(path) && !self.exclude.as_ref().is_some_and(|set| set.is_match(path))
    }

    /// Whether values come from file text, so the file must be read.
    fn reads_text(&self) -> bool {
        !matches!(self.extract, Extract::Path(_))
    }

    /// Visits every extraction attempt of one file, in document order, as
    /// it happens: the raw value and its byte range, or `None` for a regex
    /// match whose capture group took no part. A text regex gives the capture
    /// group's range, YAML or JSON the node's, and a path an empty range at
    /// the start of the file. Stopping the visit stops the extraction.
    fn values(
        &self,
        path: &str,
        content: Option<&str>,
        mut visit: impl FnMut(Option<(&str, Span)>) -> Result<()>,
    ) -> Result<()> {
        let content = || {
            content.ok_or_else(|| {
                format!(
                    "{path}: provide content for a file in scope {:?}",
                    self.name
                )
            })
        };
        match &self.extract {
            Extract::Text(regex) => {
                for captures in regex.captures_iter(content()?) {
                    visit(captures.get(1).map(|group| {
                        let span = Span {
                            start: group.start(),
                            end: group.end(),
                        };
                        (group.as_str(), span)
                    }))?;
                }
            }
            Extract::Path(regex) => {
                let Some(group) = regex.captures(path).and_then(|captures| captures.get(1)) else {
                    return Err(format!(
                        "{path}: is in scope {:?} but its extract path pattern does not match \
                         it; narrow the scope's paths so the pattern matches every file",
                        self.name
                    ));
                };
                visit(Some((group.as_str(), Span { start: 0, end: 0 })))?;
            }
            // A YAML or JSON file is bounded by its node limit, so its
            // selected nodes are few enough to list before visiting them.
            Extract::Structured(extractor) => {
                let values = extractor
                    .extract(path, content()?)
                    .map_err(|err| format!("{path}: scope {:?}: {err}", self.name))?;
                for (text, span) in &values {
                    visit(Some((text, *span)))?;
                }
            }
        }
        Ok(())
    }
}

impl Consistency {
    fn scopes(&self) -> Vec<&Scope> {
        match self {
            Self::SameValues { left, right } | Self::Subset { left, right } => vec![left, right],
            Self::PathExists { source, .. } => vec![source],
        }
    }

    /// Whether an inventory file must be read to extract values from it.
    pub fn reads(&self, path: &str) -> bool {
        self.scopes()
            .iter()
            .any(|scope| scope.reads_text() && scope.contains(path))
    }
}

/// Where an extracted value is.
struct Site {
    path: String,
    location: Location,
    span: Span,
}

/// What one scope has extracted so far.
#[derive(Default)]
struct Found {
    /// Files of the inventory in the scope.
    files: usize,
    /// Extraction attempts charged to a set scope's work budget.
    attempts: usize,
    /// A set scope's distinct values, each at its first occurrence.
    distinct: BTreeMap<String, Site>,
    /// A `path-exists` scope's references, every occurrence in order.
    each: Vec<(String, Site)>,
}

/// A consistency finding: where to fix it, and a message saying what is
/// inconsistent, escaped and capped like a rendered message template.
pub struct Hit {
    pub path: String,
    pub location: Location,
    pub span: Span,
    pub message: String,
}

/// The line and column of ascending byte offsets in one file, found in one
/// pass instead of rescanning the file for each value. An offset before the
/// last one starts again from the top.
struct Locator<'c> {
    content: &'c str,
    offset: usize,
    location: Location,
}

impl<'c> Locator<'c> {
    fn new(content: &'c str) -> Self {
        Self {
            content,
            offset: 0,
            location: Location { line: 1, column: 1 },
        }
    }

    fn locate(&mut self, start: usize) -> Location {
        if start < self.offset {
            *self = Self::new(self.content);
        }
        let between = &self.content[self.offset..start];
        match between.rfind('\n') {
            Some(newline) => {
                self.location.line += between.bytes().filter(|byte| *byte == b'\n').count();
                self.location.column = between[newline + 1..].chars().count() + 1;
            }
            None => self.location.column += between.chars().count(),
        }
        self.offset = start;
        self.location
    }
}

/// Collects one rule's inventory and extracted values file by file, in
/// ascending path order, then relates them.
///
/// A `same-values` or `subset` scope keeps each distinct value once, at its
/// first occurrence, so a value repeated in many files or many times in one
/// file costs one entry. It may hold `MAX_VALUES` distinct values, and every
/// extraction attempt, repeats included, is charged to a separate work budget
/// of `MAX_EXTRACTIONS` as it is made. A `path-exists` scope keeps every
/// reference, since each one is judged where it is, up to `MAX_VALUES`.
pub struct Accumulator<'r> {
    rule: &'r Consistency,
    inventory: BTreeSet<String>,
    found: Vec<Found>,
}

impl<'r> Accumulator<'r> {
    pub fn new(rule: &'r Consistency) -> Self {
        Self {
            rule,
            inventory: BTreeSet::new(),
            found: rule.scopes().iter().map(|_| Found::default()).collect(),
        }
    }

    /// Adds a file of the selected inventory. `content` is present when the
    /// file is in a scope that extracts values.
    pub fn add(&mut self, path: &str, content: Option<&str>) -> Result<()> {
        self.inventory.insert(path.to_owned());
        let sets = !matches!(self.rule, Consistency::PathExists { .. });
        for (scope, found) in self.rule.scopes().into_iter().zip(&mut self.found) {
            if !scope.contains(path) {
                continue;
            }
            found.files += 1;
            let mut locator = Locator::new(content.unwrap_or(""));
            scope.values(path, content, |extracted| {
                if sets {
                    found.attempts += 1;
                    if found.attempts > MAX_EXTRACTIONS {
                        return Err(format!(
                            "scope {:?} made more than {MAX_EXTRACTIONS} extraction attempts, \
                             repeated values included, which is its work budget; narrow its \
                             paths or tighten the extract regex",
                            scope.name
                        ));
                    }
                }
                let Some((text, range)) = extracted else {
                    return Ok(());
                };
                let value = text.trim();
                if value.is_empty() {
                    return Ok(());
                }
                if value.len() > MAX_VALUE {
                    return Err(format!(
                        "{path}: scope {:?} extracted a value longer than {MAX_VALUE} bytes; \
                         tighten the extract regex",
                        scope.name
                    ));
                }
                if sets && found.distinct.contains_key(value) {
                    return Ok(());
                }
                let held = if sets {
                    found.distinct.len()
                } else {
                    found.each.len()
                };
                if held >= MAX_VALUES {
                    let what = if sets { "distinct values" } else { "values" };
                    return Err(format!(
                        "scope {:?} extracted more than {MAX_VALUES} {what}; narrow its paths \
                         or tighten the extract regex",
                        scope.name
                    ));
                }
                // A text capture points at the trimmed value itself; a YAML
                // or JSON node or a path keeps its own range. A JSON value is
                // never padded: its extractor refuses one that would be.
                let (start, end) = match scope.extract {
                    Extract::Text(_) => {
                        let start = range.start + (text.len() - text.trim_start().len());
                        (start, start + value.len())
                    }
                    _ => (range.start, range.end),
                };
                let site = Site {
                    path: path.to_owned(),
                    location: locator.locate(start),
                    span: Span { start, end },
                };
                if sets {
                    found.distinct.insert(value.to_owned(), site);
                } else {
                    found.each.push((value.to_owned(), site));
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// The names of scopes that matched no file. Such a rule cannot be judged.
    pub fn empty_scopes(&self) -> Vec<&'r str> {
        self.rule
            .scopes()
            .into_iter()
            .zip(&self.found)
            .filter(|(_, found)| found.files == 0)
            .map(|(scope, _)| scope.name.as_str())
            .collect()
    }

    /// The findings, in no particular order; callers sort them.
    pub fn finish(self) -> Vec<Hit> {
        let mut found = self.found.into_iter();
        let mut next = || found.next().unwrap_or_default();
        match self.rule {
            Consistency::SameValues { left, right } => {
                let (left_found, right_found) = (next(), next());
                let mut hits = missing(&left_found, &right_found, left, right);
                hits.extend(missing(&right_found, &left_found, right, left));
                hits
            }
            Consistency::Subset { left, right } => {
                let (left_found, right_found) = (next(), next());
                missing(&left_found, &right_found, left, right)
            }
            Consistency::PathExists { base, .. } => next()
                .each
                .into_iter()
                .filter_map(|(reference, site)| {
                    let value = crate::message::shown(&reference);
                    let message = match resolve(*base, &site.path, &reference) {
                        Ok(target) if self.inventory.contains(&target) => return None,
                        Ok(target) if target == reference => format!(
                            "{} is not in the selected inventory.",
                            crate::message::shown(&target)
                        ),
                        Ok(target) => format!(
                            "\"{value}\" resolves to {}, which is not in the selected inventory.",
                            crate::message::shown(&target)
                        ),
                        Err(reason) => format!(
                            "\"{value}\" {reason}; a reference must name a file inside the repository."
                        ),
                    };
                    Some(Hit {
                        path: site.path,
                        location: site.location,
                        span: site.span,
                        message: crate::message::capped(message),
                    })
                })
                .collect(),
        }
    }
}

/// Distinct values of `from` missing from `other`, each reported once at its
/// first occurrence.
fn missing(from: &Found, other: &Found, name: &Scope, other_name: &Scope) -> Vec<Hit> {
    from.distinct
        .iter()
        .filter(|(value, _)| !other.distinct.contains_key(value.as_str()))
        .map(|(value, site)| Hit {
            path: site.path.clone(),
            location: site.location,
            span: site.span,
            message: crate::message::capped(format!(
                "\"{}\" is in {} but not in {}.",
                crate::message::shown(value),
                name.name,
                other_name.name
            )),
        })
        .collect()
}

/// Resolves a reference lexically to a repository-relative path. Nothing on
/// disk is consulted, so symlinked directories never take part: the result is
/// only looked up in the inventory, which lists regular files alone.
pub fn resolve(
    base: Base,
    from: &str,
    reference: &str,
) -> std::result::Result<String, &'static str> {
    if reference.starts_with('/') {
        return Err("is absolute");
    }
    if reference.contains('\\') || reference.chars().any(char::is_control) {
        return Err("contains a backslash or control character");
    }
    let mut parts: Vec<&str> = match base {
        Base::Root => Vec::new(),
        Base::File => {
            let mut parts: Vec<&str> = from.split('/').collect();
            parts.pop();
            parts
        }
    };
    for part in reference.split('/') {
        match part {
            "" => return Err("has an empty path segment"),
            "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err("climbs above the repository root");
                }
            }
            ".git" => return Err("names a .git directory"),
            part => parts.push(part),
        }
    }
    let target = parts.join("/");
    if target.is_empty() {
        return Err("names no file");
    }
    if !policy::valid_path(&target) {
        return Err("is not a valid repository path");
    }
    Ok(target)
}
