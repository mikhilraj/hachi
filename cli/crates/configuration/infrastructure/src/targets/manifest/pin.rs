//! Optional contract pin and neutral lock agreement.
use crate::context::Context;
use crate::data::{Data, doc};
use configuration_domain::report::Report;
use shared_architecture_domain::{contracts::ContractMode, paths::CONTRACTS_LOCK};
use shared_serialization_infrastructure::{
    serde_json::{self, Value},
    toml_edit::Item,
};
use shared_text_infrastructure::regex::Regex;
use std::sync::LazyLock;

static VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)$").unwrap()
});

fn hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn digest(item: &Item) -> bool {
    item.as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .is_some_and(|s| hex(s, 64))
}
fn url(item: &Item) -> bool {
    item.as_str()
        .and_then(|s| s.strip_prefix("https://"))
        .is_some_and(|s| {
            !s.contains(['@', '?', '#'])
                && !s.contains(char::is_whitespace)
                && s.split_once('/').is_some_and(|(host, _)| !host.is_empty())
        })
}

fn fields(row: &Item, fail: &mut Vec<String>, name: &str, main: bool) {
    let version = row.field("version");
    if !version.as_str().is_some_and(|s| VERSION.is_match(s)) {
        let suffix = if main {
            " MAJOR.MINOR.PATCH (no ranges/latest; S-69)"
        } else {
            " (S-69)"
        };
        fail.push(format!(
            "contracts.toml: {name}.version {} must be exact SemVer{suffix}",
            version.repr()
        ));
    }
    if !row.field("git_commit").as_str().is_some_and(|s| hex(s, 40)) {
        let article = if main { "a " } else { "" };
        fail.push(format!(
            "contracts.toml: {name}.git_commit must be {article}40-char lowercase hex SHA (S-69)"
        ));
    }
    for key in ["bundle_sha256", "manifest_sha256"] {
        if !digest(row.field(key)) {
            fail.push(format!(
                "contracts.toml: {name}.{key} must match sha256:<64 hex> (S-69)"
            ));
        }
    }
    if !url(row.field("bundle_url")) {
        let suffix = if main {
            " without credentials, query or fragment"
        } else {
            ""
        };
        fail.push(format!(
            "contracts.toml: {name}.bundle_url must be a clean HTTPS URL{suffix} (S-69)"
        ));
    }
}

pub(super) fn check(ctx: &Context<'_>, result: &mut Report) {
    let pin = doc(ctx, "contracts.toml");
    let fail = &mut result.failures;
    if pin.is_none() {
        if let Some(error) = ctx.toml_errors.get("contracts.toml") {
            fail.push(format!("contracts.toml: failed to parse TOML: {error}"));
        }
        return;
    }
    if pin.field("schema_version").as_integer() != Some(1) {
        fail.push("contracts.toml: schema_version must be 1 (S-69)".into());
    }
    let Ok(mode) = ContractMode::declared(pin.get("mode").map(Item::as_str)) else {
        fail.push(format!(
            "contracts.toml: mode {} must be 'workspace' or 'artifact' (S-69)",
            pin.field("mode").repr()
        ));
        return;
    };
    let lock = ctx.repo_files.get(CONTRACTS_LOCK);
    match ContractMode::resolve(Some(mode), lock.is_some()) {
        Err(message) => {
            fail.push(format!("contracts.toml: {message} (S-69)"));
            return;
        }
        Ok(ContractMode::Workspace) => {
            result.notes.push("contracts.toml: mode = workspace".into());
            return;
        }
        Ok(ContractMode::Artifact) => {}
    }
    let contract = pin.field("contract");
    if !contract.is_table_like() {
        fail.push("contracts.toml: mode = 'artifact' requires [contract] table (S-69)".into());
        return;
    }
    fields(contract, fail, "[contract]", true);
    if let Some(upstream) = pin.get("upstream_artifacts") {
        if let Some(items) = upstream.list() {
            for (i, row) in items.into_iter().enumerate() {
                let label = format!("upstream_artifacts[{i}]");
                if !row.is_table_like() {
                    fail.push(format!("contracts.toml: {label} must be a table (S-69)"));
                    continue;
                }
                fields(row, fail, &label, false);
                if let Some(hash) = row.get("contract_bundle_sha256") {
                    if !digest(hash) {
                        fail.push(format!("contracts.toml: {label}.contract_bundle_sha256 must match sha256:<64 hex> (S-69)"));
                    } else if let Some(expected) = contract.field("bundle_sha256").as_str()
                        && Some(expected) != hash.as_str()
                    {
                        fail.push(format!("contracts.toml: {label}.contract_bundle_sha256 disagrees with [contract].bundle_sha256 (diamond digest skew; S-69)"));
                    }
                }
            }
        } else {
            fail.push(
                "contracts.toml: [[upstream_artifacts]] must be a list of tables (S-69)".into(),
            );
        }
    }
    if let Some(raw) = lock {
        let lock = match serde_json::from_str::<Value>(raw) {
            Ok(lock) => lock,
            Err(e) => {
                fail.push(format!("contracts.lock.json: invalid JSON: {e}"));
                return;
            }
        };
        for key in [
            "id",
            "version",
            "git_commit",
            "bundle_url",
            "bundle_sha256",
            "manifest_sha256",
        ] {
            if let Some(value) = contract.get(key)
                && (value.as_str().is_none() || value.as_str() != lock["contract"][key].as_str())
            {
                fail.push(format!("contracts.lock.json: contract.{key} disagrees with .hachi/contracts.toml (S-69)"));
            }
        }
    }
    let id = contract.field("id").as_str().unwrap_or("?");
    let version = contract.field("version");
    let version = version
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| version.repr());
    result
        .notes
        .push(format!("contracts.toml: mode = artifact ({id}@{version})"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Document;

    #[test]
    fn workspace_descriptor_does_not_override_an_artifact_lock() {
        for mode in ["", "mode='workspace'"] {
            let pin = Document::parse(format!("schema_version=1\n{mode}")).unwrap();
            let mut ctx = Context::default();
            ctx.toml.insert("contracts.toml", &pin);
            let mut report = Report::default();
            check(&ctx, &mut report);
            assert!(report.passed());
            assert_eq!(report.notes, ["contracts.toml: mode = workspace"]);
            ctx.repo_files.insert(CONTRACTS_LOCK, "{}");
            let mut report = Report::default();
            check(&ctx, &mut report);
            assert!(report.notes.is_empty());
            assert!(report.failures[0].contains("workspace mode conflicts"));
        }
    }
}
