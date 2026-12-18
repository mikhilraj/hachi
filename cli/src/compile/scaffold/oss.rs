//! Release files share one list of local commands and CI steps. Workflow commands
//! accept only the validated project identifier, never free-form metadata.
use super::*;

const CARGO: &str =
    "cargo fmt --check\ncargo clippy --all-targets -- -D warnings\ncargo test --workspace";

fn checks(targets: &BTreeSet<String>, name: &str) -> Result<(String, String)> {
    let mut steps = Vec::new();
    let apple = targets.iter().any(|target| swift_target(target));
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        || !name.starts_with(|c: char| c.is_ascii_alphanumeric())
    {
        return Err(invalid(
            "invalid project identifier for the release workflow",
        ));
    }
    if targets
        .iter()
        .any(|t| matches!(t.as_str(), ARBITER | "rust-sdk" | "rust-backend"))
    {
        steps.push(("contracts", CARGO));
    }
    for target in targets {
        let step = match target.as_str() {
            ARBITER => continue,
            "rust-sdk" => ("sdk", CARGO),
            "rust-backend" => ("backend", CARGO),
            "desktop" => ("desktop", CARGO),
            "graphics" => ("graphics", CARGO),
            "kotlin-app" | "kotlin-sdk" | "wear-app" => ("android", "./gradlew build test"),
            "react-web" | "browser-extension" => (
                "web",
                "corepack enable\npnpm install --frozen-lockfile\npnpm -r run build\npnpm -r run test",
            ),
            "python-worker" => (
                "workers/{project}_worker",
                "python3 -m pip install --group dev .\npython3 -m pytest",
            ),
            "c-lib" => (
                "c",
                "cmake -S . -B build\ncmake --build build --config Release\nctest --test-dir build -C Release --output-on-failure",
            ),
            "swift-sdk" => ("ios/swift-sdk", "swift build\nswift test"),
            "swift-app" => (
                "ios/swift-app",
                "xcodebuild test -workspace {Project}.xcworkspace -scheme {project} -destination 'platform=iOS Simulator,name=iPhone 17'",
            ),
            "watchos-app" => (
                "ios/watchos-app",
                "xcodebuild test -workspace {Project}Watch.xcworkspace -scheme {project}-watch -destination 'platform=watchOS Simulator,name=Apple Watch Series 11 (46mm)'",
            ),
            "macos-app" => (
                "macos/macos-app",
                "xcodebuild test -workspace {Project}.xcworkspace -scheme {project} -destination 'platform=macOS'",
            ),
            _ => return Err(invalid("unknown release build target")),
        };
        if !steps.contains(&step) {
            steps.push(step);
        }
    }
    let runner = if apple {
        "macos-latest"
    } else {
        "ubuntu-latest"
    };
    let mut ci = format!(
        "name: CI
on: [push, pull_request]
permissions:
  contents: read
jobs:
  test:
    runs-on: {runner}
    steps:
      - uses: actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803
        with:
          persist-credentials: false
"
    );
    let mut local = String::from("Run these commands from the repository root.\n\n```sh\n");
    for (dir, commands) in steps {
        let dir = dir.replace("{project}", name);
        let commands = commands
            .replace("{project}", name)
            .replace("{Project}", &pascal(name));
        local.push_str(&format!(
            "(cd {dir} && {})\n",
            commands.replace('\n', " && ")
        ));
        ci.push_str(&format!(
            "      - name: Check {dir}\n        working-directory: {dir}\n        run: |\n"
        ));
        for command in commands.lines() {
            ci.push_str(&format!("          {command}\n"));
        }
    }
    local.push_str("```\n");
    Ok((local, ci))
}

