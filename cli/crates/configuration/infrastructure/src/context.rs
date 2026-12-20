//! Logical view of a stack and exactly one app. All views in a run borrow
//! their strings and source-preserving TOML documents from one inventory.
use shared_serialization_infrastructure::toml_edit::{ImDocument, Item, TableLike};
use std::collections::{BTreeMap, BTreeSet};

pub use configuration_domain::targets::REGISTRY;
use configuration_domain::targets::{ARBITER, BUILTIN, MIRRORS};
pub type Document = ImDocument<String>;

#[derive(Default)]
pub struct Context<'a> {
    pub app_root: String,
    pub files: BTreeMap<&'a str, &'a str>,
    pub citation_files: BTreeMap<&'a str, &'a str>,
    pub app_files: BTreeSet<&'a str>,
    pub extra_app_files: BTreeSet<&'a str>,
    pub dirs: BTreeSet<&'a str>,
    pub stack_dirs: BTreeSet<&'a str>,
    pub links: BTreeSet<&'a str>,
    pub escaping_links: BTreeSet<&'a str>,
    pub binary: BTreeSet<&'a str>,
    pub lossy: BTreeSet<&'a str>,
    pub repo_files: BTreeMap<&'a str, &'a str>,
    pub repo_links: BTreeSet<&'a str>,
    pub example_codes: BTreeMap<&'a str, &'a str>,
    pub toml: BTreeMap<&'a str, &'a Document>,
    pub toml_errors: BTreeMap<&'a str, &'a str>,
    pub app_errors: BTreeMap<&'a str, &'a str>,
    pub targets: Vec<String>,
    pub mirror_targets: Vec<String>,
    pub later_targets: Vec<String>,
    pub generated: BTreeSet<String>,
    pub app_is_example: bool,
    pub cached_pin: bool,
}

impl<'a> Context<'a> {
    pub fn registry(&self) -> Option<&'a dyn TableLike> {
        self.toml.get(REGISTRY)?.get("targets")?.as_table_like()
    }
    pub fn generated_targets(&self) -> impl Iterator<Item = &str> {
        self.targets
            .iter()
            .filter(|t| self.generated.contains(t.as_str()))
            .map(String::as_str)
    }
    pub fn target_of<'s>(&self, path: &'s str) -> Option<&'s str> {
        let first = path.split('/').next()?;
        self.targets.iter().any(|t| t == first).then_some(first)
    }
    pub fn tomls_under<'c>(
        &'c self,
        dir: &str,
    ) -> impl Iterator<Item = (&'a str, &'a Document)> + 'c + use<'a, 'c> {
        let prefix = format!("{}/", dir.trim_end_matches('/'));
        self.toml
            .range::<str, _>((
                std::ops::Bound::Included(prefix.as_str()),
                std::ops::Bound::Unbounded,
            ))
            .take_while(move |(p, _)| p.starts_with(&prefix))
            .map(|(&p, &v)| (p, v))
    }
    pub fn select_targets(&mut self) {
        let mut active = vec![ARBITER.to_owned()];
        let mut mirrors = Vec::new();
        let mut later = Vec::new();
        if let Some(registry) = self.registry() {
            for (target, row) in registry.iter() {
                let status = row.get("status").and_then(Item::as_str);
                if status == Some("later") {
                    later.push(target.to_owned());
                }
                if status != Some("active") && target != "_cross_target" {
                    continue;
                }
                if target != "_cross_target" {
                    active.push(target.to_owned());
                }
                if row.get("mirror").and_then(Item::as_bool) == Some(true) {
                    mirrors.push(target.to_owned());
                }
            }
        } else {
            mirrors.extend(MIRRORS.iter().copied().map(String::from));
            active = BUILTIN.iter().copied().map(String::from).collect();
        }
        self.generated = active
            .iter()
            .filter(|t| {
                let prefix = format!("{t}/");
                self.files
                    .range(prefix.as_str()..)
                    .next()
                    .is_some_and(|(key, _)| key.starts_with(&prefix))
            })
            .cloned()
            .collect();
        self.targets = active;
        self.mirror_targets = mirrors;
        self.later_targets = later;
    }
}

pub fn strings(item: Option<&Item>) -> Option<Vec<&str>> {
    item?.as_array()?.iter().map(|v| v.as_str()).collect()
}

pub fn tables(item: &Item) -> Vec<&dyn TableLike> {
    if let Some(t) = item.as_array_of_tables() {
        t.iter().map(|r| r as &dyn TableLike).collect()
    } else if let Some(t) = item.as_array() {
        t.iter()
            .filter_map(|r| r.as_inline_table().map(|row| row as &dyn TableLike))
            .collect()
    } else {
        Vec::new()
    }
}
