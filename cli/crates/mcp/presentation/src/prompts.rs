pub struct Prompt {
    pub name: &'static str,
    pub description: &'static str,
    pub required: &'static [&'static str],
    pub optional: &'static [&'static str],
    pub workflow: &'static str,
    pub scope: &'static str,
}

pub const PROMPTS: &[Prompt] = &[
    Prompt {
        name: "hachi_model_product",
        description: "Identify product contracts and open decisions.",
        required: &[],
        optional: &["goal", "repo_dir"],
        workflow: "contracts",
        scope: "repository",
    },
    Prompt {
        name: "hachi_implement_feature",
        description: "Plan feature implementation using the scoped architecture.",
        required: &["feature"],
        optional: &["target", "repo_dir"],
        workflow: "scaffold",
        scope: "repository",
    },
    Prompt {
        name: "hachi_add_module",
        description: "Guide a new module on an active target.",
        required: &["module", "target"],
        optional: &["repo_dir"],
        workflow: "scaffold",
        scope: "module",
    },
    Prompt {
        name: "hachi_review_changes",
        description: "Review the working tree or a branch diff.",
        required: &[],
        optional: &["base_ref", "repo_dir"],
        workflow: "review",
        scope: "diff",
    },
];
