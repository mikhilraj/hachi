//! Stable repository paths shared across features.
pub const CONTRACTS_LOCK: &str = "contracts.lock.json";

/// A Rust SDK may isolate host-only dependencies in a nested workspace.
/// Its crates use the SDK's declared modules and layer layouts.
pub const SDK_HOST: &str = "sdk/host";
