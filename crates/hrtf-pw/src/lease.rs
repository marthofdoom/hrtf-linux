//! Leases and idle-exit policy (D-050). Pure logic, no PipeWire: the control socket
//! counts open `lease` connections, the 1 s monitor tick feeds `IdleTracker`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// Default grace period, seconds.
pub const DEFAULT_GRACE_S: f64 = 5.0;
/// Upper bound on simultaneous leases (one thread each); more are refused.
pub const MAX_LEASES: u32 = 64;

/// Why a lease was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// `MAX_LEASES` already held.
    TooMany,
    /// The node is exiting (idle expiry, signal, or lost PipeWire connection).
    Exiting,
}

const CLOSED: u32 = 1 << 31;

/// Number of live lease connections (non-RT only) plus a "closed" bit: once the node has
/// decided to exit no new lease is granted, so a lease can never be acknowledged by a
/// node that is about to disappear (D-061). `close_if_idle` and `acquire` race on one
/// atomic, so "0 leases, now closed" is a single decision.
#[derive(Debug, Default)]
pub struct Leases(AtomicU32);

impl Leases {
    pub fn count(&self) -> u32 {
        self.0.load(Ordering::SeqCst) & !CLOSED
    }
    pub fn is_closed(&self) -> bool {
        self.0.load(Ordering::SeqCst) & CLOSED != 0
    }
    /// Take a lease; refused when `MAX_LEASES` are held or the node is exiting.
    pub fn acquire(self: &std::sync::Arc<Self>) -> Result<LeaseGuard, Refused> {
        let mut cur = self.0.load(Ordering::SeqCst);
        loop {
            if cur & CLOSED != 0 {
                return Err(Refused::Exiting);
            }
            if cur >= MAX_LEASES {
                return Err(Refused::TooMany);
            }
            match self
                .0
                .compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return Ok(LeaseGuard(std::sync::Arc::clone(self))),
                Err(v) => cur = v,
            }
        }
    }
    /// Idle expiry: close for good iff no lease is held right now. False = a lease
    /// arrived first (the node must stay).
    pub fn close_if_idle(&self) -> bool {
        let mut cur = self.0.load(Ordering::SeqCst);
        loop {
            if cur & !CLOSED != 0 {
                return false;
            }
            match self
                .0
                .compare_exchange(cur, cur | CLOSED, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return true,
                Err(v) => cur = v,
            }
        }
    }
    /// Signal / lost connection: refuse new leases regardless of the held ones.
    pub fn close(&self) {
        self.0.fetch_or(CLOSED, Ordering::SeqCst);
    }
}

/// Releases its lease when dropped (connection closed, thread ended).
pub struct LeaseGuard(std::sync::Arc<Leases>);
impl Drop for LeaseGuard {
    fn drop(&mut self) {
        self.0 .0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Parse `--exit-when-idle` / `--exit-when-idle=SECS`: `Some(None)` = flag without
/// value, `Some(Some(g))` = with grace, `None` = not this flag.
pub fn parse_flag(arg: &str) -> Result<Option<Option<f64>>, String> {
    if arg == "--exit-when-idle" {
        return Ok(Some(None));
    }
    let Some(v) = arg.strip_prefix("--exit-when-idle=") else {
        return Ok(None);
    };
    let g: f64 = v
        .parse()
        .map_err(|_| format!("{arg}: grace must be seconds"))?;
    check_grace(g)?;
    Ok(Some(Some(g)))
}

pub fn check_grace(g: f64) -> Result<(), String> {
    if g.is_finite() && (0.5..=3600.0).contains(&g) {
        Ok(())
    } else {
        Err(format!("idle grace {g} s must be in 0.5..=3600"))
    }
}

/// Hard ceiling: with zero leases but a stream still linked to the capture node, the node
/// stays at most this long, then exits anyway (D-090).
pub const LINKED_CEILING: Duration = Duration::from_secs(600);

/// Outcome of one idle tick.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Verdict {
    Stay,
    /// Zero leases and no linked inputs for one grace.
    IdleExit,
    /// Zero leases for `LINKED_CEILING` while inputs are still linked: exit anyway.
    CeilingExit,
}

/// Idle-exit rule (D-050, revised D-060, D-090): the node exits when it has had zero
/// leases AND no stream linked to its capture ports continuously for one `grace` period.
/// Nothing else counts: RT cycles tick whether or not anything feeds the sink. A linked
/// input without a lease (the game's launcher lost the lease, or a `dont-move` stream
/// that would stay silent when the node vanishes) defers the exit, up to `LINKED_CEILING`
/// of lease-less time.
#[derive(Debug)]
pub struct IdleTracker {
    grace: Duration,
    ceiling: Duration,
    /// Since when there has been no lease.
    no_lease_since: Option<Duration>,
    /// Since when there has been neither a lease nor a linked input.
    free_since: Option<Duration>,
}

impl IdleTracker {
    pub fn new(grace_s: f64) -> Self {
        Self::with_ceiling(grace_s, LINKED_CEILING)
    }

    pub fn with_ceiling(grace_s: f64, ceiling: Duration) -> Self {
        IdleTracker {
            grace: Duration::from_secs_f64(grace_s),
            ceiling,
            no_lease_since: None,
            free_since: None,
        }
    }

