//! Guard Hachi's production source ownership and direct dependencies.
//! Cargo expands workspace inheritance and reports the real package name even
//! for renamed, optional and target-specific declarations. Inspect every row,
//! including build and dev dependencies, without resolving a host feature set.
use shared_architecture_domain::layers::Layer;
use shared_serialization_infrastructure::serde::Deserialize;
use shared_serialization_infrastructure::serde_json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct Workspace {
    workspace_root: PathBuf,
    workspace_members: BTreeSet<String>,
    packages: Vec<Package>,
}

#[derive(Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct Package {
    id: String,
    name: String,
    manifest_path: PathBuf,
    targets: Vec<Target>,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct Target {
    #[serde(default)]
    kind: Vec<String>,
    src_path: PathBuf,
}

#[derive(Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct Dependency {
    name: String,
    rename: Option<String>,
    path: Option<PathBuf>,
    source: Option<String>,
    kind: Option<String>,
    target: Option<String>,
    optional: bool,
    features: Vec<String>,
}

#[derive(Debug, PartialEq)]
enum Role {
    Cli,
    Devtools,
    Crate {
        owner: String,
        shared: bool,
        layer: Layer,
    },
}

fn role(name: &str, manifest: &Path) -> Option<Role> {
    let parts = manifest
        .iter()
        .map(|part| part.to_str())
        .collect::<Option<Vec<_>>>()?;
    let (owner, shared, layer) = match parts.as_slice() {
        ["Cargo.toml"] if name == "hachi" => return Some(Role::Cli),
        ["xtask", "Cargo.toml"] if name == "hachi-devtools" => return Some(Role::Devtools),
        ["crates", owner, layer, "Cargo.toml"]
            if *owner != "shared" && !owner.starts_with("shared-") =>
        {
            (*owner, false, *layer)
        }
        ["crates", "shared", owner, layer, "Cargo.toml"] => (*owner, true, *layer),
        _ => return None,
    };
    let prefix = if shared { "shared-" } else { "" };
    // Cargo exposes dashes as underscores in Rust. Keep one physical spelling
    // so a feature cannot masquerade as a shared capability in imports.
    if owner.contains('_')
        || owner.is_empty()
        || layer == "api"
        || name != format!("{prefix}{owner}-{layer}")
    {
        return None;
    }
    Some(Role::Crate {
        owner: owner.into(),
        shared,
        layer: Layer::parse(layer)?,
    })
}

fn local(from: &Role, to: &Role, kind: Option<&str>) -> bool {
    use Layer::*;
    let Role::Crate {
        owner,
        shared,
        layer,
    } = to
    else {
        return false;
    };
    match from {
        // Consumer binaries and contributor tooling have separate composition
        // roots. Neither may acquire the other's implementation by aliasing it.
        Role::Devtools => {
            !shared
                && owner == "structures"
                && matches!(layer, Domain | Application | Infrastructure)
        }
        Role::Cli if *shared => {
            matches!(
                (owner.as_str(), *layer),
                ("architecture" | "kernel" | "stack", Domain)
                    | (
                        "digest" | "platform" | "repository" | "serialization" | "stack",
                        Infrastructure
                    )
                    | ("cli", Presentation)
            ) || (kind == Some("dev")
                && matches!(
                    (owner.as_str(), *layer),
                    ("archive" | "syntax" | "text", Infrastructure)
                ))
        }
        Role::Cli => matches!(
            (owner.as_str(), *layer),
            ("workflow", Domain | Application)
                | (
                    "blocks" | "release" | "configuration",
                    Application | Infrastructure
                )
                | ("blocks" | "configuration" | "catalog" | "mcp", Presentation)
                | (
                    "boundaries"
                        | "catalog"
                        | "contracts"
                        | "declarations"
                        | "gates"
                        | "mcp"
                        | "module-files"
                        | "rename",
                    Infrastructure
                )
        ),
        Role::Crate {
            owner: source,
            shared: is_shared,
            layer: src,
        } => {
            // A shared owner never imports a product feature. Same-layer
            // reuse belongs to shared capabilities, never peer features.
            (*shared || (!is_shared && source == owner))
                && (src.allows(*layer) || (*shared && src == layer && from != to))
        }
    }
}

