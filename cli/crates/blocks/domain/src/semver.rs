//! Pure SemVer 2.0.0 and MSRV compatibility parsing and comparisons.

use shared_kernel_domain::error::{HachiError, Result};
use std::cmp::Ordering;

/// One dot-separated SemVer 2.0.0 pre-release identifier.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PreIdent {
    /// Purely numeric identifier with no leading zeroes (compared numerically as an unsigned
    /// integer of arbitrary length).
    Numeric(String),
    /// Alphanumeric/hyphen identifier containing at least one non-digit ASCII character
    /// (compared lexically in ASCII sort order).
    AlphaNumeric(String),
}

impl Ord for PreIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.len().cmp(&b.len()).then_with(|| a.cmp(b)),
            (Self::Numeric(_), Self::AlphaNumeric(_)) => Ordering::Less,
            (Self::AlphaNumeric(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::AlphaNumeric(a), Self::AlphaNumeric(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<PreIdent>,
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(other.pre.iter()) {
                        let ord = a.cmp(b);
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_numeric_part(part: &str, label: &str, raw: &str) -> Result<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(HachiError::InvalidArgument(format!(
            "invalid {label} version in '{raw}': expected ASCII digits"
        )));
    }
    if part.len() > 1 && part.starts_with('0') {
        return Err(HachiError::InvalidArgument(format!(
            "invalid {label} version in '{raw}': leading zeroes are not allowed"
        )));
    }
    part.parse::<u64>().map_err(|_| {
        HachiError::InvalidArgument(format!("invalid {label} version in '{raw}': out of range"))
    })
}

fn validate_semver_build(build: &str, raw: &str) -> Result<()> {
    if build.is_empty() {
        return Err(HachiError::InvalidArgument(format!(
            "invalid SemVer '{raw}': empty build metadata after '+'"
        )));
    }
    for ident in build.split('.') {
        if ident.is_empty() {
            return Err(HachiError::InvalidArgument(format!(
                "invalid SemVer '{raw}': empty build metadata identifier"
            )));
        }
        if !ident
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(HachiError::InvalidArgument(format!(
                "invalid SemVer '{raw}': invalid character in build metadata '{ident}'"
            )));
        }
    }
    Ok(())
}

fn parse_semver_pre(pre_raw: &str, raw: &str) -> Result<Vec<PreIdent>> {
    if pre_raw.is_empty() {
        return Err(HachiError::InvalidArgument(format!(
            "invalid SemVer '{raw}': empty pre-release after '-'"
        )));
    }
    let mut idents = Vec::new();
    for ident in pre_raw.split('.') {
        if ident.is_empty() {
            return Err(HachiError::InvalidArgument(format!(
                "invalid SemVer '{raw}': empty pre-release identifier"
            )));
        }
        if !ident
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(HachiError::InvalidArgument(format!(
                "invalid SemVer '{raw}': invalid character in pre-release identifier '{ident}'"
            )));
        }
        if ident.bytes().all(|b| b.is_ascii_digit()) {
            if ident.len() > 1 && ident.starts_with('0') {
                return Err(HachiError::InvalidArgument(format!(
                    "invalid SemVer '{raw}': numeric pre-release identifier '{ident}' must not have leading zeroes"
                )));
            }
            idents.push(PreIdent::Numeric(ident.to_string()));
        } else {
            idents.push(PreIdent::AlphaNumeric(ident.to_string()));
        }
    }
    Ok(idents)
}

