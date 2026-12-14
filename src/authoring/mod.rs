//! Build the same v1 policy bytes for a working tree or a single Git snapshot.
mod parser;

use crate::policy::{MAX_POLICY, MAX_RULES, Result, bounded_read, valid_name, valid_path};
use crate::repository::{directory_flags, git_output, open_candidate};
use rustix::fs::{AtFlags, Dir, FileType, Mode, open, openat, statat};
use rustix::io::Errno;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::process::{Command, Stdio};

const RULES: &str = ".rulecheck/rules";
const SETS: &str = ".rulecheck/sets";
const MAX_SOURCE: usize = 128 * 1024;
const MAX_LIST: usize = 8 * 1024 * 1024;

#[derive(Default)]
struct Files {
    rules: Vec<(String, String)>,
    sets: Vec<(String, String)>,
    entries: usize,
}

impl Files {
    fn count(&mut self, path: &str) -> Result<()> {
        self.entries += 1;
        if self.entries > 20_000 || !valid_path(path) || path.split('/').count() > 35 {
            return Err(format!("{path:?}: unsupported or excessive policy entries"));
        }
        Ok(())
    }

    fn add(&mut self, path: &str, oid: &str) -> Result<()> {
        if path.starts_with(".rulecheck/rules/") && path.ends_with(".rule.ts") {
            if self.rules.len() >= MAX_RULES {
                return Err(format!("{RULES}: more than {MAX_RULES} .rule.ts files"));
            }
            self.rules.push((path.into(), oid.into()));
        } else if path.starts_with(".rulecheck/sets/") && path.ends_with(".set.ts") {
            if self.sets.len() >= 64 {
                return Err(format!("{SETS}: at most 64 .set.ts files are supported"));
            }
            self.sets.push((path.into(), oid.into()));
        }
        Ok(())
    }

    fn working(root: &Path, directory: &OwnedFd) -> Result<Self> {
        let hint = "run from the checkout root or pass --root";
        if git_output(root, &["rev-parse", "--show-prefix"], 4096)
            .map_err(|_| format!("{} is not a Git checkout; {hint}", root.display()))?
            != b"\n"
        {
            return Err(format!(
                "{} is a subdirectory of a Git checkout, not its root; {hint}",
                root.display()
            ));
        }
        let index = git_output(
            root,
            &["ls-files", "--stage", "-z", "--", ".rulecheck"],
            MAX_LIST,
        )?;
        let index = std::str::from_utf8(&index).map_err(|_| "Git policy paths must be UTF-8")?;
        let links: HashSet<_> = index
            .split_terminator('\0')
            .filter(|e| e.starts_with("160000 "))
            .filter_map(|e| e.split_once('\t').map(|(_, p)| p))
            .collect();
        let mut files = Self::default();
        let policy = openat(directory, ".rulecheck", directory_flags(), Mode::empty())
            .map_err(|e| format!(".rulecheck: use a regular directory inside the checkout: {e}"))?;
        if links.contains(".rulecheck") || nested(&policy, ".rulecheck")? {
            return Err(".rulecheck: use a regular directory inside the checkout".into());
        }
        for (name, path) in [("rules", RULES), ("sets", SETS)] {
            if links.contains(path) {
                return Err(format!(
                    "{path}: use a regular directory inside the checkout"
                ));
            }
            let dir = match openat(&policy, name, directory_flags(), Mode::empty()) {
                Err(Errno::NOENT) if path == SETS => continue,
                Err(e) => {
                    return Err(format!(
                        "{path}: use a regular directory inside the checkout: {e}"
                    ));
                }
                Ok(dir) => dir,
            };
            if nested(&dir, path)? {
                return Err(format!(
                    "{path}: use a regular directory inside the checkout"
                ));
            }
            files.walk(&dir, path, &links)?;
        }
        Ok(files)
    }

