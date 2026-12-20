//! Git trees are compared by object ID without checkout. Read changed
//! documents from their own revisions for migration attribution.
use super::*;
use crate::graph::diff::git;
use shared_serialization_infrastructure::serialized_len;

struct Tree {
    root: PathBuf,
    nested: Option<&'static str>,
    directory: Option<QueryRoot>,
    _lease: Option<shared_stack_infrastructure::cache::CacheLease>,
    entries: BTreeMap<String, String>,
}

fn kind(path: &str) -> Option<&'static str> {
    let (_, tail) = path.split_once('/')?;
    let (folder, _) = tail.split_once('/')?;
    Some(match folder {
        "design-rules" => "rule",
        "folder-structures" => "folder_structure",
        "code-structures" | "comment-structures" | "templates" => "template",
        _ => return None,
    })
}

impl Tree {
    fn directory(
        dir: Dir,
        lease: Option<shared_stack_infrastructure::cache::CacheLease>,
        targets: &BTreeSet<&str>,
    ) -> Result<Self> {
        let root = QueryRoot { dir };
        let mut budget = ResponseBudget::new();
        let mut entries = BTreeMap::new();
        for &target in targets {
            for folder in [
                "design-rules",
                "folder-structures",
                "code-structures",
                "comment-structures",
                "templates",
            ] {
                for file in root.list_files(&format!("{target}/{folder}"), &mut budget)? {
                    check_cancelled()?;
                    entries.insert(file.clone(), hash(&root.read(&file)?));
                }
            }
        }
        Ok(Self {
            root: root.path().to_owned(),
            nested: None,
            directory: Some(root),
            _lease: lease,
            entries,
        })
    }

    fn read(ctx: &QueryContext, input: &str, targets: &BTreeSet<&str>) -> Result<Self> {
        let repo = &ctx.resolved.repo_root;
        let dir = repo.join(input);
        if dir.is_dir() {
            return Self::directory(Dir::open(&dir)?, None, targets);
        }
        validate_base(Some(input))?;
        if !input
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
        {
            return Err(invalid("expected a local stack directory, tag or commit"));
        }
        let filters = BTreeSet::new();
        let mut last = None;
        for root in [ctx.stack.path(), repo] {
            let commit = match git(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    "--end-of-options",
                    &format!("{input}^{{commit}}"),
                ],
                &filters,
            ) {
                Ok(id) => id,
                Err(HachiError::Git(_)) => continue,
                Err(e) => return Err(e),
            };
            let tree = git(
                root,
                &["ls-tree", "--full-tree", "-rz", commit.trim()],
                &filters,
            )?;
            let mut entries = BTreeMap::new();
            let config = if tree.split_terminator('\0').any(|r| {
                r.split_once('\t').is_some_and(|(_, p)| {
                    Path::new(p).starts_with(shared_stack_domain::pin::CONFIG_DIR_NAME)
                })
            }) {
                shared_stack_domain::pin::CONFIG_DIR_NAME
            } else {
                shared_stack_domain::pin::LEGACY_CONFIG_DIR_NAME
            };
            let prefix = format!("{config}/stack/");
            let mut nested = None;
            for record in tree.split_terminator('\0') {
                let (meta, raw) = record
                    .split_once('\t')
                    .ok_or_else(|| invalid("invalid Git tree"))?;
                if !meta.starts_with("100") {
                    continue;
                }
                let file = raw.strip_prefix(&prefix).unwrap_or(raw);
                if kind(file).is_none() || !targets.contains(file.split_once('/').unwrap().0) {
                    continue;
                }
                if raw != file {
                    nested = Some(config);
                }
                let oid = meta.split_ascii_whitespace().last().unwrap();
                let file = path(file)?;
                if entries.insert(file, oid.to_owned()).is_some() {
                    return Err(invalid("ambiguous stack tree"));
                }
            }
            let result = Self {
                root: PathBuf::from(
                    git(root, &["rev-parse", "--show-toplevel"], &filters)?.trim_end_matches('\n'),
                ),
                nested,
                directory: None,
                _lease: None,
                entries,
            };
            if !result.entries.is_empty() {
                return Ok(result);
            }
            last = Some(result);
        }
        if last.is_none()
            && shared_stack_domain::release::is_release_tag(input)
            && let Some((stack, lease)) = shared_stack_infrastructure::cache::cached_tag(
                ctx.resolved.repo_url.as_deref(),
                input,
            )?
        {
            return Self::directory(stack, lease, targets);
        }
        last.ok_or_else(|| invalid("stack revision or directory unavailable locally"))
    }

    fn blob(&self, oid: &str) -> Result<String> {
        git(&self.root, &["cat-file", "blob", oid], &BTreeSet::new())
    }

    fn metadata(&self, file: &str) -> Result<Option<Toml>> {
        let Some(digest) = self.entries.get(file) else {
            return Ok(None);
        };
        let text = if let Some(dir) = &self.directory {
            let text = dir.read(file)?;
            if hash(&text) != *digest {
                return Err(invalid("stack changed during comparison"));
            }
            text
        } else {
            self.blob(digest)?
        };
        Ok(Some(
            text.parse()
                .unwrap_or_else(|_| Toml::Table(Default::default())),
        ))
    }

    fn digest(&self, key: &str, mixed: bool) -> Result<Option<String>> {
        let Some(value) = self.entries.get(key) else {
            return Ok(None);
        };
        if mixed && self.directory.is_none() {
            return Ok(Some(hash(&self.blob(value)?)));
        }
        Ok(Some(value.clone()))
    }
}

