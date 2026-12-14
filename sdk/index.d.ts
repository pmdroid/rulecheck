export interface Location {
  line: number;
  column: number;
}

/**
 * Selects nodes of one named kind from the parser associated with the language. "typescript" parses .ts, .mts and .cts files
 * with the TypeScript grammar and .tsx files with the TSX grammar. "rust" parses .rs files,
 * "go" parses .go files and "python" parses .py and .pyi files with that language's grammar.
 * Names are the grammar's named node kinds and fields, checked when the policy loads. Rust has
 * no single comment kind: use "line_comment" or "block_comment".
 */
export interface Selector {
  language: "typescript" | "rust" | "go" | "python";
  /** Optional assertion: TypeScript requires "oxc", Python "ruff", Go "gaijin", and Rust "tree-sitter". */
  backend?: "tree-sitter" | "gaijin" | "oxc" | "ruff";
  /** Named node kind to report, such as "comment". */
  node: string;
  /**
   * Keep only nodes with an ancestor of one of `kinds`. With `field`, the node must also sit
   * within that ancestor's `field` child, such as the `body` of a function.
   */
  inside?: { kinds: readonly string[]; field?: string };
  /** Drop a node whose source text contains a literal or matches a Rust regex. */
  ignore?: readonly { kind: "literal" | "regex"; value: string }[];
  /**
   * `"all"` opts the rule in to counting: `rulecheck check --all-matches`, baselines and
   * `expectAll` fixtures see every selected node once, and distinct nodes with the same byte
   * range count once. Nested nodes that start at the same place are separate findings at one
   * location, so `expectAll` repeats it. Without `matches` the rule reports one finding per file
   * and cannot be counted or recorded in a baseline.
   */
  matches?: "all";
  /** Check a quoted TypeScript module specifier against a repository-relative target glob. */
  reference?: { kind: "relative-import"; forbid: string; message?: string };
  /** If a selected node contains `when`, require a matching descendant in that same scope. */
  condition?: {
    when: NodeFieldTest;
    require: NodeFieldTest;
    /** Further nested node kinds that own their own descendants. The selected kind is implicit. */
    stopAt: readonly string[];
    /** Captures the selected node's named field as {node} for the message. */
    captureField?: string;
    message?: string;
  };
}

export interface NodeFieldTest {
  node: string;
  field: string;
  equals: string;
}

/**
 * Skips an in-scope file whose first `firstBytes` bytes (1 to 65536) contain a literal or match
 * a Rust regex, such as a generated-file header. It runs after `paths`, `exclude` and
 * `excludeSets`, in checks and fixtures alike. A file Rulecheck cannot read is never skipped.
 */
export interface SkipIfContent {
  kind: "literal" | "regex";
  value: string;
  firstBytes: number;
}

/**
 * Skips a text rule's match that lies wholly inside one of `contexts`, as parsed by a pinned
 * grammar. "typescript" parses .ts, .mts and .cts files, and .tsx with the TSX grammar: "comment"
 * covers line and block comments, and "string" covers quoted strings and the literal parts of
 * template strings, not their `${...}` substitutions. "bash" parses .sh and .bash files:
 * "comment" covers `#` comments, and "string" covers `'...'`, `$'...'` and the literal parts of
 * `"..."`, not the expansions or `$(...)` inside. Heredoc bodies are never skipped. "go" parses
 * .go files: "comment" covers line and block comments except directives (`//go:build`,
 * `//go:generate`, `// +build`, `//line`, `//export`, any `//name:arg`), which are reported, and
 * "string" covers interpreted, raw and rune literals, struct tags included. "python" parses .py
 * and .pyi files: "comment" covers `#` comments, and "string" covers every string literal,
 * bytes, raw, triple-quoted and docstrings included, but only the literal parts of f-strings and
 * t-strings: their `{...}` interpolations are code. Each match is judged on its own, so a skipped
 * one never hides a later match. When the pattern matches in a file the grammar does not cover
 * or cannot parse, or one with a construct the grammar reads differently from the language (see
 * the authoring guide), the match cannot be classified and the check exits 2.
 */
export interface IgnoreInside {
  language: "typescript" | "bash" | "go" | "python";
  contexts: readonly ("comment" | "string")[];
}

/**
 * A named, reusable list of exclusion globs in `.rulecheck/sets/<name>.set.ts`. Rules refer to
 * it with `excludeSets: ["<name>"]`. Rulecheck reads it as static data from the same worktree or
 * commit as the rules; nothing in it runs. `include` adds other sets' globs.
 */
