//! Who may use the card. Pure: every change takes the time and returns what happened; `app` acts on it.
use crate::projects::Target;
use dash_types::{Lease, LeaseState, LeaseStatus};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Finished leases remembered, so a project can still read how its lease ended.
const REMEMBERED: usize = 500;
/// The shortest time to live accepted, so a slip of the pen does not end a lease before its first call.
const MIN_TTL_S: u64 = 1;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    lease: Lease,
    /// Free to start by itself: the project allows it, or the user pressed Allow.
    allowed: bool,
    /// Was allowed until the user pressed Stop.
    held: bool,
    name: String,
    /// The profile and its project as they were when the card was given.
    target: Option<Target>,
    /// Last renewal or call by the holder.
    heard: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    holder: Option<Entry>,
    queue: Vec<Entry>,
    past: VecDeque<Lease>,
    /// Numbers handed out; part of each id.
    count: u64,
    /// Presses of Stop.
    stops: u64,
}

pub struct Ask<'a> {
    pub project: &'a str,
    pub profile: &'a str,
    pub ttl_s: u64,
    pub wait: bool,
    pub name: &'a str,
    pub unattended: bool,
}

/// What the user agreed to disturb.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Confirm {
    #[default]
    Nobody,
    /// Only the lease with this id: the one the question named.
    Lease(String),
    Anyone,
}

impl Confirm {
    pub fn covers(&self, h: &Lease) -> bool {
        match self {
            Self::Nobody => false,
            Self::Lease(id) => *id == h.id,
            Self::Anyone => true,
        }
    }
}

/// A lease just granted, to be prepared.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    pub lease: Lease,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Released {
    Unknown,
    /// Was over before.
    AlreadyOver(Lease),
    /// It had the card, so its run ends.
    Holder(Lease),
    Waiting(Lease),
}

pub fn over(s: LeaseStatus) -> bool {
    matches!(
        s,
        LeaseStatus::Refused | LeaseStatus::Released | LeaseStatus::Expired | LeaseStatus::Failed
    )
}

impl Book {
    pub fn holder(&self) -> Option<&Lease> {
        self.holder.as_ref().map(|e| &e.lease)
    }

    fn new_entry(&mut self, a: &Ask, now: f64) -> Entry {
        self.count += 1;
        let lease = Lease {
            id: format!("l{:x}-{}", (now * 1000.0) as u64, self.count),
            project: a.project.into(),
            profile: a.profile.into(),
            status: LeaseStatus::Queued,
            since: now,
            ttl_s: a.ttl_s.max(MIN_TTL_S),
            ..Lease::default()
        };
        Entry {
            lease,
            allowed: a.unattended,
            held: false,
            name: a.name.into(),
            target: None,
            heard: now,
        }
    }

    /// Adds a request to the queue, or returns the lease the project already has for this profile.
    /// Call `next` afterwards. The second value is an implicit lease this one replaced.
    pub fn ask(&mut self, a: &Ask, now: f64) -> (Lease, Option<Lease>) {
        let same = |e: &Entry| e.lease.project == a.project && e.lease.profile == a.profile;
        let holds = self.holder.as_ref().is_some_and(same);
        // Someone who does not want to wait is not given a place in the queue they took earlier.
        let no_wait = !a.wait && !holds && self.taken_by(a.project).is_some();
        if let Some(e) = self
            .holder
            .as_mut()
            .filter(|e| same(e))
            .or(self.queue.iter_mut().find(|e| !no_wait && same(e)))
        {
            // Asked for in earnest now, so it is protected like any other lease.
            e.lease.implicit = false;
            e.lease.ttl_s = a.ttl_s.max(MIN_TTL_S);
            e.hear(now);
            return (e.lease.clone(), None);
        }
        let own_implicit = self
            .holder()
            .is_some_and(|h| h.implicit && h.project == a.project);
        let replaced = if own_implicit {
            self.end(LeaseStatus::Released, "Replaced by a new lease.", now)
        } else {
            None
        };
        let mut e = self.new_entry(a, now);
        if !a.wait
            && let Some(why) = self.taken_by(a.project)
        {
            e.lease.status = LeaseStatus::Refused;
            e.lease.message = why;
            self.remember(e.lease.clone());
            return (e.lease, replaced);
        }
        let lease = e.lease.clone();
        self.queue.push(e);
        self.number();
        (self.find(&lease.id).unwrap_or(lease), replaced)
    }

