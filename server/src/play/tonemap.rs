//! A colour lookup table taking HDR video to SDR, for ffmpeg's `lut3d` filter. Built here so no extra ffmpeg library is needed.

use std::fmt::Write;

const SIZE: usize = 33;
/// Nits of HDR reference white, which becomes SDR white (ITU-R BT.2408).
const REFERENCE_WHITE: f64 = 203.0;
/// Brightest level the curve keeps apart; typical HDR10 mastering peak.
const PEAK: f64 = 1000.0;
/// Below this share of SDR white, light is passed on unchanged.
const KNEE: f64 = 0.7;

/// SMPTE ST 2084, signal to nits.
fn pq(signal: f64) -> f64 {
    let (m1, m2) = (2610.0 / 16384.0, 2523.0 / 4096.0 * 128.0);
    let (c1, c2, c3) = (3424.0 / 4096.0, 2413.0 / 4096.0 * 32.0, 2392.0 / 4096.0 * 32.0);
    let p = signal.max(0.0).powf(1.0 / m2);
    10000.0 * ((p - c1).max(0.0) / (c2 - c3 * p)).powf(1.0 / m1)
}

/// ARIB STD-B67, signal to nits on a display peaking at `PEAK`.
fn hlg(signal: f64) -> f64 {
    let (a, b, c) = (0.17883277, 0.28466892, 0.55991073);
    let scene = if signal <= 0.5 { signal * signal / 3.0 } else { (((signal - c) / a).exp() + b) / 12.0 };
    PEAK * scene.powf(1.2)
}

/// Compresses highlights above the knee so the peak lands just at SDR white.
fn roll_off(level: f64) -> f64 {
    if level <= KNEE {
        return level;
    }
    let room = 1.0 - KNEE;
    let top = 1.0 - (-(PEAK / REFERENCE_WHITE - KNEE) / room).exp();
    KNEE + room * (1.0 - (-(level - KNEE) / room).exp()) / top
}

fn convert(rgb: [f64; 3], is_hlg: bool) -> [f64; 3] {
    let linear = rgb.map(|v| (if is_hlg { hlg(v) } else { pq(v) }) / REFERENCE_WHITE);
    let brightest = linear.into_iter().fold(0.0, f64::max);
    let scale = if brightest > 0.0 { roll_off(brightest) / brightest } else { 0.0 };
    let [r, g, b] = linear.map(|v| v * scale);
    let bt709 = [1.6605 * r - 0.5876 * g - 0.0728 * b, -0.1246 * r + 1.1329 * g - 0.0083 * b, -0.0182 * r - 0.1006 * g + 1.1187 * b];
    bt709.map(|v| v.clamp(0.0, 1.0).powf(1.0 / 2.4))
}

pub fn cube(is_hlg: bool) -> String {
    let mut out = format!("LUT_3D_SIZE {SIZE}\n");
    let step = |i: usize| i as f64 / (SIZE - 1) as f64;
    for b in 0..SIZE {
        for g in 0..SIZE {
            for r in 0..SIZE {
                let [r, g, b] = convert([step(r), step(g), step(b)], is_hlg);
                let _ = writeln!(out, "{r:.6} {g:.6} {b:.6}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_complete_and_keeps_black_and_white() {
        for is_hlg in [false, true] {
            let text = cube(is_hlg);
            assert_eq!(text.lines().count(), 1 + SIZE * SIZE * SIZE);
            assert_eq!(text.lines().nth(1), Some("0.000000 0.000000 0.000000"));
            assert!(convert([1.0; 3], is_hlg)[0] > 0.98);
        }
    }

    #[test]
    fn greys_stay_grey_and_rise() {
        let levels: Vec<[f64; 3]> = (0..=10).map(|i| convert([i as f64 / 10.0; 3], false)).collect();
        assert!(levels.windows(2).all(|w| w[1][1] >= w[0][1]));
        assert!(levels.iter().all(|[r, g, b]| (r - g).abs() < 0.01 && (g - b).abs() < 0.01));
    }
}
