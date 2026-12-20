//! Pure Cargo workspace member/exclude glob parser and matcher with exact prefix pruning.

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
                    if !matches!(tokens.last(), Some(SegToken::Star)) {
                        tokens.push(SegToken::Star);
                    }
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
                    let negated = if matches!(chars[i], '!' | '^') {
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

/// Returns `true` when `rel_segments` or any of its ancestor directory prefixes matches `excludes`.
pub fn is_excluded_path(rel_segments: &[&str], excludes: &[CargoGlob]) -> bool {
    for pat in excludes {
        for end in 1..=rel_segments.len() {
            if pat.matches_segments(&rel_segments[..end]) {
                return true;
            }
        }
    }
    false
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
        assert!(CargoGlob::parse("../outside/*").is_err());
        assert!(CargoGlob::parse("/abs/path").is_err());
    }
}
