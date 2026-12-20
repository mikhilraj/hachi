//! Exercise the actual public DTOs at both boundaries of the domain policy.
use contracts_domain::policy::{Policy, Selection, select};
use contracts_infrastructure::{ContractsPinManifest, NeutralContractsLock};
use shared_serialization_infrastructure::{
    serde_json::{self, json},
    toml,
};

#[test]
fn neutral_mirror_preserves_defaults_and_never_contains_governance() {
    let text = format!(
        r#"
schema_version = 1
mode = "artifact"
[contract]
id = "api"
version = "1.0.0"
git_commit = "{}"
bundle_url = "https://example.org/api.tar.gz"
bundle_sha256 = "sha256:{}"
manifest_sha256 = "sha256:{}"
[policy]
major_migration_note = "consumer only"
allow_downgrade = true
[generated_files]
"client/api.rs" = "api.rs"
"#,
        "a".repeat(40),
        "b".repeat(64),
        "c".repeat(64)
    );
    let pin: ContractsPinManifest = toml::from_str(&text).unwrap();
    let contract = serde_json::to_value(&pin.contract).unwrap();
    let Selection::Artifact(lock) = select(Some(pin.into()), None, Policy::default(), |_| true)
    else {
        panic!("valid pin rejected")
    };
    let mirror = NeutralContractsLock::from(*lock);
    let expected = json!({
        "schema_version":1, "contract":contract, "generated_files":{"client/api.rs":"api.rs"},
        "upstream_artifacts":[],
        "compatibility":{"wire_protocol_version":null,"min_wire_protocol_version":null,"uniffi_api_version":null,"c_abi_version":null,"wasm_runtime_api_version":null},
        "fixtures":{"required_suites":[],"fixtures_sha256":null}
    });
    assert_eq!(serde_json::to_value(&mirror).unwrap(), expected);
    let lock_only: NeutralContractsLock = serde_json::from_value(expected.clone()).unwrap();
    let Selection::Artifact(pin) = select(
        None,
        Some(lock_only.into()),
        Policy {
            strict_pin: true,
            ..Policy::default()
        },
        |_| true,
    ) else {
        panic!("neutral lock rejected")
    };
    assert_eq!(
        serde_json::to_value(NeutralContractsLock::from(*pin)).unwrap(),
        expected
    );
}
