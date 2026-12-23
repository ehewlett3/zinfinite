//! A world written down in advance: every room, thing and person, and the rules by which it works. The program runs
//! the rules, so what a lever does is never left to a model; a model only decides which rule an unusual sentence sets off.
//!
//! Rules are data in two small languages, conditions ([`World::holds`]) and effects ([`World::carry_out`]).
//! docs/WORLDS.md describes both for authors.

use crate::dice::Rng;
use crate::event::Event;
use crate::model::*;
use crate::parse::{bare, plain, stands, vocabulary};
use crate::puzzle;
use crate::world::{World, direction};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Realm {
    pub name: String,
    /// The author's names for rooms, things and people, and the ids they have in this game.
    pub ids: BTreeMap<String, Id>,
    pub start: Id,
    /// Conditions that have a name.
    pub lets: BTreeMap<String, String>,
    pub rules: Vec<Rule>,
    /// What the referee should know about a place. "" is for everywhere.
    pub notes: BTreeMap<Id, String>,
    pub max: i32,
    pub ranks: Vec<(i32, String)>,
    /// The container that treasures are brought home to.
    pub home: Id,
    pub death: Death,
    pub dark: Dark,
    pub prowler: Option<Prowler>,
    /// The room that is a sliding-block puzzle.
    pub puzzle: Id,
    /// The adventure that follows this one.
    pub next: String,
    /// How a fight is told: what is said when each fighter lands a blow, misses, or finishes the other.
    pub blows: BTreeMap<Id, Blows>,
}

/// `{foe}` is whom it lands on, `{weapon}` what with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Blows {
    pub hits: Vec<String>,
    pub misses: Vec<String>,
    pub fells: Vec<String>,
}

/// If something happens or is done, and this holds, then that follows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub id: String,
    /// What the player types to do it: "wave|shake SCEPTRE". Capitals name a thing or person that must be here.
    #[serde(rename = "do")]
    pub says: Vec<String>,
    /// Or when it happens of itself: "enter", "leave", "turn", or "clock NAME".
    pub on: String,
    /// The rooms where it applies; none for anywhere.
    pub at: Vec<String>,
    #[serde(rename = "if")]
    pub when: String,
    /// Percent.
    pub chance: i32,
    pub once: bool,
    pub text: String,
    pub then: Vec<String>,
    /// For the referee: what else would do as well, or what not to give away.
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Death {
    /// How many times the player is brought back. -1: always.
    pub lives: i32,
    pub penalty: i32,
    pub wakes: Id,
    pub message: String,
    pub again: String,
    pub last: String,
    /// Where things go: some by name, the rest among these rooms.
    pub fixed: BTreeMap<Id, Id>,
    pub scatter: Vec<Id>,
    /// Effects: whatever else has to be put right.
    pub then: Vec<String>,
}

/// What walks in the dark.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dark {
    pub warning: String,
    pub chance: i32,
    pub death: String,
}

/// Somebody who roams about, steals, and keeps a den.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prowler {
    pub who: Id,
    pub den: Id,
    /// Percent chance each turn of turning up where the player is.
    pub chance: i32,
    pub arrives: String,
    pub steals: String,
    pub leaves: String,
    /// What he says to those who find his den.
    pub defends: String,
    /// Things he opens without harm once they are in his den.
    pub opens: Vec<Id>,
}

/// What came of a rule.
#[derive(Debug, Default)]
pub struct Done {
    pub events: Vec<Event>,
    pub text: Vec<String>,
    pub died: bool,
    pub won: bool,
    /// The player is somewhere else now.
    pub moved: bool,
    /// The player is to walk this way, as if they had typed it.
    pub walk: Option<&'static str>,
    /// The player doesn't get away that way after all.
    pub stay: bool,
}

/// What a typed line comes to among the rules.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    Rule(usize, Option<Id>),
    /// It would be one, if it were clear which of these was meant.
    Which(Vec<Id>),
    Nothing,
}

fn compared(term: &str) -> Option<(&str, &str, i32)> {
    let op = ["<=", ">=", "<", ">", "="].into_iter().find(|o| term.contains(o))?;
    let (a, b) = term.split_once(op)?;
    Some((a.trim(), op, b.trim().parse().ok()?))
}

impl Realm {
    pub fn id(&self, name: &str) -> Id {
        self.ids.get(name.trim()).cloned().unwrap_or_default()
    }
    pub fn name_of(&self, id: &str) -> &str {
        self.ids.iter().find(|(_, i)| *i == id).map(|(n, _)| n.as_str()).unwrap_or("")
    }
}