    /// Who is in the way of a request that will not wait.
    fn taken_by(&self, project: &str) -> Option<String> {
        if let Some(h) = self.holder() {
            let whose = if h.project == project {
                " (your own earlier lease; release it first)"
            } else {
                ""
            };
            return Some(format!(
                "The card is held by project {} with profile {}{whose}.",
                h.project, h.profile
            ));
        }
        self.queue
            .iter()
            .find(|e| e.allowed)
            .map(|e| format!("Project {} is next for the card.", e.lease.project))
    }

    /// Records a request that is refused before it could queue.
    pub fn refuse(&mut self, a: &Ask, why: &str, now: f64) -> Lease {
        let mut lease = self.new_entry(a, now).lease;
        lease.status = LeaseStatus::Refused;
        lease.message = why.into();
        self.remember(lease.clone());
        lease
    }

    /// Hands a free card to the first in line that may have it, passing over those waiting for Allow.
    pub fn next(&mut self, now: f64) -> Option<Grant> {
        if self.holder.is_some() {
            return None;
        }
        for e in self
            .queue
            .iter_mut()
            .filter(|e| !e.allowed && e.lease.status == LeaseStatus::Queued)
        {
            e.lease.status = LeaseStatus::NeedsAllow;
            e.lease.since = now;
            e.lease.message = "Waiting for you to press Allow.".into();
        }
        let at = self.queue.iter().position(|e| e.allowed)?;
        let mut e = self.queue.remove(at);
        e.lease.status = LeaseStatus::Preparing;
        e.lease.since = now;
        e.lease.place = None;
        e.lease.message = String::new();
        e.heard = now;
        let grant = Grant {
            lease: e.lease.clone(),
            name: e.name.clone(),
        };
        self.holder = Some(e);
        self.number();
        Some(grant)
    }

    /// Takes the card at once for a profile set up by hand. Returns the new lease and the one it pushed out.
    pub fn take(
        &mut self,
        project: &str,
        profile: &str,
        ttl_s: u64,
        now: f64,
    ) -> (Lease, Option<Lease>) {
        let pushed = match self.holder() {
            Some(h) if h.project == project => {
                self.end(LeaseStatus::Released, "Replaced by a new setup.", now)
            }
            Some(_) => self.end(
                LeaseStatus::Failed,
                &format!("The user set up {project}/{profile} instead."),
                now,
            ),
            None => None,
        };
        let ask = Ask {
            project,
            profile,
            ttl_s,
            wait: true,
            name: "",
            unattended: true,
        };
        let mut e = self.new_entry(&ask, now);
        e.lease.status = LeaseStatus::Preparing;
        e.lease.implicit = true;
        let lease = e.lease.clone();
        self.holder = Some(e);
        (lease, pushed)
    }

    /// After Stop the user wants the card free: everyone waiting now needs an Allow of their own.
    pub fn hold(&mut self, now: f64) {
        self.stops += 1;
        for e in self.queue.iter_mut().filter(|e| e.allowed) {
            (e.allowed, e.held) = (false, true);
            e.lease.status = LeaseStatus::NeedsAllow;
            e.lease.since = now;
            e.lease.message = "You pressed Stop. Waiting for you to press Allow or Start.".into();
        }
    }

    pub fn stops(&self) -> u64 {
        self.stops
    }

    /// Start: those held by a Stop are free again. Not when Stop was pressed once more since `stops` was read.
    pub fn end_hold(&mut self, stops: u64) {
        if stops != self.stops {
            return;
        }
        for e in self.queue.iter_mut().filter(|e| e.held) {
            e.let_go();
        }
    }

    /// The user's Allow. None for an unknown id; an error in words when it is over or already granted.
    pub fn allow(&mut self, id: &str) -> Option<Result<(), String>> {
        if let Some(e) = self.queue.iter_mut().find(|e| e.lease.id == id) {
            e.let_go();
            return Some(Ok(()));
        }
        let l = self.find(id)?;
        Some(if over(l.status) {
            Err(format!("This lease is already over: {}", said(&l)))
        } else {
            Ok(())
        })
    }

    pub fn deny(&mut self, id: &str, now: f64) -> Option<Result<(), String>> {
        if let Some(at) = self.queue.iter().position(|e| e.lease.id == id) {
            let e = self.queue.remove(at);
            self.close(e, LeaseStatus::Refused, "You refused this request.", now);
            self.number();
            return Some(Ok(()));
        }
        let l = self.find(id)?;
        Some(Err(if over(l.status) {
            format!("This lease is already over: {}", said(&l))
        } else {
            "This lease has already been granted. Press Stop to take the card back.".into()
        }))
    }

