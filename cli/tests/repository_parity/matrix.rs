//! Exercise the shared lexer matrix through the complete repository reader,
//! including file selection, graph ownership and violation counts.
use super::fixture::Files;

pub fn lexer(check: impl Fn(&Files) -> Vec<String>) {
    let mut group = "";
    let mut cases = 0;
    const TS: &str = "web/apps/portal/src/a.ts";
    const JS: &str = "web/apps/portal/src/a.js";
    const VITE: &str = "web/apps/portal/vite.config.ts";
    const IMPORT: &str = "import specifier '../../../../backend/src'";
    const ALIAS: &str = "Vite alias '../../../backend/src'";
    for (i, line) in include_str!("../../../scripts/tests/boundary_lexer.cases")
        .lines()
        .enumerate()
    {
        if let Some(label) = line
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .filter(|s| s.bytes().all(|c| c.is_ascii_lowercase() || c == b'-'))
        {
            group = label;
            continue;
        }
        if line.is_empty() || line == "#" || line.starts_with("# ") {
            continue;
        }
        let mut verify = |path: &str, text: &str, marker: &str| {
            cases += 1;
            let findings = check(&Files::from([(path.into(), format!("{text}\n"))]));
            let ok = match findings.as_slice() {
                [] => marker.is_empty(),
                [one] => !marker.is_empty() && one.contains(marker),
                _ => false,
            };
            assert!(
                ok,
                "lexer line {} ({group}) {path}: expected {marker:?}, got {findings:?}",
                i + 1
            );
        };
        let src = line.replace("\\n", "\n");
        match group {
            "import-prefix" | "js-import-prefix" => {
                let gap = if src.ends_with(';') { " " } else { "\n" };
                let statement =
                    format!(r#"{src}{gap}import {{ Secret }} from "../../../../backend/src""#);
                verify(TS, &statement, IMPORT);
                if group == "js-import-prefix" {
                    verify(JS, &statement, IMPORT)
                }
                verify(
                    VITE,
                    &format!(
                        r#"{src}{gap}export default {{ resolve: {{ alias: {{ "@evil": "../../../backend/src" }} }} }}"#
                    ),
                    ALIAS,
                );
            }
            "vite" | "vite-local" | "vite-type-import" => {
                let marker = match group {
                    "vite-local" => "",
                    "vite-type-import" => "import specifier '../../../backend/src'",
                    _ => ALIAS,
                };
                verify(
                    VITE,
                    &format!(
                        r#"export default {{ resolve: {{ alias: {src}, customRoot: "../../../outside" }} }};"#
                    ),
                    marker,
                );
            }
            "vite-source" => verify(VITE, &src, ALIAS),
            "ts-source" => verify(TS, &src, IMPORT),
            "js-local" => verify(JS, &src, ""),
            "ts-local" => verify(TS, &src, ""),
            "js-ts-local" => {
                verify(JS, &src, "");
                verify(TS, &src, "");
            }
            "gradle" | "gradle-local" => verify(
                "android/sdk/agent/domain/build.gradle.kts",
                &format!("dependencies {{ testImplementation({src}) }}"),
                if group == "gradle" {
                    ":sdk:testing is a test-only sdk project"
                } else {
                    ""
                },
            ),
            "vk-debug-local" | "vk-debug-reject" => verify(
                "graphics/crates/vulkan/infrastructure/src/vk/debug.rs",
                &src,
                if group == "vk-debug-local" {
                    ""
                } else {
                    "graphics_exports"
                },
            ),
            "graphics-extern-reject" => verify(
                "graphics/crates/vulkan/infrastructure/src/debug.rs",
                &src,
                "graphics_exports",
            ),
            _ => panic!("unknown lexer section {group}"),
        }
    }
    assert_eq!(cases, 2706, "lexer matrix coverage changed");
}

// The former nine-workspace matrix treats `orders` as a generic feature.
// Keep every dependency direction test independent of owner diagnostics.
// Current policies also reject the generic desktop and graphics manifests.
pub fn layers(check: impl Fn(&Files) -> Vec<String>, current: bool) {
    let layers = ["domain", "application", "infrastructure", "presentation"];
    for from in layers {
        for to in layers.into_iter().filter(|&l| l != from) {
            let allowed = matches!(
                (from, to),
                ("application", "domain")
                    | ("infrastructure", "domain" | "application")
                    | ("presentation", "application")
            );
            let mut files = Files::new();
            let mut expected = Vec::new();
            for workspace in [
                "backend",
                "sdk",
                "contracts",
                "desktop",
                "graphics",
                "runtime",
                "wasm",
            ] {
                for layer in layers {
                    let path = format!("{workspace}/crates/orders/{layer}/Cargo.toml");
                    let mut body =
                        format!("[package]\nname = \"orders-{layer}\"\nversion = \"1.0.0\"\n");
                    if workspace == "contracts" {
                        expected.push(format!("{path}: unregistered contract crate contracts/crates/orders/{layer} (S-65)"));
                    }
                    if current && matches!(workspace, "graphics" | "desktop") {
                        expected.push(format!(
                            "{path}: unregistered {workspace} crate owner orders/{layer}"
                        ));
                    }
                    if layer == from {
                        if !allowed {
                            expected.push(format!("{path}:5: forbidden S-65/S-66 layer edge ({from} -> {to} via 'orders-{to}')"));
                        } else if matches!(workspace, "contracts" | "graphics") {
                            let owner = if workspace == "contracts" {
                                "contract"
                            } else {
                                "graphics"
                            };
                            expected.push(format!("{path}:5: forbidden {owner} crate edge orders-{from} -> orders-{to} (S-65)"));
                        }
                        body +=
                            &format!("[dependencies]\norders-{to} = {{ path = \"../{to}\" }}\n");
                    }
                    files.insert(path, body);
                }
            }
            for (root, facade) in [
                ("ts-sdk/src/modules/orders", "api"),
                ("wasm/worker/src", "presentation"),
            ] {
                let slot = |layer| {
                    if layer == "presentation" {
                        facade
                    } else {
                        layer
                    }
                };
                for layer in layers {
                    let dir = format!("{root}/{}", slot(layer));
                    let path = format!("{dir}/sample.ts");
                    files.insert(
                        format!("{dir}/index.ts"),
                        "export * from \"./sample.js\";\n".into(),
                    );
                    let value = if layer == from {
                        if !allowed {
                            let (src, dst) = (slot(from), slot(to));
                            expected.push(format!("{path}:2: forbidden S-68/S-71/S-72 layer edge {src} -> {dst} via '../{dst}/index.js'"));
                        }
                        format!("export {{ value }} from\n  \"../{}/index.js\";\n", slot(to))
                    } else {
                        "export const value = 1;\n".into()
                    };
                    files.insert(path, value);
                }
            }
            let mut actual = check(&files);
            expected.sort();
            actual.sort();
            assert_eq!(actual, expected, "{from} -> {to}");
        }
    }
}
