//! Telling title cards and credit rolls from the film, in small grey frames taken one a second.

pub const WIDTH: usize = 320;
const ACROSS: usize = 16;
const DOWN: usize = 12;
const WORDS: usize = WIDTH / 64;

/// A credits frame is mostly dark or flat: text needs something quiet to stand on.
const CALM: f32 = 0.75;
const VERY_CALM: f32 = 0.9;
/// Fewer blocks of lettering than this is a sign, a logo or a glint.
const TEXT_BLOCKS: usize = 3;
/// Words are wider than one block, while glints in a dark shot stand alone. This many side by side are words for certain.
const PLENTY_OF_WORDS: usize = 6;
/// How far lettering may climb between two frames, and how far it may settle.
const CLIMB: usize = 48;
const SINK: usize = 8;
const FEWEST_STROKES: u32 = 40;
/// The share of lettering found again one frame later on a still card or a rolling list.
const HELD: f32 = 0.6;
/// A list rolls at one speed. That is proof enough even over a picture too busy to count as calm.
const ROLLING: f32 = 0.5;
const SLOWEST_ROLL: isize = 3;
const GAP: usize = 8;
const FEWEST_CARDS: usize = 6;
const FEWEST_HELD: usize = 3;
const SHORTEST: usize = 8;
/// A stretch that stops before the file does has to be long, as credits with a scene after them are.
const SHORTEST_BEFORE_A_SCENE: usize = 20;
/// Frames after the last lettering that are still the end of the file, such as a fade to black.
const TAIL: usize = 5;
/// The longest scene that may follow credits.
const AFTERWARDS: usize = 180;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    /// How much of the picture is dark or without detail.
    calm: f32,
    card: bool,
    /// Lettering shaped like words, or rolling past.
    words: bool,
    blank: bool,
    held: bool,
}

/// Seconds from the first frame given.
#[derive(Debug, PartialEq)]
pub struct Roll {
    pub start: usize,
    pub end: usize,
    pub to_the_end: bool,
}

/// Where thin bright lines cross each row: what lettering is made of.
fn strokes(picture: &[u8]) -> Vec<[u64; WORDS]> {
    picture
        .chunks_exact(WIDTH)
        .map(|row| {
            let mut bits = [0u64; WORDS];
            for x in 3..WIDTH - 3 {
                let (left, here, right) = (row[x - 3], row[x], row[x + 3]);
                if here > 90 && here.saturating_sub(left) > 45 && here.saturating_sub(right) > 45 {
                    bits[x / 64] |= 1 << (x % 64);
                }
            }
            bits
        })
        .collect()
}

fn count(rows: &[[u64; WORDS]]) -> u32 {
    rows.iter().flatten().map(|w| w.count_ones()).sum()
}

/// The share of `now` found again in `before` after moving straight up or down, and how far it climbed.
fn found_again(now: &[[u64; WORDS]], before: &[[u64; WORDS]]) -> (f32, isize) {
    let (lettering, earlier) = (count(now), count(before));
    if lettering < FEWEST_STROKES || earlier < FEWEST_STROKES {
        return (0.0, 0);
    }
    let row = |at: usize| before.get(at).copied().unwrap_or_default();
    let again = |shift: usize| -> u32 {
        now.iter()
            .enumerate()
            .map(|(y, bits)| {
                let Some(from) = (y + shift).checked_sub(SINK) else { return 0 };
                let (first, second) = (row(from), row(from + 1));
                (0..WORDS).map(|w| (bits[w] & (first[w] | second[w])).count_ones()).sum()
            })
            .sum()
    };
    let (most, shift) = (0..=CLIMB + SINK).map(|shift| (again(shift), shift)).max_by_key(|(n, shift)| (*n, shift.abs_diff(SINK) == 0)).unwrap_or_default();
    (most as f32 / lettering as f32, shift as isize - SINK as isize)
}

fn block(picture: &[u8], left: usize, top: usize) -> [u8; ACROSS * DOWN] {
    let mut out = [0; ACROSS * DOWN];
    for (y, row) in out.chunks_exact_mut(ACROSS).enumerate() {
        row.copy_from_slice(&picture[(top + y) * WIDTH + left..][..ACROSS]);
    }
    out
}

/// Bright thin lines on an even, darker ground.
fn lettering(block: &[u8; ACROSS * DOWN]) -> bool {
    let mut sorted = *block;
    sorted.sort_unstable();
    let (ground, top) = (sorted[block.len() / 4], sorted[block.len() - 4]);
    if ground > 130 || top.saturating_sub(ground) < 60 {
        return false;
    }
    let lit = ground.saturating_add(((top - ground) / 2).max(40));
    let (mut ink, mut lines) = (0, 0);
    for row in block.chunks_exact(ACROSS) {
        let mut inside = false;
        for value in row {
            let on = *value > lit;
            ink += usize::from(on);
            lines += usize::from(on && !inside);
            inside = on;
        }
    }
    let share = ink * 100 / block.len();
    if !(4..=40).contains(&share) || lines < 8 || ink * 2 > lines * 7 {
        return false;
    }
    let back = &sorted[..block.len() - ink];
    back[back.len() * 7 / 10] - back[back.len() / 10] <= 22
}

