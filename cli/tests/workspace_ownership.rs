//! Guard Hachi's own direct dependencies, independently of consumer target rules.
//! Cargo expands workspace inheritance and reports the real package name even
//! for renamed, optional and target-specific declarations. Inspect every row,
//! including build and dev dependencies, without resolving a host feature set.
use serde::Deserialize;
use shared_architecture_domain::layers::Layer;
use shared_serialization_infrastructure::serde_json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize)]
struct Workspace {
    workspace_root: PathBuf,
    workspace_members: BTreeSet<String>,
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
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
    Composition,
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
        ["Cargo.toml"] if name == "hachi" => return Some(Role::Composition),
        ["xtask", "Cargo.toml"] if name == "hachi-devtools" => return Some(Role::Composition),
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

fn local(from: &Role, to: &Role) -> bool {
    let Role::Crate {
        owner,
        shared,
        layer,
    } = to
    else {
        return false;
    };
    match from {
        Role::Composition => true,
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
        // Serde's generated impls refer directly to the serde crate. Restrict
        // this exception to current derive sites, never arbitrary layers.
        "serde" => {
            return matches!(
                from,
                "hachi"
                    | "shared-platform-infrastructure"
                    | "shared-stack-infrastructure"
                    | "shared-serialization-infrastructure"
                    | "gates-infrastructure"
            ) && dep.features.iter().any(|f| f == "derive");
        }
        _ => return false,
    };
    from == owner
}

type Members = BTreeMap<String, (PathBuf, Role)>;

fn allowed(members: &Members, from: &str, dep: &Dependency) -> bool {
    match (&dep.path, &dep.source) {
        (Some(path), None) => members.get(&dep.name).is_some_and(|(dir, to)| {
            path.canonicalize().as_ref().ok() == Some(dir) && local(&members[from].1, to)
        }),
        (None, Some(_)) => !members.contains_key(&dep.name) && external(from, dep),
        _ => false,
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
    for pkg in &workspace.packages {
        assert!(ids.remove(&pkg.id), "unexpected member {}", pkg.id);
        let path = pkg.manifest_path.canonicalize().unwrap();
        let owner = path
            .strip_prefix(&root)
            .ok()
            .and_then(|p| role(&pkg.name, p))
            .unwrap_or_else(|| panic!("invalid owner {} at {}", pkg.name, path.display()));
        let dir = path.parent().unwrap().to_owned();
        assert!(
            members.insert(pkg.name.clone(), (dir, owner)).is_none(),
            "duplicate {}",
            pkg.name
        );
    }
    assert!(ids.is_empty(), "missing metadata for {ids:?}");
    assert!(members.contains_key("hachi"));
    let mut errors = Vec::new();
    for pkg in workspace.packages {
        for dep in pkg.dependencies {
            if !allowed(&members, &pkg.name, &dep) {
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
        "forbidden direct dependencies:\n{}",
        errors.join("\n")
    );
}

#[test]
fn names_cannot_grant_ownership_to_another_path() {
    assert_eq!(
        role("hachi-devtools", Path::new("xtask/Cargo.toml")),
        Some(Role::Composition)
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
    assert!(local(&app, &domain) && local(&domain, &shared));
    assert!(!local(&domain, &infra));
    assert!(!local(&app, &infra));
    assert!(!local(&shared, &domain));
    assert!(!local(&domain, &app));
    assert!(!local(&app, &peer));
    assert!(!local(&app, &Role::Composition));
}

#[test]
fn alias_and_dependency_kind_do_not_mask_a_forbidden_edge() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace: Workspace = serde_json::from_value(serde_json::json!({
        "workspace_root": root,
        "workspace_members": ["root","domain"],
        "packages": [
            {"id":"root", "name":"hachi", "manifest_path":root.join("Cargo.toml"),
             "dependencies":[
                {"name":"libc", "rename":"petgraph", "source":"registry", "features":[],
                 "optional":false, "kind":"dev", "target":"cfg(unix)"},
                {"name":"gates-domain", "path":root.join("crates/gates/application"),
                 "features":[], "optional":false},
                {"name":"serde", "source":"registry", "features":[], "optional":false},
                {"name":"unknown", "source":"registry", "features":[], "optional":false}
             ]},
            {"id":"domain", "name":"gates-domain", "manifest_path":root.join("crates/gates/domain/Cargo.toml"),
             "dependencies":[
                {"name":"syn", "rename":"shared-syntax-infrastructure", "source":"registry",
                 "optional":true, "kind":"build", "features":[]}
             ]}
        ]
    })).unwrap();
    assert_eq!(violations(workspace).len(), 5);
}