    pub fn release(&mut self, id: &str, now: f64) -> Released {
        if self.holder().is_some_and(|h| h.id == id) {
            return self
                .end(LeaseStatus::Released, "", now)
                .map_or(Released::Unknown, Released::Holder);
        }
        if let Some(at) = self.queue.iter().position(|e| e.lease.id == id) {
            let e = self.queue.remove(at);
            let l = self.close(
                e,
                LeaseStatus::Released,
                "Withdrawn before it started.",
                now,
            );
            self.number();
            return Released::Waiting(l);
        }
        self.find(id)
            .map_or(Released::Unknown, Released::AlreadyOver)
    }

    /// None for an unknown id.
    pub fn renew(&mut self, id: &str, now: f64) -> Option<Result<Lease, Lease>> {
        if let Some(e) = self.entry(id) {
            e.hear(now);
            return Some(Ok(e.lease.clone()));
        }
        self.find(id).map(Err)
    }

    /// The holder made a call, or has one in progress.
    pub fn heard(&mut self, at: f64) {
        if let Some(e) = &mut self.holder {
            e.hear(at);
        }
    }

    /// The same for a call that came in on a certain lease. It says nothing about a later one.
    pub fn heard_from(&mut self, lease: &str, at: f64) {
        if self.holder().is_some_and(|h| h.id == lease) {
            self.heard(at);
        }
    }

    /// Preparing succeeded. False when the lease was taken away meanwhile.
    pub fn ready(&mut self, id: &str, now: f64) -> bool {
        let Some(e) = self.holder.as_mut().filter(|e| e.lease.id == id) else {
            return false;
        };
        e.lease.status = LeaseStatus::Active;
        e.lease.since = now;
        e.hear(now);
        true
    }

    pub fn note(&mut self, id: &str, message: &str) {
        if let Some(e) = self.entry(id) {
            e.lease.message = message.into();
        }
    }

    pub fn set_target(&mut self, id: &str, t: &Target) {
        if let Some(e) = self.entry(id) {
            e.target = Some(t.clone());
        }
    }

    /// What the holder was given.
    pub fn target(&self, id: &str) -> Option<Target> {
        let e = self.holder.as_ref().filter(|e| e.lease.id == id)?;
        e.target.clone()
    }

    pub fn set_run(&mut self, id: &str, run: i64) {
        if let Some(e) = self.entry(id) {
            e.lease.run_id = Some(run);
        }
    }

    /// Ends the holder's lease, if there is one.
    pub fn end(&mut self, status: LeaseStatus, why: &str, now: f64) -> Option<Lease> {
        let e = self.holder.take()?;
        Some(self.close(e, status, why, now))
    }

    /// Ends the holder's lease when it is this one.
    pub fn end_if(&mut self, id: &str, status: LeaseStatus, why: &str, now: f64) -> Option<Lease> {
        if self.holder().is_some_and(|h| h.id == id) {
            self.end(status, why, now)
        } else {
            None
        }
    }

    /// The PC's clock was set by so many seconds. The holder's time goes on as if it had not been.
    pub fn clock_moved(&mut self, by: f64, now: f64) {
        let Some(e) = &mut self.holder else { return };
        // It may have been heard after the clock was set and before we noticed.
        e.heard = (e.heard + by).min(now);
        let most = now + e.lease.ttl_s as f64;
        e.lease.expires = e.lease.expires.map(|t| (t + by).min(most));
    }

    /// Ends an active lease that nobody has renewed or used.
    pub fn expire(&mut self, now: f64) -> Option<Lease> {
        let due = self
            .holder()
            .filter(|h| h.status == LeaseStatus::Active)?
            .expires?;
        if now < due {
            return None;
        }
        let ttl = self.holder()?.ttl_s;
        self.end(
            LeaseStatus::Expired,
            &format!("Not renewed and no call for {ttl} s."),
            now,
        )
    }

