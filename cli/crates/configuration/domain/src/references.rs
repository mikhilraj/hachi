//! Path roles and citation outcomes. A future target is different from a
//! missing file inside a generated target.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State<'a> {
    Found,
    Missing,
    Pending(&'a str),
    Outside,
}
impl State<'_> {
    pub fn problem(self) -> String {
        match self {
            Self::Outside => "resolves outside the config root".into(),
            Self::Pending(t) => format!("points into {t}/, not generated yet"),
            Self::Missing => "does not exist".into(),
            Self::Found => unreachable!("only failed references need a problem"),
        }
    }
}

pub fn anchor(value: &str) -> Option<&str> {
    value
        .strip_prefix(".hachi/")
        .or_else(|| value.strip_prefix(".code-generation-config/"))
}

pub fn rule_owner(path: &str) -> Option<&str> {
    path.strip_prefix("product/overrides/")
        .unwrap_or(path)
        .split_once('/')
        .map(|p| p.0)
}

pub fn comment_template(declaration: &str, reference: &str) -> Option<String> {
    let suffix = reference.strip_prefix("comment-structures/")?;
    if reference.contains("/_template/") {
        return None;
    }
    let parts = declaration
        .strip_prefix("product/overrides/")
        .unwrap_or(declaration);
    let mut parts = parts.split('/');
    let _target = parts.next()?;
    if parts.next()? != "code-structures" {
        return None;
    }
    let _language = parts.next()?;
    let group = parts.next()?;
    (parts.next()? == "_template").then(|| format!("comment-structures/{group}/_template/{suffix}"))
}

pub fn repo_file(name: &str) -> bool {
    matches!(
        name,
        "Cargo.toml"
            | "rust-toolchain.toml"
            | "config.toml"
            | "nextest.toml"
            | "dependency-owners.toml"
            | "libs.versions.toml"
            | "uniffi.toml"
            | "cbindgen.toml"
            | "clippy.toml"
            | "rustfmt.toml"
            | ".rustfmt.toml"
            | "deny.toml"
            | "taplo.toml"
            | "pyproject.toml"
            | "ruff.toml"
            | "project-config.toml"
            | "hachi.toml"
            | "contracts.toml"
    )
}

pub fn repo_dir(name: &str) -> bool {
    matches!(
        name,
        "backend"
            | "sdk"
            | "android"
            | "contracts"
            | "c"
            | "workers"
            | "ios"
            | "src"
            | "crates"
            | "tests"
            | "configs"
            | "migrations"
            | "xtask"
            | "fuzz"
            | ".cargo"
            | ".config"
            | "gradle"
            | "build-logic"
            | "app"
            | "feature"
            | "core"
            | "scripts"
    )
}
