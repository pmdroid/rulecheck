//! Experimental exact-commit check with an externally trusted policy artifact.
//! Not an installed subcommand. See docs/examples/packed-check.md.
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

const MAX_PACKED_BYTES: u64 = 8 * 1024 * 1024;
const MAX_POLICY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Packed {
    version: u8,
    policy_commit: String,
    evaluator_version: String,
    policy: String,
}

fn full_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn require_commit(root: &str, sha: &str) -> Result<(), String> {
    let got = Command::new("git")
        .args(["--no-replace-objects", "-C", root, "cat-file", "-t", sha])
        .output()
        .map_err(|e| e.to_string())?;
    if got.status.success() && got.stdout == b"commit\n" {
        Ok(())
    } else {
        Err(format!("{sha} is not an available commit"))
    }
}

fn check(args: &[String]) -> Result<u8, String> {
    let [
        evaluator,
        root,
        head,
        policy_commit,
        artifact,
        pinned_digest,
    ] = args
    else {
        return Err(
            "usage: packed_check EVALUATOR ROOT HEAD POLICY_COMMIT ARTIFACT PINNED_SHA256".into(),
        );
    };
    if !Path::new(evaluator).is_absolute() || !full_sha(head) || !full_sha(policy_commit) {
        return Err("use an absolute trusted evaluator and full commit IDs".into());
    }
    let mut bytes = Vec::new();
    File::open(artifact)
        .map_err(|e| e.to_string())?
        .take(MAX_PACKED_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_PACKED_BYTES {
        return Err("compiled policy artifact is too large".into());
    }
    if format!("{:x}", Sha256::digest(&bytes)) != *pinned_digest {
        return Err("compiled policy artifact does not match trusted digest".into());
    }
    let bundle: Packed = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if bundle.version != 1 || bundle.policy_commit != *policy_commit {
        return Err("compiled policy artifact belongs to a different policy commit".into());
    }
    require_commit(root, head)?;
    require_commit(root, policy_commit)?;
    let version = Command::new(evaluator)
        .arg("--version")
        .output()
        .map_err(|e| e.to_string())?;
    if !version.status.success()
        || std::str::from_utf8(&version.stdout)
            .map_err(|e| e.to_string())?
            .trim_end()
            != bundle.evaluator_version
    {
        return Err("compiled policy artifact targets a different evaluator version".into());
    }
    let policy = bundle.policy.as_bytes();
    if policy.len() > MAX_POLICY_BYTES {
        return Err("compiled policy exceeds evaluator limits".into());
    }
    let mut child = Command::new(evaluator)
        .args([
            "check", "--root", root, "--commit", head, "--format", "json",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let written = child.stdin.take().expect("piped stdin").write_all(policy);
    let status = child.wait().map_err(|e| e.to_string())?;
    written.map_err(|e| e.to_string())?;
    Ok(match status.code() {
        Some(0) => 0,
        Some(1) => 1,
        _ => 2,
    })
}

fn main() -> ExitCode {
    match check(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("packed_check: {e}");
            ExitCode::from(2)
        }
    }
}
