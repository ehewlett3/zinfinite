//! World files: a whole world written down in advance, as TOML. docs/WORLDS.md is the author's side of this.

use crate::spec::PersonSpec;
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use zi_core::realm::{Blows, Dark, Death, Prowler, Realm, Rule};
use zi_core::*;

/// The worlds that come with the program.
const BUILT_IN: [(&str, &str); 3] = [
    ("zork1", include_str!("../../../adventures/worlds/zork1.toml")),
    ("zork2", include_str!("../../../adventures/worlds/zork2.toml")),
    ("zork3", include_str!("../../../adventures/worlds/zork3.toml")),
];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorldFile {
    /// Name of the first room.
    start: String,
    /// Hour of the day.
    hour: i64,
    premise: String,
    tone: String,
    goal: String,
    art_style: String,
    danger: String,
    /// The adventure that follows this one.
    next: String,
    /// The container that treasures are brought to.
    home: String,
    max_score: i32,
    ranks: Vec<(i32, String)>,
    /// The room that is a sliding-block puzzle.
    puzzle: String,
    /// What the referee should know everywhere.
    notes: String,
    death: Death,
    dark: Dark,
    prowler: Option<Prowler>,
    /// How the player's own blows are told.
    blows: Blows,
    flags: Vec<String>,
    #[serde(rename = "let")]
    lets: BTreeMap<String, String>,
    room: BTreeMap<String, RoomFile>,
    item: BTreeMap<String, ItemFile>,
    person: BTreeMap<String, PersonFile>,
    rule: Vec<Rule>,
    step: Vec<StepFile>,
}
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RoomFile {
    name: String,
    region: String,
    text: String,
    look: String,
    dark: bool,
    /// Nothing but water, or air: things that land here are lost.
    water: bool,
    sacred: bool,
    points: i32,
    note: String,
    exits: BTreeMap<String, ExitFile>,
    slots: BTreeMap<String, Vec<SlotFile>>,
}
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SlotFile {
    #[serde(rename = "if")]
    when: String,
    text: String,
}
/// `north = "KITCHEN"`, `east = "=The door is boarded."` or the whole table.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum ExitFile {
    Plain(String),
    Full {
        #[serde(default)]
        to: String,
        #[serde(default, rename = "if")]
        when: String,
        #[serde(default, rename = "else")]
        no: String,
        #[serde(default)]
        or: String,
        #[serde(default)]
        secret: String,
    },
}
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ItemFile {
    name: String,
    words: Vec<String>,
    #[serde(rename = "in")]
    at: String,
    desc: String,
    first: String,
    lying: String,
    read: String,
    weight: Option<i32>,
    /// Can't be carried off.
    fixed: bool,
    /// Told of in the room's own description.
    scenery: bool,
    holds: bool,
    open: bool,
    locked: bool,
    hidden: bool,
    worn: String,
    weapon: i32,
    points: i32,
    home: i32,
    shining: bool,
    lamp: Option<Lamp>,
}
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct PersonFile {
    name: String,
    words: Vec<String>,
    #[serde(rename = "in")]
    at: String,
    desc: String,
    shown: String,
    species: String,
    size: String,
    pronouns: String,
    nature: String,
    manner: String,
    goal: String,
    secret: String,
    stance: String,
    strength: i32,
    agility: i32,
    vitality: i32,
    level: i32,
    claws: i32,
    deadly: bool,
    mute: bool,
    blows: Blows,
}
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct StepFile {
    title: String,
    done: String,
    hints: Vec<String>,
}

/// The world an adventure asks for: one of the player's own files, or one that comes with the program.
pub fn load(name: &str, dirs: &[PathBuf]) -> Result<WorldFile> {
    let plain = name.trim_end_matches(".toml");
    if plain.is_empty() || !plain.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("{name:?} is not the name of a world file");
    }
    for d in dirs {
        let f = d.join("worlds").join(format!("{plain}.toml"));
        if let Ok(s) = std::fs::read_to_string(&f) {
            return toml::from_str(&s).with_context(|| format!("reading {}", f.display()));
        }
    }
    let (_, s) =
        BUILT_IN.iter().find(|b| b.0 == plain).with_context(|| format!("there is no world file {plain}.toml"))?;
    toml::from_str(s).with_context(|| format!("reading the world {plain}"))
}

