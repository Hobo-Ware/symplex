//! Which showings get a tuner. Earlier rules win; a repeat later on can rescue a clash.

use std::collections::{HashMap, HashSet};

/// A showing some rule asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct Want {
    pub subscription: u32,
    /// Position of the rule in the priority list, 0 first.
    pub rank: usize,
    /// Identifies the programme across showings.
    pub guid: String,
    pub start: i64,
    pub stop: i64,
    /// The recording window, padding included.
    pub begin: i64,
    pub end: i64,
    /// Ways to receive it: device and device channel.
    pub options: Vec<(u32, String)>,
    /// Already being recorded, so nothing may take its tuner away.
    pub active: bool,
    /// The caller's index of the showing.
    pub showing: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    pub want: Want,
    /// The tuner and channel to use, or nothing when every tuner is taken.
    pub tuner: Option<(u32, String)>,
}

fn fits(accepted: &[Planned], tuners: &HashMap<u32, u32>, want: &Want, device: u32, channel: &str, window: fn(&Want) -> (i64, i64)) -> bool {
    let (begin, end) = window(want);
    let overlapping: Vec<((i64, i64), &str)> = accepted
        .iter()
        .filter_map(|p| p.tuner.as_ref().map(|t| (window(&p.want), t)))
        .filter(|(w, t)| t.0 == device && t.1 != channel && w.0 < end && begin < w.1)
        .map(|(w, t)| (w, t.1.as_str()))
        .collect();
    let limit = tuners.get(&device).copied().unwrap_or(0) as usize;
    std::iter::once(begin).chain(overlapping.iter().map(|o| o.0.0).filter(|t| *t > begin)).all(|at| {
        let busy: HashSet<&str> = overlapping.iter().filter(|o| o.0.0 <= at && at < o.0.1).map(|o| o.1).collect();
        busy.len() < limit
    })
}

fn padded(w: &Want) -> (i64, i64) {
    (w.begin, w.end)
}

fn programme(w: &Want) -> (i64, i64) {
    (w.start, w.stop)
}

/// Two programmes that only collide in their padding are both recorded, with that padding cut back.
fn trim(accepted: &mut [Planned], tuners: &HashMap<u32, u32>, want: &mut Want, device: u32, channel: &str) {
    for i in 0..accepted.len() {
        if fits(accepted, tuners, want, device, channel, padded) {
            return;
        }
        let other = &mut accepted[i];
        if !other.tuner.as_ref().is_some_and(|t| t.0 == device && t.1 != channel) {
            continue;
        }
        let other = &mut other.want;
        if other.begin >= want.end || want.begin >= other.end {
            continue;
        }
        if other.stop <= want.start {
            let at = want.begin.clamp(other.stop, want.start);
            (other.end, want.begin) = (other.end.min(at), want.begin.max(at));
        } else if want.stop <= other.start {
            let at = other.begin.clamp(want.stop, other.start);
            (want.end, other.begin) = (want.end.min(at), other.begin.max(at));
        }
    }
}

