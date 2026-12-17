//! Compare live implementation evidence with one immutable architecture snapshot.
use super::trace::{Source, under};
use super::*;
use contracts::{FeatureScope, PRODUCT};

mod structure;
mod upgrade;

#[derive(Default)]
struct Report {
    findings: Vec<Value>,
    tasks: Vec<Value>,
}

impl Report {
    fn add(
        &mut self,
        category: &str,
        severity: &str,
        code: &str,
        path: &str,
        line: u64,
        message: &str,
    ) {
        self.findings.push(json!({"category":category,"severity":severity,"code":code,"path":path,"line":line.max(1),"message":message}));
    }

    fn finish(mut self, graph: &ArchGraph, scope: &str, plan: Value) -> Value {
        self.findings.sort_by(|a, b| {
            for key in ["path", "category", "code", "message"] {
                let order = a[key].as_str().cmp(&b[key].as_str());
                if !order.is_eq() {
                    return order;
                }
            }
            a["line"].as_u64().cmp(&b["line"].as_u64())
        });
        self.findings.dedup();
        let mut severity = json!({"error":0,"warning":0,"info":0});
        let mut category =
            json!({"structural":0,"contract":0,"override":0,"documentation":0,"stack-upgrade":0});
        for f in &self.findings {
            for (counts, key) in [(&mut severity, "severity"), (&mut category, "category")] {
                let count = &mut counts[f[key].as_str().unwrap()];
                *count = json!(count.as_u64().unwrap() + 1);
            }
        }
        json!({"scope":scope,"status":if self.findings.is_empty() {"clean"} else {"drift"},
            "summary":{"total":self.findings.len(),"by_severity":severity,"by_category":category},
            "findings":self.findings,"migration_tasks":self.tasks,"snapshot_id":graph.snapshot_id,
            "contract_fingerprint":graph.contract_fingerprint,"change_plan":plan})
    }
}