pub(super) fn compare(
    compiler: &mut Compiler,
    args: &Args,
    targets: &BTreeSet<&str>,
    files: &[Source<'_>],
    report: &mut Report,
) -> Result<PathBuf> {
    let from = args.from.as_deref().unwrap_or_default();
    let to = args.to.as_deref().unwrap_or_default();
    let mut roots = targets.clone();
    roots.insert(ARBITER);
    let old = Tree::read(&compiler.ctx, from, &roots)?;
    let new = Tree::read(&compiler.ctx, to, &roots)?;
    let mixed = old.directory.is_some() != new.directory.is_some();
    let keys: BTreeSet<_> = old.entries.keys().chain(new.entries.keys()).collect();
    let mut changes = vec![];
    for file in keys {
        check_cancelled()?;
        let before = old.digest(file, mixed)?;
        let after = new.digest(file, mixed)?;
        if before == after {
            continue;
        }
        let (rank, change, severity) = if after.is_none() {
            (0, "removed", "error")
        } else if before.is_none() {
            (2, "added", "info")
        } else {
            (1, "changed", "warning")
        };
        changes.push((rank, file, change, severity, before, after));
    }
    changes.sort();
    for (_, file, change, severity, before, after) in changes {
        let object = kind(file).unwrap();
        let (owner, _) = file.split_once('/').unwrap();
        // Each target uses its own most recent binding. A rule moved to
        // another target can govern a different layer in the destination.
        let docs = [new.metadata(file)?, old.metadata(file)?];
        let mut layers = BTreeMap::new();
        for &target in targets {
            let Some(doc) = docs.iter().flatten().find(|doc| {
                if owner != ARBITER {
                    return target == owner;
                }
                let bindings = RuleBindings::read(owner, doc);
                matches!(bindings, RuleBindings::Unbound) || bindings.targets().any(|b| b == target)
            }) else {
                continue;
            };
            let layer = field(doc.get("metadata").unwrap_or(doc), "layer");
            let layer = (!layer.is_empty())
                .then_some(layer)
                .or_else(|| {
                    file.split('/').find(|part| {
                        matches!(
                            *part,
                            "domain" | "application" | "infrastructure" | "presentation" | "api"
                        )
                    })
                })
                .filter(|layer| {
                    compiler
                        .graph
                        .scope
                        .modules
                        .iter()
                        .any(|m| m.target == target && m.layers.iter().any(|l| l == layer))
                });
            layers.insert(target, layer);
        }
        if layers.is_empty() {
            continue;
        }
        let affected: Vec<_> = layers.keys().collect();
        let modules: Vec<_> = compiler
            .graph
            .scope
            .modules
            .iter()
            .filter(|m| {
                layers
                    .get(m.target.as_str())
                    .is_some_and(|layer| layer.is_none_or(|l| m.layers.iter().any(|v| v == l)))
            })
            .map(|m| json!({"target":m.target,"name":m.name}))
            .collect();
        let paths: BTreeSet<_> = files
            .iter()
            .filter(|f| {
                layers
                    .get(f.target)
                    .is_some_and(|layer| layer.is_none_or(|l| f.layer.is_none_or(|v| v == l)))
            })
            .map(|f| &f.path)
            .collect();
        let action = match change {
            "removed" => "Replace references to the removed",
            "added" => "Check adoption of the new",
            _ => "Reconcile consumers with the changed",
        };
        let message = format!("{action} {object} {file}");
        report.add(
            "stack-upgrade",
            severity,
            &format!("{object}_{change}"),
            file,
            1,
            &message,
        );
        let task = json!({"order":report.tasks.len()+1,"change":change,"kind":object,"path":file,"severity":severity,
            "message":message,"provenance":{"from":from,"to":to,"before":before,"after":after},
            "impacted_targets":affected,"impacted_modules":modules,"impacted_files":paths});
        compiler.budget.charge(serialized_len(&task))?;
        report.tasks.push(task);
    }
    Ok(if let Some(config) = new.nested {
        new.root.join(config).join("stack")
    } else {
        new.root
    })
}
