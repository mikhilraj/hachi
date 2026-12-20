//! Purpose: Implements copied infrastructure clock adapters on top of locally copied
//! StdWallClock and FixedSignedWallClock primitives, reusing the workspace's existing
//! shared_kernel_domain Clock trait and Timestamp(i64) API without duplicating kernel types.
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

use crate::adapters::provider::{FixedSignedWallClock, StdWallClock};
use shared_kernel_domain::{Clock, Timestamp};

/*
Purpose: Live system-clock adapter bridging locally copied StdWallClock directly into the
workspace's existing shared_kernel_domain::Clock port and Timestamp(i64) value object
with zero external package dependencies and exact signed millisecond conversions.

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
    Purpose: Constructs a zero-sized live SystemClock kernel adapter delegating host wall
    clock observation to the locally copied StdWallClock primitive cleanly at the
    infrastructure layer boundary without heap allocation or external dependencies.

    Returns:
    Self representing the constructed live SystemClock kernel adapter.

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

impl Clock for SystemClock {
    /*
    Purpose: Reads the current host UTC wall-clock time via StdWallClock::now_unix_millis_signed
    and constructs the workspace's shared_kernel_domain::Timestamp via its published
    from_unix_millis constructor, preserving signed pre-epoch offsets and saturating only
    if host time exceeds the signed 64-bit millisecond range.

    Returns:
    Timestamp representing the current UTC Unix epoch milliseconds in kernel vocabulary.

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
    fn now(&self) -> Timestamp {
        let millis = self.inner.now_unix_millis_signed().unwrap_or(i64::MAX);
        Timestamp::from_unix_millis(millis)
    }
}

/*
Purpose: Deterministic signed atomic test-clock adapter wrapping locally copied
FixedSignedWallClock and implementing the workspace's existing shared_kernel_domain::Clock
trait so tests preserve both pre-epoch and post-epoch kernel Timestamp values losslessly.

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
    inner: FixedSignedWallClock,
}

impl FixedClock {
    /*
    Purpose: Constructs a deterministic FixedClock kernel adapter anchored at the supplied
    shared_kernel_domain::Timestamp value using its published as_unix_millis accessor so
    test harnesses drive reproducible positive and negative UTC timestamps losslessly.

    Parameters:
    - initial: Starting shared_kernel_domain::Timestamp preserved verbatim as signed milliseconds.

    Returns:
    Self representing the initialized deterministic FixedClock kernel adapter.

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
    pub fn new(initial: Timestamp) -> Self {
        Self {
            inner: FixedSignedWallClock::new(initial.as_unix_millis()),
        }
    }

    /*
    Purpose: Advances this deterministic kernel clock monotonically by a millisecond offset
    using saturating signed atomic arithmetic and returns the updated shared_kernel_domain::Timestamp
    built through Timestamp::from_unix_millis cleanly across epoch boundaries.

    Parameters:
    - delta_millis: Millisecond duration added monotonically to this clock.

    Returns:
    Timestamp representing the updated simulated UTC kernel timestamp.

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

impl Clock for FixedClock {
    /*
    Purpose: Reads the current simulated signed UTC millisecond timestamp from the locally
    copied FixedSignedWallClock primitive and constructs the workspace's canonical
    shared_kernel_domain::Timestamp cleanly without invoking operating-system clock calls.

    Returns:
    Timestamp representing the current simulated UTC kernel timestamp.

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
    fn now(&self) -> Timestamp {
        Timestamp::from_unix_millis(self.inner.now_unix_millis())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_kernel_adapter_reuses_shared_kernel_timestamp() {
        let live: &dyn Clock = &SystemClock::new();
        assert!(live.now().as_unix_millis() > 1_577_836_800_000);

        let fixed = FixedClock::new(Timestamp::from_unix_millis(-1_000));
        assert_eq!(fixed.now(), Timestamp::from_unix_millis(-1_000));
        assert_eq!(fixed.advance_millis(1_500), Timestamp::from_unix_millis(500));
        assert_eq!(fixed.now(), Timestamp::from_unix_millis(500));
    }
}