fn uri(path: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

fn format_report(report: Value, format: &str) -> Result<Value> {
    let findings = report["findings"].as_array().unwrap();
    match format {
        "" | "json" => Ok(report),
        "sarif" => {
            let results:Vec<_>=findings.iter().map(|f|{
                let level=if f["severity"]=="info" {json!("note")}else{f["severity"].clone()};
                json!({"ruleId":f["code"],"level":level,"message":{"text":f["message"]},
                    "locations":[{"physicalLocation":{"artifactLocation":{"uri":uri(f["path"].as_str().unwrap())},
                        "region":{"startLine":f["line"]}}}],"properties":{"category":f["category"]}})
            }).collect();
            Ok(
                json!({"$schema":"https://json.schemastore.org/sarif-2.1.0.json","version":"2.1.0",
                "runs":[{"tool":{"driver":{"name":"hachi","version":env!("CARGO_PKG_VERSION")}},
                    "results":results,"properties":{"snapshot_id":report["snapshot_id"],"contract_fingerprint":report["contract_fingerprint"],"migration_tasks":report["migration_tasks"]}}]}),
            )
        }
        "text" => {
            use std::fmt::Write;
            let counts = &report["summary"]["by_severity"];
            let mut text = format!(
                "Architecture audit ({}) — {} errors, {} warnings, {} informational",
                report["scope"].as_str().unwrap(),
                counts["error"],
                counts["warning"],
                counts["info"]
            );
            for f in findings {
                write!(
                    text,
                    "\n{}:{} [{}] {} — {}",
                    f["path"].as_str().unwrap(),
                    f["line"],
                    f["severity"].as_str().unwrap(),
                    f["code"].as_str().unwrap(),
                    f["message"].as_str().unwrap()
                )
                .unwrap();
            }
            Ok(json!({"text":text,"snapshot_id":report["snapshot_id"],"status":report["status"]}))
        }
        _ => Err(invalid("unknown audit format")),
    }
}

pub fn audit_cli(
    repo: &Path,
    mut args: Map<String, Value>,
    format: &str,
    fail_on: &str,
) -> Result<i32> {
    use std::io::Write;
    args.retain(|_, v| !v.is_null());
    let repo = crate::pin::absolutize_path(repo)?;
    let report = GraphCache::default().compile_tool(&repo, "hachi_audit", &args)?;
    let counts = &report["summary"]["by_severity"];
    let fail = match fail_on {
        "none" => false,
        "error" => counts["error"] != 0,
        "warning" => counts["error"] != 0 || counts["warning"] != 0,
        _ => return Err(invalid("unknown failure threshold")),
    };
    let output = format_report(report, format)?;
    let text = if format == "text" {
        output["text"].as_str().unwrap().to_owned()
    } else {
        output.to_string()
    };
    writeln!(std::io::stdout().lock(), "{text}").map_err(|e| HachiError::io("stdout", e))?;
    Ok(i32::from(fail))
}

impl Compiler {
    pub(super) fn audit(mut self, args: &Args) -> Result<Value> {
        let graph = self.graph.clone();
        let scope = match arg(args, "scope") {
            "" => "repo",
            s => s,
        };
        let target = arg(args, "target");
        let module = arg(args, "module");
        let feature = arg(args, "feature");
        let paths: Vec<_> = args
            .get("paths")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .chain(args.get("path"))
            .map(|p| path(p.as_str().unwrap_or_default()))
            .collect::<Result<_>>()?;
        let valid = match scope {
            "repo" => target.is_empty(),
            "target" => !target.is_empty(),
            "module" => !module.is_empty(),
            "feature" => !feature.is_empty(),
            "path" => !paths.is_empty(),
            "stack-upgrade" => !arg(args, "from").is_empty() && !arg(args, "to").is_empty(),
            _ => false,
        };
        if !valid
            || (scope != "module" && !module.is_empty())
            || (scope != "feature" && !feature.is_empty())
            || (scope != "path" && !paths.is_empty())
            || (scope != "stack-upgrade" && (args.contains_key("from") || args.contains_key("to")))
        {
            return Err(invalid("missing or inconsistent audit scope selectors"));
        }
        let mut targets: BTreeSet<_> = graph
            .active_targets()
            .iter()
            .map(String::as_str)
            .filter(|t| target.is_empty() || *t == target)
            .collect();
        let mut report = Report::default();
        if scope == "path" {
            let mut owners = BTreeSet::new();
            for file in &paths {
                let exists = self.repo.is_dir(file)? || self.repo.open_file(file)?.is_some();
                let owner = graph.ownership(file, exists).unwrap_or_default();
                if !exists || owner.targets.is_empty() {
                    report.add(
                        "structural",
                        "error",
                        if exists {
                            "unowned_path"
                        } else {
                            "missing_path"
                        },
                        file,
                        1,
                        if exists {
                            "No active target owns this path"
                        } else {
                            "Path does not exist"
                        },
                    );
                }
                owners.extend(owner.targets.keys().copied());
            }
            targets.retain(|t| owners.contains(t));
        }
        let modules: Vec<_> = graph
            .scope
            .modules
            .iter()
            .filter(|m| {
                targets.contains(m.target.as_str())
                    && (module.is_empty() || m.name == module)
                    && (feature.is_empty() || m.features.iter().any(|f| f == feature))
                    && (paths.is_empty()
                        || graph
                            .module_paths(m)
                            .iter()
                            .any(|base| paths.iter().any(|p| under(base, p) || under(p, base))))
            })
            .collect();
        if matches!(scope, "module" | "feature") {
            targets.retain(|t| modules.iter().any(|m| m.target == *t));
            if modules.is_empty() {
                report.add(
                    "contract",
                    "error",
                    "missing_binding",
                    &self.product_path(PRODUCT),
                    1,
                    &format!("No module declared for {module}{feature}"),
                );
            }
        }
        let mut files = graph.inventory(&self.repo, &targets, &paths, &mut self.budget)?;
        if scope == "stack-upgrade" {
            upgrade::compare(&mut self, args, &targets, &files, &mut report)?;
            return format_report(
                report.finish(&graph, scope, Value::Null),
                arg(args, "format"),
            );
        }
        if matches!(scope, "module" | "feature") {
            files.retain(|f| f.belongs_to(&modules));
        }
        let plan = self.audit_contracts(args, &targets, &modules, &paths, &files, &mut report)?;
        self.structure(&modules, &files, &paths, &mut report)?;
        self.overrides(&targets, &paths, &mut report)?;
        self.audit_documents(&files, &mut report)?;
        format_report(report.finish(&graph, scope, plan), arg(args, "format"))
    }

    fn audit_contracts(
        &mut self,
        args: &Args,
        targets: &BTreeSet<&str>,
        modules: &[&ModuleSummary],
        paths: &[String],
        files: &[Source<'_>],
        report: &mut Report,
    ) -> Result<Value> {
        let graph = self.graph.clone();
        let scope = args.get("scope").and_then(Value::as_str).unwrap_or("repo");
        let module = arg(args, "module");
        let feature = arg(args, "feature");
        let lock = self.feature_lock()?;
        let features = FeatureScope::new(lock.as_ref(), feature);
        for m in modules {
            let product = self.product_path(PRODUCT);
            for id in &m.features {
                if !feature.is_empty() && feature != id {
                    continue;
                }
                if graph
                    .feature_ids
                    .as_ref()
                    .is_none_or(|ids| !ids.contains_key(id))
                {
                    report.add(
                        "contract",
                        "error",
                        "stale_feature_binding",
                        &product,
                        1,
                        &format!("{} references unknown feature {id}", m.name),
                    );
                } else if m.phase != "2" && !features.eligible(id) {
                    report.add(
                        "contract",
                        "error",
                        "phase_mismatch",
                        &product,
                        1,
                        &format!("Active module {} references deferred feature {id}", m.name),
                    );
                }
            }
            if m.phase == "2" && files.iter().any(|f| f.belongs_to(&[m])) {
                report.add(
                    "contract",
                    "warning",
                    "phase_mismatch",
                    &product,
                    1,
                    &format!("Deferred module {} has implementation files", m.name),
                );
            }
        }
        let mut local = args.clone();
        if targets.len() == 1 && scope != "repo" && scope != "path" {
            local.insert("target".into(), json!(targets.first()));
        }
        let plan = if !targets.is_empty() && self.ctx.app.is_some() {
            let finalize = matches!(scope, "repo" | "target" | "feature");
            let result = self.contracts(&local, finalize)?;
            for issue in result["warnings"].as_array().unwrap() {
                let source = issue["source"].as_str().unwrap();
                let code = issue["code"].as_str().unwrap();
                if code == "no_contracts" {
                    continue;
                }
                if !paths.is_empty() && !paths.iter().any(|p| under(&self.product_path(source), p))
                {
                    continue;
                }
                if let Some(i) = graph.document_at(source)
                    && let Some(ids) = graph.declarations.features.get(&i)
                    && !module.is_empty()
                    && !modules
                        .iter()
                        .any(|m| m.features.iter().any(|f| ids.contains(f)))
                {
                    continue;
                }
                let severity = if matches!(code, "missing_domain" | "incomplete_contract") {
                    "warning"
                } else {
                    "error"
                };
                let file = self.product_path(source);
                report.add(
                    "contract",
                    severity,
                    code,
                    &file,
                    1,
                    issue["message"].as_str().unwrap(),
                );
            }
            if finalize {
                let mut plan = result;
                // Keep unchanged contract bodies out of CI output.
                plan["operations"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|op| op["action"] != "noop");
                plan["summary"]["noop"] = json!(0);
                plan
            } else {
                Value::Null
            }
        } else {
            Value::Null
        };
        for (&i, ids) in &graph.declarations.features {
            let n = &graph.graph[i];
            if !paths.is_empty() && !paths.iter().any(|p| under(&self.product_path(&n.path), p)) {
                continue;
            }
            if scope != "repo"
                && !graph
                    .declarations
                    .resolved
                    .get(&i)
                    .is_some_and(|b| b.0.iter().any(|b| targets.contains(b.target.as_str())))
            {
                continue;
            }
            for id in ids {
                if (feature.is_empty() || id == feature)
                    && (module.is_empty() || modules.iter().any(|m| m.features.contains(id)))
                    && graph
                        .feature_ids
                        .as_ref()
                        .is_none_or(|index| !index.contains_key(id))
                {
                    report.add(
                        "contract",
                        "error",
                        "stale_feature_binding",
                        &self.product_path(&n.path),
                        1,
                        &format!("Unknown feature {id}"),
                    );
                }
            }
        }
        Ok(plan)
    }

    fn audit_documents(self, files: &[Source<'_>], report: &mut Report) -> Result<()> {
        let sources: BTreeSet<_> = files
            .iter()
            .filter(|f| symbols::language(&f.path).is_some())
            .map(|f| &f.path)
            .collect();
        if !sources.is_empty() {
            let args = json!({"paths":sources,"include_comments":false,"include_symbols":false});
            let docs = self.docs(args.as_object().unwrap())?;
            for f in docs["findings"].as_array().unwrap() {
                report.add(
                    "documentation",
                    "warning",
                    f["code"].as_str().unwrap(),
                    f["path"].as_str().unwrap(),
                    f["line"].as_u64().unwrap(),
                    &format!(
                        "{} — {}",
                        f["symbol"].as_str().unwrap(),
                        f["detail"].as_str().unwrap()
                    ),
                );
            }
        }
        Ok(())
    }

    fn product_path(&self, source: &str) -> String {
        match self.graph.app_prefix.as_deref() {
            Some(p) if !p.is_empty() && source.starts_with("product/") => format!("{p}/{source}"),
            _ => source.to_owned(),
        }
    }

    fn overrides(
        &mut self,
        targets: &BTreeSet<&str>,
        paths: &[String],
        report: &mut Report,
    ) -> Result<()> {
        for target in targets {
            for file in list_files_in(
                self.ctx.app.as_ref(),
                &format!("product/overrides/{target}"),
                &mut self.budget,
            )? {
                let dest = self.product_path(&file);
                if !is_toml(&file) || !paths.is_empty() && !paths.iter().any(|p| under(&dest, p)) {
                    continue;
                }
                let local = self.metadata(&file)?;
                let meta = local.get("metadata").unwrap_or(&local);
                let base = rel_below(&file, "product/overrides");
                let id = field(meta, "rule_id");
                let section = field(meta, "section");
                let reference = ["overrides", "base_rule", "stack_rule", "extends"]
                    .iter()
                    .map(|k| field(meta, k))
                    .find(|v| !v.is_empty());
                let stack = reference
                    .and_then(|r| {
                        self.graph.graph.node_weights().find(|n| {
                            n.kind == Kind::Rule
                                && !n.path.starts_with("product/")
                                && (n.id == r && n.target == *target || n.path == r)
                        })
                    })
                    .map(|n| n.path.as_str())
                    .unwrap_or(base);
                let unresolved = self
                    .graph
                    .document_at(&file)
                    .is_some_and(|i| self.graph.unresolved(i));
                let Some(text) = self.ctx.stack.read_optional(stack)? else {
                    if reference.is_some() || !section.is_empty() || !id.is_empty() || unresolved {
                        report.add(
                            "override",
                            "warning",
                            "missing_stack_rule",
                            &dest,
                            1,
                            &format!("Check the missing stack counterpart {stack}"),
                        );
                    }
                    continue;
                };
                self.budget.charge(text.len())?;
                let original = parse(&text, stack)?;
                let current = field(original.get("metadata").unwrap_or(&original), "rule_id");
                if unresolved
                    || reference.is_some_and(|r| r != current && r != stack)
                    || !id.is_empty() && !current.is_empty() && id != current && reference.is_none()
                {
                    report.add(
                        "override",
                        "error",
                        "stale_override",
                        &dest,
                        1,
                        &format!("Check rule references against {stack}"),
                    );
                }
                let sections = local
                    .as_table()
                    .into_iter()
                    .flat_map(|t| t.iter())
                    .filter(|(k, v)| k.as_str() != "metadata" && v.is_table())
                    .map(|(k, _)| k.as_str())
                    .chain((!section.is_empty()).then_some(section));
                for name in sections {
                    if name
                        .split('.')
                        .try_fold(&original, |t, k| t.get(k))
                        .is_none()
                    {
                        report.add(
                            "override",
                            "warning",
                            "stale_section",
                            &dest,
                            1,
                            &format!("Section {name} is absent in {stack}"),
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sarif_locations_encode_uri_delimiters_and_utf8() {
        assert_eq!(uri("src/é #1?%.rs"), "src/%C3%A9%20%231%3F%25.rs");
    }
}
