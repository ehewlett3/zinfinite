//! The only things a model can do to the world. Each operation is checked against the rules as
//! they stand after the one before it, and refused with a reason if it breaks them.

use crate::lax;
use crate::spec::*;
use serde::{Deserialize, Serialize};
use zi_core::combat::fit_to_player;
use zi_core::dice::Rng;
use zi_core::magic::reshape;
use zi_core::*;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Op {
    #[serde(deserialize_with = "lax::text")]
    pub op: String,
    #[serde(deserialize_with = "lax::text")]
    pub who: String,
    #[serde(deserialize_with = "lax::text")]
    pub target: String,
    #[serde(deserialize_with = "lax::text")]
    pub to: String,
    #[serde(deserialize_with = "lax::text")]
    pub text: String,
    #[serde(deserialize_with = "lax::number")]
    pub n: i32,
    /// For reveal_exit: what shuts it, as in "a padlocked plank door", and what opens that.
    #[serde(deserialize_with = "lax::text")]
    pub barrier: String,
    #[serde(deserialize_with = "lax::text")]
    pub key: String,
    #[serde(deserialize_with = "lax::any")]
    pub item: Option<ItemSpec>,
    #[serde(deserialize_with = "lax::any")]
    pub person: Option<PersonSpec>,
    #[serde(deserialize_with = "lax::any")]
    pub form: Option<FormSpec>,
    #[serde(deserialize_with = "lax::any")]
    pub condition: Option<ConditionSpec>,
    #[serde(deserialize_with = "lax::any")]
    pub spell: Option<SpellSpec>,
}

/// What a set of operations came to.
#[derive(Debug, Default)]
pub struct Applied {
    pub events: Vec<Event>,
    /// Things code worked out that the narrator must know, such as clothes falling off.
    pub notes: Vec<String>,
    pub refused: Vec<String>,
    /// The player is to walk through this exit once everything else is settled.
    pub walk: Option<usize>,
    pub won: bool,
    pub died: bool,
}

/// Finds what a model meant: an id, a name, or an outline name.
pub fn find(w: &World, s: &str) -> Option<Id> {
    let s = s.trim().trim_matches(['[', ']']);
    if s.is_empty() {
        return None;
    }
    if w.actors.contains_key(s) || w.items.contains_key(s) || w.rooms.contains_key(s) {
        return Some(s.into());
    }
    let l = s.to_lowercase();
    if matches!(l.as_str(), "you" | "me" | "player" | "the player" | "self" | "protagonist") {
        return Some(PC.into());
    }
    let l = l.trim_start_matches("the ").trim_start_matches("a ").trim_start_matches("an ").to_string();
    let hit = |name: &str, al: &[String]| {
        name.to_lowercase().trim_start_matches("the ") == l || al.iter().any(|a| a.to_lowercase() == l)
    };
    let near: Vec<&Item> = w.reachable();
    near.iter()
        .find(|i| hit(&i.name, &i.aliases))
        .map(|i| i.id.clone())
        .or_else(|| w.people_here().iter().find(|a| hit(&a.name, &a.aliases)).map(|a| a.id.clone()))
        .or_else(|| w.actors.values().find(|a| hit(&a.name, &a.aliases)).map(|a| a.id.clone()))
        .or_else(|| {
            w.items.values().filter(|i| i.holder != Holder::Gone).find(|i| hit(&i.name, &[])).map(|i| i.id.clone())
        })
        .or_else(|| {
            w.rooms.values().find(|r| r.name.to_lowercase().trim_start_matches("the ") == l).map(|r| r.id.clone())
        })
        .or_else(|| w.find_by_plot(s))
}

