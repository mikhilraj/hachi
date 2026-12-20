use super::*;

const TS: &str = "web/apps/portal/src/a.ts";
const JS: &str = "web/apps/portal/src/a.js";
const VITE: &str = "web/apps/portal/vite.config.ts";

#[test]
fn web_lexer_corpus() {
    let mut group = "";
    let mut failed = Vec::new();
    let mut count = 0;
    let import = "import specifier '../../../../backend/src'";
    let alias = "Vite alias '../../../backend/src'";
    for (index, line) in include_str!("../../../../../../scripts/tests/boundary_lexer.cases")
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
        if line.is_empty() || line.starts_with("# ") || line == "#" {
            continue;
        }
        let mut verify = |path: &str, text: &str, expected: &str| {
            count += 1;
            let results = check([(path, text)]);
            let valid = match expected {
                "" => results.is_empty(),
                "type import" => {
                    results.len() == 1 && results[0].1.message.contains("import specifier")
                }
                _ => results.iter().any(|(_, f)| f.message.contains(expected)),
            };
            if !valid {
                failed.push(format!(
                    "{} {group} {path}: {line} => {results:?}",
                    index + 1
                ));
            }
        };
        let src = line.replace("\\n", "\n");
        match group {
            "import-prefix" | "js-import-prefix" => {
                let gap = if src.ends_with(';') { " " } else { "\n" };
                let text =
                    format!(r#"{src}{gap}import {{ Secret }} from "../../../../backend/src""#);
                verify(TS, &text, import);
                if group == "js-import-prefix" {
                    verify(JS, &text, import);
                }
                verify(
                    VITE,
                    &format!(
                        r#"{src}{gap}export default {{ resolve: {{ alias: {{ "@evil": "../../../backend/src" }} }} }}"#
                    ),
                    alias,
                );
            }
            "vite" | "vite-local" | "vite-type-import" => {
                let text = format!(
                    r#"export default {{ resolve: {{ alias: {src}, customRoot: "../../../outside" }} }};"#
                );
                verify(
                    VITE,
                    &text,
                    match group {
                        "vite-local" => "",
                        "vite-type-import" => "type import",
                        _ => alias,
                    },
                );
            }
            "vite-source" => verify(VITE, &src, alias),
            "ts-source" => verify(TS, &src, import),
            "js-local" => verify(JS, &src, ""),
            "ts-local" => verify(TS, &src, ""),
            "js-ts-local" => {
                verify(TS, &src, "");
                verify(JS, &src, "");
            }
            _ => {}
        }
    }
    assert!(count >= 2200, "only {count} checks");
    assert!(
        failed.is_empty(),
        "{} of {count} checks failed\n{}",
        failed.len(),
        failed.join("\n")
    );
}

fn pair(path: &str, allowed: &str, forbidden: &str, message: &str) {
    let source = format!("import '{allowed}';\nimport '{forbidden}';");
    let results = check([(path, source.as_str())]);
    assert_eq!(results.len(), 1, "{path}: {results:?}");
    let (actual, finding) = &results[0];
    assert_eq!(*actual, path);
    assert_eq!(finding.line, 2, "{results:?}");
    assert!(finding.message.contains(message), "{results:?}");
}

#[test]
fn react_slices_and_auth_routes() {
    pair(
        "web/apps/web/src/features/books/index.ts",
        "../../entities/item/index",
        "../loans/index",
        "features -> features",
    );
    pair(
        "web/apps/web/src/routes/library.tsx",
        "../features/books",
        "../features/books/editor",
        "routes -> features",
    );
    pair(
        "web/apps/web/src/routes/_authenticated.tsx",
        "../app/session/SessionGate",
        "../app/providers/SessionProvider",
        "routes -> app",
    );
    pair(
        "web/apps/web/src/routes/library.tsx",
        "../shared/routes",
        "../app/providers/useSession",
        "routes -> app",
    );
    pair(
        "web/apps/web/src/entities/book/index.ts",
        "./hooks/fetch",
        "../loan/index",
        "entities -> entities",
    );
    pair(
        "web/apps/web/src/app/router/routeTree.gen.ts",
        "../../routes/list",
        "../../features/books",
        "app -> features",
    );
}

#[test]
fn extension_protocol_and_mount_exception() {
    pair(
        "web/extensions/browser-extension/src/popup/ui.ts",
        "../shared/protocol",
        "../background/router",
        "popup -> background",
    );
    pair(
        "web/extensions/browser-extension/src/content/page.ts",
        "../injected/root/mountInjectedRoot.tsx",
        "../injected/ui",
        "content -> injected",
    );
    pair(
        "web/extensions/browser-extension/src/shared/protocol/index.ts",
        "../constants",
        "../../popup/view",
        "shared -> popup",
    );
    pair(
        "web/extensions/browser-extension/src/options/options.ts",
        "../shared/browser",
        "../shared/storage",
        "options -> shared",
    );
}

