//! Explicit section includes and code templates’ references to comment directories.
use super::*;

pub(super) struct CommentRef {
    from: NodeIndex,
    source: Arc<str>,
    reference: String,
    elements: Option<Vec<String>>,
}

struct CommentDirectory {
    path: String,
    include_overrides: bool,
    inactive: Option<Dir>,
}

impl CommentDirectory {
    // A relative reference reads the stack template together with any product
    // override. An anchored reference names just one physical layer.
    fn layers(&self, path: String) -> impl Iterator<Item = String> {
        let product = self
            .include_overrides
            .then(|| format!("product/overrides/{path}"));
        std::iter::once(path).chain(product)
    }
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
            let Some(directory) = self.comment_directory(ctx, watch, roots, &source, &reference)?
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
                    if !self.connect_comment_element(from, &directory, &name)? {
                        self.unresolved(
                            from,
                            &source,
                            Relation::MustRead,
                            &format!("comment_structure_ref {}/{name}.toml", directory.path),
                        )?;
                    }
                }
            } else {
                // A directory reference without a selector covers its immediate templates.
                for prefix in directory.layers(format!("{}/", directory.path)) {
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
        }
        Ok(())
    }

    // Active directories (including empty ones) were visited during the scan.
    // For inactive targets only check existence, without loading any documents.
    fn comment_directory(
        &self,
        ctx: &QueryContext,
        watch: &mut Watch,
        roots: &CitationRoots,
        source: &str,
        reference: &str,
    ) -> Result<Option<CommentDirectory>> {
        let candidates = roots.comment_folders(source, reference);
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
                let overrides = ctx.app.as_ref().filter(|_| {
                    !reference.starts_with(".code-generation-config/") && !is_app_path(&folder)
                });
                if watch.tracked_directory(root, &folder)
                    || overrides.is_some_and(|app| {
                        watch.tracked_directory(app, &format!("product/overrides/{folder}"))
                    })
                {
                    return Ok(Some(CommentDirectory {
                        path: folder,
                        include_overrides: overrides.is_some(),
                        inactive: None,
                    }));
                }
            } else if self.arch.registered_targets.contains(target)
                && let Some(dir) = watch.directory(root, &folder)?
            {
                return Ok(Some(CommentDirectory {
                    path: folder,
                    include_overrides: false,
                    inactive: Some(dir),
                }));
            }
        }
        Ok(None)
    }

    fn connect_comment_element(
        &mut self,
        from: NodeIndex,
        directory: &CommentDirectory,
        name: &str,
    ) -> Result<bool> {
        if let Some(dir) = &directory.inactive {
            return dir.is_file(&format!("{name}.toml"));
        }
        let folder = &directory.path;
        // Exhaust both layers at each spelling before trying a fallback.
        let mut connect = |path: String| -> Result<bool> {
            let mut found = false;
            for path in directory.layers(path) {
                if self.arch.filtered_documents.contains(&path) {
                    found = true;
                } else if let Some(to) = self.arch.document_at(&path) {
                    self.edge(from, to, Relation::MustRead, Declared)?;
                    found = true;
                }
            }
            Ok(found)
        };
        if connect(format!("{folder}/{name}.toml"))? {
            return Ok(true);
        }
        let Some((target, _)) = folder.split_once("/comment-structures") else {
            return Ok(false);
        };
        let root = format!("{target}/comment-structures");
        // Kotlin XML entries, including manifest elements, use the resources template.
        if name == "string-entry" {
            return connect(format!(
                "{root}/features/_template/resources/strings/string-entry.toml"
            ));
        }
        // Swift spells the element "static let" and the file "static-let.toml".
        let stem = if name == "static let" {
            "static-let"
        } else {
            name
        };
        if stem != name && connect(format!("{folder}/{stem}.toml"))? {
            return Ok(true);
        }
        connect(format!("{root}/composition_root/{stem}.toml"))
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