pub fn apply_all(start: &World, ops: &[Op]) -> Applied {
    let mut w = start.clone();
    let mut out = Applied::default();
    for o in ops.iter().take(24) {
        // Once the player is on the way out, what lies beyond is for the room builder.
        if out.walk.is_some() && ["create_person", "create_item", "change_room", "reveal_exit"].contains(&o.op.as_str())
        {
            continue;
        }
        match one(&w, o, &mut out) {
            Ok(ev) => {
                for e in ev {
                    w.apply(&e);
                    out.events.push(e);
                }
            }
            Err(why) => out.refused.push(format!("{} {} {}: {why}", o.op, o.who, o.target)),
        }
    }
    out
}

/// What a model may not do to a world that was written in advance.
fn written(w: &World, o: &Op) -> Result<(), String> {
    let op = o.op.trim().to_lowercase();
    if ["reveal_exit", "create_person", "milestone", "award", "carry_off", "learn_spell", "change_stat"]
        .contains(&op.as_str())
    {
        return Err("this world is as it was written".into());
    }
    let subject = if o.target.is_empty() { &o.who } else { &o.target };
    let Some(id) = find(w, subject) else { return Ok(()) };
    if let Some(i) = w.items.get(&id) {
        if i.hidden {
            return Err("it hasn't been found".into());
        }
        if (i.points > 0 || i.home > 0) && ["destroy", "change_item"].contains(&op.as_str()) {
            return Err("it is needed as it is".into());
        }
    }
    if op == "move" && w.actors.contains_key(&id) && id != PC
        || op == "move" && !matches!(o.who.as_str(), "" | PC | "you")
    {
        return Err("they keep to their place".into());
    }
    Ok(())
}

