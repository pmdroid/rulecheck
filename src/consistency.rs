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
//! each file's YAML (`from: "yaml"`) or strict JSON (`from: "json"`), taking
//! the selected keys or scalar values.
//!
//! Every value is compared as text, so the cross-format value policy is: a
//! regex capture, a path capture and a YAML scalar (untyped, after unquoting)
//! give their text; a JSON extract gives only mapping keys and JSON strings,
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

/// Extracted values one scope may produce across all its files.
pub const MAX_VALUES: usize = 10_000;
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
                "extract must be a regex string, or an object with from: \"path\", \"yaml\" or \"json\"",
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

    /// Every raw value of one file with its byte range: the capture group's
    /// for a text regex, the node's for YAML or JSON, and an empty range at the start
    /// of the file for a path.
    fn values(&self, path: &str, content: Option<&str>) -> Result<Vec<(String, Span)>> {
        let content = || {
            content.ok_or_else(|| {
                format!(
                    "{path}: provide content for a file in scope {:?}",
                    self.name
                )
            })
        };
        Ok(match &self.extract {
            Extract::Text(regex) => regex
                .captures_iter(content()?)
                .filter_map(|captures| captures.get(1))
                .map(|group| {
                    (
                        group.as_str().to_owned(),
                        Span {
                            start: group.start(),
                            end: group.end(),
                        },
                    )
                })
                .collect(),
            Extract::Path(regex) => {
                let Some(group) = regex.captures(path).and_then(|captures| captures.get(1)) else {
                    return Err(format!(
                        "{path}: is in scope {:?} but its extract path pattern does not match \
                         it; narrow the scope's paths so the pattern matches every file",
                        self.name
                    ));
                };
                vec![(group.as_str().to_owned(), Span { start: 0, end: 0 })]
            }
            Extract::Structured(extractor) => extractor
                .extract(path, content()?)
                .map_err(|err| format!("{path}: scope {:?}: {err}", self.name))?,
        })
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

/// One extracted value and where it is.
struct Occurrence {
    value: String,
    path: String,
    location: Location,
    span: Span,
}

/// A consistency finding: where to fix it, and a message saying what is
/// inconsistent, escaped and capped like a rendered message template.
pub struct Hit {
    pub path: String,
    pub location: Location,
    pub span: Span,
    pub message: String,
}

/// Collects one rule's inventory and extracted values file by file, in
/// ascending path order, then relates them.
pub struct Accumulator<'r> {
    rule: &'r Consistency,
    inventory: BTreeSet<String>,
    occurrences: Vec<Vec<Occurrence>>,
    files: Vec<usize>,
}

impl<'r> Accumulator<'r> {
    pub fn new(rule: &'r Consistency) -> Self {
        let scopes = rule.scopes().len();
        Self {
            rule,
            inventory: BTreeSet::new(),
            occurrences: (0..scopes).map(|_| Vec::new()).collect(),
            files: vec![0; scopes],
        }
    }

    /// Adds a file of the selected inventory. `content` is present when the
    /// file is in a scope that extracts values.
    pub fn add(&mut self, path: &str, content: Option<&str>) -> Result<()> {
        self.inventory.insert(path.to_owned());
        for (index, scope) in self.rule.scopes().into_iter().enumerate() {
            if !scope.contains(path) {
                continue;
            }
            self.files[index] += 1;
            let found = &mut self.occurrences[index];
            for (text, range) in scope.values(path, content)? {
                let value = text.trim();
                if value.is_empty() {
                    continue;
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
                if value.len() > MAX_VALUE {
                    return Err(format!(
                        "{path}: scope {:?} extracted a value longer than {MAX_VALUE} bytes; \
                         tighten the extract regex",
                        scope.name
                    ));
                }
                if found.len() >= MAX_VALUES {
                    return Err(format!(
                        "scope {:?} extracted more than {MAX_VALUES} values; narrow its paths \
                         or tighten the extract regex",
                        scope.name
                    ));
                }
                found.push(Occurrence {
                    value: value.to_owned(),
                    path: path.to_owned(),
                    location: policy::locate(content.unwrap_or(""), start),
                    span: Span { start, end },
                });
            }
        }
        Ok(())
    }

    /// The names of scopes that matched no file. Such a rule cannot be judged.
    pub fn empty_scopes(&self) -> Vec<&'r str> {
        self.rule
            .scopes()
            .into_iter()
            .zip(&self.files)
            .filter(|(_, files)| **files == 0)
            .map(|(scope, _)| scope.name.as_str())
            .collect()
    }

    /// The findings, in no particular order; callers sort them.
    pub fn finish(self) -> Vec<Hit> {
        let mut occurrences = self.occurrences.into_iter();
        match self.rule {
            Consistency::SameValues { left, right } => {
                let left_found = occurrences.next().unwrap_or_default();
                let right_found = occurrences.next().unwrap_or_default();
                let mut hits = missing(&left_found, &right_found, left, right);
                hits.extend(missing(&right_found, &left_found, right, left));
                hits
            }
            Consistency::Subset { left, right } => {
                let left_found = occurrences.next().unwrap_or_default();
                let right_found = occurrences.next().unwrap_or_default();
                missing(&left_found, &right_found, left, right)
            }
            Consistency::PathExists { base, .. } => occurrences
                .next()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|occurrence| {
                    let value = crate::message::shown(&occurrence.value);
                    let message = match resolve(*base, &occurrence.path, &occurrence.value) {
                        Ok(target) if self.inventory.contains(&target) => return None,
                        Ok(target) if target == occurrence.value => format!(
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
                        path: occurrence.path,
                        location: occurrence.location,
                        span: occurrence.span,
                        message: crate::message::capped(message),
                    })
                })
                .collect(),
        }
    }
}

/// Values of `from` missing from `other`, each reported once at its first
/// occurrence. Duplicates within a scope count as one value.
fn missing(
    from: &[Occurrence],
    other: &[Occurrence],
    name: &Scope,
    other_name: &Scope,
) -> Vec<Hit> {
    let present: BTreeSet<&str> = other.iter().map(|o| o.value.as_str()).collect();
    let mut first: BTreeMap<&str, &Occurrence> = BTreeMap::new();
    for occurrence in from {
        first.entry(occurrence.value.as_str()).or_insert(occurrence);
    }
    first
        .into_values()
        .filter(|occurrence| !present.contains(occurrence.value.as_str()))
        .map(|occurrence| Hit {
            path: occurrence.path.clone(),
            location: occurrence.location,
            span: occurrence.span,
            message: crate::message::capped(format!(
                "\"{}\" is in {} but not in {}.",
                crate::message::shown(&occurrence.value),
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
