//! Pure Cargo workspace member glob parser/matcher with exact prefix pruning and
//! Cargo-exact literal `[workspace].exclude` path matching.

/// Returns `true` when `pattern` contains any Cargo/glob metacharacter.
pub fn contains_glob_meta(pattern: &str) -> bool {
    pattern
        .bytes()
        .any(|b| matches!(b, b'*' | b'?' | b'[' | b']' | b'{' | b'}'))
}

#[derive(Clone, Debug)]
enum SegToken {
    Star,
    AnyChar,
    Literal(char),
    CharClass {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

#[derive(Clone, Debug)]
enum PathSegPattern {
    DoubleStar,
    Literal(String),
    Pattern(Vec<SegToken>),
}

impl PathSegPattern {
    fn parse(seg: &str) -> std::result::Result<Self, String> {
        if seg == "**" {
            return Ok(Self::DoubleStar);
        }
        if !contains_glob_meta(seg) {
            return Ok(Self::Literal(seg.to_string()));
        }
        let chars: Vec<char> = seg.chars().collect();
        let mut tokens = Vec::new();
        let mut i = 0usize;
        while i < chars.len() {
            match chars[i] {
                '{' | '}' => {
                    return Err("unsupported brace glob syntax '{...}'".into());
                }
                ']' => {
                    return Err("unmatched closing ']' in glob pattern".into());
                }
                '*' => {
                    if i + 1 < chars.len() && chars[i + 1] == '*' {
                        return Err(
                            "recursive wildcard '**' must appear as its own path segment".into(),
                        );
                    }
                    tokens.push(SegToken::Star);
                    i += 1;
                }
                '?' => {
                    tokens.push(SegToken::AnyChar);
                    i += 1;
                }
                '[' => {
                    i += 1;
                    if i >= chars.len() {
                        return Err("unclosed '[' character class".into());
                    }
                    // Cargo's `glob` crate uses ONLY `[!...]` for character-class negation;
                    // `[^x]` matches literal `'^'` or `'x'`.
                    let negated = if chars[i] == '!' {
                        i += 1;
                        true
                    } else {
                        false
                    };
                    let mut ranges = Vec::new();
                    let mut closed = false;
                    while i < chars.len() {
                        if chars[i] == ']' && !ranges.is_empty() {
                            i += 1;
                            closed = true;
                            break;
                        }
                        let start = chars[i];
                        if i + 2 < chars.len() && chars[i + 1] == '-' && chars[i + 2] != ']' {
                            let end = chars[i + 2];
                            if start > end {
                                return Err(format!("invalid character range '{start}-{end}'"));
                            }
                            ranges.push((start, end));
                            i += 3;
                        } else {
                            ranges.push((start, start));
                            i += 1;
                        }
                    }
                    if !closed || ranges.is_empty() {
                        return Err("unclosed or empty '[...]' character class".into());
                    }
                    tokens.push(SegToken::CharClass { negated, ranges });
                }
                ch => {
                    tokens.push(SegToken::Literal(ch));
                    i += 1;
                }
            }
        }
        Ok(Self::Pattern(tokens))
    }

    fn matches(&self, seg: &str) -> bool {
        match self {
            Self::DoubleStar => true,
            Self::Literal(lit) => lit == seg,
            Self::Pattern(tokens) => {
                let chars: Vec<char> = seg.chars().collect();
                match_segment_tokens(tokens, &chars)
            }
        }
    }
}

fn match_segment_tokens(tokens: &[SegToken], text: &[char]) -> bool {
    let (mut ti, mut si) = (0usize, 0usize);
    let mut star_ti: Option<usize> = None;
    let mut star_si: usize = 0;

    while si < text.len() {
        if ti < tokens.len() && matches!(tokens[ti], SegToken::Star) {
            star_ti = Some(ti);
            star_si = si;
            ti += 1;
        } else if ti < tokens.len() && token_matches_char(&tokens[ti], text[si]) {
            ti += 1;
            si += 1;
        } else if let Some(st) = star_ti {
            star_si += 1;
            si = star_si;
            ti = st + 1;
        } else {
            return false;
        }
    }
    while ti < tokens.len() && matches!(tokens[ti], SegToken::Star) {
        ti += 1;
    }
    ti == tokens.len()
}

fn token_matches_char(tok: &SegToken, ch: char) -> bool {
    match tok {
        SegToken::Star => true,
        SegToken::AnyChar => true,
        SegToken::Literal(c) => *c == ch,
        SegToken::CharClass { negated, ranges } => {
            let in_class = ranges.iter().any(|&(lo, hi)| ch >= lo && ch <= hi);
            if *negated { !in_class } else { in_class }
        }
    }
}

/// Validated Cargo workspace member/exclude glob pattern.
#[derive(Clone, Debug)]
pub struct CargoGlob {
    segments: Vec<PathSegPattern>,
    require_dir: bool,
}

impl CargoGlob {
    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        if raw.is_empty() || raw.contains('\0') || raw.contains('\\') {
            return Err("empty, NUL, or backslash pattern".into());
        }
        if raw.starts_with('/') {
            return Err("absolute glob path is not allowed".into());
        }
        let trailing_dir_marker = raw.ends_with('/')
            || raw
                .rsplit_once('/')
                .is_some_and(|(_, tail)| tail.is_empty() || tail == ".");
        let mut segments: Vec<PathSegPattern> = Vec::new();
        for seg in raw.split('/') {
            match seg {
                "" | "." => continue,
                ".." => return Err("parent '..' traversal is not allowed in glob".into()),
                other => {
                    let parsed = PathSegPattern::parse(other)?;
                    if matches!(parsed, PathSegPattern::DoubleStar)
                        && matches!(segments.last(), Some(PathSegPattern::DoubleStar))
                    {
                        continue;
                    }
                    segments.push(parsed);
                }
            }
        }
        if segments.is_empty() {
            return Err("empty glob pattern".into());
        }
        let require_dir =
            trailing_dir_marker || matches!(segments.last(), Some(PathSegPattern::DoubleStar));
        Ok(Self {
            segments,
            require_dir,
        })
    }

    /// Evaluates the NFA state vector `dp[0..=segments.len()]` after consuming `path`.
    /// `dp[pi]` is `true` iff `self.segments[0..pi]` can match `path` (with `**` epsilon closure
    /// for non-final `**` segments; a trailing `**` requires >= 1 descendant segment, matching
    /// Cargo's `glob` crate semantics).
    fn eval_prefix(&self, path: &[&str]) -> Vec<bool> {
        let n = self.segments.len();
        let mut dp = vec![false; n + 1];
        dp[0] = true;
        for pi in 0..n {
            if dp[pi] && pi + 1 < n && matches!(self.segments[pi], PathSegPattern::DoubleStar) {
                dp[pi + 1] = true;
            }
        }
        for &seg in path {
            let mut next = vec![false; n + 1];
            for pi in 0..n {
                if !dp[pi] {
                    continue;
                }
                match &self.segments[pi] {
                    PathSegPattern::DoubleStar => {
                        next[pi] = true;
                        if pi + 1 == n {
                            next[n] = true;
                        }
                    }
                    other => {
                        if other.matches(seg) {
                            next[pi + 1] = true;
                        }
                    }
                }
            }
            for pi in 0..n {
                if next[pi] && pi + 1 < n && matches!(self.segments[pi], PathSegPattern::DoubleStar)
                {
                    next[pi + 1] = true;
                }
            }
            dp = next;
        }
        dp
    }

    /// Returns `true` iff directory path `path` itself matches this glob pattern completely.
    pub fn matches_segments(&self, path: &[&str]) -> bool {
        let dp = self.eval_prefix(path);
        dp[self.segments.len()]
    }

    /// Returns `true` iff filesystem entry `path` (directory or regular file per `is_dir`)
    /// matches this glob pattern under Cargo's `glob` crate rules (`extras/*/` and `extras/**`
    /// match directories only and never regular files).
    pub fn matches_entry(&self, path: &[&str], is_dir: bool) -> bool {
        if self.require_dir && !is_dir {
            return false;
        }
        self.matches_segments(path)
    }

    /// Returns `true` iff some proper descendant directory (`path` followed by >= 1 segment)
    /// can still match this glob pattern. Used to prune non-matching subtrees before descending.
    pub fn can_match_descendant(&self, path: &[&str]) -> bool {
        let dp = self.eval_prefix(path);
        dp[..self.segments.len()].iter().any(|&reachable| reachable)
    }
}

/// Normalizes a `[workspace].exclude` entry as a literal normalized relative directory path,
/// matching Cargo semantics (no glob expansion; literal `*`, `?`, `[`, `]`, `{`, `}` characters
/// are retained verbatim as path characters).
pub fn normalize_workspace_exclude(raw: &str) -> std::result::Result<String, String> {
    if raw.contains('\0') || raw.contains('\\') {
        return Err("NUL or backslash path is not allowed".into());
    }
    if raw.starts_with('/') {
        return Err("absolute path is not allowed".into());
    }
    let mut parts = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return Err("parent '..' traversal is not allowed".into()),
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        Ok(".".to_string())
    } else {
        Ok(parts.join("/"))
    }
}

