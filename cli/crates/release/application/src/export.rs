//! The same ordered selection and transformations drive preview and publication.
use release_domain::{
    export::{Changes, EXCLUDED, Patterns, excluded},
    hygiene::{Documents, Warning},
};
use shared_kernel_domain::error::Result;
use std::collections::BTreeSet;

pub enum Entry {
    Missing,
    Unsupported,
    File { bytes: Vec<u8>, mode: u32 },
}

pub trait Tree {
    fn candidates(&self) -> Result<BTreeSet<String>>;
    fn present(&self, name: &str) -> Result<bool>;
    fn checkpoint(&self) -> Result<()>;
    fn read(&self, path: &str) -> Result<Entry>;
    fn write(&self, path: &str, bytes: &[u8], mode: u32) -> Result<()>;
}

#[derive(Default)]
pub struct Report {
    pub files: Vec<String>,
    pub stripped: BTreeSet<String>,
    pub changes: Changes,
    pub warnings: Vec<Warning>,
}

pub fn build(tree: &impl Tree, patterns: &impl Patterns, publish: bool) -> Result<Report> {
    let mut report = Report::default();
    let mut docs = Documents::default();
    let files = tree.candidates()?;
    for name in EXCLUDED {
        if tree.present(name)? {
            report.stripped.insert(format!("{name}/"));
        }
    }
    for path in files {
        tree.checkpoint()?;
        if path.split('/').any(excluded) {
            report.stripped.insert(path);
            continue;
        }
        match tree.read(&path)? {
            Entry::Missing => continue,
            Entry::Unsupported => {
                report.stripped.insert(path);
            }
            Entry::File { mut bytes, mode } => {
                report.changes.transform(&path, &mut bytes, patterns);
                docs.record(&path, &bytes);
                if publish {
                    tree.write(&path, &bytes, mode)?;
                }
                report.files.push(path);
            }
        }
    }
    report.warnings = docs.warnings();
    Ok(report)
}
