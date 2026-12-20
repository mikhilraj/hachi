#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    RustModule,
    RustLibrary,
    Python,
    Kotlin,
    TypeScript,
    CSdk,
    CRuntime,
    CppSdk,
    CppRuntime,
}

impl Kind {
    pub fn locate(path: &str) -> Option<Self> {
        if path.starts_with(".hachi/") || path.starts_with(".code-generation-config/") {
            return None;
        }
        match path.rsplit('/').next()? {
            "mod.rs" => Some(Self::RustModule),
            "lib.rs" if !is_facade(path) => Some(Self::RustLibrary),
            "__init__.py" => Some(Self::Python),
            "index.ts"
                if path.starts_with("ts-sdk/src/") || path.starts_with("wasm/worker/src/") =>
            {
                Some(Self::TypeScript)
            }
            file if file.ends_with(".kt") && !path.split('/').any(|s| s == "generated") => {
                Some(Self::Kotlin)
            }
            "sdk.h" | "runtime.h" | "sdk.hpp" | "runtime.hpp" => {
                match path.split('/').collect::<Vec<_>>().as_slice() {
                    ["c-sdk", "include", name, "sdk.h"] if !name.is_empty() => Some(Self::CSdk),
                    ["c-runtime", "include", name, "runtime.h"] if !name.is_empty() => {
                        Some(Self::CRuntime)
                    }
                    ["cpp-sdk", "include", name, "sdk.hpp"] if !name.is_empty() => {
                        Some(Self::CppSdk)
                    }
                    ["cpp-runtime", "include", name, "runtime.hpp"] if !name.is_empty() => {
                        Some(Self::CppRuntime)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

fn is_facade(path: &str) -> bool {
    matches!(path.split('/').collect::<Vec<_>>().as_slice(),
        [workspace,"crates","shared",
            "serialization"|"web"|"tauri"|"json"|"id"|"time"|"persistence"|"http"|"async"|"observability"|"crypto"|"cache"|"regex"|"supervision"|"oidc"|"errors"|"sqlite"|"websocket"|"image"|"codec"|"hash"|"secrets"|"signature"|"native"|"platform"|"logging"|"math"|"testing",
            "domain"|"application"|"infrastructure"|"presentation",
            "src","lib.rs"
        ] if !workspace.is_empty())
}

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    /// Physical line, or zero for a whole-file failure.
    pub line: usize,
    pub message: String,
}

impl Finding {
    pub fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scopes_are_relative_to_the_project_root() {
        for path in [
            "lib.rs",
            "pkg/mod.rs",
            "__init__.py",
            "sdk/crates/shared/gateway/infrastructure/src/lib.rs",
            "wasm/worker/src/a/b/index.ts",
            "c-runtime/include/a/runtime.h",
            "cpp-sdk/include/test/sdk.hpp",
            "root/generatedx/A.kt",
        ] {
            assert!(Kind::locate(path).is_some(), "{path}");
        }
        for path in [
            ".code-generation-config/sub/lib.rs",
            ".hachi/A.kt",
            "generated/A.kt",
            "x/generated/A.kt",
            "sdk/crates/shared/http/infrastructure/src/lib.rs",
            "web/src/index.ts",
            "cpp-sdk/include/test/extra/sdk.hpp",
            "c-sdk/include/test/runtime.h",
        ] {
            assert!(Kind::locate(path).is_none(), "{path}");
        }
    }
}
