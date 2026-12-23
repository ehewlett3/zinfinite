//! The state of a game, and the one function that changes it.

use crate::event::Event;
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct World {
    pub outline: Outline,
    pub rooms: BTreeMap<Id, Room>,
    pub items: BTreeMap<Id, Item>,
    pub actors: BTreeMap<Id, Actor>,
    /// What the player has found out, oldest first.
    pub journal: Vec<String>,
    /// Minutes since midnight of the first day.
    pub clock: i64,
    pub turn: u32,
    pub score: i32,
    /// Turn on which the story last moved forward.
    pub last_progress: u32,
    pub hints: usize,
    pub ended: Option<(Ending, String)>,
    /// How many sequels deep. 0 is the first book.
    pub book: u32,
    pub book_title: String,
    pub book_source: String,
    /// Won, and still walking about.
    pub epilogue: bool,
    /// Turns spent within reach of the change the story hangs on.
    pub near_change: u32,
    /// What is so in a written world, and what is due in it.
    pub flags: BTreeMap<String, i32>,
    pub clocks: BTreeMap<String, u32>,
    counter: u32,
}

impl World {
    pub fn project<'a>(events: impl IntoIterator<Item = &'a Event>) -> World {
        let mut w = World::default();
        for e in events {
            w.apply(e);
        }
        w
    }

    /// The next unused id. Stable until the event that uses it is applied.
    pub fn next_id(&self, prefix: &str) -> Id {
        format!("{prefix}{}", self.counter + 1)
    }

    fn used(&mut self, id: &str) {
        let n: u32 = id.trim_start_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or(0);
        self.counter = self.counter.max(n);
    }

    pub fn apply(&mut self, e: &Event) {
        match e {
            Event::OutlineSet { outline } => self.outline = (**outline).clone(),
            Event::RoomAdded { room } => {
                self.used(&room.id);
                self.rooms.insert(room.id.clone(), (**room).clone());
            }
            Event::ExitSet { room, exit } => {
                if let Some(r) = self.rooms.get_mut(room) {
                    match r.exits.iter_mut().find(|x| x.label.eq_ignore_ascii_case(&exit.label)) {
                        Some(x) => *x = exit.clone(),
                        None => r.exits.push(exit.clone()),
                    }
                }
            }
            Event::BarrierSet { room, label, open } => {
                if let Some(b) = self
                    .rooms
                    .get_mut(room)
                    .and_then(|r| r.exits.iter_mut().find(|x| x.label.eq_ignore_ascii_case(label)))
                    .and_then(|x| x.barrier.as_mut())
                {
                    b.open = *open;
                }
            }
            Event::RoomChanged { room, note } => {
                if let Some(r) = self.rooms.get_mut(room)
                    && !r.changes.contains(note)
                {
                    r.changes.push(note.clone());
                }
            }
            Event::RoomRewritten { room, desc } => {
                if let Some(r) = self.rooms.get_mut(room) {
                    r.desc = desc.clone();
                    r.changes.clear();
                }
            }
            Event::Visited { room } => {
                if let Some(r) = self.rooms.get_mut(room) {
                    r.visited = true;
                }
            }
            Event::ItemAdded { item } => {
                self.used(&item.id);
                self.items.insert(item.id.clone(), (**item).clone());
            }
            Event::ItemMoved { item, to } => {
                // Refuse to put a thing inside itself, at any depth.
                if let Holder::Item(into) = to
                    && (into == item || self.inside(into, item))
                {
                    return;
                }
                if let Some(i) = self.items.get_mut(item) {
                    i.holder = to.clone();
                    i.worn = false;
                    i.scenery = false;
                    i.first.clear();
                }
            }
            Event::ItemWorn { item, worn } => {
                if let Some(i) = self.items.get_mut(item) {
                    i.worn = *worn && matches!(i.holder, Holder::Actor(_));
                }
            }
            Event::ItemOpened { item, open } => {
                if let Some(i) = self.items.get_mut(item) {
                    i.open = *open;
                }
            }
            Event::ItemLocked { item, locked } => {
                if let Some(i) = self.items.get_mut(item) {
                    i.locked = *locked;
                    if *locked {
                        i.open = false;
                    }
                }
            }
            Event::ItemRewritten { item, name, desc } => {
                let written = self.realm().is_some();
                if let Some(i) = self.items.get_mut(item) {
                    if !name.is_empty() && *name != i.name {
                        let old = std::mem::replace(&mut i.name, name.clone());
                        i.aliases.push(old);
                    }
                    if !desc.is_empty() {
                        // What has a sentence of its own where it lies gets this one.
                        if written && !i.lying.is_empty() {
                            i.lying = desc.clone();
                            i.first.clear();
                        }
                        i.desc = desc.clone();
                    }
                }
            }
            Event::ActorAdded { actor } => {
                self.used(&actor.id);
                self.actors.insert(actor.id.clone(), (**actor).clone());
            }
            Event::ActorMoved { actor, room } => {
                if self.rooms.contains_key(room)
                    && let Some(a) = self.actors.get_mut(actor)
                {
                    a.room = Some(room.clone());
                }
            }
            Event::HpChanged { actor, by } => {
                let max = self.actors.get(actor).map(|a| a.max_hp());
                if let (Some(a), Some(max)) = (self.actors.get_mut(actor), max) {
                    a.hp = (a.hp + by).clamp(0, max);
                }
            }
            Event::PowerChanged { actor, by } => {
                if let Some(a) = self.actors.get_mut(actor) {
                    a.power = (a.power + by).clamp(0, a.max_power());
                }
            }
            Event::SpellLearned { actor, spell } => {
                if let Some(a) = self.actors.get_mut(actor) {
                    a.spells.retain(|s| !s.name.eq_ignore_ascii_case(&spell.name));
                    a.spells.push((**spell).clone());
                }
            }
            Event::Died { actor } => {
                if let Some(a) = self.actors.get_mut(actor) {
                    a.dead = true;
                    a.hp = 0;
                    if let Some(m) = &mut a.mind {
                        m.plan.clear();
                        m.companion = false;
                    }
                    // What they carried falls where they fell.
                    if let Some(room) = a.room.clone() {
                        for i in self.items.values_mut() {
                            if i.holder == Holder::Actor(actor.clone()) {
                                i.holder = Holder::Room(room.clone());
                                i.worn = false;
                            }
                        }
                    }
                }
            }
            Event::ConditionAdded { actor, condition } => {
                if let Some(a) = self.actors.get_mut(actor) {
                    a.conditions.retain(|c| !c.name.eq_ignore_ascii_case(&condition.name));
                    a.conditions.push(condition.clone());
                }
            }
            Event::ConditionEnded { actor, name } => {
                if let Some(a) = self.actors.get_mut(actor) {
                    a.conditions.retain(|c| !c.name.eq_ignore_ascii_case(name));
                }
            }
            Event::FormChanged { actor, form } => {
                if let Some(a) = self.actors.get_mut(actor) {
                    // Wounds carry over as a proportion, so a giant's bruise doesn't kill a mouse.
                    let before = a.max_hp().max(1);
                    a.form = form.as_deref().cloned();
                    let after = a.max_hp();
                    if a.hp > 0 {
                        a.hp = ((a.hp * after + before - 1) / before).clamp(1, after);
                    }
                    // A heron's day is not a man's: nobody goes on standing on one leg.
                    if let Some(m) = &mut a.mind {
                        m.plan.clear();
                    }
                }
            }
            Event::StatChanged { actor, stat, by } => {
                if let Some(a) = self.actors.get_mut(actor) {
                    let s = a.stats.entry(*stat).or_insert(10);
                    *s = (*s + by).clamp(1, 25);
                }
            }
            Event::XpGained { by } => {
                if let Some(a) = self.actors.get_mut(PC) {
                    a.xp += by;
                }
            }
            Event::LevelGained { stat } => {
                if let Some(a) = self.actors.get_mut(PC) {
                    let before = a.max_hp();
                    a.level += 1;
                    let s = a.stats.entry(*stat).or_insert(10);
                    *s = (*s + 1).min(25);
                    a.hp += a.max_hp() - before;
                }
            }
            Event::FeelingChanged { actor, by } => self.mind(actor, |m| m.feeling = (m.feeling + by).clamp(-5, 5)),
            Event::StanceSet { actor, stance } => self.mind(actor, |m| {
                m.stance = *stance;
                if *stance == Stance::Hostile {
                    m.companion = false;
                }
            }),
            Event::CompanionSet { actor, joined } => self.mind(actor, |m| {
                m.companion = *joined;
                m.plan.clear();
            }),
            Event::Beaten { actor } => self.mind(actor, |m| {
                m.beaten = true;
                if m.stance == Stance::Hostile {
                    m.stance = Stance::Wary;
                }
            }),
            Event::Met { actor } => self.mind(actor, |m| m.met = true),
            Event::Recognised { actor, species } => self.mind(actor, |m| {
                if !m.knows_forms.contains(species) {
                    m.knows_forms.push(species.clone());
                }
            }),
            Event::Learned { actor, fact } => {
                if actor == PC {
                    if !self.journal.iter().any(|f| f.eq_ignore_ascii_case(fact)) {
                        self.journal.push(fact.clone());
                    }
                } else {
                    self.mind(actor, |m| {
                        if !m.knows.contains(fact) {
                            m.knows.push(fact.clone());
                        }
                    });
                }
            }
            Event::PlanSet { actor, goal, plan, turn } => self.mind(actor, |m| {
                if !goal.is_empty() {
                    m.goal = goal.clone();
                }
                m.plan = plan.clone();
                m.last_plan = *turn;
            }),
            Event::StepDone { actor } => self.mind(actor, |m| {
                if !m.plan.is_empty() {
                    m.plan.remove(0);
                }
            }),
            Event::StepSpent { actor } => self.mind(actor, |m| {
                if let Some(s) = m.plan.first_mut() {
                    s.turns = s.turns.saturating_sub(1);
                }
            }),
            Event::MilestoneDone { id } => {
                let turn = self.turn;
                if let Some(m) = self.outline.milestones.iter_mut().find(|m| m.id == *id && !m.done) {
                    m.done = true;
                    self.score += m.points;
                    self.last_progress = turn;
                    self.hints = 0;
                }
            }
            Event::RouteAdded { milestone, route } => {
                if let Some(m) = self.outline.milestones.iter_mut().find(|m| m.id == *milestone) {
                    m.routes.push(route.clone());
                }
            }
            Event::ScoreGained { points, .. } => self.score += points,
            Event::HintGiven => self.hints += 1,
            Event::TimePassed { minutes } => self.clock += minutes.max(&0),
            Event::TurnTaken => self.turn += 1,
            Event::Progress => self.last_progress = self.turn,
            Event::Ended { how, text } => self.ended = Some((*how, text.clone())),
            Event::BookBegun { outline, title, source } => {
                // One written world gives way to the next; nothing of it is carried over but the hero.
                if outline.realm.is_some() {
                    self.rooms.clear();
                    self.items.clear();
                    self.actors.retain(|id, _| id == PC);
                }
                let old = std::mem::take(&mut self.outline.first_aim);
                self.journal.retain(|f| *f != old);
                self.outline = (**outline).clone();
                self.book += 1;
                self.book_title = title.clone();
                self.book_source = source.clone();
                self.ended = None;
                self.epilogue = false;
                self.score = 0;
                self.hints = 0;
                self.near_change = 0;
                self.flags.clear();
                self.clocks.clear();
                self.last_progress = self.turn;
            }
            Event::ItemLit { item, on } => {
                if let Some(i) = self.items.get_mut(item) {
                    if let Some(l) = i.lamp.as_mut().filter(|l| *on && l.each > 0) {
                        l.left = l.each;
                        l.uses -= 1;
                    }
                    i.light = *on;
                }
            }
            Event::FuelLeft { item, left } => {
                if let Some(l) = self.items.get_mut(item).and_then(|i| i.lamp.as_mut()) {
                    l.left = *left;
                }
            }
            Event::ItemHidden { item, hidden } => {
                if let Some(i) = self.items.get_mut(item) {
                    i.hidden = *hidden;
                }
            }
            Event::ItemFixed { item, fixed } => {
                if let Some(i) = self.items.get_mut(item) {
                    i.portable = !*fixed;
                }
            }
            Event::ActorLeft { actor } => {
                if let Some(a) = self.actors.get_mut(actor).filter(|a| a.id != PC) {
                    a.room = None;
                }
            }
            Event::ActorShown { actor, shown } => {
                if let Some(a) = self.actors.get_mut(actor) {
                    a.shown = shown.clone();
                }
            }
            Event::FlagSet { flag, to } => {
                if *to == 0 {
                    self.flags.remove(flag);
                } else {
                    self.flags.insert(flag.clone(), *to);
                }
            }
            Event::ClockSet { clock, due } => {
                match due {
                    Some(d) => self.clocks.insert(clock.clone(), *d),
                    None => self.clocks.remove(clock),
                };
            }
            Event::ChangeNeared => self.near_change += 1,
            Event::Continued => {
                self.ended = None;
                self.epilogue = true;
            }
        }
    }

    fn mind(&mut self, actor: &str, f: impl FnOnce(&mut Mind)) {
        if let Some(m) = self.actors.get_mut(actor).and_then(|a| a.mind.as_mut()) {
            f(m);
        }
    }

    // ------------------------------------------------------------ looking around

    pub fn pc(&self) -> &Actor {
        static NOBODY: std::sync::LazyLock<Actor> = std::sync::LazyLock::new(Actor::default);
        self.actors.get(PC).unwrap_or(&NOBODY)
    }
    pub fn here(&self) -> Option<&Room> {
        self.rooms.get(self.pc().room.as_ref()?)
    }
    pub fn here_id(&self) -> Id {
        self.pc().room.clone().unwrap_or_default()
    }
    /// Is `what` somewhere inside `container`?
    pub fn inside(&self, what: &str, container: &str) -> bool {
        let mut at = what.to_string();
        for _ in 0..32 {
            match self.items.get(&at).map(|i| &i.holder) {
                Some(Holder::Item(c)) if c == container => return true,
                Some(Holder::Item(c)) => at = c.clone(),
                _ => return false,
            }
        }
        true
    }
    /// The room a thing is in, whoever is carrying it.
    pub fn room_of(&self, item: &str) -> Option<Id> {
        let mut at = item.to_string();
        for _ in 0..32 {
            match &self.items.get(&at)?.holder {
                Holder::Room(r) => return Some(r.clone()),
                Holder::Actor(a) => return self.actors.get(a)?.room.clone(),
                Holder::Item(c) => at = c.clone(),
                Holder::Gone => return None,
            }
        }
        None
    }
    /// Who has it, directly or in a bag.
    pub fn carrier_of(&self, item: &str) -> Option<Id> {
        let mut at = item.to_string();
        for _ in 0..32 {
            match &self.items.get(&at)?.holder {
                Holder::Actor(a) => return Some(a.clone()),
                Holder::Item(c) => at = c.clone(),
                _ => return None,
            }
        }
        None
    }
    pub fn held_by<'a>(&'a self, h: &'a Holder) -> impl Iterator<Item = &'a Item> {
        self.items.values().filter(move |i| i.holder == *h)
    }
    pub fn carried(&self, actor: &str) -> Vec<&Item> {
        self.items.values().filter(|i| i.holder == Holder::Actor(actor.into())).collect()
    }
    /// Things a person in the room could see or reach: on the floor, carried by the player, and
    /// in anything open. Things other people carry are left to the referee.
    pub fn reachable(&self) -> Vec<&Item> {
        let here = self.here_id();
        self.items
            .values()
            .filter(|i| {
                if i.hidden {
                    return false;
                }
                let mut at = *i;
                for _ in 0..32 {
                    match &at.holder {
                        Holder::Room(r) => return *r == here,
                        Holder::Actor(a) => return a == PC,
                        Holder::Item(c) => match self.items.get(c) {
                            Some(c) if c.open || !c.container => at = c,
                            _ => return false,
                        },
                        Holder::Gone => return false,
                    }
                }
                false
            })
            .collect()
    }
    /// Living people in a room, not counting the player.
    pub fn people_in(&self, room: &str) -> Vec<&Actor> {
        self.actors.values().filter(|a| a.id != PC && !a.dead && a.room.as_deref() == Some(room)).collect()
    }
    pub fn people_here(&self) -> Vec<&Actor> {
        self.people_in(&self.here_id())
    }
    pub fn foes_here(&self) -> Vec<&Actor> {
        self.people_here()
            .into_iter()
            .filter(|a| a.mind.as_ref().is_some_and(|m| m.stance == Stance::Hostile && !m.beaten))
            .collect()
    }
    /// Can the player see in this room?
    pub fn lit(&self) -> bool {
        let Some(r) = self.here() else { return true };
        let lamps = self.flag(&format!("bright {}", r.id));
        lamps > 0
            || !r.dark && lamps == 0
            || self.pc().can(Cap::SeeInDark)
            || self.items.values().any(|i| i.light && self.room_of(&i.id).as_deref() == Some(&r.id))
    }
    pub fn find_by_plot(&self, name: &str) -> Option<Id> {
        let m = |p: &str| !p.is_empty() && p.eq_ignore_ascii_case(name);
        self.rooms
            .values()
            .find(|r| m(&r.plot))
            .map(|r| r.id.clone())
            .or_else(|| self.items.values().find(|i| m(&i.plot)).map(|i| i.id.clone()))
            .or_else(|| self.actors.values().find(|a| m(&a.plot)).map(|a| a.id.clone()))
    }

    // ------------------------------------------------------------ getting about

    /// Why `who` can't use this exit right now, or `None` if they can.
    pub fn blocked(&self, who: &Actor, exit: &Exit) -> Option<String> {
        let ghost = who.can(Cap::Incorporeal);
        if !who.can(Cap::Walk) && !who.can(Cap::Fly) {
            let why = who.conditions.iter().find(|c| c.blocks.contains(&Cap::Walk));
            return Some(match why {
                Some(c) => format!("You can't go anywhere: {}.", c.name.to_lowercase()),
                None => "You can't move from this spot.".into(),
            });
        }
        if !exit.when.is_empty() && exit.or.is_empty() && !self.holds(&exit.when) {
            let no = "You can't go that way.";
            return Some(if exit.refusal.is_empty() { no.into() } else { exit.refusal.clone() });
        }
        if let Some(b) = &exit.barrier
            && !b.open
            && !ghost
            && !b.carries()
        {
            let d = if b.desc.is_empty() { "something" } else { b.desc.trim_end_matches('.') };
            let mut c = d.chars();
            let d: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
            return Some(format!("{d} bars the way."));
        }
        if let Some(n) = exit.needs
            && !who.can(n)
            && !(n == Cap::Climb && who.can(Cap::Fly))
            && !(n == Cap::Swim && who.can(Cap::Fly))
            && !ghost
        {
            return Some(format!("You would have to be able to {} to go that way.", n.phrase()));
        }
        if let Some(m) = exit.max_size
            && who.body().size > m
            && !who.can(Cap::Squeeze)
            && !ghost
        {
            return Some("You're too big to fit through there.".into());
        }
        None
    }

    /// Room ids from `from` to `to`, not including `from`, using only open ways.
    pub fn path(&self, who: &Actor, from: &str, to: &str, visited_only: bool) -> Option<Vec<Id>> {
        if from == to {
            return Some(vec![]);
        }
        let mut prev: HashMap<Id, Id> = HashMap::new();
        let mut q = VecDeque::from([from.to_string()]);
        while let Some(at) = q.pop_front() {
            for x in &self.rooms.get(&at)?.exits {
                let Some(id) = self.leads(x) else { continue };
                if id == from || prev.contains_key(id) || self.blocked(who, x).is_some() {
                    continue;
                }
                let Some(r) = self.rooms.get(id) else { continue };
                if visited_only && !r.visited {
                    continue;
                }
                prev.insert(id.clone(), at.clone());
                if id == to {
                    let mut p = vec![to.to_string()];
                    while let Some(b) = prev.get(p.last()?) {
                        if b == from {
                            break;
                        }
                        p.push(b.clone());
                    }
                    p.reverse();
                    return Some(p);
                }
                q.push_back(id.clone());
            }
        }
        None
    }

    /// The room at the end of an exit, as things stand.
    pub fn leads<'a>(&self, x: &'a Exit) -> Option<&'a Id> {
        match &x.to {
            ExitTo::Room { .. } if !x.or.is_empty() && !self.holds(&x.when) => Some(&x.or),
            ExitTo::Room { id } => Some(id),
            ExitTo::Stub { .. } => None,
        }
    }
    /// The ways out that anybody would notice.
    pub fn ways<'a>(&'a self, r: &'a Room) -> impl Iterator<Item = &'a Exit> {
        r.exits.iter().filter(|x| self.holds(&x.secret))
    }
    /// The exit label leading from one room to a neighbouring one.
    pub fn way(&self, from: &str, to: &str) -> Option<&str> {
        self.rooms.get(from)?.exits.iter().find(|x| x.to == ExitTo::Room { id: to.into() }).map(|x| x.label.as_str())
    }

    pub fn day_and_time(&self) -> (i64, &'static str) {
        let h = self.clock.rem_euclid(1440) / 60;
        let t = match h {
            0..=4 => "night",
            5..=6 => "dawn",
            7..=11 => "morning",
            12..=13 => "midday",
            14..=17 => "afternoon",
            18..=20 => "evening",
            _ => "night",
        };
        (self.clock.div_euclid(1440) + 1, t)
    }
}

/// The compass, with the answer to "and how do I get back?".
pub const DIRECTIONS: [(&str, &str, &str); 12] = [
    ("north", "n", "south"),
    ("south", "s", "north"),
    ("east", "e", "west"),
    ("west", "w", "east"),
    ("northeast", "ne", "southwest"),
    ("southwest", "sw", "northeast"),
    ("northwest", "nw", "southeast"),
    ("southeast", "se", "northwest"),
    ("up", "u", "down"),
    ("down", "d", "up"),
    ("in", "in", "out"),
    ("out", "out", "in"),
];
pub fn direction(word: &str) -> Option<&'static str> {
    let w = word.trim().to_lowercase().replace([' ', '-'], "");
    DIRECTIONS.iter().find(|(l, s, _)| w == *l || w == *s).map(|d| d.0)
}
pub fn opposite(label: &str) -> Option<&'static str> {
    DIRECTIONS.iter().find(|d| label.eq_ignore_ascii_case(d.0)).map(|d| d.2)
}
