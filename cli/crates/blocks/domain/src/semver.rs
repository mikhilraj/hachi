//! Pure SemVer and MSRV compatibility comparisons.

use shared_kernel_domain::error::{HachiError, Result};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        let core = trimmed
            .split(['-', '+'])
            .next()
            .unwrap_or_default()
            .trim_start_matches('v');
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
        })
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