impl World {
    pub fn realm(&self) -> Option<&Realm> {
        self.outline.realm.as_deref()
    }
    fn known(&self, name: &str) -> Id {
        // A thing made during play has no name of the author's, only its id.
        let id = self.realm().map(|r| r.id(name)).unwrap_or_default();
        if id.is_empty() && self.items.contains_key(name) { name.into() } else { id }
    }

    // ---------------------------------------------------------------- conditions

    /// Is this so? Commas mean "and", `|` means "or", `!` means "not".
    pub fn holds(&self, when: &str) -> bool {
        self.so(when, 0)
    }
    fn so(&self, when: &str, depth: u8) -> bool {
        depth < 8
            && when
                .split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .all(|t| t.split('|').any(|t| self.term(t.trim(), depth)))
    }
    fn term(&self, t: &str, depth: u8) -> bool {
        if let Some(t) = t.strip_prefix('!') {
            return !self.term(t.trim(), depth);
        }
        if let Some((a, op, n)) = compared(t) {
            let v = match a {
                "things" => self.carried(PC).iter().filter(|i| !i.worn).count() as i32,
                "load" => self.load(PC),
                "hoard" => self.hoard(),
                "turn" => self.turn as i32,
                "score" => self.score,
                _ => self.flag(a),
            };
            return match op {
                "<=" => v <= n,
                ">=" => v >= n,
                "<" => v < n,
                ">" => v > n,
                _ => v == n,
            };
        }
        let Some((k, x)) = t.split_once(':') else {
            return match t {
                "never" => false,
                "always" => true,
                "lit" => self.lit(),
                "fight" => !self.foes_here().is_empty(),
                _ => match self.realm().and_then(|r| r.lets.get(t)) {
                    Some(c) => self.so(c, depth + 1),
                    None => self.flag(t) != 0,
                },
            };
        };
        let (x, rest) = x.split_once(':').unwrap_or((x, ""));
        let id = self.known(x);
        let (item, actor) = (self.items.get(&id), self.actors.get(&id));
        match k {
            "has" => self.carrier_of(&id).as_deref() == Some(PC),
            "worn" => item.is_some_and(|i| i.worn && i.holder == Holder::Actor(PC.into())),
            "at" => self.here_id() == id || self.here().is_some_and(|r| r.region == x),
            "here" => {
                self.reachable().iter().any(|i| i.id == id)
                    || actor.is_some_and(|a| !a.dead && a.room == self.pc().room)
            }
            // Something loose lies there.
            "lying" => self.held_by(&Holder::Room(id)).any(|i| i.portable && !i.hidden),
            "in" => {
                let to = if rest == "here" { self.here_id() } else { self.known(rest) };
                match (item, actor) {
                    (Some(_), _) if self.rooms.contains_key(&to) => self.room_of(&id).as_ref() == Some(&to),
                    (Some(_), _) if self.items.contains_key(&to) => self.inside(&id, &to),
                    (Some(_), _) => !to.is_empty() && self.carrier_of(&id) == Some(to),
                    (_, Some(a)) => a.room == Some(to),
                    _ => false,
                }
            }
            "open" => item.is_some_and(|i| i.open),
            "burning" => item.is_some_and(|i| i.light && self.room_of(&i.id).as_deref() == Some(&self.here_id())),
            "shining" => item.is_some_and(|i| i.light && i.holder != Holder::Gone),
            "hidden" => item.is_some_and(|i| i.hidden),
            "gone" => {
                item.is_some_and(|i| i.holder == Holder::Gone) || actor.is_some_and(|a| a.dead || a.room.is_none())
            }
            // Past fighting: dead, down, or driven off.
            "beaten" => actor.is_some_and(|a| a.dead || a.hp <= 0 || a.mind.as_ref().is_some_and(|m| m.beaten)),
            "angry" => actor.is_some_and(|a| a.mind.as_ref().is_some_and(|m| m.stance == Stance::Hostile)),
            "seen" => self.rooms.get(&id).is_some_and(|r| r.visited),
            "due" => self.clocks.contains_key(x),
            _ => false,
        }
    }
    pub fn flag(&self, name: &str) -> i32 {
        self.flags.get(name.trim()).copied().unwrap_or(0)
    }
    pub fn known_flag(&self, name: &str) -> bool {
        let used = |s: &str| s.split(|c: char| !(c.is_alphanumeric() || c == '-')).any(|w| w == name);
        self.realm().is_some_and(|r| {
            r.lets.contains_key(name) || r.rules.iter().any(|r| r.then.iter().any(|t| used(t)) || used(&r.when))
        })
    }

