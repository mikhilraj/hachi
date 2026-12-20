use hachi::query::{TaskPackFilter, expand_sections, task_pack};
use serde_json::Value;
use shared_serialization_infrastructure::serde_json;
use std::path::PathBuf;
use std::time::Instant;

struct BenchCase<'a> {
    name: &'a str,
    example: &'a str,
    target: Option<&'a str>,
    file: &'a str,
    task: &'a str,
    max_bytes: usize,
    gold_substrings: &'a [&'a str],
}

fn stack_example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("stack root")
        .join("examples")
        .join(name)
}

fn eval_case(c: &BenchCase<'_>) -> (f64, f64, f64, Option<usize>, usize, usize, u128, Value) {
    let repo = stack_example(c.example);
    let filter = TaskPackFilter {
        task: c.task,
        target: c.target,
        files: &[c.file],
        category: None,
        max_bytes: Some(c.max_bytes),
    };
    let t0 = Instant::now();
    let raw = task_pack(&repo, &filter, true).expect("task_pack should succeed");
    let elapsed_ms = t0.elapsed().as_millis();
    let bytes = raw.len();
    let est_tokens = bytes.div_ceil(4);
    let v: Value = serde_json::from_str(&raw).expect("valid JSON");
    assert_eq!(v["budget"]["used_bytes"].as_u64(), Some(bytes as u64));
    assert_eq!(
        v["budget"]["estimated_tokens"].as_u64(),
        Some(est_tokens as u64)
    );
    assert!(bytes <= c.max_bytes, "case {} exceeded budget", c.name);

    let rules = v["rules"].as_array().expect("rules array");
    let paths: Vec<&str> = rules.iter().filter_map(|r| r["path"].as_str()).collect();

    let mut hits5 = 0usize;
    let mut hits10 = 0usize;
    let mut first_gold_rank: Option<usize> = None;

    for gold in c.gold_substrings {
        if let Some(pos) = paths.iter().position(|p| p.contains(gold)) {
            let rank = pos + 1;
            if rank <= 5 {
                hits5 += 1;
            }
            if rank <= 10 {
                hits10 += 1;
            }
            first_gold_rank = Some(match first_gold_rank {
                Some(best) => best.min(rank),
                None => rank,
            });
        }
    }
    let denom = c.gold_substrings.len().max(1) as f64;
    let r5 = hits5 as f64 / denom;
    let r10 = hits10 as f64 / denom;
    let mrr = first_gold_rank.map_or(0.0, |r| 1.0 / r as f64);
    let layer_dep_rank = paths
        .iter()
        .position(|p| p.contains("layer-dependencies.toml"))
        .map(|i| i + 1);

    eprintln!(
        "[bench] {:32} budget={:5} used={:5} (~{:4} tok) rules={:2} secs={:2} R@5={:.2} R@10={:.2} MRR={:.2} layer_dep={:?} ms={}",
        c.name,
        c.max_bytes,
        bytes,
        est_tokens,
        rules.len(),
        v["sections"].as_array().map_or(0, Vec::len),
        r5,
        r10,
        mrr,
        layer_dep_rank,
        elapsed_ms
    );
    (
        r5,
        r10,
        mrr,
        layer_dep_rank,
        bytes,
        est_tokens,
        elapsed_ms,
        v,
    )
}

