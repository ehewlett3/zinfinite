//! Two twenty-sided dice, high is good.
//!
//! The referee chooses the difficulty and names the factors; everything after that is arithmetic.

use crate::model::*;
use serde::{Deserialize, Serialize};

/// A small, stable generator: the same save, turn and words always roll the same.
#[derive(Debug, Clone)]
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }
    pub fn keyed(seed: u64, turn: u32, words: &str) -> Rng {
        let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
        let norm = words.to_lowercase();
        let norm = norm.split_whitespace().collect::<Vec<_>>().join(" ");
        for b in turn.to_le_bytes().into_iter().chain(norm.bytes()) {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        Rng(h)
    }
    pub fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// 1..=n
    pub fn die(&mut self, n: i32) -> i32 {
        (self.draw() % n.max(1) as u64) as i32 + 1
    }
    pub fn two_d20(&mut self) -> i32 {
        self.die(20) + self.die(20)
    }
}

/// Chance in percent of rolling `target` or better.
pub fn chance(target: i32) -> i32 {
    let wins = (1..=20).flat_map(|a| (1..=20).map(move |b| a + b)).filter(|t| *t >= target).count();
    (wins as i32 * 100 + 200) / 400
}

pub fn difficulty(word: &str) -> i32 {
    match word.trim().to_lowercase().replace([' ', '-'], "_").as_str() {
        "easy" => 14,
        "hard" => 24,
        "very_hard" => 28,
        "heroic" => 32,
        _ => 19,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Band {
    Disaster,
    Failure,
    Success,
    Triumph,
}
impl Band {
    pub fn good(self) -> bool {
        matches!(self, Band::Success | Band::Triumph)
    }
    pub fn name(self) -> &'static str {
        match self {
            Band::Disaster => "Disaster",
            Band::Failure => "Failure",
            Band::Success => "Success",
            Band::Triumph => "Triumph",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Roll {
    pub what: String,
    pub stat: Stat,
    pub base: i32,
    /// Everything that moved the target; positive helps.
    pub factors: Vec<(String, i32)>,
    pub target: i32,
    pub rolled: i32,
    pub band: Band,
}
impl Roll {
    pub fn line(&self) -> String {
        format!("[{}: needed {}, rolled {}. {}.]", self.stat.name(), self.target, self.rolled, self.band.name())
    }
}

/// How far a stat moves the target. 10 is ordinary.
pub fn bonus(stat: i32) -> i32 {
    (stat - 10).clamp(-9, 12)
}

/// The referee's say is limited: at most five factors, 4 points each, 8 in all.
pub fn trim_factors(f: &[(String, i32)]) -> Vec<(String, i32)> {
    let mut sum = 0i32;
    let mut out = vec![];
    for (why, n) in f.iter().filter(|f| f.1 != 0).take(5) {
        let n = (*n).clamp(-4, 4);
        let n = (sum + n).clamp(-8, 8) - sum;
        if n != 0 {
            sum += n;
            out.push((why.clone(), n));
        }
    }
    out
}

pub fn check(
    rng: &mut Rng,
    what: &str,
    stat: Stat,
    base: i32,
    who: &Actor,
    against: Option<(&Actor, Stat)>,
    factors: &[(String, i32)],
) -> Roll {
    let mut all = trim_factors(factors);
    let mine = bonus(who.stat(stat)) + (who.level - 1).clamp(0, 6);
    if mine != 0 {
        all.push((stat.name().to_string(), mine));
    }
    if let Some((foe, s)) = against {
        let theirs = bonus(foe.stat(s)) + (foe.level - 1).clamp(0, 6);
        if theirs != 0 {
            all.push((format!("{}'s {}", foe.name, s.name()), -theirs));
        }
    }
    if who.hp * 4 <= who.max_hp() {
        all.push(("badly hurt".into(), -2));
    }
    let target = (base - all.iter().map(|f| f.1).sum::<i32>()).clamp(4, 38);
    let rolled = rng.two_d20();
    Roll { what: what.into(), stat, base, factors: all, target, rolled, band: band(rolled, target) }
}

pub fn band(rolled: i32, target: i32) -> Band {
    // Disaster needs a low roll as well as a miss; triumph a high one as well as a hit.
    if rolled >= target {
        if rolled >= 34.max(target) || rolled >= target + 14 { Band::Triumph } else { Band::Success }
    } else if rolled <= 8 || rolled <= target - 18 {
        Band::Disaster
    } else {
        Band::Failure
    }
}
