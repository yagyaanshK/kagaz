//! The beat of music: how fast it is, and when the next one comes. Knowing
//! that before it is heard is what lets a light change with a beat and not
//! after it.
//!
//! Each step says how much new sound there is ([`Beats::hear`]): a drum or a
//! plucked string is new in many pitches at once, a held note in none. How far
//! apart such moments repeat over the last seconds is the tempo, where they
//! fall is the beat. A clock runs at that tempo and is put right a little at a
//! time, so that a missing drum or a break does not stop it at once.

use super::seat::STEP;
use std::collections::VecDeque;

/// How much is remembered, in steps: eight seconds.
const PAST: usize = 400;
/// Too little to tell a tempo from.
const FEW: usize = 150;
/// The tempo is worked out anew each so many steps.
const EACH: usize = 10;
/// The shortest and the longest beat, in steps: 187 and 60 a minute. Music
/// outside of that is felt at twice or half its pace.
const SHORT: f32 = 16.0;
const LONG: f32 = 50.0;
/// Parts the pitches are taken in, three to the octave from 30 Hz.
pub const PARTS: usize = 25;
/// The low ones of them, to 150 Hz.
const LOW: usize = 7;
/// From this on it counts as a beat.
const SURE: f32 = 0.22;

/// Where the music stands in its beats.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beat {
    /// Beats so far: whole at each one.
    pub at: f64,
    /// From one to the next, in seconds.
    pub period: f32,
}

pub struct Beats {
    last: Option<[f32; PARTS]>,
    past: VecDeque<f32>,
    /// The same of the low sounds alone: the drum that is the beat is low,
    /// what comes between two beats mostly high.
    low: VecDeque<f32>,
    step: usize,
    /// In steps.
    period: Option<f32>,
    /// Another tempo that looks better, and how often in a row it did.
    other: (f32, u32),
    /// How sure it is of a beat, smoothed.
    sure: f32,
    at: f64,
    /// As last told: put right, it waits but never goes back.
    told: f64,
}

/// The part a pitch is in.
pub fn part(hz: f32) -> Option<usize> {
    let p = (hz / 30.0).log2() * 3.0;
    (p >= 0.0 && (p as usize) < PARTS).then_some(p as usize)
}

/// A value between two steps.
fn between(v: &[f32], at: f32) -> f32 {
    let i = at as usize;
    match (v.get(i), v.get(i + 1)) {
        (Some(a), Some(b)) => a + (b - a) * at.fract(),
        (Some(a), None) => *a,
        _ => 0.0,
    }
}

/// What stands out from the second around it; the newest first.
fn standing_out(past: &VecDeque<f32>) -> Vec<f32> {
    let raw: Vec<f32> = past.iter().rev().copied().collect();
    let n = raw.len();
    let mut sums = vec![0.0f32; n + 1];
    for i in 0..n {
        sums[i + 1] = sums[i] + raw[i];
    }
    (0..n).map(|i| {
        let (a, b) = (i.saturating_sub(25), (i + 25).min(n));
        (raw[i] - (sums[b] - sums[a]) / (b - a) as f32).max(0.0)
    }).collect()
}

impl Beats {
    pub fn new() -> Beats {
        Beats { last: None, past: VecDeque::new(), low: VecDeque::new(), step: 0, period: None, other: (0.0, 0), sure: 0.0, at: 0.0, told: 0.0 }
    }

    /// The next step: the strength of each part of the pitches, None in
    /// silence.
    pub fn hear(&mut self, power: Option<&[f32; PARTS]>) -> Option<Beat> {
        // What is far below the rest is not heard, and no news.
        let now = power.map(|p| {
            let least = p.iter().sum::<f32>() * 1e-3 + 1e-6;
            p.map(|p| 10.0 * (p + least).log10())
        });
        let new = |parts: usize| match (&now, &self.last) {
            (Some(n), Some(l)) => n.iter().zip(l).take(parts).map(|(n, l)| (n - l).clamp(0.0, 20.0)).sum::<f32>() / parts as f32,
            _ => 0.0,
        };
        let (new, low) = (new(PARTS), new(LOW));
        self.last = now;
        self.past.push_back(new);
        self.low.push_back(low);
        if self.past.len() > PAST {
            self.past.pop_front();
            self.low.pop_front();
        }
        self.step += 1;
        if let Some(p) = self.period {
            self.at += 1.0 / p as f64;
        }
        if self.step.is_multiple_of(EACH) && self.past.len() >= FEW {
            self.look();
        }
        let period = self.period? * STEP;
        self.told = self.told.max(self.at);
        (self.sure >= SURE).then_some(Beat { at: self.told, period })
    }

