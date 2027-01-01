//! Sound prints after Haitsma and Kalker, and the stretches two of them share.

use rustc_hash::FxHashMap;
use std::f32::consts::PI;

pub const RATE: u32 = 5512;
const FRAME: usize = 2048;
const HOP: usize = 256;
const BANDS: usize = 33;
/// The band range Haitsma and Kalker found to survive lossy coding.
const LOW_HZ: f32 = 300.0;
const HIGH_HZ: f32 = 2000.0;
/// -84 dBFS: under this a frame is silence, which two files share without having anything in common.
const SILENCE: f32 = 6e-5;
/// A frame with fewer bands than this within 40 dB of its loudest is a bare tone; the bits of the rest are noise.
const FEWEST_BANDS: usize = 8;

const SMOOTH: usize = frames(1.0);
/// Mean share of differing bits under which two moments count as the same sound; unrelated sound gives 0.5.
const ALIKE: f32 = 0.30;
const GAP: usize = frames(3.0);
pub const SHORTEST: f64 = 15.0;
/// Codes found in more places than this say nothing about where two files line up.
const COMMON: usize = 16;
const FEWEST_VOTES: u32 = 5;
const OFFSETS_TRIED: usize = 8;
/// Below this difference from itself a little later, a stretch is a tone, a hum or a short loop.
const REPEATS: f32 = 0.2;
const REPEAT_LAGS: [usize; 6] = [frames(0.5), frames(1.0), frames(2.0), frames(3.0), frames(5.0), frames(10.0)];

const fn frames(seconds: f64) -> usize {
    (seconds * RATE as f64 / HOP as f64) as usize
}

/// The time in the middle of a frame.
fn seconds(frame: usize) -> f64 {
    (frame * HOP + FRAME / 2) as f64 / f64::from(RATE)
}

pub struct Print {
    codes: Vec<u32>,
    loud: Vec<bool>,
}

struct Fourier {
    window: Vec<f32>,
    turns: Vec<(f32, f32)>,
}

impl Fourier {
    fn new() -> Fourier {
        let window = (0..FRAME).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / FRAME as f32).cos()).collect();
        let turns = (0..FRAME / 2).map(|i| (-2.0 * PI * i as f32 / FRAME as f32).sin_cos()).map(|(s, c)| (c, s)).collect();
        Fourier { window, turns }
    }

    fn power(&self, samples: &[f32], re: &mut [f32], im: &mut [f32]) {
        let bits = FRAME.trailing_zeros();
        for (i, (sample, shape)) in samples.iter().zip(&self.window).enumerate() {
            let at = i.reverse_bits() >> (usize::BITS - bits);
            re[at] = sample * shape;
            im[at] = 0.0;
        }
        let mut half = 1;
        while half < FRAME {
            let stride = FRAME / (2 * half);
            for start in (0..FRAME).step_by(2 * half) {
                for k in 0..half {
                    let (c, s) = self.turns[k * stride];
                    let (low, high) = (start + k, start + k + half);
                    let (x, y) = (re[high] * c - im[high] * s, re[high] * s + im[high] * c);
                    (re[high], im[high]) = (re[low] - x, im[low] - y);
                    (re[low], im[low]) = (re[low] + x, im[low] + y);
                }
            }
            half *= 2;
        }
        for i in 0..FRAME / 2 {
            re[i] = re[i] * re[i] + im[i] * im[i];
        }
    }
}

fn band_edges() -> Vec<usize> {
    let bin = |hz: f32| (hz * FRAME as f32 / RATE as f32).round() as usize;
    (0..=BANDS).map(|i| bin(LOW_HZ * (HIGH_HZ / LOW_HZ).powf(i as f32 / BANDS as f32))).collect()
}

