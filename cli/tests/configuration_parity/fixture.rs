//! All writes go to disposable stacks. Pack filenames are relative components.
//! Stack documents and application changes are separate so a data mutation
//! cannot silently replace one of the example's original source files.
use super::{Json, entries, label, list};
use configuration_infrastructure::{context::Document, inventory::Inventory};
use shared_platform_infrastructure::{dir::component_problem, publication::temp_name};
use shared_serialization_infrastructure::{serde_json, toml};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn relative(root: &Path, name: &str) -> PathBuf {
    assert!(
        name.split('/')
            .all(|n| component_problem(n).is_none() && n != ".git"),
        "bad fixture name {name}"
    );
    root.join(name)
}
pub(super) struct Fixture(PathBuf);
impl Fixture {
    pub(super) fn new(case: &Json, root: &Path) -> Self {
        let dir = std::env::temp_dir().join(temp_name("configuration-parity"));
        fs::create_dir(&dir).unwrap();
        let fixture = Self(dir);
        if case["onboarding"] == true {
            copy_sample(&root.join("templates"), &fixture.0.join("stack/templates"));
            copy_sample(&root.join("examples/library"), &fixture.0.join("app"));
        }
        for layer in ["stack", "app"] {
            let folder = fixture.0.join(layer);
            fs::create_dir_all(&folder).unwrap();
            for entry in list(&case[format!("{layer}_dirs")]) {
                fs::create_dir_all(relative(&folder, label(entry))).unwrap();
            }
            for (name, value) in entries(&case[layer]) {
                if name.contains(':') {
                    continue;
                }
                let target = relative(&folder, name);
                fs::create_dir_all(target.parent().unwrap()).unwrap();
                let bytes = if let Some(text) = value.as_str() {
                    text.as_bytes().to_vec()
                } else {
                    serde_json::from_value::<Vec<u8>>(value.clone()).unwrap()
                };
                fs::write(&target, bytes).unwrap();
            }
        }
        for name in list(&case["copy"]) {
            let name = label(name);
            assert!(matches!(
                name,
                "templates/onboarding.toml" | "_cross_target/folder-structures/repo.toml"
            ));
            let dst = relative(&fixture.0.join("stack"), name);
            fs::create_dir_all(dst.parent().unwrap()).unwrap();
            fs::copy(root.join(name), dst).unwrap();
        }
        if case["base"] == "sample" {
            let sample = fixture.0.join("stack/examples/sample");
            copy_sample(&root.join("examples/library"), &sample);
            for (name, edits) in entries(&case["patch"]) {
                let path = relative(&sample, name);
                let updated = patched(&fs::read_to_string(&path).unwrap(), edits);
                fs::write(path, updated.raw()).unwrap();
            }
        }
        fixture
    }
    pub(super) fn open(&self, case: &Json) -> Inventory {
        let stack = self.0.join("stack");
        let app = case["selected"]
            .as_str()
            .map_or_else(|| self.0.join("app"), |path| relative(&stack, path));
        Inventory::open(&stack, &app).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn copy_sample(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        let target = dst.join(entry.file_name());
        if kind.is_dir() {
            copy_sample(&entry.path(), &target);
        } else if kind.is_file() {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}
// A patch specifies a path of object keys or array offsets. An omitted
// second element deletes the named key, preserving other fields.
fn apply(value: &mut Json, path: &[Json], replacement: Option<&Json>) {
    let Some((first, tail)) = path.split_first() else {
        *value = replacement.unwrap().clone();
        return;
    };
    if let Some(key) = first.as_str() {
        if tail.is_empty() && replacement.is_none() {
            value.as_object_mut().unwrap().remove(key).unwrap();
            return;
        }
        apply(&mut value[key], tail, replacement);
    } else {
        apply(
            &mut value[first.as_u64().unwrap() as usize],
            tail,
            replacement,
        );
    }
}

pub(super) fn patched(text: &str, edits: &Json) -> Document {
    let mut data = toml::from_str::<Json>(text).unwrap();
    for edit in list(edits) {
        apply(&mut data, list(&edit[0]), edit.get(1));
    }
    Document::parse(toml::to_string(&data).unwrap()).unwrap()
}

// Only include the rule documents, coverage, blueprints and role directories
// needed by the worked library. Never scan the developer's full checkout.
pub(super) fn library(root: &Path) -> Inventory {
    let temp = Fixture::new(&Json::Null, root);
    let stack = temp.0.join("stack");
    for folder in [
        "_cross_target/design-rules",
        "_cross_target/comment-structures",
        "templates",
        "examples/library",
    ] {
        copy_sample(&root.join(folder), &stack.join(folder));
    }
    for name in include_str!("library.txt").lines() {
        let target = relative(&stack, name);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(root.join(name), target).unwrap();
    }
    for target in ["rust-backend", "rust-sdk", "kotlin-app", "kotlin-sdk"] {
        let dirs = format!("{target}/folder-structures");
        for layer in fs::read_dir(root.join(&dirs)).unwrap() {
            let layer = layer.unwrap();
            if layer.file_type().unwrap().is_dir() {
                fs::create_dir_all(stack.join(&dirs).join(layer.file_name())).unwrap();
            }
        }
    }
    Inventory::open(&stack, &stack.join("examples/library")).unwrap()
}
