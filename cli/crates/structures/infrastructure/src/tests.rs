//! Exercise production rendering and publication only in disposable stacks.
use crate::{documents, stack::Stack};
use shared_platform_infrastructure::publication::temp_name;
use std::{fs, path::PathBuf};
use structures_application::generate::{Maps, generate};
use structures_domain::maps::{OUTPUT, REGISTRY};

pub(crate) struct Fixture(pub PathBuf);

impl Fixture {
    pub fn new() -> Self {
        let root = std::env::temp_dir().join(temp_name("structures"));
        fs::create_dir(&root).unwrap();
        let this = Self(root);
        for path in [
            "_cross_target/folder-structures",
            OUTPUT,
            "alpha/empty",
            "zeta/design-rules",
        ] {
            fs::create_dir_all(this.0.join(path)).unwrap();
        }
        this.write(REGISTRY,"[targets.zeta]\nstatus='active'\n[targets.skip]\nstatus='planned'\n[targets.alpha]\nstatus='active'\n");
        this.write("zeta/design-rules/a b.md", "text ✓");
        this.write("zeta/z.txt", "last");
        this.write("zeta/a.txt", "first");
        this.write("alpha/.hidden", "hidden");
        this.write(
            "_blueprints/_cross_target.md",
            "## 2. Project layout\n```\nplan/\n```\n## 3. More",
        );
        this.write(
            "_blueprints/python-worker.md",
            "## 2. Project layout\r\n```text\r\nworker/\r\n```\r\n## 3. More",
        );
        this.write(
            "_blueprints/structures/sample-project.md",
            "```text\nsample/\n```",
        );
        this
    }
    pub fn write(&self, path: &str, input: &str) {
        fs::write(self.0.join(path), input).unwrap();
    }
    pub fn stack(&self) -> Stack {
        Stack::open(&self.0).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn follows_registry_and_sorts_each_level() {
    let root = Fixture::new();
    let view = root.stack().snapshot().unwrap();
    assert_eq!(view.total(), 4);
    assert_eq!(
        view.manifest(),
        [
            "zeta/a.txt",
            "zeta/design-rules/a b.md",
            "zeta/z.txt",
            "alpha/.hidden"
        ]
    );
    assert_eq!(view.targets[0].tree.counts(), [0, 1, 0, 0, 0]);
    assert!(view.targets[1].tree.children.is_empty());
    let page = documents::markdown(&view.targets[0]);
    assert!(
        page.contents
            .contains("├── design-rules/ (1 files)\n│   └── a b.md\n├── a.txt\n└── z.txt\n")
    );
    assert_eq!(view.planned, "plan/");
    assert_eq!(view.worker, "worker/");
    assert_eq!(view.sample, "sample/");
}

#[test]
fn check_is_read_only_and_regeneration_is_idempotent() {
    let root = Fixture::new();
    let stack = root.stack();
    let report = generate(&stack, true).unwrap();
    assert_eq!(report.changed.len(), 5);
    let output = root.0.join(OUTPUT);
    assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
    let written = generate(&stack, false).unwrap();
    assert_eq!(written.changed, report.changed);
    for (name, size) in written.changed {
        let text = fs::read_to_string(output.join(&name)).unwrap();
        assert_eq!(size, text.len());
        assert!(size > text.chars().count());
    }
    assert!(generate(&stack, false).unwrap().changed.is_empty());
    root.write("_blueprints/structures/index.html", "stale");
    let stale = generate(&stack, true).unwrap().changed;
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].0, "index.html");
    assert_eq!(
        fs::read_to_string(output.join("index.html")).unwrap(),
        "stale"
    );
    assert_eq!(generate(&stack, false).unwrap().changed, stale);
    assert!(generate(&stack, true).unwrap().changed.is_empty());
}

#[test]
fn no_registry_fallback_or_paths_outside_active_targets() {
    let root = Fixture::new();
    let stack = root.stack();
    for invalid in [
        "invalid",
        "[targets]",
        "[targets.alpha]\nstatus='planned'",
        "[targets.'../other']\nstatus='active'",
        "[targets.unknown]\nstatus='active'",
        "[targets.sample-project]\nstatus='active'",
    ] {
        root.write(REGISTRY, invalid);
        assert!(generate(&stack, false).is_err());
    }
    assert_eq!(fs::read_dir(root.0.join(OUTPUT)).unwrap().count(), 1);
}

#[test]
fn embedded_html_and_script_data_are_escaped_once() {
    let root = Fixture::new();
    let mut view = root.stack().snapshot().unwrap();
    view.targets[1].tree.files[0] = "</script><script>@@targets@@🪐".into();
    view.sample = "<&'\"@@table@@>".into();
    let index = documents::index(&view);
    assert!(
        index
            .contents
            .contains("&lt;&amp;&#x27;&quot;@@table@@&gt;")
    );
    assert!(
        index
            .contents
            .contains("&lt;/script&gt;&lt;script&gt;@@targets@@🪐")
    );
    let explorer = documents::explorer(&view).unwrap();
    assert!(
        explorer
            .contents
            .contains(r"\u003c/script>\u003cscript>@@targets@@\ud83e\ude90")
    );
    assert_eq!(explorer.contents.matches("</script>").count(), 1);
}

#[cfg(unix)]
#[test]
fn refuses_input_links_and_preflights_every_destination() {
    use std::os::unix::fs::symlink;
    let root = Fixture::new();
    let stack = root.stack();
    let bad = root.0.join("zeta/link");
    symlink(root.0.join(REGISTRY), &bad).unwrap();
    assert!(stack.snapshot().is_err());
    fs::remove_file(bad).unwrap();
    let output = root.0.join(OUTPUT);
    symlink(root.0.join("zeta/a.txt"), output.join("explorer.html")).unwrap();
    assert!(generate(&stack, false).is_err());
    assert!(!output.join("zeta.md").exists());
    assert_eq!(
        fs::read_to_string(root.0.join("zeta/a.txt")).unwrap(),
        "first"
    );
}

mod blueprints;
mod explorer;
