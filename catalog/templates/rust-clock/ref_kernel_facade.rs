//! Purpose: Implements thin single-owner infrastructure clock facades adapting the pinned
//! external hachi-clock primitives directly onto the workspace's existing
//! shared_kernel_domain Clock trait and Timestamp(i64) API without duplicating kernel types.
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

use hachi_clock::{FixedSignedWallClock, StdWallClock};
use shared_kernel_domain::{Clock, Timestamp};

/*
Description: SystemClock is the thin single-owner live wall-clock infrastructure facade
bridging the pinned external hachi_clock::StdWallClock primitive directly onto this
workspace's canonical shared_kernel_domain::Clock port and signed Timestamp(i64) value
object without introducing any duplicate domain crate. Centralizing the sole workspace
hachi-clock dependency edge inside this zero-sized struct enforces Hachi's single-owner
firewall across backend, SDK, and runtime targets while constructing kernel timestamps
strictly through Timestamp::from_unix_millis with exact floor-rounded signed semantics
and zero runtime overhead in optimized release builds.

Purpose: Live system-clock adapter bridging hachi_clock::StdWallClock directly into the
workspace's existing shared_kernel_domain::Clock port and Timestamp(i64) value object
so no second incompatible Timestamp type is introduced across workspace crates.

Implements:
shared_kernel_domain::Clock along with Clone, Copy, Debug, and Default.

Technical Details:
External Service: Host operating-system UTC wall clock via pinned hachi-clock package.
Client Library: hachi-clock (StdWallClock, zero transitive third-party dependencies).
Serialization: Floor-rounded signed 64-bit Unix epoch milliseconds in kernel Timestamp.
Authentication: None - host wall-clock reads require no credentials.

Integration Approach:
- Own the sole workspace dependency edge on hachi-clock inside this shared infrastructure crate.
- Reuse shared_kernel_domain::{Clock, Timestamp} verbatim without generating duplicate types.
- Delegate now() to hachi_clock::StdWallClock::now_unix_millis_signed with #[inline] forwarding.

Performance Considerations:
Connection pooling: None - zero-sized stateless facade with no open handles or pools.
Timeout: Delegates directly to the host OS wall-clock read via hachi-clock without background polling.
Throughput: Lock-free, zero-allocation, and identical in codegen to direct primitive reads.

Error Handling:
- Signed millisecond overflow beyond i64::MAX saturates safely to i64::MAX because shared_kernel_domain::Clock::now is infallible.

Fields:
- inner: private zero-sized hachi_clock::StdWallClock primitive handle.

Methods:
- new() -> Self: constructs a zero-sized live SystemClock kernel facade.
- now(&self) -> Timestamp: reads live UTC wall-clock time as shared_kernel_domain::Timestamp.

Generics:
None - SystemClock declares no generic type parameters.

Lifetimes:
None - SystemClock is a zero-sized Copy facade with no lifetime parameters.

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
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock {
    inner: StdWallClock,
}

impl SystemClock {
    /*
    Description: Constructs a zero-sized live SystemClock single-owner kernel facade
    delegating host wall-clock observation to the pinned hachi_clock::StdWallClock
    primitive without allocating heap memory, opening handles, or storing mutable state.
    Marking this constructor const and inline allows composition roots to wire the shared
    kernel Clock statically without importing hachi-clock anywhere else in the workspace.

    Purpose: Constructs a zero-sized live SystemClock kernel adapter delegating host wall
    clock observation to StdWallClock so composition roots reuse shared_kernel_domain::Clock
    cleanly across the workspace without heap allocation or leaking external types.

    Algorithm:
    Straightforward implementation initializing Self with inner = StdWallClock::new().

    External Operations:
    - Pure in-memory const construction; performs zero operating-system clock reads.

    Data Serialization:
    Constructs a zero-sized native kernel facade handle in memory without wire serialization.

    Validation Steps:
    1. Construct the zero-sized hachi_clock::StdWallClock inner handle directly.

    Parameters:
    None - this constructor takes no explicit arguments.

    Returns:
    Self representing the constructed live SystemClock kernel adapter.

    Side Effects:
    Pure const initialization producing zero heap allocations or state mutations.

    Technical Errors:
    - Infallible zero-sized const constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returns a valid stateless SystemClock ready to serve shared_kernel_domain::Clock::now.

    Performance:
    O(1) zero-cost const construction with zero allocations.

    Thread Safety:
    Stateless Copy facade; safe to construct and share concurrently across threads.

    Technical Standards:
    Uses Rust const fn, #[must_use], and #[inline] behind single-owner isolation.

    Generics:
    None - new declares no generic type parameters.

    Lifetimes:
    None - new introduces no lifetime parameters.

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
    #[must_use]
    #[inline]
    pub const fn new() -> Self {
        Self {
            inner: StdWallClock::new(),
        }
    }
}

impl Clock for SystemClock {
    /*
    Description: Reads the current host UTC wall-clock instant via the pinned
    hachi_clock::StdWallClock::now_unix_millis_signed method and constructs the workspace's
    canonical shared_kernel_domain::Timestamp through Timestamp::from_unix_millis. Pre-epoch
    host timestamps preserve exact floor-rounded negative milliseconds, while extreme
    overflows beyond signed 64-bit millisecond range saturate cleanly to i64::MAX so the
    infallible kernel Clock trait never panics.

    Purpose: Reads the current host UTC wall-clock time via StdWallClock::now_unix_millis_signed
    and constructs the workspace's shared_kernel_domain::Timestamp via its published
    from_unix_millis constructor, preserving signed pre-epoch offsets and saturating only
    if host time exceeds the signed 64-bit millisecond range.

    Algorithm:
    1. Call self.inner.now_unix_millis_signed().
    2. Saturate rare signed 64-bit overflow to i64::MAX via unwrap_or(i64::MAX).
    3. Construct shared_kernel_domain::Timestamp::from_unix_millis(millis).

    External Operations:
    - Reads the host operating-system wall clock via hachi_clock::StdWallClock::now_unix_millis_signed.

    Data Serialization:
    Passes native floor-rounded signed i64 milliseconds directly to Timestamp::from_unix_millis without wire encoding.

    Validation Steps:
    1. Floor-round pre-epoch sub-millisecond instants inside hachi_clock::StdWallClock.
    2. Clamp signed 64-bit range overflow safely to i64::MAX without panicking.

    Parameters:
    None - takes only the shared &self receiver reference.

    Returns:
    Timestamp representing the current UTC Unix epoch milliseconds in kernel vocabulary.

    Side Effects:
    Read-only operating-system wall-clock observation producing zero state mutations.

    Technical Errors:
    - StdClockError::TimestampOverflow is absorbed safely via i64::MAX saturation inside the facade.

    Domain Errors:
    None - shared_kernel_domain::Clock::now is total and infallible.

    Retry Handling:
    None - read-only wall-clock query requires no retry loop.

    Pre/Post Conditions:
    - Pre: Host operating system provides a readable wall clock.
    - Post: Returns a valid shared_kernel_domain::Timestamp without panicking.

    Performance:
    O(1) inline forwarding over a single OS wall-clock query with zero allocations.

    Thread Safety:
    Stateless &self method; safe for concurrent calls across all threads.

    Technical Standards:
    Uses published Timestamp::from_unix_millis API behind single-owner package isolation.

    Generics:
    None - now declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    #[inline]
    fn now(&self) -> Timestamp {
        let millis = self.inner.now_unix_millis_signed().unwrap_or(i64::MAX);
        Timestamp::from_unix_millis(millis)
    }
}

/*
Description: FixedClock is the deterministic signed atomic test-clock single-owner facade
wrapping the pinned external hachi_clock::FixedSignedWallClock primitive and implementing
the workspace's canonical shared_kernel_domain::Clock trait without introducing duplicate
domain types. Using the published Timestamp::as_unix_millis and Timestamp::from_unix_millis
API over a sequentially consistent AtomicI64 counter preserves negative pre-epoch and
positive post-epoch kernel timestamps losslessly and advances simulated time monotonically
across epoch boundaries in concurrent test suites without sleeping, panicking, or leaking
hachi-clock imports outside this owning infrastructure crate.

Purpose: Deterministic signed atomic test-clock adapter wrapping hachi_clock::FixedSignedWallClock
and implementing the workspace's existing shared_kernel_domain::Clock trait so tests
preserve positive and negative kernel Timestamp values losslessly across all crates.

Implements:
shared_kernel_domain::Clock along with Debug.

Technical Details:
External Service: None - pure in-memory signed atomic simulation primitive via hachi-clock.
Client Library: Pinned external hachi-clock package (FixedSignedWallClock over AtomicI64).
Serialization: Signed 64-bit Unix epoch milliseconds converted via Timestamp accessors.
Authentication: None - in-memory test facade requires no credentials.

Integration Approach:
- Seed FixedClock with any shared_kernel_domain::Timestamp including negative pre-epoch values.
- Advance simulated time deterministically via advance_millis(delta_millis).
- Pass &FixedClock directly into application services expecting &dyn shared_kernel_domain::Clock.

Performance Considerations:
Connection pooling: None - single inline AtomicI64 counter with zero heap allocation.
Timeout: None - lock-free atomic loads and compare-and-exchange updates with no blocking locks; concurrent advance_millis calls may retry under write contention.
Throughput: Zero-overhead #[inline] forwarding over lock-free atomic operations.

Error Handling:
- Saturating arithmetic in FixedSignedWallClock clamps advances cleanly at i64::MAX without panicking.

Fields:
- inner: private hachi_clock::FixedSignedWallClock holding the simulated atomic signed millisecond timestamp.

Methods:
- new(Timestamp) -> Self: constructs a deterministic FixedClock anchored at initial.
- advance_millis(&self, u64) -> Timestamp: advances simulated signed time monotonically.
- now(&self) -> Timestamp: reads the current simulated kernel Timestamp via Clock.

Generics:
None - FixedClock declares no generic type parameters.

Lifetimes:
None - FixedClock owns its inner FixedSignedWallClock with no lifetime parameters.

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
#[derive(Debug)]
pub struct FixedClock {
    inner: FixedSignedWallClock,
}

impl FixedClock {
    /*
    Description: Constructs a deterministic FixedClock single-owner kernel facade anchored
    at the exact shared_kernel_domain::Timestamp supplied by the test harness. Reading the
    signed millisecond value via Timestamp::as_unix_millis and seeding
    hachi_clock::FixedSignedWallClock preserves negative pre-epoch and positive post-epoch
    timestamps losslessly without relying on private tuple fields or exposing hachi-clock.

    Purpose: Constructs a deterministic FixedClock kernel adapter anchored at the supplied
    shared_kernel_domain::Timestamp value using its published as_unix_millis accessor so
    test harnesses drive reproducible positive and negative UTC timestamps losslessly.

    Algorithm:
    Straightforward implementation seeding FixedSignedWallClock::new(initial.as_unix_millis()).

    External Operations:
    - Pure in-memory atomic initialization; performs zero operating-system clock calls.

    Data Serialization:
    Extracts signed i64 Unix epoch milliseconds via Timestamp::as_unix_millis in memory without wire encoding.

    Validation Steps:
    1. Read exact signed milliseconds from initial via as_unix_millis.
    2. Seed the internal FixedSignedWallClock atomic counter.

    Parameters:
    - initial: Starting shared_kernel_domain::Timestamp preserved verbatim as signed milliseconds.

    Returns:
    Self representing the initialized deterministic FixedClock kernel adapter.

    Side Effects:
    Allocates no heap memory and initializes only the newly returned owned facade instance.

    Technical Errors:
    - Infallible in-memory constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: Caller provides any valid shared_kernel_domain::Timestamp.
    - Post: Subsequent call to now() returns initial verbatim.

    Performance:
    O(1) stack initialization with zero heap allocations.

    Thread Safety:
    Returns an owned Send + Sync facade safe to share across test threads.

    Technical Standards:
    Uses published Timestamp::as_unix_millis accessor behind single-owner isolation.

    Generics:
    None - new declares no generic type parameters.

    Lifetimes:
    None - new introduces no lifetime parameters.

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
    #[must_use]
    #[inline]
    pub fn new(initial: Timestamp) -> Self {
        Self {
            inner: FixedSignedWallClock::new(initial.as_unix_millis()),
        }
    }

    /*
    Description: Advances this deterministic single-owner kernel clock facade monotonically
    forward by an unsigned millisecond offset using saturating signed compare-and-exchange
    arithmetic in hachi_clock::FixedSignedWallClock, returning the newly constructed
    shared_kernel_domain::Timestamp. Pre-epoch negative timestamps cross zero into positive
    post-epoch timestamps seamlessly and clamp cleanly at i64::MAX without overflow panics.

    Purpose: Advances this deterministic kernel clock monotonically by a millisecond offset
    using saturating signed atomic arithmetic and returns the updated shared_kernel_domain::Timestamp
    built through Timestamp::from_unix_millis cleanly across epoch boundaries.

    Algorithm:
    Straightforward implementation calling self.inner.advance_millis(delta_millis) and
    wrapping the resulting i64 via Timestamp::from_unix_millis.

    External Operations:
    - Pure in-memory signed atomic counter increment; performs zero operating-system clock calls.

    Data Serialization:
    Wraps the updated signed i64 millisecond count in shared_kernel_domain::Timestamp without wire encoding.

    Validation Steps:
    1. Advance inner monotonically with saturating signed arithmetic clamped at i64::MAX.

    Parameters:
    - delta_millis: Millisecond duration added monotonically to this clock.

    Returns:
    Timestamp representing the updated simulated UTC kernel timestamp.

    Side Effects:
    - Atomically advances the internal simulated signed clock counter forward by delta_millis.

    Technical Errors:
    - Infallible saturating atomic CAS update; no technical failure modes exist.

    Domain Errors:
    None - returns the updated kernel Timestamp directly without error states.

    Retry Handling:
    Delegates CAS contention retries to hachi_clock::FixedSignedWallClock::advance_millis.

    Pre/Post Conditions:
    - Pre: Caller provides an unsigned millisecond delta.
    - Post: Returned Timestamp equals the new clock state and is >= prior Timestamp.

    Performance:
    O(1) uncontended lock-free atomic CAS with zero heap allocations.

    Thread Safety:
    Linearizable SeqCst atomic update; safe for concurrent calls across threads.

    Technical Standards:
    Uses published Timestamp::from_unix_millis API behind single-owner package isolation.

    Generics:
    None - advance_millis declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    #[inline]
    pub fn advance_millis(&self, delta_millis: u64) -> Timestamp {
        Timestamp::from_unix_millis(self.inner.advance_millis(delta_millis))
    }
}

impl Clock for FixedClock {
    /*
    Description: Reads the current simulated signed UTC millisecond timestamp from the
    pinned hachi_clock::FixedSignedWallClock primitive using sequentially consistent atomic
    loading and wraps it via Timestamp::from_unix_millis into the workspace's canonical
    shared_kernel_domain::Timestamp. Preserving signed pre-epoch values directly keeps
    kernel unit and integration tests deterministic, lock-free, and independent of host time.

    Purpose: Reads the current simulated signed UTC millisecond timestamp from the pinned
    FixedSignedWallClock primitive and constructs the workspace's canonical
    shared_kernel_domain::Timestamp cleanly without invoking operating-system clock calls.

    Algorithm:
    Straightforward implementation reading self.inner.now_unix_millis() and returning
    Timestamp::from_unix_millis(...).

    External Operations:
    - Pure in-memory signed atomic counter load; performs zero operating-system clock calls.

    Data Serialization:
    Wraps native signed i64 Unix epoch milliseconds directly into kernel Timestamp without wire encoding.

    Validation Steps:
    1. Load the committed signed atomic counter value and wrap it as Timestamp.

    Parameters:
    None - takes only the shared &self receiver reference.

    Returns:
    Timestamp representing the current simulated UTC kernel timestamp.

    Side Effects:
    Read-only atomic counter load producing zero state mutations.

    Technical Errors:
    - Infallible lock-free atomic load; no technical failure modes exist.

    Domain Errors:
    None - shared_kernel_domain::Clock::now is total and infallible.

    Retry Handling:
    None - single lock-free atomic load requires no retries.

    Pre/Post Conditions:
    - Pre: FixedClock has been initialized via FixedClock::new.
    - Post: Returns the latest committed simulated shared_kernel_domain::Timestamp.

    Performance:
    O(1) single atomic load instruction with zero heap allocations.

    Thread Safety:
    Lock-free SeqCst load; safe for concurrent calls from any thread.

    Technical Standards:
    Uses published Timestamp::from_unix_millis API behind single-owner package isolation.

    Generics:
    None - now declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    #[inline]
    fn now(&self) -> Timestamp {
        Timestamp::from_unix_millis(self.inner.now_unix_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_facade_reuses_existing_shared_kernel_timestamp() {
        let live: &dyn Clock = &SystemClock::new();
        assert!(live.now().as_unix_millis() > 1_577_836_800_000);

        let fixed = FixedClock::new(Timestamp::from_unix_millis(-1_000));
        assert_eq!(fixed.now(), Timestamp::from_unix_millis(-1_000));
        assert_eq!(fixed.advance_millis(1_500), Timestamp::from_unix_millis(500));
        assert_eq!(fixed.now(), Timestamp::from_unix_millis(500));
    }
}