    /// After a restart of the dashboard. Setting up cannot go on from the middle, so it starts again from the front of
    /// the queue. A holder gets a short while to renew, because it could not while the dashboard was closed.
    pub fn resume(&mut self, now: f64, grace_s: f64) {
        if self
            .holder()
            .is_some_and(|h| h.status == LeaseStatus::Preparing)
            && let Some(mut e) = self.holder.take()
        {
            if e.lease.implicit {
                self.close(
                    e,
                    LeaseStatus::Failed,
                    "The dashboard closed while this was being set up.",
                    now,
                );
            } else {
                e.lease.status = LeaseStatus::Queued;
                e.lease.run_id = None;
                e.allowed = true;
                self.queue.insert(0, e);
            }
        }
        if let Some(e) = &mut self.holder {
            e.heard = e.heard.min(now);
            let l = &mut e.lease;
            let ttl = l.ttl_s as f64;
            let grace = now + grace_s.min(ttl);
            // Never more than its time: the clock may have been set back while the dashboard was closed.
            l.expires = l.expires.map(|t| t.clamp(grace, now + ttl));
        }
        self.number();
    }

    pub fn find(&self, id: &str) -> Option<Lease> {
        let live = self.holder.iter().chain(&self.queue).map(|e| &e.lease);
        live.chain(&self.past).find(|l| l.id == id).cloned()
    }

    pub fn view(&self) -> LeaseState {
        LeaseState {
            holder: self.holder().cloned(),
            queue: self.queue.iter().map(|e| e.lease.clone()).collect(),
        }
    }

    /// Is a lease that somebody asked for holding or waiting for this profile?
    pub fn wanted(&self, project: &str, profile: &str) -> bool {
        self.holder.iter().chain(&self.queue).any(|e| {
            let l = &e.lease;
            !l.implicit && l.project == project && l.profile == profile
        })
    }

    /// Lets the lease that a press of Set up made follow its profile's new name.
    pub fn rename_profile(&mut self, project: &str, from: &str, to: &str) {
        for e in self.holder.iter_mut().chain(&mut self.queue) {
            if e.lease.project == project && e.lease.profile == from {
                e.lease.profile = to.into();
                if let Some(t) = &mut e.target {
                    t.profile.name = to.into();
                }
            }
        }
    }

    fn entry(&mut self, id: &str) -> Option<&mut Entry> {
        self.holder
            .iter_mut()
            .chain(&mut self.queue)
            .find(|e| e.lease.id == id)
    }

    fn close(&mut self, mut e: Entry, status: LeaseStatus, why: &str, now: f64) -> Lease {
        e.lease.status = status;
        e.lease.since = now;
        e.lease.expires = None;
        e.lease.place = None;
        if !why.is_empty() {
            e.lease.message = why.into();
        }
        self.remember(e.lease.clone());
        e.lease
    }

    fn remember(&mut self, l: Lease) {
        self.past.push_back(l);
        while self.past.len() > REMEMBERED {
            self.past.pop_front();
        }
    }

    fn number(&mut self) {
        for (i, e) in self.queue.iter_mut().enumerate() {
            e.lease.place = Some(i as u32 + 1);
        }
    }
}

impl Entry {
    fn let_go(&mut self) {
        (self.allowed, self.held) = (true, false);
        if self.lease.status == LeaseStatus::NeedsAllow {
            self.lease.status = LeaseStatus::Queued;
            self.lease.message = String::new();
        }
    }

    fn hear(&mut self, at: f64) {
        self.heard = self.heard.max(at);
        if self.lease.status == LeaseStatus::Active {
            self.lease.expires = Some(self.heard + self.lease.ttl_s as f64);
        }
    }
}

