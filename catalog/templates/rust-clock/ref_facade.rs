//! Purpose: Implements thin single-owner infrastructure clock facades wrapping the pinned
//! external hachi-clock primitives and bridging them cleanly to this workspace's own
//! domain ClockPort without leaking foreign domain types.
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

use hachi_clock::{FixedWallClock, StdClockError, StdWallClock};
use {{domain_crate}}::{ClockError, ClockPort, Timestamp};

/*
Description: SystemClock is the thin single-owner live wall-clock infrastructure facade
wrapping the pinned external hachi_clock::StdWallClock primitive and implementing this
workspace's local domain ClockPort trait cleanly. Centralizing the sole external
hachi-clock import inside this zero-sized infrastructure adapter preserves Hachi's
single-owner dependency firewall across backend, SDK, and runtime targets, keeps foreign
domain types and third-party crates strictly out of domain and application layers,
translates every StdClockError variant exhaustively into workspace ClockError outcomes,
and compiles down to zero-overhead inline host wall-clock reads in optimized release builds.

Purpose: Live system-clock single-owner facade delegating host wall-clock reads to
hachi_clock::StdWallClock and translating results into this workspace's local domain
Timestamp and ClockError types at the infrastructure boundary.

Implements:
ClockPort (workspace domain clock port trait) along with Clone, Copy, Debug, and Default.

Technical Details:
External Service: Host operating-system UTC wall clock via pinned hachi-clock package.
Client Library: hachi-clock (StdWallClock, zero transitive third-party dependencies).
Serialization: Unsigned 64-bit Unix epoch milliseconds wrapped in workspace Timestamp.
Authentication: None - host wall-clock reads require no credentials.

Integration Approach:
- Own the sole workspace dependency edge on hachi-clock inside this shared infrastructure crate.
- Delegate now() via #[inline] forwarding to hachi_clock::StdWallClock::now_unix_millis.
- Map StdClockError variants exhaustively into local domain ClockError variants.

Performance Considerations:
Connection pooling: None - zero-sized stateless facade with no open handles or pools.
Timeout: Delegates directly to the host OS wall-clock read via hachi-clock without background polling.
Throughput: Lock-free, zero-allocation, and identical in codegen to direct primitive reads.

Error Handling:
- StdClockError::BeforeUnixEpoch mapped to ClockError::BeforeUnixEpoch.
- StdClockError::TimestampOverflow mapped to ClockError::TimestampOverflow.

Fields:
- inner: private zero-sized hachi_clock::StdWallClock primitive handle.

Methods:
- new() -> Self: constructs a zero-sized live SystemClock single-owner facade.
- now(&self) -> Result<Timestamp, ClockError>: reads live UTC wall-clock time via ClockPort.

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
    Description: Constructs a zero-sized live SystemClock single-owner facade delegating
    operating-system wall-clock reads to the pinned hachi_clock::StdWallClock primitive
    without allocating heap memory, opening handles, or storing mutable state. Marking this
    constructor const and inline lets composition roots across backend, SDK, and runtime
    targets instantiate live clocks statically without importing hachi-clock directly.

    Purpose: Constructs a zero-sized live SystemClock single-owner facade delegating
    operating-system wall-clock reads to StdWallClock so composition roots obtain UTC
    wall-clock timestamps cleanly without importing external provider crates directly.

    Algorithm:
    Straightforward implementation initializing Self with inner = StdWallClock::new().

    External Operations:
    - Pure in-memory const construction; performs zero operating-system clock reads.

    Data Serialization:
    Constructs a zero-sized native facade handle in memory without wire or text serialization.

    Validation Steps:
    1. Construct the zero-sized hachi_clock::StdWallClock inner handle directly.

    Parameters:
    None - this constructor takes no explicit arguments.

    Returns:
    Self representing the constructed live SystemClock facade.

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
    - Post: Returns a valid stateless SystemClock ready to serve ClockPort::now calls.

    Performance:
    O(1) zero-cost const construction with zero allocations.

    Thread Safety:
    Stateless Copy facade; safe to construct and share concurrently across threads.

    Technical Standards:
    Uses Rust const fn, #[must_use], and #[inline] behind a single-owner facade.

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

impl ClockPort for SystemClock {
    /*
    Description: Observes the current host UTC wall-clock instant through the wrapped
    hachi_clock::StdWallClock primitive, wraps the returned unsigned millisecond count in
    this workspace's local domain Timestamp value object, and maps every StdClockError
    variant exhaustively into workspace ClockError variants. Confining this translation to
    the single-owner facade keeps business logic decoupled from external package types.

    Purpose: Observes current UTC system time through the wrapped StdWallClock primitive
    and maps provider failures into this workspace's domain ClockError variants cleanly
    at the single-owner infrastructure boundary.

    Algorithm:
    1. Call self.inner.now_unix_millis().
    2. Wrap Ok(millis) using Timestamp::from_unix_millis.
    3. Map Err(StdClockError) exhaustively into local ClockError variants.

    External Operations:
    - Reads the host operating-system wall clock via hachi_clock::StdWallClock::now_unix_millis.

    Data Serialization:
    Wraps native u64 Unix epoch milliseconds directly into local domain Timestamp without wire encoding.

    Validation Steps:
    1. Rely on StdWallClock range validation for post-epoch u64 bounds.
    2. Translate every StdClockError variant exhaustively with zero catch-all arms.

    Parameters:
    None - takes only the shared &self receiver reference.

    Returns:
    Result<Timestamp, ClockError> holding the current UTC wall-clock timestamp.

    Errors:
    Returns ClockError::BeforeUnixEpoch or ClockError::TimestampOverflow when host time is out of range.

    Side Effects:
    Read-only operating-system wall-clock observation producing zero state mutations.

    Technical Errors:
    - StdClockError::BeforeUnixEpoch: host clock positioned before Unix epoch (mapped to domain).
    - StdClockError::TimestampOverflow: elapsed milliseconds exceeded u64::MAX (mapped to domain).

    Domain Errors:
    - ClockError::BeforeUnixEpoch: returned when host time precedes 1970-01-01T00:00:00Z.
    - ClockError::TimestampOverflow: returned when elapsed milliseconds exceed u64::MAX.

    Retry Handling:
    None - caller decides recovery policy if host clock skew is detected.

    Pre/Post Conditions:
    - Pre: Host operating system provides a readable wall clock.
    - Post: Returns whole UTC milliseconds as Timestamp or an explicit ClockError.

    Performance:
    O(1) inline forwarding over a single OS wall-clock query with zero allocations.

    Thread Safety:
    Stateless &self method; safe for concurrent calls across all threads.

    Technical Standards:
    Enforces single-owner package isolation and exhaustive error translation.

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
    fn now(&self) -> Result<Timestamp, ClockError> {
        self.inner
            .now_unix_millis()
            .map(Timestamp::from_unix_millis)
            .map_err(|err| match err {
                StdClockError::BeforeUnixEpoch => ClockError::BeforeUnixEpoch,
                StdClockError::TimestampOverflow => ClockError::TimestampOverflow,
            })
    }
}

/*
Description: FixedClock is the deterministic atomic test-clock single-owner facade
wrapping the pinned external hachi_clock::FixedWallClock primitive and implementing this
workspace's local domain ClockPort trait. Delegating lock-free atomic reads and saturating
monotonic millisecond updates to hachi-clock behind a thin #[inline] wrapper allows unit
and integration test suites across backend, SDK, and runtime targets to simulate
reproducible UTC timelines, TTL expiries, and lease timeouts across concurrent threads
without sleeping, touching host system clocks, allocating heap memory, or importing
hachi-clock outside this owning infrastructure crate.

Purpose: Deterministic atomic test-clock facade wrapping the pinned hachi_clock::FixedWallClock
primitive and implementing this workspace's local ClockPort trait for repeatable unit and
integration testing across threads without touching host operating-system time.

Implements:
ClockPort (workspace domain clock port trait) along with Debug.

Technical Details:
External Service: None - pure in-memory atomic simulation primitive via hachi-clock.
Client Library: Pinned external hachi-clock package (FixedWallClock over AtomicU64).
Serialization: Unsigned 64-bit Unix epoch milliseconds converted to/from workspace Timestamp.
Authentication: None - in-memory test facade requires no credentials.

Integration Approach:
- Seed FixedClock with an explicit workspace domain Timestamp at test setup time.
- Advance simulated time explicitly via advance_millis(delta_millis) without sleeping.
- Inject &FixedClock or Arc<FixedClock> wherever ClockPort is expected.

Performance Considerations:
Connection pooling: None - single inline AtomicU64 counter with zero heap allocation.
Timeout: None - lock-free atomic loads and compare-and-exchange updates with no blocking locks; concurrent advance_millis calls may retry under write contention.
Throughput: Zero-overhead #[inline] forwarding over lock-free atomic operations.

Error Handling:
- Saturating arithmetic in FixedWallClock clamps advances cleanly at u64::MAX without errors.

Fields:
- inner: private hachi_clock::FixedWallClock holding the simulated atomic millisecond timestamp.

Methods:
- new(Timestamp) -> Self: constructs a deterministic FixedClock anchored at initial.
- advance_millis(&self, u64) -> Timestamp: advances simulated time monotonically.
- now(&self) -> Result<Timestamp, ClockError>: reads the current simulated Timestamp via ClockPort.

Generics:
None - FixedClock declares no generic type parameters.

Lifetimes:
None - FixedClock owns its inner FixedWallClock with no lifetime parameters.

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
    inner: FixedWallClock,
}

impl FixedClock {
    /*
    Description: Constructs a deterministic FixedClock single-owner facade initialized at
    the exact workspace domain Timestamp supplied by the caller. Extracting raw unsigned
    milliseconds via Timestamp::as_unix_millis and seeding hachi_clock::FixedWallClock::new
    in a const constructor gives test suites zero-allocation deterministic clocks without
    exposing hachi-clock types outside the owning infrastructure crate.

    Purpose: Constructs a deterministic FixedClock facade initialized at an explicit
    workspace domain Timestamp so test suites control simulated UTC time deterministically
    across threads without operating-system clock coupling.

    Algorithm:
    Straightforward implementation initializing inner with FixedWallClock::new(initial.as_unix_millis()).

    External Operations:
    - Pure in-memory atomic initialization; performs zero operating-system clock calls.

    Data Serialization:
    Unwraps u64 Unix epoch milliseconds via Timestamp::as_unix_millis in memory without wire encoding.

    Validation Steps:
    1. Extract whole UTC milliseconds from initial via as_unix_millis.
    2. Seed the internal FixedWallClock atomic counter.

    Parameters:
    - initial: Starting workspace domain Timestamp for simulated clock reads.

    Returns:
    Self representing the initialized deterministic FixedClock facade.

    Side Effects:
    Allocates no heap memory and initializes only the newly returned owned facade instance.

    Technical Errors:
    - Infallible const in-memory constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: Caller provides a valid workspace domain Timestamp.
    - Post: Subsequent call to now() returns Ok(initial).

    Performance:
    O(1) const initialization with zero heap allocations.

    Thread Safety:
    Returns an owned Send + Sync facade safe to share across test threads.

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
    pub const fn new(initial: Timestamp) -> Self {
        Self {
            inner: FixedWallClock::new(initial.as_unix_millis()),
        }
    }

    /*
    Description: Advances this deterministic FixedClock single-owner facade monotonically
    forward by the supplied unsigned millisecond delta via hachi_clock::FixedWallClock,
    returning the updated workspace domain Timestamp. Saturating atomic compare-and-exchange
    clamps cleanly at u64::MAX so concurrent test threads never experience wrap-around or
    overflow panics in boundary timeout and lease tests.

    Purpose: Advances this deterministic clock facade monotonically by a millisecond offset
    using saturating atomic arithmetic so concurrent test threads observe consistent
    simulated UTC timestamps without overflow or panics.

    Algorithm:
    Straightforward implementation calling self.inner.advance_millis(delta_millis) and
    wrapping the resulting u64 via Timestamp::from_unix_millis.

    External Operations:
    - Pure in-memory atomic counter increment; performs zero operating-system clock calls.

    Data Serialization:
    Wraps the updated u64 Unix epoch millisecond count in local domain Timestamp without wire encoding.

    Validation Steps:
    1. Advance inner monotonically with saturating addition clamped at u64::MAX.

    Parameters:
    - delta_millis: Millisecond duration added monotonically to this clock.

    Returns:
    Timestamp holding the newly advanced simulated UTC timestamp.

    Side Effects:
    - Atomically advances the internal simulated clock counter forward by delta_millis.

    Technical Errors:
    - Infallible saturating atomic CAS update; no technical failure modes exist.

    Domain Errors:
    None - returns the updated Timestamp directly without error states.

    Retry Handling:
    Delegates CAS contention retries to hachi_clock::FixedWallClock::advance_millis.

    Pre/Post Conditions:
    - Pre: Caller provides a non-negative millisecond duration.
    - Post: Returned Timestamp equals the new clock state and is >= prior Timestamp.

    Performance:
    O(1) uncontended lock-free atomic CAS with zero heap allocations.

    Thread Safety:
    Linearizable SeqCst atomic update; safe for concurrent calls across threads.

    Technical Standards:
    Uses saturating atomic advancement with #[inline] zero-overhead delegation.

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

impl ClockPort for FixedClock {
    /*
    Description: Reads the current simulated UTC millisecond timestamp from the wrapped
    hachi_clock::FixedWallClock primitive using sequentially consistent atomic loading and
    wraps the value inside this workspace's local domain Timestamp. Returning Ok directly
    keeps deterministic test suites lock-free, fast, zero-allocation, and isolated from
    host system clocks across all Rust targets.

    Purpose: Reads the current simulated UTC millisecond timestamp from the pinned
    FixedWallClock primitive and converts it into this workspace's local domain Timestamp
    value object cleanly without performing any operating-system clock calls.

    Algorithm:
    Straightforward implementation reading self.inner.now_unix_millis() and wrapping in
    Ok(Timestamp::from_unix_millis(...)).

    External Operations:
    - Pure in-memory atomic counter load; performs zero operating-system clock calls.

    Data Serialization:
    Wraps native u64 Unix epoch milliseconds directly into local domain Timestamp without wire encoding.

    Validation Steps:
    1. Load the committed atomic counter value and wrap it as Timestamp.

    Parameters:
    None - takes only the shared &self receiver reference.

    Returns:
    Result<Timestamp, ClockError> holding the current simulated UTC timestamp.

    Errors:
    Never returns an error in practice; conforms to the ClockPort error signature.

    Side Effects:
    Read-only atomic counter load producing zero state mutations.

    Technical Errors:
    - Infallible lock-free atomic load; no technical failure modes exist.

    Domain Errors:
    None - always succeeds with Ok(Timestamp) while fulfilling ClockPort's Result signature.

    Retry Handling:
    None - single lock-free atomic load requires no retries.

    Pre/Post Conditions:
    - Pre: FixedClock has been initialized via FixedClock::new.
    - Post: Returns Ok containing the latest committed simulated Timestamp.

    Performance:
    O(1) single atomic load instruction with zero heap allocations.

    Thread Safety:
    Lock-free SeqCst load; safe for concurrent calls from any thread.

    Technical Standards:
    Uses #[inline] forwarding over hachi_clock::FixedWallClock behind single-owner isolation.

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
    fn now(&self) -> Result<Timestamp, ClockError> {
        Ok(Timestamp::from_unix_millis(self.inner.now_unix_millis()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_facade_delegates_to_pinned_clock_primitives() {
        let live: &dyn ClockPort = &SystemClock::new();
        assert!(live.now().unwrap().as_unix_millis() > 1_577_836_800_000);

        let fixed = FixedClock::new(Timestamp::from_unix_millis(10_000));
        assert_eq!(fixed.advance_millis(500).as_unix_millis(), 10_500);
        assert_eq!(fixed.now().unwrap().as_unix_millis(), 10_500);
    }
}
