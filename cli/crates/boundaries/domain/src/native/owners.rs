use super::Unit;

pub fn header_problem(target: &str, unit: Unit<'_>, header: &str) -> Option<String> {
    let layer = unit.layer;
    if matches!(layer, "domain" | "application")
        || (target == "c-runtime" && layer == "presentation")
    {
        let host = header.starts_with("sys/")
            || matches!(
                header,
                "unistd.h" | "windows.h" | "winsock2.h" | "pthread.h"
            );
        let portable = match target {
            "c-runtime" => {
                host || header.starts_with("uv/")
                    || matches!(
                        header,
                        "uv.h" | "fcntl.h" | "stdio.h" | "threads.h" | "time.h"
                    )
            }
            "cpp-runtime" => {
                host || header.starts_with("boost/")
                    || matches!(header, "filesystem" | "thread" | "mutex")
            }
            _ => false,
        };
        if portable {
            return Some(format!(
                "host OS/runtime header '{header}' forbidden in portable {target} {layer} layer"
            ));
        }
        let io = match target {
            "c-sdk" => matches!(
                header,
                "stdio.h" | "unistd.h" | "fcntl.h" | "sys/socket.h" | "winsock2.h" | "pthread.h"
            ),
            "cpp-sdk" => {
                matches!(
                    header,
                    "fstream"
                        | "filesystem"
                        | "sys/socket.h"
                        | "winsock2.h"
                        | "simdjson.h"
                        | "sqlite3.h"
                ) || ["boost/", "curl/", "glaze/"]
                    .iter()
                    .any(|p| header.starts_with(p))
            }
            _ => false,
        };
        if io {
            return Some(format!(
                "external or I/O header '{header}' forbidden in {target} {layer} layer"
            ));
        }
        let framework = if target.starts_with("cpp-") {
            header.starts_with("trantor/") || header.starts_with("drogon/")
        } else {
            matches!(header, "h2o.h" | "libpq-fe.h" | "sqlite3.h" | "yyjson.h")
                || header.starts_with("h2o/")
                || header.starts_with("curl/")
        };
        if framework {
            return Some(format!(
                "framework/adapter header '{header}' forbidden in {target} {layer} layer"
            ));
        }
    }
    owner_problem(target, unit, header)
}

fn library(name: &str) -> Option<&'static str> {
    let prefix = name.split('/').next()?;
    Some(match name {
        "h2o.h" | "h2o" | "libh2o" => "h2o",
        "libpq-fe.h" | "postgresql/libpq-fe.h" | "pq" | "libpq" | "PostgreSQL::PostgreSQL" => "pq",
        "libpqxx::pqxx" => "orm",
        "yyjson.h" | "yyjson" | "yyjson::yyjson" => "yyjson",
        "simdjson.h" | "simdjson::simdjson" | "glaze::glaze" => "cpp_json",
        "curl" | "libcurl" | "CURL::libcurl" => "curl",
        "boost/asio.hpp" | "Boost::asio" => "asio",
        "boost/beast.hpp" | "Boost::beast" => "beast",
        "uv.h" | "uv" | "libuv" | "libuv::uv" => "uv",
        "sqlite3.h" | "sqlite3" | "SQLite::SQLite3" | "SQLiteCpp" => "sqlite",
        _ if name.starts_with("drogon/orm/") || prefix == "pqxx" => "orm",
        _ if name.starts_with("boost/asio/") => "asio",
        _ if name.starts_with("boost/beast/") => "beast",
        _ if matches!(
            prefix,
            "shared-api-presentation" | "shared_api_presentation"
        ) || name.starts_with("contracts/crates/shared/api/presentation/") =>
        {
            "server_contract"
        }
        _ => match prefix {
            "h2o" => "h2o",
            "drogon" => "drogon",
            "simdjson" | "glaze" => "cpp_json",
            "curl" => "curl",
            "uv" => "uv",
            "SQLiteCpp" => "sqlite",
            _ => return None,
        },
    })
}

pub fn owner_problem(target: &str, unit: Unit<'_>, name: &str) -> Option<String> {
    let lib = library(name)?;
    let Unit { module, layer } = unit;
    let owner = match (target, lib) {
        ("c-backend", "h2o") | ("cpp-backend", "drogon") => "shared/web/presentation",
        ("c-backend" | "cpp-backend", "pq") | ("cpp-backend", "orm") => "shared/db/infrastructure",
        ("c-backend", "yyjson") | ("cpp-backend", "cpp_json") => {
            if module == "shared/json" && matches!(layer, "presentation" | "infrastructure") {
                return None;
            }
            "shared/json/{infrastructure,presentation}"
        }
        ("c-sdk" | "cpp-sdk", "curl") | ("cpp-sdk", "asio" | "beast") => {
            "shared/transport/infrastructure"
        }
        ("c-sdk", "yyjson") | ("cpp-sdk", "cpp_json") => "shared/contracts/infrastructure",
        ("c-runtime", "uv" | "yyjson") | ("cpp-runtime", "asio" | "cpp_json") => {
            "shared/gateway/infrastructure"
        }
        ("c-sdk" | "cpp-sdk" | "c-runtime" | "cpp-runtime", "sqlite") => {
            "shared/storage/infrastructure"
        }
        ("c-runtime" | "cpp-runtime", "server_contract") => {
            return Some(format!(
                "backend-only presentation contract '{name}' is forbidden in {target}"
            ));
        }
        (_, "h2o" | "pq" | "uv" | "curl" | "sqlite")
            if target.starts_with("c-")
                && (lib == "h2o"
                    || matches!(
                        layer,
                        "kernel" | "domain" | "application" | "presentation" | "api"
                    )) =>
        {
            return Some(format!(
                "'{name}' has no permitted owner in {target} {layer}"
            ));
        }
        _ => return None,
    };
    (owner.rsplit_once('/') != Some((module, layer)))
        .then(|| format!("'{name}' is confined to modules/{owner} in {target}"))
}
