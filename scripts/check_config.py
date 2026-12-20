#!/usr/bin/env python3
"""Mechanical acceptance checks for the code-generation config tree (.code-generation-config/).

The checks are the ones `stack/_blueprints/GENERATION.md` section 7 defines:

  toml-parse       every TOML file parses and holds no TOML 1.1-only construct
  citations        every inherit_from / must_read entry is a .toml path that resolves
  comment-refs     every comment_structure_ref resolves to an existing folder
  rule-ids         rule_id values are unique per folder; no target reuses a _cross_target rule_id
  compliance-rows  every compliance-prompt row maps to a rule file; every rule_id has a row
  literal-names    no literal project, forbidden other-product or provider name outside config/
                   and the grep lists that _cross_target names
  includes         every [[sections]] include entry resolves
  mirrors          shared/_template mirrors modules/_template where the blueprint keeps a mirror
  registry         every folder at the config root is a registered target; the target registry
                   (stack/_cross_target/folder-structures/repo.toml [targets]) is well formed and its
                   roots, tree, edges, fan-out and CI jobs agree; a repo-root script matches its
                   stack/repo-scripts copy
  scopes           every _cross_target rule names every registered target in binds or excludes,
                   with cited reasons; inner scopes and coverage tables agree with them
  product-words    a published stack file contains no word of product/vocabulary.toml (its
                   CamelCase [words] entry, a SCREAMING_SNAKE/snake_case [forms] spelling, a
                   [patterns] match, a manifest module name in a module-name position or a
                   case-insensitive [phrases] hard phrase; a [phrases] entry carrying a regex
                   metacharacter is used as written). A phrase's words may be joined as
                   camelCase or separated by one line-internal run of spaces, tabs or punctuation
                   ("-", "_", ".", "/", a Markdown backtick or asterisk run, any other
                   punctuation), and its last word may carry the plural or possessive endings
                   s, es, 's or ies; whole-word boundaries stay on the outside of the phrase.
                   The same phrase matcher scans every path segment of every published file's
                   relative name (a hit is reported as `<path>: file name`); file content is read
                   with errors="replace" so an invalid-UTF-8 file is still scanned, and a file with
                   a NUL byte in the first 8 KiB is left out of the content scan and counted in a
                   note. [phrases] weak words are only counted. A [phrases] table with an empty
                   hard list (or no [phrases] table) prints a note that the phrase scan had no hard
                   phrases and does not fail: an app may have none. The scan covers the generated
                   target folders, the blueprints, STACK.md, templates/, repo-scripts/ and every
                   other published stack file; stack/scripts/ is the checker's own input and
                   stack/examples/ is a different product, so both are outside this check (check
                   18 runs the example with its own vocabulary); clean_targets.txt still selects
                   target-level report mode. Exemptions in PRODUCT_WORD_EXEMPTIONS are per
                   occurrence: a row (path, term, fragment, reason) covers only the hits of its
                   term that lie inside an occurrence of its fragment on that line, a second
                   occurrence elsewhere on the line still fails, and a row that covers no hit in
                   a run is reported as "unused exemption". Two code guards scan every stack file
                   outside stack/examples/<name>/ (the _blueprints/ history included): an app
                   registry code the stack rule does not own (S-59), and a code-shaped literal
                   that no stack rule, worked example or [local_codes] table owns, with
                   [unknown_code_fixture] the one exception. Apps must supply a vocabulary.
                   The manifest and code guards run independently of that file.
  manifest         product/product.toml parses; every module row names a target in [targets]
                   active, a phase (1 or 2), at least one known feature id and layers that exist
                   in that target's folder-structures. Phase-1 modules implement only phase-1
                   features and together cover every phase-1 feature.
                   (name, target) is unique; [targets] active names only active registry rows
                   and always _cross_target; every target it names has a module row or an
                   exemption row with a reason; a registry target it does not name is skipped;
                   every literal product/... path written in a generated file of a listed target
                   resolves
  ledger           every L-id is in exactly one of the two ledgers, S-/P- ids are unique, a
                   P-row that says "fills L-n" names a stack row, and every citation in product/
                   names a row of either ledger. Stack files, including reusable templates,
                   may cite only stack rows.
  data-refs        every [data] path of a generated target rule (the _cross_target arbiter
                   included) resolves under product/, and every key the rule lists as required is
                   present at its dotted path in the referenced product file
  overrides        every product/overrides/<target>/<path> file mirrors a valid stack path shape
                   of an active target, carries a rule_id unique within that target, and has a
                   row in product/compliance/<target>.md (split record §2.4, check 15)
  confirm-markers  every live [confirm] marker in stack/** and product/** outside the blueprints,
                   STACK.md, stack/templates/onboarding.toml and the two ledgers cites a ledger
                   row; the row exists and is confirm-later, and a stack file cites no P-n row
                   (GENERATION.md section 5, DECISIONS.md section 1)
  fill-markers     no [fill] marker is left in the app's config/** or product/** (the marker is
                   case-insensitive); every file under stack/templates/ (onboarding.toml aside)
                   is listed in exactly one [[steps]] row of stack/templates/onboarding.toml,
                   the row exists, no file is listed twice, every path is canonical and stays
                   inside the plan's root, and every after link names an existing earlier step
                   (STACK.md, "Markers: [fill] and [confirm]")
  examples         stack/examples/ holds at least one example, and every folder under it passes
                   checks 1-17 with that folder as the app root, with the other examples' app
                   layers out of the scan; a failure names the example, the check and the
                   message, and the check never recurses into itself
  declarations     every type name in a type position of a code-structure template or design-rule
                   snippet is declared by a template of the same target, a target it may depend
                   on (the arbiter resolves against the targets its rule binds), _cross_target's
                   contract folder structures, the stack's worked example
                   data, or a group of stack/scripts/declarations_allow.toml; a static call on a
                   PascalCase receiver (`X.member(`) is a type position in Swift, Kotlin,
                   TypeScript and Python, while a TypeScript namespace import and a Python
                   module import bind a module, never a type; every
                   class/struct/actor implements the protocol/interface it names; every
                   Kotlin/Swift constructor label and every member access whose receiver type is
                   explicit names a declared member. Wrong examples are excluded; excerpts are
                   exempt from the conformance check only; {token} placeholders become
                   Placeholder and are skipped. The stack is judged only against the stack's own
                   worked-example data, never the app root's. Any finding fails the check.

A target folder with no files, or a registered target with no folder, is reported as "not
generated yet" and skipped. A reference into such a folder is reported as pending, not as a
failure, until that folder is generated. Before _cross_target is generated, a built-in list of
the six target folders stands in for the registry.

The script is read-only: it reads files under the config root and, with --app-root, under the app
root, and never writes, creates or deletes anything. The app root may live outside the config
root; every path read through the onboarding plan or through app data stays inside the root that
owns it. It needs Python 3.11 or later (for the standard tomllib module) and nothing outside the
standard library.

Usage, from the repo root:
    python3 .code-generation-config/stack/scripts/check_config.py [--config-root PATH] [--stack-root PATH] [--app-root PATH] [--all]
    python3 .code-generation-config/stack/scripts/check_config.py [--config-root PATH] [--stack-root PATH] [--app-root PATH] --todo
    python3 .code-generation-config/stack/scripts/check_config.py [--config-root PATH] [--stack-root PATH] --binds ID

--stack-root points directly at the stack directory (e.g. a cached S-67 checkout or a standalone
stack checkout `.`), overriding `<config-root>/stack/`. --app-root reads config/ and product/ from
PATH instead of the config root; without --stack-root, stack/ still comes from the config root.
PATH may live outside the config root: it is how check 18 runs a worked example and how a reviewer
checks an app that keeps its layers elsewhere. Check 19 always reads the stack's worked example
data (stack/examples/library/product/) for the stack files it scans, so its findings never change
with --app-root.

--todo prints the ordered fill list from stack/templates/onboarding.toml (missing copies and
[fill] lines, per step, for the targets product/product.toml [targets] active names), then runs
all 19 checks (check 18 included) and prints every failure under the step of the app file it
names; failures that name no file of this app's plan, check 18's included, go under a final
"other checks" group. A step whose needs_targets are all absent from [targets] active is skipped
in the fill list: each existing app copy it owns is one `delete:` item, and a per-target sample
block for an unlisted target is one `delete:` item for its line range. It ends with one summary
line saying how many of the 19 checks passed. --binds prints, instead of the checks, every scope that binds
the registered target ID, every exclusion of it with its reason, and the coverage cells it owes
(_cross_target.md section 7.2.1).

Exit status: 0 when every check passes and --todo finds nothing left, 1 when at least one check
fails or --todo finds work, 2 on a usage or environment error (bad flags, Python older than 3.11,
config root or app root not found, a missing or malformed onboarding.toml). A TOML parse error in
the app layer is content (check 1), not a usage error.
"""

from __future__ import annotations

import sys

MIN_PYTHON = (3, 11)

if sys.version_info < MIN_PYTHON:
    sys.stderr.write(
        "check_config.py needs Python %d.%d or later: it reads TOML with the standard tomllib "
        "module, which this interpreter (Python %d.%d) does not have. Run it with a newer "
        "python3, for example: /opt/homebrew/bin/python3 "
        ".code-generation-config/stack/scripts/check_config.py\n"
        % (MIN_PYTHON + tuple(sys.version_info[:2]))
    )
    sys.exit(2)

import argparse  # noqa: E402  (imported after the version guard on purpose)
import ast  # noqa: E402
import builtins  # noqa: E402
import io  # noqa: E402
import json  # noqa: E402
import operator  # noqa: E402
import os  # noqa: E402
import re  # noqa: E402
import stat  # noqa: E402
import tokenize  # noqa: E402
import tomllib  # noqa: E402
import unicodedata  # noqa: E402
from contextlib import contextmanager  # noqa: E402
from decimal import Decimal  # noqa: E402
from pathlib import Path  # noqa: E402
from urllib.parse import urlparse  # noqa: E402

# ---------------------------------------------------------------------------
# Layout facts (README.md, stack/_blueprints/GENERATION.md)
# ---------------------------------------------------------------------------

CONFIG_DIR_NAME = ".code-generation-config"
# A root-anchored path starts with the config folder's name and resolves from the repo root.
ROOT_ANCHOR = CONFIG_DIR_NAME + "/"
ROOT_ANCHORS = (".hachi/", ROOT_ANCHOR)
ROOT_PATTERN = "|".join(map(re.escape, ROOT_ANCHORS))
OVERRIDE_ANCHORS = tuple(anchor + "product/overrides/" for anchor in ROOT_ANCHORS)

# Layout: config/ and product/ are per-app and stay at the config root. Every other
# config-relative path (the target folders, stack/_blueprints/ and stack/scripts/) belongs to the reusable
# stack layer under STACK_DIR (split step 2). A logical path here never carries the prefix;
# layer_path() adds it once.
STACK_DIR = "stack"
PRODUCT_DIR = "product"
CONFIG_DIR = "config"
# The bootstrap plan and the worked example live in the stack layer (see STACK.md). Both are
# read from --config-root; --app-root moves only config/ and product/.
TEMPLATES_DIR = "templates"
ONBOARDING_FILE = TEMPLATES_DIR + "/onboarding.toml"
EXAMPLES_DIR = "examples"
# The stack's copies of the repo-root scripts an app runs. A new app copies them from here
# (STACK.md, "Bootstrap for a new app"), and check 9 keeps each root copy byte-identical.
REPO_SCRIPTS_DIR = "repo-scripts"


def layer_path(relative):
    """A config-relative path's physical path after the stack layer prefix is applied.

    config/ and product/ stay at the config root; every other path is in the stack layer. A path
    that already carries STACK_DIR is returned unchanged, so rewriting the root-anchored paths in
    the config files (step 2) does not double the prefix. The single helper every config path and
    target-folder walk goes through."""
    value = str(relative)
    if value.startswith(ROOT_ANCHORS):
        value = value.split("/", 1)[1]
    first = value.split("/", 1)[0]
    if first in (CONFIG_DIR, PRODUCT_DIR):
        return value
    if STACK_DIR and (value == STACK_DIR or value.startswith(STACK_DIR + "/")):
        return value
    return "/".join(part for part in (STACK_DIR, value) if part)


def script_config_root():
    """The config root above this script, accounting for STACK_DIR/scripts/ after step 2."""
    root = Path(__file__).resolve().parent.parent
    for _ in STACK_DIR.split("/") if STACK_DIR else ():
        root = root.parent
    return root


ARBITER = "_cross_target"
# The target folders before the target registry exists. From step 1 on, the active rows of
# REGISTRY_FILE [targets] replace this list (_cross_target.md section 7.1, L-110).
BUILTIN_TARGETS = (ARBITER, "rust-backend", "rust-sdk", "kotlin-sdk", "kotlin-app", "c-lib")
SUBFOLDERS = (
    "folder-structures",
    "design-rules",
    "code-structures",
    "comment-structures",
    "compliance-test-prompts-for-llm-agent",
)
COMPLIANCE_DIR = "compliance-test-prompts-for-llm-agent"
# The product layer's rule overrides and compliance rows (split record §2.4). An
# override is a file under product/overrides/<target>/<same path under the target>; check 15
# validates it, and checks 2, 4, 5, 7 and 10 treat it as part of that target. The compliance
# rows of an override live in product/compliance/<target>.md rather than in the stack prompt.
OVERRIDES_DIR = PRODUCT_DIR + "/overrides"
PRODUCT_COMPLIANCE_DIR = PRODUCT_DIR + "/compliance"

# Targets whose blueprint keeps shared/_template as a mirror of modules/_template: rust-backend
# (the source model), rust-sdk and kotlin-sdk (their sections 7.3 and 7.4). c-lib and kotlin-app
# keep no mirror (their section 7.6), so the mirror check skips them. From step 1 on, the
# registry rows with mirror = true replace this list.
BUILTIN_MIRROR_TARGETS = ("rust-backend", "rust-sdk", "kotlin-sdk")
# Folders that are never targets. config/, product/, stack/ and the history-only _blueprints/
# folder sit at the config root; config_folders() walks stack/, where _blueprints/, scripts/,
# templates/, examples/ and repo-scripts/ live. The root _blueprints/ now holds only
# COORDINATION.md, _audit.md and
# SCAFFOLD_HANDOFF.md, so it is not a target and is never walked as one.
ROOT_NON_TARGET_DIRS = (CONFIG_DIR, PRODUCT_DIR, "stack", "_blueprints")
# examples/ holds the worked product check 18 runs; it is never a target, and check 9 must not
# mistake it for one. Check 6 scans it for literal identity/provider/forbidden names, while
# check 11 excludes stack/examples/ (each example is validated by check 18 with its own vocabulary).
# repo-scripts/ ships the repo-root scripts (check 9 compares each root copy with its stack copy).
# cli/ holds the standalone hachi CLI and MCP server; skills/ holds reusable agent skills (S-67).
STACK_NON_TARGET_DIRS = (
    ".github",
    "_blueprints",
    "scripts",
    "templates",
    EXAMPLES_DIR,
    REPO_SCRIPTS_DIR,
    "cli",
    "skills",
)
NON_TARGET_DIRS = ROOT_NON_TARGET_DIRS + STACK_NON_TARGET_DIRS

# The target registry and the files the scope checks read (_cross_target.md sections 7.1, 7.2.1).
# These are logical config-relative paths: Context.path() applies STACK_DIR through layer_path().
REGISTRY_FILE = ARBITER + "/folder-structures/repo.toml"
INDEX_FILE = ARBITER + "/design-rules/_cross_target_rules.toml"
MONOREPO_LAYOUT_FILE = ARBITER + "/design-rules/organization/monorepo-layout.toml"
# The ledgers a reason may cite, read in order. The stack ledger keeps the L-ids of stack and
# mixed rows; the product ledger holds the moved product rows and the P-n values split out of
# mixed rows. Step 4 adds the product ledger; known_citations() unions the rows of every file that
# exists, and check 13 reads each file separately.
DECISIONS_FILES = ("_blueprints/DECISIONS.md", "product/DECISIONS.md")
REGISTRY_KEYS = ("roots", "languages", "builds", "status", "mirror")
STATUSES = ("active", "later")
# The tables whose rows need a cell per bound language, and of those, the ones whose [coverage]
# must also name a projection per non-Rust language (_cross_target.md sections 6.1, 6.2, 9.2.8,
# 9.2.9).
COVERAGE_FILES = (
    ARBITER + "/comment-structures/_element_map.toml",
    ARBITER + "/comment-structures/_rendering.toml",
    ARBITER + "/design-rules/naming/naming-translation.toml",
    ARBITER + "/design-rules/contracts/shared-vocabularies.toml",
)
PROJECTION_FILES = (ARBITER + "/design-rules/contracts/shared-vocabularies.toml",)
# The scopes whose exclusions must cite a ledger row naming them (_cross_target.md section 7.2.1,
# L-110 (3)); the generated [scope_convention] safety_critical list may add to them, never drop one.
REQUIRED_SAFETY_CRITICAL = (
    "model-opacity",
    "model-opacity:grep_patterns",
    "security-privacy",
    "redaction",
    "cross-workspace-owners",
    "cross-workspace-owners:banned.any_client",
    "cross-workspace-owners:banned.single_client_path",
    "cross-workspace-owners:banned.model_provider",
)
CANONICAL_LANGUAGE = "rust"
COVERAGE_FORMS = ("rows", "keyed")
# Citations a reason may carry: a ledger row (L-n in the stack ledger, S-n or P-n once the ledgers
# split), a decision of _cross_target.md, one of its sections.
LEDGER_CITE = re.compile(r"(?<![A-Za-z0-9])((?:L|S|P)-\d+)(?![0-9])")
# A product row that holds a mixed row's value says "fills L-n" (split record §2.7).
FILLS_CITE = re.compile(r"\bfills?\s+((?:L|S)-\d+)\b", re.I)
DECISION_CITE = re.compile(r"(?<![A-Za-z0-9])D(\d+)(?![0-9])")
SECTION_CITE = re.compile(r"§\s?(\d+(?:\.\d+)*)")
# Check 16: a live [confirm] marker in a generated file. The forms are the bracketed ones of
# GENERATION.md section 5 and DECISIONS.md section 1: [confirm], [confirm, counsel], [confirm with
# X2], [confirm by one cbindgen run; RS-3], plus the parenthesised (confirm) and (confirm, Qn).
# The prose spellings "to confirm" and "must be re-confirmed" stay a blueprint-review item: in
# generated text they are ordinary English, not a marker (GENERATION.md section 5).
CONFIRM_MARKER = re.compile(r"\[confirm\b[^\]]*\]|\(confirm\)|\(confirm,\s*Q\d+\)", re.I)
# Check 17: a live [fill] marker in the app's own config/product copies. The marker is no answer
# at all, distinct from [confirm], which is a chosen value awaiting the owner. The templates
# carry one on every value a new app must answer; the check scans the app layer, never stack/.
# Case-insensitive: [FILL], [Fill] and [ fill ] are the same marker.
FILL_MARKER = re.compile(r"\[\s*fill\s*\]", re.I)
# A template that is a scaffold rather than a required app output: the .gitkeep placeholders and
# product/_blueprints/_template.md (the app copies it to one companion per target). --todo still
# requires the entry in onboarding.toml and reports any [fill] in a copy that exists, but it does
# not report the scaffold itself as missing.
TEMPLATE_SCAFFOLDS = frozenset({"product/_blueprints/_template.md"})
# A per-target sample block in a product template. `# [sample target=<registry id>]` opens it
# and `# [end sample]` closes it; the lines between are the sample rows and comments only an app
# that lists that target needs. --todo skips the lines of a block whose target the app does not
# list and prints one delete item for its line range instead; check 17 still scans the block for
# [fill], so an unlisted target's sample is never an answer. Only product/product.toml and
# product/features/feature-scope.toml carry blocks.
SAMPLE_BEGIN = re.compile(r"^\s*#\s*\[sample\s+target=([A-Za-z0-9_-]+)\]\s*$")
SAMPLE_END = re.compile(r"^\s*#\s*\[end\s+sample\]\s*$")


def sample_blocks(lines):
    """(target, first line, last line) of every paired sample block, both markers included.

    Line numbers are 1-based, so a caller can print the range and delete exactly those lines.
    An unterminated block, or a second begin before the end, is ignored rather than guessed
    at: the markers are a pair, and the template owns their form."""
    blocks = []
    depth = 0
    for number, line in enumerate(lines, 1):
        begin = SAMPLE_BEGIN.match(line)
        if begin is not None:
            depth += 1
            if depth == 1:
                first = number
            target = begin.group(1) if depth == 1 else None
        elif depth and SAMPLE_END.match(line):
            depth -= 1
            if depth == 0 and target is not None:
                blocks.append((target, first, number))
    return blocks


# Folders whose text is commentary, not a generated marker site. Context.rel strips the stack
# prefix, so the stack's own blueprint folder appears as _blueprints/. The checker itself is
# skipped by name: it holds the marker patterns it looks for (L-140).
MARKER_SCAN_EXCLUDED = ("_blueprints/", PRODUCT_DIR + "/_blueprints/")
MARKER_SCAN_SELF = "scripts/check_config.py"
# Documentation that defines the markers is not a marker site: STACK.md and the onboarding plan
# name [confirm] and [fill] to explain them, exactly as the checker holds the patterns it looks
# for (L-140). No generated config lives in either file.
MARKER_SCAN_DOCS = ("STACK.md", ONBOARDING_FILE)
MARKER_LEDGER_EXCLUDED = ("_blueprints/DECISIONS.md", PRODUCT_DIR + "/DECISIONS.md")
# A product path written as prose in a stack file: product/contracts/<target>.toml. A value carrying
# <...>, {...} or * is a template or a token, not a literal path.
PROSE_PRODUCT_PATH = re.compile(
    r"(?<![/A-Za-z0-9_.-])(?:\.hachi/|\.code-generation-config/)?product/[A-Za-z0-9_./{}$*<>-]+"
)
PROSE_PATH_SKIP = ("<", ">", "{", "}", "*")
# The one folder that exists only in the shared code-structures mirror.
SHARED_ONLY_CODE_DIRS = ("dependency_owner",)
MODULES_SEGMENT = "comment-structures/modules/_template/"
SHARED_SEGMENT = "comment-structures/shared/_template/"

# The product layer's blueprint prose, excluded from the scans the way stack/_blueprints/ is
# (Context.rel() sees the stack folder as _blueprints/): blueprint text is commentary, not
# generated config.
PRODUCT_BLUEPRINTS_DIR = PRODUCT_DIR + "/_blueprints"

# Folders the literal-names check does not scan, as Context.rel() sees them (STACK_DIR is already
# stripped): config/ is the source of the tokens, product/ is the product layer (its vocabulary is
# the check-11 input), _blueprints/ is blueprint prose (excluded as project-identity.toml
# [enforcement] excludes it), scripts/ holds this checker and the names it looks for, cli/ holds
# stack CLI tooling, skills/ holds agent MCP setup snippets (which may name AI CLI tools that
# an app lists in providers.toml), and hachi.toml holds the consumer's repo pin URL (S-67).
LITERAL_SCAN_EXCLUDED = (
    CONFIG_DIR,
    PRODUCT_DIR,
    "_blueprints",
    "scripts",
    "cli",
    "skills",
    "hachi.toml",
    "contracts.toml",
)
# Non-config stack tooling/agent-integration folders excluded from stack-wide content scans (S-67).
STACK_TOOLING_DIRS = ("cli", "skills")

# The grep lists _cross_target names. Inside these tables a literal name is the point.
GREP_LIST_TABLES = {
    "_cross_target/design-rules/contracts/model-opacity.toml": ("grep_patterns",),
    "_cross_target/design-rules/naming/project-identity.toml": ("enforcement",),
}
MODEL_OPACITY_FILE = "_cross_target/design-rules/contracts/model-opacity.toml"
# The provider and model word list moved to the product layer in split step 5. The stack rule
# keeps the grep mechanism and names this file in its [data] table.
PROVIDERS_FILE = PRODUCT_DIR + "/contracts/providers.toml"
ARBITER_BLUEPRINT = "_blueprints/_cross_target.md"
# Check 11 inputs: the product vocabulary, the module manifest's names and the per-target enforce
# list. Check 12 reads the manifest and the product feature lock (the stack feature-scope rule
# keeps the mechanism and names the file in its [data] table). Every path goes through
# Context.path(), so a STACK_DIR move takes the clean-target list with scripts/.
VOCABULARY_FILE = PRODUCT_DIR + "/vocabulary.toml"
# Check 11's phrase table: market, language and feature phrases the app's vocabulary lists as
# [phrases] hard and weak. A phrase is matched case-insensitively and whole-word: its words may be
# joined by a camelCase join or separated by one line-internal run of spaces, tabs or punctuation
# ("-", "_", ".", "/", a Markdown backtick or asterisk run, any other punctuation), and its last
# word may carry a plural or possessive ending (s, es, 's, ies for y). Hard hits fail, weak hits are
# only counted. The same matcher also scans every path segment of a published file's name. A
# product vocabulary that predates the table simply has no phrases, and a table with no hard
# phrases prints that the phrase scan had no hard phrases.
VOCABULARY_PHRASES = "phrases"
# The explicit per-line exemptions for a real stack use the phrase scan cannot tell from the app's
# word. Each row is (config-relative path, phrase, the line fragment that makes the use real, why).
# A row covers only the hits of its phrase that lie inside an occurrence of its fragment on that
# line; a second occurrence elsewhere on the line still fails, and a row that covered no hit in a
# run is printed as "unused exemption". There is no directory-wide exemption: only stack/examples/
# (a different product by design) and stack/scripts/ (the checker and its own inputs) stay outside
# the scan.
PRODUCT_WORD_EXEMPTIONS = (
    (
        "STACK.md",
        "passive inbox",
        "`passive_inbox`",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "_cross_target/folder-structures/contracts/api_presentation.toml",
        "approvals",
        "# --- Approval and consent ---",
        "the agent mechanism's section title (G1 keeps the mechanism's Approval* names)",
    ),
    (
        "_cross_target/design-rules/contracts/model-opacity.toml",
        "merchant",
        "merchant_names",
        "merchant_names is the product seam key the stack must name",
    ),
    (
        "_cross_target/design-rules/contracts/uniffi-contract.toml",
        "passive inbox",
        "passive_inbox",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "_cross_target/design-rules/security/redaction.toml",
        "passive inbox",
        "passive_inbox",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "_cross_target/design-rules/security/security-privacy.toml",
        "passive inbox",
        "passive_inbox",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "kotlin-sdk/design-rules/application/messages/commands.toml",
        "passive inbox",
        "passive_inbox",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "kotlin-sdk/design-rules/application/messages/queries.toml",
        "passive inbox",
        "passive_inbox",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "templates/product/contracts/privacy.toml",
        "passive inbox",
        "[passive_inbox]",
        "the template declares the product seam key the stack names",
    ),
    # The boundary checker's self-test builds fake Gradle files from real stack module ids
    # (`:sdk:agent:api`, `:sdk:device:api`) and a fake feature (`:feature:chat`); the module-name
    # matcher cannot tell a fixture from generated config, so each fixture line is named here.
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        'include(":sdk:agent:api")',
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        'include(":sdk:device:api")',
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        'api(project(":sdk:agent:api"))',
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        'implementation(project(":sdk:agent:api"))',
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        'implementation(project(":sdk:device:api"))',
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        'include(":feature:chat")',
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        "android/feature/chat/build.gradle.kts",
        "a check_boundaries self-test fixture, not generated config",
    ),
)
# The app's domain error-code registry and the stack rule's own registry. Check 11 forbids a
# stack file from naming an app code the stack rule does not also own (S-59); the stack names a
# product code by role, never by its app-chosen spelling. The worked examples' registries are
# stack illustration too: a stack snippet may use a library example code, and when the checked
# app root is that example its own codes are not forbidden.
APP_ERROR_CODES_FILE = PRODUCT_DIR + "/contracts/error-codes.toml"
STACK_ERROR_CODES_FILE = ARBITER + "/design-rules/contracts/error-code-registry.toml"
EXAMPLE_ERROR_CODES = PRODUCT_DIR + "/contracts/error-codes.toml"
# Check 11's second code guard: a code-shaped literal in a stack file outside stack/examples/.
# The C form is scanned in the one shape that carries a registry code (`{C_PREFIX}_NATIVE_STATUS_<code>`,
# the old c-lib form); every other `{C_PREFIX}_*` name is an ABI constant (STATUS_*, LOAN_STATUS_*,
# ASSERT_*, ...), not a code, so the generic prefix form would only produce false hits.
TOML_CODE_KEY = r"""(?<![A-Za-z0-9_-])(?:code|"code"|'code')\s*=\s*"""
CODE_FIELD_FORMS = (
    ('"code": "<CODE>"', re.compile(r'"code"\s*:\s*"([A-Z][A-Z0-9_]*)"')),
    ('code = "<CODE>"', re.compile(TOML_CODE_KEY + r'"([A-Z][A-Z0-9_]*)"')),
    ("code = '<CODE>'", re.compile(TOML_CODE_KEY + r"'([A-Z][A-Z0-9_]*)'")),
)
CODE_LITERAL_FORMS = (
    ("ERR_<CODE>", re.compile(r"(?<![A-Za-z0-9_])ERR_(?!CODE_)([A-Z][A-Z0-9_]*[A-Z0-9])(?![A-Za-z0-9_])")),
    ("ErrorCodes.<CODE>", re.compile(r"(?<![A-Za-z0-9_])ErrorCodes\.([A-Z][A-Z0-9_]*)(?![A-Za-z0-9_])")),
    ('ErrorCode::new("<CODE>")', re.compile(r'ErrorCode::new\("([A-Z][A-Z0-9_]*)"\)')),
    ('ErrorCode("<CODE>")', re.compile(r'(?<![A-Za-z0-9_])ErrorCode\("([A-Z][A-Z0-9_]*)"\)')),
    # A message id is a quoted catalog key (`"error.<CODE>"`); a dotted `error.CODE` is a code
    # attribute access, not a message id.
    ("error.<CODE>", re.compile(r'"error\.([A-Z][A-Z0-9_]*)"')),
    (
        "{C_PREFIX}_NATIVE_STATUS_<CODE>",
        re.compile(r"\{C_PREFIX\}_NATIVE_STATUS_([A-Z][A-Z0-9_]*)(?![A-Za-z0-9_])"),
    ),
)
# A message id is `error.<CODE>`, derived from a code the same file declares: the `code`/`code :`
# forms (TOML, JSON, TS), `ErrorCodes.<CODE>` and `ERR_<CODE>`. The message id is checked against
# those declarations, never treated as a second code.
CODE_DECLARATION_FORMS = (
    re.compile(r'(?<![A-Za-z0-9_])code\s*:\s*"([A-Z][A-Z0-9_]*)"'),
    re.compile(r"(?<![A-Za-z0-9_])ErrorCodes\.([A-Z][A-Z0-9_]*)(?![A-Za-z0-9_])"),
    re.compile(r"(?<![A-Za-z0-9_])ERR_([A-Z][A-Z0-9_]*[A-Z0-9])(?![A-Za-z0-9_])"),
)
# The five native statuses of c-lib/design-rules/native/support.toml; a
# `{C_PREFIX}_NATIVE_STATUS_<name>` in this list is that ABI's own status, not a registry code.
C_NATIVE_STATUSES = frozenset({"OK", "INVALID_ARGUMENT", "BUFFER_TOO_SMALL", "UNSUPPORTED", "OVERFLOW"})
MANIFEST_FILE = PRODUCT_DIR + "/product.toml"
FEATURE_SCOPE_FILE = PRODUCT_DIR + "/features/feature-scope.toml"
CLEAN_TARGETS_FILE = "scripts/clean_targets.txt"
# A manifest [[modules]] role: the stack text names the module through a token, and exactly one
# phase-1 row of the role's target holds it (role -> (target, token)).
MANIFEST_ROLES = {
    "worker-contract": ("rust-backend", "{worker_contract_module}"),
    "permission-module": ("kotlin-sdk", "{permission_module}"),
    "device-module": ("kotlin-sdk", "{device_module}"),
    "surface-module": ("kotlin-sdk", "{surface_module}"),
}
# A role is meaningful only when the target whose contract it serves is active: the worker
# contract module exists for python-worker, so a product without that target owes no row.
MANIFEST_ROLE_REQUIRES = {"worker-contract": "python-worker"}

# Names of other products this app's files must never contain, from the app layer
# (config/project.toml [naming] forbidden_names). The stack itself names no product
# (GENERATION.md section 4); an app answers the list, and an empty list is a valid answer.
FORBIDDEN_NAMES_FILE = "config/project.toml"
FORBIDDEN_NAMES_TABLE = "naming"
FORBIDDEN_NAMES_KEY = "forbidden_names"

# Organisation labels too generic to scan for when they appear in kotlin_base_package.
GENERIC_PACKAGE_LABELS = frozenset({"example", "company", "app", "apps", "android", "mobile"})

# *.toml names a compliance prompt may spell that are repo files, not config files.
REPO_TOML_NAMES = frozenset({
    "Cargo.toml",
    "rust-toolchain.toml",
    "config.toml",
    "nextest.toml",
    "dependency-owners.toml",
    "libs.versions.toml",
    "uniffi.toml",
    "cbindgen.toml",
    "clippy.toml",
    "rustfmt.toml",
    ".rustfmt.toml",
    "deny.toml",
    "taplo.toml",
    "pyproject.toml",
    "ruff.toml",
    "project-config.toml",
    "hachi.toml",
    "contracts.toml",
})
# First path segments that mark a repo path (code), not a config path.
REPO_TOP_DIRS = frozenset({
    "backend", "sdk", "android", "contracts", "c", "workers", "ios", "src", "crates", "tests",
    "configs", "migrations", "xtask", "fuzz", ".cargo", ".config", "gradle", "build-logic",
    "app", "feature", "core", "scripts",
})

IGNORED_FILE_NAMES = frozenset({".DS_Store", ".gitkeep", ".meta.json"})
IGNORED_DIR_NAMES = frozenset({"__pycache__", ".git", ".trakr"})

# Resolution states.
OK, PENDING, MISSING, OUTSIDE = "ok", "pending", "missing", "outside"
FILE, DIR = "file", "dir"

DEFAULT_LIMIT = 20


def plural(count, word, many=None):
    """'1 entry', '3 entries': the count with the right form of the word."""
    return "%d %s" % (count, word if count == 1 else (many or word + "s"))


# TOML 1.1 draft constructs that Python 3.15's tomllib accepts and Python
# 3.12/3.14's rejects.  The scan below is deliberately independent of tomllib:
# a newer interpreter must not make an invalid file pass.
TOML10_NEWLINE = "TOML 1.0 only: an inline table stays on one line"
TOML10_TRAILING = "TOML 1.0 only: an inline table has no trailing comma"
TOML10_ESCAPE_E = r"TOML 1.0 only: the \e escape is not allowed (use \u001b)"
TOML10_ESCAPE_X = r"TOML 1.0 only: the \xHH escape is not allowed (use \u00HH)"
TOML10_TIME = "TOML 1.0 only: a time needs seconds (write HH:MM:00)"
TOML10_HEX = frozenset("0123456789abcdefABCDEF")
# A local time or a date-time's time, without a sign (a sign is a UTC offset)
# and without the optional seconds of a 1.0 time (12:30:05).
TOML10_SHORT_TIME = re.compile(r"(?<![\d:+\-])(?:[01]\d|2[0-3]):[0-5]\d(?![\d:])")


def _toml_string_end(text, start, on_escape=None):
    """Locate a quoted token without interpreting its contents. tomllib owns decoding."""
    quote = text[start]
    width = 3 if text.startswith(quote * 3, start) else 1
    pos = start + width
    while pos < len(text):
        if quote == '"' and text[pos] == "\\":
            if on_escape:
                on_escape(pos)
            pos += 2
        elif text.startswith(quote * width, pos):
            pos += width
            if width == 3:
                # A fourth or fifth quote belongs to the value.
                for _ in range(2):
                    if text.startswith(quote, pos):
                        pos += 1
            return pos
        elif width == 1 and text[pos] == "\n":
            break
        else:
            pos += 1
    return min(pos, len(text))


def strict_toml10_findings(text):
    """(line, message) for each TOML 1.1-only construct in text.

    Strings (basic, literal and both multi-line forms) and comments are
    skipped, so braces in a code sample are not inline tables.  Arrays may
    span lines in TOML 1.0, including as an inline table's value; an inline
    table itself may not, including one nested in a multi-line array.
    """
    findings = []
    masked = list(text)
    n = len(text)
    # Open square brackets outside strings and comments.  A newline is legal
    # inside an inline table only while it sits inside one of the table's own
    # array values; a frame records the depth at which its '{' opened.
    brackets = 0

    def add(pos, message):
        findings.append((text.count("\n", 0, pos) + 1, message))

    def blank(start, end):
        for k in range(start, end):
            masked[k] = "\n" if text[k] == "\n" else " "

    def skip_escape(pos):
        nxt = text[pos + 1 : pos + 2]
        if nxt == "e":
            add(pos, TOML10_ESCAPE_E)
        elif nxt == "x":
            digits = text[pos + 2 : pos + 4]
            if len(digits) == 2 and all(c in TOML10_HEX for c in digits):
                add(pos, TOML10_ESCAPE_X)

    stack = []
    i = 0
    while i < n:
        ch = text[i]
        if ch == "\n":
            for frame in stack:
                # TOML 1.0 allows an array value to span lines inside an inline
                # table; only a newline at the table's own bracket depth is
                # the 1.1 inline-table construct.
                if not frame[1] and frame[4] == brackets:
                    frame[1] = True
                    add(frame[0], TOML10_NEWLINE)
            masked[i] = "\n"
            i += 1
            continue
        if ch == "#":
            end = text.find("\n", i)
            if end == -1:
                end = n
            blank(i, end)
            i = end
            continue
        if ch in "\"'":
            end = _toml_string_end(text, i, skip_escape)
            blank(i, end)
            i = end
            continue
        masked[i] = ch
        if ch == "[":
            brackets += 1
        elif ch == "]":
            if brackets:
                brackets -= 1
        if ch == "{":
            stack.append([i, False, "", i, brackets])
            if len(stack) > 1:
                stack[-2][2] = "{"
                stack[-2][3] = i
        elif ch == "}":
            if stack:
                frame = stack.pop()
                if frame[2] == ",":
                    add(frame[3], TOML10_TRAILING)
                if stack:
                    stack[-1][2] = "}"
                    stack[-1][3] = i
        elif not ch.isspace() and stack:
            stack[-1][2] = ch
            stack[-1][3] = i
        i += 1

    for match in TOML10_SHORT_TIME.finditer("".join(masked)):
        add(match.start(), TOML10_TIME)
    return findings


# ---------------------------------------------------------------------------
# Results
# ---------------------------------------------------------------------------


class Result:
    """The outcome of one check: a one-line summary plus the findings behind it."""

    def __init__(self, name):
        self.name = name
        self.summary = ""
        self.failures = []
        self.pending = []
        self.notes = []
        # Check 19's report-mode findings: listed, counted, and never a failure.
        self.findings = []

    @property
    def passed(self):
        return not self.failures


# ---------------------------------------------------------------------------
# Loading the tree
# ---------------------------------------------------------------------------


class Context:
    """Everything the checks share: the file list, the targets, the parsed TOML.

    config_root is the .code-generation-config folder: it always holds stack/. app_root holds
    config/ and product/; it defaults to config_root and --app-root moves it (the example check
    passes one of stack/examples/<name>). A root-anchored reference and Context.path() route
    config/ and product/ to app_root and every other path to config_root, so stack/ never moves.
    """

    def __init__(self, config_root, app_root=None, stack_root=None):
        self.config_root = config_root
        self.root_str = os.path.abspath(str(config_root))
        self._stack_root = (
            Path(os.path.abspath(str(stack_root)))
            if stack_root is not None
            else (config_root / STACK_DIR)
        )
        self.stack_root_str = os.path.abspath(str(self._stack_root))
        self.split_stack_root = (stack_root is not None) or (
            self.stack_root_str != os.path.abspath(os.path.join(self.root_str, STACK_DIR))
        )
        self.app_root = (
            Path(os.path.abspath(str(app_root))) if app_root is not None else config_root
        )
        self.app_root_str = os.path.abspath(str(self.app_root))
        self.split_app_root = (self.app_root_str != self.root_str) or self.split_stack_root
        self.layer_roots = sorted({self.stack_root_str, self.app_root_str}, key=len, reverse=True)
        self.examples_root = os.path.abspath(os.path.join(self.stack_root_str, EXAMPLES_DIR))
        self.app_is_example = is_inside(self.app_root_str, self.examples_root)
        self.cached_pin = (
            self.split_stack_root
            and not self.app_is_example
            and (self.app_root / "hachi.toml").is_file()
        )
        self.app_files = set()
        self.app_errors = {}
        if self.split_stack_root:
            stack_files = walk_files(self._stack_root, exclude=(self.app_root_str,))
            legacy_stack = os.path.join(self.app_root_str, STACK_DIR)
            excluded = {legacy_stack, self.stack_root_str} - {self.app_root_str}
            app_files = walk_files(self.app_root, exclude=excluded, app=self)
            self.files = stack_files + app_files
        elif self.split_app_root:
            # The config root still holds the default app layer (its own config/ and product/).
            # --app-root replaces that layer, so only stack/ and the other stack files come from
            # the config root; walking its config/ or product/ would merge two apps into one.
            default_app = tuple(
                os.path.join(self.root_str, name) for name in (CONFIG_DIR, PRODUCT_DIR)
            )
            stack_files = [
                path
                for path in walk_files(config_root, exclude=(self.app_root_str,))
                if not any(is_inside(os.path.abspath(str(path)), root) for root in default_app)
            ]
            self.files = stack_files + walk_files(self.app_root, app=self)
        else:
            self.files = walk_files(config_root, app=self)
        if self.app_is_example:
            # Check 18 runs one example at a time. Every other example's config/ and product/
            # layer is another product's answers, not stack text: drop it so two examples never
            # read each other's ledger, vocabulary or provider rows. The checked example's own
            # files were just added and stay.
            examples_prefix = self.examples_root + os.sep
            self.files = [
                path
                for path in self.files
                if not (
                    os.path.abspath(str(path)).startswith(examples_prefix)
                    and not is_inside(os.path.abspath(str(path)), self.app_root_str)
                )
            ]
        # Citations and live markers can occur even in bookkeeping files. Keep
        # the same root selection and link checks as the ordinary inventory.
        self.citation_files = self.files
        self.files = [path for path in self.citation_files if path.name not in IGNORED_FILE_NAMES]
        self.by_top = {}
        for path in self.files:
            self.by_top.setdefault(self.rel(path).split("/", 1)[0], []).append(path)
        self.toml = {}
        self.toml_errors = {}
        for path in self.files:
            if path.suffix == ".toml":
                try:
                    text = path.read_text(encoding="utf-8")
                    self.toml[path] = tomllib.loads(text)
                    # Python 3.15's tomllib accepts TOML 1.1; a file that only
                    # parses there must still fail the TOML 1.0 contract.
                    strict = strict_toml10_findings(text)
                    if strict:
                        self.toml_errors[path] = "; ".join(
                            "line %d: %s" % finding for finding in strict
                        )
                except (tomllib.TOMLDecodeError, UnicodeDecodeError, OSError) as exc:
                    self.toml_errors[path] = str(exc)
        # The target registry once _cross_target is generated (L-110); the built-in lists before.
        self.registry = registry_rows(self.toml.get(self.path(REGISTRY_FILE)))
        if self.registry is None:
            self.targets, self.mirror_targets = BUILTIN_TARGETS, BUILTIN_MIRROR_TARGETS
        else:
            active = [t for t, row in self.registry.items() if row_field(row, "status") == "active"]
            self.targets = (ARBITER,) + tuple(t for t in active if t != ARBITER)
            self.mirror_targets = tuple(
                t for t in self.targets if row_field(self.registry.get(t), "mirror") is True
            )
        self.generated = {t: bool(self.by_top.get(t)) for t in self.targets}
        self.repo_top_dirs = REPO_TOP_DIRS | registry_top_dirs(self.registry)
        self._basenames = {}

    def path(self, relative):
        """The physical path of a config-relative path, through the layout helper."""
        value = str(relative)
        if value.startswith(ROOT_ANCHORS):
            value = value.split("/", 1)[1]
        first = value.split("/", 1)[0]
        if first in (CONFIG_DIR, PRODUCT_DIR):
            return self.app_root / value
        if STACK_DIR and (value == STACK_DIR or value.startswith(STACK_DIR + "/")):
            value = value[len(STACK_DIR):].lstrip("/")
        return self._stack_root / value if value else self._stack_root

    @property
    def stack_root(self):
        """The folder the target folders, stack/_blueprints/ and stack/scripts/ live in."""
        return self._stack_root

    def layer_root(self, path):
        """The innermost owner, whether the app embeds the stack or vice versa."""
        absolute = os.path.abspath(str(path))
        return next((root for root in self.layer_roots if is_inside(absolute, root)), None)

    def rel(self, path):
        """The logical path relative to the config root, with STACK_DIR removed."""
        absolute = os.path.abspath(str(path))
        root = self.layer_root(absolute)
        if root is not None:
            rel = Path(os.path.relpath(absolute, root)).as_posix()
            return "" if rel == "." else rel
        relative = Path(os.path.relpath(absolute, self.root_str)).as_posix()
        if STACK_DIR:
            if relative == STACK_DIR:
                return ""
            prefix = STACK_DIR + "/"
            if relative.startswith(prefix):
                return relative[len(prefix):]
        return relative

    def generated_targets(self):
        return [t for t in self.targets if self.generated[t]]

    def later_targets(self):
        """Registered targets with status later (no config folder yet)."""
        if self.registry is None:
            return []
        return [t for t, row in self.registry.items() if row_field(row, "status") == "later"]

    def target_of(self, path):
        """The target folder a path falls in, or None."""
        first = self.rel(path).split("/", 1)[0]
        return first if first in self.targets else None

    def override_target_of(self, path):
        """(target, path under the target) for a product override, or (None, None)."""
        relative = self.rel(path)
        prefix = OVERRIDES_DIR + "/"
        if not relative.startswith(prefix):
            return None, None
        parts = relative[len(prefix):].split("/")
        if len(parts) < 2 or not parts[0] or not "/".join(parts[1:]):
            return None, None
        return parts[0], "/".join(parts[1:])

    def override_tomls(self, target=None):
        """Parsed override TOMLs as (path, data, target, path under the target)."""
        found = []
        for path, data in sorted(self.toml.items()):
            owner, relative = self.override_target_of(path)
            if owner is None or (target is not None and owner != target):
                continue
            found.append((path, data, owner, relative))
        return found

    def override_files(self, target):
        """Every file under one target's override folder."""
        prefix = OVERRIDES_DIR + "/" + target + "/"
        return [p for p in self.files if self.rel(p).startswith(prefix)]

    def tomls_under(self, prefix):
        """Parsed TOML files whose config-root path starts with prefix."""
        return [(p, d) for p, d in sorted(self.toml.items()) if self.rel(p).startswith(prefix)]

    def target_tomls(self):
        """Parsed TOML files inside the target folders, overrides as part of their target."""
        stack = [(p, d) for p, d in sorted(self.toml.items()) if self.target_of(p)]
        overrides = [
            (p, d) for p, d, owner, _ in self.override_tomls() if owner in self.targets
        ]
        return sorted(stack + overrides)

    def basename_index(self, target):
        """Map file name -> paths for every file of one target folder."""
        if target not in self._basenames:
            index = {}
            for path in self.by_top.get(target, []):
                index.setdefault(path.name, []).append(path)
            self._basenames[target] = index
        return self._basenames[target]

    def inside(self, path):
        """True when the path stays inside the config root, stack root or app root, without touching disk."""
        candidate = os.path.abspath(str(path))
        return (
            is_inside(candidate, self.root_str)
            or is_inside(candidate, self.stack_root_str)
            or is_inside(candidate, self.app_root_str)
        )

    def classify(self, path, kind):
        """ok, pending (inside a target folder not generated yet), missing, or outside."""
        if not self.inside(path):
            return OUTSIDE
        if kind == FILE and path in self.app_files:
            return OK
        if os.path.islink(str(path)):
            return MISSING
        exists = path.is_file() if kind == FILE else path.is_dir()
        if exists:
            return OK
        target = self.target_of(path)
        if target is not None and not self.generated[target]:
            return PENDING
        return MISSING


def registry_rows(data):
    """The [targets] table of the registry file (id -> row), or None when there is none."""
    if isinstance(data, dict) and isinstance(data.get("targets"), dict):
        return data["targets"]
    return None


def row_field(row, key):
    """One field of a registry row, or None when the row is not a table."""
    return row.get(key) if isinstance(row, dict) else None


def root_entry(root):
    """The repo-root entry a registry root starts with: 'contracts/' or 'Justfile'."""
    first = root.split("/", 1)[0]
    return first + "/" if "/" in root else first


def registry_top_dirs(registry):
    """First path segments of the registry's folder roots: repo paths, not config paths."""
    found = set()
    for row in (registry or {}).values():
        roots = row_field(row, "roots")
        for root in roots if isinstance(roots, list) else []:
            if isinstance(root, str) and "/" in root:
                found.add(root.split("/", 1)[0])
    return frozenset(found)


def is_inside(candidate, root):
    """True when candidate is root or below it, without touching disk."""
    try:
        return os.path.commonpath([candidate, root]) == root
    except ValueError:
        return False


def realpath_inside(path, root):
    """True when path's real path stays inside root's real path.

    Containment is checked on the resolved path, so a symbolic link anywhere in the path (a
    linked parent directory included) cannot carry a read outside its root. The consumers that
    resolve an app or plan path check this before touching disk."""
    return is_inside(os.path.realpath(str(path)), os.path.realpath(str(root)))


def contained_file(path, root):
    """Require an unlinked file and check parent containment before a direct read."""
    return not path.is_symlink() and realpath_inside(path, root) and path.is_file()


def example_file(path, example):
    """Direct example reads must also reject linked examples and a linked examples/."""
    return not example.parent.is_symlink() and not example.is_symlink() and contained_file(path, example)


def in_example_app_layer(path, stack_root):
    """True for stack/examples/<name>/{config,product}/...: an example's app layer, not stack text.

    The path is physically under stack/, but it holds the example's own identity and product
    answers, so the stack-wide citation and marker scans leave it to check 18, which runs with
    the example's own ledger. Callers first exclude the active app from the stack layer.
    """
    root = os.path.join(os.path.abspath(str(stack_root)), EXAMPLES_DIR) + os.sep
    absolute = os.path.abspath(str(path))
    if not absolute.startswith(root):
        return False
    parts = absolute[len(root):].split(os.sep)
    return len(parts) >= 2 and parts[1] in (CONFIG_DIR, PRODUCT_DIR)


def walk_files(top, exclude=(), app=None):
    """Collect regular files without descending into linked directories.

    exclude lists absolute directories to leave out of the walk: --app-root can sit inside the
    config root (stack/examples/<name>), and its config/ and product/ must not also appear as
    stack files under examples/. In the app layer keep contained file links under their logical
    names. Check 17 also needs files normally ignored by repository tooling and any walk errors.
    """
    def app_layer(path):
        return app is not None and os.path.relpath(path, top).split(os.sep, 1)[0] in (CONFIG_DIR, PRODUCT_DIR)

    def walk_error(error):
        path = Path(error.filename or top)
        if app is not None and (path == top or app_layer(path)):
            app.app_errors[app.rel(path) or "."] = "cannot scan directory: %s" % error.strerror

    found = []
    if os.path.abspath(str(top)) in exclude:
        return found
    top_abs = os.path.abspath(str(top))
    cli_dirs = {
        os.path.join(top_abs, "cli"),
        os.path.join(top_abs, STACK_DIR, "cli"),
    }
    for dirpath, dirnames, filenames in os.walk(str(top), followlinks=False, onerror=walk_error):
        directory = Path(dirpath)
        in_app = app_layer(dirpath)
        at_app_root = app is not None and directory == top
        # Handle directory links alongside file links so both get the same containment check.
        links = {d for d in dirnames if os.path.islink(os.path.join(dirpath, d))}
        dirnames[:] = sorted(
            d
            for d in dirnames
            if d not in links
            and (in_app or d not in IGNORED_DIR_NAMES)
            and not (d == "target" and os.path.abspath(dirpath) in cli_dirs)
            and (not exclude or os.path.abspath(os.path.join(dirpath, d)) not in exclude)
        )
        for name in sorted(filenames + list(links)):
            path = directory / name
            if in_app or (at_app_root and name in (CONFIG_DIR, PRODUCT_DIR)):
                if not realpath_inside(path, top):
                    app.app_errors[app.rel(path)] = "its real path leaves the app root, so check 17 never reads it"
                    continue
                if not path.is_file():
                    app.app_errors[app.rel(path)] = "check 17 cannot scan a non-regular file"
                    continue
                app.app_files.add(path)
            elif path.is_symlink():
                continue
            found.append(path)
    return found


def resolve(ctx, base_dir, value):
    """Resolve a reference: root-anchored through the layout helper, otherwise from base_dir."""
    if value.startswith(ROOT_ANCHORS):
        joined = str(ctx.path(value))
    else:
        joined = os.path.join(str(base_dir), value)
    return Path(os.path.normpath(joined))


def find_key(obj, key, trail=()):
    """Yield (dotted location, value) for every occurrence of key at any depth."""
    if isinstance(obj, dict):
        for name, value in obj.items():
            if name == key:
                yield ".".join(trail + (name,)), value
            yield from find_key(value, key, trail + (name,))
    elif isinstance(obj, list):
        for index, value in enumerate(obj):
            yield from find_key(value, key, trail + ("[%d]" % index,))


def read_text(path):
    """The file's text, or None when it is not UTF-8 text."""
    try:
        return path.read_text(encoding="utf-8")
    except (UnicodeDecodeError, OSError):
        return None


def state_note(state, ctx, path):
    if state == OUTSIDE:
        return "resolves outside the config root"
    if state == PENDING:
        return "points into %s/, not generated yet" % ctx.target_of(path)
    return "does not exist"


# ---------------------------------------------------------------------------
# Check 1: every TOML file parses
# ---------------------------------------------------------------------------


def check_toml_parse(ctx):
    result = Result("toml-parse")
    counts = {}
    for path in ctx.files:
        if path.suffix == ".toml":
            top = ctx.rel(path).split("/", 1)[0]
            counts[top] = counts.get(top, 0) + 1
    for path, message in sorted(ctx.toml_errors.items()):
        result.failures.append("%s: %s" % (ctx.rel(path), message))
    total = sum(counts.values())
    spread = ", ".join("%s %d" % (k, counts[k]) for k in sorted(counts))
    if result.failures:
        result.summary = "%d of %s fail to parse" % (len(result.failures), plural(total, "TOML file"))
    else:
        result.summary = "%s parse (%s)" % (plural(total, "TOML file"), spread or "none found")
    return result


# ---------------------------------------------------------------------------
# Check 2: inherit_from / must_read citations
# ---------------------------------------------------------------------------


def check_citations(ctx):
    result = Result("citations")
    total = resolved = optional = 0
    # An inactive target may keep its stack folder; its own files are not scanned
    # (split record §3.2). A citation from an active target into that folder still
    # resolves, because the folder stays in stack/.
    active = active_targets(ctx)
    for path, data in ctx.target_tomls():
        owner = ctx.override_target_of(path)[0] or ctx.target_of(path)
        if active is not None and owner is not None and owner not in active:
            continue
        for key in ("inherit_from", "must_read"):
            for where, value in find_key(data, key):
                entries = value if isinstance(value, list) else [value]
                for entry in entries:
                    total += 1
                    if not isinstance(entry, str):
                        result.failures.append(
                            "%s: %s holds a %s, not a path string"
                            % (ctx.rel(path), where, type(entry).__name__)
                        )
                        continue
                    if not entry.endswith(".toml"):
                        result.failures.append(
                            '%s: %s entry "%s" is not a .toml path (a bare rule_id or half '
                            "path; _cross_target.md section 7.2 citation form)"
                            % (ctx.rel(path), where, entry)
                        )
                        continue
                    target = resolve(ctx, path.parent, entry)
                    state = ctx.classify(target, FILE)
                    if state == OK:
                        resolved += 1
                    elif entry.startswith(OVERRIDE_ANCHORS):
                        # A stack rule may name the product's own override rule, but a new app
                        # need not have one: product/overrides/ is the product layer's and may be
                        # empty (check 15 passes with no overrides). The citation is optional.
                        optional += 1
                    elif state == PENDING:
                        result.pending.append(
                            '%s: %s "%s" %s' % (ctx.rel(path), where, entry, state_note(state, ctx, target))
                        )
                    else:
                        result.failures.append(
                            '%s: %s "%s" %s' % (ctx.rel(path), where, entry, state_note(state, ctx, target))
                        )
    # None versus N/A has one definition, cross-language-comments.toml [none_vs_na]. Each
    # target's copy is a citation plus [local_notes] and [example]: a copy that restates a
    # meaning, a rule or the validation has drifted from the one definition (X-22).
    definition = ctx.path(ARBITER + "/design-rules/comments/cross-language-comments.toml")
    copies = 0
    for target in ctx.generated_targets():
        for path, data in ctx.tomls_under(target + "/"):
            if path.name != "none-vs-na.toml":
                continue
            copies += 1
            cross_cutting = data.get("cross_cutting")
            must_read = cross_cutting.get("must_read") if isinstance(cross_cutting, dict) else None
            entries = must_read if isinstance(must_read, list) else [must_read]
            if not any(
                isinstance(entry, str) and resolve(ctx, path.parent, entry) == definition
                for entry in entries
            ):
                result.failures.append(
                    "%s: does not cite %s, the one None-versus-N/A definition (X-22)"
                    % (ctx.rel(path), ctx.rel(definition))
                )
            restated = sorted(set(data) - {"cross_cutting", "local_notes", "example"})
            if restated:
                result.failures.append(
                    "%s: restates the shared None-versus-N/A rule in %s; the copy keeps only "
                    "[cross_cutting] must_read, [local_notes] and [example] (X-22)"
                    % (ctx.rel(path), ", ".join(restated))
                )
            if not isinstance(data.get("local_notes"), dict) or not data["local_notes"]:
                result.failures.append("%s: [local_notes] is missing or empty" % ctx.rel(path))
    if copies:
        result.notes.append(
            "%d none-vs-na copies cite the one definition and keep only [local_notes]" % copies
        )
    if total == 0:
        result.summary = "no inherit_from or must_read entries in the generated folders"
    else:
        result.summary = "%s: %d resolve" % (
            plural(total, "inherit_from/must_read entry", "inherit_from/must_read entries"),
            resolved,
        )
        if optional:
            result.summary += ", %d optional product override(s)" % optional
        if result.pending:
            result.summary += ", %d pending" % len(result.pending)
        if result.failures:
            result.summary += ", %d fail" % len(result.failures)
    if optional:
        result.notes.append(
            "%d citation(s) name product/overrides/ files, which a product may omit"
            % optional
        )
    note = inactive_note(ctx, active, ctx.generated_targets())
    if note:
        result.notes.append(note)
    return result


# ---------------------------------------------------------------------------
# Check 3: comment_structure_ref resolves to a folder
# ---------------------------------------------------------------------------


def comment_ref_candidates(ctx, decl, value):
    """The folders a comment_structure_ref may name, in the order they are tried."""
    owner, under = ctx.override_target_of(decl)
    target = owner or ctx.target_of(decl)
    target_dir = ctx.path(target)
    if value.startswith(ROOT_ANCHORS):
        return [resolve(ctx, target_dir, value)]
    candidates = [resolve(ctx, target_dir, value)]
    parts = Path(under).parts if owner else decl.relative_to(target_dir).parts
    # code-structures/{lang}/{group}/_template/...: the short form "comment-structures/{layer}/
    # {category}/" resolves under the declaring template's own {group}/_template/ segment.
    if (
        len(parts) >= 4
        and parts[0] == "code-structures"
        and parts[3] == "_template"
        and value.startswith("comment-structures/")
        and "/_template/" not in value
    ):
        rest = value[len("comment-structures/"):]
        candidates.append(resolve(ctx, target_dir, "comment-structures/%s/_template/%s" % (parts[2], rest)))
    return candidates


def check_comment_refs(ctx):
    result = Result("comment-refs")
    total = resolved = 0
    active = active_targets(ctx)
    targets = [t for t in ctx.generated_targets() if active is None or t in active]
    for target in targets:
        rules = ctx.tomls_under(target + "/code-structures/")
        rules.extend(ctx.tomls_under(f"{OVERRIDES_DIR}/{target}/code-structures/"))
        for path, data in rules:
            for where, value in find_key(data, "comment_structure_ref"):
                total += 1
                if not isinstance(value, str):
                    result.failures.append("%s: %s is not a string" % (ctx.rel(path), where))
                    continue
                if not value.strip():
                    result.failures.append("%s: %s names no folder" % (ctx.rel(path), where))
                    continue
                candidates = comment_ref_candidates(ctx, path, value)
                states = [ctx.classify(c, DIR) for c in candidates]
                if OK in states:
                    resolved += 1
                elif any(ctx.inside(c) and c.is_file() for c in candidates):
                    result.failures.append(
                        '%s: %s "%s" names a file, not a folder' % (ctx.rel(path), where, value)
                    )
                elif PENDING in states:
                    result.pending.append(
                        '%s: %s "%s" points into a folder not generated yet' % (ctx.rel(path), where, value)
                    )
                else:
                    tried = ", ".join(ctx.rel(c) + "/" for c in candidates if ctx.inside(c))
                    result.failures.append(
                        '%s: %s "%s" does not resolve to a folder (tried %s)'
                        % (ctx.rel(path), where, value, tried or "nothing inside the config root")
                    )
    if total == 0:
        result.summary = "no comment_structure_ref in the generated code-structures"
    else:
        result.summary = "%s: %d resolve to folders" % (plural(total, "comment_structure_ref value"), resolved)
        if result.pending:
            result.summary += ", %d pending" % len(result.pending)
        if result.failures:
            result.summary += ", %d fail" % len(result.failures)
    note = inactive_note(ctx, active, ctx.generated_targets())
    if note:
        result.notes.append(note)
    return result


# ---------------------------------------------------------------------------
# Check 4: rule_id uniqueness
# ---------------------------------------------------------------------------


def collect_rule_id(ctx, path, data, problems):
    """Record one file's [metadata] rule_id in a caller's map, or a finding about a bad value."""
    metadata = data.get("metadata")
    if not isinstance(metadata, dict) or "rule_id" not in metadata:
        return None
    rule_id = metadata["rule_id"]
    if not isinstance(rule_id, str) or not rule_id.strip():
        problems.append("%s: [metadata] rule_id is not a non-empty string" % ctx.rel(path))
        return None
    return rule_id


def collect_rule_ids(ctx, target):
    """Map rule_id -> files for one target, stack design-rules/ and product overrides alike."""
    ids = {}
    problems = []
    for path, data in ctx.tomls_under(target + "/design-rules/"):
        rule_id = collect_rule_id(ctx, path, data, problems)
        if rule_id is not None:
            ids.setdefault(rule_id, []).append(path)
    # An override is part of its target (split record §2.4); a folder-structures
    # override may carry a rule_id too, which is what check 15 requires of every override.
    for path, data, owner, _ in ctx.override_tomls(target):
        rule_id = collect_rule_id(ctx, path, data, problems)
        if rule_id is not None:
            ids.setdefault(rule_id, []).append(path)
    return ids, problems


def check_rule_ids(ctx):
    result = Result("rule-ids")
    per_target = {}
    active = active_targets(ctx)
    for target in ctx.generated_targets():
        if active is not None and target not in active:
            continue
        ids, problems = collect_rule_ids(ctx, target)
        per_target[target] = ids
        result.failures.extend(problems)
        for rule_id, paths in sorted(ids.items()):
            if len(paths) > 1:
                result.failures.append(
                    '%s: rule_id "%s" is declared %d times: %s'
                    % (target, rule_id, len(paths), ", ".join(ctx.rel(p) for p in paths))
                )
    if ctx.generated[ARBITER]:
        arbiter_ids = per_target.get(ARBITER, {})
        for target, ids in per_target.items():
            if target == ARBITER:
                continue
            for rule_id in sorted(set(ids) & set(arbiter_ids)):
                result.failures.append(
                    '%s: rule_id "%s" reuses a _cross_target rule_id (%s); a target cites the '
                    "arbiter's rule by path and names its own file differently (rust-backend D29)"
                    % (target, rule_id, ctx.rel(per_target[target][rule_id][0]))
                )
        cross = "no target reuses a _cross_target rule_id"
    else:
        cross = "reuse of _cross_target rule_ids pending (_cross_target not generated yet)"
    count = sum(len(ids) for ids in per_target.values())
    scope = "%s in %s" % (plural(count, "rule_id"), plural(len(per_target), "folder"))
    if result.failures:
        result.summary = "%s (%s)" % (plural(len(result.failures), "rule_id problem"), scope)
    else:
        result.summary = "%s, unique per folder; %s" % (scope, cross)
    note = inactive_note(ctx, active, ctx.generated_targets())
    if note:
        result.notes.append(note)
    return result


# ---------------------------------------------------------------------------
# Check 5: compliance-prompt rows map to rule files
# ---------------------------------------------------------------------------

TOML_MENTION = re.compile(r"(?<![\w./{}<>*-])([\w./{}<>*-]*\.toml)(?![\w])")
SEPARATOR_CELL = re.compile(r"^:?-+:?$")


def split_row(line):
    """Split a Markdown table row on unescaped pipes."""
    text = line.strip()
    if text.startswith("|"):
        text = text[1:]
    if text.endswith("|") and not text.endswith("\\|"):
        text = text[:-1]
    return [cell.strip() for cell in re.split(r"(?<!\\)\|", text)]


def markdown_lines(text):
    """Blank fenced and indented examples without joining tables or changing line numbers."""
    closing = None
    for line in text.splitlines():
        if closing:
            if closing.fullmatch(line):
                closing = None
        elif match := re.match(r" {0,3}(`{3,}|~{3,})", line):
            fence = match[1]
            closing = re.compile(r" {0,3}%s{%d,}[ \t]*" % (fence[0], len(fence)))
        elif not re.match(r"(?: {4}| {0,3}\t)", line):
            yield line
            continue
        yield ""


def rule_tables(text):
    """Yield (line number, cells) for every body row of a table whose first header is Rule ID."""
    in_table = False
    columns = 0
    for number, line in enumerate(markdown_lines(text), 1):
        if not re.search(r"(?<!\\)\|", line):
            in_table = False
            columns = 0
            continue
        cells = split_row(line)
        first = cells[0].strip("`* ").lower() if cells else ""
        if first == "rule id":
            columns = len(cells)
            in_table = False
            continue
        if columns:
            in_table = len(cells) == columns and all(SEPARATOR_CELL.fullmatch(c) for c in cells)
            columns = 0
            continue
        if not in_table:
            continue
        yield number, cells


def normalise_row_id(cell):
    text = cell.replace("`", "").replace("*", "").strip()
    return re.sub(r"\s*\(.*\)\s*$", "", text).strip()


def design_rule_folder_names(ctx, target):
    names = set()
    base = target + "/design-rules/"
    for path in ctx.by_top.get(target, []):
        relative = ctx.rel(path)
        if relative.startswith(base):
            names.update(relative[len(base):].split("/")[:-1])
    override_base = OVERRIDES_DIR + "/" + target + "/design-rules/"
    for path in ctx.override_files(target):
        relative = ctx.rel(path)
        if relative.startswith(override_base):
            names.update(relative[len(override_base):].split("/")[:-1])
    return names


def mention_state(ctx, target, mention):
    """Resolve a *.toml name a compliance prompt spells: ok, pending, skip or missing."""
    if any(ch in mention for ch in "{}<>*") or mention.startswith("/"):
        return "skip"
    name = mention.rsplit("/", 1)[-1]
    first = mention.split("/", 1)[0]
    target_dir = ctx.path(target)
    arbiter_dir = ctx.path(ARBITER)
    candidates = []
    if mention.startswith(ROOT_ANCHORS):
        candidates.append(resolve(ctx, target_dir, mention))
    elif first in ctx.targets or first in (CONFIG_DIR, PRODUCT_DIR, STACK_DIR):
        # config/ and product/ are per-app layers at the config root; a product path in a
        # prompt names a data file such as product/contracts/privacy.toml. A path a prompt
        # already spells with stack/ is physical, so ctx.path() returns it unchanged.
        candidates.append(ctx.path(mention))
    else:
        bases = [target_dir] + [target_dir / s for s in SUBFOLDERS]
        code_dir = target_dir / "code-structures"
        if code_dir.is_dir():
            bases += [code_dir / d for d in sorted(os.listdir(str(code_dir))) if (code_dir / d).is_dir()]
        bases += [arbiter_dir] + [arbiter_dir / s for s in SUBFOLDERS]
        candidates += [resolve(ctx, b, mention) for b in bases]
        if "/" not in mention:
            candidates += ctx.basename_index(target).get(name, [])
            candidates += ctx.basename_index(ARBITER).get(name, [])
    states = [ctx.classify(c, FILE) for c in candidates]
    if OK in states:
        return OK
    if name in REPO_TOML_NAMES or first in ctx.repo_top_dirs:
        return "skip"
    if mention.startswith((*OVERRIDE_ANCHORS, PRODUCT_DIR + "/overrides/")):
        # A product override is optional: a new app may ship none (check 15), while the stack
        # prompt still names this app's file. It is not a missing stack file.
        return "skip"
    if PENDING in states or not ctx.generated[ARBITER]:
        return PENDING
    return MISSING


def compliance_prompt_files(ctx, target):
    """The stack prompt files of one target plus its product compliance file, if any."""
    prompts = [
        p for p in ctx.by_top.get(target, [])
        if ctx.rel(p).startswith(target + "/" + COMPLIANCE_DIR + "/") and p.suffix == ".md"
    ]
    product = ctx.path(PRODUCT_COMPLIANCE_DIR + "/" + target + ".md")
    if product in ctx.app_files:
        prompts.append(product)
    return prompts


def compliance_row_ids(ctx, target):
    """Every rule-id cell in the target's stack and product compliance tables."""
    ids = set()
    for prompt in compliance_prompt_files(ctx, target):
        for _, cells in rule_tables(read_text(prompt) or ""):
            ids.add(normalise_row_id(cells[0]))
    return ids


def product_compliance_row_ids(ctx, target):
    """Every rule-id cell in product/compliance/<target>.md only (check 15's requirement)."""
    ids = set()
    prompt = ctx.path(PRODUCT_COMPLIANCE_DIR + "/" + target + ".md")
    if prompt in ctx.app_files:
        for _, cells in rule_tables(read_text(prompt) or ""):
            ids.add(normalise_row_id(cells[0]))
    return ids


def product_active_targets(ctx):
    """The registry ids product.toml [targets] active names, or None when it is unusable."""
    data = ctx.toml.get(ctx.path(MANIFEST_FILE))
    if not isinstance(data, dict):
        return None
    targets = data.get("targets")
    active = str_list(targets.get("active")) if isinstance(targets, dict) else None
    return set(active) if active is not None else None


def active_targets(ctx):
    """The targets a check scans: product.toml [targets] active plus the arbiter, or None.

    None means product.toml is missing or unusable; checks then behave as before the split and
    count every registered target. The arbiter is always active (_cross_target.md section 7.2.1,
    L-110) even when the active list omits it."""
    active = product_active_targets(ctx)
    return None if active is None else active | {ARBITER}


def inactive_note(ctx, active, targets):
    """One note naming the generated targets a check skipped, or None when it skipped none."""
    if active is None:
        return None
    skipped = [t for t in targets if ctx.generated[t] and t not in active]
    if not skipped:
        return None
    return "skipped %s not in %s/product.toml [targets] active: %s" % (
        plural(len(skipped), "inactive target"),
        PRODUCT_DIR,
        ", ".join(skipped),
    )


FIXED_ROOT_CLAIM = re.compile(
    r"Roots:\s*(?:the\s+)?(?:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|"
    r"thirteen|fourteen|fifteen|sixteen)\s+(?:bound\s+targets|roots)"
)
# A fixed parenthesized root list after "Roots:" (the pre-fix defect form), or a fixed backticked
# target set before "only" ("P9 and P11 bind `x`, `y` only"). Both are derived from binds at scan
# time instead (MF-5, X-2). The second expression needs a target id, so "the rule binds,
# hand-written files only" is not a hit.
FIXED_ROOT_LIST = re.compile(
    r"(?:Roots:[^.]{0,200}\(\s*(?:`[a-z0-9_.-]+/`\s*,\s*){2,}"
    r"|\(roots?\s+of\b[^)]{0,220}\))",
    re.IGNORECASE,
)
FIXED_BIND_ONLY = re.compile(
    r"\bbinds?\b[^.]{0,140}`[a-z0-9_-]+`[^.]{0,140}\bonly\b"
)


def check_compliance_rows(ctx):
    result = Result("compliance-rows")
    arbiter_ids = collect_rule_ids(ctx, ARBITER)[0] if ctx.generated[ARBITER] else {}
    arbiter_folders = design_rule_folder_names(ctx, ARBITER)
    rows_total = files_total = mentions_ok = 0
    # The blueprint lost its "Today <rule> [scope] scans <roots>" inventory (S-2/S-7); fail if a
    # later edit restores a fixed root list there instead of deriving it from binds.
    blueprint_text = read_text(ctx.path("_blueprints/_cross_target.md")) or ""
    if re.search(
        r"Today\s+`[a-z][a-z0-9-]*`(?:'s)?\s+`?\[[a-z_]+\]`?\s+scans", blueprint_text
    ):
        result.failures.append(
            "_blueprints/_cross_target.md: a 'Today ... scans' root inventory is back; derive "
            "the scan roots from the rule's binds at scan time (S-2/S-7)"
        )
    # An inactive target may keep its stack folder; the product owes no compliance rows or data
    # for it (split record §3.2, check 9). The arbiter is always active.
    manifest_active = active_targets(ctx)
    for target in ctx.generated_targets():
        if manifest_active is not None and target not in manifest_active:
            continue
        ids = collect_rule_ids(ctx, target)[0]
        folders = design_rule_folder_names(ctx, target)
        prompts = compliance_prompt_files(ctx, target)
        if not prompts:
            result.failures.append("%s: no %s/*.md file" % (target, COMPLIANCE_DIR))
            continue
        covered = set()
        for prompt in prompts:
            files_total += 1
            text = read_text(prompt) or ""
            if target == ARBITER and "Today (registry rows" in text:
                result.failures.append(
                    "%s: a fixed 'Today' root inventory is back; derive every root from "
                    "[targets] at scan time (X-2)" % ctx.rel(prompt)
                )
            for number, cells in rule_tables(text):
                rows_total += 1
                row_id = normalise_row_id(cells[0])
                where = "%s:%d" % (ctx.rel(prompt), number)
                if target == ARBITER:
                    claimed = FIXED_ROOT_CLAIM.search(" | ".join(cells[1:]))
                    if claimed:
                        result.failures.append(
                            '%s: row "%s" claims the fixed root count "%s"; derive the roots from '
                            "the rule's binds at scan time (X-2)"
                            % (where, row_id, claimed.group(0))
                        )
                    listed = FIXED_ROOT_LIST.search(
                        " | ".join(cells[1:])
                    ) or FIXED_BIND_ONLY.search(" | ".join(cells[1:]))
                    if listed:
                        result.failures.append(
                            '%s: row "%s" names a fixed root/target list "%s"; derive the roots '
                            "from the rule's binds at scan time (MF-5, X-2)"
                            % (where, row_id, listed.group(0))
                        )
                if row_id in ids:
                    covered.add(row_id)
                elif row_id in arbiter_ids:
                    pass
                elif row_id in folders or row_id in arbiter_folders:
                    pass
                elif not ctx.generated[ARBITER]:
                    result.pending.append(
                        '%s: row "%s" is not a rule_id of %s; it may name a _cross_target rule, '
                        "which is not generated yet" % (where, row_id, target)
                    )
                else:
                    owners = target if target == ARBITER else target + " or " + ARBITER
                    result.failures.append(
                        '%s: row "%s" maps to no rule file (not a rule_id of %s, not a '
                        "design-rules folder)" % (where, row_id, owners)
                    )
                for mention in sorted(set(TOML_MENTION.findall(" | ".join(cells[1:])))):
                    state = mention_state(ctx, target, mention)
                    if state == OK:
                        mentions_ok += 1
                    elif state == PENDING:
                        result.pending.append(
                            '%s: row "%s" names %s, not found yet (_cross_target not generated)'
                            % (where, row_id, mention)
                        )
                    elif state == MISSING:
                        result.failures.append(
                            '%s: row "%s" names %s, which does not exist' % (where, row_id, mention)
                        )
        for rule_id in sorted(set(ids) - covered):
            result.failures.append(
                '%s: rule_id "%s" (%s) has no compliance-prompt row'
                % (target, rule_id, ctx.rel(ids[rule_id][0]))
            )
    if files_total == 0 and not result.failures:
        result.summary = "no compliance prompt files in the generated folders"
    elif result.failures:
        result.summary = "%s in %s of %s" % (
            plural(len(result.failures), "problem"),
            plural(rows_total, "row"),
            plural(files_total, "prompt file"),
        )
    else:
        result.summary = "%s in %s map to rule files; every rule_id has a row; %s in prompts resolve" % (
            plural(rows_total, "row"),
            plural(files_total, "prompt file"),
            plural(mentions_ok, "rule-file name"),
        )
        if result.pending:
            result.summary += "; %d pending" % len(result.pending)
    note = inactive_note(ctx, manifest_active, ctx.generated_targets())
    if note:
        result.notes.append(note)
    return result


# ---------------------------------------------------------------------------
# Check 6: no literal project, forbidden other-product or provider name
# ---------------------------------------------------------------------------

def carries_fill(value):
    """True when a string value is still an unanswered [fill] placeholder.

    Check 17 reports the marker under its onboarding step; check 6 must not read the placeholder
    text as an identity, forbidden or provider name (the fresh-bootstrap failure in C7-1)."""
    return isinstance(value, str) and "[fill]" in value.lower()


def identity_words(ctx, result):
    """The literal values of config/project.toml that must not appear outside config/."""
    project_file = ctx.path("config/project.toml")
    data = ctx.toml.get(project_file)
    words = []
    if not isinstance(data, dict) or not isinstance(data.get("project"), dict):
        result.failures.append("config/project.toml: no [project] table to read the identity from")
        return words
    project = data["project"]
    name = project.get("name") if isinstance(project.get("name"), str) else ""

    def usable(value):
        """A real identity value, not an unanswered [fill] placeholder."""
        return isinstance(value, str) and value.strip() and not carries_fill(value)

    for key in ("name", "display_name", "env_prefix", "c_prefix"):
        value = project.get(key)
        if usable(value):
            words.append((value.strip(), "config/project.toml %s" % key))
    package = project.get("kotlin_base_package")
    if usable(package):
        segments = package.strip().split(".")
        if len(segments) >= 3 and segments[-1].lower() == name.lower():
            label = segments[1]
            if label.lower() not in GENERIC_PACKAGE_LABELS:
                words.append((label, "config/project.toml kotlin_base_package (organisation)"))
        words.append((package.strip(), "config/project.toml kotlin_base_package"))
    for key in ("base_url_production", "base_url_staging"):
        value = project.get(key)
        if usable(value):
            url = value.strip() if "://" in value else "https://" + value.strip()
            try:
                host = urlparse(url).hostname
            except ValueError:
                result.failures.append("config/project.toml: [project] %s is not a valid URL" % key)
                continue
            if host:
                words.append((host, "config/project.toml %s host" % key))
    return words


def fill_marked_line(ctx, relative, needle):
    """True when the line carrying `needle` still has a live [fill] marker.

    A required list whose declaration line is still a fill placeholder is unfilled, not empty on
    purpose: check 17 and --todo report the line, and check 6 must not turn it into a failure."""
    path = ctx.path(relative)
    text = read_text(path) if path in ctx.app_files else None
    if text is None:
        return False
    for line in text.splitlines():
        if needle in line and "[fill]" in line.lower():
            return True
    return False


def feature_strings(obj):
    if isinstance(obj, dict):
        for child in obj.values():
            yield from feature_strings(child)
    elif isinstance(obj, list):
        for child in obj:
            yield from feature_strings(child)
    elif isinstance(obj, str):
        yield obj


def provider_words(ctx, result):
    """The provider and model word list from its one home, the product providers file.

    Returns (words, source, still_filled): `still_filled` is true when provider_words is empty and
    its declaration line still carries the [fill] marker."""
    providers = ctx.toml.get(ctx.path(PROVIDERS_FILE))
    source = PROVIDERS_FILE + " [grep_patterns]"
    if isinstance(providers, dict) and isinstance(providers.get("grep_patterns"), dict):
        words = providers["grep_patterns"].get("provider_words")
        if isinstance(words, list):
            features = dig(ctx.toml.get(ctx.path(FEATURE_SCOPE_FILE)), "features")
            values = list(feature_strings(features))
            found = []
            for word in words:
                if not isinstance(word, str) or not word.strip() or word.strip() != word:
                    result.failures.append("%s: invalid provider_words entry %r" % (source, word))
                if not isinstance(word, str) or not word.strip() or carries_fill(word):
                    continue
                word = word.strip()
                found.append(word)
                pattern = re.compile(r"(?<!\w)%s(?!\w)" % re.escape(word), re.I)
                if not any(pattern.search(value) for value in values):
                    result.failures.append("%s: provider word %r is unused by any feature" % (source, word))
            if found:
                return found, source, False
    return [], source, fill_marked_line(ctx, PROVIDERS_FILE, "provider_words")


def exempt_lines(text, tables):
    """Line numbers that sit inside one of the named TOML tables (or their sub-tables)."""
    exempt = set()
    inside = False
    # Only real headers can switch tables. Skip strings and comments, including
    # header-shaped lines in multiline examples.
    offset = pos = depth = 0
    token = re.compile(r"""["'#\[\]]""")
    for number, line in enumerate(text.split("\n"), 1):
        start = offset
        offset += len(line) + 1
        outside = pos <= start and depth == 0
        while match := token.search(text, pos, offset):
            if match[0] in "[]":
                depth += 1 if match[0] == "[" else -1
                pos = match.end()
                continue
            if match[0] == "#":
                pos = offset
                break
            pos = _toml_string_end(text, match.start())
        pos = max(pos, offset)
        if outside and line.lstrip().startswith("["):
            try:
                header = tomllib.loads(line)
            except tomllib.TOMLDecodeError:
                pass  # An array continuation, not a complete table header.
            else:
                inside = any(name in header for name in tables)
        if inside:
            exempt.add(number)
    return exempt


def forbidden_names(ctx, result):
    """The other products' names the app forbids, from config/project.toml [naming].

    The key is optional: an absent table or key means no forbidden names, and an empty list
    is the documented answer. A malformed table, list or entry fails the check rather than
    silently disabling it."""
    data = ctx.toml.get(ctx.path(FORBIDDEN_NAMES_FILE))
    if not isinstance(data, dict):
        return []
    naming = data.get(FORBIDDEN_NAMES_TABLE)
    if naming is None:
        return []
    if not isinstance(naming, dict):
        result.failures.append(
            "%s: [%s] is not a table" % (FORBIDDEN_NAMES_FILE, FORBIDDEN_NAMES_TABLE)
        )
        return []
    values = naming.get(FORBIDDEN_NAMES_KEY)
    if values is None:
        return []
    if not isinstance(values, list):
        result.failures.append(
            "%s: [%s] %s is not a list of names"
            % (FORBIDDEN_NAMES_FILE, FORBIDDEN_NAMES_TABLE, FORBIDDEN_NAMES_KEY)
        )
        return []
    names = []
    for index, value in enumerate(values, 1):
        if not isinstance(value, str) or not value.strip():
            result.failures.append(
                "%s: [%s] %s entry %d is not a non-empty string"
                % (
                    FORBIDDEN_NAMES_FILE,
                    FORBIDDEN_NAMES_TABLE,
                    FORBIDDEN_NAMES_KEY,
                    index,
                )
            )
            continue
        if carries_fill(value):
            # An unfilled template answer is not a name; --todo lists the line to replace.
            continue
        names.append(value.strip())
    return names


def check_literal_names(ctx):
    result = Result("literal-names")
    words = identity_words(ctx, result)
    words += [(w, "forbidden name") for w in forbidden_names(ctx, result)]
    providers, source, providers_filled = provider_words(ctx, result)
    if not providers:
        if providers_filled:
            result.notes.append(
                "%s: provider word list is still a [fill] placeholder; --todo lists the line"
                % PROVIDERS_FILE
            )
        else:
            result.failures.append(
                "cannot read the provider word list from %s [grep_patterns] provider_words"
                % PROVIDERS_FILE
            )
    words += [(w, "provider word") for w in providers]
    labels = {}
    for word, label in words:
        labels.setdefault(word.lower(), label)
    if not labels:
        result.summary = "nothing to look for"
        return result
    ordered = sorted(labels, key=len, reverse=True)
    # Case-insensitive word, bounded by a non-alphanumeric before it and by anything but a
    # lower-case letter or digit after it: a name joined to a suffix matches, a longer word does not.
    pattern = re.compile(
        r"(?<![A-Za-z0-9])(?i:(%s))(?![a-z0-9])" % "|".join(re.escape(w) for w in ordered)
    )
    scanned = 0
    hits = []
    for path in ctx.citation_files:
        if ctx.cached_pin and is_inside(os.path.abspath(str(path)), ctx.stack_root_str):
            continue
        relative = ctx.rel(path)
        if relative.split("/", 1)[0] in LITERAL_SCAN_EXCLUDED or relative.startswith(
            PRODUCT_BLUEPRINTS_DIR + "/"
        ):
            continue
        text = read_text(path)
        if text is None:
            result.failures.append("%s: cannot read as UTF-8 text for literal-name checking" % relative)
            continue
        scanned += 1
        exempt = exempt_lines(text, GREP_LIST_TABLES[relative]) if relative in GREP_LIST_TABLES else set()
        for number, line in enumerate(text.splitlines(), 1):
            if number in exempt:
                continue
            for match in pattern.finditer(line):
                found = match.group(1)
                hits.append(
                    '%s:%d: "%s" (%s) in: %s'
                    % (relative, number, found, labels.get(found.lower(), "name"), line.strip()[:120])
                )
    result.failures.extend(hits)
    identity = sum(1 for label in labels.values() if label.startswith("config/"))
    forbidden_count = sum(1 for label in labels.values() if label == "forbidden name")
    provider_count = sum(1 for label in labels.values() if label == "provider word")
    result.summary = "%s scanned for %s, %s and %s" % (
        plural(scanned, "file"),
        plural(identity, "identity word"),
        plural(forbidden_count, "forbidden name"),
        plural(provider_count, "provider word"),
    )
    if ctx.cached_pin:
        result.notes.append("external cached stack skipped (validated at stack release)")
    if source:
        result.notes.append("provider words from %s: %s" % (source, ", ".join(providers)))
    if hits:
        result.summary = "%s found (%s)" % (plural(len(hits), "literal name"), result.summary)
    elif result.failures:
        result.summary = "the word lists could not be read in full (%s)" % result.summary
    return result


# ---------------------------------------------------------------------------
# Check 7: [[sections]] include entries resolve
# ---------------------------------------------------------------------------


def check_includes(ctx):
    result = Result("includes")
    total = resolved = 0
    for path, data in ctx.target_tomls():
        for where, sections in find_key(data, "sections"):
            if not isinstance(sections, list):
                continue
            for index, section in enumerate(sections):
                if not isinstance(section, dict) or section.get("type") != "include":
                    continue
                total += 1
                label = "%s: %s[%d]" % (ctx.rel(path), where, index)
                value = section.get("path")
                if not isinstance(value, str) or not value.strip():
                    result.failures.append("%s: include entry has no path" % label)
                    continue
                target = resolve(ctx, path.parent, value)
                state = ctx.classify(target, FILE)
                if state == OK:
                    resolved += 1
                elif state == PENDING:
                    result.pending.append('%s "%s" %s' % (label, value, state_note(state, ctx, target)))
                else:
                    result.failures.append('%s "%s" %s' % (label, value, state_note(state, ctx, target)))
    if total == 0:
        result.summary = "no [[sections]] include entries declared in the generated folders"
    else:
        result.summary = "%s: %d resolve" % (plural(total, "include entry", "include entries"), resolved)
        if result.pending:
            result.summary += ", %d pending" % len(result.pending)
        if result.failures:
            result.summary += ", %d fail" % len(result.failures)
    return result


# ---------------------------------------------------------------------------
# Check 8: shared/_template mirrors modules/_template
# ---------------------------------------------------------------------------


def relative_files(ctx, top):
    base = ctx.rel(top) + "/"
    return {ctx.rel(p)[len(base):]: p for p in ctx.files if ctx.rel(p).startswith(base)}


def first_difference(left, right):
    for number, (a, b) in enumerate(zip(left, right), 1):
        if a != b:
            return number
    return min(len(left), len(right)) + 1


def compare_code_mirror(ctx, result, lang_dir):
    modules, shared = lang_dir / "modules" / "_template", lang_dir / "shared" / "_template"
    label = ctx.rel(lang_dir)
    if not modules.is_dir() or not shared.is_dir():
        result.failures.append("%s: needs both modules/_template/ and shared/_template/" % label)
        return 0, 0
    m_files, s_files = relative_files(ctx, modules), relative_files(ctx, shared)
    for name in sorted(set(m_files) - set(s_files)):
        result.failures.append("%s: modules/_template/%s has no shared twin" % (label, name))
    shared_only = 0
    for name in sorted(set(s_files) - set(m_files)):
        if name.split("/", 1)[0] in SHARED_ONLY_CODE_DIRS:
            shared_only += 1
        else:
            result.failures.append("%s: shared/_template/%s has no modules twin" % (label, name))
    same = 0
    for name in sorted(set(m_files) & set(s_files)):
        m_text, s_text = read_text(m_files[name]), read_text(s_files[name])
        if m_text is None or s_text is None:
            result.failures.append("%s: %s is not UTF-8 text in one mirror" % (label, name))
            continue
        # Each mirror's comment_structure_ref must name its own mirror, spelled in full or in the
        # short form "comment-structures/{layer}/{category}/"; both spellings compare equal.
        m_lines, m_wrong = normalise_refs(m_text, own=MODULES_SEGMENT, other=SHARED_SEGMENT)
        s_lines, s_wrong = normalise_refs(s_text, own=SHARED_SEGMENT, other=MODULES_SEGMENT)
        if lang_dir.name == "goose":
            # Root-relative imports and the file's own documented path must point
            # at the shared module. Do not rewrite other prose or code literals.
            prefix = lang_dir.parent.parent.name + "/modules/"
            for i, line in enumerate(m_lines):
                if i and m_lines[i - 1] == "## Path" and line.startswith(prefix + "{module}/"):
                    m_lines[i] = prefix + "shared/" + line[len(prefix):]
                else:
                    m_lines[i] = re.sub(r"^([ \t]*import[ \t]+modules\.)\{module\}\.",
                                        r"\g<1>shared.{module}.", line)
        for number in m_wrong:
            result.failures.append(
                "%s: modules/_template/%s:%d comment_structure_ref names the shared mirror"
                % (label, name, number)
            )
        for number in s_wrong:
            result.failures.append(
                "%s: shared/_template/%s:%d comment_structure_ref names the modules mirror"
                % (label, name, number)
            )
        if m_lines != s_lines:
            result.failures.append(
                "%s: %s differs between the mirrors beyond mirror-specific references (first at line %d)"
                % (label, name, first_difference(m_lines, s_lines))
            )
        elif not m_wrong and not s_wrong:
            same += 1
    return same, shared_only


def normalise_refs(text, own, other):
    """Lines with every comment_structure_ref reduced to the short form, plus wrong-mirror lines."""
    chunks, wrong = [], []
    pos = 0
    try:
        for key, value, number, start, end in _decl_toml_values(text, with_spans=True):
            if key != "comment_structure_ref":
                continue
            if other in value:
                wrong.append(number)
            chunks.append(text[pos:start])
            chunks.append(text[start:end].replace(own, "comment-structures/").replace(other, "comment-structures/"))
            pos = end
    except tomllib.TOMLDecodeError:
        pass  # The parse check owns malformed documents.
    chunks.append(text[pos:])
    return "".join(chunks).splitlines(), wrong


def compare_comment_mirror(ctx, result, comment_dir):
    modules, shared = comment_dir / "modules" / "_template", comment_dir / "shared" / "_template"
    label = ctx.rel(comment_dir)
    if not modules.is_dir() or not shared.is_dir():
        result.failures.append("%s: needs both modules/_template/ and shared/_template/" % label)
        return 0
    m_files, s_files = relative_files(ctx, modules), relative_files(ctx, shared)
    for name in sorted(set(m_files) ^ set(s_files)):
        side = "modules" if name in m_files else "shared"
        result.failures.append("%s: %s/_template/%s has no twin" % (label, side, name))
    same = 0
    for name in sorted(set(m_files) & set(s_files)):
        if m_files[name].read_bytes() == s_files[name].read_bytes():
            same += 1
        else:
            result.failures.append("%s: %s differs between the two mirrors" % (label, name))
    return same


def check_mirrors(ctx):
    result = Result("mirrors")
    parts = []
    active = active_targets(ctx)
    for target in ctx.mirror_targets:
        if not ctx.generated[target]:
            continue
        if active is not None and target not in active:
            continue
        target_dir = ctx.path(target)
        code_dir = target_dir / "code-structures"
        langs = sorted(d for d in os.listdir(str(code_dir)) if (code_dir / d).is_dir()) if code_dir.is_dir() else []
        if not langs:
            result.failures.append("%s: no code-structures/{lang}/ folder to compare" % target)
        for lang in langs:
            same, shared_only = compare_code_mirror(ctx, result, code_dir / lang)
            parts.append(
                "%s code-structures/%s: %s (+%d in %s)"
                % (
                    target,
                    lang,
                    plural(same, "matching twin"),
                    shared_only,
                    "/".join(d + "/" for d in SHARED_ONLY_CODE_DIRS),
                )
            )
        same = compare_comment_mirror(ctx, result, target_dir / "comment-structures")
        parts.append("%s comment-structures: %s" % (target, plural(same, "identical twin")))
    skipped = [t for t in ctx.targets if t not in ctx.mirror_targets and t != ARBITER and ctx.generated[t]]
    if not parts and not result.failures:
        result.summary = "no generated target keeps a mirror yet"
    else:
        result.summary = "; ".join(parts)
    if skipped:
        why = "registry mirror = false" if ctx.registry is not None else "their blueprint section 7.6"
        result.notes.append("no mirror kept (%s): %s" % (why, ", ".join(skipped)))
    if result.failures:
        result.summary = "%s (%s)" % (plural(len(result.failures), "mirror difference"), result.summary)
    note = inactive_note(ctx, active, ctx.mirror_targets)
    if note:
        result.notes.append(note)
    return result


# ---------------------------------------------------------------------------
# Check 9: every config folder is a registered target; the registry is well formed
# ---------------------------------------------------------------------------


def str_list(value):
    """The value when it is a list of non-empty strings (an empty list included), else None."""
    if isinstance(value, list) and all(isinstance(v, str) and v.strip() for v in value):
        return value
    return None


def config_folders(ctx):
    """(folders, links) in the target root that may be targets, non-target folders aside.

    A symbolic link is returned apart: the checker never follows one, so a target behind it
    would go unchecked."""
    root = ctx.stack_root
    names, links = [], []
    if not root.is_dir():
        return names, links
    for name in sorted(os.listdir(str(root))):
        if name in NON_TARGET_DIRS or name in IGNORED_DIR_NAMES:
            continue
        full = root / name
        if os.path.islink(str(full)):
            links.append(name)
        elif full.is_dir():
            names.append(name)
    return names, links


def check_repo_scripts(ctx, result):
    """Check 9's distribution rule: a repo-root script equals the stack's shipped copy.

    `scripts/<name>` at the repo root is the copy an app runs, and
    `stack/repo-scripts/<name>` is the stack's source of it, so a root copy that exists must
    be byte-identical. `scripts/box_gate.sh` has no stack copy and is never compared."""
    shipped = ctx.path(REPO_SCRIPTS_DIR)
    root = ctx.app_root.parent / "scripts"
    for directory in (shipped, root):
        if directory.is_symlink():
            result.failures.append("%s/: refusing a symbolic link" % directory.name)
            return
    if not shipped.is_dir():
        result.failures.append(
            "%s/: missing; the stack ships the repo-root scripts a new app copies (STACK.md)"
            % REPO_SCRIPTS_DIR
        )
        return
    files, compared, identical = [], 0, 0
    try:
        scripts = sorted(shipped.iterdir())
    except OSError as error:
        result.failures.append("%s/: cannot inspect: %s" % (REPO_SCRIPTS_DIR, error))
        return
    for path in scripts:
        relative = ctx.rel(path)
        if not contained_file(path, ctx.stack_root):
            result.failures.append("%s: is not a regular file" % relative)
            continue
        files.append(path.name)
        target = root / path.name
        try:
            mode = target.lstat().st_mode
        except (FileNotFoundError, NotADirectoryError):
            continue  # An app need not have copied every shipped script.
        except OSError as error:
            result.failures.append("scripts/%s: cannot inspect: %s" % (path.name, error))
            continue
        if stat.S_ISLNK(mode):
            result.failures.append("scripts/%s: refusing a symbolic link" % path.name)
            continue
        if not stat.S_ISREG(mode) or not realpath_inside(target, root.parent):
            result.failures.append("scripts/%s: is not a regular file" % path.name)
            continue
        compared += 1
        try:
            same = target.read_bytes() == path.read_bytes()
        except OSError as error:
            result.failures.append(
                "%s: cannot compare with scripts/%s: %s" % (relative, path.name, error)
            )
            continue
        if same:
            identical += 1
        else:
            result.failures.append(
                "scripts/%s: differs from %s/%s; a repo-root copy is byte-identical to the "
                "stack's copy" % (path.name, REPO_SCRIPTS_DIR, path.name)
            )
    result.notes.append(
        "%s: %s shipped, %s compared, %s byte-identical"
        % (REPO_SCRIPTS_DIR, plural(len(files), "file"), compared, identical)
    )


def check_registry(ctx):
    result = Result("registry")
    folders, links = config_folders(ctx)
    for link in links:
        result.failures.append(
            "%s: a symbolic link at the stack root; the checker never follows links, so a target "
            "here would go unchecked" % link
        )
    # The root copies are a distribution fact of the stack, not of one example's app layer.
    if not ctx.app_is_example:
        check_repo_scripts(ctx, result)
    later = ctx.later_targets()
    listed = "%s [targets]" % REGISTRY_FILE if ctx.registry is not None else "the built-in target list"
    for folder in folders:
        if folder in ctx.targets:
            continue
        if folder in later:
            if ctx.by_top.get(folder):
                result.failures.append(
                    "%s/: registered with status later but holds files; a target becomes active "
                    "through _cross_target_rules.toml [onboarding] (_cross_target.md section 7.2.1)"
                    % folder
                )
            continue
        result.failures.append(
            "%s/: not a registered active target (%s); a new target joins only through "
            "_cross_target_rules.toml [onboarding] (L-110)" % (folder, listed)
        )
    if ctx.registry is None:
        if ctx.path(REGISTRY_FILE).is_file():
            result.failures.append(
                "%s: does not parse or has no [targets] table (the target registry, L-110)" % REGISTRY_FILE
            )
        elif ctx.generated[ARBITER]:
            result.failures.append("%s: missing; it holds the target registry (L-110)" % REGISTRY_FILE)
        else:
            result.pending.append(
                "%s [targets] is not generated yet; the built-in list of %s stands in for it"
                % (REGISTRY_FILE, plural(len(BUILTIN_TARGETS), "target folder"))
            )
        if result.failures:
            result.summary = plural(len(result.failures), "registry problem")
        else:
            result.summary = "%s under stack/, each a known target; the registry is pending" % plural(
                len(folders), "folder"
            )
        return result
    check_registry_rows(ctx, result)
    check_registry_wiring(ctx, result)
    if result.failures:
        result.summary = "%s (%s registered)" % (
            plural(len(result.failures), "registry problem"),
            plural(len(ctx.registry), "target"),
        )
    else:
        result.summary = (
            "%s registered (%d active, %d later); every folder under stack/ is a registered active "
            "target; roots, tree, edges, fan-out and CI jobs agree"
            % (plural(len(ctx.registry), "target"), len(ctx.targets), len(later))
        )
    return result


def check_registry_rows(ctx, result):
    """The rows of [targets] and the root allow-list of [tree]."""
    data = ctx.toml[ctx.path(REGISTRY_FILE)]
    tree = data.get("tree") if isinstance(data.get("tree"), dict) else {}
    root_entries = str_list(tree.get("root_entries"))
    reserved = str_list(tree.get("reserved", []))
    if root_entries is None:
        result.failures.append(
            "%s: [tree] root_entries is not a list of repo-root entries (the root allow-list, "
            "_cross_target.md section 2.1)" % REGISTRY_FILE
        )
    if reserved is None:
        result.failures.append("%s: [tree] reserved is not a list of repo-root entries" % REGISTRY_FILE)
        reserved = []
    for entry in sorted(set(root_entries or []) & set(reserved)):
        result.failures.append('%s: [tree] "%s" is both a root entry and reserved' % (REGISTRY_FILE, entry))
    if row_field(ctx.registry.get(ARBITER), "status") != "active":
        result.failures.append("%s: [targets.%s] is missing or not active" % (REGISTRY_FILE, ARBITER))
    owners = {}
    for target, row in ctx.registry.items():
        label = "%s [targets.%s]" % (REGISTRY_FILE, target)
        if target == "all":
            result.failures.append('%s: "all" cannot be a target id (L-110)' % label)
        if not isinstance(row, dict):
            result.failures.append("%s is not a table" % label)
            continue
        for key in sorted(set(row) - set(REGISTRY_KEYS)):
            result.failures.append('%s: unknown key "%s" (the keys are %s)' % (label, key, ", ".join(REGISTRY_KEYS)))
        status = row.get("status")
        if status not in STATUSES:
            result.failures.append("%s: status is %r, not one of %s" % (label, status, ", ".join(STATUSES)))
        if not isinstance(row.get("mirror"), bool):
            result.failures.append("%s: mirror is not true or false" % label)
        elif target in BUILTIN_MIRROR_TARGETS and row.get("mirror") is not True:
            result.failures.append(
                "%s: mirror must be true: its blueprint keeps shared/_template as a mirror "
                "(GENERATION.md section 7, check 8)" % label
            )
        languages = str_list(row.get("languages"))
        if not languages:
            result.failures.append("%s: languages is not a non-empty list of language names" % label)
        elif any(lang != lang.lower() for lang in languages):
            result.failures.append("%s: languages are written in lower case (rust, kotlin, c)" % label)
        builds = str_list(row.get("builds"))
        if builds is None or (status == "active" and not builds):
            result.failures.append("%s: builds is not a list of build names (an active target has one)" % label)
        roots = str_list(row.get("roots"))
        if not roots:
            result.failures.append("%s: roots is not a non-empty list of repo paths" % label)
            continue
        for root in roots:
            if root.startswith("/") or ".." in root.split("/"):
                result.failures.append('%s: root "%s" is not a relative repo path' % (label, root))
                continue
            if root in owners:
                result.failures.append('%s: root "%s" is already claimed by %s' % (label, root, owners[root]))
            owners[root] = target
            entry = root_entry(root)
            if root_entries is not None and entry not in root_entries:
                result.failures.append(
                    '%s: root "%s" starts with "%s", which [tree] root_entries does not list' % (label, root, entry)
                )
            if entry in reserved:
                result.failures.append('%s: root "%s" lies in the reserved "%s"' % (label, root, entry))


def check_registry_wiring(ctx, result):
    """The fan-out tables, the CI jobs and the edge allow-list against the registry."""
    data = ctx.toml[ctx.path(REGISTRY_FILE)]
    recipes = data.get("justfile_recipes")
    fan_out = recipes.get("fan_out") if isinstance(recipes, dict) else None
    ci = data.get("ci")
    jobs = ci.get("jobs") if isinstance(ci, dict) else None
    for target in ctx.targets:
        for build in str_list(row_field(ctx.registry.get(target), "builds")) or []:
            if not isinstance(fan_out, dict) or not isinstance(fan_out.get(build), dict):
                result.failures.append(
                    '%s: %s builds "%s", but [justfile_recipes.fan_out.%s] is missing' % (REGISTRY_FILE, target, build, build)
                )
            if not isinstance(jobs, dict) or not isinstance(jobs.get(build), dict):
                result.failures.append(
                    '%s: %s builds "%s", but [ci.jobs.%s] is missing' % (REGISTRY_FILE, target, build, build)
                )
    layout = ctx.toml.get(ctx.path(MONOREPO_LAYOUT_FILE))
    flow = layout.get("dependency_flow") if isinstance(layout, dict) else None
    edges = flow.get("edges") if isinstance(flow, dict) else None
    if not isinstance(edges, dict):
        result.failures.append(
            "%s: no [dependency_flow.edges] table (the edge allow-list keyed by registry id, "
            "_cross_target.md section 2.2)" % MONOREPO_LAYOUT_FILE
        )
        return
    for target in ctx.registry:
        if target not in edges:
            result.failures.append("%s: [dependency_flow.edges] has no entry for %s" % (MONOREPO_LAYOUT_FILE, target))
    for target, allowed in edges.items():
        if target not in ctx.registry:
            result.failures.append(
                "%s: [dependency_flow.edges] names %s, which is not a registered target" % (MONOREPO_LAYOUT_FILE, target)
            )
        if str_list(allowed) is None:
            result.failures.append(
                "%s: [dependency_flow.edges] %s is not a list of registry ids" % (MONOREPO_LAYOUT_FILE, target)
            )
            continue
        for other in allowed:
            if other == target:
                result.failures.append("%s: [dependency_flow.edges] %s names itself" % (MONOREPO_LAYOUT_FILE, target))
            elif other not in ctx.registry:
                result.failures.append(
                    "%s: [dependency_flow.edges] %s names %s, which is not a registered target"
                    % (MONOREPO_LAYOUT_FILE, target, other)
                )


# ---------------------------------------------------------------------------
# Check 10: every rule's binds/excludes names every registered target; coverage agrees
# ---------------------------------------------------------------------------


def known_citations(ctx):
    """The ledger rows, the decisions and the sections a reason may cite."""
    rows = {}
    for relative in DECISIONS_FILES:
        for rid, entries in (ledger_rows(ctx, relative) or {}).items():
            rows[rid] = entries[-1][1]
    arbiter = read_text(ctx.path(ARBITER_BLUEPRINT)) or ""
    decisions = set(re.findall(r"^\| D(\d+) \|", arbiter, re.M))
    sections = set(re.findall(r"^#{2,6}\s+(\d+(?:\.\d+)*)\.?\s", arbiter, re.M))
    # A section or decision of a sibling blueprint ("kotlin-sdk §3.1", "rust-backend.md §A5")
    # neither counts as a citation nor is checked against _cross_target.md.
    siblings = [t for t in (ctx.registry or {}) if t != ARBITER] or list(BUILTIN_TARGETS[1:])
    sibling_cite = re.compile(
        r"(?<![\w-])(?:%s)(?:\.md)?\s+(?:§\s?[\w.]*\w|D\d+)" % "|".join(re.escape(s) for s in siblings)
    )
    return rows, decisions, sections, sibling_cite


def scope_tables(obj, trail=()):
    """Yield (location, label, table) for every table below obj that holds binds or excludes.

    The location is the dotted table path ("banned.any_client"), with an index for an element of
    an array of tables ("principles[8]"); the label adds the element's id where it has one."""
    if not isinstance(obj, dict):
        return
    for name, value in obj.items():
        if name == "excludes":
            continue
        here = trail + (name,)
        items = []
        if isinstance(value, dict):
            items.append((".".join(here), ".".join(here), value))
        elif isinstance(value, list):
            for index, item in enumerate(value):
                if isinstance(item, dict):
                    location = "%s[%d]" % (".".join(here), index)
                    ident = item.get("id")
                    label = "%s (%s)" % (location, ident) if isinstance(ident, str) else location
                    items.append((location, label, item))
        for location, label, table in items:
            if "binds" in table or isinstance(table.get("excludes"), dict):
                yield location, label, table
            yield from scope_tables(table, (location,))


def check_pair(result, label, table, universe, known, critical, file_level):
    """Check one binds/excludes pair; return the ids it binds, or None when binds is unusable.

    critical holds the scope names ("redaction", "cross-workspace-owners:banned.any_client") one
    of which a cited ledger row must name, with the excluded id, when the scope is
    safety-critical; it is empty otherwise."""
    binds, excludes = table.get("binds"), table.get("excludes")
    scope_of = "the registry" if file_level else "its file's binds"
    if binds is None:
        result.failures.append(
            "%s: no binds (every scope names the targets it binds; _cross_target.md section 7.2.1)" % label
        )
        return None
    if str_list(binds) is None:
        result.failures.append("%s: binds is not a list of registry ids" % label)
        return None
    if excludes is None:
        result.failures.append("%s: no excludes table (write excludes = {} when the scope excludes none)" % label)
        excludes = {}
    elif not isinstance(excludes, dict):
        result.failures.append("%s: excludes is not a table of registry id = reason" % label)
        excludes = {}
    bound, excluded = set(binds), set(excludes)
    if "all" in bound or "all" in excluded:
        result.failures.append('%s: "all" is not a registry id; name every target (L-110)' % label)
    for target in sorted(t for t in bound if binds.count(t) > 1):
        result.failures.append("%s: binds names %s twice" % (label, target))
    for target in sorted(bound & excluded):
        result.failures.append("%s: %s is both bound and excluded" % (label, target))
    for target in sorted((bound | excluded) - set(universe) - {"all"}):
        result.failures.append("%s: names %s, which is not in %s" % (label, target, scope_of))
    for target in universe:
        if target not in bound and target not in excluded:
            result.failures.append(
                "%s: no verdict for %s (bind it, or exclude it with a cited reason)" % (label, target)
            )
    if len(bound) < 2:
        result.failures.append(
            "%s: binds %s; a scope binds at least two targets, and a one-target rule lives in that "
            "target's folder (_cross_target.md section 1)" % (label, plural(len(bound), "target"))
        )
    rows, decisions, sections, sibling_cite = known
    for target, reason in excludes.items():
        if not isinstance(reason, str) or not reason.strip():
            result.failures.append("%s: the reason for excluding %s is empty" % (label, target))
            continue
        reason = sibling_cite.sub("", reason)
        cited_rows = LEDGER_CITE.findall(reason)
        cited_decisions = DECISION_CITE.findall(reason)
        cited_sections = SECTION_CITE.findall(reason)
        if not (cited_rows or cited_decisions or cited_sections):
            result.failures.append(
                "%s: the reason for excluding %s cites no D#, L-n, S-n, P-n or section"
                % (label, target)
            )
        for row_id in cited_rows:
            if row_id not in rows:
                result.failures.append(
                    "%s: the reason for excluding %s cites %s, which %s does not hold"
                    % (label, target, row_id, ", ".join(DECISIONS_FILES))
                )
        for number in cited_decisions:
            if number not in decisions:
                result.failures.append(
                    "%s: the reason for excluding %s cites D%s, which %s does not hold"
                    % (label, target, number, ARBITER_BLUEPRINT)
                )
        for number in cited_sections:
            if number not in sections:
                result.failures.append(
                    "%s: the reason for excluding %s cites section %s, which %s does not have"
                    % (label, target, number, ARBITER_BLUEPRINT)
                )
        naming = [
            n for n in cited_rows
            if n in rows and re.search(r"(?<![\w-])%s(?![\w-])" % re.escape(target), rows[n])
            and any(re.search(r"(?<![\w.-])%s(?![\w-]|\.\w)" % re.escape(scope), rows[n]) for scope in critical)
        ]
        if critical and not naming:
            result.failures.append(
                "%s: excluding %s from a safety-critical scope needs a ledger row that names %s and "
                "the scope (%s; _cross_target.md section 7.2.1)" % (label, target, target, " or ".join(critical))
            )
    return [t for t in binds if t in set(universe)]


def safety_critical(ctx, result):
    """The scopes whose exclusions cite a ledger row: [scope_convention] safety_critical."""
    data = ctx.toml.get(ctx.path(INDEX_FILE))
    convention = data.get("scope_convention") if isinstance(data, dict) else None
    entries = str_list(convention.get("safety_critical")) if isinstance(convention, dict) else None
    if entries is None:
        result.failures.append(
            "%s: no [scope_convention] safety_critical list (_cross_target.md section 7.2.1)" % INDEX_FILE
        )
        return set(REQUIRED_SAFETY_CRITICAL)
    for entry in REQUIRED_SAFETY_CRITICAL:
        if entry not in entries:
            result.failures.append(
                '%s [scope_convention] safety_critical: "%s" is missing (L-110 (3))' % (INDEX_FILE, entry)
            )
    return set(entries) | set(REQUIRED_SAFETY_CRITICAL)


def dig(data, dotted):
    """The table at a dotted path of a parsed TOML file, or None."""
    for part in dotted.split("."):
        if not isinstance(data, dict):
            return None
        data = data.get(part)
    return data


def coverage_languages(ctx, path, data, coverage):
    """The governing rule of a [coverage] table and the languages of the targets it binds.

    A design-rules file whose [coverage] names no rule is governed by itself (§9.2.8, §9.2.9)."""
    rule_ref = coverage.get("rule")
    if isinstance(rule_ref, str):
        rule = ctx.toml.get(resolve(ctx, path.parent, rule_ref))
    else:
        rule = data if rule_ref is None else None
    metadata = rule.get("metadata") if isinstance(rule, dict) else None
    binds = str_list(metadata.get("binds")) if isinstance(metadata, dict) else None
    if binds is None:
        return rule_ref, None, None
    languages = []
    for target in binds:
        for language in str_list(row_field(ctx.registry.get(target), "languages")) or []:
            if language not in languages:
                languages.append(language)
    return rule_ref, binds, languages


def check_coverage(ctx, result):
    """Every coverage table has a cell per language of every target its rule binds."""
    count = 0
    for relative in COVERAGE_FILES:
        path = ctx.path(relative)
        data = ctx.toml.get(path)
        coverage = data.get("coverage") if isinstance(data, dict) else None
        if not isinstance(coverage, dict):
            result.failures.append(
                "%s: no [coverage] table (missing, unparsable, or without one; _cross_target.md "
                "section 7.2.1)" % relative
            )
            continue
        count += 1
        rule_ref, binds, languages = coverage_languages(ctx, path, data, coverage)
        if binds is None:
            result.failures.append(
                '%s: [coverage] rule "%s" names no _cross_target design rule with binds' % (relative, rule_ref)
            )
            continue
        name, form = coverage.get("table"), coverage.get("form")
        table = dig(data, name) if isinstance(name, str) else None
        if not isinstance(table, dict):
            result.failures.append("%s: [coverage] table %r names no table of this file" % (relative, name))
            continue
        if form not in COVERAGE_FORMS:
            result.failures.append(
                "%s: [coverage] form is %r, not one of %s" % (relative, form, ", ".join(COVERAGE_FORMS))
            )
            continue
        if form == "keyed":
            for language in languages:
                if not isinstance(table.get(language), dict):
                    result.failures.append(
                        "%s: [%s] has no [%s.%s] table, for a language of a target its rule binds"
                        % (relative, name, name, language)
                    )
        else:
            rows = [(key, row) for key, row in table.items() if isinstance(row, dict)]
            if not rows:
                result.failures.append("%s: [%s] holds no rows" % (relative, name))
            for key, row in rows:
                for language in languages:
                    if language not in row:
                        result.failures.append(
                            "%s: [%s.%s] has no %s cell (a language of a target its rule binds; "
                            "none is a value)" % (relative, name, key, language)
                        )
        if relative in PROJECTION_FILES or "projections" in coverage:
            projections = coverage.get("projections")
            if not isinstance(projections, dict):
                result.failures.append(
                    "%s: [coverage] has no projections table naming the generator or mirror test of "
                    "each non-Rust column (P13)" % relative
                )
                continue
            for language in languages:
                value = projections.get(language)
                if language != CANONICAL_LANGUAGE and (not isinstance(value, str) or not value.strip()):
                    result.failures.append(
                        "%s: [coverage.projections] has no %s entry: name the generator or mirror test "
                        "that keeps the %s column in step (P13)" % (relative, language, language)
                    )
    return count


def blueprint_inner_scope_rows(ctx):
    """The inner-scope table of _cross_target.md section 7.2 as (line, file id, table, binds, excludes).

    The table has four cells (`File`, `Table`, `binds`, `excludes`); the `principle-matrix` row
    is skipped here because its `Table` cell is `each [[principles]] row`, not one backticked
    table, and `scope_tables` checks each principle's own binds/excludes. Returns None when the
    table is absent, so a removed table fails the check instead of passing empty.
    """
    text = read_text(ctx.path(ARBITER_BLUEPRINT)) or ""
    rows, in_table = [], False
    for number, line in enumerate(text.splitlines(), 1):
        if not line.lstrip().startswith("|"):
            in_table = False
            continue
        cells = split_row(line)
        if (
            len(cells) >= 4
            and cells[0].strip().strip("`* ").lower() == "file"
            and cells[1].strip().strip("`* ").lower() == "table"
        ):
            in_table = True
            continue
        if not in_table or all(SEPARATOR_CELL.match(c) for c in cells if c):
            continue
        if len(cells) < 4:
            continue
        file_id = re.fullmatch(r"`([^`]+)`", cells[0].strip())
        table_path = re.fullmatch(r"`\[([^\]]+)\]`", cells[1].strip())
        if not file_id or not table_path:
            continue
        rows.append((number, file_id.group(1), table_path.group(1), cells[2], cells[3]))
    return rows or None


def blueprint_scope_ids(cell):
    """The target ids a table cell names, or None when the cell is not a plain id list.

    `all sixteen (...)` means the registry; `each `[[principles]]` row` is checked by
    `scope_tables` and is not one id list.
    """
    text = cell.strip()
    if "each `[[principles]]` row" in text:
        return None
    if re.match(r"^all\s+[a-z]+", text):
        return "all"
    ids = re.findall(r"`([a-z0-9_-]+)`", text)
    return set(ids) if ids else None


def blueprint_scope_excludes(cell):
    """The target ids the `excludes` cell names: a backticked id group followed by a colon."""
    found = set()
    for group in re.findall(r"((?:`[a-z0-9_-]+`(?:,\s*)?)+):", cell):
        found.update(re.findall(r"`([a-z0-9_-]+)`", group))
    return found


def check_blueprint_inner_scopes(ctx, result, rules):
    """Every inner-scope table row in _cross_target.md names the rule's own binds and excludes.

    The blueprint's section 7.2 table is the scope record an implementer reads; a row that
    disagrees with the rule is the defect X-2/MF-4 fixed by hand, so it is compared here (MF-4).
    `rules` maps rule_id to its parsed TOML."""
    rows = blueprint_inner_scope_rows(ctx)
    if rows is None:
        result.failures.append(
            "%s: no inner-scope table (File | Table | binds | excludes) in section 7.2; the "
            "scope record must stay in step with the rules (MF-4)" % ARBITER_BLUEPRINT
        )
        return 0, 0
    checked = 0
    for number, file_id, table_path, binds_cell, excludes_cell in rows:
        bound = blueprint_scope_ids(binds_cell)
        if bound is None:
            continue
        rule = rules.get(file_id)
        if rule is None:
            result.failures.append(
                "%s: the inner-scope table names `%s`, which is no rule_id under %s/design-rules/"
                % (ctx.rel(ctx.path(ARBITER_BLUEPRINT)), file_id, ARBITER)
            )
            continue
        table = dig(rule, table_path)
        if not isinstance(table, dict):
            result.failures.append(
                "%s: the inner-scope table row `%s` names `[%s]`, which the rule does not define"
                % (ctx.rel(ctx.path(ARBITER_BLUEPRINT)), file_id, table_path)
            )
            continue
        rule_binds = set(str_list(table.get("binds")) or [])
        if bound == "all":
            bound = set(ctx.registry)
        excludes = table.get("excludes")
        rule_excludes = set(excludes) if isinstance(excludes, dict) else set()
        excluded = blueprint_scope_excludes(excludes_cell)
        if bound != rule_binds:
            result.failures.append(
                "%s: the inner-scope row `%s [%s]` binds %s, but the rule binds %s (MF-4)"
                % (
                    ctx.rel(ctx.path(ARBITER_BLUEPRINT)),
                    file_id,
                    table_path,
                    ", ".join(sorted(bound)) or "none",
                    ", ".join(sorted(rule_binds)) or "none",
                )
            )
        if excluded != rule_excludes:
            result.failures.append(
                "%s: the inner-scope row `%s [%s]` excludes %s, but the rule excludes %s (MF-4)"
                % (
                    ctx.rel(ctx.path(ARBITER_BLUEPRINT)),
                    file_id,
                    table_path,
                    ", ".join(sorted(excluded)) or "none",
                    ", ".join(sorted(rule_excludes)) or "none",
                )
            )
        checked += 1
    return checked, len(rows)


def check_scopes(ctx):
    result = Result("scopes")
    if ctx.registry is None and ctx.generated[ARBITER]:
        result.summary = "skipped: the target registry does not parse or has no [targets] (see the registry check)"
        return result
    if ctx.registry is None:
        result.summary = "pending (_cross_target not generated yet)"
        result.pending.append(
            "the binds/excludes pairs and the coverage tables are read from %s/ once step 1 generates it" % ARBITER
        )
        return result
    ids = list(ctx.registry)
    known = known_citations(ctx)
    critical = safety_critical(ctx, result)
    seen = set()
    rules = {}
    files = inner = 0
    for path, data in ctx.tomls_under(ARBITER + "/design-rules/"):
        relative = ctx.rel(path)
        metadata = data.get("metadata")
        if not isinstance(metadata, dict) or not isinstance(metadata.get("rule_id"), str):
            result.failures.append(
                "%s: no [metadata] rule_id; every _cross_target design-rules file is a rule with "
                "rule_id, binds and [metadata.excludes] (_cross_target.md sections 7.2, 7.2.1)" % relative
            )
            continue
        files += 1
        rule_id = metadata["rule_id"]
        rules[rule_id] = data
        for where, _ in find_key(data, "applies_to"):
            result.failures.append(
                "%s: %s: applies_to is the target folders' layer key; a _cross_target rule names its "
                "targets in binds and excludes (_cross_target.md section 7.2.1)" % (relative, where)
            )
        # Every inner scope of a safety-critical file is safety-critical too.
        file_critical = rule_id in critical
        if file_critical:
            seen.add(rule_id)
        file_binds = check_pair(
            result, "%s [metadata]" % relative, metadata, ids, known,
            [rule_id] if file_critical else [], file_level=True,
        )
        body = {key: value for key, value in data.items() if key != "metadata"}
        for location, label, table in scope_tables(body):
            inner += 1
            key = "%s:%s" % (rule_id, location)
            if key in critical:
                seen.add(key)
            check_pair(
                result, "%s [%s]" % (relative, label), table, file_binds or [], known,
                [key] if file_critical or key in critical else [], file_level=False,
            )
    for entry in sorted(critical - seen):
        result.failures.append(
            '%s [scope_convention] safety_critical: "%s" names no scope (a rule_id, or rule_id:table '
            "holding a binds/excludes pair)" % (INDEX_FILE, entry)
        )
    blueprint_rows, blueprint_total = check_blueprint_inner_scopes(ctx, result, rules)
    tables = check_coverage(ctx, result)
    # A fixed root list must not return to the arbiter's scan roots (S-2/S-7); the roots are the
    # registry roots of the targets [grep_patterns].binds names.
    opacity_path = ctx.path(ARBITER + "/design-rules/contracts/model-opacity.toml")
    opacity = ctx.toml.get(opacity_path) or {}
    roots = opacity.get("scan_roots", {})
    if not isinstance(roots, dict):
        result.failures.append("%s: scan_roots must be a table" % ctx.rel(opacity_path))
    elif "today" in roots:
        result.failures.append(
            "%s [scan_roots].today: a fixed root list is back; derive the scan roots from "
            "[grep_patterns].binds at scan time (S-2/S-7)" % ctx.rel(opacity_path)
        )
    scope = "%s and %s over %s, %s" % (
        plural(files, "rule file"),
        plural(inner, "inner scope"),
        plural(len(ids), "registered target"),
        plural(tables, "coverage table"),
    )
    if blueprint_total:
        scope += (
            ", %d scoped rows checked in the blueprint inner-scope table "
            "(the principle-matrix row is checked per principle)"
        ) % blueprint_rows
    if result.failures:
        result.summary = "%s (%s)" % (plural(len(result.failures), "scope problem"), scope)
    else:
        result.summary = "%s: every scope names every target once, with cited reasons" % scope
    return result


# ---------------------------------------------------------------------------
# Check 11: product words in the target folders
# ---------------------------------------------------------------------------


def manifest_rows(ctx):
    """The [[modules]] rows of product.toml, or [] when it is absent or not yet valid."""
    data = ctx.toml.get(ctx.path(MANIFEST_FILE))
    if not isinstance(data, dict):
        return []
    rows = data.get("modules")
    if not isinstance(rows, list):
        return []
    return [row for row in rows if isinstance(row, dict)]


def manifest_module_names(ctx):
    """Every non-empty module name in product.toml, once and sorted."""
    names = set()
    for row in manifest_rows(ctx):
        name = row.get("name")
        if isinstance(name, str) and name.strip():
            names.add(name)
    return sorted(names)


def app_registry_codes(data):
    """The `[[registry]]` code strings of one error-code registry, in file order."""
    rows = data.get("registry") if isinstance(data, dict) else None
    if not isinstance(rows, list):
        return []
    codes = []
    for row in rows:
        if isinstance(row, dict):
            code = row.get("code")
            if isinstance(code, str) and code.strip():
                codes.append(code.strip())
    return codes


def example_registry_codes(ctx):
    """The code -> example name map of every stack/examples/*/product/contracts/error-codes.toml."""
    root = ctx.path(EXAMPLES_DIR)
    found = {}
    if root.is_symlink() or not root.is_dir():
        return found
    for name in sorted(os.listdir(root)):
        if name.startswith("."):
            continue
        example = root / name
        path = example / EXAMPLE_ERROR_CODES
        if not example_file(path, example):
            continue
        try:
            with open(path, "rb") as handle:
                data = tomllib.load(handle)
        except (OSError, tomllib.TOMLDecodeError):
            continue
        for code in app_registry_codes(data):
            found.setdefault(code, name)
    return found


def app_c_prefix_upper(ctx):
    """The expanded upper-case C prefix of this app root, or "" when it is not answered yet."""
    data = ctx.toml.get(ctx.path("config/project.toml"))
    project = data.get("project") if isinstance(data, dict) else None
    prefix = project.get("c_prefix") if isinstance(project, dict) else None
    if isinstance(prefix, str) and prefix.strip() and "[fill]" not in prefix:
        return prefix.strip().upper()
    return ""


def stack_files_outside_examples(ctx):
    """Include bookkeeping files in both code guards."""
    stack_root = ctx.stack_root_str
    examples_root = os.path.abspath(os.path.join(stack_root, EXAMPLES_DIR)) + os.sep
    tooling_roots = tuple(
        os.path.abspath(os.path.join(stack_root, d)) + os.sep for d in STACK_TOOLING_DIRS
    )
    found = []
    for path in ctx.citation_files:
        absolute = os.path.abspath(str(path))
        if (
            not is_inside(absolute, stack_root)
            or absolute.startswith(examples_root)
            or any(absolute.startswith(tr) for tr in tooling_roots)
        ):
            continue
        found.append(path)
    return found


def check_app_registry_codes(ctx, result):
    """Fail a stack file that names an app error code the stack rule does not own.

    The stack may name its own `[[registry]]` codes or a worked example's codes, and it names an
    app's domain codes by role (S-59). A stack example's codes are always exempt, for every app
    root: a code a stack example defines is that example's illustration, and an app built from the
    library example legitimately shares those codes, so an app's own code can enter the stack only
    by being added to an example registry, which a review sees. The scan covers every file under
    stack/ except the worked examples, which are app roots with their own registries, and is
    case-sensitive and whole-word. It matches the bare code, the registry constant that carries it (`ERR_<code>`)
    and the C-prefixed forms (`{C_PREFIX}_<code>`, `{C_PREFIX}_NATIVE_STATUS_<code>`), with the
    expanded upper-case C prefix of config/project.toml when the app answers it. Returns the hit
    count, the stack files scanned, the stack codes and the example codes."""
    product_codes = app_registry_codes(ctx.toml.get(ctx.path(APP_ERROR_CODES_FILE)))
    stack_codes = app_registry_codes(ctx.toml.get(ctx.path(STACK_ERROR_CODES_FILE)))
    examples = example_registry_codes(ctx)
    forbidden = sorted(set(product_codes) - set(stack_codes) - set(examples))
    files = stack_files_outside_examples(ctx)
    scanned = len(files)
    hits = hit_files = 0
    if forbidden:
        alternatives = "|".join(
            re.escape(code) for code in sorted(forbidden, key=len, reverse=True)
        )
        forms = [
            # The bare code; a longer identifier that merely ends in the code is not a name
            # the stack gave the code.
            r"(?<![A-Za-z0-9_])(?:%s)(?![A-Za-z0-9_])" % alternatives,
            r"(?<![A-Za-z0-9_])ERR_(?:%s)(?![A-Za-z0-9_])" % alternatives,
            # The C ABI's two registry-code shapes, with the token prefix and with the expanded
            # prefix of config/project.toml (D3a).
            r"\{C_PREFIX\}_(?:NATIVE_STATUS_)?(?:%s)(?![A-Za-z0-9_])" % alternatives,
        ]
        prefix = app_c_prefix_upper(ctx)
        if prefix:
            forms.append(
                r"(?<![A-Za-z0-9_])%s_(?:NATIVE_STATUS_)?(?:%s)(?![A-Za-z0-9_])"
                % (re.escape(prefix), alternatives)
            )
        pattern = re.compile("|".join(forms))
        for path in files:
            text = read_text(path)
            if text is None:
                continue
            file_hits = 0
            for number, line in enumerate(text.splitlines(), 1):
                for match in pattern.finditer(line):
                    file_hits += 1
                    hits += 1
                    result.failures.append(
                        '%s:%d: "%s" is an app registry code the stack rule does not own; name '
                        "the code by role (S-59)" % (ctx.rel(path), number, match.group(0))
                    )
            if file_hits:
                hit_files += 1
    result.notes.append(
        "registry codes: %s, %s, %s; %s forbidden in stack files, %s in %s"
        % (
            plural(len(product_codes), "app code"),
            plural(len(stack_codes), "stack rule code"),
            plural(len(examples), "example code"),
            plural(len(forbidden), "app code"),
            plural(hits, "hit"),
            plural(scanned, "stack file"),
        )
    )
    if hit_files:
        result.notes.append("registry code: %s" % plural(hit_files, "file with a hit"))
    return hits, scanned, stack_codes, examples


def stack_local_codes(ctx):
    """Codes a stack rule declares in its own `[local_codes] codes` list.

    The desktop shell's four IPC codes and the browser extension's error union are client-local:
    they never enter the registry and the UI maps each, so the rule that owns them declares them
    next to its mechanism instead of the checker carrying a name list."""
    found = set()
    for path in stack_files_outside_examples(ctx):
        data = ctx.toml.get(path)
        table = data.get("local_codes") if isinstance(data, dict) else None
        if isinstance(table, dict):
            found.update(str_list(table.get("codes")) or ())
    return found


def unknown_code_fixture(ctx):
    """The one unknown-code fixture error-code-registry.toml declares, or "".

    Every stack test or example that shows an unknown code kept verbatim uses this spelling, so a
    fixture cannot mint a second undocumented code; the guard reads it from
    `[unknown_code_fixture] code`, never from a name list here."""
    data = ctx.toml.get(ctx.path(STACK_ERROR_CODES_FILE))
    table = data.get("unknown_code_fixture") if isinstance(data, dict) else None
    code = table.get("code") if isinstance(table, dict) else None
    return code.strip() if isinstance(code, str) and code.strip() else ""


def code_literals(ctx, path, text):
    """Scan embedded snippets too. Prefer the source span when a decoded field also matches."""
    declared = set()
    for label, pattern in CODE_FIELD_FORMS:
        for match in pattern.finditer(text):
            declared.add(match[1])
            yield match[1], label, match

    # Escaped keys and values and multiline TOML strings can have no literal
    # spelling in the source. The parsers still expose their decoded values.
    data = ctx.toml.get(path)
    if path.suffix == ".json":
        try:
            data = json.loads(text)
        except (ValueError, RecursionError):
            pass  # Keep scanning textual examples even in an incomplete document.
    for location, code in find_key(data, "code"):
        if isinstance(code, str) and code not in declared and re.fullmatch(r"[A-Z][A-Z0-9_]*", code):
            declared.add(code)
            yield code, location, None

    for form in CODE_DECLARATION_FORMS:
        declared.update(form.findall(text))
    for label, pattern in CODE_LITERAL_FORMS:
        for match in pattern.finditer(text):
            code = match[1]
            if label == "error.<CODE>" and code in declared:
                continue
            if label.startswith("{C_PREFIX}_NATIVE_STATUS_") and (
                code in C_NATIVE_STATUSES or code == "H"
            ):
                continue
            yield code, label, match


def check_code_literals(ctx, result, known_codes):
    """Fail a code-shaped literal in a stack file outside stack/examples/ that the stack does not own.

    The forms are `ERR_<CODE>`, `ErrorCodes.<CODE>`, JSON `"code": "<CODE>"`, TOML
    `code = "<CODE>"` and `code = '<CODE>'`, `error.<CODE>`, Rust `ErrorCode::new("<CODE>")`,
    Swift/Kotlin `ErrorCode("<CODE>")` and the C `{C_PREFIX}_NATIVE_STATUS_<CODE>` shape. A token
    (a `{...}` token) never matches an upper-case literal. `ERR_CODE_*` is the
    domain business-rule constant namespace (E9), not a registry code, the five
    `{C_PREFIX}_NATIVE_STATUS_*` names are that ABI's own values, and `..._NATIVE_STATUS_H` is its
    include guard; those narrowings keep the scan on codes. A message id `error.<CODE>` is
    accepted when the same file declares `<CODE>` as a code. A code a stack rule declares in
    `[local_codes] codes` (a client-local UI code) is known too, and the one
    `[unknown_code_fixture]` code is the documented exception for a test that shows an unknown
    code kept verbatim. Returns (hits, scanned, checked)."""
    known = set(known_codes) | stack_local_codes(ctx)
    fixture = unknown_code_fixture(ctx)
    files = stack_files_outside_examples(ctx)
    scanned = checked = hits = hit_files = 0
    for path in files:
        text = read_text(path)
        if text is None:
            continue
        scanned += 1
        file_hits = 0
        for code, label, match in code_literals(ctx, path, text):
            checked += 1
            if code in known or (fixture and code == fixture):
                continue
            file_hits += 1
            hits += 1
            location, spelling = ctx.rel(path), code
            if match:
                location += ":%d" % (text.count("\n", 0, match.start(1)) + 1)
                spelling = " ".join(match[0].splitlines())
            result.failures.append(
                '%s: "%s" (%s) is not a stack rule, worked-example or stack-local error '
                "code; name the code by role (S-59)" % (location, spelling, label)
            )
        if file_hits:
            hit_files += 1
    result.notes.append(
        "code literals: %s checked in %s, %s known (%s stack local, %s), %s"
        % (
            plural(checked, "code-shaped literal"),
            plural(scanned, "stack file"),
            plural(len(known), "stack, example or local code"),
            plural(len(known) - len(set(known_codes)), "code"),
            "the [unknown_code_fixture] code" if fixture else "no unknown-code fixture",
            plural(hits, "hit"),
        )
    )
    if hit_files:
        result.notes.append("code literal: %s" % plural(hit_files, "file with a hit"))
    return hits, scanned, checked


def vocabulary_forms(word):
    """The SCREAMING_SNAKE and snake_case spellings of one vocabulary value.

    A CamelCase value gains an underscore before each capital and before a digit run
    (`WaitingUser` -> `WAITING_USER`, `OpusOgg48k` -> `OPUS_OGG_48K`); both the upper and the lower
    spelling are scanned, and the lower one also without the digit-boundary underscore because a
    JSON value such as `opus_ogg48k` keeps the digits with the last word."""
    upper = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", word)
    upper = re.sub(r"(?<=[A-Za-z])(?=[0-9])", "_", upper).upper()
    forms = {upper, upper.lower(), re.sub(r"(?<=[A-Za-z])_(?=[0-9])", "", upper).lower()}
    forms.discard(word)
    return sorted(forms)


# Check 11 phrase matching: between two words a phrase accepts a camelCase join (no separator)
# or one line-internal run of separators. The run is either whitespace, punctuation, or
# whitespace around one punctuation run; mixing punctuation with whitespace without a closing
# space (`en` in`, `"en", "IN"`) is not a separator, which keeps a short locale tag from
# matching a quoted word followed by prose. A newline is never a separator: the scan is line by
# line.
PHRASE_SEPARATOR = r"(?:[ \t]+|[^A-Za-z0-9\s]+|[ \t]+[^A-Za-z0-9\s]+[ \t]+)"


def phrase_word_pattern(word):
    """The regex for one phrase word, including its plural and possessive endings.

    The last word of a phrase takes `s`, `es` and `'s` (also the typographic `’s`); a word that
    ends in `y` also takes `ies` on its stem. The alternatives are escaped literals, so a phrase
    stays a short finite alternation and the scan stays linear. The whole-word lookarounds around
    the phrase are still applied by `phrase_matchers`, not here."""
    base = re.escape(word)
    variants = [base, base + r"(?:s|es|'s|’s)"]
    if len(word) > 1 and word[-1].lower() == "y":
        variants.append(re.escape(word[:-1]) + "ies")
    return "(?:%s)" % "|".join(variants)


def whole_word_regex(pattern, flags=0):
    """Keep leading global flags at the start and leave capture numbering untouched."""
    verbose = re.compile(pattern, flags).flags & re.X
    leading = r"\(\?[aiLmsux]+\)|\(\?#(?:[^\\)]|\\[\s\S])*\)"
    if verbose:
        leading += r"|[ \t\n\r\f\v]|#[^\n]*\n"
    prefix = re.match(r"(?:%s)*" % leading, pattern).group()
    body = pattern[len(prefix):]
    if verbose:
        body += "\n"  # End a trailing verbose-mode comment before the closing group.
    return re.compile(prefix + r"(?<![A-Za-z0-9_])(?:%s)(?![A-Za-z0-9_])" % body, flags)


def phrase_matchers(phrases, result):
    """Batch literal phrases, but give each supplied regex its own capture namespace."""
    matchers, parts, labels = [], [], {}
    for phrase in phrases:
        text = phrase.strip()
        if re.search(r"[\\\[\](){}|+*?^$]", text):
            try:
                matchers.append((whole_word_regex(text, re.I), phrase))
            except (re.error, ValueError, OverflowError) as exc:
                result.failures.append(
                    "%s: [phrases] %r is not a valid phrase: %s" % (VOCABULARY_FILE, phrase, exc)
                )
            continue
        words = [word for word in re.split(r"[\s._/-]+", text) if word]
        if not words:
            result.failures.append("%s: [phrases] %r is not a valid phrase" % (VOCABULARY_FILE, phrase))
            continue
        if len(words) == 1 and words[0] != text:
            pattern = re.escape(text)  # Keep punctuation on a single word.
        else:
            pattern = ("(?:%s)?" % PHRASE_SEPARATOR).join(
                [re.escape(word) for word in words[:-1]] + [phrase_word_pattern(words[-1])]
            )
        name = "p%d" % len(parts)
        labels[name] = phrase
        parts.append("(?P<%s>%s)" % (name, pattern))
    if parts:
        matchers.append((whole_word_regex("|".join(parts), re.I), labels))
    return matchers


def product_word_regex(ctx, result):
    """The hard matchers, hard phrases and weak phrases check 11 scans.

    The `[words]` list is one combined alternation (cheap, escaped literals). Each `[patterns]`
    entry and each module-name-position expression is a matcher of its own: combining them into
    one alternation makes the regex engine backtrack across every long line, which turns the scan
    quadratic (the PATH_/WS_PATH_ patterns and the line-lookahead pattern interact). A separate
    matcher has the same hit count and the same found text. `[phrases]` entries are separate
    matchers too: they are case-insensitive and separator-insensitive, which a combined
    case-sensitive alternation cannot express.

    Only the vocabulary matchers depend on the vocabulary file."""
    path = ctx.path(VOCABULARY_FILE)
    data = ctx.toml.get(path)
    if path in ctx.toml_errors:
        result.failures.append("%s: does not parse: %s" % (VOCABULARY_FILE, ctx.toml_errors[path]))
        return [], [], []
    if not isinstance(data, dict):
        # A standalone registry can be checked without an app. The CLI requires
        # config/project.toml, and a product manifest also identifies an app.
        if any(ctx.path(name) in ctx.app_files for name in ("config/project.toml", MANIFEST_FILE)):
            result.failures.append("%s: missing required product vocabulary" % VOCABULARY_FILE)
        return [], [], []
    values = {}
    for table_name in ("words", "patterns", "forms"):
        table = data.get(table_name)
        listed = str_list(table.get("list")) if isinstance(table, dict) else None
        if table_name == "forms" and table is None:
            # [forms] is optional; without it only the CamelCase word forms are scanned.
            listed = []
        elif listed is None:
            result.failures.append("%s: no [%s] list array" % (VOCABULARY_FILE, table_name))
            listed = []
        values[table_name] = listed
    phrase_values = {"hard": [], "weak": []}
    phrase_table = data.get(VOCABULARY_PHRASES)
    if phrase_table is not None:
        if not isinstance(phrase_table, dict):
            result.failures.append("%s: [%s] is not a table" % (VOCABULARY_FILE, VOCABULARY_PHRASES))
        else:
            for level in ("hard", "weak"):
                listed = str_list(phrase_table.get(level))
                if listed is None:
                    result.failures.append(
                        "%s: [%s] has no %s list array"
                        % (VOCABULARY_FILE, VOCABULARY_PHRASES, level)
                    )
                    listed = []
                # A phrase repeated in both spellings is one term; count it once.
                phrase_values[level] = list(dict.fromkeys(listed))
    matchers = []
    word_parts, word_labels = [], {}
    for index, word in enumerate(values["words"]):
        name = "w%d" % index
        word_labels[name] = word
        word_parts.append(
            "(?P<%s>(?<![A-Za-z0-9_])(?:%s)(?![A-Za-z0-9_]))" % (name, re.escape(word))
        )
    for index, word in enumerate(values["forms"]):
        if word not in values["words"]:
            result.failures.append(
                "%s: [forms] %r is not a [words] entry" % (VOCABULARY_FILE, word)
            )
            continue
        for form_index, form in enumerate(vocabulary_forms(word)):
            name = "f%d_%d" % (index, form_index)
            word_labels[name] = word
            word_parts.append(
                "(?P<%s>(?<![A-Za-z0-9_])(?:%s)(?![A-Za-z0-9_]))" % (name, re.escape(form))
            )
    if word_parts:
        matchers.append((re.compile("|".join(word_parts)), word_labels))
    for pattern in values["patterns"]:
        try:
            compiled = whole_word_regex(pattern)
        except (re.error, ValueError, OverflowError) as exc:
            result.failures.append(
                "%s: [patterns] %r is not a valid regular expression: %s"
                % (VOCABULARY_FILE, pattern, exc)
            )
            continue
        matchers.append((compiled, pattern))
    hard_phrases = phrase_matchers(phrase_values["hard"], result)
    weak_phrases = phrase_matchers(phrase_values["weak"], result)
    if not hard_phrases:
        # An app may have no hard phrases yet; the phrase scan still runs for weak phrases and
        # the [words]/[patterns] matchers, so say that this half of the scan is empty instead of
        # leaving a silent pass (the verification report's C2-4).
        result.notes.append(
            "%s: phrase scan had no hard phrases (an app may have none)" % VOCABULARY_FILE
        )
    return matchers, hard_phrases, weak_phrases


def manifest_module_matchers(ctx):
    """Match manifest names only in module positions, never as free text."""
    names = manifest_module_names(ctx)
    if not names:
        return
    alternation = "|".join(re.escape(name) for name in sorted(names, key=len, reverse=True))
    for expression in (
        r"(?<![A-Za-z0-9_])crates/(?:%s)/",
        r"(?<![A-Za-z0-9_])backend/crates/(?:%s)(?![A-Za-z0-9_])",
        r"(?<![A-Za-z0-9_])sdk/crates/(?:%s)(?![A-Za-z0-9_])",
        r":sdk:(?:%s):",
        r":feature:(?:%s)(?![A-Za-z0-9_-])",
        r"(?<![A-Za-z0-9_])feature/(?:%s)/",
        r"""(?:^|[,{.])[ \t]*(?:module|\{module\}|"module"|'module')[ \t]*=[ \t]*["'](?:%s)["']""",
    ):
        yield re.compile(expression % alternation), "module-name"


def clean_targets(ctx, result):
    """The target ids stack/scripts/clean_targets.txt puts in enforce mode; every other id reports."""
    text = read_text(ctx.path(CLEAN_TARGETS_FILE))
    if text is None:
        result.notes.append("%s: not found; every target is in report mode" % CLEAN_TARGETS_FILE)
        return set()
    enforce = set()
    for line in text.splitlines():
        value = line.split("#", 1)[0].strip()
        if value:
            enforce.add(value)
    unknown = sorted(enforce - set(ctx.targets))
    if unknown:
        result.notes.append(
            "%s names no registered target, ignored: %s"
            % (CLEAN_TARGETS_FILE, ", ".join(unknown))
        )
    return enforce & set(ctx.targets)


def vocabulary_hits(text, matchers):
    """Only generated literal alternations need a group to identify the term."""
    for matcher, labels in matchers:
        for match in matcher.finditer(text):
            term = labels[match.lastgroup] if isinstance(labels, dict) else labels
            yield term, match.group(), match.start(), match.end()


def split_camel_case(text, separator):
    text = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", separator, text)
    return re.sub(r"(?<=[A-Z])(?=[A-Z][a-z])", separator, text)


def path_phrase_text(segment):
    """A path segment with camelCase joins and punctuation turned into word boundaries.

    A file name is one token, but the phrase matcher expects words: `SwiggyNotes` becomes
    "Swiggy Notes" and `food_orders` becomes "food orders", so the same matcher and the same
    whole-word boundaries see a file name the way they see a line of text. The unsplit segment is
    scanned too, so a context pattern that names punctuation (`hi.lproj`) still fires."""
    spaced = split_camel_case(segment, " ")
    return re.sub(r"[^A-Za-z0-9]+", " ", spaced)


def path_phrase_hits(relative, matchers):
    """The first hit of each phrase anywhere in one file's relative path.

    Every path segment is scanned both as written and with camelCase and punctuation split; the
    term is counted once per file so the same name in a folder and a file is not reported twice.
    """
    if not matchers:
        return []
    hits, seen = [], set()
    for segment in relative.split("/"):
        if not segment:
            continue
        for text in (segment, path_phrase_text(segment)):
            for phrase, found, _, _ in vocabulary_hits(text, matchers):
                key = phrase.lower()
                if key in seen:
                    continue
                seen.add(key)
                hits.append((phrase, found))
    return hits


def product_word_exempt(relative, term, start, end, line):
    """The exemption row that covers one hit, or None when no row does.

    A row (path, term, fragment, reason) covers only the hits of `term` whose span lies inside
    an occurrence of `fragment` on the same line. A second occurrence of the term elsewhere on
    the line is not covered; `fragment in line` alone would exempt every occurrence (C2-3)."""
    for index, (path, word, fragment, _) in enumerate(PRODUCT_WORD_EXEMPTIONS):
        if relative != path or term.lower() != word.lower() or not fragment:
            continue
        at = line.find(fragment)
        while at >= 0:
            if start >= at and end <= at + len(fragment):
                return index
            at = line.find(fragment, at + 1)
    return None


def check_product_words(ctx):
    result = Result("product-words")
    matchers, hard_phrases, weak_phrases = product_word_regex(ctx, result)
    module_names = set(manifest_module_names(ctx))
    matchers.extend(manifest_module_matchers(ctx))
    config_problems = len(result.failures)
    if ctx.cached_pin:
        result.notes.append("external cached stack skipped (validated at stack release)")
        if config_problems:
            result.summary = "%s in %s (external cached stack skipped)" % (
                plural(config_problems, "vocabulary problem"),
                VOCABULARY_FILE,
            )
        else:
            result.summary = "vocabulary valid; external cached stack skipped"
        return result
    # Both code guards apply even before the app supplies a vocabulary.
    registry_hits, registry_scanned, stack_codes, example_codes = check_app_registry_codes(
        ctx, result
    )
    code_hits, code_scanned, _ = check_code_literals(ctx, result, set(stack_codes) | set(example_codes))
    code_summary = "%s in %s and %s in %s" % (
        plural(registry_hits, "app registry-code hit"),
        plural(registry_scanned, "stack file"),
        plural(code_hits, "code-literal hit"),
        plural(code_scanned, "stack file"),
    )
    enforce = clean_targets(ctx, result)
    targets = set(ctx.generated_targets()) | enforce
    # stack/examples/ is a different product by design: its own vocabulary is the input check 18
    # uses, and the app's vocabulary must not be applied to it. The broad group below skips it,
    # and there is no example group here.
    target_files_by_id = {target: [] for target in sorted(targets)}
    by_top = {}
    for path in ctx.citation_files:
        by_top.setdefault(ctx.rel(path).split("/", 1)[0], []).append(path)
        target = ctx.target_of(path)
        if target in target_files_by_id:
            target_files_by_id[target].append(path)
    groups = [(target, paths, target in enforce) for target, paths in target_files_by_id.items()]
    # Every other published file under stack/: the blueprints, STACK.md, templates, repo-scripts
    # and any future top-level folder. stack/examples/ is a different product by design and
    # stack/scripts/ holds the checker and its own inputs, so neither is scanned here. The target
    # folders are already groups above, so this loop skips their top segments. The scope comes
    # from the full inventory so bookkeeping files receive the same checks.
    stack_root = os.path.abspath(str(ctx.stack_root))
    target_tops = set(targets)
    for top in sorted(by_top):
        if top in target_tops or top in (EXAMPLES_DIR, "scripts") or top in STACK_TOOLING_DIRS:
            continue
        # An --app-root layer is the app being checked, not stack text: when check 18 runs the
        # worked example, its own config/ and product/ are its vocabulary and answers, and the
        # template product files carry the example's sample ids, so neither is scanned against
        # the example's own words. The default run still scans templates/ with this app's words.
        if top in (CONFIG_DIR, PRODUCT_DIR):
            continue
        if ctx.app_is_example and top == TEMPLATES_DIR:
            continue
        paths = [
            path
            for path in by_top[top]
            if is_inside(os.path.abspath(str(path)), stack_root)
        ]
        if paths:
            groups.append((top, paths, True))
    group_enforced = {group: is_enforced for group, _, is_enforced in groups}
    target_hits = {group: 0 for group, _, _ in groups}
    target_files = {group: 0 for group, _, _ in groups}
    matchers.extend(hard_phrases)
    word_hits = {}
    weak_hits = {}
    weak_files = set()
    exempt_hits = 0
    used_exemptions = set()
    scanned = 0
    binary_files = 0
    replaced_files = 0
    for group, paths, is_enforced in groups:
        for path in paths:
            relative = ctx.rel(path)
            if relative.startswith(PRODUCT_BLUEPRINTS_DIR + "/"):
                continue
            file_hits = 0
            # The file name is published text too: every path segment is scanned with the same
            # phrase matcher, as written and with camelCase join and punctuation split.
            for term, found in path_phrase_hits(relative, hard_phrases):
                word_hits[term] = word_hits.get(term, 0) + 1
                file_hits += 1
                if is_enforced:
                    result.failures.append(
                        '%s: file name: "%s" (%s)' % (relative, found, term)
                    )
            for phrase, _ in path_phrase_hits(relative, weak_phrases):
                weak_hits[phrase] = weak_hits.get(phrase, 0) + 1
                weak_files.add(relative)
            try:
                data = path.read_bytes()
            except OSError:
                data = None
            if data is not None:
                if b"\x00" in data[:8192]:
                    # A NUL byte in the first 8 KiB is a binary file: its content is not text,
                    # but its file name above still was scanned.
                    binary_files += 1
                else:
                    # errors="replace" keeps an invalid-UTF-8 file in the scan instead of
                    # skipping it (C2-2); the U+FFFD count is reported, not failed.
                    try:
                        text = data.decode("utf-8")
                    except UnicodeDecodeError:
                        text = data.decode("utf-8", errors="replace")
                        replaced_files += 1
                    scanned += 1
                    modules = {}
                    if path in ctx.toml and any(value in module_names for _, value in
                                                 find_key(ctx.toml[path], "module") if isinstance(value, str)):
                        for key, _, value, lines, _ in _decl_toml_values(text):
                            if key == "module" and value in module_names:
                                modules[lines[0]] = value
                    for number, line in enumerate(text.splitlines(), 1):
                        kept = []
                        for term, found, start, end in vocabulary_hits(line, matchers):
                            row = product_word_exempt(
                                relative, term, start, end, line
                            )
                            if row is not None:
                                used_exemptions.add(row)
                                exempt_hits += 1
                                continue
                            kept.append((term, found))
                            word_hits[term] = word_hits.get(term, 0) + 1
                        if number in modules and not any(term == "module-name" for term, _ in kept):
                            kept.append(("module-name", modules[number]))
                            word_hits["module-name"] = word_hits.get("module-name", 0) + 1
                        for phrase, _, _, _ in vocabulary_hits(line, weak_phrases):
                            weak_hits[phrase] = weak_hits.get(phrase, 0) + 1
                            weak_files.add(relative)
                        file_hits += len(kept)
                        if kept and is_enforced:
                            for term, found in kept:
                                result.failures.append(
                                    '%s:%d: "%s" (%s) in: %s'
                                    % (
                                        relative,
                                        number,
                                        found,
                                        term,
                                        line.strip()[:120],
                                    )
                                )
            target_hits[group] += file_hits
            if file_hits:
                target_files[group] += 1
    result.notes.append(
        "vocabulary values: %s lists the app's distinctive values in their CamelCase spelling, "
        "[forms] adds the SCREAMING_SNAKE and snake_case spellings of the value words, and "
        "[phrases] adds the market, language and feature phrases as case-insensitive whole-word "
        "phrases (spaces, tabs and punctuation runs between words, camelCase joins, and a plural "
        "or possessive last word; hard fails, weak is only counted). A [words] type, table or "
        "method name keeps its CamelCase spelling because its snake or SCREAMING form is a stack "
        "identifier, and renaming that would break the stack. The documented generic allowlist "
        "(Queued, Running, Done, Failed, Cancelled, Payment, Purchase, Approved, Denied, Tap, "
        "Type, Scroll, Back, Home, Wait, Fail, General, Complaint, Reminder, Transcription, "
        "Marketing) stays unscanned because each is ordinary English"
        % VOCABULARY_FILE
    )
    result.notes.append(
        "binary files: %s left out of the content scan (a NUL byte in the first 8 KiB); every "
        "file name was still scanned" % plural(binary_files, "file")
    )
    if replaced_files:
        result.notes.append(
            "non-UTF-8 files: %s scanned with replacement characters, not skipped"
            % plural(replaced_files, "file")
        )
    hit_failures = len(result.failures) - config_problems - registry_hits - code_hits
    generated = set(targets)
    mode = "%d enforced, %d report" % (
        len(generated & enforce),
        len(generated - enforce),
    )
    mode += ", published stack text enforced, examples out of scope"
    if hit_failures and (registry_hits or code_hits):
        result.summary = "%s in %s, %s (%s)" % (
            plural(hit_failures, "enforced hit"),
            plural(len(enforce), "target"),
            code_summary,
            mode,
        )
    elif hit_failures:
        result.summary = "%s in %s (%s)" % (
            plural(hit_failures, "enforced hit"),
            plural(len(enforce), "target"),
            mode,
        )
    elif registry_hits or code_hits:
        result.summary = "%s (%s)" % (code_summary, mode)
    elif config_problems:
        result.summary = "%s in %s (%s)" % (
            plural(config_problems, "vocabulary problem"),
            VOCABULARY_FILE,
            mode,
        )
    elif sum(target_hits.values()):
        result.summary = "%s in %s (%s)" % (
            plural(sum(target_hits.values()), "product-word hit"),
            plural(scanned, "file"),
            mode,
        )
    else:
        result.summary = "no product words in %s (%s)" % (plural(scanned, "file"), mode)
    for group in sorted(target_hits):
        result.notes.append(
            "%s: %s in %s (%s)"
            % (
                group,
                plural(target_hits[group], "hit"),
                plural(target_files[group], "file"),
                "enforce" if group_enforced.get(group) else "report",
            )
        )
    top = sorted(word_hits.items(), key=lambda item: (-item[1], item[0]))[:10]
    if top:
        result.notes.append(
            "top words: " + ", ".join('"%s" %d' % (word, count) for word, count in top)
        )
        if len(word_hits) > len(top):
            result.notes.append("%d more word(s) with hits" % (len(word_hits) - len(top)))
    if exempt_hits:
        result.notes.append(
            "%s allowed by the explicit per-line exemption list"
            % plural(exempt_hits, "hit")
        )
    for index, (path, word, fragment, reason) in enumerate(PRODUCT_WORD_EXEMPTIONS):
        if index not in used_exemptions:
            result.notes.append(
                'unused exemption: %s: "%s" (fragment %r): %s'
                % (path, word, fragment, reason)
            )
    if weak_hits:
        weak_top = sorted(weak_hits.items(), key=lambda item: (-item[1], item[0]))[:10]
        result.notes.append(
            "weak phrases: %s in %s, counted and never failed (top: %s%s)"
            % (
                plural(sum(weak_hits.values()), "hit"),
                plural(len(weak_files), "file"),
                ", ".join('"%s" %d' % (word, count) for word, count in weak_top),
                " ..." if len(weak_hits) > len(weak_top) else "",
            )
        )
    return result


# ---------------------------------------------------------------------------
# Check 12: the module manifest
# ---------------------------------------------------------------------------


def active_registry_id(ctx, target):
    """True when target is a registry id whose row is active."""
    if ctx.registry is None or target not in ctx.registry:
        return False
    return row_field(ctx.registry.get(target), "status") == "active"


# Product roles mirror the CLI's shared architecture policy. Build metadata,
# tests, generated outputs and shared owners never count as feature layers.
LAYERED_TARGETS = frozenset((
    "rust-backend", "rust-sdk", "rust-runtime", "wasm-runtime",
    "cpp-backend", "cpp-runtime", "c-backend", "c-runtime", "goose-backend", "goose-runtime",
))
API_TARGETS = frozenset(("kotlin-sdk", "swift-sdk", "typescript-sdk", "cpp-sdk", "c-sdk", "goose-sdk"))
CLIENT_TARGETS = frozenset(("kotlin-app", "swift-app", "macos-app", "watchos-app", "wear-app"))
FIXED_TARGETS = frozenset((ARBITER, "c-lib", "browser-extension"))
GRAPHICS_OWNERS = {
    "graphics": {"domain", "application"},
    "android": {"presentation"},
    "vulkan": {"infrastructure"},
    "webgpu": {"infrastructure", "presentation"},
    "metal": {"infrastructure"},
}


def check_module_layers(target, layers, label, result, owner=None):
    """Enforce roles even when a target also has unrelated folder metadata."""
    values = [v for v in layers if isinstance(v, str)]
    names = set(values)
    if len(values) != len(names):
        result.failures.append("%s: duplicate layer in %r" % (label, layers))
    if target in FIXED_TARGETS:
        result.failures.append(
            "%s: %s has fixed owners; use [[targets.exemptions]] with a reason" % (label, target)
        )
        return
    if target in LAYERED_TARGETS or target in API_TARGETS:
        public, rule = ("api", "S-68") if target in API_TARGETS else ("presentation", "S-65")
        if not names:
            result.failures.append(
                "%s: %s module must declare a non-empty layers list (%s)" % (label, target, rule)
            )
        elif "domain" not in names:
            result.failures.append(
                "%s: %s layers %r must include 'domain' (%s)" % (label, target, layers, rule)
            )
        if public in names and "application" not in names:
            result.failures.append(
                "%s: layers %r includes %r without 'application' (%s)" % (label, layers, public, rule)
            )
        allowed = {"domain", "application", "infrastructure", public}
        if names <= allowed:
            return
    elif target in ("python-worker", "graphics"):
        allowed = ({"api", "application", "infrastructure"} if target == "python-worker"
                   else GRAPHICS_OWNERS.get(owner, set()))
        if names and names <= allowed:
            return
    elif target in CLIENT_TARGETS:
        allowed = {"presentation"}
    elif target == "desktop":
        allowed = {"commands"}
    elif target == "react-web":
        allowed = {"features", "entities", "app"}
    else:
        return
    if len(names) != 1 or not names <= allowed:
        result.failures.append(
            "%s: invalid product layers %r for %s; allowed roles: %s"
            % (label, layers, target, ", ".join(sorted(allowed)))
        )


def folder_structure_layers(ctx, target):
    """The layer folders under a target's folder-structures/, or None when it has none."""
    root = ctx.path(target + "/folder-structures")
    if not root.is_dir():
        return None
    if target == "graphics":
        # One file per crate instead of per-layer folders.
        return set.union(*GRAPHICS_OWNERS.values())
    return {
        entry.name
        for entry in root.iterdir()
        if entry.is_dir() and not entry.is_symlink()
    }


def prose_product_paths(ctx, result):
    """(checked, notes): every product/... path written in a generated stack file exists.

    A dangling path in a generated file of an active target is a failure; a path in
    stack/STACK.md or another non-target file is a note, because the docs are tracked by their
    own owner. A target the app does not list owes no data and no companion, so its files are
    not read at all. A value carrying <...>, {...} or * is a template or a token and is
    skipped. Returns the number of literal paths checked and adds a note for every dangling
    non-target reference."""
    checked = 0
    notes = []
    stack_root = os.path.abspath(str(ctx.stack_root)) + os.sep
    active = active_targets(ctx)
    for path in ctx.citation_files:
        relative = ctx.rel(path)
        if not os.path.abspath(str(path)).startswith(stack_root):
            continue
        if relative.startswith("_blueprints/"):
            continue
        top = relative.split("/", 1)[0]
        if top in ctx.targets and active is not None and top not in active:
            continue
        text = read_text(path)
        if text is None:
            continue
        for match in PROSE_PRODUCT_PATH.finditer(text):
            value = match.group(0).rstrip(".,;:)]}\"'`")
            if not value or any(char in value for char in PROSE_PATH_SKIP):
                continue
            checked += 1
            target_path = ctx.path(value)
            if not realpath_inside(target_path, ctx.app_root_str):
                result.failures.append(
                    '%s: prose product path "%s" leaves the app root' % (relative, value)
                )
                continue
            if ctx.classify(target_path, FILE) == OK or ctx.classify(target_path, DIR) == OK:
                continue
            if top in ctx.targets:
                result.failures.append(
                    '%s: prose product path "%s" does not exist' % (relative, value)
                )
            else:
                notes.append(
                    '%s: prose product path "%s" does not exist (not a generated target file)'
                    % (relative, value)
                )
    return checked, notes


def feature_scope_rows(data, result):
    """Validate each feature once per check, even when its file has several [data] references."""
    features = data.get("features")
    if not isinstance(features, list) or not features:
        result.failures.append("%s: no [[features]] id rows" % FEATURE_SCOPE_FILE)
        return []
    valid = []
    seen = set()
    for index, row in enumerate(features, 1):
        feature_id = row_field(row, "id")
        if not isinstance(feature_id, str) or not feature_id.strip():
            result.failures.append(
                "%s: [[features]] row %d: id is not a non-empty string" % (FEATURE_SCOPE_FILE, index)
            )
        elif feature_id in seen:
            result.failures.append(
                "%s: [[features]] row %d: duplicate feature id %r" % (FEATURE_SCOPE_FILE, index, feature_id)
            )
        else:
            seen.add(feature_id)
            valid.append(row)
    return valid


def manifest_feature_scope(ctx, result):
    """Return the known ids, features needing phase-1 coverage and deferred features."""
    data = ctx.toml.get(ctx.path(FEATURE_SCOPE_FILE))
    if not isinstance(data, dict):
        result.failures.append("%s: missing or does not parse" % FEATURE_SCOPE_FILE)
        return set(), None, set()
    ids = set()
    current = set()
    deferred = set()
    owners_by_target = {}
    active = product_active_targets(ctx) or set()
    for module in manifest_rows(ctx):
        target, name = module.get("target"), module.get("name")
        if isinstance(target, str) and target in active and isinstance(name, str):
            key = "backend" if target == "rust-backend" else target.replace("-", "_")
            owners_by_target.setdefault(key, {})[name] = module
    for row in feature_scope_rows(data, result):
        ids.add(row["id"])
        if "phase" in row and (type(row["phase"]) is not int or row["phase"] not in (1, 2)):
            result.failures.append("%s: %s invalid phase %r" % (FEATURE_SCOPE_FILE, row["id"], row["phase"]))
        owners = row.get("owners", {})
        if not isinstance(owners, dict):
            result.failures.append("%s: %s owners must be a table" % (FEATURE_SCOPE_FILE, row["id"]))
        else:
            for key, modules in owners_by_target.items():
                implementing = {name for name, module in modules.items()
                                if row["id"] in (str_list(module.get("features")) or [])}
                if key not in owners:
                    if implementing:
                        result.failures.append("%s: %s requires owners.%s" % (FEATURE_SCOPE_FILE, row["id"], key))
                    continue
                owner = owners[key]
                if owner == "none" and not implementing:
                    continue
                if not isinstance(owner, str) or owner not in modules:
                    result.failures.append(
                        "%s: %s owners.%s names unknown module %r" % (FEATURE_SCOPE_FILE, row["id"], key, owner)
                    )
                elif owner not in implementing:
                    result.failures.append(
                        "%s: owners.%s module %r does not implement %s" % (FEATURE_SCOPE_FILE, key, owner, row["id"])
                    )
                elif row.get("phase") == 1 and modules[owner].get("phase") == 2:
                    result.failures.append("%s: phase-1 feature %s names phase-2 module %r in owners.%s"
                                           % (FEATURE_SCOPE_FILE, row["id"], owner, key))
        if row.get("phase") == 1:
            current.add(row["id"])
        elif row.get("phase") == 2:
            deferred.add(row["id"])
    phases = data.get("phases")
    if not isinstance(phases, dict):
        phases = {}

    def phase_ids(key, default=None):
        values = str_list(phases.get(key, default))
        if values is None:
            result.failures.append("%s: [phases] %s is not a list of feature ids" % (FEATURE_SCOPE_FILE, key))
        else:
            for feature in sorted(set(values) - ids):
                result.failures.append(
                    "%s: [phases] %s names unknown feature id %r" % (FEATURE_SCOPE_FILE, key, feature)
                )
        return values

    phase_1 = phase_ids("phase_1")
    phase_2 = phase_ids("phase_2", [])
    split = phase_ids("split", [])
    if phase_1 is not None:
        for feature in sorted(current.difference(phase_1)):
            result.failures.append(
                "%s: phase-1 feature %s is missing from [phases] phase_1" % (FEATURE_SCOPE_FILE, feature)
            )
        current.update(phase_1)
        # A split feature can have a part in each phase. Its current part still needs
        # an entry in phase_1, even when the optional phase_2 list is absent.
        deferred.update(ids.difference(current))
    deferred.update(set(phase_2 or ()).difference(split or ()))
    return ids, sorted(current), deferred


def check_manifest(ctx):
    result = Result("manifest")
    data = ctx.toml.get(ctx.path(MANIFEST_FILE))
    if not isinstance(data, dict):
        result.failures.append("%s: missing or does not parse" % MANIFEST_FILE)
        result.summary = "%s: missing or does not parse" % MANIFEST_FILE
        return result

    targets_table = data.get("targets")
    active = str_list(targets_table.get("active")) if isinstance(targets_table, dict) else None
    if active is None:
        result.failures.append("%s: [targets] active is not a list of registry ids" % MANIFEST_FILE)
        active = []
    active_set = set(active)
    for target in active:
        if not active_registry_id(ctx, target):
            result.failures.append(
                "%s: [targets] active names %r, not an active registry id" % (MANIFEST_FILE, target)
            )

    # A target with no per-module split carries one [[targets.exemptions]] row with its reason
    # (browser-extension: no layer-folder module split; _cross_target, c-lib, python-worker,
    # react-web and graphics own no feature module). The exemption is the only alternative to a
    # [[modules]] row for an active target.
    exemptions = {}
    exemption_rows = targets_table.get("exemptions") if isinstance(targets_table, dict) else None
    if exemption_rows is not None and not isinstance(exemption_rows, list):
        result.failures.append("%s: [targets] exemptions is not a list of tables" % MANIFEST_FILE)
        exemption_rows = []
    for index, row in enumerate(exemption_rows or [], 1):
        label = "[[targets.exemptions]] row %d" % index
        if not isinstance(row, dict):
            result.failures.append("%s: is not a table" % label)
            continue
        target = row.get("target")
        reason = row.get("reason")
        if not isinstance(target, str) or not target:
            result.failures.append("%s: target is not a registry id" % label)
            continue
        if target in exemptions:
            result.failures.append("%s: target %r is exempt twice" % (label, target))
        if not active_registry_id(ctx, target):
            result.failures.append("%s: target %r is not an active registry id" % (label, target))
        if not isinstance(reason, str) or not reason.strip():
            result.failures.append("%s: target %r has no reason" % (label, target))
        exemptions[target] = reason

    rows = data.get("modules")
    if not isinstance(rows, list) or not rows:
        result.failures.append("%s: no [[modules]] rows" % MANIFEST_FILE)
        result.summary = plural(len(result.failures), "manifest problem")
        return result

    feature_ids, phase_1, deferred = manifest_feature_scope(ctx, result)
    layer_cache = {}
    seen = {}
    covered = set()
    target_rows = {}
    phase_2_rows = []
    role_rows = {role: [] for role in MANIFEST_ROLES}

    for index, row in enumerate(rows, 1):
        label = "[[modules]] row %d" % index
        if not isinstance(row, dict):
            result.failures.append("%s: is not a table" % label)
            continue
        name = row.get("name")
        target = row.get("target")
        phase = row.get("phase")
        if isinstance(name, str) and name.strip():
            label += ' ("%s")' % name
        else:
            result.failures.append("%s: name is not a non-empty string" % label)
            name = None
        if not isinstance(target, str) or not target:
            result.failures.append("%s: target is not a registry id" % label)
            target = None
        elif not active_registry_id(ctx, target):
            result.failures.append(
                "%s: target %r is not an active registry id" % (label, target)
            )
        elif target not in active_set:
            result.failures.append(
                "%s: target %r is not in [targets] active" % (label, target)
            )
        if type(phase) is not int or phase not in (1, 2):
            result.failures.append("%s: phase %r is not 1 or 2" % (label, phase))
            phase = None

        features = row.get("features")
        if not isinstance(features, list) or not features:
            result.failures.append("%s: features is not a non-empty list of feature ids" % label)
            features = []
        for value in features:
            if not isinstance(value, str):
                result.failures.append("%s: feature id %r is not a string" % (label, value))
            elif feature_ids and value not in feature_ids:
                result.failures.append(
                    "%s: feature id %r is not in %s" % (label, value, FEATURE_SCOPE_FILE)
                )
            elif phase == 1 and value in deferred:
                result.failures.append(
                    "%s: %s: phase-1 module references phase-2 feature %r in %s"
                    % (MANIFEST_FILE, label, value, FEATURE_SCOPE_FILE)
                )
            elif phase == 1:
                # A phase-2 row is recorded only; it never covers a phase-1 feature.
                covered.add(value)

        layers = row.get("layers")
        if not isinstance(layers, list):
            result.failures.append("%s: layers is not a list of layer names" % label)
            layers = []
        known_layers = None
        if target is not None:
            if target not in layer_cache:
                layer_cache[target] = folder_structure_layers(ctx, target)
            known_layers = layer_cache[target]
            if known_layers is None:
                result.failures.append(
                    "%s: target %r has no %s/folder-structures/" % (label, target, target)
                )
        for value in layers:
            if not isinstance(value, str):
                result.failures.append("%s: layer %r is not a string" % (label, value))
            elif known_layers is not None and value not in known_layers:
                result.failures.append(
                    "%s: layer %r is not under %s/folder-structures/"
                    % (label, value, target)
                )
        if target == "rust-sdk" or "exports" in row:
            exports = row.get("exports")
            if not isinstance(exports, bool):
                result.failures.append("%s: exports must be a boolean" % label)
            elif target == "rust-sdk" and exports != ("presentation" in layers):
                result.failures.append(
                    "%s: rust-sdk exports=%r must match presence of 'presentation' in layers %r (S-65)"
                    % (label, exports, layers)
                )

        if target is not None:
            check_module_layers(target, layers, label, result, name)

        roles = row.get("roles", [])
        if not isinstance(roles, list):
            result.failures.append("%s: roles is not a list of role names" % label)
            roles = []
        for value in roles:
            if not isinstance(value, str) or value not in MANIFEST_ROLES:
                result.failures.append(
                    "%s: role %r is not one of %s" % (label, value, ", ".join(sorted(MANIFEST_ROLES)))
                )
            elif target != MANIFEST_ROLES[value][0] or phase != 1:
                result.failures.append(
                    "%s: role %r belongs on a phase-1 %s row" % (label, value, MANIFEST_ROLES[value][0])
                )
            else:
                role_rows[value].append(name)

        if name is not None and target is not None:
            key = (name, target)
            if key in seen:
                result.failures.append(
                    "%s: duplicate (name, target) pair %r, already row %d"
                    % (label, key, seen[key])
                )
            else:
                seen[key] = index
        if target is not None:
            target_rows[target] = target_rows.get(target, 0) + 1
        if phase == 2:
            phase_2_rows.append("%s/%s" % (name or "?", target or "?"))

    # Product-layer completeness: [targets] active is the product's own list, and it is
    # authoritative. A registry row with status = "active" means the stack can generate that
    # target, not that every app must use it: a registry target the product does not name is
    # skipped and owes no data, module, exemption or companion. The arbiter is the one target
    # every app names. Every target the product does name has a [[modules]] row or an explicit
    # exemption with a reason.
    if ARBITER not in active_set:
        result.failures.append(
            "%s: [targets] active must name %r (the arbiter every app uses)"
            % (MANIFEST_FILE, ARBITER)
        )
    for target in sorted(active_set):
        rows_for_target = target_rows.get(target, 0)
        if rows_for_target == 0 and target not in exemptions:
            result.failures.append(
                "%s: active target %r has no [[modules]] row and no [[targets.exemptions]] "
                "row with a reason" % (MANIFEST_FILE, target)
            )
        elif rows_for_target and target in exemptions:
            result.failures.append(
                "%s: target %r is exempt from the module manifest but has %s"
                % (MANIFEST_FILE, target, plural(rows_for_target, "[[modules]] row"))
            )
    for target, reason in sorted(exemptions.items()):
        if target_rows.get(target, 0):
            continue
        result.notes.append("exempt from [[modules]]: %s (%s)" % (target, reason))

    if phase_1 is not None:
        for feature in phase_1:
            if feature not in covered:
                result.failures.append(
                    "%s: phase-1 feature %s has no module" % (MANIFEST_FILE, feature)
                )

    for role, holders in sorted(role_rows.items()):
        # A role lives on one target (MANIFEST_ROLES); a product that does not activate that
        # target owes no row for it. A role may also require the target whose contract it serves
        # (worker-contract -> python-worker). This app activates all nine, so every role stays
        # required.
        if MANIFEST_ROLES[role][0] not in active_set:
            continue
        required_target = MANIFEST_ROLE_REQUIRES.get(role)
        if required_target is not None and required_target not in active_set:
            continue
        if len(holders) != 1:
            result.failures.append(
                "%s: role %r (token %s) must be held by exactly one row, found %d"
                % (MANIFEST_FILE, role, MANIFEST_ROLES[role][1], len(holders))
            )
        else:
            result.notes.append("%s = %s" % (MANIFEST_ROLES[role][1], holders[0]))

    # Gap 7: a prose reference to a product file is checked the way a [data] path is (check 14
    # covers the declared ones). Once every generated target reference resolves, a dangling one
    # fails; a docs-only reference stays a note.
    checked_paths, path_notes = prose_product_paths(ctx, result)
    result.notes.extend(path_notes)

    # S-69: optional polyrepo contract pin manifest (.hachi/contracts.toml) validation.
    contracts_pin_path = ctx.app_root / "contracts.toml"
    if contracts_pin_path.is_file():
        _validate_contracts_pin(contracts_pin_path, result)

    if result.failures:
        result.summary = "%s in the module manifest" % plural(len(result.failures), "problem")
    else:
        result.summary = (
            "%d rows over %d target(s), %d phase-2 row(s), %d target(s) in [targets] active with "
            "a module row or an exemption, %d prose product path(s) checked: every listed target "
            "is an active registry id, every feature id known, every layer present, every "
            "phase-1 feature covered, (name, target) unique"
            % (
                len(rows),
                len(target_rows),
                len(phase_2_rows),
                len(active_set),
                checked_paths,
            )
        )
    for target in sorted(target_rows):
        result.notes.append("%s: %s" % (target, plural(target_rows[target], "row")))
    if phase_2_rows:
        result.notes.append("phase-2 rows: " + ", ".join(phase_2_rows))
    return result


_EXACT_SEMVER_RE = re.compile(r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")
_HEX40_RE = re.compile(r"^[0-9a-f]{40}$")
_SHA256_RE = re.compile(r"^sha256:[0-9a-f]{64}$")


def _valid_https_bundle_url(url):
    if not isinstance(url, str) or not url.startswith("https://"):
        return False
    if url.startswith("-") or "@" in url or "?" in url or "#" in url or any(c.isspace() for c in url):
        return False
    rest = url[len("https://") :]
    host = rest.split("/", 1)[0]
    return bool(host) and "/" in rest


def _validate_contracts_pin(pin_path, result):
    """Validate optional .hachi/contracts.toml (S-69) and parity with contracts.lock.json."""
    try:
        data = tomllib.loads(pin_path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        result.failures.append("contracts.toml: failed to parse TOML: %s" % exc)
        return
    if data.get("schema_version") != 1:
        result.failures.append("contracts.toml: schema_version must be 1 (S-69)")
    mode = data.get("mode", "workspace")
    if mode not in ("workspace", "artifact"):
        result.failures.append("contracts.toml: mode %r must be 'workspace' or 'artifact' (S-69)" % mode)
        return
    if mode == "workspace":
        result.notes.append("contracts.toml: mode = workspace")
        return

    contract = data.get("contract")
    if not isinstance(contract, dict):
        result.failures.append("contracts.toml: mode = 'artifact' requires [contract] table (S-69)")
        return
    version = contract.get("version")
    if not isinstance(version, str) or not _EXACT_SEMVER_RE.match(version):
        result.failures.append("contracts.toml: [contract].version %r must be exact SemVer MAJOR.MINOR.PATCH (no ranges/latest; S-69)" % version)
    commit = contract.get("git_commit")
    if not isinstance(commit, str) or not _HEX40_RE.match(commit):
        result.failures.append("contracts.toml: [contract].git_commit must be a 40-char lowercase hex SHA (S-69)")
    for key in ("bundle_sha256", "manifest_sha256"):
        val = contract.get(key)
        if not isinstance(val, str) or not _SHA256_RE.match(val):
            result.failures.append("contracts.toml: [contract].%s must match sha256:<64 hex> (S-69)" % key)
    if not _valid_https_bundle_url(contract.get("bundle_url")):
        result.failures.append("contracts.toml: [contract].bundle_url must be a clean HTTPS URL without credentials, query or fragment (S-69)")

    upstream = data.get("upstream_artifacts", [])
    if not isinstance(upstream, list):
        result.failures.append("contracts.toml: [[upstream_artifacts]] must be a list of tables (S-69)")
        upstream = []
    for idx, item in enumerate(upstream):
        if not isinstance(item, dict):
            result.failures.append("contracts.toml: upstream_artifacts[%d] must be a table (S-69)" % idx)
            continue
        u_ver = item.get("version")
        if not isinstance(u_ver, str) or not _EXACT_SEMVER_RE.match(u_ver):
            result.failures.append("contracts.toml: upstream_artifacts[%d].version %r must be exact SemVer (S-69)" % (idx, u_ver))
        u_commit = item.get("git_commit")
        if not isinstance(u_commit, str) or not _HEX40_RE.match(u_commit):
            result.failures.append("contracts.toml: upstream_artifacts[%d].git_commit must be 40-char lowercase hex SHA (S-69)" % idx)
        for key in ("bundle_sha256", "manifest_sha256"):
            val = item.get(key)
            if not isinstance(val, str) or not _SHA256_RE.match(val):
                result.failures.append("contracts.toml: upstream_artifacts[%d].%s must match sha256:<64 hex> (S-69)" % (idx, key))
        if not _valid_https_bundle_url(item.get("bundle_url")):
            result.failures.append("contracts.toml: upstream_artifacts[%d].bundle_url must be a clean HTTPS URL (S-69)" % idx)
        if "contract_bundle_sha256" in item:
            t_sha = item.get("contract_bundle_sha256")
            if not isinstance(t_sha, str) or not _SHA256_RE.match(t_sha):
                result.failures.append("contracts.toml: upstream_artifacts[%d].contract_bundle_sha256 must match sha256:<64 hex> (S-69)" % idx)
            elif isinstance(contract.get("bundle_sha256"), str) and t_sha != contract.get("bundle_sha256"):
                result.failures.append("contracts.toml: upstream_artifacts[%d].contract_bundle_sha256 disagrees with [contract].bundle_sha256 (diamond digest skew; S-69)" % idx)

    # Check parity with neutral contracts.lock.json when present at repo root.
    lock_path = pin_path.parent.parent / "contracts.lock.json"
    if lock_path.is_file():
        try:
            lock = json.loads(lock_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            result.failures.append("contracts.lock.json: invalid JSON: %s" % exc)
            return
        lock_contract = lock.get("contract", {}) if isinstance(lock, dict) else {}
        for key in ("id", "version", "git_commit", "bundle_url", "bundle_sha256", "manifest_sha256"):
            if key in contract and lock_contract.get(key) != contract.get(key):
                result.failures.append(
                    "contracts.lock.json: contract.%s disagrees with .hachi/contracts.toml (S-69)" % key
                )
    result.notes.append("contracts.toml: mode = artifact (%s@%s)" % (contract.get("id", "?"), version))


# ---------------------------------------------------------------------------
# Check 13: the two ledgers
# ---------------------------------------------------------------------------


def ledger_rows(ctx, relative, result=None):
    """One ledger's table rows (id -> [(line number, line)]), or None when it is unreadable."""
    path = ctx.path(relative)
    product = relative.startswith(PRODUCT_DIR + "/")
    if product:
        if path not in ctx.app_files:
            return None
    elif not contained_file(path, ctx.stack_root):
        return None
    text = read_text(path)
    if text is None:
        return None
    found = {}
    # A new app can start with just the template's header and separator.
    # Check the body before filtering on id so malformed rows cannot disappear.
    previous = []
    in_table = has_table = False
    for number, line in enumerate(markdown_lines(text), 1):
        cells = split_row(line)
        if len(cells) < 2 and not (in_table and re.search(r"(?<!\\)\|", line)):
            in_table = False
        elif len(cells) >= 2 and len(previous) == len(cells) and all(SEPARATOR_CELL.fullmatch(c) for c in cells):
            in_table = has_table = True
        elif (in_table or not product or number == 1) and LEDGER_CITE.fullmatch(cells[0]):
            # Stack history groups rows with blank lines. Product status lookup
            # also accepts an opening block of bare rows, but the ledger check
            # still requires a header and separator.
            in_table = True
            found.setdefault(cells[0], []).append((number, line))
        elif in_table and product and result is not None:
            result.failures.append(
                "%s:%d: invalid decision id %r (expected P-n or a moved L-n)"
                % (relative, number, cells[0])
            )
        previous = cells
    if product and result is not None and not has_table:
        result.failures.append("%s: missing Markdown decision table" % relative)
    return found


def check_ledger(ctx):
    result = Result("ledger")
    ledgers = [(relative, ledger_rows(ctx, relative, result)) for relative in DECISIONS_FILES]
    for relative, rows in ledgers:
        if rows is None:
            result.failures.append("%s: missing or not readable as UTF-8 text" % relative)
    stack_relative, stack = ledgers[0]
    product_relative, product = ledgers[1] if len(ledgers) > 1 else ("", None)
    stack = stack or {}
    product = product or {}
    stack_ids, product_ids = set(stack), set(product)
    known_ids = stack_ids | product_ids

    for relative, rows in ((stack_relative, stack), (product_relative, product)):
        for rid, entries in sorted(rows.items()):
            if len(entries) > 1:
                result.failures.append(
                    "%s: %s is a row %d times (lines %s)"
                    % (relative, rid, len(entries), ", ".join(str(number) for number, _ in entries))
                )

    for rid in sorted(stack_ids & product_ids):
        result.failures.append(
            "%s is a row in both ledgers (%s and %s)" % (rid, stack_relative, product_relative)
        )
    for rid in sorted(rid for rid in stack_ids if rid.startswith("P-")):
        result.failures.append("%s: product id %s is in the stack ledger" % (stack_relative, rid))
    for rid in sorted(rid for rid in product_ids if rid.startswith("S-")):
        result.failures.append("%s: stack id %s is in the product ledger" % (product_relative, rid))

    filled = 0
    for rid, entries in sorted(product.items()):
        if not rid.startswith("P-"):
            continue
        for _, line in entries:
            targets = FILLS_CITE.findall(line)
            filled += len(targets)
            for target in targets:
                if target not in stack_ids:
                    result.failures.append(
                        "%s: %s says fills %s, but %s is not a stack row in %s"
                        % (product_relative, rid, target, target, stack_relative)
                    )

    # Only the selected application's product files may cite either ledger.
    product_unknown = {}
    for path in ctx.citation_files:
        if path not in ctx.app_files:
            continue
        relative = ctx.rel(path)
        if not relative.startswith(PRODUCT_DIR + "/") or relative.startswith(PRODUCT_BLUEPRINTS_DIR + "/"):
            continue
        text = read_text(path)
        if text is None:
            continue
        for rid in LEDGER_CITE.findall(text):
            if rid not in known_ids:
                product_unknown[rid] = product_unknown.get(rid, 0) + 1
    for rid, count in sorted(product_unknown.items()):
        result.failures.append(
            "%s/: %d citation(s) name %s, which is a row of neither ledger"
            % (PRODUCT_DIR, count, rid)
        )

    # Reusable templates, including templates/product/, belong to the stack.
    per_target = {}
    other = [0, 0, 0]
    top_product = {}
    unknown = {}
    target_set = set(ctx.targets)
    for path in ctx.citation_files:
        if ctx.layer_root(path) != ctx.stack_root_str:
            continue
        if in_example_app_layer(path, ctx.stack_root_str):
            continue
        relative = ctx.rel(path)
        if relative.startswith(PRODUCT_DIR + "/"):
            continue
        if relative.startswith(CONFIG_DIR + "/"):
            continue
        top = relative.split("/", 1)[0]
        if top in STACK_TOOLING_DIRS:
            continue
        text = read_text(path)
        if text is None:
            continue
        bad = [rid for rid in LEDGER_CITE.findall(text) if rid not in stack_ids]
        if not bad:
            continue
        entry = per_target.setdefault(top, [0, 0, 0]) if top in target_set else other
        for rid in bad:
            if rid in product_ids:
                entry[0] += 1
                top_product[rid] = top_product.get(rid, 0) + 1
            else:
                entry[1] += 1
                unknown[rid] = unknown.get(rid, 0) + 1
        entry[2] += 1

    product_citations = sum(entry[0] for entry in per_target.values()) + other[0]
    unknown_citations = sum(entry[1] for entry in per_target.values()) + other[1]
    product_l_rows = [rid for rid in product if rid.startswith("L-")]
    product_p_rows = [rid for rid in product if rid.startswith("P-")]
    if product_citations:
        result.failures.append(
            "%d citation(s) under the stack name a product-ledger row (a stack file cites only "
            "stack rows): %s"
            % (product_citations, ", ".join("%s %d" % item for item in sorted(top_product.items())))
        )
    if unknown_citations:
        result.failures.append(
            "%d citation(s) under the stack name a row of neither ledger: %s"
            % (unknown_citations, ", ".join("%s %d" % item for item in sorted(unknown.items())))
        )
    report = ("stack files may cite only stack rows" if product_citations or unknown_citations
              else "every citation under the stack names a stack row")
    if result.failures:
        result.summary = "%s; %s" % (plural(len(result.failures), "ledger problem"), report)
    else:
        result.summary = (
            "%d stack rows, %d product rows (%d moved L-ids, %d P-ids); each L-id in one ledger, "
            "ids unique, fills valid; %s"
            % (len(stack), len(product), len(product_l_rows), len(product_p_rows), report)
        )

    result.notes.append(
        "%s: %d rows; %s: %d rows (%d moved L-ids, %d P-ids)"
        % (
            stack_relative,
            len(stack),
            product_relative,
            len(product),
            len(product_l_rows),
            len(product_p_rows),
        )
    )
    for target in ctx.targets:
        hits, missing, files = per_target.get(target, [0, 0, 0])
        result.notes.append(
            "%s: %d product-row citation(s), %d unknown id(s), %d file(s)"
            % (target, hits, missing, files)
        )
    if other[2]:
        result.notes.append(
            "other stack files (_blueprints, scripts): %d product-row citation(s), %d unknown "
            "id(s), %d file(s)" % (other[0], other[1], other[2])
        )
    if filled:
        result.notes.append("%d P-row(s) name the stack row they fill" % filled)
    top = sorted(top_product.items(), key=lambda item: (-item[1], item[0]))[:10]
    if top:
        result.notes.append("top cited product rows: " + ", ".join("%s %d" % item for item in top))
    if unknown:
        top_unknown = sorted(unknown.items(), key=lambda item: (-item[1], item[0]))[:10]
        result.notes.append(
            "unknown ids (not a row of either ledger): "
            + ", ".join("%s %d" % item for item in top_unknown)
        )
    return result


# ---------------------------------------------------------------------------
# Check 14: every [data] reference in a target rule resolves under product/, with its required keys
# ---------------------------------------------------------------------------


UPPER_SNAKE_CASE = re.compile(r"[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)*")
C_ABI_CONTRACT_FILE = ARBITER + "/design-rules/contracts/c-abi-contract.toml"
WIRE_CONTRACT_FILE = ARBITER + "/design-rules/contracts/wire-contract.toml"


def check_product_registry(ctx, rule, parsed, path, result):
    """Check the product's codes against the registry, C ABI and wire rules."""
    overlap = set(app_registry_codes(rule)) & set(app_registry_codes(parsed))
    if overlap:
        result.failures.append(
            "%s: repeats code(s) %s that the stack rule already defines (one home; X-3)"
            % (path, ", ".join(sorted(overlap)))
        )

    # An app with no domain codes may leave all the template rows commented out.
    rows = parsed.get("registry", []) if isinstance(parsed, dict) else None
    if not isinstance(rows, list):
        result.failures.append("%s: expected [[registry]] rows" % path)
        return
    c_statuses = dig(ctx.toml.get(ctx.path(C_ABI_CONTRACT_FILE)), "status_table.codes")
    mapping = dig(ctx.toml.get(ctx.path(WIRE_CONTRACT_FILE)), "status_mapping")
    fixture = unknown_code_fixture(ctx)
    seen = set()
    for index, row in enumerate(rows, 1):
        where = "%s: [[registry]] row %d" % (path, index)
        if not isinstance(row, dict):
            result.failures.append("%s is not a table" % where)
            continue
        invalid = []
        code = row.get("code")
        if (not isinstance(code, str) or not UPPER_SNAKE_CASE.fullmatch(code)
                or code.startswith("MODEL_") or code == fixture):
            invalid.append("code")
        elif code in seen:
            result.failures.append("%s: duplicate code %s" % (where, code))
        else:
            seen.add(code)
        c_status = row.get("c_status")
        if c_status != "None" and (not isinstance(c_status, str) or c_status == "OK"
                                   or row_field(c_statuses, c_status) is None):
            invalid.append("c_status")
        if not isinstance(row.get("meaning"), str) or not row["meaning"].strip():
            invalid.append("meaning")
        origin = row.get("origin")
        if origin not in ("server", "both", "device", "plan"):
            invalid.append("origin")
        status = row.get("http_status")
        # Device-only and plan codes never travel in an HTTP error response.
        if origin in ("device", "plan"):
            valid_status = status == "None"
        else:
            valid_status = type(status) is int and isinstance(row_field(mapping, str(status)), dict)
        if not valid_status:
            invalid.append("http_status")
        if not isinstance(row.get("retired"), bool):
            invalid.append("retired")
        if type(row.get("since")) is not int or not 1 <= row["since"] <= 0xFFFFFFFF:
            invalid.append("since")
        if invalid:
            result.failures.append("%s has missing or invalid fields %s" % (where, ", ".join(invalid)))


def check_contract_inventories(ctx, active, feature_ids, result):
    """Check the kernel roster, client routes, Kotlin feature modules and SDK surfaces."""
    def contract(file, key):
        return dig(ctx.toml.get(ctx.path("product/contracts/" + file + ".toml")), key)

    def roster(file, key, expected):
        values = str_list(contract(file, key))
        if values is None or sorted(values) != sorted(expected):
            result.failures.append(
                "product/contracts/%s.toml: %s must match contract-inventory.toml "
                "holds.kernel_ids (expected %s, found %s)" % (file, key, expected, values)
            )

    ids = str_list(contract("contract-inventory", "holds.kernel_ids"))
    if ids is None:
        result.failures.append(
            "product/contracts/contract-inventory.toml: holds.kernel_ids must be a list of names"
        )
    else:
        files = [split_camel_case(name, "_").lower() + ".rs" for name in ids]
        roster("vocabularies", "vocabulary.value_objects.files", files)
        if "kotlin-sdk" in active:
            roster("kotlin-sdk-kernel", "kernel.identifiers", ids)
            values = contract("kotlin-sdk-kernel", "kernel.value_names")
            names = set(re.findall(r"\w+", values)) if isinstance(values, str) else set()
            missing = sorted(set(ids) - names)
            if missing:
                result.failures.append(
                    "product/contracts/kotlin-sdk-kernel.toml: kernel.value_names lacks kernel ids %s"
                    % ", ".join(missing)
                )

    route_key = "api_presentation.constants.path_constant_names"
    routes = str_list(contract("contract-inventory", route_key))
    paths = contract("wire-routes", "paths")
    stack_paths = dig(ctx.toml.get(ctx.path(WIRE_CONTRACT_FILE)), "paths")
    for file, names in (("contract-inventory", routes or ()),
                        ("wire-routes", paths if isinstance(paths, dict) else ())):
        for name in names:
            if not name.startswith("PATH_") or not UPPER_SNAKE_CASE.fullmatch(name):
                result.failures.append(
                    "product/contracts/%s.toml: expected a PATH_* route constant, got %r" % (file, name)
                )
    if routes is None:
        result.failures.append(
            "product/contracts/contract-inventory.toml: %s must be a list of names" % route_key
        )
    if paths is None and routes == [] and ctx.toml.get(ctx.path("product/contracts/wire-routes.toml")) == {}:
        paths = {}
    if not isinstance(paths, dict):
        result.failures.append("product/contracts/wire-routes.toml: expected a [paths] table")
        paths = {}

    prefix = row_field(stack_paths, "prefix") or "/api/v1"

    def endpoints(route):
        method, path = row_field(route, "method"), row_field(route, "path")
        if not isinstance(method, str) or not isinstance(path, str) or not path.startswith(f"{prefix}/"):
            return set()
        verbs = [verb.strip().upper() for verb in method.split(",")]
        if not all(re.fullmatch(r"[A-Z]+", verb) for verb in verbs):
            return set()
        shape = re.sub(r"\{[^/{}]+\}", "{}", path)
        return {(verb, shape) for verb in verbs}

    owners = {}
    if isinstance(stack_paths, dict):
        for name, route in stack_paths.items():
            for endpoint in endpoints(route):
                owners[endpoint] = "%s in %s" % (name, WIRE_CONTRACT_FILE)
    for name in sorted(set(routes or ()) | paths.keys()):
        if row_field(stack_paths, name) is not None:
            result.failures.append(
                "product/contracts/wire-routes.toml: %s is already defined in %s" % (name, WIRE_CONTRACT_FILE)
            )
        if not isinstance(paths.get(name), dict):
            result.failures.append("product/contracts/wire-routes.toml: expected [paths.%s]" % name)
        elif not (pairs := endpoints(paths[name])):
            result.failures.append("product/contracts/wire-routes.toml: %s needs a method and path" % name)
        elif row_field(stack_paths, name) is None:
            for pair in sorted(pairs):
                if pair in owners:
                    result.failures.append(
                        "product/contracts/wire-routes.toml: %s duplicates %s %s from %s"
                        % (name, *pair, owners[pair])
                    )
                owners[pair] = name

    if "kotlin-app" not in active:
        return
    published = None
    if "kotlin-sdk" in active:
        published = str_list(contract("kotlin-sdk-surfaces", "surfaces.list"))
        if published is None:
            result.failures.append("product/contracts/kotlin-sdk-surfaces.toml: expected a surfaces.list array")
    modules = contract("kotlin-app-modules", "feature_modules")
    if not isinstance(modules, list):
        result.failures.append("product/contracts/kotlin-app-modules.toml: expected [[feature_modules]]")
        return
    manifest = {
        ":feature:%s" % row.get("name"): row
        for row in manifest_rows(ctx)
        if row.get("target") == "kotlin-app"
    }
    expected = {path for path, row in manifest.items() if type(row.get("phase")) is int and row["phase"] == 1}
    seen = set()
    for index, module in enumerate(modules):
        where = "product/contracts/kotlin-app-modules.toml: feature_modules[%d]" % index
        path = row_field(module, "gradle_path")
        if not isinstance(module, dict):
            result.failures.append("%s must be a table" % where)
            continue
        phase = module.get("phase", 1)
        if type(phase) is not int or phase not in (1, 2):
            result.failures.append("%s: invalid phase %r for %s" % (where, phase, path))
        if not isinstance(path, str):
            result.failures.append("%s needs a gradle_path" % where)
            continue
        if path in seen:
            result.failures.append(
                "product/contracts/kotlin-app-modules.toml: duplicate [[feature_modules]] row for %s"
                % path
            )
        seen.add(path)
        active_phase = phase == 1
        flags_match = all(module.get(flag, active_phase) is active_phase
                          for flag in ("generated", "included_in_settings"))
        if not flags_match or (path in manifest and phase != manifest[path].get("phase")):
            result.failures.append("%s: %s phase and generation flags must match %s" % (where, path, MANIFEST_FILE))
        features = str_list(manifest.get(path, {}).get("features")) or []
        declared = str_list(module.get("feature_ids"))
        if declared is None:
            result.failures.append("%s: %s needs a feature_ids list" % (where, path))
        elif unknown := sorted(set(declared) - feature_ids):
            result.failures.append("%s: %s has unknown feature_ids %s" % (where, path, unknown))
        elif path in manifest and sorted(declared) != sorted(features):
            result.failures.append(
                "%s: %s feature_ids must match %s %s" % (where, path, MANIFEST_FILE, features)
            )
    missing = sorted(expected - seen)
    extra = sorted(seen - manifest.keys())
    if missing or extra:
        result.failures.append(
            "product/contracts/kotlin-app-modules.toml: active [[feature_modules]] must match %s "
            "(missing %s, undeclared %s)" % (MANIFEST_FILE, missing, extra)
        )

    if "kotlin-sdk" not in active:
        return
    for index, module in enumerate(modules):
        requested = str_list(row_field(module, "surfaces"))
        where = "product/contracts/kotlin-app-modules.toml: feature_modules[%d].surfaces" % index
        if requested is None:
            result.failures.append("%s must be a list of names" % where)
        elif published is not None:
            unknown = sorted(set(requested) - set(published))
            if unknown:
                result.failures.append(
                    "%s requests %s, absent from kotlin-sdk-surfaces.toml surfaces.list"
                    % (where, ", ".join(unknown))
                )


def check_data_refs(ctx):
    result = Result("data-refs")
    if ctx.path(PROVIDERS_FILE) in ctx.toml:
        words, source, filled = provider_words(ctx, result)
        if not words and not filled:
            result.failures.append("%s: provider_words must be a non-empty list" % source)
    scope = ctx.toml.get(ctx.path(FEATURE_SCOPE_FILE))
    features = feature_scope_rows(scope, result) if isinstance(scope, dict) else []
    references = keys = files = 0
    active = active_targets(ctx)
    targets = [t for t in ctx.generated_targets() if active is None or t in active]
    per_target = {target: [0, 0, 0] for target in targets}
    for target in targets:
        for path, data in ctx.tomls_under(target + "/"):
            if "data" not in data:
                continue
            relative = ctx.rel(path)
            refs = data["data"]
            if not isinstance(refs, dict):
                result.failures.append("%s: [data] must be a table" % relative)
                continue
            files += 1
            per_target[target][1] += 1
            for entry, value in refs.items():
                if entry.startswith("required_"):
                    if entry.removeprefix("required_") not in refs:
                        result.failures.append("%s: [data] %s has no corresponding path" % (relative, entry))
                    continue
                if isinstance(value, str) and "\x00" in value:
                    result.failures.append("%s: [data] %s path contains NUL" % (relative, entry))
                    continue
                if not isinstance(value, str) or not value.strip():
                    result.failures.append(
                        "%s: [data] %s is not a file path string" % (relative, entry)
                    )
                    continue
                references += 1
                per_target[target][0] += 1
                data_path = resolve(ctx, path.parent, value)
                if not realpath_inside(data_path, ctx.app_root_str):
                    result.failures.append(
                        '%s: [data] %s = "%s" leaves the app root' % (relative, entry, value)
                    )
                    continue
                target_relative = ctx.rel(data_path)
                if not target_relative.startswith(PRODUCT_DIR + "/"):
                    result.failures.append(
                        '%s: [data] %s = "%s" does not resolve under %s/ (resolved to %s)'
                        % (relative, entry, value, PRODUCT_DIR, target_relative)
                    )
                    continue
                state = ctx.classify(data_path, FILE)
                if state != OK:
                    result.failures.append(
                        '%s: [data] %s = "%s" %s'
                        % (relative, entry, value, state_note(state, ctx, data_path))
                    )
                    continue
                parsed = ctx.toml.get(data_path)
                if entry == "registry":
                    check_product_registry(ctx, data, parsed, target_relative, result)
                required = refs.get("required_" + entry, [])
                if str_list(required) is None:
                    result.failures.append(
                        "%s: [data] required_%s is not a list of keys" % (relative, entry)
                    )
                    continue
                for key in required:
                    keys += 1
                    per_target[target][2] += 1
                    if dig(parsed, key) is None:
                        result.failures.append(
                            '%s: [data] %s = "%s" lacks the required key "%s"'
                            % (relative, entry, value, key)
                        )
    if active is not None:
        check_contract_inventories(ctx, active, {row["id"] for row in features}, result)
    # The {locales} token expands to one path per tag, and the stack rules read the equal list as
    # data: config/project.toml [project] locales and product/contracts/market.toml [market]
    # locales stay equal (SF-7, X-14).
    project = ctx.toml.get(ctx.path("config/project.toml"))
    market = ctx.toml.get(ctx.path("product/contracts/market.toml"))
    project_table = project.get("project") if isinstance(project, dict) else None
    market_table = market.get("market") if isinstance(market, dict) else None
    project_locales = (
        str_list(project_table.get("locales")) if isinstance(project_table, dict) else None
    )
    market_locales = (
        str_list(market_table.get("locales")) if isinstance(market_table, dict) else None
    )
    if not project_locales or not market_locales:
        result.failures.append(
            "config/project.toml [project] locales and product/contracts/market.toml [market] "
            "locales must both be non-empty lists of BCP-47 tags; the {locales} token and the "
            "market data list stay equal (SF-7, X-14)"
        )
    elif project_locales != market_locales:
        result.failures.append(
            "config/project.toml [project] locales %s and product/contracts/market.toml [market] "
            "locales %s differ; the {locales} token and the market data list stay equal (SF-7, X-14)"
            % (project_locales, market_locales)
        )
    else:
        result.notes.append(
            "config [project] locales equal market locales (%s)" % ", ".join(project_locales)
        )
    if result.failures:
        result.summary = "%s in %s" % (
            plural(len(result.failures), "data-reference problem"),
            plural(files, "rule file"),
        )
    else:
        result.summary = (
            "%s in %s: every path resolves under %s/, every required key is present"
            % (
                plural(references, "[data] reference"),
                plural(files, "rule file"),
                PRODUCT_DIR,
            )
        )
        if keys:
            result.notes.append("%s checked" % plural(keys, "required key"))
    for target in targets:
        target_references, target_files, target_keys = per_target[target]
        result.notes.append(
            "%s: %s in %s (%s checked)"
            % (
                target,
                plural(target_references, "[data] reference"),
                plural(target_files, "rule file"),
                plural(target_keys, "required key"),
            )
        )
    note = inactive_note(ctx, active, ctx.generated_targets())
    if note:
        result.notes.append(note)
    return result


# ---------------------------------------------------------------------------
# Check 15: product overrides belong to a target, mirror a stack shape, and have a row
# ---------------------------------------------------------------------------


def override_parent(ctx, target, relative):
    """The stack folder an override's parent mirrors, or None when the shape is invalid."""
    if "/" not in relative:
        return None
    first = relative.split("/", 1)[0]
    if first not in SUBFOLDERS:
        return None
    # Only the target's sub-folder must exist: when a product-only file was the last file of a
    # stack folder, git keeps no empty folder, so the deeper parent may be absent on a checkout.
    stack_root = ctx.path(target + "/" + first)
    if not stack_root.is_dir() or os.path.islink(str(stack_root)):
        return None
    return ctx.path(target + "/" + relative.rsplit("/", 1)[0])


def check_overrides(ctx):
    result = Result("overrides")
    prefix = OVERRIDES_DIR + "/"
    files = [p for p in ctx.files if ctx.rel(p).startswith(prefix)]
    per_target = {}
    for path in files:
        relative = ctx.rel(path)
        target, under = ctx.override_target_of(path)
        label = relative
        if target is None:
            result.failures.append(
                "%s: not overrides/<target>/<path under the target> (%s is the shape)"
                % (label, prefix + "<target>/<path>")
            )
            continue
        if target not in ctx.targets:
            result.failures.append(
                "%s: override for %r, which is not an active registered target" % (label, target)
            )
            continue
        per_target[target] = per_target.get(target, 0) + 1
        if path.suffix != ".toml":
            result.failures.append("%s: an override is a .toml rule file, not a %s" % (label, path.suffix or "file"))
            continue
        if override_parent(ctx, target, under) is None:
            result.failures.append(
                "%s: does not mirror a valid stack path shape under %s/ (%s)"
                % (label, target, "one of " + ", ".join(SUBFOLDERS))
            )
            continue
        data = ctx.toml.get(path)
        if not isinstance(data, dict):
            result.failures.append("%s: does not parse as a TOML file" % label)
            continue
        problems = []
        rule_id = collect_rule_id(ctx, path, data, problems)
        result.failures.extend(problems)
        if rule_id is None:
            result.failures.append("%s: no [metadata] rule_id (every override carries one)" % label)
            continue
        ids = collect_rule_ids(ctx, target)[0]
        if len(ids.get(rule_id, [])) > 1:
            result.failures.append(
                '%s: rule_id "%s" is not unique within %s: %s'
                % (label, rule_id, target, ", ".join(ctx.rel(p) for p in ids[rule_id]))
            )
        rows = product_compliance_row_ids(ctx, target)
        if rule_id not in rows:
            result.failures.append(
                '%s: rule_id "%s" has no row in %s/%s.md'
                % (label, rule_id, PRODUCT_COMPLIANCE_DIR, target)
            )
    if result.failures:
        result.summary = "%s in %s" % (
            plural(len(result.failures), "override problem"),
            plural(len(files), "override file"),
        )
    elif not files:
        result.summary = "no product overrides"
    else:
        result.summary = "%s over %s: every path mirrors a stack shape, every rule_id is unique, every compliance row is present" % (
            plural(len(files), "override"),
            plural(len(per_target), "target"),
        )
    return result


def ledger_statuses(ctx, relative):
    """Map each row to its status within one ledger."""
    statuses = {}
    for rid, entries in (ledger_rows(ctx, relative) or {}).items():
        line = entries[0][1]
        cells = split_row(line)
        statuses[rid] = cells[4] if len(cells) > 4 else ""
    return statuses


def _citation_text(text, marker):
    """Remove link destinations from the whole line, keeping the marker's visible offset."""
    pos = brackets = start = 0
    offset = marker.start()
    parts = []
    while pos < len(text):
        char = text[pos]
        pos += 1
        if char == "\\":
            pos += 1
        elif char == "[":
            brackets += 1
        elif char == "]" and brackets:
            brackets -= 1
            # Adjacent tags such as [owner] followed by a confirmation are live markers.
            if text.startswith("[", pos) and CONFIRM_MARKER.match(text, pos):
                continue
            if pos < len(text) and text[pos] in "([":
                hidden = pos
                opener = text[pos]
                closer = ")" if opener == "(" else "]"
                pos += 1
                nested, quote, first = 1, None, True
                invalid = False
                while pos < len(text) and nested:
                    c = text[pos]
                    pos += 1
                    if c == "\\":
                        pos += 1
                    elif quote:
                        if c == quote:
                            quote = None
                    elif opener == "(" and nested == 1 and first and c == "<":
                        quote = ">"
                    elif opener == "(" and nested == 1 and c in "\"'" and text[pos - 2].isspace():
                        quote = c
                    elif opener == "(" and not first and c.isspace() and text[pos:].lstrip()[:1] not in "\"')(":
                        invalid = True
                    elif c == opener:
                        nested += 1
                    elif c == closer:
                        nested -= 1
                    first = first and c.isspace()
                # Bare link destinations cannot contain free-standing prose.
                if nested or invalid:
                    pos = hidden + 1
                    continue
                parts.append(text[start:hidden])
                if hidden <= marker.start() < pos:
                    return None
                if pos <= marker.start():
                    offset -= pos - hidden
                start = pos
    parts.append(text[start:])
    return "".join(parts), offset


def _citation_tokens(text, *, prefix=False):
    """Tokenize the visible text, retaining offsets for marker ownership and proximity."""
    pos = depth = 0
    group = []
    while pos < len(text):
        char = text[pos]
        pos += 1
        if char == "\\":
            pos += 1
            continue
        if char.isspace() or char in "*_`[]":
            continue
        if char == "(":
            depth += 1
        elif char == ")" and depth:
            depth -= 1
            if not depth:
                yield "group", group, pos
                group = []
        elif cite := LEDGER_CITE.match(text, pos - 1):
            pos = cite.end()
            if depth:
                group.append(cite[1])
            else:
                yield "id", [cite[1]], pos
        elif not depth:
            start = pos - 1
            if char.isalnum():
                while pos < len(text) and text[pos].isalnum():
                    pos += 1
            yield text[start:pos].lower(), [], pos
    # A marker may occur before its enclosing group closes.
    if prefix and group:
        yield "group", group, pos


def _citation_lists(tokens, *, following=False):
    """Keep adjacent citations together only across explicit list connectors."""
    ids, end, gap = [], 0, []
    for kind, rows, pos in tokens:
        if not rows:
            gap.append(kind)
            continue
        if not ids and following and gap and kind != "group":
            continue  # Only a parenthesised group may follow leading prose.
        if ids:
            comma = gap and gap[0] in (",", ";")
            join = gap[1:] if comma else gap
            if not ((comma and not join) or join == ["and", "/", "or"]
                    or (len(join) == 1 and join[0] in ("and", "or", "&", "/", "+"))):
                yield ids, end
                ids = []
        ids.extend(rows)
        end = pos
        gap.clear()
    if ids:
        yield ids, end


def _following_citations(text, marker):
    ids = LEDGER_CITE.findall(marker)
    tokens = _citation_tokens(text)
    if ids:
        return next(_citation_lists([("id", ids, 0), *tokens]))
    return next(_citation_lists(tokens, following=True), ([], 0))


def marker_citations(line, match):
    """The ledger ids one marker cites, in order, without duplicates, or None for a hidden marker.

    Forms a generator writes (GENERATION.md section 5): the id inside the marker
    (`[confirm with X2]`), in the parentheses that follow it (`[confirm] (S-34)`,
    `[confirm] (L-151, S-35)`), or straight after it (`[confirm] L-134`). When a parenthesised
    group follows the marker, include explicitly connected groups and direct ids."""
    visible = _citation_text(line, match)
    if visible is None:
        return None
    line, start = visible
    end = start + len(match.group(0))
    following = CONFIRM_MARKER.search(line, end)
    suffix = line[end:following.start() if following else len(line)]
    ids, _ = _following_citations(suffix, match.group())
    if ids:
        return list(dict.fromkeys(ids))
    # Use one visible prefix for both markers so the previous one keeps its citations.
    previous = list(CONFIRM_MARKER.finditer(line, 0, start))
    prefix = line[previous[-1].end() if previous else 0:start]
    consumed = 0
    if previous:
        _, consumed = _following_citations(prefix, previous[-1].group())
    tokens = _citation_tokens(prefix, prefix=True)
    before = _citation_lists(token for token in tokens if token[2] > consumed)
    ids = []
    for rows, end in before:
        if end > len(prefix) - 45:
            ids = rows
    return list(dict.fromkeys(ids))


def check_confirm_markers(ctx):
    """Check 16: every live marker in a generated file cites a confirm-later row of its ledger.

    Scope: every file under stack/ and product/ except the blueprints (commentary), STACK.md and
    stack/templates/onboarding.toml (they define the markers), the two ledgers, and the checker
    itself (it holds the marker patterns it looks for, as L-140 establishes for literal names).
    An example's config/product layer is left to check 18, which runs with the example's own
    ledger. A marker must cite a row that exists and is confirm-later; a stack file may cite only
    a stack row."""
    result = Result("confirm-markers")
    stack_statuses, product_statuses = (ledger_statuses(ctx, path) for path in DECISIONS_FILES)
    all_statuses = stack_statuses | product_statuses
    markers = 0
    files = 0
    per_row = {}
    for path in sorted(ctx.citation_files):
        relative = ctx.rel(path)
        in_stack = ctx.layer_root(path) == ctx.stack_root_str
        if in_stack and in_example_app_layer(path, ctx.stack_root_str):
            continue
        if not in_stack and not relative.startswith(PRODUCT_DIR + "/"):
            continue
        if relative.startswith(MARKER_SCAN_EXCLUDED) or relative in MARKER_LEDGER_EXCLUDED:
            continue
        if relative in MARKER_SCAN_DOCS or relative == MARKER_SCAN_SELF:
            continue
        text = read_text(path)
        if text is None:
            continue
        statuses = stack_statuses if in_stack else all_statuses
        file_markers = 0
        for number, line in enumerate(text.splitlines(), 1):
            for match in CONFIRM_MARKER.finditer(line):
                cited = marker_citations(line, match)
                if cited is None:
                    continue
                file_markers += 1
                markers += 1
                if not cited:
                    result.failures.append(
                        '%s:%d: marker %r cites no ledger row'
                        % (relative, number, match.group(0))
                    )
                    continue
                for rid in cited:
                    per_row[rid] = per_row.get(rid, 0) + 1
                    state = statuses.get(rid)
                    if in_stack and (rid.startswith("P-") or (state is None and rid in product_statuses)):
                        result.failures.append(
                            "%s:%d: marker %r cites product row %s in a stack file "
                            "(a stack file cites only stack rows)"
                            % (relative, number, match.group(0), rid)
                        )
                    elif state is None:
                        result.failures.append(
                            "%s:%d: marker %r cites %s, which is not a row of either ledger"
                            % (relative, number, match.group(0), rid)
                        )
                    elif state.lower() != "confirm-later":
                        result.failures.append(
                            "%s:%d: marker %r cites %s, a %s row"
                            % (relative, number, match.group(0), rid, state)
                        )
        if file_markers:
            files += 1

    if result.failures:
        result.summary = "%s in %s: every marker must cite a confirm-later row" % (
            plural(len(result.failures), "marker problem"),
            plural(files, "file"),
        )
    else:
        result.summary = "%s in %s: every marker cites a confirm-later row of its ledger" % (
            plural(markers, "marker"),
            plural(files, "file"),
        )
    top = sorted(per_row.items(), key=lambda item: (-item[1], item[0]))[:12]
    if top:
        result.notes.append("rows cited: " + ", ".join("%s %d" % item for item in top))
    result.notes.append(
        "not scanned: %s, %s, STACK.md, %s, %s and %s"
        % (
            "stack/_blueprints/",
            PRODUCT_BLUEPRINTS_DIR + "/",
            ONBOARDING_FILE,
            "stack/scripts/check_config.py",
            "the two ledgers",
        )
    )
    return result


# ---------------------------------------------------------------------------
# Check 17: [fill] markers and the onboarding plan
# ---------------------------------------------------------------------------


def canonical_plan_path(value):
    """Validate the plan's spelling before duplicate detection, check 17 and --todo use it."""
    if not isinstance(value, str) or not value.strip():
        return None, "file entry %r is not a non-empty string" % (value,)
    if "\x00" in value:
        return None, "%r contains a NUL character" % value
    if value != value.strip():
        return None, "%r has leading or trailing whitespace" % value
    if value.startswith("/") or re.match(r"^[A-Za-z]:[\\/]", value):
        return None, "%s is an absolute path" % value
    parts = value.split("/")
    if any(part in ("", ".", "..") for part in parts):
        return None, "%s has a `..`, `.` or empty segment" % value
    if len(parts) < 2 or parts[0] not in (CONFIG_DIR, PRODUCT_DIR):
        return None, "%s is not a config/ or product/ path" % value
    return value, None


def onboarding_steps(ctx, problems):
    """The valid [[steps]] rows of stack/templates/onboarding.toml, in fill order.

    A problem is appended to problems when the file or a row is unusable. The valid rows are
    still returned, so --todo can report the rest of the work beside a broken plan.
    """
    path = ctx.path(ONBOARDING_FILE)
    data = ctx.toml.get(path)
    if not isinstance(data, dict):
        if path.is_file():
            problems.append("%s: does not parse as TOML" % ONBOARDING_FILE)
        else:
            problems.append("%s: missing (the bootstrap plan)" % ONBOARDING_FILE)
        return []
    rows = data.get("steps")
    if not isinstance(rows, list) or not rows:
        problems.append("%s: no [[steps]] rows" % ONBOARDING_FILE)
        return []
    valid = []
    numbers = {}
    files = {}
    for index, row in enumerate(rows, 1):
        label = "%s [[steps]] row %d" % (ONBOARDING_FILE, index)
        if not isinstance(row, dict):
            problems.append("%s: is not a table" % label)
            continue
        number = row.get("step")
        if type(number) is not int or number < 1:
            problems.append("%s: step is not a positive integer" % label)
            number = None
        elif number in numbers:
            problems.append("%s: step %d is already row %d" % (label, number, numbers[number]))
            number = None
        else:
            numbers[number] = index
        title = row.get("title")
        if not isinstance(title, str) or not title.strip():
            problems.append("%s: title is not a non-empty string" % label)
            title = ""
        else:
            title = title.strip()
        why = row.get("why")
        if not isinstance(why, str) or not why.strip():
            problems.append("%s: why is not a non-empty string" % label)
            why = ""
        else:
            why = why.strip()
        listed = row.get("files")
        if not isinstance(listed, list) or not listed:
            problems.append("%s: files is not a non-empty list of template paths" % label)
            listed = []
        checked = []
        for value in listed:
            canonical, problem = canonical_plan_path(value)
            if problem is not None:
                problems.append("%s: %s" % (label, problem))
                continue
            if canonical in files:
                problems.append(
                    "%s: %s is already listed in step %s" % (label, canonical, files[canonical])
                )
                continue
            files[canonical] = number if number is not None else index
            checked.append(canonical)
        needs = row.get("needs_targets")
        if not isinstance(needs, list) or not all(
            isinstance(value, str) and value.strip() for value in needs
        ):
            problems.append("%s: needs_targets is not a list of registry ids" % label)
            needs = []
        else:
            needs = [value.strip() for value in needs]
        after = row.get("after")
        if not isinstance(after, list) or not all(type(value) is int for value in after):
            problems.append("%s: after is not a list of earlier step numbers" % label)
            after = []
        valid.append(
            {
                "step": number,
                "title": title,
                "files": checked,
                "why": why,
                "needs_targets": needs,
                "after": after,
            }
        )
    numbered = [step for step in valid if step["step"] is not None]
    for previous, current in zip(numbered, numbered[1:]):
        if current["step"] <= previous["step"]:
            problems.append(
                "%s: step %d follows step %d; the [[steps]] rows are in fill order"
                % (ONBOARDING_FILE, current["step"], previous["step"])
            )
    known = set(ctx.targets) | set(ctx.registry or {})
    valid_numbers = set(numbers)
    for step in numbered:
        for earlier in step["after"]:
            if earlier not in valid_numbers:
                problems.append(
                    "%s: step %d names after = %d, which is not a step in the plan"
                    % (ONBOARDING_FILE, step["step"], earlier)
                )
            elif earlier >= step["step"]:
                problems.append(
                    "%s: step %d names after = %d, which is not an earlier step"
                    % (ONBOARDING_FILE, step["step"], earlier)
                )
        for target in step["needs_targets"]:
            if known and target not in known:
                problems.append(
                    "%s: step %d needs %r, not a registry id"
                    % (ONBOARDING_FILE, step["step"], target)
                )
    return sorted(numbered, key=lambda step: step["step"])


def template_files(ctx):
    """Every file under stack/templates/, relative to it, onboarding.toml aside.

    .gitkeep files count: they are part of the folder skeleton the template copy delivers, even
    though --todo does not report one missing (a folder may hold real files instead).
    """
    root = ctx.path(TEMPLATES_DIR)
    found = []
    if not root.is_dir() or os.path.islink(str(root)):
        return found
    for dirpath, dirnames, filenames in os.walk(str(root), followlinks=False):
        dirnames[:] = sorted(
            name
            for name in dirnames
            if name not in IGNORED_DIR_NAMES
            and not os.path.islink(os.path.join(dirpath, name))
        )
        for name in sorted(filenames):
            full = os.path.join(dirpath, name)
            if os.path.islink(full):
                continue
            # Hidden templates, including .gitkeep, belong to the onboarding plan.
            if (name in {".DS_Store", "Thumbs.db", "desktop.ini", ".git"}
                    or name.startswith("._") or name.endswith((".swp", ".swo", ".tmp", "~"))):
                continue
            relative = Path(os.path.relpath(full, str(root))).as_posix()
            if relative == "onboarding.toml":
                continue
            found.append(relative)
    return found


def check_fill_markers(ctx):
    """Check 17: no [fill] left in the app layer, and onboarding.toml covers every template.

    Every app file is scanned, including a copy of a step whose target the app does not list:
    that copy is not an answer, and --todo reports it as a delete item. A path whose real path
    leaves the app root is a failure and is never read, whichever layer it belongs to."""
    result = Result("fill-markers")
    problems = []
    steps = onboarding_steps(ctx, problems)
    listed = {value for step in steps for value in step["files"]}
    expected = template_files(ctx)
    for relative in expected:
        if relative not in listed:
            problems.append(
                "%s/%s: not listed in %s" % (TEMPLATES_DIR, relative, ONBOARDING_FILE)
            )
    for relative in sorted(listed):
        path = ctx.path(TEMPLATES_DIR + "/" + relative)
        if not is_inside(os.path.realpath(str(path)), os.path.realpath(str(ctx.stack_root))):
            problems.append(
                "%s: %s leaves %s/" % (ONBOARDING_FILE, relative, TEMPLATES_DIR)
            )
        elif not path.is_file() or os.path.islink(str(path)):
            problems.append(
                "%s: %s is listed but does not exist under %s/"
                % (ONBOARDING_FILE, relative, TEMPLATES_DIR)
            )
    problems.extend("%s: %s" % item for item in sorted(ctx.app_errors.items()))
    for relative in sorted(listed - ctx.app_errors.keys()):
        app_path = ctx.path(relative)
        if not realpath_inside(app_path, ctx.app_root_str):
            problems.append(
                "%s: its real path leaves the app root, so check 17 never reads it" % relative
            )
    result.failures.extend(problems)

    markers = 0
    marker_files = 0
    scanned = 0
    for path in sorted(ctx.app_files):
        relative = ctx.rel(path)
        if not realpath_inside(path, ctx.app_root_str):
            result.failures.append(
                "%s: its real path leaves the app root, so check 17 never reads it" % relative
            )
            continue
        text = read_text(path)
        if text is None:
            # The app layer is UTF-8 text. A file the checker cannot decode is a failure, not a
            # silent skip: a [fill] could be hiding behind the encoding.
            result.failures.append(
                "%s: is not UTF-8 text, so check 17 cannot scan it for [fill]" % relative
            )
            continue
        scanned += 1
        file_markers = 0
        for number, line in enumerate(text.splitlines(), 1):
            if FILL_MARKER.search(line):
                file_markers += 1
                markers += 1
                result.failures.append(
                    "%s:%d: [fill] left: %s" % (relative, number, line.strip()[:120])
                )
        if file_markers:
            marker_files += 1

    if result.failures:
        result.summary = "%s: %s, %s in %s" % (
            plural(len(result.failures), "fill-marker problem"),
            plural(len(steps), "step"),
            plural(markers, "[fill] marker"),
            plural(marker_files, "app file"),
        )
    else:
        result.summary = "%s cover %s; no [fill] in %s" % (
            plural(len(steps), "step"),
            plural(len(expected), "template file"),
            plural(scanned, "app file"),
        )
    result.notes.append(
        "scanned %s and %s/ below the app root; %s is not scanned"
        % (CONFIG_DIR + "/", PRODUCT_DIR, "stack/")
    )
    return result


# ---------------------------------------------------------------------------
# Check 18: each worked example passes every other check as an app root
# ---------------------------------------------------------------------------


def check_examples(ctx):
    """Check 18: each folder under stack/examples/ passes checks 1-17 as an app root.

    The examples are a content guard, not an optional sample: missing, empty or file-only
    stack/examples/ fails. A symlinked example is refused rather than silently dropped. Each
    example is checked only against itself: Context drops the other examples' app layers, so
    two examples never read each other's ledger or vocabulary. When the checked app root is
    itself an example, that one is skipped here (the parent run already checked it) and every
    other example is still checked.
    """
    result = Result("examples")
    root = ctx.path(EXAMPLES_DIR)
    if not root.is_dir() or os.path.islink(str(root)):
        result.failures.append(
            "%s/: missing or not a folder; the stack ships at least one checked example"
            % EXAMPLES_DIR
        )
        result.summary = "no example folder under %s/" % EXAMPLES_DIR
        return result
    folders = []
    current = None
    for entry in sorted(root.iterdir()):
        if entry.name in IGNORED_DIR_NAMES:
            continue
        if entry.is_symlink():
            result.failures.append(
                "%s/%s: is a symbolic link; an example is a real folder under the config root"
                % (EXAMPLES_DIR, entry.name)
            )
            continue
        if not entry.is_dir():
            result.failures.append(
                "%s/%s: is not a folder; every entry under %s/ is an example"
                % (EXAMPLES_DIR, entry.name, EXAMPLES_DIR)
            )
            continue
        if not contained_file(entry / CONFIG_DIR / "project.toml", entry):
            result.failures.append(
                "%s/%s: has no config/project.toml, so it is not an app root"
                % (EXAMPLES_DIR, entry.name)
            )
            continue
        if ctx.app_is_example and os.path.abspath(str(entry)) == ctx.app_root_str:
            current = entry
            continue
        folders.append(entry)
    if not folders and current is not None:
        result.summary = "the app root is the only example; it is checked as the app root"
        result.notes.append(
            "%s: checked by the parent run, not again through check 18"
            % os.path.basename(ctx.app_root_str)
        )
        return result
    if not folders:
        result.failures.append(
            "%s/: no folder is an app root (one with config/project.toml)" % EXAMPLES_DIR
        )
        result.summary = "no example under %s/" % EXAMPLES_DIR
        return result
    checked = 0
    for folder in folders:
        sub = Context(ctx.config_root, app_root=folder, stack_root=ctx._stack_root)
        example_failures = 0
        for check in CHECKS:
            if check in (check_examples, check_declarations):
                # Check 19 reads the whole stack, not one app's layer; the parent run does it.
                continue
            outcome = check(sub)
            checked += 1
            for message in outcome.failures:
                example_failures += 1
                result.failures.append(
                    "%s: %s: %s" % (folder.name, outcome.name, message)
                )
        if example_failures:
            result.notes.append(
                "%s: %s" % (folder.name, plural(example_failures, "problem"))
            )
        else:
            result.notes.append(
                "%s: every check passes as an app root" % folder.name
            )
    if current is not None:
        result.notes.append(
            "%s: the app root, checked by the parent run" % current.name
        )
    if result.failures:
        result.summary = "%s in %s (%s run)" % (
            plural(len(result.failures), "example problem"),
            plural(len(folders), "example"),
            plural(checked, "check"),
        )
    else:
        app_checks = len([c for c in CHECKS if c not in (check_examples, check_declarations)])
        result.summary = "%s %s every check (%s run each)" % (
            plural(len(folders), "example"),
            "passes" if len(folders) == 1 else "pass",
            plural(app_checks, "check"),
        )
    return result


# ---------------------------------------------------------------------------
# Check 19: declarations
# ---------------------------------------------------------------------------

# Check 19 fails on any finding.
DECLARATIONS_ALLOW_FILE = "scripts/declarations_allow.toml"
# --all also lists one `source:` line per accepted name, so a reader sees which declaration
# source (template, contract structure, product data or allow list) made it pass.
DECLARATIONS_SHOW_ACCEPTED = False

DECLARATIONS_LANGS = ("rust", "kotlin", "swift", "typescript", "c", "cpp", "goose", "python")
# The one target whose `presentation/` templates are the UniFFI surface the host SDKs generate
# their records, objects, enums and errors from (uniffi-contract.toml, D40).
DECLARATIONS_UNIFFI_PRODUCER = "rust-sdk"
# The backend's presentation templates are the source of the generated TypeScript staff wire
# types react-web imports (react-web.md; monorepo-layout [dependency_flow.edges]).
DECLARATIONS_WIRE_PRODUCER = "rust-backend"
DECLARATIONS_WIRE_SURFACE_FILES = ("responses.toml", "requests.toml")
DECLARATIONS_CODE_KEYS = frozenset({
    "code", "body", "output_example", "core_output_example", "private_helper_example",
    "full_file", "rendered", "complete", "template", "full_example", "example", "sample",
    "declaration", "signature", "constructor", "typedef", "re_export", "exports", "barrel",
    "init", "initializer", "call", "usage", "skeleton",
})
DECLARATIONS_EXAMPLE_TABLES = frozenset({
    "example", "examples", "full_example", "forbidden_examples", "allowed_examples",
})
DECLARATIONS_WRONG_KEY = re.compile(
    r"(?:^|[_.-])(bad|wrong|incorrect|anti[_-]?patterns?|avoid|forbidden|not_recommended)"
    r"(?:$|[_.-])", re.I
)
DECLARATIONS_WRONG_TEXT = re.compile(r"❌|(?://|#)\s*(?:BAD|WRONG)\b|\bBAD EXAMPLE\b", re.I)
DECLARATIONS_EXCERPT = re.compile(
    r"(?m)^\s*(?://|#|\*)?\s*(?:\.\.\.|…)\s*$|/\*\s*(?:…|\.\.\.)\s*\*/|\bexcerpt\b"
    r"|\bthis example shows\b|\bevery other\b", re.I
)
DECLARATIONS_PLACEHOLDER = re.compile(r"\{[A-Za-z_][A-Za-z0-9_-]*\}")
DECLARATIONS_TYPE_NAME = re.compile(r"^[A-Z][A-Za-z0-9_]*$")
DECLARATIONS_GENERIC_NAMES = frozenset({
    "T", "U", "V", "K", "E", "R", "N", "S", "W", "C", "A", "B", "D", "F", "G", "H",
    "I", "J", "L", "M", "O", "P", "Q", "X", "Y", "Z", "ID", "URL", "JSON", "XML",
    "HTTP", "HTTPS", "API", "UI", "OK", "ERR",
})
DECLARATIONS_PRIMITIVES = {
    "swift": frozenset(
        "Any AnyObject Array Bool Character ClosedRange Codable Comparable Collection "
        "CustomStringConvertible Decodable Dictionary Double Encodable Equatable Error "
        "Float Hashable Int Int8 Int16 Int32 Int64 IteratorProtocol Never Optional Range "
        "RawRepresentable Regex Result Self Sequence Set SignedInteger String Substring UInt UInt8 "
        "UInt16 UInt32 UInt64 UnsignedInteger Void Sendable Optional".split()
    ),
    "kotlin": frozenset(
        "Any Array Boolean Byte Char CharSequence Collection Comparable Double Enum Error "
        "Exception Float Int Long Map MutableList MutableMap MutableSet Nothing Number Pair "
        "Result Sequence Set Short String Throwable Triple UInt ULong Unit".split()
    ),
    "rust": frozenset(
        "Arc Box Cow HashMap HashSet Option PhantomData Rc RefCell Result Self String Vec "
        "bool char f32 f64 i8 i16 i32 i64 i128 isize str u8 u16 u32 u64 u128 usize".split()
    ),
    "typescript": frozenset(
        "Array BigInt Boolean Date Error Function JSON Map Number Object Promise Record RegExp "
        "Set String Symbol WeakMap WeakSet".split()
    ),
    "c": frozenset(
        "bool char double float int int8_t int16_t int32_t int64_t long short size_t ssize_t "
        "uint8_t uint16_t uint32_t uint64_t unsigned void".split()
    ),
    "cpp": frozenset(
        "bool char double float int int8_t int16_t int32_t int64_t long short size_t ssize_t "
        "uint8_t uint16_t uint32_t uint64_t unsigned void auto string string_view vector span "
        "optional expected unexpected unique_ptr shared_ptr weak_ptr variant tuple pair map "
        "unordered_map set unordered_set array mutex atomic chrono duration time_point Task "
        "HttpRequestPtr HttpResponsePtr HttpResponse DbClientPtr Error".split()
    ),
    "goose": frozenset(
        "bool char f32 f64 i8 i16 i32 i64 str u8 u16 u32 u64 void Option Result".split()
    ),
    "python": frozenset(
        "Any AnyStr Awaitable Callable ClassVar Coroutine Dict ExceptionGroup Final FrozenSet Generic "
        "Iterable Iterator List Literal Mapping MutableMapping MutableSequence NamedTuple "
        "None NoReturn Optional Protocol Sequence Set Tuple Type TypeVar TypedDict Union bool "
        "bytearray bytes complex dict float frozenset int list object set str tuple type".split()
    ),
}
# The platform groups live in declarations_allow.toml; these two are always safe.
DECLARATIONS_ALWAYS_ALLOWED = frozenset({"Swift", "Self"})
DECLARATIONS_FENCE_LANGS = {
    "rs": "rust", "rust": "rust",
    "kt": "kotlin", "kts": "kotlin", "kotlin": "kotlin",
    "swift": "swift",
    "ts": "typescript", "tsx": "typescript", "typescript": "typescript", "javascript": "typescript", "js": "typescript", "jsx": "typescript",
    "c": "c", "h": "c",
    "cpp": "cpp", "cc": "cpp", "cxx": "cpp", "hpp": "cpp", "hh": "cpp", "c++": "cpp",
    "goose": "goose",
    "py": "python", "python": "python",
}
DECLARATIONS_LANG_MARKERS = {
    "rust": [
        (r"\bfn\s+[a-z_]\w*\s*[(<]", 4), (r"\bimpl\b", 3),
        (r"\bpub(?:\([^)]*\))?\s+(?:struct|enum|fn|trait|mod|use)\b", 4),
        (r"\blet\s+mut\b", 4), (r"&self\b", 4), (r"\buse\s+[a-z_]\w*::", 2),
    ],
    "kotlin": [
        (r"\bfun\s+[A-Za-z_]\w*\s*\(", 4), (r"\bval\s+\w+\s*:", 2),
        (r"\bdata class\b", 5), (r"\bcompanion object\b", 4), (r"@Composable\b", 4),
        (r"\bimport\s+[a-z][\w.]*\.", 2), (r"\?\.", 1),
    ],
    "swift": [
        (r"\bfunc\s+\w+\s*\(", 4),
        (r"\b(?:public |package |private |internal |fileprivate |open |final )*(?:struct|class|protocol|actor|enum)\s+[A-Z]", 3),
        (r"\b(?:let|var)\s+\w+\s*:", 1), (r"\bimport\s+(?:Foundation|SwiftUI|UIKit|Combine)\b", 5),
        (r"\bguard\s+let\b", 3), (r"\bif\s+let\b", 2), (r"\bself\.", 1),
    ],
    "typescript": [
        (r"\binterface\s+[A-Z]", 4), (r"\bfrom\s+['\"]", 3),
        (r"\bexport\s+(?:const|function|type|interface|class|default)\b", 3),
        (r"=>", 1), (r"\bconst\s+\w+\s*:", 1), (r"\bJSX\.Element\b", 4), (r"\bReact\.", 2),
    ],
    "python": [
        (r"^\s*def\s+\w+\s*\(", 4), (r"^\s*class\s+[A-Z]", 3),
        (r"^\s*from\s+[\w.]+\s+import\b", 3), (r"\bself\b", 2), (r"->\s*[A-Za-z_]", 1),
    ],
    "c": [
        (r"#include\s*[<\"]", 5), (r"\btypedef\b", 3), (r"\bstatic\s+(?:inline\s+)?\w+", 1),
        (r"\bstruct\s+\w+\s*\{", 1), (r"\bvoid\s+\w+\s*\(", 2),
    ],
    "cpp": [
        (r"\bnamespace\s+\w+", 4), (r"\bstd::\w+", 4), (r"\btemplate\s*<", 4),
        (r"\bco_await\b|\bco_return\b", 4), (r"\bconstexpr\b|\bnoexcept\b", 3),
        (r"#pragma\s+once\b", 4), (r"\bclass\s+[A-Z]\w*", 2),
    ],
    "goose": [
        (r"\bextern\s+fn\b", 5), (r"\bu8\[>\.\.\]|\[\.\.\d+\]|\[:\]", 5),
        (r"\breturn\s+from\b", 5), (r"\bfn\s+[a-z_]\w*\s*\(", 3),
        (r"\b(?:struct|enum)\s+[A-Z]\w*\s*\{", 2),
    ],
}
DECLARATIONS_QUOTES = {
    "rust": ('"',), "swift": ('"',), "kotlin": ('"',),
    "typescript": ('"', "'", "`"), "c": ('"', "'"), "cpp": ('"', "'"), "goose": ('"', "'"), "python": ('"', "'"),
}
DECLARATIONS_MANIFEST_SUFFIXES = (
    ".toml", ".yaml", ".yml", ".json", ".xml", ".plist", ".pbxproj", ".xcodeproj",
    ".xcconfig", ".entitlements", ".gradle", ".kts", ".properties", ".lock", ".sh",
    ".md", ".sql", ".proto", ".graphql", ".wgsl", ".glsl", ".css", ".html", ".build",
)
DECLARATIONS_MANIFEST_WORDS = (
    "manifest", "gradle", "plist", "pbxproj", "xcconfig", "entitlements", "package_json",
    "pyproject", "cargo", "package_swift", "settings", "catalog", "convention",
    "privacy_manifest", "build_config", "buildconfig",
)
DECLARATIONS_UNIVERSAL_MEMBERS = frozenset({
    "init", "self", "hashValue", "description", "debugDescription", "toString", "hashCode",
    "equals", "copy", "component1", "component2", "copy$default", "get", "set", "invoke",
    "let", "run", "apply", "also", "takeIf", "takeUnless", "with", "runCatching",
    "asString", "value", "rawValue", "name", "ordinal", "values", "entries",
})

# ---------------------------------------------------------------------------
# PRODUCT DATA THAT GENERATES TYPES
# ---------------------------------------------------------------------------
# Check 19 scans only files under stack/, and the stack is published on its own: every app that
# adds it brings its own product/ data. Reading the app root here would make the same stack file a
# finding in one app and clean in another, so the check could not be the same in every app. The
# stack's own worked example is its sample domain, committed beside the
# files it judges; it is the only product data this check reads, whatever --app-root says.
DECLARATIONS_STACK_DATA_ROOT = EXAMPLES_DIR + "/library"
# K1 reads a product data file only where a stack rule names it and says what a row generates.
# Every row below is one such mapping: the file is under the stack's worked example, the table/key
# is the sample-domain data, the pattern is the name shape the rule gives it, languages is the spelling set
# the rule projects it to, and rule is the file:line that says so. No app or sample name lives
# in this table: every name comes from the data at run time.
#
# Patterns:
#   names              a list of type names, used as written
#   keys               the keys of a table are type names
#   keys_and_values    a table's keys and values are type names; a snake_case cell is PascalCased
#   names_or_files     a list of names, or a table with a `files` list of snake_case file names
#   file_stems         a list of snake_case file names; the type is the PascalCase stem
#   camel              CamelCase type names inside a string or a list of strings
#   row_fields         every row of a table, with the CamelCase names in the named fields
#   record_tokens      CamelCase names ending Record, plus the named non-suffixed types
#   event_tokens       CamelCase names ending Event
#   aggregate_tokens   the name before "(" or "," or "and"; keys_and_facades  an object table's keys and its `facade` values
#   screen_types       a screen name; one {Screen}<suffix> type per suffix; names_or_camel  a list of names or the CamelCase names in a string
#   category_lines     the names after the ":" in each blueprint category line
DECLARATIONS_DATA_MAPPINGS = (
    {
        "file": "product/contracts/contract-inventory.toml",
        "tables": ("holds.kernel_ids",),
        "pattern": "names",
        "languages": ("rust", "kotlin", "swift", "typescript"),
        "rule": "stack/_cross_target/design-rules/contracts/shared-vocabularies.toml:82",
        "note": "one {Name}Id per kernel id, the same PascalCase spelling in Rust, Kotlin, Swift and TypeScript",
    },
    {
        "file": "product/contracts/contract-inventory.toml",
        "tables": ("api_domain.enums.files", "api_domain.primitives.files",
                   "api_domain.value_objects.files"),
        "pattern": "file_stems",
        "languages": ("rust", "kotlin", "swift", "typescript"),
        "rule": "stack/_cross_target/folder-structures/contracts/api_domain.toml:62; "
                "stack/_cross_target/design-rules/naming/naming-translation.toml:46",
        "note": "the enum, primitive and value-object modules; the type is the PascalCase file stem",
    },
    {
        "file": "product/contracts/contract-inventory.toml",
        "tables": ("api_domain.specifications.files", "api_domain.errors.files",
                   "api_presentation.errors.files"),
        "pattern": "file_stems",
        "languages": ("rust",),
        "rule": "stack/_cross_target/folder-structures/contracts/api_domain.toml:162; "
                "stack/_cross_target/folder-structures/contracts/api_domain.toml:207",
        "note": "domain specifications and errors; Rust-only, no wire projection",
    },
    {
        "file": "product/contracts/contract-inventory.toml",
        "tables": ("api_application.dtos.files", "api_application.mappers.files",
                   "api_application.validators.files", "api_application.errors.files"),
        "pattern": "file_stems",
        "languages": ("rust",),
        "rule": "stack/_cross_target/folder-structures/contracts/api_application.toml:31; "
                "stack/_cross_target/folder-structures/contracts/api_application.toml:53; "
                "stack/_cross_target/folder-structures/contracts/api_application.toml:75; "
                "stack/_cross_target/folder-structures/contracts/api_application.toml:97",
        "note": "application-boundary contract DTOs, mappers, validators and errors; Rust-only (S-65)",
    },
    {
        "file": "product/contracts/contract-inventory.toml",
        "tables": ("api_infrastructure.requests.files", "api_infrastructure.responses.files",
                   "api_infrastructure.dtos.files", "api_infrastructure.errors.files"),
        "pattern": "file_stems",
        "languages": ("rust",),
        "rule": "stack/_cross_target/folder-structures/contracts/api_infrastructure.toml:34; "
                "stack/_cross_target/folder-structures/contracts/api_infrastructure.toml:56; "
                "stack/_cross_target/folder-structures/contracts/api_infrastructure.toml:122; "
                "stack/_cross_target/folder-structures/contracts/api_infrastructure.toml:144",
        "note": "outbound wire request, response, DTO and conversion-error modules; Rust-only (S-66)",
    },
    {
        "file": "product/contracts/contract-inventory.toml",
        "tables": ("api_presentation.requests.files", "api_presentation.responses.files",
                   "api_presentation.dtos.files"),
        "pattern": "file_stems",
        "languages": ("rust", "kotlin", "swift", "typescript"),
        "rule": "stack/_cross_target/folder-structures/contracts/api_presentation.toml:60; "
                "stack/_cross_target/folder-structures/contracts/api_presentation.toml:83; "
                "stack/_cross_target/folder-structures/contracts/api_presentation.toml:151; "
                "stack/_cross_target/design-rules/naming/naming-translation.toml:49",
        "note": "the wire request, response, DTO and conversion-error modules; a generated wire type keeps the Rust name in every projection",
    },
    {
        "file": "product/contracts/contract-inventory.toml",
        "tables": ("api_presentation.handoff.dto",),
        "pattern": "names",
        "languages": ("rust", "kotlin", "swift", "typescript"),
        "rule": "stack/_cross_target/design-rules/contracts/wire-contract.toml:65",
        "note": "the hand-off DTO the wire contract's [data] inventory names",
    },
    {
        "file": "product/contracts/vocabularies.toml",
        "tables": ("vocabulary.enums",),
        "pattern": "keys",
        "languages": ("rust", "kotlin", "swift", "typescript"),
        "rule": "stack/_cross_target/folder-structures/contracts/api_domain.toml:27; "
                "stack/_cross_target/design-rules/contracts/shared-vocabularies.toml:182",
        "note": "one domain enum per [vocabulary.enums] key; the Kotlin and Swift mirrors keep the name",
    },
    {
        "file": "product/contracts/vocabularies.toml",
        "tables": ("vocabulary.primitives", "vocabulary.value_objects"),
        "pattern": "names_or_files",
        "languages": ("rust", "kotlin", "swift", "typescript"),
        "rule": "stack/_cross_target/folder-structures/contracts/api_domain.toml:27; "
                "stack/_cross_target/design-rules/contracts/shared-vocabularies.toml:65",
        "note": "the vocabulary's primitives and value objects; a `files` list is PascalCased",
    },
    {
        "file": "product/contracts/vocabularies.toml",
        "tables": ("vocabulary.specifications", "vocabulary.errors"),
        "pattern": "names",
        "languages": ("rust",),
        "rule": "stack/_cross_target/folder-structures/contracts/api_domain.toml:27",
        "note": "domain specifications and errors; Rust-only",
    },
    {
        "file": "product/contracts/vocabularies.toml",
        "tables": ("dto_enums",),
        "pattern": "keys_and_values",
        "languages": ("rust", "kotlin", "swift", "typescript"),
        "rule": "stack/_cross_target/folder-structures/contracts/api_presentation.toml:28; "
                "stack/_cross_target/folder-structures/contracts/api_presentation.toml:227",
        "note": "[dto_enums] names the DTO enum and the domain enum it mirrors",
    },
    {
        "file": "product/contracts/wire-routes.toml",
        "tables": ("paths",),
        "pattern": "row_fields",
        "fields": ("request", "response"),
        "languages": ("rust", "kotlin", "swift", "typescript"),
        "rule": "stack/_cross_target/design-rules/contracts/wire-contract.toml:63",
        "note": "the request and response DTOs the product path rows name",
    },
    {
        "file": "product/contracts/wire-routes.toml",
        "tables": ("paths",),
        "pattern": "row_fields",
        "fields": ("sdk_port",),
        "languages": ("rust",),
        "rule": "stack/_cross_target/design-rules/contracts/wire-contract.toml:107",
        "note": "sdk_port is the rust-sdk gateway port, a Rust type",
    },
    {
        "file": "product/contracts/callback-interfaces.toml",
        "tables": ("device_controller.methods", "device_controller.errors.type", "callbacks.list"),
        "pattern": "camel",
        "languages": ("rust", "kotlin", "swift"),
        "rule": "stack/_cross_target/design-rules/contracts/uniffi-contract.toml:58; "
                "stack/_cross_target/design-rules/contracts/uniffi-contract.toml:80",
        "note": "the callback methods' records and errors and the three callback interfaces; UniFFI projects the names",
    },
    {
        "file": "product/contracts/rust-sdk-modules.toml",
        "tables": ("records.set", "records.cross_namespace_types", "records.description"),
        "pattern": "record_tokens",
        "extra_names": ("Environment", "CredentialText"),
        "languages": ("rust", "kotlin", "swift"),
        "rule": "stack/rust-sdk/design-rules/presentation/records.toml:56; "
                "stack/rust-sdk/design-rules/presentation/records.toml:59",
        "note": "the product's UniFFI record set; a generated record keeps its name in the bindings",
    },
    {
        "file": "product/contracts/rust-sdk-modules.toml",
        "tables": ("events.list",),
        "pattern": "event_tokens",
        "languages": ("rust", "kotlin", "swift"),
        "rule": "stack/rust-sdk/design-rules/_cross_cutting/organization/module-communication.toml:146",
        "note": "every cross-module event is a {EventName}Event",
    },
    {
        "file": "product/contracts/rust-sdk-modules.toml",
        "tables": ("aggregates.set",),
        "pattern": "aggregate_tokens",
        "languages": ("rust",),
        "rule": "stack/rust-sdk/design-rules/domain/models/aggregates.toml:61",
        "note": "the product's aggregate set; each name before its parenthetical",
    },
    {
        "file": "product/contracts/rust-sdk-modules.toml",
        "tables": ("exports.objects",),
        "pattern": "keys_and_facades",
        "languages": ("rust", "kotlin", "swift"),
        "rule": "stack/rust-sdk/design-rules/presentation/exports.toml:45",
        "note": "one {Resource}Api per exported object, and its {Resource}Facade",
    },
    {
        "file": "product/contracts/kotlin-sdk-kernel.toml",
        "tables": ("kernel.identifiers",),
        "pattern": "names",
        "languages": ("rust", "kotlin", "swift", "typescript"),
        "rule": "stack/kotlin-sdk/design-rules/domain/models/types/identifiers.toml:28; "
                "stack/_cross_target/design-rules/contracts/shared-vocabularies.toml:82",
        "note": "the Kotlin kernel's id inventory; a kernel id keeps the same spelling in every language",
    },
    {
        "file": "product/contracts/kotlin-sdk-kernel.toml",
        "tables": ("kernel.enum_names", "kernel.value_names", "kernel.categories"),
        "pattern": "category_lines",
        "languages": ("kotlin", "swift"),
        "rule": "stack/kotlin-sdk/design-rules/_cross_cutting/naming/type-naming.toml:62; "
                "stack/kotlin-sdk/design-rules/_cross_cutting/organization/folder-structure-rules.toml:148",
        "note": "the kernel's enum, value-class and category inventory; the Swift kernel mirrors the same names",
    },
    {
        "file": "product/contracts/kotlin-sdk-surfaces.toml",
        "tables": ("surfaces.list", "api_models.mirror_without_suffix"),
        "pattern": "names_or_camel",
        "languages": ("kotlin",),
        "rule": "stack/kotlin-sdk/design-rules/_cross_cutting/naming/type-naming.toml:38; "
                "stack/kotlin-sdk/design-rules/api/models.toml:29",
        "note": "the public surfaces and the core records the Kotlin api models mirror",
    },
    {
        "file": "product/contracts/swift-sdk-surfaces.toml",
        "tables": ("surfaces.list", "api_models.mirror_without_suffix"),
        "pattern": "names_or_camel",
        "languages": ("swift",),
        "rule": "stack/swift-sdk/folder-structures/testing.toml:58; "
                "stack/swift-sdk/design-rules/api/models.toml:37",
        "note": "the public surfaces and the core records the Swift api models mirror",
    },
    {
        "file": "product/contracts/kotlin-app-modules.toml",
        "targets": ("kotlin-app",),
        "tables": ("feature_modules",),
        "pattern": "screen_types",
        "suffixes": ("Screen", "Route", "UiState", "UiEvent", "UiEffect", "ViewModel",
                     "Previews", "Key"),
        "languages": ("kotlin",),
        "rule": "stack/kotlin-app/folder-structures/presentation/screens.toml:31; "
                "stack/kotlin-app/folder-structures/presentation/state.toml:31; "
                "stack/kotlin-app/folder-structures/presentation/navigation.toml:52",
        "note": "one {Screen}Screen, {Screen}Route, {Screen}UiState, ... per product screen row",
    },
    {
        "file": "product/contracts/swift-app-modules.toml",
        "targets": ("swift-app",),
        "tables": ("feature_modules",),
        "pattern": "screen_types",
        "suffixes": ("Screen", "Route", "UiState", "UiEvent", "UiEffect", "ViewModel",
                     "Previews"),
        "languages": ("swift",),
        "rule": "stack/swift-app/folder-structures/presentation/screens.toml:29; "
                "stack/swift-app/folder-structures/presentation/state.toml:28; "
                "stack/swift-app/folder-structures/presentation/viewmodels.toml:27",
        "note": "one {Screen}Screen, {Screen}Route, {Screen}UiState, ... per product screen row",
    },
    {
        "file": "product/contracts/macos-app-modules.toml",
        "targets": ("macos-app",),
        "tables": ("feature_modules",),
        "pattern": "screen_types",
        "suffixes": ("Screen", "Route", "UiState", "UiEvent", "UiEffect", "ViewModel",
                     "Previews"),
        "languages": ("swift",),
        "rule": "stack/macos-app/folder-structures/presentation/windows.toml:30; "
                "stack/macos-app/folder-structures/presentation/state.toml:27; "
                "stack/macos-app/folder-structures/presentation/viewmodels.toml:27",
        "note": "the macOS window rows use the same {Screen}Route/{Screen}Screen pair",
    },
)


class _DeclSnippet:
    __slots__ = ("target", "lang", "file", "line", "source_lines", "folds", "text", "key", "table", "wrong",
                 "excerpt", "context", "placeholders", "ts", "python", "base_sites")

    def __init__(self, target, lang, file, line, text, key="", table="", wrong=False,
                 excerpt=False, context="code"):
        self.target = target
        self.lang = lang
        self.file = file
        self.line = line
        self.source_lines = None
        self.folds = {}
        self.text = text
        self.key = key
        self.table = table
        self.wrong = wrong
        self.excerpt = excerpt
        self.context = context
        self.placeholders = 0
        self.base_sites = {}
        self.ts = None
        self.python = None

    def declarations(self):
        if self.lang == "typescript":
            if self.ts is None:
                self.ts = _DeclTsBindings(self.text, self.file)
                self.ts.location = ("template", "%s:%d (%s)" % (self.file, self.line, self.target))
                for declaration in self.ts.declarations():
                    declaration.file = self.file
                    declaration.line = self.line_at(self.ts.tokens.pos[declaration.ts_sources[0].pos])
                    declaration.complete = not self.excerpt
                    declaration.excerpt = self.excerpt
            return self.ts.declarations()
        return _decl_parse(self.text, self.lang, file=self.file, python=self.python, source=self)

    def source_line(self, offset, column=0):
        for start, line in reversed(self.folds.get(offset, ())):
            if column >= start:
                return line
        if self.source_lines is not None:
            return self.source_lines[offset]
        return self.line + offset

    def line_at(self, position):
        offset = self.text.count("\n", 0, position)
        column = position - self.text.rfind("\n", 0, position) - 1
        return self.source_line(offset, column)

    def ast_line(self, row, column):
        # Python AST columns count UTF-8 bytes, not characters.
        offset = row - 1
        if offset in self.folds:
            text = self.text.split("\n")[offset]
            column = len(text.encode("utf-8")[:column].decode("utf-8"))
        return self.source_line(offset, column)


class _DeclType:
    """One declared type, merged over every code-structure snippet that declares it."""

    __slots__ = ("name", "kind", "lang", "target", "bases", "enclosing", "members", "fields",
                 "funcs", "cases", "statics", "static_funcs", "inits", "required", "defaults", "body", "start",
                 "end", "complete", "concrete", "file", "line", "excerpt", "exported", "receiver",
                 "abstract", "namespace", "ts_kinds", "ts_field_refs",
                 "ts_sources")

    def __init__(self, name, kind, lang, target):
        self.name = name
        self.kind = kind
        self.lang = lang
        self.target = target
        self.bases = set()
        self.enclosing = set()
        self.members = set()
        self.fields = set()
        self.funcs = set()
        self.cases = set()
        self.statics = set()
        self.static_funcs = set()
        self.inits = []
        self.required = set()
        self.defaults = set()
        self.body = ""
        self.start = None
        self.end = None
        self.complete = False
        self.concrete = False
        self.file = ""
        self.line = 0
        self.excerpt = False
        self.exported = True
        self.receiver = None
        self.abstract = False
        self.namespace = ""
        self.ts_kinds = {kind} if lang == "typescript" else set()
        self.ts_field_refs = set()
        self.ts_sources = []

    @property
    def qualified_name(self):
        if self.namespace and self.lang in ("swift", "kotlin"):
            return self.namespace + "." + self.name
        return self.name


def _decl_quote_is_string(lang):
    return DECLARATIONS_QUOTES.get(lang, ('"', "'"))


def _decl_rust_raw_open(text, i):
    """If text[i:] begins a Rust raw string (`r#*"`, `br#*"`, `cr#*"`), return (end_of_open, closing_delim)."""
    n = len(text)
    if i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_"):
        return None
    c = text[i]
    if c == "r":
        j = i + 1
    elif c in ("b", "c") and i + 1 < n and text[i + 1] == "r":
        j = i + 2
    else:
        return None
    hashes = 0
    while j < n and text[j] == "#":
        hashes += 1
        j += 1
    if j < n and text[j] == '"':
        return (j + 1, '"' + ("#" * hashes))
    return None


def _decl_swift_raw_open(text, i):
    """Return the opener end, closing delimiter and escape prefix for a Swift extended literal.

    A regex literal has no interpolation, so it gets no escape prefix; the scanner skips
    each of its backslash escapes instead.
    """
    n = len(text)
    if text[i] != "#":
        return None
    j = i
    hashes = 0
    while j < n and text[j] == "#":
        hashes += 1
        j += 1
    if j >= n or text[j] not in {'"', "/"}:
        return None
    if text[j] == "/":
        return (j + 1, "/" + ("#" * hashes), None)
    if text.startswith('"""', j):
        return (j + 3, '"""' + ("#" * hashes), "\\" + ("#" * hashes))
    return (j + 1, text[j] + ("#" * hashes), "\\" + ("#" * hashes))


_DECL_CHAR_LITERAL_RE = re.compile(
    r"'\\(?:x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4}|u\{[0-9a-fA-F_]+\}|[^\n])'|'[^'\\\n]'"
)
_DECL_BLOCK_DELIMITER = re.compile(r"/\*|\*/")
_DECL_TS_REGEX = re.compile(
    r"/(?:\\[^\r\n\u2028\u2029]|\[(?:\\[^\r\n\u2028\u2029]|[^\]\\\r\n\u2028\u2029])*\]"
    r"|[^/\\[\r\n\u2028\u2029])+/[a-zA-Z]*"
)
# Python uses XID_Start / XID_Continue. ECMAScript uses the unnormalised
# ID properties (including Other_ID_Start) plus $, _ and the two join controls.
_DECL_CONTINUE = "".join(c for c in map(chr, range(sys.maxunicode + 1))
                         if not c.isalnum() and ("a" + c).isidentifier())
_DECL_START = "".join(c for c in _DECL_CONTINUE if c.isidentifier())
_DECL_WORD = r"[\w" + _DECL_CONTINUE + "]"
_DECL_IDENTIFIER = r"(?:[^\W\d]|[" + _DECL_START + "])" + _DECL_WORD + "*"
_DECL_TYPE_NAME = "[A-Z]" + _DECL_WORD + "*"
_DECL_TS_OTHER_START = "\u1885\u1886\u2118\u212e\u309b\u309c"
_DECL_TS_OTHER_CONTINUE = "\u00b7\u0387\u1369\u136a\u136b\u136c\u136d\u136e\u136f\u1370\u1371\u19da\u200c\u200d\u30fb\uff65"
_DECL_TS_CONTINUE = _DECL_CONTINUE + _DECL_TS_OTHER_START + _DECL_TS_OTHER_CONTINUE
_DECL_TS_WORD = re.compile(r"[\w$" + _DECL_TS_CONTINUE + "]+")
_DECL_TS_IDENTIFIER = r"(?:[^\W\d]|[$" + _DECL_TS_OTHER_START + r"])[\w$" + _DECL_TS_CONTINUE + "]*"
_DECL_TS_TYPE_NAME = r"\$*[A-Z][\w$" + _DECL_TS_CONTINUE + "]*"
_DECL_TS_EXTENDS = re.compile(r"(?<![\w$])extends(?![\w$])")
_DECL_TS_NUMBER = re.compile(
    r"0(?:[xX][\da-fA-F](?:_?[\da-fA-F])*|[bB][01](?:_?[01])*|[oO][0-7](?:_?[0-7])*)n?"
    r"|(?:\d(?:_?\d)*(?:\.(?:\d(?:_?\d)*)?)?|\.\d(?:_?\d)*)(?:[eE][+-]?\d(?:_?\d)*)?n?"
)
_DECL_TS_LINE_BREAK = re.compile(r"[\r\n\u2028\u2029]")
_DECL_TS_QUESTION_OPERATOR = re.compile(r"\?(?:\?|\.(?![0-9]))")  # x?.5:y starts a conditional.
_DECL_TS_REGEX_AFTER = frozenset("([,{;:!=?&|+-*%^~<>/") | {
    "return", "case", "throw", "typeof", "instanceof", "void", "delete", "in",
    "yield", "await", "else", "do", "export", "default", "=>", "...",
}
_DECL_TS_BODIES = {"function", "class", "interface", "enum", "namespace"}
_DECL_TS_NON_PARAMETER_WORDS = frozenset(
    "break case catch class const continue debugger default delete do else export extends false "
    "finally for function if import in instanceof new null return super switch throw true try typeof "
    "var void while with".split()
)
_DECL_TS_STATEMENT_KEYS = {
    "return", "throw", "new", "class", "delete", "super", "try", "catch", "finally",
    "while", "do", "for", "switch", "break", "continue", "debugger", "let", "var",
}
_DECL_TS_EXPRESSION_PREFIX = frozenset("=([,:?!~&|+*/%^<>-") | {
    "=>", "return", "throw", "void", "typeof", "delete", "await", "yield",
    "new", "in", "instanceof", "case", "...",
}
# After these, as and satisfies name a type instead of asserting a value.
_DECL_TS_TYPE_OPERATORS = frozenset({"is-predicate", "keyof", "readonly", "extends", "infer", "unique",
                                     "as", "satisfies"})
# A type operator takes the next word as its operand, so that word is never
# the subject of a predicate.
_DECL_TS_PREFIX_OPERATORS = frozenset({"typeof", "keyof", "unique", "readonly", "infer"})


class _DeclTsScope:
    """Slash and declaration context inside one pair of delimiters."""

    __slots__ = ("after_close", "in_for", "body", "asi_decl", "var_decl", "signature_angles",
                 "type_expr", "angles", "bare_angles", "type_group", "conditionals", "type_suffix",
                 "requires_signature", "generic_params", "statements", "switch_block", "case_clause",
                 "method_params", "param_head", "class_head", "member_body", "class_method_return",
                 "computed_name", "generic_method", "decorator_generic", "member_has_type", "outer_classes",
                 "pattern_kind", "pattern_owner", "pattern_stage", "pattern_questions")

    def __init__(self, after_close=";", parent=None, opener=None, *, in_for=False):
        self.after_close = after_close
        self.type_expr = bool(parent and parent.in_type)
        self.type_group = opener if parent and (parent.in_type or parent.angles or parent.bare_angles) else None
        self.bare_angles = "nested" if parent and parent.bare_angles else None
        self.conditionals = {}
        self.requires_signature = None
        self.param_head = "start"
        self._pattern_clear()
        self.method_params = self.class_method_return = False
        self.class_head = self.member_body = self.computed_name = self.generic_method = False
        self.decorator_generic = self.member_has_type = False
        self.outer_classes = []
        self.statements = parent is None
        self.switch_block = False
        self.case_clause = 0
        self.generic_params = {}
        self.type_suffix = None
        self.in_for = in_for
        self.body = self.var_decl = None
        self.asi_decl = False
        self.angles = self.signature_angles = 0

    @property
    def pending_decl(self):
        return self.asi_decl or self.var_decl in {"binding", "type"}

    @property
    def in_type(self):
        return self.type_expr or self.var_decl == "type"

    def end_type(self):
        self.conditionals.clear()
        self.generic_params.clear()
        self.type_suffix = None
        self.type_expr = False
        self.angles = 0
        self.bare_angles = None

    def parameter_token(self, token, name):
        """Track whether this parenthesized group could be a function type's parameters."""
        head = self.param_head
        if head == "invalid":
            return
        if head in {"start", "rest"}:
            if name and name not in _DECL_TS_NON_PARAMETER_WORDS:
                self.param_head = "name"
            elif token in {"{", "["}:
                self.param_head = "pattern"
                return "obj" if token == "{" else "arr"
            elif head == "start" and token == "...":
                self.param_head = "rest"
            elif head != "start" or token != ")":
                self.param_head = "invalid"
        elif token == ",":
            self.param_head = "start"
        elif head in {"name", "pattern"} and token == "?":
            self.param_head = "optional"
        elif token == ":":
            self.param_head = "type"
        elif head != "type" and token != ")":
            self.param_head = "invalid"

    def pattern_init(self, kind, owner):
        self.pattern_kind = kind
        self.pattern_owner = owner
        self.pattern_stage = "in" if kind.startswith("in-") else "start"
        if kind == "in-index":
            self.pattern_stage = "index-start"
        self.pattern_questions = 0

    def _pattern_clear(self):
        self.pattern_kind = self.pattern_owner = self.pattern_stage = None
        self.pattern_questions = 0

    def _pattern_fail(self):
        # The contents can still be a parenthesized type, e.g. ({x: void}).
        self.pattern_owner.param_head = "invalid"
        self._pattern_clear()

    def pattern_token(self, token, name, number, *, method_return=False, type_prefix=False, newline=False):
        """Consume a potential binding element and return the kind of a nested delimiter."""
        if self.pattern_owner.param_head == "invalid":
            self._pattern_clear()
            return
        kind, stage = self.pattern_kind, self.pattern_stage
        nested = token in {"(", "[", "{"}
        if kind in {"expression", "key-expression"}:
            return kind if nested else None
        in_group = kind.startswith("in-")
        if kind == "computed" or in_group:
            active = in_group or stage.startswith("in") or stage == "assertion"
            after_value = stage in {"in-type-prefix", "in-operand", "in-paren-end", "in-constructor-end", "in-unary"}
            starts_operand = stage in {"in", "index-start", "in-question", "in-unary", "in-new", "in-arrow"}
            if stage == "method-end" and token not in {",", "}"}:
                self._pattern_fail()
                return
            if stage == "method-return":
                # A type literal can precede the method body. A bodyless member
                # followed by a comma on the same line belongs to an object type.
                if token == "{" and not type_prefix:
                    self.pattern_stage = "method-end"
                elif token == "," and not self.angles:
                    if newline:
                        self.pattern_stage = "in"
                    else:
                        self._pattern_fail()
                elif token == ";":
                    self.pattern_stage = "method-end"
                elif token == "?":
                    self.pattern_questions += 1
                elif token == ":" and self.pattern_questions:
                    self.pattern_questions -= 1
                elif token == ":" or (token == "}" and self.pattern_questions):
                    self._pattern_fail()
                return "key-expression" if nested else None
            if after_value and name in {"as", "satisfies"}:
                stage = "assertion"
            if stage == "assertion" and token not in {"]", ")", "}", ";"} and (token not in {",", ":"} or self.angles):
                self.pattern_stage = "assertion"
                return "key-expression" if nested else None
            # A member named new can also take a return type before its body.
            if (kind == "in-object" and token == ":"
                    and (stage == "in-paren-end" or (stage == "in-constructor-end" and method_return))):
                if method_return:
                    self.pattern_stage = "method-return"
                else:
                    self._pattern_fail()
                return
            if ((after_value and name == "extends")
                    or (stage == "in-type-prefix" and (number or token in {"{", "'", '"'}
                        or (name and name not in {"as", "satisfies", "in", "instanceof"})))
                    or (token == "=>" and (stage == "in-constructor-end" or (kind == "computed" and stage == "in-paren-end")))
                    or (token == ";" or (token in {"]", ")", "}"} and self.pattern_questions))
                    or (kind == "computed" and stage == "start" and token == "]")
                    or (stage == "index-start" and token == "]")
                    or (kind in {"computed", "in-array", "in-index"} and token == ":"
                        and (not self.pattern_questions or stage == "in-question"))):
                self._pattern_fail()
                return
            if token == "?":
                self.pattern_questions += 1
            elif token == ":" and self.pattern_questions:
                self.pattern_questions -= 1
            if nested:
                if not active:
                    self.pattern_stage = "key"
                    return "key-expression"
                self.pattern_stage = "in-paren-end" if token == "(" else "in-operand"
                # A function or method body, including one of a method named new.
                if token == "{" and stage in {"in-paren-end", "in-constructor-end", "in-arrow"}:
                    return "key-expression"
                if token == "(" and stage == "in-new":
                    self.pattern_stage = "in-constructor-end"
                if token == "[":
                    return "in-index" if after_value and stage != "in-unary" else "in-array"
                return "in-paren" if token == "(" else "in-object"
            if kind == "computed" and stage == "start" and name:
                self.pattern_stage = "first-name"
            elif (stage == "first-name" or (active and after_value)) and name == "in":
                self.pattern_stage = "in"
            elif ((after_value and token in {"|", "&"})
                  or (starts_operand and token in {"+", "-", "~", "!", "..."})
                  or (active and token in {",", ":"})):
                self.pattern_stage = "in"
            elif active and token == "?":
                self.pattern_stage = "in-question"
            elif starts_operand and stage != "in-unary" and name in {"keyof", "readonly", "unique", "infer"}:
                self.pattern_stage = "in-type-prefix"
            elif active and name == "new" and stage != "in-member":
                self.pattern_stage = "in-new"
            elif active and token == "=>":
                self.pattern_stage = "in-arrow"
            elif starts_operand and stage != "in-unary" and name in {"await", "yield", "typeof", "void", "delete"}:
                self.pattern_stage = "in-unary"
            elif starts_operand and (name or number or token in {"'", '"', "`"}):
                self.pattern_stage = "in-operand"
            elif after_value and token == ".":
                self.pattern_stage = "in-member"
            elif stage == "in-member" and name:
                self.pattern_stage = "in-operand"
            else:
                self.pattern_stage = "in-expression" if active else "key"
            return
        close = "}" if kind == "obj" else "]"
        if stage in {"initializer", "default"} and (token not in {",", close} or (token == "," and self.angles)):
            self.pattern_stage = "default"
            return "expression" if nested else None
        if token == close and stage in {"start", "key", "bound", "rest-bound", "default"}:
            return
        if token == "," and (stage in {"key", "bound", "rest-bound", "default"}
                             or (stage == "start" and kind == "arr")):
            self.pattern_stage = "start"
        elif token == "=" and stage in {"key", "bound"}:
            self.pattern_stage = "initializer"
        elif token == ":" and stage in {"key", "colon"}:
            self.pattern_stage = "target"
        elif stage == "start" and token == "...":
            self.pattern_stage = "rest"
        elif kind == "obj" and stage == "start":
            if name:
                self.pattern_stage = "key"
            elif number or token in {"'", '"', "["}:
                self.pattern_stage = "colon"
                if token == "[":
                    return "computed"
            else:
                self._pattern_fail()
        elif stage in {"target", "rest"} or (kind == "arr" and stage == "start"):
            self.pattern_stage = "rest-bound" if stage == "rest" else "bound"
            if name and name not in _DECL_TS_NON_PARAMETER_WORDS:
                return
            if token in {"{", "["} and (stage != "rest" or kind == "arr"):
                return "obj" if token == "{" else "arr"
            self._pattern_fail()
        else:
            self._pattern_fail()


def _decl_scan_strings_and_comments(text, lang, *, mask_strings=False, strip_comments=False,
                                    declaration_tokens=False, literals=None):
    """Mask strings and/or comments while preserving newlines and source offsets."""
    quotes = _decl_quote_is_string(lang)
    out = list(text)
    i, n = 0, len(text)
    quote = None
    quote_start = None
    triple = None
    raw_end = None
    raw_esc = None
    # An interpolation suspends its enclosing string and any enclosing expression.
    interp_stack = []
    opener = closer = None
    depth = 0
    ts_previous = ";"
    ts_stack = [_DeclTsScope()] if lang == "typescript" else []
    ts_token_end = 0
    ts_name_end = -1
    ts_label = False
    ts_method_key = False
    ts_string_key = False
    ts_word_prefix = None
    ts_member_key = None
    ts_method_name_end = ts_method_params_end = -1
    ts_bad_params_end = -1
    ts_predicate_subject_end = -1
    ts_infer_name_end = -1

    def value_expression():
        # A value inside a nested delimiter rules out its enclosing candidate.
        for frame in reversed(ts_stack):
            if frame.pattern_owner and frame.pattern_owner.param_head == "pattern":
                # Computed property names can contain expressions even in a grouped
                # type. A binding-only form, such as a default, requires a signature.
                if frame.pattern_kind not in {"computed", "key-expression"} and not frame.pattern_kind.startswith("in-"):
                    owner = frame.pattern_owner
                    owner.requires_signature = owner.requires_signature or "parameters"
                break
            nested = frame.bare_angles == "nested"
            frame.end_type()
            if not nested:
                break
            frame.type_group = None

    def blank(start, end):
        if mask_strings:
            for k in range(start, min(end, n)):
                if text[k] != "\n":
                    out[k] = " "

    while i < n:
        if lang == "swift" and (quote or triple or raw_esc):
            interpolation = (raw_esc or "\\") + "("
        elif (lang == "kotlin" and (quote or triple)) or (lang == "typescript" and quote == "`"):
            interpolation = "${"
        else:
            interpolation = None
        if interpolation and text.startswith(interpolation, i):
            interp_stack.append((quote, triple, raw_end, raw_esc, opener, closer, depth))
            quote = triple = raw_end = raw_esc = None
            opener, closer = ("(", ")") if lang == "swift" else ("{", "}")
            depth = 1
            if lang == "typescript":
                parent = ts_stack[-1]
                child = _DeclTsScope("literal", parent, "template-expr")
                if parent.pattern_kind:
                    if parent.pattern_stage in {"assertion", "method-return"}:
                        child.pattern_init("key-expression", parent.pattern_owner)
                    elif parent.pattern_kind.startswith("in-") or parent.pattern_stage.startswith("in"):
                        child.pattern_init("in-template", parent.pattern_owner)
                    elif parent.pattern_kind in {"computed", "key-expression"}:
                        child.pattern_init("key-expression", parent.pattern_owner)
                    else:
                        child.pattern_init("expression", parent.pattern_owner)
                ts_stack.append(child)
                ts_previous = "("
            blank(i, i + len(interpolation))
            i += len(interpolation)
            continue
        if raw_end is not None:
            if raw_esc and text.startswith(raw_esc, i):
                after = i + len(raw_esc)
                end_esc = min(after + 1, n)
                blank(i, end_esc)
                i = end_esc
                continue
            if raw_end[0] == "/" and text[i] == "\\":
                # A Swift regex literal takes no interpolation, but a backslash still
                # escapes the next character, an escaped closing delimiter included.
                end_esc = min(i + 2, n)
                blank(i, end_esc)
                i = end_esc
                continue
            if text.startswith(raw_end, i):
                blank(i, i + len(raw_end))
                i += len(raw_end)
                raw_end = None
                raw_esc = None
                continue
            blank(i, i + 1)
            i += 1
            continue
        if triple:
            if lang not in ("kotlin", "goose") and text[i] == "\\":
                blank(i, i + 2)
                i += 2
                continue
            if text.startswith(triple, i):
                if lang == "kotlin" and triple == '"""':
                    while text.startswith('""""', i):
                        blank(i, i + 1)
                        i += 1
                blank(i, i + len(triple))
                i += len(triple)
                triple = None
                continue
            blank(i, i + 1)
            i += 1
            continue
        if quote:
            if text[i] == "\\":
                blank(i, i + 2)
                i += 2
                continue
            if text[i] == quote:
                blank(i, i + 1)
                if lang == "typescript":
                    if quote != "`" and ts_previous == "module" and ts_stack[-1].body:
                        ts_stack[-1].asi_decl = True
                    specifier = quote != "`" and ts_previous in {"import", "from"}
                    if declaration_tokens and not interp_stack:
                        if literals is not None:
                            literals[i] = text[quote_start + 1:i] if quote_start is not None else None
                        # Preserve a completed operand even when its contents are masked.
                        out[i] = "0"
                    ts_previous = "module-specifier" if specifier else "literal"
                    ts_token_end = i + 1
                    if ts_string_key:
                        ts_method_name_end = ts_token_end
                    ts_string_key = False
                quote = None
                i += 1
                continue
            blank(i, i + 1)
            i += 1
            continue

        # Not inside a string token (either top-level or inside an interpolation expression).
        if lang == "rust":
            raw = _decl_rust_raw_open(text, i)
            if raw is not None:
                open_end, raw_end = raw
                raw_esc = None
                blank(i, open_end)
                i = open_end
                continue
        elif lang == "swift":
            raw = _decl_swift_raw_open(text, i)
            if raw is not None:
                open_end, raw_end, raw_esc = raw
                blank(i, open_end)
                i = open_end
                continue
        if lang in ("rust", "kotlin") and text[i] == "'":
            cm = _DECL_CHAR_LITERAL_RE.match(text, i)
            if cm:
                blank(i, cm.end())
                i = cm.end()
                continue
        if (lang in ("python", "kotlin", "swift", "goose") and text.startswith('"""', i)) or (
            lang == "python" and text.startswith("'''", i)
        ):
            triple = text[i:i + 3]
            blank(i, i + 3)
            i += 3
            continue
        if lang == "python":
            if text[i] == "#":
                while i < n and text[i] != "\n":
                    if strip_comments or interp_stack:
                        out[i] = " "
                    i += 1
                continue
        else:
            if text.startswith("//", i):
                while i < n and text[i] != "\n":
                    if strip_comments or interp_stack:
                        out[i] = " "
                    i += 1
                continue
            if text.startswith("/*", i):
                if lang in ("rust", "kotlin", "swift", "goose"):
                    comment_depth, end_c = 1, n
                    for delimiter in _DECL_BLOCK_DELIMITER.finditer(text, i + 2):
                        comment_depth += 1 if delimiter.group() == "/*" else -1
                        if comment_depth == 0:
                            end_c = delimiter.end()
                            break
                else:
                    j = text.find("*/", i + 2)
                    end_c = n if j < 0 else j + 2
                if strip_comments or (mask_strings and interp_stack):
                    for k in range(i, end_c):
                        if text[k] != "\n":
                            out[k] = " "
                i = end_c
                continue
        end = i + 1
        if lang == "typescript" and not text[i].isspace():
            scope = ts_stack[-1]
            newline = _DECL_TS_LINE_BREAK.search(text, ts_token_end, i) is not None
            number = _DECL_TS_NUMBER.match(text, i)
            word = None if number else _DECL_TS_WORD.match(text, i)
            asserts_subject = (ts_previous == "asserts" and ts_predicate_subject_end == ts_token_end
                               and (scope.in_type or scope.bare_angles or scope.pending_decl or scope.body
                                    or scope.class_method_return))
            # Only a complete operand takes an assertion. In an operand position,
            # including the one after a type operator, as is a type or binding name.
            as_word = (word is not None and word.group() in {"as", "satisfies"}
                       and ts_previous not in {".", "#"} and not asserts_subject)
            as_operator = (as_word and ts_previous not in _DECL_TS_REGEX_AFTER
                           and ts_previous not in _DECL_TS_TYPE_OPERATORS)
            as_name = as_word and not as_operator
            # A type/signature can continue on another line. Once a fresh
            # statement starts, its operands must get ordinary division rules.
            c = text[i]
            child_pattern = None
            name = word.group() if word else None
            # Only the question mark right after a member key marks an optional member.
            optional_member = False
            # A line break ends a member that has no type, like a separator does.
            # A key or an index signature on the next line then starts another member.
            next_member = newline and (word is not None or number is not None or c in "['\"")
            # A void, await or yield type can end a member before a line break. A
            # conditional extends and a predicate is must stay on the line of their operand,
            # so either word starts the next member there, unless it continues an
            # infer constraint or an asserts predicate, which may span lines.
            key_start = scope.type_group == "{" and not scope.angles and (
                ts_previous in {"{", ",", ";"} or ts_member_key in {"get", "set", "readonly"}
                or (next_member and (ts_member_key is not None or scope.type_suffix == "optional-member"))
                or (newline and (ts_previous not in _DECL_TS_REGEX_AFTER or ts_previous in {"void", "await", "yield"})
                    and not (name == "is" and ts_previous == "predicate-subject")
                    and not (name == "extends" and ts_infer_name_end == ts_token_end)
                    and ts_previous not in {"typeof", "keyof", "readonly", "extends", "is-predicate", "infer", "unique", "abstract"})
            )
            # A parenthesis at the start of a member opens a call signature.
            member_signature = scope.type_group == "{" and not scope.angles and (
                ts_method_key or key_start or scope.type_suffix in {"optional", "optional-member"})
            parameter_list = None
            if c == "(" and (scope.type_suffix == "member-head" or member_signature):
                parameter_list = "member-parameters"
            elif c == "(" and (scope.type_suffix == "function-head" or ts_word_prefix == "new"):
                parameter_list = "parameters"
            if scope.type_suffix:
                expected, scope.type_suffix = scope.type_suffix, None
                if expected in {"optional", "optional-member"}:
                    if (c not in ":,)]};" and not (scope.type_group == "{" and c in "(<")
                            and not (expected == "optional-member" and next_member)):
                        value_expression()
                elif expected == "type-parameter":
                    if not word:
                        value_expression()
                elif expected in {"member-head", "function-head"}:
                    if c != "(":
                        value_expression()
                elif expected in {"member-parameters", "parameters"}:
                    # A member signature without a return type can also end at a line
                    # break, before the next member or a call signature.
                    if not ((expected == "parameters" and text.startswith("=>", i))
                            or (expected == "member-parameters"
                                and (c in ":;,}" or next_member or (newline and c in "(<")))):
                        value_expression()
                elif expected == "number":
                    if not number:
                        value_expression()
                elif (word.group() if word else c) != expected:
                    value_expression()
            pending_decl = scope.pending_decl
            if (newline and ts_previous not in _DECL_TS_REGEX_AFTER
                    and not (ts_previous == "import-require" and text[i] == "(")
                    and ts_previous not in {"as", "satisfies", "readonly", "keyof", "typeof", "infer",
                                            "extends", "is-predicate", "type-parameters"}
                    and not (scope.bare_angles and (scope.type_group == "{"
                             or (ts_previous in {"new", "import"} and c == "(")
                             or (ts_previous == "abstract" and word and word.group() == "new")))
                    and ((word and word.group() not in {"extends", "as", "satisfies"}) or number
                         or text[i] in "({[\"'`!+-~")):
                if pending_decl and (not scope.angles or scope.bare_angles):
                    scope.asi_decl = False
                    scope.body = None
                    scope.signature_angles = 0
                    ts_previous = ";"
                if scope.bare_angles:
                    value_expression()
                if not scope.angles or (word and word.group() in {"const", "let", "var", "type", "import", "export"}):
                    scope.end_type()
                    continues_initializer = scope.var_decl == "initializer" and text[i] in "([.+-`"
                    if scope.var_decl != "name" and not continues_initializer:
                        scope.var_decl = None
            asi_regex = newline and (pending_decl or ts_previous in {
                "module-specifier", "export-list", "asi-stmt", "jump",
            })
            if text[i] == "/" and (ts_previous in _DECL_TS_REGEX_AFTER or asi_regex):
                regex = _DECL_TS_REGEX.match(text, i)
                if regex:
                    if scope.pattern_kind:
                        scope.pattern_token("regex", None, None)
                    if scope.asi_decl:
                        scope.asi_decl = False
                        scope.body = None
                    if newline and scope.var_decl != "initializer":
                        scope.var_decl = None
                    value_expression()
                    blank(i, regex.end())
                    if declaration_tokens and not interp_stack:
                        out[regex.end() - 1] = "0"
                    ts_previous = "literal"
                    ts_label = False
                    ts_token_end = i = regex.end()
                    continue
            statement_colon = False
            ternary_question = c == "?" and text[i-1:i] != "?" and not _DECL_TS_QUESTION_OPERATOR.match(text, i)
            if scope.case_clause and ternary_question:
                scope.case_clause += 1
            if c == ":":
                if scope.case_clause:
                    scope.case_clause -= 1
                    statement_colon = not scope.case_clause
                else:
                    statement_colon = ts_label and scope.statements
                if declaration_tokens and statement_colon and not interp_stack:
                    # A switch arm or label introduces a statement, never an object type.
                    if text.startswith("{", _DECL_SPACE.match(text, i + 1).end()):
                        out[i] = ";"
            ts_label = False
            if scope.bare_angles:
                # A generic function nested in the type can have parameter defaults.
                # An assignment at the candidate's outermost angle is a value operator.
                outer_angle = scope.angles == 1 and scope.bare_angles != "nested"
                assignment = c == "=" and not text.startswith("=>", i) and (not scope.angles or outer_angle)
                call = c == "(" and not (scope.type_group == "{" and (ts_method_key or key_start)) and (
                    ts_previous in {")", "]", "literal", "non-null"}
                    or (ts_previous == "type-arguments" and not parameter_list)
                    or (ts_name_end == ts_token_end and ts_previous not in
                        {"import", "new", "extends", "keyof", "typeof", "readonly", "is-predicate"}
                        and not (scope.type_group == "mapped-key" and ts_previous in {"in", "as"}))
                )
                access = c == "." and not number and ts_previous in {")", "]", "literal", "type-arguments", "import"}
                spread = scope.type_group == "{" and text.startswith("...", i)
                type_prefix = ts_previous in {
                    ":", "|", "&", "=", "?", "=>", "extends", "is-predicate", "keyof", "readonly", "(", "[", "<", ",",
                } or (scope.type_group == "mapped-key" and ts_previous in {"in", "as"})
                tagged = c == "`" and (key_start or not type_prefix)
                bad_member = ts_member_key is not None and not (
                    c in ":?(<" or (ts_member_key not in _DECL_TS_STATEMENT_KEYS and (c in ",;}" or next_member))
                    or (ts_member_key in {"get", "set", "readonly"} and (word or number or c in "['\""))
                    or (ts_member_key == "abstract" and name == "new")
                )
                adjacent_words = (scope.type_group == "{" and not newline and ts_word_prefix and name
                                  and ts_word_prefix not in {"abstract", "get", "set", "readonly", "keyof", "typeof",
                                                             "unique", "infer", "asserts", "extends", "is", "in", "as"}
                                  and name not in {"extends", "is", "in", "as"})
                keyword_operand = ((ts_word_prefix == "typeof" and not name)
                                   or (scope.type_group == "{" and ts_word_prefix in _DECL_TS_STATEMENT_KEYS
                                       and c not in ":?(<")
                                   or (ts_word_prefix == "new" and c not in "<("
                                       and not (scope.type_group == "[" and c in ":?"))
                                   or (not key_start and ts_word_prefix in {"await", "yield"} and c == "[")
                                   or (ts_word_prefix == "yield" and c == "*")
                                   or (not key_start and ts_word_prefix in {"void", "await", "yield"}
                                       and (c in "{(`'\"" or number or (name and name not in {"extends", "is"})))
                                   # An operand after a type named as shows that it was an assertion.
                                   or (not key_start and ts_word_prefix == "as-name"
                                       and (c in "{(`'\"" or number
                                            or (name and name not in {"extends", "is", "in", "as", "satisfies"}))))
                keyword = (not key_start and ts_previous not in {".", "#"} and (
                    name in {"delete", "class", "super", "debugger"}
                    or (as_operator and scope.type_group != "mapped-key")))
                generic_signature = ("member-head" if member_signature else
                                     "function-head" if type_prefix or ts_word_prefix == "new" else None)
                ts_word_prefix = (("as-name" if as_name else name)
                                  if not asserts_subject and not key_start and ts_previous not in {".", "#"} else None)
                optional_member = c == "?" and ts_method_key
                ts_method_key = ((key_start and (word is not None or number is not None or c in "'\""))
                                 or (c == "]" and scope.type_group == "mapped-key"))
                ts_member_key = (name or "") if key_start and ts_method_key else None
                if scope.type_group == "(" and c == ";":
                    value_expression()
                if scope.after_close == "import-call":
                    # An import type takes a literal specifier and an optional attributes object.
                    if scope.param_head == "start" and c in "\"'":
                        scope.param_head = "after-specifier"
                    elif scope.param_head == "after-specifier" and c == ",":
                        scope.param_head = "options"
                    elif scope.param_head == "options" and c == "{":
                        scope.param_head = "after-options"
                    elif scope.param_head not in {"after-specifier", "options", "after-options"} or c != ")":
                        value_expression()
                elif scope.type_group == "import-options":
                    if not ((ts_previous == "{" and name == "with")
                            or (ts_previous == "with" and c == ":")
                            or (ts_previous == ":" and c == "{")
                            or (ts_previous == "import-attributes" and c in ",}")
                            or (ts_previous == "," and c == "}")):
                        value_expression()
                elif scope.pattern_kind:
                    token = c
                    if text.startswith("...", i):
                        token = "..."
                    elif text.startswith("=>", i):
                        token = "=>"
                    elif c == "?" and not ternary_question:
                        token = "operator"
                    child_pattern = scope.pattern_token(
                        token, name, number, method_return=ts_method_params_end == ts_token_end,
                        type_prefix=type_prefix, newline=newline)
                elif scope.type_group == "(" and not scope.angles:
                    child_pattern = scope.parameter_token("..." if text.startswith("...", i) else c, name)
                    if c == ",":
                        scope.requires_signature = scope.requires_signature or "parameters"
                    if scope.param_head == "invalid" and scope.requires_signature:
                        value_expression()
                empty_member = scope.type_group == "{" and not scope.angles and (
                    (ts_previous in {"{", ",", ";"} and c in "{;")
                    or (text[ts_token_end-1:ts_token_end] == ":" and c in ";,}"))
                unbalanced = scope.bare_angles == "nested" and scope.angles and c in ")]}"
                post_generic_operand = (ts_previous == "type-arguments" and (word or number or c in "'\"`")
                                        and name not in {"extends", "is", "in", "as"}
                                        and not (key_start and newline))
                duplicate_colon = False
                if scope.type_group == "{" and not scope.angles and scope.pattern_kind not in {"obj", "arr"}:
                    if c in ",;" or (key_start and (word or number or c in "'\"[(<")):
                        scope.member_has_type = False
                    if c == ":" and scope.conditionals.get(0, [])[-1:] != [":"]:
                        duplicate_colon = scope.member_has_type
                        scope.member_has_type = True
                # A member cannot start with a brace, and a complete member type cannot
                # be followed by one: that brace is the body of an object literal method.
                method_body = scope.type_group == "{" and not scope.angles and c == "{" and (
                    key_start or (scope.member_has_type and not type_prefix))
                invalid_member = scope.pattern_kind not in {"obj", "arr"} and (
                    bad_member or adjacent_words or empty_member or method_body
                    or (scope.type_group == "{" and not newline and ts_previous == ")" and (word or number or c in "'\"`")))
                if (assignment or call or access or spread or tagged or keyword_operand or keyword or invalid_member
                        or unbalanced or post_generic_operand or duplicate_colon
                        or c in "!~#" or text.startswith("==", i)
                        or (text.startswith("=>", i) and (ts_previous != ")" or ts_bad_params_end == ts_token_end))
                        or (c == "," and scope.type_group in {"indexed", "mapped-key", "template-expr"}
                            and not scope.angles)
                        or (c == "{" and ts_previous == ")") or (c == ">" and not scope.angles)):
                    value_expression()
            else:
                generic_signature = False
                ts_method_key = False
                ts_word_prefix = None
                ts_member_key = None
            conditional = scope.conditionals.get(scope.angles)
            if text.startswith("??", i):
                value_expression()
            elif c == "?" and conditional and conditional[-1] == "?":
                conditional[-1] = ":"
            elif c == ":" and conditional and conditional[-1] == ":":
                conditional.pop()
            elif c in "?:" and not scope.pattern_kind:
                if not scope.type_group and not scope.angles:
                    scope.end_type()
                elif c == "?" and scope.bare_angles:
                    scope.type_suffix = "optional-member" if optional_member else "optional"
            elif c == ",":
                scope.conditionals.pop(scope.angles, None)
            if text[i] == ";":
                scope.var_decl = None
                scope.in_for = False
                member_sep = scope.type_group == "{" and scope.bare_angles == "nested"
                scope.end_type()
                if member_sep:
                    scope.bare_angles = "nested"
            elif c in "+-" and scope.type_group == "{" and ts_previous in {"{", "]"}:
                scope.type_suffix = "readonly" if ts_previous == "{" else "?"
            elif c == "-" and (scope.angles or scope.type_group) and not text.startswith("--", i) and (
                    ts_previous in {"(", "[", "<", ",", "|", "&", "?", ":", "=", "=>", "extends", "is-predicate"}
                    or (scope.type_group == "mapped-key" and ts_previous in {"in", "as"})):
                scope.type_suffix = "number"
            elif c in "/%+-*^" or text.startswith(("&&", "||", "<="), i):
                value_expression()
            elif text[i] in ",=" and not text.startswith("=>", i):
                if not scope.angles and not scope.bare_angles:
                    scope.end_type()
                if scope.var_decl and (not scope.angles or scope.bare_angles):
                    scope.var_decl = "name" if text[i] == "," else "initializer"
            method_start = scope.member_body and (ts_previous in {
                "{", "}", ";", ",", "*", "#", "public", "protected", "private", "override", "static",
                "async", "async-expression", "get", "set", "abstract", "declare", "readonly", "decorator", "accessor",
            } or (ts_previous == "literal" and text[ts_token_end-1:ts_token_end] == "}")
                or (newline and ts_previous not in _DECL_TS_REGEX_AFTER))
            if text[i] in quotes:
                ts_string_key = method_start and c != "`"
            elif number:
                ts_previous = "literal"
                end = number.end()
                if method_start:
                    ts_method_name_end = end
            elif word:
                end = word.end()
                value = "predicate-subject" if asserts_subject else word.group()
                predicate = (value == "is" and (not newline or ts_previous == "predicate-subject")
                             and ts_predicate_subject_end == ts_token_end)
                if ts_previous in {":", "=>", "asserts"} and value not in _DECL_TS_PREFIX_OPERATORS:
                    ts_predicate_subject_end = end
                if ts_previous == "infer":
                    ts_infer_name_end = end
                ts_name_end = end
                if method_start:
                    ts_method_name_end = end
                if ts_previous == "module-specifier" and value in {"with", "assert"}:
                    value = "module-attr"
                elif ts_previous == "export" and value == "as":
                    value = "export-as"
                elif ts_previous == "export-as" and value == "namespace":
                    value = "export-namespace"
                elif as_name:
                    value = "as-name"
                restricted_break = newline and ts_previous in {"return", "yield"}
                ts_label = (ts_previous in {";", "else", "do"} or restricted_break
                            or (newline and ts_previous not in _DECL_TS_REGEX_AFTER))
                member = ts_previous in {".", "#"}
                # A snippet may start with a switch arm, omitting the switch header.
                if not member and ((scope.switch_block and value in {"case", "default"})
                                   or (scope.statements and value == "case")):
                    scope.case_clause = 1
                if not member and value in {"let", "var"} and (ts_label or ts_previous == "export"):
                    scope.var_decl = "name"
                elif scope.var_decl == "name":
                    scope.var_decl = "binding"
                if ts_previous == "import-equals":
                    scope.asi_decl = True
                if (not member and ts_previous not in _DECL_TS_REGEX_AFTER
                        and not (scope.type_group == "{" and (newline or ts_previous in {"readonly", "get", "set"}))
                        and (value == "instanceof" or (value == "in" and scope.type_group != "mapped-key"))):
                    value_expression()
                # A completed assertion can be the LHS of a for-of loop.
                if (value == "of" and scope.in_for and scope.var_decl != "initializer" and not scope.angles
                        and ts_previous not in _DECL_TS_REGEX_AFTER
                        and ts_previous not in {"as", "satisfies", "keyof", "readonly", "typeof", "infer", "extends"}):
                    scope.end_type()
                if (not member and not key_start and value == "extends"
                        and (scope.type_expr or scope.angles or scope.bare_angles)):
                    scope.conditionals.setdefault(scope.angles, []).append("?")
                if not member and value in {"as", "satisfies"} and ts_previous not in _DECL_TS_REGEX_AFTER:
                    scope.type_expr = True
                if (ts_previous in {"type-declaration", "export-namespace"}
                        or (ts_previous == "declare" and value in {"function", "var", "let", "const"})):
                    scope.asi_decl = True
                if ts_previous != "." and (value in _DECL_TS_BODIES
                        or (value == "module" and (ts_label or ts_previous in {"export", "declare"}))
                        or (value == "global" and ts_previous == "declare")):
                    # Both forms open a body. Only a declaration ends a statement when it closes.
                    nested_class = scope.class_head and value == "class"
                    if nested_class:
                        scope.outer_classes.append(scope.body)
                    expression = nested_class or (not restricted_break and ts_previous in _DECL_TS_EXPRESSION_PREFIX) or (
                        ts_previous == "async-expression" and not newline)
                    scope.body = "literal" if expression else ";"
                    scope.class_head = value == "class"
                if scope.member_body == "class" and ts_previous in {"@", "decorator-dot"}:
                    ts_previous = "decorator"
                elif value == "type" and (ts_label or ts_previous in {"export", "declare"}):
                    ts_previous = "type-declaration"
                elif (value == "async" and not member and not ts_label
                      and ts_previous not in {"export", "default", "else", "do"}):
                    ts_previous = "async-expression"
                elif value == "await" and ts_previous == "for":
                    ts_previous = "for await"
                elif ts_previous == "function" and scope.asi_decl:
                    ts_previous = "signature-name"
                elif member:
                    ts_previous = "member"
                elif ts_previous == "import":
                    ts_previous = "import-name"
                elif ts_previous == "import-equals" and value == "require":
                    ts_previous = "import-require"
                elif predicate:
                    ts_previous = "is-predicate"
                elif (value in {"void", "await", "yield"} and (scope.type_expr or pending_decl or scope.class_method_return)
                      and ts_previous in {"as", "satisfies", "=>", ":", "=", "|", "&", "<", ",", "(", "?", "is-predicate",
                                          "keyof", "typeof", "asserts"}):
                    ts_previous = "literal"
                elif (value == "of" and scope.in_for and not scope.type_expr and scope.var_decl != "initializer"
                      and ts_previous not in _DECL_TS_REGEX_AFTER
                      and ts_previous not in {"let", "var", "const", "as", "satisfies"}):
                    scope.in_for = False
                    ts_previous = "="  # The iterable expression starts here.
                elif value == "debugger" or (ts_previous == "jump" and not newline):
                    ts_previous = "asi-stmt"
                elif value in {"break", "continue"}:
                    ts_previous = "jump"
                else:
                    # An identifier spelled "jump" is an ordinary division operand.
                    ts_previous = "literal" if value == "jump" else value
            elif text.startswith("...", i):
                end += 2
                ts_previous = "..."
            elif text.startswith(("++", "--"), i):
                end += 1
                ts_previous = "update"
            elif text.startswith("=>", i):
                end += 1
                ts_previous = "=>"
            elif text[i] == "(":
                control = ts_previous in {"if", "for", "for await", "while", "with", "switch", "catch"}
                after = "import-call" if ts_previous == "import" and scope.bare_angles else ")"
                if scope.member_body == "class" and ts_previous in {"@", "decorator"}:
                    after = "decorator"
                if control:
                    after = "switch-header" if ts_previous == "switch" else ";"
                child = _DeclTsScope(after, scope, "(", in_for=ts_previous in {"for", "for await"})
                child.requires_signature = parameter_list
                child.method_params = not control and ts_method_name_end == ts_token_end
                ts_stack.append(child)
                ts_previous = "("
            elif text[i] == "[":
                mapped = scope.type_group == "{" and (
                    ts_previous in {"{", ",", ";", "get", "set"}
                    or (ts_previous == "readonly" and not scope.member_has_type)
                    or (newline and (not scope.bare_angles or key_start))
                )
                indexed = (ts_previous in {")", "]", "literal", "type-arguments"}
                           or (ts_name_end == ts_token_end and ts_previous not in
                               {"readonly", "keyof", "extends", "in", "is-predicate", "as"}))
                group = "mapped-key" if mapped else "indexed" if indexed else "["
                child = _DeclTsScope("]", scope, group)
                child.computed_name = method_start
                ts_stack.append(child)
                ts_previous = "["
            elif text[i] == "{":
                block = ts_previous in {";", "switch-header", "else", "do", "try", "finally", "catch", "static"} or (
                    newline and ts_previous not in _DECL_TS_REGEX_AFTER)
                statement_body = ts_method_params_end == ts_token_end
                class_body = False
                after = ";" if block else "literal"
                if ts_previous in {"export", "type-declaration", "module-attr"}:
                    after = "export-list"
                # A return type can contain an object before the actual function body.
                if (scope.in_type or scope.asi_decl or scope.body or scope.class_method_return) and ts_previous in {
                    "as", "satisfies", ":", "|", "&", "<", ",", "=", "?", "extends", "=>", "readonly", "is-predicate", "keyof",
                }:
                    after = "literal"
                elif scope.body or scope.class_method_return:
                    class_body, scope.class_head = scope.class_head, False
                    statement_body = True
                    after, scope.body = scope.body or ";", None
                    scope.class_method_return = False
                    if class_body and scope.outer_classes:
                        scope.class_head, scope.body = True, scope.outer_classes.pop()
                    scope.asi_decl = False
                if scope.type_group == "import-options" and scope.bare_angles:
                    # The attributes themselves form a JS object literal, including arbitrary
                    # property values. Its expressions do not invalidate the enclosing type.
                    child = _DeclTsScope("import-attributes")
                else:
                    group = "import-options" if scope.after_close == "import-call" else "{"
                    child = _DeclTsScope(after, scope, group)
                child.switch_block = ts_previous == "switch-header"
                child.statements = after == ";" or statement_body or (ts_previous == "=>" and not child.type_group)
                child.member_body = "class" if class_body else (after == "literal" and not child.statements)
                ts_stack.append(child)
                ts_previous = ";" if child.statements else "{"
            elif text[i] in ")]}" and len(ts_stack) > 1:
                ts_previous = ts_stack.pop().after_close
                if c == ")" and scope.param_head == "invalid":
                    ts_bad_params_end = end
                if scope.method_params:
                    ts_method_params_end = end
                if scope.computed_name:
                    ts_method_name_end = end
                if scope.requires_signature and ts_stack[-1].bare_angles:
                    ts_stack[-1].type_suffix = scope.requires_signature
            else:
                if text[i] == ";":
                    scope.asi_decl = False
                    scope.signature_angles = 0
                if text[i] == ";" or (text[i] in ":,=" and ts_previous in _DECL_TS_BODIES):
                    scope.body = None
                value = ";" if statement_colon else text[i]
                if value == "." and ts_previous == "decorator":
                    value = "decorator-dot"
                if scope.member_body == "class":
                    # Bodyless signatures can end at a newline before a field initializer.
                    if c in "=;" and not scope.angles:
                        scope.class_method_return = False
                        scope.body = None
                    if value in {"!", "?"} and ts_method_name_end == ts_token_end:
                        ts_method_name_end = end
                    if c == ":" and ts_token_end in (ts_method_name_end, ts_method_params_end):
                        value = ":"
                        scope.type_expr = True
                        scope.class_method_return = ts_token_end == ts_method_params_end
                elif value == ":" and ts_method_params_end == ts_token_end and scope.body is None:
                    scope.body = ";"  # A method return type precedes its statement body.
                if value == ":" and scope.var_decl == "binding":
                    scope.var_decl = "type"
                if value == "=" and ts_previous == "import-name":
                    value = "import-equals"
                if value == "!" and not newline and ts_previous not in _DECL_TS_REGEX_AFTER and not text.startswith("!=", i):
                    value = "non-null"
                type_close = value == ">" and scope.angles > 0
                # Consecutive '<' tokens can open a generic function type. A
                # value operand or a missing parameter list identifies a shift.
                need_paren = type_close and scope.angles in scope.generic_params
                if type_close:
                    if scope.angles == 1 and scope.generic_method:
                        ts_method_name_end = end
                    if need_paren:
                        scope.type_suffix = scope.generic_params.pop(scope.angles)
                    scope.angles -= 1
                    scope.conditionals.pop(scope.angles + 1, None)
                    if not scope.angles and scope.bare_angles != "nested":
                        if scope.bare_angles == "initializer":
                            scope.var_decl = "initializer"
                        scope.bare_angles = None
                elif value == "<" and not text.startswith("<=", i):
                    if not scope.angles:
                        scope.generic_method = ts_method_name_end == ts_token_end
                        scope.decorator_generic = ts_previous == "decorator"
                    if scope.type_expr and not scope.angles and ts_previous in {
                        "type-arguments", ")", "]", "literal", "any", "unknown", "never", "void", "boolean",
                        "number", "string", "bigint", "symbol", "object", "undefined", "null",
                        "true", "false", "const", "this",
                    }:
                        scope.end_type()
                    elif scope.angles or scope.type_expr or scope.pending_decl or scope.bare_angles or scope.generic_method:
                        scope.angles += 1
                    elif ((ts_name_end == ts_token_end or ts_previous in {")", "]", "non-null"})
                          and ts_previous not in _DECL_TS_REGEX_AFTER):
                        scope.angles = 1
                        scope.bare_angles = "initializer" if scope.var_decl == "initializer" else "candidate"
                    if scope.bare_angles and generic_signature:
                        scope.generic_params[scope.angles] = generic_signature
                        if ts_previous == "<":
                            scope.type_suffix = "type-parameter"
                elif value == ">":
                    scope.end_type()
                # Only a generic signature head requires a following parameter list.
                if value == "<" and scope.asi_decl and (scope.signature_angles
                        or ts_previous in {"=", "=>", ":", "?", "|", "&", "extends", "new", "signature-name"}):
                    scope.signature_angles += 1
                elif value == ">" and scope.signature_angles:
                    scope.signature_angles -= 1
                    if not scope.signature_angles:
                        value = "type-parameters"
                if type_close and value == ">" and not need_paren:
                    value = "decorator" if scope.decorator_generic and not scope.angles else "type-arguments"
                ts_previous = value
            if child_pattern:
                ts_stack[-1].pattern_init(child_pattern, scope.pattern_owner or scope)
            ts_token_end = end
        if text[i] in quotes:
            quote = text[i]
            quote_start = i
            blank(i, i + 1)
            i += 1
            continue
        if interp_stack:
            if text[i] == opener:
                depth += 1
            elif text[i] == closer:
                depth -= 1
                if depth == 0:
                    quote, triple, raw_end, raw_esc, opener, closer, depth = interp_stack.pop()
                    # An interpolated template has no constant property spelling.
                    quote_start = None
            blank(i, end)
        i = end
    return "".join(out)


def _decl_strip_comments(text, lang):
    """Remove //, # and /* */ comments outside strings, keeping every newline and offset."""
    return _decl_scan_strings_and_comments(text, lang, mask_strings=False, strip_comments=True)


_DECL_PROSE_LINE = re.compile(
    r"(?m)^[ \t]*(?:"
    r"#\s*(?:(?:Created|Updated|Reviewed)(?:_[a-z]+)?|Domain_expert|Related_tickets|"
    r"Architecture|Bounded Context|Team)\b.*"
    r"|(?:Pre|Post):\s.*"
    r"|[A-Z]\d+:\s.*"
    r")$"
)


def _decl_clean(text, lang, *, literals=None):
    """Comments and obvious prose lines blanked; offsets and line numbers stay exact."""
    text = _DECL_PROSE_LINE.sub(lambda match: " " * len(match.group(0)), text)
    return _decl_scan_strings_and_comments(
        _decl_strip_comments(text, lang), lang, mask_strings=True, declaration_tokens=True, literals=literals
    )


def _decl_brace_body(text, start):
    """(body, open index, end index) of the next { ... } after start."""
    opened = text.find("{", start)
    if opened < 0:
        return "", None, None
    depth = 0
    for i in range(opened, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return text[opened + 1:i], opened, i + 1
    return text[opened + 1:], opened, len(text)


def _decl_group_spans(text, opener, closer):
    """Balanced ranges in closing order, innermost first for nested groups."""
    stack = []
    for pos, char in enumerate(text):
        if char == opener:
            stack.append(pos)
        elif char == closer and stack:
            yield stack.pop(), pos + 1


def _decl_balanced(text, start):
    depth = 0
    for i in range(start, len(text)):
        if text[i] == "(":
            depth += 1
        elif text[i] == ")":
            depth -= 1
            if depth == 0:
                return text[start + 1:i], i + 1
    return text[start + 1:], len(text)


def _decl_top_parts(text, separator, *, expressions=False):
    """Yield each top-level part with its source offset."""
    start, depth, angle, quote = 0, 0, 0, None
    for i, ch in enumerate(text):
        if quote:
            if ch == quote:
                quote = None
            continue
        if ch in ('"', "'", "`"):
            quote = ch
        elif ch in "([{":
            depth += 1
        elif ch in ")]}":
            depth -= 1
            if ch == "}" and ch in separator and depth == angle == 0:
                # Adjacent method bodies need no intervening semicolon.
                yield start, text[start:i + 1]
                start = i + 1
        elif ch == "<" and depth == 0:
            # A comparison in an argument must not swallow the next label.
            if not expressions or angle or _decl_type_application_end(text, i) is not None:
                angle += 1
        elif ch == ">" and depth == 0 and angle > 0 and text[i - 1] not in "-=":
            # The > of an arrow is not the end of a generic argument list.
            angle -= 1
        elif ch in separator and depth == 0 and angle == 0:
            if ch == "=" and text.startswith("=>", i):
                continue
            yield start, text[start:i]
            start = i + 1
    if text[start:].strip():
        yield start, text[start:]


def _decl_split_top(text, separator=",", *, expressions=False):
    return [part for _, part in _decl_top_parts(text, separator, expressions=expressions)]


def _decl_type_application_end(text, pos):
    """A balanced type list in an expression cannot cross an assignment or block boundary."""
    end = _decl_group_end(text, pos, 1)
    if end is None:
        return None
    args = text[pos + 1:end - 1]
    depth = 0
    for ch in args:
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            if depth == 0:
                return None
            depth -= 1
        elif ch == ";" and depth == 0:
            return None
    if depth != 0:
        return None
    # A new argument label ends a comparison, but labels inside a tuple
    # belong to the type argument itself.
    if re.search(r"=(?!>)", args) or any(
        re.match(r"\s*\w+\s*:", part) for part in _decl_split_top(args)[1:]
    ):
        return None
    return _DECL_SPACE.match(text, end).end()


def _decl_qualified(text, position, lang):
    """A member-access dot (including ?.) or :: qualifies a name. Spread does not."""
    prefix = text[:position].rstrip()
    return ((lang in ("rust", "kotlin") and prefix.endswith("::"))
            or (prefix.endswith(".") and not prefix.endswith("...")))


def _decl_calls(text, callee_pattern, lang):
    """Match an unqualified callee and the opening parenthesis after any type arguments."""
    extra = _DECL_TS_CONTINUE if lang == "typescript" else _DECL_CONTINUE
    for match in re.finditer(callee_pattern + r"\s*(?=[(<])", text):
        if match.start() and text[match.start() - 1] in extra:
            continue
        # Comments are masked to spaces, including after a qualifying dot or ::.
        if _decl_qualified(text, match.start(), lang):
            continue
        pos = match.end()
        if text[pos] == "<":
            pos = _decl_type_application_end(text, pos)
        if pos is not None and text.startswith("(", pos):
            yield match, pos


def _decl_constructor_calls(text, name_pattern, lang):
    return _decl_calls(text, r"(?<![\w`])(" + name_pattern + r")", lang)


def _decl_top_lines(body):
    """Lines at brace and parenthesis depth 0: a nested declaration's parameter list is not
    a requirement of the enclosing interface/class."""
    out = []
    depth = 0
    parens = 0
    for line in body.splitlines():
        if depth == 0 and parens == 0:
            out.extend(_decl_split_top(line, ";"))
        depth += line.count("{") - line.count("}")
        parens += line.count("(") - line.count(")")
    return out


def _decl_params(args, lang, properties=None):
    labels, required, types = [], set(), []
    for part in _decl_split_top(args, expressions=True):
        part = re.sub(r"^\s*(?:@\w+(?:\([^)]*\))?\s+)+", "", part).strip()
        if not part:
            continue
        if lang == "swift":
            match = re.match(
                r"(?:(\w+)\s+)?(\w+)\s*:\s*([^=]+?)(?:\s*=\s*(.*))?$", part, re.S
            )
            if match:
                label = match.group(1) or match.group(2)
                labels.append(label)
                types.append(match.group(3).strip())
                if match.group(4) is None:
                    required.add(label)
            continue
        match = re.match(
            r"(?:(?:private|public|internal|protected|override|val|var|const|mut|ref)\s+)*"
            r"(" + _DECL_KOTLIN_SEGMENT + r")\s*:\s*([^=]+?)(?:\s*=\s*(.*))?$", part, re.S
        )
        if match:
            label = match.group(1).strip("`")
            labels.append(label)
            if properties is not None and re.search(r"\b(?:val|var)\b", part[:match.start(1)]):
                properties.add(label)
            types.append(match.group(2).strip())
            if match.group(3) is None:
                required.add(label)
    return labels, required, types


def _decl_enum_variants(body):
    names = []
    for part in _decl_split_top(body, ","):
        match = re.match(r"\s*(?:#\[[^\]]*\]\s*)*([A-Z]\w*)\s*(?:\(|\{|,|$)", part)
        if match:
            names.append(match.group(1))
    return names


def _decl_base_names(value, own_name, source, offset):
    """The supertypes of an inheritance/conformance list, not the generic arguments."""
    names = set()
    value = re.split(r"\bwhere\b", value, maxsplit=1)[0]
    for start, part in _decl_top_parts(value, ","):
        match = re.match(r"\s*([A-Z]\w*(?:\.[A-Z]\w*)*)", part)
        if match and match.group(1) != own_name:
            names.add(match.group(1))
            if source is not None:
                source.base_sites[offset + start + match.start(1)] = match.group(1).partition(".")[0]
    return names


def _decl_find_supertype_colon(before):
    """Index of the top-level supertype `:` in a Swift/Kotlin header, skipping `<...>`, `(...)`, `[...]`, and stopping at `where`."""
    pdepth = adepth = sdepth = 0
    n = len(before)
    for i, ch in enumerate(before):
        if ch == "(":
            pdepth += 1
        elif ch == ")" and pdepth > 0:
            pdepth -= 1
        elif pdepth:
            continue
        elif ch == "<":
            adepth += 1
        elif ch == ">" and adepth > 0 and (i == 0 or before[i - 1] != "-"):
            adepth -= 1
        elif ch == "[":
            sdepth += 1
        elif ch == "]" and sdepth > 0:
            sdepth -= 1
        elif pdepth == 0 and adepth == 0 and sdepth == 0:
            if ch == ":":
                return i
            if (
                ch == "w"
                and before[i:i + 5] == "where"
                and (i == 0 or not (before[i - 1].isalnum() or before[i - 1] == "_"))
                and (i + 5 == n or not (before[i + 5].isalnum() or before[i + 5] == "_"))
            ):
                return None
    return None


def _decl_group_end(text, pos, step):
    """Index just past a balanced group in either direction in masked source."""
    opener = text[pos]
    closer = {"(": ")", ")": "(", "[": "]", "]": "[", ">": "<", "<": ">"}[opener]
    depth = 1
    for i in range(pos + step, len(text) if step == 1 else -1, step):
        ch = text[i]
        if ch == ">" and text[i-1:i] in ("-", "="):
            continue
        if ch == opener:
            depth += 1
        elif ch == closer:
            depth -= 1
            if not depth:
                return i + step
    return None


_DECL_MODIFIERS = {
    "kotlin": set("public internal private protected open final abstract sealed data enum annotation value "
                  "inline infix operator suspend tailrec external override expect actual fun companion inner".split()),
    "swift": set("public package internal private fileprivate open final indirect distributed nonisolated".split()),
}


def _decl_is_private(text, keyword, lang):
    """Walk only the modifier and attribute sequence attached to this keyword."""
    i = keyword - 1
    while i >= 0:
        while i >= 0 and text[i].isspace():
            i -= 1
        grouped = False
        while i >= 0 and text[i] in ")]>":
            grouped = True
            i = _decl_group_end(text, i, -1)
            if i is None:
                return False
            while i >= 0 and text[i].isspace():
                i -= 1
        end = i + 1
        while i >= 0:
            if text[i].isalnum() or text[i] == "_" or (lang == "swift" and text[i] == "."):
                i -= 1
            elif lang == "kotlin" and text[i] == "`":
                opening = text.rfind("`", 0, i)
                if opening < 0:
                    return False
                i = opening - 1
            elif lang == "kotlin" and (text[i].isspace() or text[i] in ".:"):
                # Only an annotation separator can join adjacent name segments.
                sep = i
                while sep >= 0 and text[sep].isspace():
                    sep -= 1
                if sep >= 0 and text[sep] == "@":
                    i = sep
                    break
                if sep < 0 or text[sep] not in ".:":
                    break
                i = sep - 1
                while i >= 0 and text[i].isspace():
                    i -= 1
            else:
                break
        if i >= 0 and text[i] == "@":
            i -= 1
            continue
        word = text[i+1:end]
        if grouped or word not in _DECL_MODIFIERS[lang]:
            break
        if word in {"private", "fileprivate"}:
            return True
    return False


_DECL_SPACE = re.compile(r"\s*")
_DECL_KOTLIN_SEGMENT = r"(?:" + _DECL_IDENTIFIER + r"|`[^`\n]+`)"
_DECL_KOTLIN_DECL_NAME = r"(?=[A-Z`])" + _DECL_KOTLIN_SEGMENT
_DECL_KOTLIN_TYPE_NAME = r"(?:" + _DECL_TYPE_NAME + r"|`[A-Z][^`\n]*`)"
_DECL_KOTLIN_ANNOTATION = re.compile(
    r"@\s*(?:[A-Za-z_]\w*\s*:\s*)?(?:\[|" + _DECL_KOTLIN_SEGMENT + r"(?:\s*\.\s*" + _DECL_KOTLIN_SEGMENT + r")*)"
)
_DECL_KOTLIN_IMPORT = re.compile(
    r"(?m)(?:^|;)[ \t]*import\s+(?P<path>(?:" + _DECL_KOTLIN_SEGMENT + r"\s*\.\s*)*"
    r"(?P<leaf>" + _DECL_KOTLIN_SEGMENT + r"|\*))(?:\s+as\s+(?P<alias>" + _DECL_KOTLIN_SEGMENT + r"))?"
)
_DECL_KOTLIN_IMPORT_SEGMENT = re.compile(_DECL_KOTLIN_SEGMENT)


def _decl_kotlin_annotation_end(text, pos, *, receiver=False):
    """Consume one annotation on a receiver or primary constructor."""
    match = _DECL_KOTLIN_ANNOTATION.match(text, pos)
    if not match:
        return None
    pos = match.end()
    if text[pos-1] == "[":
        return _decl_group_end(text, pos - 1, 1)
    for opener in "<(":
        pos = _DECL_SPACE.match(text, pos).end()
        if text.startswith(opener, pos):
            end = _decl_group_end(text, pos, 1)
            if end is None:
                return None
            # A parenthesized receiver can follow an annotation without arguments.
            if receiver and opener == "(" and re.match(r"\s*\??\s*\.", text[end:]):
                break
            pos = end
    return pos


def _decl_kotlin_callable(text, pos):
    """Return the callable name and the last named segment of its receiver."""
    receiver = None
    part = re.compile(r"(" + _DECL_KOTLIN_SEGMENT + r")\s*")
    pos = _DECL_SPACE.match(text, pos).end()
    if text[pos:pos+1] == "<":
        pos = _decl_group_end(text, pos, 1)
    while pos is not None:
        pos = _DECL_SPACE.match(text, pos).end()
        if text.startswith("@", pos):
            pos = _decl_kotlin_annotation_end(text, pos, receiver=True)
            continue
        if text.startswith("(", pos):
            pos = _decl_group_end(text, pos, 1)
        elif match := part.match(text, pos):
            name, pos = match.group(1).strip("`"), match.end()
            if text.startswith("(", pos):
                return name, receiver
            receiver = name
            if text.startswith("<", pos):
                pos = _decl_group_end(text, pos, 1)
        else:
            break
        if pos is None:
            break
        dot = re.compile(r"\s*\??\s*\.").match(text, pos)
        if not dot:
            break
        pos = dot.end()
    return None, None


def _decl_match_kotlin_primary_ctor(text, pos):
    """Return index of `(` for a Kotlin primary constructor starting at `pos` (after class name), or None."""
    i = _DECL_SPACE.match(text, pos).end()
    if text.startswith("<", i):
        i = _decl_group_end(text, i, 1)
    while i is not None:
        i = _DECL_SPACE.match(text, i).end()
        if text.startswith("@", i):
            i = _decl_kotlin_annotation_end(text, i)
        elif modifier := re.compile(r"(?:private|internal|protected|public)\b").match(text, i):
            i = modifier.end()
        else:
            ctor = re.compile(r"(?:constructor\s*)?\(").match(text, i)
            return ctor.end() - 1 if ctor else None
    return None


_DECL_RUST_USE = re.compile(r"\b(?:(pub(?:\s*\([^()]*\))?)\s+)?use\b\s*([\w\s:#*{},]+)(?:;|$)")
_DECL_RUST_USE_LEAF = re.compile(
    r"\b(?:r#)?([A-Za-z_]\w*)(?:\s+as\s+(?:r#)?([A-Za-z_]\w*))?\s*(?=[,}]|$)"
)


def _decl_rust_imports(text):
    """Yield leaves of use trees with original source offsets and re-export visibility."""
    for statement in _DECL_RUST_USE.finditer(text):
        for leaf in _DECL_RUST_USE_LEAF.finditer(text, *statement.span(2)):
            yield leaf, statement.group(1) == "pub"


def _decl_after_type_params(text, pos):
    """Skip optional generic parameters and whitespace in a declaration header."""
    pos = _DECL_SPACE.match(text, pos).end()
    if text.startswith("<", pos):
        pos = _decl_group_end(text, pos, 1)
        if pos is None:
            return None
        pos = _DECL_SPACE.match(text, pos).end()
    return pos


def _decl_swift_extensions(cleaned):
    for ext in re.finditer(r"\bextension\s+(?:[A-Z]\w*\.)*([A-Z]\w*)\b", cleaned):
        _, opened, ended = _decl_brace_body(cleaned, ext.end())
        if opened is not None:
            yield opened, ended, ext.group(1)


def _decl_kotlin_members(body):
    """Remove method type parameters before splitting at member boundaries."""
    pieces = []
    start = 0
    for match in re.finditer(r"\bfun\s*<", body):
        end = _decl_after_type_params(body, match.end() - 1)
        if end is not None:
            pieces.extend((body[start:match.start()], "fun "))
            start = end
    pieces.append(body[start:])
    # An accessor or expression body can continue the preceding signature.
    text = re.sub(r":[ \t]*\n\s*", ": ", "".join(pieces))
    text = re.sub(r"\n\s*(?==(?!=)|get\s*\(|:|\{)", " ", text)
    for part in _decl_split_top(text, ";}\n", expressions=True):
        part = part.strip()
        # Annotations may be interleaved with visibility and override modifiers.
        while prefix := re.match(r"(?:\w+\s+)*(?=@)", part):
            end = _decl_kotlin_annotation_end(part, prefix.end())
            if not end:
                break
            part = prefix.group() + part[end:].lstrip()
        if part:
            yield part


_DECL_TS_ANONYMOUS = "<anonymous class>"
_DECL_TS_QUALIFIED = re.compile(_DECL_TS_IDENTIFIER + r"(?:\s*\.\s*" + _DECL_TS_IDENTIFIER + r")*")


_DECL_TS_LEADING = frozenset(
    ". ?. ( [ ? : != !== == === > < ** && || ?? * / % ^ | & + - in instanceof as satisfies => = {".split()
)
_DECL_TS_TRAILING = _DECL_TS_EXPRESSION_PREFIX | {
    "&&", "||", "??", "**", ".", "?.", "satisfies", "as", "extends", "implements",
}
_DECL_TS_GROUP_PREFIX = _DECL_TS_TRAILING | {";", "{", "}", "default"}


_DECL_TS_TOKEN = re.compile(
    _DECL_TS_NUMBER.pattern + "|" + _DECL_TS_WORD.pattern
    + r"|\.\.\.|=>|\?\.|\?\?|\+\+|--|\*\*|&&|\|\||[!=]==?|\S"
)
_DECL_TS_MODIFIERS = frozenset(
    "public private protected readonly static abstract override async get set accessor".split()
)
_DECL_TS_LITERAL_VALUES = frozenset({"false", "true", "null"})
_DECL_TS_NON_FUNCTIONS = _DECL_TS_LITERAL_VALUES | {"void", "this", "super"}
_DECL_TS_NON_CALLABLE_GLOBALS = frozenset({"undefined", "NaN", "Infinity"})
_DECL_TS_ESCAPE = re.compile(r"\\(?:u\{([\da-fA-F]+)\}|u([\da-fA-F]{4})|x([\da-fA-F]{2})|(.))", re.S)


def _decl_ts_string(raw):
    """Decode property names and module specifiers using ECMAScript escapes."""
    def unescape(match):
        if match[4] is not None:
            return {"n": "\n", "r": "\r", "t": "\t", "b": "\b", "f": "\f", "v": "\v",
                    "0": "\0", "\n": ""}.get(match[4], match[4])
        point = int(match[1] or match[2] or match[3], 16)
        return chr(point) if point <= sys.maxunicode else match[0]

    return _DECL_TS_ESCAPE.sub(unescape, raw)


def _decl_ts_number_key(raw):
    """Numeric property names use the string value of the number, including radix literals."""
    digits = raw.removesuffix("n").replace("_", "")
    radix = digits[:2].lower() in ("0x", "0o", "0b")
    try:
        value = int(digits, 0) if radix else digits
        if raw.endswith("n"):
            return str(value)  # BigInts retain their exact digits.
        number = float(value)
    except ValueError:
        return raw  # An oversized BigInt can exceed the interpreter's conversion limit.
    except OverflowError:
        return "Infinity"
    if number == float("inf"):
        return "Infinity"
    # Use the shortest round-tripping digits with ECMAScript's cutoffs for
    # fixed notation. Quoted keys retain their original spelling.
    if 1e-6 <= number < 1e21:
        return format(Decimal(str(number)), "f").removesuffix(".0")
    return str(number).replace("e-0", "e-").removesuffix(".0")


class _DeclTsTokens:
    """One offset-preserving stream per snippet. All token ranges are half-open."""

    def __init__(self, source):
        self.literals = {}
        self.binding_positions = set()
        self.class_expressions = {}
        self.text = _decl_clean(source, "typescript", literals=self.literals)
        self.words, self.pos, self.block = [], [], []
        self.index, self.after, self.opening, self.lines = {}, {}, {}, set()
        groups, angles, blocks = [], [[]], [-1]
        end = 0
        for i, token in enumerate(_DECL_TS_TOKEN.finditer(self.text)):
            word = token[0]
            self.words.append(word)
            self.pos.append(token.start())
            self.index[token.start()] = i
            self.block.append(blocks[-1])
            if _DECL_TS_LINE_BREAK.search(self.text, end, token.start()):
                self.lines.add(i)
            end = token.end()
            if word in ("(", "[", "{"):
                groups.append(i)
                angles.append([])
                if word == "{":
                    blocks.append(i)
            elif word in (")", "]", "}") and groups:
                opener = groups.pop()
                angles.pop()
                if self.words[opener] == "{":
                    blocks.pop()
                self.after[opener] = i + 1
                self.opening[i] = opener
            elif word == "<":
                angles[-1].append(i)
            elif word == ">" and angles[-1]:
                opener = angles[-1].pop()
                self.after[opener] = i + 1
                self.opening[i] = opener
            elif word == ";":
                angles[-1].clear()
            elif word == "=" and angles[-1]:
                # Keep a parameter default, but don't join two comparisons
                # across the assignment of an unrelated field or statement.
                start = angles[-1][-1] + 1
                if self.words[i - 2] not in ("<", ",", "const", "in", "out") and (
                        "extends" not in self.words[start:i]):
                    angles[-1].clear()
        self.size = len(self.words)
        self.pos.append(len(source))
        self.index[len(source)] = self.size
        for opener in groups:
            self.after[opener] = self.size

    def __getitem__(self, i):
        return self.words[i] if 0 <= i < self.size else ""

    def identifier(self, i):
        word = self[i]
        if not word:
            return False
        if word.isascii():
            return word[0] in "_$" or word[0].isalpha()
        for index, char in enumerate(word):
            category = unicodedata.category(char)
            if char in "_$" + _DECL_TS_OTHER_START or (category.startswith("L") and char != "\u2e2f") or category == "Nl":
                continue
            if not index or (category not in ("Mn", "Mc", "Nd", "Pc") and char not in _DECL_TS_OTHER_CONTINUE):
                return False
        return True

    def key(self, i):
        if self[i] == "[":
            return self.literal_key(i)
        if i < self.size and self.pos[i] in self.literals:
            raw = self.literals[self.pos[i]]
            return _decl_ts_string(raw) if raw is not None else None
        if self.identifier(i):
            return self[i]
        if _DECL_TS_NUMBER.fullmatch(self[i]):
            return _decl_ts_number_key(self[i])
        return None

    def skip_angles(self, i):
        return self.after.get(i, i) if self[i] == "<" else i

    def top(self, start, end):
        while start < end:
            yield start
            start = self.after.get(start, start + 1)

    def boundary(self, start, i):
        """A line can end a field or statement only between complete operands."""
        if i not in self.lines or i <= start:
            return False
        if self[i] in _DECL_TS_LEADING:
            return False
        prev = self[i - 1]
        if prev in ("++", "--"):
            return True
        if prev == ">":
            return i - 1 in self.opening
        if prev == "void":
            return "=" not in self.words[start:i] or self[i - 2] == "=>"
        return prev not in _DECL_TS_TRAILING

    def continues_at(self, offset, start=0):
        following = self.index.get(_DECL_SPACE.match(self.text, offset).end(), self.size)
        first = self.index.get(_DECL_SPACE.match(self.text, start).end(), 0)
        return following < self.size and not self.boundary(first, following)

    def statement_end(self, start, end):
        """Return the first token after a loop body, including a single unbraced statement."""
        if start >= end:
            return end
        if self[start] == "{":
            return self.after.get(start, end)
        if self[start] == "try" and self[start + 1] == "{":
            after = self.after[start + 1]
            if self[after] == "catch":
                after += 1
                if self[after] == "(":
                    after = self.after[after]
                after = self.after.get(after, end)
            if self[after] == "finally":
                after = self.after.get(after + 1, end)
            return after
        if self[start] == "do":
            after = self.statement_end(start + 1, end)
            if self[after] == "while" and self[after + 1] == "(":
                after = self.after[after + 1]
                if after < end and self[after] == ";":
                    after += 1
            return after
        if self.identifier(start) and self[start + 1] == ":":
            return self.statement_end(start + 2, end)
        header = start + 1 + (self[start] == "for" and self[start + 1] == "await")
        if self[start] in ("if", "while", "for", "with", "switch") and self[header] == "(":
            after = self.statement_end(self.after[header], end)
            if self[start] == "if" and self[after] == "else":
                after = self.statement_end(after + 1, end)
            return after
        for i in self.top(start, end):
            if self[i] == ";":
                return i + 1
            if self.boundary(start, i):
                return i
        return end

    def parts(self, start, end, separators, *, lines=False, methods=False):
        """Split class and object members, parameters and variable declarations alike."""
        for i in self.top(start, end):
            if self[i] in separators:
                if start < i:
                    yield start, i
                start = i + 1
            elif lines and self.boundary(start, i):
                yield start, i
                start = i
            elif methods and self[i] == "{" and i in self.after:
                # Method bodies may be adjacent. An initializer's function or
                # object literal, on the other hand, can take further suffixes.
                head = self.member(start, i)
                if head and self[head[2]] == "(" and self[i - 1] not in (":", "=>"):
                    yield start, self.after[i]
                    start = self.after[i]
        if start < end:
            yield start, end

    def ungroup(self, start, end):
        while start < end and self[start] == "(" and self.after.get(start) == end:
            start += 1
            end -= 1
        return start, end

    def literal_key(self, i):
        """Normalize bracketed literals without evaluating dynamic expressions."""
        after = self.after.get(i)
        if after is None or self[after - 1] != "]":
            return None
        start, end = self.ungroup(i + 1, after - 1)
        if end - start >= 3 and self[end - 2] == "as" and self[end - 1] == "const":
            start, end = self.ungroup(start, end - 2)
        sign = self[start] if self[start] in ("+", "-") else None
        if sign:
            start, end = self.ungroup(start + 1, end)
        if start + 1 != end:
            return None
        if self.pos[start] in self.literals:
            return None if sign else self.key(start)
        if not _DECL_TS_NUMBER.fullmatch(self[start]) or (sign == "+" and self[start].endswith("n")):
            return None
        key = _decl_ts_number_key(self[start])
        return "-" + key if sign == "-" and key != "0" else key

    def member(self, start, end):
        while start < end and self[start] == "@":
            # A decorator may start with a grouped expression, then alternate
            # member accesses and calls. Its arguments are not method parameters.
            start += 1
            if self[start] == "(":
                start = self.after.get(start, end)
            elif self.identifier(start):
                start += 1
            else:
                return None
            while start < end:
                if self[start] in (".", "?.") and self.identifier(start + 1):
                    start += 2
                elif self[start] in ("(", "<") and start in self.after:
                    start = self.after[start]
                else:
                    break
        i = start
        while i + 1 < end and self[i] in _DECL_TS_MODIFIERS and (
                self.key(i + 1) or self[i + 1] in ("[", "#", "*")):
            i += 1
        modifiers = set(self.words[start:i])
        i += self[i] == "*"
        # Private and dynamic keys still introduce method scopes.
        if i >= end:
            return None
        if self[i] == "[" and i in self.after:
            j = self.after[i]
        elif self[i] == "#" and self.identifier(i + 1):
            j = i + 2
        elif self.key(i) is not None:
            j = i + 1
        else:
            return None
        optional = self[j] == "?"
        if optional or self[j] == "!":
            j += 1
        return i, modifiers, self.skip_angles(j), optional

    def path(self, i, end, *, value=False, stop_at_bind=False, call=False):
        """Read a grouped, qualified operand through type applications and assertions."""
        groups = []
        while i < end and self[i] == "(" and i in self.after:
            groups.append(self.after[i] - 1)
            i += 1
        if i >= end or not self.identifier(i):
            return None
        root, parts = i, [self[i]]
        # Call collection starts at the identifier, possibly inside groups.
        # An argument list, as in wrap(Input).make(), is not a grouping.
        if call:
            opening = root - 1
            while self[opening] == "(" and opening in self.after:
                if opening and self[opening - 1] not in _DECL_TS_GROUP_PREFIX:
                    break
                groups.append(self.after[opening] - 1)
                opening -= 1
            groups.reverse()
        i += 1
        while i < end:
            if groups and i == groups[-1]:
                groups.pop()
            elif call and groups and i < groups[-1] and self[i] in ("as", "satisfies"):
                i = self.type_end(i + 1, groups[-1])
                continue
            elif self[i] == "<" and i in self.after:
                i = self.after[i]
                continue
            elif self[i] in (".", "?.") and self.identifier(i + 1):
                if stop_at_bind and self[i + 1] == "bind" and self[i + 2] == "(":
                    break
                i += 1
                parts.append(self[i])
            elif value and (self[i] == "[" or (self[i] == "?." and self[i + 1] == "[")):
                i += self[i] == "?."
                key = self.literal_key(i)
                if key is None or self.after[i] > end:
                    break
                # Keep a quoted key as one segment even if it contains a dot.
                parts.append(key)
                i = self.after[i]
                continue
            elif self[i] != "!":
                break
            i += 1
        if call or not groups:
            return (tuple(parts) if value else ".".join(parts)), root, i
        return None

    def type_end(self, start, end, *, arrow_return=False):
        """Consume one type, including its function result and conditional branches."""
        operand = True
        questions = branches = 0
        for i in self.top(start, end):
            word = self[i]
            if operand:
                if word in _DECL_TS_PREFIX_OPERATORS or word in ("<", "new", "abstract", "-", "|", "&"):
                    continue
                operand = False
            elif arrow_return and word == "=>":
                # A function type owns the arrow after its parameter list,
                # even when its result is an object type.
                opening = self.opening.get(i - 1)
                if opening is None or self[opening] != "(" or not (
                        opening + 2 == i or any(self[k] in (":", ",", "...")
                                               for k in self.top(opening + 1, i - 1))):
                    return i
                operand = True
            elif word in ("|", "&", "=>", "."):
                operand = True
            elif word == "extends":
                questions += 1
                operand = True
            elif word == "?" and questions:
                questions -= 1
                branches += 1
                operand = True
            elif word == ":" and branches:
                branches -= 1
                operand = True
            elif word not in ("[", "<") or i not in self.after:
                return i
        return end

    def signature(self, start, end):
        start, end = self.ungroup(start, end)
        if start >= end:
            return False
        if self[start] == "{":
            return self.call_signature(start)
        params = self.skip_angles(start)
        if self[params] == "(" and self[self.after.get(params, end)] == "=>":
            return True
        path = self.path(start, end)
        if path and path[2] == end and _decl_type_ok(path[0], "typescript"):
            return ("type", path[0])
        return False

    def call_signature(self, opening):
        for i in self.top(opening + 1, self.after.get(opening, self.size) - 1):
            if (i == opening + 1 or self[i - 1] in (",", ";")
                    or (i in self.lines and self[i - 1] not in (":", "=>", "|", "&"))):
                if self[self.skip_angles(i)] == "(":
                    return True
        return False

    def expression(self, start, end, annotation=False):
        """Direct callable evidence, or a reference to resolve in its defining scope."""
        if start >= end:
            return False
        i = start + (self[start] == "async" and self[start + 1] != "=>")
        if i in self.class_expressions:
            i, symbol = self.class_expressions[i]
            evidence = ("class", symbol)
        elif self[i] == "function":
            i += 1
            i += self[i] == "*"
            i += bool(self.identifier(i))
            i = self.skip_angles(i)
            if self[i] != "(" or i not in self.after:
                return False
            i = self.after[i]
            if self[i] == ":":
                i = self.type_end(i + 1, end)
            if i >= end or self[i] != "{" or i not in self.after:
                return False
            i = self.after[i]
            evidence = True
        else:
            params = self.skip_angles(i)
            if self[params] == "(" and params in self.after:
                tail = self.after[params]
                if self[tail] == "=>" or (self[tail] == ":" and any(
                        self[j] == "=>" for j in self.top(tail + 1, end))):
                    return True
            elif self.identifier(i) and self[i + 1] == "=>":
                return True
            path = self.path(start, end, value=True, stop_at_bind=True)
            if path and path[0][0] not in _DECL_TS_NON_FUNCTIONS:
                evidence = ("value", path[0], annotation)
                i = path[2]
            elif self[start] == "(" and start in self.after:
                i = self.after[start]
                evidence = self.expression(start + 1, i - 1, annotation)
            else:
                return False
        while i < end:
            if self[i] == "." and self[i + 1] == "bind" and self[i + 2] == "(" and i + 2 in self.after:
                i = self.after[i + 2]
            elif self[i] == "!" and i not in self.lines:
                i += 1
            elif self[i] in ("as", "satisfies"):
                after = self.type_end(i + 1, end)
                if self[i] == "as":
                    asserted = self.signature(i + 1, after)
                    if isinstance(evidence, tuple) and evidence[0] == "value":
                        evidence = ("value", evidence[1], asserted) if asserted else False
                    elif evidence is True and isinstance(asserted, tuple):
                        evidence = ("assertion", asserted[1])
                    else:
                        evidence = evidence and asserted
                i = after
            else:
                return False
        return evidence

    def field(self, start, end):
        equals = next((i for i in self.top(start, end) if self[i] == "="), end)
        annotation = self.signature(start + 1, equals) if self[start] == ":" else False
        if equals == end:
            members = self.object_members(start + 1, end, annotation=True) if self[start] == ":" else {}
            return annotation, members
        return self.expression(equals + 1, end, annotation), self.object_members(equals + 1, end)

    def elements(self, opening):
        """Array positions include holes in both literals and binding patterns."""
        start, end = opening + 1, self.after[opening] - 1
        index = 0
        for i in self.top(start, end):
            if self[i] == ",":
                if start < i:
                    yield (str(index),), start, i
                index += 1
                start = i + 1
        if start < end:
            yield (str(index),), start, end

    def object_members(self, start, end, *, annotation=False):
        # Only grouping and type suffixes preserve the literal as the result.
        while start < end and self[start] in ("(", "{", "[") and start in self.after:
            after = self.after[start]
            while after < end:
                if self[after] == "!" and after not in self.lines:
                    after += 1
                elif self[after] in ("as", "satisfies"):
                    after = self.type_end(after + 1, end)
                else:
                    break
            if after != end:
                return {}
            if self[start] != "(":
                break
            end = self.after[start] - 1
            start += 1
        members = {}
        read = self.signature if annotation else self.expression
        if start < end and self[start] == "[" and start in self.after:
            for name, a, b in self.elements(start):
                members[name] = read(a, b)
                members.update((name + child, value)
                               for child, value in self.object_members(a, b, annotation=annotation).items())
        elif start < end and self[start] == "{":
            separators = {",", ";"} if annotation else {","}
            for a, b in self.parts(start + 1, self.after.get(start, end) - 1, separators, lines=annotation):
                head = self.member(a, b)
                if not head or self.key(head[0]) is None:
                    continue
                key, modifiers, i, _ = head
                name = (self.key(key),)
                if self[i] == ":":
                    members[name] = read(i + 1, b)
                    members.update((name + child, value)
                                   for child, value in self.object_members(i + 1, b, annotation=annotation).items())
                elif self[i] == "(":
                    members[name] = not modifiers.intersection({"get", "set"})
                elif i == b:
                    members[name] = ("value", name, False)
        return members

    def pattern(self, opening):
        """Yield the selected key and the binding target, never the renaming key."""
        if self[opening] == "[":
            yield from self.elements(opening)
            return
        for a, b in self.parts(opening + 1, self.after[opening] - 1, {","}):
            if self[a] == "...":
                yield (), a, b
                continue
            key = self.key(a)
            after = self.after.get(a, a + 1)
            if key is not None:
                yield (key,), after + 1 if self[after] == ":" else a, b
            elif self[a] == "[" and self[after] == ":":
                yield (), after + 1, b

    def binding_entries(self, start, end):
        """Parameters and variable declarators use the same binding grammar."""
        start += self[start] == "..."
        if self[start] not in ("{", "[") or start not in self.after:
            head = self.member(start, end)
            if head and self.identifier(head[0]):
                yield head[0], *self.field(head[2], end)
            return
        after = self.after[start]
        # A template prefix such as {Project}Api is part of one identifier.
        if after < end and self[after] not in (":", "=", "in", "of"):
            return
        evidence, members = self.field(after, end)
        pending = [(start, evidence, members)]
        while pending:
            opening, source, fields = pending.pop()
            selected = set()
            for path, a, b in self.pattern(opening):
                if self[a] == "...":
                    a += 1
                    value, children = False, {}
                    if self[opening] == "{" and () not in selected:
                        children = {k: v for k, v in fields.items() if k[:1] not in selected}
                        if isinstance(source, tuple) and source[0] in ("value", "class"):
                            # Resolve aliases in their defining scope once the
                            # inventory is complete, excluding whole subtrees.
                            value = ("rest", source, frozenset(selected))
                else:
                    selected.add(path)
                    value = fields.get(path, False)
                    children = {k[1:]: v for k, v in fields.items() if len(k) > 1 and k[:1] == path}
                    if path and path not in fields and isinstance(source, tuple) and source[0] == "value":
                        value = ("value", source[1] + path, False)
                    elif path and path not in fields and self[a + 1] == "=":
                        value, children = self.field(a + 1, b)
                if self[a] in ("{", "[") and a in self.after:
                    pending.append((a, value, children))
                elif self.identifier(a):
                    self.binding_positions.add(self.pos[a])
                    yield a, value, children

    def specifiers(self, opening, type_only):
        """Named import and export lists share the same alias and type-only syntax."""
        for a, b in self.parts(opening + 1, self.after[opening] - 1, {","}):
            typed = self[a] == "type" and a + 1 < b and self[a + 1] != "as"
            a += typed
            if self.identifier(a):
                alias = self[a + 2] if self[a + 1] == "as" else None
                yield self[a], alias, self.pos[a], type_only or typed

    def imports(self, start):
        """Return the original names and local spellings of a static import."""
        i = start + 1
        type_only = self[i] == "type" and self[i + 1] != "from"
        i += type_only
        items = []
        if self.identifier(i):
            items.append(("default", self[i], self.pos[i], type_only))
            i += 1
            i += self[i] == ","
        if self[i] == "*" and self[i + 1] == "as" and self.identifier(i + 2):
            items.append((None, self[i + 2], self.pos[i + 2], type_only))
            i += 3
        elif self[i] == "{" and i in self.after:
            items.extend(self.specifiers(i, type_only))
            i = self.after[i]
        if self[i] == "from":
            module = self.key(i + 1) or ""
            for name, alias, position, typed in items:
                yield name, alias, position, module, typed

    def header(self, i):
        """Read heritage entries without treating nested generic bounds as bases."""
        i = self.skip_angles(i)
        bases = []
        clause = None
        while self[i] in ("extends", "implements") or (clause and self[i] == ","):
            if self[i] != ",":
                clause = self[i]
            path = self.path(i + 1, self.size)
            if not path:
                break
            name, root, i = path
            bases.append((name, self.pos[root], clause))
        return (i if self[i] == "{" else None), bases


class _DeclTsSymbol:
    """One definition before template merging. Keep its lexical and module provenance."""

    def __init__(self, bindings, pos, kind, evidence=False, members=None):
        self.bindings = bindings
        self.pos = pos
        self.kind = kind
        self.evidence = evidence
        self.members = members or {}
        self.static_fields = set()
        self.local = False
        self.block = None
        self.declaration = None
        self.superclass = None
        self.module_path = None

    def value(self):
        # An assigned class keeps its own lexical environment and static members.
        if isinstance(self.evidence, tuple) and self.evidence[0] == "class":
            return self.evidence[1]
        return self

    def member_reference(self, path):
        prefix = path
        while prefix and prefix not in self.members:
            prefix = prefix[:-1]
        return prefix, self.members[prefix] if prefix else self.evidence


class _DeclTsBindings:
    """Index the token stream once for declaration, use and conformance checks."""

    def __init__(self, source, file=""):
        self.file = file
        self.source = source
        self.tokens = t = _DeclTsTokens(source)
        self.imports = []
        self.import_at = {}
        self.local_exports = []
        self.aliases, self.exports, self.forwards = {}, {}, {}
        self.published, self.definitions = {}, {}
        self.modules, self.visible = {}, {}
        self.location = None
        self.defaults = {}
        self.namespaces, self.ambient = {}, set()
        self.function_bodies = set()
        self.method_names, self.method_params = set(), set()
        self.values, self.local_types, self.nominals = {}, {}, {}
        self.heritage, self.constructors, self.calls = [], [], []
        self.superclass_positions = set()
        self.export_positions, self.type_initializers = set(), set()
        self._declarations = None
        self.module = False
        for i, word in enumerate(t.words):
            if t[i - 1] in (".", "?.", "#"):
                continue
            if word.lstrip("$")[:1].isupper() and t.identifier(i):
                parts, _, tail = t.path(i, t.size, value=True, call=True)
                if t[t.skip_angles(tail + (t[tail] == "?."))] == "(":
                    self.calls.append((word, t.pos[i], "receiver" if len(parts) > 1 else "call"))
            if word == "import":
                self.imports.extend(t.imports(i))
            elif word == "export":
                self.module |= t.block[i] == -1
                type_only = t[i + 1] == "type"
                start = i + 1 + type_only
                if t[start] == "{" and start in t.after:
                    tail = t.after[start]
                    # In an exported type alias, {Project}Props is a single
                    # template name. Leave its prefix for placeholder expansion.
                    if (type_only and t.identifier(tail) and t[tail] != "from"
                            and t.pos[tail] == t.pos[tail - 1] + 1):
                        continue
                    for name, alias, pos, typed in t.specifiers(start, type_only):
                        self.export_positions.add(pos)
                        if t[tail] == "from":
                            module = t.key(tail + 1) or ""
                            self.import_at[pos] = (name, module, alias)
                            self.forward(alias or name, name, module, typed)
                        else:
                            self.exports.setdefault((t.block[i], name), {})[alias or name] = typed
                            self.local_exports.append((name, pos))
                elif t[start] == "*" and t[start + 1] == "as" and t[start + 3] == "from":
                    self.export_positions.add(t.pos[start])
                    self.forward(t[start + 2], None, t.key(start + 4) or "", type_only)
                elif t[i + 1] == "default":
                    self.default_export(i)
            elif word == "namespace":
                path = t.path(i + 1, t.size)
                if path and t[path[2]] == "{":
                    opening = path[2]
                    self.namespaces[opening] = path[0]
                    if t[i - 1] == "declare" or t.block[i] in self.ambient:
                        self.ambient.add(opening)
            elif word in ("interface", "class"):
                named = t.identifier(i + 1) and t[i + 1] not in ("extends", "implements")
                name = t[i + 1] if named else _DECL_TS_ANONYMOUS
                opening, bases = t.header(i + 1 + bool(named))
                self.heritage.extend((base, pos) for base, pos, _ in bases)
                if word == "class":
                    self.superclass_positions.update(pos for _, pos, clause in bases if clause == "extends")
                if opening is not None:
                    self.nominals[i] = (name, opening, bases)
                    if word == "class" and self.expression_name(i):
                        t.class_expressions[i] = (t.after[opening], _DeclTsSymbol(self, i + 1, word))
            elif word == "new":
                path = t.path(i + 1, t.size)
                if path:
                    self.constructors.append((path[0], t.pos[path[1]]))
        for name, alias, position, module, typed in self.imports:
            self.aliases[alias or name] = (name, module, typed)
            self.import_at[position] = (name, module, alias)
        self.module |= bool(self.imports)
        # Exporting an imported binding forwards the original module edge,
        # even if the import occurs later in the snippet.
        for (block, local), exports in self.exports.items():
            if block == -1 and local in self.aliases:
                name, module, typed = self.aliases[local]
                for alias, type_only in exports.items():
                    self.forward(alias, name, module, typed or type_only)

    def forward(self, alias, name, module, typed):
        if name is not None:
            self.forwards[alias] = (name, module, typed)
            return
        # A named star export denotes the module itself. Its next path
        # segment selects an export using this file's module graph.
        namespace = _DeclTsSymbol(self, 0, "namespace")
        namespace.module_path = module
        self.published.setdefault(alias, []).append((namespace, typed))

    def imported(self, name, module, *, runtime=False):
        """Follow explicit export edges in each exporter's own visibility graph."""
        pending = [(self, name, module)]
        seen, sources = set(), {}
        while pending:
            origin, name, module = pending.pop()
            candidates = origin.modules.get(Path(module).stem, origin.modules.get(None, ()))
            for provider in candidates:
                if provider is origin or (provider, name) in seen:
                    continue
                seen.add((provider, name))
                published = provider.published.get(name, ())
                # A provider that exports only the type disagrees with a
                # runtime candidate, even if both paths end at the same symbol.
                if runtime and published and not any(
                        not typed and s.kind in _DECL_TS_VALUES for s, typed in published):
                    return []
                for source, typed in published:
                    if not (runtime and typed):
                        sources[source] = None
                if name in provider.forwards:
                    original, path, typed = provider.forwards[name]
                    if runtime and typed:
                        return []
                    pending.append((provider, original, path))
        return list(sources)

    def default_export(self, i):
        """A declaration owns its export. Otherwise classify the whole assignment expression."""
        t = self.tokens
        start = i + 2
        head = start + (t[start] in ("abstract", "async"))
        if t[head] in ("class", "interface"):
            return
        if t[head] == "function" and t.identifier(head + 1 + (t[head + 1] == "*")):
            return
        end = t.after.get(t.block[i], t.size + 1) - 1
        _, end = next(t.parts(start, end, {";"}, lines=True), (start, end))
        start, end = t.ungroup(start, end)
        # Assertions preserve the source binding only when they wrap the
        # entire operand. Leave calls and binary expressions intact.
        root = start
        groups = []
        while root < end:
            if t[root] == "(" and root in t.after:
                groups.append(t.after[root] - 1)
                root += 1
            elif t[root] == "<" and root in t.after:
                root = t.after[root]
            else:
                break
        tail = root + 1
        while tail < end:
            if t[tail] == "!" and tail not in t.lines:
                tail += 1
            elif t[tail] in ("as", "satisfies"):
                tail = t.type_end(tail + 1, end)
            elif groups and tail == groups[-1]:
                groups.pop()
                tail += 1
            else:
                break
        if tail == end and not groups and t.identifier(root) and t[root] not in _DECL_TS_LITERAL_VALUES:
            self.exports.setdefault((t.block[i], t[root]), {})["default"] = False
            self.local_exports.append((t[root], t.pos[root]))
        else:
            self.defaults[i] = (start, end)

    def publish_platform_default(self, allowed):
        # Local declarations and imported aliases already publish their own
        # evidence. Only a default expression can read an ambient global.
        for name, position in self.local_exports:
            ambient_scalar = name in _DECL_TS_NON_CALLABLE_GLOBALS
            if position in self.export_positions or (not ambient_scalar and name not in allowed):
                continue
            pos = self.tokens.index[position]
            if self.tokens.block[pos] == -1 and name not in self.definitions and name not in self.aliases:
                evidence = False if ambient_scalar else ("value", (name,), False)
                symbol = _DeclTsSymbol(self, pos, "const", evidence)
                self.published.setdefault("default", []).append((symbol, False))

    def namespace(self, i):
        t = self.tokens
        parts = []
        while 0 <= i < t.size:
            i = t.block[i]
            if i in self.namespaces:
                parts.append(self.namespaces[i])
        return ".".join(reversed(parts))

    def namespace_members(self, name, bindings, pos, runtime):
        members = [s for s, typed in self.published.get(name, ()) if not (runtime and typed)]
        if self is bindings:
            # A private declaration is local to one namespace body, even
            # within the same file when that namespace is reopened.
            t = self.tokens
            for child in self.definitions.get(name, ()):
                block = child.block
                if block < pos < t.after.get(block, 0) and child not in members:
                    members.append(child)
        return members

    def owner(self, name, pos, *, type_use=False):
        """Resolve namespace shadowing before consulting this snippet's imports."""
        namespace = self.namespace(pos)
        kinds = _DECL_TS_TYPES if type_use else _DECL_TS_VALUES
        while namespace:
            qualified = namespace + "." + name
            members = self.namespace_members(qualified, self, pos, runtime=False)
            if any(s.kind in kinds or s.kind == "namespace" for s in members):
                return qualified
            namespace = namespace.rpartition(".")[0]
        return name

    def prefixes(self, i):
        while self.tokens[i - 1] in ("default", "export", "declare", "abstract", "async", "const"):
            i -= 1
            yield self.tokens[i]

    def expression_name(self, i):
        t = self.tokens
        if t[i] == "function" and t[i - 1] == "async":
            i -= 1
        return t[i - 1] in _DECL_TS_EXPRESSION_PREFIX or t[i - 1] in ("&&", "||", "??")

    def publish(self, declaration, i, symbol, *, implicit=False, block=None):
        t = self.tokens
        namespace = self.namespace(i)
        name = declaration.name
        if block is None:
            block = t.block[i]
        symbol.block = block
        symbol.declaration = declaration
        declaration.ts_sources.append(symbol)
        expression = i in t.class_expressions
        if expression or (block != -1 and block not in self.namespaces):
            # A local conformer still needs K2, but does not enter the template
            # inventory. Expression names belong to the expression itself.
            symbol.local = True
            if name != _DECL_TS_ANONYMOUS:
                start, end = (i, t.after[self.nominals[i][1]] - 1) if expression else (block, None)
                self.bind(name, start, symbol, end=end, type_use=True)
                if symbol.kind in _DECL_TS_VALUES:
                    self.bind(name, start, symbol, end=end)
            yield declaration
            return
        exports = self.exports.get((block, name), {}).copy()
        prefixes = set(self.prefixes(i))
        if "default" in prefixes:
            exports["default"] = False
        elif implicit or block in self.ambient or "export" in prefixes:
            exports[name] = False
        declaration.namespace = namespace
        declaration.exported = not namespace or name in exports
        prefix = namespace + "." if namespace else ""
        if name != _DECL_TS_ANONYMOUS:
            declaration.name = prefix + name
            self.definitions.setdefault(declaration.name, []).append(symbol)
        for alias, typed in exports.items():
            self.published.setdefault(prefix + alias, []).append((symbol, typed))
        yield declaration

    def bind(self, name, opening, symbol, *, end=None, type_use=False):
        if end is None:
            end = self.tokens.after.get(opening, self.tokens.size + 1) - 1
        table = self.local_types if type_use else self.values
        table.setdefault(name, []).append((opening, end, symbol))

    def local(self, name, pos, *, type_use=False):
        table = self.local_types if type_use else self.values
        matches = (item for item in table.get(name, ()) if item[0] < pos < item[1])
        nearest = max(matches, key=lambda item: item[0], default=None)
        return nearest[2] if nearest else None

    def parameters(self, params, end):
        t = self.tokens
        for a, b in t.parts(params + 1, t.after[params] - 1, {","}):
            for key, evidence, members in t.binding_entries(a, b):
                symbol = _DeclTsSymbol(self, key, "parameter", evidence, members)
                self.bind(t[key], params, symbol, end=end)

    def method_parameters(self, params, end):
        t = self.tokens
        body = t.after[params]
        if t[body] == ":":
            body = t.type_end(body + 1, end)
        if body < end and t[body] == "{":
            self.function_bodies.add(body)
            self.parameters(params, t.after[body] - 1)
            return t.after[body] - 1
        if body > t.after[params]:
            self.parameters(params, body)
        return None

    def arrow_parameters(self, params, arrow):
        t = self.tokens
        if t[arrow + 1] == "{":
            self.function_bodies.add(arrow + 1)
            end = t.after[arrow + 1] - 1
        else:
            # An expression body ends at its enclosing argument, initializer
            # or statement boundary. Skip nested calls and object literals.
            end = t.size
            questions = 0
            for j in t.top(arrow + 1, t.size):
                if t[j] in (",", ";", ")", "]", "}") or t.boundary(arrow + 1, j):
                    end = j
                    break
                if t[j] == "?":
                    questions += 1
                elif t[j] == ":":
                    if not questions:
                        end = j
                        break
                    questions -= 1
        if t[params] == "(":
            self.parameters(params, end)
        else:
            self.bind(t[params], arrow, _DeclTsSymbol(self, params, "parameter"), end=end)

    def variables(self, i):
        t = self.tokens
        block = t.block[i]
        kind = t[i]
        end = t.after.get(block, t.size + 1) - 1
        loop_end = None
        if kind == "function":
            first = i + 1 + (t[i + 1] == "*")
            params = t.skip_angles(first + bool(t.identifier(first)))
            if t[params] != "(" or params not in t.after:
                return
            body_end = self.method_parameters(params, end)
            if not t.identifier(first):
                return
            if self.expression_name(i):
                if body_end is not None:
                    self.bind(t[first], i, _DeclTsSymbol(self, first, kind, True), end=body_end)
                return
            items = [(first, first + 1)]
        else:
            if t[i + 1] == "enum":
                return
            if kind == "var":
                while block != -1 and block not in self.function_bodies and block not in self.namespaces:
                    block = t.block[block]
            header = i - 1
            if t[header] == "(" and (t[i - 2] == "for" or (t[i - 2] == "await" and t[i - 3] == "for")):
                body = t.after[header]
                if kind != "var":
                    loop_end = t.statement_end(body, end)
                # Only the separator immediately following a binding or pattern
                # introduces iteration. An initializer may itself refer to `of`.
                after = t.after.get(i + 1, i + 2)
                limit = after if t[after] in ("in", "of") else body - 1
                items = t.parts(i + 1, limit, {",", ";"})
            else:
                items = t.parts(i + 1, end, {",", ";"}, lines=True)
        for a, b in items:
            entries = [(a, True, {})] if kind == "function" else t.binding_entries(a, b)
            for key, evidence, members in entries:
                name = t[key]
                symbol = _DeclTsSymbol(self, key, kind, evidence, members)
                if loop_end is not None:
                    self.bind(name, header, symbol, end=loop_end)
                elif block != -1 and block not in self.namespaces:
                    self.bind(name, block, symbol)
                else:
                    # Module and namespace values share lexical precedence with
                    # nominal declarations. Only inner scopes use the local table.
                    yield from self.publish(_DeclType(name, kind, "typescript", ""), i, symbol, block=block)
            if t[b] != ",":
                break

    def collect_members(self, declaration, symbol, start, end, *, parameter=False):
        t = self.tokens
        interface = declaration.kind == "interface"
        separators = {","} if parameter else ({",", ";"} if interface else {";"})
        for a, b in t.parts(start, end, separators, lines=not parameter, methods=not interface and not parameter):
            if t[a] == "static" and t[a + 1] == "{":
                self.function_bodies.add(a + 1)
                continue
            head = t.member(a, b)
            if not head or t.key(head[0]) is None:
                continue
            key, modifiers, pos, optional = head
            if parameter and not modifiers.intersection({"public", "private", "protected", "readonly", "override"}):
                continue
            name = t.key(key)
            declaration.members.add(name)
            method = t[pos] == "("
            if method and pos in t.after and name == "constructor" and not interface:
                self.collect_members(declaration, symbol, pos + 1, t.after[pos] - 1, parameter=True)
                continue
            if modifiers.intersection({"private", "protected"}):
                continue
            if method:
                evidence, members = not modifiers.intersection({"get", "set"}), {}
            else:
                evidence, members = t.field(pos, b)
            if "static" in modifiers:
                symbol.members[name,] = evidence
                symbol.members.update(((name, *k), v) for k, v in members.items())
                if not method and "accessor" not in modifiers:
                    symbol.static_fields.add(name)
                continue
            if optional or "abstract" in modifiers:
                continue
            if isinstance(evidence, tuple):
                declaration.ts_field_refs.add((name, evidence, self, key))
            if interface:
                declaration.required.add((name, "method" if evidence is True else "property"))
            elif evidence is True:
                declaration.funcs.add(name)
            else:
                declaration.fields.add(name)

    def declarations(self):
        if self._declarations is None:
            self._declarations = [d for d in self._collect() if "Placeholder" not in d.name]
        return self._declarations

    def index_methods(self):
        """Identify method scopes before assigning any nested var declarations."""
        t = self.tokens
        bodies = {t.pos[opened]: ",;\n" if t[i] == "interface" else ";}\n"
                  for i, (_, opened, _) in self.nominals.items()}
        self.annotations, self.type_arrows = _decl_annotation_types(t.text, "typescript", self.source, bodies)
        for opened, separators in bodies.items():
            opening = t.index[opened]
            end = t.after.get(opening, t.size + 1) - 1
            for a, b in t.parts(opening + 1, end, set(separators) & {",", ";"},
                                lines="\n" in separators, methods="}" in separators):
                head = t.member(a, b)
                if not head or t[head[2]] != "(":
                    continue
                key, _, params, _ = head
                if params in t.after:
                    self.method_parameters(params, b)
                self.method_names.add(t.pos[key])
                # The type parameters immediately precede the argument list,
                # even for optional methods and bracketed literal keys.
                if t[params - 1] == ">" and params - 1 in t.opening:
                    self.method_params.add(t.pos[t.opening[params - 1]])

    def _collect(self):
        t = self.tokens
        self.index_methods()
        parameter_arrows = set()
        for i, kind in enumerate(t.words):
            if t[i - 1] in (".", "?.", "#"):
                continue
            if i in self.defaults:
                start, end = self.defaults[i]
                symbol = _DeclTsSymbol(self, start, "const", t.expression(start, end),
                                       t.object_members(start, end))
                yield from self.publish(_DeclType("default", "const", "typescript", ""), i, symbol,
                                        implicit=True)
                continue
            if kind == "catch" and t[i + 1] == "(":
                body = t.after[i + 1]
                if t[body] == "{":
                    self.parameters(i + 1, t.after[body] - 1)
            if kind == ")" and i in t.opening:
                arrow = i + 1
                if t[arrow] == ":":
                    arrow = t.type_end(arrow + 1, t.size, arrow_return=True)
                if t[arrow] == "=>":
                    parameter_arrows.add(arrow)
                    self.arrow_parameters(t.opening[i], arrow)
            elif t.identifier(i) and t[i + 1] == "=>" and i + 1 not in parameter_arrows:
                self.arrow_parameters(i, i + 1)
            if kind in ("function", "let", "const", "var"):
                yield from self.variables(i)
                continue
            if kind == "namespace":
                path = t.path(i + 1, t.size)
                if path and path[2] in self.namespaces:
                    parts = path[0].split(".")
                    for depth in range(1, len(parts) + 1):
                        d = _DeclType(".".join(parts[:depth]), kind, "typescript", "")
                        yield from self.publish(d, i, _DeclTsSymbol(self, i, kind), implicit=depth > 1)
                continue
            if i in self.nominals:
                name, opening, bases = self.nominals[i]
                if (name == _DECL_TS_ANONYMOUS and not bases and t[i - 1] != "default"
                        and i not in t.class_expressions):
                    continue
            elif kind in ("type", "enum") and t.identifier(i + 1):
                name = t[i + 1]
                opening = t.skip_angles(i + 2)
                if t[opening] != ("=" if kind == "type" else "{"):
                    continue
                bases = []
            else:
                continue
            if (i not in t.class_expressions and name != _DECL_TS_ANONYMOUS
                    and not re.fullmatch(_DECL_TS_TYPE_NAME, name)):
                continue
            d = _DeclType(name, kind, "typescript", "")
            symbol = t.class_expressions[i][1] if i in t.class_expressions else _DeclTsSymbol(self, i, kind)
            if kind == "type":
                start = opening + 1
                self.type_initializers.add(t.pos[start])
                end = t.type_end(start, t.size)
                symbol.evidence = t.signature(start, end)
                if isinstance(symbol.evidence, tuple):
                    d.bases.add(symbol.evidence[1])
            else:
                end = t.after.get(opening, t.size + 1) - 1
                d.start = t.pos[opening]
                d.end = t.pos[end] + (end < t.size)
                d.body = t.text[d.start + 1:t.pos[end]]
                for base, _, clause in bases:
                    if base != name:
                        d.bases.add(base)
                        if kind == "class" and clause == "extends":
                            symbol.superclass = base
                if kind == "enum":
                    for a, b in t.parts(opening + 1, end, {","}):
                        if (a + 1 == b or t[a + 1] == "=") and (key := t.key(a)):
                            d.cases.add(key)
                else:
                    if kind == "interface":
                        symbol.evidence = t.call_signature(opening)
                    self.collect_members(d, symbol, opening + 1, end)
            if symbol.evidence is True:
                d.ts_kinds.add("callable")
            yield from self.publish(d, i, symbol)


# Share the recognised names with the lexical fallback for incomplete fragments.
_DECL_PYTHON_ALIAS_FACTORIES = ("NewType", "Literal", "Annotated")
_DECL_PYTHON_TYPE_PARAMETERS = ("TypeVar", "ParamSpec", "TypeVarTuple")
_DECL_PYTHON_BUILTIN_GENERICS = "dict list set tuple frozenset type".split()
_DECL_PYTHON_STDLIB_GENERICS = {"collections.deque", "collections.defaultdict", "typing.IO", "weakref.ref"}
_DECL_PYTHON_GENERICS = _DECL_PYTHON_BUILTIN_GENERICS + (
    "Dict List Set Tuple FrozenSet Union Optional Callable Sequence Mapping Iterable Iterator "
    "ClassVar Final Awaitable Coroutine Generator AsyncIterator AsyncIterable Type Generic Protocol "
    "NamedTuple TypedDict Deque DefaultDict Counter OrderedDict ChainMap"
).split()
_DECL_PYTHON_TYPE_ARGS = "int str bytes bool float complex object".split() + _DECL_PYTHON_BUILTIN_GENERICS
_DECL_PYTHON_VALUE_ORIGINS = (ast.Constant, ast.Tuple, ast.Set, ast.Call, ast.UnaryOp, ast.BinOp)
_DECL_PYTHON_IMPLICIT_ALIASES = (
    rf"(?m)^(?P<name>[A-Z]\w*)\s*=\s*(?:{'|'.join(_DECL_PYTHON_ALIAS_FACTORIES)})\s*[\[(]",
    rf"(?m)^(?P<name>[A-Z]\w*)\s*=\s*(?:{'|'.join(_DECL_PYTHON_GENERICS)})\s*\[",
    r"(?m)^(?P<name>[A-Z]\w*)\s*=\s*"
    r"(?!(?:Literal|Annotated)\s*\[)[A-Z]\w*\s*"
    rf"\[\s*(?:[A-Z]\w*|{'|'.join(_DECL_PYTHON_TYPE_ARGS)}|None\b|\.\.\.)",
)


def _decl_parse(code, lang, *, file="", python=None, source=None):
    """Parse the type declarations and members of one code snippet."""
    if lang == "typescript":
        return _DeclTsBindings(code, file).declarations()
    if lang == "python":
        python = python or _DeclPythonUses.parse(code)
        if python:
            return [decl for decl in python.declarations if "Placeholder" not in decl.name]
    cleaned = _decl_clean(code, lang)
    found = []
    decl_positions = []
    patterns = []
    if lang == "swift":
        patterns.append(
            r"\b(?P<kind>class|struct|enum|protocol|actor|typealias|extension)\s+"
            r"(?P<name>" + _DECL_TYPE_NAME + r"(?:\.[A-Z]\w*)*)"
        )
    elif lang == "kotlin":
        patterns.append(
            r"\b(?P<kind>class|interface|object|typealias)\s+(?P<name>" + _DECL_KOTLIN_DECL_NAME + r")"
        )
        # A capitalised function is a callable declaration, not a type: Compose UI is built
        # from `@Composable fun FooScreen(`. Modifiers and annotations may precede `fun`, and
        # an extension receiver (`fun Modifier.Foo(`) may sit between `fun` and the name. The
        # callable is kept apart from the type declarations, so a call resolves but `: Name`
        # does not, and K3 never reads a function's parameters as constructor labels.
        patterns.append(r"\b(?P<kind>fun)\b")
    elif lang == "rust":
        patterns.append(
            r"\b(?:pub(?:\([^)]*\))?\s+)?(?P<kind>struct|enum|trait|union|type)\s+(?P<name>[A-Z]\w*)"
        )
    elif lang in ("c", "cpp"):
        # Export macros can sit between a C++ class key and its name. Require
        # a following declaration so an upper-case tag still names itself.
        visibility = (r"(?:[A-Z][A-Z0-9_]*_(?:API|PUBLIC|EXPORT)\s+"
                      r"(?=[A-Z]\w*\s*(?:final\b|[:{;])))?" if lang == "cpp" else "")
        patterns.append(r"\b(?P<kind>struct|class|enum(?:\s+class)?|union)\s+"
                        + visibility + r"(?P<name>[A-Z]\w*)")
        if lang == "cpp":
            patterns.append(r"\busing\s+(?P<name>[A-Z]\w*)\s*=")
    elif lang == "goose":
        patterns.append(r"\b(?P<kind>struct|enum|type)\s+(?P<name>[A-Z]\w*)")
    elif lang == "python":
        # Retain the lexical fallback for incomplete snippets.
        patterns.append(r"\b(?P<kind>class)\s+(?P<name>" + _DECL_TYPE_NAME + ")")
        patterns.append(r"(?m)^(?P<kind>type)\s+(?P<name>[A-Z]\w*)\s*=")
        patterns.append(r"(?m)^(?P<name>[A-Z]\w*)\s*:\s*TypeAlias\s*=")
        patterns.extend(_DECL_PYTHON_IMPLICIT_ALIASES)
    if lang == "rust":
        for leaf, exported in _decl_rust_imports(cleaned):
            original, alias = leaf.groups()
            if alias and alias[0].isupper() and original[0].isupper():
                alias_decl = _DeclType(alias, "typealias", lang, "")
                alias_decl.exported = exported
                found.append(alias_decl)
                decl_positions.append(leaf.start(2))
    elif lang == "kotlin":
        # `import a.b.Type as Alias` declares the local name Alias, which a type position may
        # name (Compose UI uses it where a composable and an SDK model share a name). The
        # import itself names the original type and is scanned as a use, so both must resolve.
        for match in _DECL_KOTLIN_IMPORT.finditer(cleaned):
            alias = match.group("alias")
            if not alias or not (re.fullmatch(_DECL_KOTLIN_DECL_NAME, match.group("leaf"))
                                 and re.fullmatch(_DECL_KOTLIN_DECL_NAME, alias)):
                continue
            alias_decl = _DeclType(alias.strip("`"), "typealias", lang, "")
            alias_decl.exported = False
            alias_decl.bases.add(match.group("leaf").strip("`"))
            found.append(alias_decl)
            decl_positions.append(match.start())
    # C++ template<class Value> declares a local parameter, not a stack type.
    cpp_params = (_decl_generic_types(cleaned, lang)[0]
                  if lang == "cpp" and "template" in cleaned else {})
    for pattern in patterns:
        for match in re.finditer(pattern, cleaned):
            kind = match.groupdict().get("kind") or "type"
            if kind == "fun":
                name, receiver = _decl_kotlin_callable(cleaned, match.end())
                if not receiver and not (name and name[0].isupper()):
                    continue
            else:
                name = match.group("name")
            if lang == "kotlin" and kind != "fun":
                name = name.strip("`")
            # Keep parameterized Kotlin owners until nested variants have
            # recorded their enclosing declarations. They bind no concrete name.
            if not name or ("Placeholder" in name and lang != "kotlin"):
                continue
            if kind == "class" and any(lo < match.start() < hi for lo, hi in cpp_params.get(name, ())):
                continue
            declaration = _DeclType(name, kind, lang, "")
            if source is not None:
                declaration.line = source.line_at(match.start())
            if lang == "kotlin" and kind == "class":
                declaration.abstract = bool(re.search(
                    r"\b(?:abstract|sealed)\s+(?:(?:public|private|internal|protected|inner)\s+)*$",
                    cleaned[:match.start()],
                ))
            if lang in _DECL_MODIFIERS and _decl_is_private(cleaned, match.start(), lang):
                declaration.exported = False
            if kind == "fun":
                declaration.receiver = receiver
                # A callable declares a call and nothing else: no bases, no constructor
                # labels and no body members. K1 resolves `Name(` against it; a type
                # position and K3 never see it (it lives in the callable bucket).
                found.append(declaration)
                decl_positions.append(match.start())
                continue
            tail = cleaned[match.end():]
            body = ""
            opened = ended = None
            if lang == "swift":
                before = tail.split("{", 1)[0]
                if kind != "typealias":
                    colon = _decl_find_supertype_colon(before)
                    if colon is not None:
                        declaration.bases |= _decl_base_names(
                            before[colon + 1:], name, source, match.end() + colon + 1)
                    body, opened, ended = _decl_brace_body(cleaned, match.end())
                    declaration.body = body
                    declaration.start, declaration.end = opened, ended
                else:
                    alias = re.match(r"\s*=\s*([A-Z]\w*(?:\.[A-Z]\w*)*)", tail)
                    if alias:
                        declaration.bases.add(alias.group(1))
            elif lang == "kotlin":
                if kind == "typealias":
                    alias = re.match(r"\s*=\s*(" + _DECL_KOTLIN_DECL_NAME + r"(?:\.[A-Z]\w*)*)", tail)
                    if alias:
                        declaration.bases.add(alias.group(1).strip("`"))
                else:
                    # Bound header scanning to this declaration so bodyless Kotlin classes/objects
                    # never steal a subsequent declaration's `{ ... }` body or supertypes.
                    hdr_end = len(cleaned)
                    brace_pos = None
                    pdepth = adepth = sdepth = 0
                    i = match.end()
                    n_clean = len(cleaned)
                    while i < n_clean:
                        ch = cleaned[i]
                        if ch == "(":
                            pdepth += 1
                        elif ch == ")" and pdepth > 0:
                            pdepth -= 1
                        elif pdepth:
                            # A primary constructor default can contain comparisons.
                            i += 1
                            continue
                        elif ch == "<":
                            adepth += 1
                        elif ch == ">" and adepth > 0 and (i == 0 or cleaned[i - 1] != "-"):
                            adepth -= 1
                        elif ch == "[":
                            sdepth += 1
                        elif ch == "]" and sdepth > 0:
                            sdepth -= 1
                        elif pdepth == 0 and adepth == 0 and sdepth == 0:
                            if ch == "{":
                                hdr_end = i
                                brace_pos = i
                                break
                            if ch in (";", "}"):
                                hdr_end = i
                                break
                            if ch == "\n":
                                before_nl = cleaned[match.end():i].rstrip()
                                prev_non_ws = before_nl[-1:]
                                rest = cleaned[i + 1:].lstrip()
                                if prev_non_ws in (",", ":") or re.search(r"\bwhere$", before_nl):
                                    i += 1
                                    continue
                                if rest and re.match(
                                    r"(?:\{|:|,|where\b|(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:private|internal|public|protected)\s+)?constructor\b)",
                                    rest,
                                ):
                                    i += 1
                                    continue
                                hdr_end = i
                                break
                        i += 1
                    before = cleaned[match.end():hdr_end]
                    colon = _decl_find_supertype_colon(before)
                    if colon is not None:
                        declaration.bases |= _decl_base_names(
                            before[colon + 1:], name, source, match.end() + colon + 1)
                    if brace_pos is not None:
                        body, opened, ended = _decl_brace_body(cleaned, brace_pos)
                        declaration.body = body
                        declaration.start, declaration.end = opened, ended
            elif lang == "rust":
                if kind != "type":
                    # Stop at ';' so Rust tuple/unit structs do not steal the next item's `{ ... }`.
                    pdepth = adepth = sdepth = 0
                    brace_pos = None
                    i = match.end()
                    n_clean = len(cleaned)
                    while i < n_clean:
                        ch = cleaned[i]
                        if ch == "(":
                            pdepth += 1
                        elif ch == ")" and pdepth > 0:
                            pdepth -= 1
                        elif ch == "<":
                            adepth += 1
                        elif ch == ">" and adepth > 0 and (i == 0 or cleaned[i - 1] != "-"):
                            adepth -= 1
                        elif ch == "[":
                            sdepth += 1
                        elif ch == "]" and sdepth > 0:
                            sdepth -= 1
                        elif pdepth == 0 and adepth == 0 and sdepth == 0:
                            if ch == ";":
                                break
                            if ch == "{":
                                brace_pos = i
                                break
                        i += 1
                    if brace_pos is not None:
                        body, opened, ended = _decl_brace_body(cleaned, brace_pos)
                        declaration.body = body
                        declaration.start, declaration.end = opened, ended
            elif kind not in ("typealias", "type"):
                body, opened, ended = _decl_brace_body(cleaned, match.end())
                declaration.body = body
                declaration.start, declaration.end = opened, ended
            declaration.inits = []
            if lang == "swift":
                body = re.sub(
                    r"\b(static|class|public|private|internal|package|fileprivate|open|final|override|nonisolated)"
                    r"[ \t]*\n\s*(?=\w)", r"\1 ", body)
                init_labels, init_required = [], set()
                if kind == "protocol":
                    for line in _decl_top_lines(body):
                        stripped = line.strip()
                        func = re.match(
                            r"(?:@\w+(?:\([^)]*\))?\s+)*"
                            r"(?:(?:static|class|mutating|nonisolated|consuming|borrowing)\s+)*"
                            r"func\s+(\w+)", stripped,
                        )
                        if func:
                            static = re.search(r"\b(?:static|class)\b", stripped[:func.start(1)])
                            declaration.required.add((func.group(1), "static method" if static else "method"))
                        prop = re.match(
                            r"(?:@\w+(?:\([^)]*\))?\s+)*"
                            r"(?:(?:static|class|nonisolated)\s+)*"
                            r"var\s+(\w+)\s*:", stripped,
                        )
                        if prop:
                            static = re.search(r"\b(?:static|class)\b", stripped[:prop.start(1)])
                            declaration.required.add((prop.group(1), "static property" if static else "property"))
                        init = re.match(
                            r"(?:@\w+(?:\([^)]*\))?\s+)*"
                            r"(?:(?:required|nonisolated)\s+)*"
                            r"init[?!]?(?:<[^>]*>)?\s*\(", stripped,
                        )
                        if init:
                            declaration.required.add(("init", "method"))
                for line in _decl_top_lines(body):
                    stripped = line.strip()
                    prop = re.match(
                        r"(?:@\w+(?:\([^)]*\))?\s+)*"
                        r"(?:(?:public|package|private|internal|fileprivate|open|final|static|class|override|mutating|nonisolated|consuming|borrowing|weak|unowned|lazy|dynamic)\s+|(?:private|internal|package)\(set\)\s+)*"
                        r"(let|var)\s+(\w+)\s*(?=:|=|$)", stripped
                    )
                    if prop:
                        binding, field = prop.groups()
                        if re.search(r"\b(?:static|class)\b", stripped[:prop.start(1)]):
                            declaration.statics.add(field)
                            continue
                        declaration.members.add(field)
                        declaration.fields.add(field)
                        suffix = stripped[prop.end():]
                        brace = suffix.find("{")
                        head = suffix[:brace] if brace >= 0 else suffix
                        defaulted = "=" in head
                        observer = brace >= 0 and bool(
                            re.search(
                                rf"\b{binding}\s+{re.escape(field)}\s*:[^={{;]*\{{\s*(?:willSet|didSet)\b",
                                body,
                            )
                        )
                        if not defaulted and (brace < 0 or observer):
                            init_labels.append(field)
                            init_required.add(field)
                        elif defaulted and binding == "var":
                            init_labels.append(field)
                    func = re.match(
                        r"(?:@\w+(?:\([^)]*\))?\s+)*"
                        r"(?:(?:public|package|private|internal|fileprivate|open|final|static|class|override|mutating|nonisolated|consuming|borrowing)\s+)*"
                        r"func\s+(\w+)", stripped
                    )
                    if func:
                        if re.search(r"\b(?:static|class)\b", stripped[:func.start(1)]):
                            declaration.static_funcs.add(func.group(1))
                        else:
                            declaration.members.add(func.group(1))
                            declaration.funcs.add(func.group(1))
                    if kind == "enum" and stripped.startswith("case "):
                        for part in _decl_split_top(stripped[5:]):
                            if case := re.match(r"\s*(\w+)", part):
                                declaration.members.add(case.group(1))
                                declaration.cases.add(case.group(1))
                for init in re.finditer(
                    r"(?m)^\s*(?:@\w+(?:\([^)]*\))?\s+)*"
                    r"(?:(?:public|package|private|internal|fileprivate|required|convenience|override|nonisolated)\s+)*"
                    r"(?<!\.)init[?!]?(?:<[^>]*>)?\s*\(", body,
                ):
                    prefix = body[:init.start()]
                    if (prefix.count("{") != prefix.count("}")
                            or prefix.count("(") != prefix.count(")")):
                        continue
                    args, _ = _decl_balanced(body, init.end() - 1)
                    labels, required, _ = _decl_params(args, "swift")
                    declaration.inits.append((labels, required))
                    declaration.members.add("init")
                    declaration.funcs.add("init")
                if kind == "extension":
                    for members, category in ((declaration.funcs, "method"), (declaration.fields, "property"),
                                              (declaration.static_funcs, "static method"),
                                              (declaration.statics, "static property")):
                        declaration.defaults.update((member, category) for member in members)
                if kind == "struct" and not declaration.inits:
                    declaration.inits.append((init_labels, init_required))
                    declaration.members.add("init")
                    declaration.funcs.add("init")
            elif lang == "kotlin":
                open_paren = _decl_match_kotlin_primary_ctor(tail, 0)
                if open_paren is not None:
                    args, _ = _decl_balanced(tail, open_paren)
                    labels, required, _ = _decl_params(args, "kotlin", declaration.fields)
                    declaration.inits.append((labels, required))
                    declaration.members.update(declaration.fields)
                for line in _decl_kotlin_members(body):
                    stripped = line.strip()
                    prop = re.match(
                        r"(?:(?:public|private|internal|protected|override|open|final|abstract|lateinit|const)\s+)*"
                        r"(?:val|var)\s+(" + _DECL_KOTLIN_SEGMENT + ")", stripped
                    )
                    if prop:
                        prop_name = prop.group(1).strip("`")
                        declaration.members.add(prop_name)
                        declaration.fields.add(prop_name)
                        if kind == "interface":
                            member = (prop_name, "property")
                            declaration.required.add(member)
                            if "=" in stripped or re.search(r"\bget\s*\(", stripped[prop.end():]):
                                declaration.defaults.add(member)
                    func = re.match(
                        r"(?:(?:public|private|internal|protected|override|open|final|abstract|suspend|inline|operator|infix|tailrec)\s+)*"
                        r"fun\s+(" + _DECL_KOTLIN_SEGMENT + r")", stripped
                    )
                    if func:
                        method_name = func.group(1).strip("`")
                        declaration.members.add(method_name)
                        abstract = "abstract" in func.group().split()
                        if not abstract:
                            declaration.funcs.add(method_name)
                        if kind == "interface" or abstract:
                            member = (method_name, "method")
                            declaration.required.add(member)
                            paren = stripped.find("(", func.end())
                            after = _decl_group_end(stripped, paren, 1) if paren >= 0 else None
                            if after and re.search(r"[{=]", stripped[after:]):
                                declaration.defaults.add(member)
                for sec in re.finditer(
                    r"(?m)^\s*(?:@\w+(?:\([^)]*\))?\s+)*"
                    r"(?:(?:public|private|internal|protected|override)\s+)*constructor\s*\(",
                    body,
                ):
                    prefix = body[:sec.start()]
                    if (prefix.count("{") != prefix.count("}")
                            or prefix.count("(") != prefix.count(")")):
                        continue
                    args, _ = _decl_balanced(body, sec.end() - 1)
                    labels, required, _ = _decl_params(args, "kotlin")
                    declaration.inits.append((labels, required))
                if not declaration.inits:
                    declaration.inits.append(([], set()))
            elif lang == "rust":
                if kind == "trait":
                    for line in _decl_top_lines(body):
                        stripped = line.strip()
                        func = re.match(
                            r"(?:(?:pub|async|unsafe|const)\s+)*fn\s+(\w+)", stripped
                        )
                        if func:
                            declaration.required.add((func.group(1), "method"))
                            declaration.members.add(func.group(1))
                            declaration.funcs.add(func.group(1))
                        assoc = re.match(r"type\s+(\w+)", stripped)
                        if assoc:
                            declaration.required.add((assoc.group(1), "type"))
                else:
                    for line in _decl_top_lines(body):
                        stripped = line.strip()
                        field = re.match(r"(?:pub(?:\([^)]*\))?\s+)?(\w+)\s*:", stripped)
                        if field:
                            declaration.members.add(field.group(1))
                            declaration.fields.add(field.group(1))
                        func = re.match(
                            r"(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+(\w+)",
                            stripped
                        )
                        if func:
                            declaration.members.add(func.group(1))
                            declaration.funcs.add(func.group(1))
                        case = re.match(r"([A-Z]\w*)\s*(?:\(|\{|,|$)", stripped)
                        if kind == "enum" and case:
                            declaration.cases.add(case.group(1))
                            declaration.members.add(case.group(1))
                    if kind == "enum":
                        for case in _decl_enum_variants(body):
                            declaration.cases.add(case)
                            declaration.members.add(case)
                    if kind == "struct":
                        labels, required = [], set()
                        for line in _decl_top_lines(body):
                            field = re.match(
                                r"\s*(?:pub(?:\([^)]*\))?\s+)?(\w+)\s*:\s*([^,]+)", line
                            )
                            if field:
                                labels.append(field.group(1))
                                required.add(field.group(1))
                        declaration.inits.append((labels, required))
            elif lang == "python":
                for line in _decl_top_lines(body):
                    stripped = line.strip()
                    func = re.match(r"(?:async\s+)?def\s+(\w+)\s*\(", stripped)
                    if func:
                        declaration.members.add(func.group(1))
                        declaration.funcs.add(func.group(1))
                    field = re.match(r"(\w+)\s*:\s*", stripped)
                    if field:
                        declaration.members.add(field.group(1))
                        declaration.fields.add(field.group(1))
            found.append(declaration)
            decl_positions.append(match.start())
    # Keep leaf names for lexical lookup, but merge only within the same enclosing type.
    if len(decl_positions) == len(found):
        for idx, decl in enumerate(found):
            pos = decl_positions[idx]
            owners = []
            for outer in found:
                if (outer is not decl and outer.start is not None and outer.end is not None
                        and outer.start < pos < outer.end):
                    decl.enclosing.add(outer.name)
                    owners.append((outer.start, outer.name))
            if lang in ("swift", "kotlin") and decl.kind != "fun":
                decl.namespace = ".".join(name for _, name in sorted(owners))
    # A local or member extension is confined to its lexical block, even
    # when the enclosing class has a placeholder name and no type entry.
    if lang == "kotlin" and any(decl.receiver for decl in found):
        spans = list(_decl_group_spans(cleaned, "{", "}"))
        for decl, pos in zip(found, decl_positions):
            if decl.receiver:
                decl.start, decl.end = next(((a, b) for a, b in spans if a < pos < b), (None, None))
    return [decl for decl in found if "Placeholder" not in decl.name]


def _decl_manifest_reason(code, key, file):
    lower = ("%s %s" % (file, key)).lower()
    for word in DECLARATIONS_MANIFEST_WORDS:
        if word in lower:
            return word
    stripped = code.lstrip()
    first = stripped.splitlines()[0].strip() if stripped else ""
    lowered = first.lower()
    if stripped.startswith("<"):
        return "XML"
    if lowered.startswith("// swift-tools-version") or lowered.startswith("package.swift"):
        return "SwiftPM manifest"
    if re.search(r"(?m)^\s*plugins\s*\{", stripped) and re.search(r"\bid\s*\(", stripped):
        return "Gradle build"
    if re.search(r"(?m)^\s*dependencies\s*\{", stripped) and "implementation" in stripped:
        return "Gradle build"
    if re.search(r"(?m)^\s*-(?:keep|keepclassmembers|dontwarn|assumenosideeffects)\b", stripped):
        return "ProGuard rules"
    file_header = re.match(r"\s*(?://|#|/\*)\s*([\w./-]+\.\w+)\s*$", first)
    if file_header:
        name = file_header.group(1).lower()
        if name.endswith(DECLARATIONS_MANIFEST_SUFFIXES):
            return "file header " + name.rsplit(".", 1)[-1]
    return None


def _decl_detect_lang(text, target_langs):
    if len(target_langs) == 1:
        return target_langs[0]
    scores = {}
    for lang in target_langs:
        score = 0
        for pattern, weight in DECLARATIONS_LANG_MARKERS.get(lang, ()):
            score += weight * len(re.findall(pattern, text, re.M))
        scores[lang] = score
    best = max(scores, key=scores.get) if scores else None
    return best if best and scores[best] > 0 else (target_langs[0] if target_langs else None)


# The opening run is indivisible, even if a shorter run occurs inside the sample.
_DECL_FENCE = re.compile(
    r"(?ms)^[ \t]*(?P<run>(?P<char>[`~])(?P=char){2,}+)[ \t]*(?P<info>[A-Za-z0-9_+#.-]*)[^\n]*\n"
    r"(?P<code>.*?)^[ \t]*(?P=run)(?P=char)*[ \t]*$"
)


def _decl_toml_lines(body, line, basic):
    """Map decoded line starts and intra-line fold columns to physical lines."""
    if not basic or "\\" not in body:
        return range(line, line + body.count("\n") + 1), {}
    lines = [line]
    folds = {}
    column = 0
    cr = False
    escapes = r"\n|\\(?:[ \t]*\n[ \t\n]*|u[0-9A-Fa-f]{4}|U[0-9A-Fa-f]{8}|x[\da-fA-F]{2}|.)|[^\\\n]+"
    for match in re.finditer(escapes, body):
        token = match[0]
        if token.startswith("\\") and "\n" in token:
            line += token.count("\n")
            if column:
                folds.setdefault(len(lines) - 1, []).append((column, line))
            else:
                lines[-1] = line
            continue
        if token == "\n":
            line += 1
        elif token.startswith(("\\u", "\\U", "\\x")):
            token = chr(int(token[2:], 16))
        if token in ("\r", r"\r"):
            lines.append(line)
            column = 0
            cr = True
        else:
            if token in ("\n", r"\n"):
                column = 0
                if cr:
                    lines[-1] = line
                else:
                    lines.append(line)
            else:
                column += 1 if token.startswith("\\") else len(token)
            cr = False
    return lines, folds


def _decl_toml_values(text, *, with_spans=False):
    """Let tomllib assign every value to its actual table, dotted key and array.

    tomllib has no span API. Prefix each string *value* with its source index,
    after the optional trimmed newline. Keys and delimiters stay untouched, so
    repeated strings, interleaved tables and inline objects keep their identity.
    """
    chunks, spans, containers = [], [], []
    pos = previous = 0
    line = 1
    value = False
    while pos < len(text):
        char = text[pos]
        if char == "#":
            end = text.find("\n", pos)
            pos = len(text) if end < 0 else end
            continue
        if char.isspace():
            line += char == "\n"
            pos += 1
            continue
        if char in "\"'":
            end = _toml_string_end(text, pos)
            if value:
                width = 3 if text.startswith(char * 3, pos) else 1
                start = pos + width
                trimmed = width == 3 and text.startswith("\n", start)
                start += trimmed
                chunks.extend((text[previous:start], str(len(spans)), ":"))
                previous = start
                spans.append((line + trimmed, char == '"', start, end - width))
            line += text.count("\n", pos, end)
            pos = end
            value = False
            continue
        if value and char in "[{":
            containers.append(char)
            value = char == "["
        else:
            if char in "]}" and containers:
                containers.pop()
            value = char == "=" or (char == "," and containers[-1:] == ["["])
        pos += 1
    chunks.append(text[previous:])

    def strings(node, path=()):
        if isinstance(node, dict):
            for key, child in node.items():
                yield from strings(child, (*path, key))
        elif isinstance(node, list):
            for child in node:
                yield from strings(child, path)
        elif isinstance(node, str):
            index, _, decoded = node.partition(":")
            yield int(index), path, decoded

    for index, path, decoded in sorted(strings(tomllib.loads("".join(chunks)))):
        line, basic, start, end = spans[index]
        if with_spans:
            yield path[-1], decoded, line, start, end
            continue
        raw = text[start:end]
        body = decoded.replace("\r\n", "\n").replace("\r", "\n")
        lines, folds = _decl_toml_lines(raw, line, basic)
        yield path[-1], path[:-1], body, lines, folds


def _decl_example_key(key, segments):
    # Example tables mix code samples with notes about the samples. Fences in
    # those notes still declare their own code snippets.
    return key.endswith("_example") or (key not in ("notes", "title") and any(
        segment in DECLARATIONS_EXAMPLE_TABLES for segment in segments
    ))


def _decl_normalize_placeholders(text, *, surrounding_code=False, typescript=False, folds=None):
    """Preserve compact import, export and binding lists in code and fenced snippets."""
    check_bindings = typescript or "import" in text or "export" in text
    if not DECLARATIONS_PLACEHOLDER.search(text) or not (folds or check_bindings):
        return DECLARATIONS_PLACEHOLDER.subn("Placeholder", text)
    # A quote or comment in prose (or another fence) cannot change a sample's lexer state.
    # Collect positions against the original value before replacing any placeholders.
    spans = []
    if check_bindings:
        spans = [fence.span("code") for fence in _DECL_FENCE.finditer(text)]
        if not spans or surrounding_code:
            spans.append((0, len(text)))
    specifiers = set()
    for left, right in spans:
        bindings = _DeclTsBindings(text[left:right])
        if typescript:
            bindings.declarations()
            specifiers.update(left + pos for pos in bindings.tokens.binding_positions)
        specifiers.update(left + pos for _, _, pos, _, _ in bindings.imports)
        specifiers.update(left + pos for pos in bindings.export_positions)
    count = 0
    shifts = []

    def normalize(match):
        nonlocal count
        if match.start() + 1 in specifiers:
            return match.group()
        count += 1
        if folds:
            row = text.count("\n", 0, match.start())
            if row in folds:
                column = match.start() - text.rfind("\n", 0, match.start()) - 1
                shifts.append((row, column, len(match[0])))
        return "Placeholder"

    normalized = DECLARATIONS_PLACEHOLDER.sub(normalize, text)
    # Apply edits from the end so columns still refer to the original string.
    for row, column, length in reversed(shifts):
        # A fold inside a replaced placeholder takes effect after the replacement.
        end = column + length
        delta = len("Placeholder") - length
        folds[row] = [(max(start, end) + delta if start > column else start, line)
                      for start, line in folds[row]]
    return normalized, count


def _decl_snippets(path, rel, target, target_langs):
    """Every code snippet in one TOML file, with 1-based file line numbers.

    A file that is not UTF-8 is a decode failure, not a lossy read: the scan reports it instead
    of judging snippets from replacement characters.
    """
    text = path.read_text(encoding="utf-8")
    out = []
    for key, segments, body, lines, folds in _decl_toml_values(text):
        table = ".".join(segments)
        wrong = bool(DECLARATIONS_WRONG_KEY.search(key)) or any(
            DECLARATIONS_WRONG_KEY.search(segment) for segment in segments
        )
        head = "\n".join(body.splitlines()[:6])
        if DECLARATIONS_WRONG_TEXT.search(head):
            wrong = True
        excerpt = bool(DECLARATIONS_EXCERPT.search(body))
        # Whether this key holds code, independently of whether the value happens to contain a
        # Markdown fence. A fence used to replace the surrounding code, but for a code key the
        # whole value is code in the target's language: a fenced block inside it is a sample
        # (often in a comment) and is scanned in its own language in addition, never instead.
        explicit = (
            key in DECLARATIONS_CODE_KEYS
            or _decl_example_key(key, segments)
            or (key in ("bad", "good", "wrong", "correct", "incorrect", "right")
                and not re.fullmatch(r"[\w ,.'-]+", body))
        )
        # Some example values describe a file or a mapping in prose. A quoted
        # path or arrow inside actual code doesn't match these leading labels.
        if key == "example" and "\n" not in body and re.match(
                r"(?:[\w./-]+/[\w./-]+\.\w+:\s|[\w /-]+\s→\s)", body.lstrip()):
            explicit = False
        contexts = []
        fences = list(_DECL_FENCE.finditer(body))
        if key == "detail" and not fences and body.lstrip().startswith("`"):
            # Inline Markdown descriptions in example tables are prose.
            continue
        if fences:
            for fence in fences:
                info = fence["info"].lower()
                fence_line = body[:fence.start("code")].count("\n")
                lang = DECLARATIONS_FENCE_LANGS.get(info)
                if lang is None and info:
                    contexts.append((None, "fence:" + info, fence_line, fence["code"]))
                    continue
                if lang is None:
                    lang = _decl_detect_lang(fence["code"], target_langs)
                contexts.append((lang, "fence", fence_line, fence["code"]))
            if explicit:
                # The whole value is code only when code surrounds the fences. A value that is
                # one fenced sample (`<lang>` ...) has no surrounding code: the fence's own
                # language is authoritative, and a foreign or unknown one stays non-code.
                surrounding = list(body)
                for fence in fences:
                    for index in range(fence.start(), fence.end()):
                        if surrounding[index] != "\n":
                            surrounding[index] = " "
                if "".join(surrounding).strip():
                    contexts.append(
                        (_decl_detect_lang(body, target_langs), "key:" + key, 0, body)
                    )
        elif explicit and not body.strip().isidentifier():
            contexts.append((_decl_detect_lang(body, target_langs), "key:" + key, 0, body))
        elif "\n" in body:
            contexts.append((None, "prose", 0, body))
        for lang, context, offset, code in contexts:
            context_line = lines[offset]
            code_folds = {}
            if folds:
                last = offset + code.count("\n")
                code_folds = {row - offset: cuts for row, cuts in folds.items() if offset <= row <= last}
            code, placeholders = _decl_normalize_placeholders(
                code, surrounding_code=context.startswith("key:"), typescript=lang == "typescript",
                folds=code_folds)
            reason = _decl_manifest_reason(code, key, rel)
            if reason:
                out.append(_DeclSnippet(target, None, rel, context_line, code, key, table,
                                        wrong, excerpt, "manifest:" + reason))
                continue
            lang = lang if lang in DECLARATIONS_LANGS else None
            snippet = _DeclSnippet(target, lang, rel, context_line, code, key, table,
                                   wrong, excerpt, context)
            snippet.placeholders = placeholders
            snippet.folds = code_folds
            if not isinstance(lines, range):
                snippet.source_lines = lines[offset:]
            out.append(snippet)
    return out


def _decl_type_ok(name, lang, extra=()):
    initial = name.lstrip("$") if lang == "typescript" and name else name
    if not initial or not initial[0].isupper():
        return False
    if name.isupper() and name not in extra:
        return False
    if name in DECLARATIONS_GENERIC_NAMES:
        return False
    if "Placeholder" in name:
        return False
    return True


def _decl_pascal(value):
    """task_status / action_error / CreateTaskRequest -> TaskStatus / ActionError / CreateTaskRequest."""
    parts = re.split(r"[^A-Za-z0-9]+", str(value))
    return "".join(part[:1].upper() + part[1:] for part in parts if part)


def _decl_dig(data, path):
    """The value at a dotted table/key path, or None when the app omits that data."""
    value = data
    for part in str(path).split("."):
        if not isinstance(value, dict):
            return None
        value = value.get(part)
        if value is None:
            return None
    return value


def _decl_camel_names(text):
    return re.findall(r"\b[A-Z][A-Za-z0-9]*\b", str(text))


def _decl_maybe_pascal(value):
    """A data cell that is a snake_case name or file becomes PascalCase; a type name stays."""
    text = str(value)
    if "_" in text or text.islower():
        return _decl_pascal(text)
    return text


def _decl_data_names(value, mapping):
    """Every type name one product-data value generates, before the language filter."""
    pattern = mapping["pattern"]
    names = set()
    if pattern == "names":
        if isinstance(value, str):
            names.add(value)
        elif isinstance(value, list):
            names.update(str(item) for item in value)
    elif pattern == "keys":
        if isinstance(value, dict):
            names.update(str(key) for key in value)
    elif pattern == "keys_and_values":
        if isinstance(value, dict):
            for key, item in value.items():
                names.add(_decl_maybe_pascal(key))
                names.add(_decl_maybe_pascal(item))
    elif pattern == "names_or_files":
        if isinstance(value, dict):
            value = value.get("files")
        if isinstance(value, list):
            for item in value:
                text = str(item)
                if text.endswith((".rs", ".kt", ".swift", ".ts")):
                    names.add(_decl_pascal(Path(text).stem))
                else:
                    names.add(text)
    elif pattern == "file_stems":
        if isinstance(value, list):
            for item in value:
                names.add(_decl_pascal(Path(str(item)).stem))
    elif pattern == "camel":
        if isinstance(value, list):
            for item in value:
                names.update(_decl_camel_names(item))
        elif isinstance(value, str):
            names.update(_decl_camel_names(value))
    elif pattern == "row_fields":
        if isinstance(value, dict):
            for row in value.values():
                if not isinstance(row, dict):
                    continue
                for field in mapping.get("fields", ()):
                    names.update(_decl_camel_names(row.get(field, "")))
    elif pattern == "record_tokens":
        extra = set(mapping.get("extra_names", ()))
        if isinstance(value, list):
            value = "\n".join(str(item) for item in value)
        for name in _decl_camel_names(value):
            if name != "Record" and (name.endswith("Record") or name in extra):
                names.add(name)
    elif pattern == "event_tokens":
        if isinstance(value, list):
            value = "\n".join(str(item) for item in value)
        for name in _decl_camel_names(value):
            if name.endswith("Event") and name != "Event":
                names.add(name)
    elif pattern == "aggregate_tokens":
        if isinstance(value, list):
            value = "\n".join(str(item) for item in value)
        for match in re.finditer(
            r"\b([A-Z][A-Za-z0-9]*)\s*(?:\(|,|$|\band\b)", str(value), re.M
        ):
            names.add(match.group(1))
    elif pattern == "keys_and_facades":
        if isinstance(value, dict):
            for key, row in value.items():
                names.add(str(key))
                if isinstance(row, dict) and row.get("facade"):
                    names.add(str(row["facade"]))
    elif pattern == "screen_types":
        suffixes = mapping.get("suffixes", ("Screen", "Route"))
        if isinstance(value, list):
            for row in value:
                if not isinstance(row, dict):
                    continue
                if row.get("generated") is False or row.get("phase") == 2:
                    continue
                for screen in row.get("screens", []) or []:
                    match = re.search(r"\b([A-Z][A-Za-z0-9]*)", str(screen))
                    if not match:
                        continue
                    for suffix in suffixes:
                        names.add(match.group(1) + suffix)
    elif pattern == "category_lines":
        lines = value if isinstance(value, list) else [value]
        for line in lines:
            text = str(line)
            if "{" in text:
                # {Project}ExperimentalApi is not a type whose literal spelling is known here.
                continue
            if ":" in text:
                text = text.split(":", 1)[1]
            names.update(_decl_camel_names(text))
    elif pattern == "names_or_camel":
        if isinstance(value, list):
            names.update(str(item) for item in value)
        elif isinstance(value, str):
            names.update(_decl_camel_names(value))
    return names


def _decl_stack_data(ctx, relative):
    """One product data file from the stack's worked example, or None when it is absent/unreadable.

    The context already parsed it when the file is in the walked tree; a split app root can leave
    it out, so the fallback reads the stack-owned file directly. A malformed or missing example
    file yields no data names, exactly as an app omitting that table did before.
    """
    path = ctx.path(DECLARATIONS_STACK_DATA_ROOT + "/" + relative)
    data = ctx.toml.get(path)
    if isinstance(data, dict):
        return data
    if not example_file(path, ctx.path(DECLARATIONS_STACK_DATA_ROOT)):
        return None
    try:
        return tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError):
        return None


def _decl_data_sources(ctx, targets, languages):
    """(sources[target][lang][name] = ('data', detail)) from the stack's worked-example data."""
    sources = {}
    for mapping in DECLARATIONS_DATA_MAPPINGS:
        data = _decl_stack_data(ctx, mapping["file"])
        if not isinstance(data, dict):
            continue
        for table in mapping["tables"]:
            value = _decl_dig(data, table)
            if value is None:
                continue
            names = _decl_data_names(value, mapping)
            if not names:
                continue
            detail = "%s/%s#%s (rule %s)" % (
                layer_path(DECLARATIONS_STACK_DATA_ROOT), mapping["file"], table,
                mapping["rule"],
            )
            for name in names:
                if not name or "Placeholder" in name:
                    continue
                for target in targets:
                    if target not in languages:
                        continue
                    if mapping.get("targets") and target not in mapping["targets"]:
                        continue
                    for lang in languages.get(target, ()):
                        if lang not in mapping["languages"]:
                            continue
                        if not _decl_type_ok(name, lang):
                            continue
                        if name in DECLARATIONS_PRIMITIVES.get(lang, ()):
                            continue
                        # Product data names are not UniFFI binding sources: the Rust `XError` ->
                        # Kotlin `XException` mapping applies only to the producer's binding
                        # templates (`_decl_uniffi_binding_sources`), never to example data.
                        sources.setdefault(target, {}).setdefault(lang, {}).setdefault(
                            name, ("data", detail)
                        )
    return sources


# A UniFFI error enum `XError` is generated as `XException` in Kotlin and keeps `XError` in
# Swift: `_cross_target/design-rules/contracts/uniffi-contract.toml [errors] kotlin_side`
# ("Kotlin receives `{Object}Exception.Variant`") and `[naming-translation.suffixes]`
# (kotlin = "Exception (generated from a UniFFI error)"). A record, object or enum keeps its
# name (`[records]`, `[errors] objects`).
DECLARATIONS_UNIFFI_SURFACE_FILES = ("records.toml", "errors.toml", "exports.toml", "callbacks.toml")


def _decl_binding_name(name, lang):
    """The UniFFI host spelling of one Rust binding declaration."""
    if lang == "kotlin" and name.endswith("Error"):
        return name[:-len("Error")] + "Exception"
    return name


def _decl_uniffi_binding_sources(targets, languages, edges, declarations):
    """(sources[target][lang][name] = ('template', detail)) from a producer's binding templates.

    A host SDK target sees the generated binding names of the records, objects, enums and
    errors its producer target declares in `presentation/{records,errors,exports,callbacks}.toml`.
    The declaration is a code-structure template, so the name is a template source, not a
    platform/library allow-list row; the host language decides the generated spelling.
    """
    sources = {}
    if DECLARATIONS_UNIFFI_PRODUCER not in declarations:
        return sources
    produced = []
    for lang in DECLARATIONS_LANGS:
        for declaration in declarations[DECLARATIONS_UNIFFI_PRODUCER].get(lang, {}).values():
            if os.path.basename(declaration.file) not in DECLARATIONS_UNIFFI_SURFACE_FILES:
                continue
            if "/presentation/" not in declaration.file:
                continue
            produced.append(declaration)
    if not produced:
        return sources
    for target in targets:
        if target == ARBITER or DECLARATIONS_UNIFFI_PRODUCER not in _decl_visible_targets(
            target, targets, edges
        ):
            continue
        host_langs = [lang for lang in languages.get(target, ()) if lang in ("kotlin", "swift")]
        if not host_langs:
            continue
        for declaration in produced:
            for lang in host_langs:
                name = _decl_binding_name(declaration.name, lang)
                if not _decl_type_ok(name, lang):
                    continue
                sources.setdefault(target, {}).setdefault(lang, {}).setdefault(
                    name,
                    ("template", "%s:%d (%s bindings)"
                     % (declaration.file, declaration.line, DECLARATIONS_UNIFFI_PRODUCER)),
                )
    return sources


def _decl_staff_binding_sources(targets, languages, edges, declarations):
    """(sources[target][lang][name] = ('template', detail)) from the backend staff wire types.

    The browser staff client imports the generated TypeScript staff types; their names are the
    wire request and response names the backend's presentation templates declare. react-web is
    allowed to depend on rust-backend (monorepo-layout [dependency_flow.edges]), so the
    generated name is a template source, never an allow-list row.
    """
    sources = {}
    if DECLARATIONS_WIRE_PRODUCER not in declarations:
        return sources
    produced = []
    for lang in DECLARATIONS_LANGS:
        for declaration in declarations[DECLARATIONS_WIRE_PRODUCER].get(lang, {}).values():
            base = os.path.basename(declaration.file)
            if base not in DECLARATIONS_WIRE_SURFACE_FILES:
                continue
            if "/presentation/" not in declaration.file:
                continue
            produced.append(declaration)
    if not produced:
        return sources
    for target in targets:
        if target == ARBITER or DECLARATIONS_WIRE_PRODUCER not in _decl_visible_targets(
            target, targets, edges
        ):
            continue
        if "typescript" not in languages.get(target, ()):
            continue
        for declaration in produced:
            if not _decl_type_ok(declaration.name, "typescript"):
                continue
            sources.setdefault(target, {}).setdefault("typescript", {}).setdefault(
                declaration.name,
                ("template", "%s:%d (%s staff wire types)"
                 % (declaration.file, declaration.line, DECLARATIONS_WIRE_PRODUCER)),
            )
    return sources


def _decl_ts_signature_tail(text, opening):
    """Position after a balanced parameter list, before its arrow or return annotation."""
    if text.startswith("(", opening):
        end = _decl_group_end(text, opening, 1)
        if end is not None:
            return _DECL_SPACE.match(text, end).end()
    return None


def _decl_generic_scope_end(text, start, lang, *, function_type=False, arrow_expression=False, tokens=None):
    """End a parameter binding at its body, or at the end of a bodyless signature."""
    ts = lang == "typescript"
    heritage = ts and re.match(r"\s*(?:extends|implements)\b", text[start:])
    type_alias = ts and text.startswith("=", _DECL_SPACE.match(text, start).end())
    i = start
    arrow_body = None
    conditionals = 0
    while i < len(text):
        ch = text[i]
        if function_type:
            # A function type used as a constraint ends at the outer question mark.
            # A conditional in its own return type still belongs to the signature.
            if _DECL_TS_EXTENDS.match(text, i):
                conditionals += 1
            if (ch == ">" and text[i - 1] != "=") or (ch in "?:" and not conditionals):
                return i
            if ch == ":":
                conditionals -= 1
        if arrow_expression and arrow_body is None and text.startswith("=>", i):
            arrow_body = _DECL_SPACE.match(text, i + 2).end()
        if ch == "{":
            end = _decl_brace_body(text, i)[2]
            # Only a brace immediately after the arrow starts its statement body.
            if (type_alias or function_type or (arrow_body is not None and i > arrow_body)
                    or (ts and arrow_body is None and text[start:i].rstrip().endswith((":", "=>")))):
                # Object types in aliases and return annotations can precede more types.
                i = end
                continue
            return end
        if ch in "([<":
            after = _decl_group_end(text, i, 1)
            if after is not None:
                i = after
                continue
        if ch in ";})]" or (ts and ch == "," and not heritage):
            return i
        if ch == "\n" and lang != "cpp":
            before = text[start:i].rstrip()
            rest = text[i + 1:].lstrip()
            if not (before.endswith((":", ",", "=", "->", "=>", "where", "extends", "implements"))
                    or (ts and (before.endswith(("|", "&", "?")) or rest.startswith(("|", "&", "?", ":"))))
                    or (arrow_body is not None and tokens.continues_at(i, start))
                    or re.match(r"(?:[{:=(]|->|where\b|extends\b|implements\b|throws\b|async\b)", rest)
                    or (not before and lang == "kotlin" and re.match(r"\w+\s*\(", rest))):
                return i
        i += 1
    return i


def _decl_generic_types(cleaned, lang, *, type_arrows=(), method_params=(), tokens=None):
    """Collect declared parameter names separately from uses in balanced type lists."""
    params, uses = {}, []
    if lang not in ("swift", "kotlin", "rust", "typescript", "cpp"):
        return params, uses
    identifier = _DECL_KOTLIN_SEGMENT if lang == "kotlin" else r"[A-Za-z_]\w*"
    ts = lang == "typescript"
    if ts:
        identifier = _DECL_TS_IDENTIFIER
    boundary = r"(?<![\w$])" if ts else r"(?<![\w`])"
    token = re.compile(boundary + identifier)
    type_path = re.compile(boundary + _DECL_TS_QUALIFIED.pattern) if ts else token
    # A declaration binds only the leading name of each top-level parameter.
    # Nested function signatures can introduce their own parameters inside a type list.
    # A keyword in one language can be a callable name in another, e.g.
    # init<First, Second>() is an ordinary call in Kotlin or TypeScript.
    named, anonymous = {
        "kotlin": ("class|interface|object|typealias", "fun"),
        "swift": ("class|struct|enum|protocol|actor|func|typealias", "init"),
        "rust": ("struct|enum|trait|union|fn|type", "impl"),
        "cpp": ("", "template"),
        "typescript": ("class|interface|function|type", "class|function"),
    }[lang]
    head = r"(?:" + named + r")\s+" + identifier
    if anonymous:
        head = head + "|" + anonymous if named else anonymous
    header = re.compile(boundary + r"(?:" + head + r")\s*<")
    declarations = {
        match.end() - 1: match for match in header.finditer(cleaned)
        if not ts or not cleaned[:match.start()].rstrip().endswith((".", "#"))
    }
    extension_scopes = {}
    if lang == "swift":
        for opened, ended, owner in _decl_swift_extensions(cleaned):
            extension_scopes.setdefault(owner, []).append((opened, ended))
    parameter = re.compile(r"\s*(?:(?:in|out|reified|const|each)\s+)*(" + identifier + r")")
    if lang == "cpp":
        parameter = re.compile(r"\s*(?:class|typename)\b\s*(?:\.\.\.\s*)?(" + identifier + r")")
    end = 0
    for opening in re.finditer(r"<(?!=)" if ts else r"<(?![<=])", cleaned):
        pos = opening.start()
        if pos < end and not ts:
            continue
        after = _decl_group_end(cleaned, pos, 1)
        if after is None:
            continue
        prefix = cleaned[:pos].rstrip()
        following = _DECL_SPACE.match(cleaned, after).end()
        has_args = cleaned.startswith("(", following)
        declaration = pos in declarations or pos in method_params
        arrow = False
        if ts and has_args:
            # Generic methods and arrow functions need no 'function' keyword.
            tail = _decl_ts_signature_tail(cleaned, following)
            if tail is not None:
                arrow = cleaned.startswith("=>", tail)
                if arrow or (
                    cleaned.startswith(":", tail) and prefix.endswith(("=", ":", "(", ","))
                ):
                    declaration = True
                elif cleaned.startswith(("{", ":"), tail):
                    member = re.search(r"(?:^|[;{},\n])\s*(?:\w+\s+)*[\w$]+\s*\??$", prefix)
                    if member and not (prefix.startswith("\n", member.start())
                                       and tokens.continues_at(member.start())):
                        declaration = True
        if not declaration:
            if lang == "cpp" and (re.search(r"(?m)^[ \t]*#[ \t]*include\s*\Z", prefix)
                                  or re.search(r"&&\s*\w|\|\||[;{}]", cleaned[pos + 1:after - 1])):
                continue
            if pos < end or not re.search(r"(?:" + token.pattern + r"|::)$", prefix):
                continue
            # A spaced comparison such as 'a < value && b > limit' has no type list.
            lower = r"(?<![\w$])\$*[a-z_][\w$]*$" if ts else r"\b[a-z_]\w*$"
            if cleaned[pos - 1].isspace() and re.search(lower, prefix) and not has_args:
                continue
        if declaration:
            # Only arrows in annotations or enclosing type lists have type
            # delimiters. In an expression, '?' and '>' can be operators.
            function_type = arrow and (pos in type_arrows or pos < end)
            # A return annotation on a method or function may itself contain
            # arrows. Only a standalone generic arrow has an expression body.
            arrow_expression = (ts and has_args and not function_type
                                and pos not in declarations and pos not in method_params)
            scopes = [(pos, _decl_generic_scope_end(
                cleaned, after, lang, function_type=function_type, arrow_expression=arrow_expression, tokens=tokens
            ))]
            if extension_scopes:
                owner = re.match(r"(?:class|struct|enum|actor|protocol)\s+(\w+)", declarations[pos].group())
                if owner:
                    scopes.extend(extension_scopes.get(owner.group(1), ()))
            args = cleaned[pos + 1:after - 1]
            if lang == "rust":
                args = re.sub(r"'\w+", "", args)
            for part in _decl_split_top(args):
                bound = parameter.match(part)
                if bound:
                    params.setdefault(bound.group(1).strip("`"), []).extend(scopes)
        if pos < end:
            continue  # The enclosing list already collected these uses.
        end = after
        # Fixed extents are expressions. A named array length is not a type.
        if lang == "cpp" and re.search(r"\bstd::(?:array|span)$", prefix):
            args = next(_decl_top_parts(cleaned[pos + 1:end - 1], ","), (0, ""))[1]
            type_end = pos + 1 + len(args)
        else:
            type_end = end - 1
        for match in type_path.finditer(cleaned, pos + 1, type_end):
            name = "".join(match.group().split()) if ts else match.group().strip("`")
            # Only the root starts a path. Nested type arguments start their own paths.
            if lang == "cpp" and cleaned.startswith("::", _DECL_SPACE.match(cleaned, match.end()).end()):
                continue
            if _decl_qualified(cleaned, match.start(), lang):
                continue
            # `Iterator<Item = Element>` binds an associated type on the left.
            if lang == "rust" and re.match(r"\s*=(?!=|>)", cleaned[match.end():]):
                continue
            uses.append((name, match.start()))
    return params, uses


def _decl_annotation_types(text, lang, source, member_bodies):
    """Walk compound annotations in masked snippets, including incomplete signatures.

    Start only at type introducers. A pipe in an initializer is a value operator,
    and a comma outside the type's own delimiters starts another parameter.
    """
    uses, type_arrows = [], set()
    ts = lang == "typescript"
    identifier = _DECL_TS_WORD.pattern if ts else _DECL_WORD + "+"
    prefixes = _DECL_TS_PREFIX_OPERATORS | {"...", "abstract", "new"} if ts else {"...", "*"}
    starts = (r"(?<![\w$])" if ts else r"\b") + r"type\s+" + identifier + r"\s*(?:=|(?P<generic><))"
    if ts:
        starts += r"|(?<!:):(?!:)|(?<![\w$])(?:as|satisfies|is)\s+|" + _DECL_TS_EXTENDS.pattern
        starts += r"|(?<!\?)\?(?!\s*[,\]])"
    else:
        starts += r"|->|:\s*TypeAlias\s*=|(?<!:):(?!:)"
        starts += r"|\b(?:list|tuple|dict|set|[A-Z]\w*)\s*(?=\[)"
    token = re.compile(
        r"\s*(=>|\.\.\.|(?P<number>-?(?:" + _DECL_TS_NUMBER.pattern + r"))|"
        + identifier + r"(?:\s*\.\s*" + identifier + r")*|\S)"
    )
    label = re.compile(r"\s*\??\s*:")
    import_members = re.compile(r"(?:\s*\.\s*[\w$]+)*")
    scopes = []
    ternaries = []
    conditional_questions = set()
    for head in re.finditer(starts + r"|[(){}\[\]]", text):
        pos = head.end()
        if head.group("generic"):
            after = _decl_group_end(text, pos - 1, 1)
            if after is None:
                continue
            equals = _DECL_SPACE.match(text, after).end()
            if not text.startswith("=", equals):
                continue
            pos = equals + 1
        if head.group() in "([{":
            scope = head.group()
            if head.start() in member_bodies:
                scope = "members"
            elif scope == "{":
                # Dictionary and object properties introduce values. A TypeScript
                # object reached by the type walk below instead declares fields.
                if not ts or re.search(r"(?:\b(?:return|yield|default|const|let|var)|[=(\[,:?])\s*$",
                                       text[:head.start()]):
                    scope = "object"
                    if ts:
                        member_bodies[head.start()] = ","
            scopes.append(scope)
            continue
        if head.group() in ")]}":
            while ternaries and ternaries[-1] == len(scopes):
                ternaries.pop()
            if scopes:
                scopes.pop()
            continue
        if head.group() == "?":
            if _DECL_TS_QUESTION_OPERATOR.match(text, head.start()):
                continue
            # In masked text both an optional field and a quoted true branch
            # look like "? :". Only the latter has a value before the colon.
            following = _DECL_SPACE.match(text, pos).end()
            if text.startswith(":", following) and not _decl_strip_comments(source[pos:following], lang).strip():
                continue
            if head.start() not in conditional_questions:
                # An optional method owns a return annotation after its parameters.
                # A conditional in a class field initializer still owns its colon.
                if scopes and scopes[-1] == "members" and re.search(
                        r"[{;},\n]\s*(?:(?:public|private|protected|static|abstract|override)\s+)*"
                        r"(?:[\w$]+|\[[^\]]+\])?\s*$", text[:head.start()]):
                    args = _decl_after_type_params(text, following)
                    if args is not None and text.startswith("(", args):
                        continue
                ternaries.append(len(scopes))
                continue
        if head.group() == ":":
            if ternaries and ternaries[-1] == len(scopes):
                ternaries.pop()
                continue
            parent = scopes[-1] if scopes else None
            if not ts and parent == "[":
                continue  # A slice bound is a value.
            if parent == "object" and not (ts and text[:head.start()].rstrip().endswith(")")):
                continue
            # A Python parameter may continue on the next line inside its signature.
            if not ts and parent != "(" and re.match(r"[ \t]*\n", text[pos:]):
                continue
        context = "return" if head.group() == "->" else "type"
        if ts and head.group().strip() in ("as", "satisfies", "is"):
            context = "cast"
        closers = []
        operand = True
        previous = None
        while match := token.match(text, pos):
            word = match.group(1)
            pos = match.end()
            if ts and word == "?" and not closers and head.group() == "extends":
                # The constraint walk skips balanced objects and type arguments,
                # including their optional members and statement separators.
                conditional_questions.add(match.start(1))
                break
            if word == "<" and ts:
                # Angle-bracket arguments and bounds have their own scope-aware scan.
                pos = _decl_group_end(text, pos - 1, 1)
                if pos is None:
                    break
                if operand and previous != "new":
                    tail = _decl_ts_signature_tail(text, _DECL_SPACE.match(text, pos).end())
                    if tail is None or not text.startswith("=>", tail):
                        break
                    type_arrows.add(match.start(1))
            elif word == "{" and ts and operand:
                member_bodies[pos - 1] = ",;\n"
                pos = _decl_brace_body(text, pos - 1)[2]
                operand = False  # Each field's colon starts its own annotation.
            elif word == "[" or (word == "(" and operand):
                closers.append("]" if word == "[" else ")")
                operand = True
            elif closers and word == closers[-1]:
                closers.pop()
                operand = False
            elif ts and word == "?" and not operand and closers and closers[-1] == "]":
                continue  # Optional tuple element.
            elif operand and match.group("number"):
                operand = False
            elif word == "|" or (ts and word == "&") or (closers and word == ","):
                operand = True
            elif ts and word == "=>" and previous == ")":
                operand = True
            elif operand and word in prefixes:
                previous = word
                continue
            elif ts and operand and word == "import":
                # An import type names an external module member. Resume after
                # its qualified name so subsequent union operands are checked.
                opening = _DECL_SPACE.match(text, pos).end()
                if not text.startswith("(", opening):
                    break
                after = _decl_group_end(text, opening, 1)
                if after is None:
                    break
                pos = import_members.match(text, after).end()
                operand = False
            elif operand and (word[0].isalpha() or word[0] == "_" or (ts and word[0] == "$")):
                if ts and closers and (suffix := label.match(text, pos)):
                    pos = suffix.end()  # A tuple label or a function type's parameter name.
                    continue
                kind = "heritage" if ts and head.group() == "extends" and previous is None else context
                if ts and previous == "typeof":
                    kind = "typeof"
                name = "".join(word.split()) if ts else word.partition(".")[0].strip()
                uses.append((name, match.start(1), kind))
                operand = False
            else:
                break
            previous = word
    return uses, type_arrows


class _DeclPythonScope:
    def __init__(self, start, end, kind):
        self.start = start
        self.end = end
        self.kind = kind
        self.locals = set()
        self.classes = set()
        self.bindings = set()
        self.globals = set()
        self.nonlocals = set()
        self.effects = {}
        self.parent = None
        self.origins = {}
        self.members = {}
        self.caller = None
        self.version = object()
        self.iterables = {}
        self.type_aliases = {}
        self.events = {}
        self.functions = {}
        self.generator = False

    def collect_locals(self, nodes):
        """Index lexical ownership without making a later write visible early."""
        self.locals.update(self.bindings)
        pending = list(nodes)
        while pending:
            node = pending.pop()
            if isinstance(node, ast.Global):
                self.globals.update(node.names)
            elif isinstance(node, ast.Nonlocal):
                self.nonlocals.update(node.names)
            elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                # Headers execute here, but the body owns a separate suite.
                self.locals.add(node.name)
                pending.extend(node.decorator_list)
                if isinstance(node, ast.ClassDef):
                    # Inventory declarations cannot supply a binding before
                    # the module has executed the corresponding class suite.
                    self.classes.add(node.name)
                    pending.extend(node.bases)
                    pending.extend(node.keywords)
                else:
                    pending.append(node.args)
                continue
            elif isinstance(node, ast.Lambda):
                pending.append(node.args)
                continue
            elif isinstance(node, (ast.Yield, ast.YieldFrom)):
                # Even an unreachable yield makes the entire function lazy.
                self.generator = True
            elif isinstance(node, ast.comprehension):
                # Iteration targets are private. Assignment expressions in
                # the filters and result still bind in the enclosing suite.
                pending.append(node.iter)
                pending.extend(node.ifs)
                continue
            elif isinstance(node, ast.Name) and isinstance(node.ctx, (ast.Store, ast.Del)):
                self.locals.add(node.id)
            elif isinstance(node, ast.alias):
                self.locals.add(node.asname or node.name.partition(".")[0])
            elif isinstance(node, (ast.ExceptHandler, ast.MatchAs, ast.MatchStar)) and node.name:
                self.locals.add(node.name)
            elif isinstance(node, ast.MatchMapping) and node.rest:
                self.locals.add(node.rest)
            pending.extend(ast.iter_child_nodes(node))
        self.locals.difference_update(self.globals, self.nonlocals)

    def module_scope(self):
        scope = self
        while scope.parent:
            scope = scope.parent
        return scope

    def lexical_owner(self, name, position):
        # Only an annotation scope can capture its enclosing class's locals.
        direct = self.parent if self.kind == "annotation" else self
        if direct.kind == "type_params":
            direct = direct.parent
        scope = self
        while scope.kind != "module":
            if scope.kind == "class" and scope is not direct:
                scope = scope.parent
                continue
            if name in scope.globals:
                return scope.module_scope()
            if name not in scope.nonlocals:
                # A deleted function local still owns the name. A class suite
                # can resume outer lookup after deleting a binding.
                if scope.kind == "class":
                    if scope.bound(name, position):
                        return scope
                elif name in scope.locals or name in scope.bindings or name in scope.events:
                    return scope
            scope = scope.parent
        return scope

    def effect_target(self, owner):
        # Hold writes privately until the suite runs. A call through an
        # intermediate function must not change which binding they affect.
        if owner is self or (owner.kind == "members" and owner.parent is self):
            return owner
        if self.kind in ("comprehension", "annotation"):
            # Calls and assignment expressions share the active suite's timeline.
            return (self.caller or self.parent).effect_target(owner)
        if owner not in self.effects:
            self.effects[owner] = _DeclPythonScope(0, 0, owner.kind)
        return self.effects[owner]

    def target(self, name):
        if name in self.globals:
            return self.effect_target(self.module_scope())
        if name in self.nonlocals:
            # An excerpt may omit the enclosing function entirely.
            owner = self.parent or self
            while owner.kind != "module" and not (owner.kind == "def" and name in owner.locals):
                owner = owner.parent
            return self.effect_target(owner)
        return self

    def set_binding(self, name, position, present, origin=None):
        self.version = object()
        if self.kind == "members" and self.parent:
            # Invalidate calls that observed an earlier module attribute.
            self.parent.version = self.version
        if position is None:
            self.bindings.add(name)
        else:
            self.events.setdefault(name, []).append((position, present))
        self.origins[name] = origin
        self.members.pop(name, None)
        self.functions.pop(name, None)
        self.iterables.pop(name, None)
        self.type_aliases.pop(name, None)

    def bind(self, name, node, origin=None):
        # Ordinary bindings apply to the suite. Exception targets and writes
        # to an enclosing name take effect at a particular statement.
        target = self.target(name)
        position = None
        if name in target.events or name in self.globals or name in self.nonlocals:
            position = (node.lineno, node.col_offset)
        target.set_binding(name, position, True, origin)

    def bound(self, name, position):
        for start, present in reversed(self.events.get(name, ())):
            if position is None or start <= position:
                return present
        return name in self.bindings

    def visible_binding(self, owner, name, position=None):
        # Active callers are suspended at the call, with argument and filter
        # effects already visible. Only an uncalled body needs a source position.
        scope, at = self, None
        while scope and scope is not owner:
            effects = scope.effects.get(owner)
            if effects and name in effects.events and (at is None or effects.events[name][0][0] <= at):
                return effects, at
            if scope.kind == "def" and scope.caller is None:
                at = position
            scope = scope.caller or scope.parent
        return owner, at

    def apply_effects(self, inner, node):
        """Apply enclosing writes when a nested suite runs."""
        position = (node.end_lineno, node.end_col_offset)
        changed = set()
        for owner, source in inner.effects.items():
            for name, events in source.events.items():
                present, origin = events[-1][1], source.origins.get(name)
                current, at = self.visible_binding(owner, name, position)
                if (present and current.bound(name, at) and current.origins.get(name) == origin
                        and name not in current.functions and name not in source.functions
                        and name not in current.type_aliases and name not in source.type_aliases
                        and current.iterables.get(name) is source.iterables.get(name)):
                    continue
                changed.add((name, current))
                target = self.effect_target(owner)
                target.set_binding(name, position, present, origin)
                if name in source.functions:
                    target.functions[name] = source.functions[name]
                if name in source.iterables:
                    target.iterables[name] = source.iterables[name]
                if name in source.type_aliases:
                    target.type_aliases[name] = source.type_aliases[name]
        return changed


class _DeclPythonModule:
    """The canonical module bound by an import."""

    def __init__(self, level, name):
        self.level = level
        self.name = name


class _DeclPythonInstance:
    """An instance shares member lookup with its class, but is a value."""

    def __init__(self, suite):
        self.suite = suite


class _DeclPythonIterable:
    """Aliases share collection mutations and generator consumption."""

    def __init__(self, count, node=None, parent=None, source=None, definition=None, keys=None, is_list=False):
        self.count = count
        self.keys = keys
        self.is_list = is_list
        self.node = node
        self.parent = parent
        self.source = source
        self.definition = definition
        self.frame = None
        self.offset = 0
        self.remaining = None

    def remove_one(self, key=NotImplemented):
        self.count = max(0, self.count - 1)
        if self.keys is not None:
            self.keys = frozenset() if key is NotImplemented else self.keys - {key}
            self.count = max(self.count, len(self.keys))


# Standard-library and explicitly allowed package exports. Keep these
# scoped to their exact import paths.
_DECL_PYTHON_EXPORTS = {
    "types": {"SimpleNamespace"},
    "typing": {"BinaryIO", "ParamSpec", "SupportsIndex", "TextIO", "TypeVarTuple"},
    "typing_extensions": {"ParamSpec", "TypeVarTuple"},
    "httpcore._backends.anyio": {"AnyIOBackend", "AnyIOStream"},
}


class _DeclPythonUses(ast.NodeVisitor):
    """Collect lexical uses and module declarations in the same scope walk."""

    @staticmethod
    def syntax_tree(code, mode="exec"):
        try:
            return ast.parse(code, mode=mode)
        except (SyntaxError, ValueError, RecursionError):
            return None

    @classmethod
    def parse(cls, code, allowed=()):
        tree = cls.syntax_tree(code)
        return cls.from_tree(tree, code, allowed) if tree is not None else None

    @classmethod
    def from_tree(cls, tree, code, allowed, template_classes=()):
        visitor = cls(allowed, template_classes)
        visitor.code = code
        # A later import can identify an earlier imported member as a module.
        # Index paths up front, but bind local names only at their statements.
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for item in node.names:
                    visitor.register_module(item.name)
            elif isinstance(node, ast.ImportFrom) and node.module:
                visitor.register_module(node.module, node.level)
        visitor.resolve(tree.body)
        return visitor

    def __init__(self, allowed, template_classes=()):
        self.allowed = allowed
        self.template_classes = template_classes
        self.module = self.scope = _DeclPythonScope(0, 0, "module")
        self.imported_modules = {}
        self.pending = {}
        self.active = set()
        self.checked = set()
        self.completed = {}
        self.reads = set()
        self.annotations = {}
        self.factory_calls = set()
        self.pending_generators = set()
        self.repeating = False
        self.deferred = False
        self.executing = True
        self.uses = {}
        self.declarations = []
        self.context = None

    def resolve(self, nodes):
        # A direct call suspends its caller until the callee's effects are
        # known. Keep call depth off the AST visitor's recursion stack.
        stack = [self.visit_body(self.module, nodes)]
        while stack or self.pending or self.pending_generators or self.annotations:
            if not stack:
                self.executing = bool(self.pending)
                self.deferred = not self.executing
                if self.pending:
                    # Also check uncalled functions, without applying their effects.
                    _, definition = self.pending.popitem()
                    self.deferred = definition[1].generator
                    stack.append(self.invoke(definition))
                elif self.pending_generators:
                    # Scan unconsumed bodies for references only.
                    gen = self.pending_generators.pop()
                    if gen.definition:
                        # Continue from the suspended frame without committing its writes.
                        self.executing = True
                        stack.append(self.visit_body(gen.frame, gen.definition[0].body, gen))
                    else:
                        self.scope = gen.parent
                        stack.append(self.comprehension(gen.node, gen.parent, 0))
                else:
                    # Declaration annotations see completed lexical scopes.
                    (self.scope, node), context = self.annotations.popitem()
                    stack.append(self.annotation(node, context))
            callee = next(stack[-1], None)
            if callee is None:
                stack.pop()
            else:
                stack.append(self.invoke(*callee))
        self.scope = self.module

    def call_state(self, parent):
        # A fresh caller's private locals are irrelevant. Its pending writes
        # to captured cells do matter, even before they reach the owner.
        visible = set()

        def version(scope):
            visible.update(scope.iterables.values())
            return scope.version, tuple((item.count, item.keys, item.offset, item.remaining,
                                         item in self.pending_generators)
                                        for item in scope.iterables.values())

        versions = []
        while parent:
            versions.append(version(parent))
            parent = parent.parent
        # A private alias saved between calls can observe a fresh rebinding
        # even if the collection's length stays the same.
        aliases = set()
        scope = self.scope
        while scope and scope is not self.module:
            versions.extend(version(source) for source in scope.effects.values())
            for item in scope.iterables.values():
                aliases.add(item)
                if item.source:
                    aliases.add(item.source)
            scope = scope.caller or scope.parent
        return tuple(versions), frozenset(aliases & visible)

    def invoke(self, definition, call=None, gen=None, once=False):
        node, template = definition
        parent = template.parent
        if node in self.active:
            return
        if call and not gen:
            state = self.call_state(parent)
            cached = self.completed.get(node)
            if cached and cached[0] == state:
                self.reads.update(cached[1])
                return
            caller_reads, self.reads = self.reads, set()
        self.active.add(node)
        self.checked.add(node)
        self.pending.pop(node, None)
        # A resumed generator keeps its locals, but sees its current caller.
        if gen and gen.frame:
            inner = gen.frame
        else:
            inner = _DeclPythonScope(0, 0, "def")
            inner.parent = parent
            inner.bindings.update(template.bindings)
            inner.locals = template.locals
            inner.globals = template.globals
            inner.nonlocals = template.nonlocals
        if call:
            inner.caller = self.scope
        body = [node.body] if isinstance(node, ast.Lambda) else node.body
        yield from self.visit_body(inner, body, gen, once)
        self.active.remove(node)
        if gen:
            self.scope.apply_effects(inner, call)
            inner.effects.clear()
            inner.caller = None
            gen.frame = inner if gen.offset < len(body) else None
            if gen.frame:
                self.pending_generators.add(gen)
            else:
                self.pending_generators.discard(gen)
        elif call:
            reads, self.reads = self.reads, caller_reads
            # Reads of this frame's locals or its own pending writes are
            # private, even when a nested helper performed the lookup.
            private = {inner, *inner.effects.values()}
            reads = {(name, source) for name, source in reads if source not in private}
            self.reads.update(reads)
            if inner.effects:
                stable = state == self.call_state(parent)
                changed = self.scope.apply_effects(inner, call)
                # Cache the post-write state for unread names, including
                # plain collections. Lazy objects have their own execution state.
                if (not stable or not changed.isdisjoint(reads)
                        or (changed and any(s.functions or s.type_aliases
                                            or any(i.definition or i.node for i in s.iterables.values())
                                            for s in inner.effects.values()))):
                    return
                state = self.call_state(parent)
            self.completed[node] = state, reads

    def visit(self, node):
        # Leaf visitors bind or record a name without yielding any calls.
        return super().visit(node) or ()

    def generic_visit(self, node):
        for child in ast.iter_child_nodes(node):
            yield from self.visit(child)

    def declare(self, name, kind):
        if self.scope is self.module and re.fullmatch(_DECL_TYPE_NAME, name):
            self.declarations.append(_DeclType(name, kind, "python", ""))
            return True
        return False

    def bind(self, name, node, origin=None):
        self.scope.bind(name, node, origin)

    def owner(self, name, position):
        scope = self.scope
        lexical = scope.lexical_owner(name, position)
        owner, at = scope.visible_binding(lexical, name, None if self.deferred else position)
        # Compare reads with writes to the same binding. Iteration targets
        # never belong to the enclosing suite.
        if lexical.kind != "comprehension":
            self.reads.add((name, owner))
        if (name in owner.bindings or name in owner.events or (owner.kind == "def" and name in owner.locals)
                or (owner is self.module and name in owner.classes)):
            return owner, at
        return None, at

    def record(self, node, name, context):
        if not _decl_type_ok(name, "python") or name in DECLARATIONS_PRIMITIVES["python"]:
            return
        # Resolve now, before a later call can replace or delete the binding.
        position = node.lineno, node.col_offset
        owner, at = self.owner(name, position)
        if context == "import":
            owner = None
        elif owner and owner.bound(name, at):
            return
        if owner and owner.kind == "module" and hasattr(builtins, name):
            # Removing a module binding exposes the builtin again.
            owner = None
        if owner is None and context in ("type", "base"):
            builtin = getattr(builtins, name, None)
            if isinstance(builtin, type) and issubclass(builtin, BaseException):
                return
        # Several names can share one quoted annotation's source position.
        # Keep a failure from any invocation, preferring known unbound cells.
        key = position, name
        if owner or key not in self.uses:
            self.uses[key] = (context, owner is not None)

    def results(self, *, scoped=False, source=None):
        # Deferred annotations have already seen their completed scopes.
        # An unresolved eager use cannot borrow a later inventory alias.
        aliases = {decl.name for decl in self.declarations if decl.kind == "type"}
        for position, name in sorted(self.uses, key=operator.itemgetter(0)):
            context, unbound = self.uses[position, name]
            line = source.ast_line(*position) if source is not None else position[0] - 1
            use = (name, line, context)
            if (context in ("ctor", "receiver", "base", "type", "isinstance")
                    and name in aliases and not hasattr(builtins, name)):
                unbound = True
            yield (*use, True) if scoped and unbound else use

    @contextmanager
    def type_parameters(self, node):
        params = getattr(node, "type_params", ())
        if not params:
            yield
            return
        # A generic class's parameters remain visible to its methods even
        # though the methods do not capture the class's ordinary bindings.
        outer = self.scope
        self.scope = _DeclPythonScope(0, 0, "type_params")
        self.scope.parent = outer
        self.scope.bindings.update(param.name for param in params)
        try:
            for param in params:
                self.defer_annotation(getattr(param, "bound", None))
                self.defer_annotation(getattr(param, "default_value", None))
            yield
        finally:
            self.scope = outer

    @property
    def running(self):
        # A deferred generator function still has its own local assignments.
        # Its calls and mutations of shared objects require actual consumption.
        return self.executing and not self.deferred

    def visit_body(self, scope, nodes, gen=None, once=False):
        outer, context = self.scope, self.context
        self.scope = scope
        if scope.kind != "def":
            scope.collect_locals(nodes)
        self.context = None
        yield from self.statements(nodes, gen, once)
        self.scope, self.context = outer, context

    def statements(self, nodes, gen=None, once=False):
        # True means every path exits, None means only some paths do.
        exits = False
        for index in range(gen.offset if gen else 0, len(nodes)):
            node = nodes[index]
            if (gen and isinstance(node, (ast.Expr, ast.Assign, ast.AnnAssign))
                    and isinstance(node.value, (ast.Yield, ast.YieldFrom))):
                if (yield from self.suspend(node, gen, once, exits is False)):
                    break
                result = None
            else:
                result = yield from self.visit(node)
            if isinstance(node, (ast.Return, ast.Raise)) or (isinstance(node, ast.If) and result):
                if gen:
                    gen.offset = len(nodes)
                return True
            if isinstance(node, ast.If) and result is None:
                exits = None
            if gen:
                gen.offset = index + 1
        return exits

    def suspend(self, node, gen, once, guaranteed):
        # Evaluate the operand once. A suspended assignment stores its target
        # only on resumption, after the last delegated value has been yielded.
        value = node.value
        if gen.remaining is None:
            if isinstance(value, ast.YieldFrom):
                source = yield from self.iterable(value.value)
                gen.remaining = yield from self.consume(source, value)
            else:
                yield from self.visit(value)
                gen.remaining = 1
        if guaranteed:
            gen.count += min(1, gen.remaining) if once else gen.remaining
        if once and gen.remaining:
            gen.remaining -= 1
            if not gen.remaining and isinstance(node, ast.Expr):
                gen.remaining = None
                gen.offset += 1
            return True
        gen.remaining = None
        if isinstance(node, ast.Assign):
            for target in node.targets:
                yield from self.visit(target)
        elif isinstance(node, ast.AnnAssign):
            yield from self.visit(node.target)
            self.defer_annotation(node.annotation)
        return False

    def visit_If(self, node):
        yield from self.visit(node.test)
        condition = self.truth(node.test)
        if condition is not None:
            return (yield from self.statements(node.body if condition else node.orelse))
        then_returns = yield from self.statements(node.body)
        else_returns = yield from self.statements(node.orelse)
        return then_returns if then_returns is else_returns else None

    def visit_For(self, node):
        source = yield from self.iterable(node.iter)
        count = yield from self.consume(source, node.iter)
        if not (self.running and source and source.definition and not count):
            yield from self.visit(node.target)
            yield from self.statements(node.body)
        yield from self.statements(node.orelse)

    def register_module(self, path, level=0):
        # Every spelling of a package sees the same imported submodules.
        while path and (level, path) not in self.imported_modules:
            self.imported_modules[level, path] = _DeclPythonModule(level, path)
            path = path.rpartition(".")[0]

    def import_origin(self, level, path):
        # Unproven members retain their qualified spelling, including relative depth.
        return self.imported_modules.get((level, path), "." * level + path)

    def visit_Import(self, node):
        for item in node.names:
            prefix = item.name if item.asname else item.name.partition(".")[0]
            self.bind(item.asname or prefix, item, self.imported_modules[0, prefix])

    def visit_ImportFrom(self, node):
        module = node.module or ""
        root = module.partition(".")[0]
        known = ()
        namespace = self.module.members.get(self.imported_modules[node.level, module]) if module else None
        if not node.level and (root in sys.stdlib_module_names or root in self.allowed):
            known = _DECL_PYTHON_EXPORTS.get(module, ())
        prefix = module + "." if module else ""
        for item in node.names:
            origin = self.import_origin(node.level, prefix + item.name)
            if item.name not in known and not isinstance(origin, _DeclPythonModule):
                self.record(item, item.name, "import")
            name = item.asname or item.name
            if members := self.member_binding(namespace, item.name):
                # A direct import captures the current member, not later replacements.
                self.bind(name, item, members.origins.get(item.name))
                owner = self.scope.target(name)
                if item.name in members.iterables:
                    owner.iterables[name] = members.iterables[item.name]
                if item.name in members.type_aliases:
                    owner.type_aliases[name] = members.type_aliases[item.name]
            else:
                self.bind(name, item, origin)

    def annotation(self, node, context="type"):
        if node:
            previous = self.context
            self.context = context
            result = yield from self.visit(node)
            self.context = previous
            return result

    def defer_annotation(self, node, context="type"):
        if node:
            self.annotations[self.scope, node] = context

    def unquote_type(self, node):
        if not isinstance(node, ast.Constant) or not isinstance(node.value, str):
            return node
        expression = node.value.strip()
        ref = self.syntax_tree(expression, mode="eval")
        if not ref:
            return None
        # Rebase the expression to the literal's contents. Only its first
        # line needs a column shift, measured in UTF-8 bytes like the AST.
        segment = ast.get_source_segment(self.code, node)
        prefix, exact, _ = segment.partition(expression)
        if not exact:
            # Python folds adjacent literals into one Constant. Map byte offsets
            # in the decoded expression back to each literal separately.
            self.rebase_literals(ref.body, node, segment, expression)
            return ref.body
        column = len(prefix.rpartition("\n")[2].encode("utf-8"))
        if "\n" not in prefix:
            column += node.col_offset
        for part in ast.walk(ref.body):
            if getattr(part, "lineno", None) == 1:
                part.col_offset += column
            if getattr(part, "end_lineno", None) == 1:
                part.end_col_offset += column
        ast.increment_lineno(ref, node.lineno - 1 + prefix.count("\n"))
        return ref.body

    @staticmethod
    def rebase_literals(body, node, segment, expression):
        wrapped = "(" + segment + ")"
        lines = wrapped.split("\n")
        offset = -len(node.value[:node.value.index(expression)].encode())
        spans = []
        try:
            for token in tokenize.generate_tokens(io.StringIO(wrapped).readline):
                if token.type != tokenize.STRING:
                    continue
                value = ast.literal_eval(token.string).encode()
                if not value:
                    continue
                row, col = token.start
                column = len(lines[row - 1][:col].encode()) + (node.col_offset - 1 if row == 1 else 0)
                # Decode each physical line using its original quote and prefix.
                # An escaped newline advances the AST row but not the source row.
                opening = re.match(r"""(?i)([ru]*)("{3}|'{3}|["'])""", token.string)
                quote = opening[2]
                pieces = token.string[opening.end():-len(quote)].split("\n")
                column += opening.end()
                for index, piece in enumerate(pieces):
                    if index < len(pieces) - 1:
                        piece += "\n"
                    decoded = ast.literal_eval(opening[0] + piece + quote).encode()
                    end = offset + len(decoded)
                    spans.append((offset, end, node.lineno + row - 1, column))
                    offset = end
                    row += 1
                    column = 0
        except (tokenize.TokenError, SyntaxError, ValueError):
            spans.clear()
        starts = [0]
        for line in expression.split("\n"):
            starts.append(starts[-1] + len(line.encode()) + 1)
        for part in ast.walk(body):
            if not hasattr(part, "lineno"):
                continue
            pos = starts[part.lineno - 1] + part.col_offset
            ast.copy_location(part, node)
            for start, end, row, column in spans:
                if start <= pos < end:
                    part.lineno = row
                    part.col_offset = column + pos - start
                    break

    def visit_Constant(self, node):
        if self.context in ("type", "return", "base") and isinstance(node.value, str):
            self.defer_annotation(self.unquote_type(node), self.context)

    def visit_Name(self, node):
        if isinstance(node.ctx, ast.Store):
            self.bind(node.id, node)
        elif isinstance(node.ctx, ast.Del):
            self.scope.target(node.id).set_binding(node.id, (node.end_lineno, node.end_col_offset), False)
        if self.context and isinstance(node.ctx, ast.Load):
            self.record(node, node.id, "type" if self.context == "implicit" else self.context)

    def class_origin(self, value):
        _, _, origin = self.reference_binding(self.generic_base(value))
        return origin if isinstance(origin, _DeclPythonScope) else None

    def assign(self, targets, value, *, named=False, type_alias=None):
        # Capture the class suite before evaluating arguments or rebinding its name.
        specialized = self.class_origin(value) if type_alias or isinstance(value, ast.Subscript) else None
        if type_alias:
            # Inferred aliases check eager operands but cannot establish that
            # a string is a forward reference. Explicit aliases can.
            context = "implicit" if isinstance(type_alias, ast.Assign) else "type"
            result = yield from self.annotation(value, context)
        else:
            result = yield from self.iterable(value)
        scope = self.scope
        if named:
            if not self.executing:
                return result
            while scope.kind == "comprehension":
                scope = scope.parent
        alias = self.named_alias(value)
        origin = specialized or type_alias or (self.non_list_origin(value) if not result else None)
        # Resolve literal elements before any target can rebind a source name.
        unpacked = {target: list(self.unpack_targets(target, value)) for target in targets
                    if isinstance(target, (ast.Tuple, ast.List))}
        for target in targets:
            if target in unpacked:
                yield from self.consume(result, target)
                yield from self.assign_targets(scope, unpacked[target])
            else:
                yield from self.assign_targets(scope, [(target, origin)], result, alias)
        return result

    def unpack_targets(self, target, value):
        if isinstance(target, (ast.Tuple, ast.List)):
            paired = (isinstance(value, (ast.Tuple, ast.List)) and len(target.elts) == len(value.elts)
                      and not any(isinstance(x, ast.Starred) for x in (*target.elts, *value.elts)))
            for index, part in enumerate(target.elts):
                yield from self.unpack_targets(part, value.elts[index] if paired else None)
        elif (self.scope is self.module and isinstance(target, ast.Name) and isinstance(value, ast.Call)
              and value in self.factory_calls and self.declare(target.id, "type")):
            yield target, value
        else:
            yield target, self.non_list_origin(value) if value else None

    def assign_targets(self, scope, targets, result=None, alias=None):
        for target, origin in targets:
            if isinstance(target, ast.Name):
                name = target.id
                scope.bind(name, target, origin)
                owner = scope.target(name)
            elif isinstance(target, ast.Attribute):
                yield from self.visit(target)
                receiver = self.reference_binding(self.generic_base(target.value))
                owner = self.member_overrides(*receiver, create=True)
                if not owner:
                    continue
                name = target.attr
                owner = scope.effect_target(owner)
                owner.set_binding(name, (target.lineno, target.col_offset), True, origin)
            elif isinstance(target, ast.Subscript):
                yield from self.visit_Subscript(target, result)
                continue
            else:
                yield from self.visit(target)
                continue
            if result:
                owner.iterables[name] = result
            if alias:
                owner.type_aliases[name] = alias

    def member_overrides(self, owner, name, origin, *, create=False):
        # Imported members share writes by qualified origin even when there
        # is no evidence that the member itself is a module.
        if create and self.scope is not self.module and not isinstance(origin, (_DeclPythonModule, str)):
            return None
        if isinstance(origin, (_DeclPythonScope, _DeclPythonModule, str)):
            owner, name = self.module, origin
        if not owner:
            return None
        if create and name not in owner.members:
            owner.members[name] = _DeclPythonScope(0, 0, "members")
            owner.members[name].parent = self.module
        return owner.members.get(name)

    def member_binding(self, namespace, name):
        # As with globals, a nested write stays private until the suite runs.
        if namespace:
            current, at = self.scope.visible_binding(namespace, name)
            self.reads.add((name, current))
            if current.bound(name, at):
                return current

    def reference_binding(self, node):
        """Resolve the binding and canonical origin at each step of a dotted name."""
        if isinstance(node, ast.Name):
            name = node.id
            owner, _ = self.owner(name, (node.lineno, node.col_offset))
        elif isinstance(node, ast.Attribute):
            # Specializing a class leaves its suite's member bindings intact.
            owner, key, origin = self.reference_binding(self.generic_base(node.value))
            namespace = self.member_overrides(owner, key, origin)
            name = node.attr
            if members := self.member_binding(namespace, name):
                owner = members
            elif isinstance(origin, _DeclPythonInstance):
                owner = origin.suite
            elif isinstance(origin, _DeclPythonScope):
                owner = origin
            elif isinstance(origin, _DeclPythonModule):
                return None, name, self.import_origin(origin.level, origin.name + "." + name)
            elif isinstance(origin, str):
                return None, name, origin + "." + name
            else:
                return None, name, None
        else:
            return None, "", None
        return owner, name, owner.origins.get(name) if owner else None

    @staticmethod
    def generic_base(node):
        return node.value if isinstance(node, ast.Subscript) else node

    def generic_binding(self, base, *, subscript=True):
        """Return the type name and whether a binding supports quoted arguments."""
        scope, key, origin = self.reference_binding(base)
        if not key:
            return "", False
        if (isinstance(origin, (_DeclPythonModule, _DeclPythonInstance, *_DECL_PYTHON_VALUE_ORIGINS))
                or (scope and key in scope.iterables)):
            return "", False
        if (isinstance(origin, (_DeclPythonScope, ast.Assign, ast.AnnAssign))
                or (scope and key in scope.type_aliases)):
            return key, True
        builtins_allowed = _DECL_PYTHON_BUILTIN_GENERICS if subscript else _DECL_PYTHON_TYPE_ARGS
        if isinstance(origin, str) and "." in origin:
            module, _, target = origin.rpartition(".")
            if origin in _DECL_PYTHON_STDLIB_GENERICS:
                return origin, True
            if target.isupper() and (module.partition(".")[0] in sys.stdlib_module_names
                                     or target not in self.template_classes):
                return "", False
            if target[:1].isupper() or (module == "builtins" and target in builtins_allowed):
                return target, True
            return "", False
        builtin = self.call_target(base)[1]
        if builtin in builtins_allowed:
            return builtin, True
        return (key if key[0].isupper() else ""), False

    def implicit_alias(self, value, *, operand=False):
        if isinstance(value, ast.BinOp) and isinstance(value.op, ast.BitOr):
            types = [part for part in (value.left, value.right)
                     if not (isinstance(part, ast.Constant) and part.value is None)]
            return bool(types) and all(self.implicit_alias(part, operand=True) for part in types)
        if isinstance(value, ast.Call):
            factory = self.typing_member(value.func)
            return (factory == "NewType" or factory in _DECL_PYTHON_TYPE_PARAMETERS
                    or (isinstance(value.func, ast.Name) and value.func.id in ("Literal", "Annotated")))
        base = self.generic_base(value)
        name, declared = self.generic_binding(base, subscript=isinstance(value, ast.Subscript))
        if not name:
            return False
        if not isinstance(value, ast.Subscript):
            return operand
        args = value.slice.elts if isinstance(value.slice, ast.Tuple) else [value.slice]
        known = (name in _DECL_PYTHON_GENERICS or name in _DECL_PYTHON_ALIAS_FACTORIES
                 or name in _DECL_PYTHON_STDLIB_GENERICS)
        # Literal values and Annotated metadata are not forward references.
        if name == "Literal":
            return True
        for arg in args[:1] if name == "Annotated" else args:
            if isinstance(arg, ast.Constant) and isinstance(arg.value, str):
                ref = self.unquote_type(arg)
                if not ref:
                    return False
                if (known and isinstance(ref, ast.Name)) or (isinstance(ref, ast.Constant) and ref.value is None):
                    continue
                if not self.implicit_alias(ref, operand=True):
                    return False
        if known:
            return True
        arg = args[0] if args else None
        if isinstance(arg, ast.Constant):
            if isinstance(arg.value, str):
                # A string key alone cannot establish that the base is a generic.
                return declared
            return arg.value is None or arg.value is Ellipsis
        return self.implicit_alias(arg, operand=True)

    def visit_Assign(self, node):
        type_alias = None
        if self.scope is self.module and self.implicit_alias(node.value):
            for target in node.targets:
                if isinstance(target, ast.Name) and self.declare(target.id, "type"):
                    type_alias = node
        yield from self.assign(node.targets, node.value, type_alias=type_alias)

    def visit_Dict(self, node):
        for key, value in zip(node.keys, node.values):
            if key is not None:  # **mapping has no key expression.
                yield from self.visit(key)
            yield from self.visit(value)

    def visit_NamedExpr(self, node):
        return (yield from self.assign((node.target,), node.value, named=True))

    def visit_MatchAs(self, node):
        yield from self.generic_visit(node)
        if node.name:
            self.bind(node.name, node)

    visit_MatchStar = visit_MatchAs

    def visit_MatchClass(self, node):
        yield from self.annotation(node.cls)
        for pattern in (*node.patterns, *node.kwd_patterns):
            yield from self.visit(pattern)

    def visit_MatchMapping(self, node):
        yield from self.generic_visit(node)
        if node.rest:
            self.bind(node.rest, node)

    def visit_ExceptHandler(self, node):
        yield from self.annotation(node.type)
        if node.name:
            # The body shares its enclosing suite. Only the target is temporary.
            target = self.scope.target(node.name)
            first = node.body[0]
            target.set_binding(node.name, (first.lineno, first.col_offset), True)
        yield from self.statements(node.body)
        if node.name:
            target.set_binding(node.name, (node.end_lineno, node.end_col_offset), False)

    def typing_member(self, node):
        scope, key, origin = self.reference_binding(node)
        # Excerpts may omit imports for alias markers. Type parameter
        # factories require an actual binding from a typing module.
        if not scope and isinstance(node, ast.Name):
            if key == "TypeAlias" or key in _DECL_PYTHON_ALIAS_FACTORIES:
                return key
        if isinstance(origin, str):
            module, _, member = origin.rpartition(".")
            if module in ("typing", "typing_extensions"):
                return member

    def visit_AnnAssign(self, node):
        annotation = self.unquote_type(node.annotation)
        if node.value:
            if self.typing_member(annotation) == "TypeAlias":
                yield from self.assign((node.target,), node.value, type_alias=node)
                if isinstance(node.target, ast.Name):
                    self.declare(node.target.id, "type")
            else:
                yield from self.assign((node.target,), node.value)
        elif not isinstance(node.target, ast.Name):
            yield from self.visit(node.target)
        self.defer_annotation(annotation)

    def visit_TypeAlias(self, node):
        self.bind(node.name.id, node.name)
        self.declare(node.name.id, "type")
        owner = self.scope.target(node.name.id)
        with self.type_parameters(node):
            owner.origins[node.name.id] = self.class_origin(node.value)
            self.defer_annotation(node.value)
            owner.type_aliases[node.name.id] = self.scope, node.value

    def named_alias(self, node):
        if isinstance(node, ast.Name):
            owner, _ = self.owner(node.id, (node.lineno, node.col_offset))
            return owner.type_aliases.get(node.id) if owner else None

    def visit_Attribute(self, node):
        yield from self.visit(node.value)
        if self.running and node.attr == "__value__" and isinstance(node.ctx, ast.Load):
            alias = self.named_alias(node.value)
            if alias in self.annotations:
                # Resolve names lexically, but include writes pending at the first access.
                context = self.annotations.pop(alias)
                outer = self.scope
                self.scope = _DeclPythonScope(0, 0, "annotation")
                self.scope.parent, value = alias
                self.scope.caller = outer
                yield from self.annotation(value, context)
                self.scope = outer

    def visit_Subscript(self, node, replacement=None):
        # Generic aliases may also appear on the RHS of plain assignments.
        context = self.context
        if not context and isinstance(node.ctx, ast.Load) and self.generic_binding(node.value)[0]:
            # Check eager names in a possible generic, but leave string keys alone.
            context = "implicit"
        if context:
            member = self.typing_member(node.value)
            yield from self.visit(node.value)
            if member == "Literal":
                yield from self.annotation(node.slice, None)
            elif member == "Annotated" and isinstance(node.slice, ast.Tuple):
                for index, arg in enumerate(node.slice.elts):
                    yield from self.annotation(arg, context if index == 0 else None)
            else:
                yield from self.annotation(node.slice, context)
        else:
            yield from self.generic_visit(node)
            if not self.running or isinstance(node.ctx, ast.Load):
                return
            collection = self.named_iterable(node.value)
            if isinstance(node.slice, ast.Slice):
                added = yield from self.consume(replacement, node)
                if not collection:
                    return
                bounds = [self.constant(part) if part else None
                          for part in (node.slice.lower, node.slice.upper, node.slice.step)]
                # Unknown bounds may remove every element. Literal bounds use
                # Python's own clipping and stride rules without allocating a list.
                remaining = 0
                if all(b is None or isinstance(b, int) for b in bounds) and bounds[2] != 0:
                    remaining = collection.count - len(range(collection.count)[slice(*bounds)])
                collection.count = min(sys.maxsize, remaining + added)
            elif collection:
                key = self.constant(node.slice)
                if isinstance(node.ctx, ast.Del):
                    collection.remove_one(key)
                elif collection.keys is not None:
                    if key is not NotImplemented:
                        collection.keys = collection.keys | {key}
                    collection.count = max(collection.count, len(collection.keys), 1)

    def visit_ClassDef(self, node):
        for decorator in node.decorator_list:
            yield from self.visit(decorator)
        self.declare(node.name, "class")
        with self.type_parameters(node):
            for base in node.bases:
                yield from self.annotation(base, "base")
            for keyword in node.keywords:
                yield from self.visit(keyword)
            inner = _DeclPythonScope(0, 0, "class")
            inner.parent = self.scope
            yield from self.visit_body(inner, node.body)
        self.scope.apply_effects(inner, node)
        self.bind(node.name, node, origin=inner)

    def non_list_origin(self, value):
        # Preserve known non-list receivers through simple aliases and construction.
        if isinstance(value, (ast.Constant, ast.Tuple, ast.Set)):
            return value
        if isinstance(value, ast.UnaryOp) and isinstance(value.op, (ast.UAdd, ast.USub, ast.Invert)):
            if isinstance(self.non_list_origin(value.operand), _DECL_PYTHON_VALUE_ORIGINS):
                return value
            return None
        if isinstance(value, ast.BinOp):
            set_operation = isinstance(value.op, (ast.BitAnd, ast.Sub, ast.BitXor, ast.BitOr))
            if all(isinstance(self.non_list_origin(part), _DECL_PYTHON_VALUE_ORIGINS)
                   or (set_operation and self.named_iterable(part))
                   for part in (value.left, value.right)):
                return value
            return None
        base = self.generic_base(value.func) if isinstance(value, ast.Call) else value
        _, _, origin = self.reference_binding(base)
        if isinstance(value, ast.Call) and isinstance(origin, _DeclPythonScope):
            return _DeclPythonInstance(origin)
        if isinstance(origin, (ast.AST, _DeclPythonScope, _DeclPythonInstance, _DeclPythonModule)):
            return origin
        if isinstance(value, (ast.Name, ast.Attribute)):
            if isinstance(origin, str) and not origin.startswith("builtins."):
                return origin
            builtin = self.call_target(value)[1]
            if builtin in _DECL_PYTHON_BUILTIN_GENERICS:
                return "builtins." + builtin
        if isinstance(value, ast.Call):
            builtin = self.call_target(value.func)[1]
            if builtin and builtin != "type" and isinstance(getattr(builtins, builtin, None), type):
                return value

    def call_target(self, func):
        """Resolve a direct function or builtin before evaluating the arguments."""
        base = self.generic_base(func)
        root = base.value if isinstance(base, ast.Attribute) else base
        if not isinstance(root, ast.Name):
            return None, None
        name = root.id
        owner, at = self.owner(name, (root.lineno, root.col_offset))
        if isinstance(base, ast.Attribute):
            module = owner.origins.get(name) if owner and owner.bound(name, at) else None
            if not isinstance(module, _DeclPythonModule) or module.level or module.name != "builtins":
                return None, None
            name = base.attr
        elif owner and owner.bound(name, at):
            origin = owner.origins.get(name)
            if not isinstance(origin, str) or not origin.startswith("builtins."):
                return (owner.functions.get(name) if base is func else None), None
            name = origin.removeprefix("builtins.")
        elif owner and owner.kind != "module":
            # A deleted function local still hides the builtin.
            return None, None
        if base is not func and name not in _DECL_PYTHON_BUILTIN_GENERICS:
            return None, None
        return None, name

    def list_receiver(self, receiver, collection):
        if collection:
            return collection.is_list
        if isinstance(receiver, (ast.Name, ast.Attribute)):
            # A variable from an unknown factory may still hold a list.
            owner, name, origin = self.reference_binding(receiver)
            return not owner or (not origin and name not in owner.functions)
        if isinstance(receiver, ast.Subscript) and isinstance(receiver.slice, ast.Slice):
            return self.list_receiver(receiver.value, self.named_iterable(receiver.value))
        if isinstance(receiver, ast.BinOp) and isinstance(receiver.op, (ast.Add, ast.Mult)):
            return any(self.list_receiver(part, self.named_iterable(part))
                       for part in (receiver.left, receiver.right))
        if isinstance(receiver, ast.Call):
            func = receiver.func
            if isinstance(func, ast.Attribute) and func.attr == "copy":
                return self.list_receiver(func.value, self.named_iterable(func.value))
            return self.call_target(func)[1] in ("list", "sorted")
        return isinstance(receiver, (ast.List, ast.ListComp))

    def visit_FunctionDef(self, node):
        for decorator in getattr(node, "decorator_list", ()):
            yield from self.visit(decorator)
        args = node.args
        params = [*args.posonlyargs, *args.args, *args.kwonlyargs]
        params.extend(arg for arg in (args.vararg, args.kwarg) if arg)
        for default in (*args.defaults, *args.kw_defaults):
            if default:
                yield from self.visit(default)
        if not isinstance(node, ast.Lambda):
            self.bind(node.name, node)
        with self.type_parameters(node):
            for param in params:
                self.defer_annotation(param.annotation)
            self.defer_annotation(getattr(node, "returns", None), "return")
            # Index the suite once so a call can distinguish a generator
            # from an ordinary function before visiting any statements.
            template = _DeclPythonScope(0, 0, "def")
            template.parent = self.scope
            template.bindings.update(p.arg for p in params)
            template.collect_locals([node.body] if isinstance(node, ast.Lambda) else node.body)
            definition = (node, template)
            if node not in self.checked:
                self.pending[node] = definition
        if isinstance(node, ast.FunctionDef):
            self.scope.target(node.name).functions[node.name] = definition

    visit_AsyncFunctionDef = visit_Lambda = visit_FunctionDef

    @staticmethod
    def constant(node):
        if isinstance(node, ast.Constant):
            return node.value
        if (isinstance(node, ast.UnaryOp) and isinstance(node.op, (ast.UAdd, ast.USub))
                and isinstance(node.operand, ast.Constant) and isinstance(node.operand.value, (int, float))):
            value = node.operand.value
            return -value if isinstance(node.op, ast.USub) else value
        return NotImplemented

    @classmethod
    def truth(cls, node):
        value = cls.constant(node)
        if value is not NotImplemented:
            return bool(value)
        if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.Not):
            value = cls.truth(node.operand)
            return None if value is None else not value
        if isinstance(node, ast.BoolOp):
            stop = isinstance(node.op, ast.Or)
            unknown = False
            for operand in node.values:
                value = cls.truth(operand)
                if value is stop:
                    return stop
                unknown |= value is None
            return None if unknown else not stop
        if isinstance(node, (ast.List, ast.Tuple, ast.Set, ast.Dict)):
            items = node.keys if isinstance(node, ast.Dict) else node.elts
            if not items:
                return False
            if any(item is not None and not isinstance(item, ast.Starred) for item in items):
                return True
        return None

    def visit_BoolOp(self, node):
        outer = self.executing
        required = isinstance(node.op, ast.And)
        for value in node.values:
            yield from self.visit(value)
            self.executing = self.executing and self.truth(value) is required
        self.executing = outer

    def visit_Compare(self, node):
        outer = self.executing
        yield from self.visit(node.left)
        left = self.constant(node.left)
        comparisons = {ast.Lt: operator.lt, ast.LtE: operator.le, ast.Gt: operator.gt,
                       ast.GtE: operator.ge, ast.Eq: operator.eq, ast.NotEq: operator.ne}
        for op, operand in zip(node.ops, node.comparators):
            yield from self.visit(operand)
            right = self.constant(operand)
            compare = comparisons.get(type(op))
            try:
                self.executing = (self.executing and compare is not None and left is not NotImplemented
                                  and right is not NotImplemented and compare(left, right))
            except TypeError:
                self.executing = False
            left = right
        self.executing = outer

    def visit_IfExp(self, node):
        yield from self.visit(node.test)
        outer = self.executing
        condition = self.truth(node.test)
        self.executing = outer and condition is True
        yield from self.visit(node.body)
        self.executing = outer and condition is False
        yield from self.visit(node.orelse)
        self.executing = outer

    def iteration_count(self, iterable):
        """A lower bound on iterations, without materializing a range or unpacking."""
        if (isinstance(iterable, ast.Call) and isinstance(iterable.func, ast.Name)
                and iterable.func.id == "range" and not iterable.keywords and 1 <= len(iterable.args) <= 3
                and not self.owner("range", (iterable.lineno, iterable.col_offset))[0]):
            args = [self.constant(arg) for arg in iterable.args]
            if all(isinstance(arg, int) for arg in args) and (len(args) < 3 or args[2]):
                return len(range(*args)[:sys.maxsize])
        if isinstance(iterable, ast.Constant) and isinstance(iterable.value, (str, bytes)):
            return len(iterable.value)
        if isinstance(iterable, (ast.List, ast.Tuple)):
            return sum(not isinstance(item, ast.Starred) for item in iterable.elts)
        return 0

    def named_iterable(self, node):
        owner, name, _ = self.reference_binding(node)
        return owner.iterables.get(name) if owner else None

    def iterable(self, node):
        result = yield from self.visit(node)
        if isinstance(node, (ast.Name, ast.Attribute)):
            return self.named_iterable(node)
        if result:
            return result
        if isinstance(node, (ast.Dict, ast.Set)):
            # Unknown keys may coincide. Only distinct constants prove repetition.
            items = node.keys if isinstance(node, ast.Dict) else node.elts
            known = frozenset(self.constant(item) for item in items) - {NotImplemented}
            count = len(known) or int(self.truth(node) is True)
            return _DeclPythonIterable(count, keys=known if isinstance(node, ast.Dict) else None)
        count = self.iteration_count(node)
        if count or isinstance(node, ast.List):
            return _DeclPythonIterable(count, is_list=isinstance(node, ast.List))

    def visit_BinOp(self, node):
        if not isinstance(node.op, ast.BitOr):
            yield from self.generic_visit(node)
            return
        left = yield from self.iterable(node.left)
        right = yield from self.iterable(node.right)
        if left and right and left.keys is not None and right.keys is not None:
            keys = left.keys | right.keys
            return _DeclPythonIterable(max(left.count, right.count, len(keys)), keys=keys)

    def visit_GeneratorExp(self, node):
        # Only the outermost iterable is evaluated at construction.
        source = yield from self.iterable(node.generators[0].iter)
        gen = _DeclPythonIterable(0, node, self.scope, source)
        self.pending_generators.add(gen)
        return gen

    def consume(self, gen, site, once=False):
        if gen is None:
            return 0
        if gen.definition:
            if not self.running or gen.offset >= len(gen.definition[0].body):
                return 0
            before = gen.count
            yield gen.definition, site, gen, once
            return gen.count - before
        if gen.node is None:
            return gen.count
        if not self.running or gen in self.active:
            return 0
        if gen in self.pending_generators:
            self.pending_generators.remove(gen)
            gen.count = yield from self.consume(gen.source, site)
        elif not gen.count:
            return 0
        count = min(1, gen.count) if once else gen.count
        gen.count -= count
        self.active.add(gen)
        emitted = yield from self.comprehension(gen.node, gen.parent, count, gen.source)
        self.active.remove(gen)
        return emitted

    def visit_ListComp(self, node):
        source = yield from self.iterable(node.generators[0].iter)
        count = yield from self.consume(source, node.generators[0].iter)
        emitted = yield from self.comprehension(node, self.scope, count, source)
        keys = frozenset() if isinstance(node, ast.DictComp) else None
        return _DeclPythonIterable(emitted, keys=keys, is_list=isinstance(node, ast.ListComp))

    visit_SetComp = visit_DictComp = visit_ListComp

    def comprehension(self, node, parent, count, source=None):
        # Visit even uncertain paths for references. A second guaranteed
        # iteration observes writes from the first, without unrolling ranges.
        outer, executing, repeating = self.scope, self.executing, self.repeating
        inner = _DeclPythonScope(0, 0, "comprehension")
        inner.parent, inner.caller = parent, outer
        self.scope = inner
        first = 0
        emitted = 0
        # Do not multiply replays across nested comprehensions.
        for iteration in range(1 if repeating else 2):
            self.repeating = repeating or bool(iteration)
            self.executing = executing
            repeat = None
            for index in range(first, len(node.generators)):
                generator = node.generators[index]
                if index != first:
                    source = yield from self.iterable(generator.iter)
                    count = yield from self.consume(source, generator.iter)
                self.executing = self.executing and not generator.is_async and count > 0
                if self.executing and count > 1:
                    repeat = index, source
                yield from self.visit(generator.target)
                for test in generator.ifs:
                    yield from self.visit(test)
                    self.executing = self.executing and self.truth(test) is True
            if isinstance(node, ast.DictComp):
                yield from self.visit(node.key)
                yield from self.visit(node.value)
            else:
                yield from self.visit(node.elt)
            emitted += self.executing
            if repeat is None:
                break
            # Resume the innermost repeating clause, reusing its iterator.
            first, source = repeat
            # A generator's count was already consumed. A collection can
            # shrink through any alias during the first iteration.
            if source.node is None and not source.definition and source.count < 2:
                break
            count = 1
        self.scope, self.executing, self.repeating = outer, executing, repeating
        return min(emitted, 1) if isinstance(node, (ast.SetComp, ast.DictComp)) else emitted

    def visit_Call(self, node):
        func = node.func
        inner, builtin = self.call_target(func)
        factory = self.typing_member(func)
        # A later tuple element can rebind this callee before unpacking begins.
        if self.scope is self.module:
            if self.implicit_alias(node):
                self.factory_calls.add(node)
            else:
                self.factory_calls.discard(node)
        consumer = mutation = None
        iterable_index = 0
        if builtin in ("next", "list", "tuple", "set", "dict", "frozenset", "sum", "any", "all",
                       "sorted", "min", "max", "bytes", "bytearray"):
            consumer = builtin
            if consumer in ("min", "max") and (len(node.args) != 1 or isinstance(node.args[0], ast.Starred)):
                consumer = None
        callee = self.generic_base(func)
        if isinstance(callee, ast.Name):
            self.record(callee, callee.id, "ctor")
        elif isinstance(callee, ast.Attribute):
            base = callee.value
            while isinstance(base, (ast.Attribute, ast.Subscript)):
                base = base.value
            if isinstance(base, ast.Name):
                self.record(base, base.id, "receiver")
        if isinstance(func, ast.Attribute):
            receiver = func.value
            if func.attr == "fromkeys" and self.call_target(receiver)[1] == "dict":
                consumer = "fromkeys"
            if self.running and func.attr in ("append", "insert", "extend", "clear", "pop", "popitem",
                                              "remove", "discard", "difference_update", "intersection_update",
                                              "symmetric_difference_update"):
                mutation = self.named_iterable(receiver)
                if func.attr == "extend":
                    if self.call_target(receiver)[1] == "list":
                        # The unbound method takes the destination before the iterable.
                        consumer = func.attr
                        iterable_index = 1
                        mutation = self.named_iterable(node.args[0]) if node.args else None
                    elif self.list_receiver(receiver, mutation):
                        consumer = func.attr
                    else:
                        mutation = None
        previous = self.context
        self.context = None
        if isinstance(func, ast.Attribute) and func.attr == "copy" and not node.args and not node.keywords:
            source = yield from self.iterable(func.value)
            self.context = previous
            if source and source.keys is not None:
                return _DeclPythonIterable(source.count, keys=source.keys)
            return
        yield from self.visit(func)
        gen = None
        for index, arg in enumerate(node.args):
            if consumer and index == iterable_index:
                gen = yield from self.iterable(arg)
            elif (factory == "NewType" and index == 1) or (factory == "TypeVar" and index > 0):
                yield from self.annotation(arg)
            elif index == 1 and isinstance(func, ast.Name) and func.id in ("isinstance", "issubclass"):
                yield from self.annotation(arg, "isinstance")
            else:
                yield from self.visit(arg)
        for keyword in node.keywords:
            if ((factory == "NewType" and keyword.arg == "tp")
                    or (factory in ("TypeVar", "ParamSpec") and keyword.arg == "bound")
                    or (factory in _DECL_PYTHON_TYPE_PARAMETERS and keyword.arg == "default")):
                yield from self.annotation(keyword.value)
            else:
                yield from self.visit(keyword)
        self.context = previous
        count = (yield from self.consume(gen, node, once=consumer == "next")) if gen else 0
        if consumer == "list":
            return _DeclPythonIterable(count, is_list=True)
        if consumer == "dict":
            keys = frozenset(keyword.arg for keyword in node.keywords if keyword.arg is not None)
            if gen and gen.keys is not None:
                keys |= gen.keys
            # Iterable pairs may repeat keys, even when their count is known.
            return _DeclPythonIterable(max(len(keys), int(count > 0)), keys=keys)
        if consumer == "fromkeys":
            return _DeclPythonIterable(int(count > 0), keys=frozenset())
        if mutation:
            if func.attr in ("append", "insert", "extend"):
                added = count if func.attr == "extend" else 1
                mutation.count = min(sys.maxsize, mutation.count + added)
            elif func.attr in ("pop", "remove", "popitem", "discard"):
                mutation.remove_one(self.constant(node.args[0]) if node.args else NotImplemented)
            else:
                mutation.count = 0
                if mutation.keys is not None:
                    mutation.keys = frozenset()
        if inner and self.running:
            if inner[1].generator:
                return _DeclPythonIterable(0, definition=inner)
            yield inner, node


def _decl_python_imports(text):
    """Track def/class suites, including inline ones, in potentially incomplete snippets."""
    offsets = [0] + [m.end() for m in re.finditer("\n", text)]
    imports = []
    scopes = [_DeclPythonScope(0, len(text), "module")]
    stack = scopes.copy()
    pending = None
    inline = False
    depth = 0
    statement = []

    def bind(owner):
        if statement and statement[0][0] == "global":
            owner.globals.update(word for word, _ in statement[1:] if word.isidentifier())
            return
        # A plain import binds its first component. A from-import also
        # requires the original declaration, independently of any alias.
        if not statement or statement[0][0] not in ("from", "import"):
            return
        from_import = statement[0][0] == "from"
        tokens = iter(statement)
        for word, _ in tokens:
            if word == "import":
                break
        name = None
        alias = False
        for word, pos in tokens:
            if word == ",":
                if name:
                    owner.bindings.add(name)
                name = None
            elif word == "as":
                alias = True
            elif alias:
                name, alias = word, False
            elif name is None and word.isidentifier():
                if from_import:
                    imports.append((word, pos))
                name = word
        if name:
            owner.bindings.add(name)

    try:
        for token in tokenize.generate_tokens(io.StringIO(text).readline):
            row, column = token.start
            pos = offsets[row - 1] + column if row <= len(offsets) else len(text)
            word = token.string
            if token.type == tokenize.INDENT:
                stack.append(pending or stack[-1])
                pending = None
            elif token.type == tokenize.DEDENT:
                ended = stack.pop()
                if ended is not stack[-1]:
                    ended.end = pos
            elif token.type in (tokenize.NL, tokenize.COMMENT, tokenize.ENDMARKER):
                continue
            elif word == ":" and not depth:
                if statement and statement[0][0] in ("def", "class"):
                    pending = _DeclPythonScope(pos + 1, len(text), statement[0][0])
                    scopes.append(pending)
                    inline = False
                statement.clear()
            elif token.type == tokenize.NEWLINE or word == ";":
                bind(pending or stack[-1])
                if pending and token.type == tokenize.NEWLINE and inline:
                    pending.end = pos
                    pending = None
                statement.clear()
            else:
                if pending:
                    inline = True
                depth += (word in ("(", "[", "{")) - (word in (")", "]", "}"))
                if word != "async":
                    statement.append((word, pos))
    except (tokenize.TokenError, IndentationError):
        pass  # Keep completed imports before an unfinished statement.
    for scope in scopes[1:]:
        scopes[0].bindings.update(scope.bindings & scope.globals)
        scope.bindings.difference_update(scope.globals)
    return imports, scopes


def _decl_type_uses(code, lang, visible=(), *, allowed=(), variants=None, ts=None, python=None, source=None, scopes=()):
    """Collect (name, line, context) for each type use, relative unless a source is supplied.

    A shared index supplies the TypeScript token site or a known unbound Python name.
    """
    if lang == "python":
        visitor = python or _DeclPythonUses.parse(code, allowed)
        if visitor:
            return list(visitor.results(scoped=python is not None, source=source))
    found = []
    annotations, type_arrows = [], set()
    method_names, method_params = set(), set()
    scoped = ts is not None
    if lang == "typescript":
        ts = ts or _DeclTsBindings(code)
        ts.declarations()  # Populate lexical bindings for rule snippets as well as templates.
        t = ts.tokens
        cleaned = t.text
        annotations, type_arrows = ts.annotations, ts.type_arrows
        method_names, method_params = ts.method_names, ts.method_params
    else:
        cleaned = _decl_clean(code, lang)
        if lang == "python":
            annotations, type_arrows = _decl_annotation_types(cleaned, lang, code, {})
    generic_params, generic_uses = _decl_generic_types(
        cleaned, lang, type_arrows=type_arrows, method_params=method_params, tokens=ts.tokens if ts else None
    )
    if lang == "python":
        # Tokenize the original source so string-only suites still have a statement.
        imports, scopes = _decl_python_imports(code) if "import" in cleaned else ([], [])
        # Preserve offsets while treating explicit line continuations as trivia.
        cleaned = cleaned.replace("\\\n", " \n")
    used_positions = set()
    kotlin_imports = {}

    def add(name, position, context):
        if lang in ("swift", "kotlin") and context in ("type", "extension", "typealias") and name in visible:
            tail = re.match(r"(?:\.[A-Z]\w*)+", cleaned[position + len(name):])
            if tail:
                namespace = next((owner for start, end, owner in scopes if start < position < end), "")
                owner = _decl_alias_target(_decl_scoped_type(visible, name, namespace), visible)
                imported = kotlin_imports.get(name)
                if imported is None or imported.endswith("." + owner.qualified_name):
                    suffix = tail.group()
                    if lang == "swift":
                        suffix = re.sub(r"\.(Type|Protocol)$", "", suffix)
                        parent, _, case = (owner.qualified_name + suffix).rpartition(".")
                        if parent in visible and case in visible[parent].cases:
                            suffix = suffix.rpartition(".")[0]
                    name = owner.qualified_name + suffix
        spelling = name
        root, dot, member = name.partition(".")
        if any(start <= position < end for start, end in generic_params.get(root, ())):
            return
        if lang == "python" and context != "import":
            # A class body sees its own bindings, but nested methods do not inherit them.
            nested = False
            for scope in reversed(scopes):
                if scope.start <= position < scope.end:
                    if scope.kind != "class" or not nested:
                        if root in scope.bindings:
                            return
                        if root in scope.globals:
                            if root in scopes[0].bindings:
                                return
                            break
                    nested = True
        if lang == "typescript" and context != "import":
            site = t.index.get(position, -1)
            if context == "cast" and t[site - 1] == "as" and t.pos[site - 2] in ts.export_positions:
                return
            if context == "generic" and re.search(r"(?<![\w$])typeof\s*$", cleaned[:position]):
                context = "typeof"
            value_use = context in ("call", "receiver", "ctor", "jsx", "typeof", "alias") or (
                context == "heritage" and position in ts.superclass_positions)
            local = ts.local(root, site, type_use=not value_use)
            owner = root if local else ts.owner(root, site, type_use=not value_use)
            if value_use and not dot and (local or any(
                    s.kind in _DECL_TS_VALUES for s in ts.definitions.get(owner, ()))):
                used_positions.add(position)
                return
            qualified = context == "heritage" or (
                context == "typeof" and (local is not None or owner in ts.definitions
                                         or owner in visible or root in ts.aliases)
            )
            if not local and owner == root and root in ts.aliases:
                original, module, _ = ts.aliases[root]
                if not dot:
                    return  # Check the original at the import site.
                if original is None:
                    # A star binding is a module, not a type. Only validate
                    # members when there is a corresponding template export.
                    if Path(module).stem not in ts.modules and not ts.imported(member.partition(".")[0], module):
                        return
                    qualified = True
                else:
                    if original != "default":
                        owner = original
                    sources = ts.imported(original, module)
                    qualified |= any(s.kind in ("namespace", "enum") for s in sources)
            elif dot:
                if local:
                    qualified |= local.kind in ("namespace", "enum")
                elif owner in ts.definitions:
                    qualified |= any(s.kind in ("namespace", "enum") for s in ts.definitions[owner])
                elif owner in visible:
                    qualified |= bool(visible[owner].ts_kinds & {"namespace", "enum"})
            # Framework paths and JSX members resolve through their root.
            # An enum or namespace owns the actual qualified type.
            name = owner + dot + member if qualified else owner
        if not _decl_type_ok(name, lang) and not (
                lang == "typescript" and context == "import" and name == "default"):
            return
        if name in DECLARATIONS_PRIMITIVES.get(lang, ()):
            return
        used_positions.add(position)
        line = source.line_at(position) if source is not None else cleaned.count("\n", 0, position)
        use = (name, line, context)
        found.append((*use, t.index.get(position, -1), spelling) if scoped else use)

    def skip_call(position):
        prefix = cleaned[max(0, position - 24):position]
        if re.search(r"(?:\bfn|\bfunc|\bfun|\bdef|\bclass|\bstruct|\benum|\bprotocol|\binterface|\bobject|\btype)\s+$", prefix):
            return True
        if prefix.rstrip().endswith(("@", "#")):
            return True
        return False

    if lang == "swift":
        annotation = r"(?::|->)\s*(?:some[ \t]+|any[ \t]+)?(?:@\w+[ \t]+)*\[?\(?[ \t]*"
        for match in re.finditer(annotation + "(" + _DECL_TYPE_NAME + ")", cleaned):
            add(match.group(1), match.start(1), "type")
        for match, _ in _decl_constructor_calls(cleaned, _DECL_TYPE_NAME, lang):
            if not skip_call(match.start(1)):
                add(match.group(1), match.start(1), "ctor")
        for match in re.finditer(r"\b([A-Z]\w*)\s*\.(?:init|self)\b", cleaned):
            add(match.group(1), match.start(1), "metatype")
        for match in re.finditer(r"\b(?:is|as[?!]?)\s+([A-Z]\w*)", cleaned):
            add(match.group(1), match.start(1), "cast")
        for match in re.finditer(r"\btypealias\s+\w+\s*=\s*([A-Z]\w*)", cleaned):
            add(match.group(1), match.start(1), "typealias")
        for match in re.finditer(r"\bextension\s+([A-Z]\w*)", cleaned):
            add(match.group(1), match.start(1), "extension")
        for match in re.finditer(r"\bcase\s+\w+\s*\(([^)]*)\)", cleaned):
            for token in re.finditer(r"\b([A-Z]\w*)", match.group(1)):
                add(token.group(1), match.start(1) + token.start(1), "payload")
        # A bare `import Module` names a module, never a type; only a scoped import imports a
        # declaration, and that declaration is the last PascalCase path segment.
        for match in re.finditer(
            r"(?m)^\s*import\s+(?:class|struct|enum|protocol|typealias|func|var|let)\s+"
            r"[\w.]+\.([A-Z]\w*)", cleaned
        ):
            add(match.group(1), match.start(1), "import")
        # A static call on a type (`Fixture.sdkConfig(`, `Issue.record(`) is a use of the
        # receiver. Ignore receivers that are themselves part of a qualified path.
        receiver_call = r"(?<!\w)(" + _DECL_TYPE_NAME + r")\s*\??\.\s*(" + _DECL_IDENTIFIER + r"|`\w+`)"
        for match, _ in _decl_calls(cleaned, receiver_call, lang):
            qualified = match.group(1) + "." + match.group(2).strip("`")
            if qualified in allowed:
                add(qualified, match.start(1), "ctor")
            else:
                add(match.group(1), match.start(1), "receiver")
    elif lang == "kotlin":
        alias_positions = set()
        for match in _DECL_KOTLIN_IMPORT.finditer(cleaned):
            if not match.group("alias"):
                kotlin_imports[match.group("leaf")] = "." + re.sub(r"\s+", "", match.group("path"))
            # A member, enum constant or wildcard still references its enclosing type.
            segments = _DECL_KOTLIN_IMPORT_SEGMENT.finditer(cleaned, *match.span("path"))
            for segment in reversed(list(segments)):
                name = segment.group().strip("`")
                if re.fullmatch(_DECL_KOTLIN_TYPE_NAME, segment.group()) and _decl_type_ok(name, lang):
                    add(name, segment.start(), "import")
                    break
            if match.group("alias"):
                alias_positions.add(match.start("alias"))
        type_name = "(" + _DECL_KOTLIN_TYPE_NAME + ")"
        for match in re.finditer(r"(?<![:?]):(?!:)\s*(?:@\w+[ \t]+)*\(?[ \t]*" + type_name, cleaned):
            add(match.group(1).strip("`"), match.start(1), "type")
        for match, _ in _decl_constructor_calls(cleaned, _DECL_KOTLIN_TYPE_NAME, lang):
            if not skip_call(match.start(1)):
                add(match.group(1).strip("`"), match.start(1), "ctor")
        for match in re.finditer(r"\b(?:is|as[?!]?)\s+" + type_name, cleaned):
            if match.start(1) not in alias_positions:
                add(match.group(1).strip("`"), match.start(1), "cast")
        for match in re.finditer(r"\btypealias\s+" + _DECL_KOTLIN_SEGMENT + r"\s*=\s*" + type_name, cleaned):
            add(match.group(1).strip("`"), match.start(1), "typealias")
        for match in re.finditer(r"(?<![\w`])" + type_name + r"::\w+", cleaned):
            add(match.group(1).strip("`"), match.start(1), "metatype")
        # A static call or an extension declaration on a type (`TopUpAmountValidator.validate(`,
        # `fun Fine.toUiModel(`) is a use of the receiver; a qualified path is not.
        receiver_call = r"(?<![\w`])" + type_name + r"\s*\??\.\s*(" + _DECL_KOTLIN_SEGMENT + ")"
        for match, _ in _decl_calls(cleaned, receiver_call, lang):
            owner, member = (part.strip("`") for part in match.groups())
            # A template can declare a nested constructor such as
            # {Screen}UiState.Failed. Only that exact variant matches the owner.
            if variants and any(owner.endswith(suffix) and len(owner) > len(suffix)
                                for suffix in variants.get(member, ())):
                add(member, match.start(2), "ctor")
            else:
                add(owner, match.start(1), "receiver")
    elif lang == "rust":
        for match in re.finditer(
            r"(?<!:):(?!:)[ \t]*(?:&[ \t]*(?:'\w+[ \t]*)?)?(?:mut[ \t]+)?(?:impl[ \t]+|dyn[ \t]+)?([A-Z]\w*)",
            cleaned
        ):
            add(match.group(1), match.start(1), "type")
        for match in re.finditer(
            r"->[ \t]*(?:impl[ \t]+|dyn[ \t]+)?(?:&[ \t]*(?:'\w+[ \t]*)?)?(?:mut[ \t]+)?([A-Z]\w*)", cleaned
        ):
            add(match.group(1), match.start(1), "return")
        enum_ranges = []
        for enum_match in re.finditer(r"\benum\s+[A-Z]\w*[^{;\n]*\{", cleaned):
            _, opened, ended = _decl_brace_body(cleaned, enum_match.end() - 1)
            if opened is not None:
                enum_ranges.append((opened, ended))
        for match in re.finditer(r"(?<![:.])\b([A-Z]\w*)\s*(?:<[^<>{};\n]*>)?\s*\(", cleaned):
            # A variant constructor inside an enum body, or a `Type::Variant(..)` call, names a
            # variant, not a type.
            if any(start <= match.start(1) < end for start, end in enum_ranges):
                continue
            if not skip_call(match.start(1)):
                add(match.group(1), match.start(1), "ctor")
        for match in re.finditer(r"\b([A-Z]\w*)\s*\{", cleaned):
            prefix = cleaned[max(0, match.start() - 64):match.start()]
            if re.search(r"\b(?:enum|struct|trait|union|impl|fn|mod)\s+$", prefix[-12:]):
                continue
            # A `Name { .. }` inside an enum body is a variant declaration, not a struct literal.
            if any(start <= match.start() < end for start, end in enum_ranges):
                continue
            # `Type::Variant { .. }` constructs an enum variant; the PascalCase qualifier is
            # the type and the name beside `{` is not. `module::Type { .. }` keeps its type
            # because a module path segment is lowercase by the stack's naming rules.
            qualifier = re.search(r"([A-Za-z_]\w*)\s*::\s*$", prefix)
            if qualifier and qualifier.group(1)[:1].isupper():
                continue
            add(match.group(1), match.start(1), "struct-lit")
        for match in re.finditer(r"\b([A-Z]\w*)\s*::", cleaned):
            add(match.group(1), match.start(1), "path")
        for match in re.finditer(r"\bimpl(?:<[^>]*>)?\s+(?:[\w:]+\s+for\s+)?([A-Z]\w*)", cleaned):
            add(match.group(1), match.start(1), "impl")
        for match in re.finditer(r"\bimpl(?:<[^>]*>)?\s+[\w:]+\s+for\s+([A-Z]\w*)", cleaned):
            add(match.group(1), match.start(1), "impl-for")
        for match in re.finditer(r"\b(?:dyn|impl)\s+([A-Z]\w*)", cleaned):
            add(match.group(1), match.start(1), "bound")
        alias_positions = set()
        for leaf, _ in _decl_rust_imports(cleaned):
            add(leaf.group(1), leaf.start(1), "import")
            if leaf.group(2):
                alias_positions.add(leaf.start(2))
        for match in re.finditer(r"\bas\s+([A-Z]\w*)", cleaned):
            if match.start(1) not in alias_positions:
                add(match.group(1), match.start(1), "cast")
        for match in re.finditer(r"\btype\s+\w+\s*=\s*([A-Z]\w*)", cleaned):
            add(match.group(1), match.start(1), "type")
    elif lang == "typescript":
        type_name = "(" + _DECL_TS_TYPE_NAME + ")"
        # An import alias binds the local name. Check the original at the import site.
        for position, (name, module, alias) in ts.import_at.items():
            if name:
                if name == "default" and not alias and Path(module).stem not in ts.modules:
                    continue  # No local provider or alias to validate for an external default.
                add(alias if name == "default" and alias else name, position, "import")
        for name, position in ts.local_exports:
            add(name, position, "export")
        for name, position in ts.constructors:
            add(name, position, "ctor")
        for name, position in ts.heritage:
            add(name, position, "heritage")
        for match in re.finditer(r"=\s*" + type_name + r"\s*(?:;|$)", cleaned):
            if match.start(1) not in ts.type_initializers:
                add(match.group(1), match.start(1), "alias")
        for match in re.finditer(r"(?<![\w$])<" + type_name + r"[\s/>]", cleaned):
            add(match.group(1), match.start(1), "jsx")
        for match in re.finditer(r"</" + type_name + r">", cleaned):
            add(match.group(1), match.start(1), "jsx")
        for name, position, context in ts.calls:
            if position in used_positions:
                continue
            if context == "call" and (position in method_names or skip_call(position)):
                continue
            add(name, position, context)
    elif lang in ("c", "cpp"):
        for match in re.finditer(r"\b(?:struct|class|enum(?:\s+class)?|union)\s+([A-Za-z_]\w*)", cleaned):
            if _decl_type_ok(match.group(1), lang, extra=("FILE",)):
                add(match.group(1), match.start(1), "tag")
        for match in re.finditer(r"\b([A-Z]\w*)\s+[*&]*\w+\s*[;=,)\[]", cleaned):
            add(match.group(1), match.start(1), "decl")
        for match in re.finditer(r"(?<!\.)\b([A-Z]\w*)\s*\(", cleaned):
            if not skip_call(match.start(1)):
                add(match.group(1), match.start(1), "call")
        if lang == "cpp":
            # A qualified type resolves through its leaf, never through the namespace.
            typ = r"(?:(?:const|volatile|typename)\s+)*(?:::\s*)?(?:\w+\s*::\s*)*([A-Z]\w*)\b"
            for match in re.finditer(r"\busing\s+\w+\s*=\s*" + typ, cleaned):
                add(match.group(1), match.start(1), "alias")
            for match in re.finditer(r"\b([A-Z]\w*)\b(?:\s+const\b)?(?:\s+|\s*[*&]+\s*)\w+\s*\(", cleaned):
                add(match.group(1), match.start(1), "return")
            for match in re.finditer(r"\)\s*(?:const\s*)?(?:noexcept\s*)?->\s*" + typ, cleaned):
                add(match.group(1), match.start(1), "return")
            for bases in re.finditer(r"\b(?:class|struct)\s+\w+(?:\s+\w+)*\s*:(?!:)([^{;]+)\{", cleaned):
                # Template arguments are handled by the balanced type-list scan above.
                for offset, part in _decl_top_parts(bases.group(1), ","):
                    base = re.match(r"\s*(?:(?:public|private|protected|virtual)\s+)*" + typ, part)
                    if base:
                        add(base.group(1), bases.start(1) + offset + base.start(1), "base")
    elif lang == "goose":
        for match in re.finditer(r"\btype\s+\w+\s*=\s*(?:const\s+)?(?:\w+::)*([A-Z]\w*)", cleaned):
            add(match.group(1), match.start(1), "alias")
        enum_ranges = []
        for enum_match in re.finditer(r"\benum\s+[A-Z]\w*[^{;\n]*\{", cleaned):
            _, opened, ended = _decl_brace_body(cleaned, enum_match.end() - 1)
            if opened is not None:
                enum_ranges.append((opened, ended))
        for match in re.finditer(r"(?<!:):(?!:)\s*(?:const\s+)?([A-Z]\w*)", cleaned):
            add(match.group(1), match.start(1), "type")
        for match in re.finditer(r"->[ \t]*([A-Za-z0-9_ \t,&\[\]:.\n]+?)(?=[{;=])", cleaned):
            for tok in re.finditer(r"\b([A-Z]\w*)\b", match.group(1)):
                add(tok.group(1), match.start(1) + tok.start(1), "return")
        for match in re.finditer(r"(?<!\.)\b([A-Z]\w*)\s*\{", cleaned):
            prefix = cleaned[max(0, match.start() - 32):match.start()]
            if re.search(r"\b(?:enum|struct|type|fn)\s+$", prefix[-12:]):
                continue
            if re.search(r"[A-Z]\w*\s*\.\s*$", prefix):
                continue
            if any(start <= match.start(1) < end for start, end in enum_ranges):
                continue
            add(match.group(1), match.start(1), "struct-lit")
        for match in re.finditer(r"(?<!\.)\b([A-Z]\w*)\s*\.\s*[A-Z]\w*", cleaned):
            add(match.group(1), match.start(1), "enum-qual")
    elif lang == "python":
        for match in re.finditer(r"\bclass\s+\w+\s*\(([^)]*)\)", cleaned):
            for token in re.finditer(r"\b([A-Z]\w*)", match.group(1)):
                add(token.group(1), match.start(1) + token.start(1), "base")
        for match, _ in _decl_constructor_calls(cleaned, _DECL_TYPE_NAME, lang):
            if not skip_call(match.start(1)):
                add(match.group(1), match.start(1), "ctor")
        for match in re.finditer(r"\b(?:isinstance|issubclass)\s*\([^,]+,\s*([A-Z]\w*)", cleaned):
            add(match.group(1), match.start(1), "isinstance")
        for name, position in imports:
            add(name, position, "import")
        # A static call on a type (`Validator.validate(`) is a use of the receiver; `add` drops a
        # name an `import` binds, because `import X` and `import a.b as X` bind a module.
        for match, _ in _decl_calls(cleaned, r"(?<!\w)(" + _DECL_TYPE_NAME + r")\s*\.\s*" + _DECL_IDENTIFIER, lang):
            add(match.group(1), match.start(1), "receiver")
    if source is not None:
        for position, name in source.base_sites.items():
            if position not in used_positions:
                add(name, position, "type")
    for name, position, context in annotations:
        if position not in used_positions:
            add(name, position, context)
    for name, position in generic_uses:
        if position not in used_positions:
            add(name, position, "generic")
    return found


def _decl_dependency_closure(target, edges):
    seen = set()
    todo = list(edges.get(target, ()))
    while todo:
        item = todo.pop()
        if item in seen:
            continue
        seen.add(item)
        todo.extend(edges.get(item, ()))
    return seen


def _decl_visible_targets(target, targets, edges, binds=None):
    """The targets whose code-structure templates one target's snippets resolve against.

    A target sees itself and its dependency closure. _cross_target is the arbiter: it has no
    dependency edges of its own, and a snippet in one of its rules resolves against the
    templates of the targets that rule binds (its [metadata].binds list), never every target.
    A bound target brings what it depends on, exactly as it would for its own snippets: a rule
    that binds swift-app may show a type swift-sdk declares, because the app can import it. The
    contract folder structures, the stack data and the allow list are global and are resolved
    separately.
    """
    known = set(targets)
    visible = {target} | _decl_dependency_closure(target, edges)
    if target == ARBITER:
        for bound in binds or ():
            if bound not in known:
                continue
            visible.add(bound)
            visible |= {
                item for item in _decl_dependency_closure(bound, edges) if item in known
            }
    return [target] + sorted(visible - {target})


def _decl_rule_binds(ctx):
    """(relative file -> the targets its rule binds) for every _cross_target design rule.

    Check 2/7 already read each rule's [metadata].binds; check 19 needs the same list to decide
    whose templates a _cross_target snippet may resolve against. A rule with no binds resolves
    against no target template.
    """
    binds = {}
    root = ctx.path(ARBITER + "/design-rules/")
    if not root.is_dir():
        return binds
    for path in sorted(root.rglob("*.toml")):
        data = ctx.toml.get(path)
        if not isinstance(data, dict):
            continue
        metadata = data.get("metadata")
        value = str_list(metadata.get("binds")) if isinstance(metadata, dict) else None
        if value:
            binds[ctx.rel(path)] = [target for target in value if target != ARBITER]
    return binds


def _decl_registry(ctx):
    """(targets, languages, edges) from the registry and the monorepo layout rule."""
    if ctx.registry is None:
        return ctx.targets, {}, {}
    targets = [t for t, row in ctx.registry.items() if row_field(row, "status") == "active"]
    languages = {}
    for target in targets:
        values = str_list(row_field(ctx.registry.get(target), "languages")) or []
        languages[target] = [value for value in values if value in DECLARATIONS_LANGS]
    edges = {}
    for path, data in ctx.tomls_under(ARBITER + "/design-rules/"):
        flow = data.get("dependency_flow") if isinstance(data, dict) else None
        table = flow.get("edges") if isinstance(flow, dict) else None
        if isinstance(table, dict):
            for target, value in table.items():
                if isinstance(value, list):
                    edges[target] = [item for item in value if isinstance(item, str)]
    return targets, languages, edges


def _decl_load_allow(ctx):
    """(allow, allow_sources, groups, errors) from stack/scripts/declarations_allow.toml.

    allow[target] is the name set; allow_sources[target][name] is ('allow', section.owner.source)
    so K1 can say which group accepted a name.
    """
    path = ctx.path(DECLARATIONS_ALLOW_FILE)
    errors = []
    groups = []
    data = ctx.toml.get(path)
    if data is None:
        if not path.is_file():
            return {}, {}, groups, [
                "%s: missing; every platform name a target may use must be listed "
                "in one of its groups" % DECLARATIONS_ALLOW_FILE]
        return {}, {}, groups, ["%s: does not parse as TOML" % DECLARATIONS_ALLOW_FILE]
    known_languages = set(DECLARATIONS_LANGS)
    known_targets = set(ctx.targets)
    raw = {}
    for section in ("language", "target"):
        owners = data.get(section)
        if owners is None:
            continue
        if not isinstance(owners, dict):
            errors.append("%s: [%s] must be a table of source groups" % (DECLARATIONS_ALLOW_FILE, section))
            continue
        for owner, sources in owners.items():
            if section == "language" and owner not in known_languages:
                errors.append("%s: unknown language %s" % (DECLARATIONS_ALLOW_FILE, owner))
                continue
            if section == "target" and owner not in known_targets:
                errors.append("%s: unknown target %s" % (DECLARATIONS_ALLOW_FILE, owner))
                continue
            if not isinstance(sources, dict):
                errors.append("%s: [%s.%s] must be a table of source groups"
                              % (DECLARATIONS_ALLOW_FILE, section, owner))
                continue
            names = {}
            for source, group in sources.items():
                if not isinstance(group, dict):
                    errors.append("%s: [%s.%s.%s] must be a table with reason and names"
                                  % (DECLARATIONS_ALLOW_FILE, section, owner, source))
                    continue
                reason = group.get("reason")
                values = group.get("names")
                if not isinstance(reason, str) or not reason.strip():
                    errors.append("%s: [%s.%s.%s] needs a one-line reason"
                                  % (DECLARATIONS_ALLOW_FILE, section, owner, source))
                if not isinstance(values, list) or not all(isinstance(v, str) for v in values):
                    errors.append("%s: [%s.%s.%s] names must be an array of strings"
                                  % (DECLARATIONS_ALLOW_FILE, section, owner, source))
                    continue
                for value in values:
                    if not re.match(r"^[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)?$", value):
                        errors.append("%s: [%s.%s.%s] %r is not a platform type name"
                                      % (DECLARATIONS_ALLOW_FILE, section, owner, source, value))
                label = "%s.%s.%s" % (section, owner, source)
                for value in values:
                    names.setdefault(value, label)
                groups.append((section, owner, source, len(values), reason.strip() if isinstance(reason, str) else ""))
            key = ("language", owner) if section == "language" else ("target", owner)
            bucket = raw.setdefault(key, {})
            for value, label in names.items():
                bucket.setdefault(value, label)
    allow = {}
    allow_sources = {}
    for target in ctx.targets:
        allowed = set(DECLARATIONS_ALWAYS_ALLOWED)
        labels = {name: "always" for name in DECLARATIONS_ALWAYS_ALLOWED}
        for lang in ctx_languages(ctx, target):
            allowed |= set(raw.get(("language", lang), ()))
            labels.update(raw.get(("language", lang), {}))
        allowed |= set(raw.get(("target", target), ()))
        labels.update(raw.get(("target", target), {}))
        allow[target] = allowed
        allow_sources[target] = {
            name: ("allow", labels.get(name, "always")) for name in allowed
        }
    return allow, allow_sources, groups, errors


def ctx_languages(ctx, target):
    _, languages, _ = _decl_registry(ctx)
    return languages.get(target, [])


def _decl_structured_members(ctx, relative):
    """Members a TOML file declares outside its code block: [properties] keys and
    [[methods.common]] name rows. A short template body plus a complete table is not a gap."""
    data = ctx.toml.get(ctx.path(relative))
    names = set()
    if not isinstance(data, dict):
        return names
    properties = data.get("properties")
    if isinstance(properties, dict):
        names.update((key, "property") for key in properties if not key.startswith(("_", "notes")))
    methods = _decl_dig(data, "methods.common")
    if isinstance(methods, list):
        for row in methods:
            name = row.get("name") if isinstance(row, dict) else None
            if isinstance(name, str) and re.match(r"^[A-Za-z_]\w*$", name):
                names.add((name, "method"))
    return names


def _decl_ts_base_groups(child):
    """Each heritage reference can select several alternative declarations."""
    source, = child.ts_sources
    for base in sorted(child.bases, reverse=True):
        yield [parent.declaration for parent, _ in _decl_ts_lookup(
            tuple(base.split(".")), source.bindings, source.pos, type_use=True, heritage=True)]


def _decl_alias_target(declaration, visible):
    seen = set()
    while declaration and declaration.kind == "typealias" and declaration not in seen and len(declaration.bases) == 1:
        seen.add(declaration)
        base, = declaration.bases
        parent = _decl_scoped_type(visible, base, declaration.namespace)
        if parent is None:
            break
        declaration = parent
    return declaration


def _decl_scoped_type(visible, name, namespace):
    while namespace:
        key = namespace + "." + name
        if key in visible:
            return visible[key]
        namespace = namespace.rpartition(".")[0]
    return visible.get(name)


def _decl_bases(child, visible):
    """All named requirements apply, including those reached through aliases."""
    if child.lang == "typescript":
        for group in _decl_ts_base_groups(child):
            yield from group
    else:
        for base in sorted(child.bases, reverse=True):
            parent = _decl_scoped_type(visible, base, child.qualified_name.rpartition(".")[0])
            if parent is not None:
                yield parent


def _decl_ts_superclasses(source):
    """Only the value in a class's extends clause supplies inherited members."""
    if not source.superclass:
        return []
    return {parent for parent, _ in _decl_ts_lookup(
        tuple(source.superclass.split(".")), source.bindings, source.pos, constructor=True)}


def _decl_ancestors(declaration, visible):
    """Visit each defining declaration once, including shared ancestors in a diamond."""
    seen = {declaration}
    work = list(_decl_bases(declaration, visible))
    while work:
        parent = work.pop()
        if parent in seen:
            continue
        seen.add(parent)
        yield parent
        work.extend(_decl_bases(parent, visible))


_DECL_TS_VALUES = {"const", "let", "var", "parameter", "function", "class", "enum", "namespace"}
_DECL_TS_TYPES = {"interface", "class", "type", "enum"}


def _decl_ts_sources(parts, bindings, pos, *, type_use, heritage, runtime):
    """Resolve the lexical root first, then descend within its defining module."""
    root, rest = parts[0], parts[1:]
    local = bindings.local(root, pos, type_use=type_use)
    if local:
        return [(local.value(), rest)]
    visible = bindings.visible
    owner = bindings.owner(root, pos, type_use=type_use)
    if owner == root and root in bindings.aliases:
        name, module, typed = bindings.aliases[root]
        if runtime and typed:
            return []
        if name is None:  # The first member of a star import names the export.
            if not rest:
                return []
            name, rest = rest[0], rest[1:]
        sources = bindings.imported(name, module, runtime=runtime)
    else:
        sources = (bindings.namespace_members(owner, bindings, pos, runtime) if owner != root
                   else bindings.definitions.get(owner, ()))
        if not sources and owner in visible:
            candidates = visible[owner].ts_sources
            scripts = [s for s in candidates if not s.bindings.module]
            # Rule snippets can name a template interface without showing its import.
            sources = scripts or (candidates if heritage else ())
    candidates = []
    kinds = _DECL_TS_TYPES if type_use else _DECL_TS_VALUES
    while rest and "." not in rest[0]:
        namespaces = [s for s in sources if s.kind == "namespace"]
        if not namespaces:
            break
        # Namespace and class declarations can merge in one module. Other
        # modules' object and static paths still need their own member lookup.
        values = [s for s in sources if s.kind in kinds and s.kind != "namespace"]
        children = []
        owners = set()
        for source in namespaces:
            origin = source.bindings
            if source.module_path is not None:
                members = origin.imported(rest[0], source.module_path, runtime=runtime)
            else:
                name = source.declaration.name + "." + rest[0]
                members = origin.namespace_members(name, bindings, pos, runtime)
            # Test each provider before merging children. A type-only member
            # cannot supply a value, but a merged class may own that static.
            if members and (type_use or any(s.kind in _DECL_TS_VALUES for s in members)):
                children.extend(members)
                owners.add(origin)
            elif runtime and not any(s.bindings is origin for s in values):
                return []
        if not children:
            break  # A merged class may own a static member of this spelling.
        if runtime:
            candidates.extend((s.value(), rest) for s in values if s.bindings not in owners)
        sources, rest = children, rest[1:]
    leaves = [(s.value(), rest) for s in sources if s.kind in kinds and not (rest and s.kind == "namespace")]
    return candidates + leaves if leaves else []


def _decl_ts_lookup(parts, bindings, pos, *, type_use=False, heritage=False, query=False, constructor=False):
    """Resolve each candidate and any aliases in their own lexical environments."""
    pending = [(parts, bindings, pos, (), {}, frozenset())]
    resolved = []
    while pending:
        parts, bindings, pos, suffixes, seen, own_at = pending.pop()
        sources = _decl_ts_sources(parts, bindings, pos, type_use=type_use,
                                   heritage=heritage or constructor or bool(suffixes),
                                   runtime=not (type_use or query))
        if not sources:
            return []
        # A namespace merged with a class is not a second constructor.
        classes = set()
        if constructor or suffixes:
            classes = {s.bindings for s, rest in sources if s.kind == "class" and not rest}
        candidates = [(source, rest, suffixes, seen, own_at) for source, rest in sources
                      if not (source.kind == "namespace" and source.bindings in classes)]
        while candidates:
            source, rest, suffixes, seen, own_at = candidates.pop()
            if source.kind == "class" and not rest and suffixes:
                _, rest, seen, own_at = suffixes[-1]
                suffixes = suffixes[:-1]
            need_class = constructor or bool(suffixes)
            if not rest and (not need_class or source.kind == "class"):
                resolved.append((source, source.evidence))
                continue
            if not need_class and source.kind == "enum" and len(rest) == 1 and rest[0] in source.declaration.cases:
                resolved.append((source, False))
                continue
            if type_use:
                return []
            if source.kind == "class":
                # Object rest copies own fields, never methods or inherited statics.
                if len(rest) in own_at and rest[0] not in source.static_fields:
                    return []
                if not need_class and rest in (("prototype",), ("length",), ("name",)):
                    resolved.append((source, False))
                    continue
                if rest[:1] not in source.members:
                    # Resolve the superclass on its own path. Re-entering an
                    # unfinished base is a cycle, reusing a resolved alias isn't.
                    if (not source.superclass or seen.get(source, len(rest) + 1) <= len(rest)
                            or any(active is source for active, *_ in suffixes)):
                        return []
                    frame = (source, rest, {**seen, source: len(rest)}, own_at)
                    pending.append((tuple(source.superclass.split(".")), source.bindings, source.pos,
                                    suffixes + (frame,), {}, frozenset()))
                    continue
            prefix, ref = source.member_reference(rest)
            tail = rest[len(prefix):]
            # Count from the end so a qualified alias can prepend segments
            # without moving the copied key. Its descendants are ordinary reads.
            if own_at and prefix:
                own_at = frozenset(n for n in own_at if n <= len(tail))
            if isinstance(ref, tuple) and ref[0] == "rest":
                _, ref, excluded = ref
                if not tail or tail[:1] in excluded:
                    return []
                own_at |= {len(tail)}
            if not tail and not need_class:
                resolved.append((source, ref))
            elif isinstance(ref, tuple) and ref[0] == "class":
                candidates.append((ref[1], tail, suffixes, seen, own_at))
            elif isinstance(ref, tuple) and ref[0] == "value":
                key = (source, prefix)
                if seen.get(key, len(tail) + 1) <= len(tail):
                    return []
                pending.append((ref[1] + tail, source.bindings, source.pos,
                                suffixes, {**seen, key: len(tail)}, own_at))
            else:
                return []
    return resolved


def _decl_ts_inherits_call(declaration):
    """Any distinct base may supply a signature, but every candidate for it must agree."""
    pending, seen, waiting, proven = [declaration], set(), {}, []
    while pending:
        current = pending.pop()
        if current in seen:
            continue
        seen.add(current)
        if "callable" in current.ts_kinds:
            proven.append(current)
            continue
        if current.kind in ("interface", "type"):
            for group in _decl_ts_base_groups(current):
                remaining = set(group)
                for parent in remaining:
                    waiting.setdefault(parent, []).append((current, remaining))
                    pending.append(parent)
    # Each candidate discharges one dependency. Cycles alone prove nothing.
    while proven:
        parent = proven.pop()
        if parent is declaration:
            return True
        for child, remaining in waiting.pop(parent, ()):
            remaining.remove(parent)
            if not remaining:
                proven.append(child)
    return False


def _decl_ts_callable(evidence, bindings, pos):
    """Each candidate must independently lead to a callable, with cycles confined to its path."""
    pending = [(evidence, bindings, pos, frozenset())]
    while pending:
        evidence, bindings, pos, seen = pending.pop()
        if not isinstance(evidence, tuple):
            if not evidence:
                return False
            continue
        kind, target = evidence[:2]
        if kind in ("class", "rest"):
            return False
        key = (bindings, pos, target, kind)
        if key in seen:
            return False
        parts = target if kind == "value" else tuple(target.split("."))
        visible = bindings.visible
        resolved = _decl_ts_lookup(parts, bindings, pos, type_use=kind != "value")
        if not resolved:
            if kind == "assertion" and target not in visible:
                continue
            # Only genuinely external references can borrow an annotation.
            if (kind != "value" or parts[0] in _DECL_TS_NON_CALLABLE_GLOBALS
                    or parts[0] in visible or parts[0] in bindings.aliases
                    or bindings.local(parts[0], pos) or bindings.owner(parts[0], pos) in bindings.definitions):
                return False
            pending.append((evidence[2], bindings, pos, seen | {key}))
            continue
        for source, ref in resolved:
            if source.kind == "interface" and not ref:
                ref = _decl_ts_inherits_call(source.declaration)
            pending.append((ref, source.bindings, source.pos, seen | {key}))
    return True


def _decl_ts_referenced_methods(declaration):
    for name, evidence, bindings, pos in declaration.ts_field_refs:
        if _decl_ts_callable(evidence, bindings, pos):
            yield name


def _decl_ts_instance_members(declaration):
    """A class has one superclass. Intersect the possible chains, shadowing
    inherited members at the nearest declaration on each chain."""
    pending = [(declaration, {}, frozenset())]
    common = None
    while pending:
        current, inherited, seen = pending.pop()
        members = inherited.copy()
        methods = current.funcs | set(_decl_ts_referenced_methods(current))
        for name in current.fields | methods:
            members.setdefault(name, name in methods)
        parents = [base.declaration for base in _decl_ts_superclasses(current.ts_sources[0])
                   if base.declaration not in seen]
        if parents:
            pending.extend((base, members, seen | {current}) for base in parents)
            continue
        # A callable also satisfies a property requirement.
        implemented = {(name, "property") for name in members}
        implemented.update((name, "method") for name, callable_ in members.items() if callable_)
        common = implemented if common is None else common & implemented
    return common


def _decl_resolve_python(snippets, edges, rule_binds, allow_sources):
    """Index template classes before resolving imports, regardless of file order."""
    trees = {}
    classes = {target: set() for target in snippets}
    for target, samples in snippets.items():
        for snippet in samples:
            if snippet.lang != "python":
                continue
            tree = _DeclPythonUses.syntax_tree(snippet.text)
            if tree is None:
                continue
            trees[snippet] = tree
            if "/code-structures/" in snippet.file:
                classes[target].update(node.name for node in tree.body if isinstance(node, ast.ClassDef))
    for snippet, tree in trees.items():
        target = snippet.target
        visible = _decl_visible_targets(target, snippets, edges, rule_binds.get(snippet.file))
        names = set().union(*(classes.get(dep, ()) for dep in visible))
        snippet.python = _DeclPythonUses.from_tree(tree, snippet.text, allow_sources.get(target, {}), names)


def _decl_scan(ctx):
    """The whole check-19 scan: snippets, declarations, K1/K2/K3 findings and counts."""
    targets, languages, edges = _decl_registry(ctx)
    allow, allow_sources, allow_groups, allow_errors = _decl_load_allow(ctx)
    findings = []
    for error in allow_errors:
        findings.append({
            "target": "", "kind": "allow-list", "file": DECLARATIONS_ALLOW_FILE,
            "line": 0, "name": "allow-list", "context": error,
        })
    stats = {
        "snippets": 0, "scanned": 0, "prose": 0, "manifests": 0, "wrong": 0,
        "excerpt": 0, "placeholders": 0, "noncode_fences": 0, "languages": {},
        "per_target": {}, "kinds": {"K1": 0, "K2": 0, "K3": 0},
        "k2_checked": 0, "k2_skipped": 0, "k3_ctor_checked": 0, "k3_ctor_skipped": 0,
        "k3_member_checked": 0, "k3_member_skipped": 0, "scan_errors": 0,
        "accepted": {}, "accepted_kinds": {},
    }
    snippets = {target: [] for target in targets}
    for target in targets:
        target_langs = languages.get(target, [])
        for subfolder in ("code-structures", "design-rules"):
            root = ctx.path(target + "/" + subfolder)
            if not root.is_dir():
                continue
            for path in sorted(root.rglob("*.toml")):
                if path.suffix != ".toml":
                    continue
                rel = ctx.rel(path)
                try:
                    found = _decl_snippets(path, rel, target, target_langs or ["rust"])
                except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as exc:
                    # A file the scan cannot read or decode hides every finding in it, so it is a
                    # check failure with its path, never a silent skip. The kind is not K1/K2/K3
                    # and it fails like every other finding.
                    stats["scan_errors"] += 1
                    findings.append({
                        "target": target,
                        "kind": "scan-error",
                        "file": rel,
                        "line": 0,
                        "name": "scan-error",
                        "context": "%s: cannot read or decode: %s" % (rel, exc),
                    })
                    continue
                for snippet in found:
                    stats["snippets"] += 1
                    if snippet.wrong:
                        stats["wrong"] += 1
                        continue
                    stats["placeholders"] += snippet.placeholders
                    if snippet.excerpt:
                        stats["excerpt"] += 1
                    if snippet.lang is None:
                        if snippet.context.startswith("manifest:"):
                            stats["manifests"] += 1
                        elif snippet.context.startswith("fence:"):
                            stats["noncode_fences"] += 1
                        else:
                            stats["prose"] += 1
                        continue
                    if snippet.context.startswith("manifest:"):
                        stats["manifests"] += 1
                        continue
                    stats["scanned"] += 1
                    stats["languages"][snippet.lang] = stats["languages"].get(snippet.lang, 0) + 1
                    snippets[target].append(snippet)
    rule_binds = _decl_rule_binds(ctx)
    _decl_resolve_python(snippets, edges, rule_binds, allow_sources)
    # The Kotlin core contract projects one operation per exported Rust method.
    # Use the producer's return inventory even for commands returning no value.
    exports = ctx.toml.get(ctx.path(DECLARATIONS_UNIFFI_PRODUCER + "/design-rules/presentation/exports.toml"))
    returns = row_field(exports, "returns")
    core_operations = set()
    if isinstance(returns, dict):
        for method in returns:
            name = _decl_pascal(method)
            core_operations.add(name[:1].lower() + name[1:])
    # Only templates contribute declarations visible outside their snippet.
    declarations = {
        target: {lang: {} for lang in DECLARATIONS_LANGS} for target in targets
    }
    rust_use_aliases = {target: {} for target in targets}
    kotlin_extensions = {target: set() for target in targets}
    kotlin_variants = {target: {} for target in targets}
    type_scopes = {}
    private_extensions = {}
    local_extensions = {}
    # Kotlin functions are callables, not types: a `fun Name(` declaration resolves a call
    # `Name(..)` but never a type annotation `: Name`, and it carries no constructor labels.
    callables = {
        target: {lang: {} for lang in DECLARATIONS_LANGS} for target in targets
    }
    for target in targets:
        for snippet in snippets[target]:
            template = "/code-structures/" in snippet.file
            if not template and snippet.lang not in ("swift", "kotlin"):
                continue
            for declaration in snippet.declarations():
                # Record lexical ranges before merging declarations from other snippets.
                if (snippet.lang in ("swift", "kotlin") and declaration.kind != "fun"
                        and declaration.start is not None and declaration.end is not None):
                    type_scopes.setdefault(snippet, []).append(
                        (declaration.start, declaration.end, declaration.qualified_name)
                    )
                if declaration.receiver:
                    key = (declaration.receiver, declaration.name)
                    if declaration.start is not None or not template:
                        span = (declaration.start, declaration.end)
                        if declaration.start is None:
                            span = (0, len(snippet.text))
                        local_extensions.setdefault((snippet, key), []).append(span)
                        continue
                    if declaration.exported:
                        kotlin_extensions[target].add(key)
                    else:
                        private_extensions.setdefault(snippet.file, set()).add(key)
                    if not declaration.name[0].isupper():
                        continue
                # Anonymous classes have no binding to merge or export.
                if not template or declaration.name == _DECL_TS_ANONYMOUS:
                    continue
                if snippet.lang == "typescript" and declaration.ts_sources[0].local:
                    continue
                if snippet.lang == "kotlin" and snippet.placeholders and declaration.kind == "class":
                    for owner in declaration.enclosing & declaration.bases:
                        if re.fullmatch(r"Placeholder[A-Z]\w*", owner):
                            kotlin_variants[target].setdefault(declaration.name, set()).add(
                                owner.removeprefix("Placeholder")
                            )
                if snippet.lang == "kotlin" and not declaration.namespace:
                    if declaration.kind == "class":
                        declaration.members.update(name for name, kind in _decl_structured_members(ctx, snippet.file)
                                                   if kind == "method")
                    elif (declaration.kind == "interface" and declaration.start is not None
                          and DECLARATIONS_UNIFFI_PRODUCER in edges.get(target, ())
                          and "one per rust-sdk export" in snippet.text[declaration.start:declaration.end]):
                        declaration.members.update(core_operations)
                table = callables if declaration.kind == "fun" else declarations
                bucket = table[target][snippet.lang]
                if snippet.lang == "rust" and declaration.kind == "typealias":
                    bucket = rust_use_aliases[target]
                current = bucket.get(declaration.qualified_name)
                if snippet.lang == "typescript":
                    # The target index locates definitions. Each definition retains
                    # its own shape and imports, including through export aliases.
                    if current is None:
                        current = _DeclType(declaration.name, declaration.kind, snippet.lang, target)
                        current.exported = declaration.exported
                        current.file, current.line = snippet.file, snippet.line
                        bucket[current.name] = current
                    current.exported |= declaration.exported
                    current.ts_kinds |= declaration.ts_kinds
                    current.ts_sources.extend(declaration.ts_sources)
                    continue
                if current is None:
                    declaration.target = target
                    declaration.file = snippet.file
                    declaration.line = declaration.line or snippet.line
                    declaration.excerpt = snippet.excerpt
                    bucket[declaration.qualified_name] = declaration
                    current = declaration
                else:
                    if current.kind == "extension" and declaration.kind != "extension":
                        current.kind = declaration.kind
                        current.exported = declaration.exported
                        current.file, current.line = snippet.file, declaration.line
                    elif declaration.kind != "extension":
                        current.exported |= declaration.exported
                    if declaration.kind == "fun":
                        continue
                    current.bases |= declaration.bases
                    current.enclosing |= declaration.enclosing
                    current.members |= declaration.members
                    current.fields |= declaration.fields
                    current.funcs |= declaration.funcs
                    current.cases |= declaration.cases
                    current.statics |= declaration.statics
                    current.static_funcs |= declaration.static_funcs
                    current.required |= declaration.required
                    current.defaults |= declaration.defaults
                    if declaration.inits:
                        current.inits.extend(declaration.inits)
                    if declaration.body and len(declaration.body) > len(current.body):
                        current.body = declaration.body
                        current.start, current.end = declaration.start, declaration.end
                if not snippet.excerpt:
                    current.complete = True
                    current.excerpt = False
                if snippet.key != "body":
                    current.concrete = True
    # Unqualified enum variants are constructible names. TypeScript cases
    # stay on their own enum and are checked after selecting its module.
    for target in targets:
        for lang, bucket in declarations[target].items():
            for declaration in list(bucket.values()):
                for name in declaration.cases:
                    if name not in bucket:
                        variant = _DeclType(name, "variant", lang, target)
                        variant.exported = declaration.exported
                        variant.complete = True
                        variant.file = declaration.file
                        variant.line = declaration.line
                        bucket[name] = variant
    # _cross_target's contract folder structures declare the contract vocabulary for every language.
    contract_sources = {}
    contract_root = ctx.path(ARBITER + "/folder-structures/contracts")
    if contract_root.is_dir():
        for path in sorted(contract_root.rglob("*.toml")):
            rel = ctx.rel(path)
            text = path.read_text(encoding="utf-8", errors="replace")
            for name in re.findall(r"\b([A-Z][A-Za-z0-9]{2,})\b", text):
                contract_sources.setdefault(name, rel)
    contract_names = set(contract_sources)
    data_sources = _decl_data_sources(ctx, targets, languages)
    # The worked inventory also gives local types for individual Rust examples.
    # Parse actual declarations, scope them to their owner and check the code's
    # own references just like a template. Never read these from the app root.
    inventory = DECLARATIONS_STACK_DATA_ROOT + "/product/contracts/contract-inventory.toml"
    if example_file(ctx.path(inventory), ctx.path(DECLARATIONS_STACK_DATA_ROOT)):
        try:
            samples = _decl_snippets(ctx.path(inventory), inventory, "", ["rust"])
        except tomllib.TOMLDecodeError as exc:
            stats["scan_errors"] += 1
            findings.append({"target": "", "kind": "scan-error", "file": inventory,
                             "line": 0, "name": "scan-error", "context": str(exc)})
            samples = []
        for sample in samples:
            if sample.table != "examples.rust" or sample.wrong or sample.lang != "rust":
                continue
            target = sample.key
            if "rust" not in languages.get(target, ()):
                continue
            sample.target = target
            snippets[target].append(sample)
            stats["snippets"] += 1
            stats["scanned"] += 1
            stats["languages"]["rust"] = stats["languages"].get("rust", 0) + 1
            local = data_sources.setdefault(target, {}).setdefault("rust", {})
            for decl in _decl_parse(sample.text, "rust"):
                if decl.kind != "typealias":  # A use alias does not declare its imported type.
                    local[decl.name] = ("data", "%s:%d (%s)" % (inventory, sample.line, target))
    binding_sources = _decl_uniffi_binding_sources(targets, languages, edges, declarations)
    wire_sources = _decl_staff_binding_sources(targets, languages, edges, declarations)
    # A use alias binds a Rust name. Generated host bindings come from the item itself,
    # whose definition and provenance also take precedence over a same-name import.
    for target, aliases in rust_use_aliases.items():
        for name, alias in aliases.items():
            declaration = declarations[target]["rust"].setdefault(name, alias)
            declaration.exported = declaration.exported or alias.exported
    visible_cache = {}

    def visible_declarations(current, binds, with_callables=False):
        """The templates one snippet may resolve against, cached per target and binds list.

        With `with_callables`, the value is a K1 source tuple; otherwise it is the declaration
        object K2 and K3 compare against.
        """
        key = (current, tuple(binds or ()), with_callables)
        if key in visible_cache:
            return visible_cache[key]
        sources, callable_sources = {}, {}
        for dependency in _decl_visible_targets(current, targets, edges, binds):
            for lang in DECLARATIONS_LANGS:
                for name, declaration in declarations.get(dependency, {}).get(lang, {}).items():
                    if dependency != current and not declaration.exported:
                        continue
                    if declaration.kind == "extension":
                        continue  # An extension cannot declare the type it extends.
                    value = (("template", "%s:%d (%s)"
                              % (declaration.file, declaration.line, dependency))
                             if with_callables else declaration)
                    table = sources.setdefault(lang, {})
                    if lang == "typescript" and not with_callables:
                        # Preserve every origin until a use selects its module.
                        if name not in table:
                            table[name] = _DeclType(name, declaration.kind, lang, dependency)
                        table[name].ts_kinds.update(declaration.ts_kinds)
                        table[name].ts_sources.extend(declaration.ts_sources)
                    else:
                        table.setdefault(name, value)
                        if name != declaration.name and declaration.name not in declarations[dependency][lang]:
                            table.setdefault(declaration.name, value)
                if with_callables:
                    for name, declaration in callables.get(dependency, {}).get(lang, {}).items():
                        if dependency != current and not declaration.exported:
                            continue
                        callable_sources.setdefault(lang, {}).setdefault(
                            name, ("template", "%s:%d (%s)"
                                   % (declaration.file, declaration.line, dependency))
                        )
        result = (sources, callable_sources)
        visible_cache[key] = result
        return result

    # Match files independently of the requested export. A template that
    # explicitly describes a collection of other generated filenames is not
    # itself a module of that name.
    ts_templates = {}
    for target, samples in snippets.items():
        ts_templates[target] = []
        for snippet in samples:
            if snippet.lang != "typescript":
                continue
            snippet.declarations()
            if "/code-structures/" not in snippet.file:
                continue
            snippet.ts.publish_platform_default(allow_sources.get(target, {}))
            stem = Path(snippet.file).stem
            pattern = _decl_dig(ctx.toml.get(ctx.path(snippet.file), {}), "metadata.file_pattern")
            if isinstance(pattern, str) and "," in pattern and not any(
                    Path(part.strip()).stem == stem for part in pattern.split(",")):
                stem = None
            ts_templates[target].append((stem, snippet.ts))

    module_cache = {}
    for target, samples in snippets.items():
        for snippet in samples:
            if snippet.ts is None:
                continue
            binds = rule_binds.get(snippet.file) if target == ARBITER else None
            key = (target, tuple(binds or ()))
            if key not in module_cache:
                modules = {None: []}
                for dep in _decl_visible_targets(target, targets, edges, binds):
                    for stem, provider in ts_templates.get(dep, ()):
                        modules[None].append(provider)
                        if stem is not None:
                            modules.setdefault(stem, []).append(provider)
                module_cache[key] = modules
            snippet.ts.modules = module_cache[key]
            snippet.ts.visible = visible_declarations(target, binds)[0].get("typescript", {})

    # K1: every type position in every target's templates and rules.
    k1_names = {}
    for target in targets:
        target_data = data_sources.get(target, {})
        target_bindings = binding_sources.get(target, {})
        target_wire = wire_sources.get(target, {})
        target_allow = allow_sources.get(target, {})
        for snippet in snippets[target]:
            binds = rule_binds.get(snippet.file) if target == ARBITER else None
            visible_sources, visible_callables = visible_declarations(target, binds, True)
            lang = snippet.lang
            visible = visible_sources.get(lang, {})
            types = visible_declarations(target, binds)[0].get(lang, {})
            for name, line, context, *site in _decl_type_uses(
                snippet.text, lang, types, allowed=target_allow, variants=kotlin_variants[target],
                ts=snippet.ts, python=snippet.python, source=snippet,
                scopes=sorted(type_scopes.get(snippet, ()), reverse=True)
            ):
                source = visible.get(name)
                block_fallback = False
                if lang == "python" and site:
                    block_fallback = True
                    source = None
                if lang == "typescript":
                    pos, spelling = site
                    ts = snippet.ts
                    if context == "import":
                        original, module, _ = ts.import_at[ts.tokens.pos[pos]]
                        providers = ts.imported(original, module)
                        if providers:
                            source = providers[0].bindings.location
                        elif Path(module).stem in ts.modules:
                            block_fallback = True
                            source = None
                    elif context == "export":
                        block_fallback = True
                        source = ts.location if name in ts.definitions or ts.local(spelling, pos, type_use=True) else None
                        # A default expression may read a platform global. A named
                        # export specifier always requires a local binding.
                        if source is None and ts.tokens.pos[pos] not in ts.export_positions:
                            source = target_allow.get(name)
                    elif context == "typeof" or "." in name:
                        superclass = context == "heritage" and ts.tokens.pos[pos] in ts.superclass_positions
                        owners = _decl_ts_lookup(tuple(spelling.split(".")), ts, pos,
                                                 type_use=not superclass and context not in ("ctor", "typeof"),
                                                 heritage=context == "heritage", query=superclass or context == "typeof")
                        source = owners[0][0].bindings.location if owners else None
                    elif spelling in ts.definitions or ts.local(spelling, pos, type_use=True):
                        source = ts.location
                if source is None and not block_fallback:
                    # A capitalised function resolves a call and an import,
                    # never a type annotation.
                    if context in ("ctor", "import"):
                        source = visible_callables.get(lang, {}).get(name)
                    if source is None:
                        source = target_bindings.get(lang, {}).get(name) or target_wire.get(lang, {}).get(name)
                    if source is None and name in contract_sources:
                        source = ("contract", contract_sources[name])
                    if source is None:
                        source = target_data.get(lang, {}).get(name) or target_allow.get(name)
                if source is not None:
                    key = (target, name, lang, source[0], source[1])
                    stats["accepted"][key] = stats["accepted"].get(key, 0) + 1
                    stats["accepted_kinds"][source[0]] = stats["accepted_kinds"].get(source[0], 0) + 1
                    continue
                if name in DECLARATIONS_PRIMITIVES.get(lang, ()):
                    continue
                findings.append({
                    "target": target, "kind": "K1", "file": snippet.file,
                    "line": line, "name": name, "context": context,
                })
                k1_names[name] = k1_names.get(name, 0) + 1
    # K2: a class/struct/actor that conforms to a protocol must implement its requirements.
    for target in targets:
        checked_pairs = set()
        for snippet in snippets[target]:
            visible = visible_declarations(
                target, rule_binds.get(snippet.file) if target == ARBITER else None
            )[0]
            if snippet.excerpt:
                continue
            for declaration in snippet.declarations():
                if declaration.kind not in ("class", "struct", "actor", "object", "extension"):
                    continue
                if not declaration.bases or declaration.abstract:
                    continue
                name = declaration.qualified_name
                conformer = declarations[target][snippet.lang].get(name)
                if conformer is None or snippet.lang == "typescript":
                    # Rule-only conformers and module-local classes own their own bodies.
                    conformer = declaration
                types = visible.get(snippet.lang, {})
                implemented = _decl_structured_members(ctx, snippet.file)
                if snippet.lang == "typescript":
                    implemented.update(_decl_ts_instance_members(conformer))
                else:
                    # More specific declarations replace ancestor defaults, even
                    # when another inheritance path reaches the same ancestor.
                    ancestors = list(_decl_ancestors(conformer, types))
                    overridden = {}
                    for child in ancestors:
                        if child.required:
                            for base in _decl_ancestors(child, types):
                                overridden.setdefault(base.qualified_name, set()).update(child.required)
                    for parent in [conformer, *ancestors]:
                        if parent.kind in ("protocol", "interface"):
                            implemented.update(parent.defaults - overridden.get(parent.qualified_name, set()))
                        else:
                            implemented.update({(name, "method") for name in parent.funcs}
                                               - overridden.get(parent.qualified_name, set()))
                            implemented.update((name, "property") for name in parent.fields)
                            implemented.update((name, "static property") for name in parent.statics)
                            implemented.update((name, "static method") for name in parent.static_funcs)
                for protocol in _decl_ancestors(declaration, types):
                    if protocol.kind not in ("protocol", "interface"):
                        continue
                    pair = ((snippet.lang, conformer, protocol) if snippet.lang == "typescript"
                            else (snippet.lang, name, protocol.qualified_name))
                    if pair in checked_pairs:
                        continue
                    checked_pairs.add(pair)
                    if not protocol.complete or protocol.excerpt or not protocol.required:
                        stats["k2_skipped"] += 1
                        continue
                    required = protocol.required
                    if snippet.lang == "typescript" and protocol.ts_field_refs:
                        methods = set(_decl_ts_referenced_methods(protocol))
                        required = {(name, "method" if name in methods else kind) for name, kind in required}
                    missing = sorted(required - implemented)
                    line = declaration.line or snippet.line
                    if not conformer.members and not conformer.static_funcs and missing:
                        # Only an excerpt may show a partial body. A complete declaration with no
                        # parsed member does not implement a required member: report it once,
                        # under the conformer's name, instead of passing silently.
                        if conformer.excerpt:
                            stats["k2_skipped"] += 1
                            continue
                        stats["k2_checked"] += 1
                        findings.append({
                            "target": target, "kind": "K2", "file": snippet.file,
                            "line": line, "name": name,
                            "context": "%s conforms to %s"
                                       % (name, protocol.qualified_name),
                            "message": "K2 %s conforms to %s but declares none of its "
                                       "required members"
                                       % (name, protocol.qualified_name),
                        })
                        continue
                    stats["k2_checked"] += 1
                    for member, kind in missing:
                        findings.append({
                            "target": target, "kind": "K2", "file": snippet.file,
                            "line": line, "name": member,
                            "context": "%s conforms to %s" % (name, protocol.qualified_name),
                            "member_kind": kind,
                        })
    # K3: constructor labels and member access against the declaring template.
    for target in targets:
        for snippet in snippets[target]:
            visible = visible_declarations(
                target, rule_binds.get(snippet.file) if target == ARBITER else None
            )[0]
            lang = snippet.lang
            if lang not in ("swift", "kotlin"):
                continue
            cleaned = _decl_clean(snippet.text, lang)
            name_pattern = _DECL_KOTLIN_TYPE_NAME if lang == "kotlin" else r"[A-Z]\w*"
            types = visible.get(lang, {})
            scopes = sorted(type_scopes.get(snippet, ()), reverse=True)

            def scoped_type(name, position):
                namespace = next((owner for start, end, owner in scopes if start < position < end), "")
                root, dot, suffix = name.partition(".")
                owner = _decl_alias_target(_decl_scoped_type(types, root, namespace), types)
                if not dot:
                    return owner
                # A parameterized owner has no concrete declaration, but its
                # nested types remain indexed under the full template path.
                if owner is None:
                    return _decl_scoped_type(types, name, namespace)
                return types.get(owner.qualified_name + dot + suffix)

            qualified = name_pattern + r"(?:\." + name_pattern + ")*"
            for call, open_paren in _decl_constructor_calls(cleaned, qualified, lang):
                position = call.start(1)
                prefix = cleaned[max(0, position - 16):position]
                if re.search(r"(?:\bfunc|\bfun|\bclass|\bstruct|\benum|\bprotocol|\binterface|\bobject|\btype)\s+$", prefix):
                    continue
                if prefix.rstrip().endswith("@"):
                    continue
                declaration = scoped_type(call.group(1).strip("`"), position)
                if declaration is None or not declaration.concrete or declaration.kind == "variant":
                    stats["k3_ctor_skipped"] += 1
                    continue
                if not declaration.inits or (lang != "swift" and not any(labels for labels, _ in declaration.inits)):
                    stats["k3_ctor_skipped"] += 1
                    continue
                args, _ = _decl_balanced(cleaned, open_paren)
                words = []
                for part in _decl_split_top(args, expressions=True):
                    part = part.strip()
                    if not part:
                        continue
                    if lang == "kotlin":
                        label = re.match(r"(" + _DECL_KOTLIN_SEGMENT + r")\s*=(?!=)", part)
                    else:
                        label = re.match(r"([A-Za-z_]\w*)\s*:(?!:)", part)
                    if label:
                        words.append(label.group(1).strip("`"))
                if not words:
                    stats["k3_ctor_checked"] += 1
                    continue
                known = set()
                for labels, _ in declaration.inits:
                    known |= set(labels)
                unknown = [word for word in words if word not in known]
                if unknown:
                    for word in unknown:
                        findings.append({
                            "target": target, "kind": "K3", "file": snippet.file,
                            "line": snippet.line_at(position),
                            "name": word,
                            "context": "%s(%s:)" % (call.group(1), word),
                        })
                else:
                    stats["k3_ctor_checked"] += 1
            # Receivers with an explicit type: scoped parameters, properties, typed locals, and
            # Kotlin when/if smart-casts (never flat snippet-wide bindings that clobber siblings).
            vis_targets = _decl_visible_targets(
                target, targets, edges, rule_binds.get(snippet.file) if target == ARBITER else None
            )
            receiver_bindings = _decl_k3_receiver_scopes(cleaned, lang)
            for access in re.finditer(r"(?<![.\w])([a-z_]\w*)\s*\??\.\s*([A-Za-z_]\w*)", cleaned):
                receiver, member = access.group(1), access.group(2)
                if receiver in ("self", "this"):
                    continue
                resolved = _decl_resolve_receiver(receiver_bindings, receiver, access.start())
                if resolved is None:
                    stats["k3_member_skipped"] += 1
                    continue
                qualifier, type_name = resolved
                declaration = scoped_type(f"{qualifier}.{type_name}" if qualifier else type_name, access.start())
                if qualifier and declaration is None:
                    # A subtype may be declared separately from its sealed owner.
                    candidate = types.get(type_name)
                    if candidate and qualifier in candidate.bases:
                        declaration = candidate
                if declaration is None or (not declaration.members and declaration.kind != "class"):
                    stats["k3_member_skipped"] += 1
                    continue
                members = set(declaration.members) | set(declaration.cases)
                is_view = "View" in declaration.bases
                for parent in _decl_ancestors(declaration, visible.get(lang, {})):
                    # Protocol requirements may be supplied by extensions,
                    # but a static property cannot supply an instance member.
                    if parent.kind == "protocol":
                        members.update(parent.members - declaration.statics)
                    else:
                        members.update(parent.members)
                    members.update(name for name, _ in parent.defaults)
                    is_view |= "View" in parent.bases
                if lang == "kotlin":
                    # A member extension needs its enclosing dispatch receiver.
                    # A private top-level extension is visible only in its file.
                    key = (type_name, member)
                    pos = _decl_after_type_params(cleaned, access.end())
                    if pos is not None and cleaned.startswith(("(", "{"), pos) and (
                        any(key in kotlin_extensions.get(dep, ()) for dep in vis_targets)
                        or key in private_extensions.get(snippet.file, ())
                        or any(a <= access.start() < b for a, b in local_extensions.get((snippet, key), ()))
                    ):
                        members.add(member)
                elif is_view and re.match(r"\s*\(", cleaned[access.end():]):
                    # SwiftUI supplies this modifier through a View extension.
                    members.add("environment")
                if member in members or (
                    member in DECLARATIONS_UNIVERSAL_MEMBERS and member not in declaration.statics
                ):
                    stats["k3_member_checked"] += 1
                    continue
                # Parameterized bodies can omit top-level members.
                if "Placeholder" in member or (not declaration.namespace and not declaration.concrete):
                    stats["k3_member_skipped"] += 1
                    continue
                stats["k3_member_checked"] += 1
                findings.append({
                    "target": target, "kind": "K3", "file": snippet.file,
                    "line": snippet.line_at(access.start(2)),
                    "name": member, "context": "%s.%s (%s)" % (receiver, member, type_name),
                })
    # Deduplicate one file:line:name:kind occurrence and count the kinds.
    unique = []
    seen = set()
    for finding in findings:
        key = (finding["target"], finding["kind"], finding["file"], finding["line"],
               finding["name"])
        if key in seen:
            continue
        seen.add(key)
        unique.append(finding)
        if finding["kind"] in stats["kinds"]:
            stats["kinds"][finding["kind"]] += 1
            stats["per_target"].setdefault(finding["target"], {}).setdefault(finding["kind"], 0)
            stats["per_target"][finding["target"]][finding["kind"]] += 1
    unique.sort(key=lambda item: (item["target"], item["kind"], item["file"], item["line"],
                                  item["name"]))
    stats["allow_groups"] = allow_groups
    stats["allow_names"] = sum(len(values) for values in allow.values())
    stats["k1_names"] = k1_names
    return unique, stats


def _decl_k3_receiver_scopes(cleaned, lang):
    """Collect scoped K3 receiver bindings as (start, end, decl_pos, name, type_name, priority)."""
    brace_spans = list(_decl_group_spans(cleaned, "{", "}"))
    paren_spans = list(_decl_group_spans(cleaned, "(", ")"))

    def enclosing_brace(pos):
        best = (0, len(cleaned))
        for start, end in brace_spans:
            if start < pos < end and (end - start) < (best[1] - best[0]):
                best = (start, end)
        return best

    def inside_paren(pos):
        for start, end in paren_spans:
            if start < pos < end:
                return True
        return False

    def find_body_range(after_parens):
        pdepth = 0
        adepth = 0
        length = len(cleaned)
        i = after_parens
        while i < length:
            ch = cleaned[i]
            if ch == "(":
                pdepth += 1
            elif ch == ")" and pdepth > 0:
                pdepth -= 1
            elif ch == "<":
                adepth += 1
            elif ch == ">" and adepth > 0 and (i == 0 or cleaned[i - 1] != "-"):
                adepth -= 1
            elif pdepth == 0 and adepth == 0:
                if ch == "{":
                    _, opened, ended = _decl_brace_body(cleaned, i)
                    if opened is not None and ended is not None:
                        return (opened, ended)
                    return None
                if ch == "=" and cleaned[i:i + 2] != "==":
                    bdepth = 0
                    epdepth = 0
                    sdepth = 0
                    j = i + 1
                    while j < length and cleaned[j] in " \t\r\n":
                        j += 1
                    while j < length:
                        c2 = cleaned[j]
                        if c2 == "{":
                            bdepth += 1
                        elif c2 == "}":
                            if bdepth == 0:
                                return (i, j)
                            bdepth -= 1
                        elif c2 == "(":
                            epdepth += 1
                        elif c2 == ")" and epdepth > 0:
                            epdepth -= 1
                        elif c2 == "[":
                            sdepth += 1
                        elif c2 == "]" and sdepth > 0:
                            sdepth -= 1
                        elif c2 == "\n" and bdepth == 0 and epdepth == 0 and sdepth == 0:
                            rest = cleaned[j + 1:].lstrip()
                            if not rest or not re.match(
                                r"(?:\.|\?\.|\?:|\+|-|\*|/|&&|\|\||else\b|\)|\]|,)", rest
                            ):
                                return (i, j + 1)
                        j += 1
                    return (i, length)
                if ch in ("}", ";"):
                    return None
                if ch == "\n":
                    before_nl = cleaned[after_parens:i].rstrip()
                    prev_non_ws = before_nl[-1:]
                    if (
                        prev_non_ws in (",", ":")
                        or before_nl.endswith("->")
                        or re.search(r"\bwhere$", before_nl)
                    ):
                        i += 1
                        continue
                    rest = cleaned[i + 1:].lstrip()
                    if rest and not re.match(
                        r"(?:\{|=|->|:|,|where\b|throws\b|rethrows\b|async\b)", rest
                    ):
                        return None
            i += 1
        return None

    bindings = []
    # 1. Function / init parameters scoped to each function body.
    if lang == "swift":
        fn_iter = re.finditer(r"(?<!\.)\b(?:func\s+\w+(?:<[^>]*>)?|init[?!]?(?:<[^>]*>)?)\s*\(", cleaned)
        param_re = re.compile(
            r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*"
            r"(?:(?:\w+|_)\s+)?(\w+)\s*:\s*"
            r"(?:(?:@\w+(?:\([^)]*\))?|some|any|inout|consuming|borrowing)\s+)*"
            r"((?:[A-Z]\w*\.)*)([A-Z]\w*)\b(?!\s*\.\.\.)"
        )
    else:
        fn_iter = re.finditer(
            r"\bfun\s+(?:<[^>]*>\s+)?(?:(?:[A-Z]\w*(?:<[^>]*>)?\??\.)+)?\w+(?:<[^>]*>)?\s*\(",
            cleaned,
        )
        # Skip `vararg` parameters: their runtime type inside the body is Array<out T>, not T.
        # Skip Kotlin receiver function types (`Loan.() -> Unit`): not a value of type `Loan`.
        param_re = re.compile(
            r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*"
            r"(?!vararg\b)(?:(?:noinline|crossinline|val|var)\s+)*"
            r"(\w+)\s*:\s*((?:[A-Z]\w*\.)*)([A-Z]\w*)\b(?!\s*(?:<[^>]*>)?\??\s*\.\s*\()"
        )
    for match in fn_iter:
        param_text, after_parens = _decl_balanced(cleaned, match.end() - 1)
        body_range = find_body_range(after_parens)
        if body_range is None:
            continue
        b_start, b_end = body_range
        for part in _decl_split_top(param_text):
            parsed = param_re.match(part)
            if parsed:
                qual = parsed.group(2).rstrip(".") if parsed.group(2) else None
                bindings.append(
                    (b_start, b_end, match.start(), parsed.group(1), (qual, parsed.group(3)), 1)
                )

    # 2. Kotlin primary constructor properties scoped to their class body.
    if lang == "kotlin":
        for match in re.finditer(r"\b(?:class|object)\s+" + _DECL_KOTLIN_DECL_NAME, cleaned):
            open_paren = _decl_match_kotlin_primary_ctor(cleaned, match.end())
            if open_paren is None:
                continue
            param_text, after_parens = _decl_balanced(cleaned, open_paren)
            body_range = find_body_range(after_parens)
            if body_range is None:
                continue
            b_start, b_end = body_range
            for part in _decl_split_top(param_text):
                parsed = re.match(
                    r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*"
                    r"(?:(?:public|private|internal|protected|override)\s+)*"
                    r"(?!vararg\b)(?:val|var)\s+(\w+)\s*:\s*((?:[A-Z]\w*\.)*)([A-Z]\w*)\b(?!\s*(?:<[^>]*>)?\??\s*\.\s*\()",
                    part,
                )
                if parsed:
                    qual = parsed.group(2).rstrip(".") if parsed.group(2) else None
                    bindings.append(
                        (b_start, b_end, match.start(), parsed.group(1), (qual, parsed.group(3)), 1)
                    )

    # 3. Properties and typed/ctor locals outside parameter lists, scoped to enclosing { ... }.
    if lang == "swift":
        typed_re = (
            r"\b(?:let|var)\s+(\w+)\s*:\s*(?:(?:some|any|weak|unowned)\s+)*"
            r"((?:[A-Z]\w*\.)*)([A-Z]\w*)"
        )
        ctor_re = r"\b(?:let|var)\s+(\w+)\s*=\s*((?:[A-Z]\w*\.)*)([A-Z]\w*)\s*\("
    else:
        typed_re = r"\b(?:val|var)\s+(\w+)\s*:\s*((?:[A-Z]\w*\.)*)([A-Z]\w*)\b(?!\s*(?:<[^>]*>)?\??\s*\.\s*\()"
        ctor_re = r"\b(?:val|var)\s+(\w+)\s*=\s*((?:[A-Z]\w*\.)*)([A-Z]\w*)\s*\("
    for match in re.finditer(typed_re, cleaned):
        if inside_paren(match.start()):
            continue
        start, end = enclosing_brace(match.start())
        qual = match.group(2).rstrip(".") if match.group(2) else None
        bindings.append((start, end, match.start(), match.group(1), (qual, match.group(3)), 1))
    for match in re.finditer(ctor_re, cleaned):
        if inside_paren(match.start()):
            continue
        start, end = enclosing_brace(match.start())
        qual = match.group(2).rstrip(".") if match.group(2) else None
        bindings.append((start, end, match.start(), match.group(1), (qual, match.group(3)), 0))

    # 4. Kotlin smart-casts: `when (x) { is Sub -> ... }` and `if (x is Sub) { ... }`.
    if lang == "kotlin":
        for match in re.finditer(r"\bwhen\s*\(", cleaned):
            subj, after_parens = _decl_balanced(cleaned, match.end() - 1)
            rest = cleaned[after_parens:]
            brace_rel = len(rest) - len(rest.lstrip())
            brace_pos = after_parens + brace_rel
            if brace_pos >= len(cleaned) or cleaned[brace_pos] != "{":
                continue
            m_var = re.match(r"^\s*(?:(?:val|var)\s+([a-z_]\w*)\s*=|([a-z_]\w*)\s*$)", subj)
            if not m_var:
                continue
            var_name = m_var.group(1) or m_var.group(2)
            _, opened, ended = _decl_brace_body(cleaned, brace_pos)
            if opened is None or ended is None:
                continue
            arrows = []
            bd = pd = sd = 0
            i = opened + 1
            limit = ended - 1
            while i < limit:
                ch = cleaned[i]
                if ch == "{":
                    bd += 1
                elif ch == "}" and bd > 0:
                    bd -= 1
                elif ch == "(":
                    pd += 1
                elif ch == ")" and pd > 0:
                    pd -= 1
                elif ch == "[":
                    sd += 1
                elif ch == "]" and sd > 0:
                    sd -= 1
                elif bd == 0 and pd == 0 and sd == 0 and cleaned[i:i + 2] == "->":
                    arrows.append(i)
                    i += 2
                    continue
                i += 1
            guard_starts = []
            for arrow in arrows:
                nl = cleaned.rfind("\n", opened + 1, arrow)
                semi = cleaned.rfind(";", opened + 1, arrow)
                guard_starts.append(max(opened + 1, nl + 1, semi + 1))
            for idx_a, arrow in enumerate(arrows):
                guard = cleaned[guard_starts[idx_a]:arrow].strip()
                m_is = re.match(r"^is\s+((?:[A-Z]\w*\.)*)([A-Z]\w*)$", guard)
                if m_is:
                    qual = m_is.group(1).rstrip(".") if m_is.group(1) else None
                    branch_end = guard_starts[idx_a + 1] if idx_a + 1 < len(arrows) else limit
                    bindings.append(
                        (arrow + 2, branch_end, arrow, var_name, (qual, m_is.group(2)), 2)
                    )
        for match in re.finditer(
            r"\bif\s*\(\s*([a-z_]\w*)\s+is\s+((?:[A-Z]\w*\.)*)([A-Z]\w*)\s*\)\s*\{",
            cleaned,
        ):
            _, opened, ended = _decl_brace_body(cleaned, match.end() - 1)
            if opened is not None and ended is not None:
                qual = match.group(2).rstrip(".") if match.group(2) else None
                bindings.append(
                    (opened, ended, match.start(), match.group(1), (qual, match.group(3)), 2)
                )

    return bindings


def _decl_resolve_receiver(bindings, receiver, pos):
    best = None
    for start, end, decl_pos, name, type_name, prio in bindings:
        if name != receiver or not (start <= pos < end):
            continue
        span = end - start
        before = 1 if decl_pos <= pos else 0
        key = (-span, prio, before, decl_pos if before else -decl_pos)
        if best is None or key > best[0]:
            best = (key, type_name)
    return best[1] if best is not None else None


def _decl_finding_text(finding):
    if finding["kind"] in ("allow-list", "scan-error"):
        return finding["context"]
    if finding.get("message"):
        return "%s:%d: %s" % (finding["file"], finding["line"], finding["message"])
    if finding["kind"] == "K1":
        return "%s:%d: K1 undeclared type `%s` (%s)" % (
            finding["file"], finding["line"], finding["name"], finding["context"]
        )
    if finding["kind"] == "K2":
        return "%s:%d: K2 %s does not implement %s `%s`" % (
            finding["file"], finding["line"], finding["context"], finding["member_kind"], finding["name"]
        )
    return "%s:%d: K3 %s does not name `%s`" % (
        finding["file"], finding["line"], finding["context"], finding["name"]
    )


def check_declarations(ctx):
    """Check 19: every type, conformance, constructor label and member names a declaration.

    K1 reads every type position of every code snippet in a target's code structures and
    design rules and requires the name to be declared by a code-structure template of that
    target or of a target it may depend on (for _cross_target, only the targets its rule's
    [metadata].binds names), by _cross_target's contract folder structures, by
    the stack's worked-example product data whose [data] rule generates it, by the binding
    names a host SDK target generates from rust-sdk's UniFFI templates (Kotlin `XError` is
    `XException`, Swift keeps `XError`) or react-web's generated staff types from
    rust-backend's presentation templates, or by stack/scripts/declarations_allow.toml. A
    static call on a PascalCase type (`X.member(`, with optional generic arguments before the
    call) is a use of `X` in Swift, Kotlin, TypeScript and Python; a TypeScript namespace import
    (`import * as X`) and a Python module import (`import X`, `import a.b as X`) bind a module,
    never a type position. A code key's value is scanned as the target's language when code
    surrounds a fenced sample; a Python module-level type parameter or alias (`type X`, `X: TypeAlias`,
    `X = NewType/Literal/Annotated[...]` or a generic type) is a declaration, while an ordinary
    value assignment is not. A capitalised Kotlin `fun Name(` is a callable declaration: it
    resolves a call and an import, never a type position or a constructor label. K2 compares a
    conforming class/struct/actor with the protocol/interface it names. K3 checks Kotlin named
    arguments and Swift labels against the declared initialiser, and a member access against the
    type of a parameter, property or typed let/val. Wrong examples are excluded; excerpts are
    exempt from K2 only; a {token} placeholder becomes `Placeholder` and is skipped. Any finding
    fails the check; --all also lists one `source:` line per accepted name.
    """
    result = Result("declarations")
    try:
        findings, stats = _decl_scan(ctx)
    except Exception as exc:  # a checker fault is content, not a traceback for the reader
        result.failures.append(
            "%s: check 19 could not scan: %s" % (DECLARATIONS_ALLOW_FILE, exc)
        )
        result.summary = "scan failed"
        return result
    # A malformed allow file is a checker input error and an unreadable source file is a scan
    # failure: every finding fails the check, so both are printed with the rest.
    result.failures = [_decl_finding_text(finding) for finding in findings]
    result.summary = "%s in %s over %s (K1 %d, K2 %d, K3 %d)" % (
        plural(len(findings), "finding"), plural(len(stats["per_target"]), "target"),
        plural(stats["scanned"], "code snippet"),
        stats["kinds"]["K1"], stats["kinds"]["K2"], stats["kinds"]["K3"],
    )
    if stats["allow_groups"]:
        languages = sum(1 for group in stats["allow_groups"] if group[0] == "language")
        targets_used = sum(1 for group in stats["allow_groups"] if group[0] == "target")
        result.notes.append(
            "allow list: %s, %s (%d language, %d target); %s allowed for the %d targets" % (
                plural(len(stats["allow_groups"]), "group"),
                plural(sum(group[3] for group in stats["allow_groups"]), "name"),
                languages, targets_used, plural(stats["allow_names"], "name"),
                len(stats["per_target"]) or len(ctx.targets),
            )
        )
    accepted = stats.get("accepted", {})
    if accepted:
        by_kind = {}
        for key, count in accepted.items():
            kind = key[3]
            by_kind[kind] = by_kind.get(kind, 0) + count
        result.notes.append(
            "declaration sources: %s across %s (%s)" % (
                plural(sum(accepted.values()), "accepted type use"),
                plural(len(accepted), "name-and-source row"),
                ", ".join("%s %d" % (kind, by_kind.get(kind, 0))
                          for kind in ("template", "contract", "data", "allow")),
            )
        )
        if DECLARATIONS_SHOW_ACCEPTED:
            for key in sorted(accepted):
                target, name, lang, kind, detail = key
                result.notes.append(
                    "source: %s %s/%s <- %s %s (%d uses)" % (
                        target, name, lang, kind, detail, accepted[key],
                    )
                )
    for target in ctx.targets:
        counts = stats["per_target"].get(target, {})
        total = sum(counts.values())
        result.notes.append(
            "%s: %s (K1 %d, K2 %d, K3 %d)" % (
                target, plural(total, "finding"), counts.get("K1", 0), counts.get("K2", 0),
                counts.get("K3", 0),
            )
        )
    result.notes.append(
        "scanned %s in %s; skipped %s, %s, %s and %s; %s exempt from K2; %s expanded to Placeholder" % (
            plural(stats["scanned"], "snippet"),
            plural(stats["snippets"], "snippet read"),
            plural(stats["prose"], "prose string"),
            plural(stats["manifests"], "manifest"),
            plural(stats["noncode_fences"], "non-code fence"),
            plural(stats["wrong"], "wrong example"),
            plural(stats["excerpt"], "excerpt"),
            plural(stats["placeholders"], "placeholder token"),
        )
    )
    result.notes.append(
        "K2: %s checked, %s skipped; K3: %s constructor calls checked, %s skipped; "
        "%s member accesses checked, %s skipped" % (
            stats["k2_checked"], stats["k2_skipped"], stats["k3_ctor_checked"],
            stats["k3_ctor_skipped"], stats["k3_member_checked"], stats["k3_member_skipped"],
        )
    )
    return result


def binds_report(ctx, target):
    """Print every scope that binds target, every exclusion of it, and the coverage it owes."""
    if ctx.registry is None:
        state = (
            "does not parse or has no [targets] table" if ctx.path(REGISTRY_FILE).is_file()
            else "is not generated yet (generation step 1)"
        )
        sys.stderr.write("check_config.py --binds: the target registry %s %s\n" % (REGISTRY_FILE, state))
        return 2
    if target not in ctx.registry:
        sys.stderr.write(
            "check_config.py --binds: %s is not a registered target (registered: %s)\n"
            % (target, ", ".join(ctx.registry))
        )
        return 2
    bound, excluded = [], []
    for path, data in ctx.tomls_under(ARBITER + "/design-rules/"):
        metadata = data.get("metadata")
        if not isinstance(metadata, dict) or not isinstance(metadata.get("rule_id"), str):
            continue
        body = {key: value for key, value in data.items() if key != "metadata"}
        scopes = [("[metadata]", metadata)] + [("[%s]" % label, table) for _, label, table in scope_tables(body)]
        for label, table in scopes:
            name = "%s %s (%s)" % (ctx.rel(path), label, metadata["rule_id"])
            binds, excludes = table.get("binds"), table.get("excludes")
            if isinstance(binds, list) and target in binds:
                bound.append(name)
            elif isinstance(excludes, dict) and target in excludes:
                excluded.append("%s: %s" % (name, excludes[target]))
    owed = []
    languages = str_list(row_field(ctx.registry[target], "languages")) or []
    for relative in COVERAGE_FILES:
        path = ctx.path(relative)
        data = ctx.toml.get(path)
        coverage = data.get("coverage") if isinstance(data, dict) else None
        if not isinstance(coverage, dict):
            continue
        _, binds, _ = coverage_languages(ctx, path, data, coverage)
        if binds and target in binds:
            owed.append("%s [%s]: %s" % (relative, coverage.get("table"), ", ".join(languages) or "no language"))
    row = ctx.registry[target]
    print("check_config.py --binds %s (registry: %s)" % (target, REGISTRY_FILE))
    print(
        "status %s; roots %s; languages %s; builds %s"
        % (
            row_field(row, "status"),
            ", ".join(str_list(row_field(row, "roots")) or []),
            ", ".join(languages),
            ", ".join(str_list(row_field(row, "builds")) or []),
        )
    )
    for title, items in (
        ("bound by", bound),
        ("excluded from", excluded),
        ("coverage cells owed (a cell per row, or a table, for each language)", owed),
    ):
        print()
        print("%s (%d):" % (title, len(items)))
        print_list(items, "", 0)
    return 0


# ---------------------------------------------------------------------------
# Report
# ---------------------------------------------------------------------------

CHECKS = (
    check_toml_parse,
    check_citations,
    check_comment_refs,
    check_rule_ids,
    check_compliance_rows,
    check_literal_names,
    check_includes,
    check_mirrors,
    check_registry,
    check_scopes,
    check_product_words,
    check_manifest,
    check_ledger,
    check_data_refs,
    check_overrides,
    check_confirm_markers,
    check_fill_markers,
    check_examples,
    check_declarations,
)


def print_list(items, prefix, limit):
    shown = items if limit == 0 else items[:limit]
    for item in shown:
        print("        %s%s" % (prefix, item))
    if len(items) > len(shown):
        print("        ... %d more (run with --all to list every one)" % (len(items) - len(shown)))


def inventory(ctx, target):
    counts = []
    files = ctx.by_top.get(target, [])
    for sub in SUBFOLDERS:
        prefix = target + "/" + sub + "/"
        counts.append("%s %d" % (sub, sum(1 for p in files if ctx.rel(p).startswith(prefix))))
    other = sum(1 for p in files if ctx.rel(p).split("/")[1] not in SUBFOLDERS)
    if other:
        counts.append("other %d" % other)
    return "%s %s (%s)" % (target, plural(len(files), "file"), ", ".join(counts))


# An app path starts with config/ or product/, optionally after the config root anchor.
# The same folders under examples/library/ or templates/ belong to the stack.
APP_FILE_NAME = re.compile(
    r"(?<![A-Za-z0-9_./-])(?:%s)?((?:%s|%s)/[A-Za-z0-9_./-]+"
    r"\.(?:toml|json|md|txt|ya?ml|kts?|rs|swift|py|sh|gitkeep))(?=$|[\s:;,'\"`)\]])"
    % (ROOT_PATTERN, CONFIG_DIR, PRODUCT_DIR)
)


def failure_app_file(message):
    """The first app file a failure message names, or None.

    Check 14 prefixes a failure with the stack rule but names the product data file in the
    body, so prefer a config/ or product/ path anywhere in the message; a plan or stack path,
    such as a template or the worked example, does not map to a step."""
    match = APP_FILE_NAME.search(message)
    return match.group(1) if match else None


def todo_report(ctx):
    """Print the fill list, then every check failure by step; return the --todo exit status.

    The fill list is the plan's own order: missing copies, live [fill] lines and the delete
    items an unlisted target makes necessary, for the targets product/product.toml [targets]
    active names. A step whose needs_targets are all absent is not filled: each existing app
    copy it owns is one `delete: <file> (its target <id> is not listed)` item. Inside a step
    that runs, the lines of a per-target sample block whose target is not listed are skipped
    and reported as one `delete: <file>:<first>-<last> sample for unlisted target <id>` item.
    A path whose real path leaves the app root is an `outside:` item and is never read.

    The checks are the real ones, all 19 (checks 18 and 19 included), so --todo exits 0 only when the
    full run passes. A failure naming an app file is printed under that file's step; everything
    else, checks 18 and 19 included, goes under "other checks". The summary says how many of the
    19 checks passed. Only a usage error exits 2; a TOML parse error in the app is check 1 content.
    """
    problems = []
    steps = onboarding_steps(ctx, problems)
    if problems:
        for problem in problems:
            sys.stderr.write("check_config.py --todo: %s\n" % problem)
        return 2
    active = product_active_targets(ctx)
    steps_by_file = {
        relative: step["step"] for step in steps for relative in step["files"]
    }
    paths = "|".join(map(re.escape, sorted(steps_by_file, key=len, reverse=True)))
    plan_path = re.compile(
        r"(?<![\w./-])(?:%s)?(%s)(?=$|[\s:;,'\"`)\]])" % (ROOT_PATTERN, paths)
    ) if paths else None
    companion_step = steps_by_file.get("product/_blueprints/_template.md")
    items = 0
    steps_with_work = 0
    ran_steps = 0
    fill_keys = set()
    # Lines covered by a delete item (a skipped step's file, or a sample block for an unlisted
    # target). Check 17 still fails them, but the delete item already reports the work once.
    deleted_files = set()
    deleted_lines = set()
    fill_by_step = {}
    for step in steps:
        needs = set(step["needs_targets"])
        if needs and active is not None and not (needs & active):
            remaining = []
            for relative in step["files"]:
                if relative.endswith(".gitkeep") or relative in TEMPLATE_SCAFFOLDS:
                    continue
                path = ctx.path(relative)
                if path not in ctx.app_files:
                    continue
                remaining.append(
                    "delete: %s (its targets %s are not listed)"
                    % (relative, ", ".join(step["needs_targets"]))
                    if len(step["needs_targets"]) > 1
                    else "delete: %s (its target %s is not listed)"
                    % (relative, step["needs_targets"][0])
                )
                deleted_files.add(relative)
            if remaining:
                fill_by_step[step["step"]] = (step, remaining)
                steps_with_work += 1
                items += len(remaining)
            continue
        ran_steps += 1
        remaining = []
        for relative in step["files"]:
            path = ctx.path(relative)
            scaffold = relative.endswith(".gitkeep") or relative in TEMPLATE_SCAFFOLDS
            if not realpath_inside(path, ctx.app_root_str):
                if not scaffold:
                    remaining.append(
                        "outside: %s (its real path leaves the app root)" % relative
                    )
                continue
            if path not in ctx.app_files:
                if not scaffold:
                    remaining.append("missing: " + relative)
                continue
            text = read_text(path)
            if text is None:
                if not scaffold:
                    remaining.append("missing: " + relative + " (not UTF-8 text)")
                continue
            lines = text.splitlines()
            covered = set()
            # Last block first, so deleting the printed ranges in order never shifts a later one.
            for target, first, last in reversed(sample_blocks(lines)):
                if active is None or target in active:
                    continue
                remaining.append(
                    "delete: %s:%d-%d sample for unlisted target %s"
                    % (relative, first, last, target)
                )
                covered.update(range(first, last + 1))
                deleted_lines.update((relative, number) for number in range(first, last + 1))
            for number, line in enumerate(lines, 1):
                if number in covered:
                    continue
                if FILL_MARKER.search(line):
                    fill_keys.add((relative, number))
                    remaining.append("%s:%d: %s" % (relative, number, line.strip()[:120]))
        if remaining:
            fill_by_step[step["step"]] = (step, remaining)
            steps_with_work += 1
            items += len(remaining)

    print("check_config.py --todo: fill order, app root %s" % ctx.app_root)
    for number in sorted(fill_by_step):
        step, remaining = fill_by_step[number]
        print("step %d  %s" % (step["step"], step["title"]))
        for line in remaining:
            print("  " + line)
    if not items:
        print("fill order: nothing left in %s" % plural(ran_steps, "step"))

    checks = list(CHECKS)
    results = [(check.__name__, check(ctx)) for check in checks]
    by_step = {}
    other = []
    for name, result in results:
        for message in result.failures:
            planned = plan_path.search(message) if plan_path else None
            relative = planned[1] if planned else failure_app_file(message)
            matched = re.match(r"^(.+?):(\d+): \[fill\] left: ", message)
            if name == "check_fill_markers" and matched is not None:
                key = (matched.group(1), int(matched.group(2)))
                if key in fill_keys or key in deleted_lines:
                    # Already part of the fill list or a delete item; one item, not two.
                    continue
                if matched.group(1) in deleted_files:
                    continue
            line = "%s: %s" % (result.name, message)
            if name == "check_examples":
                # Check 18 names the example's own app file; that file belongs to no step of
                # this app's plan, so every check-18 failure goes under "other checks".
                step_number = None
            elif relative is not None and relative.startswith("product/_blueprints/"):
                # A missing or broken companion is the companion step's work, whichever target
                # it belongs to; the scaffold is the only file the plan can list by name.
                step_number = companion_step
            elif relative is not None:
                step_number = steps_by_file.get(relative)
            else:
                step_number = None
            if step_number is not None:
                by_step.setdefault(step_number, []).append(line)
            else:
                other.append(line)

    if by_step or other:
        print()
        print("check failures:")
        for number in sorted(by_step):
            step = next(step for step in steps if step["step"] == number)
            print("step %d  %s" % (number, step["title"]))
            for line in by_step[number]:
                print("  " + line)
        if other:
            print("other checks:")
            for line in other:
                print("  " + line)

    # Every line names a check as its Result does (toml-parse, fill-markers).
    failed = [result.name for _, result in results if not result.passed]
    passed = len(results) - len(failed)
    if items or failed:
        parts = []
        if items:
            parts.append("%s left in %s" % (plural(items, "item"), plural(steps_with_work, "step")))
        else:
            parts.append("no fill left")
        summary = "%d of %d checks passed" % (passed, len(results))
        if failed:
            summary += " (failed: %s)" % ", ".join(failed)
        parts.append(summary)
        print("todo: " + "; ".join(parts))
        return 1
    print(
        "todo: nothing left (%s, %s; %d of %d checks passed)"
        % (
            plural(ran_steps, "step"),
            plural(len(template_files(ctx)), "template file"),
            passed,
            len(results),
        )
    )
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(
        prog="check_config.py",
        description="Run the mechanical acceptance checks of the code-generation config "
        "(stack/_blueprints/GENERATION.md section 7). Read-only.",
    )
    parser.add_argument(
        "--config-root",
        type=Path,
        default=None,
        help="the .code-generation-config folder (default: --app-root when --stack-root is set, "
        "otherwise the layout-aware folder above this script)",
    )
    parser.add_argument(
        "--all",
        action="store_true",
        help="list every finding (default: the first %d per check)" % DEFAULT_LIMIT,
    )
    parser.add_argument(
        "--app-root",
        type=Path,
        metavar="PATH",
        help="read config/ and product/ from PATH instead of the config root; stack/ still comes "
        "from --config-root (or --stack-root). PATH may live outside the config root (the worked "
        "example is a folder under stack/examples/)",
    )
    parser.add_argument(
        "--stack-root",
        type=Path,
        metavar="PATH",
        help="read the reusable stack directly from PATH instead of <config-root>/stack/ "
        "(used by the hachi CLI for shared versioned cache directories and HACHI_LOCAL_PATH, S-67)",
    )
    parser.add_argument(
        "--todo",
        action="store_true",
        help="print the fill order (missing template copies, live [fill] markers and the delete "
        "items for unlisted targets), then run all 19 checks and print every failure under the "
        "step of the app file it names; exit 0 only when no fill is left and the full run passes",
    )
    parser.add_argument(
        "--binds",
        metavar="ID",
        help="instead of the checks, print every scope that binds the registered target ID, every "
        "exclusion of it with its reason, and the coverage cells it owes",
    )
    args = parser.parse_args(argv)
    global DECLARATIONS_SHOW_ACCEPTED
    DECLARATIONS_SHOW_ACCEPTED = bool(args.all)
    if args.todo and args.binds is not None:
        parser.error("--todo and --binds are mutually exclusive")
    stack_root = (
        Path(os.path.abspath(str(args.stack_root))) if args.stack_root is not None else None
    )
    if args.config_root is not None:
        config_root = Path(os.path.abspath(str(args.config_root)))
    elif stack_root is not None and args.app_root is not None:
        config_root = Path(os.path.abspath(str(args.app_root)))
    else:
        config_root = Path(os.path.abspath(str(script_config_root())))
    app_root = (
        Path(os.path.abspath(str(args.app_root))) if args.app_root is not None else config_root
    )
    if not (app_root / CONFIG_DIR / "project.toml").is_file():
        where = "an app root" if app_root != config_root else "a config root"
        sys.stderr.write(
            "check_config.py: %s is not %s (no config/project.toml)\n" % (app_root, where)
        )
        return 2
    effective_stack = stack_root if stack_root is not None else (config_root / STACK_DIR)
    if not effective_stack.is_dir():
        if stack_root is not None:
            sys.stderr.write(
                "check_config.py: %s is not a stack root (directory missing)\n" % stack_root
            )
        else:
            sys.stderr.write(
                "check_config.py: %s is not a config root (no stack/)\n" % config_root
            )
        return 2
    limit = 0 if args.all else DEFAULT_LIMIT

    ctx = Context(config_root, app_root=app_root, stack_root=stack_root)
    if args.binds is not None:
        return binds_report(ctx, args.binds)
    if args.todo:
        print("check_config.py --todo: config root %s" % config_root)
        if ctx.split_app_root:
            print("check_config.py --todo: app root %s" % ctx.app_root)
        return todo_report(ctx)
    generated = ctx.generated_targets()
    waiting = [t for t in ctx.targets if not ctx.generated[t]]
    print("check_config.py: config root %s" % config_root)
    if ctx.split_app_root:
        print("check_config.py: app root %s" % ctx.app_root)
    print(
        "targets (%s): generated: %s"
        % ("registry" if ctx.registry is not None else "built-in list", ", ".join(generated) or "none")
    )
    if waiting:
        print("targets: not generated yet: %s" % ", ".join(waiting))
    if ctx.later_targets():
        print("targets: registered for later: %s" % ", ".join(ctx.later_targets()))
    for target in generated:
        print("inventory: %s" % inventory(ctx, target))
    print()

    results = [check(ctx) for check in CHECKS]
    for result in results:
        print("%s  %-15s  %s" % ("PASS" if result.passed else "FAIL", result.name, result.summary))
        print_list(result.failures, "- ", limit)
        print_list(result.findings, "finding: ", limit)
        print_list(result.pending, "pending: ", limit)
        print_list(result.notes, "note: ", 0)

    failed = [r.name for r in results if not r.passed]
    print()
    if failed:
        print("result: FAIL (%d of %d checks failed: %s)" % (len(failed), len(results), ", ".join(failed)))
        return 1
    print("result: PASS (%d checks passed)" % len(results))
    return 0


if __name__ == "__main__":
    sys.exit(main())
