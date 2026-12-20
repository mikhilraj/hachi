//! Explicit section includes and code templates’ references to comment directories.
use super::*;
use shared_serialization_infrastructure::toml;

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

// Swift spells the element "static let" and the file "static-let.toml".
fn comment_stems(name: &str) -> impl Iterator<Item = &str> {
    std::iter::once(name).chain((name == "static let").then_some("static-let"))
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
            let directories = self.comment_directories(ctx, watch, roots, &citation)?;
            let CommentRef {
                from,
                source,
                reference,
                elements,
            } = citation;
            let Some(directory) = directories.first() else {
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
                    if !self.connect_comment_element(from, &directories, &name)? {
                        self.unresolved(
                            from,
                            &source,
                            Relation::MustRead,
                            &format!("comment_structure_ref {}/{name}.toml", directory.path),
                        )?;
                    }
                }
            } else {
                // A product-only directory can add templates to the source's mirror.
                for prefix in directories
                    .iter()
                    .flat_map(|dir| dir.layers(format!("{}/", dir.path)))
                {
                    let members: Vec<_> = self
                        .comment_members(&prefix)
                        .filter_map(|path| self.arch.document_at(path))
                        .collect();
                    for to in members {
                        self.edge(from, to, Relation::MustRead, Declared)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn comment_members<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a str> {
        self.fingerprints
            .range(prefix.to_owned()..)
            .map(|(path, _)| path.as_str())
            .take_while(move |path| path.starts_with(prefix))
            .filter(move |path| !path[prefix.len()..].contains('/'))
    }

    // A product-only parent may exist solely for an unrelated subtree.
    fn supplies_comments(&self, folder: &str, elements: Option<&[String]>) -> bool {
        let present = |path: &str| {
            self.arch.filtered_documents.contains(path) || self.arch.document_at(path).is_some()
        };
        match elements {
            Some(names) => names.iter().any(|name| {
                comment_stems(name).any(|stem| present(&format!("{folder}/{stem}.toml")))
            }),
            None => self.comment_members(&format!("{folder}/")).any(present),
        }
    }

    // Active directories (including empty ones) were visited during the scan.
    // For inactive targets only check existence, without loading any documents.
    fn comment_directories(
        &self,
        ctx: &QueryContext,
        watch: &mut Watch,
        roots: &CitationRoots,
        citation: &CommentRef,
    ) -> Result<Vec<CommentDirectory>> {
        let mut directories = Vec::new();
        let reference = &citation.reference;
        let candidates = roots.comment_folders(&citation.source, reference);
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
                    shared_stack_domain::pin::strip_config_prefix(reference).is_none()
                        && !is_app_path(&folder)
                });
                let direct = watch.tracked_directory(root, &folder);
                if !direct {
                    let Some(app) = overrides else { continue };
                    let product = format!("product/overrides/{folder}");
                    if !watch.tracked_directory(app, &product)
                        || !self.supplies_comments(&product, citation.elements.as_deref())
                    {
                        continue;
                    }
                }
                directories.push(CommentDirectory {
                    path: folder,
                    include_overrides: overrides.is_some(),
                    inactive: None,
                });
                // An explicit stack directory is authoritative. A product-only
                // folder can supply just part of a mirrored selection.
                if direct {
                    break;
                }
            } else if self.arch.registered_targets.contains(target)
                && let Some(dir) = watch.directory(root, &folder)?
            {
                directories.push(CommentDirectory {
                    path: folder,
                    include_overrides: false,
                    inactive: Some(dir),
                });
                break;
            }
        }
        Ok(directories)
    }

    fn connect_comment_element(
        &mut self,
        from: NodeIndex,
        directories: &[CommentDirectory],
        name: &str,
    ) -> Result<bool> {
        let directory = &directories[0];
        if let Some(dir) = &directory.inactive {
            return dir.is_file(&format!("{name}.toml"));
        }
        // Exhaust both layers at each spelling before trying a fallback.
        let mut connect = |directory: &CommentDirectory, path: String| -> Result<bool> {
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
        for candidate in directories {
            for stem in comment_stems(name) {
                if connect(candidate, format!("{}/{stem}.toml", candidate.path))? {
                    return Ok(true);
                }
            }
        }
        let Some((target, _)) = directory.path.split_once("/comment-structures") else {
            return Ok(false);
        };
        let root = format!("{target}/comment-structures");
        // Kotlin XML entries, including manifest elements, use the resources template.
        if name == "string-entry" {
            return connect(
                directory,
                format!("{root}/features/_template/resources/strings/string-entry.toml"),
            );
        }
        let stem = comment_stems(name).last().unwrap();
        connect(directory, format!("{root}/composition_root/{stem}.toml"))
    }
}

impl CitationRoots<'_> {
    fn comment_folders(&self, source: &str, reference: &str) -> [Option<String>; 2] {
        if let Some(tail) = shared_stack_domain::pin::strip_config_prefix(reference) {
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