    // Descend one component at a time with O_NOFOLLOW. A concurrent directory
    // replacement cannot redirect a nested-repository probe through a symlink.
    fn walk(&mut self, directory: &OwnedFd, dir: &str, links: &HashSet<&str>) -> Result<()> {
        let entries = Dir::read_from(directory).map_err(|e| format!("{dir}: {e}"))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("{dir}: {e}"))?;
            let name = entry
                .file_name()
                .to_str()
                .map_err(|_| "Policy paths must be UTF-8")?;
            if matches!(name, "." | ".." | ".git") {
                continue;
            }
            let path = format!("{dir}/{name}");
            if links.contains(path.as_str()) {
                continue;
            }
            self.count(&path)?;
            let stat = statat(directory, name, AtFlags::SYMLINK_NOFOLLOW)
                .map_err(|e| format!("{path}: {e}"))?;
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => {
                    if path.split('/').count() > 34 {
                        return Err(format!("{path}: rules directory is nested too deeply"));
                    }
                    let child = openat(directory, name, directory_flags(), Mode::empty())
                        .map_err(|e| format!("{path}: {e}"))?;
                    if !nested(&child, &path)? {
                        self.walk(&child, &path, links)?;
                    }
                }
                FileType::RegularFile => self.add(&path, "")?,
                _ => return Err(format!("{path}: expected a regular file or directory")),
            }
        }
        Ok(())
    }

    fn committed(root: &Path, sha: &str) -> Result<Self> {
        if git_output(root, &["cat-file", "-t", sha], 32)? != b"commit\n" {
            return Err("--commit requires a Git commit object".into());
        }
        let tree = git_output(
            root,
            &[
                "ls-tree",
                "--full-tree",
                "-r",
                "-t",
                "-z",
                sha,
                "--",
                ".rulecheck",
            ],
            MAX_LIST,
        )?;
        let mut files = Self::default();
        let mut paths = HashSet::new();
        for entry in std::str::from_utf8(&tree)
            .map_err(|_| "Git policy paths must be UTF-8")?
            .split_terminator('\0')
        {
            let (fields, path) = entry.split_once('\t').ok_or("invalid Git tree entry")?;
            let base = matches!(path, ".rulecheck" | RULES | SETS);
            if !base
                && !path.starts_with(".rulecheck/rules/")
                && !path.starts_with(".rulecheck/sets/")
            {
                continue;
            }
            files.count(path)?;
            if !paths.insert(path) {
                return Err(format!("{path}: duplicate policy entry"));
            }
            let (kind, oid) = fields.rsplit_once(' ').ok_or("invalid Git tree entry")?;
            if kind == "040000 tree" {
                continue;
            }
            if base || !matches!(kind, "100644 blob" | "100755 blob") {
                return Err(format!("{path}: expected a regular Git blob or tree"));
            }
            files.add(path, oid)?;
        }
        Ok(files)
    }

    fn encode(mut self, mut read: impl FnMut(&str, &str) -> Result<Vec<u8>>) -> Result<Vec<u8>> {
        if self.rules.is_empty() {
            return Err(format!("{RULES}: add a .rule.ts file"));
        }
        let mut out = String::from("{\"version\":1,");
        for (key, items) in [("sets", &mut self.sets), ("rules", &mut self.rules)] {
            if items.is_empty() {
                continue;
            }
            // Match JavaScript's UTF-16 path order, including supplementary characters.
            items.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
            out.push_str(&format!("\"{key}\":["));
            for (i, (path, oid)) in items.iter().enumerate() {
                let name = path
                    .strip_prefix(".rulecheck/sets/")
                    .and_then(|p| p.strip_suffix(".set.ts"));
                if name.is_some_and(|n| !valid_name(n)) {
                    return Err(format!("{path}:1:1: Invalid set name"));
                }
                let bytes = read(path, oid).map_err(|e| format!("{path}:1:1: {e}"))?;
                let source = std::str::from_utf8(&bytes)
                    .map_err(|_| format!("{path}:1:1: expected UTF-8"))?;
                let json = parser::parse(path, source.trim_start_matches('\u{feff}'), name)?;
                if i != 0 {
                    out.push(',');
                }
                out.push_str(&json);
                if out.len() + 3 > MAX_POLICY {
                    return Err(format!("{path}:1:1: Policy exceeds 4 MiB"));
                }
            }
            out.push(']');
            if key == "sets" {
                out.push(',');
            }
        }
        out.push_str("}\n");
        Ok(out.into_bytes())
    }
}