fn one(w: &World, o: &Op, out: &mut Applied) -> Result<Vec<Event>, String> {
    let who_id = if o.who.is_empty() { PC.to_string() } else { find(w, &o.who).ok_or("who is that?")? };
    let who = w.actors.get(&who_id).ok_or("that isn't a person");
    let room = |a: &Actor| a.room.clone().unwrap_or_else(|| w.here_id());
    let item = |s: &str| -> Result<&Item, String> {
        find(w, s)
            .and_then(|i| w.items.get(&i))
            .filter(|i| i.holder != Holder::Gone)
            .ok_or(format!("no such thing: {s}"))
    };
    let person = |s: &str| -> Result<&Actor, String> {
        find(w, s).and_then(|i| w.actors.get(&i)).ok_or(format!("no such person: {s}"))
    };
    // Most operations name their subject in `target`; some models put it in `who`.
    let subject = if o.target.is_empty() { o.who.as_str() } else { o.target.as_str() };
    let text = clip(&o.text, 500);
    if w.realm().is_some() {
        written(w, o)?;
    }

    Ok(match o.op.trim().to_lowercase().as_str() {
        "move" => {
            let a = who?;
            let here = a.room.clone().ok_or("they are nowhere yet")?;
            let goal = if o.to.is_empty() { &o.target } else { &o.to };
            let r = w.rooms.get(&here).ok_or("no room")?;
            let exit = r.exits.iter().position(|x| {
                x.label.eq_ignore_ascii_case(goal)
                    || world::direction(goal).is_some_and(|d| x.label == d)
                    || matches!(&x.to, ExitTo::Room { id } if find(w, goal).as_deref() == Some(id))
            });
            if a.id == PC {
                let Some(i) = exit else {
                    // A cellar door the text mentions but nobody listed as a way out: now it is one.
                    let far = find(w, goal).is_some_and(|g| w.rooms.contains_key(&g));
                    if world::direction(goal).is_some() || goal.trim().is_empty() || far || r.exits.len() >= 9 {
                        return Err(format!("there is no way {goal} from here"));
                    }
                    let known = w.outline.places.iter().find(|p| p.name.eq_ignore_ascii_case(goal));
                    let place = known.map(|p| p.name.clone()).unwrap_or_default();
                    let hint = format!("{} {text}", goal.trim());
                    let label = clip(goal, 40).to_lowercase();
                    let to = ExitTo::Stub { hint: hint.trim().into(), place };
                    let exit = Exit { label, to, barrier: None, ..Exit::default() };
                    out.walk = Some(r.exits.len());
                    return Ok(vec![Event::ExitSet { room: r.id.clone(), exit }]);
                };
                let mut ev = vec![];
                if let Some(why) = w.blocked(a, &r.exits[i]) {
                    // A lid with no lock, and the referee has them through it: then it is open.
                    let mut x = r.exits[i].clone();
                    let shut = x.barrier.as_mut().filter(|b| !b.open && b.key.is_empty() && a.can(Cap::Grasp));
                    let Some(b) = shut else { return Err(why) };
                    b.open = true;
                    if let Some(why) = w.blocked(a, &x) {
                        return Err(why);
                    }
                    ev.push(Event::BarrierSet { room: r.id.clone(), label: x.label, open: true });
                }
                out.walk = Some(i);
                ev
            } else {
                let to = match exit.map(|i| &r.exits[i].to) {
                    Some(ExitTo::Room { id }) => id.clone(),
                    Some(_) => return Err("that way hasn't been explored".into()),
                    None => find(w, goal).filter(|g| w.rooms.contains_key(g)).ok_or("no such room")?,
                };
                vec![Event::ActorMoved { actor: a.id.clone(), room: to }]
            }
        }
        // Being carried off, falling, a door that opens somewhere else.
        "carry_off" => {
            let to = find(w, &o.to).filter(|r| w.rooms.contains_key(r)).ok_or("no such room")?;
            vec![Event::ActorMoved { actor: who?.id.clone(), room: to }]
        }
        "take" => {
            let (a, i) = (who?, item(&o.target)?);
            if let Some(why) = w.cant_take(a, i) {
                return Err(why);
            }
            if w.room_of(&i.id) != a.room {
                return Err("it isn't in the same place".into());
            }
            vec![Event::ItemMoved { item: i.id.clone(), to: Holder::Actor(a.id.clone()) }]
        }
        "drop" => {
            let (a, i) = (who?, item(&o.target)?);
            vec![Event::ItemMoved { item: i.id.clone(), to: Holder::Room(room(a)) }]
        }
        "give" => {
            let (i, b) = (item(&o.target)?, person(&o.to)?);
            if w.room_of(&i.id) != b.room {
                return Err("they aren't in the same place".into());
            }
            vec![Event::ItemMoved { item: i.id.clone(), to: Holder::Actor(b.id.clone()) }]
        }
        "put" => {
            // Thrown, pushed or rolled out by one of the ways: it lands where that leads.
            let way = |x: &&Exit| {
                x.label.eq_ignore_ascii_case(&o.to) || world::direction(&o.to).is_some_and(|d| x.label == d)
            };
            if let Some(x) = w.here().and_then(|r| r.exits.iter().filter(|x| w.holds(&x.secret)).find(way)) {
                let i = item(&o.target)?;
                let to = w.leads(x).ok_or("that way hasn't been explored")?;
                if let Some(why) = w.blocked(w.pc(), x) {
                    return Err(why);
                }
                if w.room_of(&i.id) != Some(w.here_id()) || i.scenery {
                    return Err(format!("the {} can't be sent that way", i.name));
                }
                return Ok(vec![Event::ItemMoved { item: i.id.clone(), to: Holder::Room(to.clone()) }]);
            }
            // Put down in a place is dropped there.
            if let Some(r) = find(w, &o.to).filter(|r| w.rooms.contains_key(r)) {
                let i = item(&o.target)?;
                if r != w.here_id() {
                    return Err("that is somewhere else".into());
                }
                return Ok(vec![Event::ItemMoved { item: i.id.clone(), to: Holder::Room(r) }]);
            }
            let (i, c) = (item(&o.target)?, item(&o.to)?);
            if c.container && c.locked {
                return Err(format!("the {} is locked", c.name));
            }
            vec![Event::ItemMoved { item: i.id.clone(), to: Holder::Item(c.id.clone()) }]
        }
        "wear" => vec![Event::ItemWorn { item: item(&o.target)?.id.clone(), worn: true }],
        "remove" => vec![Event::ItemWorn { item: item(&o.target)?.id.clone(), worn: false }],
        "destroy" => vec![Event::ItemMoved { item: item(&o.target)?.id.clone(), to: Holder::Gone }],
        "open" | "unlock" | "close" | "lock" => {
            let shut = matches!(o.op.as_str(), "close" | "lock");
            if let Ok(i) = item(&o.target)
                && i.container
            {
                let mut ev = vec![Event::ItemLocked { item: i.id.clone(), locked: o.op == "lock" }];
                if o.op != "unlock" {
                    ev.push(Event::ItemOpened { item: i.id.clone(), open: !shut });
                }
                return Ok(ev);
            }
            let r = w.here().ok_or("no room")?;
            let t = o.target.to_lowercase();
            let x = r
                .exits
                .iter()
                .find(|x| {
                    let b = x.barrier.as_ref().map(|b| b.desc.to_lowercase()).unwrap_or_default();
                    x.label.to_lowercase() == t
                        || (!t.is_empty() && !b.is_empty() && (b.contains(&t) || t.contains(&b)))
                })
                .filter(|x| x.barrier.is_some())
                .ok_or("nothing there to open or shut")?;
            let mut ev = vec![Event::BarrierSet { room: r.id.clone(), label: x.label.clone(), open: !shut }];
            // The other side of the same door.
            if let ExitTo::Room { id } = &x.to
                && let Some(back) = w.way(id, &r.id)
            {
                ev.push(Event::BarrierSet { room: id.clone(), label: back.into(), open: !shut });
            }
            ev
        }
        "damage" => {
            let a = person(subject)?;
            vec![Event::HpChanged { actor: a.id.clone(), by: -o.n.abs().clamp(1, 1 + a.max_hp() / 2) }]
        }
        "heal" => vec![Event::HpChanged { actor: person(subject)?.id.clone(), by: o.n.abs().clamp(1, 12) }],
        "restore_power" => vec![Event::PowerChanged { actor: person(subject)?.id.clone(), by: o.n.abs().clamp(1, 8) }],
        "kill" => {
            let a = person(subject)?;
            if a.id == PC {
                return Err("the player's death is for the rules to decide".into());
            }
            if a.hp > 0 && a.hp * 3 > a.max_hp() {
                return Err("they are in no state to die so easily".into());
            }
            vec![Event::Died { actor: a.id.clone() }]
        }
        "add_condition" => {
            let c = o.condition.as_ref().ok_or("no condition given")?.make(w.clock);
            if c.name.is_empty() {
                return Err("the condition has no name".into());
            }
            vec![Event::ConditionAdded { actor: person(subject)?.id.clone(), condition: c }]
        }
        "end_condition" => vec![Event::ConditionEnded { actor: person(subject)?.id.clone(), name: text }],
        "change_form" => {
            let a = person(subject)?;
            let f = o.form.as_ref().ok_or("no new body described")?;
            if f.species.is_empty() && f.sex.is_empty() {
                return Err("the new body isn't described".into());
            }
            let mut f = f.make(w.clock);
            let now = a.body();
            // A new body is as old as the last, unless the magic is one that ages: asked for an age, a model says "young".
            if !["old", "elder", "aged", "ancient", "middle"].iter().any(|w| f.age.to_lowercase().contains(w)) {
                f.age.clear();
            }
            // "The same, but..." : anything left out stays as it was.
            for (new, old) in [(&mut f.sex, &now.sex), (&mut f.age, &now.age), (&mut f.build, &now.build)] {
                if new.is_empty() {
                    *new = old.clone();
                }
            }
            let (note, ev) = reshape(w, a, Some(f));
            out.notes.push(note);
            ev
        }
        "restore_form" => {
            let a = person(subject)?;
            if a.form.is_none() {
                return Err("they are already in their own body".into());
            }
            let (note, ev) = reshape(w, a, None);
            out.notes.push(note);
            ev
        }
        "learn_spell" => {
            let s = o.spell.as_ref().and_then(SpellSpec::make).ok_or("that spell isn't properly described")?;
            let id = person(subject).map(|a| a.id.clone()).unwrap_or(PC.into());
            out.notes.push(format!(
                "{} now knows the spell {}.",
                if id == PC { "The player" } else { &o.target },
                s.name
            ));
            vec![
                Event::SpellLearned { actor: id.clone(), spell: Box::new(s) },
                Event::PowerChanged { actor: id, by: 3 },
            ]
        }
        "change_stat" => {
            let stat = Stat::from_word(&o.to).or_else(|| Stat::from_word(&o.text)).ok_or("which stat?")?;
            vec![Event::StatChanged { actor: person(subject)?.id.clone(), stat, by: o.n.clamp(-2, 2) }]
        }
        "change_feeling" => vec![Event::FeelingChanged { actor: person(subject)?.id.clone(), by: o.n.clamp(-2, 2) }],
        "set_stance" => {
            let s = stance(&o.to).or_else(|| stance(&o.text)).ok_or("which stance?")?;
            vec![Event::StanceSet { actor: person(subject)?.id.clone(), stance: s }]
        }
        "join" | "leave_party" => {
            vec![Event::CompanionSet { actor: person(subject)?.id.clone(), joined: o.op == "join" }]
        }
        "recognise" => {
            vec![Event::Recognised { actor: person(subject)?.id.clone(), species: w.pc().body().species.clone() }]
        }
        "learn" => {
            if text.is_empty() {
                return Err("learn what?".into());
            }
            vec![Event::Learned { actor: who_id, fact: text }]
        }
        "change_item" => {
            let i = item(&o.target)?;
            vec![Event::ItemRewritten { item: i.id.clone(), name: clip(&o.to, 60), desc: text }]
        }
        "change_room" => {
            if text.is_empty() {
                return Err("changed how?".into());
            }
            // Where people are and what they hold is kept elsewhere, and changes.
            if crate::tidy::passing(w, &text) {
                return Ok(vec![]);
            }
            vec![Event::RoomChanged { room: w.here_id(), note: text }]
        }
        "reveal_exit" => {
            let r = w.here().ok_or("no room")?;
            let label = world::direction(&o.target).map(str::to_string).unwrap_or(clip(&o.target, 40));
            if label.is_empty() || r.exits.iter().any(|x| x.label.eq_ignore_ascii_case(&label)) {
                return Err("there is already a way there".into());
            }
            if r.exits.len() >= 8 {
                return Err("there are enough ways out of here".into());
            }
            let to = match find(w, &o.to).filter(|id| w.rooms.contains_key(id) && *id != r.id) {
                Some(id) => ExitTo::Room { id },
                None => ExitTo::Stub {
                    hint: text,
                    place: w
                        .outline
                        .places
                        .iter()
                        .find(|p| p.name.eq_ignore_ascii_case(&o.to))
                        .map(|p| p.name.clone())
                        .unwrap_or_default(),
                },
            };
            let shut = (!o.barrier.is_empty()).then(|| Barrier {
                desc: clip(&o.barrier, 80),
                open: false,
                key: clip(&o.key, 60),
            });
            // "Runs east to west" is not a way east, but it would keep the program from mentioning one.
            let hidden = r.desc.to_lowercase().contains(&label.to_lowercase());
            let note = format!("There is also a way {label} from here.");
            let exit = Exit { label, to, barrier: shut, ..Exit::default() };
            let mut ev = vec![Event::ExitSet { room: r.id.clone(), exit }];
            if hidden {
                ev.push(Event::RoomChanged { room: r.id.clone(), note });
            }
            ev
        }
        // In a world written in advance: what one of its rules does, reached some other way.
        "bring_about" => {
            let id = subject.trim().trim_matches(['[', ']']);
            let d = w.bring_about(id, &mut Rng::new(w.turn as u64 + 1))?;
            out.died |= d.died;
            d.events
        }
        // Through a way that is guarded or shut, this once.
        "slip_past" => {
            let goal = if o.to.is_empty() { &o.target } else { &o.to };
            let r = w.here().ok_or("nowhere")?;
            let is =
                |x: &&Exit| x.label.eq_ignore_ascii_case(goal) || world::direction(goal).is_some_and(|d| x.label == d);
            let x = r.exits.iter().find(is).filter(|x| w.realm().is_some() && w.holds(&x.secret));
            let to = x.and_then(|x| w.leads(x)).ok_or("there is no such way")?;
            vec![Event::ActorMoved { actor: PC.into(), room: to.clone() }]
        }
        "overcome" => {
            let a = person(subject)?;
            if w.realm().is_none() || a.id == PC {
                return Err("that is for a fight to decide".into());
            }
            vec![Event::Beaten { actor: a.id.clone() }]
        }
        "create_item" => {
            let s = o.item.as_ref().ok_or("no item described")?;
            if s.name.is_empty() {
                return Err("it has no name".into());
            }
            if let Some(i) = w.reachable().iter().find(|i| i.name.eq_ignore_ascii_case(&s.name)) {
                return Err(format!("there is already a {} here ({})", i.name, i.id));
            }
            let holder = match find(w, &o.to) {
                Some(id) if w.actors.contains_key(&id) => Holder::Actor(id),
                Some(id) if w.items.contains_key(&id) => Holder::Item(id),
                _ => Holder::Room(w.here_id()),
            };
            let mut i = s.make(w.next_id("i"), holder);
            if w.realm().is_some() {
                if w.items.values().any(|x| x.name.eq_ignore_ascii_case(&i.name) && (x.portable || x.points > 0)) {
                    return Err("there is one in this world already, and it is somewhere else".into());
                }
                // A leaf or a stick, whatever it is called.
                (i.light, i.lamp, i.damage, i.armour) = (false, None, i.damage.min(3), 0);
            }
            vec![Event::ItemAdded { item: Box::new(i) }]
        }
        "create_person" => {
            let p = o.person.as_ref().ok_or("nobody described")?;
            if p.name.is_empty() {
                return Err("they have no name".into());
            }
            if let Some(a) = w.actors.values().find(|a| a.name.eq_ignore_ascii_case(&p.name)) {
                return Err(format!("{} already exists ({})", a.name, a.id));
            }
            add_person(w, p, &w.here_id())
        }
        "milestone" => {
            let last = w.outline.milestones.last().map(|m| m.id.clone());
            let m = w
                .outline
                .milestones
                .iter()
                .find(|m| m.id.eq_ignore_ascii_case(&o.target) || m.title.eq_ignore_ascii_case(&o.target))
                .filter(|m| !m.done)
                .ok_or("no such milestone left to reach")?;
            if let Some(why) = w.too_soon(m) {
                return Err(why.into());
            }
            if last.as_ref() == Some(&m.id) {
                if !w.may_win() {
                    return Err("too much is still undone for the ending".into());
                }
                out.won = true;
            }
            vec![Event::MilestoneDone { id: m.id.clone() }, Event::XpGained { by: 30 }]
        }
        "award" => {
            let n = o.n.clamp(1, 5);
            let mut ev = vec![Event::XpGained { by: n * 4 }];
            let points = n.min(w.bonus_left());
            if points > 0 {
                ev.insert(0, Event::ScoreGained { points, why: text });
            }
            ev
        }
        other => return Err(format!("there is no such operation as {other:?}")),
    })
}

