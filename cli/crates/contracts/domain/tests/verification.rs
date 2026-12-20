use contracts_domain::{
    drift::{Observation, Projection},
    policy::{Policy, Selection, select},
    *,
};
use std::collections::BTreeMap;

#[test]
fn resolve_the_declared_projection_before_observing_a_file() {
    let table = BTreeMap::from([("api.rs".into(), "hash".into())]);
    for (path, key, code) in [
        ("../api.rs", "other", "unsafe_generated_path"),
        ("api.rs", "other", "unknown_bundle_file"),
    ] {
        let result = Projection::resolve(path, key, &table, "sdk");
        assert_eq!(result.err().unwrap().code, code);
    }
    let projection = Projection::resolve("./generated/api.rs", "api.rs", &table, "sdk").unwrap();
    assert_eq!(projection.path, std::path::Path::new("generated/api.rs"));
    assert!(projection.check(Observation::Digest("hash".into())).is_ok());
    for (observation, code) in [
        (Observation::Missing, "missing_generated_file"),
        (Observation::OutsideRepository, "unsafe_generated_path"),
        (Observation::Digest("other".into()), "binding_drift"),
        (Observation::Unreadable("unreadable".into()), "io_error"),
    ] {
        assert_eq!(projection.check(observation).unwrap_err().code, code);
    }
}

#[test]
fn lock_replacement_uses_the_previous_lock_as_its_version_floor() {
    let contract = ContractPin {
        id: "api".into(),
        repository: String::new(),
        version: "1.0.0".into(),
        git_commit: "b".repeat(40),
        bundle_url: "https://example.org/api.tar.gz".into(),
        bundle_sha256: format!("sha256:{}", "c".repeat(64)),
        manifest_sha256: format!("sha256:{}", "d".repeat(64)),
    };
    let pin = ContractsPinManifest {
        schema_version: 1,
        mode: ContractMode::Artifact,
        contract: Some(contract.clone()),
        policy: Default::default(),
        compatibility: Default::default(),
        fixtures: Default::default(),
        generated_files: Default::default(),
        upstream_artifacts: Vec::new(),
    };
    let previous = NeutralContractsLock {
        schema_version: 1,
        contract: ContractPin {
            version: "2.0.0".into(),
            ..contract
        },
        compatibility: Default::default(),
        fixtures: Default::default(),
        generated_files: Default::default(),
        upstream_artifacts: Vec::new(),
    };
    let policy = Policy {
        strict_pin: true,
        write_lock: true,
        previous_version: Some("0.9.0"),
        allow_downgrade: false,
    };
    let select_pin = |policy| select(Some(pin.clone()), Some(previous.clone()), policy, |_| true);
    let Selection::Complete(rejected) = select_pin(policy) else {
        panic!("implicit downgrade allowed")
    };
    assert!(!rejected.ok);
    assert_eq!(rejected.findings.len(), 1);
    assert_eq!(rejected.findings[0].code, "unauthorized_downgrade");
    let Selection::Artifact(approved) = select_pin(Policy {
        allow_downgrade: true,
        ..policy
    }) else {
        panic!("explicit downgrade refused")
    };
    assert_eq!(approved.contract.version, "1.0.0");
}

#[test]
fn local_override_requires_a_non_strict_developer_run() {
    for strict in [true, false] {
        for ci in [true, false] {
            assert_eq!(policy::local_override(Some(" "), strict, ci).unwrap(), None);
            let dir = policy::local_override(Some(" demo "), strict, ci);
            if strict || ci {
                assert!(dir.is_err());
            } else {
                assert_eq!(dir.unwrap(), Some(" demo "));
            }
        }
    }
}