    fn look(&mut self) {
        let v: Vec<f32> = standing_out(&self.past).iter().zip(standing_out(&self.low)).map(|(v, l)| v + l * 2.0).collect();
        let n = v.len();
        let all = v.iter().map(|x| x * x).sum::<f32>() / n as f32;
        // Nothing starts anywhere: a held note, a steady noise.
        if all < 0.05 {
            self.sure *= 0.8;
            return;
        }
        let mean = v.iter().sum::<f32>() / n as f32;
        let spread = (all - mean * mean).max(1e-6);
        // How like itself it is so many steps later, 1 for just the same.
        let like: Vec<f32> = (0..=(LONG as usize * 4).min(n - FEW / 3)).map(|lag| (0..n - lag).map(|i| (v[i] - mean) * (v[i + lag] - mean)).sum::<f32>() / (n - lag) as f32 / spread).collect();
        // A beat repeats at twice and three times its length too. Of several
        // that fit, people tap along near 120 a minute.
        let fits = |p: f32| {
            let times = (1..=4).filter(|k| p * *k as f32 + 1.0 < like.len() as f32).map(|k| {
                let at = p * k as f32;
                // A player is not that exact.
                [at - 1.0, at, at + 1.0].into_iter().map(|a| between(&like, a)).fold(f32::MIN, f32::max)
            }).collect::<Vec<_>>();
            times.iter().sum::<f32>() / times.len().max(1) as f32
        };
        let liked = |p: f32| fits(p) * (-0.5 * ((p / 25.0).log2() / 0.9).powi(2)).exp();
        let best = (0..=((LONG - SHORT) * 8.0) as usize).map(|i| SHORT + i as f32 / 8.0).max_by(|a, b| liked(*a).total_cmp(&liked(*b))).unwrap_or(25.0);
        // To the hundredth of a step: several beats on, a small error is a
        // large one, so it is measured there.
        let mut exact = best;
        for k in 1.. {
            let at = (exact * k as f32).round() as usize;
            if at + 3 >= like.len() {
                break;
            }
            let top = (at.saturating_sub(2)..=at + 2).max_by(|a, b| like[*a].total_cmp(&like[*b])).unwrap_or(at);
            let (l, m, r) = (like[top - 1], like[top], like[top + 1]);
            if m > 0.1 && m >= l && m >= r {
                let bend = l - 2.0 * m + r;
                let off = if bend < -1e-6 { 0.5 * (l - r) / bend } else { 0.0 };
                exact = (top as f32 + off) / k as f32;
            }
        }
        let best = exact;
        self.period = Some(match self.period {
            Some(p) if (best / p - 1.0).abs() < 0.05 => {
                self.other.1 = 0;
                p + (best - p) * 0.25
            }
            // Another tempo has to look better for a while.
            Some(p) => {
                let again = (best / self.other.0.max(1.0) - 1.0).abs() < 0.05;
                self.other = (best, if again { self.other.1 + 1 } else { 1 });
                if self.sure < SURE || (self.other.1 >= 5 && liked(best) > liked(p) * 1.1) { best } else { p }
            }
            None => best,
        });
        let Some(p) = self.period else { return };
        self.sure += (fits(p).clamp(0.0, 1.0) - self.sure) * 0.3;
        // How long ago the last beat was.
        let fit = |ago: f32| (0..8).map(|k| between(&v, ago + k as f32 * p) * 0.85f32.powi(k)).sum::<f32>();
        let ago = (0..(p * 2.0) as usize).map(|i| i as f32 / 2.0).max_by(|a, b| fit(*a).total_cmp(&fit(*b))).unwrap_or(0.0);
        // At half the tempo every second drum will do: it stays with its own.
        let here = self.at.rem_euclid(1.0) as f32 * p;
        let near = (-10..=10).map(|i| (here + i as f32 * p * 0.015).rem_euclid(p)).max_by(|a, b| fit(*a).total_cmp(&fit(*b))).unwrap_or(ago);
        let ago = if fit(near) > fit(ago) * 0.75 { near } else { ago };
        let off = (ago / p) as f64 - self.at.rem_euclid(1.0);
        let off = off - off.round();
        // Far off it is not put right bit by bit, which would show as a beat
        // that hurries.
        self.at += if off.abs() > 0.25 && self.sure < SURE * 1.5 { off } else { off * 0.3 };
    }
}