/// Puts a new person and their belongings into a room, cut down to a fair fight if they are hostile.
pub fn add_person(w: &World, p: &PersonSpec, at: &str) -> Vec<Event> {
    let id = w.next_id("n");
    let mut a = p.make(id.clone(), Some(at.to_string()));
    let mut w = w.clone();
    let mut ev = vec![];
    let mut push = |w: &mut World, e: Event| {
        w.apply(&e);
        ev.push(e);
    };
    a = crate::tidy::own_body(&w, &a).unwrap_or(a);
    push(&mut w, Event::ActorAdded { actor: Box::new(a.clone()) });
    for s in p.carries.iter().take(5).filter(|s| !s.name.is_empty()) {
        let item = s.make(w.next_id("i"), Holder::Actor(id.clone()));
        push(&mut w, Event::ItemAdded { item: Box::new(item) });
    }
    if a.mind.as_ref().is_some_and(|m| m.stance == Stance::Hostile) {
        let danger = w.outline.danger.clone();
        a = fit_to_player(&w, a, p.boss, &danger);
        push(&mut w, Event::ActorAdded { actor: Box::new(a) });
    }
    ev
}

#[cfg(test)]
mod tests {
    use super::*;

    fn landing(barrier: &str, key: &str) -> World {
        let mut w = World::default();
        let shut = Barrier { desc: barrier.into(), open: false, key: key.into() };
        let over =
            Exit { label: "east".into(), to: ExitTo::Room { id: "r2".into() }, barrier: Some(shut), ..Exit::default() };
        for (id, desc, exits) in [("r1", "The path runs west to the water.", vec![over]), ("r2", "", vec![])] {
            let r = Room { id: id.into(), name: id.into(), desc: desc.into(), exits, ..Room::default() };
            w.apply(&Event::RoomAdded { room: Box::new(r) });
        }
        let base = Form::human("female", "", "");
        let pc = Actor { id: PC.into(), name: "Jack".into(), room: Some("r1".into()), base, ..Actor::default() };
        w.apply(&Event::ActorAdded { actor: Box::new(pc) });
        let i = Item { id: "i1".into(), name: "cup".into(), holder: Holder::Actor(PC.into()), ..Item::default() };
        w.apply(&Event::ItemAdded { item: Box::new(i) });
        w
    }
    fn op(op: &str, target: &str, to: &str) -> Op {
        Op { op: op.into(), target: target.into(), to: to.into(), ..Op::default() }
    }

