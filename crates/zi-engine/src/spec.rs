//! The shapes a model may describe things in, and turning them into real rooms, items, people,
//! bodies and spells. Everything is clamped here: a model can suggest a sword that does 500 damage.

use crate::lax;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zi_core::*;

macro_rules! spec {
    ($(#[$m:meta])* $name:ident { $($(#[$f:meta])* $field:ident : $ty:ty = $with:literal),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Default, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $name { $( $(#[$f])* #[serde(deserialize_with = $with)] pub $field: $ty ),* }
    };
}

spec!(FormSpec {
    species: String = "lax::text", sex: String = "lax::text", age: String = "lax::text",
    size: String = "lax::text", build: String = "lax::text", desc: String = "lax::text",
    can: Vec<String> = "lax::list", stats: BTreeMap<String, serde_json::Value> = "lax::any",
    weapon: String = "lax::text", weapon_die: i32 = "lax::number", armour: i32 = "lax::number",
    minutes: i32 = "lax::number", way_back: String = "lax::text",
});
spec!(ChangeSpec {
    place: String = "lax::text",
    cause: String = "lax::text",
    how: String = "lax::text",
    form: FormSpec = "lax::any",
    tell: String = "lax::text",
    elsewhere: String = "lax::text",
    first_aim: String = "lax::text",
});
spec!(ConditionSpec {
    name: String = "lax::text", desc: String = "lax::text", stats: BTreeMap<String, serde_json::Value> = "lax::any",
    blocks: Vec<String> = "lax::list", minutes: i32 = "lax::number",
});
spec!(SpellSpec {
    name: String = "lax::text", desc: String = "lax::text", kind: String = "lax::text", cost: i32 = "lax::number",
    prayer: bool = "lax::yes", helpful: bool = "lax::yes", die: i32 = "lax::number", minutes: i32 = "lax::number",
    condition: Option<ConditionSpec> = "lax::any", form: Option<FormSpec> = "lax::any", innate: bool = "lax::yes",
});
spec!(ItemSpec {
    name: String = "lax::text", aliases: Vec<String> = "lax::list", desc: String = "lax::text",
    fixed: bool = "lax::yes", weight: i32 = "lax::number", size: String = "lax::text",
    container: bool = "lax::yes", open: bool = "lax::yes", locked: bool = "lax::yes", key: String = "lax::text",
    slot: String = "lax::text", worn: bool = "lax::yes", damage: i32 = "lax::number", armour: i32 = "lax::number",
    light: bool = "lax::yes", owner: String = "lax::text", inside: String = "lax::text",
    scenery: bool = "lax::yes", plot: String = "lax::text", read: String = "lax::text", first: String = "lax::text",
});
spec!(StepSpec {
    act: String = "lax::text",
    target: String = "lax::text",
    to: String = "lax::text",
    turns: i32 = "lax::number",
    shown: String = "lax::text",
});
spec!(PersonSpec {
    name: String = "lax::text", aliases: Vec<String> = "lax::list", desc: String = "lax::text",
    gender: String = "lax::text", pronouns: String = "lax::text", class: String = "lax::text",
    background: String = "lax::text", body: FormSpec = "lax::any", born: Option<FormSpec> = "lax::any",
    stats: BTreeMap<String, serde_json::Value> = "lax::any", level: i32 = "lax::number",
    personality: String = "lax::text", manner: String = "lax::text", motive: String = "lax::text",
    goal: String = "lax::text", doing: String = "lax::text", knows: Vec<String> = "lax::list",
    secrets: Vec<String> = "lax::list", feeling: i32 = "lax::number", stance: String = "lax::text",
    deadly: bool = "lax::yes", boss: bool = "lax::yes", spells: Vec<SpellSpec> = "lax::list",
    carries: Vec<ItemSpec> = "lax::list", plot: String = "lax::text",
});
spec!(ExitSpec {
    label: String = "lax::text",
    hint: String = "lax::text",
    place: String = "lax::text",
    to: String = "lax::text",
    barrier: String = "lax::text",
    key: String = "lax::text",
    needs: String = "lax::text",
    max_size: String = "lax::text",
});
spec!(RoomSpec {
    name: String = "lax::text", desc: String = "lax::text", look: String = "lax::text", region: String = "lax::text",
    folk: String = "lax::text",
    dark: bool = "lax::yes", exits: Vec<ExitSpec> = "lax::list", items: Vec<ItemSpec> = "lax::list",
    people: Vec<PersonSpec> = "lax::list",
});

fn stats(m: &BTreeMap<String, serde_json::Value>, lo: i32, hi: i32) -> BTreeMap<Stat, i32> {
    m.iter()
        .filter_map(|(k, v)| {
            let n = v.as_f64().or_else(|| v.as_str()?.trim_start_matches('+').parse().ok())?;
            Some((Stat::from_word(k)?, (n as i32).clamp(lo, hi)))
        })
        .collect()
}
fn caps(v: &[String]) -> Vec<Cap> {
    let mut c: Vec<Cap> = v.iter().filter_map(|w| Cap::from_word(w)).collect();
    c.sort();
    c.dedup();
    c
}
/// "Grey button caps" is a common noun with a capital; "Great Stamp" is a name.
fn plain_name(s: &str) -> String {
    let caps = s.split_whitespace().filter(|w| w.starts_with(char::is_uppercase)).count();
    if caps == 1 && s.starts_with(char::is_uppercase) && s.contains(' ') && !s.contains("'s ") {
        s.chars().take(1).flat_map(char::to_lowercase).chain(s.chars().skip(1)).collect()
    } else {
        s.into()
    }
}
/// Cuts to a length at a word, and drops control characters a terminal might obey.
pub fn clip(s: &str, max: usize) -> String {
    let clean: String = s.chars().filter(|c| !c.is_control() || *c == '\n').collect();
    if clean.chars().count() <= max {
        return clean.trim().into();
    }
    let cut: String = clean.chars().take(max).collect();
    cut.rsplit_once(' ').map(|(a, _)| a.to_string()).unwrap_or(cut)
}

impl FormSpec {
    /// `now` is the game clock, for bodies that wear off.
    pub fn make(&self, now: i64) -> Form {
        let mut c = caps(&self.can);
        if c.is_empty() {
            c = Form::human("", "", "").caps;
        }
        Form {
            species: if self.species.is_empty() { "human".into() } else { clip(&self.species, 40) },
            sex: clip(&self.sex, 30),
            age: clip(&self.age, 30),
            size: Size::from_word(&self.size).unwrap_or_default(),
            build: clip(&self.build, 80),
            desc: clip(&self.desc, 300),
            caps: c,
            sets: stats(&self.stats, 1, body::MAX_STAT),
            mods: BTreeMap::new(),
            natural_weapon: (self.weapon_die > 1).then(|| {
                let w = if self.weapon.is_empty() { "natural weapons".into() } else { clip(&self.weapon, 40) };
                (w, self.weapon_die.clamp(2, 14))
            }),
            armour: self.armour.clamp(0, 6),
            until: (self.minutes > 0).then(|| now + self.minutes.min(100_000) as i64),
            way_back: clip(&self.way_back, 200),
        }
    }
}
impl ConditionSpec {
    pub fn make(&self, now: i64) -> Condition {
        Condition {
            name: clip(&self.name, 40),
            desc: clip(&self.desc, 200),
            mods: stats(&self.stats, -12, 12),
            blocks: caps(&self.blocks),
            until: (self.minutes > 0).then(|| now + self.minutes.min(100_000) as i64),
        }
    }
}
impl SpellSpec {
    pub fn make(&self) -> Option<Spell> {
        if self.name.is_empty() {
            return None;
        }
        let kind = match self.kind.to_lowercase().as_str() {
            "heal" => SpellKind::Heal,
            "transform" | "polymorph" | "shape" => SpellKind::Transform,
            "dispel" | "undo" => SpellKind::Dispel,
            "condition" | "bless" | "curse" | "hinder" => SpellKind::Condition,
            _ => SpellKind::Harm,
        };
        let form = self.form.as_ref().map(|f| Form { until: None, ..f.make(0) });
        let condition = self.condition.as_ref().map(|c| Condition { until: None, ..c.make(0) });
        // A transformation into nothing in particular isn't a spell.
        if kind == SpellKind::Transform && form.is_none() || kind == SpellKind::Condition && condition.is_none() {
            return None;
        }
        Some(Spell {
            name: clip(&self.name, 40),
            desc: clip(&self.desc, 200),
            kind,
            cost: self.cost.clamp(1, 8),
            prayer: self.prayer,
            kind_to_target: self.helpful || matches!(kind, SpellKind::Heal | SpellKind::Dispel),
            die: self.die.clamp(3, 12),
            minutes: self.minutes.clamp(0, 100_000) as i64,
            condition,
            form,
            innate: self.innate,
        })
    }
}
impl ItemSpec {
    pub fn make(&self, id: Id, holder: Holder) -> Item {
        let size = Size::from_word(&self.size).unwrap_or(Size::Small);
        Item {
            id,
            // The apostrophe people have on their keyboards.
            name: plain_name(&clip(&self.name, 60).replace('\u{2019}', "'")),
            aliases: self.aliases.iter().take(6).map(|a| clip(a, 40)).collect(),
            desc: sentence(&clip(&self.desc, 600)),
            portable: !self.fixed && size < Size::Huge,
            weight: self.weight.clamp(0, 5000),
            size,
            container: self.container,
            open: self.container && self.open && !self.locked,
            locked: self.container && self.locked,
            key: clip(&self.key, 60),
            slot: clip(&self.slot, 20).to_lowercase(),
            worn: self.worn && !self.slot.is_empty(),
            damage: self.damage.clamp(0, 12),
            armour: self.armour.clamp(0, 5),
            light: self.light,
            owner: clip(&self.owner, 60),
            holder,
            plot: clip(&self.plot, 80),
            scenery: self.scenery || self.fixed,
            read: clip(&self.read, 1500),
            first: if self.fixed || self.scenery { String::new() } else { clip(&self.first, 300) },
            lamp: if self.fixed { None } else { lamp(&self.name) },
            ..Item::default()
        }
    }
}
/// "a stout branch" as it is printed when somebody looks at it.
fn sentence(s: &str) -> String {
    let end = if s.is_empty() || s.ends_with(|c: char| ".!?\"\u{201d}\u{2026})".contains(c)) { "" } else { "." };
    format!("{}{end}", zi_core::tick::cap_first(s))
}
/// Things that everybody knows how to put on and out.
fn lamp(name: &str) -> Option<Lamp> {
    let name = name.to_lowercase();
    let last = name.split(" of ").next().and_then(|n| n.split_whitespace().last()).unwrap_or("").trim_end_matches('s');
    let flame = ["torch", "candle", "taper"].contains(&last);
    (flame || ["lamp", "lantern", "flashlight"].contains(&last)).then(|| Lamp {
        flame,
        strikes: true,
        ..Lamp::default()
    })
}
impl PersonSpec {
    pub fn make(&self, id: Id, room: Option<Id>) -> Actor {
        let mut base = self.body.make(0);
        base.until = None;
        // What a person's own body gives them belongs in their own numbers.
        let mut own = stats(&self.stats, 1, body::MAX_STAT);
        for (k, v) in std::mem::take(&mut base.sets) {
            own.entry(k).or_insert(v);
        }
        for s in Stat::ALL {
            own.entry(s).or_insert(10);
        }
        // Somebody already changed when we meet them: this body is a shape they wear.
        let (mut desc, mut form) = (clip(&self.desc, 600), None);
        let born =
            self.born.as_ref().filter(|b| !b.species.is_empty() && !b.species.eq_ignore_ascii_case(&base.species));
        if let Some(b) = born {
            let mut now = std::mem::replace(&mut base, Form { until: None, ..b.make(0) });
            now.desc = std::mem::replace(&mut desc, clip(&b.desc, 300));
            if desc.is_empty() {
                desc = format!("{}, {}.", plain_name(&base.species), base.sex);
            }
            base.sets.clear();
            for s in [Stat::Strength, Stat::Agility, Stat::Vitality] {
                now.sets.insert(s, own.insert(s, 10).unwrap_or(10));
            }
            form = Some(now);
        }
        let mut a = Actor {
            id,
            name: clip(&self.name, 60),
            aliases: self.aliases.iter().take(6).map(|a| clip(a, 40)).collect(),
            desc,
            form,
            gender: clip(&self.gender, 40),
            pronouns: if self.pronouns.contains('/') { clip(&self.pronouns, 20) } else { "they/them".into() },
            class: clip(&self.class, 40),
            background: clip(&self.background, 600),
            stats: own,
            level: self.level.clamp(1, 12),
            spells: self.spells.iter().take(6).filter_map(SpellSpec::make).collect(),
            room,
            plot: clip(&self.plot, 80),
            base,
            mind: Some(Mind {
                personality: clip(&self.personality, 300),
                manner: clip(&self.manner, 200),
                motive: clip(&self.motive, 300),
                goal: clip(&self.goal, 200),
                plan: (!self.doing.is_empty())
                    .then(|| Step {
                        act: Act::Work,
                        target: String::new(),
                        to: String::new(),
                        turns: 6,
                        shown: clip(&self.doing, 100),
                    })
                    .into_iter()
                    .collect(),
                knows: self.knows.iter().take(8).map(|k| clip(k, 300)).collect(),
                secrets: self.secrets.iter().take(5).map(|k| clip(k, 300)).collect(),
                feeling: self.feeling.clamp(-5, 5),
                stance: stance(&self.stance).unwrap_or_default(),
                deadly: self.deadly,
                ..Mind::default()
            }),
            ..Actor::default()
        };
        a.hp = a.max_hp();
        a.power = a.max_power();
        a
    }
}
pub fn stance(s: &str) -> Option<Stance> {
    Some(match s.trim().to_lowercase().as_str() {
        "friendly" => Stance::Friendly,
        "neutral" => Stance::Neutral,
        "wary" | "suspicious" => Stance::Wary,
        "hostile" => Stance::Hostile,
        _ => return None,
    })
}
pub fn act(s: &str) -> Option<Act> {
    Some(match s.trim().to_lowercase().as_str() {
        "go" | "walk" | "travel" => Act::Go,
        "wait" => Act::Wait,
        "fetch" | "take" | "get" => Act::Fetch,
        "give" | "deliver" => Act::Give,
        "talk" | "tell" | "ask" => Act::Talk,
        "follow" => Act::Follow,
        "guard" | "watch" => Act::Guard,
        "attack" | "fight" => Act::Attack,
        "flee" | "hide" => Act::Flee,
        "work" => Act::Work,
        "sleep" | "rest" => Act::Sleep,
        _ => return None,
    })
}