fn calm(block: &[u8; ACROSS * DOWN]) -> bool {
    let mut sorted = *block;
    sorted.sort_unstable();
    let n = sorted.len();
    sorted[n / 2] < 70 || sorted[n - 1 - n / 8] - sorted[n / 8] < 20
}

fn frame(picture: &[u8], now: &[[u64; WORDS]], (share, climb): (f32, isize), climbed: isize) -> Frame {
    let height = picture.len() / WIDTH;
    let (mut quiet, mut text, mut side_by_side, mut blocks) = (0, 0, 0, 0);
    for top in (0..height / DOWN).map(|y| y * DOWN) {
        let mut row = [false; WIDTH / ACROSS];
        for (x, lettered) in row.iter_mut().enumerate() {
            let piece = block(picture, x * ACROSS, top);
            blocks += 1;
            quiet += usize::from(calm(&piece));
            // The lowest sixth is where subtitles sit.
            *lettered = top < height * 5 / 6 && lettering(&piece);
        }
        text += row.iter().filter(|l| **l).count();
        side_by_side += (0..row.len()).filter(|x| row[*x] && (*x > 0 && row[x - 1] || row.get(x + 1) == Some(&true))).count();
    }
    let calm = quiet as f32 / blocks.max(1) as f32;
    let rolling = share >= ROLLING && climb.abs() >= SLOWEST_ROLL && climb.abs_diff(climbed) <= 1;
    let words = side_by_side >= PLENTY_OF_WORDS || side_by_side >= 2 && side_by_side * 2 >= text;
    let card = text >= TEXT_BLOCKS && (calm >= CALM || rolling);
    Frame { calm, card, words: card && (words || rolling), blank: !card && calm >= CALM && count(now) < FEWEST_STROKES, held: share >= HELD || rolling }
}

/// The rows that are not black bars in every frame.
fn inside_bars(pictures: &[&[u8]]) -> (usize, usize) {
    let height = pictures.first().map_or(0, |p| p.len() / WIDTH);
    let black = |y: usize| pictures.iter().all(|p| p[y * WIDTH..][..WIDTH].iter().all(|v| *v < 24));
    let top = (0..height).find(|y| !black(*y)).unwrap_or(0);
    let bottom = (top..height).rfind(|y| !black(*y)).map_or(height, |y| y + 1);
    if bottom - top < height / 2 { (0, height) } else { (top, bottom) }
}

/// `raw` is grey frames of `WIDTH` by `height`, one after the other.
pub fn read(raw: &[u8], height: usize) -> Vec<Frame> {
    if height < DOWN {
        return Vec::new();
    }
    let pictures: Vec<&[u8]> = raw.chunks_exact(WIDTH * height).collect();
    let (top, bottom) = inside_bars(&pictures);
    let (mut before, mut climbed) = (Vec::new(), 0);
    pictures
        .iter()
        .map(|p| {
            let inner = &p[top * WIDTH..bottom * WIDTH];
            let now = strokes(inner);
            let again = found_again(&now, &before);
            let seen = frame(inner, &now, again, climbed);
            (before, climbed) = (now, again.1);
            seen
        })
        .collect()
}

/// Stretches of cards and blank frames, joined across short breaks.
fn stretches(frames: &[Frame]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (at, _) in frames.iter().enumerate().filter(|(_, f)| f.card || f.blank) {
        match out.last_mut() {
            Some(run) if at - run.1 <= GAP + 1 => run.1 = at,
            _ => out.push((at, at)),
        }
    }
    out
}

/// The first and last frames that are certainly lettering, then the fades and cards around them.
fn lettered(frames: &[Frame], (from, to): (usize, usize)) -> Option<(usize, usize)> {
    let held = |f: &&Frame| f.card && f.held;
    let sure = |at: &usize| held(&&frames[*at]) && frames[*at..(*at + 6).min(frames.len())].iter().filter(held).count() >= 2;
    let still = |at: &usize| held(&&frames[*at]) && frames[at.saturating_sub(5)..=*at].iter().filter(held).count() >= 2;
    let (mut first, mut last) = ((from..=to).find(sure)?, (from..=to).rev().find(still)?);
    if first > 0 && frames[first - 1].card {
        first -= 1;
    }
    let mut at = first;
    while at > 0 && (frames[at - 1].blank || frames[at - 1].card && frames[at - 1].calm >= VERY_CALM) {
        at -= 1;
        if frames[at].card {
            first = at;
        }
    }
    if frames.get(last + 1).is_some_and(|f| f.card) {
        last += 1;
    }
    // The last card is often one thin line: too little to count as text, but it stands still on a calm ground.
    let mut at = last;
    while frames.get(at + 1).is_some_and(|f| f.blank || f.calm >= VERY_CALM && (f.card || f.held)) {
        at += 1;
        if !frames[at].blank {
            last = at;
        }
    }
    Some((first, last))
}

