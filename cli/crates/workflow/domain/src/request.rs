//! Workflow questions and admissible request shapes.
// The wire schema and the parser share one set of spellings.
macro_rules! choices {
    ($name:ident { $($case:ident => $label:literal),+ }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($case),+ }

        impl $name {
            pub const VALUES: &'static [&'static str] = &[$($label),+];

            pub fn parse(value: &str) -> Option<Self> {
                match value { $($label => Some(Self::$case),)+ _ => None }
            }

            pub fn name(self) -> &'static str {
                match self { $(Self::$case => $label),+ }
            }
        }
    };
}

choices!(Workflow {
    Contracts => "contracts", Scaffold => "scaffold",
    Documentation => "documentation", Review => "review",
    Blocks => "blocks"
});
choices!(Scope {
    Repository => "repository", Target => "target", Module => "module",
    Artifact => "artifact", Diff => "diff"
});
choices!(Event {
    Inspect => "inspect", Submit => "submit", Verify => "verify",
    Refresh => "refresh", Status => "status"
});
choices!(Kind {
    Text => "string", Layout => "enum", Boolean => "boolean", Audience => "string_array"
});

impl Scope {
    pub fn validate_base(self, base: Option<&str>) -> Result<(), &'static str> {
        if self != Self::Diff && base.is_some() {
            return Err("base_ref is only allowed for diff scope");
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Spec {
    pub workflow: Workflow,
    pub scope: Scope,
    pub target: Option<String>,
    pub module: Option<String>,
    pub artifact: Option<String>,
    pub base: Option<String>,
    pub goal: Option<String>,
}

impl Spec {
    pub fn validate(&self, plain: impl Fn(&str) -> bool) -> Result<(), &'static str> {
        let scope = self.scope;
        scope.validate_base(self.base.as_deref())?;
        let target = self.target.as_deref();
        let module = self.module.as_deref();
        let artifact = self.artifact.as_deref();
        let goal = self.goal.as_deref();
        if goal.is_some_and(|g| g.len() > 1024) {
            return Err("goal exceeds 1024 bytes");
        }
        if matches!(scope, Scope::Target | Scope::Module) && target.is_none() {
            return Err("target is required for this scope");
        }
        if matches!(scope, Scope::Repository | Scope::Artifact) && target.is_some() {
            return Err("target is not allowed for this scope");
        }
        if (scope == Scope::Module) != module.is_some() {
            return Err("module is required only for module scope");
        }
        if module.is_some_and(|m| !plain(m) || m.contains(char::is_control)) {
            return Err("module must be a plain module name");
        }
        if (scope == Scope::Artifact) != artifact.is_some() {
            return Err("artifact_path is required only for artifact scope");
        }

        Ok(())
    }
}

pub const MAX_ITEMS: usize = 16;
pub const MAX_TEXT_BYTES: usize = 512;
pub const LAYOUTS: &[&str] = &["skeleton", "stub", "complete"];

#[derive(Debug)]
pub enum Answer {
    Text(String),
    Boolean(bool),
    List(Vec<String>),
}

pub struct Blank {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub prompt: &'static str,
}

impl Blank {
    pub fn accepts(&self, value: &Answer) -> bool {
        let text = |s: &str| !s.trim().is_empty() && s.len() <= MAX_TEXT_BYTES && !s.contains('\0');
        match (self.kind, value) {
            (Kind::Text, Answer::Text(s)) => text(s),
            (Kind::Layout, Answer::Text(s)) => LAYOUTS.contains(&s.as_str()),
            (Kind::Boolean, Answer::Boolean(_)) => true,
            (Kind::Audience, Answer::List(a)) => {
                (1..=MAX_ITEMS).contains(&a.len()) && a.iter().all(|s| text(s))
            }
            _ => false,
        }
    }
}

impl Workflow {
    pub fn blank(self) -> Blank {
        let (id, label, kind, prompt) = match self {
            Workflow::Contracts => (
                "domain",
                "Domain",
                Kind::Text,
                "Which domain does the contract cover?",
            ),
            Workflow::Scaffold => (
                "layout",
                "Layout",
                Kind::Layout,
                "Choose the implementation depth.",
            ),
            Workflow::Documentation => (
                "audience",
                "Audience",
                Kind::Audience,
                "List the intended readers.",
            ),
            Workflow::Review => (
                "public_api",
                "Public API",
                Kind::Boolean,
                "Does this affect a public API?",
            ),
            Workflow::Blocks => (
                "capability",
                "Capability",
                Kind::Text,
                "Which shared capability or block are you adopting (check local owners first, then hachi_blocks_search -> hachi_blocks_show -> hachi_blocks_install -> hachi_apply_plan -> hachi_blocks_verify, or hachi_scaffold on miss)?",
            ),
        };
        Blank {
            id,
            label,
            kind,
            prompt,
        }
    }
}