impl Compiler {
    pub(super) fn oss(mut self, license: &str) -> Result<Value> {
        let (license, template) = match license {
            "" | "Apache-2.0" => ("Apache-2.0", include_str!("Apache-2.0.txt")),
            "MIT" => ("MIT", include_str!("MIT.txt")),
            _ => return Err(invalid("unsupported license")),
        };
        self.plan.scope = json!({"kind":"repository"});
        let project = self.metadata(PROJECT)?;
        let developer = self.metadata(DEVELOPER)?;
        let project = project.get("project").unwrap_or(&project);
        let developer = developer.get("developer").unwrap_or(&developer);
        let name = field(project, "name");
        let display = field(project, "display_name");
        let author = field(developer, "name");
        let email = field(developer, "email");
        // The graph always includes the arbiter for queries. Only explicitly
        // listed targets belong in release documentation and build jobs.
        let scope = &self.graph.scope;
        let targets = &scope.listed_targets;
        for target in targets {
            ensure_active_target(target, scope)?;
        }
        if targets.is_empty()
            || scope.pending_targets
            || scope.invalid_modules
            || scope.modules.iter().any(|m| m.pending_identity)
            || [name, display, author, email]
                .iter()
                .any(|s| s.is_empty() || s.starts_with("[fill]") || s.contains(char::is_control))
            || !email.contains('@')
            || email.contains(['<', '>'])
            || email.contains(char::is_whitespace)
        {
            return Err(invalid(
                "complete the project identity, developer contact, targets and modules before release",
            ));
        }
        let year = match developer.get("year") {
            Some(value) => {
                let year = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(invalid("developer.year must be a four-digit year"));
                }
                year
            }
            None => today()?.rsplit('-').next().unwrap().to_owned(),
        };
        let copyright = format!("{year} {author}");
        let mut architecture = String::new();
        for target in targets {
            let modules = scope
                .modules
                .iter()
                .filter(|m| m.target == *target)
                .map(|m| format!("`{}`", m.name))
                .collect::<Vec<_>>();
            architecture.push_str(&format!("- `{target}`"));
            if !modules.is_empty() {
                architecture.push_str(" — ");
                architecture.push_str(&modules.join(", "));
            }
            architecture.push('\n');
        }
        for module in scope.modules.iter().filter(|m| m.target.is_empty()) {
            architecture.push_str(&format!("- Module `{}`\n", module.name));
        }
        let (local, ci) = checks(targets, name)?;
        let badge = license.replace('-', "--");
        let banner_path = format!("docs/assets/{name}-banner.svg");
        let svg_title = display
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;");
        let banner_svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 780 180\" width=\"780\" height=\"180\" role=\"img\" aria-label=\"{svg_title}\">\n\
  <defs>\n\
    <linearGradient id=\"bg\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\">\n\
      <stop offset=\"0%\" stop-color=\"#0f172a\"/>\n\
      <stop offset=\"100%\" stop-color=\"#1e293b\"/>\n\
    </linearGradient>\n\
    <linearGradient id=\"accent\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"0\">\n\
      <stop offset=\"0%\" stop-color=\"#38bdf8\"/>\n\
      <stop offset=\"100%\" stop-color=\"#818cf8\"/>\n\
    </linearGradient>\n\
  </defs>\n\
  <rect width=\"780\" height=\"180\" rx=\"16\" fill=\"url(#bg)\"/>\n\
  <rect x=\"48\" y=\"128\" width=\"96\" height=\"4\" rx=\"2\" fill=\"url(#accent)\"/>\n\
  <text x=\"48\" y=\"102\" fill=\"#f8fafc\" font-family=\"ui-sans-serif, system-ui, -apple-system, sans-serif\" font-size=\"52\" font-weight=\"700\" letter-spacing=\"-1\">{svg_title}</text>\n\
</svg>\n"
        );
        let target_count = targets.iter().filter(|t| t.as_str() != ARBITER).count();
        let readme = format!(
            "<p align=\"center\">
  <img src=\"{banner_path}\" alt=\"{display}\" width=\"780\">
</p>

<div align=\"center\">

[![Releases](https://img.shields.io/badge/release-view%20tags-111827?style=flat-square)](../../releases)
[![License](https://img.shields.io/badge/license-{badge}-2563eb?style=flat-square)](LICENSE)
[![Targets](https://img.shields.io/badge/targets-{target_count}-059669?style=flat-square)](#architecture)

</div>

# {display}

{display} (`{name}`) is a modular, contract-driven codebase organized across clean architectural boundaries.
Every target shares explicit contracts, strict layer separation, and reproducible local and CI verification.

## Why {display}

| Goal | How {display} handles it |
|:--|:--|
| Clean boundaries | Separates pure domain logic from application orchestration and infrastructure adapters. |
| Deterministic checks | Every target runs reproducible formatting, linting, and test gates locally and in CI. |
| Safe evolution | Cross-target contracts and Conventional Commits keep changes reviewable and traceable. |

## Quick Start

{local}
## Architecture

The `{name}` repository contains these targets and modules:

{architecture}
## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for commit guidelines and pull-request checks.

## Security

See [SECURITY.md](SECURITY.md) for private vulnerability reporting.

## License

{display} is available under the [{license} license](LICENSE).
"
        );
        let contributing = format!("# Contributing to {display}

Keep pull requests focused. Explain the change, add regression tests for fixes and update the documentation when behavior changes.

## Conventional Commits

Use `type(scope)!: subject`. The scope and breaking-change marker (`!`) are optional.
Choose `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore` or `revert`.
Start the subject with a lowercase imperative verb. Keep the whole header within 72 characters and omit the final period.
For example, `fix(api): reject empty requests`. Keep generation credits and round labels out of the message.

## Before opening a pull request

{local}");
        let security = format!("# Security policy

Report suspected vulnerabilities in {display} privately to <{email}>. Include the affected version, impact and steps to reproduce. Redact credentials and personal data. Please coordinate disclosure with the maintainer before opening a public issue.
");
        let mut files = vec![
            (banner_path, banner_svg),
            (
                "LICENSE".into(),
                template.replace("{copyright}", &copyright),
            ),
            ("README.md".into(), readme),
            ("CONTRIBUTING.md".into(), contributing),
            ("SECURITY.md".into(), security),
            (".github/workflows/ci.yml".into(), ci),
        ];
        if license == "Apache-2.0" {
            files.push((
                "NOTICE".into(),
                format!("{display}\nCopyright {copyright}\n"),
            ));
        }
        for (path, content) in files {
            let lower = content.to_ascii_lowercase();
            if lower.contains("hachi") || lower.contains(".code-generation-config") {
                return Err(invalid(
                    "release identity or module contains a tooling reference",
                ));
            }
            let old = self.existing(&path)?;
            self.propose(
                &path,
                ARBITER,
                old.as_deref(),
                content,
                [PROJECT.into(), DEVELOPER.into(), PRODUCT.into()],
            )?;
        }
        self.plan.finish()
    }
}