pub fn find(frames: &[Frame]) -> Vec<Roll> {
    let total = frames.len();
    let mut out: Vec<Roll> = Vec::new();
    for (first, last) in stretches(frames).into_iter().filter_map(|run| lettered(frames, run)) {
        let inside = &frames[first..=last];
        let cards = inside.iter().filter(|f| f.card).count();
        let held = inside.iter().filter(|f| f.card && f.held).count();
        let worded = inside.iter().filter(|f| f.words).count();
        let quiet = inside.iter().filter(|f| f.card || f.blank).count();
        let end = last + 1;
        // Lettering from the very first frame looked at may be a dark scene with a sign, or credits far longer than usual.
        let solid =
            first > 1 && inside.len() >= SHORTEST && cards >= FEWEST_CARDS && held >= FEWEST_HELD && worded >= FEWEST_HELD && worded * 3 >= cards && quiet * 10 >= inside.len() * 7;
        let to_the_end = total - end <= TAIL || frames[end..].iter().all(|f| f.blank);
        let long_enough = to_the_end || inside.len() >= SHORTEST_BEFORE_A_SCENE;
        if !solid || !long_enough || total - end > AFTERWARDS || out.last().is_some_and(|r| r.end > first) {
            continue;
        }
        out.push(Roll { start: first, end: if to_the_end { total } else { end }, to_the_end });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEIGHT: usize = 180;

    fn film(seed: usize) -> Vec<u8> {
        (0..WIDTH * HEIGHT).map(|i| (90 + (i % WIDTH * 7 + i / WIDTH * 13 + seed * 31) % 150) as u8).collect()
    }

    /// Black with rows of thin upright strokes, `shift` pixels higher than at first.
    fn card(shift: usize, top: usize) -> Vec<u8> {
        let mut out = vec![0u8; WIDTH * HEIGHT];
        for line in 0..6 {
            let y = (top + line * 16).saturating_sub(shift);
            for row in y..(y + 8).min(HEIGHT) {
                for x in (80..240).filter(|x| x % 6 < 2 && (x / 6 + line) % 7 != 0) {
                    out[row * WIDTH + x] = 220;
                }
            }
        }
        out
    }

    fn rolls(frames: &[Vec<u8>]) -> Vec<Roll> {
        find(&read(&frames.concat(), HEIGHT))
    }

    #[test]
    fn still_cards_and_rolling_lists_run_to_the_end() {
        let mut frames: Vec<Vec<u8>> = (0..30).map(film).collect();
        frames.extend((0..10).map(|_| card(0, 30)));
        frames.extend((0..10).map(|n| card(n * 9, 100)));
        frames.extend((0..3).map(|_| vec![0; WIDTH * HEIGHT]));
        assert_eq!(rolls(&frames), [Roll { start: 30, end: 53, to_the_end: true }]);
    }

    #[test]
    fn a_scene_after_the_credits_ends_them_early() {
        let mut frames: Vec<Vec<u8>> = (0..30).map(film).collect();
        frames.extend((0..20).map(|_| card(0, 30)));
        frames.extend((0..20).map(film));
        assert_eq!(rolls(&frames), [Roll { start: 30, end: 50, to_the_end: false }]);
    }

    /// Small bright patches far apart, as reflections in a dark room give.
    fn glints() -> Vec<u8> {
        let lettering = card(0, 30);
        let mut out = vec![0u8; WIDTH * HEIGHT];
        for (i, value) in out.iter_mut().enumerate() {
            if (i % WIDTH / 16).is_multiple_of(3) {
                *value = lettering[i];
            }
        }
        out
    }

    #[test]
    fn glints_in_a_dark_shot_are_not_credits() {
        let mut frames: Vec<Vec<u8>> = (0..30).map(film).collect();
        frames.extend((0..30).map(|_| glints()));
        assert_eq!(rolls(&frames), []);
    }

    #[test]
    fn films_darkness_and_a_brief_sign_are_not_credits() {
        assert_eq!(rolls(&(0..60).map(film).collect::<Vec<_>>()), []);
        assert_eq!(rolls(&vec![vec![0; WIDTH * HEIGHT]; 60]), []);
        let mut sign: Vec<Vec<u8>> = (0..30).map(film).collect();
        sign.extend((0..3).map(|_| card(0, 30)));
        sign.extend((0..30).map(film));
        assert_eq!(rolls(&sign), []);
        assert_eq!(rolls(&vec![card(0, 30); 60]), [], "lettering all the way through is not an ending");
    }
}
