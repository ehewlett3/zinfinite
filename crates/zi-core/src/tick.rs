//! Everyone else's turn. Plans are carried out by code; a model is asked only for new plans.

use crate::combat::exchange;
use crate::dice::Rng;
use crate::event::Event;
use crate::model::*;
use crate::world::World;

#[derive(Debug, Default, Clone)]
pub struct Tick {
    pub events: Vec<Event>,
    /// Things the player sees happen, already in plain English.
    pub seen: Vec<String>,
    /// People who need a new plan.
    pub idle: Vec<Id>,
}

/// "The" for a description, nothing for a name.
pub fn the(name: &str) -> String {
    if let Some(rest) = name.strip_prefix("The ") {
        return format!("the {rest}");
    }
    let first = name.chars().next().unwrap_or('x');
    if first.is_uppercase() || name.starts_with("the ") { name.into() } else { format!("the {name}") }
}
pub fn cap_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}
fn from_side(label: &str) -> String {
    match label {
        "up" => "from above".into(),
        "down" => "from below".into(),
        "in" => "from inside".into(),
        "out" => "from outside".into(),
        l if crate::world::direction(l).is_some() => format!("from the {l}"),
        _ => String::new(),
    }
}
fn to_side(label: &str) -> String {
    match crate::world::direction(label) {
        Some("up") => "upward".into(),
        Some("down") => "downward".into(),
        Some("in") => "inside".into(),
        Some("out") => "outside".into(),
        Some(l) => l.into(),
        None => label.to_lowercase(),
    }
}

