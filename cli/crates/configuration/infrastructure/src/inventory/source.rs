//! Keep each valid TOML source inside its parsed document. A parse failure
//! remains a check-1 finding, so other checks can still inspect the raw text.
use crate::context::Document;
use std::{collections::HashMap, hash::BuildHasher, sync::Arc};

/// Templates recur across module and shared owners. A document has no
/// path-dependent data. Share identical syntax trees within one layer walk
/// while keeping every path, diagnostic and input byte charge independent.
pub(super) type Documents = HashMap<u64, Arc<Document>>;

pub(super) struct Source {
    pub content: Content,
    pub binary: bool,
    pub lossy: bool,
}

pub(super) enum Content {
    Toml(Arc<Document>),
    Text(String),
    Invalid(String, String),
}

impl Source {
    pub fn new(path: &str, bytes: Vec<u8>, docs: &mut Documents) -> Self {
        let binary = bytes.iter().take(8192).any(|v| *v == 0);
        let (text, lossy) = match String::from_utf8(bytes) {
            Ok(s) => (s, false),
            Err(err) => (String::from_utf8_lossy(err.as_bytes()).into_owned(), true),
        };
        let mut source = Self {
            content: Content::Text(text),
            binary,
            lossy,
        };
        if path.ends_with(".toml") {
            source.require_toml(docs);
        }
        source
    }

    /// A contained link can name a TOML document even when its physical
    /// destination uses a different suffix. Parse the captured bytes once.
    pub fn require_toml(&mut self, docs: &mut Documents) {
        let Content::Text(raw) = &mut self.content else {
            return;
        };
        let text = std::mem::take(raw);
        self.content = if self.lossy {
            Content::Invalid(text, "not valid UTF-8".into())
        } else {
            // A hash is only an index. Compare the full source, including
            // whitespace and comments, before sharing source spans.
            let key = docs.hasher().hash_one(&text);
            if let Some(doc) = docs.get(&key).filter(|doc| doc.raw() == text) {
                self.content = Content::Toml(Arc::clone(doc));
                return;
            }
            // The stack requires TOML 1.0. Cargo manifests have an independent
            // 1.1 reader in the repository gate.
            match Document::parse(text.clone()) {
                Ok(document) => {
                    let doc = Arc::new(document);
                    docs.insert(key, Arc::clone(&doc));
                    Content::Toml(doc)
                }
                Err(err) => {
                    let detail = match err.span() {
                        Some(span) => {
                            let prefix = text.get(..span.start).unwrap_or(&text);
                            let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
                            let column =
                                prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
                            format!(
                                "{} (at line {line}, column {column})",
                                err.message().replace('\n', " ")
                            )
                        }
                        None => err.message().into(),
                    };
                    Content::Invalid(text, detail)
                }
            }
        };
    }

    pub fn text(&self) -> &str {
        match &self.content {
            Content::Toml(doc) => doc.raw(),
            Content::Text(text) | Content::Invalid(text, _) => text,
        }
    }
}
