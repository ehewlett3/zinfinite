//! One exchange of blows at a time, and making sure a fight is worth having before it exists.

use crate::dice::{Band, Rng, Roll, band, trim_factors};
use crate::event::Event;
use crate::model::*;
use crate::world::World;

pub struct Blow {
    pub attacker: Id,
    pub target: Id,
    pub weapon: String,
    pub roll: Roll,
    pub damage: i32,
    /// The target went down.
    pub felled: bool,
    /// The target has had enough: hurt, still standing, and unwilling to go on.
    pub broke: bool,
}

/// Used by [`forecast`]: what somebody is worth in a fight.
struct Side {
    attack: i32,
    defence: i32,
    die: i32,
    push: i32,
    armour: i32,
}
fn side(w: &World, a: &Actor) -> Side {
    let best = a.stat(Stat::Strength).max(a.stat(Stat::Agility));
    Side {
        attack: (best - 10) / 2 + a.level - 1,
        defence: (a.stat(Stat::Agility) - 10) / 2 + a.level - 1,
        // A fire-thrower is as dangerous as their fire.
        die: a
            .spells
            .iter()
            .filter(|s| s.kind == SpellKind::Harm && s.cost <= a.max_power())
            .map(|s| s.die)
            .fold(w.weapon(a).1, i32::max),
        push: ((a.stat(Stat::Strength) - 10) / 3).max(-1),
        armour: w.armour(a).min(8),
    }
}
fn target_number(att: &Side, def: &Side) -> i32 {
    (19 + def.defence + def.armour - att.attack).clamp(6, 36)
}
/// A blow lands with the weapon in hand, not the best spell they know.
fn armed(w: &World, a: &Actor) -> Side {
    Side { die: w.weapon(a).1, ..side(w, a) }
}
fn harm(rng: &mut Rng, att: &Side, b: Band) -> i32 {
    match b {
        Band::Triumph => rng.die(att.die) + att.die / 2 + att.push.max(0) + 1,
        Band::Success => (rng.die(att.die) + att.push).max(1),
        _ => 0,
    }
}

/// `who` strikes at `whom`. Returns what happened and the events that make it so.
pub fn exchange(
    w: &World,
    rng: &mut Rng,
    who: &str,
    whom: &str,
    factors: &[(String, i32)],
) -> Option<(Blow, Vec<Event>)> {
    let (a, d) = (w.actors.get(who)?, w.actors.get(whom)?);
    if a.dead || d.dead || a.hp <= 0 {
        return None;
    }
    let (sa, sd) = (armed(w, a), side(w, d));
    let mut all = trim_factors(factors);
    let base = target_number(&sa, &sd);
    let target = (base - all.iter().map(|f| f.1).sum::<i32>()).clamp(4, 38);
    let rolled = rng.two_d20();
    let b = band(rolled, target);
    let damage = harm(rng, &sa, b);
    all.insert(0, (format!("{}'s guard", d.name), 0));
    let stat = if a.stat(Stat::Agility) > a.stat(Stat::Strength) { Stat::Agility } else { Stat::Strength };
    let left = d.hp - damage;
    let felled = left <= 0;
    let fearless = whom == PC || d.mind.as_ref().is_some_and(|m| m.feeling <= -5);
    let broke =
        !felled && damage > 0 && !fearless && left * 3 <= d.max_hp() && rng.two_d20() > 10 + d.stat(Stat::Piety);
    let mut ev = vec![];
    if damage > 0 {
        ev.push(Event::HpChanged { actor: whom.into(), by: -damage });
    }
    if felled && whom != PC {
        // Out of the fight. Whether they are dead is a question for the story, not the dice.
        ev.push(Event::Beaten { actor: whom.into() });
    }
    if broke {
        ev.push(Event::Beaten { actor: whom.into() });
    }
    if b == Band::Disaster && who == PC {
        ev.push(Event::HpChanged { actor: PC.into(), by: -1 });
    }
    let (weapon, _) = w.weapon(a);
    let roll = Roll { what: format!("attack {}", d.name), stat, base, factors: all, target, rolled, band: b };
    Some((Blow { attacker: who.into(), target: whom.into(), weapon, roll, damage, felled, broke }, ev))
}

/// Fights it out many times on paper. Returns the share of fights the player loses, in percent.
pub fn forecast(w: &World, foes: &[&Actor], rounds: u32) -> i32 {
    let me = w.pc();
    let mine = side(w, me);
    let theirs: Vec<Side> = foes.iter().map(|f| side(w, f)).collect();
    let mut rng = Rng::new(0x5eed);
    let mut lost = 0;
    for _ in 0..rounds {
        let mut hp = me.max_hp();
        let mut foe: Vec<i32> = foes.iter().map(|f| f.max_hp()).collect();
        for _ in 0..60 {
            if let Some(i) = foe.iter().position(|h| *h > 0) {
                let t = target_number(&mine, &theirs[i]);
                let r = rng.two_d20();
                foe[i] -= harm(&mut rng, &mine, band(r, t));
                if foe[i] > 0 && foe[i] * 3 <= foes[i].max_hp() && rng.two_d20() > 10 + foes[i].stat(Stat::Piety) {
                    foe[i] = 0;
                }
            } else {
                break;
            }
            for (i, s) in theirs.iter().enumerate() {
                if foe[i] > 0 {
                    let r = rng.two_d20();
                    hp -= harm(&mut rng, s, band(r, target_number(s, &mine)));
                }
            }
            if hp <= 0 {
                lost += 1;
                break;
            }
        }
    }
    lost * 100 / rounds.max(1) as i32
}

/// Weakens a would-be opponent until the player can expect to survive meeting them.
pub fn fit_to_player(w: &World, mut foe: Actor, boss: bool, danger: &str) -> Actor {
    let limit = match (danger, boss) {
        ("gentle", false) => 12,
        ("gentle", true) => 25,
        ("harsh", false) => 35,
        ("harsh", true) => 50,
        (_, false) => 25,
        (_, true) => 40,
    };
    for _ in 0..24 {
        foe.hp = foe.max_hp();
        if forecast(w, &[&foe], 1000) <= limit {
            break;
        }
        if foe.level > 1 {
            foe.level -= 1;
        } else {
            for s in foe.spells.iter_mut().filter(|s| s.kind == SpellKind::Harm) {
                s.die = (s.die - 1).max(2);
            }
            for s in [Stat::Strength, Stat::Agility, Stat::Vitality] {
                let v = foe.stats.entry(s).or_insert(10);
                *v = (*v - 1).max(3);
            }
            if let Some((_, d)) = &mut foe.base.natural_weapon {
                *d = (*d - 1).max(2);
            }
        }
    }
    foe.hp = foe.max_hp();
    foe
}
