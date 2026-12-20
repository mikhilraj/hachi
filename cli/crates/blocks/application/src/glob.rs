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
}

impl CargoGlob {
    pub fn parse(raw: &str) -> std::result::Result<Self, String> {
        if raw.is_empty() || raw.contains('\0') || raw.contains('\\') {
            return Err("empty, NUL, or backslash pattern".into());
        }
        if raw.starts_with('/') {
            return Err("absolute glob path is not allowed".into());
        }
        let mut segments = Vec::new();
        for seg in raw.split('/') {
            match seg {
                "" | "." => continue,
                ".." => return Err("parent '..' traversal is not allowed in glob".into()),
                other => segments.push(PathSegPattern::parse(other)?),
            }
        }
        if segments.is_empty() {
            return Err("empty glob pattern".into());
        }
        Ok(Self { segments })
    }

    /// Evaluates the NFA state vector `dp[0..=segments.len()]` after consuming `path`.
    /// `dp[pi]` is `true` iff `self.segments[0..pi]` can match `path` (with `**` epsilon closure).
    fn eval_prefix(&self, path: &[&str]) -> Vec<bool> {
        let n = self.segments.len();
        let mut dp = vec![false; n + 1];
        dp[0] = true;
        for pi in 0..n {
            if dp[pi] && matches!(self.segments[pi], PathSegPattern::DoubleStar) {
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
                    }
                    other => {
                        if other.matches(seg) {
                            next[pi + 1] = true;
                        }
                    }
                }
            }
            for pi in 0..n {
                if next[pi] && matches!(self.segments[pi], PathSegPattern::DoubleStar) {
                    next[pi + 1] = true;
                }
            }
            dp = next;
        }
        dp
    }

    /// Returns `true` iff `path` itself matches this glob pattern completely.
    pub fn matches_segments(&self, path: &[&str]) -> bool {
        let dp = self.eval_prefix(path);
        dp[self.segments.len()]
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

/// Returns `true` when `rel_path` equals or is nested underneath any literal normalized
/// directory path in `excludes` (Cargo `[workspace].exclude` semantics; never glob matching).
pub fn is_excluded_path(rel_path: &str, excludes: &[String]) -> bool {
    excludes.iter().any(|excl| {
        excl == "."
            || rel_path == excl
            || (rel_path.starts_with(excl.as_str())
                && rel_path.as_bytes().get(excl.len()) == Some(&b'/'))
    })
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
        assert!(g_tail.matches_segments(&["crates"]));
        assert!(g_tail.can_match_descendant(&["crates"]));
        assert!(g_tail.matches_segments(&["crates", "x", "y"]));
        assert!(g_tail.can_match_descendant(&["crates", "x", "y"]));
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
}