fn item(f: &ItemFile, id: Id, holder: Holder) -> Item {
    Item {
        id,
        name: f.name.clone(),
        aliases: f.words.clone(),
        desc: f.desc.clone(),
        portable: !f.fixed,
        weight: f.weight.unwrap_or(3),
        container: f.holds,
        open: f.open,
        locked: f.locked,
        slot: f.worn.clone(),
        damage: f.weapon,
        light: f.shining,
        holder,
        scenery: f.scenery,
        read: f.read.clone(),
        first: f.first.clone(),
        lying: f.lying.clone(),
        hidden: f.hidden,
        lamp: f.lamp.clone(),
        points: f.points,
        home: f.home,
        ..Item::default()
    }
}
fn person(f: &PersonFile, id: Id, room: Option<Id>) -> Actor {
    let or = |n: i32, d: i32| if n == 0 { d } else { n };
    let mut caps = vec![Cap::Grasp, Cap::Walk, Cap::Climb];
    if !f.mute {
        caps.push(Cap::Speak);
    }
    let base = Form {
        species: if f.species.is_empty() { "human".into() } else { f.species.clone() },
        size: Size::from_word(&f.size).unwrap_or_default(),
        desc: f.desc.clone(),
        caps,
        natural_weapon: (f.claws > 0).then(|| ("claws".into(), f.claws)),
        ..Form::default()
    };
    let stance = crate::spec::stance(&f.stance).unwrap_or_default();
    let mut a = Actor {
        id,
        name: f.name.clone(),
        aliases: f.words.clone(),
        desc: f.desc.clone(),
        pronouns: if f.pronouns.is_empty() { "it/its".into() } else { f.pronouns.clone() },
        stats: [
            (Stat::Strength, or(f.strength, 10)),
            (Stat::Agility, or(f.agility, 10)),
            (Stat::Vitality, or(f.vitality, 10)),
        ]
        .into(),
        level: or(f.level, 1),
        base,
        room,
        shown: f.shown.clone(),
        mind: Some(Mind {
            personality: f.nature.clone(),
            manner: f.manner.clone(),
            motive: f.goal.clone(),
            secrets: (!f.secret.is_empty()).then(|| f.secret.clone()).into_iter().collect(),
            stance,
            deadly: f.deadly,
            // Nobody here breaks off a fight that the story needs finished.
            feeling: if stance == Stance::Hostile { -5 } else { 0 },
            ..Mind::default()
        }),
        ..Actor::default()
    };
    a.hp = a.max_hp();
    a
}

