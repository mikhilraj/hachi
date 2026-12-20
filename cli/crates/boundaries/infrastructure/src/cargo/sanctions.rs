//! A product may name reviewed, directed application-to-application queries.
//! A path, a comment, or an arbitrary pair of strings never grants an edge.
use boundaries_domain::cargo::Sanctions;
use shared_serialization_infrastructure::toml::{Table, Value};

pub(super) fn is_input(path: &str) -> bool {
    path.split_once('/').is_some_and(|(cfg, rest)| {
        matches!(cfg, ".hachi" | ".code-generation-config")
            && rest.starts_with("product/overrides/rust-backend/")
            && rest.ends_with("/agent-split.toml")
    })
}

pub(super) fn canonical(path: &str) -> bool {
    path.split_once('/')
        .is_some_and(|(_, p)| p == "product/overrides/rust-backend/design-rules/agent-split.toml")
}

pub(super) fn add(source: &str, out: &mut Sanctions, current: bool) -> Result<(), String> {
    let doc = source
        .parse::<Table>()
        .map_err(|e| format!("cannot parse backend edge override: {e}"))?;
    if current && let Some(metadata) = doc.get("metadata") {
        let table = metadata.as_table().ok_or("expected a metadata table")?;
        if let Some(active) = table.get("active")
            && !active
                .as_bool()
                .ok_or("metadata.active must be a boolean")?
        {
            return Ok(());
        }
        if let Some(binds) = table.get("binds") {
            let targets = binds
                .as_array()
                .ok_or("metadata.binds must be a target array")?;
            if targets.iter().any(|v| v.as_str().is_none()) {
                return Err("metadata.binds must contain target names".into());
            }
            if !targets.iter().any(|v| v.as_str() == Some("rust-backend")) {
                return Ok(());
            }
        }
    }
    let Some(section) = doc.get("sanctioned_edges") else {
        return Ok(());
    };
    let rows = section
        .as_table()
        .ok_or("sanctioned_edges must be a table of named queries")?;
    let mut pairs = Sanctions::new();
    for (name, row) in rows {
        if current {
            match row.get("active").and_then(Value::as_bool) {
                Some(true) => (),
                Some(false) => continue,
                None => {
                    return Err(format!(
                        "sanctioned_edges.{name} needs a boolean active flag"
                    ));
                }
            }
        }
        let text = |field: &str| {
            row.get(field)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("sanctioned_edges.{name} needs {field}"))
        };
        let from = text("from")?;
        let to = text("to")?;
        text("reason")?;
        if row.get("read_only").and_then(Value::as_bool) != Some(true)
            || from == to
            || ![from, to].iter().all(|p| {
                p.strip_suffix("-application").is_some_and(|owner| {
                    !owner.starts_with("shared-")
                        && !owner.is_empty()
                        && owner
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                })
            })
        {
            return Err(format!(
                "sanctioned_edges.{name} must be a read-only query between two feature application crates"
            ));
        }
        pairs.insert((from.to_owned(), to.to_owned()));
    }
    out.extend(pairs);
    Ok(())
}
