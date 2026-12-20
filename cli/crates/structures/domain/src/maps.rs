//! A target has one ordered tree for both the HTML and Markdown views.
//! Empty directories do not contribute to the maps.
use std::collections::BTreeMap;

pub const PARTS: [&str; 5] = [
    "folder-structures",
    "design-rules",
    "code-structures",
    "comment-structures",
    "compliance-test-prompts-for-llm-agent",
];
pub const OUTPUT: &str = "_blueprints/structures";
pub const REGISTRY: &str = "_cross_target/folder-structures/repo.toml";

#[derive(Default)]
pub struct Folder {
    pub children: BTreeMap<String, Folder>,
    pub files: Vec<String>,
    pub total: usize,
}

impl Folder {
    pub fn folder(&mut self, name: String) -> &mut Folder {
        self.children.entry(name).or_default()
    }
    pub fn finish(&mut self) {
        self.children.retain(|_, d| d.total > 0);
        self.files.sort();
        self.total = self.files.len() + self.children.values().map(|f| f.total).sum::<usize>();
    }
    pub fn counts(&self) -> [usize; 5] {
        PARTS.map(|key| self.children.get(key).map_or(0, |child| child.total))
    }
    /// Merge directory and file names, sorted by path component. The explorer
    /// uses this order for its manifest, independently of the visual tree.
    pub fn paths(&self, prefix: &str, output: &mut Vec<String>) {
        let mut files = self.files.iter().peekable();
        for (name, child) in &self.children {
            while let Some(file) = files.next_if(|&file| file < name) {
                output.push(format!("{prefix}/{file}"));
            }
            child.paths(&format!("{prefix}/{name}"), output);
        }
        output.extend(files.map(|file| format!("{prefix}/{file}")));
    }
}

pub struct Target {
    pub id: String,
    pub tree: Folder,
}

pub struct Snapshot {
    pub targets: Vec<Target>,
    pub sample: String,
    pub planned: String,
    pub worker: String,
}

impl Snapshot {
    pub fn total(&self) -> usize {
        self.targets.iter().map(|t| t.tree.total).sum()
    }
    pub fn manifest(&self) -> Vec<String> {
        let mut paths = Vec::with_capacity(self.total());
        for target in &self.targets {
            target.tree.paths(&target.id, &mut paths);
        }
        paths
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Page {
    pub name: String,
    pub contents: String,
}

impl Page {
    pub fn new(name: impl Into<String>, contents: String) -> Self {
        Self {
            name: name.into(),
            contents,
        }
    }
}

pub fn valid_target(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| (b.is_ascii_lowercase() || b.is_ascii_digit()) || matches!(b, b'-' | b'_'))
        && !matches!(
            id,
            "product"
                | "config"
                | "examples"
                | "templates"
                | "_blueprints"
                | "scripts"
                | "cli"
                | "skills"
                | "repo-scripts"
                | "readme"
                | "sample-project"
        )
}
