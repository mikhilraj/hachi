#!/usr/bin/env bash
# Enforce L-148: a module file only names its children.
#
# Rust:    `mod.rs` holds `mod`/`pub mod`/`pub(crate) mod` declarations, `use`/`pub use`
#          re-exports, comments, doc comments, attributes and blank lines. `lib.rs` holds the
#          same, plus one `uniffi::setup_scaffolding!` line. Thin single-file capability
#          facade layer crates at `<workspace>/crates/shared/<capability>/<layer>/src/lib.rs`
#          (strict 4-layer DDD, S-65) stay single-file facades and are exempt.
# Python:  `__init__.py` holds imports, `__all__ = [...]` of string literals, a module docstring
#          and comments. A docstring may contain adjacent plain, r- or u-prefixed strings,
#          including triple-quoted blocks and optionally enclosed in parentheses.
#          Bytes and f-strings are excluded.
# Kotlin:  a `.kt` file declares at most one top-level non-private class/interface/object/enum,
#          whatever letters its name starts with. A typealias and a private helper may share
#          the file. A file whose first line is the UniFFI generator's banner (the test
#          rename.sh applies to the bindings) and files under a `generated/` folder, the
#          repository-root one included, are excluded.
#
# Runs over `git ls-files -z`, so a path is read verbatim (plain output quotes a non-ASCII
# name, which then matched no rule), skips a tracked file missing from the working tree and
# reports `file:line`. A git failure, such as an unreadable index, exits 2. Plain bash/awk
# only: no Python.
# Self-contained (reads no stack files; accepts HACHI_STACK_ROOT when invoked by `hachi module-files`, S-67).
set -euo pipefail

repo_root=$(git rev-parse --show-toplevel)
cd "$repo_root"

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

violations=0

report() {
    printf '%s\n' "$1"
    violations=$((violations + 1))
}

