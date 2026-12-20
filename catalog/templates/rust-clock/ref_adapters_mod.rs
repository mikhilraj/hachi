//! Purpose: Groups the single-owner infrastructure clock facade submodule inside the
//! declared adapters directory so composition roots wire live and deterministic clocks
//! cleanly while preserving strict Hexagonal DDD boundaries.
//!
//! Stakeholders:
//! Created_on: 20th-Dec-2026
//! Created_by: Rusty
//! Updated_on: 20th-Dec-2026
//! Updated_by: Rusty
//! Reviewed_by: Tyler (Senior Domain Architect)
//! Review_date: N/A
//! Domain_expert: Sonny (Product Owner)
//! Related_tickets: N/A

/*
Purpose: Declares the facade submodule bridging the pinned external hachi-clock primitives
directly onto this workspace's local domain ClockPort or shared_kernel_domain::Clock trait
without exposing external package types or dependency edges across module boundaries.
Keeping every external hachi-clock import strictly inside this single-owner facade
enforces Hachi's single-owner firewall across backend, SDK, and runtime targets, keeps
domain and application crates pure, and compiles down to zero-overhead inline forwarding
in optimized release builds across both production and test harnesses.

External Service:
Type: Host operating-system UTC wall clock and in-memory atomic test clock via hachi-clock.
Client Library: Pinned external hachi-clock root facade crate (zero transitive external deps).
Protocol: In-process synchronous Rust trait calls.
Authentication: None - wall-clock observation requires no credentials.

Implements:
- Workspace ClockPort or shared_kernel_domain::Clock via SystemClock and FixedClock.

Integration Approach:
Wraps hachi_clock::StdWallClock and FixedWallClock or FixedSignedWallClock inside thin
#[inline] facade structs that translate raw milliseconds into workspace Timestamp values.

Contents:
- facade.rs: defines SystemClock and FixedClock implementing the workspace clock port.

Performance Considerations:
- Thin #[inline] delegation compiles down to identical codegen as direct primitive calls.
- Zero heap allocations on construction, live wall-clock reads, and deterministic updates.

Error Handling:
- Translates hachi_clock::StdClockError variants into local ClockError or kernel policy cleanly.

Dependencies:
- hachi-clock (single-owner pinned external workspace dependency).
- Workspace domain or shared-kernel-domain clock crate supplying ClockPort/Clock and Timestamp.

Serialization Strategy:
Native in-process integer representation passing whole u64 or signed i64 Unix epoch milliseconds without text or wire serialization.

Authentication & Security:
Local operating-system wall-clock and in-memory atomic test boundary handling zero credentials, secrets, tokens, or personal user data.

Thread Safety:
Both SystemClock and FixedClock are Send + Sync and safe for concurrent calls across threads.

Related Modules:
- Crate root lib.rs: re-exports SystemClock and FixedClock for composition-root wiring.

Stakeholders:
Created_on: 20th-Dec-2026
Created_by: Rusty
Updated_on: 20th-Dec-2026
Updated_by: Rusty
Reviewed_by: Tyler (Senior Domain Architect)
Review_date: N/A
Domain_expert: Sonny (Product Owner)
Related_tickets: N/A
*/
pub mod facade;

pub use facade::{FixedClock, SystemClock};