fn external(from: &str, dep: &Dependency) -> bool {
    let owner = match dep.name.as_str() {
        "thiserror" => "shared-kernel-domain",
        "libc" => "shared-platform-infrastructure",
        "syn" | "proc-macro2" | "rustpython-parser" | "rustpython-ast" | "unicode-ident" => {
            "shared-syntax-infrastructure"
        }
        "regex" | "fancy-regex" | "unicode-normalization" => "shared-text-infrastructure",
        "tar" | "flate2" => "shared-archive-infrastructure",
        "sha2" => "shared-digest-infrastructure",
        "toml" | "toml_edit" | "serde_json" => "shared-serialization-infrastructure",
        "clap" => "shared-cli-presentation",
        "petgraph" => "shared-graph-infrastructure",
        "serde" if dep.features.iter().any(|f| f == "derive") => {
            "shared-serialization-infrastructure"
        }
        _ => return false,
    };
    from == owner
}

type Members = BTreeMap<String, (PathBuf, Role)>;

fn allowed(members: &Members, from: &str, dep: &Dependency) -> bool {
    match (&dep.path, &dep.source) {
        (Some(path), None) => members.get(&dep.name).is_some_and(|(dir, to)| {
            path.canonicalize().as_ref().ok() == Some(dir)
                && local(&members[from].1, to, dep.kind.as_deref())
        }),
        (None, Some(_)) => !members.contains_key(&dep.name) && external(from, dep),
        _ => false,
    }
}

type Owners<'a> = BTreeMap<PathBuf, &'a str>;

fn source_owner<'a>(owners: &Owners<'a>, path: &Path) -> Option<&'a str> {
    path.canonicalize()
        .ok()?
        .ancestors()
        .find_map(|dir| owners.get(dir).copied())
}

fn check_source(
    owners: &Owners<'_>,
    package: &str,
    path: &Path,
    source: &str,
    errors: &mut Vec<String>,
) {
    let paths = shared_syntax_infrastructure::rust::source_paths(path, source)
        .unwrap_or_else(|e| panic!("cannot parse {}: {e}", path.display()));
    for (line, raw) in paths {
        let dest = path.parent().unwrap().join(&raw);
        let owner = source_owner(owners, &dest);
        if owner != Some(package) {
            errors.push(format!(
                "{package} {}:{line}: {raw} belongs to {}",
                path.display(),
                owner.unwrap_or("no resolved workspace member"),
            ));
        }
    }
}

fn violations(workspace: Workspace) -> Vec<String> {
    let root = workspace.workspace_root.canonicalize().unwrap();
    assert_eq!(
        root,
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .canonicalize()
            .unwrap()
    );
    let mut ids = workspace.workspace_members;
    let mut members = Members::new();
    let mut owners = BTreeMap::new();
    for pkg in &workspace.packages {
        assert!(ids.remove(&pkg.id), "unexpected member {}", pkg.id);
        let path = pkg.manifest_path.canonicalize().unwrap();
        let owner = path
            .strip_prefix(&root)
            .ok()
            .and_then(|p| role(&pkg.name, p))
            .unwrap_or_else(|| panic!("invalid owner {} at {}", pkg.name, path.display()));
        let dir = path.parent().unwrap().to_owned();
        owners.insert(dir.clone(), pkg.name.as_str());
        assert!(
            members.insert(pkg.name.clone(), (dir, owner)).is_none(),
            "duplicate {}",
            pkg.name
        );
    }
    assert!(ids.is_empty(), "missing metadata for {ids:?}");
    assert!(members.contains_key("hachi"));
    let mut errors = Vec::new();
    for pkg in &workspace.packages {
        // Cargo can redirect any target independently of its manifest. The
        // nearest physical member wins, including under the root CLI package.
        let src = members[&pkg.name].0.join("src");
        let mut production = Vec::new();
        if src.is_dir() {
            production.push(src.clone());
        }
        for target in &pkg.targets {
            let owner = source_owner(&owners, &target.src_path);
            if owner != Some(pkg.name.as_str()) {
                errors.push(format!(
                    "{} target {} belongs to {}",
                    pkg.name,
                    target.src_path.display(),
                    owner.unwrap_or("no resolved workspace member"),
                ));
            } else if target
                .kind
                .iter()
                .any(|k| !matches!(k.as_str(), "test" | "example" | "bench"))
                && !target.src_path.starts_with(&src)
            {
                production.push(target.src_path.clone());
            }
        }
        // Cargo metadata does not enumerate #[path] modules or include! input.
        while let Some(path) = production.pop() {
            if path.is_symlink() && source_owner(&owners, &path) != Some(pkg.name.as_str()) {
                errors.push(format!(
                    "{} source link {} leaves its package",
                    pkg.name,
                    path.display()
                ));
            } else if path.is_dir() && !path.is_symlink() {
                for entry in path.read_dir().unwrap() {
                    let entry = entry.unwrap();
                    let kind = entry.file_type().unwrap();
                    if kind.is_dir()
                        || kind.is_symlink() && entry.path().is_dir()
                        || entry.path().extension().is_some_and(|s| s == "rs")
                    {
                        production.push(entry.path());
                    }
                }
            } else if path.is_file() {
                let source = std::fs::read_to_string(&path).unwrap();
                check_source(&owners, &pkg.name, &path, &source, &mut errors);
            }
        }
        for dep in &pkg.dependencies {
            if !allowed(&members, &pkg.name, dep) {
                errors.push(format!(
                    "{} -> {} (alias {:?}, {}, optional={}, target {:?}, path {:?})",
                    pkg.name,
                    dep.name,
                    dep.rename,
                    dep.kind.as_deref().unwrap_or("normal"),
                    dep.optional,
                    dep.target,
                    dep.path,
                ));
            }
        }
    }
    errors
}

