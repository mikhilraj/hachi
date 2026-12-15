//! Explicit section includes and code templates’ references to comment directories.
use super::*;

pub(super) struct CommentRef {
    from: NodeIndex,
    source: Arc<str>,
    reference: String,
    elements: Option<Vec<String>>,
}

impl Builder {
    pub(super) fn includes(
        &mut self,
        from: NodeIndex,
        source: &Arc<str>,
        sections: &[toml::Value],
    ) -> Result<()> {
        for (i, section) in sections.iter().enumerate() {
            if section.get("type").and_then(toml::Value::as_str) != Some("include") {
                continue;
            }
            match section.get("path").and_then(toml::Value::as_str) {
                Some(path) if !path.trim().is_empty() => {
                    self.cite(from, source, CitationKind::Include, path)?
                }
                _ => self.unresolved(
                    from,
                    source,
                    Relation::MustRead,
                    &format!("sections[{i}] include path"),
                )?,
            }
        }
        Ok(())
    }

    pub(super) fn comment_ref(
        &mut self,
        from: NodeIndex,
        source: &Arc<str>,
        value: &toml::Value,
        elements: Option<&toml::Value>,
    ) -> Result<()> {
        let Some(reference) = value.as_str().filter(|s| !s.trim().is_empty()) else {
            return self.unresolved(from, source, Relation::MustRead, "comment_structure_ref");
        };
        self.budget
            .charge(std::mem::size_of::<CommentRef>() + reference.len())?;
        let elements = if let Some(value) = elements {
            let mut names = Vec::new();
            if let Some(items) = value.as_array() {
                for (i, item) in items.iter().enumerate() {
                    if let Some(name) = item
                        .as_str()
                        .filter(|s| !s.trim().is_empty() && dir::component_problem(s).is_none())
                    {
                        self.budget
                            .charge(std::mem::size_of::<String>() + name.len())?;
                        names.push(name.to_owned());
                    } else {
                        self.unresolved(
                            from,
                            source,
                            Relation::MustRead,
                            &format!("elements[{i}]"),
                        )?;
                    }
                }
            } else {
                self.unresolved(from, source, Relation::MustRead, "elements")?;
            }
            Some(names)
        } else {
            None
        };
        self.comment_refs.push(CommentRef {
            from,
            source: source.clone(),
            reference: reference.into(),
            elements,
        });
        Ok(())
    }

    pub(super) fn connect_comments(
        &mut self,
        ctx: &QueryContext,
        watch: &mut Watch,
        roots: &CitationRoots,
    ) -> Result<()> {
        for citation in std::mem::take(&mut self.comment_refs) {
            check_cancelled()?;
            let CommentRef {
                from,
                source,
                reference,
                elements,
            } = citation;
            let candidates = roots.comment_folders(&source, &reference);
            let Some((folder, inactive_dir)) = self.comment_directory(ctx, watch, candidates)?
            else {
                self.unresolved(
                    from,
                    &source,
                    Relation::MustRead,
                    &format!("comment_structure_ref {reference}"),
                )?;
                continue;
            };
            if let Some(names) = elements {
                for name in names {
                    let file = format!("{name}.toml");
                    let path = format!("{folder}/{file}");
                    if self.arch.filtered_documents.contains(&path) {
                        continue;
                    }
                    if let Some(to) = self.comment_element(&folder, &name, &path) {
                        self.edge(from, to, Relation::MustRead, Declared)?;
                    } else if !inactive_dir
                        .as_ref()
                        .map(|dir| dir.is_file(&file))
                        .transpose()?
                        .unwrap_or(false)
                    {
                        self.unresolved(
                            from,
                            &source,
                            Relation::MustRead,
                            &format!("comment_structure_ref {path}"),
                        )?;
                    }
                }
            } else {
                // A directory reference without a selector covers its immediate templates.
                let prefix = format!("{folder}/");
                let members: Vec<_> = self
                    .fingerprints
                    .range(prefix.clone()..)
                    .take_while(|(path, _)| path.starts_with(&prefix))
                    .filter(|(path, _)| !path[prefix.len()..].contains('/'))
                    .filter_map(|(path, _)| self.arch.document_at(path))
                    .collect();
                for to in members {
                    self.edge(from, to, Relation::MustRead, Declared)?;
                }
            }
        }
        Ok(())
    }

    // Active directories (including empty ones) were visited during the scan.
    // For inactive targets only check existence, without loading any documents.
    fn comment_directory(
        &self,
        ctx: &QueryContext,
        watch: &mut Watch,
        candidates: [Option<String>; 2],
    ) -> Result<Option<(String, Option<Dir>)>> {
        for folder in candidates.into_iter().flatten() {
            let local = rel_below(&folder, "product/overrides");
            let Some((target, rest)) = local.split_once('/') else {
                continue;
            };
            if !Path::new(rest).starts_with("comment-structures") {
                continue;
            }
            let root = if is_app_path(&folder) {
                let Some(app) = &ctx.app else { continue };
                app
            } else {
                &ctx.stack
            };
            if self.target(target).is_some() {
                if watch.tracked_directory(root, &folder) {
                    return Ok(Some((folder, None)));
                }
            } else if self.arch.registered_targets.contains(target)
                && let Some(dir) = watch.directory(root, &folder)?
            {
                return Ok(Some((folder, Some(dir))));
            }
        }
        Ok(None)
    }

    fn comment_element(&self, folder: &str, name: &str, path: &str) -> Option<NodeIndex> {
        if let Some(to) = self.arch.document_at(path) {
            return Some(to);
        }
        let (target, _) = folder.split_once("/comment-structures")?;
        let root = format!("{target}/comment-structures");
        // Kotlin XML entries, including manifest elements, use the resources template.
        if name == "string-entry" {
            return self.arch.document_at(&format!(
                "{root}/features/_template/resources/strings/string-entry.toml"
            ));
        }
        // Swift spells the element "static let" and the file "static-let.toml".
        let stem = if name == "static let" {
            "static-let"
        } else {
            name
        };
        if stem != name
            && let Some(to) = self.arch.document_at(&format!("{folder}/{stem}.toml"))
        {
            return Some(to);
        }
        self.arch
            .document_at(&format!("{root}/composition_root/{stem}.toml"))
    }
}

impl CitationRoots<'_> {
    fn comment_folders(&self, source: &str, reference: &str) -> [Option<String>; 2] {
        if let Some(tail) = reference.strip_prefix(".code-generation-config/") {
            return [self.anchored(tail), None];
        }
        if reference.starts_with(['/', '\\']) {
            return [None, None];
        }
        let mut parts = rel_below(source, "product/overrides").split('/');
        let target = parts.next().unwrap();
        let base = self.stack.join(target);
        // code-structures/{language}/{group}/_template/... can use the short form.
        let mirror = if let (Some(group), Some("_template"), Some(rest)) = (
            parts.nth(2),
            parts.next(),
            reference.strip_prefix("comment-structures/"),
        ) && !reference.contains("/_template/")
        {
            self.resolve(
                base.join("comment-structures")
                    .join(group)
                    .join("_template"),
                rest,
            )
        } else {
            None
        };
        [self.resolve(base, reference), mirror]
    }
}
