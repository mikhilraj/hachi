//! Language inventory and declared stack generation rules.

pub const LANGS: &[&str] = &[
    "rust",
    "kotlin",
    "swift",
    "typescript",
    "c",
    "cpp",
    "goose",
    "python",
];
pub const GENERIC_NAMES: &[&str] = &[
    "A", "API", "B", "C", "D", "E", "ERR", "F", "G", "H", "HTTP", "HTTPS", "I", "ID", "J", "JSON",
    "K", "L", "M", "N", "O", "OK", "P", "Q", "R", "S", "T", "U", "UI", "URL", "V", "W", "X", "XML",
    "Y", "Z",
];
pub const UNIVERSAL_MEMBERS: &[&str] = &[
    "also",
    "apply",
    "asString",
    "component1",
    "component2",
    "copy",
    "copy$default",
    "debugDescription",
    "description",
    "entries",
    "equals",
    "get",
    "hashCode",
    "hashValue",
    "init",
    "invoke",
    "let",
    "name",
    "ordinal",
    "rawValue",
    "run",
    "runCatching",
    "self",
    "set",
    "takeIf",
    "takeUnless",
    "toString",
    "value",
    "values",
    "with",
];
pub const CODE_KEYS: &[&str] = &[
    "barrel",
    "body",
    "call",
    "code",
    "complete",
    "constructor",
    "core_output_example",
    "declaration",
    "example",
    "exports",
    "full_example",
    "full_file",
    "init",
    "initializer",
    "output_example",
    "private_helper_example",
    "re_export",
    "rendered",
    "sample",
    "signature",
    "skeleton",
    "template",
    "typedef",
    "usage",
];
pub const EXAMPLE_TABLES: &[&str] = &[
    "allowed_examples",
    "example",
    "examples",
    "forbidden_examples",
    "full_example",
];
pub const MANIFEST_SUFFIXES: &[&str] = &[
    ".toml",
    ".yaml",
    ".yml",
    ".json",
    ".xml",
    ".plist",
    ".pbxproj",
    ".xcodeproj",
    ".xcconfig",
    ".entitlements",
    ".gradle",
    ".kts",
    ".properties",
    ".lock",
    ".sh",
    ".md",
    ".sql",
    ".proto",
    ".graphql",
    ".wgsl",
    ".glsl",
    ".css",
    ".html",
    ".build",
];
pub const MANIFEST_WORDS: &[&str] = &[
    "manifest",
    "gradle",
    "plist",
    "pbxproj",
    "xcconfig",
    "entitlements",
    "package_json",
    "pyproject",
    "cargo",
    "package_swift",
    "settings",
    "catalog",
    "convention",
    "privacy_manifest",
    "build_config",
    "buildconfig",
];
pub fn primitive(language: &str, name: &str) -> bool {
    match language {
        "swift" => matches!(
            name,
            "Any"
                | "AnyObject"
                | "Array"
                | "Bool"
                | "Character"
                | "ClosedRange"
                | "Codable"
                | "Collection"
                | "Comparable"
                | "CustomStringConvertible"
                | "Decodable"
                | "Dictionary"
                | "Double"
                | "Encodable"
                | "Equatable"
                | "Error"
                | "Float"
                | "Hashable"
                | "Int"
                | "Int16"
                | "Int32"
                | "Int64"
                | "Int8"
                | "IteratorProtocol"
                | "Never"
                | "Optional"
                | "Range"
                | "RawRepresentable"
                | "Regex"
                | "Result"
                | "Self"
                | "Sendable"
                | "Sequence"
                | "Set"
                | "SignedInteger"
                | "String"
                | "Substring"
                | "UInt"
                | "UInt16"
                | "UInt32"
                | "UInt64"
                | "UInt8"
                | "UnsignedInteger"
                | "Void"
        ),
        "kotlin" => matches!(
            name,
            "Any"
                | "Array"
                | "Boolean"
                | "Byte"
                | "Char"
                | "CharSequence"
                | "Collection"
                | "Comparable"
                | "Double"
                | "Enum"
                | "Error"
                | "Exception"
                | "Float"
                | "Int"
                | "Long"
                | "Map"
                | "MutableList"
                | "MutableMap"
                | "MutableSet"
                | "Nothing"
                | "Number"
                | "Pair"
                | "Result"
                | "Sequence"
                | "Set"
                | "Short"
                | "String"
                | "Throwable"
                | "Triple"
                | "UInt"
                | "ULong"
                | "Unit"
        ),
        "rust" => matches!(
            name,
            "Arc"
                | "Box"
                | "Cow"
                | "HashMap"
                | "HashSet"
                | "Option"
                | "PhantomData"
                | "Rc"
                | "RefCell"
                | "Result"
                | "Self"
                | "String"
                | "Vec"
                | "bool"
                | "char"
                | "f32"
                | "f64"
                | "i128"
                | "i16"
                | "i32"
                | "i64"
                | "i8"
                | "isize"
                | "str"
                | "u128"
                | "u16"
                | "u32"
                | "u64"
                | "u8"
                | "usize"
        ),
        "typescript" => matches!(
            name,
            "Array"
                | "BigInt"
                | "Boolean"
                | "Date"
                | "Error"
                | "Function"
                | "JSON"
                | "Map"
                | "Number"
                | "Object"
                | "Promise"
                | "Record"
                | "RegExp"
                | "Set"
                | "String"
                | "Symbol"
                | "WeakMap"
                | "WeakSet"
        ),
        "c" => matches!(
            name,
            "bool"
                | "char"
                | "double"
                | "float"
                | "int"
                | "int16_t"
                | "int32_t"
                | "int64_t"
                | "int8_t"
                | "long"
                | "short"
                | "size_t"
                | "ssize_t"
                | "uint16_t"
                | "uint32_t"
                | "uint64_t"
                | "uint8_t"
                | "unsigned"
                | "void"
        ),
        "cpp" => matches!(
            name,
            "DbClientPtr"
                | "Error"
                | "HttpRequestPtr"
                | "HttpResponse"
                | "HttpResponsePtr"
                | "Task"
                | "array"
                | "atomic"
                | "auto"
                | "bool"
                | "char"
                | "chrono"
                | "double"
                | "duration"
                | "expected"
                | "float"
                | "int"
                | "int16_t"
                | "int32_t"
                | "int64_t"
                | "int8_t"
                | "long"
                | "map"
                | "mutex"
                | "optional"
                | "pair"
                | "set"
                | "shared_ptr"
                | "short"
                | "size_t"
                | "span"
                | "ssize_t"
                | "string"
                | "string_view"
                | "time_point"
                | "tuple"
                | "uint16_t"
                | "uint32_t"
                | "uint64_t"
                | "uint8_t"
                | "unexpected"
                | "unique_ptr"
                | "unordered_map"
                | "unordered_set"
                | "unsigned"
                | "variant"
                | "vector"
                | "void"
                | "weak_ptr"
        ),
        "goose" => matches!(
            name,
            "Option"
                | "Result"
                | "bool"
                | "char"
                | "f32"
                | "f64"
                | "i16"
                | "i32"
                | "i64"
                | "i8"
                | "str"
                | "u16"
                | "u32"
                | "u64"
                | "u8"
                | "void"
        ),
        "python" => matches!(
            name,
            "Any"
                | "AnyStr"
                | "Awaitable"
                | "Callable"
                | "ClassVar"
                | "Coroutine"
                | "Dict"
                | "ExceptionGroup"
                | "Final"
                | "FrozenSet"
                | "Generic"
                | "Iterable"
                | "Iterator"
                | "List"
                | "Literal"
                | "Mapping"
                | "MutableMapping"
                | "MutableSequence"
                | "NamedTuple"
                | "NoReturn"
                | "None"
                | "Optional"
                | "Protocol"
                | "Sequence"
                | "Set"
                | "Tuple"
                | "Type"
                | "TypeVar"
                | "TypedDict"
                | "Union"
                | "bool"
                | "bytearray"
                | "bytes"
                | "complex"
                | "dict"
                | "float"
                | "frozenset"
                | "int"
                | "list"
                | "object"
                | "set"
                | "str"
                | "tuple"
                | "type"
        ),
        _ => false,
    }
}
pub fn fence_language(info: &str) -> Option<&'static str> {
    match info {
        "rs" | "rust" => Some("rust"),
        "kt" | "kts" | "kotlin" => Some("kotlin"),
        "swift" => Some("swift"),
        "ts" | "tsx" | "typescript" | "javascript" | "js" | "jsx" => Some("typescript"),
        "c" | "h" => Some("c"),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "c++" => Some("cpp"),
        "goose" => Some("goose"),
        "py" | "python" => Some("python"),
        _ => None,
    }
}
pub fn type_name(name: &str, language: &str) -> bool {
    let initial = if language == "typescript" {
        name.trim_start_matches('$')
    } else {
        name
    };
    initial.starts_with(char::is_uppercase)
        && name.contains(char::is_lowercase)
        && !GENERIC_NAMES.contains(&name)
        && !name.contains("Placeholder")
}
pub fn pascal(value: &str) -> String {
    value
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(|part| part[..1].to_ascii_uppercase() + &part[1..])
        .collect()
}
pub struct Mapping {
    pub file: &'static str,
    pub tables: &'static [&'static str],
    pub pattern: &'static str,
    pub languages: &'static [&'static str],
    pub rule: &'static str,
    pub targets: &'static [&'static str],
    pub fields: &'static [&'static str],
    pub extra_names: &'static [&'static str],
    pub suffixes: &'static [&'static str],
}
pub const MAPPINGS: &[Mapping] = &[
    Mapping {
        file: "product/contracts/contract-inventory.toml",
        tables: &["holds.kernel_ids"],
        pattern: "names",
        languages: &["rust", "kotlin", "swift", "typescript"],
        rule: "stack/_cross_target/design-rules/contracts/shared-vocabularies.toml:82",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/contract-inventory.toml",
        tables: &[
            "api_domain.enums.files",
            "api_domain.primitives.files",
            "api_domain.value_objects.files",
        ],
        pattern: "file_stems",
        languages: &["rust", "kotlin", "swift", "typescript"],
        rule: "stack/_cross_target/folder-structures/contracts/api_domain.toml:62; stack/_cross_target/design-rules/naming/naming-translation.toml:46",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/contract-inventory.toml",
        tables: &[
            "api_domain.specifications.files",
            "api_domain.errors.files",
            "api_presentation.errors.files",
        ],
        pattern: "file_stems",
        languages: &["rust"],
        rule: "stack/_cross_target/folder-structures/contracts/api_domain.toml:162; stack/_cross_target/folder-structures/contracts/api_domain.toml:207",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/contract-inventory.toml",
        tables: &[
            "api_application.dtos.files",
            "api_application.mappers.files",
            "api_application.validators.files",
            "api_application.errors.files",
        ],
        pattern: "file_stems",
        languages: &["rust"],
        rule: "stack/_cross_target/folder-structures/contracts/api_application.toml:31; stack/_cross_target/folder-structures/contracts/api_application.toml:53; stack/_cross_target/folder-structures/contracts/api_application.toml:75; stack/_cross_target/folder-structures/contracts/api_application.toml:97",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/contract-inventory.toml",
        tables: &[
            "api_infrastructure.requests.files",
            "api_infrastructure.responses.files",
            "api_infrastructure.dtos.files",
            "api_infrastructure.errors.files",
        ],
        pattern: "file_stems",
        languages: &["rust"],
        rule: "stack/_cross_target/folder-structures/contracts/api_infrastructure.toml:34; stack/_cross_target/folder-structures/contracts/api_infrastructure.toml:56; stack/_cross_target/folder-structures/contracts/api_infrastructure.toml:122; stack/_cross_target/folder-structures/contracts/api_infrastructure.toml:144",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/contract-inventory.toml",
        tables: &[
            "api_presentation.requests.files",
            "api_presentation.responses.files",
            "api_presentation.dtos.files",
        ],
        pattern: "file_stems",
        languages: &["rust", "kotlin", "swift", "typescript"],
        rule: "stack/_cross_target/folder-structures/contracts/api_presentation.toml:60; stack/_cross_target/folder-structures/contracts/api_presentation.toml:83; stack/_cross_target/folder-structures/contracts/api_presentation.toml:151; stack/_cross_target/design-rules/naming/naming-translation.toml:49",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/contract-inventory.toml",
        tables: &["api_presentation.handoff.dto"],
        pattern: "names",
        languages: &["rust", "kotlin", "swift", "typescript"],
        rule: "stack/_cross_target/design-rules/contracts/wire-contract.toml:65",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/vocabularies.toml",
        tables: &["vocabulary.enums"],
        pattern: "keys",
        languages: &["rust", "kotlin", "swift", "typescript"],
        rule: "stack/_cross_target/folder-structures/contracts/api_domain.toml:27; stack/_cross_target/design-rules/contracts/shared-vocabularies.toml:182",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/vocabularies.toml",
        tables: &["vocabulary.primitives", "vocabulary.value_objects"],
        pattern: "names_or_files",
        languages: &["rust", "kotlin", "swift", "typescript"],
        rule: "stack/_cross_target/folder-structures/contracts/api_domain.toml:27; stack/_cross_target/design-rules/contracts/shared-vocabularies.toml:65",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/vocabularies.toml",
        tables: &["vocabulary.specifications", "vocabulary.errors"],
        pattern: "names",
        languages: &["rust"],
        rule: "stack/_cross_target/folder-structures/contracts/api_domain.toml:27",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/vocabularies.toml",
        tables: &["dto_enums"],
        pattern: "keys_and_values",
        languages: &["rust", "kotlin", "swift", "typescript"],
        rule: "stack/_cross_target/folder-structures/contracts/api_presentation.toml:28; stack/_cross_target/folder-structures/contracts/api_presentation.toml:227",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/wire-routes.toml",
        tables: &["paths"],
        pattern: "row_fields",
        languages: &["rust", "kotlin", "swift", "typescript"],
        rule: "stack/_cross_target/design-rules/contracts/wire-contract.toml:63",
        targets: &[],
        fields: &["request", "response"],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/wire-routes.toml",
        tables: &["paths"],
        pattern: "row_fields",
        languages: &["rust"],
        rule: "stack/_cross_target/design-rules/contracts/wire-contract.toml:107",
        targets: &[],
        fields: &["sdk_port"],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/callback-interfaces.toml",
        tables: &[
            "device_controller.methods",
            "device_controller.errors.type",
            "callbacks.list",
        ],
        pattern: "camel",
        languages: &["rust", "kotlin", "swift"],
        rule: "stack/_cross_target/design-rules/contracts/uniffi-contract.toml:58; stack/_cross_target/design-rules/contracts/uniffi-contract.toml:80",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/rust-sdk-modules.toml",
        tables: &[
            "records.set",
            "records.cross_namespace_types",
            "records.description",
        ],
        pattern: "record_tokens",
        languages: &["rust", "kotlin", "swift"],
        rule: "stack/rust-sdk/design-rules/presentation/records.toml:56; stack/rust-sdk/design-rules/presentation/records.toml:59",
        targets: &[],
        fields: &[],
        extra_names: &["Environment", "CredentialText"],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/rust-sdk-modules.toml",
        tables: &["events.list"],
        pattern: "event_tokens",
        languages: &["rust", "kotlin", "swift"],
        rule: "stack/rust-sdk/design-rules/_cross_cutting/organization/module-communication.toml:146",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/rust-sdk-modules.toml",
        tables: &["aggregates.set"],
        pattern: "aggregate_tokens",
        languages: &["rust"],
        rule: "stack/rust-sdk/design-rules/domain/models/aggregates.toml:61",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/rust-sdk-modules.toml",
        tables: &["exports.objects"],
        pattern: "keys_and_facades",
        languages: &["rust", "kotlin", "swift"],
        rule: "stack/rust-sdk/design-rules/presentation/exports.toml:45",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/kotlin-sdk-kernel.toml",
        tables: &["kernel.identifiers"],
        pattern: "names",
        languages: &["rust", "kotlin", "swift", "typescript"],
        rule: "stack/kotlin-sdk/design-rules/domain/models/types/identifiers.toml:28; stack/_cross_target/design-rules/contracts/shared-vocabularies.toml:82",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/kotlin-sdk-kernel.toml",
        tables: &[
            "kernel.enum_names",
            "kernel.value_names",
            "kernel.categories",
        ],
        pattern: "category_lines",
        languages: &["kotlin", "swift"],
        rule: "stack/kotlin-sdk/design-rules/_cross_cutting/naming/type-naming.toml:62; stack/kotlin-sdk/design-rules/_cross_cutting/organization/folder-structure-rules.toml:148",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/kotlin-sdk-surfaces.toml",
        tables: &["surfaces.list", "api_models.mirror_without_suffix"],
        pattern: "names_or_camel",
        languages: &["kotlin"],
        rule: "stack/kotlin-sdk/design-rules/_cross_cutting/naming/type-naming.toml:38; stack/kotlin-sdk/design-rules/api/models.toml:29",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/swift-sdk-surfaces.toml",
        tables: &["surfaces.list", "api_models.mirror_without_suffix"],
        pattern: "names_or_camel",
        languages: &["swift"],
        rule: "stack/swift-sdk/folder-structures/testing.toml:58; stack/swift-sdk/design-rules/api/models.toml:37",
        targets: &[],
        fields: &[],
        extra_names: &[],
        suffixes: &[],
    },
    Mapping {
        file: "product/contracts/kotlin-app-modules.toml",
        tables: &["feature_modules"],
        pattern: "screen_types",
        languages: &["kotlin"],
        rule: "stack/kotlin-app/folder-structures/presentation/screens.toml:31; stack/kotlin-app/folder-structures/presentation/state.toml:31; stack/kotlin-app/folder-structures/presentation/navigation.toml:52",
        targets: &["kotlin-app"],
        fields: &[],
        extra_names: &[],
        suffixes: &[
            "Screen",
            "Route",
            "UiState",
            "UiEvent",
            "UiEffect",
            "ViewModel",
            "Previews",
            "Key",
        ],
    },
    Mapping {
        file: "product/contracts/swift-app-modules.toml",
        tables: &["feature_modules"],
        pattern: "screen_types",
        languages: &["swift"],
        rule: "stack/swift-app/folder-structures/presentation/screens.toml:29; stack/swift-app/folder-structures/presentation/state.toml:28; stack/swift-app/folder-structures/presentation/viewmodels.toml:27",
        targets: &["swift-app"],
        fields: &[],
        extra_names: &[],
        suffixes: &[
            "Screen",
            "Route",
            "UiState",
            "UiEvent",
            "UiEffect",
            "ViewModel",
            "Previews",
        ],
    },
    Mapping {
        file: "product/contracts/macos-app-modules.toml",
        tables: &["feature_modules"],
        pattern: "screen_types",
        languages: &["swift"],
        rule: "stack/macos-app/folder-structures/presentation/windows.toml:30; stack/macos-app/folder-structures/presentation/state.toml:27; stack/macos-app/folder-structures/presentation/viewmodels.toml:27",
        targets: &["macos-app"],
        fields: &[],
        extra_names: &[],
        suffixes: &[
            "Screen",
            "Route",
            "UiState",
            "UiEvent",
            "UiEffect",
            "ViewModel",
            "Previews",
        ],
    },
];