pub fn print(samples: &[f32]) -> Print {
    let count = samples.len().checked_sub(FRAME).map_or(0, |rest| rest / HOP + 1);
    let (fourier, edges) = (Fourier::new(), band_edges());
    let (mut re, mut im) = (vec![0.0f32; FRAME], vec![0.0f32; FRAME]);
    let mut before = [0.0f32; BANDS];
    let mut out = Print { codes: Vec::with_capacity(count), loud: Vec::with_capacity(count) };
    for n in 0..count {
        let piece = &samples[n * HOP..n * HOP + FRAME];
        let volume = (piece.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt();
        fourier.power(piece, &mut re, &mut im);
        let mut energy = [0.0f32; BANDS];
        for (band, pair) in energy.iter_mut().zip(edges.windows(2)) {
            *band = re[pair[0]..pair[1].max(pair[0] + 1)].iter().sum();
        }
        let code = (0..BANDS - 1).fold(0u32, |code, m| {
            let rise = (energy[m] - energy[m + 1]) - (before[m] - before[m + 1]);
            code | u32::from(rise > 0.0) << m
        });
        before = energy;
        out.codes.push(code);
        let floor = energy.iter().copied().fold(0.0, f32::max) * 1e-4;
        out.loud.push(volume > SILENCE && energy.iter().filter(|e| **e > floor).count() >= FEWEST_BANDS);
    }
    out
}

/// A stretch heard in both files, in seconds of each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    pub a: (f64, f64),
    pub b: (f64, f64),
}

/// By how many frames `a` runs behind `b`, the likeliest first.
fn offsets(a: &Print, b: &Print) -> Vec<isize> {
    let mut places: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
    for (at, code) in b.codes.iter().enumerate().filter(|(at, _)| b.loud[*at]) {
        let list = places.entry(*code).or_default();
        if list.len() <= COMMON {
            list.push(at as u32);
        }
    }
    let mut votes: FxHashMap<isize, u32> = FxHashMap::default();
    for (at, code) in a.codes.iter().enumerate().filter(|(at, _)| a.loud[*at]) {
        let near = std::iter::once(*code).chain((0..32).map(|bit| code ^ (1 << bit)));
        for list in near.filter_map(|c| places.get(&c)).filter(|l| l.len() <= COMMON) {
            for other in list {
                *votes.entry(at as isize - *other as isize).or_default() += 1;
            }
        }
    }
    let mut ranked: Vec<(u32, isize)> = votes.into_iter().filter(|(_, n)| *n >= FEWEST_VOTES).map(|(offset, n)| (n, offset)).collect();
    ranked.sort_unstable_by_key(|(n, offset)| (std::cmp::Reverse(*n), *offset));
    let mut chosen: Vec<isize> = Vec::new();
    for (_, offset) in ranked {
        if chosen.iter().all(|c| c.abs_diff(offset) > 2) {
            chosen.push(offset);
            if chosen.len() == OFFSETS_TRIED {
                break;
            }
        }
    }
    chosen
}

fn differing(x: u32, y: u32) -> f32 {
    (x ^ y).count_ones() as f32 / 32.0
}

fn mean(values: &[Option<f32>]) -> Option<f32> {
    let (sum, n) = values.iter().flatten().fold((0.0, 0), |(sum, n), v| (sum + v, n + 1));
    (n > 0).then_some(sum / n as f32)
}

/// The runs of `true`, joined across gaps of at most `gap`.
fn runs(flags: impl Iterator<Item = bool>, gap: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (at, _) in flags.enumerate().filter(|(_, on)| *on) {
        match out.last_mut() {
            Some(run) if at - run.1 <= gap + 1 => run.1 = at,
            _ => out.push((at, at)),
        }
    }
    out
}

/// Where the sound really starts to agree near `rough`, looking forwards or, with `back`, backwards.
fn edge(distance: &[Option<f32>], rough: usize, back: bool) -> usize {
    const PROBE: usize = 8;
    let agrees = |at: usize| {
        let window = if back { at.saturating_sub(PROBE - 1)..at + 1 } else { at..(at + PROBE).min(distance.len()) };
        distance[at].is_some_and(|d| d < ALIKE + 0.05) && mean(&distance[window]).is_some_and(|m| m < ALIKE)
    };
    let (from, to) = (rough.saturating_sub(SMOOTH), (rough + SMOOTH).min(distance.len() - 1));
    let mut near = from..=to;
    let found = if back { near.rfind(|at| agrees(*at)) } else { near.find(|at| agrees(*at)) };
    found.unwrap_or(rough)
}

