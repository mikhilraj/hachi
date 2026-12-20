//! Impact query scope and traversal limits.
use crate::paths::relative;
use shared_kernel_domain::error::{HachiError, Result};
#[derive(Default)]
pub struct ImpactFilter<'a> {
    pub paths: &'a [&'a str],
    pub contract: Option<&'a str>,
    pub rule: Option<&'a str>,
    pub target: Option<&'a str>,
}

impl ImpactFilter<'_> {
    pub fn validate(&self, depth: usize) -> Result<()> {
        if self.paths.is_empty()
            && self.target.is_none()
            && self.contract.is_none()
            && self.rule.is_none()
        {
            return Err(HachiError::InvalidArgument(
                "provide at least one path, contract, rule or target".into(),
            ));
        }
        if !(1..=4).contains(&depth) {
            return Err(HachiError::InvalidArgument(
                "max_depth must be in 1..=4".into(),
            ));
        }
        for path in self
            .paths
            .iter()
            .copied()
            .chain(self.rule)
            .chain(self.contract)
        {
            relative(path)?;
        }
        Ok(())
    }
}