    /// The description of a place as it is now.
    pub fn told(&self, r: &Room) -> String {
        let mut s = r.desc.clone();
        if self.realm().is_some_and(|x| x.puzzle == r.id) {
            s = puzzle::view(self);
        }
        for (name, texts) in &r.slots {
            let t = texts.iter().find(|(when, _)| self.holds(when)).map(|t| t.1.as_str()).unwrap_or("");
            s = s.replace(&format!("{{{name}}}"), t);
        }
        s
    }

    // ---------------------------------------------------------------- what is typed

    /// Does a typed line do what one of the rules is about?
    pub fn heard(&self, input: &str) -> Heard {
        let Some(realm) = self.realm() else { return Heard::Nothing };
        let typed = bare(input);
        if typed.is_empty() || typed.len() > 14 {
            return Heard::Nothing;
        }
        let mut which = vec![];
        for (i, r) in realm.rules.iter().enumerate() {
            if r.says.is_empty() || !self.applies(r) {
                continue;
            }
            for p in &r.says {
                let (mut unsure, mut that) = (vec![], None);
                if self.fits(&p.split_whitespace().collect::<Vec<_>>(), &typed, &mut unsure, &mut that) {
                    if unsure.is_empty() {
                        return Heard::Rule(i, that);
                    }
                    if which.is_empty() {
                        which = unsure;
                    }
                }
            }
        }
        if which.is_empty() { Heard::Nothing } else { Heard::Which(which) }
    }
    fn fits(&self, pattern: &[&str], typed: &[String], unsure: &mut Vec<Id>, that: &mut Option<Id>) -> bool {
        let Some((first, rest)) = pattern.split_first() else { return typed.is_empty() };
        if let Some(f) = first.strip_prefix('?') {
            let mut p = vec![f];
            p.extend(rest);
            return self.fits(&p, typed, unsure, that) || self.fits(rest, typed, unsure, that);
        }
        if *first == "*" {
            return (1..=typed.len()).any(|n| self.fits(rest, &typed[n..], unsure, that));
        }
        // A number up to 999, which the rule can use as THAT.
        if *first == "NUMBER" {
            let n = typed.first().filter(|t| t.len() <= 3 && t.parse::<u16>().is_ok());
            if n.is_some() && self.fits(rest, &typed[1..], unsure, that) {
                *that = n.cloned();
                return true;
            }
            return false;
        }
        // Plain words and things may stand side by side.
        let thing = |a: &str| a.starts_with(|c: char| c.is_ascii_uppercase());
        if first.split('|').any(thing) && !first.split('|').all(thing) {
            let (things, plain): (Vec<&str>, Vec<&str>) = first.split('|').partition(|a| thing(a));
            return [plain.join("|"), things.join("|")].iter().any(|alt| {
                let mut p = vec![alt.as_str()];
                p.extend(rest);
                self.fits(&p, typed, unsure, that)
            });
        }
        if !thing(first) {
            return typed.first().is_some_and(|t| first.split('|').any(|a| a == t))
                && self.fits(rest, &typed[1..], unsure, that);
        }
        // ANY is whatever the player holds, and TREASURE whatever of that is worth points.
        let ids: Vec<Id> = match *first {
            "ANY" | "TREASURE" => {
                let held = self.items.values().filter(|i| self.carrier_of(&i.id).as_deref() == Some(PC));
                held.filter(|i| *first == "ANY" || i.points > 0).map(|i| i.id.clone()).collect()
            }
            _ => first.split('|').map(|n| self.known(n)).collect(),
        };
        for n in (1..=typed.len().min(6)).rev() {
            let hits = self.called(&typed[..n]);
            let mark = unsure.len();
            if hits.iter().any(|h| ids.contains(h)) && self.fits(rest, &typed[n..], unsure, that) {
                if hits.len() > 1 && !hits.iter().all(|h| ids.contains(h)) {
                    unsure.extend(hits.iter().cloned());
                }
                if that.is_none() || matches!(*first, "ANY" | "TREASURE") {
                    *that = hits.into_iter().find(|h| ids.contains(h));
                }
                return true;
            }
            unsure.truncate(mark);
        }
        false
    }
    /// The things and people here that these words could mean. The whole of a name means only that.
    pub fn called(&self, words: &[String]) -> Vec<Id> {
        let things = self.reachable().into_iter().map(|i| (&i.id, &i.name, &i.aliases));
        let people = self.people_here().into_iter().map(|a| (&a.id, &a.name, &a.aliases));
        let (mut hits, mut exact) = (vec![], vec![]);
        for (id, name, al) in things.chain(people) {
            let v = vocabulary(name, al);
            if !words.iter().all(|w| v.contains(w)) {
                continue;
            }
            hits.push(id.clone());
            if std::iter::once(name).chain(al).any(|n| plain(n) == words) {
                exact.push(id.clone());
            }
        }
        if exact.len() == 1 { exact } else { hits }
    }
    /// The rule with THAT filled in: the thing its first pattern was about.
    pub fn about(&self, r: &Rule, that: Option<&str>) -> Rule {
        if let Some(n) = that.filter(|t| t.parse::<u16>().is_ok()) {
            let fill = |t: &String| t.replace("{that}", n).replace("THAT", n);
            return Rule { text: fill(&r.text), then: r.then.iter().map(fill).collect(), ..r.clone() };
        }
        let Some(i) = that.and_then(|t| self.items.get(t)) else { return r.clone() };
        let name = self.realm().map(|x| x.name_of(&i.id).to_string()).filter(|n| !n.is_empty()).unwrap_or(i.id.clone());
        let fill = |t: &String| t.replace("{that}", &i.name).replace("THAT", &name);
        Rule { text: fill(&r.text), then: r.then.iter().map(fill).collect(), ..r.clone() }
    }
    /// What a rule brings about, for somebody who got there by a way of their own: all of it but the words.
    /// Nothing is won like that, and nothing is scored twice.
    pub fn bring_about(&self, id: &str, rng: &mut Rng) -> Result<Done, String> {
        let r = self.realm().and_then(|x| x.rules.iter().find(|r| r.id == id && !r.says.is_empty()));
        let r = r.ok_or("no such rule")?;
        let scores = r.then.iter().any(|t| t.contains("score "));
        let done = format!("via {id}");
        let twice = r.once && self.flag(&format!("did {id}")) != 0 || scores && self.flag(&done) != 0;
        if twice || r.then.iter().any(|t| t == "win" || t.contains("THAT")) {
            return Err("that can't be brought about".into());
        }
        let mut d = self.carry_out(r, rng);
        if r.then.is_empty() {
            return Err("that rule changes nothing".into());
        }
        d.events.push(Event::FlagSet { flag: done, to: 1 });
        d.text.clear();
        Ok(d)
    }
    /// The place is right and the condition holds.
    pub fn applies(&self, r: &Rule) -> bool {
        self.local(r) && !(r.once && self.flag(&format!("did {}", r.id)) != 0) && self.holds(&r.when)
    }
    fn local(&self, r: &Rule) -> bool {
        let here = self.here_id();
        r.at.is_empty() || r.at.iter().any(|a| self.known(a) == here || self.here().is_some_and(|r| r.region == *a))
    }
    /// Rules the referee may set off here, with whether they could work now. Those about things that are nowhere near
    /// are left out.
    pub fn workings(&self) -> Vec<(&Rule, bool)> {
        let Some(realm) = self.realm() else { return vec![] };
        let near: BTreeSet<Id> = self
            .reachable()
            .iter()
            .map(|i| i.id.clone())
            .chain(self.people_here().iter().map(|a| a.id.clone()))
            .collect();
        let named = |p: &String| {
            p.split_whitespace()
                .filter(|w| w.trim_start_matches('?').starts_with(|c: char| c.is_ascii_uppercase()))
                .all(|w| w.trim_start_matches('?').split('|').any(|n| near.contains(&realm.id(n))))
        };
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        realm
            .rules
            .iter()
            .filter(|r| !r.says.is_empty() && self.local(r) && !(r.once && self.flag(&format!("did {}", r.id)) != 0))
            .filter(|r| !r.at.is_empty() || r.says.iter().any(named))
            .map(|r| (r, self.applies(r) && r.says.iter().any(named)))
            .filter(|(r, can)| *can || seen.insert(r.id.as_str()))
            .take(24)
            .collect()
    }
    /// Rules that happen of themselves at this moment: "enter", "leave", "turn", "clock NAME".
    pub fn stirring(&self, on: &str, rng: &mut Rng) -> Vec<Rule> {
        let Some(realm) = self.realm() else { return vec![] };
        realm
            .rules
            .iter()
            .filter(|r| r.on == on && self.applies(r))
            .filter(|r| r.chance == 0 || rng.die(100) <= r.chance)
            .cloned()
            .collect()
    }

