//! Purpose: Groups the copied provider primitives and concrete adapter submodules inside
//! the declared adapters directory so composition roots wire live and deterministic clocks
//! cleanly under strict Hexagonal DDD boundaries.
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
Purpose: Declares the facade submodule implementing this workspace's domain or kernel
clock port directly on top of the locally copied StdWallClock, FixedWallClock, and
FixedSignedWallClock provider primitives. Isolating host wall-clock access and atomic
deterministic test-clock state inside this facade submodule ensures every application
service and domain entity across backend, SDK, and runtime targets observes consistent
UTC millisecond timestamps without touching std::time or taking external dependencies.

External Service:
Type: Host operating-system UTC wall clock and in-memory atomic test clock.
Client Library: Locally copied provider module backed strictly by std::time and std::sync::atomic.
Protocol: In-process synchronous Rust trait calls.
Authentication: None - host wall-clock reads require no credentials.

Implements:
- Workspace ClockPort or shared_kernel_domain::Clock via SystemClock and FixedClock.

Integration Approach:
Delegates directly to zero-sized StdWallClock and atomic FixedWallClock or
FixedSignedWallClock primitives with #[inline] forwarding so release builds compile down
to zero-overhead direct reads.

Contents:
- facade.rs: defines SystemClock and FixedClock implementing the workspace clock port.

Performance Considerations:
- Live reads execute a single OS clock_gettime or vDSO read with zero heap allocation.
- Deterministic test reads execute a single lock-free atomic load instruction.

Error Handling:
- Translates StdClockError variants cleanly into workspace ClockError or saturated kernel policy.

Dependencies:
- crate::adapters::provider: supplies raw host-time and atomic test primitives.
- Workspace domain or shared-kernel-domain clock crate: supplies ClockPort/Clock and Timestamp.

Serialization Strategy:
Native in-process integer representation passing whole u64 or signed i64 Unix epoch milliseconds without text or wire serialization.

Authentication & Security:
Local operating-system wall-clock and in-memory atomic test boundary handling zero credentials, secrets, tokens, or personal user data.

Thread Safety:
Both SystemClock and FixedClock are Send + Sync and safe for concurrent reads across threads.

Related Modules:
- adapters::provider: supplies the low-level copied host-time and atomic primitives.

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

/*
Purpose: Declares the provider submodule copied from the verified hachi-clock release
holding raw StdWallClock, FixedWallClock, FixedSignedWallClock, and StdClockError
host-time primitives. Keeping the copied standard-library primitives separate from the
workspace facade lets backend, SDK, and runtime targets share identical floor-rounded
signed and unsigned epoch conversion semantics while binding cleanly to each workspace's
own domain or shared-kernel Timestamp vocabulary with zero external crates.

External Service:
Type: Host operating-system UTC wall clock via std::time::SystemTime.
Client Library: Rust standard library (std::time, std::sync::atomic) with zero external crates.
Protocol: Direct standard-library system clock and atomic memory operations.
Authentication: None - host wall-clock reads require no credentials.

Implements:
- Inherent low-level provider primitives wrapped solely by adapters::facade.

Integration Approach:
Reads std::time::SystemTime::now() relative to UNIX_EPOCH for live clocks and uses
sequentially consistent AtomicU64/AtomicI64 counters with saturating CAS loops for tests.

Contents:
- provider.rs: defines StdClockError, StdWallClock, FixedWallClock, and FixedSignedWallClock.

Performance Considerations:
- Zero heap allocations and lock-free atomic operations across all methods.
- Const constructors allow zero-cost initialization at composition roots.

Error Handling:
- Surfaces pre-epoch and 64-bit millisecond overflow conditions explicitly via StdClockError.

Dependencies:
- Rust standard library only (std::fmt, std::sync::atomic, std::time).

Serialization Strategy:
Native in-process integer representation exposing whole u64 and floor-rounded signed i64 Unix epoch milliseconds without text or wire serialization.

Authentication & Security:
Local standard-library host clock provider touching zero credentials, network sockets, secrets, or personal user data.

Thread Safety:
All provider types are Send + Sync and safe for concurrent multi-threaded usage.

Related Modules:
- adapters::facade: adapts these raw primitives onto the workspace clock port trait.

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
pub mod provider;

pub use facade::{FixedClock, SystemClock};
