//! Build each translation unit with only its declared include roots. The
//! installed consumer sees only public headers selected by the target manifest.
use super::*;
use render::{TREES, base, fill, layout, prefix, stage};
use std::collections::BTreeMap;

type Includes = BTreeMap<&'static str, PathBuf>;

use super::toolchain::Compiler;

fn install(work: &Work, target: &str, roots: &Includes) -> PathBuf {
    let spec = layout(target, "composition_root");
    let umbrella = doc(base(target).join("composition_root/umbrella.toml"));
    let path = fill(target, field(&spec["paths"], "umbrella_header"));
    let body = fill(target, field(&umbrella["template"], "code"));
    let header = work.file(&path, &body);
    let public = work.0.join(target).join("include");
    assert_eq!(
        header,
        public
            .join(fill(target, "{project}"))
            .join(field(&umbrella["metadata"], "file_name"))
    );
    assert!(module_files_infrastructure::is_input(&path));
    let findings = module_files_infrastructure::check([(path.as_str(), body.as_str())]);
    assert!(findings.is_empty(), "{path}: {findings:?}");
    for pattern in spec["install"]["module_headers"].as_array().unwrap() {
        let relative = fill(target, pattern.as_str().unwrap());
        let mut parts = relative.split('/');
        assert_eq!(parts.next().unwrap(), fill(target, "{module}"));
        assert_eq!(header.extension(), Path::new(&relative).extension());
        assert!(
            Path::new(&relative)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
        );
        let source = roots[parts.next().unwrap()].join(&relative);
        work.file(
            format!("{target}/include/{relative}"),
            fs::read(&source).unwrap_or_else(|e| panic!("{source:?}: {e}")),
        );
    }
    public
}

fn layer_roots(work: &Work, target: &str, tree: &str) -> Includes {
    let module = work
        .0
        .join(target)
        .join(prefix(tree))
        .join(fill(target, "{module}"));
    let mut project = PathBuf::from(fill(target, "{project}"));
    if tree == "shared" {
        project.push("shared");
    }
    ["domain", "application", "infrastructure", "presentation"]
        .into_iter()
        .map(|layer| {
            let dir = module.join(layer);
            let root = if layer == "infrastructure" && target.ends_with("-runtime") {
                dir.join("src")
            } else {
                dir.join("include").join(&project)
            };
            (layer, root)
        })
        .collect()
}

fn allowed<'a>(roots: &'a Includes, layer: &str) -> Vec<&'a Path> {
    match layer {
        "domain" => vec![&roots["domain"]],
        "application" => vec![&roots["application"], &roots["domain"]],
        "infrastructure" | "shared" => vec![&roots["infrastructure"], &roots["domain"]],
        "presentation" => vec![&roots["presentation"], &roots["application"]],
        "composition_root" => roots.values().map(PathBuf::as_path).collect(),
        _ => panic!("unknown header owner {layer}"),
    }
}

fn execute(work: &Work) {
    run(
        Command::new(work.0.join(format!("client{}", env::consts::EXE_SUFFIX)))
            .current_dir(&work.0),
        10,
        0,
    );
}

fn lifecycle(cpp: bool) {
    let target = if cpp { "cpp-runtime" } else { "c-runtime" };
    let compiler = Compiler::select(cpp, true);
    for tree in TREES {
        let work = Work::new();
        let sources = stage(&work, target, tree, false);
        let roots = layer_roots(&work, target, tree);
        let public = install(
            &work,
            target,
            &Includes::from([
                ("application", roots["application"].clone()),
                ("presentation", roots["presentation"].clone()),
            ]),
        );
        let Some(cc) = &compiler else { continue };
        let mut all = allowed(&roots, "composition_root");
        let mut wiring = None;
        for (index, source) in sources.iter().enumerate() {
            if source.layer == "composition_root" {
                wiring = Some(&source.path);
                continue;
            }
            // Fresh translation units catch implicit prelude dependencies.
            let include = format!("#include \"{}\"\n", source.path.display());
            let includes = allowed(&roots, &source.layer);
            if cpp {
                let unit = format!("header{index}.cpp");
                work.file(&unit, include);
                cc.build(&work, &includes, &["-fsyntax-only", &unit]);
            } else {
                let unit = format!("header{index}.c");
                work.file(&unit, include.repeat(2));
                cc.build(
                    &work,
                    &includes,
                    &["-ffreestanding", "-fsyntax-only", &unit],
                );
            }
        }
        let wiring = wiring.unwrap();
        if cpp {
            cc.build(
                &work,
                &all,
                &["-c", wiring.to_str().unwrap(), "-o", "wiring.o"],
            );
            work.file("consumer.cpp", include_str!("cpp/client.cpp"));
            cc.build(
                &work,
                &[&public],
                &["consumer.cpp", "wiring.o", "-o", "client"],
            );
        } else {
            work.file("public.c", include_str!("c/public.c"));
            work.file("host.c", include_str!("c/host.c"));
            cc.build(&work, &[&public], &["-c", "public.c", "-o", "public.o"]);
            all.push(wiring.parent().unwrap());
            cc.build(&work, &all, &["host.c", "public.o", "-o", "client"]);
        }
        execute(&work);
    }
}