#[test]
fn workspace_edges_have_canonical_owners() {
    let output = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "metadata",
            "--locked",
            "--offline",
            "--no-deps",
            "--format-version",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let errors = violations(serde_json::from_slice(&output.stdout).unwrap());
    assert!(
        errors.is_empty(),
        "workspace ownership violations:\n{}",
        errors.join("\n")
    );
}

#[test]
fn names_cannot_grant_ownership_to_another_path() {
    assert_eq!(
        role("hachi-devtools", Path::new("xtask/Cargo.toml")),
        Some(Role::Devtools)
    );
    for (name, path) in [
        ("hachi", "xtask/Cargo.toml"),
        ("hachi-devtools", "tools/Cargo.toml"),
        (
            "shared-syntax-infrastructure",
            "crates/shared-syntax/infrastructure/Cargo.toml",
        ),
        (
            "shared_syntax-infrastructure",
            "crates/shared_syntax/infrastructure/Cargo.toml",
        ),
        ("a-domain", "crates/a/infrastructure/Cargo.toml"),
        ("a-api", "crates/a/api/Cargo.toml"),
    ] {
        assert!(role(name, Path::new(path)).is_none(), "{name} at {path}");
    }
}

#[test]
fn layers_cannot_reach_roots_peer_features_or_outer_owners() {
    let domain = role("a-domain", Path::new("crates/a/domain/Cargo.toml")).unwrap();
    let app = role(
        "a-application",
        Path::new("crates/a/application/Cargo.toml"),
    )
    .unwrap();
    let peer = role("b-domain", Path::new("crates/b/domain/Cargo.toml")).unwrap();
    let infra = role(
        "shared-x-infrastructure",
        Path::new("crates/shared/x/infrastructure/Cargo.toml"),
    )
    .unwrap();
    let shared = role(
        "shared-x-domain",
        Path::new("crates/shared/x/domain/Cargo.toml"),
    )
    .unwrap();
    assert!(local(&app, &domain, None) && local(&domain, &shared, None));
    assert!(!local(&domain, &infra, None));
    assert!(!local(&app, &infra, None));
    assert!(!local(&shared, &domain, None));
    assert!(!local(&domain, &app, None));
    assert!(!local(&app, &peer, None));
    assert!(!local(&app, &Role::Cli, None));
}

#[test]
fn composition_roots_only_wire_their_respective_owners() {
    let owner = |name: &str, path: &str| role(name, Path::new(path)).unwrap();
    let tool = owner(
        "structures-application",
        "crates/structures/application/Cargo.toml",
    );
    let cli = owner(
        "gates-infrastructure",
        "crates/gates/infrastructure/Cargo.toml",
    );
    let policy = owner("gates-domain", "crates/gates/domain/Cargo.toml");
    let syntax = owner(
        "shared-syntax-infrastructure",
        "crates/shared/syntax/infrastructure/Cargo.toml",
    );
    assert!(local(&Role::Devtools, &tool, None));
    assert!(local(&Role::Cli, &cli, None));
    for kind in [None, Some("dev"), Some("build")] {
        assert!(!local(&Role::Cli, &tool, kind));
        assert!(!local(&Role::Cli, &policy, kind));
        assert!(!local(&Role::Devtools, &cli, kind));
        assert!(!local(&Role::Devtools, &syntax, kind));
        assert_eq!(local(&Role::Cli, &syntax, kind), kind == Some("dev"));
    }
}

