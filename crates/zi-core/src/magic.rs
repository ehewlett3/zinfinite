//! Spells, and what becomes of a person when their body changes.
//!
//! Anybody can cast: the player, companions, enemies. Anybody can be the target, the caster
//! included. A disaster turns the spell back on whoever cast it.

use crate::dice::{Band, Rng, Roll, check, trim_factors};
use crate::event::Event;
use crate::model::*;
use crate::tick::{cap_first, the};
use crate::world::World;

pub struct Cast {
    pub caster: Id,
    pub target: Id,
    pub roll: Roll,
    pub events: Vec<Event>,
    pub text: String,
    pub felled: bool,
}

/// Why `who` can't cast this now, or `None` if they can.
pub fn cant_cast(who: &Actor, s: &Spell) -> Option<String> {
    if !s.innate && !who.can(Cap::Speak) {
        return Some(format!("You have no voice to speak the words of {}.", s.name));
    }
    if who.power < s.cost {
        return Some(format!(
            "You haven't the power left for {} (it needs {}, you have {}).",
            s.name, s.cost, who.power
        ));
    }
    None
}

fn you(id: &str, a: &Actor) -> String {
    if id == PC { "you".into() } else { the(&a.name) }
}
fn verb(id: &str, one: &str, many: &str) -> String {
    if id == PC { many.into() } else { one.into() }
}

/// Puts somebody into a new body (or, with `None`, back into their own), and works out what
/// happens to everything they were wearing and holding and who saw it happen.
pub fn reshape(w: &World, who: &Actor, form: Option<Form>) -> (String, Vec<Event>) {
    let new = form.as_ref().unwrap_or(&who.base).clone();
    let name = you(&who.id, who);
    let mut text = match &form {
        // From one human body to another, "changes into a human" tells nobody anything.
        Some(f) if f.species.eq_ignore_ascii_case(&who.body().species) => {
            let v = verb(&who.id, "changes", "change");
            let kind = [f.size.name(), &f.sex, &f.species].map(str::trim).join(" ").replace("  ", " ");
            format!("{} {v} into another body, that of {}. {}", cap_first(&name), with_article(&kind), f.desc)
        }
        Some(f) => {
            format!("{} {} into {}.", cap_first(&name), verb(&who.id, "changes", "change"), with_article(&f.species))
        }
        None => {
            format!("{} {} back into {} own shape.", cap_first(&name), verb(&who.id, "changes", "change"), whose(who))
        }
    };
    let mut ev = vec![];
    for (item, what) in w.fallout(who, &new) {
        if let Some(i) = w.items.get(&item) {
            text.push_str(&format!(" {} {} {what}.", cap_first(&whose(who)), i.name));
        }
        if let Some(r) = &who.room {
            ev.push(Event::ItemMoved { item, to: Holder::Room(r.clone()) });
        }
    }
    // Without hands one small thing is kept, and it is easily forgotten which.
    if !new.caps.contains(&Cap::Grasp) && !new.caps.contains(&Cap::Incorporeal) {
        let gone: Vec<&Id> =
            ev.iter().filter_map(|e| if let Event::ItemMoved { item, .. } = e { Some(item) } else { None }).collect();
        if let Some(i) = w.carried(&who.id).iter().find(|i| !i.worn && !gone.contains(&&i.id)) {
            text.push_str(&format!(" {} {} is still held, without hands.", cap_first(&whose(who)), i.name));
        }
    }
    // Watching the change is what ties the two bodies to one person.
    if who.id == PC
        && let Some(r) = &who.room
    {
        for p in w.people_in(r) {
            for s in [&who.body().species, &new.species] {
                ev.push(Event::Recognised { actor: p.id.clone(), species: s.clone() });
            }
        }
    }
    ev.push(Event::FormChanged { actor: who.id.clone(), form: form.map(Box::new) });
    (text, ev)
}
fn whose(a: &Actor) -> String {
    match a.they() {
        _ if a.id == PC => "your",
        "she" => "her",
        "he" => "his",
        "it" => "its",
        _ => "their",
    }
    .into()
}
pub fn with_article(s: &str) -> String {
    let l = s.to_lowercase();
    if ["a ", "an ", "the "].iter().any(|p| l.starts_with(p)) {
        s.into()
    } else if l.starts_with(['a', 'e', 'i', 'o', 'u']) {
        format!("an {s}")
    } else {
        format!("a {s}")
    }
}

