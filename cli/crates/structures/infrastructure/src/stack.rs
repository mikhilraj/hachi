//! Read the ordered registry and only its active target directories. The
//! sample project and the two blueprint excerpts are inputs, never outputs.
use crate::documents;
use shared_platform_infrastructure::{
    dir::{Dir, EntryKind, component_problem},
    publication::{Publication, publish_in},
};
use shared_repository_infrastructure::tracked::read_bytes;
use shared_serialization_infrastructure::toml_edit::ImDocument;
use std::{io::Read, path::Path};
use structures_application::generate::{Maps, Result};
use structures_domain::maps::{Folder, Page, REGISTRY, Snapshot, Target, valid_target};

pub struct Stack {
    root: Dir,
    output: Dir,
}

fn directory(root: &Dir, name: &str) -> Result<Dir> {
    root.open_dir(name)?
        .ok_or_else(|| format!("missing directory {}/{}", root.path().display(), name).into())
}

fn read(root: &Dir, name: &str) -> Result<String> {
    let (file, _) = root
        .open_file(name)?
        .ok_or_else(|| format!("missing input {}/{}", root.path().display(), name))?;
    let text = String::from_utf8(read_bytes(file, name)?)?;
    Ok(text.replace("\r\n", "\n"))
}

fn layout(root: &Dir, name: &str) -> Result<String> {
    let source = read(root, name)?;
    let (_, tail) = source
        .split_once("## 2. Project layout")
        .ok_or_else(|| format!("missing project layout in {name}"))?;
    let (section, _) = tail
        .split_once("## 3.")
        .ok_or_else(|| format!("missing section 3 in {name}"))?;
    let start = section
        .lines()
        .find(|line| matches!(*line, "```" | "```text"))
        .ok_or_else(|| format!("missing layout block in {name}"))?;
    let tree = section
        .split_once(&format!("{start}\n"))
        .and_then(|(_, tail)| tail.split_once("\n```"))
        .map(|(tree, _)| tree.trim_end())
        .filter(|tree| !tree.is_empty())
        .ok_or_else(|| format!("empty or incomplete layout in {name}"))?;
    Ok(tree.to_owned())
}

fn collect(root: &Dir, tree: &mut Folder, depth: usize) -> Result<()> {
    // Rendering uses the same recursion depth as the directory walk.
    if depth > 128 {
        return Err(format!(
            "structure map nesting exceeds 128 at {}",
            root.path().display()
        )
        .into());
    }
    for item in root.entry_names()? {
        let name = item
            .into_string()
            .map_err(|_| format!("non-UTF-8 name under {}", root.path().display()))?;
        if name.contains(['\r', '\n']) || component_problem(&name).is_some() {
            return Err(format!("unsupported name {name:?}").into());
        }
        match root.kind(&name)? {
            Some(EntryKind::File) => tree.files.push(name),
            Some(EntryKind::Dir) => {
                collect(&directory(root, &name)?, tree.folder(name), depth + 1)?
            }
            _ => {
                return Err(format!(
                    "expected a regular file or directory at {}/{}",
                    root.path().display(),
                    name
                )
                .into());
            }
        }
    }
    tree.finish();
    Ok(())
}

impl Stack {
    pub fn open(path: &Path) -> Result<Self> {
        let root = Dir::open(path)?;
        let output = directory(&directory(&root, "_blueprints")?, "structures")?;
        Ok(Self { root, output })
    }
    fn targets(&self) -> Result<Vec<Target>> {
        let registry = directory(
            &directory(&self.root, "_cross_target")?,
            "folder-structures",
        )?;
        let document = ImDocument::parse(read(&registry, "repo.toml")?)?;
        let rows = document
            .get("targets")
            .and_then(|item| item.as_table_like())
            .ok_or_else(|| format!("{REGISTRY}: missing [targets]"))?;
        let mut targets = Vec::new();
        for (name, row) in rows.iter() {
            let status = row
                .get("status")
                .and_then(|s| s.as_str())
                .ok_or_else(|| format!("{REGISTRY}: missing target status for {name:?}"))?;
            if status != "active" {
                continue;
            }
            if !valid_target(name) {
                return Err(format!("invalid active target {name:?}").into());
            }
            let mut tree = Folder::default();
            collect(&directory(&self.root, name)?, &mut tree, 0)?;
            targets.push(Target {
                id: name.to_owned(),
                tree,
            });
        }
        if targets.is_empty() {
            return Err(format!("{REGISTRY}: no active targets").into());
        }
        Ok(targets)
    }
    pub(crate) fn source(&self, path: &str) -> Result<Vec<u8>> {
        let mut parts = path.split('/').collect::<Vec<_>>();
        let name = parts.pop().ok_or("missing file name")?;
        let directory = self.root.walk(&parts)?.ok_or("missing directory")?;
        let (file, _) = directory.open_file(name)?.ok_or("missing file")?;
        Ok(read_bytes(file, path)?)
    }
}

impl Maps for Stack {
    fn snapshot(&self) -> Result<Snapshot> {
        let blueprints = directory(&self.root, "_blueprints")?;
        let sample = read(&self.output, "sample-project.md")?
            .split_once("```text\n")
            .and_then(|(_, s)| s.split_once("```"))
            .ok_or("missing sample project block")?
            .0
            .trim_end()
            .to_owned();
        Ok(Snapshot {
            targets: self.targets()?,
            sample,
            planned: layout(&blueprints, "_cross_target.md")?,
            worker: layout(&blueprints, "python-worker.md")?,
        })
    }
    fn markdown(&self, target: &Target) -> Page {
        documents::markdown(target)
    }
    fn readme(&self, view: &Snapshot) -> Page {
        documents::readme(view)
    }
    fn index(&self, view: &Snapshot) -> Page {
        documents::index(view)
    }
    fn explorer(&self, view: &Snapshot) -> Result<Page> {
        documents::explorer(view)
    }
    fn current(&self, page: &Page) -> Result<bool> {
        let Some((file, size)) = self.output.open_file(&page.name)? else {
            if self.output.kind(&page.name)?.is_some() {
                return Err(format!("invalid output {}", page.name).into());
            }
            return Ok(false);
        };
        if size != page.contents.len() as u64 {
            return Ok(false);
        }
        let mut bytes = Vec::new();
        file.take(size + 1).read_to_end(&mut bytes)?;
        Ok(bytes == page.contents.as_bytes())
    }
    fn publish(&self, page: &Page) -> Result<()> {
        let replace = self.output.is_file(&page.name)?;
        publish_in(
            &self.output,
            &page.name,
            &mut page.contents.as_bytes(),
            replace,
            Publication::Normal,
        )?;
        Ok(())
    }
}