fn said(l: &Lease) -> String {
    let word = match l.status {
        LeaseStatus::Refused => "refused",
        LeaseStatus::Released => "released",
        LeaseStatus::Expired => "expired",
        _ => "failed",
    };
    if l.message.is_empty() {
        format!("{word}.")
    } else {
        format!("{word}. {}", l.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask<'a>(project: &'a str, unattended: bool, wait: bool) -> Ask<'a> {
        Ask {
            project,
            profile: "p",
            ttl_s: 10,
            wait,
            name: "",
            unattended,
        }
    }

    #[test]
    fn first_come_first_served_and_allow_does_not_block() {
        let mut b = Book::default();
        let (a, _) = b.ask(&ask("a", true, true), 0.0);
        assert_eq!(b.next(0.0).unwrap().lease.id, a.id);
        assert!(b.ready(&a.id, 1.0));
        let (shy, _) = b.ask(&ask("shy", false, true), 2.0);
        let (c, _) = b.ask(&ask("c", true, true), 3.0);
        let (d, _) = b.ask(&ask("d", true, true), 4.0);
        assert_eq!((shy.place, c.place, d.place), (Some(1), Some(2), Some(3)));
        assert!(b.next(5.0).is_none(), "the card is taken");
        assert_eq!(b.find(&shy.id).unwrap().status, LeaseStatus::Queued);
        assert!(matches!(b.release(&a.id, 6.0), Released::Holder(_)));
        assert_eq!(b.next(6.0).unwrap().lease.id, c.id);
        assert_eq!(b.find(&shy.id).unwrap().status, LeaseStatus::NeedsAllow);
        // Allowed while someone else has the card: it waits its turn, ahead of d.
        assert_eq!(b.allow(&shy.id), Some(Ok(())));
        assert!(b.next(7.0).is_none());
        b.release(&c.id, 8.0);
        assert_eq!(b.next(8.0).unwrap().lease.id, shy.id);
        assert_eq!(b.find(&d.id).unwrap().place, Some(1));
        assert!(b.allow(&c.id).unwrap().unwrap_err().contains("released"));
        assert_eq!(b.allow("zz"), None);
    }

    #[test]
    fn a_stop_holds_who_waits_and_only_a_later_start_ends_it() {
        let mut b = Book::default();
        let ids = ["a", "b", "shy"].map(|p| b.ask(&ask(p, p != "shy", true), 0.0).0.id);
        let stops = b.stops();
        b.hold(1.0);
        assert!(b.next(1.0).is_none());
        b.end_hold(stops);
        assert!(b.next(1.0).is_none(), "Stop came after that Start");
        assert_eq!(b.allow(&ids[1]), Some(Ok(())));
        assert_eq!(b.next(2.0).unwrap().lease.id, ids[1]);
        b.release(&ids[1], 3.0);
        assert!(b.next(3.0).is_none());
        b.end_hold(b.stops());
        assert_eq!(b.next(4.0).unwrap().lease.id, ids[0]);
        b.release(&ids[0], 5.0);
        assert!(b.next(5.0).is_none(), "never allowed at all");
    }

    #[test]
    fn asking_again_and_not_waiting() {
        let mut b = Book::default();
        let (a, _) = b.ask(&ask("a", true, true), 0.0);
        assert_eq!(b.ask(&ask("a", true, true), 0.5).0.id, a.id, "still queued");
        b.next(1.0);
        assert_eq!(b.ask(&ask("a", true, false), 2.0).0.id, a.id);
        let (no, _) = b.ask(&ask("b", true, false), 2.0);
        assert_eq!(no.status, LeaseStatus::Refused);
        assert!(no.message.contains("project a"));
        assert!(b.view().queue.is_empty());
        assert_eq!(b.find(&no.id).unwrap().status, LeaseStatus::Refused);
    }

    #[test]
    fn expiry_counts_calls_and_renewals() {
        let mut b = Book::default();
        let (a, _) = b.ask(&ask("a", true, true), 0.0);
        b.next(0.0);
        assert!(
            b.expire(1000.0).is_none(),
            "setting up does not use up the time"
        );
        b.ready(&a.id, 1000.0);
        assert_eq!(b.holder().unwrap().expires, Some(1010.0));
        b.heard(1009.0);
        b.heard(1005.0);
        assert!(b.expire(1015.0).is_none());
        assert_eq!(
            b.renew(&a.id, 1018.0).unwrap().unwrap().expires,
            Some(1028.0)
        );
        assert_eq!(b.expire(1028.0).unwrap().status, LeaseStatus::Expired);
        assert!(b.renew(&a.id, 1029.0).unwrap().is_err());
        assert!(b.renew("zz", 1029.0).is_none());
    }

    #[test]
    fn a_clock_that_is_set_neither_ends_nor_stretches_a_lease() {
        for by in [-86_400.0, 86_400.0] {
            let mut b = Book::default();
            let (a, _) = b.ask(&ask("a", true, true), 100_000.0);
            b.next(100_000.0);
            b.ready(&a.id, 100_000.0);
            // 4 s later by any other clock. In between it was heard once, by the new time.
            let now = 100_004.0 + by;
            b.heard(now - 1.0);
            b.clock_moved(by, now);
            assert!(b.expire(now + 5.0).is_none(), "{by}");
            assert!(b.expire(now + 10.1).is_some(), "{by}");
        }
        // Set back while the dashboard was closed.
        let mut b = Book::default();
        let (a, _) = b.ask(&ask("a", true, true), 100_000.0);
        b.next(100_000.0);
        b.ready(&a.id, 100_000.0);
        b.resume(5000.0, 60.0);
        b.heard(5001.0);
        assert!(b.expire(5011.0).is_some());
    }

    #[test]
    fn a_lease_taken_away_while_preparing_never_becomes_active() {
        let mut b = Book::default();
        let (a, _) = b.ask(&ask("a", true, true), 0.0);
        b.next(0.0);
        b.release(&a.id, 1.0);
        assert!(!b.ready(&a.id, 2.0));
        assert_eq!(b.find(&a.id).unwrap().status, LeaseStatus::Released);
        assert!(matches!(b.release(&a.id, 3.0), Released::AlreadyOver(_)));
        assert_eq!(b.release("zz", 3.0), Released::Unknown);
    }

    #[test]
    fn implicit_leases() {
        let mut b = Book::default();
        let (one, none) = b.take("a", "p", 600, 0.0);
        assert!(one.implicit && none.is_none());
        let (two, pushed) = b.take("a", "q", 600, 1.0);
        assert_eq!(pushed.unwrap().status, LeaseStatus::Released);
        // Asking for the profile it holds gives the same lease, no longer implicit.
        let again = b
            .ask(
                &Ask {
                    profile: "q",
                    ..ask("a", true, true)
                },
                2.0,
            )
            .0;
        assert_eq!((again.id, again.implicit), (two.id, false));
        let (_, pushed) = b.take("b", "p", 600, 3.0);
        let pushed = pushed.unwrap();
        assert_eq!(pushed.status, LeaseStatus::Failed);
        assert!(pushed.message.contains("b/p"));
    }

    #[test]
    fn deny_and_restart() {
        let mut b = Book::default();
        let (a, _) = b.ask(&ask("a", false, true), 0.0);
        b.next(0.0);
        assert_eq!(b.deny(&a.id, 1.0), Some(Ok(())));
        assert_eq!(b.find(&a.id).unwrap().status, LeaseStatus::Refused);
        let (c, _) = b.ask(&ask("c", true, true), 2.0);
        b.next(2.0);
        assert!(b.deny(&c.id, 2.0).unwrap().is_err());
        let text = serde_json::to_string(&b).unwrap();
        let mut b: Book = serde_json::from_str(&text).unwrap();
        b.resume(3.0, 60.0);
        assert_eq!(b.next(3.0).unwrap().lease.id, c.id);
        b.ready(&c.id, 4.0);
        b.resume(500.0, 60.0);
        assert!(b.expire(509.0).is_none());
        assert!(b.expire(510.0).is_some());
    }

    /// Many projects in every order: never two holders, and everyone allowed gets a turn.
    #[test]
    fn any_order_of_events_keeps_one_holder() {
        let mut x: u64 = 7;
        let mut roll = |n: u64| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 33) % n
        };
        let mut b = Book::default();
        let mut ids: Vec<String> = vec![];
        let mut granted = std::collections::BTreeSet::new();
        for t in 0..20_000 {
            let now = f64::from(t);
            // Recent ones, so most events are about leases that are still open.
            let recent = &ids[ids.len().saturating_sub(12)..];
            let id = recent.get(roll(12) as usize).cloned().unwrap_or_default();
            match roll(8) {
                0 | 1 => {
                    let p = format!("p{}", roll(9));
                    ids.push(b.ask(&ask(&p, roll(2) == 0, roll(4) > 0), now).0.id);
                }
                2 => _ = b.release(&id, now),
                3 => _ = b.allow(&id),
                4 => _ = b.ready(&id, now),
                5 => _ = b.renew(&id, now),
                6 => _ = b.expire(now),
                _ => _ = b.deny(&id, now),
            }
            let before = b.holder().map(|l| l.id.clone());
            if let Some(g) = b.next(now) {
                assert_eq!(before, None);
                granted.insert(g.lease.id);
            }
            let v = b.view();
            assert!(
                v.queue
                    .iter()
                    .all(|l| Some(&l.id) != v.holder.as_ref().map(|h| &h.id) && !over(l.status))
            );
            assert!(v.queue.iter().zip(1..).all(|(l, i)| l.place == Some(i)));
        }
        assert!(granted.len() > 100);
    }
}