export interface GlobSet {
  version: 1;
  globs: readonly string[];
  include?: readonly string[];
}

/**
 * Keeps only the `each` entries that are mappings whose `key` holds a scalar equal to `equals`,
 * or matching the Rust regex `matches`. An entry without that key, or with a mapping or a
 * sequence there, is left out.
 */
export type StructureWhere =
  | { key: string; equals: string; matches?: never }
  | { key: string; matches: string; equals?: never };

/**
 * One step of a structure path. `key` selects a mapping value by its key text, `index` a
 * zero-based sequence item, and `each` every value of a mapping or every item of a sequence,
 * optionally filtered with `where`. A step that does not fit the node selects nothing.
 *
 * `descendant` selects the value of every mapping entry whose key text is exactly the name, in
 * the current node itself and at any depth below it, through mappings and sequences. So
 * `{ descendant: "containers" }` finds a direct `containers` key as `{ key: "containers" }`
 * does, and also one nested at any depth. A match nested inside another match is selected too,
 * each match once and in source order. The name is one exact key, never a wildcard or a
 * pattern. An alias or a `<<` merge key anywhere in the searched nodes cannot be judged.
 */
export type StructurePathSegment =
  | { key: string }
  | { index: number }
  | { each: "mapping" | "sequence"; where?: StructureWhere }
  | { descendant: string };

/** One concrete step of a "has-path" assertion: a mapping key or a zero-based sequence index. */
export type StructureRelativeSegment = { key: string } | { index: number };

/**
 * What a structured rule asserts about the nodes its path selects, in each YAML document.
 * "present" reports a document where the path selects nothing. Every other assertion reports
 * each selected node that breaks it, so a missing path reports nothing for them; pair it with
 * a "present" rule when the container itself is required. Scalars compare by their text after
 * unquoting. "has-path" walks `path` from each selected node on its own. "matches" tests a
 * scalar's text with a Rust regex, and "not-matches" reports a scalar whose text it matches,
 * at the first match. "exact-keys" wants a mapping with exactly `keys`, in any
 * order. "contains" wants a sequence with a scalar item of text `value`. A selected node of the
 * wrong kind is a finding for these four and for "not-matches".
 */
export type StructureAssert =
  | { kind: "present" }
  | { kind: "absent" }
  | { kind: "equals"; value: string }
  | { kind: "not-equals"; value: string }
  | { kind: "has-key"; key: string }
  | { kind: "has-path"; path: readonly StructureRelativeSegment[] }
  | { kind: "matches"; pattern: string }
  | { kind: "not-matches"; pattern: string }
  | { kind: "exact-keys"; keys: readonly string[] }
  | { kind: "contains"; value: string };

/**
 * A JSON scalar a rule compares with. JSON keeps types: a string matches only a JSON string
 * with that decoded text, `true` or `false` only that boolean, and `null` only null. A JSON
 * number never equals a value and never matches a regex, because Rulecheck does not coerce it.
 */
export type JsonScalar = string | boolean | null;

/** A `where` filter over JSON: like {@link StructureWhere}, with a typed `equals`. */
export type JsonStructureWhere =
  | { key: string; equals: JsonScalar; matches?: never }
  | { key: string; matches: string; equals?: never };

/** One step of a JSON structure path: like {@link StructurePathSegment}, with a typed `where`. */
export type JsonStructurePathSegment =
  | { key: string }
  | { index: number }
  | { each: "mapping" | "sequence"; where?: JsonStructureWhere }
  | { descendant: string };

/**
 * The assertions of {@link StructureAssert} over JSON, where `equals`, `not-equals` and
 * `contains` take a typed {@link JsonScalar}. "matches" and "not-matches" test JSON strings
 * only, so "not-matches" passes a number, boolean or null.
 */
export type JsonStructureAssert =
  | { kind: "present" }
  | { kind: "absent" }
  | { kind: "equals"; value: JsonScalar }
  | { kind: "not-equals"; value: JsonScalar }
  | { kind: "has-key"; key: string }
  | { kind: "has-path"; path: readonly StructureRelativeSegment[] }
  | { kind: "matches"; pattern: string }
  | { kind: "not-matches"; pattern: string }
  | { kind: "exact-keys"; keys: readonly string[] }
  | { kind: "contains"; value: JsonScalar }
  | { kind: "equals-key-template"; keyPattern: string; valueTemplate: string; valuePath?: readonly StructureRelativeSegment[]; requireMatch?: boolean; message?: string };

