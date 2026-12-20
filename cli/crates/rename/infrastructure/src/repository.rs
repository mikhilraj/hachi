use crate::{Report, positions::Positions};
use rename_application::Scan;
use rename_domain::{Identity, excluded};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::{Dir, EntryKind};
use shared_platform_infrastructure::proc::MAX_OUTPUT_BYTES;
use shared_repository_infrastructure::tracked::{Index, Worktree, read_bytes};
use shared_serialization_infrastructure::cargo_toml::{Document, Item};
use std::{
    fs::File,
    io::{Read, Seek},
    path::Path,
};

const RULES: &str = "_cross_target/design-rules/naming/project-identity.toml";

fn config(text: &str) -> Option<Identity> {
    let doc = Document::parse(text).ok()?;
    Identity::from_fields(|key| {
        ["project", "identity"]
            .into_iter()
            .filter_map(|name| doc.get(name)?.as_table_like()?.get(key)?.as_str())
            .next()
            .or_else(|| doc.get(key).and_then(Item::as_str))
            .unwrap_or_default()
            .to_owned()
    })
}

fn error(message: impl std::fmt::Display) -> Report {
    Report {
        code: 2,
        stdout: String::new(),
        stderr: format!("rename.sh: {message}\n"),
    }
}

fn inspect(root: &Path, stack: &Path, check: bool, debug: bool, index: Index) -> Result<Report> {
    let dir = Dir::open(root)?;
    let cfg = if dir.kind(".hachi")?.is_none() && dir.kind(".code-generation-config")?.is_some() {
        ".code-generation-config"
    } else {
        ".hachi"
    };
    let project = format!("{cfg}/config/project.toml");
    let (_, Some(file)) = dir.tracked_file(&project, true)? else {
        return Ok(error(format!("missing config file: {project}")));
    };
    let rules_path = stack.join(RULES);
    let rules_kind = if let Ok(relative) = rules_path.strip_prefix(root) {
        let path = relative
            .to_str()
            .ok_or_else(|| HachiError::PathEscape(relative.display().to_string()))?;
        #[cfg(windows)]
        let path = &path.replace('\\', "/");
        dir.tracked_file(path, false)?.0
    } else {
        Dir::open(stack)?.tracked_file(RULES, false)?.0
    };
    if rules_kind != Some(EntryKind::File) {
        return Ok(error(format!(
            "missing config file: {}",
            stack.join(RULES).display()
        )));
    }
    // The previous identity is unavailable. The historical command deliberately
    // refuses to rewrite tracked files and emits its plan on stdout.
    if !check {
        return Ok(Report {
            code: 2,
            stdout: include_str!("plan.txt").into(),
            stderr: String::new(),
        });
    }
    let bytes = read_bytes(file, &project)?;
    let Some(id) = std::str::from_utf8(&bytes).ok().and_then(config) else {
        return Ok(error(
            "config/project.toml must set name, display_name, env_prefix and c_prefix",
        ));
    };
    let rules = Positions::new(&id).map_err(|_| {
        HachiError::InvalidManifest("project identity exceeds pattern limits".into())
    })?;
    let tree = Worktree::open(root, index)?;
    let mut scan = Scan::new(&id, debug, MAX_OUTPUT_BYTES);
    tree.visit(
        |path| !excluded(path),
        |path, _, file| {
            if excluded(path) {
                return Ok(());
            }
            let file = file.ok_or_else(|| {
                HachiError::GateScope(format!(
                    "cannot read tracked file {}: missing or not a regular file",
                    path.replace('\n', "\\n")
                ))
            })?;
            let executable = executable(&file, path)?;
            let data = read_source(file, path)?;
            scan.file(
                path,
                executable,
                &data,
                |text| rules.mask(path, text),
                |line, key| rules.allowed(line, key),
            );
            Ok(())
        },
    )?;
    Ok(scan.finish())
}

/// Probe the binary prefix on the same file descriptor before applying the
/// shared source limit. A large binary asset does not need to fit in memory.
fn read_source(mut file: File, path: &str) -> Result<Vec<u8>> {
    let mut head = Vec::new();
    file.by_ref()
        .take(8192)
        .read_to_end(&mut head)
        .map_err(|e| HachiError::io(path, e))?;
    if head.len() < 8192 || head.contains(&0) {
        return Ok(head);
    }
    file.rewind().map_err(|e| HachiError::io(path, e))?;
    read_bytes(file, path)
}

#[cfg(unix)]
fn executable(file: &File, path: &str) -> Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    let mode = file
        .metadata()
        .map_err(|e| HachiError::io(path, e))?
        .permissions()
        .mode();
    Ok(mode & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable(_: &File, _: &str) -> Result<bool> {
    Ok(false)
}

pub fn run(root: &Path, stack: &Path, check: bool, debug: bool) -> Result<Report> {
    run_with_index(root, stack, check, debug, Index::Git)
}

pub fn run_with_index(
    root: &Path,
    stack: &Path,
    check: bool,
    debug: bool,
    index: Index,
) -> Result<Report> {
    match inspect(root, stack, check, debug, index) {
        Err(HachiError::GateScope(message)) => Ok(error(message)),
        Err(HachiError::Git(message)) => {
            let Some(git) = message.strip_prefix("git ls-files failed or incomplete: ") else {
                return Ok(error(message));
            };
            let mut report = error("git ls-files failed");
            if !git.is_empty() {
                report.stderr = format!("{git}\n{}", report.stderr);
            }
            Ok(report)
        }
        Err(HachiError::Io { path, source }) => {
            let shown = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\n', "\\n");
            let reason = source.to_string();
            let reason = reason.split(" (os error ").next().unwrap_or(&reason);
            Ok(error(format!("cannot read tracked file {shown}: {reason}")))
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_then_identity_then_root_and_toml_11_escapes() {
        let config = config(
            r#"project={ name="demo-app", nested={env_prefix='wrong'}, display_name="Demo\x41" }
identity={display_name="wrong", env_prefix="DEMO"}
c_prefix="demo""#,
        )
        .unwrap();
        assert_eq!(config.pascal, "DemoApp");
        assert_eq!(config.display, "DemoA");
        assert_eq!(config.env, "DEMO");
        assert_eq!(config.values(), ["demo-app", "demoa", "demo"]);
    }
}