fn nested(directory: &OwnedFd, path: &str) -> Result<bool> {
    match statat(directory, ".git", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Ok(true),
        Err(Errno::NOENT) => Ok(false),
        Err(e) => Err(format!("{path}: {e}")),
    }
}

pub(super) fn location(message: &str) -> Option<(&str, usize, usize)> {
    let (prefix, _) = message.split_once(": ")?;
    let (head, column) = prefix.rsplit_once(':')?;
    let (path, line) = head.rsplit_once(':')?;
    Some((path, line.parse().ok()?, column.parse().ok()?))
}

pub(super) const WORKER: &str = "__rulecheck_policy_worker";

/// Isolate Oxc's recursive descent before our literal depth limit can take
/// effect. One worker per policy, including for 1024-file policies. A parser
/// crash must still produce exit 2 and a structured diagnostic in the parent.
pub(super) fn read_policy(root: &Path, commit: Option<&str>) -> Result<Vec<u8>> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let result = Command::new(exe)
        .arg(WORKER)
        .arg(root)
        .args(commit)
        .output()
        .map_err(|e| format!("cannot start native rule parser: {e}"))?;
    if !result.status.success() {
        let message = String::from_utf8_lossy(&result.stderr);
        let detail = message
            .trim()
            .strip_prefix("rulecheck: ")
            .unwrap_or(message.trim());
        return Err(if result.status.code() == Some(2) && !detail.is_empty() {
            detail.to_owned()
        } else {
            format!(
                "native rule parser could not read the policy ({})",
                result.status
            )
        });
    }
    Ok(result.stdout)
}

pub(super) fn build(root: &Path, commit: Option<&str>) -> Result<Vec<u8>> {
    if let Some(sha) = commit {
        let files = Files::committed(root, sha)?;
        // Request one blob at a time. A single batch process avoids spawning
        // per rule and lets us reject oversized sources before allocating.
        let mut child = Command::new("git")
            .arg("--no-replace-objects")
            .arg("-C")
            .arg(root)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let result = files.encode(|_, oid| {
            writeln!(input, "{oid}").map_err(|e| e.to_string())?;
            let mut header = String::new();
            output.read_line(&mut header).map_err(|e| e.to_string())?;
            let len = header
                .trim_end()
                .strip_prefix(&format!("{oid} blob "))
                .and_then(|s| s.parse::<usize>().ok())
                .ok_or("invalid git cat-file response")?;
            if len > MAX_SOURCE {
                return Err("keep the rule file under 128 KiB".into());
            }
            let mut bytes = vec![0; len + 1];
            output.read_exact(&mut bytes).map_err(|e| e.to_string())?;
            if bytes.pop() != Some(b'\n') {
                return Err("invalid git blob delimiter".into());
            }
            Ok(bytes)
        });
        drop(input);
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        if result.is_ok() && !status.success() {
            return Err("Git could not read policy blobs".into());
        }
        result
    } else {
        let directory = open(root, directory_flags(), Mode::empty())
            .map_err(|e| format!("{}: {e}", root.display()))?;
        Files::working(root, &directory)?.encode(|path, _| {
            let file = open_candidate(&directory, path)?.ok_or("missing policy file")?;
            bounded_read(file, MAX_SOURCE).map_err(|e| e.to_string())
        })
    }
}