fn repeats_itself(codes: &[u32]) -> bool {
    REPEAT_LAGS.iter().filter(|lag| **lag < codes.len() / 2).any(|lag| {
        let total: f32 = codes.iter().zip(&codes[*lag..]).map(|(x, y)| differing(*x, *y)).sum();
        total / ((codes.len() - lag) as f32) < REPEATS
    })
}

fn along(a: &Print, b: &Print, offset: isize) -> Vec<(usize, usize)> {
    let first = offset.max(0) as usize;
    let end = (a.codes.len() as isize).min(b.codes.len() as isize + offset).max(first as isize) as usize;
    let distance: Vec<Option<f32>> = (first..end)
        .map(|i| {
            let j = (i as isize - offset) as usize;
            match (a.loud[i], b.loud[j]) {
                (true, true) => Some(differing(a.codes[i], b.codes[j])),
                (false, false) => None,
                _ => Some(0.5),
            }
        })
        .collect();
    let alike = (0..distance.len()).map(|i| {
        let window = i.saturating_sub(SMOOTH / 2)..(i + SMOOTH / 2 + 1).min(distance.len());
        mean(&distance[window]).is_some_and(|m| m < ALIKE)
    });
    runs(alike, GAP)
        .into_iter()
        .filter(|(from, to)| seconds(*to) - seconds(*from) >= SHORTEST - 1.0)
        .map(|(from, to)| (edge(&distance, from, false), edge(&distance, to, true)))
        .filter(|(from, to)| {
            from < to && {
                let inside = &distance[*from..=*to];
                let close = inside.iter().flatten().filter(|d| **d < ALIKE + 0.05).count();
                mean(inside).is_some_and(|m| m < ALIKE) && close * 2 > inside.len()
            }
        })
        .map(|(from, to)| (from + first, to + first))
        .collect()
}

/// Every stretch of at least `SHORTEST` seconds the two share. None when they share more than `longest` seconds at a
/// stretch, or all there is of one of them: that is a copy of the same recording, which says nothing about titles.
pub fn shared(a: &Print, b: &Print, longest: f64) -> Option<Vec<Stretch>> {
    let whole = a.codes.len().min(b.codes.len());
    let mut out: Vec<Stretch> = Vec::new();
    for offset in offsets(a, b) {
        for (from, to) in along(a, b, offset) {
            let length = seconds(to) - seconds(from);
            if length > longest || (to - from) * 10 >= whole * 9 {
                return None;
            }
            let (other_from, other_to) = ((from as isize - offset) as usize, (to as isize - offset) as usize);
            if length < SHORTEST || repeats_itself(&a.codes[from..=to]) {
                continue;
            }
            let found = Stretch { a: (seconds(from), seconds(to)), b: (seconds(other_from), seconds(other_to)) };
            if out.iter().all(|s| overlap(s.a, found.a) < 0.5 || overlap(s.b, found.b) < 0.5) {
                out.push(found);
            }
        }
    }
    Some(out)
}

/// The share of the shorter span that both cover.
pub fn overlap(x: (f64, f64), y: (f64, f64)) -> f64 {
    let both = x.1.min(y.1) - x.0.max(y.0);
    let shorter = (x.1 - x.0).min(y.1 - y.0);
    if shorter > 0.0 { (both / shorter).max(0.0) } else { 0.0 }
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    (values[(values.len() - 1) / 2] + values[values.len() / 2]) / 2.0
}