/// Runs one turn for everybody but the player. `busy` are people already dealt with this turn.
pub fn tick(start: &World, rng: &mut Rng, busy: &[Id]) -> Tick {
    let mut w = start.clone();
    let mut t = Tick::default();
    let ids: Vec<Id> = w.actors.keys().filter(|i| *i != PC).cloned().collect();
    for id in ids {
        let Some(a) = w.actors.get(&id).cloned() else { continue };
        let (Some(m), Some(room)) = (a.mind.as_ref(), a.room.clone()) else { continue };
        if a.dead {
            continue;
        }
        let mut ev: Vec<Event> = vec![];
        // The badly hurt mend slowly when left alone.
        if a.hp < a.max_hp() && w.turn.is_multiple_of(6) && w.foes_here().is_empty() {
            ev.push(Event::HpChanged { actor: id.clone(), by: 1 });
        }
        if a.hp <= 0 || !a.can(Cap::Walk) || busy.contains(&id) {
            commit(&mut w, &mut t, ev);
            continue;
        }
        let with_pc = room == w.here_id();
        // Enemies who can see you act on it; companions keep up.
        if m.stance == Stance::Hostile && !m.beaten && with_pc && w.pc().hp > 0 {
            if let Some((n, target)) = crate::magic::choose(&w, rng, &a) {
                if let Some(c) = crate::magic::cast(&w, rng, &id, n, &target, &[]) {
                    t.seen.push(c.text);
                    ev.extend(c.events);
                }
            } else if let Some((blow, e)) = exchange(&w, rng, &id, PC, &[]) {
                t.seen.push(describe(&w, &blow));
                ev.extend(e);
            }
            commit(&mut w, &mut t, ev);
            continue;
        }
        if m.companion && !with_pc {
            let here = w.here_id();
            if let Some(next) = w.path(&a, &room, &here, false).and_then(|p| p.first().cloned()) {
                go(&w, &mut t, &a, &room, &next, &mut ev);
            }
            commit(&mut w, &mut t, ev);
            continue;
        }
        let Some(step) = m.plan.first().cloned() else {
            if !m.companion {
                t.idle.push(id.clone());
            }
            commit(&mut w, &mut t, ev);
            continue;
        };
        let done = Event::StepDone { actor: id.clone() };
        let toward = |w: &World, goal: &str| w.path(&a, &room, goal, false).and_then(|p| p.first().cloned());
        match step.act {
            Act::Go => {
                if step.target == room {
                    ev.push(done);
                } else if let Some(n) = toward(&w, &step.target) {
                    go(&w, &mut t, &a, &room, &n, &mut ev);
                    if n == step.target {
                        ev.push(done);
                    }
                } else {
                    // No way there: give up the whole plan and think again.
                    ev.push(Event::PlanSet { actor: id.clone(), goal: String::new(), plan: vec![], turn: w.turn });
                }
            }
            Act::Wait | Act::Guard | Act::Work | Act::Sleep => {
                if step.turns <= 1 {
                    ev.push(done);
                } else {
                    ev.push(Event::StepSpent { actor: id.clone() });
                }
            }
            Act::Fetch => match (w.room_of(&step.target), w.carrier_of(&step.target), w.items.get(&step.target)) {
                (_, Some(c), _) if c == id => ev.push(done),
                (Some(r), None, Some(i)) if r == room && w.cant_take(&a, i).is_none() => {
                    if with_pc && w.lit() {
                        t.seen.push(format!("{} picks up the {}.", cap_first(&the(&a.name)), i.name));
                    }
                    ev.push(Event::ItemMoved { item: i.id.clone(), to: Holder::Actor(id.clone()) });
                    ev.push(done);
                }
                (Some(r), None, Some(_)) if r != room => match toward(&w, &r) {
                    Some(n) => go(&w, &mut t, &a, &room, &n, &mut ev),
                    None => ev.push(done),
                },
                _ => ev.push(done),
            },
            Act::Give | Act::Talk | Act::Attack | Act::Follow => {
                let whom = if step.act == Act::Give { &step.to } else { &step.target };
                match w.actors.get(whom).filter(|b| !b.dead).cloned() {
                    None => ev.push(done),
                    Some(b) if b.room.as_ref() == Some(&room) => match step.act {
                        Act::Give => {
                            if let Some(i) = w.items.get(&step.target).filter(|i| i.holder == Holder::Actor(id.clone()))
                            {
                                if with_pc {
                                    let whom = if b.id == PC { "you".into() } else { the(&b.name) };
                                    t.seen.push(format!("{} hands {} the {}.", cap_first(&the(&a.name)), whom, i.name));
                                }
                                ev.push(Event::ItemMoved { item: i.id.clone(), to: Holder::Actor(b.id.clone()) });
                            }
                            ev.push(done);
                        }
                        Act::Talk if b.id == PC => {
                            // Speaking to the player needs words, which the referee will find.
                            t.seen.push(format!("{} wants a word with you.", cap_first(&the(&a.name))));
                            ev.push(done);
                        }
                        Act::Talk => {
                            let talk = |a: &Actor, b: &Actor| {
                                format!("{} and {} talk in low voices.", cap_first(&the(&a.name)), the(&b.name))
                            };
                            // Both may have meant to talk to the other.
                            if with_pc && !t.seen.contains(&talk(&b, &a)) {
                                t.seen.push(talk(&a, &b));
                            }
                            // News travels one thing at a time.
                            let theirs = b.mind.as_ref().map(|m| m.knows.clone()).unwrap_or_default();
                            if let Some(f) = m.knows.iter().rev().find(|f| !theirs.contains(f)) {
                                ev.push(Event::Learned { actor: b.id.clone(), fact: f.clone() });
                            }
                            ev.push(done);
                        }
                        Act::Attack if b.id == PC => {
                            t.seen.push(format!("{} turns on you!", cap_first(&the(&a.name))));
                            ev.push(Event::StanceSet { actor: id.clone(), stance: Stance::Hostile });
                            ev.push(done);
                        }
                        Act::Attack => {
                            if let Some((blow, e)) = exchange(&w, rng, &id, &b.id, &[]) {
                                if with_pc {
                                    t.seen.push(describe(&w, &blow));
                                }
                                if blow.felled || blow.broke {
                                    ev.push(done);
                                }
                                ev.extend(e);
                            } else {
                                ev.push(done);
                            }
                        }
                        _ => {
                            ev.push(if step.turns <= 1 { done } else { Event::StepSpent { actor: id.clone() } });
                        }
                    },
                    Some(b) => match b.room.as_deref().and_then(|r| toward(&w, r)) {
                        Some(n) => go(&w, &mut t, &a, &room, &n, &mut ev),
                        None => ev.push(done),
                    },
                }
            }
            Act::Flee => {
                let away = w.rooms.get(&room).and_then(|r| {
                    r.exits.iter().find_map(|x| match &x.to {
                        ExitTo::Room { id } if w.blocked(&a, x).is_none() => Some(id.clone()),
                        _ => None,
                    })
                });
                if let Some(n) = away {
                    go(&w, &mut t, &a, &room, &n, &mut ev);
                }
                ev.push(done);
            }
        }
        commit(&mut w, &mut t, ev);
    }
    let mut ev = vec![];
    // The player mends slowly too, given peace.
    if w.turn.is_multiple_of(5) && w.foes_here().is_empty() && (1..w.pc().max_hp()).contains(&w.pc().hp) {
        ev.push(Event::HpChanged { actor: PC.into(), by: 1 });
    }
    // Things that wear off by themselves.
    for a in w.actors.values() {
        for c in a.conditions.iter().filter(|c| c.until.is_some_and(|u| u <= w.clock)) {
            if a.id == PC {
                t.seen.push(format!("You are no longer {}.", c.name.to_lowercase()));
            }
            ev.push(Event::ConditionEnded { actor: a.id.clone(), name: c.name.clone() });
        }
        if a.form.as_ref().and_then(|f| f.until).is_some_and(|u| u <= w.clock) {
            let (text, e) = crate::magic::reshape(&w, a, None);
            if a.id == PC || (a.room.as_deref() == Some(&w.here_id()) && w.lit()) {
                t.seen.push(text);
            }
            ev.extend(e);
        }
        // Magic power comes back with time, faster asleep or at rest than in a fight.
        if a.power < a.max_power() && w.turn.is_multiple_of(4) && !a.dead && w.foes_here().is_empty() {
            ev.push(Event::PowerChanged { actor: a.id.clone(), by: 1 });
        }
    }
    commit(&mut w, &mut t, ev);
    t
}