#[test]
fn retrieval_benchmark_suite_and_phase3_guarantees() {
    let cases = [
        BenchCase {
            name: "rust-sdk-echo-pres-4k",
            example: "library",
            target: Some("rust-sdk"),
            file: "sdk/crates/holdings/presentation/src/exports/mcp_api.rs",
            task: "Add a presentation export function and check layer dependencies",
            max_bytes: 4096,
            gold_substrings: &[
                "rust-sdk/design-rules/_cross_cutting/layer-dependencies.toml",
                "rust-sdk/design-rules/presentation/_presentation_layer_rules.toml",
                "rust-sdk/design-rules/presentation/exports.toml",
            ],
        },
        BenchCase {
            name: "rust-sdk-echo-pres-16k",
            example: "library",
            target: Some("rust-sdk"),
            file: "sdk/crates/holdings/presentation/src/exports/mcp_api.rs",
            task: "Add a presentation export function and check layer dependencies",
            max_bytes: 16384,
            gold_substrings: &[
                "rust-sdk/design-rules/_cross_cutting/layer-dependencies.toml",
                "rust-sdk/design-rules/presentation/_presentation_layer_rules.toml",
                "rust-sdk/design-rules/presentation/exports.toml",
            ],
        },
        BenchCase {
            name: "rust-backend-infra-4k",
            example: "library",
            target: Some("rust-backend"),
            file: "backend/crates/holdings/infrastructure/src/adapters/store.rs",
            task: "Implement repository adapter and check layer dependencies",
            max_bytes: 4096,
            gold_substrings: &[
                "rust-backend/design-rules/_cross_cutting/layer-dependencies.toml",
                "rust-backend/design-rules/infrastructure/_infrastructure_layer_rules.toml",
            ],
        },
        BenchCase {
            name: "kotlin-sdk-api-4k",
            example: "library",
            target: Some("kotlin-sdk"),
            file: "android/sdk/colophon/api/src/main/kotlin/Surface.kt",
            task: "Add public API surface method and check layer dependencies",
            max_bytes: 4096,
            gold_substrings: &[
                "kotlin-sdk/design-rules/_cross_cutting/layer-dependencies.toml",
                "kotlin-sdk/design-rules/api/_api_layer_rules.toml",
            ],
        },
        BenchCase {
            name: "rust-runtime-domain-4k",
            example: "library-runtime",
            target: Some("rust-runtime"),
            file: "runtime/crates/holdings/domain/src/models/loan.rs",
            task: "Keep domain transition portable for wasm32 and check layer dependencies",
            max_bytes: 4096,
            gold_substrings: &[
                "rust-runtime/design-rules/_cross_cutting/layer-dependencies.toml",
                "rust-runtime/design-rules/_cross_cutting/portability.toml",
                "rust-runtime/design-rules/domain/_domain_layer_rules.toml",
            ],
        },
        BenchCase {
            name: "typescript-sdk-api-4k",
            example: "library-runtime",
            target: Some("typescript-sdk"),
            file: "ts-sdk/src/modules/holdings/api/surfaces/surface.ts",
            task: "Export public SDK surface and check ambient globals and public api baseline",
            max_bytes: 4096,
            gold_substrings: &[
                "typescript-sdk/design-rules/_cross_cutting/layer-dependencies.toml",
                "typescript-sdk/design-rules/_cross_cutting/public-api-baseline.toml",
                "typescript-sdk/design-rules/api/_api_layer_rules.toml",
            ],
        },
        BenchCase {
            name: "wasm-runtime-worker-4k",
            example: "library-runtime",
            target: Some("wasm-runtime"),
            file: "wasm/worker/src/presentation/worker/handler.ts",
            task: "Handle worker RPC message without DOM globals and check host bridge error codes",
            max_bytes: 4096,
            gold_substrings: &[
                "wasm-runtime/design-rules/_cross_cutting/worker-isolation.toml",
                "wasm-runtime/design-rules/_cross_cutting/host-bridge.toml",
                "wasm-runtime/design-rules/_cross_cutting/error-handling.toml",
            ],
        },
    ];

    let mut sum_r5 = 0.0;
    let mut sum_r10 = 0.0;
    let mut sum_mrr = 0.0;
    for (idx, c) in cases.iter().enumerate() {
        let (r5, r10, mrr, ld, _bytes, _tok, _ms, v) = eval_case(c);
        sum_r5 += r5;
        sum_r10 += r10;
        sum_mrr += mrr;

        // Echo 4096B regression guarantee: layer-dependencies MUST be in top-3!
        if idx == 0 {
            assert_eq!(v["budget"]["truncated"], true);
            assert_eq!(v["mandatory_context_complete"], true);
            assert_eq!(v["unresolved_mandatory"], serde_json::json!([]));
            assert!(
                ld.is_some_and(|rank| rank <= 3),
                "Echo 4096B query must rank layer-dependencies in top 3, got {:?}",
                ld
            );
            // Cross-scope leakage negative test: inactive target rules must NEVER appear.
            for r in v["rules"].as_array().unwrap() {
                let target = r["target"].as_str().unwrap();
                assert!(
                    target == "rust-sdk" || target == "_cross_target",
                    "cross-scope leakage detected: {target}"
                );
            }
            // Fold/expand round-trip verification using RFC-6901 section_ids.
            let sec_id = v["sections"][0]["section_id"]
                .as_str()
                .expect("at least one folded section");
            assert!(
                sec_id.contains("#/"),
                "section_id must use RFC-6901 pointer: {sec_id}"
            );
            let snap = v["snapshot_id"].as_str();
            let expanded_raw = expand_sections(
                &stack_example(c.example),
                &[
                    sec_id.to_owned(),
                    "nonexistent:missing.toml#/rule".to_owned(),
                ],
                snap,
                Some(4096),
            )
            .expect("expand_sections should succeed");
            let expanded: Value = serde_json::from_str(&expanded_raw).unwrap();
            assert_eq!(expanded["sections"].as_array().unwrap().len(), 1);
            assert_eq!(expanded["sections"][0]["section_id"].as_str(), Some(sec_id));
            assert!(
                !expanded["sections"][0]["content"]
                    .as_str()
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(expanded["missing_ids"].as_array().unwrap().len(), 1);
        }
    }
    let n = cases.len() as f64;
    let mean_r5 = sum_r5 / n;
    let mean_r10 = sum_r10 / n;
    let mean_mrr = sum_mrr / n;
    eprintln!(
        "[bench] SUMMARY ({} cases): mean R@5={:.3} mean R@10={:.3} mean MRR={:.3}",
        cases.len(),
        mean_r5,
        mean_r10,
        mean_mrr
    );
    assert!(
        mean_r5 >= 0.65,
        "mean Recall@5 should be >= 0.65, got {mean_r5:.3}"
    );
    assert!(
        mean_mrr >= 0.85,
        "mean MRR should be >= 0.85, got {mean_mrr:.3}"
    );
}

#[test]
fn min_bytes_1024_mandatory_overflow_terminates_honestly() {
    let repo = stack_example("library");
    let filter = TaskPackFilter {
        task: "Modify presentation exports, layer dependencies, external crates, model opacity, redaction, and security privacy",
        target: Some("rust-sdk"),
        files: &["sdk/crates/holdings/presentation/src/exports/mcp_api.rs"],
        category: None,
        max_bytes: Some(1024),
    };
    let raw = task_pack(&repo, &filter, true).expect("1024-byte pack must terminate cleanly");
    assert!(raw.len() <= 1024, "exceeded 1024 bytes: {}", raw.len());
    let v: Value = serde_json::from_str(&raw).expect("valid JSON");
    assert_eq!(v["budget"]["truncated"].as_bool(), Some(true));
    assert_eq!(v["mandatory_context_complete"].as_bool(), Some(false));
    assert!(
        !v["unresolved_mandatory"].as_array().unwrap().is_empty(),
        "tight 1024B budget must record overflowed mandatory constraints in unresolved_mandatory"
    );
}
