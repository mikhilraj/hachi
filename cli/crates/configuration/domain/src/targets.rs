//! Target registry and integration contracts.
pub mod words;
pub const ARBITER: &str = "_cross_target";
pub const BLUEPRINT: &str = "_blueprints/_cross_target.md";
pub const REGISTRY: &str = "_cross_target/folder-structures/repo.toml";
pub const INDEX: &str = "_cross_target/design-rules/_cross_target_rules.toml";
pub const LAYOUT: &str = "_cross_target/design-rules/organization/monorepo-layout.toml";
pub const MANIFEST: &str = "product/product.toml";
pub const FEATURES: &str = "product/features/feature-scope.toml";
pub const BUILTIN: &[&str] = &[
    ARBITER,
    "rust-backend",
    "rust-sdk",
    "kotlin-sdk",
    "kotlin-app",
    "c-lib",
];
pub const MIRRORS: &[&str] = &["rust-backend", "rust-sdk", "kotlin-sdk"];
pub const REGISTRY_KEYS: &[&str] = &["roots", "languages", "builds", "status", "mirror"];

pub fn target_folder(name: &str) -> bool {
    !matches!(
        name,
        "config"
            | "product"
            | "stack"
            | "_blueprints"
            | ".github"
            | "scripts"
            | "catalog"
            | "templates"
            | "examples"
            | "repo-scripts"
            | "cli"
            | "skills"
            | "__pycache__"
            | ".git"
            | ".trakr"
    )
}

pub fn root_entry(root: &str) -> &str {
    root.split_inclusive('/').next().unwrap_or("")
}
