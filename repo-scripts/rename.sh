#!/usr/bin/env bash
# scripts/rename.sh -- the project-identity scan and the rename entry point.
#
# --check is `just rename-check`: a case-insensitive grep -niF over the files git
# tracks for each distinct value of name, display_name, env_prefix and c_prefix
# in config/project.toml (and the two base URLs when set). Each occurrence is
# decided on its own: every allowed derived form of
# ${HACHI_STACK_ROOT:-.code-generation-config/stack}/_cross_target/design-rules/naming/project-identity.toml
# [enforcement] positions is deleted from the hit line in its allowed case, and
# the line passes only when the value is gone from what remains. A derived
# identifier of a position is allowed wherever it appears, comments included
# (L-140), while the bare product name in prose still fails. The whole line is
# the position only for a Cargo manifest name = line, a User-Agent line, the
# BASE_URL_PRODUCTION / BASE_URL_STAGING lines (in a Rust file also the lone string
# literal rustfmt moves below such a line) and the app_name resource line.
# Excluded: .code-generation-config/config/, .code-generation-config/hachi.toml,
# the config-root _blueprints/ (the three history files), the stack subtrees
# .code-generation-config/stack/{_blueprints,scripts,cli,skills}/, the product
# ledger .code-generation-config/product/DECISIONS.md (it records the identity
# values, L-01), and the repo-root CLAUDE.md, REASONIX.md, README.md, LICENSE,
# NOTICE, CONTRIBUTING.md, SECURITY.md and docs/assets/* (L-140).
# A tracked file that cannot be read stops the check with exit 2, since its
# content was never scanned. A tracked file with a NUL byte in its first 8 KiB is
# binary: its content is left out of the scan and counted in a warning on stderr,
# as in check_config.py. Every other file is read as text, so grep's own binary
# guess never drops it silently; the match folds ASCII case only, the same
# comparison the allowed positions use.
# An XML position (app_name, the CFBundle values, the AppxManifest DisplayName) is
# compared after XML unescaping, and app_name also after the Android resource escapes
# and whitespace rules, so a display name with & or an apostrophe passes in its
# correctly escaped form. An attribute may use either quote and spaces around =; the
# AppxManifest DisplayName is its element or a start-tag attribute, never element text
# or a comment. A config value is decoded as TOML reads it, escapes included.
# HACHI_STACK_ROOT overrides .code-generation-config/stack for reading the stack
# identity rules (relative paths are resolved against the caller's working
# directory before switching to the repository root).
#
# The fifteen [enforcement] positions decide the allowed patterns below; a target
# that writes a token into a new position adds that position to the config list
# first, then to this script. No flag prints the rewrite plan and exits non-zero:
# the config does not define how to recover the previous identity values or how
# to rewrite only the derived occurrences on a shared line, so an automatic
# rewrite is deliberately not attempted.
set -euo pipefail

ROOT="$(git rev-parse --show-toplevel 2>/dev/null)" || {
  printf 'rename.sh: not inside a git repository\n' >&2
  exit 2
}
# Resolve a relative HACHI_STACK_ROOT against the caller's original $PWD before
# cd "$ROOT" changes the working directory.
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
STACK="${STACK:-$CFG/stack}"
PROJECT_TOML="$CFG/config/project.toml"
IDENTITY_TOML="$STACK/_cross_target/design-rules/naming/project-identity.toml"
for file in "$PROJECT_TOML" "$IDENTITY_TOML"; do
  if [[ "$file" != /* ]]; then
    require_unlinked_path "$file"
  elif [[ "$file" == "$ROOT/"* ]]; then
    require_unlinked_path "${file#"$ROOT"/}"
  fi
  if [ ! -f "$file" ]; then
    printf 'rename.sh: missing config file: %s\n' "$file" >&2
    exit 2
  fi
done

usage() {
  printf 'usage: %s --check\n' "$0" >&2
}

# The string value of a key, decoded as TOML reads it: a basic string takes its
# escapes (\" \\ \b \t \n \f \r \e \xHH \uXXXX \UXXXXXXXX), a literal string none.
# The key is read from the [project] table when that table sets it, else from an
# [identity] table, else from a bare key before any table header. Keys under
# other tables never count. Table headers, dotted keys and inline tables give
# the same paths, and a value may use a triple-quoted string over several lines.
toml_value() {
  TOML_KEY="$2" perl -0777 -ne '
    sub decode_basic {
      my ($value) = @_;
      my %escape = (b => "\b", t => "\t", n => "\n", f => "\f", r => "\r", e => "\e", "\"" => "\"", "\\" => "\\");
      $value =~ s{\\(?:x([0-9A-Fa-f]{2})|u([0-9A-Fa-f]{4})|U([0-9A-Fa-f]{8})|(.))}{
        defined $4 ? ($escape{$4} // "\\$4") : do { my $char = chr(hex($1 // $2 // $3)); utf8::encode($char); $char }
      }ge;
      return $value;
    }
    sub parse_string {
      my ($text, $pos) = @_;
      my $len = length($text);
      my $three = substr($text, $pos, 3);
      if ($three eq "\"\"\"" || $three eq "\x27\x27\x27") {
        my $basic = ($three eq "\"\"\"") ? 1 : 0;
        my $qchar = substr($three, 0, 1);
        my $start = $pos + 3;
        $start++ if substr($text, $start, 1) eq "\n";
        my $i = $start;
        while ($i < $len) {
          my $c = substr($text, $i, 1);
          if ($basic && $c eq "\\") { $i += 2; next }
          if (substr($text, $i, 3) eq $three) {
            my $run = 0;
            $run++ while substr($text, $i + $run, 1) eq $qchar;
            my $content_end = $i;
            my $after = $i + 3;
            if ($run > 3 && $run <= 5) { $content_end = $i + $run - 3; $after = $i + $run }
            my $raw = substr($text, $start, $content_end - $start);
            if ($basic) {
              $raw =~ s/\\[ \t]*\n[ \t\n]*//g;
              return (decode_basic($raw), $after, 1);
            }
            return ($raw, $after, 1);
          }
          $i++;
        }
        return (undef, $pos, 0);
      }
      my $qchar = substr($text, $pos, 1);
      if ($qchar ne "\"" && $qchar ne "\x27") { return (undef, $pos, 0) }
      my $basic = ($qchar eq "\"") ? 1 : 0;
      my $i = $pos + 1;
      while ($i < $len) {
        my $c = substr($text, $i, 1);
        if ($c eq "\n") { return (undef, $pos, 0) }
        if ($basic && $c eq "\\") { $i += 2; next }
        if ($c eq $qchar) {
          my $raw = substr($text, $pos + 1, $i - $pos - 1);
          return ($basic ? decode_basic($raw) : $raw, $i + 1, 1);
        }
        $i++;
      }
      return (undef, $pos, 0);
    }
    sub skip_value {
      my ($text, $pos, $inline) = @_;
      my $len = length($text);
      my $depth = 0;
      my $i = $pos;
      while ($i < $len) {
        my $c = substr($text, $i, 1);
        if ($c eq "\"" || $c eq "\x27") {
          my ($value, $after, $ok) = parse_string($text, $i);
          $i = $ok ? $after : $i + 1;
          next;
        }
        if ($c eq "#") {
          my $nl = index($text, "\n", $i);
          return $len if $nl < 0;
          return $nl if $depth == 0;
          $i = $nl + 1;
          next;
        }
        return $i if $inline && $depth == 0 && ($c eq "," || $c eq "}");
        if ($c eq "[" || $c eq "{") { $depth++ }
        elsif ($c eq "]" || $c eq "}") { $depth-- if $depth > 0 }
        elsif ($c eq "\n" && $depth == 0) { return $i }
        $i++;
      }
      return $len;
    }
    sub parse_key {
      my ($text, $pos) = @_;
      my $len = length($text);
      my @parts;
      my $p = $pos;
      while (1) {
        $p++ while $p < $len && substr($text, $p, 1) =~ /[ \t]/;
        return (undef, $pos) if $p >= $len;
        my $c = substr($text, $p, 1);
        if ($c eq "\"" || $c eq "\x27") {
          my ($value, $after, $ok) = parse_string($text, $p);
          return (undef, $pos) unless $ok;
          push @parts, $value;
          $p = $after;
        } elsif (substr($text, $p) =~ /^([A-Za-z0-9_-]+)/) {
          push @parts, $1;
          $p += length($1);
        } else {
          return (undef, $pos);
        }
        $p++ while $p < $len && substr($text, $p, 1) =~ /[ \t]/;
        if ($p < $len && substr($text, $p, 1) eq ".") { $p++; next }
        last;
      }
      # Keep every component, including the empty key in [project.""].
      return (\@parts, $p);
    }
    sub identity_table {
      return @_ == 1 && ($_[0] eq "project" || $_[0] eq "identity");
    }
    my $wanted = $ENV{TOML_KEY};
    my $text = $_;
    # Normalize physical line endings before decoding any string escapes.
    $text =~ s/\r\n/\n/g;
    my $len = length($text);
    my @scope;
    my $is_array = 0;
    my $inline = 0;
    my %found;
    my $pos = 0;
    while ($pos < $len) {
      my $ch = substr($text, $pos, 1);
      if ($ch =~ /\s/) { $pos++; next }
      if ($ch eq "#") {
        my $nl = index($text, "\n", $pos);
        $pos = ($nl < 0) ? $len : $nl + 1;
        next;
      }
      if ($inline && ($ch eq "," || $ch eq "}")) {
        if ($ch eq "}") { @scope = (); $inline = 0 }
        $pos++;
        next;
      }
      if ($ch eq "[") {
        $is_array = (substr($text, $pos, 2) eq "[[") ? 1 : 0;
        my ($parts, $after) = parse_key($text, $pos + ($is_array ? 2 : 1));
        my $taken = 0;
        if (defined $parts) {
          my $p = $after;
          $p++ while $p < $len && substr($text, $p, 1) =~ /[ \t]/;
          my $close = $is_array ? "]]" : "]";
          if (substr($text, $p, length($close)) eq $close) {
            @scope = @$parts;
            $pos = $p + length($close);
            $taken = 1;
          }
        }
        $pos++ unless $taken;
        next;
      }
      my ($parts, $after_key) = parse_key($text, $pos);
      if (!defined $parts) { $pos++; next }
      my $p = $after_key;
      $p++ while $p < $len && substr($text, $p, 1) =~ /[ \t]/;
      if ($p >= $len || substr($text, $p, 1) ne "=") { $pos = $after_key; next }
      $p++;
      $p++ while $p < $len && substr($text, $p, 1) =~ /[ \t]/;
      my @path = (@scope, @$parts);
      my $vch = ($p < $len) ? substr($text, $p, 1) : "";
      # Only root identity tables need to be entered. Nested values are
      # skipped whole, including any commas or braces in their strings.
      if ($vch eq "{" && identity_table(@path)) {
        @scope = @path;
        $inline = 1;
        $pos = $p + 1;
        next;
      }
      if ($vch eq "\"" || $vch eq "\x27") {
        my ($value, $after, $ok) = parse_string($text, $p);
        if ($ok) {
          my $key_name = pop @path;
          if (!$is_array && $key_name eq $wanted && (!@path || identity_table(@path))) {
            $found{$path[0] // ""} //= $value;
          }
          $pos = $after;
          next;
        }
      }
      $pos = skip_value($text, $p, $inline);
    }
    for my $candidate ("project", "identity", "") {
      if (exists $found{$candidate}) { print $found{$candidate}; last }
    }
  ' "$1"
}