impl WorldFile {
    /// Every room, thing and person in place, as events. With a player already in `w`, as when one book follows
    /// another, they are left where they are and [`Realm::start`] says where to put them.
    pub fn install(&self, w: &World, name: &str) -> Vec<Event> {
        let mut now = w.clone();
        let mut ev = vec![];
        // Ids first, because everything refers to everything else.
        let first: u32 = now.next_id("")[..].parse().unwrap_or(1);
        let kinds = [
            ('r', self.room.keys().collect::<Vec<_>>()),
            ('i', self.item.keys().collect()),
            ('n', self.person.keys().collect()),
        ];
        let all = kinds.iter().flat_map(|(p, names)| names.iter().map(move |k| (*p, *k)));
        let ids: BTreeMap<String, Id> = all.zip(first..).map(|((p, k), n)| (k.clone(), format!("{p}{n}"))).collect();
        let id = |k: &str| ids.get(k).cloned().unwrap_or_default();
        let death = Death {
            wakes: id(&self.death.wakes),
            fixed: self.death.fixed.iter().map(|(k, v)| (id(k), id(v))).collect(),
            scatter: self.death.scatter.iter().map(|k| id(k)).collect(),
            ..self.death.clone()
        };
        let prowler = self.prowler.clone().map(|p| Prowler {
            who: id(&p.who),
            den: id(&p.den),
            opens: p.opens.iter().map(|k| id(k)).collect(),
            ..p
        });
        let mut notes: BTreeMap<Id, String> =
            self.room.iter().filter(|r| !r.1.note.is_empty()).map(|(k, r)| (id(k), r.note.clone())).collect();
        notes.insert(String::new(), self.notes.clone());
        let mut rules = self.rule.clone();
        for (n, r) in rules.iter_mut().enumerate() {
            if r.id.is_empty() {
                r.id = format!("x{n}");
            }
            r.text = r.text.trim_end().to_string();
        }
        let realm = Realm {
            name: name.into(),
            ids: ids.clone(),
            start: id(&self.start),
            lets: self.lets.clone(),
            rules,
            notes,
            max: self.max_score,
            ranks: self.ranks.clone(),
            home: id(&self.home),
            death,
            dark: self.dark.clone(),
            prowler,
            puzzle: id(&self.puzzle),
            next: self.next.clone(),
            blows: std::iter::once((PC.to_string(), self.blows.clone()))
                .chain(self.person.iter().map(|(k, p)| (id(k), p.blows.clone())))
                .collect(),
        };
        let milestones = self
            .step
            .iter()
            .enumerate()
            .map(|(i, s)| Milestone {
                id: format!("m{}", i + 1),
                title: s.title.clone(),
                hints: s.hints.clone(),
                proof: s.done.clone(),
                ..Milestone::default()
            })
            .collect();
        let outline = Outline {
            premise: self.premise.clone(),
            goal: self.goal.clone(),
            tone: self.tone.clone(),
            art_style: self.art_style.clone(),
            danger: self.danger.clone(),
            max_rooms: self.room.len(),
            milestones,
            realm: Some(Arc::new(realm)),
            ..Outline::default()
        };
        let mut push = |e: Event| {
            now.apply(&e);
            ev.push(e);
        };
        push(if w.rooms.is_empty() {
            Event::OutlineSet { outline: Box::new(outline) }
        } else {
            Event::BookBegun { outline: Box::new(outline), title: String::new(), source: String::new() }
        });
        for f in &self.flags {
            push(Event::FlagSet { flag: f.clone(), to: 1 });
        }
        for (k, r) in &self.room {
            let (mut exits, mut walls) = (vec![], BTreeMap::new());
            for (label, _, _) in zi_core::world::DIRECTIONS {
                match r.exits.get(label) {
                    Some(ExitFile::Plain(s)) => match s.strip_prefix('=') {
                        Some(no) => drop(walls.insert(label.to_string(), no.to_string())),
                        None => {
                            exits.push(Exit { label: label.into(), to: ExitTo::Room { id: id(s) }, ..Exit::default() })
                        }
                    },
                    Some(ExitFile::Full { to, when, no, or, secret }) => exits.push(Exit {
                        label: label.into(),
                        to: ExitTo::Room { id: id(to) },
                        when: when.clone(),
                        refusal: no.clone(),
                        or: id(or),
                        secret: secret.clone(),
                        ..Exit::default()
                    }),
                    None => {}
                }
            }
            let slot = |v: &Vec<SlotFile>| v.iter().map(|s| (s.when.clone(), s.text.clone())).collect();
            push(Event::RoomAdded {
                room: Box::new(Room {
                    id: id(k),
                    name: r.name.clone(),
                    desc: r.text.trim().into(),
                    look: r.look.clone(),
                    region: r.region.clone(),
                    dark: r.dark,
                    sacred: r.sacred,
                    points: r.points,
                    kind: if r.water { "water".into() } else { String::new() },
                    exits,
                    walls,
                    slots: r.slots.iter().map(|(k, v)| (k.clone(), slot(v))).collect(),
                    ..Room::default()
                }),
            });
        }
        for (k, f) in &self.item {
            let at = id(&f.at);
            let holder = match at.chars().next() {
                Some('r') => Holder::Room(at),
                Some('i') => Holder::Item(at),
                Some('n') => Holder::Actor(at),
                _ => Holder::Gone,
            };
            push(Event::ItemAdded { item: Box::new(item(f, id(k), holder)) });
        }
        for (k, f) in &self.person {
            let at = (!f.at.is_empty()).then(|| id(&f.at));
            push(Event::ActorAdded { actor: Box::new(person(f, id(k), at)) });
        }
        ev
    }
    pub fn hour(&self) -> i64 {
        self.hour
    }
    /// Names in the file that belong to nothing.
    pub fn loose_ends(&self) -> Vec<String> {
        let mut bad = vec![];
        let mut known = |k: &str, what: &str, whose: &str| {
            if !k.is_empty() && !self.room.contains_key(k) && !self.item.contains_key(k) && !self.person.contains_key(k)
            {
                bad.push(format!("{whose}: there is no {k} for its {what}"));
            }
        };
        known(&self.start, "start", "the world");
        known(&self.home, "home", "the world");
        for (k, r) in &self.room {
            for (l, x) in &r.exits {
                match x {
                    ExitFile::Plain(s) if !s.starts_with('=') => known(s, l, k),
                    ExitFile::Full { to, or, .. } => {
                        known(to, l, k);
                        known(or, l, k);
                    }
                    _ => {}
                }
            }
        }
        self.item.iter().for_each(|(k, i)| known(&i.at, "place", k));
        self.person.iter().for_each(|(k, p)| known(&p.at, "place", k));
        bad
    }
}