/// The span the most partners agree on, among equals the longest, if at least `needed` of them do.
pub fn agreed(found: &[(usize, (f64, f64))], needed: usize) -> Option<(f64, f64)> {
    let group = |span: (f64, f64)| found.iter().filter(move |(_, other)| overlap(span, *other) >= 0.5);
    let support = |span: (f64, f64)| {
        let mut partners: Vec<usize> = group(span).map(|(p, _)| *p).collect();
        partners.sort_unstable();
        partners.dedup();
        partners.len()
    };
    let (_, _, best) = found.iter().map(|(_, s)| (support(*s), s.1 - s.0, *s)).filter(|c| c.0 >= needed).max_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)))?;
    Some((median(group(best).map(|(_, s)| s.0).collect()), median(group(best).map(|(_, s)| s.1).collect())))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Notes and noise that never repeat, different for every seed.
    pub fn music(seconds: f64, seed: u64) -> Vec<f32> {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 40) as f32 / (1u32 << 24) as f32
        };
        let total = (seconds * f64::from(RATE)) as usize;
        let mut out = Vec::with_capacity(total);
        while out.len() < total {
            let tones: [f32; 3] = [300.0 + random() * 600.0, 600.0 + random() * 800.0, 900.0 + random() * 1000.0];
            let length = (RATE as f32 * (0.15 + random() * 0.4)) as usize;
            for i in 0..length.min(total - out.len()) {
                let t = i as f32 / RATE as f32;
                let notes: f32 = tones.iter().map(|hz| (2.0 * PI * hz * t).sin()).sum();
                out.push(notes * 0.1 + (random() - 0.5) * 0.05);
            }
        }
        out
    }

    fn episode(parts: &[&[f32]]) -> Print {
        print(&parts.concat())
    }

    fn close(found: (f64, f64), wanted: (f64, f64)) -> bool {
        (found.0 - wanted.0).abs() < 1.0 && (found.1 - wanted.1).abs() < 1.0
    }

    #[test]
    fn finds_the_shared_stretch_at_different_places() {
        let theme = music(40.0, 1);
        let quiet: Vec<f32> = theme.iter().map(|s| s * 0.02).collect();
        let a = episode(&[&music(20.0, 2), &theme, &music(60.0, 3)]);
        let b = episode(&[&music(50.3, 4), &theme, &music(30.0, 5)]);
        let c = episode(&[&music(5.0, 6), &quiet, &music(60.0, 7)]);
        for (other, at) in [(&b, 50.3), (&c, 5.0)] {
            let found = shared(&a, other, 130.0).unwrap();
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(close(found[0].a, (20.0, 60.0)) && close(found[0].b, (at, at + 40.0)), "{found:?}");
        }
    }

    #[test]
    fn unrelated_silent_and_droning_sound_shares_nothing() {
        let a = episode(&[&music(90.0, 2)]);
        let b = episode(&[&music(90.0, 3)]);
        assert_eq!(shared(&a, &b, 130.0), Some(Vec::new()));
        let still = vec![0.0f32; RATE as usize * 40];
        let a = episode(&[&music(20.0, 4), &still, &music(20.0, 5)]);
        let b = episode(&[&music(20.0, 6), &still, &music(20.0, 7)]);
        assert_eq!(shared(&a, &b, 130.0), Some(Vec::new()));
        let tone: Vec<f32> = (0..RATE as usize * 40).map(|i| (2.0 * PI * 440.0 * i as f32 / RATE as f32).sin() * 0.3).collect();
        let a = episode(&[&music(20.0, 8), &tone, &music(20.0, 9)]);
        let b = episode(&[&music(30.0, 10), &tone, &music(20.0, 11)]);
        assert_eq!(shared(&a, &b, 130.0), Some(Vec::new()));
    }

    #[test]
    fn a_copy_of_the_same_recording_is_not_a_title_sequence() {
        let long = music(200.0, 1);
        assert_eq!(shared(&print(&long), &print(&long), 130.0), None);
        let short = music(60.0, 2);
        assert_eq!(shared(&print(&short), &print(&short), 130.0), None);
    }

    #[test]
    fn partners_outvote_a_stray_match() {
        let found = [(1, (10.0, 50.0)), (2, (10.4, 50.2)), (3, (80.0, 160.0))];
        assert_eq!(agreed(&found, 2), Some((10.2, 50.1)));
        assert_eq!(agreed(&found[2..], 1), Some((80.0, 160.0)));
        assert_eq!(agreed(&found[2..], 2), None);
        assert_eq!(agreed(&[], 1), None);
    }
}
