//! Link real Goose extern signatures against deterministic local C doubles.
//! No production bridge files or external library dependencies are installed.
use super::*;
use goose::{TARGETS, compiler, entry, exercise, isolated};
use render::{TREES, base, stage};
use shared_text_infrastructure::regex::Regex;

fn cc() -> PathBuf {
    if let Ok(path) = env::var("GOOSE_CC") {
        return executable(&path).unwrap_or_else(|| panic!("GOOSE_CC not found: {path}"));
    }
    ["cc", "clang", "gcc"]
        .into_iter()
        .find_map(executable)
        .expect("Goose native tests need a C compiler")
}

fn sidecar(target: &str, entry: &Path) -> String {
    let name = if target == "goose-sdk" {
        "composition"
    } else {
        "main"
    };
    let template = doc(base(target).join(format!("composition_root/{name}.toml")));
    let link = &template["build_sidecar"];
    assert_eq!(
        field(link, "filename"),
        entry.with_extension("build").file_name().unwrap()
    );
    let mut content = field(link, "content").to_string();
    for (field, replacement) in [
        ("c_sources", r#"c_sources = ["goose_bridges.c"];"#),
        ("c_libs", ""),
    ] {
        let pattern = Regex::new(&format!(r"(?m)^{field} = \[[^\]]*\];$")).unwrap();
        assert_eq!(pattern.find_iter(&content).count(), 1, "{target}: {field}");
        content = pattern.replace(&content, replacement).into_owned();
    }
    content
}

fn prepare(work: &Work, target: &str, tree: &str, driver: bool) -> PathBuf {
    stage(work, target, tree, false);
    let source = if driver {
        exercise(work, target)
    } else {
        entry(work, target)
    };
    let content = if driver {
        "c_sources = [\"goose_bridges.c\"];\n".to_owned()
    } else {
        sidecar(target, &source)
    };
    work.file(
        format!("{target}/goose_bridges.c"),
        include_bytes!("goose/goose_bridges.c"),
    );
    work.file(
        source
            .strip_prefix(&work.0)
            .unwrap()
            .with_extension("build"),
        content,
    );
    source
}

#[test]
fn native_debug_and_optimized_entries() {
    let tool = compiler();
    for tree in TREES {
        for target in TARGETS {
            if target == "goose-sdk" {
                continue;
            }
            let work = Work::new();
            let source = prepare(&work, target, tree, false);
            let Some(tool) = &tool else { continue };
            let cwd = source.parent().unwrap();
            run(
                isolated(tool, &work, cwd).args(["format", "--check", "."]),
                60,
                0,
            );
            let backend = target == "goose-backend";
            let (owner, cases) = if backend {
                (
                    "backend",
                    ["ok", "stop", "poll", "send", "pool", "bind", "handle"],
                )
            } else {
                (
                    "runtime",
                    ["ok", "stop", "poll", "save", "store", "open", "close"],
                )
            };
            for mode in ["--debug", "-O2"] {
                let exe = work
                    .0
                    .join(format!("server{mode}{}", env::consts::EXE_SUFFIX));
                run(
                    isolated(tool, &work, cwd)
                        .args(["build", "--offline", mode, "--cc"])
                        .arg(cc())
                        .arg("-o")
                        .arg(&exe)
                        .arg(&source),
                    60,
                    0,
                );
                if backend {
                    for port in [None, Some("0"), Some("65536"), Some("x")] {
                        run(isolated(&exe, &work, cwd).args(port), 60, 2);
                    }
                }
                for case in cases {
                    let code = i32::from(!matches!(case, "ok" | "stop"));
                    let (stdout, _) = run(
                        isolated(&exe, &work, cwd)
                            .env(format!("GOOSE_TEST_{}", owner.to_uppercase()), case)
                            .args(backend.then_some("8080")),
                        60,
                        code,
                    );
                    assert_eq!(
                        stdout,
                        format!("{owner} verified\n"),
                        "{tree} {mode} {case}"
                    );
                }
            }
        }
    }
}

#[test]
fn offline_bridge_drivers() {
    let tool = compiler();
    for tree in TREES {
        for target in TARGETS {
            let work = Work::new();
            let source = prepare(&work, target, tree, true);
            let Some(tool) = &tool else { continue };
            let cwd = source.parent().unwrap();
            for mode in ["--debug", "-O2"] {
                let exe = work
                    .0
                    .join(format!("verify{mode}{}", env::consts::EXE_SUFFIX));
                run(
                    isolated(tool, &work, cwd)
                        .args(["build", "--offline", mode, "--cc"])
                        .arg(cc())
                        .arg("-o")
                        .arg(&exe)
                        .arg(&source),
                    60,
                    0,
                );
                run(&mut isolated(&exe, &work, cwd), 60, 0);
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn shared_sdk_c_client() {
    let tool = compiler();
    for tree in TREES {
        let work = Work::new();
        let sdk = prepare(&work, "goose-sdk", tree, false);
        let Some(tool) = &tool else { continue };
        let cwd = sdk.parent().unwrap();
        run(
            isolated(tool, &work, cwd).args(["format", "--check", "."]),
            60,
            0,
        );
        fs::create_dir_all(cwd.join("api")).unwrap();
        run(
            isolated(tool, &work, cwd)
                .args(["build", "--offline", "--cc"])
                .arg(cc())
                .args(["--shared", "--header", "api/generated_sdk.h"])
                .arg(sdk.file_name().unwrap()),
            60,
            0,
        );
        let mac = cfg!(target_os = "macos");
        if let Some(nm) = executable("nm") {
            let mut cmd = isolated(&nm, &work, cwd);
            if mac {
                cmd.args(["-gU", "libsdk.dylib"]);
            } else {
                cmd.args(["-D", "--defined-only", "libsdk.so"]);
            }
            let (symbols, _) = run(&mut cmd, 60, 0);
            assert!(symbols.contains("demo_sdk_resource_state"));
            assert!(!symbols.contains("demo_http_fetch_resource_state"));
        }
        let origin = if mac { "@executable_path" } else { "$ORIGIN" };
        let client = work.file(
            "goose-sdk/client.c",
            include_bytes!("goose/goose_sdk_client.c"),
        );
        let exe = cwd.join("client");
        run(
            isolated(&cc(), &work, cwd)
                .args(["-std=c17", "-Iapi"])
                .arg(client)
                .args(["-L.", "-lsdk"])
                .arg(format!("-Wl,-rpath,{origin}"))
                .arg("-o")
                .arg(&exe),
            60,
            0,
        );
        run(&mut isolated(&exe, &work, cwd), 60, 0);
    }
}