pascal_case() {
  printf '%s' "$1" | awk -F'[_-]' '{
    out = ""
    for (i = 1; i <= NF; i++) {
      if ($i != "") { out = out toupper(substr($i, 1, 1)) substr($i, 2) }
    }
    print out
  }'
}

# The allow rules of the old match_is_allowed helper live in the single perl
# pass below, so a hit costs no process of its own.

if [ "$#" -gt 1 ]; then
  usage
  exit 2
fi
case "${1:-}" in
  --check) ;;
  -h|--help)
    usage
    exit 0
    ;;
  '')
    cat <<'PLAN'
rename.sh: automatic rewrite is not implemented.
Why: project-identity.toml [enforcement] names the fifteen positions a rename may
rewrite, but after config/project.toml is edited it does not define how to
recover the previous identity values or how to rewrite only the derived
occurrence when a line also carries prose. Rewriting would risk editing
non-derived text, so this script refuses to guess.
A rename would rewrite only matches in [enforcement] positions 1-15:
  1 Cargo package/lib names (backend, core, graphics), Python worker dist name, UniFFI namespaces, the backend admin binary
  2 {PROJECT}_ environment keys and the iOS {PROJECT}_ build settings
  3 {c_prefix}_ symbols, {C_PREFIX}_ macros and {project}_core.h
  4 the Kotlin package root, namespace, applicationId and groupId
  5 plugin ids ({project}.{sdk,app,graphics.library,wear}.*), Maven artefact ids, resource prefix, files/{project}_sdk/
  6 {Project} identifiers and Theme.{Project}
  7 the User-Agent product tokens
  8 the literal base-URL hosts
  9 the app_name string resource, browser extension extName/extShortName & store listing title, and Apple Info.plist CFBundleDisplayName / CFBundleName
  10 the pnpm package scope @{project}/, workspace packages, {project}-web/<version>, {project}-extension/<version> and VITE_{PROJECT}_*
  11 the route and route-certificate domain-separation prefixes
  12 the Swift project, workspace, plan, entitlements and release artefact names, the scheme name and the xcodebuild arguments
  13 the browser extension identifiers ({extension_id}, {project}@{project_package}, {safari_bundle_id})
  14 the desktop shell identifiers ({project}-desktop, {project}-desktop-tests, {project}.desktop, {project}/desktop, the {project}.desktop.{instance,lock,sock} single-instance names) and {display_name} sites (Tauri.toml productName/title, AppxManifest.xml DisplayName, NSIS APP_NAME/APP_MUTEX/INSTALL_DIR, window/tray/notification labels)
  15 the watchOS companion identifiers ({Project}Watch.*, {project}-watch, xcodebuild watch arguments)
It would then run scripts/rename.sh --check.
No files were changed.
PLAN
    exit 2
    ;;
  *)
    usage
    exit 2
    ;;
esac

NAME="$(toml_value "$PROJECT_TOML" name)"
DISPLAY_NAME="$(toml_value "$PROJECT_TOML" display_name)"
ENV_PREFIX="$(toml_value "$PROJECT_TOML" env_prefix)"
C_PREFIX="$(toml_value "$PROJECT_TOML" c_prefix)"
KOTLIN_PACKAGE="$(toml_value "$PROJECT_TOML" kotlin_base_package)"
url_host() {
  local u="$1"
  [ -n "$u" ] || return 0
  u="${u#*://}"
  u="${u%%/*}"
  u="${u%%\?*}"
  u="${u%%\#*}"
  u="${u##*@}"
  # A multiline TOML string can retain indentation before the closing quotes.
  u="${u#"${u%%[![:space:]]*}"}"
  u="${u%"${u##*[![:space:]]}"}"
  case "$u" in
    \[*\]*) u="${u#\[}"; u="${u%%\]*}" ;;
    *) u="${u%%:*}" ;;
  esac
  printf '%s' "$u"
}