impl Version {
    /// Strict SemVer 2.0.0 parser (`MAJOR.MINOR.PATCH[-prerelease][+build]`).
    ///
    /// Rejects whitespace, version range operators (`^`, `~`, `>=`, `=`, `*`), `v` prefixes,
    /// leading zeroes on numeric core or pre-release identifiers, empty identifiers, and any
    /// non-SemVer characters. Build metadata is validated and ignored for precedence.
    pub fn parse_semver(raw: &str) -> Result<Self> {
        if raw.is_empty() || raw != raw.trim() {
            return Err(HachiError::InvalidArgument(format!(
                "invalid SemVer '{raw}': empty or contains leading/trailing whitespace"
            )));
        }
        let (without_build, build_opt) = match raw.split_once('+') {
            Some((head, build)) => (head, Some(build)),
            None => (raw, None),
        };
        if let Some(build) = build_opt {
            validate_semver_build(build, raw)?;
        }
        let (core, pre) = match without_build.split_once('-') {
            Some((c, p)) => (c, parse_semver_pre(p, raw)?),
            None => (without_build, Vec::new()),
        };
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return Err(HachiError::InvalidArgument(format!(
                "invalid SemVer '{raw}': expected exact MAJOR.MINOR.PATCH"
            )));
        }
        let major = parse_numeric_part(parts[0], "major", raw)?;
        let minor = parse_numeric_part(parts[1], "minor", raw)?;
        let patch = parse_numeric_part(parts[2], "patch", raw)?;
        Ok(Self {
            major,
            minor,
            patch,
            pre,
        })
    }

    /// Strict Cargo `rust-version` / MSRV parser (`MAJOR.MINOR` or `MAJOR.MINOR.PATCH`).
    pub fn parse_msrv(raw: &str) -> Result<Self> {
        if raw.is_empty() || raw != raw.trim() {
            return Err(HachiError::InvalidArgument(format!(
                "invalid MSRV '{raw}': empty or contains leading/trailing whitespace"
            )));
        }
        let parts: Vec<&str> = raw.split('.').collect();
        if !(2..=3).contains(&parts.len()) {
            return Err(HachiError::InvalidArgument(format!(
                "invalid MSRV '{raw}': expected MAJOR.MINOR or MAJOR.MINOR.PATCH"
            )));
        }
        let major = parse_numeric_part(parts[0], "major", raw)?;
        let minor = parse_numeric_part(parts[1], "minor", raw)?;
        let patch = if parts.len() == 3 {
            parse_numeric_part(parts[2], "patch", raw)?
        } else {
            0
        };
        Ok(Self {
            major,
            minor,
            patch,
            pre: Vec::new(),
        })
    }

    /// Parse either an exact SemVer 2.0.0 string or a two-component `MAJOR.MINOR` version.
    pub fn parse(raw: &str) -> Result<Self> {
        Self::parse_semver(raw).or_else(|_| Self::parse_msrv(raw))
    }
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    match (Version::parse_semver(a), Version::parse_semver(b)) {
        (Ok(va), Ok(vb)) => va.cmp(&vb),
        _ => match (Version::parse(a), Version::parse(b)) {
            (Ok(va), Ok(vb)) => va.cmp(&vb),
            _ => a.cmp(b),
        },
    }
}

pub fn msrv_compatible(block_msrv: &str, consumer_msrv: &str) -> Result<bool> {
    let required = Version::parse_msrv(block_msrv)?;
    let available = Version::parse_msrv(consumer_msrv)?;
    Ok(required <= available)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msrv_comparison_enforces_exact_ordering() {
        assert!(msrv_compatible("1.89", "1.89").unwrap());
        assert!(msrv_compatible("1.85.0", "1.89").unwrap());
        assert!(!msrv_compatible("1.90", "1.89").unwrap());
        assert!(msrv_compatible("1.89.0", "1.90.1").unwrap());
        assert!(msrv_compatible("invalid", "1.89").is_err());
        assert!(msrv_compatible("^1.89", "1.89").is_err());
        assert!(msrv_compatible("01.89", "1.89").is_err());
    }

    #[test]
    fn semver_precedence_implements_full_semver_2_0_0_ordering() {
        let ordered = [
            "0.1.0-1",
            "0.1.0-2",
            "0.1.0-10",
            "0.1.0-alpha",
            "0.1.0-alpha.1",
            "0.1.0-alpha.2",
            "0.1.0-alpha.10",
            "0.1.0-alpha.beta",
            "0.1.0-beta",
            "0.1.0-beta.2",
            "0.1.0-beta.11",
            "0.1.0-rc.1",
            "0.1.0-rc.2",
            "0.1.0-rc.10",
            "0.1.0",
            "0.1.1",
            "0.2.0",
            "1.0.0-alpha",
            "1.0.0",
        ];
        for pair in ordered.windows(2) {
            let a = Version::parse_semver(pair[0]).unwrap();
            let b = Version::parse_semver(pair[1]).unwrap();
            assert_eq!(
                a.cmp(&b),
                Ordering::Less,
                "expected {} < {}",
                pair[0],
                pair[1]
            );
            assert_eq!(compare_versions(pair[0], pair[1]), Ordering::Less);
            assert_eq!(compare_versions(pair[1], pair[0]), Ordering::Greater);
        }

        // Build metadata is validated and ignored for precedence.
        let b1 = Version::parse_semver("0.1.0-rc.10+build.001").unwrap();
        let b2 = Version::parse_semver("0.1.0-rc.10+build.999").unwrap();
        assert_eq!(b1.cmp(&b2), Ordering::Equal);
        assert_eq!(
            compare_versions("0.1.0+sha.aaa", "0.1.0+sha.zzz"),
            Ordering::Equal
        );
    }

    #[test]
    fn semver_parser_rejects_range_operators_leading_zeroes_and_malformed_identifiers() {
        for bad in [
            "",
            " 0.1.0",
            "0.1.0 ",
            "v0.1.0",
            "^0.1.0",
            "~0.1.0",
            ">=0.1.0",
            "=0.1.0",
            "0.1",
            "0.1.0.0",
            "01.0.0",
            "0.01.0",
            "0.1.00",
            "0.1.0-",
            "0.1.0+",
            "0.1.0-rc..1",
            "0.1.0-rc.01",
            "0.1.0-rc_1",
            "0.1.0+build..1",
            "0.1.0+build_1",
        ] {
            assert!(
                Version::parse_semver(bad).is_err(),
                "expected invalid SemVer {bad:?} to be rejected"
            );
        }
    }
}
