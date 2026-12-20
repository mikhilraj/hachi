//! Purpose: Implements copied infrastructure clock adapters on top of the locally copied
//! StdWallClock and FixedWallClock primitives, bridging host time into this workspace's
//! own domain ClockPort with zero external package dependencies.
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

use crate::adapters::provider::{FixedWallClock, StdClockError, StdWallClock};
use {{domain_crate}}::{ClockError, ClockPort, Timestamp};

/*
Description: SystemClock is the live host wall-clock infrastructure adapter bridging the
locally copied StdWallClock primitive into this workspace's local domain ClockPort trait
without introducing external third-party dependencies. Confining std::time::SystemTime
observation and exhaustive StdClockError-to-ClockError translation strictly inside this
zero-sized infrastructure struct guarantees pure domain entities and application use
cases across backend, SDK, and runtime targets depend solely on the workspace's pure
domain clock contract, never call operating-system clock APIs directly, and allow
production composition roots to obtain lock-free, zero-allocation UTC Unix epoch
millisecond reads with zero runtime overhead.

Purpose: Live system-clock adapter bridging locally copied StdWallClock into this
workspace's domain ClockPort interface while confining std::time::SystemTime access and
provider error translation strictly within the shared infrastructure crate boundary.

Implements:
ClockPort (workspace domain clock port trait) along with Clone, Copy, Debug, and Default.

Technical Details:
External Service: Host operating-system UTC wall clock via locally copied StdWallClock.
Client Library: Rust standard library (std::time::SystemTime) via crate::adapters::provider.
Serialization: Unsigned 64-bit Unix epoch milliseconds wrapped in domain Timestamp.
Authentication: None - host wall-clock observation requires no credentials.

Integration Approach:
- Wrap the zero-sized copied StdWallClock handle inside SystemClock.
- Delegate now() calls directly with #[inline] forwarding to StdWallClock::now_unix_millis.
- Translate every StdClockError variant exhaustively into the workspace domain ClockError.

Performance Considerations:
Connection pooling: None - zero-sized stateless struct with no open handles or pools.
Timeout: Delegates directly to the host OS wall-clock read via StdWallClock without background polling.
Throughput: Lock-free and zero-allocation per observation.

Error Handling:
- StdClockError::BeforeUnixEpoch mapped to ClockError::BeforeUnixEpoch.
- StdClockError::TimestampOverflow mapped to ClockError::TimestampOverflow.

Fields:
- inner: private zero-sized StdWallClock handle performing host time reads.

Methods:
- new() -> Self: constructs a zero-sized live SystemClock adapter.
- now(&self) -> Result<Timestamp, ClockError>: reads live UTC wall-clock time via ClockPort.

Generics:
None - SystemClock declares no generic type parameters.

Lifetimes:
None - SystemClock is a zero-sized Copy adapter with no lifetime parameters.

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
    Description: Constructs a zero-sized live SystemClock adapter delegating operating-system
    wall-clock reads to the locally copied StdWallClock primitive without allocating heap
    memory, opening handles, or storing mutable state. Marking this constructor const and
    inline allows production composition roots across backend, SDK, and runtime targets to
    wire live UTC clock adapters statically with zero runtime cost.

    Purpose: Constructs a zero-sized live SystemClock adapter delegating to the locally
    copied StdWallClock primitive so composition roots observe host UTC wall-clock time
    with zero external crate dependencies.

    Algorithm:
    Straightforward implementation initializing Self with inner = StdWallClock::new().

    External Operations:
    - Pure in-memory const construction; performs zero operating-system clock reads.

    Data Serialization:
    Constructs a zero-sized native handle in memory without wire or text serialization.

    Validation Steps:
    1. Construct the zero-sized StdWallClock inner handle directly.

    Parameters:
    None - this constructor takes no explicit arguments.

    Returns:
    Self representing the constructed live SystemClock adapter.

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
    Stateless Copy value; safe to construct and share concurrently across threads.

    Technical Standards:
    Uses Rust const fn, #[must_use], and #[inline] with zero external dependencies.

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
    Description: Observes the current host UTC wall-clock instant through the locally copied
    StdWallClock primitive, wraps the returned unsigned millisecond count in the workspace's
    domain Timestamp value object, and maps every provider error exhaustively into domain
    ClockError variants. Isolating this translation at the infrastructure boundary keeps
    domain and application logic panic-free and completely decoupled from std::time.

    Purpose: Observes current UTC system time through the locally copied StdWallClock
    primitive and maps provider failures into this workspace's domain ClockError variants
    at the infrastructure boundary.

    Algorithm:
    1. Call self.inner.now_unix_millis().
    2. Wrap Ok(millis) using Timestamp::from_unix_millis.
    3. Map Err(StdClockError) exhaustively into ClockError variants.

    External Operations:
    - Reads the host operating-system wall clock via StdWallClock::now_unix_millis.

    Data Serialization:
    Wraps native u64 Unix epoch milliseconds directly into domain Timestamp without wire encoding.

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
    Enforces exhaustive error translation with zero panics or external crates.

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
Description: FixedClock is the deterministic atomic test-clock adapter wrapping the locally
copied FixedWallClock primitive and implementing this workspace's local domain ClockPort
trait without any external package dependencies. By storing simulated UTC Unix epoch
milliseconds inside a sequentially consistent atomic 64-bit counter with saturating
monotonic advancement, FixedClock enables unit and integration test suites across backend,
SDK, and runtime workspaces to verify TTL expiries, lease timeouts, retry windows, and
chronological ordering invariants deterministically across concurrent threads without
sleeping, mutating global fixtures, or reading ambient operating-system wall clocks.

Purpose: Deterministic atomic test-clock adapter wrapping locally copied FixedWallClock
and implementing this workspace's local ClockPort trait for repeatable unit and
integration tests without host clock coupling.

Implements:
ClockPort (workspace domain clock port trait) along with Debug.

Technical Details:
External Service: None - pure in-memory atomic simulation adapter for deterministic tests.
Client Library: Locally copied FixedWallClock backed by std::sync::atomic::AtomicU64.
Serialization: Unsigned 64-bit Unix epoch milliseconds converted to/from domain Timestamp.
Authentication: None - in-memory test adapter requires no credentials.

Integration Approach:
- Seed FixedClock with an explicit workspace domain Timestamp at test setup time.
- Advance simulated time explicitly via advance_millis(delta_millis) without sleeping.
- Inject &FixedClock or Arc<FixedClock> wherever ClockPort is expected.

Performance Considerations:
Connection pooling: None - single inline AtomicU64 counter with zero heap allocation.
Timeout: None - lock-free atomic loads and compare-and-exchange updates with no blocking locks.
Throughput: Lock-free concurrent reads; concurrent advance_millis calls may retry their CAS loop under write contention.

Error Handling:
- Saturating arithmetic in FixedWallClock clamps advances cleanly at u64::MAX without errors.

Fields:
- inner: private FixedWallClock holding the simulated atomic unsigned millisecond timestamp.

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
    Description: Constructs a deterministic FixedClock adapter anchored at the exact
    workspace domain Timestamp supplied by the test harness. Reading the starting
    millisecond value via Timestamp::as_unix_millis and seeding the locally copied
    FixedWallClock const constructor ensures deterministic tests initialize isolated clocks
    without allocations, external dependencies, or host wall-clock interaction.

    Purpose: Constructs a deterministic FixedClock adapter anchored at an explicit
    workspace domain Timestamp so test suites simulate monotonic UTC time deterministically
    without reading host operating-system clocks.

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
    Self representing the initialized deterministic FixedClock adapter.

    Side Effects:
    Allocates no heap memory and initializes only the newly returned owned adapter instance.

    Technical Errors:
    - Infallible const in-memory constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: Caller provides a valid domain Timestamp.
    - Post: Subsequent call to now() returns Ok(initial).

    Performance:
    O(1) const initialization with zero heap allocations.

    Thread Safety:
    Returns an owned Send + Sync adapter safe to share across test threads.

    Technical Standards:
    Uses Rust const fn, #[must_use], and #[inline] with zero external crates.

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
    Description: Advances this deterministic FixedClock adapter monotonically forward by the
    supplied unsigned millisecond delta using saturating compare-and-exchange arithmetic in
    the locally copied FixedWallClock primitive, returning the updated workspace domain
    Timestamp. Saturating at u64::MAX guarantees concurrent test threads never observe
    wrap-around or overflow panics during boundary expiry tests.

    Purpose: Advances this deterministic clock adapter monotonically by a millisecond
    offset using saturating atomic arithmetic so concurrent test threads observe consistent
    simulated UTC timestamps without overflow or panics.

    Algorithm:
    Straightforward implementation calling self.inner.advance_millis(delta_millis) and
    wrapping the resulting u64 via Timestamp::from_unix_millis.

    External Operations:
    - Pure in-memory atomic counter increment; performs zero operating-system clock calls.

    Data Serialization:
    Wraps the updated u64 Unix epoch millisecond count in domain Timestamp without wire encoding.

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
    Delegates CAS contention retries to FixedWallClock::advance_millis.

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
    Description: Reads the current simulated UTC millisecond timestamp from the locally
    copied FixedWallClock primitive via sequentially consistent atomic load and wraps it
    inside this workspace's domain Timestamp value object. Returning Ok directly keeps test
    execution fast, deterministic, lock-free, and completely isolated from host system
    clocks across backend, SDK, and runtime suites.

    Purpose: Reads the current simulated UTC millisecond timestamp from the locally copied
    FixedWallClock primitive and converts it into this workspace's local domain Timestamp
    value object cleanly without performing any operating-system clock calls.

    Algorithm:
    Straightforward implementation reading self.inner.now_unix_millis() and wrapping in
    Ok(Timestamp::from_unix_millis(...)).

    External Operations:
    - Pure in-memory atomic counter load; performs zero operating-system clock calls.

    Data Serialization:
    Wraps native u64 Unix epoch milliseconds directly into domain Timestamp without wire encoding.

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
    Uses #[inline] forwarding over FixedWallClock with zero external crates.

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
    fn copied_adapter_implements_workspace_domain_port() {
        let live: &dyn ClockPort = &SystemClock::new();
        assert!(live.now().unwrap().as_unix_millis() > 1_577_836_800_000);

        let fixed = FixedClock::new(Timestamp::from_unix_millis(42_000));
        assert_eq!(fixed.advance_millis(8_000).as_unix_millis(), 50_000);
        assert_eq!(fixed.now().unwrap().as_unix_millis(), 50_000);
    }
}