    // ---------------------------------------------------------------- effects

    pub fn carry_out(&self, r: &Rule, rng: &mut Rng) -> Done {
        let mut w = self.clone();
        let mut d = Done::default();
        if r.once {
            push(&mut w, &mut d, Event::FlagSet { flag: format!("did {}", r.id), to: 1 });
        }
        if !r.text.is_empty() {
            d.text.push(r.text.clone());
        }
        for t in &r.then {
            effect(&mut w, &mut d, t, rng, 0);
        }
        d.moved = w.here_id() != self.here_id();
        d
    }
    /// Where a thing can be put, by the author's name for it.
    fn holder(&self, name: &str) -> Holder {
        match name {
            "me" => Holder::Actor(PC.into()),
            "here" => Holder::Room(self.here_id()),
            _ => {
                let id = self.known(name);
                if self.rooms.contains_key(&id) {
                    Holder::Room(id)
                } else if self.actors.contains_key(&id) {
                    Holder::Actor(id)
                } else if self.items.contains_key(&id) {
                    Holder::Item(id)
                } else {
                    Holder::Gone
                }
            }
        }
    }

    // ---------------------------------------------------------------- lights

    /// Why this can't be lit, or `None` if it can.
    pub fn cant_light(&self, i: &Item) -> Option<String> {
        let Some(l) = &i.lamp else { return Some(format!("The {} isn't something you can light.", i.name)) };
        if i.light {
            return Some("It is already lit.".into());
        }
        if l.each > 0 && l.uses <= 0 {
            return Some("There are none left to light.".into());
        }
        if l.each == 0 && l.left == 0 {
            return Some(format!("The {} won't light any more.", i.name));
        }
        let fire = self.reachable().iter().any(|x| x.light && x.lamp.as_ref().is_some_and(|l| l.flame));
        (l.flame && !l.strikes && !fire).then(|| "You have nothing to light it with.".into())
    }
    /// A turn's burning, and what is said of it.
    pub fn burn(&self) -> (Vec<Event>, Vec<String>) {
        let (mut ev, mut said) = (vec![], vec![]);
        for i in self.items.values().filter(|i| i.light && i.holder != Holder::Gone) {
            // Candles that burn on an altar wait there for whoever comes.
            let Some(l) = i.lamp.as_ref().filter(|l| l.left > 0 && i.first.is_empty()) else { continue };
            let left = l.left - 1;
            ev.push(Event::FuelLeft { item: i.id.clone(), left });
            let near = self.room_of(&i.id) == self.pc().room;
            if let Some((_, t)) = l.says.iter().find(|s| s.0 == left).filter(|_| near) {
                said.push(t.clone());
            } else if left == 0 && near {
                said.push(format!("The {} has gone out.", i.name));
            }
            if left == 0 {
                ev.push(Event::ItemLit { item: i.id.clone(), on: false });
            }
        }
        (ev, said)
    }

