//! Stage templates using their advertised folder layouts. Only source files
//! are emitted here. Native tests supply their own offline build sidecars.
use super::*;
use shared_text_infrastructure::regex::Regex;
use std::sync::LazyLock;

pub const TREES: [&str; 2] = ["modules", "shared"];

pub fn templates(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(templates(&path));
        } else if path.extension().is_some_and(|e| e == "toml") {
            files.push(path);
        }
    }
    files.sort();
    files
}

pub fn base(target: &str) -> PathBuf {
    stack()
        .join(target)
        .join("code-structures")
        .join(target.split_once('-').unwrap().0)
}

pub fn layout(target: &str, category: &str) -> toml::Table {
    doc(stack()
        .join(target)
        .join("folder-structures")
        .join(format!("{category}.toml")))
}

pub fn prefix(tree: &str) -> &'static str {
    if tree == "modules" {
        "modules"
    } else {
        "modules/shared"
    }
}

pub fn module(tree: &str) -> &'static str {
    if tree == "modules" {
        "books"
    } else {
        "shared.books"
    }
}

pub fn fill(target: &str, text: &str) -> String {
    static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([A-Za-z_]\w*)\}").unwrap());
    let cpp = target.starts_with("cpp-");
    let runtime = target.ends_with("-runtime");
    let mut text = text.to_owned();
    for (key, value) in [
        (
            "project",
            if target == "c-runtime" {
                "sample"
            } else {
                "demo"
            },
        ),
        (
            "module",
            if runtime && !target.starts_with("goose-") {
                "loans"
            } else {
                "books"
            },
        ),
        ("MODULE", "BOOKS"),
        (
            "c_prefix",
            if target == "c-runtime" || target.starts_with("goose-") {
                "demo"
            } else {
                "lib"
            },
        ),
        ("C_PREFIX", if runtime { "DEMO" } else { "LIB" }),
        (
            "date",
            if cpp && !runtime {
                "2026-12-19"
            } else {
                "19th-Dec-2026"
            },
        ),
        ("author", "Author"),
        ("reviewer", "Reviewer"),
        ("domain_expert", "Expert"),
        (
            "VALIDATION_ERROR_CODE",
            if cpp { "bad-input" } else { "invalid" },
        ),
        ("NOT_FOUND_ERROR_CODE", "missing"),
        ("CONFLICT_ERROR_CODE", "conflict"),
        (
            "UNAVAILABLE_ERROR_CODE",
            if cpp { "unavailable" } else { "offline" },
        ),
        ("INTERNAL_ERROR_CODE", "internal"),
    ] {
        text = text.replace(&format!("{{{key}}}"), value);
    }
    // C++ aggregate initializers can contain literal booleans.
    for slot in SLOT.captures_iter(&text) {
        assert!(
            cpp && runtime && matches!(&slot[1], "true" | "false"),
            "{target}: unresolved slot {}",
            &slot[0]
        );
    }
    text
}

pub struct Source {
    pub layer: String,
    pub path: PathBuf,
}

pub fn stage(work: &Work, target: &str, tree: &str, portable: bool) -> Vec<Source> {
    let root = base(target);
    let goose = target.starts_with("goose-");
    let mut files = Vec::new();
    for path in templates(&root) {
        let spec = doc(&path);
        let meta = &spec["metadata"];
        let layer = field(meta, "layer");
        let kind = field(meta, "category");
        let name = field(meta, "file_name");
        if kind == "umbrella"
            || portable
                && (matches!(kind, "entrypoint" | "wiring")
                    || matches!(layer, "infrastructure" | "shared"))
        {
            continue;
        }
        let (category, key) = match (layer, kind) {
            ("composition_root", _) => (
                layer.to_owned(),
                match (target, kind, name) {
                    ("goose-sdk", _, _) => "umbrella_entry",
                    (_, "entrypoint", _) => "main_file",
                    (_, "wiring", _) if target.ends_with("-backend") => "bootstrap_dir",
                    (_, "wiring", _) => "wiring_dir",
                    ("c-sdk", _, "sdk_factory.h") => "factory_header",
                    _ => "root",
                },
            ),
            ("kernel", _) => (layer.to_owned(), "root"),
            (_, "dependency_owner") if goose => (kind.to_owned(), "shared_root"),
            (_, "dependency_owner") => ("infrastructure/adapters".into(), "shared_path"),
            _ if path.starts_with(root.join(tree)) => (
                format!("{layer}/{kind}"),
                if tree == "shared" {
                    "shared_path"
                } else {
                    "app_path"
                },
            ),
            _ => continue,
        };
        let folder = layout(target, &category);
        let mut pattern = field(&folder["paths"], key).to_owned();
        if kind == "dependency_owner" {
            pattern = if goose {
                pattern
                    .replace("{capability}", field(meta, "capability"))
                    .replace("{layer}", field(meta, "owner_layer"))
            } else {
                pattern.replace(
                    "{module}",
                    if target.ends_with("-sdk") {
                        "transport"
                    } else {
                        "clock"
                    },
                )
            };
        }
        let mut relative = PathBuf::from(fill(target, &pattern));
        let filename = fill(target, name);
        if matches!(key, "main_file" | "umbrella_entry" | "factory_header") {
            assert_eq!(relative.file_name().unwrap(), filename.as_str());
        } else {
            relative.push(filename);
        }
        let mut code = field(&spec["template"], "code").to_owned();
        if goose {
            assert_eq!(relative.extension().unwrap(), "goose");
            if layer == "composition_root" {
                code = code.replace("{module}", module(tree));
            }
        }
        let path = work.file(relative, fill(target, &code));
        files.push(Source {
            layer: layer.into(),
            path,
        });
    }
    assert!(!files.is_empty());
    files
}

#[test]
fn shared_templates_mirror_the_modules() {
    for language in ["c", "cpp", "goose"] {
        for kind in ["runtime", "backend", "sdk"] {
            let target = format!("{language}-{kind}");
            let mut roots = vec![base(&target)];
            if target == "c-runtime" {
                roots.push(stack().join(&target).join("comment-structures"));
            }
            for root in roots {
                let modules = root.join("modules");
                let sources = templates(&modules);
                assert!(!sources.is_empty(), "{modules:?}");
                for source in sources {
                    let mirror = root
                        .join("shared")
                        .join(source.strip_prefix(&modules).unwrap());
                    let mut expected = fs::read_to_string(&source)
                        .unwrap()
                        .replace("comment-structures/modules/", "comment-structures/shared/");
                    if language == "goose" {
                        expected = expected
                            .replace("modules.{module}.", "modules.shared.{module}.")
                            .replace(
                                "goose-backend/modules/{module}/",
                                "goose-backend/modules/shared/{module}/",
                            );
                    }
                    assert_eq!(expected, fs::read_to_string(&mirror).unwrap(), "{source:?}");
                }
            }
        }
    }
}
