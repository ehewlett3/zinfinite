//! Stats are worked out, never stored: person + body + conditions + what they wear.

use crate::model::*;
use crate::world::World;

/// People run from 3 to 18. Giants, dragons and the like go higher.
pub const MAX_STAT: i32 = 30;

/// One line of the /stats sheet: the total, and where each part came from.
pub struct Reckoning {
    pub total: i32,
    pub own: i32,
    pub parts: Vec<(String, i32)>,
}

impl Actor {
    pub fn body(&self) -> &Form {
        self.form.as_ref().unwrap_or(&self.base)
    }
    pub fn can(&self, c: Cap) -> bool {
        self.body().caps.contains(&c) && !self.conditions.iter().any(|x| x.blocks.contains(&c))
    }
    pub fn reckon(&self, s: Stat) -> Reckoning {
        let own = self.stats.get(&s).copied().unwrap_or(10);
        let mut parts = vec![];
        // The body speaks first, and it may have the last word: conditions still add to that.
        let shift = self.body().sets.get(&s).map(|v| v - own).unwrap_or(0) + self.body().mods.get(&s).unwrap_or(&0);
        if shift != 0 {
            parts.push((self.body().species.clone(), shift));
        }
        for c in &self.conditions {
            if let Some(m) = c.mods.get(&s).filter(|m| **m != 0) {
                parts.push((c.name.clone(), *m));
            }
        }
        let total = (own + parts.iter().map(|p| p.1).sum::<i32>()).clamp(1, MAX_STAT);
        Reckoning { total, own, parts }
    }
    pub fn stat(&self, s: Stat) -> i32 {
        self.reckon(s).total
    }
    pub fn max_hp(&self) -> i32 {
        let size = [-8, -4, 0, 6, 14][self.body().size as usize];
        (12 + self.stat(Stat::Vitality) - 10 + size + (self.level.max(1) - 1) * 4).max(3)
    }
    /// Nobody has magic power until they know some magic. It belongs to the person, not the body.
    pub fn max_power(&self) -> i32 {
        if self.spells.is_empty() {
            return 0;
        }
        let gift = self.stat(Stat::Iq).max(self.stat(Stat::Piety));
        (gift / 2 + (self.level.max(1) - 1) * 2 + 1).max(2)
    }
    /// Pounds.
    pub fn capacity(&self) -> i32 {
        let size = [1, 4, 10, 25, 60][self.body().size as usize];
        self.stat(Stat::Strength) * size / 2
    }
    pub fn they(&self) -> &str {
        self.pronouns.split('/').next().filter(|p| !p.is_empty()).unwrap_or("they")
    }
    /// How badly hurt, in words, for prompts and for looking at people.
    pub fn health(&self) -> &'static str {
        let max = self.max_hp().max(1);
        match self.hp * 100 / max {
            _ if self.dead => "dead",
            0 => "down",
            1..=25 => "badly hurt",
            26..=60 => "wounded",
            61..=95 => "scratched",
            _ => "unhurt",
        }
    }
}

impl World {
    pub fn load(&self, actor: &str) -> i32 {
        fn weigh(w: &World, h: &Holder, depth: u8) -> i32 {
            if depth > 8 {
                return 0;
            }
            w.held_by(h).map(|i| i.weight + weigh(w, &Holder::Item(i.id.clone()), depth + 1)).sum()
        }
        weigh(self, &Holder::Actor(actor.into()), 0)
    }
    pub fn armour(&self, actor: &Actor) -> i32 {
        actor.body().armour + self.carried(&actor.id).iter().filter(|i| i.worn).map(|i| i.armour).sum::<i32>()
    }
    /// The weapon they would reach for: name and damage die.
    pub fn weapon(&self, actor: &Actor) -> (String, i32) {
        let natural = actor.body().natural_weapon.clone().unwrap_or_else(|| ("bare hands".into(), 3));
        if !actor.can(Cap::Grasp) {
            return natural;
        }
        self.carried(&actor.id)
            .into_iter()
            .filter(|i| i.damage > natural.1)
            .max_by_key(|i| i.damage)
            .map(|i| (i.name.clone(), i.damage))
            .unwrap_or(natural)
    }
    /// Why the actor can't pick this up, or `None` if they can.
    pub fn cant_take(&self, who: &Actor, item: &Item) -> Option<String> {
        if !item.portable {
            return Some(format!("The {} isn't something you can carry off.", item.name));
        }
        if who.can(Cap::Incorporeal) && !who.can(Cap::Grasp) {
            return Some(format!("You pass straight through the {}.", item.name));
        }
        // No hands: a mouth or claw can manage one small thing at a time.
        if !who.can(Cap::Grasp) {
            if item.size > who.body().size.min(Size::Small) || item.weight > who.capacity().max(1) {
                return Some(format!("Without hands you can't manage the {}.", item.name));
            }
            if let Some(i) = self.carried(&who.id).iter().find(|i| !i.worn) {
                return Some(format!("Without hands you can only carry one thing, and you have the {}.", i.name));
            }
        }
        if item.weight > who.capacity() {
            return Some(format!("The {} is far too heavy for you.", item.name));
        }
        if self.load(&who.id) + item.weight > who.capacity() {
            return Some("You're carrying too much already.".into());
        }
        None
    }
    /// What happens to clothes and belongings when a body changes: (item, what became of it).
    pub fn fallout(&self, who: &Actor, new: &Form) -> Vec<(Id, &'static str)> {
        let old = who.body();
        let mut out = vec![];
        let hands = new.caps.contains(&Cap::Grasp);
        let mut mouthful = false;
        for i in self.carried(&who.id) {
            if i.worn {
                // As in a fairy tale: giants and thumb-high people are dressed, whatever they wore before.
                if hands && i.armour == 0 && !new.caps.contains(&Cap::Incorporeal) {
                    continue;
                }
                if new.size > old.size && !matches!(i.slot.as_str(), "cloak" | "back") {
                    out.push((
                        i.id.clone(),
                        if i.armour > 0 { "bursts its straps and falls" } else { "no longer fits and is left behind" },
                    ));
                } else if new.size < old.size || !hands || new.caps.contains(&Cap::Incorporeal) {
                    out.push((i.id.clone(), "slides off, no longer fitting"));
                }
            } else if new.caps.contains(&Cap::Incorporeal)
                || (!hands && (mouthful || i.size > new.size.min(Size::Small)))
            {
                out.push((i.id.clone(), "drops to the ground"));
            } else if !hands {
                mouthful = true;
            }
        }
        out
    }
}