    /// What the treasures at home are worth.
    pub fn hoard(&self) -> i32 {
        let Some(r) = self.realm().filter(|r| !r.home.is_empty()) else { return 0 };
        self.items.values().filter(|i| i.home > 0 && self.inside(&i.id, &r.home)).map(|i| i.home).sum()
    }
}

fn push(w: &mut World, d: &mut Done, e: Event) {
    w.apply(&e);
    d.events.push(e);
}

/// One effect: a verb and what it is done to. Unknown ones do nothing; [`check`] finds them beforehand.
fn effect(w: &mut World, d: &mut Done, t: &str, rng: &mut Rng, depth: u8) {
    let (verb, rest) = t.trim().split_once(' ').unwrap_or((t.trim(), ""));
    let (a, b) = rest.split_once(' ').unwrap_or((rest, ""));
    let id = w.known(a);
    let n = b.trim().parse::<i32>().ok();
    match verb {
        "say" => d.text.push(rest.into()),
        // `when CONDITION: effect`
        "when" => {
            if let Some((c, then)) = rest.split_once(": ")
                && w.holds(c)
            {
                effect(w, d, then, rng, depth + 1);
            }
        }
        "set" => push(w, d, Event::FlagSet { flag: a.into(), to: n.unwrap_or(1) }),
        "clear" => push(w, d, Event::FlagSet { flag: a.into(), to: 0 }),
        // For a rule on leaving: whoever wanted to go doesn't.
        "stay" => d.stay = true,
        "toggle" => push(w, d, Event::FlagSet { flag: a.into(), to: (w.flag(a) == 0) as i32 }),
        "add" => push(w, d, Event::FlagSet { flag: a.into(), to: w.flag(a) + n.unwrap_or(1) }),
        "move" => {
            let to = w.holder(b.trim_start_matches("to ").trim());
            if w.items.contains_key(&id) {
                push(w, d, Event::ItemMoved { item: id.clone(), to });
                push(w, d, Event::ItemHidden { item: id, hidden: false });
            } else if let Holder::Room(room) = to {
                push(w, d, Event::ActorMoved { actor: id, room });
            } else {
                push(w, d, Event::ActorLeft { actor: id });
            }
        }
        // Everything lying in one place goes to another; `pour me here` empties the player's hands.
        "pour" => {
            let (from, to) = (w.holder(a), w.holder(b.trim_start_matches("to ").trim()));
            let all: Vec<Id> = w.held_by(&from).filter(|i| i.portable && !i.worn).map(|i| i.id.clone()).collect();
            for item in all {
                push(w, d, Event::ItemMoved { item, to: to.clone() });
            }
        }
        "show" | "hide" => push(w, d, Event::ItemHidden { item: id, hidden: verb == "hide" }),
        "open" | "close" => {
            push(w, d, Event::ItemLocked { item: id.clone(), locked: false });
            push(w, d, Event::ItemOpened { item: id, open: verb == "open" });
        }
        "light" | "douse" => push(w, d, Event::ItemLit { item: id, on: verb == "light" }),
        "fix" | "free" => push(w, d, Event::ItemFixed { item: id, fixed: verb == "fix" }),
        "rename" => {
            let (name, desc) = b.split_once(": ").unwrap_or((b, ""));
            push(w, d, Event::ItemRewritten { item: id, name: name.into(), desc: desc.into() });
        }
        "stands" => push(w, d, Event::ActorShown { actor: id, shown: b.into() }),
        "kill" => push(w, d, Event::Died { actor: id }),
        "anger" => push(w, d, Event::StanceSet { actor: id, stance: Stance::Hostile }),
        "calm" => push(w, d, Event::StanceSet { actor: id, stance: Stance::Friendly }),
        "join" | "part" => push(w, d, Event::CompanionSet { actor: id, joined: verb == "join" }),
        // `go ROOM`, or one of several: `go ROOM|ROOM`.
        "go" => {
            let all: Vec<&str> = rest.split('|').collect();
            let room = w.known(all[(rng.die(all.len() as i32) - 1) as usize]);
            let friends: Vec<Id> = w
                .people_here()
                .iter()
                .filter(|a| a.mind.as_ref().is_some_and(|m| m.companion) && a.hp > 0)
                .map(|a| a.id.clone())
                .collect();
            for actor in std::iter::once(PC.to_string()).chain(friends) {
                push(w, d, Event::ActorMoved { actor, room: room.clone() });
            }
        }
        "score" => {
            let points = a.parse().unwrap_or(0);
            push(w, d, Event::ScoreGained { points, why: b.into() });
        }
        "hurt" => push(w, d, Event::HpChanged { actor: PC.into(), by: -a.parse::<i32>().unwrap_or(1) }),
        "clock" => {
            let due = Some(w.turn + n.unwrap_or(1).max(1) as u32);
            push(w, d, Event::ClockSet { clock: a.into(), due });
        }
        "stop" => push(w, d, Event::ClockSet { clock: a.into(), due: None }),
        // `under feeble 60 You are very tired.`
        "under" => {
            let (minutes, desc) = b.split_once(' ').unwrap_or((b, ""));
            let until = minutes.parse::<i64>().ok().map(|m| w.clock + m);
            let blocks = match a {
                "frozen" => vec![Cap::Walk, Cap::Grasp],
                "fenced" => vec![Cap::Walk],
                _ => vec![],
            };
            let condition = Condition { name: a.into(), desc: desc.into(), blocks, until, ..Condition::default() };
            push(w, d, Event::ConditionAdded { actor: PC.into(), condition });
        }
        // `spill`: something in the player's hands falls. `rob CASE A|B`: one of these goes from them to there.
        "spill" | "rob" => {
            let mine = |i: &Item| w.carrier_of(&i.id).as_deref() == Some(PC) && !i.worn;
            let all: Vec<Id> = match verb {
                "spill" => w.carried(PC).into_iter().filter(|i| mine(i) && !i.light).map(|i| i.id.clone()).collect(),
                _ => b.split('|').map(|n| w.known(n)).filter(|n| w.items.get(n).is_some_and(mine)).collect(),
            };
            if !all.is_empty() {
                let item = all[(rng.die(all.len() as i32) - 1) as usize].clone();
                let to = if verb == "spill" { Holder::Room(w.here_id()) } else { w.holder(a) };
                let name = w.items[&item].name.clone();
                d.text.push(match verb {
                    "spill" => format!("You drop the {name}."),
                    _ => format!("The {name} has disappeared!"),
                });
                push(w, d, Event::ItemMoved { item, to });
                push(w, d, Event::FlagSet { flag: "ROBBED".into(), to: w.flag("ROBBED") + 1 });
            }
        }
        // Off by whichever way is open.
        "flee" => {
            let me = w.pc().clone();
            let ways: Vec<&'static str> = w
                .here()
                .map(|r| {
                    w.ways(r).filter(|x| w.blocked(&me, x).is_none()).filter_map(|x| direction(&x.label)).collect()
                })
                .unwrap_or_default();
            if !ways.is_empty() {
                d.walk = Some(ways[(rng.die(ways.len() as i32) - 1) as usize]);
            }
        }
        // One of several other rules, by chance.
        "pick" if depth < 4 => {
            let all: Vec<&str> = rest.split('|').collect();
            let one = all[(rng.die(all.len() as i32) - 1) as usize];
            let r = w.realm().and_then(|r| r.rules.iter().find(|r| r.id == one)).cloned();
            if let Some(r) = r {
                if !r.text.is_empty() {
                    d.text.push(r.text);
                }
                for t in &r.then {
                    effect(w, d, t, rng, depth + 1);
                }
            }
        }
        "push" => {
            let (mut text, ev) = puzzle::shove(w, a);
            let moved = !ev.is_empty();
            ev.into_iter().for_each(|e| push(w, d, e));
            if moved {
                text += &format!("\n\n{}", puzzle::view(w));
                for i in w.held_by(&Holder::Room(w.here_id())).filter(|i| !i.hidden && !i.scenery) {
                    let own = if i.first.is_empty() { &i.lying } else { &i.first };
                    text += &if own.is_empty() { format!("\nThe {} is here.", i.name) } else { format!("\n{own}") };
                }
            }
            d.text.push(text);
        }
        "walk" => d.walk = direction(a),
        // Every valuable the player carries is spirited away.
        "curse" => {
            let to = Holder::Room(id);
            let all: Vec<Id> = w
                .items
                .values()
                .filter(|i| i.home > 0 && w.carrier_of(&i.id).as_deref() == Some(PC))
                .map(|i| i.id.clone())
                .collect();
            all.into_iter().for_each(|item| push(w, d, Event::ItemMoved { item, to: to.clone() }));
        }
        "brighten" | "darken" => {
            let to = if verb == "brighten" { 1 } else { -1 };
            push(w, d, Event::FlagSet { flag: format!("bright {id}"), to });
        }
        "learn" => push(w, d, Event::Learned { actor: PC.into(), fact: rest.into() }),
        "die" => d.died = true,
        "win" => d.won = true,
        _ => {}
    }
}