BASE_URL_PRODUCTION="$(toml_value "$PROJECT_TOML" base_url_production)"
BASE_URL_STAGING="$(toml_value "$PROJECT_TOML" base_url_staging)"
BASE_URL_PRODUCTION_HOST="$(url_host "$BASE_URL_PRODUCTION")"
BASE_URL_STAGING_HOST="$(url_host "$BASE_URL_STAGING")"
PROJECT_PASCAL="$(pascal_case "$NAME")"
# Position 12's Swift module names, derived as the tokens define them: {swift_module_prefix}
# is {Project}Sdk, and the Clang core module is {Project}CoreFFI.
SWIFT_MODULE_PREFIX="${PROJECT_PASCAL}Sdk"
SWIFT_CORE_PREFIX="${PROJECT_PASCAL}Core"
KOTLIN_PACKAGE_PATH="$(printf '%s' "$KOTLIN_PACKAGE" | tr '.' '/')"

if [ -z "$NAME" ] || [ -z "$DISPLAY_NAME" ] || [ -z "$ENV_PREFIX" ] || [ -z "$C_PREFIX" ]; then
  printf 'rename.sh: config/project.toml must set name, display_name, env_prefix and c_prefix\n' >&2
  exit 2
fi

TMP="$(mktemp -d "${TMPDIR:-/tmp}/rename-check.XXXXXX")"
trap 'rm -rf "$TMP"' EXIT
# A trapped signal would only run the cleanup and let the scan go on without its lists,
# ending in a false OK, so remove the folder, then end with the same signal.
for signal in HUP INT TERM; do
  trap 'rm -rf "$TMP"; trap - '"$signal"' EXIT; kill -'"$signal"' $$' "$signal"
done

add_value() {
  if [ -n "$1" ]; then
    printf '%s\n' "$1" >> "$TMP/values.raw"
  fi
}
: > "$TMP/values.raw"
add_value "$NAME"
add_value "$DISPLAY_NAME"
add_value "$ENV_PREFIX"
add_value "$C_PREFIX"
add_value "$BASE_URL_PRODUCTION_HOST"
add_value "$BASE_URL_STAGING_HOST"
awk '/[^[:space:]]/ && !seen[tolower($0)]++' "$TMP/values.raw" > "$TMP/values"

# Build the filtered tracked-file list once, NUL-separated so xargs keeps paths intact.
# The list is read from a file, so a git failure (an unreadable index) stops the
# check instead of passing an empty scan.
if ! git ls-files -z > "$TMP/tracked.z"; then
  printf 'rename.sh: git ls-files failed\n' >&2
  exit 2
