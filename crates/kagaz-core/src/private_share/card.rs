//! What a TV shows while it gets only the sound: a small dim sign on
//! black, elsewhere every half a minute so that none is burnt into the
//! screen. Nothing of the computer's own screen is ever taken for it.

use super::Copy;
use crate::tv::capture::GpuPicture;
use crate::tv::miracast::Pictures;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SIGN: &[u8] = include_bytes!("sound-card.png");
const STAYS: u64 = 30;

pub struct Card {
    sign: image::RgbaImage,
    picture: Vec<u8>,
    drawn: Option<(usize, usize, u64)>,
}

impl Card {
    pub fn new() -> Result<Card, String> {
        let sign = image::load_from_memory(SIGN).map_err(|e| e.to_string())?.into_rgba8();
        Ok(Card { sign, picture: Vec::new(), drawn: None })
    }
}

impl Pictures for Card {
    fn picture(&mut self, due: Duration, width: usize, height: usize) -> &[u8] {
        let place = due.as_secs() / STAYS;
        if self.drawn != Some((width, height, place)) {
            self.drawn = Some((width, height, place));
            self.picture.clear();
            self.picture.resize(width * height * 4, 0);
            self.picture.chunks_exact_mut(4).for_each(|p| p[3] = 255);
            let (w, h) = (self.sign.width() as usize, self.sign.height() as usize);
            if w <= width && h <= height {
                // Steps that share nothing with their count, so every part
                // of the screen gets its turn; the first is the middle.
                let at = |room: usize, step: u64, of: u64| room * ((of / 2 + place * step) % (of + 1)) as usize / of as usize;
                let (x, y) = (at(width - w, 5, 12), at(height - h, 3, 10));
                for (row, line) in self.sign.as_raw().chunks_exact(w * 4).enumerate() {
                    let from = ((y + row) * width + x) * 4;
                    self.picture[from..from + w * 4].copy_from_slice(line);
                }
            }
        }
        &self.picture
    }
}

/// What a TV gets: the copy, or the sign while there is to be no picture.
/// The change is made between two pictures, and the copy is let go of.
pub struct Shown<'a> {
    copy: Option<Copy>,
    card: Card,
    no_picture: &'a AtomicBool,
    /// The copy, asked for anew when there is to be a picture again.
    again: Box<dyn FnMut() -> Option<Copy> + 'a>,
    tried: Instant,
    /// Pictures of the copies let go of.
    before: u64,
}

impl<'a> Shown<'a> {
    pub fn new(copy: Option<Copy>, no_picture: &'a AtomicBool, again: impl FnMut() -> Option<Copy> + 'a) -> Result<Shown<'a>, String> {
        Ok(Shown { copy, card: Card::new()?, no_picture, again: Box::new(again), tried: Instant::now(), before: 0 })
    }

    fn copy(&mut self) -> Option<&mut Copy> {
        if self.no_picture.load(Ordering::SeqCst) {
            if let Some(c) = self.copy.take() {
                self.before += c.delivered();
            }
            return None;
        }
        if self.copy.is_none() && self.tried.elapsed() > Duration::from_secs(1) {
            self.tried = Instant::now();
            self.copy = (self.again)();
        }
        self.copy.as_mut()
    }
}

impl Pictures for Shown<'_> {
    fn picture(&mut self, due: Duration, width: usize, height: usize) -> &[u8] {
        if self.copy().is_none() {
            return self.card.picture(due, width, height);
        }
        match &mut self.copy {
            Some(c) => c.picture(due, width, height),
            None => self.card.picture(due, width, height),
        }
    }

    fn delivered(&self) -> u64 {
        self.before + self.copy.as_ref().map_or(0, |c| c.delivered())
    }

    fn gpu_picture(&mut self) -> Option<Option<Arc<GpuPicture>>> {
        self.copy()?.gpu_picture()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_is_whole_and_moves_about() {
        let mut c = Card::new().unwrap();
        let lit = |p: &[u8]| -> Vec<usize> { p.chunks_exact(4).enumerate().filter(|(_, p)| p[..3].iter().any(|v| *v > 40)).map(|(i, _)| i).collect() };
        let first = lit(c.picture(Duration::ZERO, 1280, 720));
        assert!(first.len() > 2000);
        let mut places = std::collections::HashSet::new();
        for n in 0..40 {
            let now = lit(c.picture(Duration::from_secs(n * STAYS), 1280, 720));
            assert_eq!(now.len(), first.len(), "all of it is on the screen");
            places.insert(now[0]);
        }
        assert!(places.len() > 20, "{} places", places.len());
        assert_eq!(c.picture(Duration::ZERO, 1920, 1080).len(), 1920 * 1080 * 4);
    }
}
