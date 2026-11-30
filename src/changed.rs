use crate::policy::{MAX_FILE, Result};
use crate::repository::{Finding, git_output};
use std::collections::{BTreeMap, HashSet};
use std::ops::RangeInclusive;
use std::path::Path;

const MAX_DIFF: usize = 8 * 1024 * 1024;
const MAX_PATHS_WITH_FINDINGS: usize = 512;

pub fn retain(root: &Path, base: &str, head: &str, findings: &mut Vec<Finding<'_>>) -> Result<()> {
    if git_output(root, &["cat-file", "-t", base], 32)? != b"commit\n" {
        return Err("--changed-since must name a commit".into());
    }
    let names = git_output(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--name-only",
            "-z",
            base,
            head,
            "--",
        ],
        MAX_DIFF,
    )?;
    let paths: HashSet<_> = names.split(|byte| *byte == 0).collect();
    let mut candidates = BTreeMap::new();
    for finding in findings.iter() {
        if finding.span.is_some() && paths.contains(finding.path.as_bytes()) {
            candidates
                .entry(finding.path.clone())
                .or_insert_with(Vec::new);
        }
    }
    if candidates.len() > MAX_PATHS_WITH_FINDINGS {
        return Err(format!(
            "changed-line check has over {MAX_PATHS_WITH_FINDINGS} changed files with findings; narrow the selected rules"
        ));
    }

    let mut bytes_remaining = MAX_DIFF;
    for (path, eligible) in &mut candidates {
        let diff = git_output(
            root,
            &[
                "--literal-pathspecs",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--color=never",
                "--text",
                "--unified=0",
                "--no-indent-heuristic",
                "--diff-algorithm=myers",
                "--inter-hunk-context=0",
                base,
                head,
                "--",
                path,
            ],
            bytes_remaining,
        )?;
        bytes_remaining -= diff.len();
        for line in diff
            .split(|byte| *byte == b'\n')
            .filter(|line| line.starts_with(b"@@ "))
        {
            if let Some(range) = hunk(line)? {
                eligible.push(range);
            }
        }
    }

    let mut kept = Vec::with_capacity(findings.len());
    let mut last_path = String::new();
    let mut newlines = Vec::new();
    for finding in findings.drain(..) {
        let Some(span) = finding.span else {
            if paths.contains(finding.path.as_bytes()) {
                kept.push(finding);
            }
            continue;
        };
        let Some(ranges) = candidates
            .get(&finding.path)
            .filter(|ranges| !ranges.is_empty())
        else {
            continue;
        };
        if last_path != finding.path {
            let target = format!("{head}:{}", finding.path);
            let bytes = git_output(root, &["cat-file", "blob", &target], MAX_FILE)?;
            newlines.clear();
            newlines.extend(
                bytes
                    .iter()
                    .enumerate()
                    .filter_map(|(index, byte)| (*byte == b'\n').then_some(index)),
            );
            last_path.clone_from(&finding.path);
        }
        let first = finding.location.line;
        // Spans are half-open; when the final byte is a newline, it still
        // belongs to the preceding line. Empty spans belong to their start.
        let last_byte = span.end.saturating_sub(1).max(span.start);
        let last = newlines.partition_point(|offset| *offset < last_byte) + 1;
        let pos = ranges.partition_point(|range: &RangeInclusive<usize>| *range.end() < first);
        if ranges.get(pos).is_some_and(|range| *range.start() <= last) {
            kept.push(finding);
        }
    }
    *findings = kept;
    Ok(())
}

fn hunk(line: &[u8]) -> Result<Option<RangeInclusive<usize>>> {
    let range = line
        .split(|b| *b == b' ')
        .nth(2)
        .and_then(|part| part.strip_prefix(b"+"))
        .and_then(|part| std::str::from_utf8(part).ok())
        .ok_or("invalid head range in Git diff")?;
    let (start, count) = range.split_once(',').unwrap_or((range, "1"));
    let start = start
        .parse::<usize>()
        .map_err(|_| "invalid head start in Git diff")?;
    let count = count
        .parse::<usize>()
        .map_err(|_| "invalid head count in Git diff")?;
    if count == 0 {
        return Ok(None);
    }
    let end = start
        .checked_add(count - 1)
        .ok_or("head range overflow in Git diff")?;
    if start == 0 {
        return Err("invalid zero start for a nonempty head range".into());
    }
    Ok(Some(start..=end))
}