#[test]
fn alias_and_dependency_kind_do_not_mask_a_forbidden_edge() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace: Workspace = serde_json::from_value(serde_json::json!({
        "workspace_root": root,
        "workspace_members": ["root","domain"],
        "packages": [
            {"id":"root", "name":"hachi", "manifest_path":root.join("Cargo.toml"),
             "targets":[{"src_path":root.join("src/main.rs")}],
             "dependencies":[
                {"name":"libc", "rename":"petgraph", "source":"registry", "features":[],
                 "optional":false, "kind":"dev", "target":"cfg(unix)"},
                {"name":"gates-domain", "path":root.join("crates/gates/application"),
                 "features":[], "optional":false},
                {"name":"serde", "source":"registry", "features":["derive"], "optional":false},
                {"name":"unknown", "source":"registry", "features":[], "optional":false}
             ]},
            {"id":"domain", "name":"gates-domain", "manifest_path":root.join("crates/gates/domain/Cargo.toml"),
             "targets":[{"src_path":root.join("crates/gates/domain/src/lib.rs")}],
             "dependencies":[
                {"name":"syn", "rename":"shared-syntax-infrastructure", "source":"registry",
                 "optional":true, "kind":"build", "features":[]}
             ]}
        ]
    })).unwrap();
    assert_eq!(violations(workspace).len(), 5);
}

#[test]
fn target_entry_points_belong_to_the_innermost_member() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workflow = root.join("crates/workflow/domain");
    let gates = root.join("crates/gates/domain");
    let workspace = serde_json::from_value(serde_json::json!({
        "workspace_root": root,
        "workspace_members": ["root", "workflow", "gates"],
        "packages": [
            {"id":"root", "name":"hachi", "manifest_path":root.join("Cargo.toml"),
             "targets":[{"src_path":root.join("src/main.rs")},
                        {"src_path":root.join("tests/workspace_ownership.rs")},
                        {"src_path":gates.join("src/lib.rs")}],
             "dependencies":[{"name":"workflow-domain", "rename":"session", "path":workflow,
                              "features":[], "optional":false}]},
            {"id":"workflow", "name":"workflow-domain", "manifest_path":workflow.join("Cargo.toml"),
             "targets":[{"src_path":workflow.join("src/../src/lib.rs")},
                        {"src_path":workflow.join("../../gates/domain/src/lib.rs")}],
             "dependencies":[]},
            {"id":"gates", "name":"gates-domain", "manifest_path":gates.join("Cargo.toml"),
             "targets":[{"src_path":gates.join("src/lib.rs")}], "dependencies":[]}
        ]
    }))
    .unwrap();
    let errors = violations(workspace);
    assert_eq!(errors.len(), 2, "{errors:?}");
    for from in ["hachi", "workflow-domain"] {
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with(from) && e.contains("gates-domain")),
            "{errors:?}"
        );
    }
}

#[test]
fn source_modules_cannot_borrow_a_peer_or_inner_member() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .canonicalize()
        .unwrap();
    let gates = root.join("crates/gates/domain");
    let workflow = root.join("crates/workflow/domain");
    let owners = BTreeMap::from([
        (root.clone(), "hachi"),
        (gates, "gates-domain"),
        (workflow.clone(), "workflow-domain"),
    ]);
    let mut errors = Vec::new();
    check_source(
        &owners,
        "hachi",
        &root.join("src/main.rs"),
        r#"#[path = "../crates/gates/domain/src/lib.rs"] mod gates;"#,
        &mut errors,
    );
    check_source(
        &owners,
        "workflow-domain",
        &workflow.join("src/lib.rs"),
        r#"include!("../../../gates/domain/src/lib.rs");"#,
        &mut errors,
    );
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(
        errors.iter().all(|e| e.ends_with("gates-domain")),
        "{errors:?}"
    );
}
