//! Goose module purity and foreign binding ownership (S-81..S-83).
use crate::native::Unit;

/// Unlayered production helpers still have to obey native library ownership.
pub fn support_file(path: &str) -> bool {
    matches!(
        path.split_once('/'),
        Some(("tests" | "examples" | "tools" | "scripts" | "benchmarks", _))
    )
}

/// A tracked package-root helper cannot relay access to a different layer.
/// The SDK also has a kernel, an API baseline and generated projections.
pub fn local_import_problem(
    target: &str,
    source: Unit<'_>,
    path: &str,
    import: &str,
) -> Option<String> {
    let dest = Unit::from_path(path);
    if !dest.layer.is_empty() {
        return crate::native::module_problem(target, source, dest, import);
    }
    if target == "goose-sdk" && path.starts_with("goose-sdk/src/generated/") {
        return None;
    }
    Some(format!(
        "forbidden Goose import of unowned local file {import} from {}",
        source.layer
    ))
}

pub fn pure(target: &str, layer: &str) -> bool {
    matches!(layer, "domain" | "application" | "kernel" | "api")
        || target == "goose-runtime" && layer == "presentation"
}

pub fn composition(target: &str, entry: &str) -> bool {
    match target {
        "goose-sdk" => entry == "sdk",
        "goose-runtime" => {
            matches!(entry, "main" | "src.runtime") || entry.starts_with("src.wiring.")
        }
        "goose-backend" => entry == "main" || entry.starts_with("src.bootstrap."),
        _ => false,
    }
}

pub fn thread(name: &str) -> bool {
    matches!(
        name,
        "thread_spawn" | "thread_spawn_contained" | "thread_wait" | "hardware_threads"
    )
}

pub fn host(name: &str) -> bool {
    matches!(
        name,
        "file_exists"
            | "read_file"
            | "write_file"
            | "write_file_atomic"
            | "append_file"
            | "delete_file"
            | "rename_file"
            | "make_dir"
            | "is_dir"
            | "delete_dir"
            | "list_dir"
            | "time_ns"
            | "clock_ns"
            | "sleep_ms"
    )
}

/// Infer from the linked symbol, never from a project's local alias.
pub fn binding(target: &str, name: &str) -> Option<&'static str> {
    let short = name.strip_prefix("gs_").unwrap_or(name);
    if short.starts_with("h2o_") {
        Some("h2o")
    } else if short.starts_with("libpq_")
        || name
            .strip_prefix("PQ")
            .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_lowercase()))
        || matches!(name, "gs_open_archive_pool" | "gs_close_archive_pool")
    {
        Some("pq")
    } else if short.starts_with("yyjson_") {
        Some("yyjson")
    } else if name.starts_with("sqlite3_") || name.starts_with("gs_host_store_") {
        Some("sqlite3")
    } else if name.starts_with("uv_") || name.starts_with("gs_host_uv_") {
        Some("uv")
    } else if name.starts_with("curl_")
        || target == "goose-sdk"
            && (name.ends_with("_http_fetch_resource_state") || name.ends_with("_transport_probe"))
    {
        Some("curl")
    } else {
        None
    }
}

pub fn owner_problem(target: &str, unit: Unit<'_>, lib: &str) -> Option<String> {
    let expected = match (target, lib) {
        ("goose-backend", "pq") => "shared/db/infrastructure",
        ("goose-backend", "h2o") => "shared/web/presentation",
        ("goose-backend", "yyjson") => {
            if unit.module == "shared/json"
                && matches!(unit.layer, "infrastructure" | "presentation")
            {
                return None;
            }
            "shared/json/{infrastructure,presentation}"
        }
        ("goose-sdk" | "goose-runtime", "sqlite3") => "shared/storage/infrastructure",
        ("goose-runtime", "uv" | "yyjson") => "shared/gateway/infrastructure",
        ("goose-sdk", "curl") => "shared/transport/infrastructure",
        ("goose-sdk", "yyjson") => "shared/contracts/infrastructure",
        _ => return None,
    };
    (expected.rsplit_once('/') != Some((unit.module, unit.layer)))
        .then(|| format!("Goose {lib} binding belongs in modules/{expected}"))
}