# Rust mod.rs / lib.rs. Arguments: path, kind (mod|lib).
check_rust() {
    local file=$1
    local kind=$2
    local out
    # The environment passes the path verbatim (awk -v would expand its backslashes); a
    # newline in it is shown as \n, so each finding stays one report line. Byte mode: a
    # module name can hold non-ASCII letters (mod \303\251;), which [\200-\377] matches in
    # every awk only under the C locale; rustc also skips a leading UTF-8 byte order mark.
    out=$(MODULE_FILE="$file" LC_ALL=C awk -v kind="$kind" '
        BEGIN { file = ENVIRON["MODULE_FILE"]; gsub(/\n/, "\\n", file); inblock = 0; instr = 0; inraw = 0; raw_end = ""; attr_depth = 0; inuse = 0; setup = 0; reported = 0 }
        {
            sub(/\r$/, "")
            if (FNR == 1) { sub(/^\357\273\277/, "") }
            line = $0
            out = ""
            i = 1
            n = length(line)
            while (i <= n) {
                c = substr(line, i, 1)
                two = substr(line, i, 2)
                if (inblock > 0) {
                    if (two == "/*") { inblock++; i += 2 }
                    else if (two == "*/") {
                        inblock--
                        i += 2
                        if (inblock == 0 && attr_depth == 0) { out = out " " }
                    } else { i++ }
                    continue
                }
                if (inraw) {
                    if (substr(line, i, length(raw_end)) == raw_end) {
                        if (attr_depth == 0) { out = out raw_end }
                        i += length(raw_end)
                        inraw = 0
                        raw_end = ""
                    } else {
                        if (attr_depth == 0) { out = out c }
                        i++
                    }
                    continue
                }
                if (instr) {
                    if (c == "\\" && i < n) {
                        if (attr_depth == 0) { out = out substr(line, i, 2) }
                        i += 2
                    } else {
                        if (attr_depth == 0) { out = out c }
                        if (c == "\"") { instr = 0 }
                        i++
                    }
                    continue
                }
                if (two == "/*") {
                    inblock = 1
                    i += 2
                    continue
                }
                if (two == "//") {
                    break
                }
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
                        if (attr_depth == 0) { out = out substr(line, i, rpos - i + 1) }
                        i = rpos + 1
                        continue
                    }
                }
                if (c == "\047") {
                    # Mask Rust char literals (escaped or single-char, incl. closing bracket)
                    # without consuming lifetimes.
                    if (substr(line, i + 1, 1) == "\\") {
                        ch_next = substr(line, i + 2, 1)
                        if (ch_next == "x" || ch_next == "u") {
                            ch_end = index(substr(line, i + 2), "\047")
                            if (ch_end > 0) {
                                ch_len = ch_end + 2
                                if (attr_depth == 0) { out = out substr(line, i, ch_len) }
                                i += ch_len
                                continue
                            }
                        } else if (i + 3 <= n && substr(line, i + 3, 1) == "\047") {
                            if (attr_depth == 0) { out = out substr(line, i, 4) }
                            i += 4
                            continue
                        }
                    } else if (i + 2 <= n && substr(line, i + 1, 1) != "\047" && substr(line, i + 2, 1) == "\047") {
                        if (attr_depth == 0) { out = out substr(line, i, 3) }
                        i += 3
                        continue
                    }
                }
                if (c == "\"") {
                    instr = 1
                    if (attr_depth == 0) { out = out c }
                    i++
                    continue
                }
                if (attr_depth > 0) {
                    if (c == "[") { attr_depth++ }
                    else if (c == "]") { attr_depth-- }
                    i++
                    continue
                }
                if (out ~ /(^|;)[ \t]*$/) {
                    if (substr(line, i, 3) == "#![") {
                        attr_depth = 1
                        i += 3
                        continue
                    }
                    if (two == "#[") {
                        attr_depth = 1
                        i += 2
                        continue
                    }
                }
                out = out c
                i++
            }
            l = out
            gsub(/^[ \t]+|[ \t]+$/, "", l)
            # A visibility modifier can be separated from its item by comments or newlines.
            if (visibility != "" && l != "") {
                l = visibility " " l
                visibility = ""
            }
            while (l != "") {
                if (inuse) {
                    semi = index(l, ";")
                    if (semi == 0) {
                        l = ""
                        break
                    }
                    inuse = 0
                    l = substr(l, semi + 1)
                    gsub(/^[ \t]+/, "", l)
                    continue
                }
                if (l ~ /^pub([ \t]*\([^)]*\))?$/ || l ~ /^(pub([ \t]*\([^)]*\))?[ \t]+)?mod$/) {
                    visibility = l
                    visibility_line = FNR
                    break
                }
                if (l ~ /^(pub([ \t]*\([^)]*\))?[ \t]+)?mod[ \t]+(r#)?[A-Za-z_\200-\377][A-Za-z0-9_\200-\377]*[ \t]*;/) {
                    semi = index(l, ";")
                    l = substr(l, semi + 1)
                    gsub(/^[ \t]+/, "", l)
                    continue
                }
                if (l ~ /^(pub([ \t]*\([^)]*\))?[ \t]+)?use([ \t{]|::|$)/) {
                    semi = index(l, ";")
                    if (semi == 0) {
                        inuse = 1
                        l = ""
                        break
                    }
                    l = substr(l, semi + 1)
                    gsub(/^[ \t]+/, "", l)
                    continue
                }
                if (kind == "lib" && l ~ /^uniffi::setup_scaffolding!\([^)]*\)[ \t]*;/) {
                    setup++
                    semi = index(l, ";")
                    l = substr(l, semi + 1)
                    gsub(/^[ \t]+/, "", l)
                    continue
                }
                if (!reported) {
                    print file ":" FNR ": " l
                    reported = 1
                }
                break
            }
        }
        END {
            if (visibility != "" && !reported) {
                print file ":" visibility_line ": " visibility
            }
            if (attr_depth > 0 && !reported) {
                print file ":0: unclosed Rust attribute"
            }
            if (setup > 1) {
                print file ":0: more than one uniffi::setup_scaffolding!"
            }
        }
    ' "./$file")
    if [[ -n "$out" ]]; then
        while IFS= read -r line; do
            report "$line"
        done <<< "$out"
    fi
}