#[test]
fn c17_runtime_lifecycle() {
    lifecycle(false);
}

#[test]
fn cpp23_runtime_lifecycle() {
    lifecycle(true);
}

fn private_headers(work: &Work, sdk: &Path, headers: &[&str]) -> PathBuf {
    for header in headers {
        work.file(
            format!("private/books/{header}"),
            fs::read(sdk.join("books").join(header)).unwrap(),
        );
    }
    work.0.join("private")
}

#[test]
fn c17_sdk_and_backend() {
    let compiler = Compiler::select(false, false);
    for tree in TREES {
        let work = Work::new();
        let mut sources = stage(&work, "c-sdk", tree, false);
        sources.extend(stage(&work, "c-backend", tree, false));
        let sdk = work.0.join("c-sdk").join(prefix(tree));
        let roots = layer_roots(&work, "c-backend", tree);
        let public = install(&work, "c-sdk", &Includes::from([("api", sdk.clone())]));
        let api = private_headers(
            &work,
            &sdk,
            &[
                "api/surfaces/resource_surface_internal.h",
                "application/orchestration/load_resource_use_case.h",
                "application/errors/app_error.h",
            ],
        );
        let Some(cc) = &compiler else { continue };
        for (i, source) in sources.iter().enumerate() {
            if source.path.extension().unwrap() != "h" {
                continue;
            }
            let paths = if source.path.starts_with(work.0.join("c-backend")) {
                allowed(&roots, &source.layer)
            } else if source.layer == "api" {
                vec![public.as_path(), api.as_path()]
            } else {
                vec![public.as_path(), sdk.as_path()]
            };
            let unit = format!("header{i}.c");
            work.file(&unit, format!("#include \"{}\"\n", source.path.display()));
            cc.build(&work, &paths, &["-fsyntax-only", &unit]);
        }
        work.file("client.c", include_str!("c/client.c"));
        work.file("server.c", include_str!("c/server.c"));
        cc.build(&work, &[&public], &["-c", "client.c", "-o", "client.o"]);
        let surface = sdk.join("books/api/surfaces/resource_surface.c");
        cc.build(
            &work,
            &[&public, &api],
            &["-c", surface.to_str().unwrap(), "-o", "api.o"],
        );
        cc.build(
            &work,
            &[&public, &sdk],
            &["-c", "c-sdk/src/composition/sdk.c", "-o", "sdk.o"],
        );
        let mut all = allowed(&roots, "composition_root");
        all.push(Path::new("c-backend/src/bootstrap"));
        cc.build(
            &work,
            &all,
            &["server.c", "client.o", "api.o", "sdk.o", "-o", "client"],
        );
        execute(&work);
    }
}

#[test]
fn cpp23_sdk_and_backend() {
    let compiler = Compiler::select(true, false);
    for tree in TREES {
        let work = Work::new();
        stage(&work, "cpp-sdk", tree, false);
        stage(&work, "cpp-backend", tree, false);
        let sdk = work.0.join("cpp-sdk").join(prefix(tree));
        let roots = layer_roots(&work, "cpp-backend", tree);
        let public = install(&work, "cpp-sdk", &Includes::from([("api", sdk.clone())]));
        let api = private_headers(
            &work,
            &sdk,
            &[
                "application/errors/sdk_application_failure.hpp",
                "application/orchestration/load_resource_use_case.hpp",
            ],
        );
        let Some(cc) = &compiler else { continue };
        work.file(
            "endpoint.cpp",
            "#include \"books/presentation/endpoints/catalog_endpoint_controller.hpp\"\n",
        );
        cc.build(
            &work,
            &allowed(&roots, "presentation"),
            &["-fsyntax-only", "endpoint.cpp"],
        );
        let surface = sdk.join("books/api/surfaces/resource_surface.cpp");
        cc.build(
            &work,
            &[&public, &api],
            &["-c", surface.to_str().unwrap(), "-o", "surface.o"],
        );
        work.file("consumer.cpp", include_str!("cpp/consumer.cpp"));
        cc.build(
            &work,
            &[&public],
            &["-c", "consumer.cpp", "-o", "consumer.o"],
        );
        let mut all = allowed(&roots, "composition_root");
        all.extend([sdk.as_path(), public.as_path()]);
        let mut core = all.clone();
        core.extend([
            Path::new("cpp-backend/modules/shared/clock/infrastructure/include/demo/shared"),
            Path::new("cpp-sdk/modules/shared"),
        ]);
        work.file("core.cpp", include_str!("cpp/core.cpp"));
        cc.build(
            &work,
            &core,
            &["-fno-exceptions", "-fsyntax-only", "core.cpp"],
        );
        work.file("main.cpp", include_str!("cpp/main.cpp"));
        all.push(Path::new("cpp-backend/src/bootstrap"));
        cc.build(
            &work,
            &all,
            &[
                "main.cpp",
                "consumer.o",
                "surface.o",
                "cpp-sdk/src/composition/create_resource_surface.cpp",
                "-o",
                "client",
            ],
        );
        execute(&work);
    }
}
