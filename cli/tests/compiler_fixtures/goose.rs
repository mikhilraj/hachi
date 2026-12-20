use super::*;
use render::{TREES, base, layout, module, stage, templates};

pub const TARGETS: [&str; 3] = ["goose-runtime", "goose-sdk", "goose-backend"];

pub fn compiler() -> Option<PathBuf> {
    let Some(tool) = env::var_os("GOOSE") else {
        eprintln!("Set GOOSE to the Aardappel compiler for offline Goose execution");
        return None;
    };
    Some(executable(tool.to_str().unwrap()).unwrap_or_else(|| panic!("cannot find GOOSE={tool:?}")))
}

pub fn isolated(tool: &Path, work: &Work, cwd: &Path) -> Command {
    let home = work.0.join("home");
    fs::create_dir_all(&home).unwrap();
    let mut cmd = Command::new(tool);
    cmd.current_dir(cwd)
        .env_clear()
        .env("HOME", &home)
        .env("TMPDIR", &home)
        .env("GOOSE_HOME", home.join(".goose"))
        .env("PATH", "/bin:/usr/bin");
    cmd
}

pub fn entry(work: &Work, target: &str) -> PathBuf {
    let key = if target == "goose-sdk" {
        "umbrella_entry"
    } else {
        "main_file"
    };
    work.0
        .join(field(&layout(target, "composition_root")["paths"], key))
}

pub fn exercise(work: &Work, target: &str) -> PathBuf {
    let code = match target {
        "goose-sdk" => concat!("import sdk;\n", include_str!("goose/sdk.goose")),
        "goose-backend" => concat!(
            "import src.bootstrap.wiring;\n",
            include_str!("goose/backend.goose")
        ),
        _ => include_str!("goose/native.goose"),
    };
    work.file(format!("{target}/exercise.goose"), code)
}

fn check(work: &Work, tool: &Path, source: &Path, execute: bool) {
    let mut cmd = isolated(tool, work, &work.0);
    if execute {
        cmd.args(["run", "--debug"]);
    } else {
        cmd.arg("check");
    }
    let (out, err) = run(
        cmd.args(["--offline", "--color", "never"]).arg(source),
        30,
        0,
    );
    assert!(
        !out.contains("warning:") && !err.contains("warning:"),
        "{source:?}: {out}{err}"
    );
}

#[test]
fn native_owners_and_sidecars() {
    for target in TARGETS {
        let mut sidecars = vec![];
        for path in templates(&base(target)) {
            let spec = doc(&path);
            let meta = &spec["metadata"];
            let code = field(&spec["template"], "code");
            let runtime = target == "goose-runtime";
            if code
                .lines()
                .any(|l| l.trim_start().starts_with("extern fn "))
                || (runtime && code.contains("extern fn "))
            {
                assert_eq!(field(meta, "category"), "dependency_owner", "{path:?}");
                let owner = field(meta, "owner_layer");
                assert!(
                    owner == "infrastructure" || !runtime && owner == "presentation",
                    "{path:?}"
                );
            }
            if let Some(sidecar) = spec.get("build_sidecar") {
                assert_eq!(field(meta, "layer"), "composition_root");
                if runtime {
                    assert_eq!(field(meta, "category"), "entrypoint");
                }
                let filename = Path::new(field(meta, "file_name")).with_extension("build");
                assert_eq!(filename, Path::new(field(sidecar, "filename")));
                assert!(!field(sidecar, "content").contains("link_libs"));
                sidecars.push(filename);
            }
        }
        let work = Work::new();
        let main = entry(&work, target);
        assert_eq!(
            sidecars,
            [PathBuf::from(
                main.with_extension("build").file_name().unwrap()
            )]
        );
        if target == "goose-runtime" {
            assert_eq!(
                main,
                work.0
                    .join(field(&layout(target, "workspace")["paths"], "entrypoint"))
            );
            assert_eq!(
                main.with_extension("build"),
                work.0.join(field(
                    &layout(target, "composition_root")["paths"],
                    "main_build"
                ))
            );
        }
    }
}

#[test]
fn offline_examples_and_pure_ports() {
    let tool = compiler();
    for target in TARGETS {
        for tree in TREES {
            let work = Work::new();
            stage(&work, target, tree, false);
            let main = entry(&work, target);
            assert!(main.is_file());
            let driver = exercise(&work, target);
            if let Some(tool) = &tool {
                check(&work, tool, &main, false);
                check(&work, tool, &driver, false);
            }

            let work = Work::new();
            stage(&work, target, tree, target == "goose-runtime");
            let code = match target {
                "goose-sdk" => include_str!("goose/pure_sdk.goose"),
                "goose-backend" => include_str!("goose/pure_backend.goose"),
                _ => include_str!("goose/portable.goose"),
            };
            let pure = work.file(
                format!("{target}/pure_test.goose"),
                code.replace("{module}", module(tree)),
            );
            if let Some(tool) = &tool {
                check(&work, tool, &pure, true);
            }
        }
    }
}

#[test]
fn composed_transport_and_dispatch() {
    let tool = compiler();
    for tree in TREES {
        let work = Work::new();
        stage(&work, "goose-sdk", tree, false);
        let owner = work
            .0
            .join("goose-sdk/modules/shared/transport/infrastructure/owner_module.goose");
        let code = fs::read_to_string(&owner).unwrap();
        let binding = r#" = "demo_http_fetch_resource_state";"#;
        assert!(code.contains(binding));
        fs::write(
            owner,
            code.replace(
                "extern fn c_http_fetch_resource(",
                "fn c_http_fetch_resource(",
            )
            .replace(binding, include_str!("goose/transport_body.goose")),
        )
        .unwrap();
        let source = exercise(&work, "goose-sdk");
        if let Some(tool) = &tool {
            check(&work, tool, &source, true);
        }
    }
    let work = Work::new();
    stage(&work, "goose-backend", "modules", false);
    let shared = work.0.join("goose-backend/modules/shared");
    for (name, code) in [
        (
            "web/presentation/web_owner.goose",
            include_str!("goose/web_owner.goose"),
        ),
        (
            "json/presentation/json_response_owner.goose",
            include_str!("goose/json_response_owner.goose"),
        ),
    ] {
        let path = shared.join(name);
        assert!(path.is_file());
        fs::write(path, code).unwrap();
    }
    let source = work.file(
        "goose-backend/dispatch_test.goose",
        include_str!("goose/dispatch_test.goose"),
    );
    if let Some(tool) = &tool {
        check(&work, tool, &source, true);
    }
}

// These inputs intentionally violate architecture. Typecheck without executing
// any fixture. The corresponding diagnostics are asserted by repository_parity.
#[test]
fn boundary_fixtures_typecheck_offline() {
    let tool = compiler();
    let mut roots = 0;
    for case in fixture::read(include_str!("../repository_parity/repositories.cases"), 88) {
        let entries = case
            .files
            .keys()
            .filter(|p| p.ends_with("/main.goose") || p.ends_with("/sdk.goose"))
            .collect::<Vec<_>>();
        if entries.is_empty() {
            continue;
        }
        let work = Work::new();
        for (path, code) in &case.files {
            work.file(path, code);
        }
        for entry in entries {
            if let Some(tool) = &tool {
                run(
                    isolated(tool, &work, &work.0).args(["check", "--offline", entry]),
                    30,
                    0,
                );
            }
            roots += 1;
        }
    }
    assert_eq!(roots, 28);
}
