//! DEF-137 fixture: one test of each kind the time-budget check tells apart.

pub fn work() {}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    /// Listed in the fixture's override: nothing is reported.
    // time-budget: one call to work
    #[test]
    fn listed_budget() {
        let started = Instant::now();
        super::work();
        assert!(started.elapsed() < Duration::from_millis(50));
    }

    /// Reported: it asserts a time and carries no marker.
    #[test]
    fn unmarked_budget() {
        let started = Instant::now();
        super::work();
        let took = started.elapsed();
        assert!(took < Duration::from_millis(50), "{took:?}");
    }

    /// Reported: marked, and missing from the override's filter.
    // time-budget: two calls to work
    #[test]
    fn marked_but_not_listed() {
        let started = Instant::now();
        super::work();
        super::work();
        assert!(started.elapsed() < Duration::from_millis(50));
    }

    /// Reported: a `no` needs its reason.
    // time-budget: no
    #[test]
    fn bare_no() {
        let started = Instant::now();
        super::work();
        println!("{:?}", started.elapsed());
    }

    /// Not reported: a lower bound, with its reason.
    // time-budget: no, a lower bound: load only lengthens the wait
    #[test]
    fn lower_bound() {
        let started = Instant::now();
        std::thread::sleep(Duration::from_millis(5));
        assert!(started.elapsed() >= Duration::from_millis(5));
    }

    /// Not reported: it measures nothing.
    #[test]
    fn untimed() {
        assert_eq!(1 + 1, 2);
    }
}
