//! Build a standalone product tree without modifying the source or inheriting its history.
use crate::{error::Result, graph};
use release_infrastructure::export::{self, Git};
use shared_serialization_infrastructure::{serde::Deserialize, serde_json::Value};
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct Export {
    pub repo_dir: PathBuf,
    pub output_dir: PathBuf,
    #[serde(default)]
    pub git_init: bool,
    pub tag: Option<String>,
    pub author_name: Option<String>,
    pub author_email: Option<String>,
    #[serde(default)]
    pub approve: bool,
}

impl Export {
    pub fn run(&self) -> Result<Value> {
        export::Export {
            repo_dir: &self.repo_dir,
            output_dir: &self.output_dir,
            approve: self.approve,
            git: Git {
                git_init: self.git_init,
                tag: self.tag.as_deref(),
                author_name: self.author_name.as_deref(),
                author_email: self.author_email.as_deref(),
            },
            git_sources: graph::git_sources,
            checked_path: graph::compile::path,
            audit_summary: graph::audit_summary,
        }
        .run()
    }
}
