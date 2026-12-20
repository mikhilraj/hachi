//! Ownership of the contracts workspace is shared by validation, boundary checks and scaffolding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractMode {
    Workspace,
    Artifact,
}

impl ContractMode {
    /// For a present descriptor, an omitted field defaults to workspace.
    /// A present non-string field (Some(None)) is invalid.
    pub fn declared(field: Option<Option<&str>>) -> Result<Self, &'static str> {
        match field {
            None | Some(Some("workspace")) => Ok(Self::Workspace),
            Some(Some("artifact")) => Ok(Self::Artifact),
            _ => Err("unknown contracts mode"),
        }
    }

    /// A lock alone identifies a consumer. A workspace descriptor beside a
    /// lock is ambiguous, so do not authorize producer operations.
    pub fn resolve(pin: Option<Self>, locked: bool) -> Result<Self, &'static str> {
        match (pin, locked) {
            (Some(Self::Workspace), true) => {
                Err("workspace mode conflicts with artifact contracts.lock.json")
            }
            (Some(Self::Artifact), _) | (None, true) => Ok(Self::Artifact),
            _ => Ok(Self::Workspace),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ContractMode::{self, Artifact, Workspace};

    #[test]
    fn only_absent_descriptors_defer_to_a_neutral_lock() {
        assert_eq!(ContractMode::declared(None), Ok(Workspace));
        assert_eq!(
            ContractMode::declared(Some(Some("workspace"))),
            Ok(Workspace)
        );
        assert_eq!(ContractMode::declared(Some(Some("artifact"))), Ok(Artifact));
        assert!(ContractMode::declared(Some(Some("unknown"))).is_err());
        assert!(ContractMode::declared(Some(None)).is_err());
        assert_eq!(ContractMode::resolve(None, false), Ok(Workspace));
        assert_eq!(ContractMode::resolve(None, true), Ok(Artifact));
        assert_eq!(ContractMode::resolve(Some(Workspace), false), Ok(Workspace));
        assert!(ContractMode::resolve(Some(Workspace), true).is_err());
        for locked in [true, false] {
            assert_eq!(ContractMode::resolve(Some(Artifact), locked), Ok(Artifact));
        }
    }
}