fi
: > "$TMP/files.z"
while IFS= read -r -d '' file; do
  require_unlinked_path "$file"
  # Apply the same exclusions to both spellings, even when both trees exist.
  case "${file/#.code-generation-config\//.hachi/}" in
    ".hachi"/config/*|".hachi"/hachi.toml|".hachi"/contracts.toml|contracts.lock.json|".hachi"/_blueprints/*|".hachi"/stack/_blueprints/*|".hachi"/stack/scripts/*|".hachi"/stack/cli/*|".hachi"/stack/skills/*|".hachi"/product/DECISIONS.md|CLAUDE.md|REASONIX.md|README.md|LICENSE|NOTICE|CONTRIBUTING.md|SECURITY.md|docs/assets/*)
      continue
      ;;
  esac
  if [ ! -f "$file" ]; then
    printf 'rename.sh: cannot read tracked file %s: missing or not a regular file\n' "${file//$'\n'/\\n}" >&2
    exit 2
  fi
  # Generated UniFFI bindings (L-147, S-2): derived from the namespace by construction, rewritten
  # by `just export-bindings` or `just export-bindings-swift` on a rename and covered by
  # `just check-drift`; never scanned by hand. The generated C headers and modulemap are the same
  # kind: the uniffi namespace derives every symbol from the project name. The target's shim.c is
  # hand-written and stays in the scan.
  case "$file" in
    android/sdk/shared/ffi/infrastructure/src/main/kotlin/*.kt)
      if header=$(head -n 1 "$file") &&
         grep -qE '^[[:space:]]*//.*autogenerated by some hot garbage in the `uniffi` crate' <<<"$header"; then
        continue
      fi
      ;;
    ios/swift-sdk/Sources/"$SWIFT_MODULE_PREFIX"FFI*/*.swift|ios/swift-sdk/Sources/"$SWIFT_MODULE_PREFIX"SharedFFIInfrastructure/*.swift)
      # The formatter marker is the first line of a generated file, so the generator's own
      # banner is the first or second line; check both without reading the whole bindings.
      if header=$(head -n 2 "$file") &&
         grep -qE '^[[:space:]]*//.*autogenerated by some hot garbage in the `uniffi` crate' <<<"$header"; then
        continue
      fi
      ;;
    ios/swift-sdk/Sources/"$SWIFT_CORE_PREFIX"FFI/include/*.h|ios/swift-sdk/Sources/"$SWIFT_CORE_PREFIX"FFI/include/*.modulemap)
      continue
      ;;
    # The swift-api-digester baselines are generated too: they hold mangled symbol names
    # (a length prefix glued to the module name), are rewritten by `Scripts/api_baseline.sh --write` after a rename and
    # are compared by `just check-drift`.
    ios/swift-sdk/api/*.json)
      continue
      ;;
  esac
  printf '%s\0' "$file" >> "$TMP/files.z"
done < "$TMP/tracked.z"

# Leave binary files out of the content scan and count them for the warning below. A
# tracked file that cannot be read stops the check (exit 2): its content was never scanned.
BINARY_FILES="$(perl -e '
  use strict;
  use warnings;
  my ($list, $text) = @ARGV;
  local $/ = "\0";
  open my $in, "<", $list or die "rename.sh: cannot read $list: $!\n";
  open my $out, ">", $text or die "rename.sh: cannot write $text: $!\n";
  my ($binary, $unreadable) = (0, 0);
  while (my $file = <$in>) {
    chomp $file;
    my $head = "";
    my $fh;
    unless (open($fh, "<:raw", $file) && defined read($fh, $head, 8192)) {
      (my $shown = $file) =~ s/\n/\\n/g;
      print STDERR "rename.sh: cannot read tracked file $shown: $!\n";
      $unreadable++;
      next;
    }
    close $fh;
    if (index($head, "\0") >= 0) {
      $binary++;
    } else {
      # A ./ prefix keeps grep from reading a file named - as standard input.
      print $out "./$file\0";
    }
  }
  close $out or die "rename.sh: cannot write $text: $!\n";
  exit 2 if $unreadable;
  print $binary;
' "$TMP/files.z" "$TMP/text.z")"

TOTAL=0
if [ -s "$TMP/text.z" ]; then
  index=0
  while IFS= read -r value; do
    [ -n "$value" ] || continue
    index=$((index + 1))
    : > "$TMP/hits.$index"
    # One grep -aHniF per value over every text file; xargs batches only to fit ARG_MAX.
    # The C locale folds ASCII case only, as the perl checks below do, and still reads a
    # line with invalid UTF-8 (BSD grep -i skips such a line in a UTF-8 locale).
    # --null ends each file name with a NUL, so a colon in a name cannot split a hit.
    # grep exits 1 for a batch without a match, and xargs then exits 1 (BSD) or 123 (GNU);
    # any message on stderr, or another status, is a read error and stops the check.
    status=0
    LC_ALL=C xargs -0 grep -aHniF --null -- "$value" < "$TMP/text.z" > "$TMP/hits.$index" 2> "$TMP/grep.err" ||
      status=$?
    if [ -s "$TMP/grep.err" ] || { [ "$status" -ne 0 ] && [ "$status" -ne 1 ] && [ "$status" -ne 123 ]; }; then
      sed 's/^/rename.sh: /' "$TMP/grep.err" >&2
      printf 'rename.sh: the content scan failed (status %s)\n' "$status" >&2
      exit 2
    fi
  done < "$TMP/values"

  # One perl pass over every hits file applies the old helpers in the same order:
  # the whole-line positions first, then remove_allowed_forms and a final check
  # that the value is gone from the remainder. No hit starts a process of its own.
  RENAME_PROJECT="$NAME" \
  RENAME_DISPLAY_NAME="$DISPLAY_NAME" \
  RENAME_ENV_PREFIX="$ENV_PREFIX" \
  RENAME_C_PREFIX="$C_PREFIX" \
  RENAME_PASCAL="$PROJECT_PASCAL" \
  RENAME_KOTLIN_PACKAGE="$KOTLIN_PACKAGE" \
  RENAME_KOTLIN_PACKAGE_PATH="$KOTLIN_PACKAGE_PATH" \
  RENAME_BASE_URL_PRODUCTION="$BASE_URL_PRODUCTION_HOST" \
  RENAME_BASE_URL_STAGING="$BASE_URL_STAGING_HOST" \
  RENAME_TMP="$TMP" \
  RENAME_ROOT="$ROOT" \
  RENAME_DEBUG="${RENAME_CHECK_DEBUG:-}" \
  perl -e '
    use strict;
    use warnings;

    my $project = $ENV{RENAME_PROJECT};
    my $display_name = $ENV{RENAME_DISPLAY_NAME};
    my $env_prefix = $ENV{RENAME_ENV_PREFIX};
    my $c_prefix = $ENV{RENAME_C_PREFIX};
    my $pascal = $ENV{RENAME_PASCAL};
    my $package = $ENV{RENAME_KOTLIN_PACKAGE};
    my $package_path = $ENV{RENAME_KOTLIN_PACKAGE_PATH};
    my $base_url_production = $ENV{RENAME_BASE_URL_PRODUCTION};
    my $base_url_staging = $ENV{RENAME_BASE_URL_STAGING};
    my $tmp = $ENV{RENAME_TMP};
    my $root = $ENV{RENAME_ROOT};
    my $debug = length $ENV{RENAME_DEBUG};

    # grep -Fiq -- needle, as a fixed case-insensitive substring test.
    sub contains_ci {
      my ($line, $needle) = @_;
      return index(lc($line), lc($needle)) >= 0;
    }

    # Whether a file is a build file: a script, the Justfile, a workflow or an
    # Xcode project file. A script is a .sh, .py or executable file under a
    # scripts/ folder, so a README or a source file there is not one.
    sub is_build_file {
      my ($file) = @_;
      return 1 if $file eq "Justfile";
      return 1 if $file =~ m{(?:^|/)\.github/workflows/};
      return 1
        if $file =~ m{(?:^|/)scripts/}
        && ($file =~ m{\.(?:sh|py)\z} || (-x $file));
      return 1
        if $file =~ m{\.(?:pbxproj|xcscheme|xcworkspacedata|xctestplan|xcconfig)\z};
      return 0;
    }

    # Delete every allowed derived form from a hit line.
    # A hit line passes only when its value no longer occurs there: one allowed
    # form may not shelter a bare name later on the same line.
    sub remove_allowed_forms {
      my ($file, $lineno, $s) = @_;

      # Longest first, so a shorter form never splits a longer one.
      my @literal = (
        "configs/$project.env.example",
        "lib${project}_graphics.dylib",
        "lib${project}_graphics.so",
        "lib${project}_graphics.a",
        "lib${project}_graphics",
        "lib${project}_core.dylib",
        "lib${project}_core.so",
        "lib${project}_core.a",
        "lib${project}_core",
        "${project}_graphics_web",
        "${project}_graphics",
        "${project}_wasm_runtime",
        "${project}_runtime",
        "${project}_backend",
        "${project}_core.h",
        "${project}_admin",
        "${project}-desktop-tests",
        "${project}-route-cert-v1",
        "${project}-wasm-runtime",
        "${project}-extension",
        "${project}-graphics",
        "${project}-runtime",
        "${project}-ts-sdk",
        "${project}-backend",
        "${project}-desktop",
        "${project}-route-v1",
        "${project}-android",
        "${project}-worker",
        "${project}-core",
        "${project}-sdk",
        "${project}-web",
        "${project}_core",
        "\@${project}/",
        "files/${project}_sdk/",
        "${project}_sdk_",
        "CoroutineName(\"${project}-sdk\")",
      );
      # Position 5 uses the lowercase Gradle id. Its PascalCase spelling is
      # an Apple bundle, which only a build file may name.
      my $segment = qr/(?!bak(?![A-Za-z0-9_-]))[a-z][a-z0-9_-]*/;
      $s =~ s/(?<![A-Za-z0-9_.-])\Q$project\E\.(?:app(?:\.$segment)+|(?:sdk|wear)(?:\.$segment)*|desktop|graphics\.library)(?![A-Za-z0-9_.-])//g;
      # Position 14: the desktop data folder and the single-instance mutex, lock and socket
      # names ({project}/desktop and {project}.desktop.{instance,lock,sock}). The lookarounds
      # keep a longer identifier and a backup suffix (".bak") out.
      $s =~ s{(?<![A-Za-z0-9_.-])\Q$project\E(?:/desktop|\.desktop\.(?:instance|lock|sock))(?![A-Za-z0-9_.-])}{}g;
      # Positions 12 and 15 include the Apple project and release filenames.
      my $build_file = is_build_file($file);
      if ($build_file) {
        push @literal, "${pascal}Watch.xcodeproj";
        push @literal, "${pascal}Watch.xcworkspace";
        push @literal, "${pascal}Watch.xctestplan";
        push @literal, "${pascal}Watch.entitlements";
        push @literal, "${project}-watch.xcscheme";
        push @literal, "${pascal}.xcodeproj";
        push @literal, "${pascal}.xcworkspace";
        push @literal, "${pascal}.xctestplan";
        push @literal, "${pascal}.entitlements";
        push @literal, "${pascal}-DeveloperID.entitlements";
        push @literal, "${pascal}-MAS.entitlements";
        push @literal, "${pascal}.xcarchive";
        push @literal, "${pascal}.app", "Watch/${pascal}Watch.app";
        push @literal, "${pascal}.zip";
        push @literal, "${project}.xcscheme";
      }
      if ($file =~ m{\.pbxproj\z}) {
        push @literal, "PBXProject \"${pascal}Watch\"";
        push @literal, "PBXProject \"$pascal\"";
      }
      push @literal, "Theme.$pascal" if length $pascal;
      push @literal, "${project}\@${package}" if length $package;
      push @literal, $package if length $package;
      push @literal, $package_path if length $package_path;

      for my $form (sort { length($b) <=> length($a) } grep { length } @literal) {
        # A backup suffix continues the filename.
        if ($form =~ /\.(?:xcodeproj|xcworkspace|xctestplan|entitlements|xcarchive|xcscheme|app|zip)\z/) {
          $s =~ s/(?<![A-Za-z0-9_.-])\Q$form\E(?![A-Za-z0-9_.-])//g;
        } else {
          $s =~ s/\Q$form\E//gi;
        }
      }
      # Position 1 namespaces: {project}_{module}; position 2 keys:
      # {PROJECT}_<IDENT>; position 3 symbols and macros:
      # {c_prefix}_<ident> and {C_PREFIX}_<IDENT> (the /i covers the cases).
      for my $prefix ($project, $env_prefix, $c_prefix) {
        next unless length $prefix;
        $s =~ s/\Q$prefix\E_[A-Za-z0-9_]+//gi;
      }

      # Position 12 & 15: the scheme and plan arguments of an xcodebuild call in
      # the Justfile, a script or CI. A continuation line belongs to the same
      # call; a bare scheme name in a document or a Swift comment still fails.
      if (position12_xcodebuild_file($file, $lineno, $s)) {
        $s =~ s/-scheme[[:space:]]+\Q$project\E-watch(?![A-Za-z0-9_.-])//g;
        $s =~ s/-scheme[[:space:]]+\Q$project\E(?![A-Za-z0-9_.-])//g;
        $s =~ s/-testPlan[[:space:]]+\Q$pascal\EWatch(?![A-Za-z0-9_.-])//g;
        $s =~ s/-testPlan[[:space:]]+\Q$pascal\E(?![A-Za-z0-9_.-])//g;
      }
      if ($build_file) {
        $s =~ s/(?<![A-Za-z0-9_.-])\Q${project}-watch\E(?![A-Za-z0-9_.-])//g;
      }

      # Position 6 consumes the entire identifier so a shorter prefix cannot
      # bypass the filename checks for Apple artefacts and backups.
      if (length $pascal) {
        $s =~ s/(?<![A-Za-z0-9_-])\Q$pascal\E[A-Za-z0-9_]++(?!\.(?i:xcodeproj|xcworkspace|xctestplan|entitlements|xcarchive|xcscheme|app|zip|bak)(?![A-Za-z0-9_]))//g;
      }

      return $s;
    }

    # The keys whose value may be a literal base-URL host (position 8).
    my $url_keys = qr/BASE_URL_(?:PRODUCTION|STAGING)|base_url_(?:production|staging)|DEFAULT_DEVICE_LINK_URL|default_device_link_url|ENV_DEVICE_LINK_URL|env_device_link_url/;

    # The line directly above a hit line, or "" when there is none.
    sub previous_line {
      my ($file, $lineno) = @_;
      return "" if $lineno !~ /\A[0-9]+\z/ || $lineno < 2;
      open my $fh, "<", "$root/$file" or return "";
      while (my $line = <$fh>) {
        next if $. < $lineno - 1;
        close $fh;
        return $line;
      }
      close $fh;
      return "";
    }

    # Whether a line belongs to an xcodebuild call in a build file.
    #
    # The file must be a build file, and the line must either name xcodebuild
    # or continue a backslash-ended line that does.
    sub position12_xcodebuild_file {
      my ($file, $lineno, $line) = @_;
      return 0 unless is_build_file($file);
      return 1 if contains_ci($line, "xcodebuild");
      return 0 if $lineno !~ /^[0-9]+$/;
      my $path = "$root/$file";
      open my $fh, "<", $path or return 0;
      my @lines = <$fh>;
      close $fh;
      my $index = $lineno - 1;
      return 0 if $index < 0 || $index >= scalar @lines;
      while ($index > 0) {
        return 0 unless $lines[$index - 1] =~ /\\[[:space:]]*$/;
        return 1 if contains_ci($lines[$index - 1], "xcodebuild");
        $index--;
      }
      return 0;
    }

    # One code point as UTF-8 bytes, the encoding of the config values.
    sub utf8_char {
      my ($code) = @_;
      return "" if $code > 0x10FFFF;
      my $char = chr($code);
      utf8::encode($char);
      return $char;
    }

    # The text of an XML element or attribute value: the five predefined entities
    # and the numeric character references are decoded.
    sub xml_text {
      my ($s) = @_;
      my %entity = (amp => "&", lt => "<", gt => ">", quot => "\"", apos => "\x27");
      $s =~ s{&(?:#[xX]([0-9A-Fa-f]{1,6})|#([0-9]{1,7})|(amp|lt|gt|quot|apos));}
             {defined $3 ? $entity{$3} : utf8_char(defined $1 ? hex($1) : $2)}ge;
      return $s;
    }

    # An Android string resource as the resource compiler (aapt2) reads it: XML first,
    # then one pass over the text. The ends of the text are trimmed and each unquoted
    # whitespace run is one space; a double quote only toggles that and is not part of
    # the text, and a backslash escape stands for its character, a space included. A
    # \uXXXX escape is one such character too, so a space or a quote it yields is kept.
    sub android_text {
      my ($s) = @_;
      my %escape = (n => "\n", t => "\t");
      my ($out, $quoted, $space) = ("", 0, 0);
      $s = xml_text($s);
      $s =~ s/\A[ \t\n\r\f\x0b]+|[ \t\n\r\f\x0b]+\z//g;
      for (my $i = 0; $i < length $s; $i++) {
        my $c = substr($s, $i, 1);
        if (!$quoted && $c =~ /[ \t\n\r\f\x0b]/) {
          $out .= " " unless $space;
          $space = 1;
          next;
        }
        $space = 0;
        if ($c eq "\\") {
          my $next = substr($s, ++$i, 1);
          if ($next eq "u" && substr($s, $i + 1, 4) =~ /\A[0-9A-Fa-f]{4}\z/) {
            $out .= utf8_char(hex(substr($s, $i + 1, 4)));
            $i += 4;
          } else {
            $out .= $escape{$next} // $next;
          }
        } elsif ($c eq "\"") {
          $quoted = !$quoted;
        } else {
          $out .= $c;
        }
      }
      return $out;
    }

    # The AppxManifest DisplayName sites that hold the display name, by line: a
    # <DisplayName> element on one line and a DisplayName attribute of a start tag,
    # in either quote style and with spaces around =. A start tag, and an attribute
    # with it, can span lines; comments, CDATA, processing instructions and element
    # text are not positions. A site is [start, end) in each line it covers.
    my %appx_sites;
    sub appx_display_name_sites {
      my ($file) = @_;
      return $appx_sites{$file} if $appx_sites{$file};
      my %sites;
      $appx_sites{$file} = \%sites;
      open my $fh, "<", "$root/$file" or return \%sites;
      my $xml = do { local $/; <$fh> };
      close $fh;
      my $name = qr/[A-Za-z_][\w.-]*(?::[A-Za-z_][\w.-]*)?/;
      my $site = sub {
        my ($start, $end) = @_;
        my $before = substr($xml, 0, $start);
        my $line_start = rindex($before, "\n") + 1;
        my $line = 1 + ($before =~ tr/\n//);
        while (1) {
          my $line_end = index($xml, "\n", $line_start);
          $line_end = length $xml if $line_end < 0;
          my $first = $start > $line_start ? $start : $line_start;
          my $last = $end < $line_end ? $end : $line_end;
          push @{$sites{$line}}, [$first - $line_start, $last - $line_start];
          last if $end <= $line_end;
          ($line_start, $line) = ($line_end + 1, $line + 1);
        }
      };
      pos($xml) = 0;
      while (pos($xml) < length $xml) {
        next if $xml =~ /\G<!--.*?(?:-->|\z)/gcs || $xml =~ /\G<!\[CDATA\[.*?(?:\]\]>|\z)/gcs
             || $xml =~ /\G<\?.*?(?:\?>|\z)/gcs || $xml =~ /\G<![^>\[]*(?:\[.*?\][^>]*)?>?/gcs;
        if ($xml =~ /\G<DisplayName\s*>([^<]*)<\/DisplayName\s*>/gc) {
          my ($start, $end, $text) = ($-[0], $+[0], $1);
          $site->($start, $end) if xml_text($text) eq $display_name;
          next;
        }
        if ($xml =~ /\G<\/?$name/gc) {
          while ($xml =~ /\G\s+($name)\s*=\s*("[^"]*"|\x27[^\x27]*\x27)/gc) {
            my ($start, $end, $attribute, $quoted) = ($-[1], $+[0], $1, $2);
            # An XML parser reads each tab, line end or newline in a value as a space.
            (my $value = substr($quoted, 1, -1)) =~ s/\r\n?|[\t\n]/ /g;
            $site->($start, $end) if $attribute =~ /(?:\A|:)DisplayName\z/ && xml_text($value) eq $display_name;
          }
          $xml =~ /\G\s*\/?>/gc;
          next;
        }
        $xml =~ /\G(?:[^<]+|<)/gc;
      }
      return \%sites;
    }

    # Whether a line is the CFBundleDisplayName or CFBundleName value of an Info.plist.
    # The value is the whole <string> element and the key is the line directly
    # above it; a display name anywhere else in the plist still fails.
    sub is_cfbundle_display_name_value {
      my ($file, $lineno, $line, $value) = @_;
      my $text = $line;
      $text =~ s/^\s+//;
      $text =~ s/\s+$//;
      return 0 unless $text =~ m{\A<string>([^<]*)</string>\z} && xml_text($1) eq $value;
      my $path = "$root/$file";
      open my $plist, "<", $path or return 0;
      my @lines = <$plist>;
      close $plist;
      my $index = $lineno - 2;
      return 0 if $index < 0 || $index >= scalar @lines;
      my $key = $lines[$index];
      $key =~ s/^\s+//;
      $key =~ s/\s+$//;
      return $key eq "<key>CFBundleDisplayName</key>"
          || ($file =~ m{^macos/} && $key eq "<key>CFBundleName</key>");
    }

    # Whether a line is the extName message value in a browser-extension i18n file.
    # Allowed only as `"extName": "<display_name>"` or as the `"message"` / `message`
    # line immediately following `"extName": {` / `extName: {` (or `extShortName`).
    sub is_ext_name_value {
      my ($file, $lineno, $line, $value) = @_;
      return 1
        if $line =~ /^[[:space:]]*"?ext(?:Short)?Name"?[[:space:]]*:[[:space:]]*"\Q$value\E"[[:space:]]*,?[[:space:]]*$/;
      return 0
        unless $line =~ /^[[:space:]]*"?message"?[[:space:]]*:[[:space:]]*"\Q$value\E"[[:space:]]*,?[[:space:]]*$/;
      return 0 if $lineno !~ /^[0-9]+$/;
      my $path = "$root/$file";
      open my $fh, "<", $path or return 0;
      my @lines = <$fh>;
      close $fh;
      my $index = $lineno - 2;
      while ($index >= 0 && $lines[$index] =~ /^[[:space:]]*$/) {
        $index--;
      }
      return 0 if $index < 0 || $index >= scalar @lines;
      return $lines[$index] =~ /^[[:space:]]*"?ext(?:Short)?Name"?[[:space:]]*:[[:space:]]*\{[[:space:]]*$/;
    }

    # Decode the body of one JSON string (between its quotes) to bytes. Invalid
    # escapes return undef, so a malformed catalog never grants an exemption.
    sub json_string_text {
      my ($raw) = @_;
      my $out = "";
      my $i = 0;
      while ($i < length $raw) {
        my $c = substr($raw, $i, 1);
        if ($c ne "\\") {
          $out .= $c;
          $i++;
          next;
        }
        my $e = substr($raw, $i + 1, 1);
        return undef unless length $e;
        if ($e eq "u") {
          my $hex = substr($raw, $i + 2, 4);
          return undef unless $hex =~ /\A[0-9A-Fa-f]{4}\z/;
          my $code = hex $hex;
          $i += 6;
          if ($code >= 0xD800 && $code <= 0xDBFF) {
            return undef unless substr($raw, $i, 2) eq "\\u";
            my $low = substr($raw, $i + 2, 4);
            return undef unless $low =~ /\A[0-9A-Fa-f]{4}\z/;
            my $low_code = hex $low;
            return undef unless $low_code >= 0xDC00 && $low_code <= 0xDFFF;
            $code = 0x10000 + (($code - 0xD800) << 10) + ($low_code - 0xDC00);
            $i += 6;
          } elsif ($code >= 0xDC00 && $code <= 0xDFFF) {
            return undef;
          }
          $out .= utf8_char($code);
          next;
        }
        if ($e eq "\"") {
          $out .= "\"";
        } elsif ($e eq "\\") {
          $out .= "\\";
        } elsif ($e eq "/") {
          $out .= "/";
        } elsif ($e eq "b") {
          $out .= "\b";
        } elsif ($e eq "f") {
          $out .= "\f";
        } elsif ($e eq "n") {
          $out .= "\n";
        } elsif ($e eq "r") {
          $out .= "\r";
        } elsif ($e eq "t") {
          $out .= "\t";
        } else {
          return undef;
        }
        $i += 2;
      }
      return $out;
    }

    # The positions of the top-level app.name message defaultMessage value in a
    # react-web FormatJS catalog (web/apps/*/messages/*.json), by line. Only that
    # one JSON string value is recorded, decoded: another message key, the
    # description of the entry or any other occurrence on the line is not allowed.
    my %react_web_sites;
    sub react_web_app_name_sites {
      my ($file) = @_;
      return $react_web_sites{$file} if $react_web_sites{$file};
      my $empty = $react_web_sites{$file} = {};
      my %sites;
      open my $fh, "<", "$root/$file" or return $empty;
      my $text = do { local $/; <$fh> };
      close $fh;
      return $empty unless defined $text;
      my @tokens;
      my ($i, $len, $line, $line_start) = (0, length($text), 1, 0);
      while ($i < $len) {
        my $c = substr($text, $i, 1);
        if ($c eq " " || $c eq "\t" || $c eq "\r" || $c eq "\n") {
          if ($c eq "\n") {
            $line++;
            $line_start = $i + 1;
          }
          $i++;
          next;
        }
        if ($c eq "\"") {
          my $content = $i + 1;
          my $j = $content;
          while ($j < $len) {
            my $d = substr($text, $j, 1);
            if ($d eq "\\") {
              my $next = substr($text, $j + 1, 1);
              return $empty if $next eq "" || $next eq "\n" || $next eq "\r";
              $j += 2;
              next;
            }
            if ($d eq "\"") {
              last;
            }
            return $empty if $d eq "\n" || $d eq "\r";
            $j++;
          }
          return $empty if $j >= $len || substr($text, $j, 1) ne "\"";
          my $value = json_string_text(substr($text, $content, $j - $content));
          return $empty unless defined $value;
          push @tokens, ["string", $value, $line, $content - $line_start, $j - $content];
          $i = $j + 1;
          next;
        }
        if ($c eq "{" || $c eq "}" || $c eq "[" || $c eq "]" || $c eq ":" || $c eq ",") {
          push @tokens, ["punct", $c, $line, 0, 0];
          $i++;
          next;
        }
        if ($c =~ /[-0-9]/) {
          if (substr($text, $i) =~ /\A-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?/) {
            $i += length $&;
            push @tokens, ["literal", "", $line, 0, 0];
            next;
          }
          return $empty;
        }
        if ($c =~ /[A-Za-z]/) {
          if (substr($text, $i) =~ /\A(?:true|false|null)(?![A-Za-z0-9_])/) {
            $i += length $&;
            push @tokens, ["literal", "", $line, 0, 0];
            next;
          }
          return $empty;
        }
        return $empty;
      }
      my $pos = 0;
      my $parse_value;
      $parse_value = sub {
        my $tok = $tokens[$pos];
        return 0 unless $tok;
        if ($tok->[0] eq "punct" && $tok->[1] eq "{") {
          $pos++;
          my $next = $tokens[$pos];
          if ($next && $next->[0] eq "punct" && $next->[1] eq "}") {
            $pos++;
            return 1;
          }
          while (1) {
            my $key = $tokens[$pos];
            return 0 unless $key && $key->[0] eq "string";
            $pos++;
            my $colon = $tokens[$pos];
            return 0 unless $colon && $colon->[0] eq "punct" && $colon->[1] eq ":";
            $pos++;
            return 0 unless $parse_value->();
            my $sep = $tokens[$pos];
            return 0 unless $sep && $sep->[0] eq "punct";
            if ($sep->[1] eq ",") {
              $pos++;
              next;
            }
            if ($sep->[1] eq "}") {
              $pos++;
              return 1;
            }
            return 0;
          }
        }
        if ($tok->[0] eq "punct" && $tok->[1] eq "[") {
          $pos++;
          my $next = $tokens[$pos];
          if ($next && $next->[0] eq "punct" && $next->[1] eq "]") {
            $pos++;
            return 1;
          }
          while (1) {
            return 0 unless $parse_value->();
            my $sep = $tokens[$pos];
            return 0 unless $sep && $sep->[0] eq "punct";
            if ($sep->[1] eq ",") {
              $pos++;
              next;
            }
            if ($sep->[1] eq "]") {
              $pos++;
              return 1;
            }
            return 0;
          }
        }
        if ($tok->[0] eq "string" || $tok->[0] eq "literal") {
          $pos++;
          return 1;
        }
        return 0;
      };
      my $parse_app_name = sub {
        $pos++;
        my $next = $tokens[$pos];
        if ($next && $next->[0] eq "punct" && $next->[1] eq "}") {
          $pos++;
          return 1;
        }
        while (1) {
          my $key = $tokens[$pos];
          return 0 unless $key && $key->[0] eq "string";
          $pos++;
          my $colon = $tokens[$pos];
          return 0 unless $colon && $colon->[0] eq "punct" && $colon->[1] eq ":";
          $pos++;
          my $tok = $tokens[$pos];
          if ($key->[1] eq "defaultMessage" && $tok && $tok->[0] eq "string") {
            if ($tok->[1] eq $display_name) {
              push @{$sites{$tok->[2]}}, [$tok->[3], $tok->[3] + $tok->[4]];
            }
            $pos++;
          } else {
            return 0 unless $parse_value->();
          }
          my $sep = $tokens[$pos];
          return 0 unless $sep && $sep->[0] eq "punct";
          if ($sep->[1] eq ",") {
            $pos++;
            next;
          }
          if ($sep->[1] eq "}") {
            $pos++;
            return 1;
          }
          return 0;
        }
      };
      my $first = $tokens[0];
      return $empty unless $first && $first->[0] eq "punct" && $first->[1] eq "{";
      $pos = 1;
      my $next = $tokens[$pos];
      if ($next && $next->[0] eq "punct" && $next->[1] eq "}") {
        $pos++;
      } else {
        while (1) {
          my $key = $tokens[$pos];
          return $empty unless $key && $key->[0] eq "string";
          $pos++;
          my $colon = $tokens[$pos];
          return $empty unless $colon && $colon->[0] eq "punct" && $colon->[1] eq ":";
          $pos++;
          my $tok = $tokens[$pos];
          if ($key->[1] eq "app.name" && $tok && $tok->[0] eq "punct" && $tok->[1] eq "{") {
            return $empty unless $parse_app_name->();
          } else {
            return $empty unless $parse_value->();
          }
          my $sep = $tokens[$pos];
          return $empty unless $sep && $sep->[0] eq "punct";
          if ($sep->[1] eq ",") {
            $pos++;
            next;
          }
          return $empty unless $sep->[1] eq "}";
          $pos++;
          last;
        }
      }
      return $empty unless $pos == scalar @tokens;
      $react_web_sites{$file} = \%sites;
      return \%sites;
    }

    # One match is allowed only when it is a derived identifier of one of the
    # fifteen [enforcement] positions, wherever it appears, comments included
    # (L-140), or when the whole line is the position. A bare product name in
    # prose still fails.
    sub match_is_allowed {
      my ($file, $lineno, $line, $value) = @_;

      # The whole-line positions the config makes structural, in the file kinds
      # that already carry them: a Cargo or Python package manifest or lock
      # name = line.
      if ($file =~ /(?:Cargo\.toml|Cargo\.lock|pyproject\.toml|uv\.lock)\z/
          && $line =~ /^[[:space:]]*name[[:space:]]*=/) {
        return 1;
      }

      # Position 7: a User-Agent line carrying the product tokens.
      if (contains_ci($line, "User-Agent")) {
        if (contains_ci($line, "$project-android") || contains_ci($line, "$project-core")) {
          return 1;
        }
      }

      # Position 8: the literal hosts as the BASE_URL_PRODUCTION /
      # BASE_URL_STAGING values (and the backend deployment keys that read the
      # same token), on the line that names the key. rustfmt moves a value too long
      # for its declaration line to the next line, so in a Rust file the host may
      # also be a lone string literal directly below a line that names the key and
      # ends with =.
      for my $host ($base_url_production, $base_url_staging) {
        next unless length($host) && contains_ci($line, $host);
        return 1 if $line =~ $url_keys;
        return 1 if $file =~ /\.rs\z/ && $line =~ /\A\s*"[^"\\]*"\s*[;,]?\s*\z/
                    && previous_line($file, $lineno) =~ /$url_keys.*=\s*\z/s;
        return 0 if lc($value) eq lc($host);
      }

      # Position 9: the app_name resource line on Android, the one place
      # {display_name} expands there.
      if ($file =~ m{^android/(?:.*/)?res/values(?:-[^/]+)?/[^/]+\.xml\z}) {
        my $attr = qr{\s+[\w:.-]+\s*=\s*(?:"[^"]*"|\x27[^\x27]*\x27)};
        my $app_name = qr{\s+name\s*=\s*(?:"app_name"|\x27app_name\x27)};
        return 1 if $line =~ m{^\s*<string(?:$attr)*$app_name(?:$attr)*\s*>([^<]*)</string\s*>\s*\z}
                    && android_text($1) eq $display_name;
      }

      # Position 9 on Apple platforms: the CFBundleDisplayName (iOS/watchOS/macOS)
      # or CFBundleName (macOS) value is allowed only as the <string> directly
      # after its <key> in an Info.plist, compared after XML unescaping.
      if (length($display_name)
          && $file =~ m{^(?:ios|macos|watchos)/(?:.*/)?Info\.plist\z}
          && $lineno =~ /^[0-9]+$/) {
        return 1 if is_cfbundle_display_name_value($file, $lineno, $line, $display_name);
      }

      # Position 9 on browser extension: extName/extShortName in shared/i18n/manifestMessages.ts,
      # src/messages/*.json and src/_locales/*/messages.json, and "title" in packaging/listings/*.json.
      if (length($display_name) && contains_ci($line, $display_name)) {
        if ($file =~ m{^web/extensions/browser-extension/src/(?:shared/i18n/manifestMessages\.ts|messages/[^/]+\.json|_locales/[^/]+/messages\.json)\z}
            && is_ext_name_value($file, $lineno, $line, $display_name)) {
          return 1;
        }
        if ($file =~ m{^web/extensions/browser-extension/packaging/listings/[^/]+\.json\z}
            && $line =~ /^[[:space:]]*"title"[[:space:]]*:[[:space:]]*"\Q$display_name\E"[[:space:]]*,?[[:space:]]*$/) {
          return 1;
        }
      }

      # Position 9 on react-web: the defaultMessage value of the app.name message
      # in a web app FormatJS catalog (web/apps/*/messages/*.json). Only the JSON
      # string value of the top-level app.name entry defaultMessage is blanked;
      # another message key, its description or another file still fails.
      if (length($display_name) && $file =~ m{^web/apps/[^/]+/messages/[^/]+\.json\z}
          && $lineno =~ /^[0-9]+$/) {
        if (my $sites = react_web_app_name_sites($file)->{$lineno}) {
          for my $site (sort { $b->[0] <=> $a->[0] } @$sites) {
            substr($line, $site->[0], $site->[1] - $site->[0]) = " " x ($site->[1] - $site->[0]);
          }
        }
      }

      # Position 14 on desktop: narrow {display_name} sites in Tauri.toml, AppxManifest.xml,
      # NSIS scripts, and window.rs / tray.rs / notifications.rs labels. The AppxManifest
      # DisplayName is XML, so it is compared after XML unescaping.
      if (length($display_name) && $file =~ m{^desktop/(?:.*/)?AppxManifest\.xml\z}) {
        if (my $sites = appx_display_name_sites($file)->{$lineno}) {
          substr($line, $_->[0], $_->[1] - $_->[0]) = " " for sort { $b->[0] <=> $a->[0] } @$sites;
        }
      }
      if (length($display_name) && contains_ci($line, $display_name)) {
        if ($file =~ m{^desktop/(?:.*/)?Tauri\.toml\z}
            && $line =~ /^[[:space:]]*(?:productName|title)[[:space:]]*=[[:space:]]*"\Q$display_name\E"[[:space:]]*$/) {
          return 1;
        }
        if ($file =~ m{^desktop/.*\.ns[ih]\z}
            && ($line =~ /^[[:space:]]*!define[[:space:]]+APP_NAME[[:space:]]+"\Q$display_name\E"[[:space:]]*$/
                || $line =~ /^[[:space:]]*!define[[:space:]]+INSTALL_DIR[[:space:]]+"\$[A-Za-z0-9_]+\\+\Q$display_name\E"[[:space:]]*$/)) {
          return 1;
        }
        # The one desktop notification title constant carries {display_name}.
        if ($file =~ m{^desktop/.*\.rs\z}
            && $line =~ /^[[:space:]]*(?:pub(?:\([^)]*\))?[[:space:]]+)?const[[:space:]]+NOTIFICATION_TITLE[[:space:]]*:[[:space:]]*&(?:\x27static[[:space:]]+)?str[[:space:]]*=[[:space:]]*"\Q$display_name\E"[[:space:]]*;[[:space:]]*$/) {
          return 1;
        }
        if ($file =~ m{^desktop/(?:.*/)?window\.rs\z}) {
          $line =~ s/\.title\([[:space:]]*"\Q$display_name\E"[[:space:]]*\)/ /g;
        }
        if ($file =~ m{^desktop/(?:.*/)?tray\.rs\z}) {
          $line =~ s/\.(?:tooltip\([[:space:]]*"\Q$display_name\E"[[:space:]]*\)|set_tooltip\([[:space:]]*Some\([[:space:]]*"\Q$display_name\E"[[:space:]]*\)[[:space:]]*\))/ /g;
        }
        if ($file =~ m{^desktop/(?:.*/)?notifications\.rs\z}) {
          $line =~ s/Notifier::open\([[:space:]]*"\Q$display_name\E"[[:space:]]*\)/ /g;
        }
      }

      # A derived identifier inside a longer display name cannot excuse the
      # whole name. Keep scanning the project token itself in its usual forms.
      if (lc($value) eq lc($display_name) && lc($value) ne lc($project)
          && !contains_ci($project, $display_name)
          && contains_ci($line, $value)
          && length(remove_allowed_forms($file, $lineno, $display_name))) {
        return 0;
      }
      # Every other position is decided per occurrence: remove all allowed
      # forms, then insist that this value is gone from what remains.
      my $remainder = remove_allowed_forms($file, $lineno, $line);
      return !contains_ci($remainder, $value);
    }

    my $total = 0;
    my $index = 0;
    open my $values, "<", "$tmp/values"
      or die "rename.sh: cannot read $tmp/values: $!\n";
    while (my $value = <$values>) {
      chomp $value;
      next unless length $value;
      $index++;
      open my $hits, "<", "$tmp/hits.$index"
        or die "rename.sh: cannot read $tmp/hits.$index: $!\n";
      my $data = do { local $/; <$hits> } // "";
      close $hits;
      # Each hit is ./file NUL line:text NL. A file name holds no NUL and a line no
      # newline, so a newline in a file name stays inside its own record.
      while ($data =~ m{\G\./([^\0]*)\0([0-9]+):([^\n]*)\n}gc) {
        my ($file, $lineno, $text) = ($1, $2, $3);
        # A report stays one line: a newline in the file name is shown as \n.
        (my $shown = $file) =~ s/\n/\\n/g;
        next if index($text, "hachi:identity-literal") >= 0;
        if (match_is_allowed($file, $lineno, $text, $value)) {
          print STDERR "allowed $shown:$lineno\n" if $debug;
        } else {
          print STDERR "rejected $shown:$lineno\n" if $debug;
          print "$shown:$lineno:$text\n";
          $total++;
        }
      }
      die "rename.sh: cannot parse the scan output $tmp/hits.$index\n" if (pos($data) // 0) != length $data;
    }
    close $values;

    open my $count, ">", "$tmp/rejected.count"
      or die "rename.sh: cannot write $tmp/rejected.count: $!\n";
    print $count $total;
    close $count;
  '
  TOTAL="$(cat "$TMP/rejected.count")"
fi

if [ "$BINARY_FILES" -gt 0 ]; then
  printf 'rename-check: warning: %d tracked file(s) with a NUL byte in the first 8 KiB left out of the content scan\n' \
    "$BINARY_FILES" >&2
fi
if [ "$TOTAL" -gt 0 ]; then
  printf 'rename-check: %d occurrence(s) outside the derived-identifier positions\n' "$TOTAL"
  exit 1
fi
printf 'rename-check: OK\n'
