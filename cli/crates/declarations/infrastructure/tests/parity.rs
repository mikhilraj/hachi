//! Portable declaration scenarios from Hachi 2b7cbd2e. The source suites are
//! DeclarationVisibilityTests and DeclRegressionGuardTests in
//! scripts/tests/test_declaration_lexer.py and DeclarationEffectsTests in
//! scripts/test_check_config.py. One duplicate across 1,963 captures is shared.
//! Each row carries snippets, the expected diagnostic multiset and K2/K3 counts.
//! Two comparison guards only asserted K2/K3. They now also ensure the lexer
//! does not infer a generic type from the decorator between two comparisons.
use declarations_infrastructure::{Input, scan};
use shared_serialization_infrastructure::{
    serde_json::{self, Value},
    toml_edit::ImDocument,
};
use std::collections::BTreeMap;

fn read(source: &str) -> impl Iterator<Item = Value> + '_ {
    source
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

fn files(row: &Value) -> impl Iterator<Item = (&str, &str)> + '_ {
    row.as_object()
        .unwrap()
        .iter()
        .map(|(name, source)| (name.as_str(), source.as_str().unwrap()))
}

#[test]
fn declaration_diagnostics_and_checked_sites() {
    let setups = read(include_str!("parity/setup.cases")).collect::<Vec<_>>();
    let mut count = 0;
    for row in read(include_str!("parity/examples.cases")) {
        count += 1;
        let name = format!("examples.cases line {count} ({})", row["origin"]);
        let setup = &setups[row["setup"].as_u64().unwrap() as usize];
        let files = files(setup)
            .chain(files(&row["examples"]))
            .collect::<BTreeMap<_, _>>();
        let docs = files
            .iter()
            .map(|(&path, &source)| {
                (
                    path,
                    ImDocument::parse(source.to_owned())
                        .unwrap_or_else(|e| panic!("{name}: {path}: {e}")),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let registry = &docs["_cross_target/folder-structures/repo.toml"];
        let targets = registry["targets"]
            .as_table()
            .unwrap()
            .iter()
            .filter(|(_, r)| r["status"].as_str() == Some("active"))
            .map(|(id, _)| id.to_owned())
            .collect::<Vec<_>>();
        let input = Input {
            files,
            toml: docs.iter().map(|(&k, v)| (k, v)).collect(),
            targets: &targets,
        };
        let mut report = scan(&input, true);
        report.failures.sort();
        let expected = serde_json::from_value::<Vec<String>>(row["failures"].clone()).unwrap();
        assert_eq!(report.failures, expected, "{name}");
        let [k2, skipped, ctors, no_ctor, members, no_member] =
            serde_json::from_value::<[usize; 6]>(row["counts"].clone()).unwrap();
        let counts = format!(
            "K2: {k2} checked, {skipped} skipped; K3: {ctors} constructor calls checked, {no_ctor} skipped; {members} member accesses checked, {no_member} skipped"
        );
        assert_eq!(report.notes.last(), Some(&counts), "{name}");
    }
    assert_eq!(count, 1962);
}