    /// `now`: monotonic time since node start; `linked`: a foreign stream is linked to the
    /// capture node's input ports.
    pub fn tick(&mut self, now: Duration, leases: u32, linked: bool) -> Verdict {
        if leases > 0 {
            self.no_lease_since = None;
            self.free_since = None;
            return Verdict::Stay;
        }
        let nl = *self.no_lease_since.get_or_insert(now);
        if linked {
            self.free_since = None;
            if now.saturating_sub(nl) >= self.ceiling {
                return Verdict::CeilingExit;
            }
            return Verdict::Stay;
        }
        let fr = *self.free_since.get_or_insert(now);
        if now.saturating_sub(fr) >= self.grace {
            Verdict::IdleExit
        } else {
            Verdict::Stay
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn s(x: f64) -> Duration {
        Duration::from_secs_f64(x)
    }

    #[test]
    fn lease_count_and_cap() {
        let l = Arc::new(Leases::default());
        let a = l.acquire().unwrap();
        let b = l.acquire().unwrap();
        assert_eq!(l.count(), 2);
        drop(a);
        assert_eq!(l.count(), 1);
        let rest: Vec<_> = (0..MAX_LEASES - 1).map(|_| l.acquire().unwrap()).collect();
        assert_eq!(l.acquire().err(), Some(Refused::TooMany));
        drop(rest);
        drop(b);
        assert_eq!(l.count(), 0);
    }

    #[test]
    fn flag_parsing() {
        assert_eq!(parse_flag("--exit-when-idle"), Ok(Some(None)));
        assert_eq!(parse_flag("--exit-when-idle=2.5"), Ok(Some(Some(2.5))));
        assert_eq!(parse_flag("--name"), Ok(None));
        assert!(parse_flag("--exit-when-idle=x").is_err());
        assert!(parse_flag("--exit-when-idle=0").is_err());
    }

    #[test]
    fn idle_exits_after_one_grace() {
        let mut t = IdleTracker::new(5.0);
        assert_eq!(t.tick(s(1.0), 0, false), Verdict::Stay);
        assert_eq!(t.tick(s(5.9), 0, false), Verdict::Stay);
        assert_eq!(t.tick(s(6.0), 0, false), Verdict::IdleExit);
    }

    #[test]
    fn leases_keep_it_alive_indefinitely() {
        let mut t = IdleTracker::new(5.0);
        for i in 0..100 {
            assert_eq!(t.tick(s(i as f64 * 10.0), 1, false), Verdict::Stay);
        }
    }

    #[test]
    fn closed_node_refuses_leases_and_close_is_atomic_with_idle() {
        let l = Arc::new(Leases::default());
        let g = l.acquire().unwrap();
        assert!(!l.close_if_idle(), "a held lease blocks the idle close");
        assert!(!l.is_closed());
        drop(g);
        assert!(l.close_if_idle());
        assert!(l.is_closed());
        assert_eq!(l.acquire().err(), Some(Refused::Exiting));
        assert_eq!(l.count(), 0);
        // forced close (signal / lost connection) with a lease held
        let l = Arc::new(Leases::default());
        let g = l.acquire().unwrap();
        l.close();
        assert_eq!(l.count(), 1);
        assert_eq!(l.acquire().err(), Some(Refused::Exiting));
        drop(g);
        assert_eq!(l.count(), 0);
    }

    #[test]
    fn lease_resets_the_clock() {
        let mut t = IdleTracker::new(5.0);
        assert_eq!(t.tick(s(0.0), 0, false), Verdict::Stay);
        assert_eq!(t.tick(s(4.0), 1, false), Verdict::Stay);
        assert_eq!(t.tick(s(8.0), 0, false), Verdict::Stay); // idle restarts at 8
        assert_eq!(t.tick(s(12.9), 0, false), Verdict::Stay);
        assert_eq!(t.tick(s(13.0), 0, false), Verdict::IdleExit);
    }

    #[test]
    fn linked_input_defers_exit_one_grace_after_unlink_and_has_a_ceiling() {
        let mut t = IdleTracker::new(5.0);
        // leases gone, stream still linked: stays far beyond the grace
        assert_eq!(t.tick(s(0.0), 1, true), Verdict::Stay);
        for i in 1..60 {
            assert_eq!(t.tick(s(i as f64 * 5.0), 0, true), Verdict::Stay);
        }
        // stream unlinks at 300: one full grace later the node exits
        assert_eq!(t.tick(s(300.0), 0, false), Verdict::Stay);
        assert_eq!(t.tick(s(304.9), 0, false), Verdict::Stay);
        assert_eq!(t.tick(s(305.0), 0, false), Verdict::IdleExit);
        // a link that never goes away: hard ceiling (lease-less time)
        let mut t = IdleTracker::new(5.0);
        assert_eq!(t.tick(s(10.0), 0, true), Verdict::Stay);
        assert_eq!(t.tick(s(609.0), 0, true), Verdict::Stay);
        assert_eq!(t.tick(s(610.0), 0, true), Verdict::CeilingExit);
        // a lease resets the ceiling clock
        let mut t = IdleTracker::new(5.0);
        assert_eq!(t.tick(s(0.0), 0, true), Verdict::Stay);
        assert_eq!(t.tick(s(500.0), 1, true), Verdict::Stay);
        assert_eq!(t.tick(s(700.0), 0, true), Verdict::Stay);
        assert_eq!(t.tick(s(1299.0), 0, true), Verdict::Stay);
        assert_eq!(t.tick(s(1300.0), 0, true), Verdict::CeilingExit);
    }
}
