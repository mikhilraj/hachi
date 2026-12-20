//! Run one module-file inspection over the tracked files in a Git work tree.
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::EntryKind;
use shared_repository_infrastructure::tracked::{Index, Worktree, read_bytes};
use std::path::Path;

pub fn run(root: &Path) -> Result<Vec<String>> {
    run_with_index(root, Index::Git)
}

pub fn run_with_index(root: &Path, index: Index) -> Result<Vec<String>> {
    let worktree = Worktree::open(root, index)?;
    let mut issues = Vec::new();
    // Worktree visits the index in path order. A module has no dependency on
    // another module's contents, so retain just one file's source at a time.
    worktree.visit(crate::is_input, |path, kind, file| {
        if kind.is_none() || !crate::is_input(path) {
            return Ok(());
        }
        if kind != Some(EntryKind::File) {
            return Err(HachiError::GateScope(format!(
                "not a regular module file: {path}"
            )));
        }
        let bytes = read_bytes(file.expect("selected regular file"), path)?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| HachiError::GateScope(format!("module is not UTF-8: {path}")))?;
        issues.extend(crate::check([(path, text)]));
        Ok(())
    })?;
    Ok(issues)
}
