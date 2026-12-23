//! The nouns: rooms, exits, items, actors, bodies, minds and the story outline.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// `pc`, `r3` (room), `i12` (item) or `n4` (another character).
pub type Id = String;
pub const PC: &str = "pc";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stat {
    Strength,
    Iq,
    Piety,
    Vitality,
    Agility,
    Luck,
    Presence,
}
impl Stat {
    pub const ALL: [Stat; 7] =
        [Stat::Strength, Stat::Iq, Stat::Piety, Stat::Vitality, Stat::Agility, Stat::Luck, Stat::Presence];
    pub fn name(self) -> &'static str {
        match self {
            Stat::Strength => "Strength",
            Stat::Iq => "IQ",
            Stat::Piety => "Piety",
            Stat::Vitality => "Vitality",
            Stat::Agility => "Agility",
            Stat::Luck => "Luck",
            Stat::Presence => "Presence",
        }
    }
    /// Reads a model's or author's spelling: "STR", "intelligence", "Presence"...
    pub fn from_word(w: &str) -> Option<Stat> {
        let w = w.trim().to_lowercase();
        let k = w.get(..3).unwrap_or(&w);
        Some(match k {
            "str" => Stat::Strength,
            "iq" | "int" | "wit" => Stat::Iq,
            "pie" | "wis" | "wil" | "fai" => Stat::Piety,
            "vit" | "con" | "end" => Stat::Vitality,
            "agi" | "dex" | "spe" => Stat::Agility,
            "luc" | "luk" => Stat::Luck,
            "pre" | "cha" => Stat::Presence,
            _ => return None,
        })
    }
}