/// `who` casts spell number `n` at `whom`.
pub fn cast(w: &World, rng: &mut Rng, who: &str, n: usize, whom: &str, factors: &[(String, i32)]) -> Option<Cast> {
    let (a, d) = (w.actors.get(who)?, w.actors.get(whom)?);
    let s = a.spells.get(n)?;
    if a.dead || a.hp <= 0 || d.dead || cant_cast(a, s).is_some() {
        return None;
    }
    let stat = if s.prayer { Stat::Piety } else { Stat::Iq };
    let hostile = who != whom && !s.kind_to_target;
    // Bodies resist being changed with their Vitality, minds resist with Piety, and Agility dodges fire.
    let resist = match s.kind {
        SpellKind::Transform => Stat::Vitality,
        SpellKind::Harm => Stat::Agility,
        _ => Stat::Piety,
    };
    let base = if hostile { 19 } else { 12 };
    let roll =
        check(rng, &format!("cast {}", s.name), stat, base, a, hostile.then_some((d, resist)), &trim_factors(factors));

    let mut ev = vec![Event::PowerChanged { actor: who.into(), by: -s.cost }];
    let mut text = format!("{} {} {}", cap_first(&you(who, a)), verb(who, "casts", "cast"), s.name);
    if who != whom {
        text.push_str(&format!(" at {}", you(whom, d)));
    }
    let mut felled = false;
    // Backfire: helpful magic simply fails, but the rest comes home.
    let backfires = roll.band == Band::Disaster && !s.kind_to_target && s.kind != SpellKind::Dispel;
    let lands_on = if backfires { a } else { d };
    if !roll.band.good() && !backfires {
        text.push_str(if hostile { ", and it is shrugged off." } else { ", and nothing comes of it." });
    } else {
        text.push_str(if backfires { ". It goes wrong and rebounds!" } else { "." });
        let id = lands_on.id.clone();
        let much = if roll.band == Band::Triumph { 2 } else { 1 };
        let until = (s.minutes > 0).then(|| w.clock + s.minutes * much as i64);
        match s.kind {
            SpellKind::Harm => {
                let hurt = rng.die(s.die.max(2)) + if much == 2 { s.die / 2 } else { 0 };
                felled = lands_on.hp <= hurt;
                text.push_str(&format!(
                    " {} {} {hurt} damage.",
                    cap_first(&you(&id, lands_on)),
                    verb(&id, "takes", "take")
                ));
                ev.push(Event::HpChanged { actor: id.clone(), by: -hurt });
                if felled {
                    text.push_str(&format!(" {} {} down.", cap_first(&you(&id, lands_on)), verb(&id, "goes", "go")));
                    if id != PC {
                        ev.push(Event::Beaten { actor: id });
                    }
                }
            }
            SpellKind::Heal => {
                let good = rng.die(s.die.max(4)) * much + 1;
                text.push_str(&format!(" {} {} better.", cap_first(&you(&id, lands_on)), verb(&id, "looks", "feel")));
                ev.push(Event::HpChanged { actor: id, by: good });
            }
            SpellKind::Condition => {
                if let Some(c) = &s.condition {
                    text.push_str(&format!(
                        " {} {} {}.",
                        cap_first(&you(&id, lands_on)),
                        verb(&id, "is", "are"),
                        c.name.to_lowercase()
                    ));
                    ev.push(Event::ConditionAdded { actor: id, condition: Condition { until, ..c.clone() } });
                }
            }
            SpellKind::Transform => {
                if let Some(f) = &s.form {
                    let mut f = Form { until, ..f.clone() };
                    if f.way_back.is_empty() {
                        f.way_back = "any spell that undoes magic, or whoever cast it".into();
                    }
                    let (t, e) = reshape(w, lands_on, Some(f));
                    text.push(' ');
                    text.push_str(&t);
                    ev.extend(e);
                }
            }
            SpellKind::Dispel => {
                for c in &lands_on.conditions {
                    ev.push(Event::ConditionEnded { actor: id.clone(), name: c.name.clone() });
                }
                if lands_on.form.is_some() {
                    let (t, e) = reshape(w, lands_on, None);
                    text.push(' ');
                    text.push_str(&t);
                    ev.extend(e);
                }
            }
        }
    }
    Some(Cast { caster: who.into(), target: whom.into(), roll, events: ev, text, felled })
}

/// What an enemy caster does this round: heal if hurt, get out of a bad shape, change or hinder
/// the player if that hasn't been done yet, otherwise mostly fire. `None` means use a weapon.
pub fn choose(w: &World, rng: &mut Rng, a: &Actor) -> Option<(usize, Id)> {
    let me = w.pc();
    let can = |s: &Spell| cant_cast(a, s).is_none();
    let find = |f: &dyn Fn(&Spell) -> bool| a.spells.iter().position(|s| can(s) && f(s));
    if a.hp * 2 < a.max_hp()
        && let Some(i) = find(&|s| s.kind == SpellKind::Heal)
    {
        return Some((i, a.id.clone()));
    }
    if a.form.is_some()
        && !a.conditions.is_empty()
        && let Some(i) = find(&|s| s.kind == SpellKind::Dispel)
    {
        return Some((i, a.id.clone()));
    }
    let roll = rng.die(6);
    if roll <= 3
        && me.form.is_none()
        && let Some(i) = find(&|s| s.kind == SpellKind::Transform && !s.kind_to_target)
    {
        return Some((i, PC.into()));
    }
    // A shape-changer fights in the better shape.
    if roll <= 4
        && a.form.is_none()
        && let Some(i) = find(&|s| s.kind == SpellKind::Transform && s.kind_to_target)
    {
        return Some((i, a.id.clone()));
    }
    if roll <= 4
        && let Some(i) = find(&|s| {
            s.kind == SpellKind::Condition
                && !s.kind_to_target
                && s.condition.as_ref().is_some_and(|c| !me.conditions.iter().any(|m| m.name == c.name))
        })
    {
        return Some((i, PC.into()));
    }
    if roll <= 5 {
        return find(&|s| s.kind == SpellKind::Harm).map(|i| (i, PC.into()));
    }
    None
}
