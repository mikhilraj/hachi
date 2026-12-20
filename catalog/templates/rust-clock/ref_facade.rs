//! Purpose: Implements thin single-owner infrastructure clock facades wrapping the pinned
//! external hachi-clock primitives and bridging them cleanly to this workspace's own
//! domain ClockPort without leaking foreign domain types.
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

use hachi_clock::{FixedWallClock, StdClockError, StdWallClock};
use {{domain_crate}}::{ClockError, ClockPort, Timestamp};

/*
Purpose: Live system-clock single-owner facade delegating host wall-clock reads to
hachi_clock::StdWallClock and translating results into this workspace's local domain
Timestamp and ClockError types at the infrastructure boundary.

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
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock {
    inner: StdWallClock,
}

impl SystemClock {
    /*
    Purpose: Constructs a zero-sized live SystemClock single-owner facade delegating
    operating-system wall-clock reads to StdWallClock so composition roots obtain UTC
    wall-clock timestamps cleanly without importing external provider crates directly.

    Returns:
    Self representing the constructed live SystemClock facade.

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
    Purpose: Observes current UTC system time through the wrapped StdWallClock primitive
    and maps provider failures into this workspace's domain ClockError variants cleanly
    at the single-owner infrastructure boundary.

    Returns:
    Result<Timestamp, ClockError> holding the current UTC wall-clock timestamp.

    Errors:
    Returns ClockError::BeforeUnixEpoch or ClockError::TimestampOverflow when host time is out of range.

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
Purpose: Deterministic atomic test-clock facade wrapping the pinned hachi_clock::FixedWallClock
primitive and implementing this workspace's local ClockPort trait for repeatable unit and
integration testing across threads without touching host operating-system time.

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
#[derive(Debug)]
pub struct FixedClock {
    inner: FixedWallClock,
}

impl FixedClock {
    /*
    Purpose: Constructs a deterministic FixedClock facade initialized at an explicit
    workspace domain Timestamp so test suites control simulated UTC time deterministically
    across threads without operating-system clock coupling.

    Parameters:
    - initial: Starting workspace domain Timestamp for simulated clock reads.

    Returns:
    Self representing the initialized deterministic FixedClock facade.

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
    #[must_use]
    #[inline]
    pub const fn new(initial: Timestamp) -> Self {
        Self {
            inner: FixedWallClock::new(initial.as_unix_millis()),
        }
    }

    /*
    Purpose: Advances this deterministic clock facade monotonically by a millisecond offset
    using saturating atomic arithmetic so concurrent test threads observe consistent
    simulated UTC timestamps without overflow or panics.

    Parameters:
    - delta_millis: Millisecond duration added monotonically to this clock.

    Returns:
    Timestamp holding the newly advanced simulated UTC timestamp.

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
    #[inline]
    pub fn advance_millis(&self, delta_millis: u64) -> Timestamp {
        Timestamp::from_unix_millis(self.inner.advance_millis(delta_millis))
    }
}

impl ClockPort for FixedClock {
    /*
    Purpose: Reads the current simulated UTC millisecond timestamp from the pinned
    FixedWallClock primitive and converts it into this workspace's local domain Timestamp
    value object cleanly without performing any operating-system clock calls.

    Returns:
    Result<Timestamp, ClockError> holding the current simulated UTC timestamp.

    Errors:
    Never returns an error in practice; conforms to the ClockPort error signature.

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
