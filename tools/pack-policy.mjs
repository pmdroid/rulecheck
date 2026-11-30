// Compile a committed ruleset into a prototype artifact. The digest printed
// on stderr must reach the scanner through a trusted channel.
import { createHash } from "node:crypto";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { isAbsolute } from "node:path";

const [root, policyCommit, evaluator, ...extra] = process.argv.slice(2);
try {
  if (extra.length || !root || !/^([0-9a-f]{40}|[0-9a-f]{64})$/.test(policyCommit) || !evaluator || !isAbsolute(evaluator)) {
    throw new Error("usage: pack-policy.mjs ROOT POLICY_COMMIT ABSOLUTE_TRUSTED_EVALUATOR");
  }
  const run = (bin, args) => {
    const result = spawnSync(bin, args, { encoding: "utf8", maxBuffer: 4 * 1024 * 1024 });
    if (result.status !== 0) throw new Error(result.stderr || result.error || "command failed");
    return result.stdout;
  };
  if (run("git", ["--no-replace-objects", "-C", root, "cat-file", "-t", policyCommit]) !== "commit\n") {
    throw new Error("policy commit must name a commit object");
  }
  const builder = fileURLToPath(new URL("./build.mjs", import.meta.url));
  const policy = run(process.execPath, [builder, "--root", root, "--commit", policyCommit]);
  JSON.parse(policy);
  const evaluatorVersion = run(evaluator, ["--version"]).trimEnd();
  const packed = JSON.stringify({ version: 1, policyCommit, evaluatorVersion, policy }) + "\n";
  process.stdout.write(packed);
  process.stderr.write(createHash("sha256").update(packed).digest("hex") + "\n");
} catch (error) {
  console.error(error.message);
  process.exitCode = 2;
}
