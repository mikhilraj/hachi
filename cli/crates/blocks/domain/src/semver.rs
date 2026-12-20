//! Pure SemVer and MSRV compatibility comparisons.

use shared_kernel_domain::error::{HachiError, Result};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Version {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim().trim_start_matches('v');
        let without_build = trimmed.split('+').next().unwrap_or_default();
        let (core, pre) = match without_build.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
            _ => (without_build, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        if !(2..=3).contains(&parts.len()) {
            return Err(HachiError::InvalidArgument(format!(
                "invalid version '{raw}': expected MAJOR.MINOR or MAJOR.MINOR.PATCH"
            )));
        }
        let major = parts[0].parse::<u64>().map_err(|_| {
            HachiError::InvalidArgument(format!("invalid major version in '{raw}'"))
        })?;
        let minor = parts[1].parse::<u64>().map_err(|_| {
            HachiError::InvalidArgument(format!("invalid minor version in '{raw}'"))
        })?;
        let patch = if parts.len() == 3 {
            parts[2].parse::<u64>().map_err(|_| {
                HachiError::InvalidArgument(format!("invalid patch version in '{raw}'"))
            })?
        } else {
            0
        };
        Ok(Self {
            major,
            minor,
            patch,
            pre,
        })
    }
}

pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    match (Version::parse(a), Version::parse(b)) {
        (Ok(va), Ok(vb)) => va.cmp(&vb),
        _ => a.cmp(b),
    }
}

pub fn msrv_compatible(block_msrv: &str, consumer_msrv: &str) -> Result<bool> {
    let required = Version::parse(block_msrv)?;
    let available = Version::parse(consumer_msrv)?;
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
    }
}