/**
 * Reads .yml and .yaml files as YAML without executing or expanding anything. A file that
 * does not parse or has a duplicate key, and a path that reaches an alias or a `<<` merge
 * key, cannot be judged.
 */
export interface YamlStructure {
  format: "yaml";
  path: readonly StructurePathSegment[];
  assert: StructureAssert;
}

/**
 * Reads .json files as strict RFC 8259 JSON: no comments, trailing commas, byte order mark or
 * trailing content. Keys and strings compare after decoding escapes. A file that does not
 * parse, or has a duplicate key after decoding, cannot be judged.
 */
export interface JsonStructure {
  format: "json";
  path: readonly JsonStructurePathSegment[];
  assert: JsonStructureAssert;
}

/** A structured rule's format, path and assertion. */
export type Structure = YamlStructure | JsonStructure | HclStructure;

/** Numeric HCL rule values must be safe integers. */
export type HclScalar = JsonScalar | number;

export type HclStructurePathSegment =
  | Exclude<JsonStructurePathSegment, { each: string }>
  | { each: "mapping" | "sequence"; where?: JsonStructureWhere | { key: string; equals: number; matches?: never } };

export type HclStructureAssert =
  | Exclude<JsonStructureAssert, { kind: "equals-key-template" | "equals" | "not-equals" | "contains" }>
  | { kind: "equals" | "not-equals" | "contains"; value: HclScalar };

/**
 * Reads static .tf, .tfvars and .hcl files. Paths through jsonencode({ ... }) and
 * jsonencode([ ... ]) see the original object or array. Fixed template text can
 * settle comparisons. A check that still needs an unknown value exits 2.
 */
export interface HclStructure {
  format: "hcl";
  path: readonly HclStructurePathSegment[];
  assert: HclStructureAssert;
}

/**
 * Where a consistency scope takes its values from in each of its files.
 *
 * - A string is a Rust regex over the file's text with exactly one capture group around the
 *   value; use `(?m)` for `^` and `$` at line boundaries.
 * - `from: "path"` is a Rust regex over the file's repository-relative path with exactly one
 *   capture group, such as `"^features/([^/]+)/definition\\.yml$"`. It must match every file in
 *   the scope. The file is not read, and findings point at line 1, column 1.
 * - `from: "yaml"` walks a structure path in every document of a .yml or .yaml file.
 *   `take: "key"` takes the mapping key that selected each node, so the path ends in a `key`,
 *   `each: "mapping"` or `descendant` segment; `take: "value"` takes each selected scalar's text. A file that
 *   does not parse, or a selected mapping or sequence where a scalar is taken, cannot be judged.
 * - `from: "hcl"` takes keys or fully known string values from static HCL.
 *   Unresolved expressions and partial strings cannot supply a value.
 * - `from: "json"` walks a structure path in a .json file read as strict JSON, like a
 *   {@link JsonStructure}. `take: "key"` takes mapping keys and `take: "value"` takes JSON
 *   strings, both exactly as decoded and never trimmed. `where` keeps JSON types.
 *
 * Values from every extract compare as text. A YAML scalar is untyped text, so YAML `true` is the
 * text "true". A JSON extract never turns a boolean, null or number into text: selecting one,
 * or an empty or whitespace-padded string, cannot be judged. A missing key selects nothing,
 * which is not null. A JSON extract with `subset` proves that a key or string is present, not
 * what any other field under that key holds.
 */
export type ConsistencyExtract =
  | string
  | { from: "path"; pattern: string }
  | { from: "yaml"; path: readonly StructurePathSegment[]; take: "key" | "value" }
  | { from: "json"; path: readonly JsonStructurePathSegment[]; take: "key" | "value" }
  | { from: "hcl"; path: readonly HclStructurePathSegment[]; take: "key" | "value" };

/**
 * One named scope of a consistency rule: files inside the rule's `paths` that also match these
 * `paths` and no `exclude` glob. Regex, path and YAML values are trimmed of surrounding
 * whitespace and empty ones are dropped; JSON values are taken as decoded. A repeated value
 * counts once.
 */
export interface ConsistencyScope {
  /** Lowercase letters, digits, hyphens and slashes; shown in findings. */
  name: string;
  paths: readonly string[];
  exclude?: readonly string[];
  extract: ConsistencyExtract;
}

