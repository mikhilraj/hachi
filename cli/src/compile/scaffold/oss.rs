//! Release files share one list of local commands and CI steps. Workflow commands
//! accept only the validated project identifier, never free-form metadata.
use super::*;

const CARGO: &str =
    "cargo fmt --check\ncargo clippy --all-targets -- -D warnings\ncargo test --workspace";

fn checks(
    targets: &BTreeSet<String>,
    name: &str,
    has_local_contracts: bool,
    has_neutral_contracts_lock: bool,
) -> Result<(String, String)> {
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
    if has_local_contracts
        && targets.iter().any(|t| {
            matches!(
                t.as_str(),
                ARBITER | "rust-sdk" | "rust-backend" | "rust-runtime" | "wasm-runtime"
            )
        })
    {
        steps.push(("contracts", CARGO));
    }
    for target in targets {
        let step = match target.as_str() {
            ARBITER => continue,
            "rust-sdk" => ("sdk", CARGO),
            "rust-backend" => ("backend", CARGO),
            "rust-runtime" => ("runtime", CARGO),
            "wasm-runtime" => (
                "wasm",
                "cargo fmt --check\ncargo clippy --all-targets -- -D warnings\ncargo test --workspace\ncorepack enable\npnpm --dir worker install --frozen-lockfile\npnpm --dir worker run lint\npnpm --dir worker test",
            ),
            "typescript-sdk" => (
                "ts-sdk",
                "corepack enable\npnpm install --frozen-lockfile\npnpm run lint\npnpm run typecheck\npnpm test\npnpm run build\npnpm run api:check",
            ),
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
            "cpp-backend" => (
                "cpp-backend",
                "cmake --preset test\ncmake --build --preset test\nctest --preset test --output-on-failure",
            ),
            "cpp-sdk" => (
                "cpp-sdk",
                "cmake --preset test\ncmake --build --preset test\nctest --preset test --output-on-failure",
            ),
            "cpp-runtime" => (
                "cpp-runtime",
                "cmake --preset test\ncmake --build --preset test\nctest --preset test --output-on-failure",
            ),
            "c-backend" => (
                "c-backend",
                "cmake --preset test\ncmake --build --preset test\nctest --preset test --output-on-failure",
            ),
            "c-sdk" => (
                "c-sdk",
                "cmake --preset test\ncmake --build --preset test\nctest --preset test --output-on-failure",
            ),
            "c-runtime" => (
                "c-runtime",
                "cmake --preset test\ncmake --build --preset test\nctest --preset test --output-on-failure",
            ),
            "goose-backend" => (
                "goose-backend",
                "goose format --check .\ngoose check main.goose\ngoose build main.goose\ngoose run tests/all_tests.goose",
            ),
            "goose-sdk" => (
                "goose-sdk",
                "goose format --check .\ngoose check sdk.goose\ngoose build --shared --header api/generated_sdk.h sdk.goose\ngoose run tests/all_tests.goose",
            ),
            "goose-runtime" => (
                "goose-runtime",
                "goose format --check .\ngoose check main.goose\ngoose build main.goose\ngoose run tests/all_tests.goose",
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
    if has_neutral_contracts_lock {
        ci.push_str(
            "      - name: Fetch and verify pinned contract artifacts\n        run: |\n          python3 - <<'PY'\n          import hashlib, json, pathlib, subprocess, urllib.request\n          lock = json.loads(pathlib.Path(\"contracts.lock.json\").read_text())\n          cache = pathlib.Path(\".contracts-cache\")\n          cache.mkdir(exist_ok=True)\n          def fetch(entry, dest_name, manifest_name):\n              arc = cache / f\"{dest_name}.tar.gz\"\n              urllib.request.urlretrieve(entry[\"bundle_url\"], arc)\n              got = \"sha256:\" + hashlib.sha256(arc.read_bytes()).hexdigest()\n              assert got == entry[\"bundle_sha256\"], f\"bundle digest mismatch: {got}\"\n              out = cache / dest_name\n              out.mkdir(parents=True, exist_ok=True)\n              subprocess.run([\"tar\", \"-xzf\", str(arc), \"-C\", str(out)], check=True)\n              m_got = \"sha256:\" + hashlib.sha256((out / manifest_name).read_bytes()).hexdigest()\n              assert m_got == entry[\"manifest_sha256\"], f\"manifest digest mismatch: {m_got}\"\n              return json.loads((out / manifest_name).read_text())\n          c_manifest = fetch(lock[\"contract\"], \"contract\", \"contract-manifest.json\")\n          for local_rel, key in lock.get(\"generated_files\", {}).items():\n              got = \"sha256:\" + hashlib.sha256(pathlib.Path(local_rel).read_bytes()).hexdigest()\n              assert got == c_manifest[\"files\"][key], f\"stale generated file: {local_rel}\"\n          for idx, u in enumerate(lock.get(\"upstream_artifacts\", [])):\n              assert u[\"contract_bundle_sha256\"] == lock[\"contract\"][\"bundle_sha256\"], \"diamond digest skew\"\n              u_manifest = fetch(u, f\"upstream-{idx}\", \"upstream-artifact-manifest.json\")\n              for local_rel, key in u.get(\"generated_files\", {}).items():\n                  got = \"sha256:\" + hashlib.sha256(pathlib.Path(local_rel).read_bytes()).hexdigest()\n                  assert got == u_manifest[\"bindings\"][key], f\"stale binding: {local_rel}\"\n          PY\n",
        );
    }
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
        let product = self.metadata(PRODUCT).ok();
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
        let summary_raw = project
            .get("summary")
            .or_else(|| project.get("description"))
            .or_else(|| {
                product
                    .as_ref()
                    .and_then(|doc| doc.get("product").unwrap_or(doc).get("summary"))
            })
            .or_else(|| {
                product
                    .as_ref()
                    .and_then(|doc| doc.get("product").unwrap_or(doc).get("description"))
            })
            .and_then(Toml::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with("[fill]") && !s.contains(char::is_control));
        let tagline = summary_raw.map(str::to_owned).unwrap_or_else(|| {
            format!("Modular `{name}` platform with strict architectural boundaries and verified builds.")
        });
        let mut architecture_rows = String::new();
        let mut mermaid_nodes = String::new();
        let mut mermaid_edges = String::new();
        let mut has_contracts = false;
        for (idx, target) in targets.iter().enumerate() {
            let modules = scope
                .modules
                .iter()
                .filter(|m| m.target == *target)
                .map(|m| format!("`{}`", m.name))
                .collect::<Vec<_>>();
            let module_cell = if modules.is_empty() {
                "—".to_owned()
            } else {
                modules.join(", ")
            };
            architecture_rows.push_str(&format!("| `{target}` | {module_cell} |\n"));
            let node_id = format!("T{idx}");
            mermaid_nodes.push_str(&format!("    {node_id}[\"{target}\"]\n"));
            if target == ARBITER {
                has_contracts = true;
            } else if has_contracts {
                mermaid_edges.push_str(&format!("    T0 --> {node_id}\n"));
            }
        }
        for module in scope.modules.iter().filter(|m| m.target.is_empty()) {
            architecture_rows.push_str(&format!("| `shared` | `{}` |\n", module.name));
        }
        let mermaid_block = if mermaid_edges.is_empty() {
            format!("```mermaid\nflowchart LR\n{mermaid_nodes}```")
        } else {
            format!("```mermaid\nflowchart LR\n{mermaid_nodes}{mermaid_edges}```")
        };
        let has_neutral_contracts_lock = self.repo.dir.is_file("contracts.lock.json")?;
        let has_local_contracts = match self.repo.dir.walk(&["contracts"])? {
            Some(dir) => dir.is_file("Cargo.toml")?,
            None => !has_neutral_contracts_lock,
        };
        let (local, ci) = checks(targets, name, has_local_contracts, has_neutral_contracts_lock)?;
        let badge = license.replace('-', "--");
        let banner_path = format!("docs/assets/{name}-banner.svg");
        let escape_svg = |text: &str| {
            text.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        };
        let svg_title = escape_svg(display);
        let svg_subtitle = escape_svg(&tagline.replace('`', ""));
        let svg_subtitle_trimmed: String = if svg_subtitle.chars().count() > 68 {
            let mut s: String = svg_subtitle.chars().take(65).collect();
            s.push_str("...");
            s
        } else {
            svg_subtitle
        };
        let banner_svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 840 200\" width=\"840\" height=\"200\" role=\"img\" aria-label=\"{svg_title}\">\n\
  <defs>\n\
    <linearGradient id=\"bg\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\">\n\
      <stop offset=\"0%\" stop-color=\"#0b1120\"/>\n\
      <stop offset=\"55%\" stop-color=\"#111c36\"/>\n\
      <stop offset=\"100%\" stop-color=\"#1e1b4b\"/>\n\
    </linearGradient>\n\
    <linearGradient id=\"accent\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"0\">\n\
      <stop offset=\"0%\" stop-color=\"#38bdf8\"/>\n\
      <stop offset=\"50%\" stop-color=\"#818cf8\"/>\n\
      <stop offset=\"100%\" stop-color=\"#c084fc\"/>\n\
    </linearGradient>\n\
    <radialGradient id=\"glow\" cx=\"82%\" cy=\"45%\" r=\"42%\">\n\
      <stop offset=\"0%\" stop-color=\"#38bdf8\" stop-opacity=\"0.28\"/>\n\
      <stop offset=\"100%\" stop-color=\"#38bdf8\" stop-opacity=\"0\"/>\n\
    </radialGradient>\n\
    <pattern id=\"dots\" width=\"24\" height=\"24\" patternUnits=\"userSpaceOnUse\">\n\
      <circle cx=\"2\" cy=\"2\" r=\"1\" fill=\"#94a3b8\" fill-opacity=\"0.14\"/>\n\
    </pattern>\n\
  </defs>\n\
  <rect width=\"840\" height=\"200\" rx=\"18\" fill=\"url(#bg)\"/>\n\
  <rect width=\"840\" height=\"200\" rx=\"18\" fill=\"url(#dots)\"/>\n\
  <rect width=\"840\" height=\"200\" rx=\"18\" fill=\"url(#glow)\"/>\n\
  <g fill=\"none\" stroke=\"url(#accent)\" stroke-opacity=\"0.55\" stroke-width=\"2\">\n\
    <circle cx=\"700\" cy=\"100\" r=\"26\"/>\n\
    <circle cx=\"700\" cy=\"100\" r=\"50\" stroke-opacity=\"0.35\" stroke-dasharray=\"6 6\"/>\n\
    <circle cx=\"700\" cy=\"100\" r=\"74\" stroke-opacity=\"0.18\"/>\n\
    <line x1=\"626\" y1=\"100\" x2=\"674\" y2=\"100\" stroke-opacity=\"0.4\"/>\n\
    <line x1=\"726\" y1=\"100\" x2=\"774\" y2=\"100\" stroke-opacity=\"0.4\"/>\n\
  </g>\n\
  <circle cx=\"700\" cy=\"100\" r=\"6\" fill=\"#38bdf8\"/>\n\
  <circle cx=\"650\" cy=\"64\" r=\"4\" fill=\"#818cf8\"/>\n\
  <circle cx=\"752\" cy=\"134\" r=\"4\" fill=\"#c084fc\"/>\n\
  <rect x=\"52\" y=\"152\" width=\"112\" height=\"4\" rx=\"2\" fill=\"url(#accent)\"/>\n\
  <text x=\"52\" y=\"96\" fill=\"#f8fafc\" font-family=\"ui-sans-serif, system-ui, -apple-system, sans-serif\" font-size=\"50\" font-weight=\"700\" letter-spacing=\"-1.2\">{svg_title}</text>\n\
  <text x=\"52\" y=\"130\" fill=\"#cbd5e1\" font-family=\"ui-sans-serif, system-ui, -apple-system, sans-serif\" font-size=\"16\" font-weight=\"400\">{svg_subtitle_trimmed}</text>\n\
</svg>\n"
        );
        let target_count = targets.iter().filter(|t| t.as_str() != ARBITER).count();
        let notice_badge = if license == "Apache-2.0" {
            "\n[![Notice](https://img.shields.io/badge/NOTICE-Apache%202.0%20%C2%A74-4f46e5?style=flat-square)](NOTICE)"
        } else {
            ""
        };
        let readme_style = project
            .get("readme")
            .and_then(|r| r.get("style"))
            .and_then(Toml::as_str)
            .unwrap_or("craft");
        let h2_prefix = if readme_style == "minimal" {
            ""
        } else {
            "◆ "
        };
        let why_anchor = format!(
            "{}why-{}",
            if h2_prefix.is_empty() { "" } else { "-" },
            display
                .to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect::<String>()
                .trim_matches('-')
        );
        let how_anchor = if h2_prefix.is_empty() {
            "#how-it-works"
        } else {
            "#-how-it-works"
        };
        let quick_anchor = if h2_prefix.is_empty() {
            "#quick-start"
        } else {
            "#-quick-start"
        };
        let arch_anchor = if h2_prefix.is_empty() {
            "#architecture"
        } else {
            "#-architecture"
        };
        let contrib_anchor = if h2_prefix.is_empty() {
            "#contributing--security"
        } else {
            "#-contributing--security"
        };
        let license_section = if license == "Apache-2.0" {
            format!(
                "## {h2_prefix}License & Attribution\n\n\
> [!NOTE]\n\
> **Apache License 2.0 + NOTICE** — Forks and derivative works must preserve the copyright, license, and attribution notices in **[NOTICE](NOTICE)** per Apache License 2.0 §4(b), §4(c), and §4(d).\n\n\
{display} is licensed under the **[Apache License, Version 2.0](LICENSE)**. See **[NOTICE](NOTICE)** for full attribution terms.\n\n\
---\n\n\
<p align=\"center\"><sub>{display} · Crafted by {author} · Apache-2.0</sub></p>\n"
            )
        } else {
            format!(
                "## {h2_prefix}License\n\n\
{display} is available under the **[{license} License](LICENSE)**.\n\n\
---\n\n\
<p align=\"center\"><sub>{display} · Crafted by {author} · {license}</sub></p>\n"
            )
        };
        let license_anchor = if license == "Apache-2.0" {
            if h2_prefix.is_empty() {
                "#license--attribution"
            } else {
                "#-license--attribution"
            }
        } else if h2_prefix.is_empty() {
            "#license"
        } else {
            "#-license"
        };
        let readme = format!(
            "<p align=\"center\">
  <img src=\"{banner_path}\" alt=\"{display}\" width=\"840\">
</p>

<div align=\"center\">

# {display}

**{tagline}**

[![Releases](https://img.shields.io/badge/release-view%20tags-111827?style=flat-square)](../../releases)
[![License {license}](https://img.shields.io/badge/license-{badge}-2563eb?style=flat-square)](LICENSE){notice_badge}
[![Targets](https://img.shields.io/badge/targets-{target_count}-059669?style=flat-square)]({arch_anchor})

[Why {display}](#{why_anchor}) · [How It Works]({how_anchor}) · [Quick Start]({quick_anchor}) · [Architecture]({arch_anchor}) · [Contributing]({contrib_anchor}) · [License]({license_anchor})

</div>

---

## {h2_prefix}Why {display}

> [!IMPORTANT]
> Every target in `{name}` shares explicit contracts, strict layer isolation, and deterministic local and CI verification.

- **Focused domain boundaries** — Core logic stays isolated from transport, storage, and presentation adapters.
- **Explicit shared contracts** — Cross-target schemas and error codes keep every component in sync.
- **Reproducible verification** — Local and CI commands validate formatting, linting, and tests identically.

---

## {h2_prefix}How It Works

{mermaid_block}

---

## {h2_prefix}Quick Start

### ▸ Verify the Workspace

<details open>
<summary><strong>Build, lint, and test every target</strong></summary>

{local}
</details>

---

## {h2_prefix}Architecture

| Target | Modules |
|:--|:--|
{architecture_rows}
---

## {h2_prefix}Contributing & Security

- **Contributing** — See [CONTRIBUTING.md](CONTRIBUTING.md) for Conventional Commits guidelines and pull-request checks.
- **Security** — See [SECURITY.md](SECURITY.md) for private vulnerability reporting.

---

{license_section}"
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
            let notice = format!(
                "{display}\n\
Copyright {copyright}\n\n\
This product includes software developed as part of {display} by {author},\n\
licensed under the Apache License, Version 2.0 (the \"License\").\n\n\
Multi-level Fork and Derivative Attribution (Apache License 2.0 §4(b), §4(c) & §4(d)):\n\
  1. Any Derivative Work you distribute — a direct fork or any further\n\
     downstream derivative — must include a readable copy of the attribution\n\
     notices in this NOTICE file that pertain to it, in at least one of the\n\
     places §4(d) allows: a NOTICE text file distributed as part of the\n\
     Derivative Work, its Source form or documentation, or a display generated\n\
     by it if and wherever such third-party notices normally appear. Notices\n\
     that do not pertain to any part of the Derivative Work may be omitted.\n\
  2. Any modified file must carry prominent notices stating that you changed\n\
     the file (Apache License 2.0 §4(b)). In the Source form of any Derivative\n\
     Work that you distribute, you must retain all copyright, patent,\n\
     trademark, and attribution notices from the Source form of the Work,\n\
     excluding those notices that do not pertain to any part of the Derivative\n\
     Work (§4(c), which applies to the Source form of distributed Derivative\n\
     Works).\n\
  3. This NOTICE file is for informational purposes only and does not modify\n\
     the License; the authoritative terms are the Apache License, Version 2.0\n\
     (see LICENSE).\n"
            );
            files.push(("NOTICE".into(), notice));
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
