//! Native stack format and the final compatible script-era fingerprints.
//! A manifest chooses a closed set of built-ins. It cannot point to commands.
pub const DIRECTORY: &str = "repo-scripts";
pub const FILE: &str = "gates.toml";
pub const PATH: &str = "repo-scripts/gates.toml";
pub const FORMAT: &str = "engine = \"hachi-native-v1\"";
/// A current engine always requires this module layout in the stack.
pub const MODULE_POLICY: &str = "ddd-v1";

pub fn supported(bytes: &[u8]) -> bool {
    let text = bytes
        .strip_suffix(b"\r\n")
        .or_else(|| bytes.strip_suffix(b"\n"))
        .unwrap_or(bytes);
    text == FORMAT.as_bytes()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Check,
    Boundaries,
    ModuleFiles,
    Rename,
}

impl Operation {
    pub const REPOSITORY: [Self; 3] = [Self::Boundaries, Self::ModuleFiles, Self::Rename];

    pub fn name(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Boundaries => "boundaries",
            Self::ModuleFiles => "module-files",
            Self::Rename => "rename",
        }
    }

    pub fn script(self) -> &'static str {
        match self {
            Self::Check => "check_config.py",
            Self::Boundaries => "check_boundaries.sh",
            Self::ModuleFiles => "check_module_files.sh",
            Self::Rename => "rename.sh",
        }
    }

    pub fn digest(self) -> &'static str {
        match self {
            Self::Check => "7d9e62dd73fc626e536c1ee8e37bdf8064c6c3f2e02255600c4ca183c744e50a",
            Self::Boundaries => "17790d032a4aaabef64f90d68f419182e01c275a66fa3828f17b7ddbdde4193b",
            Self::ModuleFiles => "0f166ae837014434874f1dca08eafabf9f3dc0039b0259ded0bdc2d5e7b09448",
            Self::Rename => "883e0aec244e2db7abec7971a52b3b23dff2852b00cf3cf0598bc272b819f0f6",
        }
    }
}
