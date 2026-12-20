//! Published, per-occurrence exceptions to the product vocabulary scan.
pub const EXEMPTIONS: &[(&str, &str, &str, &str)] = &[
    (
        "STACK.md",
        "passive inbox",
        "`passive_inbox`",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "_cross_target/folder-structures/contracts/api_presentation.toml",
        "approvals",
        "# --- Approval and consent ---",
        "the agent mechanism's section title (G1 keeps the mechanism's Approval* names)",
    ),
    (
        "_cross_target/design-rules/contracts/model-opacity.toml",
        "merchant",
        "merchant_names",
        "merchant_names is the product seam key the stack must name",
    ),
    (
        "_cross_target/design-rules/contracts/uniffi-contract.toml",
        "passive inbox",
        "passive_inbox",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "_cross_target/design-rules/security/redaction.toml",
        "passive inbox",
        "passive_inbox",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "_cross_target/design-rules/security/security-privacy.toml",
        "passive inbox",
        "passive_inbox",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "kotlin-sdk/design-rules/application/messages/commands.toml",
        "passive inbox",
        "passive_inbox",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "kotlin-sdk/design-rules/application/messages/queries.toml",
        "passive inbox",
        "passive_inbox",
        "the [passive_inbox] table of product/contracts/privacy.toml is the product seam key the stack names",
    ),
    (
        "templates/product/contracts/privacy.toml",
        "passive inbox",
        "[passive_inbox]",
        "the template declares the product seam key the stack names",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        "include(\":sdk:agent:api\")",
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        "include(\":sdk:device:api\")",
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        "api(project(\":sdk:agent:api\"))",
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        "implementation(project(\":sdk:agent:api\"))",
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        "implementation(project(\":sdk:device:api\"))",
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        "include(\":feature:chat\")",
        "a check_boundaries self-test fixture, not generated config",
    ),
    (
        "repo-scripts/check_boundaries.sh",
        "module-name",
        "android/feature/chat/build.gradle.kts",
        "a check_boundaries self-test fixture, not generated config",
    ),
];

pub const EXPLANATION: &str = "vocabulary values: product/vocabulary.toml lists the app's distinctive values in their CamelCase spelling, [forms] adds the SCREAMING_SNAKE and snake_case spellings of the value words, and [phrases] adds the market, language and feature phrases as case-insensitive whole-word phrases (spaces, tabs and punctuation runs between words, camelCase joins, and a plural or possessive last word; hard fails, weak is only counted). A [words] type, table or method name keeps its CamelCase spelling because its snake or SCREAMING form is a stack identifier, and renaming that would break the stack. The documented generic allowlist (Queued, Running, Done, Failed, Cancelled, Payment, Purchase, Approved, Denied, Tap, Type, Scroll, Back, Home, Wait, Fail, General, Complaint, Reminder, Transcription, Marketing) stays unscanned because each is ordinary English";