/// Returns `true` when normalized relative path `rel_path` equals or is nested underneath
/// normalized relative directory `prefix` (where `"."` is an ancestor of every workspace path).
pub fn path_starts_with_rel(rel_path: &str, prefix: &str) -> bool {
    prefix == "."
        || rel_path == prefix
        || (rel_path.starts_with(prefix) && rel_path.as_bytes().get(prefix.len()) == Some(&b'/'))
}

/// Returns `true` when `rel_path` equals or is nested underneath any literal normalized
/// directory path in `excludes` (Cargo `[workspace].exclude` semantics; never glob matching).
pub fn is_excluded_path(rel_path: &str, excludes: &[String]) -> bool {
    is_excluded_path_with_literals(rel_path, excludes, &[])
}

/// Cargo-exact `[workspace].exclude` precedence: a path is excluded iff it is covered by a
/// literal entry in `excludes` AND NOT covered by any literal (non-glob) entry in
/// `literal_members` (`WorkspaceRootConfig::is_excluded` semantics).
pub fn is_excluded_path_with_literals(
    rel_path: &str,
    excludes: &[String],
    literal_members: &[String],
) -> bool {
    let excluded = excludes
        .iter()
        .any(|excl| path_starts_with_rel(rel_path, excl));
    if !excluded {
        return false;
    }
    let overridden_by_literal = literal_members
        .iter()
        .any(|mem| path_starts_with_rel(rel_path, mem));
    !overridden_by_literal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_glob_matches_and_prunes_non_matching_prefixes() {
        let g = CargoGlob::parse("crates/*/application").unwrap();
        assert!(!g.matches_segments(&["docs"]));
        assert!(!g.can_match_descendant(&["docs"]));
        assert!(!g.matches_segments(&["crates"]));
        assert!(g.can_match_descendant(&["crates"]));
        assert!(!g.matches_segments(&["crates", "demo"]));
        assert!(g.can_match_descendant(&["crates", "demo"]));
        assert!(g.matches_segments(&["crates", "demo", "application"]));
        assert!(
            !g.can_match_descendant(&["crates", "demo", "application"]),
            "exact leaf match without ** must prune descendants"
        );
        assert!(!g.matches_segments(&["crates", "shared", "observability"]));
        assert!(!g.can_match_descendant(&["crates", "shared", "observability"]));
    }

    #[test]
    fn cargo_glob_doublestar_prefix_pruning() {
        let g = CargoGlob::parse("crates/**/application").unwrap();
        assert!(!g.can_match_descendant(&["docs"]));
        assert!(g.can_match_descendant(&["crates"]));
        assert!(g.matches_segments(&["crates", "application"]));
        assert!(g.can_match_descendant(&["crates", "application"]));
        assert!(g.matches_segments(&["crates", "a", "b", "application"]));
        assert!(g.can_match_descendant(&["crates", "a", "b", "application"]));

        let g_tail = CargoGlob::parse("crates/**").unwrap();
        assert!(!g_tail.can_match_descendant(&["docs"]));
        assert!(
            !g_tail.matches_entry(&["crates"], true),
            "trailing ** requires at least one descendant directory (Cargo parity)"
        );
        assert!(g_tail.can_match_descendant(&["crates"]));
        assert!(
            !g_tail.matches_entry(&["crates", "README.md"], false),
            "trailing ** matches directories only, never regular files"
        );
        assert!(g_tail.matches_entry(&["crates", "x"], true));
        assert!(g_tail.matches_entry(&["crates", "x", "y"], true));
        assert!(g_tail.can_match_descendant(&["crates", "x", "y"]));
    }

    #[test]
    fn cargo_glob_trailing_slash_and_doublestar_require_directories() {
        let star = CargoGlob::parse("extras/*").unwrap();
        assert!(star.matches_entry(&["extras", "README.md"], false));
        assert!(star.matches_entry(&["extras", "sub"], true));

        for pat in ["extras/*/", "extras/*//", "extras/*/."] {
            let dir_only = CargoGlob::parse(pat).unwrap();
            assert!(
                !dir_only.matches_entry(&["extras", "README.md"], false),
                "{pat} must NOT match regular files"
            );
            assert!(
                dir_only.matches_entry(&["extras", "sub"], true),
                "{pat} must match subdirectories"
            );
        }

        let ss = CargoGlob::parse("extras/**").unwrap();
        assert!(!ss.matches_entry(&["extras"], true));
        assert!(!ss.matches_entry(&["extras", "README.md"], false));
        assert!(ss.matches_entry(&["extras", "sub"], true));

        let ss_file = CargoGlob::parse("extras/**/README.md").unwrap();
        assert!(ss_file.matches_entry(&["extras", "README.md"], false));
        assert!(ss_file.matches_entry(&["extras", "sub", "README.md"], false));
    }

    #[test]
    fn cargo_glob_matches_star_question_char_class_and_rejects_malformed() {
        let g1 = CargoGlob::parse("crates/*/application").unwrap();
        assert!(g1.matches_segments(&["crates", "demo", "application"]));
        assert!(!g1.matches_segments(&["crates", "a", "b", "application"]));

        let g2 = CargoGlob::parse("crates/**/app?_[a-c][!0-9]").unwrap();
        assert!(g2.matches_segments(&["crates", "app1_bx"]));
        assert!(g2.matches_segments(&["crates", "x", "y", "appz_ca"]));
        assert!(!g2.matches_segments(&["crates", "app1_b5"]));
        assert!(!g2.matches_segments(&["crates", "app1_dx"]));

        assert!(CargoGlob::parse("crates/[unclosed").is_err());
        assert!(CargoGlob::parse("crates/{a,b}").is_err());
        assert!(CargoGlob::parse("crates/a**b").is_err());
        assert!(CargoGlob::parse("crates/***").is_err());
        assert!(CargoGlob::parse("../outside/*").is_err());
        assert!(CargoGlob::parse("/abs/path").is_err());
    }

    #[test]
    fn cargo_glob_char_class_negation_uses_bang_only_and_treats_caret_as_literal() {
        let caret = CargoGlob::parse("crates/[^x]*/application").unwrap();
        assert!(
            caret.matches_segments(&["crates", "x", "application"]),
            "[^x] must match literal 'x' just like Cargo's glob crate"
        );
        assert!(
            caret.matches_segments(&["crates", "^foo", "application"]),
            "[^x] must match literal '^'"
        );
        assert!(
            !caret.matches_segments(&["crates", "app", "application"]),
            "[^x] must NOT match 'app'"
        );

        let bang = CargoGlob::parse("crates/[!x]*/application").unwrap();
        assert!(
            !bang.matches_segments(&["crates", "x", "application"]),
            "[!x] must exclude 'x'"
        );
        assert!(bang.matches_segments(&["crates", "^foo", "application"]));
        assert!(bang.matches_segments(&["crates", "app", "application"]));
    }

    #[test]
    fn workspace_exclude_matches_literal_normalized_paths_never_globs() {
        let excl_glob_like = vec![normalize_workspace_exclude("crates/oth*").unwrap()];
        assert_eq!(excl_glob_like, vec!["crates/oth*".to_string()]);
        assert!(!is_excluded_path("crates/other", &excl_glob_like));
        assert!(!is_excluded_path("crates/other/sub", &excl_glob_like));
        assert!(is_excluded_path("crates/oth*", &excl_glob_like));

        let excl_literal = vec![normalize_workspace_exclude("./crates/other/").unwrap()];
        assert_eq!(excl_literal, vec!["crates/other".to_string()]);
        assert!(is_excluded_path("crates/other", &excl_literal));
        assert!(is_excluded_path("crates/other/sub", &excl_literal));
        assert!(!is_excluded_path("crates/other2", &excl_literal));

        let excl_root = vec![normalize_workspace_exclude(".").unwrap()];
        assert!(is_excluded_path("crates/any", &excl_root));

        assert!(normalize_workspace_exclude("../outside").is_err());
        assert!(normalize_workspace_exclude("/abs/path").is_err());
    }

    #[test]
    fn literal_members_override_exclude_for_self_and_descendant_subtrees() {
        let excludes = vec!["crates/shared".to_string()];
        let literals = vec![
            "app".to_string(),
            "crates/shared/observability/domain".to_string(),
        ];
        assert!(is_excluded_path_with_literals(
            "crates/shared/legacy/api/src",
            &excludes,
            &literals
        ));
        assert!(!is_excluded_path_with_literals(
            "crates/shared/observability/domain",
            &excludes,
            &literals
        ));
        assert!(!is_excluded_path_with_literals(
            "crates/shared/observability/domain/src",
            &excludes,
            &literals
        ));

        // Literal `helper` overrides `exclude = ["helper/inner"]`, while glob `help*` (not in literals) does not.
        assert!(!is_excluded_path_with_literals(
            "helper/inner",
            &["helper/inner".to_string()],
            &["app".to_string(), "helper".to_string()]
        ));
        assert!(is_excluded_path_with_literals(
            "helper/inner",
            &["helper/inner".to_string()],
            &["app".to_string()]
        ));

        // Explicit literal member equal to exclude path overrides exclude.
        assert!(!is_excluded_path_with_literals(
            "helper",
            &["helper".to_string()],
            &["helper".to_string()]
        ));
    }
}