    #[test]
    fn a_boat_takes_people_over_and_a_lock_stops_them() {
        let go = |barrier: &str, key: &str| apply_all(&landing(barrier, key), &[op("move", "", "east")]);
        let boat = go("a flat boat on a rope", "");
        assert!(boat.walk.is_some() && boat.events.is_empty(), "{boat:?}");
        // No lock: whoever is told they went through has opened it.
        let lid = go("a rotten lid", "");
        assert!(lid.walk.is_some() && matches!(lid.events[..], [Event::BarrierSet { open: true, .. }]), "{lid:?}");
        assert!(go("a padlocked gate", "iron key").walk.is_none());
        assert!(go("a boat chained to a post", "iron key").walk.is_none());
    }
    #[test]
    fn putting_a_thing_in_a_place_drops_it_there() {
        let done = apply_all(&landing("a lid", ""), &[op("put", "i1", "r1"), op("put", "i1", "r2")]);
        assert!(matches!(&done.events[0], Event::ItemMoved { to: Holder::Room(r), .. } if r == "r1"), "{done:?}");
        assert_eq!(done.refused.len(), 1);
    }
    #[test]
    fn a_new_way_is_mentioned_when_its_name_was_there_already() {
        let done = apply_all(&landing("a lid", ""), &[op("reveal_exit", "west", "a gap in the hedge")]);
        assert!(done.events.iter().any(|e| matches!(e, Event::RoomChanged { note, .. } if note.contains("way west"))));
    }
}