/// What a body can do. Code checks these before any dice are thrown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cap {
    /// Hands, or something as good: keys, tools, weapons, knots.
    Grasp,
    /// Human speech.
    Speak,
    /// Move about under one's own power.
    Walk,
    Climb,
    Swim,
    Fly,
    /// Pass through gaps no person could.
    Squeeze,
    SeeInDark,
    /// Pass through walls and be passed through.
    Incorporeal,
    BreatheWater,
}
impl Cap {
    pub fn from_word(w: &str) -> Option<Cap> {
        Some(match w.trim().to_lowercase().replace([' ', '-'], "_").as_str() {
            "grasp" | "hands" | "manipulate" | "hold" => Cap::Grasp,
            "speak" | "speech" | "talk" => Cap::Speak,
            "walk" | "move" | "run" => Cap::Walk,
            "climb" => Cap::Climb,
            "swim" => Cap::Swim,
            "fly" | "flight" => Cap::Fly,
            "squeeze" | "small_gaps" | "fit_small" => Cap::Squeeze,
            "see_in_dark" | "dark_sight" | "darkvision" | "night_vision" => Cap::SeeInDark,
            "incorporeal" | "phase" | "ghostly" => Cap::Incorporeal,
            "breathe_water" | "water_breathing" => Cap::BreatheWater,
            _ => return None,
        })
    }
    pub fn phrase(self) -> &'static str {
        match self {
            Cap::Grasp => "use hands",
            Cap::Speak => "speak",
            Cap::Walk => "walk",
            Cap::Climb => "climb",
            Cap::Swim => "swim",
            Cap::Fly => "fly",
            Cap::Squeeze => "slip through small gaps",
            Cap::SeeInDark => "see in the dark",
            Cap::Incorporeal => "pass through walls",
            Cap::BreatheWater => "breathe water",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Tiny,
    Small,
    #[default]
    Medium,
    Large,
    Huge,
}
impl Size {
    pub fn from_word(w: &str) -> Option<Size> {
        Some(match w.trim().to_lowercase().as_str() {
            "tiny" | "minute" => Size::Tiny,
            "small" | "little" => Size::Small,
            "medium" | "human" | "normal" | "average" => Size::Medium,
            "large" | "big" => Size::Large,
            "huge" | "giant" | "gigantic" => Size::Huge,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        ["tiny", "small", "medium", "large", "huge"][self as usize]
    }
}

/// A body. A person keeps their name, memories and training when this changes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Form {
    /// Short name others would use: "human", "red fox", "stone giant".
    pub species: String,
    pub sex: String,
    pub age: String,
    pub size: Size,
    pub build: String,
    /// One sentence of appearance.
    pub desc: String,
    pub caps: Vec<Cap>,
    /// Stats this body simply has, whoever is in it: a mouse's Strength is 1, a giant's 28.
    /// These replace the person's own number until they change back.
    pub sets: BTreeMap<Stat, i32>,
    /// Added to the person's own stats while in this body, for gentler changes.
    pub mods: BTreeMap<Stat, i32>,
    /// Claws, hooves, stone fists: (name, damage die).
    pub natural_weapon: Option<(String, i32)>,
    pub armour: i32,
    /// Game minute at which it wears off by itself.
    pub until: Option<i64>,
    /// How it could be undone, if anybody knows.
    pub way_back: String,
}
impl Form {
    pub fn human(sex: &str, age: &str, build: &str) -> Form {
        Form {
            species: "human".into(),
            sex: sex.into(),
            age: age.into(),
            build: build.into(),
            caps: vec![Cap::Grasp, Cap::Speak, Cap::Walk, Cap::Climb, Cap::Swim],
            ..Form::default()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Condition {
    pub name: String,
    pub desc: String,
    pub mods: BTreeMap<Stat, i32>,
    pub blocks: Vec<Cap>,
    pub until: Option<i64>,
}

/// What a spell does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpellKind {
    #[default]
    Harm,
    Heal,
    /// Lays a condition on the target, good or bad.
    Condition,
    /// Puts the target into another body.
    Transform,
    /// Ends conditions and returns the target to the body they were born in.
    Dispel,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Spell {
    pub name: String,
    pub desc: String,
    pub kind: SpellKind,
    /// Magic power it uses.
    pub cost: i32,
    /// True for prayers, which use Piety; other magic uses IQ.
    pub prayer: bool,
    /// Meant to help. Friendly targets don't resist.
    pub kind_to_target: bool,
    /// Harm or healing die.
    pub die: i32,
    /// How long a condition or a new body lasts, in game minutes. 0: until undone.
    pub minutes: i64,
    pub condition: Option<Condition>,
    pub form: Option<Form>,
    /// In the caster's nature: needs neither voice nor hands (a gorgon's look).
    pub innate: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "in", content = "id", rename_all = "lowercase")]
pub enum Holder {
    Room(Id),
    Actor(Id),
    Item(Id),
    /// Destroyed, eaten, spent.
    Gone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: Id,
    pub name: String,
    pub aliases: Vec<String>,
    pub desc: String,
    pub portable: bool,
    /// Pounds.
    pub weight: i32,
    pub size: Size,
    pub container: bool,
    pub open: bool,
    pub locked: bool,
    /// Name or id of what unlocks it.
    pub key: String,
    /// Where it is worn: "head", "body", "finger"... Empty if it isn't clothing.
    pub slot: String,
    pub worn: bool,
    /// Damage die: 4 knife, 6 club, 8 sword, 10 axe. 0 when it isn't a weapon.
    pub damage: i32,
    pub armour: i32,
    pub light: bool,
    /// Somebody who would object to its being taken.
    pub owner: String,
    pub holder: Holder,
    /// The outline's name for it, when the story turns on it.
    pub plot: String,
    /// Mentioned in the room's own description, so it needs no line of its own.
    pub scenery: bool,
    /// What is written on or in it.
    pub read: String,
    /// How it is told where it was first put, and afterwards. Empty: "There is a lamp here."
    pub first: String,
    pub lying: String,
    /// Here, but not to be seen until something brings it to light.
    pub hidden: bool,
    /// A light that can be put on and out.
    pub lamp: Option<Lamp>,
    /// Points for having it, and for bringing it home, in a world where treasure counts.
    pub points: i32,
    pub home: i32,
}
/// A light that can be put on and out, and may run low.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lamp {
    /// Turns of light left; -1 for as many as you like.
    pub left: i32,
    /// For matches: how long each lasts, and how many are left.
    pub each: i32,
    pub uses: i32,
    /// It is a flame, or takes a flame to light.
    pub flame: bool,
    /// Lights by itself, as a match does, without another flame.
    pub strikes: bool,
    /// What is said when so many turns are left.
    pub says: Vec<(i32, String)>,
}
impl Default for Lamp {
    fn default() -> Self {
        Lamp { left: -1, each: 0, uses: 0, flame: false, strikes: false, says: vec![] }
    }
}
impl Default for Item {
    fn default() -> Self {
        Item {
            id: String::new(),
            name: String::new(),
            aliases: vec![],
            desc: String::new(),
            portable: true,
            weight: 1,
            size: Size::Small,
            container: false,
            open: false,
            locked: false,
            key: String::new(),
            slot: String::new(),
            worn: false,
            damage: 0,
            armour: 0,
            light: false,
            owner: String::new(),
            holder: Holder::Gone,
            plot: String::new(),
            scenery: false,
            read: String::new(),
            first: String::new(),
            lying: String::new(),
            hidden: false,
            lamp: None,
            points: 0,
            home: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "lowercase")]
pub enum ExitTo {
    Room {
        id: Id,
    },
    /// Not built yet. `hint` is what can be told from here.
    Stub {
        hint: String,
        /// The key place it leads straight to, if the author or the lie of the land says so.
        #[serde(default)]
        place: String,
    },
}
impl Default for ExitTo {
    fn default() -> Self {
        ExitTo::Stub { hint: String::new(), place: String::new() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Barrier {
    /// "a locked oak door", "a rockfall".
    pub desc: String,
    pub open: bool,
    /// Item that opens it, by name or id. Empty if no key would help.
    pub key: String,
}
impl Barrier {
    /// "A flat boat on a rope" is how one gets across, not what stops one. Rooms sometimes come back with it as a barrier.
    pub fn carries(&self) -> bool {
        let d = self.desc.to_lowercase();
        let has = |v: &[&str]| d.split(|c: char| !c.is_alphabetic()).any(|w| v.contains(&w));
        has(&["boat", "ferry", "raft", "punt", "canoe", "coracle", "skiff", "dinghy"])
            && !has(&["locked", "padlocked", "chained", "chain", "gate", "door", "sunk", "sunken", "holed", "wrecked"])
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Exit {
    /// What can be told of it from this side.
    #[serde(default)]
    pub hint: String,
    /// "north", "up", or a phrase: "through the hedge".
    pub label: String,
    pub to: ExitTo,
    #[serde(default)]
    pub barrier: Option<Barrier>,
    /// A body must be able to do this: climb, swim, squeeze...
    #[serde(default)]
    pub needs: Option<Cap>,
    /// Largest body that fits.
    #[serde(default)]
    pub max_size: Option<Size>,
    /// In a written world: open only while this holds (see [`crate::realm`]), what is said when it doesn't, where the
    /// way leads instead, and what has to hold before anybody notices it at all.
    #[serde(default)]
    pub when: String,
    #[serde(default)]
    pub refusal: String,
    #[serde(default)]
    pub or: Id,
    #[serde(default)]
    pub secret: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Room {
    pub id: Id,
    pub name: String,
    pub desc: String,
    /// A few words for the illustrator.
    pub look: String,
    pub region: String,
    /// Passers-by and crowds: described, but nobody in particular until the player picks one out.
    pub folk: String,
    pub dark: bool,
    pub exits: Vec<Exit>,
    /// What has changed since `desc` was written.
    pub changes: Vec<String>,
    pub visited: bool,
    /// The outline's name for it, when it is a key place.
    pub plot: String,
    /// discovery, puzzle, person, atmosphere or danger.
    pub kind: String,
    /// In a written world: what is said to those who try a way that isn't one.
    pub walls: BTreeMap<String, String>,
    /// Parts of the description that change: for each `{name}` in it, the first text whose condition holds.
    pub slots: BTreeMap<String, Vec<(String, String)>>,
    /// Points for getting here.
    pub points: i32,
    /// Thieves and monsters keep out.
    pub sacred: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stance {
    Friendly,
    #[default]
    Neutral,
    Wary,
    Hostile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Act {
    Go,
    Wait,
    Fetch,
    Give,
    Talk,
    Follow,
    Guard,
    Attack,
    Flee,
    Work,
    Sleep,
}

/// One step of a plan that code can carry out without asking a model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub act: Act,
    /// Room, item or actor id, depending on `act`.
    #[serde(default)]
    pub target: Id,
    /// For `give`: who receives it.
    #[serde(default)]
    pub to: Id,
    /// How many turns it lasts, for wait, guard, work and sleep.
    #[serde(default)]
    pub turns: u32,
    /// What it looks like to a bystander: "mending a net".
    #[serde(default)]
    pub shown: String,
}

/// The parts of a character that only people run by the game have.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mind {
    pub personality: String,
    pub manner: String,
    pub motive: String,
    /// What they are trying to do today.
    pub goal: String,
    pub plan: Vec<Step>,
    pub knows: Vec<String>,
    /// Known to them and never shown to the narrator.
    pub secrets: Vec<String>,
    /// Toward the player: -5 (hates) to 5 (devoted).
    pub feeling: i32,
    pub stance: Stance,
    pub companion: bool,
    pub met: bool,
    /// Bodies of the player's they would recognise.
    pub knows_forms: Vec<String>,
    /// Willing and able to kill, which the text must make plain first.
    pub deadly: bool,
    pub last_plan: u32,
    /// Has broken off a fight and will not start again.
    pub beaten: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Actor {
    pub id: Id,
    pub name: String,
    pub aliases: Vec<String>,
    pub desc: String,
    pub gender: String,
    /// "she/her", "he/him", "they/them", "it/its".
    pub pronouns: String,
    pub class: String,
    pub background: String,
    /// The body they were born in, and the one they are in now if it differs.
    pub base: Form,
    pub form: Option<Form>,
    pub stats: BTreeMap<Stat, i32>,
    pub level: i32,
    pub xp: i32,
    pub hp: i32,
    /// Magic power left, and the spells it can be spent on.
    pub power: i32,
    pub spells: Vec<Spell>,
    pub conditions: Vec<Condition>,
    /// `None`: somewhere that has not been built yet.
    pub room: Option<Id>,
    pub dead: bool,
    pub plot: String,
    /// Absent for the player.
    pub mind: Option<Mind>,
    /// How their being here is told. Empty: "Bess is here, mending a net."
    pub shown: String,
}

// ---------------------------------------------------------------- story

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Route {
    pub how: String,
    /// Outline names of places, items and people it depends on.
    pub needs: Vec<String>,
    pub violent: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Milestone {
    pub id: String,
    pub title: String,
    /// How the referee can tell it has happened.
    pub when: String,
    pub routes: Vec<Route>,
    /// Vague, clearer, plain.
    pub hints: Vec<String>,
    pub points: i32,
    pub done: bool,
    /// In a written world: the condition that shows it is done.
    pub proof: String,
}

/// A place, thing or person the story needs, waiting to be put into the world.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seed {
    pub name: String,
    pub desc: String,
    /// For things and people: the key place where they start.
    pub place: String,
    /// Things only the engine and the character know.
    pub secret: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Outline {
    pub premise: String,
    pub goal: String,
    pub first_aim: String,
    /// In order; the last one is winning.
    pub milestones: Vec<Milestone>,
    pub endings: Vec<String>,
    /// Rough order in which they should be met.
    pub places: Vec<Seed>,
    pub items: Vec<Seed>,
    pub people: Vec<Seed>,
    pub rules: Vec<String>,
    pub tone: String,
    pub art_style: String,
    pub defeat: String,
    pub max_rooms: usize,
    /// gentle, normal or harsh.
    pub danger: String,
    /// A change of body that the story hangs on, if it has one. It is what the first milestone waits for.
    pub change: Option<Change>,
    /// The whole world, when it was written down in advance rather than made up during play.
    pub realm: Option<std::sync::Arc<crate::realm::Realm>>,
}

/// Settled before play, so that the program can bring it about when the player gets near, whatever anybody forgets.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
    /// The key place where it waits.
    pub place: String,
    /// The outline's name for the thing or person that does it; empty if the place itself does.
    pub cause: String,
    /// The ordinary things to do there that set it off.
    pub how: String,
    pub form: Form,
    /// What is seen and felt as it happens.
    pub tell: String,
    /// How it finds a hero who never goes there.
    pub elsewhere: String,
    /// The turn by which it happens wherever the hero is.
    pub by: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ending {
    Won,
    Died,
}