#[test]
fn sdk_layers_and_worker_isolation() {
    pair(
        "ts-sdk/src/modules/books/application/index.ts",
        "../domain/index.js",
        "../../loans/domain/index.js",
        "cross-module",
    );
    pair(
        "ts-sdk/src/modules/books/api/index.ts",
        "../../../kernel/ids.js",
        "../domain/index.js",
        "api -> domain",
    );
    pair(
        "ts-sdk/src/modules/books/application/index.ts",
        "../../../shared/core/application/index.js",
        "../domain/secret.js",
        "bypasses index.ts",
    );
    pair(
        "ts-sdk/src/shared/core/application/index.ts",
        "../domain/index.js",
        "../../../modules/books/domain/index.js",
        "cross-module",
    );
    pair(
        "wasm/worker/src/domain/types.ts",
        "./index.js",
        "../composition/main.js",
        "domain -> composition",
    );
    pair(
        "wasm/worker/src/presentation/index.ts",
        "../application/index.js",
        "../domain/index.js",
        "presentation -> domain",
    );
    pair(
        "ts-sdk/src/modules/books/infrastructure/index.ts",
        "../application/index.js",
        "../api/index.js",
        "infrastructure -> api",
    );
    pair(
        "wasm/worker/src/infrastructure/index.ts",
        "../application/index.js",
        "../presentation/index.js",
        "infrastructure -> presentation",
    );
    let results = check([
        ("ts-sdk/package.json", r#"{"name":"@company/mobile"}"#),
        (
            "wasm/worker/src/application/run.ts",
            r#"obj.window; const str = "document"; /* cookieStore */
        import type {T} from "@company/mobile/api";
        const x = `value ${window.location}`;"#,
        ),
        (
            "wasm/worker/package.json",
            r#"{"dependencies":{"aliased":"npm:@company/mobile@2"}}"#,
        ),
        (
            "wasm/worker/tsconfig.worker.json",
            r#"{"compilerOptions":{"lib":["DOM.Iterable"]}}"#,
        ),
    ]);
    assert_eq!(results.len(), 4, "{results:?}");
    assert_eq!(
        results
            .iter()
            .filter(|(_, f)| f.message.contains("acyclic"))
            .count(),
        2
    );
    assert!(
        results
            .iter()
            .any(|(_, f)| f.line == 3 && f.message.contains("DOM global"))
    );
}

#[test]
fn custom_edges_aliases_and_links() {
    let files = [
        ("web/packages/ui/package.json", r#"{"name":"@demo/ui"}"#),
        (
            "web/extensions/browser-extension/src/popup/ui.ts",
            r#"import "@demo/ui";"#,
        ),
    ];
    assert!(check(files).is_empty());
    let errors = check_with_edges(files, |_, _| false);
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0]
            .1
            .message
            .contains("browser-extension -> react-web")
    );
    let errors = check([
        (
            "web/apps/web/tsconfig.json",
            r#"{"compilerOptions":{
            "paths":{"@feature/*":["features/*"]}, "baseUrl":"src"
        }}"#,
        ),
        (
            "web/apps/web/src/features/books/index.ts",
            "import '@feature/loans/index';",
        ),
    ]);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].1.message.contains("features -> features"));
    let links = BTreeMap::from([
        ("ts-sdk/work".into(), "../wasm/worker".into()),
        ("ts-sdk/loop".into(), "loop".into()),
    ]);
    let results = check_with_links(
        [
            (
                "ts-sdk/package.json",
                r#"{"dependencies":{"bad":"file:loop/pkg"}}"#,
            ),
            ("ts-sdk/src/index.ts", "import '../work/../src/index.js';"),
        ],
        web::default_edge,
        &links,
    );
    assert_eq!(results.len(), 2, "{results:?}");
}

#[test]
fn package_graph_and_duplicate_fields() {
    let results = check([
        (
            "web/packages/generated-types/package.json",
            r#"{"name":"types",
            "devDependencies":{"lint":"workspace:*"}}"#,
        ),
        (
            "web/tooling/lint/package.json",
            r#"{"name":"lint",
            "dependencies":{"types":"workspace:*"}}"#,
        ),
    ]);
    assert!(
        results
            .iter()
            .any(|(_, f)| f.message.contains("package cycle"))
    );
    let errors = check([
        (
            "web/apps/a/package.json",
            r#"{"name":null,"n\u0061me":"a","dependencies":{"x":"1.0.0-01"}}"#,
        ),
        (
            "web/apps/a/tsconfig.json",
            r#"{"compilerOptions":{
            "paths":{"@local":["./src"]},
            "paths":{"@bad":["../../../backend"]}}}"#,
        ),
    ]);
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert!(errors[0].1.message.contains("duplicate"));
    assert!(errors[1].1.message.contains("exact version pin"));
    assert_eq!(errors[2].1.line, 3);
}

#[test]
fn jsx_and_vite_keep_runtime_operands() {
    let results = check([
        (
            "web/apps/web/src/View.tsx",
            r#"const page = <div>{ok ? <span/> : null}</div>; import "../../../../backend/src";"#,
        ),
        (
            VITE,
            r#"export default {resolve:{alias:a<fn({k:"../../../backend/src"})>(0)}}"#,
        ),
    ]);
    assert_eq!(results.len(), 2, "{results:?}");
    assert!(
        check([(
            VITE,
            r#"export default {resolve:{alias:factory <"../../../backend/src", string>({})}}"#
        )])
        .is_empty()
    );
}

#[test]
fn literal_vite_aliases_resolve_slice_edges() {
    for source in [
        r#"export default {resolve: {alias: {"@features": "./src/features"}}}"#,
        r#"export default {resolve: {alias: [{find: "@features", replacement: "./src/features"}]}}"#,
        r#"export default {resolve: {alias: [{replacement: "./src/features", find: "@features"}]}}"#,
    ] {
        let violations = check([
            ("web/apps/web/vite.config.ts", source),
            (
                "web/apps/web/src/features/books/index.ts",
                "import '@features/loans';",
            ),
        ]);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].1.message.contains("features -> features"));
    }
}