# Python __init__.py. Byte mode, as for Rust; Python also skips a leading byte order mark.
check_python() {
    local file=$1
    local out
    # Normalize CRLF and lone CR before awk assigns physical line numbers.
    out=$(LC_ALL=C awk '{ sub(/\r$/, ""); gsub(/\r/, "\n"); print }' "./$file" |
        MODULE_FILE="$file" LC_ALL=C awk '
        BEGIN { file = ENVIRON["MODULE_FILE"]; gsub(/\n/, "\\n", file); doc = ""; doc_paren = 0; doc_closing = 0; inimport = 0; inall = 0; reported = 0; seen = 0 }

        function trim(s) {
            gsub(/^[ \t]+|[ \t]+$/, "", s)
            return s
        }

        function is_import(s) {
            return s ~ /^import[ \t]/ || s ~ /^from[ \t]+([^ \t]+[ \t]+|\.+)import[ \t(]/
        }

        function strip_py_comment(s,    i, n, c, three, q) {
            q = ""; n = length(s)
            for (i = 1; i <= n; i++) {
                c = substr(s, i, 1)
                three = substr(s, i, 3)
                if (q != "") {
                    if (length(q) == 3) {
                        if (c == "\\") { i++; continue }
                        if (three == q) { q = ""; i += 2 }
                    } else {
                        if (c == "\\") { i++; continue }
                        if (c == q) { q = "" }
                    }
                } else if (three == "\"\"\"" || three == "\047\047\047") {
                    q = three; i += 2
                } else if (c == "\"" || c == "\047") {
                    q = c
                } else if (c == "#") {
                    return substr(s, 1, i - 1)
                }
            }
            return s
        }

        function find_unquoted_char(s, target,    i, n, c, three, q) {
            q = ""; n = length(s)
            for (i = 1; i <= n; i++) {
                c = substr(s, i, 1)
                three = substr(s, i, 3)
                if (q != "") {
                    if (length(q) == 3) {
                        if (c == "\\") { i++; continue }
                        if (three == q) { q = ""; i += 2 }
                    } else {
                        if (c == "\\") { i++; continue }
                        if (c == q) { q = "" }
                    }
                } else if (three == "\"\"\"" || three == "\047\047\047") {
                    q = three; i += 2
                } else if (c == "\"" || c == "\047") {
                    q = c
                } else if (c == target) {
                    return i
                }
            }
            return 0
        }

        # The inside of an __all__ list: string literals (an r or u prefix at most), commas
        # and blanks. A call, a name or an f-string there is code (__all__ = [print(1)]).
        function all_items_ok(s,    i, n, c, q, ql) {
            n = length(s)
            i = 1
            while (i <= n) {
                c = substr(s, i, 1)
                if (c == " " || c == "\t" || c == ",") { i++; continue }
                if (c ~ /[rRuU]/) { i++; c = substr(s, i, 1) }
                if (c != "\"" && c != "\047") { return 0 }
                q = substr(s, i, 3)
                if (q != "\"\"\"" && q != "\047\047\047") { q = c }
                ql = length(q)
                i += ql
                while (1) {
                    if (i > n) { return 0 }
                    c = substr(s, i, 1)
                    if (c == "\\") { i += 2; continue }
                    if (substr(s, i, ql) == q) { i += ql; break }
                    i++
                }
            }
            return 1
        }

        # A docstring can join literals inside parentheses or with a backslash.
        # Openers must precede the first literal. After a closer, allow only more
        # closers and comments, so calls and other expressions still fail.
        function doc_line_ok(s,    i, n, c, three) {
            doc_continued = 0
            n = length(s)
            for (i = 1; i <= n; i++) {
                c = substr(s, i, 1)
                if (c == "\\" && i == n) {
                    doc_continued = 1
                    return 1
                }
                if (doc != "") {
                    if (c == "\\") { i++; continue }
                    if (substr(s, i, length(doc)) == doc) {
                        i += length(doc) - 1
                        doc = ""
                    }
                    continue
                }
                if (c == "#") break
                if (c == " " || c == "\t") continue
                if (c == "(" && !seen) { doc_paren++; continue }
                if (c == ")" && seen && doc_paren) {
                    doc_paren--
                    doc_closing = 1
                    continue
                }
                if (doc_closing) return 0
                if (c ~ /[rRuU]/) { i++; c = substr(s, i, 1) }
                if (c != "\"" && c != "\047") return 0
                three = substr(s, i, 3)
                if (three == "\"\"\"" || three == "\047\047\047") {
                    doc = three
                    i += 2
                } else {
                    doc = c
                }
                seen = 1
            }
            return doc == "" || length(doc) == 3
        }

        function fail_line(txt) {
            if (!reported) {
                print file ":" FNR ": " txt
                reported = 1
            }
        }

        {
            if (FNR == 1) { sub(/^\357\273\277/, "") }
            line = $0
            if (doc != "" || doc_paren || doc_continued || (!seen && line ~ /^[ \t]*(\(|[rRuU]?["\047])/)) {
                if (!doc_line_ok(line)) { fail_line(trim(strip_py_comment(line))) }
                next
            }
            l = trim(strip_py_comment(line))
            if (l == "") {
                # A backslash joins only the immediately following physical line.
                if (inimport == 1) inimport = 0
                next
            }
            if (inimport == 2) {
                cpos = find_unquoted_char(l, ")")
                if (cpos > 0) {
                    inimport = 0
                    tail = trim(substr(l, cpos + 1))
                    if (tail != "") { fail_line(tail) }
                }
                next
            }
            if (inimport == 1) {
                if (find_unquoted_char(l, ";") > 0) {
                    fail_line(l)
                    inimport = 0
                    next
                }
                if (l !~ /\\$/) { inimport = 0 }
                next
            }
            if (inall) {
                cpos = find_unquoted_char(l, "]")
                if (cpos > 0) {
                    inall = 0
                    if (!all_items_ok(substr(l, 1, cpos - 1))) { fail_line(l); next }
                    tail = trim(substr(l, cpos + 1))
                    if (tail != "") { fail_line(tail) }
                } else if (!all_items_ok(l)) {
                    fail_line(l)
                }
                next
            }
            while ((semi = find_unquoted_char(l, ";")) > 0) {
                if (!is_import(trim(substr(l, 1, semi - 1)))) { fail_line(l); next }
                seen = 1
                l = trim(substr(l, semi + 1))
                if (l == "") next
            }
            if (is_import(l)) {
                if (find_unquoted_char(l, "(") > 0) {
                    cpos = find_unquoted_char(l, ")")
                    if (cpos == 0) {
                        inimport = 2
                    } else {
                        tail = trim(substr(l, cpos + 1))
                        if (tail != "") { fail_line(tail) }
                    }
                } else if (l ~ /\\$/) {
                    inimport = 1
                }
                seen = 1
                next
            }
            if (l ~ /^__all__[ \t]*=[ \t]*\[/) {
                bpos = index(l, "[")
                cpos = find_unquoted_char(l, "]")
                if (cpos == 0) {
                    inall = 1
                    if (!all_items_ok(substr(l, bpos + 1))) { fail_line(l) }
                } else if (!all_items_ok(substr(l, bpos + 1, cpos - bpos - 1))) {
                    fail_line(l)
                } else {
                    tail = trim(substr(l, cpos + 1))
                    if (tail != "") { fail_line(tail) }
                }
                seen = 1
                next
            }
            fail_line(l)
        }

        END {
            if (!reported && doc_paren) {
                print file ":0: unclosed parenthesized docstring"
            } else if (!reported && (doc != "" || doc_continued)) {
                print file ":0: unclosed docstring"
            } else if (!reported && inimport == 1) {
                print file ":0: unfinished import continuation"
            } else if (!reported && inimport == 2) {
                print file ":0: unclosed parenthesized import"
            } else if (!reported && inall) {
                print file ":0: unclosed __all__ list"
            }
        }
    ')
    if [[ -n "$out" ]]; then
        while IFS= read -r line; do
            report "$line"
        done <<< "$out"
    fi
}

# Kotlin .kt file: at most one top-level non-private type declaration.
check_kotlin() {
    local file=$1
    # Generated artefacts: any generated/ folder, and a file whose first line is the UniFFI
    # generator's own banner, the test rename.sh applies before it skips the Kotlin bindings.
    # A comment that merely names uniffi and a generator is no banner.
    case "$file" in
        generated/*|*/generated/*) return 0 ;;
    esac
    local header
    header=$(head -n 1 "./$file")
    if LC_ALL=C grep -qE '^[[:space:]]*//.*autogenerated by some hot garbage in the `uniffi` crate' <<<"$header"; then
        return 0
    fi

    local out
    # Byte mode: a name can start with a non-ASCII letter (class \316\232...), which
    # [\200-\377] matches in every awk only under the C locale.
    out=$(MODULE_FILE="$file" LC_ALL=C awk '
        BEGIN { file = ENVIRON["MODULE_FILE"]; gsub(/\n/, "\\n", file); depth = 0; inblock = 0; pending_priv = 0; count = 0; sp = 0 }

        # A string after a run of n dollar signs ($$"..." or $$"""...""") interpolates only
        # after n of them, so its ${ is text. Returns what opens an interpolation there.
        function interpolation_open(line, i,    n, open) {
            n = 0
            while (i - n > 1 && substr(line, i - n - 1, 1) == "$") { n++ }
            open = "{"
            do { open = "$" open } while (--n > 0)
            return open
        }

        function scan(line,    i, c, two, three, out, mode) {
            out = ""
            i = 1
            while (i <= length(line)) {
                c = substr(line, i, 1)
                two = substr(line, i, 2)
                three = substr(line, i, 3)
                if (!inblock && (sp == 0 || st_mode[sp] == "expr") && c == "`" &&
                    match(substr(line, i), /^`[^`]*`/)) {
                    if (sp == 0) { out = out " _ " }
                    i += RLENGTH
                } else if (inblock > 0) {
                    if (two == "/*") { inblock++; i += 2 }
                    else if (two == "*/") { inblock--; if (inblock == 0 && sp == 0) { out = out " " }; i += 2 }
                    else { i++ }
                } else if (sp > 0) {
                    mode = st_mode[sp]
                    if (mode == "raw") {
                        if (substr(line, i, length(st_open[sp])) == st_open[sp]) {
                            i += length(st_open[sp]); sp++; st_mode[sp] = "expr"; st_brace[sp] = 1
                        } else if (three == "\"\"\"") {
                            while (substr(line, i, 4) == "\"\"\"\"") { i++ }
                            sp--; i += 3
                        } else {
                            i++
                        }
                    } else if (mode == "str") {
                        if (c == "\\") { i += 2 }
                        else if (substr(line, i, length(st_open[sp])) == st_open[sp]) {
                            i += length(st_open[sp]); sp++; st_mode[sp] = "expr"; st_brace[sp] = 1
                        } else if (c == "\"") {
                            sp--; i++
                        } else {
                            i++
                        }
                    } else {
                        # Inside ${...} interpolation expression inside a string literal.
                        if (two == "//") { break }
                        else if (two == "/*") { inblock++; i += 2 }
                        else if (three == "\"\"\"") { sp++; st_mode[sp] = "raw"; st_open[sp] = interpolation_open(line, i); i += 3 }
                        else if (c == "\"") { sp++; st_mode[sp] = "str"; st_open[sp] = interpolation_open(line, i); i++ }
                        else if (c == "\047") {
                            i++
                            while (i <= length(line)) {
                                if (substr(line, i, 1) == "\\") { i += 2; continue }
                                if (substr(line, i, 1) == "\047") { i++; break }
                                i++
                            }
                        } else if (c == "{") { st_brace[sp]++; i++ }
                        else if (c == "}") {
                            st_brace[sp]--
                            if (st_brace[sp] == 0) { sp-- }
                            i++
                        } else {
                            i++
                        }
                    }
                } else if (two == "//") {
                    break
                } else if (two == "/*") {
                    inblock++
                    i += 2
                } else if (three == "\"\"\"") {
                    sp++; st_mode[sp] = "raw"; st_open[sp] = interpolation_open(line, i)
                    i += 3
                } else if (c == "\"") {
                    sp++; st_mode[sp] = "str"; st_open[sp] = interpolation_open(line, i)
                    i++
                } else if (c == "\047") {
                    i++
                    while (i <= length(line)) {
                        if (substr(line, i, 1) == "\\") { i += 2; continue }
                        if (substr(line, i, 1) == "\047") { i++; break }
                        i++
                    }
                } else {
                    out = out c
                    i++
                }
            }
            # Regular Kotlin double-quoted strings cannot span lines; unwind any unclosed str frames.
            while (sp > 0 && st_mode[sp] == "str") { sp-- }
            return out
        }

        function check_segment(seg, ln,    is_priv) {
            gsub(/^[ \t]+|[ \t]+$/, "", seg)
            if (seg == "") { return }
            if (pending_decl_kw != "") {
                seg = pending_decl_kw " " seg
                pending_decl_kw = ""
            }
            is_priv = pending_priv
            while (seg != "") {
                gsub(/^[ \t]+/, "", seg)
                if (seg ~ /^private([ \t]|$)/) {
                    is_priv = 1
                    sub(/^private/, "", seg)
                    continue
                }
                if (seg ~ /^(public|internal|protected|open|abstract|sealed|data|enum|annotation|value|fun|expect|actual|final|inline|external|tailrec|operator|infix|suspend|const|lateinit|override|companion)([ \t]|$)/) {
                    sub(/^(public|internal|protected|open|abstract|sealed|data|enum|annotation|value|fun|expect|actual|final|inline|external|tailrec|operator|infix|suspend|const|lateinit|override|companion)/, "", seg)
                    continue
                }
                break
            }
            if (seg == "") {
                pending_priv = is_priv
                return
            }
            if (seg ~ /^(class|interface|object)$/) {
                pending_decl_kw = seg
                pending_priv = is_priv
                return
            }
            pending_priv = 0
            if (!is_priv && seg ~ /^(class|interface|object)[ \t]+[A-Za-z_`\200-\377]/) {
                count++
                if (count == 2) {
                    print file ":" ln ": more than one top-level non-private type declaration"
                }
            }
        }

        {
            sub(/\r$/, "")
            # kotlinc skips a leading UTF-8 byte order mark.
            if (FNR == 1) { sub(/^\357\273\277/, "") }
            code = scan($0)
            seg = ""
            for (i = 1; i <= length(code); i++) {
                c = substr(code, i, 1)
                # Consume an annotation before its arguments can split a declaration
                # at a brace, semicolon or newline. scan() already masks strings.
                if (depth == 0) {
                    if (ann_depth) {
                        if (c == ann_open) ann_depth++
                        if (c == ann_close && !(c == ">" && substr(code, i-1, 1) == "-")) ann_depth--
                        if (!ann_depth) seg = seg " "
                        continue
                    }
                    if ((ann_head || ann_next) && c ~ /[ \t]/) continue
                    if (ann_head && match(substr(code, i), /^([A-Za-z_\200-\377][A-Za-z0-9_\200-\377]*|`[^`]+`)/)) {
                        # Only the first segment after @ can be a use-site target.
                        ann_next = (ann_head == "@" ? ":.<(" : ".<(")
                        ann_head = ""
                        i += RLENGTH - 1
                        continue
                    }
                    ann_head = ""
                    if ((c == ":" || c == ".") && index(ann_next, c)) {
                        ann_head = c
                        ann_next = (c == ":" ? "[" : "")
                        continue
                    }
                    if ((c == "[" || c == "<" || c == "(") && index(ann_next, c)) {
                        ann_open = c
                        ann_close = (c == "[" ? "]" : (c == "<" ? ">" : ")"))
                        ann_depth = 1
                        ann_next = (c == "<" ? "(" : "")
                        continue
                    }
                    ann_next = ""
                    if (c == "@") {
                        seg = seg " "
                        ann_head = "@"
                        ann_next = "["
                        continue
                    }
                }
                if (c == "{") {
                    if (depth == 0) {
                        check_segment(seg, FNR)
                        seg = ""
                        pending_priv = 0
                        pending_decl_kw = ""
                    }
                    depth++
                } else if (c == "}") {
                    if (depth > 0) { depth-- }
                    if (depth == 0) { seg = ""; pending_priv = 0 }
                } else if (c == ";" && depth == 0) {
                    check_segment(seg, FNR)
                    seg = ""
                    pending_priv = 0
                    pending_decl_kw = ""
                } else if (depth == 0) {
                    seg = seg c
                }
            }
            if (depth == 0 && seg != "") {
                check_segment(seg, FNR)
            }
        }
    ' "./$file")
    if [[ -n "$out" ]]; then
        while IFS= read -r line; do
            report "$line"
        done <<< "$out"
    fi
}

# TypeScript barrel-only index.ts (L-148, S-71, S-72) under ts-sdk/src/ and wasm/worker/src/.
check_ts_barrel() {
    local file=$1
    local out
    out=$(MODULE_FILE="$file" LC_ALL=C awk '
        BEGIN { file = ENVIRON["MODULE_FILE"]; gsub(/\n/, "\\n", file) }
        # Mask quoted specifiers before splitting statements. A semicolon or
        # comment marker inside a module name cannot end a re-export.
        function complete() {
            return stmt ~ /^export([ \t]+type)?[ \t]*(\*([ \t]+as[ \t]+[A-Za-z_$][A-Za-z0-9_$]*)?|\{[^{};]*\})[ \t]*from[ \t]*\001[ \t]*$/
        }
        function finish() {
            if (stmt != "" && !complete())
                printf "%s:%d: barrel index.ts must hold only export / export type re-exports (L-148): %s\n", file, start, first
            stmt = ""
        }
        {
            sub(/\r$/, "")
            if (FNR == 1) sub(/^\357\273\277/, "")
            for (i = 1; i <= length($0); i++) {
                c = substr($0, i, 1)
                two = substr($0, i, 2)
                if (inblock) {
                    if (two == "*/") { inblock = 0; i++ }
                    continue
                }
                if (quote != "") {
                    if (c == "\\") i++
                    else if (c == quote) { quote = ""; stmt = stmt "\001" }
                    continue
                }
                if (two == "//") break
                if (two == "/*") {
                    if (stmt != "") stmt = stmt " "
                    inblock = 1
                    i++
                    continue
                }
                if (c == ";") { finish(); continue }
                if (stmt == "") {
                    if (c ~ /[ \t]/) continue
                    start = FNR
                    first = substr($0, i)
                }
                if (c == "\"" || c == "\047") quote = c
                else stmt = stmt c
            }
            if (complete()) finish()
            else if (stmt != "") stmt = stmt " "
        }
        END { finish() }
    ' "./$file")
    if [[ -n "$out" ]]; then
        while IFS= read -r line; do
            report "$line"
        done <<< "$out"
    fi
}

# C and C++ public umbrellas re-export headers. Only C++ can add namespace aliases.
check_native_umbrella() {
    local file=$1 out
    out=$(MODULE_FILE="$file" LC_ALL=C awk '
        BEGIN { file = ENVIRON["MODULE_FILE"]; cpp = (file ~ /^cpp-/); sdk = (file ~ /^c-sdk\//); gsub(/\n/, "\\n", file) }
        function fail(msg) {
            printf "%s:%d: %s umbrella (L-148): %s\n", file, FNR, (cpp ? "C++" : "C"), msg
            failed = 1
            exit
        }
        {
            sub(/\r$/, "")
            if (FNR == 1) sub(/^\357\273\277/, "")
            text = carry $0
            carry = ""
            if (sub(/\\$/, "", text)) { carry = text; next }
            code = ""
            for (i = 1; i <= length(text); i++) {
                pair = substr(text,i,2)
                if (block) {
                    if (pair == "*/") { block = 0; i++ }
                    continue
                }
                if (pair == "//") break
                if (pair == "/*") { block = 1; code = code " "; i++; continue }
                code = code substr(text,i,1)
            }
            sub(/^[ \t]+/, "", code)
            sub(/[ \t]+$/, "", code)
            if (code == "") next
            if (!started) {
                started = 1
                if (cpp && code ~ /^#[ \t]*pragma[ \t]+once$/) next
                if ((!cpp || file ~ /^cpp-runtime\//) && code ~ /^#[ \t]*ifndef[ \t]+[A-Za-z_][A-Za-z_0-9]*$/) {
                    guard = code
                    sub(/^#[ \t]*ifndef[ \t]+/, "", guard)
                    pending = 1
                    next
                }
                fail("expected opening header guard")
            }
            if (pending) {
                if (code !~ ("^#[ \t]*define[ \t]+" guard "$")) fail("mismatched guard")
                pending = 0
                next
            }
            if (closed) fail("content after guard")
            # The SDK may surround its includes with matching C++ linkage guards.
            if (sdk && code ~ /^#[ \t]*(ifdef[ \t]+__cplusplus|if[ \t]+defined[ \t]*\([ \t]*__cplusplus[ \t]*\))$/ && !linkage) {
                linkage = 1
                next
            }
            if (linkage == 1) {
                if (in_c ? code != "}" : code !~ /^extern[ \t]+"C"[ \t]*\{$/) fail("expected C linkage guard")
                in_c = !in_c
                linkage = 2
                next
            }
            if (linkage == 2) {
                if (code !~ /^#[ \t]*endif$/) fail("expected end of linkage guard")
                linkage = 0
                next
            }
            if (guard != "" && code ~ /^#[ \t]*endif$/) { closed = 1; next }
            if (code ~ /^#[ \t]*include[ \t]*("[^"]+"|<[^>]+>)$/) next
            if (cpp && code ~ /^namespace[ \t]+[A-Za-z_][A-Za-z_0-9]*[ \t]*=[ \t]*(::)?[A-Za-z_][A-Za-z_0-9]*(::[A-Za-z_][A-Za-z_0-9]*)*[ \t]*;$/) next
            fail(cpp ? "expected only includes or namespace aliases" : "expected only includes")
        }
        END {
            if (!failed && (!started || in_c || linkage || block || carry != "" || (guard != "" && !closed)))
                fail("empty or unterminated header")
        }
    ' "./$file")
    if [[ -n "$out" ]]; then
        report "$out"
    fi
}

# Read the list from a file, so a git failure stops the check instead of passing an
# empty scan.
tracked=$(mktemp "${TMPDIR:-/tmp}/check-module-files.XXXXXX")
trap 'rm -f "$tracked"' EXIT
# A trapped signal would only run the cleanup and let the scan go on, so remove the list,
# then end with the same signal.
for signal in HUP INT TERM; do
    trap 'rm -f "$tracked"; trap - '"$signal"' EXIT; kill -'"$signal"' $$' "$signal"
done
if ! git ls-files -z > "$tracked"; then
    printf 'check_module_files: git ls-files failed\n' >&2
    exit 2
fi

while IFS= read -r -d '' file; do
    require_unlinked_path "$file"
    # A tracked file deleted from the working tree has no content to check. The readers
    # take ./$file, so a name such as a=b.kt or -x.kt stays a file operand.
    [[ -f "$file" ]] || continue
    case "$file" in
        .hachi/*|.code-generation-config/*)
            continue
            ;;
        mod.rs|*/mod.rs)
            check_rust "$file" mod
            ;;
        lib.rs|*/lib.rs)
            # Thin single-file capability facade layer crates (strict 4-layer DDD, S-65)
            # may hold their facade re-exports/helpers directly in src/lib.rs (L-148).
            if [[ "$file" =~ ^[^/]+/crates/shared/(serialization|web|tauri|json|id|time|persistence|http|async|observability|crypto|cache|regex|supervision|oidc|errors|sqlite|websocket|image|codec|hash|secrets|signature|native|platform|logging|math|testing)/(domain|application|infrastructure|presentation)/src/lib\.rs$ ]]; then
                continue
            fi
            check_rust "$file" lib
            ;;
        ts-sdk/src/index.ts|ts-sdk/src/*/index.ts|wasm/worker/src/index.ts|wasm/worker/src/*/index.ts)
            check_ts_barrel "$file"
            ;;
        cpp-sdk/include/*/sdk.hpp|cpp-runtime/include/*/runtime.hpp|c-sdk/include/*/sdk.h|c-runtime/include/*/runtime.h)
            if [[ "$file" =~ ^(cpp|c)-(sdk|runtime)/include/[^/]+/[^/]+$ ]]; then
                check_native_umbrella "$file"
            fi
            ;;
        __init__.py|*/__init__.py)
            check_python "$file"
            ;;
        *.kt)
            check_kotlin "$file"
            ;;
    esac
done < "$tracked"

if ((violations > 0)); then
    printf 'check_module_files: %d violation(s); a module file only names its children (L-148)\n' "$violations" >&2
    exit 1
fi

printf 'check_module_files: no violations\n'