fn commit(w: &mut World, t: &mut Tick, ev: Vec<Event>) {
    for e in &ev {
        w.apply(e);
    }
    t.events.extend(ev);
}

fn go(w: &World, t: &mut Tick, a: &Actor, from: &str, to: &str, ev: &mut Vec<Event>) {
    let here = w.here_id();
    if w.lit() {
        if from == here {
            let by = w.way(from, to).map(to_side).unwrap_or_default();
            t.seen.push(format!("{} leaves {by}.", cap_first(&the(&a.name))).replace(" .", "."));
        } else if to == here {
            let by = w.way(to, from).map(from_side).unwrap_or_default();
            // Somebody at the player's heels needn't be announced in every room like a stranger.
            let m = a.mind.as_ref();
            let step = m.and_then(|m| m.plan.first());
            if m.is_some_and(|m| m.companion) || step.is_some_and(|s| s.act == Act::Follow && s.target == PC) {
                t.seen.push(format!("{} follows you.", cap_first(&the(&a.name))));
                ev.push(Event::ActorMoved { actor: a.id.clone(), room: to.into() });
                return;
            }
            t.seen.push(format!("{} arrives {by}.", cap_first(&the(&a.name))).replace(" .", "."));
        }
    }
    ev.push(Event::ActorMoved { actor: a.id.clone(), room: to.into() });
}

pub fn describe(w: &World, b: &crate::combat::Blow) -> String {
    use crate::dice::Band;
    let name = |id: &str| {
        if id == PC { "you".to_string() } else { w.actors.get(id).map(|a| the(&a.name)).unwrap_or_default() }
    };
    let (a, d) = (name(&b.attacker), name(&b.target));
    if let Some(s) = w.realm().and_then(|r| r.blows.get(&b.attacker)) {
        let from = if b.felled && !s.fells.is_empty() {
            &s.fells
        } else if b.damage > 0 {
            &s.hits
        } else {
            &s.misses
        };
        if !from.is_empty() {
            let told = &from[(w.turn as usize * 7 + b.roll.rolled as usize) % from.len()];
            return cap_first(&told.replace("{foe}", &d).replace("{weapon}", &b.weapon));
        }
    }
    let pc = b.attacker == PC;
    let v = |s: &str, p: &str| if pc { p.to_string() } else { s.to_string() };
    let mut s = match b.roll.band {
        Band::Triumph => format!("{a} {} {d} hard with {}", v("catches", "catch"), art(&b.weapon)),
        Band::Success => format!("{a} {} {d} with {}", v("hits", "hit"), art(&b.weapon)),
        Band::Failure => format!("{a} {} at {d} and {}", v("swings", "swing"), v("misses", "miss")),
        Band::Disaster => format!("{a} {} at {d} and {} badly off balance", v("lunges", "lunge"), v("goes", "go")),
    };
    if b.damage > 0 {
        s.push_str(&format!(" ({} damage)", b.damage));
    }
    s.push('.');
    if b.felled {
        s.push_str(&if b.target == PC { " You go down.".into() } else { format!(" {} goes down.", cap_first(&d)) });
    } else if b.broke {
        s.push_str(&format!(" {} has had enough and backs away.", cap_first(&d)));
    }
    cap_first(&s)
}
fn art(weapon: &str) -> String {
    let plural = weapon.ends_with('s') && !weapon.ends_with("ss");
    if plural || weapon.starts_with(['a', 'e', 'i', 'o', 'u']) && plural {
        weapon.into()
    } else if weapon.starts_with(['a', 'e', 'i', 'o', 'u']) {
        format!("an {weapon}")
    } else {
        format!("a {weapon}")
    }
}
