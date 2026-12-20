//! Read static imports from a Python AST. No module loading or evaluation.
use boundaries_domain::{Finding, worker::Source};
use shared_syntax_infrastructure::python::{
    ast::{self, Visitor},
    suite,
};
use std::collections::BTreeSet;

pub fn is_input(path: &str) -> bool {
    Source::locate(path).is_some()
}

pub fn check<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<(&'a str, Finding)> {
    check_policy(files, false)
}

pub(crate) fn check_policy<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    current: bool,
) -> Vec<(&'a str, Finding)> {
    let mut findings = Vec::new();
    let mut workers = BTreeSet::new();
    let mut sources = Vec::new();
    for (path, text) in files {
        match Source::locate(path) {
            None => {}
            Some(Err(message)) => findings.push((path, Finding { line: 0, message })),
            Some(Ok(source)) => {
                workers.insert(source.package);
                sources.push((path, text, source));
            }
        }
    }
    for (path, text, source) in sources {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut imports = Imports {
            lines: text.match_indices('\n').map(|(i, _)| i).collect(),
            source,
            current,
            workers: &workers,
            findings: Vec::new(),
        };
        match suite(path, text) {
            Ok(body) => {
                for stmt in body {
                    imports.visit_stmt(stmt);
                }
            }
            Err(error) => imports.report(
                error.offset.to_usize(),
                "cannot parse Python worker source (SyntaxError)".into(),
            ),
        }
        findings.extend(imports.findings.into_iter().map(|f| (path, f)));
    }
    findings
}

struct Imports<'a> {
    lines: Vec<usize>,
    source: Source<'a>,
    current: bool,
    workers: &'a BTreeSet<&'a str>,
    findings: Vec<Finding>,
}

impl Imports<'_> {
    fn report(&mut self, at: usize, message: String) {
        let line = self.lines.partition_point(|&pos| pos < at) + 1;
        self.findings.push(Finding { line, message });
    }

    fn record(&mut self, at: usize, name: &str) {
        if let Some(message) = self.source.violation(name, self.workers, self.current) {
            self.report(at, message);
        }
    }
}

impl Visitor for Imports<'_> {
    fn visit_stmt_import(&mut self, node: ast::StmtImport) {
        for name in node.names {
            self.record(node.range.start().to_usize(), name.name.as_str());
        }
    }

    fn visit_stmt_import_from(&mut self, node: ast::StmtImportFrom) {
        let at = node.range.start().to_usize();
        let level = node.level.map_or(0, |v| v.to_usize());
        let mut base = String::new();
        if level > 0 {
            // One dot means the containing package. Never redirect a relative
            // name to an unrelated top-level third-party module.
            let parents = self.source.file.split('/').count();
            if level > parents {
                self.report(
                    at,
                    "Python worker relative import leaves its package".into(),
                );
                return;
            }
            base.push_str(self.source.package);
            for p in self.source.file.split('/').take(parents - level) {
                base.push('.');
                base.push_str(p);
            }
        }
        if let Some(module) = node.module {
            if level > 0 {
                base.push('.');
            }
            base.push_str(module.as_str());
        }
        // At the package root the imported name selects the layer. Preserve
        // application.errors as the narrow observability exception as well.
        if base == self.source.package
            || base.strip_prefix(self.source.package) == Some(".application")
                && self.source.file.starts_with("observability/")
        {
            for alias in node.names {
                self.record(at, &format!("{base}.{}", alias.name));
            }
        } else {
            self.record(at, &base);
        }
    }

    fn visit_match_case(&mut self, case: ast::MatchCase) {
        // The generated visitor leaves auxiliary nodes such as cases empty.
        for stmt in case.body {
            self.visit_stmt(stmt);
        }
    }

    fn visit_expr(&mut self, _expr: ast::Expr) {
        // Expression children cannot contain an import statement.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inspect(file: &str, code: &str) -> Vec<(usize, String)> {
        check([(format!("workers/demo/src/demo/{file}").as_str(), code)])
            .into_iter()
            .map(|(_, f)| (f.line, f.message))
            .collect()
    }

    #[test]
    fn nested_relative_absolute_and_aliased_imports_keep_line_numbers() {
        let result = inspect(
            "application/services/task one.py",
            "import os, demo.api.routes as wire\nif False:\n    from ... import (constants, infrastructure as outside)\nfrom .. import api\nfrom other.infrastructure import x\nmatch x:\n    case 1:\n        from demo.main import build_app\ntry: pass\nexcept Exception:\n    import httpx\n",
        );
        assert_eq!(
            result.iter().map(|(line, _)| *line).collect::<Vec<_>>(),
            [1, 3, 8, 11]
        );
        for ((_, msg), edge) in result.iter().zip([
            "application -> api",
            "application -> infrastructure",
            "application -> main",
            "import httpx",
        ]) {
            assert!(msg.contains(edge), "{msg}");
        }
    }

    #[test]
    fn owner_checks_apply_to_sources_and_never_execute_them() {
        for (path, names) in [
            (
                "main.py",
                "demo.api, demo.application, demo.infrastructure, fastapi",
            ),
            ("infrastructure/http/http_client.py", "httpx, anyio"),
            ("api/dependencies.py", "fastapi, starlette.requests"),
            (
                "infrastructure/config/settings.py",
                "pydantic, pydantic_settings",
            ),
            ("api/schemas/body.py", "pydantic.fields"),
            ("infrastructure/browser/playwright_renderer.py", "idna"),
        ] {
            assert_eq!(
                inspect(path, &format!("import {names}\nraise RuntimeError()")),
                []
            );
        }
        assert!(
            inspect(
                "application/x.py",
                "from . import httpx\n# import httpx\ns='import httpx'"
            )
            .is_empty()
        );
        assert!(
            inspect(
                "observability/log.py",
                "from ..application import errors\nfrom demo.application.errors import Error"
            )
            .is_empty()
        );
        assert_eq!(
            inspect(
                "application/x.py",
                "import fastapi, uvicorn, requests, httpcore, pydantic, anyio"
            )
            .len(),
            6
        );
        assert_eq!(
            inspect("api/routes_not/route.py", "import fastapi").len(),
            1
        );
        assert_eq!(
            inspect(
                "api/dependencies.py",
                "from ..infrastructure.http import Client"
            )
            .len(),
            1
        );
    }

    #[test]
    fn rejects_invalid_packages_and_cross_worker_imports_but_ignores_tests() {
        let items = check([
            (
                "workers/u/src/u/application/task.py",
                "import v.application",
            ),
            ("workers/v/src/v/api/__init__.py", "from .... import x"),
            ("workers/u/src/z/main.py", "pass"),
            ("workers/u/tests/test_it.py", "import httpx"),
            ("workers/u/scripts/job.py", "from ("),
        ]);
        assert_eq!(items.len(), 3);
        assert!(items.iter().any(|(_, f)| f.message.contains("u -> v")));
        assert!(
            inspect("application/x.py", "from (\n")[0]
                .1
                .contains("cannot parse Python")
        );
    }
}