/**
 * `same-values` reports each value found in one scope but not the other. `subset` reports each
 * value of `left` that `right` lacks, at its first occurrence; extra values in `right` pass.
 * `path-exists` reports
 * each value of `source` that does not resolve to a regular file of the rule's inventory (its
 * `paths`, `exclude` and `excludeSets`). References resolve lexically from the repository root
 * (`base: "root"`) or the referencing file's directory (`base: "file"`); one that is absolute
 * or climbs above the root is reported as escaping the repository.
 */
export type Consistency =
  | { form: "same-values"; left: ConsistencyScope; right: ConsistencyScope }
  | { form: "subset"; left: ConsistencyScope; right: ConsistencyScope }
  | { form: "path-exists"; source: ConsistencyScope; base: "root" | "file" };

/** A consistency fixture: a synthetic inventory and every finding the rule reports on it. */
export interface ConsistencyFixture {
  files: readonly { path: string; content?: string }[];
  /** Ordered by path, then line and column. An empty list expects none. */
  expectFindings: readonly { path: string; line: number; column: number }[];
}

interface RuleFields {
  id: string;
  /** Positive, case-sensitive repository-relative globs. A file is in scope when any entry matches. */
  paths: readonly string[];
  /** Optional globs removed from `paths`. A file matching any entry is out of scope for checks and fixtures. */
  exclude?: readonly string[];
  /** Optional names of sets in .rulecheck/sets whose globs are added to `exclude`. */
  excludeSets?: readonly string[];
  remediation: string;
  /**
   * Optional link to the review finding that motivated the rule: an https:// URL of at most
   * 2048 characters. Matching ignores it and findings don't show it. Rulecheck releases
   * before provenance support reject policies that use it.
   */
  provenance?: { finding: string };
  /**
   * Optional stable labels for coverage reports, such as an architecture decision record
   * ("adr/0007") or a domain ("domain/billing"): 1 to 16 distinct tags of at most 64
   * lowercase letters, digits, hyphens and slashes, shaped like a rule ID. Matching,
   * fixtures and findings ignore them; `rulecheck list --format json` reports them sorted.
   * Rulecheck releases before tag support reject policies that use them.
   */
  tags?: readonly string[];
}

/**
 * A text fixture asserts either the first match with `expect` (null for none), or every match
 * with `expectAll`: the locations that `rulecheck check --all-matches` reports for the content,
 * in ascending order. An empty `expectAll` expects no match.
 */
export type TextFixture = { path: string; content: string } & (
  | { expect: Location | null; expectAll?: never }
  | { expectAll: readonly Location[]; expect?: never }
);

export type Rule = RuleFields & (
  | {
      kind: "text";
      pattern: { kind: "literal" | "regex"; value: string };
      /**
       * Makes the rule conditional: a file where `pattern` matches must also contain this text
       * somewhere. Findings point at the `pattern` matches, and a file that matches `requires`
       * anywhere reports none of them. A regex that can match empty text is refused.
       */
      requires?: { kind: "literal" | "regex"; value: string };
      ignoreInside?: IgnoreInside;
      skipIfContent?: SkipIfContent;
      /**
       * Optional per-finding detail for a regex pattern: plain text with `{name}` references to
       * the pattern's named groups, such as `"{key} is set to {value}"`, and `{{` or `}}` for a
       * literal brace. Every reference must name a group. Findings report the rendered text in
       * `message` beside the fixed `remediation`; captured text is never evaluated.
       */
      message?: string;
      fixtures: readonly TextFixture[];
    }
  | {
      kind: "syntax";
      selector: Selector;
      skipIfContent?: SkipIfContent;
      /** `expectAll` needs `selector.matches: "all"`; the builder and evaluator refuse it otherwise. */
      fixtures: readonly TextFixture[];
    }
  | {
      kind: "structured";
      structure: Structure;
      fixtures: readonly TextFixture[];
    }
  | {
      kind: "forbidden-path";
      /**
       * Optional globs for files that show the guarded area exists, such as a file that always
       * sits next to the forbidden one. When no file matches any anchor, the check exits 2
       * instead of passing, because the area moved or vanished. Without anchors, no matching
       * forbidden path is a pass. An anchor must not match a fixture that expects a finding.
       */
      anchors?: readonly string[];
      skipIfContent?: never;
      fixtures: readonly { path: string; expect: Location | null }[];
    }
  | {
      kind: "consistency";
      consistency: Consistency;
      skipIfContent?: never;
      fixtures: readonly ConsistencyFixture[];
    }
);

export declare function defineRule(rule: Rule): Rule;
export declare function defineGlobSet(set: GlobSet): GlobSet;