/// Everything wrong with a world, for its author: names that lead nowhere, points that don't add up, places that can't
/// be reached.
pub fn faults(f: &WorldFile, name: &str) -> Vec<String> {
    let mut bad = f.loose_ends();
    let mut w = World::default();
    f.install(&w.clone(), name).iter().for_each(|e| w.apply(e));
    bad.extend(zi_core::realm::check(&w));
    let Some(r) = w.realm() else { return bad };
    let effects = || r.rules.iter().flat_map(|r| &r.then);
    let rooms: i32 = w.rooms.values().map(|r| r.points).sum();
    let things: i32 = w.items.values().map(|i| i.points + i.home).sum();
    let deeds: i32 = effects().filter_map(|t| t.split("score ").nth(1)?.split(' ').next()?.parse::<i32>().ok()).sum();
    if rooms + things + deeds != r.max {
        let all = rooms + things + deeds;
        bad.push(format!(
            "max_score is {}, but there are {all} points: rooms {rooms}, things {things}, rules {deeds}",
            r.max
        ));
    }
    for s in f.step.iter().filter(|s| w.holds(&s.done)) {
        bad.push(format!("the step {:?} is done from the start", s.title));
    }
    if !w.rooms.contains_key(&r.start) {
        bad.push("start doesn't name a room".into());
        return bad;
    }
    let mut seen = BTreeSet::from([r.start.clone(), r.death.wakes.clone()]);
    for t in effects() {
        if let Some(to) = t.rsplit(": ").next().unwrap_or(t).strip_prefix("go ") {
            seen.extend(to.split('|').map(|k| r.id(k)));
        }
    }
    loop {
        let before = seen.len();
        for x in seen.clone().iter().filter_map(|k| w.rooms.get(k)).flat_map(|r| &r.exits) {
            if let ExitTo::Room { id } = &x.to {
                seen.extend([id, &x.or].into_iter().filter(|i| !i.is_empty()).cloned());
            }
        }
        if seen.len() == before {
            break;
        }
    }
    let lost = w.rooms.keys().filter(|k| !seen.contains(*k));
    bad.extend(lost.map(|k| format!("nothing leads to {}", r.name_of(k))));
    bad
}

/// An adventurer of no particular description, as these games have always had. Stout enough for the work.
pub fn adventurer(name: &str) -> PersonSpec {
    let mut p = PersonSpec {
        name: if name.is_empty() { "Adventurer".into() } else { name.into() },
        desc: "An adventurer in stout boots, dressed for a long walk and a dusty cellar.".into(),
        class: "adventurer".into(),
        background: "Came looking for treasure, and for whatever else turns up.".into(),
        level: 2,
        ..PersonSpec::default()
    };
    p.body.species = "human".into();
    p.body.can = ["grasp", "speak", "walk", "climb", "swim"].map(String::from).to_vec();
    p.stats = ["strength", "agility", "vitality"].map(|s| (s.to_string(), 13.into())).into();
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worlds_that_come_with_the_program_are_sound() {
        for (name, _) in BUILT_IN {
            let f = load(name, &[]).unwrap_or_else(|e| panic!("{e:#}"));
            assert_eq!(faults(&f, name), Vec::<String>::new(), "{name}");
            assert!(f.step.iter().all(|s| s.hints.len() == 3 && !s.done.is_empty()), "{name}");
        }
    }
    #[test]
    fn the_example_in_the_guide_is_sound_and_mistakes_are_found() {
        let guide = include_str!("../../../docs/WORLDS.md");
        let example = guide.split("```toml\n").nth(1).unwrap().split("```").next().unwrap();
        assert_eq!(faults(&toml::from_str(example).unwrap(), "example"), Vec::<String>::new());
        for (right, wrong) in [
            ("north = \"HALL\"", "north = \"HAL\""),
            ("score 5 the", "scor 5 the"),
            ("points = 5", "points = 6"),
            ("to = \"CELLAR\"", "to = \"HALL\""),
            ("start = \"HALL\"", "start = \"HAUL\""),
        ] {
            assert!(example.contains(right), "{right}");
            let f = toml::from_str(&example.replace(right, wrong)).unwrap();
            assert!(!faults(&f, "example").is_empty(), "{wrong}");
        }
    }
}
