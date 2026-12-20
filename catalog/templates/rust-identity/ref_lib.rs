//! Purpose: Exposes the single-owner infrastructure identity facade wrapping the pinned
//! external hachi-identity package behind this workspace's own domain IdFactory port so no
//! other crate imports the external package directly across module boundaries.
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
Purpose: Declares the adapters submodule containing the thin single-owner identity facade
that delegates RFC 9562 UUIDv7, UUIDv4, monotonic ULID, and deterministic sequence ID
generation to the pinned external hachi-identity package without leaking foreign domain
types or external dependency edges upward. Centralizing every external hachi-identity
import strictly inside this owning adapters module enforces Hachi's single-owner firewall
across backend, SDK, and runtime targets while preserving zero-overhead inline forwarding
and clean composition-root wiring across production and test configurations.

Actors:
- Composition Root: instantiates UuidIdFactory, UuidV4IdFactory, or UlidIdFactory for production dependency wiring.
- Test Harness: instantiates SequenceIdFactory to drive deterministic 128-bit IDs in unit and integration tests.
- Application Services: mint 128-bit identifiers solely through the workspace's IdFactory trait.

Message Types:
Synchronous Rust trait call boundary returning raw [u8; 16] payloads directly; no asynchronous actor message envelopes are defined or dispatched by this identity infrastructure crate.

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
pub mod adapters;

pub use adapters::{SequenceIdFactory, UlidIdFactory, UuidIdFactory, UuidV4IdFactory};
