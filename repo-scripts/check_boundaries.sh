#!/usr/bin/env bash
# scripts/check_boundaries.sh -- the mechanical boundary check of the monorepo.
#
# Reads the authoritative tables at run time:
#   ${HACHI_STACK_ROOT:-.code-generation-config/stack}/_cross_target/folder-structures/repo.toml
#     [targets] roots (the registry), [tree] root_entries and [tree] reserved
#   ${HACHI_STACK_ROOT:-.code-generation-config/stack}/_cross_target/design-rules/organization/monorepo-layout.toml
#     [dependency_flow.edges] (the edge allow-list) and [forbidden_edges]
# It uses git ls-files, so only tracked files are checked; .code-generation-config/ is
# checked by check_config.py and is not attributed to a registry row. The web/ source
# scan runs only when web/ exists; the Gradle scan reads every android/**/build.gradle*
# file and uses the include(...) calls of android/settings.gradle.kts only to derive the
# public :sdk:* set (N-3).
#
# The finer forbidden edges that cannot be read as a table are hard-coded below with the
# config table that states them:
# - S-65 / S-66 strict 4-layer Hexagonal DDD crate enclosure (`*/crates/<module>/{domain,
#   application,infrastructure,presentation}/Cargo.toml`) and unconditional non-skipping
#   layer edges across `[dependencies]`, `[build-dependencies]`, `[target.*.dependencies]`,
#   `[target.*.build-dependencies]` and subtables, with workspace-dependency alias resolution
#   and composition-root/xtask dependency bans (`[dev-dependencies]` excluded).
# - [forbidden_edges] cross_workspace_path (all Cargo dependency sections, subtables,
#   `[patch.*]` and `[replace]`, plus S-18/S-66 `desktop/` `{project}-core` `.workspace = true`
#   confinement strictly to `desktop/crates/shell/infrastructure/Cargo.toml`).
# - [forbidden_edges] wire_crate_importers (S-66: zero `shared-api-presentation` in `sdk/`,
#   `shared-api-infrastructure` confined strictly to `sdk/crates/shared/gateway/infrastructure`
#   in `sdk/` and to `backend/crates/shared/llm/infrastructure` + `backend/xtask` in `backend/`,
#   resolving subtables and workspace aliases).
# - [forbidden_edges] extern_c_exports, extern_c_imports and graphics_exports (`sdk/`,
#   `graphics/` and `desktop/` `extern "C"` / `extern "system"` confinement).
# - [forbidden_edges] web_source_edges, web_to_web and [forbidden_edges.core_testing_exception].
#
# Documented limits, left as review-only rather than checked here (N-1, N-4, N-5):
# Gradle type-safe project accessors (projects.sdk.testing) are not read; a Gradle
# configuration chosen by a value computed at run time is not followed, so a call through
# one keeps the configuration of the enclosing call, as an invoked factory result does
# (testImplementation((listOf("implementation")[0])(project(":sdk:testing-android"))) and
# testImplementation(c(project(":sdk:testing-android"))) after val c = "implementation" both
# pass). The Python worker scan checks static imports in workers/P/src/P/ against
# layer-dependencies.toml and the named owners in dependencies/external-dependencies.toml.
# Dynamic imports, re-exports and product-specific SDK identification remain review-only.
# The web scan does not resolve bare web package specifiers,
# package.json exports entries or tsconfig extends/references, because
# a lexical scan cannot follow node_modules or symlinks.
#
# C includes: every tracked .c, .h, .cc, .hpp, .cxx and .cpp file and .hh in C++ targets
# is read byte for byte (a NUL byte is dropped, as clang ignores it, and a UTF-8 byte order
# mark may open the first line), and
# a line is a directive when it starts, after blanks, with # include and a <...> or "..." spelling
# and it is not inside a /* ... */ comment a previous line opened (a string or // never opens one).
# The compiler's -I folders are not known, so after any leading ./ is dropped a spelling resolves
# in this order: an absolute path as written; a spelling that starts with ../ from the including
# file's folder; a quoted spelling to a tracked file beside the including file; the repo-root
# path, when it is tracked or starts with a registry root folder (web/ only through web/apps/,
# web/packages/ and web/extensions/) or .code-generation-config/, unless it lies in another
# target and a tracked file of the source target's own tree ends in the spelling, which keeps the
# include in that target (c/src/graphics/x.h for "graphics/x.h" under -Ic/src); then, from the
# including file's folder, a spelling whose .. climbs out of the repository root and a quoted
# spelling found nowhere else. Any other angle spelling is a system or vendored header
# (<android/log.h>, <ios/x.h>). An include from ios/swift-sdk/ or c/ into rust-sdk fails. That
# edge is artefact-only. Not read: a directive split by a backslash continuation,
# a macro spelling (#include HEADER),
# #include_next and #import, files ending .hxx, .inc, .ipp, .m or .mm, and a header reached
# only through an -I folder that none of these rules names.
#
# --self-test builds throwaway fixture repositories in a mktemp -d tree and asserts that
# each rule fails on a bad fixture and passes on a good one. It touches no repo file.
#
# Updated_on: 9th-Dec-2026
# Updated_by: Rusty
set -euo pipefail

ROOT="$(git rev-parse --show-toplevel 2>/dev/null)" || {
  printf 'check-boundaries: not inside a git repository\n' >&2
  exit 2
}
# The self-test runs this same file inside a fixture repository and may be invoked from any
# working directory, so resolve both the script path and any relative HACHI_STACK_ROOT
# before the cd below changes what relative paths mean (N-2).
case "$0" in
  /*) SCRIPT_PATH="$0" ;;
  *) SCRIPT_PATH="$(cd "$(dirname "$0")" && pwd)/${0##*/}" ;;
esac

STACK=""
if [ -n "${HACHI_STACK_ROOT:-}" ]; then
  case "$HACHI_STACK_ROOT" in
    /*) STACK="$HACHI_STACK_ROOT" ;;
    *)
      if [ -d "$HACHI_STACK_ROOT" ]; then
        STACK="$(cd "$HACHI_STACK_ROOT" && pwd -P)"
      else
        STACK="$(pwd)/$HACHI_STACK_ROOT"
      fi
      ;;
  esac
fi

cd "$ROOT"
ROOT_ABS="$(pwd -P)"

# Check each component from the repository root before probing its children.
require_unlinked_path() {
  local rest="$1" path=""
  while :; do
    path="${path}${rest%%/*}"
    if [[ -L "$path" ]]; then
      printf '%s: refusing symbolic link in %s\n' "${0##*/}" "${1//$'\n'/\\n}" >&2
      exit 2
    fi
    [[ "$rest" == */* ]] || break
    path="$path/"
    rest="${rest#*/}"
  done
}

CFG=".hachi"
if [[ ! -e "$CFG" && ! -L "$CFG" && ( -e .code-generation-config || -L .code-generation-config ) ]]; then
  CFG=".code-generation-config"
fi
CONTRACT_MODE="workspace"
if [ -f "$ROOT_ABS/$CFG/contracts.toml" ] &&
   grep -Eq "^[[:space:]]*mode[[:space:]]*=[[:space:]]*(\"artifact\"|'artifact')" "$ROOT_ABS/$CFG/contracts.toml"; then
  CONTRACT_MODE="artifact"
elif [ -f "$ROOT_ABS/contracts.lock.json" ]; then
  CONTRACT_MODE="artifact"
fi
STACK="${STACK:-$ROOT_ABS/$CFG/stack}"
REPO_TOML="$STACK/_cross_target/folder-structures/repo.toml"
LAYOUT_TOML="$STACK/_cross_target/design-rules/organization/monorepo-layout.toml"
for file in "$REPO_TOML" "$LAYOUT_TOML"; do
  if [[ "$file" == "$ROOT_ABS/"* ]]; then
    require_unlinked_path "${file#"$ROOT_ABS"/}"
  fi
  if [ ! -f "$file" ]; then
    printf 'check-boundaries: missing config file: %s\n' "$file" >&2
    exit 2
  fi
done

TMP="$(mktemp -d "${TMPDIR:-/tmp}/check-boundaries.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT
# A trapped signal would only run the cleanup and let the scans go on without their lists,
# ending in a false OK or bogus violations, so remove the folder, then end with the same signal.
for signal in HUP INT TERM; do
  trap 'rm -rf "$TMP"; trap - '"$signal"' EXIT; kill -'"$signal"' $$' "$signal"
done

SELF_TEST=0
if [ "$#" -gt 0 ]; then
  case "$1" in
    --self-test) SELF_TEST=1 ;;
    *)
      printf 'usage: %s [--self-test]\n' "$0" >&2
      exit 2
      ;;
  esac
  if [ "$#" -gt 1 ]; then
    printf 'usage: %s [--self-test]\n' "$0" >&2
    exit 2
  fi
fi

# N-6: a nested self-test child short-circuits only on the parent's marker file (its path
# and the token written into it), never on a bare environment flag that a leaked variable
# could set. A stale flag alone therefore runs the full suite instead of passing vacuously.
nested_shortcut_active() {
  local marker="${CHECK_BOUNDARIES_SELF_TEST_MARKER:-}"
  local token="${CHECK_BOUNDARIES_SELF_TEST_TOKEN:-}"
  [ -n "$marker" ] && [ -f "$marker" ] && [ -n "$token" ] &&
    [ "$(cat "$marker" 2>/dev/null || true)" = "$token" ]
}

if [ "$SELF_TEST" -eq 1 ] && nested_shortcut_active; then
  printf 'self-test: nested invocation reached the harness (0 case(s), parent marker)\n'
  exit 0
fi

VIOLATIONS=0
violation() {
  printf 'VIOLATION: %s\n' "$*"
  VIOLATIONS=$((VIOLATIONS + 1))
}

# Print the quoted strings of an array key in one exact TOML section, one per line.
section_array() {
  local file="$1" section="$2" key="$3"
  awk -v section="$section" -v key="$key" '
    function emit(text,   off, len) {
      while (match(text, /"[^"]*"/)) {
        off = RSTART
        len = RLENGTH
        print substr(text, off + 1, len - 2)
        text = substr(text, off + len)
      }
    }
    BEGIN { in_section = 0; in_array = 0 }
    /^[[:space:]]*\[/ {
      line = $0
      gsub(/^[[:space:]]+|[[:space:]]+$/, "", line)
      if (line == "[" section "]") { in_section = 1 } else { in_section = 0 }
      in_array = 0
      next
    }
    in_section == 0 { next }
    in_array == 1 {
      emit($0)
      if ($0 ~ /\]/) { in_array = 0 }
      next
    }
    $0 ~ ("^[[:space:]]*" key "[[:space:]]*=[[:space:]]*\\[") {
      line = $0
      sub(/^[^[]*\[/, "", line)
      emit(line)
      if (line !~ /\]/) { in_array = 1 }
    }
  ' "$file"
}

# Normalise a possibly non-existent path without touching the filesystem. Byte mode: a path
# can hold bytes that are not UTF-8, which awk cannot split in a UTF-8 locale (towc failure).
normalize_path() {
  NORMALIZE_INPUT="$1" LC_ALL=C awk 'BEGIN {
    p = ENVIRON["NORMALIZE_INPUT"]
    abs = (substr(p, 1, 1) == "/")
    # A literal slash regex keeps embedded newlines within their path segment on BSD awk.
    n = split(p, a, /\//)
    out = ""
    for (i = 1; i <= n; i++) {
      if (a[i] == "" || a[i] == ".") { continue }
      if (a[i] == "..") {
        if (index(out, "/") > 0) { sub(/\/[^\/]*$/, "", out) }
        else { out = "" }
        continue
      }
      if (out == "") { out = a[i] } else { out = out "/" a[i] }
    }
    if (abs) { out = "/" out }
    if (out == "") { out = "/" }
    print out
  }'
}

# ---------------------------------------------------------------- registry ----
# Every scan reads this one list of tracked paths, verbatim and one per line.
# Without -z, git quotes a path that holds a non-ASCII byte, a quote, a backslash
# or a control character ("caf\303\251.ts"), and no rule matches the quoted form.
git ls-files -z > "$TMP/files.z"
while IFS= read -r -d '' file; do
  require_unlinked_path "$file"
done < "$TMP/files.z"
if [ "$(LC_ALL=C tr -dc '\n' < "$TMP/files.z" | wc -c)" -ne 0 ]; then
  printf 'check-boundaries: a tracked path contains a newline; the scans read one path per line\n' >&2
  exit 2
fi
LC_ALL=C tr '\0' '\n' < "$TMP/files.z" > "$TMP/files"
awk -F/ '{ print $1 }' "$TMP/files" | sort -u > "$TMP/tracked_root_entries"
awk '/^\[targets\./ {
       line = $0
       sub(/^\[targets\./, "", line)
       sub(/\].*$/, "", line)
       print line
     }' "$REPO_TOML" > "$TMP/targets"
if [ ! -s "$TMP/targets" ]; then
  printf 'check-boundaries: repo.toml has no [targets] rows\n' >&2
  exit 2
fi

: > "$TMP/roots"
while IFS= read -r target; do
  [ -n "$target" ] || continue
  section_array "$REPO_TOML" "targets.$target" roots |
    while IFS= read -r root; do
      [ -n "$root" ] || continue
      printf '%s\t%s\n' "$root" "$target"
    done >> "$TMP/roots"
done < "$TMP/targets"

section_array "$REPO_TOML" tree root_entries > "$TMP/root_entries"
section_array "$REPO_TOML" tree reserved > "$TMP/reserved"
printf '%s\n' .hachi .code-generation-config > "$TMP/root_entries_norm"
while IFS= read -r entry; do
  [ -n "$entry" ] || continue
  printf '%s\n' "${entry%/}" >> "$TMP/root_entries_norm"
done < "$TMP/root_entries"

# The edge allow-list: one "from<TAB>to" line per allowed edge.
awk -v section="dependency_flow.edges" '
  BEGIN { in_section = 0 }
  /^[[:space:]]*\[/ {
    line = $0
    gsub(/^[[:space:]]+|[[:space:]]+$/, "", line)
    if (line == "[" section "]") { in_section = 1 } else { in_section = 0 }
    next
  }
  in_section == 0 { next }
  /^[[:space:]]*[A-Za-z0-9_-]+[[:space:]]*=/ {
    key = $0
    sub(/[[:space:]]*=.*/, "", key)
    gsub(/[[:space:]]/, "", key)
    text = $0
    while (match(text, /"[^"]*"/)) {
      print key "\t" substr(text, RSTART + 1, RLENGTH - 2)
      text = substr(text, RSTART + RLENGTH)
    }
  }
' "$LAYOUT_TOML" > "$TMP/edges"

target_for_path() {
  local path="$1" best="" best_len=-1 root target len bare
  while IFS=$'\t' read -r root target; do
    [ -n "$root" ] || continue
    case "$root" in
      */)
        bare="${root%/}"
        case "$path" in
          "$root"*) ;;
          # A path dependency may name the workspace root itself (desktop ->
          # ../../sdk), not only a file below it.
          "$bare") ;;
          *) continue ;;
        esac
        ;;
      *)
        [ "$path" = "$root" ] || continue
        ;;
    esac
    len=${#root}
    if [ "$len" -gt "$best_len" ]; then
      best="$target"
      best_len="$len"
    fi
  done < "$TMP/roots"
  printf '%s' "$best"
}

edge_allowed() {
  local from="$1" to="$2"
  awk -F '\t' -v from="$from" -v to="$to" '
    $1 == from && $2 == to { found = 1 }
    END { exit(found ? 0 : 1) }
  ' "$TMP/edges"
}

# Every scan reads only tracked paths: a working-tree file git does not track is not
# configuration and must not add, remove or re-point a project.
is_tracked() {
  LC_ALL=C grep -Fxq -- "$1" "$TMP/files"
}

# --------------------------------------------------------------- self-test ----
# Each case is a tiny repository under $TMP/self: the two config tables copied verbatim,
# the fixture files, and a git index so the script's git ls-files scan sees them. The
# child run is the real script, so a case exercises the whole check, not a helper.
ST_ROOT="$TMP/self"
ST_CASE=""
ST_FAILURES=0
ST_CASES=0

self_test_new_case() {
  ST_CASE="$ST_ROOT/$1"
  mkdir -p "$ST_CASE/.code-generation-config/stack/_cross_target/folder-structures" \
           "$ST_CASE/.code-generation-config/stack/_cross_target/design-rules/organization"
  cat "$REPO_TOML" > "$ST_CASE/.code-generation-config/stack/_cross_target/folder-structures/repo.toml"
  cat "$LAYOUT_TOML" > "$ST_CASE/.code-generation-config/stack/_cross_target/design-rules/organization/monorepo-layout.toml"
  git -C "$ST_CASE" init -q
}

self_test_add_file() {
  local rel="$1"
  mkdir -p "$ST_CASE/$(dirname "$rel")"
  cat > "$ST_CASE/$rel"
}

self_test_seal() {
  git -C "$ST_CASE" add -A
}

self_test_run() {
  local name="$1" want="$2" pattern="${3:-}" run_dir="${4:-$ST_CASE}" out rc
  set +e
  out="$(cd "$run_dir" && env -u HACHI_STACK_ROOT bash "$SCRIPT_PATH" 2>&1)"
  rc=$?
  set -e
  self_test_record "$name" "$want" "$pattern" "$out" "$rc"
}

self_test_run_with_stack_root() {
  local name="$1" want="$2" pattern="$3" stack_root="$4" run_dir="${5:-$ST_CASE}" out rc
  set +e
  out="$(cd "$run_dir" && HACHI_STACK_ROOT="$stack_root" bash "$SCRIPT_PATH" 2>&1)"
  rc=$?
  set -e
  self_test_record "$name" "$want" "$pattern" "$out" "$rc"
}

self_test_record() {
  local name="$1" want="$2" pattern="$3" out="$4" rc="$5"
  ST_CASES=$((ST_CASES + 1))
  if [ "$rc" -eq "$want" ] &&
     { [ -z "$pattern" ] || grep -Fq -- "$pattern" <<<"$out"; }; then
    printf 'PASS  %s\n' "$name"
  else
    printf 'FAIL  %s (exit %s, wanted %s)\n' "$name" "$rc" "$want"
    printf '%s\n' "$out" | sed 's/^/      /'
    ST_FAILURES=$((ST_FAILURES + 1))
  fi
}

# Run each single-file regression in its own index so another violation cannot mask it.
self_test_one_file() {
  self_test_new_case "single-$ST_CASES"
  self_test_add_file "$1"
  self_test_seal
  self_test_run "$2" "$3" "$4"
}

self_test_gradle_rejection() {
  local dialect="$1" dependency="$2"
  self_test_one_file "android/sdk/agent/domain/build.$dialect" "Gradle rejects ${dependency//$'\n'/ }" 1 "test-only sdk project" <<EOF
dependencies {
  $dependency
}
EOF
}

self_test_export_api() {
  self_test_add_file android/sdk/runtime/build.gradle.kts <<EOF
dependencies { api(project(":sdk:$1:api")) }
EOF
}

# Exercise each settings fragment against the same consumer of the feature API.
self_test_public_api() {
  local diagnostic=":sdk:agent:api is not a public sdk project"
  if [ "$2" -eq 0 ]; then diagnostic="check-boundaries: OK"; fi
  self_test_new_case "settings-$ST_CASES"
  self_test_export_api agent
  self_test_add_file android/settings.gradle.kts
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies { implementation(project(":sdk:agent:api")) }
EOF
  self_test_seal
  self_test_run "$1" "$2" "$diagnostic"
}

# Run the shared lexer cases, including the TS slash contexts used by Check 19.
self_test_lexer_cases() {
  local line group="" source gap want diagnostic path
  local vk_debug=graphics/crates/vulkan/infrastructure/src/vk/debug.rs
  while IFS= read -r line; do
    # An array literal is also a complete line in the Vite expression fixtures.
    if [[ "$line" =~ ^\[([a-z][a-z0-9-]*)\]$ ]]; then
      group="${BASH_REMATCH[1]}"
      continue
    fi
    case "$line" in
      ""|\#|\#\ *) continue ;;
    esac
    source="${line//\\n/$'\n'}"
    case "$group" in
      import-prefix|js-import-prefix)
        gap=$'\n'
        [[ "$source" == *';' ]] && gap=" "
        self_test_one_file web/apps/portal/src/a.ts "import after $line" 1 "import specifier '../../../../backend/src'" <<EOF
$source${gap}import { Secret } from "../../../../backend/src"
EOF
        if [ "$group" = js-import-prefix ]; then
          self_test_one_file web/apps/portal/src/a.js "JS import after $line" 1 "import specifier '../../../../backend/src'" <<EOF
$source${gap}import { Secret } from "../../../../backend/src"
EOF
        fi
        self_test_one_file web/apps/portal/vite.config.ts "alias after $line" 1 "Vite alias '../../../backend/src'" <<EOF
$source${gap}export default { resolve: { alias: { "@evil": "../../../backend/src" } } }
EOF
        ;;
      vite|vite-local|vite-type-import)
        want=1; diagnostic="Vite alias '../../../backend/src'"
        if [ "$group" = vite-local ]; then want=0; diagnostic="check-boundaries: OK"; fi
        # External type imports have one source-edge diagnostic even when the alias is erased.
        if [ "$group" = vite-type-import ]; then diagnostic="check-boundaries: 1 violation(s)"; fi
        self_test_one_file web/apps/portal/vite.config.ts "$group expression $line" "$want" "$diagnostic" <<EOF
export default { resolve: { alias: $source, customRoot: "../../../outside" } };
EOF
        ;;
      vite-source)
        self_test_one_file web/apps/portal/vite.config.ts "runtime alias $line" 1 "Vite alias '../../../backend/src'" <<<"$source"
        ;;
      ts-source)
        self_test_one_file web/apps/portal/src/a.ts "runtime import $line" 1 "import specifier '../../../../backend/src'" <<<"$source"
        ;;
      gradle|gradle-local)
        want=1; diagnostic=":sdk:testing is a test-only sdk project"
        if [ "$group" = gradle-local ]; then want=0; diagnostic="check-boundaries: OK"; fi
        self_test_one_file android/sdk/agent/domain/build.gradle.kts "configuration receiver $line" "$want" "$diagnostic" <<EOF
dependencies { testImplementation($source) }
EOF
        ;;
      js-local|ts-local)
        self_test_one_file "web/apps/portal/src/a.${group%-local}" "regex operand $line" 0 "check-boundaries: OK" <<<"$source"
        ;;
      js-ts-local)
        for path in web/apps/portal/src/a.js web/apps/portal/src/a.ts; do
          self_test_one_file "$path" "regex operand in $path $line" 0 "check-boundaries: OK" <<<"$source"
        done
        ;;
      vk-debug-local|vk-debug-reject|graphics-extern-reject)
        path="$vk_debug"; want=1; diagnostic="graphics_exports"
        case "$group" in
          vk-debug-local) want=0; diagnostic="check-boundaries: OK" ;;
          graphics-extern-reject) path="${vk_debug%/vk/debug.rs}/debug.rs" ;;
        esac
        self_test_one_file "$path" "$group declaration $line" "$want" "$diagnostic" <<<"$source"
        ;;
      *) printf 'unknown lexer fixture section %s\n' "$group" >&2; return 1 ;;
    esac
  done < "$STACK/scripts/tests/boundary_lexer.cases"
}

self_test() {
  printf 'self-test: fixture repositories under %s\n' "$ST_ROOT"
  mkdir -p "$ST_ROOT"

  # MF-3: the fixtures must not carry the product name; `just rename-check` scans this
  # file, so a literal here breaks a CI gate. Derive the name from the config and assert
  # that the script is free of it.
  require_unlinked_path "$CFG/config/project.toml"
  product_name="$(awk '
    /^[[:space:]]*name[[:space:]]*=/ {
      line = $0
      sub(/^[^=]*=[[:space:]]*/, "", line)
      if (line ~ /^"/) {
        sub(/^"/, "", line)
        sub(/".*$/, "", line)
        print line
        exit
      }
    }
  ' "$ROOT/$CFG/config/project.toml" 2>/dev/null || true)"
  ST_CASES=$((ST_CASES + 1))
  if [ ! -f "$ROOT/$CFG/config/project.toml" ]; then
    printf 'PASS  the self-test fixtures carry no product-name literal (MF-3; standalone stack repo)\n'
  elif [ -n "$product_name" ] && ! grep -Fiq -- "$product_name" "$SCRIPT_PATH"; then
    printf 'PASS  the self-test fixtures carry no product-name literal (MF-3)\n'
  else
    printf 'FAIL  the self-test fixtures carry the product name %s (MF-3)\n' "$product_name"
    ST_FAILURES=$((ST_FAILURES + 1))
  fi

  # N-6: only the parent's marker file and token skip the nested suite; a bare flag does
  # not. These assert the helper directly so the suite is not re-entered.
  : > "$TMP/self-test-marker"
  printf 'self-test-token\n' > "$TMP/self-test-marker"
  set +e
  CHECK_BOUNDARIES_SELF_TEST_NESTED=1 \
  CHECK_BOUNDARIES_SELF_TEST_MARKER="$TMP/self-test-marker" \
  CHECK_BOUNDARIES_SELF_TEST_TOKEN="wrong-token" \
    nested_shortcut_active
  rc=$?
  set -e
  self_test_record "a bare nested flag and a wrong token do not skip the suite" 1 "" "" "$rc"
  set +e
  CHECK_BOUNDARIES_SELF_TEST_NESTED=1 \
  CHECK_BOUNDARIES_SELF_TEST_MARKER="$TMP/self-test-marker" \
  CHECK_BOUNDARIES_SELF_TEST_TOKEN="self-test-token" \
    nested_shortcut_active
  rc=$?
  set -e
  self_test_record "the parent's marker file and token skip the nested suite" 0 "" "" "$rc"

  # X-20 / S-66: the sanctioned desktop -> rust-sdk path (workspace root or shell-infrastructure only).
  self_test_new_case desktop-sdk-path
  self_test_add_file desktop/Cargo.toml <<'EOF'
[workspace]
members = ["crates/shell/infrastructure", "src-tauri"]

[workspace.dependencies]
fixture-core = { path = "../sdk", features = ["cabi"] }
EOF
  self_test_add_file desktop/crates/shell/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shell-infrastructure"
version = "0.1.0"
edition = "2021"

[dependencies]
fixture-core = { path = "../../../../sdk", features = ["cabi"] }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "desktop root and shell-infrastructure -> sdk are sanctioned (S-18, S-66)" 0 "check-boundaries: OK"

  # SF-3: the exception is on the normalised path, so equivalent spellings pass.
  self_test_new_case desktop-sdk-path-trailing-slash
  self_test_add_file desktop/crates/shell/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shell-infrastructure"
version = "0.1.0"
edition = "2021"

[dependencies]
fixture-core = { path = "../../../../sdk/", features = ["cabi"] }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "desktop/crates/shell/infrastructure -> ../../../../sdk/ is sanctioned" 0 "check-boundaries: OK"

  self_test_new_case desktop-sdk-path-dot-prefix
  self_test_add_file desktop/crates/shell/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shell-infrastructure"
version = "0.1.0"
edition = "2021"

[dependencies]
fixture-core = { path = "./../../../../sdk", features = ["cabi"] }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "desktop/crates/shell/infrastructure -> ./../../../../sdk is sanctioned" 0 "check-boundaries: OK"

  self_test_new_case desktop-src-tauri-sdk-path-fails
  self_test_add_file desktop/src-tauri/Cargo.toml <<'EOF'
[package]
name = "desktop-shell"
version = "0.1.0"
edition = "2021"

[dependencies]
fixture-core = { path = "../../sdk", features = ["cabi"] }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "desktop/src-tauri -> ../../sdk fails under S-66 (only workspace root or shell-infrastructure)" 1 "cross-workspace path"

  self_test_new_case desktop-xtask-sdk-path
  self_test_add_file desktop/xtask/Cargo.toml <<'EOF'
[package]
name = "desktop-xtask"
version = "0.1.0"
edition = "2021"

[dependencies]
fixture-core = { path = "../../sdk" }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "desktop/xtask -> ../../sdk still fails" 1 "cross-workspace path"

  self_test_new_case cargo-backend-sdk
  self_test_add_file backend/Cargo.toml <<'EOF'
[package]
name = "backend"
version = "0.1.0"

[dependencies]
fixture-core = { path = "../sdk" }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "backend -> ../sdk still fails" 1 "cross-workspace path"

  # S-65: every crate under */crates/ must be strictly enclosed in {domain, application,
  # infrastructure, presentation}. Flat crates fail; layered crates pass.
  self_test_new_case ddd-flat-crate-fails
  self_test_add_file backend/crates/shared/web/Cargo.toml <<'EOF'
[package]
name = "shared-web"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "flat crate under crates/ fails (S-65)" 1 "not strictly enclosed"

  self_test_new_case ddd-layered-crate-passes
  self_test_add_file contracts/crates/shared/kernel/domain/Cargo.toml <<'EOF'
[package]
name = "shared-kernel-domain"
version = "0.1.0"
EOF
  self_test_add_file backend/crates/shared/web/presentation/Cargo.toml <<'EOF'
[package]
name = "shared-web-presentation"
version = "0.1.0"
EOF
  self_test_add_file backend/Cargo.toml <<'EOF'
[workspace]
members = ["crates/shared/web/presentation"]

[workspace.dependencies]
shared-kernel-domain = { path = "../contracts/crates/shared/kernel/domain" }
EOF
  self_test_seal
  self_test_run "layered crates under crates/ pass (S-65)" 0 ""

  # S-65: strict non-skipping 4-layer dependency edges across */crates/*/{layer}/Cargo.toml.
  self_test_new_case ddd-pres-domain-fails
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies]
orders-domain = { path = "../domain" }
EOF
  self_test_seal
  self_test_run "presentation -> domain fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case ddd-pres-infra-fails
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies]
shared-id-infrastructure = { path = "../../shared/id/infrastructure" }
EOF
  self_test_seal
  self_test_run "presentation -> infrastructure fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case ddd-app-infra-fails
  self_test_add_file sdk/crates/shared/screen/application/Cargo.toml <<'EOF'
[package]
name = "shared-screen-application"
version = "0.1.0"

[dependencies]
shared-serialization-infrastructure.workspace = true
EOF
  self_test_seal
  self_test_run "application -> infrastructure fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case ddd-domain-app-fails
  self_test_add_file backend/crates/orders/domain/Cargo.toml <<'EOF'
[package]
name = "orders-domain"
version = "0.1.0"

[dependencies]
shared-api-application.workspace = true
EOF
  self_test_seal
  self_test_run "domain -> application fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case ddd-infra-pres-fails
  self_test_add_file backend/crates/orders/infrastructure/Cargo.toml <<'EOF'
[package]
name = "orders-infrastructure"
version = "0.1.0"

[dependencies]
shared-serialization-presentation.workspace = true
EOF
  self_test_seal
  self_test_run "infrastructure -> presentation fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  # S-66: zero infrastructure -> presentation exceptions (former llm/gateway wire exceptions fail).
  self_test_new_case ddd-llm-infra-pres-fails
  self_test_add_file backend/crates/shared/llm/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shared-llm-infrastructure"
version = "0.1.0"

[dependencies]
shared-api-presentation.workspace = true
EOF
  self_test_seal
  self_test_run "backend shared-llm-infrastructure -> shared-api-presentation fails (S-66)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case ddd-gateway-infra-pres-fails
  self_test_add_file sdk/crates/shared/gateway/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shared-gateway-infrastructure"
version = "0.1.0"

[dependencies]
shared-api-presentation.workspace = true
EOF
  self_test_seal
  self_test_run "sdk shared-gateway-infrastructure -> shared-api-presentation fails (S-66)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case sdk-other-api-infra-fails
  self_test_add_file sdk/crates/orders/infrastructure/Cargo.toml <<'EOF'
[package]
name = "orders-infrastructure"
version = "0.1.0"

[dependencies]
shared-api-infrastructure.workspace = true
EOF
  self_test_seal
  self_test_run "sdk non-gateway crate -> shared-api-infrastructure fails (S-66)" 1 "wire_crate_importers"

  self_test_new_case ddd-strict-zero-exception-passes
  self_test_add_file backend/crates/shared/llm/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shared-llm-infrastructure"
version = "0.1.0"

[dependencies]
shared-api-infrastructure.workspace = true
shared-serialization-infrastructure.workspace = true
EOF
  self_test_add_file sdk/crates/shared/gateway/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shared-gateway-infrastructure"
version = "0.1.0"

[dependencies]
shared-api-infrastructure.workspace = true
shared-serialization-infrastructure.workspace = true
EOF
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies]
orders-application = { path = "../application" }
shared-api-application.workspace = true
shared-api-presentation.workspace = true
shared-serialization-presentation.workspace = true
EOF
  self_test_add_file desktop/crates/shell/domain/Cargo.toml <<'EOF'
[package]
name = "shell-domain"
version = "0.1.0"

[dependencies]
shared-platform-domain = { path = "../../shared/platform/domain" }
EOF
  self_test_add_file desktop/crates/shell/application/Cargo.toml <<'EOF'
[package]
name = "shell-application"
version = "0.1.0"

[dependencies]
shell-domain = { path = "../domain" }
EOF
  self_test_add_file desktop/crates/shell/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shell-infrastructure"
version = "0.1.0"

[dependencies]
shell-domain = { path = "../domain" }
shared-json-infrastructure = { path = "../../shared/json/infrastructure" }
EOF
  self_test_add_file desktop/crates/shell/presentation/Cargo.toml <<'EOF'
[package]
name = "shell-presentation"
version = "0.1.0"

[dependencies]
shell-application = { path = "../application" }
shared-json-presentation = { path = "../../shared/json/presentation" }
shared-tauri-presentation = { path = "../../shared/tauri/presentation" }
EOF
  self_test_seal
  self_test_run "strict zero-exception S-65/S-66 edges pass across backend, sdk and desktop" 0 ""

  # Hardened S-65/S-66 bypass regressions: desktop workspace-dep confinement, TOML 1.0
  # subtables/comments/quotes/normalization, workspace alias resolution, composition-root/xtask
  # bans, backend wire_crate_importers, and sdk/graphics/desktop extern confinement.
  self_test_new_case desktop-shell-infra-workspace-dep-passes
  self_test_add_file desktop/Cargo.toml <<'EOF'
[workspace]
members = ["crates/shell/infrastructure"]

[workspace.dependencies]
fixture-core = { path = "../sdk", features = ["cabi"] }
EOF
  self_test_add_file desktop/crates/shell/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shell-infrastructure"
version = "0.1.0"

[dependencies]
fixture-core.workspace = true
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[package]
name = "fixture-core"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "desktop/crates/shell/infrastructure using fixture-core.workspace = true passes (S-18/S-66)" 0 "check-boundaries: OK"

  self_test_new_case desktop-src-tauri-workspace-dep-fails
  self_test_add_file desktop/Cargo.toml <<'EOF'
[workspace]
members = ["src-tauri"]

[workspace.dependencies]
fixture-core = { path = "../sdk", features = ["cabi"] }
EOF
  self_test_add_file desktop/src-tauri/Cargo.toml <<'EOF'
[package]
name = "desktop-shell"
version = "0.1.0"

[dependencies]
fixture-core.workspace = true
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[package]
name = "fixture-core"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "desktop/src-tauri using fixture-core.workspace = true fails (S-18/S-66)" 1 "cross-workspace path"

  self_test_new_case desktop-shell-pres-workspace-dep-fails
  self_test_add_file desktop/Cargo.toml <<'EOF'
[workspace]
members = ["crates/shell/presentation"]

[workspace.dependencies]
fixture-core = { path = "../sdk", features = ["cabi"] }
EOF
  self_test_add_file desktop/crates/shell/presentation/Cargo.toml <<'EOF'
[package]
name = "shell-presentation"
version = "0.1.0"

[dependencies]
fixture-core.workspace = true
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[package]
name = "fixture-core"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "desktop/crates/shell/presentation using fixture-core.workspace = true fails (S-18/S-66)" 1 "cross-workspace path"

  self_test_new_case cargo-subtable-path-fails
  self_test_add_file backend/Cargo.toml <<'EOF'
[package]
name = "fixture-backend"
version = "0.1.0"

[dependencies.fixture-core]
path = "../sdk"
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "[dependencies.fixture-core] subtable cross-workspace path fails" 1 "cross-workspace path"

  self_test_new_case cargo-header-comment-path-fails
  self_test_add_file backend/Cargo.toml <<'EOF'
[package]
name = "fixture-backend"
version = "0.1.0"

[dependencies] # local override
fixture-core = { path = "../sdk" }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "[dependencies] # comment cross-workspace path fails" 1 "cross-workspace path"

  self_test_one_file backend/crates/orders/domain/Cargo.toml "a BOM preserves a forbidden first dependency section" 1 \
    "forbidden S-65/S-66 layer edge" < <(printf '\357\273\277[dependencies]\norders-infrastructure = { path = "../infrastructure" }\n')
  self_test_one_file backend/crates/orders/application/Cargo.toml "a BOM preserves an allowed first dependency section" 0 \
    "check-boundaries: OK" < <(printf '\357\273\277[dependencies]\norders-domain = { path = "../domain" }\n')

  self_test_new_case cargo-patch-cross-workspace-fails
  self_test_add_file backend/Cargo.toml <<'EOF'
[package]
name = "fixture-backend"
version = "0.1.0"

[patch.crates-io]
fixture-core = { path = "../sdk" }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "[patch.crates-io] cross-workspace path fails" 1 "cross-workspace path"

  self_test_new_case ddd-target-subtable-fails
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[target.'cfg(all())'.dependencies.orders-domain]
path = "../domain/."
EOF
  self_test_seal
  self_test_run "[target.'cfg(all())'.dependencies.orders-domain] fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case ddd-spaced-header-single-quote-pkg-fails
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[ dependencies ] # spaced header
sneaky = { package = 'orders-domain', version = '0.1.0' }
EOF
  self_test_seal
  self_test_run "[ dependencies ] with single-quoted package = 'orders-domain' fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case ddd-workspace-alias-fails
  self_test_add_file backend/Cargo.toml <<'EOF'
[workspace]
members = ["crates/orders/domain", "crates/orders/presentation"]

[workspace.dependencies]
my_dom = { package = "orders-domain", path = "crates/orders/domain" }
EOF
  self_test_add_file backend/crates/orders/domain/Cargo.toml <<'EOF'
[package]
name = "orders-domain"
version = "0.1.0"
EOF
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies]
my_dom.workspace = true
EOF
  self_test_seal
  self_test_run "workspace alias my_dom.workspace = true resolving to orders-domain fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case ddd-workspace-inheritance
  self_test_add_file backend/Cargo.toml <<'EOF'
[workspace.dependencies]
helper = { package = "orders-infrastructure", path = "crates/orders/infrastructure" }
model = { package = "orders-domain", path = "crates/orders/domain" }
EOF
  self_test_add_file backend/crates/orders/application/Cargo.toml <<'EOF'
[dependencies]
helper = { workspace = true, package = "orders-domain", path = "../domain" }
EOF
  self_test_seal
  self_test_run "member fields cannot redirect an inherited layer edge" 1 "forbidden S-65/S-66 layer edge"
  self_test_add_file backend/crates/orders/application/Cargo.toml <<'EOF'
["depe\x6edencies"]
helper.workspace = true
EOF
  self_test_seal
  self_test_run "a hexadecimal escape in a dependency header preserves the layer edge" 1 "forbidden S-65/S-66 layer edge"
  self_test_add_file backend/crates/orders/application/Cargo.toml <<'EOF'
["depe\x6Edencies"]
model = { workspace = true, package = "orders-infrastructure", path = "../infrastructure" }
EOF
  self_test_seal
  self_test_run "an inherited domain edge remains allowed with a hexadecimal header" 0 "check-boundaries: OK"
  for section in build_dependencies 'target."cfg(unix)".build_dependencies'; do
    self_test_add_file backend/crates/orders/application/Cargo.toml <<EOF
[package]
name = "orders-application"
edition = "2021"
[$section]
helper.workspace = true
EOF
    self_test_seal
    self_test_run "legacy [$section] preserves inherited layer edges" 1 "forbidden S-65/S-66 layer edge"
  done

  self_test_new_case ddd-crates-root-manifest-fails
  self_test_add_file backend/crates/Cargo.toml <<'EOF'
[package]
name = "stray-crates-root"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "backend/crates/Cargo.toml directly inside crates/ fails (S-65)" 1 "not strictly enclosed"

  self_test_new_case ddd-bare-layer-manifest-fails
  self_test_add_file backend/crates/domain/Cargo.toml <<'EOF'
[package]
name = "bare-domain"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "backend/crates/domain/Cargo.toml without module segment fails (S-65)" 1 "not strictly enclosed"

  # m2: only a basename Cargo.toml is a manifest; a file that merely ends in Cargo.toml is no
  # manifest and its dependencies are never parsed.
  self_test_one_file backend/reference-Cargo.toml \
    "a file whose name merely ends in Cargo.toml is not a manifest" 0 "check-boundaries: OK" <<'EOF'
[dependencies]
foo = { path = "../sdk" }
EOF

  self_test_new_case ddd-build-dep-fails-dev-dep-passes
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[build-dependencies]
orders-domain = { path = "../domain" }
EOF
  self_test_seal
  self_test_run "[build-dependencies] presentation -> domain fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case ddd-dev-dep-excluded-passes
  self_test_add_file graphics/crates/graphics/domain/Cargo.toml <<'EOF'
[package]
name = "graphics-domain"
version = "0.1.0"

[dev-dependencies]
shared-testing-infrastructure = { path = "../../shared/testing/infrastructure" }
EOF
  self_test_add_file graphics/crates/shared/testing/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shared-testing-infrastructure"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "[dev-dependencies] graphics-domain -> shared-testing-infrastructure passes" 0 "check-boundaries: OK"

  self_test_new_case ddd-comp-root-dep-fails
  self_test_add_file backend/Cargo.toml <<'EOF'
[package]
name = "fixture-backend"
version = "0.1.0"

[workspace]
members = ["crates/orders/domain", "xtask"]
EOF
  self_test_add_file backend/xtask/Cargo.toml <<'EOF'
[package]
name = "xtask"
version = "0.1.0"
EOF
  self_test_add_file backend/crates/orders/domain/Cargo.toml <<'EOF'
[package]
name = "orders-domain"
version = "0.1.0"

[dependencies]
fixture-backend = { path = "../../.." }
EOF
  self_test_seal
  self_test_run "crate under crates/ depending on workspace composition root fails (S-65/S-66)" 1 "workspace composition root"

  self_test_new_case ddd-commented-dep-no-false-positive
  self_test_add_file sdk/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies]
# shared-api-presentation.workspace = true
# orders-domain = { path = "../domain" }
EOF
  self_test_seal
  self_test_run "commented-out forbidden deps do not false-positive" 0 "check-boundaries: OK"

  self_test_new_case sdk-pres-subtable-api-pres-fails
  self_test_add_file sdk/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies.shared-api-presentation]
workspace = true
EOF
  self_test_seal
  self_test_run "sdk/crates/orders/presentation [dependencies.shared-api-presentation] fails (S-66)" 1 "wire_crate_importers"

  # A dependency row names its manifest by number, so a tab in a crate directory keeps every field.
  local tab_crate=$'sdk/crates/or\tders/domain'
  self_test_new_case sdk-domain-tab-directory-api-pres-fails
  self_test_add_file "$tab_crate/Cargo.toml" <<'EOF'
[package]
name = "orders-domain"
version = "0.1.0"

[dependencies]
shared-api-presentation = { path = "../../../../contracts/crates/shared/api/presentation" }
EOF
  self_test_seal
  self_test_run "a crate directory holding a tab keeps its shared-api-presentation dependency (S-66)" 1 \
    "$tab_crate/Cargo.toml:6: sdk manifest references shared-api-presentation"

  self_test_new_case sdk-pres-workspace-alias-api-pres-fails
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = ["crates/orders/presentation"]

[workspace.dependencies]
wire_in = { path = "../contracts/crates/shared/api/presentation" }
EOF
  self_test_add_file sdk/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies]
wire_in.workspace = true
EOF
  self_test_add_file contracts/crates/shared/api/presentation/Cargo.toml <<'EOF'
[package]
name = "shared-api-presentation"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "sdk/crates/orders/presentation workspace alias wire_in -> shared-api-presentation fails (S-66)" 1 "wire_crate_importers"

  self_test_new_case backend-other-infra-api-infra-fails
  self_test_add_file backend/crates/orders/infrastructure/Cargo.toml <<'EOF'
[package]
name = "orders-infrastructure"
version = "0.1.0"

[dependencies]
shared-api-infrastructure.workspace = true
EOF
  self_test_seal
  self_test_run "backend non-llm crate -> shared-api-infrastructure fails (S-66)" 1 "wire_crate_importers"

  self_test_new_case backend-xtask-api-infra-passes
  self_test_add_file backend/xtask/Cargo.toml <<'EOF'
[package]
name = "xtask"
version = "0.1.0"

[dependencies]
shared-api-infrastructure.workspace = true
EOF
  self_test_seal
  self_test_run "backend/xtask -> shared-api-infrastructure passes (S-66)" 0 "check-boundaries: OK"

  # Force a read failure even when the suite runs with permission to read mode 000.
  cat > "$TMP/read-error.bash" <<'EOF'
awk() {
  if [ "${!#}" = "$FAIL_READ_PATH" ]; then
    printf 'cannot open %s\n' "$FAIL_READ_PATH" >&2
    return 2
  fi
  command awk "$@"
}
EOF
  local unreadable
  for unreadable in sdk/src/lib.rs android/app/build.gradle.kts android/sdk/runtime/build.gradle.kts \
      web/apps/app/src/index.ts web/apps/app/vite.config.ts web/apps/app/tsconfig.json; do
    self_test_new_case "read-error-$ST_CASES"
    self_test_add_file "$unreadable" </dev/null
    self_test_seal
    BASH_ENV="$TMP/read-error.bash" FAIL_READ_PATH="$unreadable" \
      self_test_run "a scanner failure reading $unreadable stops the check" 2 "cannot open $unreadable"
  done

  self_test_new_case missing-tracked-source
  self_test_add_file sdk/src/lib.rs </dev/null
  self_test_seal
  rm "$ST_CASE/sdk/src/lib.rs"
  self_test_run "a missing tracked source fails even if skipped by the lexer" 1 "cannot read tracked file"

  self_test_one_file graphics/crates/vulkan/infrastructure/src/bad.rs "a BOM cannot hide a system export" 1 \
    "graphics_exports" < <(printf '\357\273\277extern "system" fn f() {}\n')
  self_test_one_file sdk/crates/orders/infrastructure/src/lib.rs "a BOM cannot hide a C import" 1 \
    "extern_c_imports" < <(printf '\357\273\277extern "C" { fn f(); }\n')

  self_test_new_case sdk-extern-export-name-c-unwind-fails
  self_test_add_file sdk/crates/orders/domain/src/lib.rs <<'EOF'
#[unsafe(export_name = "bad_export")]
pub unsafe extern "C-unwind" fn bad_export() {}
EOF
  self_test_seal
  self_test_run "sdk export_name + extern C-unwind outside shared-cabi-presentation fails" 1 "extern_c_exports"

  self_test_new_case sdk-extern-bare-import-fails
  self_test_add_file sdk/crates/orders/infrastructure/src/lib.rs <<'EOF'
extern "C" {
    fn sneaky();
}
EOF
  self_test_seal
  self_test_run "sdk bare extern \"C\" import block outside shared-native-infrastructure fails" 1 "extern_c_imports"

  self_test_new_case graphics-extern-c-fails
  self_test_add_file graphics/android-cdylib/src/lib.rs <<'EOF'
pub extern "C" fn bad_symbol() {}
EOF
  self_test_seal
  self_test_run "graphics/ extern \"C\" fails everywhere (graphics_exports)" 1 "graphics_exports"

  self_test_new_case graphics-extern-system-outside-fails
  self_test_add_file graphics/crates/vulkan/infrastructure/src/bad.rs <<'EOF'
pub extern "system" fn bad_jni() -> i32 { 0 }
EOF
  self_test_seal
  self_test_run "graphics/ extern \"system\" outside android/presentation/src/exports & android-cdylib fails" 1 "graphics_exports"

  self_test_new_case graphics-extern-system-allowed-passes
  self_test_add_file graphics/android-cdylib/src/jni_onload.rs <<'EOF'
#[unsafe(no_mangle)]
pub unsafe extern "system" fn JNI_OnLoad(vm: *mut c_void, reserved: *mut c_void) -> i32 { 0 }
EOF
  self_test_add_file graphics/crates/android/presentation/src/exports/frame.rs <<'EOF'
extern "system" fn native_frame() -> i32 { 0 }
EOF
  self_test_seal
  self_test_run "JNI_OnLoad and a private registered native are allowed" 0 "check-boundaries: OK"

  self_test_one_file graphics/android-cdylib/src/jni_onload.rs "a second graphics export fails" 1 "graphics_exports" <<'EOF'
#[unsafe(no_mangle)]
pub unsafe extern "system" fn JNI_OnLoad(vm: *mut c_void, reserved: *mut c_void) -> i32 { 0 }
#[unsafe(no_mangle)]
pub unsafe extern "system" fn additional_export() {}
EOF
  self_test_one_file graphics/android-cdylib/src/lib.rs "a system import in the composition root fails" 1 "graphics_exports" <<'EOF'
unsafe extern "system" { fn foreign(); }
EOF
  self_test_one_file graphics/crates/android/presentation/src/exports/frame.rs "a public registered native fails" 1 "graphics_exports" <<'EOF'
pub
unsafe extern "system" fn native_frame() {}
EOF
  self_test_one_file graphics/crates/android/presentation/src/exports/frame.rs "a renamed private export fails" 1 "graphics_exports" <<'EOF'
#[cfg_attr(unix, unsafe(export_name = "extra"))]
unsafe extern "system" fn native_frame() {}
EOF
  self_test_one_file graphics/crates/vulkan/infrastructure/src/vk/debug.rs "the feature gate permits only debug_callback" 1 "graphics_exports" <<'EOF'
#[cfg(feature = "debug-validation")]
unsafe extern "system" fn other_callback() {}
EOF
  self_test_one_file graphics/crates/vulkan/infrastructure/src/vk/debug.rs "a Unicode suffix changes the callback name" 1 "graphics_exports" <<'EOF'
#[cfg(feature = "debug-validation")]
unsafe extern "system" fn debug_callback外() {}
EOF

  self_test_new_case desktop-extern-c-outside-core-fails
  self_test_add_file desktop/crates/shell/presentation/src/commands/bad.rs <<'EOF'
unsafe extern "C" {
    fn forbidden_call();
}
EOF
  self_test_seal
  self_test_run "desktop extern \"C\" block outside shell/infrastructure/src/core/ fails (S-66)" 1 "extern_c_imports"

  self_test_new_case desktop-extern-c-in-core-passes
  self_test_add_file desktop/crates/shell/infrastructure/src/core/adapter.rs <<'EOF'
unsafe extern "C" {
    fn fixture_abi_version() -> u32;
}
EOF
  self_test_seal
  self_test_run "desktop/crates/shell/infrastructure/src/core/adapter.rs extern \"C\" block passes" 0 "check-boundaries: OK"

  # Hardened edge cases: normalize_path single-segment .., TOML multiline strings
  # (incl. 4-/5-quote closings), root/[target]/[patch]/[workspace] dotted & inline tables,
  # sdk/Cargo.toml [workspace.dependencies] shared-api-presentation ban, bare extern {/fn,
  # wrapped extern "C"\nfn, and extern crate non-false-positive.
  norm_got="$(normalize_path "/workspace/backend/../../sdk")"
  if [ "$norm_got" = "/sdk" ]; then
    self_test_record "normalize_path climbs past single-segment path (/workspace/backend/../../sdk -> /sdk)" 0 "" "$norm_got" 0
  else
    self_test_record "normalize_path climbs past single-segment path (/workspace/backend/../../sdk -> /sdk)" 0 "/sdk" "$norm_got" 1
  fi

  self_test_new_case cargo-multiline-str-brace-not-eaten
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"
description = """
Handles { formatting and "quotes""""

[dependencies]
orders-domain = { path = "../domain" }
EOF
  self_test_seal
  self_test_run "multiline string with { and 4-quote close does not hide later [dependencies]" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case cargo-multiline-str-5quote-not-eaten
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"
description = '''
Ends with '' '''''

[dependencies]
orders-domain = { path = "../domain" }
EOF
  self_test_seal
  self_test_run "multiline literal string with 5-quote close does not hide later [dependencies]" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case cargo-multiline-str-fake-deps-passes
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"
description = """
[dependencies]
orders-domain = { path = "../domain" }
"""
EOF
  self_test_seal
  self_test_run "fake [dependencies] inside multiline description string does not false-positive" 0 "check-boundaries: OK"

  self_test_new_case cargo-root-dotted-dep-fails
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
dependencies.orders-domain.path = "../domain"

[package]
name = "orders-presentation"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "root-level dotted dependencies.orders-domain.path fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case cargo-root-inline-dep-table-fails
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
dependencies = { orders-domain = { path = "../domain" } }

[package]
name = "orders-presentation"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "root-level inline dependencies = { ... } fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case cargo-target-section-dotted-fails
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[target]
'cfg(all())'.dependencies.orders-domain.path = "../domain"
EOF
  self_test_seal
  self_test_run "[target] section dotted 'cfg(all())'.dependencies.orders-domain.path fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case cargo-patch-section-dotted-fails
  self_test_add_file backend/Cargo.toml <<'EOF'
[package]
name = "fixture-backend"
version = "0.1.0"

[patch]
crates-io.fixture-core.path = "../sdk"
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "[patch] section dotted crates-io.fixture-core.path fails" 1 "cross-workspace path"

  self_test_new_case cargo-workspace-inline-deps-alias-fails
  self_test_add_file backend/Cargo.toml <<'EOF'
[workspace]
members = ["crates/orders/domain", "crates/orders/presentation"]
dependencies = { my_dom = { package = "orders-domain", path = "crates/orders/domain" } }
EOF
  self_test_add_file backend/crates/orders/domain/Cargo.toml <<'EOF'
[package]
name = "orders-domain"
version = "0.1.0"
EOF
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies]
my_dom.workspace = true
EOF
  self_test_seal
  self_test_run "[workspace] inline dependencies = { ... } resolves workspace alias (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case sdk-workspace-deps-api-pres-fails
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []

[workspace.dependencies]
shared-api-presentation = { path = "../contracts/crates/shared/api/presentation" }
EOF
  self_test_add_file contracts/crates/shared/api/presentation/Cargo.toml <<'EOF'
[package]
name = "shared-api-presentation"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "sdk/Cargo.toml [workspace.dependencies] shared-api-presentation fails (S-66)" 1 "wire_crate_importers"

  self_test_new_case sdk-cabi-wrapped-extern-fn-passes
  self_test_add_file sdk/crates/shared/cabi/presentation/src/exports.rs <<'EOF'
#[unsafe(no_mangle)]
pub unsafe extern "C"
fn wrapped_sig() {}
EOF
  self_test_seal
  self_test_run "wrapped extern \"C\"\\nfn in shared-cabi-presentation does not false-positive" 0 "check-boundaries: OK"

  self_test_new_case sdk-bare-default-abi-import-fails
  self_test_add_file sdk/crates/orders/infrastructure/src/lib.rs <<'EOF'
unsafe extern {
    fn sneaky();
}
EOF
  self_test_seal
  self_test_run "sdk bare default-ABI unsafe extern { fails" 1 "extern_c_imports"

  self_test_new_case sdk-bare-default-abi-export-fails
  self_test_add_file sdk/crates/orders/domain/src/lib.rs <<'EOF'
#[unsafe(no_mangle)]
pub unsafe extern fn sneaky() {}
EOF
  self_test_seal
  self_test_run "sdk bare default-ABI no_mangle extern fn fails" 1 "extern_c_exports"

  self_test_new_case desktop-wrapped-extern-import-fails
  self_test_add_file desktop/crates/shell/presentation/src/commands/bad.rs <<'EOF'
unsafe extern "C"
{
    fn sneaky();
}
EOF
  self_test_seal
  self_test_run "desktop wrapped unsafe extern \"C\"\\n{ outside core/ fails" 1 "extern_c_imports"

  self_test_new_case extern-crate-passes-everywhere
  self_test_add_file sdk/crates/orders/domain/src/lib.rs <<'EOF'
extern crate alloc;
EOF
  self_test_add_file graphics/crates/graphics/domain/src/lib.rs <<'EOF'
extern crate alloc;
EOF
  self_test_add_file desktop/crates/shell/domain/src/lib.rs <<'EOF'
extern crate alloc;
EOF
  self_test_seal
  self_test_run "extern crate alloc does not false-positive in sdk/, graphics/ or desktop/" 0 "check-boundaries: OK"

  # X-19: the configuration name, not the word "test" on the line.
  self_test_new_case gradle-main-testing
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:testing")
include(":app")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(project(":sdk:kernel"))
}
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "app main implementation(:sdk:testing) fails" 1 "test-only sdk project"

  for st_variant in app core/common feature/search wear wear/core/common; do
    self_test_one_file "android/$st_variant/build.gradle.kts" "$st_variant tests reject :sdk:testing" 1 \
      "use :sdk:testing-android" <<'EOF'
dependencies { testImplementation(project(":sdk:testing")) }
EOF
    self_test_one_file "android/$st_variant/build.gradle.kts" "$st_variant tests accept :sdk:testing-android" 0 \
      "check-boundaries: OK" <<'EOF'
dependencies {
    testImplementation(project(":sdk:testing-android"))
    androidTestImplementation(project(":sdk:testing-android"))
}
EOF
  done

  self_test_new_case gradle-core-testing-main
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":core:common")
include(":core:testing")
EOF
  self_test_add_file android/core/common/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":core:testing"))
}
EOF
  self_test_seal
  self_test_run "a non-test :core:testing declaration fails" 1 ":core:testing is declared by a non-test"

  self_test_new_case gradle-core-testing-test
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":core:common")
include(":core:testing")
EOF
  self_test_add_file android/core/common/build.gradle.kts <<'EOF'
dependencies {
    testImplementation(project(":core:testing"))
}
EOF
  self_test_seal
  self_test_run "a test :core:testing declaration passes" 0 "check-boundaries: OK"

  # SF-2: a configuration on its own line is carried to the project(...) call.
  self_test_new_case gradle-multiline-test-scope
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:testing-android")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    testImplementation(
        project(":sdk:testing-android")
    )
}
EOF
  self_test_seal
  self_test_run "a multi-line test configuration keeps its test scope" 0 "check-boundaries: OK"

  self_test_new_case gradle-multiline-add-test
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:testing-android")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    add("testImplementation",
        project(":sdk:testing-android"))
}
EOF
  self_test_seal
  self_test_run "a multi-line add(\"testImplementation\", ...) keeps its test scope" 0 \
    "check-boundaries: OK"

  # SF-6: add( on one line and its configuration name on the next.
  self_test_new_case gradle-add-config-next-line
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:testing-android")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    add(
        "testImplementation",
        project(":sdk:testing-android")
    )
}
EOF
  self_test_seal
  self_test_run "a multi-line add( with its configuration on the next line is test scope" 0 \
    "check-boundaries: OK"

  self_test_new_case gradle-multiline-main-testing
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:testing")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(
        project(":sdk:testing")
    )
}
EOF
  self_test_seal
  self_test_run "a multi-line main configuration stays main scope" 1 "test-only sdk project"

  self_test_new_case gradle-multiline-core-testing-exception
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:testing-android")
include(":core:testing")
EOF
  self_test_add_file android/core/testing/build.gradle.kts <<'EOF'
dependencies {
    api(
        project(":sdk:testing-android")
    )
}
EOF
  self_test_seal
  self_test_run "a multi-line api(...) keeps the :core:testing exception" 0 \
    "check-boundaries: OK"

  self_test_new_case gradle-multiline-runtime-api
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:billing:api")
include(":app")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(
        project(":sdk:billing:api")
    )
}
EOF
  self_test_add_file android/sdk/billing/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:runtime"))
    implementation(project(":sdk:billing:api"))
}
EOF
  self_test_seal
  self_test_run "a multi-line runtime api(...) is in the public set" 0 "check-boundaries: OK"

  self_test_one_file android/sdk/runtime/build.gradle.kts \
    "runtime cannot expose a shared capability API other than common" 1 \
    "may not expose internal project :sdk:shared:billing:api" \
    <<< 'dependencies { api(project(":sdk:shared:billing:api")) }'

  # SF-4: project(path = ...) and more than one project(...) on a line.
  self_test_new_case gradle-project-path-arg
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:testing")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(path = ":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "project(path = ...) is checked" 1 "test-only sdk project"

  self_test_new_case gradle-two-projects-one-line
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:ffi:infrastructure"), project(":sdk:runtime"))
}
EOF
  self_test_seal
  self_test_run "every project(...) on a line is checked" 1 "not a public sdk project"

  self_test_new_case gradle-two-projects-bad-second
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:runtime"), project(":sdk:shared:ffi:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "the second project(...) on a line is checked too" 1 \
    "not a public sdk project"

  self_test_one_file android/app/build.gradle.kts "backticked project calls are checked" 1 \
    ":sdk:agent:domain is not a public sdk project" <<'EOF'
dependencies { implementation(this.`project`(":sdk:agent:domain")) }
EOF
  self_test_one_file android/app/build.gradle.kts "a nested comment cannot hide the next declaration" 1 \
    ":sdk:agent:domain is not a public sdk project" <<'EOF'
dependencies {
    /* outer /* inner */ // still in the block */ implementation(project(":sdk:agent:domain"))
}
EOF
  self_test_one_file android/app/build.gradle.kts "a nested comment cannot introduce a dependency" 0 \
    "check-boundaries: OK" <<'EOF'
dependencies {
    /* outer /* inner */
       implementation(project(":sdk:agent:domain")) */
    `testImplementation`(`project`(":sdk:testing-android"))
}
EOF
  self_test_one_file android/app/build.gradle.kts "a conditional project path is not a literal" 1 \
    "cannot derive the project(...) target" <<'EOF'
dependencies { implementation(project(if (false) ":sdk:kernel" else ":sdk:agent:domain")) }
EOF
  self_test_one_file android/app/build.gradle.kts "a local path cannot hide the result of run" 1 \
    "cannot derive the project(...) target" <<'EOF'
dependencies {
    implementation(project(path = run {
        val note = ":sdk:kernel"
        ":sdk:agent:domain"
    }))
}
EOF

  local path_arg
  for path_arg in '":sdk" + ":agent:domain"' 'candidate ?: ":sdk:kernel"' \
      'path = ":sdk:$module:api"' 'mapOf("path" to (fallback ?: ":sdk:kernel"))'; do
    self_test_one_file android/app/build.gradle.kts "a computed project path fails closed ($path_arg)" 1 \
      "cannot derive the project(...) target" <<EOF
dependencies { implementation(project($path_arg)) }
EOF
  done
  self_test_new_case gradle-static-paths
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies { api(project(":sdk:kernel")) }
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(configuration = "default", path = ":sdk:kernel",))
    implementation(project((":sdk:kernel")))
    implementation(project(path = ((":sdk:kernel")), configuration = variant))
    implementation(project(configuration = variant, path = ":sdk:runtime"))
    implementation(project(mapOf("path" to ":sdk:runtime", "configuration" to "default")))
}
EOF
  self_test_seal
  self_test_run "static named and map project paths are accepted" 0 "check-boundaries: OK"

  self_test_one_file android/app/build.gradle.kts "grouping cannot hide a computed path" 1 \
    "cannot derive the project(...) target" <<'EOF'
dependencies { implementation(project((":sdk:kernel") + suffix)) }
EOF

  self_test_new_case runtime-local-string
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(project(run { val unused = ":sdk:agent:api"; ":sdk:kernel" }))
}
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies { implementation(project(":sdk:agent:api")) }
EOF
  self_test_seal
  self_test_run "an unused runtime string cannot make a project public" 1 \
    ":sdk:agent:api is not a public sdk project"

  # MF-4: a configuration the scanner cannot derive is main scope and is still checked,
  # never dropped. "?" is the non-empty sentinel that keeps the field from collapsing.
  self_test_new_case gradle-underivable-add-config
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
include(":app")
EOF
  self_test_add_file android/sdk/shared/ffi/infrastructure/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    val dep = "implementation"
    add(dep, project(":sdk:shared:ffi:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "add(<var>, project(...)) is checked as main scope" 1 \
    "not a public sdk project"

  self_test_new_case gradle-comment-after-opening-paren
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
include(":app")
EOF
  self_test_add_file android/sdk/shared/ffi/infrastructure/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation( // note
        project(":sdk:shared:ffi:infrastructure")
    )
}
EOF
  self_test_seal
  self_test_run "implementation( // note keeps its main scope" 1 "not a public sdk project"

  self_test_new_case gradle-comment-after-api-paren
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:billing:api")
include(":app")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api( // public surface
        project(":sdk:billing:api")
    )
}
EOF
  self_test_add_file android/sdk/billing/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:runtime"))
    implementation(project(":sdk:billing:api"))
}
EOF
  self_test_seal
  self_test_run "api( // note still adds :sdk:billing:api to the public set" 0 "check-boundaries: OK"

  self_test_new_case gradle-underivable-project-target
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(projectPath))
}
EOF
  self_test_seal
  self_test_run "a non-literal project target fails closed" 1 \
    "cannot derive the project(...) target"

  # SF-7: project(...) with its argument on a later line is buffered and checked.
  self_test_new_case gradle-project-across-lines
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
include(":app")
EOF
  self_test_add_file android/sdk/shared/ffi/infrastructure/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(
        project(
            ":sdk:shared:ffi:infrastructure"
        )
    )
}
EOF
  self_test_seal
  self_test_run "a project(...) call across lines is checked" 1 "not a public sdk project"

  self_test_new_case gradle-unclosed-project
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    project(
        ":sdk:shared:ffi:infrastructure"
EOF
  self_test_seal
  self_test_run "an unclosed project(...) call fails closed" 1 "cannot parse project(...)"

  # X-18: the public :sdk:* set comes from :sdk:runtime, not a fixed case.
  self_test_new_case gradle-unlisted-sdk
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:billing:api")
include(":app")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(project(":sdk:kernel"))
}
EOF
  self_test_add_file android/sdk/billing/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:billing:api"))
}
EOF
  self_test_seal
  self_test_run "an unlisted :sdk:billing:api used by the app fails" 1 "not a public sdk project"

  self_test_new_case gradle-private-feature
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:agent:api")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies { implementation(project(":sdk:agent:api")) }
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies { implementation(project(":sdk:agent:api")) }
EOF
  self_test_seal
  self_test_run "runtime implementation leaves an included feature private" 1 "not a public sdk project"

  self_test_new_case gradle-public-sdk
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:agent:api")
include(":sdk:device:api")
include(":sdk:shared:common:api")
include(":app")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(project(":sdk:kernel"))
    api(project(":sdk:agent:api"))
    api(project(":sdk:device:api"))
    api(project(":sdk:shared:common:api"))
}
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/sdk/device/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:runtime"))
    implementation(project(":sdk:kernel"))
    implementation(project(":sdk:agent:api"))
    implementation(project(":sdk:device:api"))
    implementation(project(":sdk:shared:common:api"))
}
EOF
  self_test_seal
  self_test_run "runtime api(...) and :sdk:*:api projects are public" 0 "check-boundaries: OK"

  # N-7: only the moduleLayers keys expand to public :sdk:{module}:api projects, not every
  # path the :sdk:*:* pattern would match.
  self_test_new_case gradle-module-layers-api
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers: Map<String, List<String>> = mapOf(
    "agent" to listOf("domain", "api"),
)
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:runtime"))
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a moduleLayers api project is public" 0 "check-boundaries: OK"

  self_test_new_case gradle-module-layers-stray-api
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers: Map<String, List<String>> = mapOf(
    "agent" to listOf("domain", "api"),
)
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/sdk/ghost/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api ghost
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:ghost:api"))
}
EOF
  self_test_seal
  self_test_run "a stray :sdk:ghost:api is not public through the wildcard include" 1 \
    "not a public sdk project"

  # m3 / m4: Gradle accepts blanks inside include( ... ), and the settings scan reads the file
  # in the C locale, so a non-UTF-8 byte in a comment cannot abort the moduleLayers expansion.
  self_test_new_case gradle-module-layers-api-whitespace
  self_test_add_file android/settings.gradle.kts < <(printf 'include(":sdk:kernel")\ninclude(":sdk:runtime")\n// caf\351\nval moduleLayers: Map<String, List<String>> = mapOf(\n    "agent" to listOf("domain", "api"),\n)\nmoduleLayers.forEach { (module, layers) ->\n    layers.forEach { layer -> include( ":sdk:$module:$layer" ) }\n}\ninclude(":app")\n')
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:runtime"))
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a moduleLayers include with blanks and a non-UTF-8 comment is public" 0 \
    "check-boundaries: OK"

  # A commented-out moduleLayers entry never expands, and a multi-line template
  # include(...) still expands the live entries.
  self_test_new_case gradle-module-layers-commented-entry
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers: Map<String, List<String>> = mapOf(
    "agent" to listOf("domain", "api"),
    // "ghost" to listOf("api"),
    /* "phantom" to listOf("api"), */
)
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/ghost/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api ghost
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:ghost:api"))
}
EOF
  self_test_seal
  self_test_run "a commented-out moduleLayers entry is not public" 1 \
    "not a public sdk project"

  self_test_new_case gradle-module-layers-multiline-include
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers: Map<String, List<String>> = mapOf(
    "agent"
        to listOf(
            "domain", "api"
        ),
)
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer ->
        include(
            ":sdk:$module:$layer"
        )
    }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a multi-line moduleLayers entry and template include is public" 0 \
    "check-boundaries: OK"

  # An include(...) spelled inside an ordinary Kotlin string literal is text, not a call: it
  # never expands moduleLayers, so the app's :sdk:agent:api stays non-public.
  self_test_new_case gradle-module-layers-include-in-string
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers: Map<String, List<String>> = mapOf(
    "agent" to listOf("domain", "api"),
)
val note = "include(':sdk:$module:$layer')"
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "an include(...) inside a string literal never expands moduleLayers" 1 \
    "not a public sdk project"

  # M1: a "${...}" interpolation may hold a nested string whose text spells an include(...);
  # that text is never code, so neither its literal path nor its template expands.
  self_test_new_case gradle-module-layers-nested-interpolation
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers: Map<String, List<String>> = mapOf(
    "agent" to listOf("domain", "api"),
)
val note = "${listOf("include(':sdk:agent:api')", "include(':sdk:$module:$layer')").first()}"
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:runtime"))
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "an include(...) inside a nested \${...} string is never code" 1 \
    "not a public sdk project"

  # A multi-dollar raw string ($$"""...""") interpolates only after two dollar signs, so a
  # single ${...} inside it is literal text and its include(...) never runs.
  self_test_new_case gradle-multi-dollar-string-include
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val note = $$"""${include(":sdk:agent:api")}"""
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "an include(...) in a \$\$ raw string's single-\$ text is never code" 1 \
    "not a public sdk project"

  # A backticked identifier is atomic: its } never closes the interpolation around it, so
  # the string text after the interpolation stays text.
  self_test_new_case gradle-backticked-brace-interpolation
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val note = "${`a}b`}include(\":sdk:agent:api\")"
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a backticked } never exposes string text after an interpolation" 1 \
    "not a public sdk project"

  # The same atomicity at top level: a " inside backticks never opens a string, so the
  # live include(...) after it stays live.
  self_test_new_case gradle-backticked-quote-then-include
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val `a"b` = 1
include(":sdk:agent:api")
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a backticked quote never hides a live include" 0 "check-boundaries: OK"

  # Comments are blanked before matching, so a block comment between include and its (
  # hides neither a literal include nor the live template include.
  self_test_new_case gradle-include-block-comment-literal
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include /* public SDK */ (":sdk:agent:api")
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a block comment between include and ( keeps a literal include public" 0 \
    "check-boundaries: OK"

  self_test_new_case gradle-include-block-comment-template
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers: Map<String, List<String>> = mapOf(
    "agent" to listOf("domain", "api"),
)
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include /* template */ (":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a block comment between include and ( keeps a template include public" 0 \
    "check-boundaries: OK"

  # Only the top-level moduleLayers map expands: a function-local map, even written
  # first, never decides which :sdk:*:api projects are public.
  self_test_new_case gradle-module-layers-function-local
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
fun helper() {
    val moduleLayers = mapOf("agent" to listOf("api"))
}
val moduleLayers = mapOf("agent" to listOf("domain"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a function-local moduleLayers map never expands" 1 \
    "not a public sdk project"

  # A multi-dollar raw string interpolates only after its full prefix count, so the
  # single-dollar names in this include are literal text and never expand the map.
  self_test_new_case gradle-module-layers-multi-dollar-literal
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers = mapOf("agent" to listOf("domain", "api"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include($$""":sdk:$module:$layer""") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a multi-dollar include with single-dollar text never expands" 1 \
    "not a public sdk project"

  # The same include with the full two-dollar prefix on each name does interpolate,
  # so the map entry expands exactly as the plain template does.
  self_test_new_case gradle-module-layers-multi-dollar-template
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers = mapOf("agent" to listOf("domain", "api"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include($$""":sdk:$$module:$$layer""") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a multi-dollar include with two-dollar names expands" 0 \
    "check-boundaries: OK"

  # Text inside a backticked identifier is one name, never code: a binding spelled
  # out inside backticks cannot stand in for the real moduleLayers declaration.
  self_test_new_case gradle-module-layers-backticked-binding
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val `moduleLayers = mapOf("agent" to listOf("api"))` = 1
val moduleLayers = mapOf("agent" to listOf("domain"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a backticked moduleLayers text never expands" 1 \
    "not a public sdk project"

  # A backticked include name is still the include call, so its live template
  # argument expands the map as the plain spelling does.
  self_test_new_case gradle-module-layers-backticked-include
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers = mapOf("agent" to listOf("domain", "api"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> `include`(":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a backticked include expands the map" 0 "check-boundaries: OK"

  # A default parameter value sits inside parentheses, so a map written there is no
  # top-level binding even when it stands before the real declaration.
  self_test_new_case gradle-module-layers-default-parameter
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
fun helper(moduleLayers: Map<String, List<String>> = mapOf("agent" to listOf("api"))) {}
val moduleLayers = mapOf("agent" to listOf("domain"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a default-parameter moduleLayers map never expands" 1 \
    "not a public sdk project"

  # A named argument sits inside parentheses too, so the map passed there cannot
  # shadow the real top-level declaration that follows it.
  self_test_new_case gradle-module-layers-named-argument
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
fun register(moduleLayers: Map<String, List<String>>) {}
register(moduleLayers = mapOf("agent" to listOf("domain")))
val moduleLayers = mapOf("agent" to listOf("domain", "api"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a named-argument moduleLayers map never shadows the declaration" 0 \
    "check-boundaries: OK"

  # Only the immediate entries of the initializer map expand: a local map inside a
  # nested block in the same initializer is below that level and adds nothing.
  self_test_new_case gradle-module-layers-nested-run-map
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers = mapOf(
    "agent" to listOf("domain"),
    "ghost" to run { val tmp = mapOf("agent" to listOf("api")); listOf("domain") },
)
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a local map inside a nested block of the initializer never expands" 1 \
    "not a public sdk project"

  # M2: a string mention of moduleLayers never selects the next mapOf(...); the real binding
  # is the only map that expands, so the public :sdk:agent:api stays public.
  self_test_new_case gradle-module-layers-string-mention
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val note = "moduleLayers"
val unrelated = mapOf(
    "ghost" to listOf("api"),
)
val moduleLayers: Map<String, List<String>> = mapOf(
    "agent" to listOf("domain", "api"),
)
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
include(":app")
EOF
  self_test_add_file android/sdk/agent/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api agent
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:runtime"))
    implementation(project(":sdk:agent:api"))
}
EOF
  self_test_seal
  self_test_run "a string mention of moduleLayers does not select an unrelated mapOf" 0 \
    "check-boundaries: OK"

  # A one-line moduleLayers initializer expands exactly as a multi-line one does, including when
  # the live template include(...) that follows spans lines.
  self_test_new_case gradle-module-layers-one-line-map
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
val moduleLayers = mapOf("auth" to listOf("domain", "presentation", "api"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer ->
        include(
            ":sdk:$module:$layer"
        )
    }
}
include(":app")
EOF
  self_test_add_file android/sdk/auth/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api auth
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:auth:api"))
}
EOF
  self_test_seal
  self_test_run "a one-line moduleLayers map and multi-line template include is public" 0 \
    "check-boundaries: OK"

  self_test_one_file android/settings.gradle.kts "a relative include cannot hide a flat SDK project" 1 \
    "project :sdk:shared:ffi lacks a valid DDD layer suffix" <<'EOF'
include("sdk:shared:ffi")
EOF
  self_test_one_file android/settings.gradle.kts "nested blocks cannot hide flat projects" 1 \
    "project :sdk:shared:ffi lacks a valid DDD layer suffix" <<'EOF'
if (true) { include(":sdk:shared:ffi") }
EOF
  self_test_public_api "nested settings includes register exported projects" 0 <<'EOF'
if (enabled) { run { include(":sdk:agent:api") } }
fileTree("sources") { if (enabled) { include(":sdk:shared:ffi") } }
EOF
  self_test_public_api "a relative project include registers the public API" 0 <<'EOF'
include("sdk:agent:api")
EOF
  self_test_public_api "file tree patterns cannot grant public SDK access" 1 <<'EOF'
fileTree("sources") { include(":sdk:agent:api") }
fileTree("sources").include(":sdk:agent:api")
EOF
  self_test_public_api "a local list shadows the layers from the map" 1 <<'EOF'
val moduleLayers = mapOf("agent" to listOf("api"))
moduleLayers.forEach { (module, layers) ->
    val layers = listOf("domain")
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
EOF
  self_test_public_api "a local layer shadows the inner loop variable" 1 <<'EOF'
val moduleLayers = mapOf("agent" to listOf("api"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer ->
        val layer = "domain"
        include("sdk:$module:$layer")
    }
}
EOF
  self_test_public_api "a local string in an include argument is not a project" 1 <<'EOF'
include(run { val note = ":sdk:agent:api"; ":sdk:kernel" })
EOF
  self_test_public_api "a local template in an include argument cannot expand a map" 1 <<'EOF'
val moduleLayers = mapOf("agent" to listOf("api"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(run { val note = ":sdk:$module:$layer"; ":sdk:kernel" }) }
}
EOF
  self_test_public_api "a delegated map cannot take its values from the next declaration" 1 <<'EOF'
val moduleLayers: Map<String, List<String>> by lazy { emptyMap() }
val unrelated = mapOf("agent" to listOf("api"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
EOF
  self_test_public_api "a template iterating another map does not expand moduleLayers" 1 <<'EOF'
val moduleLayers = mapOf("agent" to listOf("api"))
val unrelated = mapOf("agent" to listOf("domain"))
unrelated.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
EOF
  self_test_public_api "an unrelated layer list cannot expand a map" 1 <<'EOF'
val layers = listOf("domain")
val moduleLayers = mapOf("agent" to listOf("api"))
moduleLayers.forEach { (module, declared) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
EOF
  self_test_public_api "a transformed initializer cannot grant removed projects" 1 <<'EOF'
val moduleLayers = mapOf("agent" to listOf("api")).filterKeys { false }
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
EOF
  self_test_public_api "a conditional layer is not a direct list entry" 1 <<'EOF'
val moduleLayers = mapOf("agent" to listOf(if (false) "api" else "domain"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
EOF
  self_test_public_api "a later map entry replaces an earlier public layer" 1 <<'EOF'
val moduleLayers = mapOf("agent" to listOf("api"), "agent" to listOf("domain"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:$module:$layer") }
}
EOF
  self_test_public_api "typed collections, raw keys and braced template variables expand" 0 <<'EOF'
val moduleLayers = mapOf<String, List<String>>(
    "agent" to listOf("domain"),
    """agent""" to listOf<String>("domain", "api"),
)
moduleLayers.forEach { (module, declared) ->
    declared.forEach { layer -> include(":sdk:${module}:${layer}") }
}
EOF

  self_test_new_case gradle-settings-nested-block-comment
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
/* outer /* inner */ include(":sdk:ghost:api") */
include(":app")
EOF
  self_test_add_file android/sdk/ghost/api/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_export_api ghost
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:ghost:api"))
}
EOF
  self_test_seal
  self_test_run "an include inside a nested Kotlin block comment is not public" 1 \
    "not a public sdk project"

  # N-8: [forbidden_edges] android_to_sdk_projects binds android/{app,feature,core}, so
  # :baselineprofile is not subject to the app public-:sdk:* rule.
  self_test_new_case gradle-baselineprofile-public-exempt
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
include(":baselineprofile")
EOF
  self_test_add_file android/sdk/shared/ffi/infrastructure/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/baselineprofile/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:ffi:infrastructure"))
}
EOF
  self_test_seal
  self_test_run ":baselineprofile is exempt from the app public-sdk rule" 0 \
    "check-boundaries: OK"

  # V3-M1: a closed block comment before a declaration never hides it; only text that is
  # truly inside a /* ... */ block is dropped (fail closed).
  for st_variant in one-line closing-line two-spans raw-string; do
    self_test_new_case "gradle-block-comment-$st_variant"
    self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
include(":app")
EOF
    self_test_add_file android/sdk/shared/ffi/infrastructure/build.gradle.kts <<'EOF'
// fixture module
EOF
    case "$st_variant" in
      one-line)
        self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    /* note */ implementation(project(":sdk:shared:ffi:infrastructure"))
}
EOF
        ;;
      closing-line)
        self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
/*
 * note
 */ implementation(project(":sdk:shared:ffi:infrastructure"))
}
EOF
        ;;
      two-spans)
        self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    /* a */ /* b */ implementation(/* c */ project(":sdk:shared:ffi:infrastructure"))
}
EOF
        ;;
      raw-string)
        self_test_add_file android/app/build.gradle.kts <<'EOF'
val fixtureText = """
    /* not a comment
"""
val fixturePath = "/* not a comment either"
dependencies {
    implementation(project(":sdk:shared:ffi:infrastructure"))
}
EOF
        ;;
    esac
    self_test_seal
    self_test_run "a block comment ($st_variant) does not hide a forbidden edge" 1 \
      "not a public sdk project"
  done

  self_test_new_case gradle-block-comment-pure
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
include(":app")
EOF
  self_test_add_file android/sdk/shared/ffi/infrastructure/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
/*
 * implementation(project(":sdk:shared:ffi:infrastructure"))
 */
dependencies {
    /* implementation(project(":sdk:shared:ffi:infrastructure")) */
    implementation(project(":sdk:runtime")) /* implementation(
    project(":sdk:shared:ffi:infrastructure")) */
}
EOF
  self_test_seal
  self_test_run "a project(...) inside a block comment does not count" 0 "check-boundaries: OK"

  # V3-N2: a block comment inside the call does not hide its configuration.
  self_test_new_case gradle-inline-comment-test-scope
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:testing-android")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    testImplementation(/* note */ project(":sdk:testing-android"))
}
EOF
  self_test_seal
  self_test_run "testImplementation(/* note */ project(...)) is test scope" 0 \
    "check-boundaries: OK"

  # V3-SF1, V3-N1: neither android_to_sdk_projects nor the :core:testing counter_check
  # binds :baselineprofile.
  for st_variant in core-testing sdk-testing; do
    self_test_new_case "gradle-baselineprofile-$st_variant"
    self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:testing")
include(":core:testing")
include(":baselineprofile")
EOF
    printf 'dependencies {\n    implementation(project(":%s"))\n}\n' \
      "${st_variant%-testing}:testing" |
      self_test_add_file android/baselineprofile/build.gradle.kts
    self_test_seal
    self_test_run ":baselineprofile main -> :${st_variant%-testing}:testing passes" 0 \
      "check-boundaries: OK"
  done

  self_test_new_case gradle-app-core-testing-main
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":core:testing")
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":core:testing"))
}
EOF
  self_test_seal
  self_test_run "app main -> :core:testing still fails" 1 ":core:testing is declared by a non-test"

  self_test_new_case gradle-wear-main-testing
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:testing")
include(":wear")
EOF
  self_test_add_file android/wear/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "wear main -> :sdk:testing still fails" 1 "test-only sdk project"

  self_test_new_case gradle-sdk-main-testing
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:testing")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/lending/infrastructure/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "sdk module main -> :sdk:testing fails" 1 "test-only sdk project"

  self_test_new_case gradle-core-testing-exception-commented
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:testing-android")
include(":core:testing")
EOF
  self_test_add_file android/core/testing/build.gradle.kts <<'EOF'
/*
 * The one named exception.
 */
dependencies {
    /* re-exported */ api(project(":sdk:testing-android"))
}
EOF
  self_test_seal
  self_test_run "the :core:testing api(:sdk:testing-android) exception still passes" 0 \
    "check-boundaries: OK"

  self_test_new_case gradle-graphics-core
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":graphics")
include(":core:common")
EOF
  self_test_add_file android/graphics/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/core/common/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":graphics"))
}
EOF
  self_test_seal
  self_test_run ":core:* -> :graphics fails" 1 "only :app and :feature:* may wire it"

  self_test_new_case gradle-graphics-baselineprofile
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":graphics")
include(":baselineprofile")
EOF
  self_test_add_file android/graphics/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/baselineprofile/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":graphics"))
}
EOF
  self_test_seal
  self_test_run ":baselineprofile -> :graphics fails" 1 "only :app and :feature:* may wire it"

  self_test_new_case gradle-graphics-feature
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":graphics")
include(":feature:chat")
EOF
  self_test_add_file android/graphics/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/feature/chat/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":graphics"))
}
EOF
  self_test_seal
  self_test_run ":feature:* -> :graphics passes" 0 "check-boundaries: OK"

  self_test_new_case gradle-wear-internal-sdk
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":wear:app")
include(":sdk:runtime")
include(":sdk:kernel")
include(":sdk:shared:ffi:infrastructure")
EOF
  self_test_add_file android/wear/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:ffi:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "wear may use only :sdk:runtime and :sdk:kernel" 1 "wear may use only"

  # N-3: a module build file the include list does not name is still scanned.
  self_test_new_case gradle-unincluded-module
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/sdk/shared/ffi/infrastructure/build.gradle.kts <<'EOF'
// fixture module
EOF
  self_test_add_file android/feature/new/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:ffi:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "a build file outside the include list is still scanned" 1 \
    "not a public sdk project"

  # S-68: strict 4-layer Hexagonal DDD inside :sdk:* (no flat :sdk:shared:* projects,
  # zero api -> domain / api -> infrastructure exceptions, strict ffi/keystore owners).
  self_test_new_case gradle-s68-flat-shared-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:shared:observability")
EOF
  self_test_add_file android/sdk/shared/observability/build.gradle.kts <<'EOF'
// flat shared owner forbidden by S-68
EOF
  self_test_seal
  self_test_run "S-68 flat :sdk:shared:* project fails" 1 "lacks a valid DDD layer suffix"

  self_test_new_case gradle-s68-api-to-core-domain-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:shared:core:domain")
include(":sdk:lending:api")
EOF
  self_test_add_file android/sdk/lending/api/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:core:domain"))
}
EOF
  self_test_seal
  self_test_run "S-68 api -> shared:core:domain fails (zero exceptions)" 1 \
    "forbidden SDK DDD layer edge api -> domain"

  self_test_one_file android/sdk/lending/api/build.gradle.kts "project and its open parenthesis on separate lines" 1 \
    "forbidden SDK DDD layer edge api -> domain" <<'EOF'
dependencies {
    implementation(project
        (":sdk:lending:domain"))
}
EOF
  self_test_one_file android/sdk/lending/api/build.gradle.kts "a split project call can reach application" 0 \
    "check-boundaries: OK" <<'EOF'
dependencies {
    implementation(project // local dependency
        (":sdk:lending:application"))
}
EOF

  self_test_new_case gradle-s68-api-to-infra-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:lending:infrastructure")
include(":sdk:lending:api")
EOF
  self_test_add_file android/sdk/lending/api/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:lending:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "S-68 api -> infrastructure fails" 1 \
    "forbidden SDK DDD layer edge api -> infrastructure"

  self_test_new_case gradle-s68-ffi-wrong-importer-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:shared:ffi:infrastructure")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/lending/infrastructure/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:ffi:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "S-68 only :sdk:shared:core:infrastructure may import :sdk:shared:ffi:infrastructure" 1 \
    "only :sdk:shared:core:infrastructure may depend on :sdk:shared:ffi:infrastructure"

  self_test_new_case gradle-s68-keystore-wrong-importer-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:shared:keystore:infrastructure")
include(":sdk:shared:core:infrastructure")
EOF
  self_test_add_file android/sdk/shared/core/infrastructure/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:keystore:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "S-68 only :sdk:runtime may import :sdk:shared:keystore:infrastructure" 1 \
    "only :sdk:runtime may depend on :sdk:shared:keystore:infrastructure"

  self_test_one_file android/sdk/agent/domain/build.gradle.kts "domain tests cannot import the keystore" 1 \
    "only :sdk:runtime may depend on :sdk:shared:keystore:infrastructure" <<'EOF'
dependencies { testImplementation(project(":sdk:shared:keystore:infrastructure")) }
EOF
  self_test_one_file android/sdk/agent/application/build.gradle.kts "feature application rejects unrelated shared application" 1 \
    ":sdk:agent:application may not depend on :sdk:shared:gate:application" <<'EOF'
dependencies { implementation(project(":sdk:shared:gate:application")) }
EOF
  self_test_one_file android/sdk/agent/application/build.gradle.kts "feature application sees core and observability" 0 \
    "check-boundaries: OK" <<'EOF'
dependencies {
    implementation(project(":sdk:shared:core:application"))
    testImplementation(project(":sdk:shared:observability:application"))
    testImplementation(project(":sdk:agent:domain"))
    testImplementation(project(":sdk:testing"))
}
EOF
  self_test_one_file android/sdk/agent/domain/build.gradle.kts "domain tests cannot depend on infrastructure" 1 \
    "forbidden SDK DDD layer edge domain -> infrastructure" <<'EOF'
dependencies { testImplementation(project(":sdk:agent:infrastructure")) }
EOF
  self_test_one_file android/sdk/agent/application/build.gradle.kts "tests cannot cross feature modules" 1 \
    "cross-module SDK edge :sdk:agent:application -> :sdk:lending:domain" <<'EOF'
dependencies { testImplementation(project(":sdk:lending:domain")) }
EOF
  self_test_one_file android/sdk/agent/domain/build.gradle.kts "JVM tests cannot import Android fakes" 1 \
    "JVM SDK project :sdk:agent:domain" <<'EOF'
dependencies { testImplementation(project(":sdk:testing-android")) }
EOF
  self_test_one_file android/sdk/agent/api/build.gradle.kts "Android API tests can import surface fakes" 0 \
    "check-boundaries: OK" <<'EOF'
dependencies { testImplementation(project(":sdk:testing-android")) }
EOF
  for st_variant in gate:application util:api; do
    self_test_one_file android/sdk/agent/api/build.gradle.kts "feature API rejects shared:$st_variant" 1 \
      ":sdk:agent:api may not depend on :sdk:shared:$st_variant" <<EOF
dependencies { implementation(project(":sdk:shared:$st_variant")) }
EOF
  done

  for st_variant in common:infrastructure core:application; do
    self_test_one_file android/sdk/agent/infrastructure/build.gradle.kts "feature infrastructure rejects shared:$st_variant" 1 \
      ":sdk:agent:infrastructure may not depend on :sdk:shared:$st_variant" <<EOF
dependencies { implementation(project(":sdk:shared:$st_variant")) }
EOF
  done
  self_test_one_file android/sdk/agent/infrastructure/build.gradle.kts "feature infrastructure uses allowed peers" 0 \
    "check-boundaries: OK" <<'EOF'
dependencies {
    implementation(project(":sdk:agent:application"))
    implementation(project(":sdk:shared:core:domain"))
    implementation(project(":sdk:shared:gate:domain"))
    implementation(project(":sdk:shared:observability:infrastructure"))
}
EOF

  local shared_edge shared_src shared_dep
  for shared_edge in common/api:core:application common/infrastructure:core:domain \
      core/application:observability:application observability/application:gate:domain \
      ffi/infrastructure:gate:domain keystore/infrastructure:core:domain \
      observability/infrastructure:core:application core/infrastructure:common:infrastructure; do
    shared_src=${shared_edge%%:*}
    shared_dep=${shared_edge#*:}
    self_test_one_file "android/sdk/shared/$shared_src/build.gradle.kts" \
      "shared $shared_src rejects $shared_dep" 1 "may not depend on :sdk:shared:$shared_dep" <<EOF
dependencies { implementation(project(":sdk:shared:$shared_dep")) }
EOF
  done

  self_test_new_case gradle-s68-strict-4layer-passes
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
include(":sdk:shared:keystore:infrastructure")
include(":sdk:shared:observability:domain")
include(":sdk:shared:observability:application")
include(":sdk:shared:observability:infrastructure")
include(":sdk:shared:core:domain")
include(":sdk:shared:core:application")
include(":sdk:shared:core:infrastructure")
include(":sdk:shared:common:api")
include(":sdk:lending:domain")
include(":sdk:lending:application")
include(":sdk:lending:infrastructure")
include(":sdk:lending:api")
EOF
  self_test_add_file android/sdk/shared/observability/application/build.gradle.kts <<'EOF'
dependencies { implementation(project(":sdk:shared:observability:domain")) }
EOF
  self_test_add_file android/sdk/shared/observability/infrastructure/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:observability:domain"))
    implementation(project(":sdk:shared:observability:application"))
}
EOF
  self_test_add_file android/sdk/shared/common/api/build.gradle.kts <<'EOF'
dependencies { api(project(":sdk:kernel")) }
EOF
  self_test_add_file android/sdk/shared/ffi/infrastructure/build.gradle.kts <<'EOF'
dependencies { implementation(project(":sdk:kernel")) }
EOF
  self_test_add_file android/sdk/shared/core/application/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:kernel"))
    implementation(project(":sdk:shared:core:domain"))
}
EOF
  self_test_add_file android/sdk/shared/core/infrastructure/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:kernel"))
    implementation(project(":sdk:shared:core:domain"))
    implementation(project(":sdk:shared:core:application"))
    implementation(project(":sdk:shared:ffi:infrastructure"))
    implementation(project(":sdk:shared:observability:application"))
}
EOF
  self_test_add_file android/sdk/lending/application/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:kernel"))
    implementation(project(":sdk:lending:domain"))
    implementation(project(":sdk:shared:core:domain"))
    implementation(project(":sdk:shared:core:application"))
    implementation(project(":sdk:shared:observability:application"))
}
EOF
  self_test_add_file android/sdk/lending/api/build.gradle.kts <<'EOF'
dependencies {
    api(project(":sdk:kernel"))
    api(project(":sdk:shared:common:api"))
    implementation(project(":sdk:shared:core:application"))
    implementation(project(":sdk:shared:observability:application"))
    implementation(project(":sdk:lending:application"))
}
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(project(":sdk:kernel"))
    api(project(":sdk:shared:common:api"))
    api(project(":sdk:lending:api"))
    implementation(project(":sdk:shared:keystore:infrastructure"))
    implementation(project(":sdk:shared:observability:infrastructure"))
    implementation(project(":sdk:shared:core:infrastructure"))
    implementation(project(":sdk:lending:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "S-68 strict 4-layer kotlin-sdk graph passes" 0 "check-boundaries: OK"

  # S-68 adversarial hardening cases: multi-line include, invalid 4-segment shared,
  # api(...) exposure leaks, shared -> feature inversion, testing/testing-android/fixture,
  # cross-shared infra, and test-config leaks.
  self_test_new_case gradle-s68-multiline-include-flat-shared
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(
    ":sdk:kernel",
    ":sdk:shared:observability",
)
EOF
  self_test_seal
  self_test_run "S-68 multi-line include(...) catches flat :sdk:shared:*" 1 \
    "lacks a valid DDD layer suffix"

  # M2: only a tracked settings file is configuration. The same git index passes while the
  # working tree holds an untracked settings.gradle.kts, and fails once it is tracked.
  self_test_new_case settings-untracked
  self_test_add_file README.md <<'EOF'
fixture
EOF
  self_test_seal
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:flat")
EOF
  self_test_run "an untracked settings.gradle.kts does not change the verdict" 0 \
    "check-boundaries: OK"
  self_test_seal
  self_test_run "the same settings.gradle.kts tracked fails" 1 \
    "lacks a valid DDD layer suffix"

  self_test_new_case gradle-s68-invalid-4seg-shared
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:shared:observability:common")
EOF
  self_test_add_file android/sdk/shared/observability/common/build.gradle.kts <<'EOF'
// invalid 4th segment under :sdk:shared:*
EOF
  self_test_seal
  self_test_run "S-68 invalid 4-segment :sdk:shared:* project fails" 1 \
    "lacks a valid DDD layer suffix"

  self_test_new_case gradle-s68-runtime-api-leak
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
include(":app")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(project(":sdk:shared:ffi:infrastructure"))
}
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:ffi:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:runtime api(...) on internal project fails and does not whitelist it" 1 \
    "may not expose internal project"

  self_test_new_case gradle-s68-api-exposes-application
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:lending:application")
include(":sdk:lending:api")
EOF
  self_test_add_file android/sdk/lending/api/build.gradle.kts <<'EOF'
dependencies {
    api(project(":sdk:lending:application"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:*:api exposing :application via api(...) fails" 1 \
    "may expose only :sdk:kernel or :sdk:shared:common:api via api"

  self_test_new_case gradle-s68-shared-to-feature-inversion
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:shared:core:domain")
include(":sdk:lending:domain")
EOF
  self_test_add_file android/sdk/shared/core/domain/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:lending:domain"))
}
EOF
  self_test_seal
  self_test_run "S-68 inverted :sdk:shared:* -> feature module edge fails" 1 \
    "may depend only on :sdk:kernel"

  self_test_new_case gradle-s68-shared-app-to-feature-inversion
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:shared:observability:application")
include(":sdk:lending:application")
EOF
  self_test_add_file android/sdk/shared/observability/application/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:lending:application"))
}
EOF
  self_test_seal
  self_test_run "S-68 inverted :sdk:shared:*:application -> feature module edge fails" 1 \
    "shared SDK project"

  self_test_new_case gradle-s68-testing-android-forbidden
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:testing")
include(":sdk:testing-android")
include(":sdk:lending:domain")
EOF
  self_test_add_file android/sdk/testing-android/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:testing-android -> :sdk:testing fails" 1 \
    ":sdk:testing-android may depend only on"

  self_test_new_case gradle-s68-fixture-imported-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:fixture")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:fixture"))
}
EOF
  self_test_seal
  self_test_run "S-68 nothing may depend on :sdk:fixture" 1 \
    "may never depend on :sdk:fixture"

  self_test_new_case gradle-s68-feature-infra-to-core-infra-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:shared:core:infrastructure")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/lending/infrastructure/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:core:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:{module}:infrastructure -> :sdk:shared:core:infrastructure fails" 1 \
    "only :sdk:runtime may depend on :sdk:shared:core:infrastructure"

  self_test_new_case gradle-s68-test-config-api-to-domain-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:shared:core:domain")
include(":sdk:lending:api")
EOF
  self_test_add_file android/sdk/lending/api/build.gradle.kts <<'EOF'
dependencies {
    testImplementation(project(":sdk:shared:core:domain"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:*:api testImplementation -> :sdk:*:domain fails" 1 \
    "forbidden SDK DDD layer edge api -> domain"

  self_test_new_case gradle-s68-non-ddd-feature-project-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel")
include(":sdk:runtime")
include(":sdk:lending:impl")
EOF
  self_test_add_file android/sdk/lending/impl/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:runtime"))
}
EOF
  self_test_seal
  self_test_run "S-68 non-DDD :sdk:lending:impl project fails" 1 \
    "lacks a valid DDD layer suffix"

  self_test_new_case gradle-s68-non-ddd-runtime-api-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:impl")
include(":app")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(project(":sdk:lending:impl"))
}
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:lending:impl"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:runtime api(...) on non-DDD :sdk:lending:impl fails" 1 \
    "may not expose internal project"

  self_test_new_case gradle-s68-shared-missing-cap-domain-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:shared:domain")
EOF
  self_test_add_file android/sdk/shared/domain/build.gradle.kts <<'EOF'
// missing capability segment under :sdk:shared:*
EOF
  self_test_seal
  self_test_run "S-68 :sdk:shared:domain (missing capability) fails" 1 \
    "lacks a valid DDD layer suffix"

  self_test_new_case gradle-s68-shared-missing-cap-api-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:shared:api")
include(":app")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(project(":sdk:shared:api"))
}
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:api"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:shared:api (missing capability) cannot become public" 1 \
    "may not expose internal project"

  self_test_new_case gradle-s68-reserved-kernel-domain-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:kernel:domain")
EOF
  self_test_add_file android/sdk/kernel/domain/build.gradle.kts <<'EOF'
// reserved fixed module name used as feature module
EOF
  self_test_seal
  self_test_run "S-68 reserved :sdk:kernel:domain fails" 1 \
    "lacks a valid DDD layer suffix"

  self_test_new_case gradle-s68-testing-to-api-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:testing")
include(":sdk:lending:api")
EOF
  self_test_add_file android/sdk/testing/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:lending:api"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:testing -> :sdk:{module}:api fails" 1 \
    ":sdk:testing may depend only on"

  self_test_new_case gradle-s68-testing-to-observability-domain-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:testing")
include(":sdk:shared:observability:domain")
EOF
  self_test_add_file android/sdk/testing/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:observability:domain"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:testing -> :sdk:shared:observability:domain fails" 1 \
    ":sdk:testing may depend only on"

  self_test_new_case gradle-s68-runtime-to-ffi-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:shared:ffi:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:shared:ffi:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:runtime -> :sdk:shared:ffi:infrastructure fails" 1 \
    "only :sdk:shared:core:infrastructure may depend on :sdk:shared:ffi:infrastructure"

  self_test_new_case gradle-s68-test-to-ffi-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:lending:infrastructure")
include(":sdk:shared:ffi:infrastructure")
EOF
  self_test_add_file android/sdk/lending/infrastructure/build.gradle.kts <<'EOF'
dependencies {
    testImplementation(project(":sdk:shared:ffi:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "S-68 testImplementation -> :sdk:shared:ffi:infrastructure outside core fails" 1 \
    "only :sdk:shared:core:infrastructure may depend on :sdk:shared:ffi:infrastructure"

  self_test_new_case gradle-s68-variant-debug-api-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    debugApi(project(":sdk:lending:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "S-68 :sdk:runtime debugApi(...) on internal project fails" 1 \
    "may not expose internal project"

  self_test_new_case gradle-s68-groovy-single-quote-add-api-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:lending:api")
include(":sdk:lending:application")
EOF
  self_test_add_file android/sdk/lending/api/build.gradle <<'EOF'
dependencies {
    add('api', project(':sdk:lending:application'))
}
EOF
  self_test_seal
  self_test_run "S-68 Groovy add('api', ...) exposing :application fails" 1 \
    "may expose only :sdk:kernel or :sdk:shared:common:api via api"

  self_test_new_case gradle-s68-settings-inline-block-comment-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
/* note */ include(":sdk:shared:observability")
EOF
  self_test_seal
  self_test_run "S-68 settings.gradle.kts inline /* note */ before include(...) still caught" 1 \
    "lacks a valid DDD layer suffix"

  self_test_new_case gradle-wear-core-testing-exception-passes
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:testing-android")
include(":wear:core:testing")
EOF
  self_test_add_file android/wear/core/testing/build.gradle.kts <<'EOF'
dependencies {
    api(project(":sdk:testing-android"))
}
EOF
  self_test_seal
  self_test_run "the :wear:core:testing api(:sdk:testing-android) exception passes" 0 \
    "check-boundaries: OK"

  self_test_new_case gradle-wear-main-core-testing-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":wear:core:testing")
include(":wear:app")
EOF
  self_test_add_file android/wear/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":wear:core:testing"))
}
EOF
  self_test_seal
  self_test_run "wear main -> :wear:core:testing fails" 1 \
    ":wear:core:testing is declared by a non-test"

  # N-2: a relative script path resolves from the caller's directory, not from the repo
  # root. The parent's marker file and token make the child print the marker instead of
  # recursing into this case (N-6).
  self_test_new_case self-test-relative-path
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
// fixture module
EOF
  mkdir -p "$ST_CASE/scripts" "$ST_CASE/nested/deeper"
  cp "$SCRIPT_PATH" "$ST_CASE/scripts/check_boundaries.sh"
  self_test_seal
  nested_marker="$TMP/self-test-nested-marker"
  nested_token="nested-$$-$RANDOM"
  printf '%s\n' "$nested_token" > "$nested_marker"
  set +e
  out="$(cd "$ST_CASE/nested/deeper" &&
    env -u HACHI_STACK_ROOT \
    CHECK_BOUNDARIES_SELF_TEST_NESTED=1 \
    CHECK_BOUNDARIES_SELF_TEST_MARKER="$nested_marker" \
    CHECK_BOUNDARIES_SELF_TEST_TOKEN="$nested_token" \
      bash ../../scripts/check_boundaries.sh --self-test 2>&1)"
  rc=$?
  set -e
  self_test_record "--self-test from a nested directory resolves its path" 0 \
    "nested invocation reached the harness" "$out" "$rc"

  # X-17: a web source edge that leaves web/.
  self_test_new_case web-import-outside
  self_test_add_file web/packages/leak.ts <<'EOF'
import { Thing } from "../../backend/src";

export const thing = Thing;
EOF
  self_test_seal
  self_test_run "a web import resolving outside web/ fails" 1 "resolves outside web/"

  self_test_new_case web-package-deep-import
  self_test_add_file web/packages/api-client/src/index.ts <<'EOF'
import { Thing } from "../../../backend/src";

export const thing = Thing;
EOF
  self_test_seal
  self_test_run "a web package ../../../backend/src import fails" 1 "repo-root folder"

  # SF-8: the repo-root folder test applies to the resolved path, not the raw specifier.
  self_test_new_case web-resolved-root-folder
  self_test_add_file web/apps/staff-console/src/main.ts <<'EOF'
import { Thing } from "../../../backend/src";
EOF
  self_test_seal
  self_test_run "an import resolving to web/backend fails" 1 "repo-root folder"

  self_test_new_case web-package-local-names
  self_test_add_file web/packages/ui/package.json <<'EOF'
{
  "name": "@fixture/ui",
  "version": "0.0.0"
}
EOF
  self_test_add_file web/packages/ui/src/backend.ts <<'EOF'
export const transport = "fixture";
EOF
  self_test_add_file web/packages/ui/src/sdk/client.ts <<'EOF'
export const c = "fixture";
EOF
  self_test_add_file web/packages/ui/src/index.ts <<'EOF'
import { transport } from "../backend";
import { c } from "./sdk/client";

export const value = transport + c;
EOF
  self_test_seal
  self_test_run "sibling and local folders named like repo roots pass" 0 \
    "check-boundaries: OK"

  self_test_new_case web-manifest-outside
  self_test_add_file web/packages/api-client/package.json <<'EOF'
{
  "name": "@fixture/api-client",
  "version": "0.0.0",
  "dependencies": {
    "@fixture/backend": "file:../../../backend/src"
  }
}
EOF
  self_test_seal
  self_test_run "a web file:/link: manifest edge outside web/ fails" 1 "resolves outside web/"

  self_test_new_case web-tsconfig-outside
  self_test_add_file web/apps/staff-console/tsconfig.json <<'EOF'
{
  "compilerOptions": {
    "baseUrl": ".",
    "paths": {
      "@fixture/backend/*": ["../../../backend/src/*"]
    }
  }
}
EOF
  self_test_seal
  self_test_run "a tsconfig path outside web/ fails" 1 "resolves outside web/"

  self_test_new_case web-vite-outside
  self_test_add_file web/apps/staff-console/vite.config.ts <<'EOF'
import { defineConfig } from "vite";

export default defineConfig({
  resolve: {
    alias: {
      "@fixture/backend": "../../../backend/src",
    },
  },
});
EOF
  self_test_seal
  self_test_run "a Vite resolve.alias outside web/ fails" 1 "resolves outside web/"

  # MF-1: a deep import into any package's src/ tree fails, including from another package.
  self_test_new_case web-app-deep-package-src
  self_test_add_file web/packages/ui/package.json <<'EOF'
{
  "name": "@fixture/ui",
  "version": "0.0.0"
}
EOF
  self_test_add_file web/apps/staff-console/src/main.ts <<'EOF'
import { Button } from "../../../packages/ui/src/index";
EOF
  self_test_seal
  self_test_run "an app deep import of packages/ui/src fails" 1 "package source tree"

  self_test_new_case web-extension-deep-package-src
  self_test_add_file web/packages/ui/package.json <<'EOF'
{
  "name": "@fixture/ui",
  "version": "0.0.0"
}
EOF
  self_test_add_file web/extensions/browser-extension/src/main.ts <<'EOF'
import { Button } from "../../../packages/ui/src/index";
EOF
  self_test_seal
  self_test_run "an extension deep import of packages/ui/src fails" 1 "package source tree"

  self_test_new_case web-package-deep-package-src
  self_test_add_file web/packages/ui/package.json <<'EOF'
{
  "name": "@fixture/ui",
  "version": "0.0.0"
}
EOF
  self_test_add_file web/packages/api-client/src/index.ts <<'EOF'
import { Button } from "../../ui/src/index";
EOF
  self_test_seal
  self_test_run "a package deep import of another package's src fails" 1 "package source tree"

  # MF-2: file:/link: dependencies are forbidden anywhere in web/.
  self_test_new_case web-file-dependency
  self_test_add_file web/packages/ui/package.json <<'EOF'
{
  "name": "@fixture/ui",
  "version": "0.0.0"
}
EOF
  self_test_add_file web/apps/staff-console/package.json <<'EOF'
{
  "name": "@fixture/staff-console",
  "version": "0.0.0",
  "dependencies": {
    "@fixture/ui": "file:../../packages/ui"
  }
}
EOF
  self_test_seal
  self_test_run "a file: web dependency fails inside web/" 1 "use workspace:*"

  self_test_new_case web-link-dependency
  self_test_add_file web/packages/ui/package.json <<'EOF'
{
  "name": "@fixture/ui",
  "version": "0.0.0"
}
EOF
  self_test_add_file web/apps/staff-console/package.json <<'EOF'
{
  "name": "@fixture/staff-console",
  "version": "0.0.0",
  "dependencies": {
    "@fixture/ui": "link:../../packages/ui"
  }
}
EOF
  self_test_seal
  self_test_run "a link: web dependency fails inside web/" 1 "use workspace:*"

  # SF-1: a workspace: dependency is mapped to its directory and obeys web_to_web.
  self_test_new_case web-app-app-workspace
  self_test_add_file web/apps/staff-console/package.json <<'EOF'
{
  "name": "@fixture/staff-console",
  "version": "0.0.0",
  "dependencies": {
    "@fixture/web": "workspace:*"
  }
}
EOF
  self_test_add_file web/apps/web/package.json <<'EOF'
{
  "name": "@fixture/web",
  "version": "0.0.0"
}
EOF
  self_test_seal
  self_test_run "an app -> app workspace: dependency fails" 1 "web/apps/staff-console to"

  self_test_new_case web-numeric-package-names
  self_test_add_file web/apps/a/package.json <<'EOF'
{ "name": "1", "metadata": { "name": "other" } }
EOF
  self_test_add_file web/apps/b/package.json <<'EOF'
{ "name": "001" }
EOF
  self_test_seal
  self_test_run "numeric package names with different spellings are distinct" 0 "check-boundaries: OK"
  self_test_add_file web/apps/a/package.json <<'EOF'
{ "name": "1", "dependencies": { "001": "workspace:*" } }
EOF
  self_test_seal
  self_test_run "numeric package names resolve to the exact app" 1 "web/apps/a to web/apps/b"
  self_test_add_file web/apps/a/package.json <<'EOF'
{ "name": "001", "dependencies": { "1": "workspace:*" } }
EOF
  self_test_add_file web/apps/b/package.json <<'EOF'
{ "name": "1" }
EOF
  self_test_seal
  self_test_run "numeric package lookup is independent of index order" 1 "web/apps/a to web/apps/b"

  self_test_new_case web-duplicate-name-property
  self_test_add_file web/apps/web/package.json <<'EOF'
{ "name": "@fixture/old", "version": "1.0.0", "n\u0061me": "@fixture/web" }
EOF
  self_test_add_file web/fixtures/package.json <<'EOF'
{ "name": "@fixture/web" }
EOF
  self_test_add_file web/packages/ui/package.json <<'EOF'
{ "name": "@fixture/ui", "dependencies": { "@fixture/web": "workspace:*" } }
EOF
  self_test_seal
  self_test_run "duplicate top-level name properties cannot hide an app" 1 "duplicate top-level name property"
  self_test_one_file web/apps/web/package.json "a non-string name still counts as a duplicate" 1 "duplicate top-level name property" <<'EOF'
{ "name": null, "name": "@fixture/web" }
EOF

  self_test_new_case web-package-app-workspace
  self_test_add_file web/apps/staff-console/package.json <<'EOF'
{
  "name": "@fixture/staff-console",
  "version": "0.0.0"
}
EOF
  self_test_add_file web/packages/ui/package.json <<'EOF'
{
  "name": "@fixture/ui",
  "version": "0.0.0",
  "dependencies": {
    "@fixture/staff-console": "workspace:*"
  }
}
EOF
  self_test_seal
  self_test_run "a package -> app workspace: dependency fails" 1 \
    "reaches web/apps/ from a package"
  self_test_add_file web/00-package.json <<'EOF'
{ "name": "@fixture/staff-console" }
EOF
  self_test_seal
  self_test_run "a non-manifest cannot shadow a direct workspace dependency" 1 "reaches web/apps/ from a package"

  self_test_new_case web-workspace-alias
  self_test_add_file web/00-package.json <<'EOF'
{ "name": "@fixture/staff-console", "dependencies": { "ignored": "file:../sdk" } }
EOF
  self_test_add_file web/apps/staff-console/package.json <<'EOF'
{ "name": "@fixture/staff-console" }
EOF
  self_test_add_file web/packages/core/package.json <<'EOF'
{ "name": "core" }
EOF
  self_test_add_file web/packages/ui/package.json <<'EOF'
{ "name": "@fixture/ui", "dependencies": { "core": "workspace:@fixture/staff-console@*" } }
EOF
  self_test_seal
  self_test_run "a workspace alias cannot hide a package -> app edge" 1 "reaches web/apps/ from a package"
  self_test_add_file web/packages/ui/package.json <<'EOF'
{ "name": "@fixture/ui", "dependencies": { "@fixture/staff-console": "workspace:core@^" } }
EOF
  self_test_seal
  self_test_run "a workspace alias cannot substitute a range for the workspace pin" 1 "must use workspace:*"
  self_test_add_file web/packages/ui/package.json <<'EOF'
{ "name": "@fixture/ui", "dependencies": { "core": "workspace:../../apps/staff-console" } }
EOF
  self_test_seal
  self_test_run "a relative workspace alias respects the destination directory" 1 "reaches web/apps/ from a package"
  self_test_add_file web/package.json <<'EOF'
{ "name": "core" }
EOF
  self_test_seal
  self_test_run "web package names must be unambiguous" 1 "duplicate web package name 'core'"

  self_test_new_case web-extension-app-workspace
  self_test_add_file web/apps/staff-console/package.json <<'EOF'
{
  "name": "@fixture/staff-console",
  "version": "0.0.0"
}
EOF
  self_test_add_file web/extensions/browser-extension/package.json <<'EOF'
{
  "name": "@fixture/browser-extension",
  "version": "0.0.0",
  "dependencies": {
    "@fixture/staff-console": "workspace:*"
  }
}
EOF
  self_test_seal
  self_test_run "an extension -> app workspace: dependency fails" 1 \
    "reaches web/apps/ from an extension"

  self_test_new_case web-extension-extension-workspace
  self_test_add_file web/extensions/browser-extension/package.json <<'EOF'
{
  "name": "@fixture/browser-extension",
  "version": "0.0.0",
  "dependencies": {
    "@fixture/other-ext": "workspace:*"
  }
}
EOF
  self_test_add_file web/extensions/other-extension/package.json <<'EOF'
{
  "name": "@fixture/other-ext",
  "version": "0.0.0"
}
EOF
  self_test_seal
  self_test_run "an extension -> extension workspace: dependency fails" 1 \
    "web/extensions/browser-extension to web/extensions/other-extension"

  self_test_new_case web-good
  self_test_add_file web/packages/generated-types/package.json <<'EOF'
{
  "name": "@fixture/generated-types",
  "version": "0.0.0"
}
EOF
  self_test_add_file web/packages/api-client/package.json <<'EOF'
{
  "name": "@fixture/api-client",
  "version": "0.0.0",
  "dependencies": {
    "@fixture/generated-types": "workspace:*",
    "react": "19.0.0"
  }
}
EOF
  self_test_add_file web/packages/api-client/src/index.ts <<'EOF'
import { Button } from "../../generated-types";

export const button = Button;
EOF
  self_test_add_file web/apps/staff-console/src/main.ts <<'EOF'
import { button } from "../../../packages/api-client";

export const main = button;
EOF
  self_test_add_file web/apps/staff-console/tsconfig.json <<'EOF'
{
  "compilerOptions": {
    "baseUrl": ".",
    "paths": {
      "@/*": ["./src/*"]
    }
  }
}
EOF
  self_test_add_file web/apps/staff-console/vite.config.ts <<'EOF'
import { defineConfig } from "vite";

export default defineConfig({
  resolve: {
    alias: {
      "@": "./src",
    },
  },
});
EOF
  self_test_seal
  self_test_run "a web workspace edge inside web/ passes" 0 "check-boundaries: OK"

  # HACHI_STACK_ROOT (S-67): consumer repos pinned via .code-generation-config/hachi.toml
  # carry no vendored .code-generation-config/stack/ subtree; check_boundaries.sh reads the
  # stack config from HACHI_STACK_ROOT instead.
  local ext_stack="$ST_ROOT/external-stack"
  mkdir -p "$ext_stack/_cross_target/folder-structures" \
           "$ext_stack/_cross_target/design-rules/organization"
  cat "$REPO_TOML" > "$ext_stack/_cross_target/folder-structures/repo.toml"
  cat "$LAYOUT_TOML" > "$ext_stack/_cross_target/design-rules/organization/monorepo-layout.toml"

  ST_CASE="$ST_ROOT/hachi-stack-root-ok"
  mkdir -p "$ST_CASE"
  git -C "$ST_CASE" init -q
  self_test_add_file .code-generation-config/hachi.toml <<'EOF'
[hachi]
repo = "https://example.invalid/hachi.git"
version = "v0.9.0"
EOF
  self_test_add_file contracts/crates/shared/kernel/domain/Cargo.toml <<'EOF'
[package]
name = "shared-kernel-domain"
version = "0.1.0"
edition = "2024"
EOF
  self_test_add_file backend/Cargo.toml <<'EOF'
[workspace]
members = ["crates/orders/domain"]

[workspace.dependencies]
shared-kernel-domain = { path = "../contracts/crates/shared/kernel/domain" }
EOF
  self_test_add_file backend/crates/orders/domain/Cargo.toml <<'EOF'
[package]
name = "orders-domain"
version = "0.1.0"
edition = "2024"

[dependencies]
shared-kernel-domain.workspace = true
EOF
  self_test_seal
  self_test_run_with_stack_root \
    "external HACHI_STACK_ROOT without vendored stack/ passes clean repo" 0 \
    "check-boundaries: OK" "$ext_stack"
  self_test_run_with_stack_root \
    "relative HACHI_STACK_ROOT resolved from a subdirectory passes clean repo" 0 \
    "check-boundaries: OK" "../../../../../external-stack" "$ST_CASE/backend/crates/orders/domain"

  ST_CASE="$ST_ROOT/hachi-stack-root-fail"
  mkdir -p "$ST_CASE"
  git -C "$ST_CASE" init -q
  self_test_add_file .code-generation-config/hachi.toml <<'EOF'
[hachi]
repo = "https://example.invalid/hachi.git"
version = "v0.9.0"
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[package]
name = "fixture-core"
version = "0.1.0"
edition = "2024"
EOF
  self_test_add_file backend/crates/orders/domain/Cargo.toml <<'EOF'
[package]
name = "orders-domain"
version = "0.1.0"
edition = "2024"

[dependencies]
fixture-core = { path = "../../../../sdk" }
EOF
  self_test_seal
  self_test_run_with_stack_root \
    "external HACHI_STACK_ROOT still catches forbidden backend -> sdk edge" 1 \
    "rust-backend -> rust-sdk" "$ext_stack"

  self_test_run_with_stack_root \
    "missing HACHI_STACK_ROOT fails closed with exit 2" 2 \
    "missing config file" "$ST_ROOT/does-not-exist"

  # Hardened bypass regressions: TOML 1.0 multiline strings in package/path values,
  # TOML Unicode escapes, missing <capability> under crates/shared/, workspace-root-only
  # cross-workspace contracts/sdk path restrictions, underscore crate-name normalization,
  # and Rust raw ABI string literals (extern r#"C"# / r"system").
  self_test_new_case cargo-multiline-package-api-pres-fails
  self_test_add_file sdk/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies.wire_alias]
package = """
shared-api-presentation"""
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "TOML multiline package = \"\"\"\\nshared-api-presentation\"\"\" in sdk/ fails" 1 "wire_crate_importers"

  self_test_new_case cargo-multiline-path-sdk-fails
  self_test_add_file backend/Cargo.toml <<'EOF'
[package]
name = "fixture-backend"
version = "0.1.0"

[dependencies]
fixture-core = { path = """
../sdk""" }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "TOML multiline path = \"\"\"\\n../sdk\"\"\" in backend/ fails" 1 "cross-workspace path"

  self_test_new_case cargo-multiline-literal-and-bs-path-fails
  self_test_add_file backend/Cargo.toml <<'EOF'
[package]
name = "fixture-backend"
version = "0.1.0"

[dependencies.a]
path = '''
../sdk'''

[dependencies.b]
path = """\
  ../\
  sdk"""
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "TOML multiline literal and line-ending-backslash paths fail" 1 "cross-workspace path"

  self_test_new_case cargo-unicode-escape-path-fails
  self_test_add_file backend/Cargo.toml <<'EOF'
[package]
name = "fixture-backend"
version = "0.1.0"

[dependencies]
fixture-core = { path = "\u002e\U0000002e/sdk" }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "TOML Unicode escape path = \"\\u002e\\U0000002e/sdk\" fails" 1 "cross-workspace path"

  self_test_new_case cargo-unicode-escape-pkg-fails
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []

[workspace.dependencies]
wire_u = { package = "\u0073hared-api-presentation", version = "0.1.0" }
EOF
  self_test_seal
  self_test_run "TOML Unicode escape package = \"\\u0073hared-api-presentation\" fails" 1 "wire_crate_importers"

  self_test_new_case ddd-shared-missing-capability-fails
  self_test_add_file backend/crates/shared/domain/Cargo.toml <<'EOF'
[package]
name = "shared-domain"
version = "0.1.0"
EOF
  self_test_seal
  self_test_run "backend/crates/shared/domain/Cargo.toml missing <capability> segment fails (S-65)" 1 "<capability>"

  self_test_new_case contracts-direct-crate-path-fails
  self_test_add_file contracts/crates/shared/kernel/domain/Cargo.toml <<'EOF'
[package]
name = "shared-kernel-domain"
version = "0.1.0"
EOF
  self_test_add_file backend/crates/orders/domain/Cargo.toml <<'EOF'
[package]
name = "orders-domain"
version = "0.1.0"

[dependencies]
shared-kernel-domain = { path = "../../../../contracts/crates/shared/kernel/domain" }
EOF
  self_test_seal
  self_test_run "direct crate path to contracts/crates/shared/* bypassing [workspace.dependencies] fails" 1 "[workspace.dependencies]"

  self_test_new_case desktop-root-non-ws-sdk-path-fails
  self_test_add_file desktop/Cargo.toml <<'EOF'
[package]
name = "desktop-root"
version = "0.1.0"

[dependencies]
fixture-core = { path = "../sdk", features = ["cabi"] }
EOF
  self_test_add_file sdk/Cargo.toml <<'EOF'
[workspace]
members = []
EOF
  self_test_seal
  self_test_run "desktop/Cargo.toml [dependencies] -> ../sdk outside [workspace.dependencies] fails" 1 "cross-workspace path"

  self_test_new_case underscore-api-pres-sdk-fails
  self_test_add_file sdk/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies]
shared_api_presentation.workspace = true
EOF
  self_test_seal
  self_test_run "underscore shared_api_presentation in sdk/ fails (S-66)" 1 "wire_crate_importers"

  self_test_new_case underscore-layer-name-fails
  self_test_add_file backend/crates/orders/presentation/Cargo.toml <<'EOF'
[package]
name = "orders-presentation"
version = "0.1.0"

[dependencies]
orders_domain.workspace = true
EOF
  self_test_seal
  self_test_run "underscore orders_domain layer bypass in presentation fails (S-65)" 1 "forbidden S-65/S-66 layer edge"

  self_test_new_case sdk-extern-raw-c-abi-fails
  self_test_add_file sdk/crates/orders/infrastructure/src/lib.rs <<'EOF'
unsafe extern r#"C"# {
    fn sneaky_raw();
}
EOF
  self_test_seal
  self_test_run "sdk extern r#\"C\"# import block outside shared-native-infrastructure fails" 1 "extern_c_imports"

  self_test_new_case graphics-extern-raw-system-abi-fails
  self_test_add_file graphics/crates/vulkan/infrastructure/src/bad.rs <<'EOF'
pub extern r"system" fn bad_raw_jni() -> i32 { 0 }
EOF
  self_test_seal
  self_test_run "graphics/ extern r\"system\" outside allowed exports dirs fails" 1 "graphics_exports"

  self_test_new_case gradle-same-line-add-smuggle-fails
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    add("testImplementation", libs.junit); add("implementation", project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "same-line add(\"testImplementation\") + add(\"implementation\", :sdk:testing) fails" 1 "test-only sdk project"

  self_test_new_case gradle-same-line-add-api-smuggle-fails
  self_test_add_file android/sdk/runtime/build.gradle <<'EOF'
dependencies {
    add('testImplementation', libs.junit); add('api', project(':sdk:lending:application'))
}
EOF
  self_test_seal
  self_test_run "same-line add('testImplementation') + add('api', :sdk:lending:application) fails" 1 "api"

  self_test_new_case gradle-testfixtures-wrapper-fails
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(testFixtures(project(":sdk:testing")))
}
EOF
  self_test_seal
  self_test_run "implementation(testFixtures(project(\":sdk:testing\"))) is not treated as test scope" 1 "test-only sdk project"

  self_test_new_case gradle-platform-wrapper-api-fails
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(platform(project(":sdk:lending:infrastructure")))
}
EOF
  self_test_seal
  self_test_run "api(platform(project(\":sdk:lending:infrastructure\"))) fails api exposure check" 1 "api"

  self_test_new_case gradle-groovy-parenless-api-fails
  self_test_add_file android/sdk/runtime/build.gradle <<'EOF'
dependencies {
    api project(':sdk:lending:application')
}
EOF
  self_test_seal
  self_test_run "Groovy paren-less api project(':sdk:lending:application') fails" 1 "api"

  self_test_new_case gradle-groovy-parenless-add-api-fails
  self_test_add_file android/sdk/runtime/build.gradle <<'EOF'
dependencies {
    add 'api', project(':sdk:lending:application')
}
EOF
  self_test_seal
  self_test_run "Groovy paren-less add 'api', project(':sdk:lending:application') fails" 1 "api"

  self_test_new_case gradle-settings-include-before-includebuild-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:shared:observability"); includeBuild("build-logic")
EOF
  self_test_seal
  self_test_run "settings.gradle.kts include(...) before includeBuild(...) on same line is caught" 1 "settings.gradle.kts"

  self_test_new_case gradle-kotlin-raw-string-trailing-backslash-ok
  self_test_add_file android/app/build.gradle.kts <<'EOF'
val path = """C:\foo\"""
// implementation(project(":sdk:testing"))
EOF
  self_test_seal
  self_test_run "Kotlin raw string ending with backslash closes cleanly before next-line comment" 0 ""

  self_test_new_case gradle-add-nonliteral-latest-fails
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    add(latest, project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "add(latest, project(\":sdk:testing\")) fails closed (no test-substring hijack)" 1 "test-only sdk project"

  self_test_new_case gradle-impl-multiarg-latest-fails
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(latestLib, project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "implementation(latestLib, project(\":sdk:testing\")) fails main-scope check" 1 "test-only sdk project"

  self_test_new_case gradle-api-multiarg-var-fails
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(someVar, project(":sdk:lending:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "api(someVar, project(\":sdk:lending:infrastructure\")) fails api exposure check" 1 "api"

  self_test_new_case gradle-multiline-api-platform-fails
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(platform(
        project(":sdk:lending:infrastructure")
    ))
}
EOF
  self_test_seal
  self_test_run "multi-line api(platform(\\n project(...))) fails api exposure check" 1 "api"

  self_test_new_case gradle-multiline-test-fixtures-ok
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    testImplementation(testFixtures(
        project(":sdk:testing-android")
    ))
}
EOF
  self_test_seal
  self_test_run "multi-line testImplementation(testFixtures(\\n project(\":sdk:testing-android\"))) passes" 0 ""

  self_test_new_case gradle-multiline-groovy-add-api-fails
  self_test_add_file android/sdk/runtime/build.gradle <<'EOF'
dependencies {
    add 'api',
        project(':sdk:lending:application')
}
EOF
  self_test_seal
  self_test_run "multi-line Groovy add 'api',\\n project(...) fails api exposure check" 1 "api"

  self_test_new_case gradle-stale-test-pending-after-close-fails
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    testImplementation(
        libs.junit)
    implementation(platform(
        project(":sdk:testing")
    ))
}
EOF
  self_test_seal
  self_test_run "closed multi-line testImplementation does not leak into next implementation(platform(...))" 1 "test-only sdk project"

  self_test_new_case gradle-groovy-triple-double-escape-fails
  self_test_add_file android/app/build.gradle <<'EOF'
def s = """escaped \""" /* not a comment """
dependencies {
    implementation project(':sdk:testing')
}
EOF
  self_test_seal
  self_test_run "Groovy triple-double-quoted escaped quote does not open comment hiding project(...)" 1 "test-only sdk project"

  self_test_new_case web-tsconfig-absolute-baseurl-fails
  self_test_add_file web/tsconfig.json <<'EOF'
{
  "compilerOptions": {
    "baseUrl": "/outside",
    "paths": {
      "@x/*": ["src/*"]
    }
  }
}
EOF
  self_test_seal
  self_test_run "web/tsconfig.json absolute baseUrl outside web/ fails" 1 "tsconfig baseUrl"

  self_test_new_case gradle-same-line-test-then-main-multiline-fails
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    testImplementation(project(":sdk:testing-android")); implementation(
        project(":sdk:testing-android")
    )
}
EOF
  self_test_seal
  self_test_run "same-line testImplementation(project) + implementation(\\n project) fails" 1 "test-only sdk project"

  self_test_new_case gradle-same-line-impl-then-api-multiline-fails
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(":sdk:kernel")); api(
        project(":sdk:lending:infrastructure")
    )
}
EOF
  self_test_seal
  self_test_run "same-line implementation(project) + api(\\n project) fails api exposure check" 1 "api"

  self_test_new_case gradle-closing-brace-then-api-multiline-fails
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    implementation(libs.foo) {
        exclude(group = "x")
    }; api(
        project(":sdk:lending:infrastructure")
    )
}
EOF
  self_test_seal
  self_test_run "}; api(\\n project(...)) after dependency block fails api exposure check" 1 "api"

  self_test_new_case gradle-string-invoked-api-fails
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    "api"(project(":sdk:lending:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "string-invoked \"api\"(project(...)) fails api exposure check" 1 "api"

  self_test_new_case gradle-nested-multiline-wrapper-after-groovy-add-fails
  self_test_add_file android/sdk/runtime/build.gradle <<'EOF'
dependencies {
    add 'api',
        platform(enforcedPlatform(
            project(':sdk:lending:infrastructure')
        ))
}
EOF
  self_test_seal
  self_test_run "Groovy add 'api',\\n platform(enforcedPlatform(\\n project)) fails api exposure check" 1 "api"

  self_test_new_case web-tsconfig-dotdot-baseurl-and-bare-path-fails
  self_test_add_file web/tsconfig.json <<'EOF'
{
  "compilerOptions": {
    "baseUrl": "..",
    "paths": {
      "@evil/*": ["backend/src/*"]
    }
  }
}
EOF
  self_test_seal
  self_test_run "web/tsconfig.json baseUrl '..' + bare 'backend/src/*' fails" 1 "tsconfig baseUrl"

  self_test_new_case web-tsconfig-bare-src-deep-import-fails
  self_test_add_file web/apps/portal/tsconfig.json <<'EOF'
{
  "compilerOptions": {
    "baseUrl": "../../packages/ui",
    "paths": {
      "@ui/*": ["src/*"]
    }
  }
}
EOF
  self_test_seal
  self_test_run "web/apps/portal/tsconfig.json bare 'src/*' under package baseUrl fails" 1 "tsconfig path"

  self_test_new_case web-tsconfig-commented-baseurl-shadow-fails
  self_test_add_file web/tsconfig.json <<'EOF'
{
  "compilerOptions": {
    // "baseUrl": ".",
    "baseUrl": "/outside"
  }
}
EOF
  self_test_seal
  self_test_run "commented // \"baseUrl\" does not shadow active \"baseUrl\": \"/outside\"" 1 "tsconfig baseUrl"

  self_test_new_case web-vite-single-quote-before-double-quote-alias-fails
  self_test_add_file web/apps/portal/vite.config.ts <<'EOF'
export default {
  resolve: {
    alias: { '@evil': '../../../backend/src', "@ok": "./src" }
  }
}
EOF
  self_test_seal
  self_test_run "Vite alias single-quoted path before double-quoted string on same line fails" 1 "Vite alias"

  self_test_new_case gradle-project-named-config-first-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(configuration = "default", path = ":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "project(configuration = ..., path = ':sdk:testing') fails main-scope check" 1 "test-only sdk project"

  self_test_new_case gradle-project-groovy-mixed-quotes-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle <<'EOF'
dependencies {
    implementation project(path: ':sdk:testing', configuration: "default")
}
EOF
  self_test_seal
  self_test_run "Groovy project(path: ':sdk:testing', configuration: \"default\") fails" 1 "test-only sdk project"

  self_test_new_case gradle-project-mapof-nested-parens-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(mapOf("path" to ":sdk:testing")))
}
EOF
  self_test_seal
  self_test_run "Kotlin project(mapOf(\"path\" to \":sdk:testing\")) fails" 1 "test-only sdk project"

  self_test_new_case gradle-project-non-colon-arg-fails-closed
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(project(configuration = "default", path = someVar))
}
EOF
  self_test_seal
  self_test_run "project(configuration = \"default\", path = someVar) fails closed" 1 "cannot derive"

  self_test_new_case gradle-multiline-preceding-arg-test-substr-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(
        latestLib, project(":sdk:testing")
    )
}
EOF
  self_test_seal
  self_test_run "multi-line implementation(\\n latestLib, project(:sdk:testing)) fails" 1 "test-only sdk project"

  self_test_new_case gradle-multiline-api-preceding-arg-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(
        someVar, project(":sdk:lending:infrastructure")
    )
}
EOF
  self_test_seal
  self_test_run "multi-line api(\\n someVar, project(:sdk:lending:infrastructure)) fails api check" 1 "api"

  self_test_new_case gradle-groovy-add-api-platform-with-arg-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle <<'EOF'
dependencies {
    add 'api',
        platform(someBom,
            project(':sdk:lending:infrastructure'))
}
EOF
  self_test_seal
  self_test_run "Groovy add 'api',\\n platform(someBom,\\n project(...)) fails api check" 1 "api"

  self_test_new_case web-tsconfig-paths-inline-comment-and-trailing-brace-fails
  self_test_add_file web/apps/portal/tsconfig.json <<'EOF'
{
  "compilerOptions": {
    /* note */ "paths": { // closing }
      "@evil/*": ["../../../backend/src/*"]
    }
  }
}
EOF
  self_test_seal
  self_test_run "tsconfig paths with leading block comment and // } fails" 1 "tsconfig path"

  self_test_new_case web-vite-alias-inline-comment-and-trailing-alias-comment-fails
  self_test_add_file web/apps/portal/vite.config.ts <<'EOF'
export default {
  resolve: {
    /* note */ alias: { "@evil": "../../../backend/src" }, // alias: {}
  }
}
EOF
  self_test_seal
  self_test_run "Vite alias with leading block comment and trailing // alias: {} fails" 1 "Vite alias"

  self_test_new_case web-import-inline-block-comment-and-dotdot-fails
  self_test_add_file web/leak.ts <<'EOF'
/* note */ import { Thing } from "..";
EOF
  self_test_seal
  self_test_run "web/leak.ts /* note */ import from '..' fails" 1 "import specifier"

  self_test_new_case web-import-absolute-path-fails
  self_test_add_file web/apps/portal/src/leak.ts <<'EOF'
import { Thing } from "/outside/secret";
EOF
  self_test_seal
  self_test_run "web import from '/outside/secret' fails" 1 "import specifier"

  self_test_new_case gradle-kts-four-quote-raw-string-slash-star-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
val s = """hello"""" + "/*"
dependencies {
    implementation(project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "Kotlin 4-quote raw string + \"/*\" does not hide project(:sdk:testing)" 1 "test-only sdk project"

  self_test_new_case gradle-kts-multiline-raw-string-before-project-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    val s = """
        hello
    """; implementation(project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "Kotlin multi-line raw string before ; implementation(project) fails" 1 "test-only sdk project"

  self_test_new_case gradle-kts-raw-string-inner-quote-and-backslash-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    val a = """a " b"""; val b = """C:\foo\"""; implementation(project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "Kotlin raw strings with inner quote or trailing backslash do not hide project()" 1 "test-only sdk project"

  self_test_new_case gradle-settings-kts-four-quote-raw-string-slash-star-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
val s = """hello"""" + "/*"
include(":sdk:flat")
EOF
  self_test_seal
  self_test_run "settings.gradle.kts 4-quote raw string + \"/*\" does not hide flat :sdk:flat" 1 "lacks a valid DDD layer suffix"

  self_test_new_case gradle-api-dependencies-create-wrapper-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(dependencies.create(project(":sdk:lending:infrastructure")))
}
EOF
  self_test_seal
  self_test_run "api(dependencies.create(project(:sdk:lending:infrastructure))) fails api check" 1 "api"

  self_test_new_case gradle-groovy-add-api-dependencies-create-wrapper-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle <<'EOF'
dependencies {
    add 'api', dependencies.create(project(':sdk:lending:infrastructure'))
}
EOF
  self_test_seal
  self_test_run "Groovy add 'api', dependencies.create(project(...)) fails api check" 1 "api"

  self_test_new_case gradle-implementation-latest-wrapper-and-val-assign-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(
        latest(project(":sdk:testing"))
    )
}
EOF
  self_test_seal
  self_test_run "multi-line implementation(\\n latest(project(:sdk:testing))) fails" 1 "test-only sdk project"

  self_test_new_case gradle-val-latest-assign-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    val dep = latest(project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "val dep = latest(project(:sdk:testing)) fails main-scope check" 1 "test-only sdk project"

  self_test_new_case gradle-multiline-add-api-comma-next-line-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    add(
        "api"
        , project(":sdk:lending:infrastructure")
    )
}
EOF
  self_test_seal
  self_test_run "multi-line add(\\n \"api\"\\n , project(...)) fails api check" 1 "api"

  self_test_new_case web-template-literal-slash-star-and-multiline-import-fails
  self_test_add_file web/apps/portal/src/leak.ts <<'EOF'
const banner = `
  /* not a block comment
`;
import { Thing } from
  "../../../backend/src";
EOF
  self_test_seal
  self_test_run "web multi-line template literal /* + multi-line from import fails" 1 "import specifier"

  self_test_new_case web-multiline-dynamic-import-fails
  self_test_add_file web/apps/portal/src/dyn.ts <<'EOF'
export async function load() {
  return import(
    "../../../backend/src"
  );
}
EOF
  self_test_seal
  self_test_run "web multi-line dynamic import(\\n ...) fails" 1 "import specifier"

  self_test_new_case web-vite-second-alias-block-and-template-literal-fails
  self_test_add_file web/apps/portal/vite.config.ts <<'EOF'
const note = `
  /* not a block comment
`;
export default {
  plugins: [myPlugin({ alias: {} })],
  resolve: {
    alias: { "@evil": "../../../backend/src" }
  }
}
EOF
  self_test_seal
  self_test_run "Vite second alias block after plugin alias: {} and template literal /* fails" 1 "Vite alias"

  self_test_new_case gradle-elvis-test-identifier-no-hijack-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    fallbackTest ?: implementation(project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "fallbackTest ?: implementation(project(:sdk:testing)) fails main-scope check" 1 "test-only sdk project"

  self_test_new_case gradle-groovy-ternary-test-identifier-no-hijack-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle <<'EOF'
dependencies {
    testEnabled ? implementation(project(':sdk:testing')) : null
}
EOF
  self_test_seal
  self_test_run "Groovy testEnabled ? implementation(project(:sdk:testing)) : null fails" 1 "test-only sdk project"

  self_test_new_case gradle-receiver-dependencies-add-api-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    dependencies.add("api", project(":sdk:lending:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "dependencies.add(\"api\", project(:sdk:lending:infrastructure)) fails api check" 1 "api"

  self_test_new_case gradle-this-api-and-conditional-api-fail-closed
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    if (enabled) api(project(":sdk:lending:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "conditional if (enabled) api(project(:sdk:lending:infrastructure)) fails closed" 1 "api"

  self_test_new_case gradle-sdk-layer-underivable-cfg-fails-closed
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:lending:api")
include(":sdk:lending:application")
EOF
  self_test_add_file android/sdk/lending/api/build.gradle.kts <<'EOF'
dependencies {
    add(cfgVar, project(":sdk:lending:application"))
}
EOF
  self_test_seal
  self_test_run ":sdk:lending:api add(cfgVar, project(:sdk:lending:application)) fails closed" 1 "api"

  self_test_new_case web-string-literal-import-before-real-import-fails
  self_test_add_file web/apps/portal/src/desync.ts <<'EOF'
const label = "Click to import"; const mod = await import("../../../../backend/secret");
EOF
  self_test_seal
  self_test_run "JS/TS string literal ending with import does not mask real dynamic import" 1 "import specifier"

  self_test_new_case web-multiline-import-open-paren-next-line-fails
  self_test_add_file web/apps/portal/src/paren.ts <<'EOF'
export async function load() {
  return import
    ("../../../../backend/secret");
}
EOF
  self_test_seal
  self_test_run "JS/TS multi-line import\\n(...) fails" 1 "import specifier"

  self_test_new_case web-vite-ternary-alias-value-fails
  self_test_add_file web/apps/portal/vite.config.ts <<'EOF'
export default {
  resolve: {
    alias: {
      '@leak': isProd ? '../../../backend/src' : './local',
    }
  }
}
EOF
  self_test_seal
  self_test_run "Vite ternary alias value before ':' is scanned and fails" 1 "Vite alias"

  self_test_new_case gradle-receiver-qualified-project-calls-fail
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(this.project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "implementation(this.project(:sdk:testing)) is scanned and fails" 1 "test-only sdk project"

  self_test_new_case gradle-dependencies-project-mapof-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":app")
include(":sdk:lending:domain")
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    implementation(dependencies.project(mapOf("path" to ":sdk:lending:domain")))
}
EOF
  self_test_seal
  self_test_run "implementation(dependencies.project(mapOf(path to :sdk:lending:domain))) fails" 1 "not a public sdk project"

  self_test_new_case gradle-rootproject-and-project-dot-project-fails
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    api(rootProject.project(":sdk:lending:infrastructure"))
}
EOF
  self_test_seal
  self_test_run "api(rootProject.project(:sdk:lending:infrastructure)) fails api check" 1 "api"

  self_test_new_case gradle-multiline-dynamic-add-fails-closed
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    add(
        cfgVar,
        project(":sdk:lending:infrastructure")
    )
}
EOF
  self_test_seal
  self_test_run "multi-line add(\\n cfgVar,\\n project(:sdk:lending:infrastructure)) fails closed" 1 "api"

  self_test_new_case gradle-listof-and-testwrap-no-bypass-fail
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    listOf(api(project(":sdk:lending:infrastructure")))
}
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    testWrap(implementation(project(":sdk:testing")))
}
EOF
  self_test_seal
  self_test_run "listOf(api(...)) and testWrap(implementation(...)) fail closed" 1 "test-only sdk project"

  self_test_new_case gradle-nested-testimpl-impl-and-impl-api-fail
  self_test_add_file android/settings.gradle.kts <<'EOF'
include(":sdk:runtime")
include(":sdk:lending:infrastructure")
include(":app")
include(":sdk:testing")
EOF
  self_test_add_file android/sdk/runtime/build.gradle.kts <<'EOF'
dependencies {
    implementation(
        api(project(":sdk:lending:infrastructure"))
    )
}
EOF
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
    testImplementation(implementation(project(":sdk:testing")))
}
EOF
  self_test_seal
  self_test_run "nested implementation(api(...)) and testImplementation(implementation(...)) fail" 1 "test-only sdk project"

  self_test_new_case web-template-interpolation-and-regex-import-fails
  self_test_add_file web/apps/portal/src/tmpl_regex.ts <<'EOF'
const a = `
  ${"`"}
`;
const re = /`/;
const msg = `${await import("../../../backend/src")}`;
EOF
  self_test_seal
  self_test_run "web template \${} interpolation + regex /\`/ + import in \${} fails" 1 "import specifier"

  self_test_new_case web-vite-multiline-template-closing-line-alias-fails
  self_test_add_file web/apps/portal/vite.config.ts <<'EOF'
export default {
  resolve: {
    alias: {
      "@note": `line1
      line2`, "@evil": "../../../backend/src"
    }
  }
}
EOF
  self_test_seal
  self_test_run "Vite alias after multi-line template literal closing on same line fails" 1 "Vite alias"

  self_test_new_case android-chained-receiver-and-multiarg-project-fail
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
  implementation(project.dependencies.project(":sdk:runtime"), project(":sdk:testing"))
  implementation(rootProject.parent.project(":sdk:testing"))
}
EOF
  self_test_seal
  self_test_run "chained receiver + multi-arg project.dependencies.project fail" 1 "test-only sdk project"

  self_test_new_case android-this-project-followed-by-multiline-test-passes
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
  testImplementation(this.project(":sdk:testing-android"))
  testImplementation(
    project(":sdk:testing-android")
  )
}
EOF
  self_test_seal
  self_test_run "testImplementation(this.project) before multiline testImplementation(project) passes" 0 "check-boundaries: OK"

  self_test_new_case android-multiline-and-string-nested-configs-fail
  self_test_add_file android/app/build.gradle.kts <<'EOF'
dependencies {
  testImplementation(
    implementation(
      project(":sdk:testing")
    )
  )
  testImplementation("implementation"(project(":sdk:testing")))
  testImplementation(wearApp(project(":sdk:testing")))
  add(
    "testImplementation"
    + suffix,
    project(":sdk:testing")
  )
}
EOF
  self_test_seal
  self_test_run "multi-line/string/wearApp nested configs & add(str+expr) fail" 1 "test-only sdk project"

  self_test_new_case web-tsx-closing-tag-and-regex-blocks-fail
  self_test_add_file web/apps/portal/src/jsx_checks.tsx <<'EOF'
export const el = <div>hi</div>; import { Secret } from "../../../../backend/src";
export function render() {
  if (cond) /`/;
  if (cond) {} /`/;
  const ratio = cfg.default / total; count++ / total;
  const s = `${<div>hi</div>}`;
  return s;
}
import { Secret2 } from "../../../../backend/src";
EOF
  self_test_seal
  self_test_run "TSX closing tag, if/block regex, .default & count++ before import fail" 1 "import specifier"

  self_test_new_case web-vite-alias-template-quoted-key-and-static-tmpl-fail
  self_test_add_file web/apps/portal/vite.config.ts <<'EOF'
export default {
  resolve: {
    "alias": {
      "@note": `${label}`,
      "@evil": `../../../backend/src`
    }
  }
}
EOF
  self_test_seal
  self_test_run "Vite quoted alias with template interpolation + static template fail" 1 "Vite alias"

  self_test_gradle_rejection gradle.kts 'add("testImplementation"
    + suffix, project(":sdk:testing"))'
  self_test_gradle_rejection gradle "add('testImplementation'
    + suffix, project(':sdk:testing'))"
  self_test_gradle_rejection gradle "testImplementation(implementation project(':sdk:testing'))"
  self_test_gradle_rejection gradle "testImplementation(add 'implementation', project(':sdk:testing'))"
  self_test_gradle_rejection gradle "add 'testImplementation',
    implementation project(':sdk:testing')"
  self_test_gradle_rejection gradle.kts 'testImplementation(
    implementation
    (project(":sdk:testing"))
  )'
  self_test_gradle_rejection gradle.kts 'testImplementation(
    "implementation"
    (project(":sdk:testing"))
  )'
  self_test_gradle_rejection gradle.kts 'implementation(project(":sdk:kernel").project(":sdk:testing"))'
  self_test_gradle_rejection gradle.kts 'implementation(project(":sdk:kernel").dependencies.project(":sdk:testing"))'
  self_test_one_file android/sdk/lending/api/build.gradle.kts "a computed add configuration fails the api check" 1 "may expose only :sdk:kernel" <<'EOF'
dependencies {
  add("implementation"
      .replace("implementation", "api"),
      project(":sdk:lending:application"))
}
EOF
  self_test_one_file android/app/build.gradle.kts "a literal add name accepts the comma on the next line" 0 "check-boundaries: OK" <<'EOF'
dependencies {
  add("testImplementation"
      , project(":sdk:testing-android"))
}
EOF

  # Exercise each lexer cue independently through both consumers.
  local declaration prefix key
  for declaration in 'export function render(): string { return "ok"; }' \
    'class Foo {}' 'interface Config { a: number }' 'enum Mode { Ready }' \
    'namespace Tools {}' 'try {} catch {}' 'const ok = x <' \
    'type Config = { a: number }' 'export type Config = [{ a: number }]' \
    'function f(): [{ a: number }] { return [{a: 1}]; }' \
    'function f(): readonly { a: number }[] { return []; }' \
    'function f(x: unknown): x is { a: number }[] { return true; }' \
    'function f(x: unknown): x is { a: number } | null { return true; }' \
    'function f(): keyof { a: number } | null { return null; }' \
    'function f<T>(): T extends infer U extends { a: number } ? U : never { throw 0; }' \
    'function f(): typeof obj { return obj; }' \
    'function f(x: unknown): asserts x is { a: number }[] { }' \
    'type asserts = number; function f(): asserts { return 1; }' \
    'import { x } from "./ok"' 'import "./ok"' 'import { defineConfig } from "vite"' \
    'const a = 1; export { a }' 'export * from "./ok"' \
    'declare global { interface Window {} }' 'declare module "foo" { export const x: number }' \
    'declare function f(): { a: number }' \
    'export function f<T>(): T extends { a: number } ? { b: number } : { c: number } { return {} as any; }' \
    'loop: { break loop; }' $'const a = 1\n{ const b = 2 }'; do
    prefix="$declaration"$'\n''/`/.test("x");'
    self_test_one_file web/apps/portal/src/main.ts "import after $declaration and regex" 1 "import specifier" <<EOF
$prefix
import { Secret } from "../../../../backend/src";
EOF
    self_test_one_file web/apps/portal/vite.config.ts "alias after $declaration and regex" 1 "Vite alias" <<EOF
$prefix
export default { resolve: { alias: { "@evil": "../../../backend/src" } } };
EOF
  done
  for key in 'alias /* comment */' $'alias\n ' $'"alias" // comment\n ' '["alias"]' '[`alias`]'; do
    self_test_one_file web/apps/portal/vite.config.ts "Vite alias key ${key//$'\n'/ } before colon" 1 "Vite alias" <<EOF
export default { resolve: { $key: { "@evil": "../../../backend/src" } } };
EOF
  done

  self_test_one_file web/apps/portal/tsconfig.json "duplicate paths after a closed object" 1 "tsconfig path" <<'EOF'
{ "compilerOptions": {
  "paths": {},
  "paths": { "@evil/*": ["../../../backend/src/*"] }
} }
EOF

  self_test_one_file web/apps/portal/tsconfig.json "duplicate paths on one line" 1 "tsconfig path" <<'EOF'
{ "compilerOptions": { "paths": {}, "paths": { "@evil/*": ["../../../backend/src/*"] } } }
EOF
  self_test_one_file web/apps/portal/tsconfig.json "paths ends before unrelated compiler options" 0 "check-boundaries: OK" <<'EOF'
{ "compilerOptions": { "paths": {}, "outDir": "../../../build" } }
EOF
  self_test_one_file web/apps/portal/src/division.ts "division after a class expression keeps its import" 1 "import specifier" <<'EOF'
const ratio = class {} / (await import("../../../../backend/src")).size;
EOF
  self_test_one_file web/apps/portal/vite.config.ts "Vite ignores member names, non-keys and paths used as alias keys" 0 "check-boundaries: OK" <<'EOF'
const target = config.alias /* unrelated */ || "../../../backend/src";
const fallback = enabled ? config["alias"] : "../../../backend/src";
export default { resolve: { alias: { "../../../backend/src" /* key */ : "./local" } } };
EOF
  self_test_one_file android/app/build.gradle.kts "test configuration applies through a multiline project chain" 0 "check-boundaries: OK" <<'EOF'
dependencies {
  testImplementation(project(
    ":sdk:runtime"
  ).dependencies.project(":core:testing").project(":sdk:testing-android"))
}
EOF
  self_test_one_file android/app/build.gradle "paren-less test dependency keeps its configuration on the next receiver" 0 "check-boundaries: OK" <<'EOF'
dependencies {
  testImplementation project(':sdk:runtime')
    .project(':sdk:testing-android')
}
EOF
  self_test_one_file android/app/build.gradle.kts "comma starts the next test dependency after a string argument" 0 "check-boundaries: OK" <<'EOF'
dependencies {
  testImplementation("org.example:lib:1"
    , project(":sdk:testing-android"))
}
EOF
  self_test_one_file web/apps/portal/src/generic.ts "generic function return type followed by regex" 1 "import specifier" <<'EOF'
export function render(): Record<string, number> { return {}; }
/`/.test("x");
import { Secret } from "../../../../backend/src";
EOF

  local method quote expression receiver
  for method in import require; do
    self_test_one_file web/apps/portal/src/main.ts "$method with a static template" 1 "import specifier" <<EOF
const mod = $method(\`../../../../backend/src\`);
EOF
    for expression in '"../../../../backend/src"' '`../../../../backend/src`'; do
      self_test_one_file web/apps/portal/src/main.ts "parenthesized $method($expression)" 1 "import specifier" <<EOF
const mod = $method(($expression));
EOF
    done
  done
  local spec
  for spec in '"\.\./\.\./\.\./\.\./backend/src"' \
    '"\u002e\u002e/../../../backend/src"' '"\x2e\x2e/../../../backend/src"' \
    '"\u{2e}\u{2e}/../../../backend/src"'; do
    self_test_one_file web/apps/portal/src/main.ts "escaped import $spec" 1 "import specifier '../../../../backend/src'" <<EOF
import { Secret } from $spec;
EOF
  done
  self_test_one_file web/apps/portal/src/main.ts "Unicode escapes in a static template" 1 "import specifier '../../../../backend/src'" <<'EOF'
const mod = import(`\u002e\u002e/../../../backend/src`);
EOF
  self_test_one_file web/apps/portal/vite.config.ts "escaped slashes in an alias" 1 "Vite alias '../../../backend/src'" <<'EOF'
export default {resolve: {alias: {x: "..\/..\/..\/backend\/src"}}};
EOF
  self_test_one_file web/apps/portal/src/main.ts "escaped backslash is decoded once" 0 "check-boundaries: OK" <<'EOF'
const mod = import("\\u002e\\u002e/../../../backend/src");
EOF
  self_test_one_file web/apps/portal/src/main.ts "a control escape stays in its path segment" 1 "resolves outside web/" <<'EOF'
const mod = import("./dir\npart/../../../../../backend/src");
EOF
  for quote in '"' "'"; do
    # printf writes the exact backslash and CRLF bytes, including consecutive continuations.
    printf 'import { Secret } from %s../../../\\\r\n../back\\\r\nend/src%s;\r\n' "$quote" "$quote" \
      > "$TMP/continued-import"
    self_test_one_file web/apps/portal/src/main.ts "line-continued import ($quote)" 1 "import specifier '../../../../backend/src'" < "$TMP/continued-import"
    printf 'export default {resolve:{alias:{x:%s../../\\\n../backend/src%s}}};\n' "$quote" "$quote" \
      > "$TMP/continued-alias"
    self_test_one_file web/apps/portal/vite.config.ts "line-continued alias ($quote)" 1 "Vite alias '../../../backend/src'" < "$TMP/continued-alias"
  done
  self_test_one_file web/apps/portal/src/main.ts "dynamic templates and tagged calls are not static imports" 0 "check-boundaries: OK" <<'EOF'
const a = import(`../../../../backend/${part}`);
const b = require`../../../../backend/src`;
const c = import(`..
/../../../backend/src`);
EOF
  self_test_one_file web/apps/portal/src/main.ts "a completed type alias cannot turn later division into regex" 1 "import specifier" <<'EOF'
type Dict = Record<string, number>
const n = size
  / (await import("../../../../backend/src")).length / 2;
EOF
  local decl
  for decl in 'type Handler = () => void' 'declare function f(): void' 'declare function f(): number | void' \
    'type Fn = () => { a: number }' 'type Fn = () => {}' 'type Fn = (x: number) => { a: number }'; do
    self_test_one_file web/apps/portal/src/a.ts "division after $decl and a variable" 1 "import specifier '../../../../backend/src'" <<EOF
$decl
const ratio = total
  / 2; const sep = "/"; import { Secret } from "../../../../backend/src"
EOF
  done
  for expression in '+x' '-x' '!x' '~x' '++x' '--x' '10' '.5' '[1][0]' '(x)' \
    '"hi".length' "'hi'.length" '`hi`.length' '`hi ${x}`.length'; do
    self_test_one_file web/apps/portal/src/a.ts "division in $expression after a type alias" 1 "import specifier '../../../../backend/src'" <<EOF
type A = number
$expression
/ 2; const sep = "/"; import { Secret } from "../../../../backend/src"
EOF
  done
  for decl in 'import data from "./ok.json" with { type: "json" }' 'import "./ok.css" with { type: "css" }' \
    'export { data } from "./ok.json" with { type: "json" }' 'export type { A } from "./ok.json" with { type: "json" }' \
    'import data from "./ok.json" assert { type: "json" }' 'export * from "./ok.json" assert { type: "json" }' \
    'declare module "*.svg"' 'export as namespace Foo' $'export as namespace\nFoo' \
    $'type Choice<T> = T extends { a: number }\n  ? Record<string, T>\n  : T' \
    $'type Fn = <T extends Record<string, number>>\n  (x: T) => T' \
    $'declare function f<T extends Record<string, number>>\n  (x: T): void' \
    $'type Handler = () => void\ntype Alias = number' $'type A = Record<string, number>\ntype B = number' \
    $'declare function f(): void\ntype Alias = number' $'type Handler = () => void\n{ const b = 2 }' \
    $'type A = Record<string, number>\n{ const b = 2 }' $'declare const x: void\n{ const b = 2 }' \
    $'type Handler = () => void\nloop: { break loop }' $'type A = Record<string, number>\nloop: { break loop }' \
    'debugger'; do
    self_test_one_file web/apps/portal/src/a.ts "regex after ${decl//$'\n'/ }" 1 "import specifier '../../../../backend/src'" <<EOF
$decl
/\`/.test("x")
import { Secret } from "../../../../backend/src"
EOF
  done
  for expression in 'for (;;) { if (ok) break' 'outer: for (;;) { if (ok) break outer' \
    'for (;;) { if (ok) continue' 'outer: for (;;) { if (ok) continue outer'; do
    self_test_one_file web/apps/portal/src/a.ts "import after $expression and regex" 1 "import specifier '../../../../backend/src'" <<EOF
$expression
/\`/.test("x") }
import { Secret } from "../../../../backend/src"
EOF
  done
  self_test_one_file web/apps/portal/src/a.ts "member division and a local import stay inside web" 0 "check-boundaries: OK" <<'EOF'
type Fn = () => { a: number }
const ratio = obj.break
  / 2; const sep = "/"; import { local } from "./local"
EOF
  self_test_one_file web/apps/portal/src/a.ts "division after a private member keeps its import" 1 "import specifier '../../../../backend/src'" <<'EOF'
class C { #break = 1; ratio() { return this.#break
  / (require("../../../../backend/src").size) / 2 } }
EOF
  self_test_one_file web/apps/portal/src/a.ts "parenthesized expression after a completed generic reference" 1 "import specifier '../../../../backend/src'" <<'EOF'
type Dict = Record<string, number>
(value)
/ 2; const sep = "/"; import { Secret } from "../../../../backend/src"
EOF
  self_test_one_file web/apps/portal/vite.config.ts "Vite alias after attributed import and regex" 1 "Vite alias '../../../backend/src'" <<'EOF'
import pkg from "./package.json" with { type: "json" }
/`/.test("x")
export default { resolve: { alias: { "@evil": "../../../backend/src" } } }
EOF
  for decl in 'type Callback = () => void' 'type Fn = () => { a: number }'; do
    self_test_one_file web/apps/portal/vite.config.ts "Vite alias after $decl and division" 1 "Vite alias '../../../backend/src'" <<EOF
$decl
const ratio = total
  / 2; const sep = "/"; export default { resolve: { alias: { "@evil": "../../../backend/src" } } }
EOF
  done
  self_test_one_file web/apps/portal/vite.config.ts "Vite alias after consecutive type declarations" 1 "Vite alias '../../../backend/src'" <<'EOF'
type Handler = () => void
type Alias = number
/`/.test("x")
export default { resolve: { alias: { "@evil": "../../../backend/src" } } }
EOF
  for expression in 'getBuilder()<string, string>' 'builders[0]<string, string>' 'buildAliases!<string, string>' \
    'buildAliases?.<string, string>' '(buildAliases)<string, string>' 'buildAliases<-1, string>' \
    'buildAliases<<T = string>(x: T) => T, string>'; do
    self_test_one_file web/apps/portal/vite.config.ts "Vite alias passed to $expression" 1 "Vite alias '../../../backend/src'" <<EOF
export default { resolve: { alias: $expression({ "@evil": "../../../backend/src" }) } };
EOF
  done
  for expression in 'isProd ? {} : {x: "../../../backend/src"}' \
    'isProd ? {} as Record<string, -1> : { "@evil": "../../../backend/src" }' \
    'a < [buildAliases({ "@evil": "../../../backend/src" })].length | b > (0) ? {} : {}' \
    'a < { "@evil": "../../../backend/src" }["@evil"].length & b > (0) ? {} : {}' \
    'a < [{ find: "@evil", replacement: "../../../backend/src" }].length * 1 > (0) ? {} : {}' \
    'a < [buildAliases({ x: "../../../backend/src" })] > (0)' \
    'a < [{ x: "../../../backend/src" }] * 1 > (0)' 'a < [{ x: "../../../backend/src" }] ^ 1 > (0)' \
    'a < ~[{ x: "../../../backend/src" }] > (0)' 'a < ![{ x: "../../../backend/src" }] > (0)' \
    'a < b ? { "@evil": "../../../backend/src" } : c > d ? {} : {}' \
    'a < b ? [{ find: "@evil", replacement: "../../../backend/src" }] : c > d ? [] : []' \
    'a < b ? buildAliases({ "@evil": "../../../backend/src" }) : c > d ? {} : {}' \
    'a < b && count({ "@evil": "../../../backend/src" }) > 0 ? {} : {}' \
    'a < b || count({ "@evil": "../../../backend/src" }) > (min)' \
    'a < b === count({ "@evil": "../../../backend/src" }) > (min)' \
    'a < count({ "@evil": "../../../backend/src" }) > limit' \
    'a < count({ "@evil": "../../../backend/src" }) > (min)' \
    'a < (b ? { "@evil": "../../../backend/src" } : c) > (min)' \
    'a < (b && count({ "@evil": "../../../backend/src" })) > (min)' \
    'a < (b = count({ "@evil": "../../../backend/src" })) > (min)' \
    'getLimit() < count({ "@evil": "../../../backend/src" }) > (min)' \
    'buildAliases<Record<string, string>>({ "@evil": "../../../backend/src" })' \
    'buildAliases<Box<T extends U ? X : Y>, string>({ "@evil": "../../../backend/src" })' \
    'Object.assign({}, {x: "../../../backend/src"})' \
    '[].concat([{find: "x", replacement: "../../../backend/src"}])' \
    'buildAliases<string, string>({x: "../../../backend/src"})' \
    'Object.assign<Record<string, string>, Record<string, string>>({}, {x: "../../../backend/src"})' \
    'isProd ? {} as Record<string, string> : {x: "../../../backend/src"}' \
    'buildAliases({x: "./local"}, {y: "../../../backend/src"})'; do
    self_test_one_file web/apps/portal/vite.config.ts "Vite alias expression $expression" 1 "Vite alias" <<EOF
export default { resolve: { alias: $expression } };
EOF
  done
  for expression in 'myAliases' 'buildAliases({}, [])' '{x: "./local"}' \
    'getBuilder()<"../../../backend/src", -1>({})' 'buildAliases<<T = "../../../backend/src">() => T, -.5>({})' \
    'a < [buildAliases({ x: "./local" })].length * 2 > (0) ? {} : {}' \
    'a < b' 'a < b ? {} : {}' 'buildAliases<string, string>({})' \
    'buildAliases<Record<string, "../../../backend/src">>({})' \
    'buildAliases<T extends Box<U> ? "../../../backend/src" : U, V>({})' \
    'buildAliases<{ method?<T = V>(arg?: T): T; path?: "../../../backend/src" }, [A?, B?]>({})'; do
    self_test_one_file web/apps/portal/vite.config.ts "sibling after alias $expression" 0 "check-boundaries: OK" <<EOF
export default { resolve: { alias: $expression, customRoot: "../../../outside" } };
EOF
  done
  self_test_one_file web/apps/portal/vite.config.ts "semicolon ends an alias before a sibling type member" 0 "check-boundaries: OK" <<'EOF'
interface Options { alias: Aliases; customRoot: "../../../outside" }
EOF
  self_test_gradle_rejection gradle "testImplementation(\"implementation\" project(':sdk:testing'))"
  self_test_gradle_rejection gradle "add 'testImplementation',
    'implementation' project(':sdk:testing')"
  self_test_gradle_rejection gradle.kts 'testImplementation(`implementation`(project(":sdk:testing")))'
  for receiver in 'implementation!!' '"implementation"!!' '("implementation"!!).invoke' '("implementation"!!)' \
    '(("implementation")!!).invoke' '"implementation"!!!!.invoke'; do
    self_test_gradle_rejection gradle.kts "testImplementation($receiver(project(\":sdk:testing\")))"
  done
  self_test_gradle_rejection gradle.kts 'testImplementation(
  "implementation"!!
    (project(":sdk:testing"))
)'
  for receiver in '("implementation")' '(implementation).invoke'; do
    self_test_gradle_rejection gradle.kts "testImplementation(if (true) $receiver(project(\":sdk:testing\")) else project(\":sdk:kernel\"))"
  done
  self_test_gradle_rejection gradle.kts 'testImplementation(if (false) project(":sdk:kernel") else ("implementation")(project(":sdk:testing")))'
  self_test_gradle_rejection gradle.kts 'testImplementation(if (matches(")", other())) (implementation)(project(":sdk:testing")) else null)'
  self_test_gradle_rejection gradle.kts 'testImplementation(
    if (
      condition()
    ) ("implementation")(project(":sdk:testing")) else null
  )'
  for method in '"implementation"' 'implementation' '`implementation`'; do
    self_test_gradle_rejection gradle.kts "testImplementation($method.invoke(project(\":sdk:testing\")))"
  done
  for receiver in $'"implementation"\n    .invoke' $'implementation.\n    invoke' \
    $'implementation.invoke\n    ' $'"implementation".invoke\n    ' $'`implementation`\n    .invoke' \
    '"implementation"?.invoke' '"implementation"!!.invoke' 'implementation?.invoke' \
    '("implementation")' '(implementation)' '("implementation").invoke' \
    $'((implementation))!!\n    .\n    /* name */ `invoke`\n    '; do
    self_test_gradle_rejection gradle.kts "testImplementation(
    $receiver(project(\":sdk:testing\"))
  )"
  done
  for receiver in '("implementation")' '(@Suppress("unused") ("implementation"))' \
    '(if (true) "implementation" else "api")' '(run { "implementation" })' \
    '(when (1) { else -> "implementation" })' '(@Suppress("unused") "implementation").let { it }'; do
    self_test_gradle_rejection gradle.kts "implementation(project(\":sdk:kernel\"))
  testImplementation($receiver(project(\":sdk:testing\")))"
  done
  self_test_one_file android/app/build.gradle.kts "a preceding dependency preserves direct test scope" 0 "check-boundaries: OK" <<'EOF'
dependencies {
  implementation(project(":sdk:runtime"))
  testImplementation(project(":sdk:testing-android"))
}
EOF
  self_test_one_file android/app/build.gradle.kts "string chains and invoked factory results keep test scope" 0 "check-boundaries: OK" <<'EOF'
dependencies {
  testImplementation(
    "foo"
      .let { project(":sdk:testing-android") }
  )
  testImplementation(factory("implementation").invoke(project(":sdk:testing-android")))
  testImplementation(factory("implementation")(project(":sdk:testing-android")))
  testImplementation(getFactory()("implementation")!!(project(":sdk:testing-android")))
  testImplementation(factory!!("implementation"!!)(project(":sdk:testing-android")))
}
EOF
  self_test_one_file android/app/build.gradle.kts "quoted Gradle argument and backtick modifier keep test scope" 0 "check-boundaries: OK" <<'EOF'
dependencies {
  testImplementation("implementation", `testFixtures`(project(":sdk:testing-android")))
}
EOF
  for receiver in '.parent' '.rootProject' '.parent.dependencies' '.also { }' \
    '.parent!!' '.parent?' '.apply { }' '.let { it }' \
    '.also { log(":sdk:kernel") }' $'\n      .dependencies\n      '; do
    self_test_gradle_rejection gradle.kts "implementation(project(\":sdk:kernel\")$receiver.project(\":sdk:testing-android\"))"
    self_test_one_file android/app/build.gradle.kts "test scope follows project receiver ${receiver//$'\n'/ }" 0 "check-boundaries: OK" <<EOF
dependencies {
  testImplementation(project(":sdk:runtime")$receiver.project(":sdk:testing-android"))
}
EOF
  done
  for receiver in 'parent!!' 'parent?' 'rootProject.childProjects["sdk"]!!'; do
    self_test_gradle_rejection gradle.kts "implementation($receiver.project(\":sdk:testing-android\"))"
  done
  self_test_one_file android/app/build.gradle.kts "nullable parent receivers preserve test scope" 0 "check-boundaries: OK" <<'EOF'
dependencies {
  testImplementation(parent!!.project(":sdk:testing-android"))
  testImplementation(parent?.project(":sdk:testing-android"))
}
EOF
  self_test_gradle_rejection gradle.kts 'implementation(
    project(":sdk:kernel").also {
      println("ok")
    }.project(":sdk:testing-android")
  )'
  self_test_one_file android/app/build.gradle.kts "test scope around a multiline scope function" 0 "check-boundaries: OK" <<'EOF'
dependencies {
  testImplementation(
    project(":sdk:runtime").also {
      println("ok")
    }.project(":sdk:testing-android")
  )
}
EOF
  self_test_one_file android/app/build.gradle.kts "a separate receiver cannot inherit test scope" 1 "test-only sdk project" <<'EOF'
dependencies {
  testImplementation(project(":sdk:runtime"))
  implementation(parent.project(":sdk:testing-android"))
}
EOF
  self_test_one_file web/apps/portal/tsconfig.json "multiline baseUrl with JSONC between tokens" 1 "tsconfig baseUrl" <<'EOF'
{ "compilerOptions": { "baseUrl"
  /* comment */ : // value below
  "../../../backend" } }
EOF
  self_test_one_file web/apps/portal/tsconfig.json "paths resolves against a later multiline baseUrl" 1 "tsconfig path" <<'EOF'
{ "compilerOptions": { "paths": { "@ui/*": ["src/*"] }, "baseUrl":
  "../../packages/ui" } }
EOF
  self_test_one_file web/apps/portal/tsconfig.json "JSONC comments, escaped quotes and unrelated options" 0 "check-boundaries: OK" <<'EOF'
{ "tool": { "baseUrl": "../../../backend" }, "compilerOptions": {
  /* "baseUrl":
    "../../../backend", */ "paths": {}, "outDir": "../../../build",
  "note": "\"baseUrl\": \"../../../backend\""
} }
EOF
  for key in 'baseUrl' '\u0062aseUrl'; do
    self_test_one_file web/apps/portal/tsconfig.json "escaped baseUrl with key $key" 1 "tsconfig baseUrl '../../../backend'" <<EOF
{ "compilerOptions": { "$key": "\u002e\u002e/\u002e\u002e/\u002e\u002e/backend" } }
EOF
  done
  for key in 'paths' '\u0070aths'; do
    self_test_one_file web/apps/portal/tsconfig.json "escaped paths with key $key" 1 "tsconfig path '../../../backend/*'" <<EOF
{ "compilerOptions": { "$key": { "@evil/*": ["\u002e\u002e/\u002e\u002e/\u002e\u002e/backend/*"] } } }
EOF
  done
  for expression in 'file:../../../backend' 'link:../../../backend' 'workspace:*' \
    '\u0066ile:../../../backend' '\u0077orkspace:*'; do
    self_test_one_file web/apps/portal/package.json "multiline manifest dependency $expression" 1 "dependency 'external'" <<EOF
{ "dependencies": { "external"
  :
  "$expression" } }
EOF
  done
  self_test_new_case multiline-package-name
  self_test_add_file web/packages/ui/package.json <<'EOF'
{ "name"
  :
  "@fixture/ui" }
EOF
  self_test_add_file web/apps/portal/package.json <<'EOF'
{ "dependencies": { "@fixture/ui":
  "workspace:*" } }
EOF
  self_test_seal
  self_test_run "multiline workspace name resolves a multiline dependency" 0 "check-boundaries: OK"
  # Paths are read verbatim: git quotes a non-ASCII name unless it lists them with -z.
  local accented=$'caf\303\251'
  self_test_one_file "web/apps/portal/public/$accented.txt" "a non-ASCII tracked path is attributed to its root" 0 \
    "check-boundaries: OK" <<<"text"
  self_test_one_file "web/apps/portal/src/$accented.ts" "an import in a non-ASCII path is named" 1 \
    "web/apps/portal/src/$accented.ts:1: import specifier '../../../../backend/src'" <<'EOF'
import { Secret } from "../../../../backend/src"
EOF
  self_test_one_file "android/app/$accented/build.gradle.kts" "a Gradle file in a non-ASCII path is scanned" 1 \
    ":sdk:testing is a test-only sdk project" <<'EOF'
dependencies { implementation(project(":sdk:testing")) }
EOF
  self_test_one_file "web/apps/portal/public/a"$'\n'"b.txt" "a tracked path with a newline stops the scan" 2 \
    "a tracked path contains a newline" <<<"text"

  # C includes: repo-root angle-bracket and -I. quoted includes across all targets.
  self_test_one_file c/tests/a.c "angle include to backend fails" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
#include <backend/crates/x.h>
EOF
  self_test_one_file c/tests/a.c "preprocessor-indented angle include to backend fails" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
# include <backend/crates/x.h>
EOF
  self_test_one_file c/tests/a.c "angle include to desktop fails" 1 \
    "include edge c-lib -> desktop" <<'EOF'
#include <desktop/crates/y.h>
EOF
  self_test_one_file c/tests/a.c "angle include to graphics fails" 1 \
    "include edge c-lib -> graphics" <<'EOF'
#include <graphics/shaders/g.h>
EOF
  self_test_one_file c/tests/a.c "angle include to web fails" 1 \
    "include edge c-lib -> react-web" <<'EOF'
#include <web/apps/web/src/w.h>
EOF
  self_test_one_file c/tests/a.c "angle include to ios/swift-sdk fails" 1 \
    "include edge c-lib -> swift-sdk" <<'EOF'
#include <ios/swift-sdk/Sources/s.h>
EOF
  self_test_one_file c/tests/a.c "angle include to macos/macos-app fails" 1 \
    "include edge c-lib -> macos-app" <<'EOF'
#include <macos/macos-app/Sources/m.h>
EOF
  self_test_one_file c/tests/a.c "angle include under config root resolves under no registry root" 1 \
    "resolves under no registry root" <<'EOF'
#include <.code-generation-config/config/cfg.h>
EOF
  self_test_one_file c/tests/a.c "quoted repo-root include to backend fails" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
#include "backend/crates/x.h"
EOF
  self_test_one_file c/tests/a.c "quoted repo-root include with angle comment still checks quote target" 1 \
    "include edge c-lib -> desktop" <<'EOF'
#include "desktop/crates/y.h" // <stdio.h>
EOF
  self_test_one_file c/tests/a.c "angle traversal include to backend fails" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
#include <foo/../../../backend/crates/x.h>
EOF
  self_test_one_file c/tests/a.c "relative include to backend fails" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
#include "../../backend/crates/x.h"
EOF
  self_test_one_file c/tests/a.c "angle include to SDK source fails" 1 \
    "reaches a rust-sdk source path" <<'EOF'
#include <sdk/include/y.h>
EOF
  self_test_one_file c/examples/main.c "quoted repo-root include to SDK source fails" 1 \
    "reaches a rust-sdk source path" <<'EOF'
#include "sdk/include/y.h"
EOF
  self_test_one_file c/tests/abi/test_core.c "relative include to SDK source fails" 1 \
    "reaches a rust-sdk source path" <<'EOF'
#include "../../../sdk/crates/hidden.h"
EOF
  self_test_one_file c/tests/a.c "system and own C includes pass" 0 \
    "check-boundaries: OK" <<'EOF'
#include <stdio.h>
#include <sys/stat.h>
#include <c/include/core.h>
#include "helper.h"
EOF
  self_test_new_case c-include-local-shadow
  self_test_add_file c/tests/backend/crates/x.h <<<'/* local shadow */'
  self_test_add_file c/tests/a.c <<'EOF'
#include "backend/crates/x.h"
EOF
  self_test_seal
  self_test_run "quoted include prefers a tracked local header over repo root" 0 "check-boundaries: OK"
  self_test_new_case c-include-untracked-shadow
  self_test_add_file c/tests/a.c <<'EOF'
#include "backend/crates/x.h"
EOF
  self_test_seal
  # Written after the index is sealed: only the working tree holds the shadow.
  self_test_add_file c/tests/backend/crates/x.h <<<'/* untracked shadow */'
  self_test_run "an untracked local shadow does not hide a repo-root include" 1 \
    "include edge c-lib -> rust-backend"
  self_test_one_file c/tests/a.c "dot-prefixed angle include to backend fails" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
#include <./backend/crates/x.h>
EOF
  self_test_one_file c/tests/a.c "dot-prefixed quoted include to backend fails" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
#include "./backend/crates/x.h"
EOF
  self_test_one_file c/tests/a.c "repeated dot prefixes and slashes still reach backend" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
#include <././/backend/crates/x.h>
EOF
  # A top-level name alone is no repo-root path: <android/...> is the NDK's, from any native source.
  self_test_new_case c-include-ndk-headers
  self_test_add_file c/src/jni/a.c <<'EOF'
#include <android/log.h>
#include <android/native_window_jni.h>
#include "android/log.h"
EOF
  self_test_add_file graphics/crates/android/presentation/native/a.c <<'EOF'
#include <android/log.h>
#include <android/native_window_jni.h>
EOF
  self_test_add_file android/graphics/src/main/cpp/a.c <<'EOF'
#include <android/log.h>
#include "android/native_window_jni.h"
EOF
  self_test_add_file android/sdk/shared/ffi/infrastructure/src/main/cpp/a.c <<'EOF'
#include <android/log.h>
#include <android/native_window_jni.h>
EOF
  self_test_seal
  self_test_run "NDK headers pass from c, graphics, android/graphics and android/sdk sources" 0 \
    "check-boundaries: OK"
  self_test_one_file c/src/a.c "bare ios/, macos/ and web/ spellings are no repo-root paths" 0 \
    "check-boundaries: OK" <<'EOF'
#include <ios/x.h>
#include <macos/x.h>
#include <web/x.h>
#include "ios/y.h"
EOF
  self_test_new_case c-include-tracked-bare-root-file
  self_test_add_file ios/x.h <<<'/* a stray tracked header */'
  self_test_add_file c/src/a.c <<'EOF'
#include <ios/x.h>
EOF
  self_test_seal
  self_test_run "a tracked file under a bare top-level name is still a repo-root include" 1 \
    "c/src/a.c:1: include 'ios/x.h' resolves under no registry root"
  # c-lib's own convention: a feature header under -Ic/src, its folder named like a registry root.
  self_test_new_case c-include-feature-named-like-root
  self_test_add_file c/src/graphics/cx_native_graphics.h <<<'/* graphics feature */'
  self_test_add_file c/src/web/cx_native_web.h <<<'/* web feature */'
  self_test_add_file c/src/vad/x.c <<'EOF'
#include "graphics/cx_native_graphics.h"
#include <graphics/cx_native_graphics.h>
#include "web/cx_native_web.h"
#include <web/cx_native_web.h>
EOF
  self_test_seal
  self_test_run "a tracked c-lib feature header named like a root stays in c-lib" 0 \
    "check-boundaries: OK"
  self_test_one_file c/src/vad/x.c "the same spelling without the tracked c-lib header reaches graphics" 1 \
    "include edge c-lib -> graphics" <<'EOF'
#include "graphics/cx_native_graphics.h"
EOF
  self_test_new_case c-include-suffix-in-other-target
  self_test_add_file desktop/vendor/backend/crates/x.h <<<'/* desktop vendored copy */'
  self_test_add_file c/src/a.c <<'EOF'
#include "backend/crates/x.h"
EOF
  self_test_seal
  self_test_run "a header that ends in the spelling inside another target does not count" 1 \
    "include edge c-lib -> rust-backend"
  # Bytes: a NUL byte, a byte that is not UTF-8 and a byte order mark never hide a directive.
  self_test_one_file c/tests/a.c "a NUL byte earlier in the file does not hide an include" 1 \
    "include edge c-lib -> rust-backend" < <(printf 'int x;\0\n#include <backend/crates/x.h>\n')
  self_test_one_file c/tests/a.c "a NUL byte after the directive does not hide it" 1 \
    "include edge c-lib -> rust-backend" < <(printf '#include <backend/crates/x.h> /* \0 */\n')
  self_test_one_file c/tests/a.c "a non-UTF-8 byte after the directive does not hide it" 1 \
    "include edge c-lib -> rust-backend" < <(printf '#include <backend/crates/x.h> // \377\n')
  self_test_one_file c/tests/a.c "a non-UTF-8 byte inside the spelling does not hide it" 1 \
    "include edge c-lib -> rust-backend" < <(printf '#include "backend/crates/caf\351.h"\n')
  self_test_one_file c/tests/a.c "a byte order mark before a first-line include does not hide it" 1 \
    "include edge c-lib -> rust-backend" < <(printf '\357\273\277#include <backend/crates/x.h>\n')
  self_test_one_file ios/swift-app/Sources/a.swift "a NUL byte does not hide an ios reference" 1 \
    "an ios file reaches another workspace" < <(printf 'let a = "\0"\nlet p = "../backend/x"\n')
  self_test_one_file ios/swift-app/Sources/a.swift "a non-UTF-8 byte does not hide an ios reference" 1 \
    "an ios file reaches another workspace" < <(printf 'let p = "../backend/x" // \377\n')
  # swift-sdk -> rust-sdk is artefact-only: a C directive is no comment, and no include reaches sdk/.
  self_test_one_file ios/swift-sdk/Sources/CoreShim/include/a.h "a relative swift-sdk include into sdk/crates fails" 1 \
    "an ios file reaches another workspace" <<'EOF'
#include "../../../../../sdk/crates/shared/x.h"
EOF
  self_test_one_file ios/swift-sdk/Sources/CoreShim/include/a.h "a repo-root swift-sdk include into sdk/crates fails" 1 \
    "include 'sdk/crates/shared/x.h' reaches a rust-sdk source path" <<'EOF'
#include <sdk/crates/shared/x.h>
EOF
  self_test_one_file ios/swift-sdk/Sources/CoreShim/shim.c "a doubled slash does not hide a swift-sdk include into sdk/" 1 \
    "reaches a rust-sdk source path" <<'EOF'
#include <sdk//crates/shared/x.h>
EOF
  self_test_one_file ios/swift-app/Sources/a.swift "a Swift # directive is no comment" 1 \
    "an ios file reaches another workspace" <<'EOF'
#sourceLocation(file: "../backend/x.swift", line: 1)
EOF
  self_test_new_case ios-comments-by-language
  self_test_add_file ios/swift-sdk/Sources/CoreShim/shim.c <<'EOF'
// see ../sdk/crates/shared for the Rust side
#include <stdint.h>
EOF
  self_test_add_file ios/swift-sdk/Scripts/tool.py <<'EOF'
# reads nothing from ../backend
EOF
  self_test_add_file ios/swift-sdk/Package.toml <<'EOF'
# ../contracts/crates stays out of the package
EOF
  self_test_add_file ios/swift-app/Sources/a.swift < <(printf '\357\273\277// ../backend is reached only through the SDK\n')
  self_test_seal
  self_test_run "ios comments by their language's marker pass, after a byte order mark too" 0 \
    "check-boundaries: OK"

  # m1: a directive inside a multi-line /* ... */ comment is not read; a real directive after
  # the comment closes is, and a string or // comment holding "/*" opens no block comment.
  self_test_one_file c/tests/a.c "an include commented out in a block comment is not read" 0 \
    "check-boundaries: OK" <<'EOF'
/*
#include <backend/crates/x.h>
*/
int x;
EOF
  self_test_one_file c/tests/a.c "an include after a closed block comment is read" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
/*
 * nothing
 */
#include <backend/crates/x.h>
EOF
  self_test_one_file c/tests/a.c "a string holding /* does not open a block comment" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
static const char *s = "/*";
#include <backend/crates/x.h>
EOF

  # M1: a quoted C include clang resolves beside the including ios header is package-local and
  # is no cross-workspace reference; the same spelling without that file still fails.
  self_test_new_case ios-package-local-c-include
  self_test_add_file ios/swift-sdk/Sources/CoreFFI/include/backend/codec.h <<'EOF'
/* package-local codec */
EOF
  self_test_add_file ios/swift-sdk/Sources/CoreFFI/include/api.h <<'EOF'
#include "backend/codec.h"
EOF
  self_test_seal
  self_test_run "a package-local quoted C include inside ios/ passes" 0 "check-boundaries: OK"
  self_test_one_file ios/swift-sdk/Sources/CoreFFI/include/api.h \
    "a quoted ios include that resolves to a repo-root workspace fails" 1 \
    "include edge swift-sdk -> rust-backend" <<'EOF'
#include "backend/codec.h"
EOF

  # A tracked package-local header deleted from disk (unstaged deletion, still in the index)
  # is no local header for clang, so it must not mask the repo-root include.
  self_test_new_case ios-package-local-deleted-header
  self_test_add_file ios/swift-sdk/Sources/CoreFFI/include/backend/codec.h <<'EOF'
/* package-local codec */
EOF
  self_test_add_file ios/swift-sdk/Sources/CoreFFI/include/api.h <<'EOF'
#include "backend/codec.h"
EOF
  self_test_seal
  rm "$ST_CASE/ios/swift-sdk/Sources/CoreFFI/include/backend/codec.h"
  self_test_run "a deleted local header does not mask a cross-workspace include" 1 \
    "include edge swift-sdk -> rust-backend"

  self_test_new_case c-include-deleted-local-header
  self_test_add_file c/tests/backend/crates/x.h <<<'/* local shadow */'
  self_test_add_file c/tests/a.c <<'EOF'
#include "backend/crates/x.h"
EOF
  self_test_seal
  rm "$ST_CASE/c/tests/backend/crates/x.h"
  self_test_run "a deleted c-lib local header does not mask a repo-root include" 1 \
    "include edge c-lib -> rust-backend"

  # A /* inside a multiline C++ raw string is literal text and opens no block comment.
  self_test_one_file c/tests/a.cpp "a /* inside a multiline raw string does not hide an include" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
static const char *s = R"delim( /* still text
more text )delim";
#include <backend/crates/x.h>
EOF
  self_test_one_file c/tests/a.cpp "an include inside a multiline raw string is not read" 0 \
    "check-boundaries: OK" <<'EOF'
static const char *s = R"(text
#include <backend/crates/x.h>
)";
int x;
EOF

  # C++11 [lex.string] allows a double quote in the d-char delimiter, so R"a"b( ... )a"b" is a
  # raw string (clang++ -fsyntax-only accepts it): the /* inside it opens no comment and must
  # not hide the following cross-workspace include.
  self_test_one_file c/tests/a.cpp "a quote in a raw-string delimiter does not hide an include" 1 \
    "include edge c-lib -> rust-backend" <<'EOF'
static const char *s = R"a"b( /* still text
more text )a"b";
#include <backend/crates/x.h>
EOF

  self_test_one_file ios/swift-sdk/Package.swift "a Swift SDK manifest requires its graph checker" 1 \
    "requires a tracked Swift SDK graph checker" <<< 'let package = Package(name: "Books")'
  self_test_one_file macos/macos-app/Package.swift "macOS cannot import the native SDK directly" 1 \
    "another workspace" <<< 'let sdk = .package(path: "../../sdk")'
  self_test_one_file macos/macos-app/Package.swift "macOS can use the Swift SDK package" 0 \
    "check-boundaries: OK" <<< 'let sdk = .package(path: "../../ios/swift-sdk")'

  # Only a tracked iOS helper runs: an untracked copy must not change the verdict.
  self_test_new_case ios-untracked-helper-ignored
  self_test_add_file ios/swift-sdk/Sources/CoreShim/shim.c <<'EOF'
#include <stdint.h>
EOF
  self_test_seal
  self_test_add_file ios/swift-sdk/Scripts/check_boundaries.py <<'EOF'
raise SystemExit(1)
EOF
  self_test_run "an untracked ios check_boundaries.py does not fail the gate" 0 \
    "check-boundaries: OK"
  git -C "$ST_CASE" add ios/swift-sdk/Scripts/check_boundaries.py
  self_test_run "a tracked ios check_boundaries.py runs and can fail the gate" 1 \
    "check_boundaries.py failed"

  self_test_new_case contract-capability
  self_test_add_file backend/Cargo.toml <<'EOF'
[workspace.dependencies]
extra-domain = { path = "../contracts/crates/shared/extra/domain" }
EOF
  self_test_add_file contracts/crates/shared/extra/domain/Cargo.toml <<< $'[package]\nname = "extra-domain"'
  self_test_seal
  self_test_run "contract capabilities are registered" 1 "unregistered contract crate"

  self_test_one_file android/sdk/books/api/build.gradle.kts "SDK API tests cannot use domain fakes" 1 \
    "even in tests" <<< 'dependencies { testImplementation(project(":sdk:testing")) }'
  self_test_one_file android/sdk/books/domain/build.gradle.kts "variant prefix cannot grant test access" 1 \
    "test-only sdk project" <<< 'dependencies { add("prodTestImplementation", project(":sdk:testing")) }'
  self_test_one_file android/sdk/books/domain/build.gradle.kts "SDK project cannot import itself" 1 \
    "SDK self-dependency" <<< 'dependencies { implementation(project(":sdk:books:domain")) }'
  self_test_one_file sdk/src/callback.rs "export attribute is local to the annotated function" 0 "" <<'EOF'
#[unsafe(export_name = "other")] pub fn rust_abi_only() {}
pub type Callback = unsafe extern "C" fn();
EOF
  self_test_one_file c/tests/x.c "comments between directive and header" 1 "include edge" \
    <<< '#include /* comment */ <backend/crates/x.h>'
  self_test_one_file c/tests/x.c "comments do not split an angle header path" 1 "include edge" \
    <<< '#include /* comment */ <././/backend/crates/x.h>'
  self_test_one_file c/tests/x.cpp "digit separators preserve comment boundaries" 0 "" <<'EOF'
int n = 1'000; /*
#include <backend/crates/x.h>
*/
EOF
  self_test_new_case swift-parent-header
  self_test_add_file ios/swift-sdk/Sources/Core/shim.c <<< '#include "../backend/codec.h"'
  self_test_add_file ios/swift-sdk/Sources/backend/codec.h <<< '#pragma once'
  self_test_seal
  self_test_run "quoted include stays in the package" 0 ""
  self_test_one_file ios/swift-sdk/Package.swift "dot segment in SDK path" 1 "another workspace" \
    <<< '.package(path: "../.././sdk")'
  self_test_one_file ios/swift-sdk/Package.swift "workers source path" 1 "another workspace" \
    <<< '.package(path: "../../workers")'
  self_test_one_file ios/watchos-app/Package.swift "watch cannot import phone SDK" 1 "another workspace" \
    <<< '.package(path: "../swift-sdk")'
  self_test_one_file ios/swift-sdk/Sources/Paths.swift "backend is a complete directory" 0 "" \
    <<< 'let url = "../mock-backend/data"'

  self_test_new_case tooling-graph
  self_test_add_file web/tooling/eslint-config/package.json <<< '{"name":"@demo/eslint-config"}'
  self_test_add_file web/packages/generated-types/package.json \
    <<< '{"name":"@demo/generated-types","devDependencies":{"@demo/eslint-config":"workspace:*"}}'
  self_test_seal
  self_test_run "tooling is available during development" 0 ""
  self_test_add_file web/tooling/eslint-config/package.json \
    <<< '{"name":"@demo/eslint-config","dependencies":{"@demo/generated-types":"workspace:*"}}'
  self_test_seal
  self_test_run "tooling cannot close a package cycle" 1 "package cycle"
  self_test_add_file web/packages/generated-types/package.json \
    <<< '{"name":"@demo/generated-types","dependencies":{"@demo/eslint-config":"workspace:*"}}'
  self_test_seal
  self_test_run "runtime dependencies cannot include tooling" 1 "development dependency only"
  self_test_one_file web/packages/generated-types/src/index.ts "runtime import into tooling" 1 \
    "development dependency only" <<< 'import "../../../tooling/eslint-config"'
  self_test_new_case staff-charts
  self_test_add_file web/packages/charts/package.json <<< '{"name":"@demo/charts"}'
  self_test_add_file web/apps/staff-console/package.json <<< '{"dependencies":{"@demo/charts":"workspace:*"}}'
  self_test_seal
  self_test_run "staff console excludes charts" 1 "cannot depend on charts"
  self_test_one_file web/apps/web/package.json "app cannot depend on itself" 1 "self-dependency" \
    <<< '{"name":"@demo/web","dependencies":{"@demo/web":"workspace:*"}}'
  self_test_one_file web/apps/web/src/index.ts "query on a deep import" 1 "source tree" \
    <<< 'import "../../../packages/ui/src?raw"'
  self_test_one_file web/apps/web/package.json "numeric prerelease has no leading zero" 1 "exact version pin" \
    <<< '{"dependencies":{"external":"1.0.0-01"}}'
  self_test_one_file web/apps/web/src/index.ts "import method is not a module import" 0 "" \
    <<< 'const a = { import(x:string){return x} }; a.import("../../../../backend/src")'
  self_test_one_file web/apps/web/vite.config.ts "alias selector is not a destination" 0 "" \
    <<< 'export default {resolve:{alias:[{find:"../../../backend",replacement:"./src"}]}}'
  self_test_one_file web/apps/web/vite.config.ts "alias replacement is checked" 1 "Vite alias" \
    <<< 'export default {resolve:{alias:[{find:"./src",replacement:"../../../backend"}]}}'

  self_test_lexer_cases

  # S-69: cross-repository artifact mode and artefact-only C include guards.
  self_test_new_case s69-artifact-sibling-path
  self_test_add_file contracts.lock.json <<< '{"schema_version":1,"contract":{"id":"demo-contracts","version":"1.0.0"}}'
  self_test_add_file backend/Cargo.toml <<'EOF'
[workspace]
members = ["crates/lending/domain"]
[workspace.dependencies]
shared-api-domain = { path = "../contracts/crates/shared/api/domain" }
EOF
  self_test_add_file backend/crates/lending/domain/Cargo.toml <<'EOF'
[package]
name = "lending-domain"
version = "0.1.0"
edition = "2024"
EOF
  self_test_seal
  self_test_run "artifact mode rejects sibling contracts path dependency" 1 "mode = \"artifact\""

  self_test_new_case s69-artifact-canonical-escape
  self_test_add_file contracts.lock.json <<< '{"schema_version":1,"contract":{"id":"demo-contracts","version":"1.0.0"}}'
  self_test_add_file backend/Cargo.toml <<'EOF'
[workspace]
members = ["crates/lending/domain"]
[workspace.dependencies]
shared-api-domain = { path = "../../other-repo/contracts/crates/shared/api/domain" }
EOF
  self_test_add_file backend/crates/lending/domain/Cargo.toml <<'EOF'
[package]
name = "lending-domain"
version = "0.1.0"
edition = "2024"
EOF
  self_test_seal
  self_test_run "artifact mode rejects canonicalized cross-repo path escape" 1 "resolves outside the repo"

  self_test_new_case s69-swift-sdk-cross-target-c-include
  self_test_add_file contracts/include/wire.h <<< '/* wire */'
  self_test_add_file ios/swift-sdk/Sources/DemoCoreFFI/shim.c <<< '#include <contracts/include/wire.h>'
  self_test_seal
  self_test_run "swift-sdk C include into _cross_target is rejected as artefact-only" 1 "artefact-only"

  self_test_new_case s69-kotlin-sdk-cross-target-c-include
  self_test_add_file contracts/include/wire.h <<< '/* wire */'
  self_test_add_file android/sdk/shared/ffi/infrastructure/src/main/cpp/shim.c <<< '#include <contracts/include/wire.h>'
  self_test_seal
  self_test_run "kotlin-sdk C include into _cross_target is rejected as artefact-only" 1 "artefact-only"

  # S-70 / S-71 / S-72: generic rust-runtime, typescript-sdk, and wasm-runtime fixtures.
  self_test_new_case s70-runtime-non-gateway-api-infra
  self_test_add_file contracts/crates/shared/api/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shared-api-infrastructure"
version = "0.1.0"
edition = "2024"
EOF
  self_test_add_file runtime/Cargo.toml <<'EOF'
[workspace]
members = ["crates/shared/clock/infrastructure"]
[workspace.dependencies]
shared-api-infrastructure = { path = "../contracts/crates/shared/api/infrastructure" }
EOF
  self_test_add_file runtime/crates/shared/clock/infrastructure/Cargo.toml <<'EOF'
[package]
name = "shared-clock-infrastructure"
version = "0.1.0"
edition = "2024"
[dependencies]
shared-api-infrastructure.workspace = true
EOF
  self_test_seal
  self_test_run "rust-runtime non-gateway -> shared-api-infrastructure fails (S-70)" 1 "wire_crate_importers"

  self_test_new_case s71-ts-sdk-api-to-domain
  self_test_add_file ts-sdk/src/modules/lending/domain/loan.ts <<< 'export type Loan = { id: string };'
  self_test_add_file ts-sdk/src/modules/lending/api/surface.ts <<< 'import type { Loan } from "../domain/loan"; export const x: Loan = { id: "1" };'
  self_test_seal
  self_test_run "typescript-sdk api -> domain fails (S-71)" 1 "forbidden S-68/S-71/S-72 layer edge api -> domain"

  self_test_new_case s72-wasm-worker-dom-and-cycle
  self_test_add_file wasm/worker/tsconfig.worker.json <<< '{"compilerOptions":{"lib":["ES2022","DOM"]}}'
  self_test_add_file wasm/worker/src/presentation/bad.ts <<< 'import { x } from "../../../ts-sdk/src/index"; export const h = window.location.href;'
  self_test_seal
  self_test_run "wasm-runtime worker DOM global and ts-sdk cycle fail (S-72)" 1 "DOM global forbidden"

  # Independent S-69/S-71/S-72 regressions. Each failure requires its own diagnostic.
  self_test_new_case s69-single-quoted-artifact
  self_test_add_file .hachi/contracts.toml <<< "mode = 'artifact'"
  self_test_add_file backend/Cargo.toml <<'EOF'
[workspace.dependencies]
shared-api-domain = { path = "../contracts/crates/shared/api/domain" }
EOF
  self_test_seal
  self_test_run_with_stack_root "single-quoted artifact mode rejects a sibling path" 1 \
    'mode = "artifact"' "$STACK"

  self_test_one_file ts-sdk/src/modules/lending/api/surface.ts \
    "multiline from retains its layer edge" 1 "layer edge api -> domain" <<'EOF'
import type {
  Loan
} from /* heading */
  "../domain/loan.js"
EOF
  self_test_one_file wasm/worker/src/domain/types.ts \
    "worker comments and strings do not name globals or dependencies" 0 "check-boundaries: OK" <<'EOF'
/* window.location
   import "@demo/sdk" */
const text = "document and localStorage";
const matcher = /sessionStorage/;
EOF
  self_test_one_file wasm/worker/src/domain/types.ts \
    "worker globals after block comments are checked" 1 "DOM global forbidden" \
    <<< '/* ignored */ const href = window.location.href'
  self_test_one_file wasm/worker/src/presentation/worker.ts \
    "worker import from SDK is acyclic even without a DOM reference" 1 "cannot depend on typescript-sdk" \
    <<< 'import "@demo/sdk/client"'
  self_test_new_case s72-worker-domain-composition
  self_test_add_file wasm/worker/src/domain/test.ts <<< 'import "../composition/main.js"'
  self_test_add_file wasm/worker/src/composition/main.ts <<< 'export const value = 1'
  self_test_seal
  self_test_run "worker domain cannot depend on its composition root" 1 "layer edge domain -> composition"
  self_test_one_file ts-sdk/src/modules/lending/api/surface.ts \
    "SDK api cannot depend on composition" 1 "layer edge api -> composition" \
    <<< 'import "../../../composition/main.js"'
  self_test_one_file ts-sdk/src/modules/lending/application/orchestration/use.ts \
    "SDK category consumers cannot bypass the barrel" 1 "bypasses index.ts barrel" \
    <<< 'import "../../domain/models/item.js"'
  self_test_new_case s71-sdk-barrel-imports
  self_test_add_file ts-sdk/src/modules/lending/application/orchestration/use.ts \
    <<< 'import "../../domain/models/index.js"'
  self_test_add_file ts-sdk/src/modules/lending/domain/models/index.ts <<< 'export * from "./item.js"'
  self_test_seal
  self_test_run "SDK categories can re-export leaves and consume other barrels" 0 "check-boundaries: OK"

  local sdk_dir dep
  for sdk_dir in ts-sdk wasm/worker; do
    for dep in file:../../../outside link:../../../outside ../../../outside; do
      self_test_one_file "$sdk_dir/package.json" "$sdk_dir rejects dependency $dep" \
        1 "resolves outside the repo" <<< "{\"dependencies\":{\"external\":\"$dep\"}}"
    done
    self_test_new_case "sdk-link-$ST_CASES"
    self_test_add_file "$sdk_dir/package.json" <<< '{"devDependencies":{"local":"file:linked/pkg"}}'
    self_test_seal
    # Untracked build outputs can include symlinks absent from git ls-files.
    ln -s "$ST_ROOT" "$ST_CASE/$sdk_dir/linked"
    self_test_run "$sdk_dir rejects an external symlink dependency" 1 "resolves outside the repo"
  done
  self_test_one_file wasm/worker/package.json \
    "worker cannot depend on an SDK package" 1 "cannot depend on typescript-sdk" \
    <<< '{"peerDependencies":{"@demo/sdk":"1.0.0"}}'
  self_test_one_file wasm/worker/package.json \
    "worker cannot reach SDK by relative path" 1 "cannot depend on typescript-sdk" \
    <<< '{"optionalDependencies":{"local":"link:../../ts-sdk"}}'
  self_test_new_case s72-worker-package-alias
  self_test_add_file ts-sdk/package.json <<< '{"name":"@demo/client"}'
  self_test_add_file wasm/worker/package.json <<< '{"dependencies":{"alias":"npm:@demo/client@1.0.0"}}'
  self_test_seal
  self_test_run "worker cannot reach a renamed SDK through a package alias" 1 "cannot depend on typescript-sdk"
  self_test_one_file ts-sdk/package.json \
    "local package within the repository and ordinary versions are allowed" 0 "check-boundaries: OK" \
    <<< '{"dependencies":{"helper":"file:./local","external":"1.2.3"}}'
  self_test_one_file wasm/xtask/Cargo.toml \
    "wasm xtask may not depend on wasm-bindgen" 1 "wasm-bindgen is confined" <<'EOF'
[package]
name = "xtask"
version = "0.1.0"
[dependencies]
bindings = { package = "wasm-bindgen", version = "0.2" }
EOF
  self_test_one_file wasm/cdylib/Cargo.toml \
    "wasm cdylib owns wasm-bindgen" 0 "check-boundaries: OK" <<'EOF'
[package]
name = "wasm-cdylib"
version = "0.1.0"
[dependencies]
wasm-bindgen = "0.2"
EOF

  # Inject a fatal expansion at the first fixture setup in a child shell. Bash
  # 3.2 used to exit 0 here after running the cleanup trap and skipping the suite.
  cat > "$TMP/abort-setup.bash" <<'EOF'
mkdir() { local missing; : "${missing:?injected self-test setup failure}"; }
EOF
  local abort_out abort_rc=0
  abort_out="$(BASH_ENV="$TMP/abort-setup.bash" HACHI_STACK_ROOT="$STACK" bash "$SCRIPT_PATH" --self-test 2>&1)" || abort_rc=$?
  self_test_record "a fatal self-test setup error propagates to the caller" 1 \
    "injected self-test setup failure" "$abort_out" "$abort_rc"

  if [ "$ST_FAILURES" -gt 0 ]; then
    printf 'self-test: %d of %d case(s) failed\n' "$ST_FAILURES" "$ST_CASES"
    return 1
  fi
  printf 'self-test: %d case(s), all passed\n' "$ST_CASES"
}

if [ "$SELF_TEST" -eq 1 ]; then
  # Bash 3.2 can give an EXIT trap status 0 on a fatal nounset expansion.
  # Run the suite with errexit active and leave the cleanup trap in its parent.
  ( self_test )
  exit 0
fi

# Run producers synchronously before reading their rows. A process substitution
# loses the producer status, so even a failed scan could look like an empty one.
# With grep, only a no-match exit is a successful empty scan.
matching_files() {
  LC_ALL=C grep -E "$1" "$TMP/files" > "$TMP/matches" || [ "$?" -eq 1 ]
}

# ------------------------------------------------------------- root entries ----
while IFS= read -r entry; do
  [ -n "$entry" ] || continue
  if ! grep -Fxq -- "$entry" "$TMP/root_entries_norm"; then
    violation "tracked root entry '$entry' is not in repo.toml [tree] root_entries"
  fi
done < "$TMP/tracked_root_entries"

while IFS= read -r entry; do
  [ -n "$entry" ] || continue
  if [ -e "$entry" ]; then
    violation "reserved folder '$entry' exists (repo.toml [tree] reserved)"
  fi
done < "$TMP/reserved"

# ------------------------------------------------------------- attribution ----
while IFS= read -r file; do
  [ -n "$file" ] || continue
  case "$file" in
    .hachi/*|.code-generation-config/*) continue ;;
  esac
  if [ ! -r "$file" ]; then
    violation "cannot read tracked file '$file'"
  fi
  if [ -z "$(target_for_path "$file")" ]; then
    violation "tracked file '$file' is under no registry row root (repo.toml [targets])"
  fi
done < "$TMP/files"

# -------------------------------------------- Cargo manifest index & checks ----
# Single TOML 1.0 parser + unified evaluator enforcing:
# 1. S-65 / S-66 strict 4-layer Hexagonal DDD crate enclosure under */crates/ (rejecting
#    */crates/Cargo.toml, bare */crates/{layer}/Cargo.toml without a module segment, and
#    any crate not ending in /{domain,application,infrastructure,presentation}/Cargo.toml),
#    non-skipping layer edges across [dependencies], [build-dependencies],
#    [target.*.dependencies], [target.*.build-dependencies] and subtables (with
#    [dev-dependencies] excluded), workspace-dependency alias resolution, and a ban on
#    crates under */crates/*/ depending on workspace composition roots or xtask (except
#    desktop/crates/shell/infrastructure linking {project}-core from sdk/).
# 2. [dependency_flow.edges] + [forbidden_edges] cross_workspace_path across ALL Cargo
#    dependency sections (including subtables, [patch.*] and [replace]) plus S-18/S-66
#    desktop/ {project}-core .workspace = true confinement strictly to
#    desktop/crates/shell/infrastructure/Cargo.toml.
# 3. [forbidden_edges] wire_crate_importers (S-66): ZERO sdk/ crates may depend on
#    shared-api-presentation (direct or workspace alias); ONLY
#    sdk/crates/shared/gateway/infrastructure may depend on shared-api-infrastructure in
#    sdk/; ONLY backend/crates/shared/llm/infrastructure and backend/xtask may depend on
#    shared-api-infrastructure in backend/.
CARGO_MANIFESTS=()
: > "$TMP/cargo_manifests"
# The only kernel is in contracts/, even before a duplicate crate has a manifest.
matching_files '^(backend|sdk)/crates/shared/kernel/'
while IFS= read -r file; do
  if [ -f "$file" ]; then
    violation "$file: shared kernel belongs only in contracts/crates/shared/kernel/domain (S-65)"
  fi
done < "$TMP/matches"
matching_files '(^|/)Cargo\.toml$'
while IFS= read -r manifest; do
  [ -n "$manifest" ] || continue
  case "$manifest" in
    .hachi/*|.code-generation-config/*) continue ;;
    # The cargo-fuzz package is its own workspace and is excluded from the firewall scan
    # (rust-sdk folder-structure-rules [fuzz]).
    sdk/fuzz/*) continue ;;
  esac
  [ -f "$manifest" ] || continue
  CARGO_MANIFESTS+=("$manifest")
  printf '%s\n' "$manifest" >> "$TMP/cargo_manifests"
done < "$TMP/matches"

if [ "${#CARGO_MANIFESTS[@]}" -gt 0 ]; then
  # A row names its manifest by number in $TMP/cargo_manifests, because a tracked path
  # can hold a tab. A ./ prefix keeps awk from reading a path such as a=b/Cargo.toml
  # as a variable assignment.
  LC_ALL=C awk -v manifests_file="$TMP/cargo_manifests" '
    function trim(s) {
      sub(/^[[:space:]]+/, "", s)
      sub(/[[:space:]]+$/, "", s)
      return s
    }

    function emit_parse_err(lineno, msg,   m) {
      m = msg
      gsub(/[\r\n\t]+/, " ", m)
      print cur_file "\terr\t" lineno "\t-\t-\t" m "\t0"
    }

    function hex_val(s,   i, n, ch, idx, val) {
      n = length(s)
      val = 0
      for (i = 1; i <= n; i++) {
        ch = tolower(substr(s, i, 1))
        idx = index("0123456789abcdef", ch)
        if (idx == 0) return -1
        val = val * 16 + (idx - 1)
      }
      return val
    }

    # Decode one TOML basic-string escape starting at pos (where substr(s, pos, 1) == "\\").
    # Populates res["ch"], res["step"], res["err"].
    function decode_toml_esc(s, pos, res,   nxt, hlen, hstr, cp) {
      res["ch"] = ""
      res["step"] = 2
      res["err"] = ""
      nxt = substr(s, pos + 1, 1)
      if (nxt == "\"") { res["ch"] = "\""; return }
      if (nxt == "\\") { res["ch"] = "\\"; return }
      if (nxt == "b") { res["ch"] = "\b"; return }
      if (nxt == "f") { res["ch"] = "\f"; return }
      if (nxt == "n") { res["ch"] = "\n"; return }
      if (nxt == "r") { res["ch"] = "\r"; return }
      if (nxt == "t") { res["ch"] = "\t"; return }
      if (nxt == "x" || nxt == "u" || nxt == "U") {
        hlen = (nxt == "x" ? 2 : (nxt == "u" ? 4 : 8))
        hstr = substr(s, pos + 2, hlen)
        cp = (length(hstr) == hlen ? hex_val(hstr) : -1)
        if (cp >= 1 && cp <= 127) {
          res["ch"] = sprintf("%c", cp)
          res["step"] = 2 + hlen
          return
        }
        res["step"] = (length(hstr) == hlen ? 2 + hlen : 2)
        res["err"] = "unsupported or non-ASCII TOML escape \\" nxt hstr
        return
      }
      res["ch"] = nxt
    }

    # Strip TOML comments (# ...) outside strings and accurately accumulate TOML 1.0
    # multiline basic (""") and literal (\x27\x27\x27) strings across lines into single-line
    # double-quoted basic strings (handling immediate-newline trimming, line-ending
    # backslashes, and 3-/4-/5-quote closings). While in_ml != "", returns "" so the
    # caller waits until the multiline string closes before parsing the logical line.
    function strip_toml_comment(s,   i, n, c, q, out, qch, qrun, eqi, ch) {
      sub(/\r$/, "", s)
      n = length(s)
      i = 1
      if (in_ml != "") {
        out = ml_prefix
        ml_prefix = ""
        if (ml_trim_ws) {
          while (i <= n && (substr(s, i, 1) == " " || substr(s, i, 1) == "\t")) i++
          if (i > n) {
            ml_prefix = out
            return ""
          }
          ml_trim_ws = 0
        } else if (ml_add_nl) {
          ml_buf = ml_buf "\\n"
          ml_add_nl = 0
        }
      } else {
        out = ""
        ml_line = FNR
      }
      q = ""
      while (i <= n) {
        if (in_ml != "") {
          qch = substr(in_ml, 1, 1)
          if (qch == "\"" && substr(s, i, 1) == "\\") {
            if (substr(s, i) ~ /^\\[ \t]*$/) {
              ml_trim_ws = 1
              ml_add_nl = 0
              ml_prefix = out
              return ""
            }
            if (i < n) {
              ml_buf = ml_buf substr(s, i, 2)
              i += 2
              continue
            }
          }
          if (substr(s, i, 3) == in_ml) {
            qrun = 3
            while (qrun < 5 && substr(s, i + qrun, 1) == qch) qrun++
            for (eqi = 1; eqi <= qrun - 3; eqi++) {
              if (qch == "\"") ml_buf = ml_buf "\\\""
              else ml_buf = ml_buf qch
            }
            out = out "\"" ml_buf "\""
            in_ml = ""
            ml_buf = ""
            ml_trim_ws = 0
            ml_add_nl = 0
            i += qrun
            continue
          }
          ch = substr(s, i, 1)
          if (qch == "\047") {
            if (ch == "\\" || ch == "\"") ml_buf = ml_buf "\\" ch
            else ml_buf = ml_buf ch
          } else {
            if (ch == "\"") ml_buf = ml_buf "\\\""
            else ml_buf = ml_buf ch
          }
          i++
          continue
        }
        c = substr(s, i, 1)
        if (q != "") {
          if (q == "\"" && c == "\\" && i < n) {
            out = out substr(s, i, 2)
            i += 2
            continue
          }
          if (c == q) q = ""
          out = out c
          i++
          continue
        }
        if (substr(s, i, 3) == "\"\"\"" || substr(s, i, 3) == "\047\047\047") {
          in_ml = substr(s, i, 3)
          ml_buf = ""
          ml_trim_ws = 0
          ml_add_nl = 0
          i += 3
          if (i > n) {
            ml_prefix = out
            return ""
          }
          continue
        }
        if (c == "\"" || c == "\047") {
          q = c
          out = out c
          i++
          continue
        }
        if (c == "#") break
        out = out c
        i++
      }
      if (in_ml != "") {
        ml_add_nl = 1
        ml_prefix = out
        return ""
      }
      return out
    }

    # Split a TOML dotted key into unquoted segments parts[1..n], returning n.
    function split_toml_key(s, parts, lineno,   i, n, len, c, q, tok, has_tok, esc) {
      split("", parts)
      n = 0
      len = length(s)
      i = 1
      tok = ""
      has_tok = 0
      q = ""
      while (i <= len) {
        c = substr(s, i, 1)
        if (q != "") {
          if (q == "\"" && c == "\\" && i < len) {
            decode_toml_esc(s, i, esc)
            if (esc["err"] != "") {
              emit_parse_err(lineno, esc["err"] " in Cargo TOML key")
            }
            tok = tok esc["ch"]
            i += esc["step"]
            continue
          }
          if (c == q) {
            q = ""
            has_tok = 1
            i++
            continue
          }
          tok = tok c
          i++
          continue
        }
        if (c == "\"" || c == "\047") {
          q = c
          has_tok = 1
          i++
          continue
        }
        if (c == ".") {
          n++
          parts[n] = tok
          tok = ""
          has_tok = 0
          i++
          continue
        }
        if (c ~ /[[:space:]]/) {
          i++
          continue
        }
        tok = tok c
        has_tok = 1
        i++
      }
      if (has_tok || n > 0) {
        n++
        parts[n] = tok
      }
      return n
    }

    function find_eq(s,   i, n, c, q) {
      n = length(s)
      q = ""
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (q != "") {
          if (q == "\"" && c == "\\" && i < n) { i++; continue }
          if (c == q) q = ""
          continue
        }
        if (c == "\"" || c == "\047") { q = c; continue }
        if (c == "=") return i
      }
      return 0
    }

    function unquote_str(s, lineno, ctx,   i, n, c, q, out, esc) {
      s = trim(s)
      n = length(s)
      if (n < 2) return ""
      q = substr(s, 1, 1)
      if (q != "\"" && q != "\047") return ""
      out = ""
      i = 2
      while (i <= n) {
        c = substr(s, i, 1)
        if (q == "\"" && c == "\\" && i < n) {
          decode_toml_esc(s, i, esc)
          if (esc["err"] != "") {
            emit_parse_err(lineno, esc["err"] " in Cargo " ctx)
          }
          out = out esc["ch"]
          i += esc["step"]
          continue
        }
        if (c == q) return out
        out = out c
        i++
      }
      return out
    }

    function dep_kind_for(seg) {
      if (seg == "dependencies") return "deps"
      if (seg == "build-dependencies" || seg == "build_dependencies") return "build"
      if (seg == "dev-dependencies" || seg == "dev_dependencies") return "dev"
      return ""
    }

    function join_path(base, parts, n,   out, i) {
      out = base
      for (i = 1; i <= n; i++) {
        if (out == "") out = parts[i]
        else out = out SUBSEP parts[i]
      }
      return out
    }

    function split_inline_entries(rhs, items,   inner, i, n, c, q, bd, ad, start, item, cnt) {
      split("", items)
      cnt = 0
      rhs = trim(rhs)
      if (substr(rhs, 1, 1) != "{") return 0
      inner = substr(rhs, 2)
      sub(/\}[[:space:]]*$/, "", inner)
      n = length(inner)
      q = ""
      bd = 0
      ad = 0
      start = 1
      for (i = 1; i <= n + 1; i++) {
        c = (i <= n ? substr(inner, i, 1) : ",")
        if (q != "") {
          if (q == "\"" && c == "\\" && i < n) { i++; continue }
          if (c == q) q = ""
          continue
        }
        if (c == "\"" || c == "\047") { q = c; continue }
        if (c == "{") { bd++; continue }
        if (c == "}") { if (bd > 0) bd--; continue }
        if (c == "[") { ad++; continue }
        if (c == "]") { if (ad > 0) ad--; continue }
        if (c == "," && bd == 0 && ad == 0) {
          item = trim(substr(inner, start, i - start))
          start = i + 1
          if (item == "") continue
          cnt++
          items[cnt] = item
        }
      }
      return cnt
    }

    function brace_delta(s,   i, n, c, q, d) {
      d = 0
      q = ""
      n = length(s)
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (q != "") {
          if (q == "\"" && c == "\\" && i < n) { i++; continue }
          if (c == q) q = ""
          continue
        }
        if (c == "\"" || c == "\047") { q = c; continue }
        if (c == "{" || c == "[") d++
        else if (c == "}" || c == "]") d--
      }
      return d
    }

    function ensure_dep(scope, ekind, dkey, lineno,   ck) {
      ck = scope SUBSEP ekind SUBSEP dkey
      if (!(ck in dep_seen)) {
        dep_seen[ck] = 1
        dep_count++
        dep_order[dep_count] = ck
        dep_kind[ck] = ekind
        dep_key[ck] = dkey
        dep_line[ck] = lineno
        dep_pkg[ck] = ""
        dep_path[ck] = ""
        dep_ws[ck] = 0
      }
      return ck
    }

    function apply_dep_attr(ck, attr, rhs, lineno,   v, items, count, i) {
      if (attr == "package") {
        v = unquote_str(rhs, lineno, "dependency package")
        if (v ~ /[\r\n\t]/) {
          emit_parse_err(lineno, "illegal control character in Cargo dependency package string")
          gsub(/[\r\n\t]+/, " ", v)
        }
        if (v != "") dep_pkg[ck] = v
      } else if (attr == "path") {
        v = unquote_str(rhs, lineno, "dependency path")
        if (v ~ /[\r\n\t]/) {
          emit_parse_err(lineno, "illegal control character in Cargo dependency path string")
          gsub(/[\r\n\t]+/, " ", v)
        }
        if (v != "") dep_path[ck] = v
      } else if (attr == "workspace") {
        if (rhs ~ /^true([[:space:]]|$)/) dep_ws[ck] = 1
      } else if (attr == "features" && rhs ~ /^\[.*\]$/) {
        count = split_inline_entries("{" substr(rhs, 2, length(rhs) - 2) "}", items)
        for (i = 1; i <= count; i++)
          if (unquote_str(items[i], lineno, "feature") == "cabi") dep_cabi[ck] = 1
      }
    }

    function flush_section(   i, ck, k_s, p_s, pv_s) {
      for (i = 1; i <= dep_count; i++) {
        ck = dep_order[i]
        k_s = (dep_key[ck] == "" ? "-" : dep_key[ck])
        p_s = (dep_pkg[ck] == "" ? "-" : dep_pkg[ck])
        pv_s = (dep_path[ck] == "" ? "-" : dep_path[ck])
        if (k_s ~ /[\r\n\t]/) {
          emit_parse_err(dep_line[ck], "illegal control character in Cargo dependency key")
          gsub(/[\r\n\t]+/, " ", k_s)
        }
        if (p_s ~ /[\r\n\t]/) gsub(/[\r\n\t]+/, " ", p_s)
        if (pv_s ~ /[\r\n\t]/) gsub(/[\r\n\t]+/, " ", pv_s)
        print cur_file "\t" dep_kind[ck] "\t" dep_line[ck] "\t" k_s "\t" p_s "\t" pv_s "\t" (dep_ws[ck] + 0) "\t" (dep_cabi[ck] + 0)
      }
      dep_count = 0
      split("", dep_order)
      split("", dep_seen)
      split("", dep_kind)
      split("", dep_key)
      split("", dep_line)
      split("", dep_pkg)
      split("", dep_path)
      split("", dep_ws)
      split("", dep_cabi)
    }

    function expand_inline(path_str, rhs, lineno,   items, nitems, idx, eq, lhs, val, kp, kn, subp) {
      nitems = split_inline_entries(rhs, items)
      for (idx = 1; idx <= nitems; idx++) {
        eq = find_eq(items[idx])
        if (eq == 0) continue
        lhs = trim(substr(items[idx], 1, eq - 1))
        val = trim(substr(items[idx], eq + 1))
        kn = split_toml_key(lhs, kp, lineno)
        if (kn == 0) continue
        subp = join_path(path_str, kp, kn)
        dispatch_path(subp, val, lineno)
      }
    }

    function dispatch_path(path_str, rhs, lineno,   P, plen, ek, ck, v) {
      if (path_str == "") return
      plen = split(path_str, P, SUBSEP)
      rhs = trim(rhs)
      if (P[1] == "__skip__") return

      if (P[1] == "package" || P[1] == "lib") {
        if (plen == 1 && substr(rhs, 1, 1) == "{") {
          expand_inline(path_str, rhs, lineno)
        } else if (plen == 2 && P[2] == "name") {
          v = unquote_str(rhs, lineno, P[1] " name")
          if (v ~ /[\r\n\t]/) {
            emit_parse_err(lineno, "illegal control character in Cargo " P[1] " name")
            gsub(/[\r\n\t]+/, " ", v)
          }
          if (v != "") print cur_file (P[1] == "package" ? "\tpkg\t" : "\tlib\t") lineno "\t-\t" v "\t-\t0"
        }
        return
      }

      ek = dep_kind_for(P[1])
      if (ek != "") {
        if (plen == 1) {
          if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
        } else if (plen == 2) {
          if (P[2] == "") return
          ck = ensure_dep("", ek, P[2], lineno)
          if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
        } else if (plen == 3) {
          if (P[2] == "") return
          ck = ensure_dep("", ek, P[2], lineno)
          apply_dep_attr(ck, P[3], rhs, lineno)
        }
        return
      }

      if (P[1] == "workspace") {
        if (plen == 1) {
          if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
        } else if (plen == 2 && P[2] == "dependencies") {
          if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
        } else if (plen == 3 && P[2] == "dependencies") {
          if (P[3] == "") return
          ck = ensure_dep("", "ws", P[3], lineno)
          if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
        } else if (plen == 4 && P[2] == "dependencies") {
          if (P[3] == "") return
          ck = ensure_dep("", "ws", P[3], lineno)
          apply_dep_attr(ck, P[4], rhs, lineno)
        }
        return
      }

      if (P[1] == "target") {
        if (plen == 1 || plen == 2) {
          if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
        } else if (plen >= 3) {
          ek = dep_kind_for(P[3])
          if (ek == "") return
          if (plen == 3) {
            if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
          } else if (plen == 4) {
            if (P[4] == "") return
            ck = ensure_dep("target:" P[2], ek, P[4], lineno)
            if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
          } else if (plen == 5) {
            if (P[4] == "") return
            ck = ensure_dep("target:" P[2], ek, P[4], lineno)
            apply_dep_attr(ck, P[5], rhs, lineno)
          }
        }
        return
      }

      if (P[1] == "patch") {
        if (plen == 1 || plen == 2) {
          if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
        } else if (plen == 3) {
          if (P[3] == "") return
          ck = ensure_dep("patch:" P[2], "patch", P[3], lineno)
          if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
        } else if (plen == 4) {
          if (P[3] == "") return
          ck = ensure_dep("patch:" P[2], "patch", P[3], lineno)
          apply_dep_attr(ck, P[4], rhs, lineno)
        }
        return
      }

      if (P[1] == "replace") {
        if (plen == 1) {
          if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
        } else if (plen == 2) {
          if (P[2] == "") return
          ck = ensure_dep("", "patch", P[2], lineno)
          if (substr(rhs, 1, 1) == "{") expand_inline(path_str, rhs, lineno)
        } else if (plen == 3) {
          if (P[2] == "") return
          ck = ensure_dep("", "patch", P[2], lineno)
          apply_dep_attr(ck, P[3], rhs, lineno)
        }
        return
      }
    }

    function process_kv(text, lineno,   eq, lhs, rhs, kparts, klen, full_path) {
      if (sec_path == "__skip__") return
      eq = find_eq(text)
      if (eq == 0) return
      lhs = trim(substr(text, 1, eq - 1))
      rhs = trim(substr(text, eq + 1))
      klen = split_toml_key(lhs, kparts, lineno)
      if (klen == 0) return
      full_path = join_path(sec_path, kparts, klen)
      dispatch_path(full_path, rhs, lineno)
    }

    BEGIN {
      while ((getline manifest < manifests_file) > 0) if (manifest != "") manifest_no["./" manifest] = ++n_manifest_no
      close(manifests_file)
      cur_file = ""
      in_ml = ""
      ml_buf = ""
      ml_prefix = ""
      ml_trim_ws = 0
      ml_add_nl = 0
      ml_line = 0
      sec_path = ""
      buf_depth = 0
      buf_text = ""
      buf_line = 0
      dep_count = 0
    }

    FNR == 1 {
      sub(/^\357\273\277/, "", $0)
      if (cur_file != "") {
        if (in_ml != "") {
          emit_parse_err(ml_line, "unclosed TOML multiline string")
          in_ml = ""; ml_buf = ""; ml_prefix = ""; ml_trim_ws = 0; ml_add_nl = 0; ml_line = 0
        }
        if (buf_text != "") {
          process_kv(buf_text, buf_line)
          buf_text = ""
          buf_depth = 0
          buf_line = 0
        }
        flush_section()
      }
      cur_file = manifest_no[FILENAME]
      in_ml = ""
      ml_buf = ""
      ml_prefix = ""
      ml_trim_ws = 0
      ml_add_nl = 0
      ml_line = 0
      sec_path = ""
      buf_depth = 0
      buf_text = ""
      buf_line = 0
    }

    {
      clean = strip_toml_comment($0)
      if (in_ml != "") next
      eff_line = (ml_line > 0 ? ml_line : FNR)
      t = trim(clean)
      if (buf_depth > 0) {
        buf_text = buf_text " " t
        buf_depth += brace_delta(t)
        if (buf_depth <= 0) {
          buf_depth = 0
          process_kv(buf_text, buf_line)
          buf_text = ""
          buf_line = 0
        }
        next
      }
      if (t == "") next
      if (t ~ /^\[/) {
        flush_section()
        sec_path = "__skip__"
        if (t ~ /^\[\[/ || t !~ /\]$/) next
        inner = substr(t, 2, length(t) - 2)
        sn = split_toml_key(inner, segs, eff_line)
        if (sn == 0) next
        sec_path = join_path("", segs, sn)
        ek = dep_kind_for(segs[1])
        if (sn == 2 && ek != "") {
          ensure_dep("", ek, segs[2], eff_line)
        } else if (sn == 3 && segs[1] == "workspace" && segs[2] == "dependencies") {
          ensure_dep("", "ws", segs[3], eff_line)
        } else if (sn == 4 && segs[1] == "target" && dep_kind_for(segs[3]) != "") {
          ensure_dep("target:" segs[2], dep_kind_for(segs[3]), segs[4], eff_line)
        } else if (sn == 3 && segs[1] == "patch") {
          ensure_dep("patch:" segs[2], "patch", segs[3], eff_line)
        } else if (sn == 2 && segs[1] == "replace") {
          ensure_dep("", "patch", segs[2], eff_line)
        }
        next
      }
      if (sec_path == "__skip__") next
      bd = brace_delta(t)
      if (bd > 0) {
        buf_depth = bd
        buf_text = t
        buf_line = eff_line
        next
      }
      process_kv(t, eff_line)
    }

    END {
      if (cur_file != "") {
        if (in_ml != "") {
          emit_parse_err(ml_line, "unclosed TOML multiline string")
          in_ml = ""
        }
        if (buf_text != "") process_kv(buf_text, buf_line)
        flush_section()
      }
    }
  ' "${CARGO_MANIFESTS[@]/#/./}" > "$TMP/cargo_raw"

  awk -F '\t' \
    -v root_abs="$ROOT_ABS" \
    -v contract_mode="$CONTRACT_MODE" \
    -v roots_file="$TMP/roots" \
    -v edges_file="$TMP/edges" \
    -v manifests_file="$TMP/cargo_manifests" \
    -v raw_file="$TMP/cargo_raw" '
    function norm_path(p,   abs, n, a, i, out) {
      abs = (substr(p, 1, 1) == "/")
      n = split(p, a, "/")
      out = ""
      for (i = 1; i <= n; i++) {
        if (a[i] == "" || a[i] == ".") continue
        if (a[i] == "..") {
          if (index(out, "/") > 0) sub(/\/[^\/]*$/, "", out)
          else out = ""
          continue
        }
        if (out == "") out = a[i]
        else out = out "/" a[i]
      }
      if (abs) out = "/" out
      if (out == "") out = "/"
      return out
    }

    function dirname_of(p,   d) {
      d = p
      if (index(d, "/") == 0) return "."
      sub(/\/[^\/]*$/, "", d)
      return (d == "" ? "/" : d)
    }

    function ws_of(p,   w) {
      w = p
      sub(/\/.*$/, "", w)
      return w
    }

    function rel_from(base_dir, raw_p,   resolved, prefix) {
      if (raw_p == "") return ""
      if (substr(raw_p, 1, 1) == "/") resolved = norm_path(raw_p)
      else resolved = norm_path(root_abs "/" base_dir "/" raw_p)
      prefix = root_abs "/"
      if (substr(resolved, 1, length(prefix)) == prefix) {
        return substr(resolved, length(prefix) + 1)
      }
      return "!outside"
    }

    function target_for_path(p,   i, r, rlen, bare, best, best_len) {
      best = ""
      best_len = -1
      for (i = 1; i <= n_roots; i++) {
        r = root_list[i]
        rlen = length(r)
        if (substr(r, rlen, 1) == "/") {
          bare = substr(r, 1, rlen - 1)
          if (substr(p, 1, rlen) != r && p != bare) continue
        } else {
          if (p != r) continue
        }
        if (rlen > best_len) {
          best = root_target[i]
          best_len = rlen
        }
      }
      return best
    }

    function norm_crate(name,   s) {
      s = name
      gsub(/_/, "-", s)
      return s
    }

    function layer_from_name(name,   s) {
      s = norm_crate(name)
      if (s ~ /-domain$/) return "domain"
      if (s ~ /-application$/) return "application"
      if (s ~ /-infrastructure$/) return "infrastructure"
      if (s ~ /-presentation$/) return "presentation"
      return ""
    }

    function layer_from_path(p) {
      if (p ~ /(^|\/)domain$/) return "domain"
      if (p ~ /(^|\/)application$/) return "application"
      if (p ~ /(^|\/)infrastructure$/) return "infrastructure"
      if (p ~ /(^|\/)presentation$/) return "presentation"
      return ""
    }

    function layer_edge_allowed(src, dst) {
      if (src == "domain") return (dst == "domain")
      if (src == "application") return (dst == "domain" || dst == "application")
      if (src == "infrastructure") return (dst == "domain" || dst == "application" || dst == "infrastructure")
      if (src == "presentation") return (dst == "application" || dst == "presentation")
      return 0
    }

    function check_layer(m, ln, sl, dl, label) {
      if (dl == "") return
      if (!layer_edge_allowed(sl, dl)) {
        print m ":" ln ": forbidden S-65/S-66 layer edge (" sl " -> " dl " via \047" label "\047)"
      }
    }

    BEGIN {
      n_roots = 0
      while ((getline line < roots_file) > 0) {
        if (line == "") continue
        split(line, f, "\t")
        if (f[1] == "") continue
        n_roots++
        root_list[n_roots] = f[1]
        root_target[n_roots] = f[2]
      }
      close(roots_file)

      while ((getline line < edges_file) > 0) {
        if (line == "") continue
        split(line, f, "\t")
        if (f[1] != "" && f[2] != "") allowed_edges[f[1] SUBSEP f[2]] = 1
      }
      close(edges_file)

      n_manifests = 0
      while ((getline m < manifests_file) > 0) {
        if (m == "") continue
        n_manifests++
        manifest_list[n_manifests] = m
      }
      close(manifests_file)

      # Pass 1 over raw_file: collect package names and workspace root [workspace.dependencies].
      n_rows = 0
      while ((getline line < raw_file) > 0) {
        if (line == "") continue
        split(line, f, "\t")
        m = manifest_list[f[1]]; kind = f[2]; ln = f[3]
        key = (f[4] == "-" ? "" : f[4])
        pkg = (f[5] == "-" ? "" : f[5])
        pv  = (f[6] == "-" ? "" : f[6])
        ws_flag = f[7] + 0

        if (kind == "pkg") {
          pkg_of_manifest[m] = pkg
          continue
        }
        if (kind == "lib") {
          lib_of_manifest[m] = pkg
          continue
        }
        if (kind == "err") {
          print m ":" ln ": " pv
          continue
        }
        n_rows++
        r_m[n_rows] = m
        r_kind[n_rows] = kind
        r_ln[n_rows] = ln
        r_key[n_rows] = key
        r_pkg[n_rows] = pkg
        r_pv[n_rows] = pv
        r_ws[n_rows] = ws_flag
        r_cabi[n_rows] = f[8] + 0

        if (kind == "ws" && m ~ /^[^\/]+\/Cargo\.toml$/) {
          w = ws_of(m)
          eff_p = (pkg != "" ? pkg : key)
          wrel = (pv != "" ? rel_from(w, pv) : "")
          ws_dep_pkg[w SUBSEP key] = eff_p
          ws_dep_rel[w SUBSEP key] = wrel
          ws_cabi[w SUBSEP key] = r_cabi[n_rows]
          if (w == "desktop" && (wrel == "sdk" || wrel ~ /^sdk\//)) {
            desktop_sdk_key[key] = 1
            if (eff_p != "") desktop_sdk_pkg[norm_crate(eff_p)] = 1
          }
        }
      }
      close(raw_file)

      # Pre-index composition roots and xtask packages & paths.
      for (i = 1; i <= n_manifests; i++) {
        m = manifest_list[i]
        role = ""
        if (m == "backend/Cargo.toml" || m == "sdk/Cargo.toml" ||
            m == "runtime/Cargo.toml" ||
            m == "desktop/src-tauri/Cargo.toml" ||
            m == "graphics/android-cdylib/Cargo.toml" ||
            m == "graphics/webgpu-cdylib/Cargo.toml" ||
            m == "wasm/cdylib/Cargo.toml") {
          role = "composition root"
        } else if (m ~ /^[^\/]+\/xtask\/Cargo\.toml$/) {
          role = "xtask"
        }
        if (role != "") {
          cdir = dirname_of(m)
          comp_dir_role[cdir] = role
          cpkg = pkg_of_manifest[m]
          if (cpkg != "") {
            comp_pkg_role[norm_crate(cpkg)] = role
            comp_pkg_dir[norm_crate(cpkg)] = cdir
          }
        }
      }

      # Check strict 4-layer enclosure for every manifest under */crates/.
      for (i = 1; i <= n_manifests; i++) {
        m = manifest_list[i]
        if (m ~ /^[^\/]+\/crates\/Cargo\.toml$/) {
          print m ": crate directly under crates/ is not strictly enclosed in <module>/{domain, application, infrastructure, presentation} (S-65)"
        } else if (m ~ /^[^\/]+\/crates\/(domain|application|infrastructure|presentation)\/Cargo\.toml$/) {
          print m ": crate under crates/ has no module segment before layer (not strictly enclosed in <module>/{domain, application, infrastructure, presentation}; S-65)"
        } else if (m ~ /^[^\/]+\/crates\/shared\/(domain|application|infrastructure|presentation)\/Cargo\.toml$/) {
          print m ": crate under crates/shared/ has no <capability> segment before layer (must be crates/shared/<capability>/{domain, application, infrastructure, presentation}; S-65)"
        } else if (m ~ /^[^\/]+\/crates\/.+\/Cargo\.toml$/) {
          depth = split(m, parts, "/")
          # Backend shared submodules and the optional tier-2 macro owner
          # in backend and sdk have one more segment before the layer.
          deep = (depth == 7 && parts[3] == "shared" &&
                  (parts[1] == "backend" || (parts[1] == "sdk" && parts[5] == "macros")))
          if (m ~ /^(contracts|backend|sdk|runtime|wasm|desktop|graphics)\/crates\// &&
              !deep && depth != (parts[3] == "shared" ? 6 : 5)) {
            print m ": crate is not strictly enclosed in crates/<module>/<layer> or crates/shared/<capability>/<layer> (S-65)"
          } else if (m ~ /\/domain\/Cargo\.toml$/) src_layer[m] = "domain"
          else if (m ~ /\/application\/Cargo\.toml$/) src_layer[m] = "application"
          else if (m ~ /\/infrastructure\/Cargo\.toml$/) src_layer[m] = "infrastructure"
          else if (m ~ /\/presentation\/Cargo\.toml$/) src_layer[m] = "presentation"
          else {
            print m ": crate under crates/ is not strictly enclosed in {domain, application, infrastructure, presentation} (S-65)"
          }
          if (deep && (m in src_layer)) {
            expected_lib = "shared_" parts[4] "_" parts[5] "_" src_layer[m]
            expected_pkg = norm_crate(expected_lib)
            if (parts[5] !~ /^[a-z][a-z0-9]*(_[a-z0-9]+)*$/ ||
                parts[5] ~ /^(domain|application|infrastructure|presentation)$/)
              print m ": shared submodule must be snake_case and cannot be a layer name (S-65)"
            else if ((m in pkg_of_manifest) && pkg_of_manifest[m] != expected_pkg)
              print m ": expected shared package name " expected_pkg " (S-65)"
            else if ((m in lib_of_manifest) && lib_of_manifest[m] != expected_lib)
              print m ": expected shared library name " expected_lib " (S-65)"
          }
        }
      }

      # Evaluate every dependency row against all Cargo policies.
      gateway_manifest = "sdk/crates/shared/gateway/infrastructure/Cargo.toml"
      runtime_gateway_manifest = "runtime/crates/shared/gateway/infrastructure/Cargo.toml"
      wasm_contracts_manifest = "wasm/crates/shared/contracts/infrastructure/Cargo.toml"
      llm_manifest = "backend/crates/shared/llm/infrastructure/Cargo.toml"
      desktop_shell_infra = "desktop/crates/shell/infrastructure/Cargo.toml"

      for (i = 1; i <= n_rows; i++) {
        m = r_m[i]; kind = r_kind[i]; ln = r_ln[i]
        key = r_key[i]; pkg = r_pkg[i]; pv = r_pv[i]; ws_flag = r_ws[i]
        w = ws_of(m)
        mdir = dirname_of(m)
        src_target = target_for_path(m)

        eff_pkg = (pkg != "" ? pkg : key)
        cabi = r_cabi[i]
        direct_rel = eff_rel = (pv != "" ? rel_from(mdir, pv) : "")
        if (kind != "ws" && ws_flag) {
          lookup = ""
          if ((w SUBSEP key) in ws_dep_pkg) lookup = key
          else if (pkg != "" && (w SUBSEP pkg) in ws_dep_pkg) lookup = pkg
          if (lookup != "") {
            # Cargo takes the entire destination from the workspace, even when
            # the member also spells a package or path. Check the path at its owner.
            eff_pkg = ws_dep_pkg[w SUBSEP lookup]
            eff_rel = ws_dep_rel[w SUBSEP lookup]
            cabi = cabi || ws_cabi[w SUBSEP lookup]
            pkg = pv = ""
          }
        }
        eff_pkg_norm = norm_crate(eff_pkg)
        label = (eff_pkg != "" ? eff_pkg : key)
        if (m == desktop_shell_infra && eff_rel == "sdk" && !cabi)
          print m ":" ln ": desktop SDK dependency must enable the cabi feature"

        # ---- 1. Strict 4-layer crate edges + composition-root/xtask ban ----
        if ((m in src_layer) && (kind == "deps" || kind == "build")) {
          sl = src_layer[m]

          matched_dir = ""; matched_role = ""
          if (eff_rel != "" && eff_rel != "!outside" && (eff_rel in comp_dir_role)) {
            matched_dir = eff_rel; matched_role = comp_dir_role[eff_rel]
          } else if (eff_pkg_norm != "" && (eff_pkg_norm in comp_pkg_role)) {
            matched_dir = comp_pkg_dir[eff_pkg_norm]; matched_role = comp_pkg_role[eff_pkg_norm]
          }
          if (matched_role != "") {
            if (!(m == desktop_shell_infra && matched_dir == "sdk")) {
              print m ":" ln ": crate under crates/ cannot depend on workspace " matched_role " \047" label "\047 (S-65/S-66)"
            }
          }

          path_layer = ""
          if (eff_rel != "" && eff_rel != "!outside") {
            path_layer = layer_from_path(eff_rel)
          } else if (pv != "") {
            path_layer = layer_from_path(norm_path(pv))
          }
          pkg_layer = layer_from_name(eff_pkg)

          # The kernel and serialization crates have no first-party dependencies,
          # even on otherwise legal layers (contracts-workspace.toml [crates]).
          if (m ~ /^contracts\/crates\/shared\/(kernel\/domain|serialization\/(presentation|infrastructure))\/Cargo\.toml$/ &&
              (eff_rel ~ /^contracts\/crates\// ||
               eff_pkg_norm ~ /^shared-(kernel-domain|serialization-(presentation|infrastructure)|api-(domain|application|infrastructure|presentation))$/)) {
            print m ":" ln ": contract kernel and serialization crates cannot depend on another contract crate (via \047" key "\047; S-65)"
          } else if (path_layer != "") {
            check_layer(m, ln, sl, path_layer, label)
            if (pkg_layer != "" && pkg_layer != path_layer) {
              check_layer(m, ln, sl, pkg_layer, label)
            }
          } else if (pkg_layer != "") {
            check_layer(m, ln, sl, pkg_layer, label)
          }
        }

        # ---- 2. Cargo paths cross-workspace firewall ----
        direct_sdk_reported = 0
        if (pv != "") {
          if (direct_rel == "" || direct_rel == "!outside") {
            print m ":" ln ": path dependency \047" pv "\047 resolves outside the repo"
          } else {
            dep_target = target_for_path(direct_rel)
            if (src_target != dep_target) {
              if (contract_mode == "artifact" && (direct_rel == "contracts" || direct_rel ~ /^contracts\//)) {
                print m ":" ln ": sibling contracts path \047" pv "\047 is forbidden in mode = \"artifact\" (S-69; consume versioned contract artifacts)"
              } else if (direct_rel ~ /^contracts\/crates\/shared\/[^\/]+\/(domain|application|infrastructure|presentation)$/) {
                if (direct_rel !~ /^contracts\/crates\/shared\/(kernel\/domain|serialization\/(presentation|infrastructure)|api\/(domain|application|infrastructure|presentation))$/)
                  print m ":" ln ": unregistered contract crate " direct_rel " (S-65)"
                # Sanctioned cross-workspace contracts path strictly in {backend,sdk,runtime,wasm}/Cargo.toml [workspace.dependencies] (monorepo-layout.toml, S-65/S-66/S-70/S-72).
                if (!((m == "backend/Cargo.toml" || m == "sdk/Cargo.toml" || m == "runtime/Cargo.toml" || m == "wasm/Cargo.toml") && kind == "ws")) {
                  print m ":" ln ": cross-workspace contracts path \047" pv "\047 is allowed only in {backend,sdk,runtime,wasm}/Cargo.toml [workspace.dependencies] ([forbidden_edges] cross_workspace_path)"
                }
              } else if (direct_rel ~ /^contracts\/crates\/shared\//) {
                print m ":" ln ": cross-workspace contracts path \047" pv "\047 is not strictly enclosed in <capability>/{domain, application, infrastructure, presentation} (S-65)"
              } else if (m == "wasm/Cargo.toml" && kind == "ws" && (direct_rel ~ /^runtime\/crates\/[^\/]+\/(domain|application)$/ || direct_rel ~ /^runtime\/crates\/shared\/[^\/]+\/(domain|application)$/)) {
                if (contract_mode == "artifact") {
                  print m ":" ln ": sibling runtime path \047" pv "\047 is forbidden in mode = \"artifact\" (S-69/S-72; consume versioned upstream artifacts)"
                }
                # Sanctioned S-72 portable rust-runtime domain/application path in wasm/Cargo.toml [workspace.dependencies].
              } else if (((m == "desktop/Cargo.toml" && kind == "ws") || m == desktop_shell_infra) && direct_rel == "sdk") {
                # Sanctioned S-18/S-66 desktop C-ABI link.
              } else if (m == "desktop/Cargo.toml" && direct_rel == "sdk") {
                direct_sdk_reported = 1
                print m ":" ln ": cross-workspace path \047" pv "\047 in desktop/Cargo.toml is allowed only in [workspace.dependencies] ([forbidden_edges] cross_workspace_path)"
              } else {
                if (direct_rel == "sdk" || direct_rel ~ /^sdk\//) direct_sdk_reported = 1
                print m ":" ln ": cross-workspace path \047" pv "\047 is not under contracts/crates/shared/ ([forbidden_edges] cross_workspace_path)"
              }
              if (dep_target == "") {
                print m ":" ln ": path dependency \047" pv "\047 resolves under no registry root"
              } else if (!((src_target SUBSEP dep_target) in allowed_edges)) {
                print m ":" ln ": edge " src_target " -> " dep_target " is not in [dependency_flow.edges]"
              }
            }
          }
        }

        # ---- 3. desktop/ S-18/S-66 {project}-core .workspace = true confinement ----
        if (w == "desktop" && m != "desktop/Cargo.toml" && m != desktop_shell_infra && kind != "ws" && !direct_sdk_reported) {
          if ((key in desktop_sdk_key) || (pkg != "" && (pkg in desktop_sdk_key)) ||
              (eff_pkg_norm != "" && (eff_pkg_norm in desktop_sdk_pkg)) ||
              eff_rel == "sdk" || eff_rel ~ /^sdk\//) {
            print m ":" ln ": desktop crate other than shell-infrastructure references sdk crate \047" label "\047 (cross-workspace path S-18/S-66; [forbidden_edges] cross_workspace_path)"
          }
        }

        # ---- 4. wire_crate_importers (sdk/, runtime/, wasm/, backend/ S-66/S-70/S-72) ----
        if (src_target == "rust-sdk" || src_target == "rust-backend" || src_target == "rust-runtime" || src_target == "wasm-runtime") {
          is_api_pres = (eff_pkg_norm == "shared-api-presentation" || eff_rel == "contracts/crates/shared/api/presentation")
          is_api_infra = (eff_pkg_norm == "shared-api-infrastructure" || eff_rel == "contracts/crates/shared/api/infrastructure")

          if (src_target == "rust-sdk") {
            if (kind != "ws" && m != "sdk/crates/shared/cabi/presentation/Cargo.toml" &&
                (eff_pkg_norm == "shared-serialization-presentation" || eff_rel == "contracts/crates/shared/serialization/presentation")) {
              print m ":" ln ": only shared-cabi-presentation may depend on shared-serialization-presentation in sdk/ (via \047" key "\047; S-66)"
            }
            if (is_api_pres) {
              print m ":" ln ": sdk manifest references shared-api-presentation (via \047" key "\047) (forbidden everywhere in sdk/ under S-66; use shared-api-infrastructure in shared-gateway-infrastructure only) ([forbidden_edges] wire_crate_importers)"
            }
            if (kind != "ws" && is_api_infra && m != gateway_manifest) {
              print m ":" ln ": an sdk crate other than shared-gateway-infrastructure depends on shared-api-infrastructure (via \047" key "\047) ([forbidden_edges] wire_crate_importers)"
            }
          } else if (src_target == "rust-runtime") {
            if (is_api_pres) {
              print m ":" ln ": runtime manifest references shared-api-presentation (via \047" key "\047) (forbidden everywhere in runtime/ under S-70; use shared-api-infrastructure in shared-gateway-infrastructure only) ([forbidden_edges] wire_crate_importers)"
            }
            if (kind != "ws" && is_api_infra && m != runtime_gateway_manifest) {
              print m ":" ln ": a runtime crate other than shared-gateway-infrastructure depends on shared-api-infrastructure (via \047" key "\047) ([forbidden_edges] wire_crate_importers)"
            }
          } else if (src_target == "wasm-runtime") {
            if (is_api_pres) {
              print m ":" ln ": wasm manifest references shared-api-presentation (via \047" key "\047) (forbidden everywhere in wasm/ under S-72) ([forbidden_edges] wire_crate_importers)"
            }
            if (kind != "ws" && is_api_infra && m != wasm_contracts_manifest) {
              print m ":" ln ": a wasm crate other than shared-contracts-infrastructure depends on shared-api-infrastructure (via \047" key "\047) ([forbidden_edges] wire_crate_importers)"
            }
            if (kind != "ws" && eff_pkg_norm == "wasm-bindgen" && m != "wasm/crates/shared/wasm/presentation/Cargo.toml" && m != "wasm/cdylib/Cargo.toml") {
              print m ":" ln ": wasm-bindgen is confined strictly to wasm/crates/shared/wasm/presentation and wasm/cdylib (S-72)"
            }
          } else if (src_target == "rust-backend") {
            if (kind != "ws" && is_api_infra && m != llm_manifest && m != "backend/xtask/Cargo.toml") {
              print m ":" ln ": a backend crate other than shared-llm-infrastructure or backend/xtask depends on shared-api-infrastructure (via \047" key "\047) ([forbidden_edges] wire_crate_importers)"
            }
          }
        }
      }
    }
  ' /dev/null > "$TMP/cargo_edges"
  while IFS= read -r msg; do
    [ -n "$msg" ] || continue
    violation "$msg"
  done < "$TMP/cargo_edges"
fi

# --------------------------------------------- extern "C" / "system" sites ----
# [forbidden_edges] extern_c_exports, extern_c_imports and graphics_exports (S-65/S-66):
# - sdk/: exports (no_mangle/export_name + extern "C"/"C-unwind") only in
#   sdk/crates/shared/cabi/presentation/; extern "C"/"C-unwind" import blocks only in
#   sdk/crates/shared/native/infrastructure/.
# - graphics/: extern "C"/"C-unwind" forbidden everywhere; extern "system" confined to
#   graphics/crates/android/presentation/src/exports/ and graphics/android-cdylib/src/,
#   with a private, feature-gated Vulkan validation callback exception.
# - desktop/: extern "C"/"C-unwind" blocks confined strictly to
#   desktop/crates/shell/infrastructure/src/core/.
RS_EXTERN_FILES=()
matching_files '^(sdk|graphics|desktop)/.*\.rs$'
while IFS= read -r rs_file; do
  [ -n "$rs_file" ] || continue
  [ -f "$rs_file" ] || continue
  RS_EXTERN_FILES+=("$rs_file")
done < "$TMP/matches"

if [ "${#RS_EXTERN_FILES[@]}" -gt 0 ]; then
  LC_ALL=C awk '
    function record_c_fn(ln) {
      if (cur_file ~ /^sdk\//) {
        if (cur_file !~ /^sdk\/crates\/shared\/cabi\/presentation\//) {
          if (item_export)
            print cur_file ":" ln ": extern \"C\" export outside shared-cabi-presentation ([forbidden_edges] extern_c_exports)"
        }
      } else if (cur_file ~ /^graphics\//) {
        print cur_file ":" ln ": extern \"C\" is forbidden in graphics/ ([forbidden_edges] graphics_exports)"
      }
    }

    function record_c_import(ln) {
      if (cur_file ~ /^sdk\//) {
        if (cur_file !~ /^sdk\/crates\/shared\/native\/infrastructure\//) {
          print cur_file ":" ln ": extern \"C\" import block outside shared-native-infrastructure ([forbidden_edges] extern_c_imports)"
        }
      } else if (cur_file ~ /^graphics\//) {
        print cur_file ":" ln ": extern \"C\" is forbidden in graphics/ ([forbidden_edges] graphics_exports)"
      } else if (cur_file ~ /^desktop\//) {
        if (cur_file !~ /^desktop\/crates\/shell\/infrastructure\/src\/core\//) {
          print cur_file ":" ln ": extern \"C\" block outside desktop/crates/shell/infrastructure/src/core/ ([forbidden_edges] extern_c_imports, S-66)"
        }
      }
    }

    function record_graphics_system(ln, name) {
      if (!graphics_file) return
      sub(/^r#/, "", name)
      if (system_fn && extern_abi == "\"system\"" && !attr_depth && name ~ /^[[:alpha:]_\200-\377][[:alnum:]_\200-\377]*$/) {
        if (jni_file && name == "JNI_OnLoad" && item_public == 1 && item_unsafe && item_export && !seen_onload) {
          seen_onload = 1
          item_export = 0
          return
        }
        if (native_file && !item_public && !item_export && name != "JNI_OnLoad") return
        if (debug_file && debug_gate && item_unsafe && !item_public && !item_export && name == "debug_callback") return
      }
      print cur_file ":" ln ": forbidden extern \"system\" item (only JNI_OnLoad, private registered natives and the gated debug_callback are allowed) ([forbidden_edges] graphics_exports)"
    }

    function finish_prefix() {
      if (graphics_file && item_export)
        print cur_file ":" item_export ": only JNI_OnLoad may have an export attribute ([forbidden_edges] graphics_exports)"
      debug_gate = item_public = item_unsafe = item_export = 0
    }

    function finish_extern(token) {
      if (extern_abi ~ /^"system(-unwind)?"$/) {
        record_graphics_system(extern_line, token)
      } else if (extern_abi == "" || extern_abi ~ /^"C(-unwind)?"$/) {
        if (token == "{") record_c_import(extern_line)
        else if (token == "fn" || (extern_abi != "" && cur_file ~ /^graphics\//)) record_c_fn(extern_line)
      }
      extern_line = 0
      extern_abi = ""
      system_fn = 0
    }

    function flush_rust_file() {
      if (extern_line > 0) finish_extern("")
      finish_prefix()
    }

    # Keep only atomic string tokens used by the ABI check and the Vulkan feature gate.
    function rust_string(value) {
      return (value ~ /^(C(-unwind)?|system(-unwind)?|debug-validation)$/) ? "\"" value "\"" : "\"\""
    }

    function rust_ascii(hex,   i, value) {
      gsub(/_/, "", hex)
      hex = tolower(hex)
      for (i = 1; i <= length(hex); i++) {
        value = 16 * value + index("0123456789abcdef", substr(hex, i, 1)) - 1
        if (value > 127) return "@"
      }
      return value > 0 ? sprintf("%c", value) : "@"
    }

    function strip_rust_line(line,   i, n, c, two, out, rpos, hashes, tail, value) {
      out = ""
      i = 1
      n = length(line)
      while (i <= n) {
        c = substr(line, i, 1)
        two = substr(line, i, 2)
        if (inblock > 0) {
          if (two == "/*") { inblock++; i += 2 }
          else if (two == "*/") {
            inblock--; i += 2
            if (inblock == 0) out = out " "
          } else { i++ }
          continue
        }
        if (inraw) {
          if (substr(line, i, length(raw_end)) == raw_end) {
            i += length(raw_end)
            inraw = 0
            out = out rust_string(literal)
          } else {
            if (length(literal) <= length("debug-validation")) literal = literal c
            i++
          }
          continue
        }
        if (instr) {
          if (string_continues && c ~ /[[:space:]]/) { i++; continue }
          string_continues = 0
          if (c == "\\") {
            if (i == n || (i == n - 1 && substr(line, n) == "\r")) {
              string_continues = 1
              break
            }
            tail = substr(line, i)
            if (match(tail, /^\\x[[:xdigit:]][[:xdigit:]]/)) value = rust_ascii(substr(tail, 3, 2))
            else if (match(tail, /^\\u\{[[:xdigit:]_]+\}/)) value = rust_ascii(substr(tail, 4, RLENGTH - 4))
            else { value = "@"; RLENGTH = 2 }
            if (length(literal) <= length("debug-validation")) literal = literal value
            i += RLENGTH
          } else if (c == "\"") {
            instr = 0
            out = out rust_string(literal)
            i++
          } else {
            if (length(literal) <= length("debug-validation")) literal = literal c
            i++
          }
          continue
        }
        if (two == "/*") { inblock = 1; i += 2; continue }
        if (two == "//") break
        if ((c == "r" || ((c == "b" || c == "c") && substr(line, i + 1, 1) == "r")) &&
            (i == 1 || substr(line, i - 1, 1) !~ /[A-Za-z0-9_]/)) {
          rpos = (c == "r" ? i + 1 : i + 2)
          hashes = ""
          while (rpos <= n && substr(line, rpos, 1) == "#") {
            hashes = hashes "#"
            rpos++
          }
          if (rpos <= n && substr(line, rpos, 1) == "\"") {
            inraw = 1
            raw_end = "\"" hashes
            if (c != "r") out = out c
            literal = ""
            i = rpos + 1
            continue
          }
        }
        if (c == "\047" && match(substr(line, i), /^\047([^\047\\]|\\(x[[:xdigit:]][[:xdigit:]]|u\{[[:xdigit:]_]+\}|.))\047/)) {
          out = out "\047\047"
          i += RLENGTH
          continue
        }
        if (c == "\"") {
          instr = 1
          literal = ""
          i++
          continue
        }
        out = out c
        i++
      }
      if (inraw || (instr && !string_continues)) literal = "@"
      return out
    }

    # cfg_attr may attach an export attribute, including its Rust 2024 unsafe form.
    function export_attr(attr,   parts, count, i, token, depth, after_predicate, child) {
      if (attr ~ /^(no_mangle|export_name)( |$)/) return 1
      if (attr ~ /^unsafe \( /) return export_attr(substr(attr, length("unsafe ( ") + 1))
      if (attr !~ /^cfg_attr \( /) return 0
      count = split(attr, parts, " ")
      for (i = 3; i <= count; i++) {
        token = parts[i]
        if (depth == 0 && (token == "," || token == ")")) {
          if (child != "" && export_attr(child)) return 1
          if (token == ")") break
          after_predicate = 1
          child = ""
        } else {
          if (token == "(" || token == "[" || token == "{") depth++
          if (token == ")" || token == "]" || token == "}") depth--
          if (after_predicate) child = child (child == "" ? "" : " ") token
        }
      }
      return 0
    }

    # Consume attribute and restricted visibility tokens before reading item qualifiers.
    function rust_prefix(token, ln) {
      if (attr_depth > 0) {
        if (token == "[") attr_depth++
        if (token == "]" && --attr_depth == 0) {
          if (export_attr(attr_text)) {
            if (sdk_file) item_export = attr_line
            else if (jni_file && !attr_inner && attr_text == "unsafe ( no_mangle )" && !item_export)
              item_export = attr_line
            else
              print cur_file ":" attr_line ": only JNI_OnLoad may have an export attribute ([forbidden_edges] graphics_exports)"
          }
          if (!attr_inner && attr_text ~ /^cfg \( feature = "debug-validation"( ,)? \)$/) debug_gate = 1
          attr_line = 0
        } else {
          sub(/^r#/, "", token)
          attr_text = attr_text (attr_text == "" ? "" : " ") token
        }
        return 1
      }
      if (attr_line && token == "!") { attr_inner = 1; return 1 }
      if (attr_line && token == "[") { attr_depth = 1; return 1 }
      attr_line = 0
      if (token == "#") {
        attr_line = ln
        attr_inner = 0
        attr_text = ""
        return 1
      }
      if (visibility_scope) {
        if (token == ")") visibility_scope = 0
        return 1
      }
      if (visibility_start && token == "(") {
        visibility_start = 0
        visibility_scope = 1
        item_public = 2
        return 1
      }
      visibility_start = (token == "pub")
      if (visibility_start) item_public = 1
      if (token == "unsafe") item_unsafe = 1
      return 0
    }

    function scan_rust_token(token, ln,   in_prefix) {
      if (graphics_file || sdk_file) in_prefix = rust_prefix(token, ln)
      if (extern_line > 0) {
        if (extern_abi == "" && token ~ /^"/) { extern_abi = token; return }
        # Read through the name to distinguish a function from an import block or type.
        if (graphics_file && extern_abi == "\"system\"" && token == "fn" && !system_fn) {
          system_fn = 1
          return
        }
        finish_extern(token)
      }
      if (token == "extern") {
        extern_line = ln
      } else if (!in_prefix && token !~ /^(pub|const|async|safe|unsafe)$/) finish_prefix()
    }

    FNR == 1 {
      if (cur_file != "") flush_rust_file()
      sub(/^\357\273\277/, "", $0)
      cur_file = FILENAME
      graphics_file = (cur_file ~ /^graphics\//)
      sdk_file = (cur_file ~ /^sdk\//)
      jni_file = (cur_file == "graphics/android-cdylib/src/jni_onload.rs")
      native_file = (cur_file ~ /^graphics\/crates\/android\/presentation\/src\/exports\//)
      debug_file = (cur_file == "graphics/crates/vulkan/infrastructure/src/vk/debug.rs")
      inblock = instr = inraw = string_continues = 0
      extern_line = 0
      extern_abi = ""
      seen_onload = system_fn = visibility_start = visibility_scope = attr_line = attr_depth = 0
    }

    {
      code = strip_rust_line($0)
      if (!graphics_file && !sdk_file && !extern_line && code !~ /extern/) next
      # Keep UTF-8 bytes with their identifier so a longer name cannot match an allowed prefix.
      while (match(code, /^[[:space:]]+|^(r#)?[[:alpha:]_\200-\377][[:alnum:]_\200-\377]*|^"[^"]*"|^./)) {
        token = substr(code, 1, RLENGTH)
        code = substr(code, RLENGTH + 1)
        if (token !~ /^[[:space:]]/) scan_rust_token(token, FNR)
      }
    }

    END {
      if (cur_file != "") flush_rust_file()
    }
  ' "${RS_EXTERN_FILES[@]}" > "$TMP/rust_edges"
  while IFS= read -r msg; do
    [ -n "$msg" ] || continue
    violation "$msg"
  done < "$TMP/rust_edges"
fi

# ------------------------------------------------------------- Gradle edges ----
# Every android/**/build.gradle* file is scanned (N-3); the include(...) calls only derive the
# public :sdk:* set below. gradle_project_decls emits "line<TAB>configuration<TAB>project" for
# every project(...) call: a configuration carried across lines is remembered until its call
# closes (SF-2), and every call on a line is read, including project(path = "...") (SF-4).
project_target() {
  case "$1" in
    :sdk:*) printf 'kotlin-sdk' ;;
    :app|:app:*|:feature:*|:core:*|:baselineprofile) printf 'kotlin-app' ;;
    :wear|:wear:*) printf 'wear-app' ;;
    :graphics) printf 'graphics' ;;
    *) printf '' ;;
  esac
}

gradle_project_decls() {
  awk -v exports_only="${2:-0}" '
    function trim(s) {
      sub(/^[[:space:]]+/, "", s)
      sub(/[[:space:]]+$/, "", s)
      return s
    }
    # Drop every comment outside a quoted string, so a configuration followed by a note
    # ("implementation( // note") still reaches the pending rules (MF-4). A /* ... */ block
    # can span lines. Only Kotlin permits nested blocks. In both dialects a line
    # comment marker inside a block is ordinary text, even on its closing line.
    # A triple-quoted string is tracked across lines in in_raw and emitted on each line as a
    # balanced single-line double-quoted string ("..."), so downstream single-quote scanners
    # stay synchronized across multi-line raw strings, embedded quotes, 4+-quote Kotlin closers,
    # and trailing backslashes while still preserving project(""":sdk:testing""") arguments.
    function strip_comment(s,   i, n, c, nx, quote, out, size, name) {
      out = ""
      quote = ""
      n = length(s)
      if (in_raw != "") out = out "\""
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (in_block) {
          if (FILENAME ~ /\.kts$/ && substr(s, i, 2) == "/*") {
            in_block++
            i++
          } else if (substr(s, i, 2) == "*/") {
            if (--in_block == 0) out = out " "
            i++
          }
          continue
        }
        if (in_raw != "") {
          if ((in_raw == "\047\047\047" || (in_raw == "\"\"\"" && !(FILENAME ~ /\.kts$/))) && c == "\\") {
            if (i < n) {
              nx = substr(s, i + 1, 1)
              if (nx == "\"" || nx == "\\") out = out "\\" nx
              else out = out nx
              i++
            }
            continue
          }
          if (substr(s, i, 3) == in_raw) {
            if (in_raw == "\"\"\"" && (FILENAME ~ /\.kts$/)) {
              while (substr(s, i, 4) == "\"\"\"\"") {
                out = out "\\\""
                i++
              }
            }
            out = out "\""
            i += 2
            in_raw = ""
            continue
          }
          if (c == "\\" || c == "\"") out = out "\\" c
          else out = out c
          continue
        }
        if (quote == "" && FILENAME ~ /\.kts$/ && c == "`" && (size = index(substr(s, i+1), "`"))) {
          # An escaped name is one identifier, even when it contains comment delimiters.
          name = substr(s, i+1, size-1)
          out = out (name ~ /^[A-Za-z_][A-Za-z0-9_]*$/ ? name : "`" name "`")
          i += size
          continue
        }
        if (quote == "" && (substr(s, i, 3) == "\"\"\"" || substr(s, i, 3) == "\047\047\047")) {
          in_raw = substr(s, i, 3)
          out = out "\""
          i += 2
          continue
        }
        if (quote != "") {
          if (c == "\\") {
            out = out c substr(s, i + 1, 1)
            i++
            continue
          }
          if (c == quote) quote = ""
        } else if (c == "\"" || c == "\047") {
          quote = c
        } else if (c == "/" && substr(s, i + 1, 1) == "/") {
          break
        } else if (c == "/" && substr(s, i + 1, 1) == "*") {
          in_block = 1
          i++
          continue
        }
        out = out c
      }
      if (in_raw != "") out = out "\""
      return out
    }
    # Closing delimiter of a call or trailing lambda, ignoring quoted contents.
    function matching_close(s, open_idx,   i, n, c, q, d, left, right) {
      left = substr(s, open_idx, 1)
      right = (left == "(" ? ")" : (left == "<" ? ">" : (left == "[" ? "]" : "}")))
      d = 0; q = ""; n = length(s)
      for (i = open_idx; i <= n; i++) {
        c = substr(s, i, 1)
        if (q != "") {
          if (q != "`" && c == "\\") { i++; continue }
          if (c == q) q = ""
        } else if (c == "\"" || c == "\047" || c == "`") {
          q = c
        } else if (c == left) {
          d++
        } else if (c == right && !(right == ">" && i > 1 && substr(s, i-1, 1) == "-")) {
          d--
          if (d == 0) return i
        }
      }
      return 0
    }
    # Only these accesses preserve a known Project receiver and its outer configuration.
    function project_chain(s,   member, end_at) {
      s = trim(s)
      while (s != "") {
        sub(/^!![[:space:]]*/, "", s)
        if (s == "") break
        if (!match(s, /^\??\.[[:space:]]*[A-Za-z_][A-Za-z0-9_]*/)) return 0
        member = substr(s, 1, RLENGTH)
        s = trim(substr(s, RLENGTH + 1))
        sub(/^\??\.[[:space:]]*/, "", member)
        if (member ~ /^(also|apply|let|run|takeIf|takeUnless)$/ && s ~ /^[{(]/) {
          end_at = matching_close(s, 1)
          if (!end_at) return 0
          s = trim(substr(s, end_at + 1))
        } else if (member !~ /^(this|project|rootProject|parent|dependencies)$/) return 0
      }
      return 1
    }
    # Locate the next unquoted `project(` (or receiver-qualified `this.project(` /
    # `dependencies.project(` / `rootProject.project(` / `project.project(`) call at or after
    # start_at, setting proj_match_start and proj_open_paren. Returns 1 when found, 0 otherwise.
    function find_project_open(s, start_at,   i, n, c, q, prev, rest, paren_len, open_off, tail_b, lead) {
      q = ""; n = length(s)
      proj_chained = 0
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (q != "") {
          if (q != "`" && c == "\\") { i++; continue }
          if (c == q) q = ""
          continue
        }
        if (c == "\"" || c == "\047" || c == "`") { q = c; continue }
        if (i < start_at) continue
        # Constraints select versions without adding a dependency. Keep them
        # in the normal edge scan, but never publish them as runtime exports.
        if (exports_only && c == "{") {
          lead = trim(substr(s, 1, i - 1))
          if (lead == "") lead = trim(source[current_line - 1])
          if (constraint_depth || lead ~ /(^|[^[:alnum:]_])constraints$/) constraint_depth++
        } else if (c == "}" && constraint_depth) constraint_depth--
        if (c == "p" && substr(s, i, 7) == "project") {
          rest = substr(s, i + 7)
          if (!match(rest, /^[[:space:]]*\(/)) continue
          paren_len = RLENGTH
          open_off = i + 7 + paren_len - 1
          prev = (i > 1 ? substr(s, i - 1, 1) : "")
          tail_b = substr(s, start_at, i - start_at)
          if (match(tail_b, /\??\.[[:space:]]*$/)) {
            # start_at is immediately after the previous scanned project call.
            if ((start_at > 1 || continued_project) &&
                project_chain(substr(tail_b, 1, RSTART - 1))) {
              proj_match_start = start_at
              proj_open_paren = open_off
              proj_chained = 1
              return 1
            }
            if (match(tail_b, /((this|project|rootProject|parent|dependencies)[[:space:]]*(!![[:space:]]*)?\??\.[[:space:]]*)+$/)) {
              lead = (RSTART > 1 ? substr(tail_b, RSTART - 1, 1) : "")
              if (lead == "" || lead !~ /[A-Za-z0-9_.]/) {
                proj_match_start = start_at + RSTART - 1
                proj_open_paren = open_off
                return 1
              }
            }
            # Even an indexed or opaque receiver can select a forbidden project.
            # Resolve its outer configuration afresh, as for an unqualified call.
            proj_match_start = i
            proj_open_paren = open_off
            return 1
          }
          if (prev == "" || prev !~ /[A-Za-z0-9_.]/) {
            proj_match_start = i
            proj_open_paren = open_off
            return 1
          }
        }
      }
      return 0
    }
    # A project path must be a complete literal. Accept positional arguments,
    # named arguments and Gradle maps, including an optional configuration.
    # Never turn part of a computed expression into a public SDK project.
    function project_path(call,   args, key, value, path, configuration, groups) {
      args = trim(substr(call, 2, length(call)-2))
      sub(/,[[:space:]]*$/, "", args)
      if (match(args, /^mapOf[[:space:]]*\(/)) {
        if (matching_close(args, RLENGTH) != length(args)) return ""
        args = trim(substr(args, RLENGTH+1, length(args)-RLENGTH-1))
      } else if (substr(args, 1, 1) == "[" && matching_close(args, 1) == length(args)) {
        args = trim(substr(args, 2, length(args)-2))
      }
      while (args != "") {
        key = (path == "" ? "path" : "configuration")
        if (match(args, /^((path|configuration)[[:space:]]*[:=]|("(path|configuration)"|\047(path|configuration)\047)[[:space:]]*(to|:))/)) {
          key = (substr(args, 1, RLENGTH) ~ /path/ ? "path" : "configuration")
          args = trim(substr(args, RLENGTH+1))
        }
        groups = 0
        while (sub(/^\([[:space:]]*/, "", args)) groups++
        if (match(args, /^("[^"$\\]*"|\047[^\047$\\]*\047)/)) {
          value = substr(args, 2, RLENGTH-2)
        } else if (key != "configuration" || !match(args, /^[A-Za-z_][A-Za-z0-9_]*/)) return ""
        args = trim(substr(args, RLENGTH+1))
        while (groups-- > 0)
          if (!sub(/^\)[[:space:]]*/, "", args)) return ""
        if (key == "path") {
          if (path != "" || value !~ /^:[^[:cntrl:]]+$/) return ""
          path = value
        } else if (configuration++) return ""
        if (args != "" && !sub(/^,[[:space:]]*/, "", args)) return ""
      }
      return path
    }
    # Count net unquoted parenthesis delta in a comment-stripped string.
    function paren_delta(s,   i, n, c, q, d) {
      d = 0; q = ""; n = length(s)
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (q != "") {
          if (c == "\\") { i++; continue }
          if (c == q) q = ""
        } else if (c == "\"" || c == "\047" || c == "`") {
          q = c
        } else if (c == "(") {
          d++
        } else if (c == ")") {
          d--
        }
      }
      return d
    }
    # Zero selects the outermost unmatched paren. Positive positions count from the right.
    # The receiver walk also tracks braces and brackets to keep block and call arguments distinct.
    function unclosed_open(s, from_right, all_frames,   i, n, c, q, sp, stack) {
      sp = 0; q = ""; n = length(s)
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (q != "") {
          if (q != "`" && c == "\\") { i++; continue }
          if (c == q) q = ""
        } else if (c == "\"" || c == "\047" || c == "`") {
          q = c
        } else if (c == "(" || (all_frames && (c == "{" || c == "["))) {
          sp++; stack[sp] = i
        } else if (c == ")" || (all_frames && (c == "}" || c == "]"))) {
          if (sp > 0) sp--
        }
      }
      if (!sp || sp < from_right) return 0
      return stack[from_right ? sp - from_right + 1 : 1]
    }
    # Return the slice of s after the last unquoted top-level statement delimiter (;, {, }).
    function last_stmt(s,   i, n, c, q, d, cut) {
      d = 0; q = ""; cut = 0; n = length(s)
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (q != "") {
          if (c == "\\") { i++; continue }
          if (c == q) q = ""
        } else if (c == "\"" || c == "\047") {
          q = c
        } else if (c == "(") {
          d++
        } else if (c == ")") {
          if (d > 0) d--
        } else if (d == 0 && (c == ";" || c == "{" || c == "}")) {
          cut = i
        }
      }
      return (cut > 0 ? substr(s, cut + 1) : s)
    }
    # True when s contains an unquoted assignment "=" (not ==, !=, <=, >=) at paren depth 0.
    function has_assign_op(s,   i, n, c, q, d, prev, nxt) {
      d = 0; q = ""; n = length(s)
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        if (q != "") {
          if (c == "\\") { i++; continue }
          if (c == q) q = ""
        } else if (c == "\"" || c == "\047") {
          q = c
        } else if (c == "(") {
          d++
        } else if (c == ")") {
          if (d > 0) d--
        } else if (d == 0 && c == "=") {
          prev = (i > 1 ? substr(s, i - 1, 1) : "")
          nxt = (i < n ? substr(s, i + 1, 1) : "")
          if (prev !~ /[=!<>]/ && nxt != "=") return 1
        }
      }
      return 0
    }
    function is_cfg_name(tok) {
      return (tok ~ /^(api|implementation|compileOnly|runtimeOnly|annotationProcessor|kapt|ksp|coreLibraryDesugaring|compile|runtime|lintChecks|lintPublish|detektPlugins|baselineProfile|wearApp|add|[a-z][A-Za-z0-9_]*(Api|Implementation|CompileOnly|RuntimeOnly|AnnotationProcessor|Kapt|Ksp|Compile|Runtime|CoreLibraryDesugaring|BaselineProfile|WearApp|Test)|(kapt|ksp|test)[A-Z][A-Za-z0-9_]*)$/)
    }
    # Does the trailing ")" close a control head? Its opening paren and keyword may be on earlier lines.
    function control_head(before, behind,   s, needed, open_at) {
      s = substr(before, 1, length(before) - 1)
      needed = 1
      while (!(open_at = unclosed_open(s, needed))) {
        if (!behind) return 0
        needed -= paren_delta(s)
        s = source[behind--]
      }
      s = trim(substr(s, 1, open_at - 1))
      if (s == "" && behind > 0) s = trim(source[behind])
      return s ~ /(^|[^[:alnum:]_$])(if|while|for|when)$/
    }
    function grouping_prefix(before, behind,   operand) {
      if (before ~ /\)$/) return control_head(before, behind)
      if (before ~ /(^|[^[:alnum:]_$])(else|return|throw|do|in|is|as|return@([A-Za-z_][A-Za-z0-9_]*|`[^`]+`))$/) return 1
      if (match(before, /[[:space:]]+(to|and|or|xor|shl|shr|ushr|until|downTo|step)$/)) {
        operand = substr(before, 1, RSTART - 1)
        if (operand ~ /\)$/) return !control_head(operand, behind)
        return operand ~ /([[:alnum:]_$"\047`\]}]|!!)$/ && operand !~ /(^|[^[:alnum:]_$])(return|else|throw)$/
      }
      return before !~ /([[:alnum:]_$"\047`\]]|!!)$/
    }
    # Keep just the top-level syntax on each side of a possible result. Punctuation in
    # strings, call arguments, or nested blocks cannot introduce a branch or argument.
    function arm_shape(s, mark_returns, labels,   i, c, q, depth, out, count) {
      for (i = 1; i <= length(s); i++) {
        c = substr(s, i, 1)
        if (q != "") {
          if (q != "`" && c == "\\") i++
          else if (c == q) q = ""
        } else if (!depth && mark_returns && c == "@" && out ~ /(^|[^[:alnum:]_$])return$/ &&
                   match(substr(s, i+1), /^([A-Za-z_][A-Za-z0-9_]*|`[^`]+`)/)) {
          # Preserve the return target without exposing syntax inside a backticked label.
          labels[++count] = kotlin_id(substr(s, i+1, RLENGTH))
          out = out "@" count; i += RLENGTH
        } else if (c == "\"" || c == "\047" || c == "`") {
          q = c
          if (!depth) out = out "#"
        } else if (c ~ /^[(\[{]$/) {
          if (!depth) out = out c
          depth++
        } else if (c ~ /^[)\]}]$/) {
          depth--
          if (!depth) out = out c
        } else if (!depth) out = out c
      }
      return out
    }
    function strip_type_arguments(s,   i, d, c) {
      s = trim(s)
      if (s ~ />$/) {
        for (i = length(s); i > 0; i--) {
          c = substr(s, i, 1)
          if (c == ">" && (i == 1 || substr(s, i-1, 1) != "-")) d++
          else if (c == "<" && !--d) break
        }
        if (!i) return s
        s = trim(substr(s, 1, i-1))
      }
      return s
    }
    function kotlin_id(s) {
      return (substr(s, 1, 1) == "`" ? substr(s, 2, length(s)-2) : s)
    }
    # These scope functions return their lambda result.
    function scope_name(s) {
      s = strip_type_arguments(s)
      if (!match(s, /([A-Za-z_][A-Za-z0-9_]*|`[^`]+`)$/)) return ""
      s = kotlin_id(substr(s, RSTART))
      return (s ~ /^(run|let|with)$/ ? s : "")
    }
    # Grouping parens around the lambda belong to the enclosing call argument.
    function ungroup_block_argument(s) {
      while (s ~ /[(,=][[:space:]]*\($/) s = trim(substr(s, 1, length(s)-1))
      return s
    }
    function block_head(s, behind,   open_at, label, arg, name, named_block) {
      s = trim(s)
      if (!length(s) && behind > 0) s = trim(source[behind--])
      if (match(s, /([A-Za-z_][A-Za-z0-9_]*|`[^`]+`)@[[:space:]]*$/)) {
        label = trim(substr(s, RSTART)); sub(/@$/, "", label); label = kotlin_id(label)
        s = trim(substr(s, 1, RSTART - 1))
      }
      if (s ~ /[(,=]$/) {
        s = ungroup_block_argument(s)
        open_at = unclosed_open(s, 1)
        if (!open_at) return ""
        name = scope_name(substr(s, 1, open_at - 1))
        arg = trim(arm_shape(substr(s, open_at + 1)))
        named_block = sub(/(^|,[[:space:]]*)block[[:space:]]*=$/, "", arg)
        if ((name ~ /^(run|let)$/ && arg == "") ||
            (name == "with" && (arg ~ /^[^,]+,$/ || named_block)))
          return "arg:" (label ? label : name)
        return ""
      }
      if (s ~ /\)$/) {
        s = substr(s, 1, length(s) - 1)
        while (!(open_at = unclosed_open(s, 1)) && behind > 0)
          s = source[behind--] "\n" s
        if (!open_at) return ""
        s = trim(substr(s, 1, open_at - 1))
      }
      if (!length(s) && behind > 0) s = trim(source[behind])
      if ((name = scope_name(s))) return "lambda:" (label ? label : name)
      if (s ~ /(^|[^[:alnum:]_$])when$/) return "when"
      if (s ~ /(^|[^[:alnum:]_$])(for|while|do|finally)$/) return "side-effects"
      if (s ~ /(^|[^[:alnum:]_$])(if|else|try|catch)$/ || s ~ /->$/) return "block"
      return ""
    }
    # Consume one balanced group, including continuation lines only as needed.
    function cfg_rest(cursor) {
      if (trim(cursor["tail"]) == "" && cursor["ahead"] && cursor["ahead"] <= line_count)
        cursor["tail"] = cursor["tail"] "\n" source[cursor["ahead"]++]
      return trim(cursor["tail"])
    }
    function cfg_group(cursor,   s, end_at) {
      s = cfg_rest(cursor)
      if (s !~ /^[<({\[]/) return ""
      while (!(end_at = matching_close(s, 1)) && cursor["ahead"] && cursor["ahead"] <= line_count)
        s = s "\n" source[cursor["ahead"]++]
      if (!end_at) return ""
      cursor["tail"] = substr(s, end_at + 1)
      return substr(s, 1, end_at)
    }
    function cfg_annotation_segment(cursor,   s) {
      s = cfg_rest(cursor)
      if (!match(s, /^([[:alpha:]_][[:alnum:]_]*|`[^`]+`)/)) return ""
      cursor["tail"] = substr(s, RLENGTH + 1)
      return substr(s, 1, RLENGTH)
    }
    function cfg_annotations(cursor, type_modifier,   s, segment, ahead) {
      s = cfg_rest(cursor)
      while (s ~ /^@/) {
        cursor["tail"] = substr(s, 2)
        segment = cfg_annotation_segment(cursor)
        s = cfg_rest(cursor)
        if (segment ~ /^(file|property|field|get|set|receiver|param|setparam|delegate)$/ && s ~ /^:/) {
          cursor["tail"] = substr(s, 2)
          segment = cfg_annotation_segment(cursor)
          s = cfg_rest(cursor)
        }
        if (segment == "" && s ~ /^\[/) {
          if (!cfg_group(cursor)) return 0
          s = cfg_rest(cursor)
          continue
        }
        if (segment == "") return 0
        while (s ~ /^\./) {
          cursor["tail"] = substr(s, 2)
          if (cfg_annotation_segment(cursor) == "") return 0
          s = cfg_rest(cursor)
        }
        if (s ~ /^</ && !cfg_group(cursor)) return 0
        s = cfg_rest(cursor)
        if (s ~ /^\(/) {
          ahead = cursor["ahead"]
          if (!cfg_group(cursor)) return 0
          if (type_modifier && cfg_rest(cursor) ~ /^->/) {
            cursor["tail"] = s; cursor["ahead"] = ahead
            return 1
          }
        }
        s = cfg_rest(cursor)
      }
      return 1
    }
    function cfg_annotation_end(s, i,   cursor) {
      if (FILENAME !~ /\.kts$/ || (i > 1 && substr(s, i-1, 1) ~ /[[:alnum:]_$`]/)) return 0
      cursor["tail"] = substr(s, i)
      return cfg_annotations(cursor) ? length(s) - length(cursor["tail"]) : 0
    }
    # The receiver walk looks back from the operand. Consume annotations in its
    # prefix using the same grammar as the forward walk, preserving return labels.
    function cfg_expression_prefix(s,   i, c, q, end_at, out) {
      if (!index(s, "@") || FILENAME !~ /\.kts$/) return s
      for (i = 1; i <= length(s); i++) {
        c = substr(s, i, 1)
        if (q != "") {
          if (c == "\\" && q != "`") { out = out c substr(s, ++i, 1); continue }
          if (c == q) q = ""
        } else if (c == "\"" || c == "\047" || c == "`") q = c
        else if (c == "@" && (end_at = cfg_annotation_end(s, i))) {
          i = end_at
          out = out " "
          continue
        }
        out = out c
      }
      return out
    }
    function cfg_cast(cursor, list_kind,   s, parens, result, tail, dot) {
      # suspend is also a legal type name. Consume the modifier only before a type.
      while (1) {
        if (!cfg_annotations(cursor, 1)) return 0
        s = cfg_rest(cursor)
        if (s !~ /^suspend([[:space:]]*[(@]|[[:space:]]+[A-Za-z_`])/) break
        sub(/^suspend[[:space:]]*/, "", s)
        cursor["tail"] = s
      }
      parens = (s ~ /^\(/)
      if (parens) {
        if (!cfg_group(cursor)) return 0
      } else {
        do {
          if (!sub(/^([A-Za-z_][A-Za-z0-9_]*|`[^`]+`)/, "", s)) return 0
          cursor["tail"] = s
          if (cfg_rest(cursor) ~ /^</ && !cfg_group(cursor) && list_kind != "when") return 0
          s = cfg_rest(cursor)
          dot = (s ~ /^\.[[:space:]]*[A-Za-z_`]/)
          if (dot) s = trim(substr(s, 2))
        } while (dot)
      }
      s = cfg_rest(cursor)
      # Extension function types have a receiver before their parameter list.
      if (sub(/^\??[[:space:]]*\.[[:space:]]*\(/, "(", s)) {
        cursor["tail"] = s
        if (!cfg_group(cursor)) return 0
        parens = 1
        s = cfg_rest(cursor)
      }
      if (parens && s ~ /^->/) {
        # In a signature, (T) -> expr can also be a parenthesized type followed
        # by the lambda arrow. Commit to a function type only at a type boundary.
        result["tail"] = substr(s, 3); result["ahead"] = cursor["ahead"]
        if (cfg_cast(result, list_kind)) {
          tail = cfg_rest(result)
          if (!list_kind || tail ~ /^(,|->)/ || (list_kind == "tuple" && tail == "") ||
              (list_kind == "when" && tail ~ /^(&&|\|\||[!=]=|[<>]|\?:|!?(in|is)([^[:alnum:]_$]|$))/ && index(tail, "->"))) {
            cursor["tail"] = tail; cursor["ahead"] = result["ahead"]
            return 1
          }
        }
      }
      if (match(s, /^&[[:space:]]*((kotlin|`kotlin`)[[:space:]]*\.[[:space:]]*)?(Any|`Any`)/) &&
          substr(s, RLENGTH+1, 1) !~ /[[:alnum:]_]/) s = trim(substr(s, RLENGTH+1))
      if (s !~ /^\?[.:]/) sub(/^\?/, "", s)
      cursor["tail"] = s
      return 1
    }
    # A let/run/with returns its receiver only if that value is a result of
    # the lambda. Ignore occurrences in strings, calls and discarded statements.
    function identity_body(s, receiver, label,   pos, first, token, q, c, end_at) {
      s = "{" s "}"
      for (pos = 1; pos <= length(s); pos++) {
        c = substr(s, pos, 1)
        if (q != "") {
          if (c == "\\" && q != "`") pos++
          else if (c == q) q = ""
        } else if (c == "\"" || c == "\047") q = c
        else if (c == "@" && (end_at = cfg_annotation_end(s, pos))) pos = end_at
        else if (c == "`" || c ~ /[A-Za-z_]/) {
          first = pos
          if (!match(substr(s, pos), /^(`[^`]+`|[A-Za-z_][A-Za-z0-9_]*)/)) continue
          token = substr(s, pos, RLENGTH); pos += RLENGTH-1
          if (kotlin_id(token) != kotlin_id(receiver) || (receiver == "this" && token != "this") ||
              trim(substr(s, 1, first-1)) ~ /[.@]$/) continue
          if (token == "this" && substr(s, pos+1, 1) == "@") {
            if (!match(substr(s, pos+2), /^(`[^`]+`|[A-Za-z_][A-Za-z0-9_]*)/)) continue
            if (kotlin_id(substr(s, pos+2, RLENGTH)) != label) continue
            pos += RLENGTH+1
          }
          if (cfg_invoked(s, first, pos, 0, label, substr(s, first, pos-first+1))) return 1
        }
      }
      return 0
    }
    function scope_lambda(cursor, name,   s, group, arg) {
      if (cfg_rest(cursor) ~ /^</ && !cfg_group(cursor)) return 0
      if (cfg_rest(cursor) ~ /^\(/) {
        if (!(group = cfg_group(cursor))) return 0
        s = trim(substr(group, 2, length(group)-2))
      }
      if (s != "") {
        if (name !~ /^(let|run)$/) return 1
        sub(/^block[[:space:]]*=[[:space:]]*/, "", s)
        arg["tail"] = s
        return lambda_body(arg, name) && cfg_rest(arg) ~ /^,?$/
      }
      return lambda_body(cursor, name)
    }
    # Parse just the parameter list at the start of a lambda or destructuring group.
    # Keep the single parameter (for let) and record any binding of a captured name.
    function lambda_parameters(cursor, sought, tuple,   s, group, inner, id, count, comma) {
      do {
        if (!cfg_annotations(cursor)) return 0
        s = cfg_rest(cursor)
        if (s ~ /^\(/ && !tuple) {
          if (!(group = cfg_group(cursor))) return 0
          inner["tail"] = substr(group, 2, length(group)-2)
          if (!lambda_parameters(inner, sought, 1)) return 0
          if (inner["binds"]) cursor["binds"] = 1
          id = ""
        } else {
          if (!match(s, /^(`[^`]+`|[A-Za-z_][A-Za-z0-9_]*)/)) return 0
          id = substr(s, 1, RLENGTH); cursor["tail"] = substr(s, RLENGTH+1)
          if (id != "_" && kotlin_id(id) == kotlin_id(sought)) cursor["binds"] = 1
        }
        cursor["parameter"] = (++count == 1 ? id : "")
        s = cfg_rest(cursor)
        if (sub(/^:/, "", s)) {
          cursor["tail"] = s
          if (!cfg_cast(cursor, tuple ? "tuple" : "lambda")) return 0
          s = cfg_rest(cursor)
        }
        comma = sub(/^,/, "", s)
        if (comma) { cursor["tail"] = s; s = cfg_rest(cursor) }
        if (tuple && s == "") return 1
        if (!tuple && sub(/^->/, "", s)) { cursor["tail"] = s; return 1 }
        if (!comma) return 0
      } while (1)
    }
    function lambda_body(cursor, name,   s, group, label, receiver, inner) {
      if (!cfg_annotations(cursor)) return 0
      s = cfg_rest(cursor)
      if (s ~ /^\(/) {
        if (!(group = cfg_group(cursor))) return 0
        inner["tail"] = substr(group, 2, length(group)-2)
        return lambda_body(inner, name) && cfg_rest(inner) == ""
      }
      label = name
      if (match(s, /^([A-Za-z_][A-Za-z0-9_]*|`[^`]+`)@/)) {
        label = kotlin_id(substr(s, 1, RLENGTH-1))
        cursor["tail"] = substr(s, RLENGTH+1)
      }
      if (cfg_rest(cursor) !~ /^\{/ || !(group = cfg_group(cursor))) return 0
      if (name !~ /^(let|run|with)$/) return 1
      s = trim(substr(group, 2, length(group)-2))
      receiver = (name == "let" ? "it" : "this")
      inner["tail"] = s
      if (name == "let" && lambda_parameters(inner, "")) {
        if (!(receiver = inner["parameter"])) return 0
        s = cfg_rest(inner)
      }
      return identity_body(s, receiver, label)
    }
    # Locate the block argument on either side of a with receiver, or in
    # trailing-lambda position. Only a block returning this carries the receiver.
    function with_receiver(cursor, left, right,   arg) {
      left = trim(left); right = trim(right)
      sub(/,[[:space:]]*$/, "", right)
      if (sub(/^block[[:space:]]*=[[:space:]]*/, "", left)) {
        if (right != "" || !sub(/,[[:space:]]*receiver[[:space:]]*=[[:space:]]*$/, "", left)) return 0
        arg["tail"] = left
      } else {
        sub(/^receiver[[:space:]]*=[[:space:]]*/, "", left)
        if (sub(/^,[[:space:]]*(block[[:space:]]*=[[:space:]]*)?/, "", right)) {
          arg["tail"] = right
        } else {
          return grouped_arm(left, right, "(", 0) && lambda_body(cursor, "with")
        }
      }
      return lambda_body(arg, "with") && cfg_rest(arg) == ""
    }
    function grouped_arm(left, right, head, closed_block, returning,   end_shape) {
      left = arm_shape(left)
      right = arm_shape(right)
      end_shape = trim(right)
      if (returning && right ~ /^[[:blank:]]*[;,\n]/) return 1
      if (!returning && head == "(" && (left ~ /,/ || right ~ /,/)) return 0
      if (end_shape == "" || (head != "(" && end_shape == ";")) return 1
      if (end_shape ~ /^\?:/) return 1
      if (end_shape ~ /^else([^[:alnum:]_$]|$)/ && left ~ /(^|[^[:alnum:]_$])if[[:space:]]*\(\)/) return 1
      if (end_shape ~ /^(catch[[:space:]]*\(\)|finally[[:space:]]*\{\})/ &&
          left ~ /(^|[^[:alnum:]_$])try[[:space:]]*($|\{\})/) return 1
      return head == "when" && left ~ /->/ && right ~ /->/ &&
             ((closed_block && left ~ /->[[:space:]]*$/) || right ~ /^[[:blank:]]*[;\n]/)
    }
    # A nested lambda can bind a fresh parameter or a fresh implicit receiver.
    # A qualified this still names its enclosing labeled receiver.
    function rebinds_receiver(outside, left, receiver,   signature, call, open_at) {
      if (receiver ~ /^this@/) return 0
      signature["tail"] = left
      if (lambda_parameters(signature, receiver)) return signature["binds"]
      call = trim(outside)
      sub(/([A-Za-z_][A-Za-z0-9_]*|`[^`]+`)@$/, "", call)
      call = trim(call)
      if (call ~ /[(,=]$/) {
        call = ungroup_block_argument(call)
        open_at = unclosed_open(call, 1)
        if (!open_at) return 0
        call = substr(call, 1, open_at-1)
      } else if (call ~ /\)$/) {
        open_at = unclosed_open(substr(call, 1, length(call)-1), 1)
        if (!open_at) return 0
        call = substr(call, 1, open_at-1)
      }
      call = strip_type_arguments(call)
      if (match(call, /`[^`]+`$/)) call = substr(call, 1, RSTART-1) kotlin_id(substr(call, RSTART))
      # The package-qualified top-level kotlin.run has no extension receiver.
      gsub(/[[:space:]]*\.[[:space:]]*/, ".", call)
      if (receiver == "this" && call ~ /(^|[^[:alnum:]_$.`])(kotlin|`kotlin`)\.run$/) return 0
      if (receiver == "this") return call ~ /(\.[[:space:]]*(run|apply)|(^|[^[:alnum:]_])with)$/
      return kotlin_id(receiver) == "it" && call ~ /(^|[^[:alnum:]_])(let|also|takeIf|takeUnless|forEach|repeat)$/
    }
    # Find the arrow that ends a when condition. A type test or cast in the
    # condition can contain a function type with its own arrow.
    function when_arrow(s,   size, token, pos, cast) {
      size = length(s)
      while (match(s, /[[:alnum:]_$]+|->/)) {
        token = substr(s, RSTART, RLENGTH)
        pos = size - length(s) + RSTART
        s = substr(s, RSTART+RLENGTH)
        if (token == "->") return pos
        if (token == "as" || token == "is") {
          if (token == "as") sub(/^\?/, "", s)
          cast["tail"] = s
          if (cfg_cast(cast, "when")) s = cast["tail"]
        }
      }
      return 0
    }
    # After leaving a nested lambda, its scope call is part of the result expression.
    # Strip that owner before checking the surrounding statement for prefix operators.
    function result_prefix(left, previous, head, result,   s, eol, line, tail, next_line, signature, arrow, labels) {
      if (head ~ /^(arg:|lambda:)/) {
        signature["tail"] = left
        if (lambda_parameters(signature, "")) left = cfg_rest(signature)
      }
      s = arm_shape(cfg_expression_prefix(left), 1, labels)
      sub(/^.*;/, "", s)
      while ((eol = index(s, "\n"))) {
        line = trim(substr(s, 1, eol-1))
        tail = trim(substr(s, eol+1))
        if (head == "when" && line !~ /[+*\/%&|^!=<>?:.-]$/) {
          next_line = tail
          sub(/\n.*/, "", next_line)
          if (when_arrow(next_line)) { s = tail; continue }
        }
        # A trailing operator or infix function still needs its operand on the next line.
        if (line ~ /[+*\/%&|^!=<>?:.-]$/ ||
            line ~ /[[:alnum:]_$#)\]}][[:blank:]]+([A-Za-z_][A-Za-z0-9_]*|#)$/ ||
            line ~ /(^|[^[:alnum:]_])((if|when)[[:space:]]*\(\)|else|try)$/ ||
            tail ~ /^(\??\.|else([^[:alnum:]_]|$))/)
          s = line " " tail
        else s = tail
      }
      s = trim(s)
      if (previous ~ /^(with|arguments|arg:|lambda:)/) {
        sub(/[[:space:]]*(#|[A-Za-z_][A-Za-z0-9_]*)@$/, "", s)
        sub(/\(\)$/, "", s)
        s = strip_type_arguments(s)
        if (match(s, /[[:alnum:]_$#]+$/) && substr(s, RSTART) ~ /^(run|let|with|#)$/) {
          s = trim(substr(s, 1, RSTART-1))
          while (sub(/\??\.$/, "", s)) {
            s = trim(s)
            sub(/(\(\)|\[\]|\{\}|!!)+$/, "", s)
            s = strip_type_arguments(s)
            sub(/[[:alnum:]_$#]+$/, "", s)
            s = trim(s)
          }
        }
      }
      if (has_assign_op(s)) return 0
      if (head == "when") {
        # After an entry arrow the expression can itself contain a function type.
        # Only a completed braced entry can precede another entry on the same line.
        while ((arrow = when_arrow(s))) {
          s = trim(substr(s, arrow+2))
          if (!sub(/^\{\}[[:space:]]*/, "", s)) break
        }
      }
      return result_arm_prefix(s, result, labels)
    }
    # Check the current operand for operators that bind less tightly than Elvis.
    # arm_shape has already hidden nested expressions and quoted text.
    function elvis_comparison(s,   token, end_at, cast) {
      while (match(s, /[[:alnum:]_$]+|&&|\|\||[!=]=|[<>]/)) {
        token = substr(s, RSTART, RLENGTH); s = substr(s, RSTART+RLENGTH)
        if (token == "as") {
          sub(/^\?/, "", s); cast["tail"] = s
          if (cfg_cast(cast)) s = cast["tail"]
        } else if (token == "<" && (end_at = matching_close("<" s, 1)) &&
                   trim(substr(s, end_at)) ~ /^(\(\)|\{\}|\.|::)/) {
          s = substr(s, end_at)
        } else if (token ~ /^(in|is|&&|\|\||[!=]=|[<>])$/) return 1
      }
      return 0
    }
    function result_arm_prefix(s, result, labels,   token, prefix, depth, selected, outside, else_seen, active, target, outer_active, outer_target) {
      # Track whether each if is the result of its enclosing expression. An Elvis
      # fallback starts a new operand only in the current branch; an else selects
      # the nearest unmatched if, including when its then arm contains another if.
      active = 1
      while (match(s, /^([[:alnum:]_$]+|\?:|[^[:alnum:]_$?]+|.)/)) {
        token = substr(s, 1, RLENGTH); s = substr(s, RLENGTH+1)
        if (token == "return" && match(s, /^@[0-9]+/)) {
          target = labels[substr(s, 2, RLENGTH-1)]
          s = substr(s, RLENGTH+1); active = 1
        } else if (token == "if" && sub(/^[[:space:]]*\(\)/, "", s)) {
          outside[depth+1] = prefix
          outer_active[depth+1] = active; outer_target[depth+1] = target
          active = selected[depth+1] = active && trim(prefix) == ""
          else_seen[++depth] = 0
        } else if (token == "else") {
          while (depth && else_seen[depth]) depth--
          if (!depth && trim(prefix) != "") return 0
          if (depth) { active = selected[depth]; target = outer_target[depth] }
          else_seen[depth] = 1
          if (depth && sub(/^[[:space:]]*\{\}/, "", s)) {
            # A braced else completes this if before the next operator.
            active = outer_active[depth]; prefix = outside[depth--] "#"
            continue
          }
        } else if (token != "?:" || elvis_comparison(prefix)) {
          prefix = prefix token
          continue
        }
        prefix = ""
      }
      if (!active) return 0
      s = trim(prefix)
      result["return"] = target
      return (s == "" || s == "try" || s ~ /^when([[:space:]]*\(\))?$/ ||
              s ~ /^try[[:space:]]*\{\}([[:space:]]*catch[[:space:]]*\(\)[[:space:]]*\{\})*[[:space:]]*catch[[:space:]]*\(\)$/)
    }
    # Walk outward from the token through value-producing blocks and grouping parens.
    # Check each frame independently so a factory call or an argument list stops the walk.
    function cfg_invoked(s, first, last, behind, result_label, receiver,   cursor, before, open_at, group, frame, head, outside, rest, name, left, right, returned, wrapped, closed_block, root_frame, previous, is_result) {
      cursor["tail"] = substr(s, last + 1)
      before = substr(s, 1, first - 1)
      cursor["ahead"] = (result_label ? 0 : following_line)
      while (1) {
        rest = cfg_rest(cursor)
        if (sub(/^!!/, "", rest)) { cursor["tail"] = rest; continue }
        if (rest ~ /^as\??([[:space:](@]|$)/) {
          sub(/^as\??/, "", rest); cursor["tail"] = rest
          if (!cfg_cast(cursor)) return 0
          continue
        }
        if (!returned && rest ~ /^(\(|\??\.[[:space:]]*(invoke|`invoke`)[[:space:]]*\()/) return !result_label
        if (cursor["ahead"] && cursor["ahead"] <= line_count &&
            rest ~ /^\??\.[[:space:]]*(invoke|`invoke`)?$/) {
          cursor["tail"] = rest "\n" source[cursor["ahead"]++]
          continue
        }
        if (!returned && match(rest, /^\??\.[[:space:]]*(`[^`]+`|[A-Za-z_][A-Za-z0-9_]*)/)) {
          name = substr(rest, 1, RLENGTH); gsub(/[?.`[:space:]]/, "", name)
          if (name !~ /^(apply|also|takeIf|takeUnless|let|run)$/) return 0
          cursor["tail"] = substr(rest, RLENGTH+1)
          if (!scope_lambda(cursor, name)) return 0
          continue
        }
        if (rest == "" || (!returned && rest ~ /^\./)) return 0
        while (!(open_at = unclosed_open(before, 1, 1)) && behind > 0)
          before = source[behind--] "\n" before
        if (!open_at) return 0
        frame = substr(before, open_at, 1)
        outside = substr(before, 1, open_at - 1)
        if (trim(outside) == "" && behind > 0) outside = source[behind--] "\n" outside
        outside = cfg_expression_prefix(outside)
        cursor["tail"] = frame cursor["tail"]
        if (!(group = cfg_group(cursor))) return 0
        left = substr(before, open_at + 1)
        right = substr(group, 2, length(group) - 2)
        if (!returned && match(left, /return@([A-Za-z_][A-Za-z0-9_]*|`[^`]+`)[[:space:]]*$/) &&
            arm_shape(left) ~ /return@([A-Za-z_][A-Za-z0-9_]*|#)[[:space:]]*$/ &&
            (trim(right) == "" || right ~ /^[[:blank:]]*[;,\n]/ ||
             (right ~ /^[[:blank:]]*else([^[:alnum:]_$]|$)/ &&
              arm_shape(left) ~ /(^|[^[:alnum:]_$])if[[:space:]]*\(\)[[:space:]]*return@/)))
          returned = kotlin_id(trim(substr(left, RSTART+7)))
        root_frame = (result_label && open_at == 1 && frame == "{")
        if (result_label && !root_frame && frame == "{" && rebinds_receiver(outside, left, receiver)) return 0
        if (root_frame) head = "lambda:" result_label
        else if (frame == "(" && wrapped) { head = "arguments"; wrapped = 0 }
        else if (frame == "(" && scope_name(outside) == "with") head = "with"
        else if (frame == "(" && (returned || grouping_prefix(trim(outside), behind))) head = "("
        else if (frame == "{") head = block_head(outside, behind)
        else head = ""
        if (result_label && !returned) {
          is_result = result_prefix(left, previous, head, cursor)
          if (is_result && cursor["return"] && grouped_arm(left, right, head, closed_block, 1))
            returned = cursor["return"]
        }
        if (returned) {
          if (head == "arg:" returned || head == "lambda:" returned) returned = ""
        } else if (head == "") return 0
        else if (head == "side-effects") return 0
        else if (head == "arguments") {
          if (trim(right) !~ /^,?$/ && !(scope_name(outside) == "with" &&
              trim(right) ~ /^,[[:space:]]*receiver[[:space:]]*=/)) return 0
        } else if (head == "with") {
          if (!with_receiver(cursor, left, right)) return 0
        } else {
          if (result_label && !is_result) return 0
          if (!grouped_arm(left, right, head, closed_block)) return 0
        }
        if (root_frame) return !returned
        before = outside
        previous = head
        closed_block = (frame == "{" || head == "with" || head == "arguments")
        wrapped = (head ~ /^arg:/ || (head == "arguments" && trim(outside) ~ /[(,=]$/))
      }
    }
    # True if text contains a nested Gradle configuration call (identifier or string-invoked,
    # excluding dependency modifiers testFixtures/platform/enforcedPlatform), used to fail closed
    # on nested calls like implementation(api(...)) or testImplementation("implementation"(...)).
    # Only a continuation line has preceding source. An argument sliced from an
    # outer call starts at its own expression boundary.
    function has_nested_cfg(s, behind,   i, n, c, q, j, start, tok, argument, quoted_command, end_at) {
      n = length(s)
      for (i = 1; i <= n; i++) {
        c = substr(s, i, 1)
        q = ""
        if (c == "@" && (end_at = cfg_annotation_end(s, i))) { i = end_at; continue }
        if (c == "\"" || c == "\047" || c == "`") {
          q = c; start = ++i
          while (i <= n && substr(s, i, 1) != q) {
            if (q != "`" && substr(s, i, 1) == "\\") i++
            i++
          }
          if (i > n) return 0
          tok = substr(s, start, i - start)
        } else if (c ~ /[A-Za-z_]/) {
          start = i
          while (i + 1 <= n && substr(s, i + 1, 1) ~ /[A-Za-z0-9_]/) i++
          tok = substr(s, start, i - start + 1)
        } else continue
        if (tok ~ /^(testFixtures|platform|enforcedPlatform)$/) continue
        j = i + 1
        while (j <= n && substr(s, j, 1) ~ /[[:space:]]/) j++
        argument = (j <= n ? substr(s, j) : following)
        if ((is_cfg_name(tok) || q == "\"" || q == "\047") && cfg_invoked(s, start - (q != ""), i, behind)) return 1
        # Groovy also permits a quoted command name before its argument.
        # In Kotlin a quoted receiver needs an actual invocation.
        quoted_command = (FILENAME ~ /\.gradle$/ && q ~ /^["\047]$/ && argument !~ /^(as|in|is|to)([^[:alnum:]_$]|$)/)
        if ((q == "" || quoted_command) && is_cfg_name(tok) && (j > n || j > i + 1) && argument ~ /^[A-Za-z_"`\047]/ &&
            argument !~ /^else([^[:alnum:]_$]|$)/) return 1
      }
      return 0
    }
    # The configuration named by the current statement before one project(...) call: resolved
    # from the outermost unclosed call (so inner non-configuration wrappers like
    # dependencies.create(...) or latest(...) cannot hijack the configuration), rejecting
    # top-level assignments and nested configuration calls (fail closed), or Groovy
    # paren-less configuration when parentheses are balanced.
    function config_from(p,   cfg, open_at, before, inside, lead, tok, rest_before) {
      p = trim(last_stmt(p))
      while (p != "") {
        sub(/[[:space:]]+$/, "", p)
        open_at = unclosed_open(p, 0)
        if (open_at > 0) {
          before = trim(substr(p, 1, open_at - 1))
          inside = trim(substr(p, open_at + 1))
          if (has_assign_op(before)) return ""
          # Strip explicit Gradle receiver prefixes before add(...) or a configuration call (never dependencies.create).
          if (before ~ /^((this|project)[[:space:]]*\.[[:space:]]*)?dependencies[[:space:]]*\.[[:space:]]*add($|[[:space:]])/) {
            sub(/^((this|project)[[:space:]]*\.[[:space:]]*)?dependencies[[:space:]]*\.[[:space:]]*/, "", before)
          } else if (before ~ /^this[[:space:]]*\.[[:space:]]*([A-Za-z_"]|\047)/) {
            sub(/^this[[:space:]]*\.[[:space:]]*/, "", before)
          }
          if (match(before, /^add[[:space:]]+"[^"]+"[[:space:]]*,/)) {
            if (has_nested_cfg(substr(before, RSTART + RLENGTH) "(" inside)) return ""
            cfg = substr(before, RSTART, RLENGTH)
            sub(/^[^"]*"/, "", cfg)
            sub(/"[[:space:]]*,$/, "", cfg)
            return cfg
          }
          if (match(before, /^add[[:space:]]+\047[^\047]+\047[[:space:]]*,/)) {
            if (has_nested_cfg(substr(before, RSTART + RLENGTH) "(" inside)) return ""
            cfg = substr(before, RSTART, RLENGTH)
            sub(/^[^\047]*\047/, "", cfg)
            sub(/\047[[:space:]]*,$/, "", cfg)
            return cfg
          }
          if (before ~ /^"[^"]+"$/) {
            if (has_nested_cfg(inside)) return ""
            return substr(before, 2, length(before) - 2)
          }
          if (before ~ /^\047[^\047]+\047$/) {
            if (has_nested_cfg(inside)) return ""
            return substr(before, 2, length(before) - 2)
          }
          if (before ~ /^[A-Za-z_][A-Za-z0-9_]*$/) {
            if (before == "testFixtures" || before == "platform" || before == "enforcedPlatform") {
              p = inside
              continue
            }
            if (before == "add") {
              if (!match(inside, /^("[^"]+"|\047[^\047]+\047)/)) return ""
              cfg = substr(inside, 2, RLENGTH - 2)
              inside = trim(substr(inside, RLENGTH + 1))
              if (inside == "") return "add_lit:" cfg
              if (substr(inside, 1, 1) != "," || has_nested_cfg(substr(inside, 2))) return ""
              return cfg
            }
            if (has_nested_cfg(inside)) return ""
            if (before ~ /^(return|val|var|def|in|as|is|else|do|try|catch|throw|new|case|default|assert|if|while|for|when)$/) return ""
            return before
          }
          # Groovy paren-less config before a parenthesized wrapper: only when the remainder of
          # before consists strictly of wrapper call targets (no operators such as ?: / ? / &&).
          if (match(before, /^"[^"]+"[[:space:]]+/)) {
            rest_before = trim(substr(before, RSTART + RLENGTH))
            if (rest_before ~ /^[A-Za-z_][A-Za-z0-9_.]*([[:space:]]+[A-Za-z_][A-Za-z0-9_.]*)*$/) {
              if (has_nested_cfg(rest_before "(" inside)) return ""
              cfg = substr(before, RSTART + 1, RLENGTH - 1)
              sub(/"[[:space:]]+$/, "", cfg)
              return cfg
            }
            return ""
          }
          if (match(before, /^\047[^\047]+\047[[:space:]]+/)) {
            rest_before = trim(substr(before, RSTART + RLENGTH))
            if (rest_before ~ /^[A-Za-z_][A-Za-z0-9_.]*([[:space:]]+[A-Za-z_][A-Za-z0-9_.]*)*$/) {
              if (has_nested_cfg(rest_before "(" inside)) return ""
              cfg = substr(before, RSTART + 1, RLENGTH - 1)
              sub(/\047[[:space:]]+$/, "", cfg)
              return cfg
            }
            return ""
          }
          if (match(before, /^[A-Za-z_][A-Za-z0-9_]*[[:space:]]+/)) {
            tok = substr(before, RSTART, RLENGTH)
            sub(/[[:space:]]+$/, "", tok)
            rest_before = trim(substr(before, RSTART + RLENGTH))
            if (rest_before ~ /^[A-Za-z_][A-Za-z0-9_.]*([[:space:]]+[A-Za-z_][A-Za-z0-9_.]*)*$/) {
              if (tok == "testFixtures" || tok == "platform" || tok == "enforcedPlatform") {
                p = rest_before "(" inside
                continue
              }
              if (has_nested_cfg(rest_before "(" inside)) return ""
              if (tok !~ /^(return|val|var|def|in|as|is|else|do|try|catch|throw|new|case|default|assert|add|if|while|for|when)$/) {
                return tok
              }
            }
          }
          return ""
        }
        # Balanced parentheses: reject assignments, strip receiver prefixes, peel Groovy wrappers.
        if (has_assign_op(p)) return ""
        if (p ~ /^((this|project)[[:space:]]*\.[[:space:]]*)?dependencies[[:space:]]*\.[[:space:]]*add[[:space:]]/) {
          sub(/^((this|project)[[:space:]]*\.[[:space:]]*)?dependencies[[:space:]]*\.[[:space:]]*/, "", p)
        } else if (p ~ /^this[[:space:]]*\.[[:space:]]*([A-Za-z_"]|\047)/) {
          sub(/^this[[:space:]]*\.[[:space:]]*/, "", p)
        }
        if (match(p, /(^|[^A-Za-z0-9_.])(testFixtures|platform|enforcedPlatform)$/)) {
          lead = substr(p, RSTART, 1)
          if (RSTART == 1 && lead ~ /[A-Za-z]/) p = ""
          else p = substr(p, 1, RSTART)
          p = trim(p)
          continue
        }
        if (match(p, /^add[[:space:]]+"[^"]+"[[:space:]]*,$/)) {
          cfg = substr(p, RSTART, RLENGTH)
          sub(/^[^"]*"/, "", cfg)
          sub(/"[[:space:]]*,$/, "", cfg)
          return cfg
        }
        if (match(p, /^add[[:space:]]+\047[^\047]+\047[[:space:]]*,$/)) {
          cfg = substr(p, RSTART, RLENGTH)
          sub(/^[^\047]*\047/, "", cfg)
          sub(/\047[[:space:]]*,$/, "", cfg)
          return cfg
        }
        if (p ~ /^"[^"]+"$/) return substr(p, 2, length(p) - 2)
        if (p ~ /^\047[^\047]+\047$/) return substr(p, 2, length(p) - 2)
        if (p ~ /^[A-Za-z_][A-Za-z0-9_]*$/) {
          if (p ~ /^(return|val|var|def|in|as|is|else|do|try|catch|throw|new|case|default|assert|add|if|while|for|when)$/) return ""
          return p
        }
        return ""
      }
      return ""
    }
    # Update multi-line pending configuration and parenthesis depth for a line with no project(...).
    function update_pending_from_line(s,   i, n, c, q, closed_at, tail, tt, d, derived) {
      if (pending != "" && pending_depth > 0) {
        closed_at = 0; q = ""; n = length(s)
        for (i = 1; i <= n; i++) {
          c = substr(s, i, 1)
          if (q != "") {
            if (c == "\\") { i++; continue }
            if (c == q) q = ""
          } else if (c == "\"" || c == "\047") {
            q = c
          } else if (c == "(") {
            pending_depth++
          } else if (c == ")") {
            pending_depth--
            if (pending_depth <= 0) {
              pending = ""
              pending_depth = 0
              closed_at = i
              break
            }
          }
        }
        if (closed_at == 0 && has_nested_cfg(s, current_line - 1)) {
          pending = "?"
        }
        if (closed_at > 0) {
          tail = trim(substr(s, closed_at + 1))
          if (tail != "") update_pending_from_line(tail)
        }
        return
      }
      tt = trim(s)
      if (tt == "") return
      if (tt ~ /^[)};]/) {
        pending = ""
        pending_depth = 0
        sub(/^[)};[:space:]]+/, "", tt)
        if (tt != "") update_pending_from_line(tt)
        return
      }
      d = paren_delta(tt)
      if (d > 0) {
        if (pending != "" && pending_depth == -1 && tt !~ /[;{}]/) {
          # Continuation argument of a Groovy comma-terminated call (e.g. add api,\n wrapper().
          if (has_nested_cfg(tt, current_line - 1)) pending = "?"
          pending_depth = d
          return
        }
        derived = config_from(tt)
        if (derived != "") {
          pending = derived
        } else if (pending != "" && tt ~ /^(testFixtures|platform|enforcedPlatform)[[:space:]]*\(/) {
          # Preserve outer configuration.
        } else if (match(tt, /(^|[^A-Za-z0-9_.]|((this|project)[[:space:]]*\.[[:space:]]*)?dependencies[[:space:]]*\.[[:space:]]*|this[[:space:]]*\.[[:space:]]*)add[[:space:]]*\([[:space:]]*$/)) {
          pending = "add"
        } else {
          pending = "?"
        }
        pending_depth = d
      } else if (tt ~ /,$/) {
        derived = config_from(tt)
        if (derived != "") {
          pending = derived
          pending_depth = -1
        }
      } else if (pending_depth == -1) {
        pending = ""
        pending_depth = 0
      }
    }
    # Resolve configuration for a project(...) call given its blanked prefix p, outer pending
    # configuration, and outer pending_depth. While still inside an open outer call without
    # closing it or crossing a statement boundary, preserve pend directly so inner wrappers
    # (e.g. dependencies.create(...) or latest(...)) cannot overwrite it.
    function resolve_cfg(p, pend, pdepth,   i, n, c, q, rem, closed_at, has_delim, tail, cfg) {
      if (p == "") return pend
      if (pdepth > 0) {
        rem = pdepth; q = ""; closed_at = 0; has_delim = 0; n = length(p)
        for (i = 1; i <= n; i++) {
          c = substr(p, i, 1)
          if (q != "") {
            if (c == "\\") { i++; continue }
            if (c == q) q = ""
          } else if (c == "\"" || c == "\047") {
            q = c
          } else if (c == "(") {
            rem++
          } else if (c == ")") {
            rem--
            if (rem <= 0) { closed_at = i; break }
          } else if (c == ";" || c == "{" || c == "}") {
            has_delim = 1
          }
        }
        if (closed_at == 0) {
          if (has_nested_cfg(p, current_line - 1)) return ""
          if (!has_delim) return pend
        }
        if (closed_at > 0) {
          tail = trim(substr(p, closed_at + 1))
          return (tail != "" ? config_from(tail) : "")
        }
      } else if (pdepth == -1 && pend != "") {
        q = ""; has_delim = 0; n = length(p)
        for (i = 1; i <= n; i++) {
          c = substr(p, i, 1)
          if (q != "") {
            if (c == "\\") { i++; continue }
            if (c == q) q = ""
          } else if (c == "\"" || c == "\047") {
            q = c
          } else if (c == ";" || c == "{" || c == "}") {
            has_delim = 1
            break
          }
        }
        if (!has_delim) {
          if (has_nested_cfg(p, current_line - 1)) return ""
          return pend
        }
      }
      cfg = config_from(p)
      if (cfg == "") cfg = pend
      return cfg
    }
    # A non-empty placeholder keeps a missing field from collapsing in the tab-separated
    # consumer: "?" is an underivable configuration (main scope, fail closed) and "-" is an
    # underivable project target (a violation) (MF-4).
    function emit(lineno, cfg, proj) {
      if (constraint_depth) return
      if (cfg == "" || cfg == "add" || substr(cfg, 1, 8) == "add_lit:") cfg = "?"
      if (proj == "") proj = "-"
      print lineno "\t" cfg "\t" proj
    }
    BEGIN {
      in_block = 0
      in_raw = ""
      pending = ""
      pending_depth = 0
      open = 0
      open_text = ""
      open_line = 0
      open_prefix = ""
    }
    function scan_declaration_line(line, lineno,   t, pos, prefix, close_at, call, tail, start) {
      t = trim(line)
      pos = 1
      prefix = ""
      # While resolving a prefix, the next token is the project call itself.
      following = "p"
      following_line = 0

      # SF-7: a project(...) call that opened on an earlier line is completed here.
      if (open) {
        open_text = open_text " " line
        close_at = matching_close(open_text, 1)
        if (close_at == 0) return
        call = substr(open_text, 1, close_at)
        emit(open_line, project_cfg, project_path(call))
        open = 0
        # The rest of the closing line (paired with blanked open_prefix) may close the outer
        # call and/or hold another project(...) or new multi-line configuration call.
        line = open_text
        pos = close_at + 1
        prefix = open_prefix " "
      } else if (substr(pending, 1, 8) == "add_lit:") {
        if (t ~ /^,/) pending = substr(pending, 9)
        else pending = "?"
      } else if (pending == "add") {
        if (match(t, /^("[^"]+"|\047[^\047]+\047)/)) {
          pending = substr(t, 2, RLENGTH - 2)
          line = trim(substr(t, RLENGTH + 1))
          if (line == "") pending = "add_lit:" pending
          else if (line !~ /^,/) pending = "?"
        } else {
          pending = "?"
        }
      }

      # Keep the original receiver in line for chain detection. Only the configuration
      # prefix drops already consumed calls (they have zero net parenthesis depth).
      while (find_project_open(line, pos)) {
        start = proj_match_start
        prefix = prefix substr(line, pos, start - pos)
        if (!proj_chained) project_cfg = resolve_cfg(trim(prefix), pending, pending_depth)
        close_at = matching_close(line, proj_open_paren)
        if (close_at == 0) {
          # SF-7: buffer from project( until its balanced closing parenthesis.
          open = 1
          open_text = substr(line, proj_open_paren)
          open_line = lineno
          open_prefix = prefix
          return
        }
        call = substr(line, proj_open_paren, close_at - proj_open_paren + 1)
        emit(lineno, project_cfg, project_path(call))
        prefix = prefix " "
        pos = close_at + 1
      }
      tail = substr(line, pos)
      continued_project = ((pos > 1 || continued_project) && project_chain(tail))
      following_line = current_line + 1
      following = trim(source[following_line])
      update_pending_from_line(prefix tail)
    }
    {
      stripped = strip_comment($0)
      if (trim(stripped) == "") next
      # Kotlin permits a newline between the call name and its argument list.
      if (stripped ~ /^[[:space:]]*\(/ && source[line_count] ~ /(^|[^[:alnum:]_])project[[:space:]]*$/) {
        source[line_count] = source[line_count] " " stripped
        next
      }
      source[++line_count] = stripped
      source_number[line_count] = FNR
    }
    END {
      for (current_line = 1; current_line <= line_count; current_line++)
        scan_declaration_line(source[current_line], source_number[current_line])
      # Fail closed: an unclosed call is reported, never silently dropped (SF-7).
      if (open) emit(open_line, "?", "!unclosed")
    }
  ' "$1"
}

GRADLE_SETTINGS="android/settings.gradle.kts"
: > "$TMP/gradle_literals"
: > "$TMP/gradle_scan"
: > "$TMP/gradle_projects"
: > "$TMP/gradle_api_expanded"
# Only a tracked settings file is configuration: an untracked copy in the working tree must
# not add or remove a project.
if is_tracked "$GRADLE_SETTINGS" && [ -f "$GRADLE_SETTINGS" ]; then
  # Tokenize once so include, mapOf and listOf all use the same direct-argument
  # rule. Strings stay atomic even across nested Kotlin interpolation frames.
  LC_ALL=C awk '
    function token(value) {
        word[++count] = value
        parent[count] = frame
        if (value == "(" || value == "{" || value == "[") frame = count
        else if (frame && (value == ")" || value == "}" || value == "]")) {
            closing[frame] = count
            frame = parent[frame]
        }
    }

    # Only the exact interpolation prefix denotes a variable in a multi-dollar
    # string. A shorter run is literal and a longer run adds a literal dollar.
    function is_template(text, dollars,   prefix) {
        while (dollars-- > 0) prefix = prefix "$"
        gsub(/\{module\}/, "module", text)
        gsub(/\{layer\}/, "layer", text)
        sub(/^:/, "", text)
        return text == "sdk:" prefix "module:" prefix "layer"
    }

    function lex_line(s,   i, c, pair, delim, size, name, dollars) {
        for (i = 1; i <= length(s); i++) {
            c = substr(s, i, 1)
            pair = substr(s, i, 2)
            if (in_block) {
                if (pair == "/*") { in_block++; i++ }
                else if (pair == "*/") { in_block--; i++ }
                continue
            }
            if (sd && quote[sd] != "") {
                delim = quote[sd]
                if (length(delim) == 1 && c == "\\") { i++; continue }
                if (substr(s, i, length(delim)) == delim) {
                    if (delim == "\"\"\"") {
                        while (substr(s, i, 4) == "\"\"\"\"") i++
                    }
                    if (sd == 1 && FNR == string_line && substr(delim, 1, 1) == "\"") {
                        literal[count] = substr(s, string_start, i - string_start)
                        template[count] = is_template(literal[count], threshold[sd])
                    }
                    i += length(delim) - 1
                    sd--
                } else if (c == "$" && substr(delim, 1, 1) == "\"") {
                    dollars = 1
                    while (substr(s, i + dollars, 1) == "$") dollars++
                    i += dollars - 1
                    if (dollars >= threshold[sd] && substr(s, i+1, 1) == "{") {
                        quote[++sd] = ""
                        braces[sd] = 1
                        i++
                    }
                }
                continue
            }
            if (pair == "//") break
            if (pair == "/*") { in_block = 1; i++; continue }
            if (c ~ /[[:space:]]/) continue
            if (c == "`") {
                size = index(substr(s, i+1), "`")
                if (!size) break
                name = substr(s, i+1, size-1)
                if (!sd) token(name ~ /^[A-Za-z_][A-Za-z0-9_]*$/ ? name : "`")
                i += size
                continue
            }
            dollars = 0
            if (c == "$") {
                while (substr(s, i + dollars, 1) == "$") dollars++
                if (substr(s, i + dollars, 1) == "\"") { i += dollars; c = "\"" }
            }
            if (c == "\"" || c == "\047") {
                delim = (substr(s, i, 3) == "\"\"\"" ? "\"\"\"" : c)
                if (!sd) {
                    token(c)
                    string_line = FNR
                    string_start = i + length(delim)
                }
                quote[++sd] = delim
                threshold[sd] = dollars ? dollars : 1
                i += length(delim) - 1
            } else if (sd) {
                if (c == "{") braces[sd]++
                else if (c == "}" && --braces[sd] == 0) sd--
            } else if (match(substr(s, i), /^[A-Za-z0-9_]+/)) {
                token(substr(s, i, RLENGTH))
                i += RLENGTH - 1
            } else token(c)
        }
    }

    # Skip a single balanced type argument list, never a delegate or declaration.
    function after_types(i,   depth) {
        if (word[i] != "<") return i
        for (; i <= count; i++) {
            if (word[i] == "<") depth++
            else if (word[i] == ">") {
                if (--depth == 0) return i+1
            } else if (word[i] ~ /^(val|var|by)$/ || word[i] !~ /^([A-Za-z0-9_]+|[.,?*])$/) break
        }
        return 0
    }

    function map_initializer(i) {
        if (word[i] == ":") {
            i++
            while (word[i+1] == ".") i += 2
            if (word[i] !~ /^[A-Za-z_][A-Za-z0-9_]*$/) return 0
            i = after_types(i+1)
        }
        if (word[i] != "=" || word[i+1] != "mapOf") return 0
        i = after_types(i+2)
        if (word[i] != "(" || !closing[i]) return 0
        # A chained call or map addition/subtraction can change the effective entries.
        return word[closing[i]+1] ~ /^[.?+-]$/ ? 0 : i
    }

    # Return the comma or closing parenthesis after one complete expression.
    function arg_end(i, stop) {
        while (i < stop && word[i] != ",") i = closing[i] ? closing[i]+1 : i+1
        return i
    }

    function lists_api(open_at, stop,   i, end_at) {
        if (word[open_at] != "(" || closing[open_at] != stop-1) return 0
        for (i = open_at+1; i < stop-1; i = end_at+1) {
            end_at = arg_end(i, stop-1)
            if (end_at == i+1 && literal[i] == "api") return 1
        }
        return 0
    }

    function read_layers(open_at,   i, end_at, key) {
        for (i = open_at+1; i < closing[open_at]; i = end_at+1) {
            end_at = arg_end(i, closing[open_at])
            key = literal[i]
            if (key == "" || word[i+1] != "to") continue
            # mapOf keeps the last value for a duplicate key, even when that
            # value no longer contains a directly listed public layer.
            public_api[key] = (word[i+2] == "listOf" && lists_api(after_types(i+3), end_at))
        }
    }

    function for_each(brace, receiver) {
        return word[brace] == "{" && word[brace-1] == "forEach" && word[brace-2] == "." && \
               word[brace-3] == receiver && word[brace-4] != "."
    }

    # A declaration in the loop body can hide a destructured parameter.
    function shadows(scope, stop, name,   i, j) {
        for (i = scope+1; i < stop; i++) {
            if (parent[i] != scope || word[i] !~ /^(val|var)$/) continue
            if (word[i+1] == name) return 1
            if (word[i+1] == "(")
                for (j = i+2; j < closing[i+1]; j++)
                    if (word[j] == name) return 1
        }
        return 0
    }

    # Follow both loop bindings through to the include call. Only a direct
    # iteration of the declared list can expand the public project set.
    function expands_modules(at,   inner, outer, layers) {
        inner = parent[at]
        outer = parent[inner]
        layers = word[outer+4]
        return !parent[outer] && for_each(outer, "moduleLayers") && \
               word[outer+1] == "(" && word[outer+2] == "module" && word[outer+3] == "," && \
               word[outer+5] == ")" && word[outer+6] == "-" && word[outer+7] == ">" && \
               for_each(inner, layers) && word[inner+1] == "layer" && \
               word[inner+2] == "-" && word[inner+3] == ">" && \
               !shadows(outer, inner, layers) && !shadows(outer, inner, "module") && \
               !shadows(inner, at, "layer") && !shadows(inner, at, "module")
    }

    # Control flow preserves the settings receiver. File patterns in a
    # fileTree or copy spec belong to that receiver, even inside a nested if.
    function settings_include(at,   scope, head) {
        if (word[at-1] == ".") {
            if (word[at-3] == ".") return 0
            if (word[at-2] == "settings") return 1
            if (word[at-2] != "this") return 0
        }
        for (scope = parent[at]; scope; scope = parent[scope]) {
            if (word[scope] != "{") continue
            head = scope - 1
            if (word[head] == ")") head = parent[head] - 1
            if (word[head] ~ /^(fileTree|zipTree|tarTree|copy|copySpec|from|patternSet|matching)$/) return 0
        }
        return 1
    }

    function read_include(open_at,   i, end_at, stop, args, key) {
        for (i = open_at+1; i < closing[open_at]; i = end_at+1) {
            end_at = arg_end(i, closing[open_at])
            stop = end_at
            while (word[i] == "(" && closing[i] == stop-1) { i++; stop-- }
            if (word[i] == "listOf") {
                args = after_types(i+1)
                if (word[args] == "(" && closing[args] == stop-1) read_include(args)
                continue
            }
            if (stop != i+1 || literal[i] == "") continue
            if (!template[i]) {
                print "L:" literal[i]
                continue
            }
            if (!expands_modules(open_at)) continue
            for (key in public_api)
                if (public_api[key]) print "A::sdk:" key ":api"
        }
    }

    { lex_line($0) }

    END {
        for (at = 1; at <= count; at++) {
            if (!parent[at] && word[at] ~ /^(val|var)$/ && word[at+1] == "moduleLayers") {
                initializer = map_initializer(at+2)
                if (initializer) read_layers(initializer)
            }
            # A file tree and other DSL receivers have their own include methods.
            if (word[at] != "include" || word[at+1] != "(") continue
            if (settings_include(at)) read_include(at+1)
        }
    }
  ' "$GRADLE_SETTINGS" > "$TMP/gradle_scan"
fi
while IFS= read -r record; do
  case "$record" in
    L:*) inc=${record#L:} ;;
    *) continue ;;
  esac
  [ -n "$inc" ] || continue
  case "$inc" in
    :*) ;;
    *) inc=":$inc" ;;
  esac
  # A template include (:sdk:$module:$layer) is expanded from moduleLayers below (N-7);
  # it is never treated as a literal wildcard.
  case "$inc" in
    *'$'*|*'*'*) ;;
    *) printf '%s\n' "$inc" >> "$TMP/gradle_literals" ;;
  esac
done < "$TMP/gradle_scan"
sort -u -o "$TMP/gradle_literals" "$TMP/gradle_literals"
LC_ALL=C awk 'substr($0, 1, 2) == "A:" { print substr($0, 3) }' "$TMP/gradle_scan" \
  | sort -u > "$TMP/gradle_api_expanded"

# Every android/**/build.gradle* is scanned (N-3); the include(...) calls only decide the
# literal and moduleLayers-expanded :sdk:*:api public set above.
: > "$TMP/gradle_projects"
matching_files '^android/.*/build\.gradle(\.kts)?$'
while IFS= read -r build_file; do
  [ -n "$build_file" ] || continue
  case "$build_file" in
    android/build.gradle|android/build.gradle.kts|android/build-logic/*) continue ;;
  esac
  build_dir="$(dirname "$build_file")"
  proj=":$(printf '%s' "${build_dir#android/}" | sed 's#/#:#g')"
  [ "$proj" = ":" ] && continue
  printf '%s\t%s\n' "$proj" "$build_file" >> "$TMP/gradle_projects"
done < "$TMP/matches"
sort -u -o "$TMP/gradle_projects" "$TMP/gradle_projects"

is_reserved_sdk_mod() {
  case "$1" in
    shared|kernel|runtime|testing|testing-android|fixture) return 0 ;;
  esac
  return 1
}

is_valid_sdk_proj() {
  case "$1" in
    :sdk:kernel|:sdk:runtime|:sdk:testing|:sdk:testing-android|:sdk:fixture) return 0 ;;
  esac
  if [[ "$1" =~ ^:sdk:shared:([^:]+):(domain|application|infrastructure|api)$ ]]; then
    ! is_reserved_sdk_mod "${BASH_REMATCH[1]}" && return 0
    return 1
  fi
  if [[ "$1" =~ ^:sdk:([^:]+):(domain|application|infrastructure|api)$ ]]; then
    ! is_reserved_sdk_mod "${BASH_REMATCH[1]}" && return 0
  fi
  return 1
}

is_sdk_internal_proj() {
  case "$1" in
    :sdk:kernel|:sdk:runtime|:sdk:shared:common:api) return 1 ;;
  esac
  if [[ "$1" =~ ^:sdk:([^:]+):api$ ]]; then
    ! is_reserved_sdk_mod "${BASH_REMATCH[1]}" && return 1
  fi
  return 0
}

# The shared projects have narrower dependencies than their layers alone
# imply. Their test helpers are checked separately from these project edges.
shared_sdk_edge_allowed() {
  local src="$1" dep="$2"
  [ "$dep" = ":sdk:kernel" ] && return 0
  case "$src" in
    :sdk:shared:*:domain|:sdk:shared:common:api|:sdk:shared:common:infrastructure|\
    :sdk:shared:ffi:infrastructure|:sdk:shared:keystore:infrastructure)
      return 1 ;;
    :sdk:shared:*:application)
      [ "$dep" = "${src%:application}:domain" ] ;;
    :sdk:shared:observability:infrastructure)
      [ "$dep" = ":sdk:shared:observability:domain" ] || [ "$dep" = ":sdk:shared:observability:application" ] ;;
    :sdk:shared:core:infrastructure)
      case "$dep" in
        :sdk:shared:core:domain|:sdk:shared:core:application|:sdk:shared:gate:domain|\
        :sdk:shared:observability:domain|:sdk:shared:observability:application|\
        :sdk:shared:observability:infrastructure|:sdk:shared:ffi:infrastructure) return 0 ;;
        *) return 1 ;;
      esac ;;
    *) return 0 ;; # Other capabilities follow the general layer rules.
  esac
}

is_api_cfg() {
  [[ "$1" == "api" || "$1" =~ ^[a-z][A-Za-z0-9_]*Api$ ]]
}

# Known non-exposing Gradle/Android configuration names (fail closed on anything else,
# such as listOf(...), assert ..., checkNotNull(...), or underivable "?").
is_non_api_cfg() {
  if [[ "$1" =~ ^(implementation|compileOnly|runtimeOnly|annotationProcessor|kapt|ksp|coreLibraryDesugaring|lintChecks|lintPublish|detektPlugins|baselineProfile|wearApp)$ ]]; then
    return 0
  fi
  if [[ "$1" =~ ^[a-z][A-Za-z0-9_]*(Implementation|CompileOnly|RuntimeOnly|AnnotationProcessor|Kapt|Ksp|CoreLibraryDesugaring|BaselineProfile|WearApp)$ ]]; then
    return 0
  fi
  if [[ "$1" =~ ^(kapt|ksp)[A-Z][A-Za-z0-9_]*$ ]]; then
    return 0
  fi
  return 1
}

is_test_cfg() {
  if [[ "$1" =~ ^(test|androidTest|unitTest|screenshotTest|testFixtures)(Implementation|CompileOnly|RuntimeOnly|Api|AnnotationProcessor|Kapt|Ksp|Compile|Runtime|[A-Z][A-Za-z0-9_]*(Implementation|CompileOnly|RuntimeOnly|Api|AnnotationProcessor|Kapt|Ksp|Compile|Runtime))$ ]]; then
    return 0
  fi
  if [[ "$1" =~ ^[a-z][A-Za-z0-9_]*(UnitTest|AndroidTest|ScreenshotTest|TestFixtures|Test)[A-Z0-9_]*(Implementation|CompileOnly|RuntimeOnly|Api|AnnotationProcessor|Kapt|Ksp|Compile|Runtime)$ ]]; then
    return 0
  fi
  if [[ "$1" =~ ^(kapt|ksp)(Test|AndroidTest|[A-Z][A-Za-z0-9_]*(UnitTest|AndroidTest|Test))[A-Za-z0-9_]*$ ]]; then
    return 0
  fi
  return 1
}

# Settings register feature projects. Only runtime API dependencies export them to the app.
cat "$TMP/gradle_literals" "$TMP/gradle_api_expanded" > "$TMP/gradle_includes"
: > "$TMP/public_sdk"
RUNTIME_BUILD="android/sdk/runtime/build.gradle.kts"
is_tracked "$RUNTIME_BUILD" || RUNTIME_BUILD="android/sdk/runtime/build.gradle"
if is_tracked "$RUNTIME_BUILD" && [ -f "$RUNTIME_BUILD" ]; then
  gradle_project_decls "$RUNTIME_BUILD" 1 > "$TMP/runtime_decls"
  while IFS=$'\t' read -r lineno cfg proj; do
    [ -n "$lineno" ] || continue
    if ! is_api_cfg "$cfg" || is_test_cfg "$cfg"; then
      continue
    fi
    case "$proj" in
      :sdk:*)
        if [[ "$proj" =~ ^:sdk:[^:]+:api$ ]] && ! grep -Fxq -- "$proj" "$TMP/gradle_includes"; then
          continue
        fi
        if ! is_sdk_internal_proj "$proj"; then
          printf '%s\n' "$proj" >> "$TMP/public_sdk"
        fi
        ;;
    esac
  done < "$TMP/runtime_decls"
fi
printf '%s\n' ':sdk:runtime' >> "$TMP/public_sdk"
sort -u -o "$TMP/public_sdk" "$TMP/public_sdk"

# S-68: every :sdk:* Gradle project must be one of the 5 fixed projects
# (:sdk:{kernel,runtime,testing,testing-android,fixture}) or match
# :sdk:(shared:)?<name>:{domain,application,infrastructure,api}.
while IFS= read -r proj; do
  [ -n "$proj" ] || continue
  if [[ "$proj" =~ ^:sdk: ]] && ! is_valid_sdk_proj "$proj"; then
    violation "$GRADLE_SETTINGS: :sdk:* project $proj lacks a valid DDD layer suffix" \
      "(must be a fixed :sdk:* project or match :sdk:(shared:)?<name>:{domain,application,infrastructure,api}; S-68)"
  fi
done < "$TMP/gradle_literals"
while IFS=$'\t' read -r src_proj file; do
  [ -n "$file" ] || continue
  if [[ "$src_proj" =~ ^:sdk: ]] && ! is_valid_sdk_proj "$src_proj"; then
    violation "$file:1: :sdk:* project $src_proj lacks a valid DDD layer suffix" \
      "(must be a fixed :sdk:* project or match :sdk:(shared:)?<name>:{domain,application,infrastructure,api}; S-68)"
  fi
done < "$TMP/gradle_projects"

while IFS=$'\t' read -r src_proj file; do
  [ -n "$file" ] || continue
  src_target="$(project_target "$src_proj")"
  [ -n "$src_target" ] || continue
  gradle_project_decls "$file" > "$TMP/gradle_decls"
  while IFS=$'\t' read -r lineno cfg proj; do
    [ -n "$lineno" ] || continue
    # The scanner prints "?" for an underivable configuration and "-" for an underivable
    # project target; neither may collapse and drop the declaration (MF-4).
    [ -n "$cfg" ] || cfg="?"
    [ -n "$proj" ] || proj="-"
    if [ "$proj" = "!unclosed" ]; then
      violation "$file:$lineno: cannot parse project(...): the call has no closing" \
        "parenthesis ([forbidden_edges] android_to_sdk_projects, fail closed)"
      continue
    fi
    if [ "$proj" = "-" ]; then
      violation "$file:$lineno: cannot derive the project(...) target; fail closed" \
        "([forbidden_edges] android_to_sdk_projects)"
      continue
    fi
    case "$proj" in
      :*) ;;
      *)
        violation "$file:$lineno: cannot derive a :project:path target from project(...) ($proj); fail closed" \
          "([forbidden_edges] android_to_sdk_projects)"
        continue
        ;;
    esac
    # An underivable or non-test wrapper configuration is main scope (fail closed, MF-4).
    is_test=0
    if is_test_cfg "$cfg"; then
      is_test=1
    fi
    if [[ "$src_proj" == :sdk:* && "$src_proj" == "$proj" ]]; then
      violation "$file:$lineno: SDK self-dependency $proj (S-68)"
      continue
    fi
    dep_target="$(project_target "$proj")"
    if [ -n "$dep_target" ] && [ "$dep_target" != "$src_target" ] &&
       ! edge_allowed "$src_target" "$dep_target"; then
      violation "$file:$lineno: Gradle edge $src_target -> $dep_target ($proj) is not in" \
        "[dependency_flow.edges]"
    fi
    case "$proj" in
      :sdk:testing|:sdk:testing-android)
        # [forbidden_edges.core_testing_exception] counter_check fails "any other
        # main-source-set declaration" of the testing projects, so every module is
        # checked except :baselineprofile (a test-only APK) and the testing project
        # itself (S-68 also forbids :sdk:testing-android -> :sdk:testing and
        # :sdk:testing -> :sdk:testing-android).
        if [ "$src_proj" = ":sdk:testing-android" ] && [ "$proj" = ":sdk:testing" ]; then
          violation "$file:$lineno: :sdk:testing-android may depend only on :sdk:kernel, :sdk:shared:common:api and :sdk:{module}:api, not $proj (S-68)"
        elif [ "$src_proj" = ":sdk:testing" ] && [ "$proj" = ":sdk:testing-android" ]; then
          violation "$file:$lineno: :sdk:testing may not depend on :sdk:testing-android (S-68)"
        else
          case "$src_proj" in
            :baselineprofile|:sdk:testing|:sdk:testing-android) ;;
            *)
              if [[ "$proj" == :sdk:testing && "$src_proj" == :sdk:*:api ]]; then
                violation "$file:$lineno: $src_proj may not depend on :sdk:testing even in tests (S-68)"
              elif [[ "$src_proj" == :sdk:* && "$is_test" == 1 ]] && is_api_cfg "$cfg"; then
                violation "$file:$lineno: $src_proj may not export SDK test fakes $proj via $cfg (S-68)"
              elif [[ "$proj" == :sdk:testing-android && "$is_test" == 1 &&
                      ( "$src_proj" == :sdk:kernel || "$src_proj" == :sdk:*:domain ||
                        "$src_proj" == :sdk:*:application || "$src_proj" == :sdk:shared:common:infrastructure ||
                        "$src_proj" == :sdk:shared:observability:infrastructure ) ]]; then
                violation "$file:$lineno: JVM SDK project $src_proj may not depend on :sdk:testing-android (S-68)"
              elif [ "$proj" = ":sdk:testing" ] && { [ "$src_target" = "kotlin-app" ] || [ "$src_target" = "wear-app" ]; }; then
                violation "$file:$lineno: $proj is a test-only sdk project reserved for SDK tests, use :sdk:testing-android in $src_proj tests"
              elif [[ "$cfg" == screenshotTestImplementation &&
                      ( "$src_proj" == :wear:app || "$src_proj" == :wear:feature:* ) ]]; then
                : # Wear app and feature screenshot tests use the Android SDK fakes directly (S-21).
              elif [ "$is_test" -ne 1 ] || [[ "$cfg" != test* && "$cfg" != androidTest* ]]; then
                if [ "$proj" = ":sdk:testing-android" ] && [ "$cfg" = "api" ] &&
                   { [ "$file" = "android/core/testing/build.gradle.kts" ] ||
                     [ "$file" = "android/core/testing/build.gradle" ] ||
                     [ "$file" = "android/wear/core/testing/build.gradle.kts" ] ||
                     [ "$file" = "android/wear/core/testing/build.gradle" ]; }; then
                  : # [forbidden_edges.core_testing_exception]
                else
                  violation "$file:$lineno: $proj is a test-only sdk project declared outside" \
                    "a test configuration ([forbidden_edges] android_to_sdk_projects)"
                fi
              fi
              ;;
          esac
        fi
        ;;
      :core:testing)
        # [forbidden_edges.core_testing_exception] counter_check is scoped to
        # android/{app,feature,core}, so :baselineprofile is not checked by it (V3-SF1).
        case "$src_proj" in
          :app|:app:*|:feature:*|:core:*)
            if [ "$is_test" -ne 1 ]; then
              violation "$file:$lineno: :core:testing is declared by a non-test" \
                "configuration ([forbidden_edges.core_testing_exception] counter_check)"
            fi
            ;;
        esac
        ;;
      :wear:core:testing)
        # [forbidden_edges.core_testing_exception] counter_check for Wear (S-21).
        case "$src_proj" in
          :wear|:wear:*)
            if [ "$is_test" -ne 1 ]; then
              violation "$file:$lineno: :wear:core:testing is declared by a non-test" \
                "configuration ([forbidden_edges.core_testing_exception] counter_check)"
            fi
            ;;
        esac
        ;;
      :sdk:*)
        if [ "$src_target" = "kotlin-app" ]; then
          # [forbidden_edges] android_to_sdk_projects binds android/{app,feature,core}
          # only, so :baselineprofile is not subject to the app public-:sdk:* rule (N-8).
          case "$src_proj" in
            :app|:app:*|:feature:*|:core:*)
              if ! grep -Fxq -- "$proj" "$TMP/public_sdk"; then
                violation "$file:$lineno: $proj is not a public sdk project" \
                  "([forbidden_edges] android_to_sdk_projects)"
              fi
              ;;
          esac
        elif [ "$src_target" = "wear-app" ]; then
          case "$proj" in
            :sdk:runtime|:sdk:kernel) ;;
            *)
              violation "$file:$lineno: wear may use only :sdk:runtime and :sdk:kernel," \
                "not $proj ([dependency_flow] diagram, S-21)"
              ;;
          esac
        elif [ "$src_target" = "kotlin-sdk" ]; then
          # S-68: strict zero-exception 4-layer Hexagonal DDD inside :sdk:*.
          if ! is_valid_sdk_proj "$proj"; then
            violation "$file:$lineno: :sdk:* dependency $proj lacks a valid DDD layer suffix (S-68)"
          fi
          if [ "$proj" = ":sdk:shared:ffi:infrastructure" ] && [ "$src_proj" != ":sdk:shared:core:infrastructure" ]; then
            violation "$file:$lineno: only :sdk:shared:core:infrastructure may depend on :sdk:shared:ffi:infrastructure ($src_proj; S-68)"
          fi
          if [ "$proj" = ":sdk:shared:keystore:infrastructure" ] && [ "$src_proj" != ":sdk:runtime" ]; then
            violation "$file:$lineno: only :sdk:runtime may depend on :sdk:shared:keystore:infrastructure ($src_proj)"
          fi
          if [[ "$src_proj" == :sdk:shared:* ]] && ! shared_sdk_edge_allowed "$src_proj" "$proj"; then
            if [[ "$src_proj" == *:domain ]]; then
              violation "$file:$lineno: $src_proj may depend only on :sdk:kernel, not $proj"
            else
              violation "$file:$lineno: shared SDK project $src_proj may not depend on $proj"
            fi
            continue
          fi
          # Feature adapters may use only these shared contracts and observability.
          if [[ "$src_proj" =~ ^:sdk:[^:]+:infrastructure$ && "$proj" == :sdk:shared:* ]]; then
            case "$proj" in
              :sdk:shared:core:domain|:sdk:shared:gate:domain|:sdk:shared:observability:domain|\
              :sdk:shared:observability:application|:sdk:shared:observability:infrastructure) ;;
              *) violation "$file:$lineno: $src_proj may not depend on $proj" ;;
            esac
          fi
          # Feature applications can reuse shared domain contracts, but only these
          # two shared application projects are part of their dependency surface.
          if [[ "$src_proj" =~ ^:sdk:[^:]+:application$ && "$proj" == :sdk:shared:*:application ]]; then
            case "$proj" in
              :sdk:shared:core:application|:sdk:shared:observability:application) ;;
              *) violation "$file:$lineno: $src_proj may not depend on $proj" ;;
            esac
          fi
          # A feature API has a narrower set of peers than the general layer matrix.
          if [[ "$src_proj" =~ ^:sdk:[^:]+:api$ ]]; then
            case "$proj" in
              "${src_proj%:api}:application"|:sdk:shared:common:api|:sdk:shared:core:application|:sdk:shared:observability:application) ;;
              :sdk:*:api|:sdk:*:application)
                violation "$file:$lineno: $src_proj may not depend on $proj"
                ;;
            esac
          fi
          # Only the two fake projects get special test edges above. All other
          # test dependencies must obey the same project and layer rules.
          if [ "$proj" = ":sdk:fixture" ]; then
            violation "$file:$lineno: $src_proj may never depend on :sdk:fixture (S-68)"
          elif [ "$src_proj" = ":sdk:kernel" ]; then
            violation "$file:$lineno: :sdk:kernel must have zero :sdk:* dependencies ($proj; S-68)"
          elif [ "$src_proj" = ":sdk:fixture" ]; then
            if [ "$proj" != ":sdk:runtime" ]; then
              violation "$file:$lineno: :sdk:fixture may depend only on :sdk:runtime, not $proj (S-68)"
            elif is_api_cfg "$cfg"; then
              violation "$file:$lineno: :sdk:fixture may not export :sdk:runtime via $cfg (S-68)"
            fi
          elif [ "$src_proj" = ":sdk:testing-android" ]; then
            if [ "$proj" != ":sdk:kernel" ] && [ "$proj" != ":sdk:shared:common:api" ] &&
               ! { [[ "$proj" =~ ^:sdk:([^:]+):api$ ]] && ! is_reserved_sdk_mod "${BASH_REMATCH[1]}"; }; then
              violation "$file:$lineno: :sdk:testing-android may depend only on :sdk:kernel, :sdk:shared:common:api and :sdk:{module}:api, not $proj (S-68)"
            fi
          elif [ "$src_proj" = ":sdk:testing" ]; then
            if [ "$proj" != ":sdk:kernel" ] && [ "$proj" != ":sdk:shared:core:domain" ] &&
               [ "$proj" != ":sdk:shared:gate:domain" ] &&
               ! { [[ "$proj" =~ ^:sdk:([^:]+):domain$ ]] && ! is_reserved_sdk_mod "${BASH_REMATCH[1]}"; }; then
              violation "$file:$lineno: :sdk:testing may depend only on :sdk:kernel, :sdk:shared:core:domain, :sdk:shared:gate:domain and :sdk:{module}:domain, not $proj (S-68)"
            fi
          elif [ "$src_proj" = ":sdk:runtime" ]; then
            if ! is_non_api_cfg "$cfg" && is_sdk_internal_proj "$proj"; then
              violation "$file:$lineno: :sdk:runtime may not expose internal project $proj via api(...) (or underivable configuration $cfg) (S-68)"
            fi
          else
            src_sdk_layer=""
            src_sdk_mod=""
            if [[ "$src_proj" =~ ^:sdk:shared:([^:]+):(domain|application|infrastructure|api)$ ]] &&
               ! is_reserved_sdk_mod "${BASH_REMATCH[1]}"; then
              src_sdk_mod="shared:${BASH_REMATCH[1]}"
              src_sdk_layer="${BASH_REMATCH[2]}"
            elif [[ "$src_proj" =~ ^:sdk:([^:]+):(domain|application|infrastructure|api)$ ]] &&
                 ! is_reserved_sdk_mod "${BASH_REMATCH[1]}"; then
              src_sdk_mod="${BASH_REMATCH[1]}"
              src_sdk_layer="${BASH_REMATCH[2]}"
            fi
            dep_sdk_layer=""
            dep_sdk_mod=""
            if [[ "$proj" =~ ^:sdk:shared:([^:]+):(domain|application|infrastructure|api)$ ]] &&
               ! is_reserved_sdk_mod "${BASH_REMATCH[1]}"; then
              dep_sdk_mod="shared:${BASH_REMATCH[1]}"
              dep_sdk_layer="${BASH_REMATCH[2]}"
            elif [[ "$proj" =~ ^:sdk:([^:]+):(domain|application|infrastructure|api)$ ]] &&
                 ! is_reserved_sdk_mod "${BASH_REMATCH[1]}"; then
              dep_sdk_mod="${BASH_REMATCH[1]}"
              dep_sdk_layer="${BASH_REMATCH[2]}"
            fi
            if [ -n "$src_sdk_layer" ]; then
              if ! is_non_api_cfg "$cfg"; then
                if [ "$src_sdk_layer" = "api" ]; then
                  if [ "$proj" != ":sdk:kernel" ] && [ "$proj" != ":sdk:shared:common:api" ]; then
                    violation "$file:$lineno: $src_proj may expose only :sdk:kernel or :sdk:shared:common:api via api(...) (or underivable configuration $cfg), not $proj (S-68)"
                  fi
                else
                  violation "$file:$lineno: internal SDK layer $src_proj may not expose $proj via api(...) (or underivable configuration $cfg); use implementation(...) (S-68)"
                fi
              fi
              if [ "$proj" = ":sdk:runtime" ]; then
                violation "$file:$lineno: $src_proj -> :sdk:runtime is forbidden (composition root cannot be imported by layers; S-68)"
              elif [ "$proj" = ":sdk:shared:core:infrastructure" ] && [ "$src_proj" != ":sdk:shared:core:infrastructure" ]; then
                violation "$file:$lineno: only :sdk:runtime may depend on :sdk:shared:core:infrastructure ($src_proj; S-68)"
              elif [ "$proj" = ":sdk:shared:observability:domain" ] && [ "$src_sdk_layer" = "domain" ]; then
                violation "$file:$lineno: domain layer may not log or depend on :sdk:shared:observability:domain ($src_proj; S-68)"
              fi
              # Cross-module prohibition: feature -> different feature AND shared -> feature inversion.
              if [ -n "$dep_sdk_mod" ]; then
                case "$src_sdk_mod" in
                  shared:*)
                    case "$dep_sdk_mod" in
                      shared:*) ;;
                      *)
                        violation "$file:$lineno: shared SDK project $src_proj may not depend on feature module $proj (S-68)"
                        ;;
                    esac
                    ;;
                  *)
                    case "$dep_sdk_mod" in
                      shared:*) ;;
                      *)
                        if [ "$src_sdk_mod" != "$dep_sdk_mod" ]; then
                          violation "$file:$lineno: cross-module SDK edge $src_proj -> $proj is forbidden (S-68)"
                        fi
                        ;;
                    esac
                    ;;
                esac
              fi
              if [ -n "$dep_sdk_layer" ]; then
                case "$src_sdk_layer:$dep_sdk_layer" in
                  domain:domain) ;;
                  application:domain|application:application) ;;
                  infrastructure:domain|infrastructure:application|infrastructure:infrastructure) ;;
                  api:application|api:api) ;;
                  *)
                    violation "$file:$lineno: forbidden SDK DDD layer edge $src_sdk_layer -> $dep_sdk_layer ($src_proj -> $proj; S-68)"
                    ;;
                esac
              fi
            fi
          fi
        fi
        ;;
      :graphics)
        case "$src_proj" in
          :app|:feature:*)
            : # [forbidden_edges] graphics_gradle_edges: only the app and features wire it
            ;;
          *)
            violation "$file:$lineno: $src_proj -> :graphics is forbidden (only :app and" \
              ":feature:* may wire it; [forbidden_edges] graphics_gradle_edges)"
            ;;
        esac
        ;;
    esac
  done < "$TMP/gradle_decls"
done < "$TMP/gradle_projects"

# ------------------------------------------------------------- C includes ----
# Every tracked C source and header; the loop is empty only when the repo has none. The header
# states the resolution order and the limits of this lexical scan.

# The folders a repo-root spelling may name: every registry root folder, the react-web root web/
# only through its three source trees (the web_internal_edge categories), and the config root,
# which no registry row owns. A bare top-level name is not one: <android/log.h> is the NDK's.
while IFS=$'\t' read -r root target; do
  case "$root" in
    web/) printf '%s\n' web/apps/ web/packages/ web/extensions/ ;;
    */) printf '%s\n' "$root" ;;
  esac
done < "$TMP/roots" > "$TMP/include_prefixes"
printf '%s/\n' .hachi .code-generation-config >> "$TMP/include_prefixes"

# A repo-root path is tracked or lies under an include prefix, so a header that a build
# generates there (an untracked file) still counts.
is_repo_root_include() {
  local rel="$1" prefix
  is_tracked "$rel" && return 0
  while IFS= read -r prefix; do
    case "$rel" in
      "$prefix"*) return 0 ;;
    esac
  done < "$TMP/include_prefixes"
  return 1
}

# A tracked file of the source target whose path ends in /$1: the spelling names that target's
# own header through one of its -I folders (c/src/graphics/x.h for "graphics/x.h").
own_target_header() {
  local spelled="$1" src="$2" match
  INCLUDE_SUFFIX="/$spelled" LC_ALL=C awk '
    BEGIN { suffix = ENVIRON["INCLUDE_SUFFIX"]; n = length(suffix) }
    length($0) > n && substr($0, length($0) - n + 1) == suffix
  ' "$TMP/files" > "$TMP/header_matches" || exit 2
  while IFS= read -r match; do
    # A tracked header deleted from disk is not on any -I path for clang either.
    if [ -f "./$match" ] && [ "$(target_for_path "$match")" = "$src" ]; then
      return 0
    fi
  done < "$TMP/header_matches"
  return 1
}

# One "line<TAB>delimiter<TAB>spelling" row per directive, read byte for byte in the C locale:
# NUL bytes are dropped first (clang ignores them, and awk and read would end the line there),
# and a UTF-8 byte order mark may open the first line. A block comment spanning lines hides
# the directives it contains: a line that opens inside /* ... */ is not a directive, and a
# string literal, a C++ raw string literal or a // comment never opens one.
c_includes() {
  LC_ALL=C tr -d '\000' < "./$1" | LC_ALL=C awk '
    function strip_comments(line,   i, n, c, q, rpos, j, delim, ch, ok, start, out) {
      i = 1
      n = length(line)
      q = ""
      start = 1
      while (i <= n) {
        c = substr(line, i, 1)
        if (in_block) {
          if (c == "*" && substr(line, i + 1, 1) == "/") { in_block = 0; i += 2; start = i }
          else i++
          continue
        }
        if (in_raw) {
          if (substr(line, i, length(raw_close)) == raw_close) {
            i += length(raw_close)
            in_raw = 0
            raw_close = ""
          } else i++
          continue
        }
        if (q != "") {
          if (c == "\\") { i += 2; continue }
          if (c == q) q = ""
          i++
          continue
        }
        # A C++ raw string ([u8|u|U|L]R"delim( ... )delim") never opens a comment or a
        # regular string: /*, // and " inside its body are literal text. The d-char delimiter
        # is at most 16 characters and may itself hold a double quote (C++11 [lex.string]),
        # as in R"a"b( ... )a"b"; it excludes space, parentheses, backslash and the control
        # characters (tab, new-line and the vertical tab and form feed).
        rpos = 0
        if (c == "R" && substr(line, i + 1, 1) == "\"") rpos = i
        else if (c == "u" && substr(line, i + 1, 3) == "8R\"") rpos = i + 2
        else if ((c == "u" || c == "U" || c == "L") && substr(line, i + 1, 2) == "R\"") rpos = i + 1
        if (rpos > 0 && (i == 1 || substr(line, i - 1, 1) !~ /[A-Za-z0-9_]/)) {
          j = rpos + 2
          delim = ""
          ok = 1
          while (j <= n) {
            ch = substr(line, j, 1)
            if (ch == "(") break
            if (ch == " " || ch == "\t" || ch == "\r" || ch == "\n" || ch == "\v" ||
                ch == "\f" || ch == ")" || ch == "\\") { ok = 0; break }
            delim = delim ch
            if (length(delim) > 16) { ok = 0; break }
            j++
          }
          if (ok && j <= n && substr(line, j, 1) == "(") {
            in_raw = 1
            raw_close = ")" delim "\""
            i = j + 1
            continue
          }
        }
        # Header names are tokens: a doubled slash inside <...> is part of the path.
        if (c == "<" && (out substr(line, start, i-start)) ~ /^[[:space:]]*#[[:space:]]*include[[:space:]]*$/) {
          q = ">"; i++; continue
        }
        if (c == "\047" && i > 1 && substr(line, i-1, 1) ~ /[[:xdigit:]]/ &&
            substr(line, i+1, 1) ~ /[[:xdigit:]]/) { i++; continue }
        if (c == "\"" || c == "\047") { q = c; i++; continue }
        if (c == "/" && substr(line, i + 1, 1) == "/") return out substr(line, start, i-start)
        if (c == "/" && substr(line, i + 1, 1) == "*") {
          out = out substr(line, start, i-start) " "
          in_block = 1; i += 2; continue
        }
        i++
      }
      return out (in_block ? "" : substr(line, start))
    }
    BEGIN { in_block = 0; in_raw = 0; raw_close = "" }
    {
      line = $0
      if (FNR == 1) sub(/^\357\273\277/, "", line)
      started_in_block = in_block
      started_in_raw = in_raw
      line = strip_comments(line)
      if (started_in_block || started_in_raw) next
      if (!match(line, /^[[:space:]]*#[[:space:]]*include[[:space:]]*[<"]/)) next
      opener = substr(line, RLENGTH, 1)
      closer = (opener == "<") ? ">" : "\""
      rest = substr(line, RLENGTH + 1)
      end = index(rest, closer)
      if (end > 1) print FNR "\t" opener "\t" substr(rest, 1, end - 1)
    }'
}

# S-75..S-80. Includes and literal CMake links use the same layer matrix.
# The legacy c-lib target uses its own layout and never enters this check.
native_edge() {
  local location="$1" src="$2" dep="$3" spelling="$4" from="$5" to="$6" family
  case "$location" in
    cpp-*) family="S-75/S-76/S-77 C++" ;;
    c-*) family="S-78/S-79/S-80 C" ;;
  esac
  case "$src:$dep" in
    domain:application|domain:infrastructure|domain:presentation|domain:api|\
    application:infrastructure|application:presentation|application:api|\
    infrastructure:presentation|infrastructure:api|\
    presentation:domain|presentation:infrastructure|api:domain|api:infrastructure)
      violation "$location: forbidden $family layer edge $src -> $dep via '$spelling'" ;;
    kernel:*) violation "$location: SDK kernel must not depend on module '$spelling'" ;;
    *)
      if [[ "$location" == c-* && -n "$from" && "$from" != shared/* && "$to" != shared/* && "$from" != "$to" ]]; then
        violation "$location: forbidden cross-module dependency $from -> $to via '$spelling' (S-78..S-80)"
      elif [[ ( "$location" == c-sdk/* || "$location" == cpp-sdk/* ) &&
              -n "$from" && "$from" != "$to" && "$src" == "$dep" ]]; then
        # Only the SDK's common API and core application are shared across peers.
        case "$src:$to" in
          api:shared/common|application:shared/core) ;;
          api:*|application:*)
            violation "$location: forbidden cross-module dependency $from -> $to via '$spelling' ($src, S-76/S-79)" ;;
        esac
      fi ;;
  esac
}

# Recognize literal framework headers and common imported CMake targets. The
# SDK splits transport and codecs. Runtime wire adapters belong to the gateway.
native_owner() {
  local location="$1" target="$2" module="$3" src="$4" dep="$5" lib owner
  case "$dep" in
    h2o.h|h2o/*|h2o|libh2o) lib=h2o ;;
    libpq-fe.h|postgresql/libpq-fe.h|pq|libpq|PostgreSQL::PostgreSQL) lib=pq ;;
    drogon/orm/*|pqxx/*|libpqxx::pqxx) lib=orm ;;
    drogon/*) lib=drogon ;;
    yyjson.h|yyjson|yyjson::yyjson) lib=yyjson ;;
    simdjson.h|simdjson/*|glaze/*|simdjson::simdjson|glaze::glaze) lib=cpp_json ;;
    curl/*|curl|libcurl|CURL::libcurl) lib=curl ;;
    boost/asio.hpp|boost/asio/*|Boost::asio) lib=asio ;;
    boost/beast.hpp|boost/beast/*|Boost::beast) lib=beast ;;
    uv.h|uv/*|uv|libuv|libuv::uv) lib=uv ;;
    sqlite3.h|sqlite3|SQLite::SQLite3|SQLiteCpp/*|SQLiteCpp) lib=sqlite ;;
    shared-api-presentation|shared_api_presentation|contracts/crates/shared/api/presentation/*|shared-api-presentation/*|shared_api_presentation/*)
      lib=server_contract ;;
    *) return 0 ;;
  esac
  case "$target:$lib" in
    c-backend:h2o|cpp-backend:drogon) owner=shared/web/presentation ;;
    c-backend:pq|cpp-backend:pq|cpp-backend:orm) owner=shared/db/infrastructure ;;
    c-backend:yyjson|cpp-backend:cpp_json)
      case "$module/$src" in
        shared/json/infrastructure|shared/json/presentation) return 0 ;;
        *) owner='shared/json/{infrastructure,presentation}' ;;
      esac ;;
    *-sdk:curl|cpp-sdk:asio|cpp-sdk:beast) owner=shared/transport/infrastructure ;;
    c-sdk:yyjson|cpp-sdk:cpp_json) owner=shared/contracts/infrastructure ;;
    c-runtime:uv|c-runtime:yyjson|cpp-runtime:asio|cpp-runtime:cpp_json) owner=shared/gateway/infrastructure ;;
    *-sdk:sqlite|*-runtime:sqlite) owner=shared/storage/infrastructure ;;
    c-*:h2o|c-*:pq|c-*:uv|c-*:curl|c-*:sqlite)
      # Other targets may wrap additional drivers in infrastructure. The
      # backend HTTP framework itself is never a client dependency.
      if [[ "$lib" == h2o || "$src" == kernel || "$src" == domain || "$src" == application || "$src" == presentation || "$src" == api ]]; then
        violation "$location: '$dep' has no permitted owner in $target $src"
      fi
      return 0 ;;
    *-runtime:server_contract)
      violation "$location: backend-only presentation contract '$dep' is forbidden in $target"
      return 0 ;;
    *) return 0 ;;
  esac
  if [ "$module/$src" != "$owner" ]; then
    violation "$location: '$dep' is confined to modules/$owner in $target"
  fi
}

# The backend and runtime expose headers below each layer's include root.
# Accept both <project/shared/books/domain/...> and the shorter <books/domain/...>
# only when the corresponding tracked header exists in this target.
native_layer_header() {
  local target="$1" header="$2" candidate owner layer
  local qualified='^([^/]+/)?(shared/[^/]+|[^/]+)/(domain|application|infrastructure|presentation|api)/.+$'
  [[ "$header" =~ $qualified ]] || return 1
  owner="${BASH_REMATCH[2]}"
  layer="${BASH_REMATCH[3]}"
  if [ -n "${BASH_REMATCH[1]}" ]; then
    candidate="$target/modules/$owner/$layer/include/$header"
    if [ -f "$candidate" ] && is_tracked "$candidate"; then
      printf '%s' "$candidate"
      return 0
    fi
  else
    for candidate in "$target/modules/$owner/$layer/include/"*/"$header" \
                     "$target/modules/shared/$owner/$layer/include/"*/shared/"$header"; do
      if [ -f "$candidate" ] && is_tracked "$candidate"; then
        printf '%s' "$candidate"
        return 0
      fi
    done
  fi
  return 1
}

# Only the layer slot of modules/{name}/ or modules/shared/{capability}/ counts.
# A nested folder named kernel is not the public include/{project}/kernel/ tree.
native_include() {
  local path="$1" line="$2" header="$3" resolved="$4" target="${1%%/*}" dep src="" module="" local_header=0
  local layout='^[^/]+/modules/(shared/[^/]+|[^/]+)/(domain|application|infrastructure|presentation|api)/'
  local installed='^[^/]+/include/([^/]+)/(domain|application|infrastructure|presentation|api)/'
  local umbrella='^[^/]+/include/[^/]+/[^/]+$'
  if [[ "$path" =~ $layout || "$path" =~ $installed ]]; then
    module="${BASH_REMATCH[1]}"
    src="${BASH_REMATCH[2]}"
  else
    case "$path" in
      *-sdk/kernel/*|*-sdk/include/*/kernel/*) src=kernel ;;
      *-sdk/include/*) src=api ;;
      c-runtime/include/*/runtime.h|cpp-runtime/include/*/runtime.hpp) src=presentation ;;
    esac
  fi
  # Detect server contracts even at the runtime composition root. Preserve
  # the canonical path for relative includes that traverse several folders.
  case "$target:${resolved#"$ROOT_ABS"/}" in
    *-runtime:contracts/crates/shared/api/presentation/*)
      native_owner "$path:$line" "$target" "$module" "$src" "${resolved#"$ROOT_ABS"/}"
      return 0 ;;
  esac
  # Respect a real quote-local header before interpreting -I spellings.
  if [[ "$resolved" == "$ROOT_ABS/$target/"* ]] && is_tracked "${resolved#"$ROOT_ABS"/}" && [ -f "$resolved" ]; then
    dep="${resolved#"$ROOT_ABS"/}"
    local_header=1
  elif [[ "$header" == */* ]] && is_tracked "$target/modules/$header" && [ -f "$target/modules/$header" ]; then
    dep="$target/modules/$header"
    local_header=1
  elif [[ "$header" == */* ]] && is_tracked "$target/modules/shared/$header" && [ -f "$target/modules/shared/$header" ]; then
    dep="$target/modules/shared/$header"
    local_header=1
  elif [ -f "$target/include/$header" ] && is_tracked "$target/include/$header"; then
    dep="$target/include/$header"
    local_header=1
  elif [[ "$target" != *-sdk && "$header" == */*/* ]] && dep="$(native_layer_header "$target" "$header")"; then
    local_header=1
  else
    case "$header" in
      "$target"/modules/*) dep="$header" ;;
      modules/*) dep="$target/$header" ;;
      shared/*|"$module"/*) dep="$target/modules/$header" ;;
      "${module#shared/}"/*) dep="$target/modules/shared/$header" ;;
      domain/*|application/*|infrastructure/*|presentation/*|api/*) dep="$target/modules/${module:-_}/$header" ;;
      kernel/*) dep="" ;;
      *)
        if [[ -n "$module" && "${header#*/}" == "$module/"* ]]; then
          dep="$target/modules/${header#*/}"
        else
          dep="${resolved#"$ROOT_ABS"/}"
        fi ;;
    esac
  fi
  if [[ "$dep" == "$target/modules/"* && "$dep" =~ $layout ]]; then
    native_edge "$path:$line" "$src" "${BASH_REMATCH[2]}" "$header" "$module" "${BASH_REMATCH[1]}"
  elif [[ "$dep" == "$target/modules/"* ]]; then
    # Private headers at a module root still cross the module boundary.
    dep="${dep#"$target/modules/"}"
    [[ "$dep" == shared/* ]] || dep="${dep%%/*}"
    native_edge "$path:$line" "$src" "" "$header" "$module" "$dep"
  elif [[ "$local_header" == 1 && "$dep" =~ $installed ]]; then
    # Installed module headers retain their layer, but no shared/ prefix.
    native_edge "$path:$line" "$src" "${BASH_REMATCH[2]}" "$header" "$module" "${BASH_REMATCH[1]}"
  elif [[ "$local_header" == 1 && "$dep" =~ $umbrella ]]; then
    # Importing an installed umbrella reaches the same surface as its re-exports.
    case "$dep" in
      c-sdk/include/*/sdk.h|c-sdk/include/*/sdk_factory.h|cpp-sdk/include/*/sdk.hpp)
        native_edge "$path:$line" "$src" api "$header" "$module" "$module" ;;
      c-runtime/include/*/runtime.h|cpp-runtime/include/*/runtime.hpp)
        native_edge "$path:$line" "$src" presentation "$header" "$module" "$module" ;;
    esac
  fi
  # A quoted header physically local to the module can share a system header name.
  [ "$local_header" -eq 0 ] || return 0
  if [[ "$src" == domain || "$src" == application || ( "$target" == c-runtime && "$src" == presentation ) ]]; then
    case "$target:$header" in
      c-runtime:uv.h|c-runtime:uv/*|c-runtime:sys/*|c-runtime:unistd.h|c-runtime:windows.h|\
      c-runtime:winsock2.h|c-runtime:pthread.h|c-runtime:fcntl.h|c-runtime:stdio.h|c-runtime:threads.h|c-runtime:time.h|\
      cpp-runtime:boost/*|cpp-runtime:sys/*|cpp-runtime:unistd.h|cpp-runtime:windows.h|\
      cpp-runtime:winsock2.h|cpp-runtime:pthread.h|cpp-runtime:filesystem|cpp-runtime:thread|cpp-runtime:mutex)
        violation "$path:$line: host OS/runtime header '$header' forbidden in portable $target $src layer"
        return 0 ;;
      c-sdk:stdio.h|c-sdk:unistd.h|c-sdk:fcntl.h|c-sdk:sys/socket.h|c-sdk:winsock2.h|c-sdk:pthread.h|\
      cpp-sdk:fstream|cpp-sdk:filesystem|cpp-sdk:sys/socket.h|cpp-sdk:winsock2.h|cpp-sdk:boost/*|\
      cpp-sdk:curl/*|cpp-sdk:simdjson.h|cpp-sdk:glaze/*|cpp-sdk:sqlite3.h)
        violation "$path:$line: external or I/O header '$header' forbidden in $target $src layer"
        return 0 ;;
      cpp-*:trantor/*|cpp-*:drogon/*|c-*:h2o.h|c-*:h2o/*|c-*:libpq-fe.h|c-*:curl/*|c-*:sqlite3.h|c-*:yyjson.h)
        violation "$path:$line: framework/adapter header '$header' forbidden in $target $src layer"
        return 0 ;;
    esac
  fi
  native_owner "$path:$line" "$target" "$module" "$src" "$header"
}

# Quoted includes the C resolver reads beside the including file, as "file:line" keys. The
# iOS text scan below skips exactly these: clang reads the package-local header, and the
# include scan above has already decided the edge, so the line is no cross-workspace
# reference.
: > "$TMP/c_local_includes"

matching_files '\.(c|h|cc|hpp|cxx|cpp)$|^cpp-(backend|sdk|runtime)/.*\.hh$'
while IFS= read -r file; do
  # A tracked file deleted from the working tree has no directives to read.
  [ -f "$file" ] || continue
  src_target="$(target_for_path "$file")"
  file_dir="$(dirname "$file")"
  c_includes "$file" > "$TMP/c_includes"
  while IFS=$'\t' read -r lineno delim inc; do
    [ -n "$inc" ] || continue
    # A leading ./ (and any slash after it) names the path the bare spelling names: clang
    # searches <./x.h> and "./x.h" as it searches <x.h> and "x.h".
    spelled="$inc"
    while [ "${spelled#./}" != "$spelled" ]; do
      spelled="${spelled#./}"
      spelled="${spelled#"${spelled%%[!/]*}"}"
    done
    resolved=""
    case "$spelled" in
      /*)
        resolved="$(normalize_path "$spelled")"
        ;;
      ..|../*)
        resolved="$(normalize_path "$ROOT_ABS/$file_dir/$spelled")"
        if [[ "$delim" == '"' && "$resolved" == "$ROOT_ABS"/ios/swift-sdk/* && "$file" == ios/swift-sdk/* ]] &&
           is_tracked "${resolved#"$ROOT_ABS"/}" && [ -f "$resolved" ]; then
          printf '%s:%s\n' "$file" "$lineno" >> "$TMP/c_local_includes"
        fi
        ;;
      *)
        local_resolved="$(normalize_path "$ROOT_ABS/$file_dir/$spelled")"
        local_rel=""
        case "$local_resolved" in
          "$ROOT_ABS"/*) local_rel="${local_resolved#"$ROOT_ABS"/}" ;;
        esac
        root_resolved="$(normalize_path "$ROOT_ABS/$spelled")"
        root_rel=""
        case "$root_resolved" in
          "$ROOT_ABS"/*) root_rel="${root_resolved#"$ROOT_ABS"/}" ;;
        esac
        if [ "$delim" = '"' ] && [ -n "$local_rel" ] && is_tracked "$local_rel" && [ -f "./$local_rel" ]; then
          # The compiler reads a quoted spelling beside the including file first. Only a
          # tracked file that still exists on disk counts, so an untracked shadow or an
          # unstaged deletion cannot hide a repo-root include.
          resolved="$local_resolved"
          printf '%s:%s\n' "$file" "$lineno" >> "$TMP/c_local_includes"
        elif [ -n "$root_rel" ] && is_repo_root_include "$root_rel"; then
          dep_target="$(target_for_path "$root_rel")"
          if [ -n "$src_target" ] && [ "$dep_target" != "$src_target" ] &&
             own_target_header "$root_rel" "$src_target"; then
            continue
          fi
          resolved="$root_resolved"
        elif [ -z "$root_rel" ] || [ "$delim" = '"' ]; then
          # A spelling whose .. climbs out of the repository root is read from the including
          # file's folder, and so is a quoted header found nowhere else.
          resolved="$local_resolved"
        fi
        # Any other angle spelling is a system or vendored header.
        ;;
    esac
    case "$src_target" in
      cpp-backend|cpp-sdk|cpp-runtime|c-backend|c-sdk|c-runtime)
        native_include "$file" "$lineno" "$spelled" "$resolved" ;;
    esac
    case "$resolved" in
      "$ROOT_ABS"/*) rel="${resolved#"$ROOT_ABS"/}" ;;
      *)
        if [ "$CONTRACT_MODE" = "artifact" ] && [ -n "$resolved" ]; then
          case "$inc" in
            ../*|*/../*|/*)
              violation "$file:$lineno: include '$inc' resolves outside the repository root (forbidden in mode = \"artifact\", S-69)"
              ;;
          esac
        fi
        continue
        ;;
    esac
    dep_target="$(target_for_path "$rel")"
    [ "$src_target" = "$dep_target" ] && continue
    if [ -z "$dep_target" ]; then
      violation "$file:$lineno: include '$inc' resolves under no registry root"
    elif { [ "$src_target" = "swift-sdk" ] || [ "$src_target" = "c-lib" ]; } && [ "$dep_target" = "rust-sdk" ]; then
      violation "$file:$lineno: include '$inc' reaches a rust-sdk source path (the $src_target" \
        "edge is artefact-only: [dependency_flow.edges])"
    elif { [ "$src_target" = "swift-sdk" ] || [ "$src_target" = "kotlin-sdk" ]; } && [ "$dep_target" = "_cross_target" ]; then
      violation "$file:$lineno: include '$inc' reaches a _cross_target path (the $src_target -> _cross_target" \
        "edge is artefact-only: [dependency_flow.edges], S-69)"
    elif ! edge_allowed "$src_target" "$dep_target"; then
      violation "$file:$lineno: include edge $src_target -> $dep_target is not in" \
        "[dependency_flow.edges]"
    fi
  done < "$TMP/c_includes"
done < "$TMP/matches"

# ------------------------------------------------------------------- web ------
# [forbidden_edges] web_source_edges and web_to_web. The scan runs only when web/ exists.
# It checks the four source-edge forms the rule names: package.json
# dependencies, tsconfig*.json compilerOptions.paths (and baseUrl), Vite resolve.alias, and
# relative import specifiers. Every path is resolved lexically from the file that names it
# and must stay under web/; an app may reach packages, a package may not reach an app or an
# extension, an extension may not reach an app or another extension, and no consumer may
# deep-import a package's src/ tree (only the package exports entry). A file:/link:
# dependency is forbidden anywhere in web/ (use workspace:*) (MF-1, MF-2, SF-1).
#
# It does NOT catch: bare package specifiers resolved through node_modules (including a
# package that points at a directory outside web/ through a symlink), aliased specifiers
# (an alias definition is checked, not each use resolved through it), package.json exports/imports deep
# entries, pnpm-workspace.yaml package globs, tsconfig extends/references/include or
# unrelated compiler paths, Vite aliases built from variables or plugin configuration,
# non-literal import specifiers (template strings), CSS @import/url(), HTML script/src
# attributes, generated files copied in at build time, or symlinked source trees. It is a
# lexical conservative check, not a module resolver (N-4).
web_internal_edge() {
  local file="$1" lineno="$2" target_rel="$3" what="$4"
  local src_cat="" src_pkg="" tgt_cat="" tgt_pkg="" rest=""
  case "$file" in
    web/tooling/*)
      src_cat="tooling"
      rest="${file#web/tooling/}"
      src_pkg="${rest%%/*}"
      ;;
    web/apps/*)
      src_cat="apps"
      rest="${file#web/apps/}"
      src_pkg="${rest%%/*}"
      ;;
    web/packages/*)
      src_cat="packages"
      rest="${file#web/packages/}"
      src_pkg="${rest%%/*}"
      ;;
    web/extensions/*)
      src_cat="extensions"
      rest="${file#web/extensions/}"
      src_pkg="${rest%%/*}"
      ;;
  esac
  case "$target_rel" in
    web/tooling/*)
      tgt_cat="tooling"
      rest="${target_rel#web/tooling/}"
      tgt_pkg="${rest%%/*}"
      ;;
    web/apps/*)
      tgt_cat="apps"
      rest="${target_rel#web/apps/}"
      tgt_pkg="${rest%%/*}"
      ;;
    web/packages/*)
      tgt_cat="packages"
      rest="${target_rel#web/packages/}"
      tgt_pkg="${rest%%/*}"
      ;;
    web/extensions/*)
      tgt_cat="extensions"
      rest="${target_rel#web/extensions/}"
      tgt_pkg="${rest%%/*}"
      ;;
  esac
  if [ "$tgt_cat" = tooling ] && [ "$src_cat" != tooling ] && [ "${5:-}" != devDependencies ]; then
    violation "$file:$lineno: tooling/$tgt_pkg is a development dependency only ([package_graph])"
  fi
  [ -n "$src_cat" ] || return 0
  if [ -n "$tgt_cat" ]; then
    if [ "$src_cat/$src_pkg" != "$tgt_cat/$tgt_pkg" ]; then
      printf '%s/%s\t%s/%s\t%s:%s\n' "$src_cat" "$src_pkg" "$tgt_cat" "$tgt_pkg" "$file" "$lineno" >> "$TMP/web_graph"
    elif [ "$what" = "manifest dependency" ]; then
      violation "$file:$lineno: forbidden package edge $src_pkg -> $tgt_pkg (self-dependency)"
      return 0
    fi
  fi
  if [ "$tgt_cat" = packages ] && [ -n "$tgt_pkg" ] && [ "$src_cat" != extensions ]; then
    case "$src_cat/$src_pkg:$tgt_pkg" in
      apps/*:ui|apps/*:api-client|apps/*:i18n|apps/*:generated-types|apps/web:audio|apps/web:wasm-redactor) ;;
      apps/staff-console:charts)
        violation "$file:$lineno: staff-console cannot depend on charts ([package_graph])" ;;
      apps/desktop:charts|apps/desktop:wasm-graphics)
        violation "$file:$lineno: desktop cannot depend on $tgt_pkg ([package_graph])" ;;
      apps/*:charts|apps/*:wasm-graphics) ;;
      packages/ui:i18n|packages/api-client:generated-types|packages/i18n:generated-types|packages/audio:generated-types|packages/charts:ui) ;;
      *)
        if [ "$src_cat" != packages ] || [ "$src_pkg" != "$tgt_pkg" ] || [ "$what" = "manifest dependency" ]; then
          violation "$file:$lineno: forbidden package edge $src_pkg -> $tgt_pkg ([package_graph])"
        fi ;;
    esac
  fi
  # A consumer reaches a package through its exports entry, never its src/ tree (MF-1). A
  # package may import its own src/ files relatively.
  if [ "$tgt_cat" = "packages" ] && [ -n "$tgt_pkg" ]; then
    case "${target_rel#web/packages/"$tgt_pkg"/}" in
      src|src/*)
        if [ "$src_cat" != "packages" ] || [ "$src_pkg" != "$tgt_pkg" ]; then
          violation "$file:$lineno: $what reaches web/packages/$tgt_pkg/src/, a package" \
            "source tree (only the package entry may be imported; [forbidden_edges] web_to_web)"
          return 0
        fi
        ;;
    esac
  fi
  case "$src_cat" in
    apps)
      case "$tgt_cat" in
        extensions)
          violation "$file:$lineno: $what reaches web/extensions/" \
            "([forbidden_edges] web_to_web)"
          ;;
        apps)
          if [ -n "$tgt_pkg" ] && [ "$tgt_pkg" != "$src_pkg" ]; then
            violation "$file:$lineno: $what crosses from web/apps/$src_pkg to" \
              "web/apps/$tgt_pkg ([forbidden_edges] web_to_web)"
          fi
          ;;
      esac
      ;;
    packages)
      case "$tgt_cat" in
        apps)
          violation "$file:$lineno: $what reaches web/apps/ from a package" \
            "([forbidden_edges] web_to_web)"
          ;;
        extensions)
          violation "$file:$lineno: $what reaches web/extensions/ from a package" \
            "([forbidden_edges] web_to_web)"
          ;;
      esac
      ;;
    extensions)
      case "$tgt_cat" in
        apps)
          violation "$file:$lineno: $what reaches web/apps/ from an extension" \
            "([forbidden_edges] web_to_web)"
          ;;
        extensions)
          if [ -n "$tgt_pkg" ] && [ "$tgt_pkg" != "$src_pkg" ]; then
            violation "$file:$lineno: $what crosses from web/extensions/$src_pkg to" \
              "web/extensions/$tgt_pkg ([forbidden_edges] web_to_web)"
          fi
          ;;
      esac
      ;;
  esac
}

web_check_relative() {
  local file="$1" lineno="$2" value="$3" base_abs="$4" what="$5"
  local resolved rel root_name
  value="${value%%[?#]*}"
  case "$value" in
    /*|.|..|./*|../*) ;;
    *) return 0 ;;
  esac
  case "$value" in
    /*) resolved="$(normalize_path "$value")" ;;
    *) resolved="$(normalize_path "$base_abs/$value")" ;;
  esac
  case "$resolved" in
    "$ROOT_ABS"/web|"$ROOT_ABS"/web/*) ;;
    *)
      violation "$file:$lineno: $what '$value' resolves outside web/" \
        "([forbidden_edges] web_source_edges)"
      return 0
      ;;
  esac
  rel="${resolved#"$ROOT_ABS"/}"
  # Apply the repo-root folder test to where the specifier resolved, not to its raw
  # spelling: web/packages/ui/src/../backend is a file inside the package, while
  # ../../../backend/src from an app resolves to web/backend/src (SF-8).
  root_name=""
  case "$rel" in
    web/backend|web/backend/*) root_name="backend" ;;
    web/sdk|web/sdk/*) root_name="sdk" ;;
    web/contracts|web/contracts/*) root_name="contracts" ;;
    web/android|web/android/*) root_name="android" ;;
    web/c|web/c/*) root_name="c" ;;
    web/workers|web/workers/*) root_name="workers" ;;
    web/graphics|web/graphics/*) root_name="graphics" ;;
    web/desktop|web/desktop/*) root_name="desktop" ;;
    web/ios|web/ios/*) root_name="ios" ;;
    web/macos|web/macos/*) root_name="macos" ;;
    web/scripts|web/scripts/*) root_name="scripts" ;;
    web/.hachi|web/.hachi/*) root_name=".hachi" ;;
    web/.code-generation-config|web/.code-generation-config/*)
      root_name=".code-generation-config"
      ;;
  esac
  if [ -n "$root_name" ]; then
    violation "$file:$lineno: $what '$value' resolves to the repo-root folder" \
      "'$root_name', which no web source may reach ([forbidden_edges] web_source_edges)"
    return 0
  fi
  web_internal_edge "$file" "$lineno" "$rel" "$what"
}

# The manifest directory of a named web package, or empty when no manifest names it.
web_pkg_dir() {
  # Prefix both identifiers so awk never compares numeric names such as 1 and 001 as numbers.
  WEB_PKG_NAME="$1" LC_ALL=C awk -F '\t' '(":" $1) == (":" ENVIRON["WEB_PKG_NAME"]) { print $2; exit }' "$TMP/web_pkg_dirs"
}

# Both web lexers produce tab-separated rows. Decode each complete literal once,
# quoting delimiters and backslashes for the shell reader. Run awk in byte mode
# so a Unicode escape and the equivalent UTF-8 source text compare identically.
web_literal_awk='
  function hex_number(digits,   k, digit, value) {
    if (!length(digits)) return -1
    for (k = 1; k <= length(digits); k++) {
      digit = index("0123456789abcdef", tolower(substr(digits, k, 1))) - 1
      if (digit < 0) return -1
      value = value * 16 + digit
    }
    return value
  }
  function utf8(cp) {
    # A shell path cannot contain NUL. Keep a printable marker in its segment.
    if (!cp) return "\\\\0"
    if (cp < 128) return sprintf("%c", cp)
    if (cp < 2048) return sprintf("%c%c", 192+int(cp/64), 128+cp%64)
    if (cp < 65536) return sprintf("%c%c%c", 224+int(cp/4096), 128+int(cp/64)%64, 128+cp%64)
    return sprintf("%c%c%c%c", 240+int(cp/262144), 128+int(cp/4096)%64, 128+int(cp/64)%64, 128+cp%64)
  }
  function web_literal(raw,   pos, c, end_at, width, cp, low, out) {
    if (raw !~ /[\\\n\r\t]/) return raw
    for (pos = 1; pos <= length(raw); pos++) {
      c = substr(raw, pos, 1)
      if (c == "\\") {
        c = substr(raw, ++pos, 1)
        if (c == "x" || c == "u") {
          width = (c == "x" ? 2 : 4)
          if (c == "u" && substr(raw, pos+1, 1) == "{") {
            pos++
            width = index(substr(raw, pos+1), "}") - 1
            if (width < 1) return raw
            end_at = pos + width + 1
          } else end_at = pos + width
          cp = hex_number(substr(raw, pos+1, width))
          if (end_at > length(raw) || cp < 0 || cp > 1114111) return raw
          pos = end_at
          if (cp >= 55296 && cp <= 56319 && substr(raw, pos+1, 2) == "\\u") {
            low = hex_number(substr(raw, pos+3, 4))
            if (low >= 56320 && low <= 57343) {
              cp = 65536 + (cp - 55296) * 1024 + low - 56320
              pos += 6
            }
          }
          c = utf8(cp)
        } else if (c == "n") c = "\n"
        else if (c == "r") c = "\r"
        else if (c == "t") c = "\t"
        else if (c == "f") c = "\f"
        else if (c == "b") c = "\b"
        else if (c == "v") c = sprintf("%c", 11)
        else if (c == "0") c = utf8(0)
      }
      if (c == "\\") out = out "\\\\"
      else if (c == "\n") out = out "\\n"
      else if (c == "\r") out = out "\\r"
      else if (c == "\t") out = out "\\t"
      else out = out c
    }
    return out
  }
'

# Scan significant JSON/JSONC tokens. A key, its colon and its value may each
# occur on different lines. Keep the container names to distinguish option paths
# from sibling arrays and package metadata from dependencies of the same name.
web_json_values() {
  LC_ALL=C awk -v mode="$1" "$web_literal_awk"'
    {
      for (i = 1; i <= length($0); i++) {
        c = substr($0, i, 1)
        two = substr($0, i, 2)
        if (comment) {
          if (two == "*/") { comment = 0; i++ }
          continue
        }
        if (two == "//") break
        if (two == "/*") { comment = 1; i++; continue }
        if (c ~ /[[:space:]]/) continue
        if (c == "\"") {
          start = ++i
          while (i <= length($0)) {
            ch = substr($0, i, 1)
            if (ch == "\\") i++
            else if (ch == "\"") break
            i++
          }
          value = web_literal(substr($0, start, i - start))
          if (previous == ":") {
            if (mode == "name" && depth == 1 && key == "name") print value
            if (mode == "baseUrl" && depth == 2 && container[2] == "compilerOptions" && key == mode)
              print FNR "\t" value
            if (mode == "deps" &&
                ((depth == 2 && container[depth] ~ /^(dependencies|devDependencies|peerDependencies|optionalDependencies)$/) ||
                 (value ~ /^(workspace|file|link):/ && key !~ /^(name|version|description|license|homepage|repository|author)$/)))
              print FNR "\t" key "\t" value "\t" container[depth]
          } else if (mode == "paths" && depth == 4 && container[2] == "compilerOptions" &&
                     container[3] == "paths" && opening[depth] == "[") {
            print FNR "\t" value
          }
          key = value
          previous = "string"
          continue
        }
        # Count keys at the colon, including a name with a non-string value.
        if (mode == "name" && depth == 1 && c == ":" && key == "name" && ++names > 1) exit 3
        if (c == "{" || c == "[") {
          container[++depth] = (previous == ":" ? key : "")
          opening[depth] = c
        } else if (c == "}" || c == "]") depth--
        previous = c
      }
    }
  ' "$2"
}

if [ -d web ]; then
  : > "$TMP/web_graph"
  : > "$TMP/web_pkg_dirs"
  matching_files '^web/(.*/)?package\.json$'
  while IFS= read -r file; do
    [ -n "$file" ] || continue
    name="$(web_json_values name "$file")" || {
      [ "$?" -eq 3 ] || exit 2
      violation "$file: duplicate top-level name property ([forbidden_edges] web_source_edges)"
      continue
    }
    [ -n "$name" ] || continue
    printf '%s\t%s\n' "$name" "$(dirname "$file")" >> "$TMP/web_pkg_dirs"
  done < "$TMP/matches"
  LC_ALL=C awk -F '\t' '++seen[":" $1] == 2 { print $1 }' "$TMP/web_pkg_dirs" > "$TMP/web_duplicates"
  while IFS= read -r name; do
    violation "duplicate web package name '$name' ([forbidden_edges] web_source_edges)"
  done < "$TMP/web_duplicates"

  while IFS= read -r file; do
    [ -n "$file" ] || continue
    file_dir="$(dirname "$file")"
    web_json_values deps "$file" > "$TMP/web_rows"
    while IFS=$'\t' read -r lineno name spec section; do
      [ -n "$lineno" ] || continue
      printf -v spec '%b' "$spec"
      case "$spec" in
        workspace:*)
          if [ "$spec" != 'workspace:*' ]; then
            violation "$file:$lineno: manifest dependency '$name' must use workspace:*"
          fi
          # A pnpm alias names the destination before the range, e.g. @scope/pkg@*.
          workspace_spec="${spec#workspace:}"
          if [[ "$workspace_spec" == ./* || "$workspace_spec" == ../* ]]; then
            dep_dir="$(normalize_path "$ROOT_ABS/$file_dir/$workspace_spec")"
            dep_dir="${dep_dir#"$ROOT_ABS"/}"
            if ! cut -f2- "$TMP/web_pkg_dirs" | grep -Fx -- "$dep_dir" >/dev/null; then
              dep_dir=""
            fi
          else
            if [[ "$workspace_spec" =~ ^((@[^/]+/)?[^@/]+)@ ]]; then
              name="${BASH_REMATCH[1]}"
            fi
            dep_dir="$(web_pkg_dir "$name")"
          fi
          if [ -z "$dep_dir" ]; then
            violation "$file:$lineno: workspace dependency '$name' is not a package" \
              "of the web workspace ([forbidden_edges] web_source_edges)"
          else
            web_internal_edge "$file" "$lineno" "$dep_dir" "manifest dependency" "$section"
          fi
          ;;
        file:*|link:*)
          # A file:/link: specifier is forbidden anywhere in web/, even when it stays
          # inside the workspace; an internal edge uses workspace:* (MF-2).
          violation "$file:$lineno: manifest dependency '$name' uses '$spec'; file:/link:" \
            "dependencies are forbidden in web/ (use workspace:*) ([forbidden_edges] web_source_edges)"
          p="${spec#*:}"
          case "$p" in
            //*) p="/${p#//}" ;;
            /*) ;;
            ./*|../*) ;;
            *) p="./$p" ;;
          esac
          web_check_relative "$file" "$lineno" "$p" "$ROOT_ABS/$file_dir" \
            "manifest dependency"
          ;;
        *)
          if [ -n "$(web_pkg_dir "$name")" ]; then
            violation "$file:$lineno: manifest dependency '$name' must use workspace:*"
          elif [[ "${spec%%+*}" =~ ^[0-9.]+-([a-zA-Z0-9-]+\.)*0[0-9]+(\.|$) ]] ||
               ! [[ "$spec" =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[a-zA-Z0-9-]+(\.[a-zA-Z0-9-]+)*)?(\+[a-zA-Z0-9-]+(\.[a-zA-Z0-9-]+)*)?$ ]]; then
            violation "$file:$lineno: manifest dependency '$name' needs an exact version pin, found '$spec'"
          fi
          ;;
      esac
    done < "$TMP/web_rows"
  done < "$TMP/matches"

  # tsconfig[.base].json paths, resolved from compilerOptions.baseUrl when present.
  matching_files '^web/.*tsconfig[^/]*\.json$'
  while IFS= read -r file; do
    [ -n "$file" ] || continue
    file_dir="$(dirname "$file")"
    base_abs="$ROOT_ABS/$file_dir"
    web_json_values baseUrl "$file" > "$TMP/web_rows"
    while IFS=$'\t' read -r bu_line bu; do
      [ -n "$bu_line" ] || continue
      [ -n "$bu" ] || continue
      printf -v bu '%b' "$bu"
      bu_check="$bu"
      case "$bu_check" in
        /*|.|..|./*|../*) ;;
        *) bu_check="./$bu_check" ;;
      esac
      web_check_relative "$file" "$bu_line" "$bu_check" "$ROOT_ABS/$file_dir" \
        "tsconfig baseUrl"
      case "$bu" in
        /*) base_abs="$(normalize_path "$bu")" ;;
        *) base_abs="$(normalize_path "$ROOT_ABS/$file_dir/$bu")" ;;
      esac
    done < "$TMP/web_rows"
    web_json_values paths "$file" > "$TMP/web_rows"
    while IFS=$'\t' read -r lineno value; do
      [ -n "$lineno" ] || continue
      [ -n "$value" ] || continue
      printf -v value '%b' "$value"
      val_check="$value"
      case "$val_check" in
        /*|.|..|./*|../*) ;;
        *) val_check="./$val_check" ;;
      esac
      web_check_relative "$file" "$lineno" "$val_check" "$base_abs" "tsconfig path"
    done < "$TMP/web_rows"
  done < "$TMP/matches"

fi

if [ -d web ] || [ -d ts-sdk ] || [ -d wasm/worker ]; then
  # Imports and Vite aliases share one JS/TS lexer. Comments and whitespace do
  # not produce tokens, so property keys can be separated from their colons.
  web_js_paths() {
    LC_ALL=C awk -v mode="$1" "$web_literal_awk"'
      function pending_decl() {
        return asi_decl[depth] || var_decl[depth] ~ /^(binding|type)$/
      }
      function clear_expression(d) {
        delete angles[d]
        delete bare_angles[d]
        delete type_expr[d]
        delete conditional_type[d,0]
        delete type_suffix[d]
      }
      # A candidate includes the types inside its nested delimiters. Evidence
      # of a value expression there also rules out the enclosing type arguments.
      function value_expression(   d) {
        # Computed property names allow expressions in either interpretation.
        # Other value expressions, such as defaults, require a binding signature.
        if (binding[depth,"kind"]) {
          if (binding[depth,"kind"] !~ /^(key|in-)/) binding_required[binding[depth,"owner"]] = 1
          return
        }
        for (d = depth; bare_angles[d] == "nested"; d--) {
          delete type_group[d]
          clear_expression(d)
        }
        clear_expression(d)
      }
      # An object type permits keyword keys, accessors and construct signatures.
      # The token after the key distinguishes them from executable statements.
      function statement_key(word) {
        return word ~ /^(return|throw|new|class|delete|super|try|catch|finally|while|do|for|switch|break|continue|debugger|let|var)$/
      }
      function member_follower(key, kind, value, punct, line_break) {
        if (punct ~ /^[:?(<]$/) return 1
        if (statement_key(key)) return 0
        if (key ~ /^(readonly|get|set)$/ && (kind ~ /^(word|string|number)$/ || punct == "[")) return 1
        if (key == "abstract" && kind == "word" && value == "new") return 1
        return punct ~ /^[,;}]$/ || next_member(kind, punct, line_break)
      }
      # A line break ends a member that has no type, like a separator does.
      # A key or an index signature on the next line then starts another member.
      function next_member(kind, punct, line_break) {
        return line_break && (kind ~ /^(word|string|number)$/ || punct == "[")
      }
      # An identifier named as or satisfies can end a type. An operand after
      # it shows that the word was the assertion operator of a value.
      function keyword_operand(prefix, kind, value, punct) {
        if (prefix == "as-name")
          return (kind ~ /^(number|string|regex|static_template|expression|interpolation)$/ ||
                  punct ~ /^[{(]$/ || (kind == "word" && value !~ /^(extends|is|in|as|satisfies)$/))
        if (prefix !~ /^(void|await|yield)$/) return 0
        return (kind ~ /^(number|string|regex|static_template|expression|interpolation)$/ ||
                punct ~ /^[{(]$/ || (prefix != "void" && punct == "[") ||
                (prefix == "yield" && punct == "*") || (kind == "word" && value !~ /^(extends|is)$/))
      }
      # A type operator takes the next word as its operand, so that word is
      # never the subject of a predicate.
      function type_operator(word) {
        return word ~ /^(typeof|keyof|unique|readonly|infer)$/
      }
      function adjacent_type_words(left, right) {
        return (left !~ /^(abstract|get|set|readonly|keyof|typeof|unique|infer|asserts|extends|is|in|as)$/ &&
                right !~ /^(extends|is|in|as)$/)
      }
      function operand_after_generic(kind, value) {
        return (kind ~ /^(number|string)$/ || (kind == "word" && value !~ /^(extends|is|as|in)$/))
      }
      function invalid_member_token(prev, p) {
        return ((prev ~ /^[{,;]$/ && p ~ /^[{;]$/) || (prev ~ /^(:|statement-colon)$/ && p ~ /^[;,}]$/))
      }
      # A predicate is is an operator; a type named is completes its operand.
      function type_value_prefix(prev) {
        return prev ~ /^(=>|extends|is-predicate|keyof|readonly|[:|&=?(\[<,])$/
      }
      # A member signature without a return type can also end at a line break,
      # before the next member or a call signature.
      function signature_tail(p, signature, kind, line_break) {
        if (signature == "fn") return p == "=>"
        return p == ":" || p ~ /^[;,}]$/ || next_member(kind, p, line_break) || (line_break && p ~ /^[(<]$/)
      }
      function non_parameter_word(value) {
        return value ~ /^(break|case|catch|class|const|continue|debugger|default|delete|do|else|export|extends|false|finally|for|function|if|import|in|instanceof|new|null|return|super|switch|throw|true|try|typeof|var|void|while|with)$/
      }
      # Parenthesized types and parameter lists share their opening token. A
      # comma, signature introducer or following arrow requires actual bindings.
      function parameter_head(state, kind, value, p) {
        if (state == "start" && p == ".") return "dot2"
        if (state == "dot2" && p == ".") return "dot3"
        if (state == "dot3" && p == ".") return "rest"
        if (state == "start" && p == ")") return state
        if (state == "start" || state == "rest") {
          if (p == "{" || p == "[") return "pattern"
          if (kind == "word" && !non_parameter_word(value)) return "name"
        } else if (state ~ /^(name|pattern|optional|type)$/) {
          if (p == ",") return "start"
          if (p == ")" || state == "type") return state
          if (p == ":") return "type"
          if (p == "?" && state ~ /^(name|pattern)$/) return "optional"
        }
        return "invalid"
      }
      function pattern_clear(pat, d) {
        delete pat[d,"kind"]; delete pat[d,"owner"]; delete pat[d,"state"]
        delete pat[d,"questions"]; delete pat[d,"angles"]; delete pat[d,"in-operand"]
      }
      function pattern_push(pat, d, owner, group) {
        pat[d,"owner"] = owner
        pat[d,"kind"] = group
        pat[d,"state"] = "entry"
        if (group ~ /^in-/) pat[d,"in-operand"] = "in-start"
      }
      function pattern_interpolation(pat, d,   group, operand) {
        group = pat[d,"kind"]
        if (!group) return
        operand = pat[d,"in-operand"]
        if (operand == "assertion" || operand == "method-return") group = "key-expr"
        else if (group ~ /^in-/ || (operand != "" && operand != "key-name")) group = "in-template"
        else group = (group ~ /^key/ ? "key-expr" : "expr")
        pattern_push(pat, d+1, pat[d,"owner"], group)
      }
      function pattern_fail(pat, d, heads,   owner) {
        owner = pat[d,"owner"]
        heads[owner] = "invalid"
        while (d > owner) pattern_clear(pat, d--)
        return owner
      }
      # Follow only the binding interpretation of a possible parameter. A bad
      # binding can still be a valid parenthesized type, until an arrow or a
      # signature requires parameters. Expression groups own their delimiters.
      function pattern_step(pat, d, heads, kind, value, p, question, method_return, prev, line_break,   group, state, close_p, owner, operand, after_value, starts_operand, active, child) {
        group = pat[d,"kind"]; state = pat[d,"state"]; owner = pat[d,"owner"]
        close_p = (group == "obj" ? "}" : "]")
        if (group == "key" || group == "key-expr" || group ~ /^in-/) {
          # Validate expression operands recursively. A type assertion can contain
          # its own type-only suffix, so only a value can start an indexed access.
          operand = pat[d,"in-operand"]
          active = (group ~ /^in-/ || (operand != "" && operand != "key-name"))
          after_value = (operand ~ /^(value|group|constructor-group|type-prefix|unary)$/)
          starts_operand = (operand ~ /^(in-start|unary|new|arrow)$/)
          if (operand == "method-end" && p !~ /^[,}]$/) return pattern_fail(pat, d, heads)
          if (operand == "method-return") {
            # A type literal can precede the method body. A bodyless member
            # followed by a comma on the same line belongs to an object type.
            if ((p == "{" && !type_value_prefix(prev)) || p == ";") pat[d,"in-operand"] = "method-end"
            else if (p == "," && !pat[d,"angles"]) {
              if (!line_break) return pattern_fail(pat, d, heads)
              pat[d,"in-operand"] = "in-start"
            } else if (p == "<") pat[d,"angles"]++
            else if (p == ">" && pat[d,"angles"]) pat[d,"angles"]--
            else if (question) pat[d,"questions"]++
            else if (p == ":" && pat[d,"questions"]) pat[d,"questions"]--
            else if (p == ":" || (p == "}" && pat[d,"questions"])) return pattern_fail(pat, d, heads)
            if (p ~ /^[(\[{]$/) pattern_push(pat, d+1, owner, "key-expr")
            return
          }
          if (active && kind == "word" && value ~ /^(as|satisfies)$/ && after_value)
            operand = "assertion"
          if (operand == "assertion" && p !~ /^[])};]$/ && (p !~ /^[,:]$/ || pat[d,"angles"])) {
            if (p ~ /^[(\[{]$/) pattern_push(pat, d+1, owner, "key-expr")
            if (p == "<") pat[d,"angles"]++
            if (p == ">" && pat[d,"angles"]) pat[d,"angles"]--
            pat[d,"in-operand"] = "assertion"
            return
          }
          # A member named new can also take a return type before its body.
          if (group == "in-object" && p == ":" &&
              (operand == "group" || (operand == "constructor-group" && method_return))) {
            if (!method_return) return pattern_fail(pat, d, heads)
            pat[d,"in-operand"] = "method-return"
            return
          }
          if ((after_value && kind == "word" && value == "extends") ||
              (operand == "type-prefix" && (kind ~ /^(string|number)$/ || p == "{" ||
               (kind == "word" && value !~ /^(as|satisfies|in|instanceof)$/))) ||
              (p == "=>" && (operand == "constructor-group" || (group == "key" && operand == "group"))) ||
              (group ~ /^in-/ && (p == ";" || (p ~ /^[])}]$/ && pat[d,"questions"]))) ||
              (group == "in-index" && state == "entry" && p == "]") ||
              (group ~ /^in-(array|index)$/ && p == ":" && (!pat[d,"questions"] || state == "question")))
            return pattern_fail(pat, d, heads)
          delete pat[d,"in-operand"]
          if (p ~ /^[(\[{]$/) {
            # Function and method bodies contain statements. Their semicolons
            # do not delimit properties of a mapped operand. A method can be named new.
            if (!active || (p == "{" && operand ~ /^(group|constructor-group|arrow)$/)) child = "key-expr"
            else if (p == "(") child = "in-paren"
            else if (p == "{") child = "in-object"
            else child = (after_value && operand != "unary" ? "in-index" : "in-array")
            pattern_push(pat, d+1, owner, child)
            if (p == "(" && operand == "new") pat[d,"in-operand"] = "constructor-group"
            else if (active) pat[d,"in-operand"] = (p == "(" ? "group" : "value")
          } else if (group == "key" && state == "entry" && kind == "word") pat[d,"in-operand"] = "key-name"
          else if ((operand == "key-name" || (active && after_value)) && kind == "word" && value == "in")
            pat[d,"in-operand"] = "in-start"
          else if ((after_value && p ~ /^[|&]$/) || (starts_operand && p ~ /^[.+~!-]$/) ||
                   (active && (p ~ /^[,:]$/ || question))) pat[d,"in-operand"] = "in-start"
          else if (operand == "in-start" && kind == "word" && value ~ /^(keyof|readonly|unique|infer)$/)
            pat[d,"in-operand"] = "type-prefix"
          else if (active && kind == "word" && value == "new" && operand != "member-name")
            pat[d,"in-operand"] = "new"
          else if (active && p == "=>") pat[d,"in-operand"] = "arrow"
          else if (operand == "in-start" && kind == "word" && value ~ /^(await|yield|typeof|void|delete)$/)
            pat[d,"in-operand"] = "unary"
          else if (starts_operand && kind ~ /^(word|string|number|static_template|expression)$/)
            pat[d,"in-operand"] = "value"
          else if (after_value && p == ".") pat[d,"in-operand"] = "member-name"
          else if (operand == "member-name" && kind == "word") pat[d,"in-operand"] = "value"
          else if (active) pat[d,"in-operand"] = "expression"
          if (group ~ /^in-/) {
            if (question) pat[d,"questions"]++
            if (p == ":" && pat[d,"questions"]) pat[d,"questions"]--
            pat[d,"state"] = (question ? "question" : "expression")
            return
          }
        } else if ((group == "expr" || state ~ /^default/) && p ~ /^[(\[{]$/)
          pattern_push(pat, d+1, owner, "expr")
        if (group == "expr" || group == "key-expr") return
        if (group == "key" || state ~ /^default/) {
          if (group == "key" ? p == "]" : ((p == "," && !pat[d,"angles"]) || p == close_p)) {
            if (state == "entry" || state == "default-start" || pat[d,"questions"])
              return pattern_fail(pat, d, heads)
            pat[d,"state"] = (p == "," ? "entry" : "after")
          } else {
            if (p == ":" && group == "key" && !pat[d,"questions"]) return pattern_fail(pat, d, heads)
            if (p == ":" && pat[d,"questions"]) pat[d,"questions"]--
            if (question) pat[d,"questions"]++
            if (p == ";") return pattern_fail(pat, d, heads)
            if (p == "<" && group != "key") pat[d,"angles"]++
            if (p == ">" && group != "key" && pat[d,"angles"]) pat[d,"angles"]--
            pat[d,"state"] = (group == "key" ? "expression" : "default")
          }
          return
        }
        if (p == close_p && state ~ /^(entry|shorthand|after|after-rest)$/) return
        if (p == "," && (state ~ /^(shorthand|after|after-rest)$/ || (state == "entry" && group == "arr")))
          pat[d,"state"] = "entry"
        else if (p == "=" && state ~ /^(shorthand|after)$/) pat[d,"state"] = "default-start"
        else if (p == "." && state == "entry") pat[d,"state"] = "dot2"
        else if (p == "." && state == "dot2") pat[d,"state"] = "dot3"
        else if (p == "." && state == "dot3") pat[d,"state"] = "rest"
        else if (group == "obj" && state == "entry" && p == "[") {
          pat[d,"state"] = "key"
          pattern_push(pat, d+1, owner, "key")
        } else if (group == "obj" && state == "entry" && kind ~ /^(word|string|number)$/)
          pat[d,"state"] = (kind == "word" ? "shorthand" : "key")
        else if (group == "obj" && p == ":" && state ~ /^(key|shorthand)$/) pat[d,"state"] = "target"
        else if (state == "target" || state == "rest" || (group == "arr" && state == "entry")) {
          if (p ~ /^[[{]$/ && !(state == "rest" && group == "obj"))
            pattern_push(pat, d+1, owner, (p == "{" ? "obj" : "arr"))
          else if (kind != "word" || non_parameter_word(value)) return pattern_fail(pat, d, heads)
          pat[d,"state"] = (state == "rest" ? "after-rest" : "after")
        } else return pattern_fail(pat, d, heads)
      }
      # The optional second argument of an import type is { with: { ... } }.
      # Ordinary dynamic imports may instead receive arbitrary runtime expressions.
      function import_type_next(state, kind, value, p) {
        if (state == "specifier" && kind == "string") return "after-specifier"
        if (p == ")" && state ~ /^(after-specifier|options|close)$/) return "done"
        if (state == "after-specifier" && p == ",") return "options"
        if (state == "options" && p == "{") return "with"
        if (state == "with" && kind == "word" && value == "with") return "with-colon"
        if (state == "with-colon" && p == ":") return "open-attributes"
        if (state == "open-attributes" && p == "{") return "attributes"
        if (state == "after-attributes" && p == ",") return "close-options"
        if (p == "}" && state ~ /^(after-attributes|close-options)$/) return "close"
        return ""
      }
      function token(kind, value, line,   punct, expected, key_start, question, owner, method_return, after_infer_name) {
        if (!line) line = FNR
        last_kind = kind
        newline = (line > last_line)
        last_line = FNR
        punct = (kind == "punct" ? value : "")
        after_infer_name = infer_name
        infer_name = (kind == "word" && previous == "infer")
        word_key_start = 0
        method_return = (punct == ":" && previous == ")" && closed_params)
        question = (punct == "?" && two != "??" && (i == 1 || substr(s, i-1, 1) != "?") &&
                    (two != "?." || substr(s, i+2, 1) ~ /[0-9]/))
        if (question && case_clause[depth]) case_clause[depth]++
        if (binding[depth,"kind"] && !(kind == "expression" && template_mode[sp] == "expr")) {
          owner = pattern_step(binding, depth, param_head, kind, value, punct, question, method_return, previous, newline)
          if (owner && binding_required[owner]) value_expression()
        }
        parameter_list = member_signature = ""
        if (import_type_state == "attributes") {
          if (punct == "}" && depth == attributes_depth) import_type_state = "after-attributes"
        } else if (import_type_state) {
          import_type_state = import_type_next(import_type_state, kind, value, punct)
          if (import_type_state == "attributes") attributes_depth = depth + 1
          if (!import_type_state && bare_angles[depth]) value_expression()
          if (import_type_state == "done") import_type_state = ""
        }
        if (bare_angles[depth]) {
          # A method name may be followed by a parameter list. A property value
          # in the very same braces may instead be a call.
          # A void, await or yield type can end a member before a line break. A
          # conditional extends and a predicate is must stay on the line of their operand,
          # so either word starts the next member there, unless it continues an
          # infer constraint or an asserts predicate, which may span lines.
          key_start = (!angles[depth] && type_group[depth] == "{" && (previous ~ /^[{,;]$/ || type_suffix[depth] == "readonly" ||
                       (expect_member_punct && member_word ~ /^(get|set|readonly)$/) ||
                       ((expect_member_punct || type_suffix[depth] == "optional-method") && next_member(kind, punct, newline)) ||
                       (newline && (!regex_ok || previous ~ /^(void|await|yield)$/) &&
                        previous !~ /^(typeof|keyof|readonly|extends|is-predicate|infer|unique|abstract|:|statement-colon)$/ &&
                        !(kind == "word" && ((value == "is" && previous == "predicate-subject") ||
                                             (value == "extends" && after_infer_name))))))
          word_key_start = key_start
          if (key_start) delete member_colon[depth]
          member_signature = (!angles[depth] && type_group[depth] == "{" &&
                              (key_start || method_key || type_suffix[depth] == "optional-method"))
          if (punct == "(") {
            if (type_suffix[depth] == "(") parameter_list = generic_signature[depth]
            else if (member_signature) parameter_list = "member"
            else if (word_prefix == "new") parameter_list = "fn"
            else if (word_prefix == "import" && !import_type_state) import_type_state = "specifier"
          }
          if (type_group[depth] == "(" && punct == ";") value_expression()
          if (type_group[depth] == "(" && !angles[depth] && !import_paren[depth] && !binding[depth,"kind"]) {
            param_head[depth] = parameter_head(param_head[depth], kind, value, punct)
            if (param_head[depth] == "pattern" && punct ~ /^[[{]$/)
              pattern_push(binding, depth+1, depth, (punct == "{" ? "obj" : "arr"))
            if (param_head[depth] == "invalid" && (requires_signature[depth] || punct == ","))
              value_expression()
          }
          # A member cannot start with a brace, and a complete member type cannot
          # be followed by one: that brace is the body of an object literal method.
          if ((type_group[depth] == "{" && binding[depth,"kind"] != "obj" &&
               ((!angles[depth] && invalid_member_token(previous, punct)) ||
                (!angles[depth] && punct == "{" && (key_start || (member_colon[depth] && !type_value_prefix(previous)))) ||
                (expect_member_punct && !member_follower(member_word, kind, value, punct, newline)) ||
                (statement_key(word_prefix) && punct !~ /^[:?(<]$/) ||
                (!newline && previous == ")" && kind != "punct") ||
                (!newline && word_prefix && kind == "word" && adjacent_type_words(word_prefix, value)))) ||
              (previous == ">" && !key_start && operand_after_generic(kind, value)) ||
              (word_prefix == "typeof" && kind != "word") ||
              (word_prefix == "new" && punct !~ /^[<(]$/ && !(type_group[depth] == "[" && punct ~ /^[:?]$/)) ||
              (!key_start && keyword_operand(word_prefix, kind, value, punct)) ||
              (kind == "word" && !key_start && previous !~ /^[.#]$/ &&
               (value ~ /^(delete|class|super|debugger)$/ ||
                (as_operator && type_group[depth] != "mapped-key"))))
            value_expression()
          expect_member_punct = (key_start && kind ~ /^(word|string|number)$/)
          member_word = (kind == "word" ? value : "")
          word_prefix = ""
          if (kind == "word" && !asserts_subject && !key_start && previous !~ /^[.#]$/) word_prefix = (as_name ? "as-name" : value)
          call_in_value = !method_key
          method_key = (key_start && kind ~ /^(word|string|number)$/) ||
                       (punct == "]" && type_group[depth] == "mapped-key")
        } else word_prefix = method_key = expect_member_punct = 0
        if (type_suffix[depth]) {
          expected = type_suffix[depth]
          delete type_suffix[depth]
          if (expected == "optional" || expected == "optional-method") {
            if (punct !~ /^[],):;}]$/ && !(type_group[depth] == "{" && punct ~ /^[<(]$/) &&
                !(expected == "optional-method" && next_member(kind, punct, newline))) value_expression()
          } else if (expected == "type-parameter") {
            if (kind != "word") value_expression()
          } else if (expected ~ /^(fn|member)$/) {
            if (!signature_tail(punct, expected, kind, newline)) value_expression()
          } else if (expected == "number") {
            if (kind != "number") value_expression()
          } else if (value != expected) value_expression()
        }
        # A jump may take one label on the same line before its statement ends.
        # Types and ambient signatures can span lines until a new statement starts.
        if (asi_decl[depth] == "module" && !(kind == "word" && !newline && previous ~ /^(break|continue)$/)) {
          if (mode == "vite" && newline) vite_statement_end[nt] = 1
          delete asi_decl[depth]
        }
        if (newline && !regex_ok && !(previous == "import-require" && punct == "(") &&
            previous !~ /^(as|satisfies|readonly|keyof|typeof|infer|extends|is-predicate|type-parameters)$/ &&
            !(bare_angles[depth] && (type_group[depth] == "{" ||
              (previous ~ /^(new|import)$/ && punct == "(") || (previous == "abstract" && value == "new"))) &&
            ((kind == "word" && value !~ /^(extends|as|satisfies)$/) || kind ~ /^(number|string|static_template|expression)$/ ||
             (length(punct) == 1 && index("({[!+-~", punct)) || (punct == "<" && pending_decl()) ||
             punct == "++" || punct == "--")) {
          if (pending_decl() && (!angles[depth] || bare_angles[depth])) {
            if (mode == "vite") vite_statement_end[nt] = 1
            delete asi_decl[depth]
            delete body[depth]
            delete signature_angles[depth]
            statement = 1
          }
          if (bare_angles[depth]) value_expression()
          if (!angles[depth] || (kind == "word" && value ~ /^(const|let|var|type|import|export)$/)) {
            clear_expression(depth)
            if (var_decl[depth] != "name" && !(var_decl[depth] == "initializer" &&
                (punct ~ /^[(\[.+-]$/ || kind ~ /^(static_template|expression)$/))) delete var_decl[depth]
          }
        }
        if (kind == "string" && previous ~ /^(import|from)$/) asi_decl[depth] = "module"
        if (kind == "string" && previous == "module" && body[depth]) asi_decl[depth] = "ambient"
        if (mode == "imports" || mode == "worker") {
          # A separate record identifies actual identifiers, excluding comments,
          # literal text and property names following a dot.
          if (mode == "worker" && kind == "word" && previous != "." &&
              value ~ /^(window|document|localStorage|sessionStorage|cookieStore)$/)
            print line "\t" value "\tdom"
          if ((expect_import && kind == "string") || (expect_import == "call" && kind == "static_template"))
            print line "\t" value
          if (kind == "word" && !(previous == "." && value == "import") && value ~ /^(from|import|require)$/) expect_import = value
          else if (expect_import ~ /^(import|require|call)$/ && punct == "(") expect_import = "call"
          else expect_import = 0
          return
        }
        # Vite needs lookahead for computed keys and to distinguish a complete
        # type argument list from a less-than comparison. Keep literal tokens
        # separate from punctuation, including inside template interpolations.
        ++nt
        vk[nt] = (kind == "expression" && template_mode[sp] == "expr" ? "interpolation" : kind)
        vv[nt] = value; vp[nt] = punct; vl[nt] = line
        if (question) vite_question[nt] = 1
        if (method_return) vite_method_return[nt] = 1
        if (punct == "<" && template_mode[sp] == "expr") vite_enclosing_interpolation[nt] = interpolation_token[sp]
        embedded[nt] = (sp > (kind == "static_template" ? 1 : 0))
      }
      function vite_operand_expected(at,   k) {
        # A bang after a value can be a TS non-null assertion.
        k = at - 1
        while (vp[k] == "!") k--
        if (vite_statement_end[k]) return 1
        if (vp[k] == "." && vp[k-1] == "." && vp[k-2] == ".") return 1
        if (vp[k] == ">") return !vite_close[k] || vite_close[k] == "cast"
        return (vk[k] == "interpolation" || vp[k] ~ /^([{:;<?=(,\[|&+*\/%^~-]|=>|<=|>=)$/ ||
                (vk[k] == "word" && vv[k] ~ /^(case|else|do|return|throw|typeof|void|await|delete|yield|in|instanceof)$/ &&
                 vp[k-1] !~ /^[.#]$/))
      }
      function vite_assertion_operator(at,   k) {
        k = at - 1
        if (vl[k] != vl[at] || vite_operand_expected(at)) return 0
        if (vk[k] == "word") {
          if (vp[k-1] == ".") return 1
          if (vv[k] ~ /^(get|set|async)$/ && vp[k-1] ~ /^[{,;]$/ && vp[at+1] == "(") return 0
          return (vv[k] !~ /^(function|class|new)$/)
        }
        return (vk[k] ~ /^(number|string|static_template|expression|regex)$/ || vp[k] ~ /^[])}!>]$/)
      }
      # Inside a type candidate, as asserts only a complete operand. After an
      # operator or a type prefix it is the name of a type or a binding. Like
      # the streaming lexer, take asserts as a prefix only in a return type.
      function vite_as_operator(at) {
        return (vk[at-1] ~ /^(number|string|regex|static_template|expression)$/ || vp[at-1] ~ /^[])}>!]$/ ||
                (vk[at-1] == "word" && vv[at-1] !~ /^(keyof|typeof|readonly|infer|unique|extends|in|as|satisfies)$/ &&
                 !vite_predicate(at-1) && !(vv[at-1] == "asserts" && vp[at-2] ~ /^(:|=>)$/)))
      }
      # The is of a type predicate follows its subject on the same line, or on any
      # line after asserts and the subject. Any other is names a type or a member,
      # including the operand of a type operator.
      function vite_predicate(at) {
        return (vk[at] == "word" && vv[at] == "is" && vk[at-1] == "word" &&
                ((vl[at-1] == vl[at] && vp[at-2] ~ /^(:|=>)$/ && !type_operator(vv[at-1])) ||
                 (vk[at-2] == "word" && vv[at-2] == "asserts" && vp[at-3] ~ /^(:|=>)$/)))
      }
      # The previous token as the type grammar reads it.
      function vite_previous(at) {
        return (vp[at-1] ? vp[at-1] : (vite_predicate(at-1) ? "is-predicate" : vv[at-1]))
      }
      # A conditional extends and a predicate is must stay on the line of their operand,
      # so either word starts the next member there, unless it continues an
      # infer constraint or an asserts predicate, which may span lines.
      function vite_member_start(at, previous_key) {
        return (vp[at-1] ~ /^[{;,]$/ || (previous_key == at-1 && vv[at-1] ~ /^(get|set|readonly)$/) ||
                (previous_key == at-1 && next_member(vk[at], vp[at], vl[at-1] < vl[at])) ||
                (vv[at] == "readonly" && vp[at-1] ~ /^[+-]$/ && vp[at-2] == "{") ||
                (vl[at-1] < vl[at] && (vk[at-1] ~ /^(word|string|number)$/ || vp[at-1] ~ /^[])}>]$/) &&
                 vv[at-1] !~ /^(typeof|keyof|extends|infer|unique|abstract)$/ && !vite_predicate(at-1) &&
                 !vite_predicate(at) && !(vv[at] == "extends" && vk[at-1] == "word" && vv[at-2] == "infer")))
      }
      function type_args_end(at, context,   j, p, level, opener, nested, has_extends, conditional, params, head, paren_at, ta_pat, ta_interp, d, indexed, member, prefix, next_p, method, generic_params, key_end, member_start, generic_end, generic_kind, interpolation_end, interp_level, interp_count, limit, member_colon, mapped_key, import_end) {
        prefix = (context == "cast")
        opener[level = 1] = "<"
        # A candidate beginning in a substitution must also end inside it.
        limit = (vite_enclosing_interpolation[at] ? vite_interpolation_end[vite_enclosing_interpolation[at]] : nt)
        for (j = at + 1; j <= limit; j++) {
          p = vp[j]
          while (interp_count && j > interpolation_end[interp_count]) {
            if (level != interp_level[interp_count]) return 0
            interp_count--; level--; nested--
          }
          if (vk[j] == "regex") break
          if (opener[level] == "(") {
            head[level] = parameter_head(head[level], vk[j], vv[j], p)
            if (head[level] == "invalid" && (params[level] || p == "," || (p == ")" && vp[j+1] == "=>"))) break
            if (head[level] == "pattern" && p ~ /^[[{]$/ &&
                (params[level] || vp[vite_type_group(paren_at[level])+1] == "=>")) {
              # The signature requires a binding. Consume its balanced pattern
              # here so defaults and computed keys can contain value expressions.
              d = level + 1
              pattern_push(ta_pat, d, level, (p == "{" ? "obj" : "arr"))
              while (++j <= limit) {
                while (d > level && ta_interp[d] && j > ta_interp[d]) {
                  delete ta_interp[d]
                  pattern_clear(ta_pat, d--)
                }
                if (vk[j] == "interpolation") {
                  pattern_interpolation(ta_pat, d)
                  ta_interp[++d] = vite_interpolation_end[j]
                  continue
                }
                p = vp[j]
                if (pattern_step(ta_pat, d, head, vk[j], vv[j], p, vite_question[j], vite_method_return[j],
                                 vite_previous(j), vl[j] > vl[j-1])) return 0
                if (p ~ /^[(\[{]$/) d++
                else if (p ~ /^[])}]$/) {
                  pattern_clear(ta_pat, d)
                  if (--d == level) break
                }
              }
              continue
            }
          }
          member_start = (opener[level] == "{" && vite_member_start(j, key_end[level]))
          if (vp[j-1] == ">" && !member_start && (operand_after_generic(vk[j], vv[j]) || vite_template_end[j])) break
          if (opener[level] == "{") {
            if (invalid_member_token(vp[j-1], p) ||
                (vite_template_end[j] && (member_start || !type_value_prefix(vite_previous(j))))) break
            if (vk[j-1] == "word" && vk[j] == "word" && vl[j-1] == vl[j] &&
                adjacent_type_words(vv[j-1], vv[j])) break
            if (member_start) {
              delete member_colon[level]
              if (vk[j] ~ /^(word|string|number)$/) {
                key_end[level] = j
                # A grouped object type can have an unannotated keyword property.
                if (opener[level-1] == "(" && head[level-1] == "pattern" &&
                    vk[j] == "word" && vp[j+1] ~ /^[,;}]$/) continue
                if (!member_follower((vk[j] == "word" ? vv[j] : ""), vk[j+1], vv[j+1], vp[j+1], vl[j+1] > vl[j])) break
              } else if (p == "[") {
                key_end[level] = vite_type_group(j)
                # A computed property can have an expression before its type.
                if (key_end[level] && vp[key_end[level]+1] == ":") {
                  j = key_end[level]
                  continue
                }
              }
            }
          }
          method = (opener[level] == "{" && key_end[level] == j-1)
          if (p == "<" || p == "(" || p == "[" || p == "{") {
            if (p == "(" && vv[j-1] == "import" && !method) {
              if (!(import_end = vite_import_end(j))) break
              j = import_end
              continue
            }
            # A member cannot start with a brace, and a complete member type
            # cannot be followed by one: that brace is a method body.
            if (p == "{" && opener[level] == "{" &&
                (member_start || (member_colon[level] && !type_value_prefix(vite_previous(j))))) break
            # A call is a value expression. Object type members can have method
            # and call signatures, including one that starts a new line.
            if (p == "{" && vp[j-1] == ")") break
            if (p == "(" && !method && !member_start && (vp[j-1] ~ /^(\)|\]|\}|!)$/ ||
                ((vk[j-1] ~ /^(number|string|regex|static_template|expression)$/ ||
                  (vk[j-1] == "word" && vv[j-1] !~ /^(import|new|extends|keyof|typeof|readonly)$/ && !vite_predicate(j-1))) &&
                 (opener[level] ~ /^[<(\[]$/ || vp[j-2] ~ /^[:=?|&.(\[]$/ || vv[j-2] ~ /^(new|yield)$/ ||
                  (vp[j-2] == "," && opener[level] != "{"))))) break
            if (p == "(") {
              if (member_start || method) params[level+1] = "member"
              else if (vp[j-1] == ">") {
                if (generic_end != j-1 || !generic_kind) break
                params[level+1] = generic_kind
              } else if (vv[j-1] == "new") params[level+1] = "fn"
            }
            opener[++level] = p
            delete member_colon[level]
            mapped_key[level] = (p == "[" && member_start)
            generic_params[level] = ""
            if (p == "<") {
              if (member_start || method) generic_params[level] = "member"
              else if (vv[j-1] == "new" || type_value_prefix(vite_previous(j))) generic_params[level] = "fn"
            }
            if (generic_params[level] && vk[j+1] != "word") break
            indexed[level] = (p == "[" && (member_start || vp[j-1] ~ /^[])}>]$/ || vk[j-1] ~ /^(number|string|static_template|expression)$/ ||
                              (vk[j-1] == "word" && vv[j-1] !~ /^(readonly|keyof|extends|in|as)$/ && !vite_predicate(j-1))))
            if (p == "(") { head[level] = "start"; paren_at[level] = j }
            if (p != "<") nested++
          } else if (p == ">=" && level > 1 && opener[level] == "<" && opener[level-1] == "<") {
            # Array<T>=Default closes the constraint and starts the default.
            delete has_extends[level]; delete conditional[level]; level--
          } else if (p == ">" || p == ")" || p == "]" || p == "}") {
            if (opener[level] p !~ /^(<>|\(\)|\[\]|\{\})$/) break
            if (generic_params[level] && vp[j+1] != "(") break
            if (p == ">") { generic_end = j; generic_kind = generic_params[level] }
            if (params[level] && !signature_tail(vp[j+1], params[level], vk[j+1], vl[j+1] > vl[j])) break
            delete params[level]
            if (p != ">") nested--
            delete has_extends[level]; delete conditional[level]
            if (--level == 0) {
              next_p = vp[j+1]
              if (context == "parameters") return (vp[j+1] == "(" ? j : 0)
              if (context == "assertion" || j == limit || (length(vp[j+1]) == 1 && index("(,;:?)]}&|.", vp[j+1])) ||
                  (prefix && (next_p ~ /^([({\[!+~<-]|\+\+|--)$/ || vk[j+1] ~ /^(word|number|string|regex)$/)) ||
                  (context == "arguments" && (next_p ~ /^(<=|[*\/%^])$/ ||
                   (next_p ~ /^[!=]$/ && vp[j+2] == "="))) ||
                  vite_template_end[j+1] ||
                  (vk[j+1] == "word" && vv[j+1] ~ /^(as|satisfies|extends|in|instanceof)$/)) return j
              break
            }
          } else if (vk[j] == "word") {
            # A member key has passed member_follower, so it is a name, not an operator.
            member = (vp[j-1] == "." || (opener[level] == "[" && vp[j-1] ~ /^[,\[]$/ &&
                      (vp[j+1] == ":" || (vp[j+1] == "?" && vp[j+2] == ":"))) ||
                      (opener[level] == "{" && key_end[level] == j))
            if (member || (opener[level] == "(" && head[level] == "name" && vp[j+1] ~ /^[:?]$/)) continue
            if ((vv[j] ~ /^(as|satisfies)$/ && !mapped_key[level] && vite_as_operator(j)) ||
                vv[j] ~ /^(delete|instanceof|return|throw|function|class|super|let|var|const|try|catch|finally|do|while|for|switch|if|else|break|continue|debugger)$/ ||
                (vv[j] == "new" && vp[j+1] != "<" &&
                 !(vp[j+1] == "(" && vp[vite_type_group(j+1)+1] ~ /^(=>|:)$/)) ||
                (vv[j] == "import" && vp[j+1] == ".") ||
                (keyword_operand((vv[j] ~ /^(as|satisfies)$/ && !mapped_key[level] ? "as-name" : vv[j]),
                                 vk[j+1], vv[j+1], vp[j+1]) &&
                 !(opener[level] == "{" && vite_member_start(j+1, key_end[level]))) ||
                (vv[j] == "in" && !(mapped_key[level] && vp[j-2] == "[" && vk[j-1] == "word")) ||
                (vv[j] == "typeof" && vk[j+1] != "word")) break
            if (vv[j] == "extends") has_extends[level] = 1
          }
          else if (p == "#" || (p == "=>" && vp[j-1] != ")")) break
          else if (vite_template_end[j] && (vk[j-1] ~ /^(number|string|regex|static_template|expression)$/ ||
                   (vk[j-1] == "word" && vv[j-1] !~ /^(keyof|readonly|extends)$/ && !vite_predicate(j-1) &&
                    !(mapped_key[level] && vv[j-1] ~ /^(in|as)$/)) ||
                   vp[j-1] ~ /^(\)|\]|\})$/)) break
          else if (vk[j] == "interpolation") {
            opener[++level] = "interpolation"
            delete mapped_key[level]
            interp_level[++interp_count] = level
            interpolation_end[interp_count] = vite_interpolation_end[j]
            nested++
          }
          else if (p == "?") {
            if (method) key_end[level] = j
            if (has_extends[level]) { delete has_extends[level]; conditional[level]++ }
            # Optional members, parameters and tuple elements also use a question mark.
            # An optional member without a type can end at a line break.
            else if ((opener[level] == "<" || length(vp[j+1]) != 1 || !index(":(<,)]};", vp[j+1]) ||
                      (vp[j+1] ~ /^[(<]$/ && !method)) &&
                     !(method && next_member(vk[j+1], vp[j+1], vl[j+1] > vl[j]))) break
          } else if (p == ":" && conditional[level]) conditional[level]--
          else if (p == ":" && opener[level] == "{") {
            if (member_colon[level]) break
            member_colon[level] = 1
          }
          else if (p == ",") {
            # An indexed access takes one type; a comma here belongs to a value expression.
            if (indexed[level] || opener[level] == "interpolation") break
            if (opener[level] == "(") {
              if (!params[level]) params[level] = "fn"
            }
            delete has_extends[level]
          }
          else if (p ~ /^[&|]$/ && vp[j-1] == p) break
          else if (p == "=" && (opener[level] != "<" || (level == 1 && context != "parameters"))) break
          else if (p == "." && (vp[j-1] ~ /^(\]|\}|>)$/ || vk[j-1] ~ /^(number|string|regex|static_template|expression)$/ ||
                   (vp[j-1] == ")" && import_end != j-1))) break
          else if (p == "." && vp[j+1] == "." && vp[j+2] == "." && opener[level] !~ /^[(\[]$/) break
          else if (p == "-" && vk[j+1] == "number" &&
                   (vp[j-1] ~ /^[<(\[,|&?:=]$/ || vp[j-1] == "=>" || vv[j-1] ~ /^(extends|typeof)$/ || vite_predicate(j-1) ||
                    (mapped_key[level] && vv[j-1] ~ /^(in|as)$/))) continue
          else if (p ~ /^[+-]$/ && opener[level] == "{" &&
                   ((vv[j+1] == "readonly" && vp[j+2] == "[") || (vp[j-1] == "]" && vp[j+1] == "?"))) continue
          else if (p ~ /^(<=|>=|\+\+|--|[+*\/%^~!-])$/ || (!nested && p ~ /^[:;]$/) ||
                   (p == ";" && opener[level] ~ /^[<(]$/)) break
        }
        return 0
      }
      function vite_type_group(at,   j, depth) {
        for (j = at; j <= nt; j++) {
          if (vp[j] ~ /^[(\[{]$/) depth++
          else if (vp[j] ~ /^[])}]$/ && !--depth) return j
        }
        return 0
      }
      # Import types take a string and may carry a nested import-attributes object.
      function vite_import_end(at,   j, state) {
        if (vp[at] != "(") return 0
        state = "specifier"
        for (j = at+1; j <= nt && state; j++) {
          state = import_type_next(state, vk[j], vv[j], vp[j])
          if (state == "attributes") {
            if (!(j = vite_type_group(j))) return 0
            state = "after-attributes"
          }
          if (state == "done") return j
        }
        return 0
      }
      # After as/satisfies, consume each type in a union or intersection, with
      # its own qualifiers, generic arguments and indexed access suffixes.
      function vite_assertion_end(at,   j, end, args, generic, conditions, p) {
        j = at + 1
        end = at
        if (vk[j] == "word" && vv[j] == "const") return j
        while (j <= nt) {
          if (vp[j] ~ /^[|&]$/) j++
          while (vk[j] == "word" && vv[j] ~ /^(readonly|keyof|typeof|unique|infer|abstract|new)$/) j++
          if (vk[j] == "word") {
            generic = (vv[j] !~ /^(any|unknown|never|void|boolean|number|string|bigint|symbol|object|undefined|null|true|false|this)$/)
            if (vv[j] == "import" && (args = vite_import_end(j+1))) j = args
            while (vp[j+1] == "." && vk[j+2] == "word") { j += 2; generic = 1 }
            if (generic && vp[j+1] == "<" && vl[j+1] == vl[j] && (args = type_args_end(j+1, "assertion"))) j = args
          } else if (vp[j] == "<" && (args = type_args_end(j, "parameters"))) {
            j = args + 1
            if (!(args = vite_type_group(j)) || vp[args+1] != "=>") break
            j = args
          } else if (vp[j] ~ /^[(\[{]$/) {
            if (!(args = vite_type_group(j))) break
            j = args
          } else if (vp[j] == "-" && vk[j+1] == "number") j++
          else if (vite_template_end[j]) j = vite_template_end[j]
          else if (vk[j] !~ /^(number|string)$/) break
          while (vp[j+1] == "[" && vl[j+1] == vl[j] && (args = vite_type_group(j+1))) j = args
          end = j
          p = vp[j+1]
          if (p == "=>") {
            j += 2
            if (vk[j] == "word" && vv[j] == "asserts" && vk[j+1] == "word") j++
            if (vk[j] == "word" && vk[j+1] == "word" && vv[j+1] == "is") j += 2
          } else if (p ~ /^[|&]$/ && p != vp[j+2]) j += 2
          else if (vk[j+1] == "word" && vv[j+1] == "extends") { conditions++; j += 2 }
          else if (conditions && p == "?") j += 2
          else if (conditions && p == ":") { conditions--; j += 2 }
          else break
        }
        return end
      }
      function vite_aliases(   j, p, key, in_alias, nesting, end_at, ts, context, asserted) {
        ts = (FILENAME ~ /\.[cm]?tsx?$/)
        for (j = 1; j <= nt; j++) {
          p = vp[j]
          if (!in_alias) {
            if (vv[j] != "alias" || embedded[j]) continue
            key = j
            if (vp[j-1] == "[" && vp[j-2] ~ /^[,{;]$/ &&
                vk[j] ~ /^(string|static_template)$/ && vp[j+1] == "]") key++
            else if (vp[j-1] == "." || vk[j] !~ /^(word|string)$/) continue
            if (vp[key+1] == ":") { in_alias = 1; nesting = 0; j = key + 1 }
          } else if (ts && vk[j] == "word" && vv[j] ~ /^(as|satisfies)$/ && vite_assertion_operator(j)) {
            j = asserted = vite_assertion_end(j)
            if (vp[j] == ">") vite_close[j] = "assertion"
          } else if (ts && p == "<" && j-1 != asserted) {
            context = (vite_operand_expected(j) ? "cast" : "arguments")
            if ((context == "cast" || vk[j-1] == "word" || vp[j-1] ~ /^(\)|\]|!|\.)$/) &&
                (end_at = type_args_end(j, context))) {
              j = end_at
              vite_close[j] = context
            }
          } else if (p == "(" || p == "[" || p == "{") nesting++
          else if (p == ")" || p == "]" || p == "}") {
            if (nesting) nesting--
            else in_alias = 0
          } else if (!nesting && !embedded[j] && (p == "," || p == ";")) in_alias = 0
          else if (vk[j] ~ /^(string|static_template)$/ &&
                   !(vp[j-1] == ":" && vv[j-2] == "find") &&
                   !((vp[j-1] == "{" || vp[j-1] == ",") && vp[j+1] == ":"))
            print vl[j] "\t" vv[j]
        }
      }
      function regex_end(s, i,   c, in_class) {
        for (i++; i <= length(s); i++) {
          c = substr(s, i, 1)
          if (c == "\\") { i++; continue }
          if (c == "[") in_class = 1
          else if (c == "]") in_class = 0
          else if (!in_class && c == "/") {
            while (substr(s, i + 1, 1) ~ /[A-Za-z]/) i++
            return i
          }
        }
        return 0
      }
      function method_start() {
        return member_body[depth] && (previous ~ /^(\{|\}|,|;|\*|#|decorator|public|protected|private|override|abstract|declare|readonly|accessor|static|async|get|set)$/ ||
                                      (newline && !regex_ok))
      }
      function literal_end() {
        method_name = (last_kind ~ /^(string|number)$/ && method_start())
        previous = "literal"; regex_ok = statement = control = label = 0
      }
      BEGIN { regex_ok = statement = 1; depth = 0 }
      {
        s = $0; sub(/\r$/, "", s); n = length(s); join_lines = 0
        for (i = 1; i <= n; i++) {
          c = substr(s, i, 1); two = substr(s, i, 2)
          if (q != "") {
            if (c == "\\") {
              if (i == n) join_lines = 1
              else string_text = string_text c substr(s, ++i, 1)
            } else if (c == q) {
              token("string", web_literal(string_text), string_line); q = ""; literal_end()
            } else string_text = string_text c
            continue
          }
          if (comment) {
            if (two == "*/") { comment = 0; i++ }
            continue
          }
          if (sp && template_mode[sp] == "text") {
            if (c == "\\") {
              if (i == n) join_lines = 1
              else if (!dynamic[sp]) template_text[sp] = template_text[sp] substr(s, i, 2)
              i++; continue
            }
            if (two == "${") {
              template_mode[sp] = "expr"; dynamic[sp] = 1
              token("expression", ""); previous = "("; regex_ok = 1; statement = control = 0
              if (mode == "vite") interpolation_token[sp] = nt
              expr_depth[sp] = ++depth
              pattern_interpolation(binding, depth-1)
              type_group[depth] = "interpolation"
              bare_angles[depth] = (bare_angles[depth-1] ? "nested" : "")
              delete member_body[depth]; delete block_body[depth]
              delete class_body[depth]; delete class_member_type[depth]
              delete indexed_type[depth]
              i++; continue
            }
            if (c == "`") {
              token(dynamic[sp] ? "expression" : "static_template", web_literal(template_text[sp]), template_line[sp])
              if (mode == "vite") vite_template_end[template_token[sp]] = nt
              sp--; literal_end()
            } else if (!dynamic[sp]) template_text[sp] = template_text[sp] c
            continue
          }
          if (two == "//") break
          if (two == "/*") { comment = 1; i++; continue }
          if (c ~ /[[:space:]]/) continue
          if (sp && c == "}" && depth == expr_depth[sp]) {
            if (mode == "vite") vite_interpolation_end[interpolation_token[sp]] = nt
            if (bare_angles[depth] == "nested" && angles[depth]) value_expression()
            clear_expression(depth)
            if (binding[depth,"kind"]) pattern_clear(binding, depth)
            delete type_group[depth]; delete body[depth]; delete asi_decl[depth]; delete var_decl[depth]
            depth--; template_mode[sp] = "text"; continue
          }
          if (c == "`") {
            if (bare_angles[depth] && ((type_group[depth] == "{" && !angles[depth] &&
                (previous ~ /^[{;,]$/ || !type_value_prefix(previous))) ||
                (!regex_ok && previous !~ /^(keyof|readonly|extends|is-predicate)$/ &&
                 !(type_group[depth] == "mapped-key" && previous ~ /^(as|in)$/))))
              value_expression()
            sp++; template_mode[sp] = "text"; dynamic[sp] = 0; template_text[sp] = ""; template_line[sp] = FNR
            if (mode == "vite") template_token[sp] = nt + 1
            continue
          }
          if (c == "\"" || c == "\047") {
            q = c; string_text = ""; string_line = FNR; continue
          }
          if (c == "/" && (regex_ok || (FNR > last_line && pending_decl())) && (end_re = regex_end(s, i))) {
            if (asi_decl[depth]) delete body[depth]
            delete asi_decl[depth]
            if (FNR > last_line && var_decl[depth] != "initializer") delete var_decl[depth]
            value_expression()
            token("regex", ""); literal_end(); i = end_re; continue
          }
          if (c ~ /[0-9]/ || two ~ /^\.[0-9]$/) {
            digits = substr(s, i)
            if (!match(digits, /^(0[xX][[:xdigit:]_]+n?|0[bB][01_]+n?|0[oO][0-7_]+n?|[0-9][0-9_]*n)/))
              match(digits, /^([0-9][0-9_]*(\.[0-9_]*)?|\.[0-9][0-9_]*)([eE][+-]?[0-9][0-9_]*)?/)
            number = substr(digits, 1, RLENGTH)
            i += length(number) - 1
            token("number", number); literal_end(); continue
          }
          if (c ~ /[A-Za-z_$]/) {
            start = i
            while (substr(s, i + 1, 1) ~ /[A-Za-z0-9_$]/) i++
            word = substr(s, start, i - start + 1)
            module_attr = (asi_decl[depth] == "module" && word ~ /^(with|assert)$/)
            asserts_subject = (previous == "asserts" && predicate_name &&
                              (type_expr[depth] || bare_angles[depth] || pending_decl() || body[depth] || class_member_type[depth]))
            # Only a complete operand takes an assertion. In an operand position,
            # including the one after a type operator, as is a type or binding name.
            as_name = as_operator = 0
            if (word ~ /^(as|satisfies)$/ && previous !~ /^[.#]$/ && !asserts_subject) {
              as_operator = (!regex_ok && previous !~ /^(is-predicate|keyof|readonly|extends|infer|unique|as|satisfies)$/)
              as_name = !as_operator
            }
            token("word", word)
            if (asserts_subject) word = "predicate-subject"
            asserts_subject = 0
            if (module_attr) word = "module-attr"
            else if (word == "as" && previous == "export") word = "export-as"
            else if (word == "namespace" && previous == "export-as") word = "export-namespace"
            else if (as_name) word = "as-name"
            member = (previous == "." || previous == "#")
            restricted_break = (newline && previous ~ /^(return|yield)$/)
            label = (!member && (statement || restricted_break || (newline && !regex_ok)) &&
                     !(previous == "=>" && (type_expr[depth] || bare_angles[depth] || pending_decl() || class_member_type[depth])))
            if (!member && switch_block[depth] && word ~ /^(case|default)$/) case_clause[depth] = 1
            if (!member && word ~ /^(let|var)$/ && (label || previous == "export")) var_decl[depth] = "name"
            else if (var_decl[depth] == "name") var_decl[depth] = "binding"
            if (previous == "import-equals") asi_decl[depth] = "import-equals"
            if (!member && !regex_ok && !(type_group[depth] == "{" && (newline || previous ~ /^(readonly|get|set)$/)) &&
                (word == "instanceof" || (word == "in" && type_group[depth] != "mapped-key")))
              value_expression()
            # In a for-of LHS, an assertion can finish just before the iterable separator.
            if (word == "of" && in_for[depth] && var_decl[depth] != "initializer" && !regex_ok &&
                !angles[depth] && previous !~ /^(as|satisfies|keyof|readonly|typeof|infer|extends)$/)
              clear_expression(depth)
            if (!member && word ~ /^(as|satisfies)$/ && !regex_ok) type_expr[depth] = 1
            if (!member && !word_key_start && word == "extends" &&
                (type_expr[depth] || angles[depth] || bare_angles[depth] || class_member_type[depth]))
              conditional_type[depth,angles[depth]+0] = conditional_type[depth,angles[depth]+0] "?"
            if (!member && word ~ /^(debugger|break|continue)$/) asi_decl[depth] = "module"
            if (previous == "type" && type_start) asi_decl[depth] = "type"
            if (previous == "export-namespace" || (previous == "declare" && word ~ /^(const|let|var|function)$/))
              asi_decl[depth] = "ambient"
            type_start = (word == "type" && (label || previous ~ /^(export|declare)$/))
            method_name = method_start()
            if (!member && (word ~ /^(function|class|interface|enum|namespace)$/ ||
                (word == "module" && (label || previous ~ /^(export|declare)$/)) ||
                (word == "global" && previous == "declare"))) {
              # A declaration ends a statement. A class or function expression is a value.
              if (word == "class" && class_head[depth])
                heritage_body[depth,++heritage_count[depth]] = body[depth]
              body[depth] = ((!restricted_break && previous ~ /^([=(\[,:?!~&|+*\/%^<>-]|=>|<=|>=|return|throw|void|typeof|delete|await|yield|new|in|instanceof|case|for-of)$/) ||
                             (previous == "async" && async_expr && !newline) ? -1 : 1)
              class_head[depth] = (word == "class")
              if (class_head[depth] && previous == "extends") body[depth] = -1
            }
            async_expr = (word == "async" && !member && (!label || previous == "=>") && previous !~ /^(export|default)$/)
            control = (!member && (word ~ /^(if|while|for|with|catch|switch)$/ ||
                                   (word == "await" && previous == "for" && control)))
            for_of = (word == "of" && in_for[depth] && !regex_ok && !type_expr[depth] &&
                      var_decl[depth] != "initializer" && previous !~ /^(let|var|const|as|satisfies)$/)
            regex_ok = (!member && (for_of || word ~ /^(return|case|throw|typeof|instanceof|void|delete|in|yield|await|else|do|export|default)$/))
            if (word ~ /^(void|await|yield)$/ && (type_expr[depth] || pending_decl()) &&
                previous ~ /^(as|satisfies|=>|:|=|\||&|<|,|\(|\?|is-predicate|keyof|typeof|asserts)$/) regex_ok = 0
            if (word ~ /^(void|await|yield)$/ && class_member_type[depth] && previous ~ /^(=>|:|statement-colon|\||&|is-predicate|keyof|typeof|asserts)$/) regex_ok = 0
            predicate = (!member && word == "is" && (!newline || previous == "predicate-subject") &&
                         predicate_name && previous ~ /^[A-Za-z_$]/)
            predicate_name = (!member && previous ~ /^(=>|:|statement-colon|asserts)$/ && !type_operator(word))
            if (for_of && !member) {
              delete in_for[depth]
              if (mode == "vite") vite_statement_end[nt] = 1
            }
            statement = (!member && word ~ /^(else|do|try|finally|catch|static)$/)
            if (previous == "function" && asi_decl[depth] == "ambient") previous = "signature-name"
            else if (previous == "import") previous = "import-name"
            else if (previous == "import-equals" && word == "require") previous = "import-require"
            else if (for_of && !member) previous = "for-of"
            else if (predicate) previous = "is-predicate"
            else if (member_body[depth] && previous ~ /^(@|decorator-dot)$/) previous = "decorator"
            else previous = (member && word ~ /^(import|return|yield)$/ ? "member" : word)
            continue
          }
          if (two == "</" || two == "++" || two == "--" || two == "=>" || two == "<=" || two == ">=") {
            c = two; i++
          }
          after_name = (!regex_ok && (method_name || last_kind == "word" || previous ~ /^(\)|\]|!)$/))
          non_null = (c == "!" && !regex_ok && two != "!=" && FNR == last_line && FILENAME ~ /\.[cm]?tsx?$/)
          token("punct", c)
          if (class_body[depth]) {
            if (c == ":" && conditional_type[depth,angles[depth]+0] !~ /:$/)
              class_member_type[depth] = (previous == ")" && closed_params ? "return" : method_name || optional_member)
            else if (c ~ /^[=;]$/ && !angles[depth]) {
              delete class_member_type[depth]
              if (c == "=") delete body[depth]
            }
          }
          optional_member = (method_name && c ~ /^[!?]$/)
          statement_colon = 0
          if (c == ":") {
            if (case_clause[depth]) statement_colon = (--case_clause[depth] == 0)
            else statement_colon = (label && (!depth || block_body[depth]))
          }
          # Remember a possible instantiation in TS. Ordinary comparisons with
          # no matching type opener still introduce a right-hand expression.
          if (bare_angles[depth]) {
            # A nested generic function can declare defaults. A top-level
            # assignment (including one after a declarator comma) cannot.
            if (c ~ /^[!~#]$/ || two == "==" || (c == "=>" && (previous != ")" || closed_bad_param)) ||
                (c == "," && (indexed_type[depth] || type_group[depth] ~ /^(interpolation|mapped-key)$/) && !angles[depth]) ||
                (c == "." && ((previous ~ /^(\]|\}|>|literal|import)$/ || (previous == ")" && !closed_import)) ||
                 (type_group[depth] == "{" && substr(s, i, 3) == "..."))) ||
                (c == "=" && (!angles[depth] || (angles[depth] == 1 && bare_angles[depth] != "nested"))) ||
                (c == "(" && previous == ">" && !parameter_list) ||
                (c == "(" && parameter_list != "member" && (type_group[depth] != "{" || call_in_value) &&
                 (previous ~ /^(\)|\]|\}|!)$/ ||
                 (previous ~ /^[A-Za-z_$]/ && previous !~ /^(import|new|extends|keyof|typeof|readonly|is-predicate)$/ &&
                  !(type_group[depth] == "mapped-key" && previous ~ /^(in|as)$/)))) ||
                (c == "{" && previous == ")") ||
                (c ~ /^(>|>=)$/ && !angles[depth]) ||
                (bare_angles[depth] == "nested" && angles[depth] && c ~ /^[)\]}]$/)) value_expression()
          }
          level = angles[depth]+0
          if (c == "<" && !level) {
            generic_method[depth] = method_name
            generic_decorator[depth] = (previous == "decorator")
          }
          method_end = (c == ">" && level == 1 && generic_method[depth])
          decorator_end = (c == ">" && level == 1 && generic_decorator[depth])
          if (two == "??") value_expression()
          else if (c == "?" && conditional_type[depth,level] ~ /\?$/) {
            sub(/\?$/, ":", conditional_type[depth,level])
          } else if (c == ":" && conditional_type[depth,level] ~ /:$/) {
            sub(/:$/, "", conditional_type[depth,level])
          } else if (c == ":" && bare_angles[depth] && type_group[depth] == "{" && !level &&
                     binding[depth,"kind"] !~ /^(obj|arr)$/) {
            # Object braces inside a binding expression still take one colon per member.
            if (member_colon[depth]) value_expression()
            else member_colon[depth] = 1
          } else if ((c == "?" || c == ":") && !binding[depth,"kind"]) {
            if (!type_group[depth] && !angles[depth]) clear_expression(depth)
            else if (c == "?" && bare_angles[depth]) type_suffix[depth] = (!call_in_value ? "optional-method" : "optional")
          } else if (c == ",") delete conditional_type[depth,level]
          if (c == "," && bare_angles[depth] && type_group[depth] == "(" && !level &&
              !import_paren[depth] && !requires_signature[depth]) requires_signature[depth] = "fn"
          type_close = ((c == ">" || c == ">=") && angles[depth] > 0)
          # In a candidate, consecutive less-than tokens can enclose the type
          # parameters of a function type. Only a parameter list can follow.
          need_paren = (type_close && bare_angles[depth] && generic_params[depth,angles[depth]])
          if (need_paren) {
            type_suffix[depth] = "("
            generic_signature[depth] = generic_params[depth,angles[depth]]
          }
          if (type_close) {
            if (--angles[depth] == 0 && bare_angles[depth] != "nested") {
              if (bare_angles[depth] == "initializer") var_decl[depth] = "initializer"
              delete bare_angles[depth]
            }
          } else if (c == "<") {
            if (type_expr[depth] && !angles[depth] && (previous ~ /^(>|\]|\)|\}|literal)$/ ||
                previous ~ /^(any|unknown|never|void|boolean|number|string|bigint|symbol|object|undefined|null|true|false|const|this)$/))
              clear_expression(depth)
            else if (angles[depth] || pending_decl() || type_expr[depth] || bare_angles[depth] ||
                     (method_name && FILENAME ~ /\.[cm]?tsx?$/)) angles[depth]++
            else if (after_name && FILENAME ~ /\.[cm]?tsx?$/) {
              angles[depth] = 1
              bare_angles[depth] = (var_decl[depth] == "initializer" ? "initializer" : "candidate")
            }
            delete conditional_type[depth,angles[depth]+0]
            generic_params[depth,angles[depth]+0] = (member_signature ? "member" : (previous == "new" ||
                type_value_prefix(previous) || (type_group[depth] == "mapped-key" && previous ~ /^(in|as)$/) ? "fn" : ""))
            if (bare_angles[depth] && generic_params[depth,angles[depth]+0]) type_suffix[depth] = "type-parameter"
          }
          if (c ~ /^[+-]$/ && type_group[depth] == "{" && previous ~ /^(\{|\])$/)
            type_suffix[depth] = (previous == "{" ? "readonly" : "?")
          else if (c == "-" && (angles[depth] || type_group[depth]) && (previous ~ /^(extends|=>|is-predicate|[(\[<,|&?:=])$/ ||
                   (type_group[depth] == "mapped-key" && previous ~ /^(in|as)$/)))
            type_suffix[depth] = "number"
          else if (c ~ /^(\/|%|\+|-|\*|\^|<=|\+\+|--)$/ || two == "&&" || two == "||")
            value_expression()
          else if (!angles[depth] && !bare_angles[depth] && (c ~ /^([,=]|>=)$/ || (c == ">" && !type_close)))
            clear_expression(depth)
          if (c == ";" || c == ")" || c == "}" || c == "]") {
            member_sep = (c == ";" && type_group[depth] == "{" && bare_angles[depth] == "nested")
            clear_expression(depth)
            if (member_sep) bare_angles[depth] = "nested"
            delete var_decl[depth]
            delete in_for[depth]
          } else if (var_decl[depth] && (!angles[depth] || bare_angles[depth])) {
            if (c == "=" || (c == ">=" && type_close)) var_decl[depth] = "initializer"
            else if (c == ",") var_decl[depth] = "name"
            else if (c == ":" && var_decl[depth] == "binding") var_decl[depth] = "type"
          }
          if (c == "(" || c == "[" || c == "{") {
            computed_name[depth+1] = (c == "[" && method_start())
            delete member_body[depth+1]
            delete class_body[depth+1]; delete class_member_type[depth+1]
            switch_header[depth+1] = (c == "(" && control && previous == "switch")
            switch_block[depth+1] = (c == "{" && previous == ")" && closed_switch)
            if (c == "(" && control && previous ~ /^(for|await)$/) in_for[depth + 1] = 1
            type_group[depth + 1] = (type_expr[depth] || var_decl[depth] == "type" ||
                                     angles[depth] || bare_angles[depth] ? c : "")
            delete member_colon[depth+1]
            if (c == "[" && type_group[depth] == "{" && member_signature)
              type_group[depth + 1] = "mapped-key"
            indexed_type[depth+1] = (type_group[depth+1] == "[" &&
                (previous ~ /^(\]|\)|>|\}|literal)$/ || (previous ~ /^[A-Za-z_$]/ &&
                 previous !~ /^(readonly|keyof|extends|in|is-predicate|as)$/)))
            requires_signature[depth+1] = parameter_list
            delete binding_required[depth+1]
            param_head[depth+1] = "start"
            if (bare_angles[depth]) bare_angles[depth + 1] = "nested"
            if (type_expr[depth] || var_decl[depth] == "type") type_expr[depth + 1] = 1
            if (import_type_state == "attributes" && depth+1 == attributes_depth) {
              # The attributes object can contain expressions. They belong to
              # the erased import options, independent of the surrounding type.
              clear_expression(depth+1)
              delete type_group[depth+1]
            }
            if (c != "{") {
              close_regex[++depth] = (c == "(" && control)
              method_params[depth] = (c == "(" && method_name)
              decorator_args[depth] = (c == "(" && previous ~ /^(@|decorator)$/)
              import_paren[depth] = (c == "(" && previous == "import")
            }
            else {
              # A TS object type may precede the actual body, e.g. (): { x: T } | null.
              export_list[depth + 1] = (previous == "module-attr" || previous == "export" ||
                                        (previous == "type" && type_start))
              if ((type_expr[depth] || body[depth] || class_member_type[depth] || asi_decl[depth] || var_decl[depth] == "type") &&
                  previous ~ /^(as|satisfies|:|\||&|<|,|=|\?|extends|=>|readonly|keyof|is-predicate)$/) {
                is_block = 0
              } else {
                is_block = (body[depth] ? body[depth] : class_member_type[depth] == "return" || statement || (newline && !regex_ok))
                delete class_member_type[depth]
                class_body[depth+1] = (body[depth] && class_head[depth])
                member_body[depth+1] = (!is_block || class_body[depth+1])
                delete class_head[depth]
                if (body[depth]) delete asi_decl[depth]
                delete body[depth]
                if (heritage_count[depth]) {
                  class_head[depth] = 1
                  body[depth] = heritage_body[depth,heritage_count[depth]]
                  delete heritage_body[depth,heritage_count[depth]--]
                }
              }
              close_regex[++depth] = (is_block > 0)
            }
            statement = block_body[depth] = (c == "{" && is_block)
            regex_ok = 1
          } else if (c == ")" || c == "}" || c == "]") {
            method_end = (c == "]" && computed_name[depth])
            delete body[depth]
            delete asi_decl[depth]
            delete signature_angles[depth]
            if (c == "}" && export_list[depth]) asi_decl[depth - 1] = "module"
            closed_params = (c == ")" && method_params[depth])
            closed_bad_param = (c == ")" && param_head[depth] == "invalid")
            if (c == ")" && binding_required[depth] && !requires_signature[depth]) requires_signature[depth] = "fn"
            if (binding[depth,"kind"]) pattern_clear(binding, depth)
            closed_decorator = (c == ")" && decorator_args[depth])
            closed_import = (c == ")" && import_paren[depth])
            closed_switch = switch_header[depth]
            delete case_clause[depth]
            if (requires_signature[depth] && bare_angles[depth-1])
              type_suffix[depth-1] = requires_signature[depth]
            delete requires_signature[depth]
            regex_ok = (depth > 0 ? close_regex[depth--] : 1)
            if (mode == "vite" && regex_ok) vite_statement_end[nt] = 1
            statement = (c == ")" || regex_ok)
          } else {
            if (c == ";") { delete asi_decl[depth]; delete signature_angles[depth] }
            # Class methods can be bodyless. Their return annotation ends on
            # the next field initializer or signature, or opens a method body.
            if (c == ":" && previous == ")" && closed_params && !class_body[depth] && !body[depth]) body[depth] = 1
            # Commas and defaults inside a generic signature do not terminate it.
            if (c == ";" || (c ~ /^[:,=]$/ && previous ~ /^(function|class|interface|enum|namespace)$/))
              delete body[depth]
            regex_ok = (c ~ /^[=(\[{,:;!&|?+\-*%~^<>\/]$/ || c ~ /^(=>|<=|>=)$/)
            if ((c == ">" && type_close && !need_paren) || non_null) regex_ok = 0
            statement = (c == ";" || c == "=>" || statement_colon)
          }
          # A generic function type or ambient signature still needs its parameter list.
          # A completed reference such as Record<K, V> can end the declaration here.
          if (c == "<" && asi_decl[depth] && (signature_angles[depth] ||
              previous ~ /^(=|=>|:|\?|\||&|extends|new|signature-name)$/)) signature_angles[depth]++
          if (c == ">" && signature_angles[depth] && --signature_angles[depth] == 0) previous = "type-parameters"
          else if (statement_colon) previous = "statement-colon"
          else if (decorator_end || (c == ")" && closed_decorator)) previous = "decorator"
          else if (c == "." && previous == "decorator") previous = "decorator-dot"
          else previous = (c == "=" && previous == "import-name" ? "import-equals" : c)
          method_name = method_end
          control = label = 0
        }
        if (q != "" && !join_lines) { q = ""; literal_end() }
        # Keep an unescaped newline inside its path segment in the line-oriented output.
        if (sp && template_mode[sp] == "text" && !dynamic[sp] && !join_lines)
          template_text[sp] = template_text[sp] "\n"
      }
      END { if (mode == "vite") vite_aliases() }
    ' "$2"
  }

fi

if [ -d web ]; then
  # Vite resolve.alias values: unified lexer tracking block comments, multi-line template
  # literals (with `${...}` expressions), regex literals, and balanced `alias:` objects.
  matching_files '^web/.*vite\.config\.[A-Za-z]+$'
  while IFS= read -r file; do
    [ -n "$file" ] || continue
    file_dir="$(dirname "$file")"
    web_js_paths vite "$file" > "$TMP/web_rows"
    while IFS=$'\t' read -r lineno value; do
      [ -n "${value:-}" ] || continue
      printf -v value '%b' "$value"
      web_check_relative "$file" "$lineno" "$value" "$ROOT_ABS/$file_dir" "Vite alias"
    done < "$TMP/web_rows"
  done < "$TMP/matches"

  # Relative import/export-from/require specifiers; unified lexer tracking comments,
  # multi-line template `${...}` expressions, and regex literals `/.../`.
  matching_files '^web/.*\.(ts|tsx|js|jsx|mjs|cjs|mts|cts|vue|svelte)$'
  while IFS= read -r file; do
    [ -n "$file" ] || continue
    file_dir="$(dirname "$file")"
    web_js_paths imports "$file" > "$TMP/web_rows"
    while IFS=$'\t' read -r lineno spec; do
      [ -n "${spec:-}" ] || continue
      printf -v spec '%b' "$spec"
      case "$spec" in
        /*|.|..|./*|../*) ;;
        *) continue ;;
      esac
      web_check_relative "$file" "$lineno" "$spec" "$ROOT_ABS/$file_dir" "import specifier"
    done < "$TMP/web_rows"
  done < "$TMP/matches"
  # Include development edges: an otherwise legal tooling dependency can close a cycle.
  LC_ALL=C awk -F "\t" '
    function visit(node,    i, dest) {
      state[node] = 1
      for (i = 1; i <= degree[node]; i++) {
        dest = edge[node,i]
        if (state[dest] == 1) print site[node,i] ": package cycle through " node " -> " dest
        else if (!state[dest]) visit(dest)
      }
      state[node] = 2
    }
    { i = ++degree[$1]; edge[$1,i] = $2; site[$1,i] = $3; nodes[$1] = 1 }
    END { for (node in nodes) if (!state[node]) visit(node) }
  ' "$TMP/web_graph" > "$TMP/web_cycles"
  while IFS= read -r message; do
    violation "$message"
  done < "$TMP/web_cycles"
fi

# ----------------------------------------------------------- Apple packages ----
# [dependency_flow.edges] swift-sdk -> rust-sdk is artefact-only: the package consumes the built
# XCFramework and the generated bindings, never a source path. The package-level checker reads
# Package.swift through `swift package dump-package` and fails an edge the target table does not
# allow; this loop fails a text reference to another workspace from an Apple file, and the C
# include scan above fails an include from ios/swift-sdk/ into rust-sdk. A quoted C include
# that scan resolved beside the including header is package-local and is skipped here. A line
# is a comment only by its own language's marker: // in .swift, .c and .h (where a # line is a directive such as
# #include), # in .toml, .py and .sh. The grep reads bytes (-a, C locale), so a NUL byte or a
# byte that is not UTF-8 never turns a match into a silent binary-file skip.
if [ -f "ios/swift-sdk/Scripts/check_boundaries.py" ] && is_tracked "ios/swift-sdk/Scripts/check_boundaries.py"; then
  if ! python3 ios/swift-sdk/Scripts/check_boundaries.py; then
    violation "ios/swift-sdk/Scripts/check_boundaries.py failed (swift-sdk package graph)"
  fi
elif [ -f ios/swift-sdk/Package.swift ] && is_tracked ios/swift-sdk/Package.swift; then
  violation "ios/swift-sdk/Package.swift requires a tracked Swift SDK graph checker at ios/swift-sdk/Scripts/check_boundaries.py"
fi

# Resolve literal SwiftPM path arguments against their manifest directory.
# Package roots can be absent in a partial checkout. Use the registry rather
# than filesystem existence or a list of sibling names.
swiftpm_path_edges() {
  local file="$1" src dst path lineno resolved
  src="$(target_for_path "$file")"
  LC_ALL=C awk '
    {
      text = $0
      while (length(text)) {
        if (depth) found = match(text, /\/\*|\*\//)
        else found = match(text, /\/\/|\/\*|"([^"\\]|\\.)*"|[[:alnum:]_]+|[^[:space:]]/)
        if (!found) break
        token = substr(text, RSTART, RLENGTH)
        text = substr(text, RSTART + RLENGTH)
        if (token == "/*") { depth++; continue }
        if (token == "*/") { depth--; continue }
        if (token == "//") break
        if (label == "path" && prev == ":" && token ~ /^"/)
          print FNR "\t" substr(token, 2, length(token)-2)
        label = prev
        prev = token
      }
    }
  ' "./$file" > "$TMP/swiftpm_paths"
  while IFS=$'\t' read -r lineno path; do
    case "$path" in
      /*) resolved="$(normalize_path "$path")" ;;
      *../*) resolved="$(normalize_path "$ROOT_ABS/${file%/*}/$path")" ;;
      *) continue ;;
    esac
    [[ "$resolved" == "$ROOT_ABS/"* ]] || continue
    dst="$(target_for_path "${resolved#"$ROOT_ABS"/}")"
    [[ -n "$dst" && "$dst" != "$src" ]] || continue
    # The SDK's own Rust and contract edges are built artefacts only.
    if [[ "$dst" == swift-sdk ]] && edge_allowed "$src" "$dst"; then continue; fi
    # The general Apple source scan already diagnoses these lines.
    if grep -q "^$lineno:" "$TMP/ios_refs"; then continue; fi
    violation "$file:$lineno: SwiftPM path '$path' reaches another workspace ($src -> $dst)"
  done < "$TMP/swiftpm_paths"
}

utf8_bom="$(printf '\357\273\277')"
matching_files '^(ios|macos/macos-app)/.*\.(swift|c|h|toml|py|sh)$'
while IFS= read -r file; do
  [ -n "$file" ] || continue
  [ -f "$file" ] || continue
  case "$file" in
    *.swift|*.c|*.h) comment_marker="//" ;;
    *) comment_marker="#" ;;
  esac
  platform="ios"
  forbidden="backend|contracts|sdk|workers|runtime|wasm|ts-sdk|web|android|graphics|desktop"
  case "$file" in
    macos/macos-app/*) platform="macos"; forbidden="$forbidden|c|swift-app|watchos-app" ;;
    ios/watchos-app/*) forbidden="$forbidden|swift-sdk|swift-app" ;;
    ios/swift-sdk/*) forbidden="$forbidden|c" ;;
  esac
  LC_ALL=C grep -a -nE "\\.\\./(\\./|/)*($forbidden)([^A-Za-z0-9_.-]|$)|(^|[^A-Za-z0-9_.-])(backend/|(contracts|sdk)/crates)" \
    "./$file" > "$TMP/ios_refs" || [ "$?" -eq 1 ]
  while IFS=: read -r lineno line; do
    [ -n "$lineno" ] || continue
    # A UTF-8 byte order mark can open only the first line.
    [ "$lineno" != 1 ] || line="${line#"$utf8_bom"}"
    trimmed="${line#"${line%%[![:space:]]*}"}"
    case "$trimmed" in
      "$comment_marker"*) continue ;;
    esac
    # A quoted C include that clang resolves beside the including header is a package-local
    # file, not a cross-workspace reference; the C include scan resolved and recorded it.
    if [ "$comment_marker" = "//" ] &&
       LC_ALL=C grep -Fxq -- "$file:$lineno" "$TMP/c_local_includes"; then
      continue
    fi
    violation "$file:$lineno: an $platform file reaches another workspace" \
      "(the swift-sdk edge is artefact-only: [dependency_flow.edges])"
  done < "$TMP/ios_refs"
  if [[ "$file" == */Package.swift ]]; then swiftpm_path_edges "$file"; fi
done < "$TMP/matches"

# -------------------------------------------- ts-sdk & wasm/worker (S-71/S-72) ----
# Enforces strict 4-layer Hexagonal DDD, zero source escapes, acyclic wasm -> ts-sdk ban, and
# zero-DOM Worker isolation for typescript-sdk (ts-sdk/) and wasm-runtime (wasm/worker/).
# Resolve existing links component by component before walking "..". Missing
# suffixes are legal for packages built later. BSD readlink has no -f.
manifest_local_path() {
  local rest="$1" path="" part dest links=0
  while [ -n "$rest" ]; do
    part="${rest%%/*}"
    if [[ "$rest" == */* ]]; then rest="${rest#*/}"; else rest=""; fi
    case "$part" in
      ""|.) continue ;;
      ..) path="${path%/*}"; continue ;;
    esac
    if [ -L "$path/$part" ]; then
      links=$((links + 1))
      [ "$links" -le 40 ] || return 1
      dest="$(readlink "$path/$part")" || return 1
      if [[ "$dest" == /* ]]; then path=""; fi
      rest="$dest/$rest"
    else
      path="$path/$part"
    fi
  done
  printf '%s\n' "${path:-/}"
}

# Resolve the declared package name as well as the conventional SDK names,
# including subpath imports and npm/workspace package aliases.
worker_sdk_reference() {
  local ref="$1"
  if [[ "$ref" =~ ^((@[^/]+/)?[^@/]+)($|@|/) ]]; then
    local pkg="${BASH_REMATCH[1]}"
    case "$pkg" in
      sdk|*/sdk|ts-sdk|*/ts-sdk|typescript-sdk|*/typescript-sdk) return 0 ;;
    esac
    LC_ALL=C grep -Fxq -- "$pkg" "$TMP/ts_sdk_names" && return 0
  fi
  return 1
}

matching_files '^(ts-sdk|wasm/worker)/(.*/)?package\.json$'
: > "$TMP/ts_sdk_names"
while IFS= read -r file; do
  [[ "$file" == ts-sdk/* ]] || continue
  web_json_values name "$file" >> "$TMP/ts_sdk_names" || {
    [ "$?" -eq 3 ] || exit 2
    violation "$file: duplicate top-level name property (S-71)"
  }
done < "$TMP/matches"

while IFS= read -r file; do
  web_json_values deps "$file" > "$TMP/sdk_deps"
  while IFS=$'\t' read -r lineno name spec section; do
    case "$section" in
      dependencies|peerDependencies|devDependencies|optionalDependencies) ;;
      *) continue ;;
    esac
    printf -v spec '%b' "$spec"
    local_path=""
    case "$spec" in
      file:*|link:*|workspace:./*|workspace:../*) local_path="${spec#*:}" ;;
      .|..|./*|../*|/*|'~/'*) local_path="$spec" ;;
    esac
    target=""
    if [ -n "$local_path" ]; then
      case "$local_path" in
        /*) ;;
        '~/'*) local_path="${HOME:-}/${local_path#*/}" ;;
        *) local_path="$ROOT_ABS/${file%/*}/$local_path" ;;
      esac
      if ! target="$(manifest_local_path "$local_path")" ||
          [[ "$target" != "$ROOT_ABS" && "$target" != "$ROOT_ABS/"* ]]; then
        violation "$file:$lineno: manifest dependency '$name' resolves outside the repo or through an invalid link (S-71/S-72)"
        continue
      fi
    fi
    if [[ "$file" == wasm/worker/* ]] && {
      worker_sdk_reference "$name" ||
      { [[ "$spec" == npm:* || "$spec" == workspace:* ]] && worker_sdk_reference "${spec#*:}"; } ||
      [[ "$target" == "$ROOT_ABS/ts-sdk" || "$target" == "$ROOT_ABS/ts-sdk/"* ]];
    }; then
      violation "$file:$lineno: wasm-runtime cannot depend on typescript-sdk (manifest dependency '$name', acyclic S-72)"
    fi
  done < "$TMP/sdk_deps"
done < "$TMP/matches"

# Classify an emitted .js import and the corresponding .ts source identically.
ts_layer() {
  if [[ "$1" =~ ^ts-sdk/src/(modules|shared)/[^/]+/(domain|application|infrastructure|api)(/|$) ]]; then
    printf '%s' "${BASH_REMATCH[2]}"
  elif [[ "$1" == ts-sdk/src/kernel || "$1" == ts-sdk/src/kernel/* ]]; then
    printf 'kernel'
  elif [[ "$1" =~ ^wasm/worker/src/(domain|application|infrastructure|presentation)(/|$) ]]; then
    printf '%s' "${BASH_REMATCH[1]}"
  elif [[ "$1" =~ ^(wasm/worker|ts-sdk)/src/(composition(/|$)|index(\.[cm]?[tj]s)?$) ]]; then
    printf 'composition'
  fi
}

check_ts_edge() {
  local file="$1" lineno="$2" spec="$3" target="$4" src dst
  src="$(ts_layer "$file")"
  dst="$(ts_layer "$target")"
  case "$src:$dst" in
    # The public kernel types are imported directly by all SDK layers.
    *:kernel) return 0 ;;
    :*|*:|composition:*|domain:domain) ;;
    api:api|application:application)
      # Preserve intra-module imports, including each category's own barrel.
      if [[ "$file" =~ ^(ts-sdk/src/(modules|shared)/[^/]+)/ &&
            "$target/" != "${BASH_REMATCH[1]}/"* &&
            "$target/" != ts-sdk/src/shared/common/api/* &&
            "$target/" != ts-sdk/src/shared/core/application/* ]]; then
        violation "$file:$lineno: forbidden S-71 cross-module layer edge $src -> $dst via '$spec'"
        return
      fi ;;
    kernel:*|*:composition|domain:*|application:infrastructure|application:api|application:presentation|\
    infrastructure:api|infrastructure:presentation|api:domain|api:infrastructure|\
    presentation:domain|presentation:infrastructure)
      violation "$file:$lineno: forbidden S-68/S-71/S-72 layer edge $src -> $dst via '$spec'"
      return ;;
  esac
  # Each SDK category exposes an index. Its own barrel and adjacent helpers
  # may name leaf files, consumers outside that directory must use the barrel.
  if [[ "$target" == ts-sdk/src/* && "$dst" != "" && "$dst" != composition &&
        "${file%/*}" != "${target%/*}" && "${target##*/}" != index &&
        ! "${target##*/}" =~ ^index\.[cm]?[tj]sx?$ && ! -d "$target" ]]; then
    violation "$file:$lineno: deep internal import '$spec' bypasses index.ts barrel (S-71)"
  fi
}

# Use the same token stream as web/ so a line break after "from" and a
# comment between tokens cannot change an import or introduce a DOM global.
matching_files '^(ts-sdk|wasm/worker)/src/.*\.(ts|tsx|mts|cts|js|jsx|cjs|mjs)$'
while IFS= read -r file; do
  [ -f "$file" ] || continue
  case "$file" in
    wasm/worker/*) mode=worker; scope=wasm/worker; rule=S-72 ;;
    *) mode=imports; scope=ts-sdk; rule=S-71 ;;
  esac
  web_js_paths "$mode" "$file" > "$TMP/sdk_tokens"
  while IFS=$'\t' read -r lineno spec kind; do
    if [ "$kind" = dom ]; then
      violation "$file:$lineno: DOM global forbidden in wasm/worker/src (S-72 worker-isolation)"
      continue
    fi
    printf -v spec '%b' "$spec"
    if [ "$mode" = worker ] && worker_sdk_reference "$spec"; then
      violation "$file:$lineno: wasm-runtime cannot depend on typescript-sdk ('$spec', acyclic S-72)"
    fi
    case "$spec" in
      /*) target="$spec" ;;
      .|..|./*|../*) target="$ROOT_ABS/${file%/*}/$spec" ;;
      *) continue ;;
    esac
    if ! target="$(manifest_local_path "$target")"; then
      violation "$file:$lineno: unresolved symbolic link in import '$spec' ($rule)"
      continue
    fi
    if [[ "$mode" == worker && "$target" == "$ROOT_ABS/ts-sdk/"* ]]; then
      violation "$file:$lineno: wasm-runtime cannot depend on typescript-sdk ('$spec', acyclic S-72)"
      continue
    fi
    if [[ "$target" != "$ROOT_ABS/$scope/"* ]]; then
      violation "$file:$lineno: $scope import '$spec' escapes $scope/ ($rule)"
      continue
    fi
    target="${target#"$ROOT_ABS"/}"
    check_ts_edge "$file" "$lineno" "$spec" "$target"
  done < "$TMP/sdk_tokens"
done < "$TMP/matches"

if [ -f "wasm/worker/tsconfig.worker.json" ] && is_tracked "wasm/worker/tsconfig.worker.json"; then
  if LC_ALL=C grep -qiE '"DOM(\.Iterable)?"' "wasm/worker/tsconfig.worker.json"; then
    violation "wasm/worker/tsconfig.worker.json: \"DOM\" lib is forbidden in Worker tsconfig (S-72 worker-isolation)"
  fi
fi

# CMake checks are lexical. Inspect literal target_link_libraries calls using the
# documented {module}_{layer} convention, without evaluating CMake, aliases,
# generator expressions or variables. Skip comments and bracket arguments.
matching_files '^(c|cpp)-(backend|sdk|runtime)/(.*/)?CMakeLists\.txt$'
while IFS= read -r file; do
  [ -f "$file" ] || continue
  LC_ALL=C awk '
    function token(value) {
      if (!link || value == "") return
      if (!have_src) { src = value; have_src = 1 }
      else if (src ~ /^[a-zA-Z0-9_-]+$/ && value ~ /^[a-zA-Z0-9_:-]+$/ && value !~ /^(PUBLIC|PRIVATE|INTERFACE)$/)
        print FNR "\t" src "\t" value
    }
    {
      rest = $0
      while (length(rest)) {
        if (bracket != "") {
          pos = index(rest, bracket)
          if (!pos) break
          rest = substr(rest, pos + length(bracket))
          bracket = ""
        } else if (match(rest, /^#?\[=*\[/)) {
          if (substr(rest,1,1) != "#") token("?")
          bracket = substr(rest, 1, RLENGTH)
          rest = substr(rest, RLENGTH + 1)
          sub(/^#/, "", bracket)
          gsub(/\[/, "]", bracket)
        } else if (rest ~ /^#/) break
        else if (match(rest, /^[[:space:]]+/)) rest = substr(rest, RLENGTH + 1)
        else if (match(rest, /^"([^"\\]|\\.)*"/)) {
          quoted = substr(rest, 2, RLENGTH - 2)
          rest = substr(rest, RLENGTH + 1)
          token(quoted)
        } else if (match(rest, /^[^[:space:]()#"]+/)) {
          word = substr(rest, 1, RLENGTH)
          rest = substr(rest, RLENGTH + 1)
          if (depth == 0) command = tolower(word)
          else if (depth == 1) token(word)
        } else {
          c = substr(rest, 1, 1)
          rest = substr(rest, 2)
          if (c == "(" && depth++ == 0) {
            link = (command == "target_link_libraries")
            have_src = 0
          } else if (c == ")" && depth > 0 && --depth == 0) {
            link = 0
            command = ""
          }
        }
      }
    }
  ' "./$file" > "$TMP/native_links"
  while IFS=$'\t' read -r line src name; do
    target="${file%%/*}"
    layer="${src##*_}"
    case "$layer" in
      domain|application|infrastructure|presentation|api) ;;
      *) layer="" ;;
    esac
    from="${src%_*}"
    from="${from/#shared_/shared/}"
    case "$name" in
      shared_api_presentation|shared-api-presentation)
        native_owner "$file:$line" "$target" "$from" "$layer" "$name" ;;
      *_domain|*_application|*_infrastructure|*_presentation|*_api)
        if [[ -n "$layer" && "$name" != *::* ]]; then
          to="${name%_*}"
          native_edge "$file:$line" "$layer" "${name##*_}" "$name" "$from" "${to/#shared_/shared/}"
        fi ;;
      *) native_owner "$file:$line" "$target" "$from" "$layer" "$name" ;;
    esac
  done < "$TMP/native_links"
done < "$TMP/matches"

# ------------------------------------------------------ Python worker imports ----
# Use the same unlinked, tracked paths as the other scans. Only the production
# package participates. Never import the worker or add its source to sys.path.
matching_files '^workers/[^/]+/src/[^/]+/.*\.py$'
while IFS= read -r file; do
  package="${file#workers/}"
  package="${package%%/*}"
  [[ "$file" == "workers/$package/src/$package/"* ]] || continue
  # Attribution already reports missing files. Never open a pipe or directory.
  if [ -f "$file" ]; then
    printf '%s\n' "$file" >> "$TMP/worker_files"
  elif [ -e "$file" ]; then
    violation "$file: expected a regular Python worker source file"
  fi
done < "$TMP/matches"
if [ -s "$TMP/worker_files" ]; then
  python3 -I -S -B - "$TMP/worker_files" > "$TMP/worker_edges" <<'PY'
import ast
import os
import sys

# python-worker/design-rules/_cross_cutting/layer-dependencies.toml
forbidden = {
    "application": {"api", "infrastructure"},
    "infrastructure": {"api"},
    "api": {"infrastructure"},
    "constants": {"api"},
    "observability": {"api"},
}

# dependencies/external-dependencies.toml [allowed] and [banned].
# Trailing slashes denote directories. Empty tuples forbid production imports.
owners = {
    "httpx": ("infrastructure/http/http_client.py",),
    "anyio": ("infrastructure/http/http_client.py",),
    "idna": ("infrastructure/browser/playwright_renderer.py",),
    "fastapi": ("main.py", "api/routes/", "api/dependencies.py"),
    "starlette": ("api/dependencies.py",),
    "pydantic": ("api/schemas/", "infrastructure/config/settings.py"),
    "pydantic_settings": ("infrastructure/config/settings.py",),
    "uvicorn": (), "httpcore": (), "requests": (),
}


def imports(node, parents):
    if isinstance(node, ast.Import):
        return [alias.name for alias in node.names]
    if not isinstance(node, ast.ImportFrom) or node.level > len(parents):
        return []
    # One dot denotes the containing package. Only a from-import at the
    # worker root needs the imported names to identify its destination layer.
    base = parents[:len(parents) + 1 - node.level] if node.level else []
    if node.module:
        base += node.module.split(".")
    if base == parents[:1]:
        return [base[0] + "." + alias.name for alias in node.names]
    return [".".join(base)]


with open(sys.argv[1], "rb") as paths:
    for raw in paths:
        path = os.fsdecode(raw[:-1])
        parts = path.split("/")
        package, layer = parts[3:5]
        source = "/".join(parts[4:])
        parents = parts[3:-1]
        try:
            with open(path, "rb") as stream:
                tree = ast.parse(stream.read(), filename=path)
        except (SyntaxError, ValueError, OSError, RecursionError) as error:
            line = getattr(error, "lineno", None) or 1
            print(f"{path}:{line}: cannot parse Python worker source ({type(error).__name__})")
            continue
        for node in ast.walk(tree):
            for module in imports(node, parents):
                root, _, tail = module.partition(".")
                if root == package:
                    target = tail.partition(".")[0]
                    if target in forbidden.get(layer, ()):
                        print(f"{path}:{node.lineno}: forbidden Python worker layer edge {layer} -> {target}")
                elif root in owners and not any(
                    source.startswith(owner) if owner.endswith("/") else source == owner
                    for owner in owners[root]
                ):
                    allowed = ", ".join(owners[root]) or "no production owner"
                    print(f"{path}:{node.lineno}: forbidden Python worker import {root} ({allowed})")
PY
  while IFS= read -r msg; do
    violation "$msg"
  done < "$TMP/worker_edges"
fi

# ------------------------------------ goose-backend / goose-sdk / goose-runtime (S-81..S-83) ----
# Track the actual layer slot. A later directory called kernel or domain
# does not change the edge. Leading-dot imports are local to the source.
matching_files '^goose-(backend|sdk|runtime)/.*\.(goose|build)$'
while IFS= read -r file; do
  case "$file" in */build/*|*/out/*) continue ;; esac
  [ -f "$file" ] || continue
  printf '%s\n' "$file"
done < "$TMP/matches" > "$TMP/goose_files"
LC_ALL=C awk '
  function fail(line, message) { print file ":" line ": " message " (S-81..S-83)" }
  function layer(parts) {
    if (target == "goose-sdk" && parts[1] ~ /^(kernel|api)$/) return parts[1]
    if (parts[1] != "modules") return ""
    return parts[parts[2] == "shared" ? 4 : 3]
  }
  function goose_owner(parts) {
    if (parts[1] != "modules") return ""
    return parts[2] == "shared" ? "shared/" parts[3] : parts[2]
  }
  # Match the linked symbol, not a local alias. Ordinary first-party
  # helpers have no inferred third-party owner.
  function binding(name) {
    if (name ~ /^(gs_)?h2o_/) return "h2o"
    if (name ~ /^(PQ[a-z]|(gs_)?libpq_|gs_(open|close)_archive_pool$)/) return "pq"
    if (name ~ /^(gs_)?yyjson_/) return "yyjson"
    if (name ~ /^(sqlite3_|gs_host_store_)/) return "sqlite3"
    if (name ~ /^(uv_|gs_host_uv_)/) return "uv"
    if (name ~ /^curl_/ || target == "goose-sdk" && name ~ /_(http_fetch_resource_state|transport_probe)$/)
      return "curl"
    return ""
  }
  function library(name) {
    sub(/^.*[=\/]/, "", name)
    sub(/^lib/, "", name)
    sub(/(\.[0-9]+)*\.(so(\.[0-9]+)*|dylib|dll)$/, "", name)
    return name
  }
  function check_owner(lib, line,    expected) {
    if (target == "goose-backend") {
      if (lib == "pq") expected = "shared/db/infrastructure"
      if (lib == "h2o") expected = "shared/web/presentation"
      if (lib == "yyjson") {
        if (mod == "shared/json" && src ~ /^(infrastructure|presentation)$/) return
        expected = "shared/json/{infrastructure,presentation}"
      }
    } else {
      if (lib == "sqlite3") expected = "shared/storage/infrastructure"
      if (target == "goose-runtime" && lib ~ /^(uv|yyjson)$/) expected = "shared/gateway/infrastructure"
      if (target == "goose-sdk" && lib == "curl") expected = "shared/transport/infrastructure"
      if (target == "goose-sdk" && lib == "yyjson") expected = "shared/contracts/infrastructure"
    }
    if (expected != "" && mod "/" src != expected)
      fail(line, "Goose " lib " binding belongs in modules/" expected)
  }
  function edge(imp, ln,    dst, to, owner) {
    if (imp == "os" && !local_os[target]) {
      os_import[target] = 1
      own_os[file] = 1
      if (portable) fail(ln, "OS import forbidden in portable " target " " src)
      return
    }
    if (src && (target,imp) in composition) {
      fail(ln, "forbidden Goose import of composition root " imp " from " src)
      return
    }
    if (imp !~ /^modules\./) return
    split(imp, dst, /\./)
    to = layer(dst)
    owner = goose_owner(dst)
    if (src == "kernel")
      fail(ln, "goose-sdk/kernel must not import module " imp)
    else if (src == "domain" && to ~ /^(application|infrastructure|presentation|api)$/ ||
             src == "application" && to ~ /^(infrastructure|presentation|api)$/ ||
             src == "infrastructure" && to ~ /^(presentation|api)$/ ||
             src ~ /^(presentation|api)$/ && to ~ /^(domain|infrastructure)$/)
      fail(ln, "forbidden S-81/S-82/S-83 Goose layer edge " src " -> " to " via " imp)
    else if (mod != "" && mod != owner &&
             (dst[2] != "shared" ||
              target == "goose-sdk" && src == to &&
              (src == "api" && owner != "shared/common" ||
               src == "application" && owner != "shared/core")))
      fail(ln, "forbidden cross-module Goose import " mod " -> " owner " via " imp)
  }
  # Hexadecimal escapes can spell an identifier in a quoted Goose string.
  # Raw strings have no escapes. Keep only the identifier line in those.
  function literal(value,    hex, out, hi, lo) {
    if (!(links || foreign && (prev == "extern" || prev == "="))) return
    if (!raw) {
      hex = "0123456789abcdef"
      while (match(value, /\\x[[:xdigit:]][[:xdigit:]]/)) {
        hi = index(hex, tolower(substr(value, RSTART + 2, 1))) - 1
        lo = index(hex, tolower(substr(value, RSTART + 3, 1))) - 1
        out = out substr(value, 1, RSTART - 1) sprintf("%c", 16 * hi + lo)
        value = substr(value, RSTART + 4)
      }
      value = out value
    }
    if (links) check_owner(library(value), ln)
    else symbol = value
  }
  function token(t,    host, lib) {
    if (sidecar) {
      if (t == ";") links = 0
      else if (t ~ /^(c_libs|dylibs)(_(linux|macos|windows))?$/) links = 1
      return
    }
    if (start) {
      if (t == ";") { edge(imp, start); start = 0 }
      else imp = imp t
    } else if (t == "import") {
      start = ln
      imp = ""
    } else if (t == "extern") {
      if (pure) fail(ln, "extern FFI declaration forbidden in pure Goose " target " " src)
      else foreign = ln
    } else if (foreign || dynamic) {
      # extern fn F(...) [= "symbol"]; or extern "library" { fn F(...); }
      # The legacy extern "symbol" fn form also supplies an explicit name.
      if (t == "{") {
        dynamic = library(symbol)
        check_owner(dynamic, foreign)
        foreign = 0
        symbol = ""
      } else if (t == "}") dynamic = ""
      else if (t == "fn" && dynamic) foreign = ln
      else if (prev == "fn" && symbol == "") symbol = t
      else if (t == ";") {
        lib = binding(symbol)
        if (lib != dynamic) check_owner(lib, foreign)
        foreign = 0
        symbol = ""
      }
    # A program imports os once for all of its files. Check direct calls too.
    } else if (portable && t == "(" && !declaration) {
      host = prev ~ /^(thread_spawn|thread_spawn_contained|thread_wait|hardware_threads)$/
      if (host) fail(ln, "thread call " prev " forbidden in portable " target " " src)
      else if (prev ~ /^(file_exists|read_file|write_file|write_file_atomic|append_file|delete_file|rename_file|make_dir|is_dir|delete_dir|list_dir|time_ns|clock_ns|sleep_ms)$/) {
        call_file[++calls] = file
        call_target[calls] = target
        call_line[calls] = ln
        call_name[calls] = prev
      }
    }
    declaration = (prev == "fn" || prev == ".")
    prev = t
  }
  # Lex tokens, preserving the line where each statement begins. Goose
  # supports nested block comments and multi-line triple-quoted strings.
  function scan(s,    c, pos) {
    while (length(s)) {
      if (raw) {
        pos = index(s, "\"\"\"")
        if (!pos) {
          if (foreign || links) {
            raw_name = s
            sub(/^[[:space:]]*/, "", raw_name)
          }
          return
        }
        literal(raw_name != "" ? raw_name : substr(s, 1, pos - 1))
        s = substr(s, pos + 3)
        raw = 0
      } else if (depth) {
        if (!match(s, /\/\*|\*\//)) return
        depth += (substr(s, RSTART, 2) == "/*" ? 1 : -1)
        s = substr(s, RSTART + 2)
      } else if (s ~ /^\/\//) return
      else if (s ~ /^\/\*/) { depth++; s = substr(s, 3) }
      else if (s ~ /^"""/) { raw = 1; raw_name = ""; s = substr(s, 4) }
      else if (match(s, /^"([^"\\]|\\.)*"/)) {
        c = substr(s, 2, RLENGTH - 2)
        s = substr(s, RLENGTH + 1)
        literal(c)
      }
      else if (match(s, /^[[:space:]]+|^\047([^\047\\]|\\.)*\047/))
        s = substr(s, RLENGTH + 1)
      else {
        match(s, /^[[:alnum:]_]+|^./)
        c = substr(s, 1, RLENGTH)
        s = substr(s, RLENGTH + 1)
        token(c)
      }
    }
  }
  NR == FNR {
    if ($0 ~ /^goose-[^\/]+\/os\.goose$/) local_os[substr($0, 1, index($0, "/") - 1)] = 1
    if ($0 ~ /^goose-sdk\/sdk\.goose$/ ||
        $0 ~ /^goose-(backend|runtime)\/main\.goose$/ ||
        $0 ~ /^goose-backend\/src\/bootstrap\/.*\.goose$/ ||
        $0 ~ /^goose-runtime\/src\/(runtime|wiring\/.*)\.goose$/) {
      split($0, path, "/")
      entry = substr($0, length(path[1]) + 2)
      sub(/\.goose$/, "", entry)
      gsub(/\//, ".", entry)
      composition[path[1],entry] = 1
    }
    next
  }
  {
    file = $0
    target = substr(file, 1, index(file, "/") - 1)
    split(substr(file, length(target) + 2), path, "/")
    src = layer(path)
    if (!src && !/^goose-[^\/]+\/([^\/]+|src\/.*)\.(goose|build)$/) next
    mod = goose_owner(path)
    pure = src ~ /^(domain|application|kernel|api)$/ || (target == "goose-runtime" && src == "presentation")
    portable = pure && target != "goose-backend"
    sidecar = file ~ /\.build$/
    if (sidecar && pure) {
      fail(1, "C-interop .build sidecar forbidden in pure Goose " target " " src)
      next
    }
    # The root sidecar aggregates the registered owners at link time.
    if (sidecar && /^(goose-sdk\/sdk|goose-(backend|runtime)\/main)\.build$/) next
    depth = raw = start = ln = declaration = foreign = links = 0
    dynamic = symbol = prev = ""
    while ((status = getline text < file) > 0) { ln++; scan(text) }
    if (status < 0) exit 1
    close(file)
  }
  END {
    for (i = 1; i <= calls; i++) {
      file = call_file[i]
      if (os_import[call_target[i]] && !own_os[file])
        fail(call_line[i], "host call " call_name[i] " forbidden in portable Goose")
    }
  }
' "$TMP/goose_files" "$TMP/goose_files" > "$TMP/goose_edges"
while IFS= read -r msg; do
  [ -n "$msg" ] || continue
  violation "$msg"
done < "$TMP/goose_edges"

# --------------------------------------------------------------- verdict ----
if [ "$VIOLATIONS" -gt 0 ]; then
  printf 'check-boundaries: %d violation(s)\n' "$VIOLATIONS"
  exit 1
fi
printf 'check-boundaries: OK\n'
