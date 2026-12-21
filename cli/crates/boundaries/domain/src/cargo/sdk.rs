//! SDK products opt into a single native command. The default binding
//! library has no process entry point, and generator tools stay in xtask.

use std::collections::BTreeSet;
use std::ops::Bound::{Included, Unbounded};

pub const NATIVE_CLI_POLICY: &str = "native-cli-v1";

/// Facts about the SDK root package, borrowed only while inspecting Cargo.toml.
pub struct SdkRoot<'a> {
    pub name: Option<&'a str>,
    pub lib_name: Option<&'a str>,
    pub native_lib: bool,
    pub autobins_disabled: bool,
    pub declares_binary: bool,
    pub sole_binary: Option<(&'a str, &'a str)>,
    pub cli_feature: bool,
    pub cabi_feature: bool,
}

impl SdkRoot<'_> {
    pub fn check(&self, native: bool, paths: &BTreeSet<String>) -> Result<(), &'static str> {
        if self.cli_feature {
            return Err("SDK generators belong in xtask, the SDK root must have no cli feature");
        }
        let main = paths.contains("sdk/src/main.rs");
        let bin_dir = paths.contains("sdk/src/bin")
            || paths
                .range::<str, _>((Included("sdk/src/bin/"), Unbounded))
                .next()
                .is_some_and(|p| p.starts_with("sdk/src/bin/"));
        if !native {
            if self.declares_binary || main || bin_dir {
                return Err(
                    "the default SDK library has no binary, use packaging.native_cli only for a native SDK",
                );
            }
            return Ok(());
        }
        let Some(project) = self
            .name
            .and_then(|n| n.strip_suffix("-sdk"))
            .filter(|p| !p.is_empty())
        else {
            return Err("native SDK package name must be {project}-sdk");
        };
        if !self.autobins_disabled || bin_dir {
            return Err("native SDK requires package.autobins = false and no sdk/src/bin/ files");
        }
        if !self.native_lib
            || self.cabi_feature
            || !paths.contains("sdk/src/lib.rs")
            || self
                .lib_name
                .is_some_and(|lib| lib.strip_suffix("_sdk") != Some(&project.replace('-', "_")))
        {
            return Err(
                "native SDK requires a tracked src/lib.rs library ({project}_sdk) without FFI or cabi",
            );
        }
        if !main
            || !matches!(self.sole_binary, Some((name, "src/main.rs")) if name.strip_suffix("-cli")==Some(project))
        {
            return Err(
                "native SDK requires one explicit {project}-cli binary at tracked src/main.rs",
            );
        }
        Ok(())
    }
}