/// Mistakes in a world's rules: names that belong to nothing, effects and conditions that don't exist.
pub fn check(w: &World) -> Vec<String> {
    const VERBS: [&str; 42] = [
        "stay", "spill", "rob", "flee", "say", "when", "set", "clear", "toggle", "add", "move", "pour", "show", "hide",
        "open", "close", "light", "douse", "fix", "free", "rename", "stands", "kill", "anger", "calm", "join", "part",
        "go", "score", "hurt", "clock", "stop", "under", "pick", "push", "learn", "die", "win", "walk", "curse",
        "brighten", "darken",
    ];
    const NAMED: [&str; 21] = [
        "move", "pour", "show", "hide", "open", "close", "light", "douse", "fix", "free", "rename", "stands", "kill",
        "anger", "calm", "join", "part", "go", "curse", "brighten", "darken",
    ];
    let mut bad = vec![];
    let Some(realm) = w.realm() else { return bad };
    let known = |n: &str| {
        realm.ids.contains_key(n) || ["me", "here", "nowhere", "ANY", "TREASURE", "NUMBER", "THAT"].contains(&n)
    };
    let set: BTreeSet<&str> = realm
        .rules
        .iter()
        .flat_map(|r| &r.then)
        .flat_map(|t| t.split(": "))
        .filter_map(|t| {
            let mut p = t.split_whitespace();
            ["set", "toggle", "add"].contains(&p.next()?).then(|| p.next())?
        })
        .chain(w.flags.keys().map(String::as_str))
        .collect();
    let cond = |c: &str, at: &str, bad: &mut Vec<String>| {
        for t in c.split([',', '|']).map(|t| t.trim().trim_start_matches('!')).filter(|t| !t.is_empty()) {
            if let Some((a, ..)) = compared(t) {
                if !["things", "load", "hoard", "turn", "score"].contains(&a)
                    && !set.contains(a)
                    && !puzzle::FLAGS.contains(&a)
                {
                    bad.push(format!("{at}: nothing ever sets {a}"));
                }
            } else if let Some((k, x)) = t.split_once(':') {
                let ok = match k {
                    "at" => x.split(':').all(|x| known(x) || w.rooms.values().any(|r| r.region == x)),
                    "due" => realm.rules.iter().any(|r| r.on == format!("clock {x}")),
                    "has" | "worn" | "here" | "in" | "open" | "burning" | "shining" | "hidden" | "gone" | "beaten"
                    | "angry" | "lying" | "seen" => x.split(':').all(known),
                    _ => false,
                };
                if !ok {
                    bad.push(format!("{at}: {t} makes no sense"));
                }
            } else if !["never", "always", "lit", "fight"].contains(&t)
                && !realm.lets.contains_key(t)
                && !set.contains(t)
                && !puzzle::FLAGS.contains(&t)
                && t != "ROBBED"
            {
                bad.push(format!("{at}: nothing ever sets {t}"));
            }
        }
    };
    for (n, c) in &realm.lets {
        cond(c, n, &mut bad);
    }
    for r in w.rooms.values() {
        r.exits.iter().for_each(|x| cond(&format!("{},{}", x.when, x.secret), &r.name, &mut bad));
        r.slots.values().flatten().for_each(|s| cond(&s.0, &r.name, &mut bad));
    }
    for m in &w.outline.milestones {
        cond(&m.proof, &m.title, &mut bad);
    }
    for r in &realm.rules {
        let at = if r.id.is_empty() { r.says.first().cloned().unwrap_or_default() } else { r.id.clone() };
        cond(&r.when, &at, &mut bad);
        if r.once && r.id.starts_with('x') && r.id[1..].parse::<u32>().is_ok() {
            bad.push(format!("{at}: a rule that works once needs an id"));
        }
        for a in &r.at {
            if !known(a) && !w.rooms.values().any(|r| r.region == *a) {
                bad.push(format!("{at}: there is no room {a}"));
            }
        }
        for p in r.says.iter().flat_map(|p| p.split_whitespace()).flat_map(|p| p.trim_start_matches('?').split('|')) {
            if p.starts_with(|c: char| c.is_ascii_uppercase()) && !known(p) {
                bad.push(format!("{at}: there is no {p}"));
            }
        }
        for p in &r.says {
            for (i, w) in p.split_whitespace().enumerate() {
                for w in
                    w.trim_start_matches('?').split('|').filter(|w| w.starts_with(|c: char| c.is_ascii_lowercase()))
                {
                    if !stands(w, i == 0) {
                        bad.push(format!("{at}: the parser turns {w:?} into something else"));
                    }
                }
            }
        }
        for t in &r.then {
            let mut t = t.as_str();
            while let Some((c, then)) = t.strip_prefix("when ").and_then(|t| t.split_once(": ")) {
                cond(c, &at, &mut bad);
                t = then;
            }
            let (v, rest) = t.split_once(' ').unwrap_or((t, ""));
            if !VERBS.contains(&v) {
                bad.push(format!("{at}: there is no effect {v:?}"));
            }
            if NAMED.contains(&v) {
                let (a, b) = rest.split_once(' ').unwrap_or((rest, ""));
                let to = matches!(v, "move" | "pour").then(|| b.trim_start_matches("to ").trim());
                for n in a.split('|').chain(to) {
                    if !known(n) {
                        bad.push(format!("{at}: there is no {n:?}"));
                    }
                }
            }
            if v == "clock" && !realm.rules.iter().any(|r| r.on.strip_prefix("clock ") == rest.split(' ').next()) {
                bad.push(format!("{at}: nothing waits for the clock {rest}"));
            }
            if v == "pick" && !rest.split('|').all(|p| realm.rules.iter().any(|r| r.id == p)) {
                bad.push(format!("{at}: {rest} are not all rules"));
            }
        }
    }
    bad
}