/// Ordered by start; each programme appears once.
pub fn plan(mut wants: Vec<Want>, tuners: &HashMap<u32, u32>) -> Vec<Planned> {
    wants.sort_by(|a, b| (!a.active, a.rank, a.start, a.subscription).cmp(&(!b.active, b.rank, b.start, b.subscription)));
    let mut accepted: Vec<Planned> = Vec::new();
    let mut placed = HashSet::new();
    let mut refused: Vec<Want> = Vec::new();
    for want in wants {
        if placed.contains(&want.guid) {
            continue;
        }
        let mut want = want;
        let mut tuner = want.options.iter().find(|(d, c)| want.active || fits(&accepted, tuners, &want, *d, c, padded)).cloned();
        if tuner.is_none() {
            tuner = want.options.iter().find(|(d, c)| fits(&accepted, tuners, &want, *d, c, programme)).cloned();
            if let Some((device, channel)) = &tuner {
                trim(&mut accepted, tuners, &mut want, *device, channel);
            }
        }
        match tuner {
            Some(tuner) => {
                placed.insert(want.guid.clone());
                accepted.push(Planned { want, tuner: Some(tuner) });
            }
            None => refused.push(want),
        }
    }
    for want in refused {
        if placed.insert(want.guid.clone()) {
            accepted.push(Planned { want, tuner: None });
        }
    }
    accepted.sort_by_key(|p| (p.want.start, p.want.rank));
    accepted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(rank: usize, guid: &str, begin: i64, end: i64, channel: &str) -> Want {
        Want { subscription: rank as u32 + 1, rank, guid: guid.into(), start: begin, stop: end, begin, end, options: vec![(1, channel.into())], active: false, showing: 0 }
    }

    fn outcome(wants: Vec<Want>, tuners: u32) -> Vec<(String, bool)> {
        plan(wants, &HashMap::from([(1, tuners)])).into_iter().map(|p| (p.want.guid, p.tuner.is_some())).collect()
    }

    #[test]
    fn padding_gives_way_between_back_to_back_programmes() {
        let padded = |rank, guid: &str, start: i64, channel: &str| Want { begin: start - 10, end: start + 110, stop: start + 100, ..want(rank, guid, start, start, channel) };
        let both = plan(vec![padded(0, "first", 100, "a"), padded(1, "second", 200, "b")], &HashMap::from([(1, 1)]));
        assert!(both.iter().all(|p| p.tuner.is_some()));
        assert_eq!((both[0].want.end, both[1].want.begin), (200, 200));
        let other_way = plan(vec![padded(0, "second", 200, "b"), padded(1, "first", 100, "a")], &HashMap::from([(1, 1)]));
        assert!(other_way.iter().all(|p| p.tuner.is_some()));
        assert_eq!((other_way[0].want.end, other_way[1].want.begin), (200, 200));
    }

    #[test]
    fn priority_decides_a_clash() {
        let wants = vec![want(1, "low", 0, 100, "a"), want(0, "high", 50, 150, "b")];
        assert_eq!(outcome(wants, 1), [("low".into(), false), ("high".into(), true)]);
    }

    #[test]
    fn one_channel_needs_one_tuner_and_back_to_back_is_no_clash() {
        let same = vec![want(0, "x", 0, 110, "a"), want(1, "y", 100, 200, "a")];
        assert!(outcome(same, 1).iter().all(|p| p.1));
        let touching = vec![want(0, "x", 0, 100, "a"), want(1, "y", 100, 200, "b")];
        assert!(outcome(touching, 1).iter().all(|p| p.1));
    }

    #[test]
    fn tuners_are_counted_at_each_moment() {
        let wants = vec![want(0, "x", 0, 50, "a"), want(1, "y", 60, 100, "b"), want(2, "z", 0, 100, "c")];
        assert!(outcome(wants.clone(), 2).iter().all(|p| p.1));
        assert_eq!(outcome(wants, 1).iter().filter(|p| p.1).count(), 2);
    }

    #[test]
    fn a_repeat_rescues_a_clash_and_runs_once() {
        let wants = vec![want(0, "x", 0, 100, "a"), want(1, "y", 0, 100, "b"), want(1, "y", 200, 300, "b"), want(1, "y", 400, 500, "b")];
        let plan = plan(wants, &HashMap::from([(1, 1)]));
        assert_eq!(plan.iter().map(|p| (p.want.guid.as_str(), p.want.begin)).collect::<Vec<_>>(), [("x", 0), ("y", 200)]);
    }

    #[test]
    fn a_running_recording_is_never_displaced() {
        let mut running = want(5, "old", 0, 100, "a");
        running.active = true;
        assert_eq!(outcome(vec![want(0, "new", 10, 90, "b"), running], 1), [("old".into(), true), ("new".into(), false)]);
    }
}
