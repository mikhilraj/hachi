//! Purpose: Groups the single-owner infrastructure identity facade submodule inside the
//! declared adapters directory so composition roots wire live and deterministic identifier
//! factories cleanly while preserving strict Hexagonal DDD boundaries.
//!
//! Stakeholders:
//! Created_on: 20th-Dec-2026
//! Created_by: Rusty
//! Updated_on: N/A
//! Updated_by: N/A
//! Reviewed_by: Tyler (Senior Domain Architect)
//! Review_date: N/A
//! Domain_expert: Sonny (Product Owner)
//! Related_tickets: N/A

/*
Purpose: Declares the facade submodule bridging the pinned external hachi-identity
factories directly onto this workspace's local domain IdFactory or
shared_kernel_domain::IdFactory trait without exposing external package types or
dependency edges across module boundaries. Keeping every external hachi-identity import
strictly inside this single-owner facade enforces Hachi's single-owner firewall across
backend, SDK, and runtime targets, keeps domain and application crates uuid-free, and
compiles down to zero-overhead inline forwarding in optimized release builds across both
production and test harnesses.

External Service:
Type: Host OS CSPRNG entropy, UTC wall clock, and deterministic atomic sequence via hachi-identity.
Client Library: Pinned external hachi-identity root facade crate (encapsulating uuid).
Protocol: In-process synchronous Rust trait calls.
Authentication: None - local identifier generation requires no credentials.

Implements:
- Workspace IdFactory or shared_kernel_domain::IdFactory via UuidIdFactory, UuidV4IdFactory, UlidIdFactory, and SequenceIdFactory.

Integration Approach:
Wraps hachi_identity::{UuidIdFactory, UuidV4IdFactory, UlidIdFactory, SequenceIdFactory}
inside thin #[inline] facade structs implementing this workspace's IdFactory trait.

Contents:
- facade.rs: defines UuidIdFactory, UuidV4IdFactory, UlidIdFactory, and SequenceIdFactory.

Performance Considerations:
- Thin #[inline] delegation compiles down to identical codegen as direct primitive calls.
- Zero heap allocations on construction and every 16-byte identifier mint call.

Error Handling:
- IdFactory::new_id returns [u8; 16] directly without Result; live OS-entropy adapters may panic if host CSPRNG fails in uuid/getrandom or if a monotonic UlidIdFactory exhausts the full 128-bit space.

Dependencies:
- hachi-identity (single-owner pinned external workspace dependency).
- Workspace domain or shared-kernel-domain crate supplying IdFactory.

Serialization Strategy:
Native in-process 128-bit [u8; 16] big-endian byte arrays without wire serialization inside the factory adapter.

Authentication & Security:
Local OS CSPRNG entropy and atomic counter boundary handling zero credentials, secrets, tokens, or personal user data.

Thread Safety:
All exported factories are Send + Sync and safe for concurrent calls across threads.

Related Modules:
- Crate root lib.rs: re-exports all four identity factories for composition-root wiring.

Stakeholders:
Created_on: 20th-Dec-2026
Created_by: Rusty
Updated_on: N/A
Updated_by: N/A
Reviewed_by: Tyler (Senior Domain Architect)
Review_date: N/A
Domain_expert: Sonny (Product Owner)
Related_tickets: N/A
*/
pub mod facade;

pub use facade::{SequenceIdFactory, UlidIdFactory, UuidIdFactory, UuidV4IdFactory};
