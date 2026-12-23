//! Making the world: the outline and hero before play, and new rooms just ahead of the player.

use crate::adventure::Adventure;
use crate::lax;
use crate::llm::{Call, Llm};
use crate::ops::add_person;
use crate::scene;
use crate::spec::*;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use zi_core::map::Bearings;
use zi_core::world::{direction, opposite};
use zi_core::*;

const WORLD: &str = include_str!("../../../prompts/world.md");
const SHAPES: &str = include_str!("../../../prompts/shapes.md");
const OUTLINE: &str = include_str!("../../../prompts/outline.md");
const SEQUEL: &str = include_str!("../../../prompts/sequel.md");
const HERO: &str = include_str!("../../../prompts/hero.md");
const ROOM: &str = include_str!("../../../prompts/room.md");

#[derive(Default, Deserialize)]
#[serde(default)]
struct RouteSpec {
    #[serde(deserialize_with = "lax::text")]
    how: String,
    #[serde(deserialize_with = "lax::list")]
    needs: Vec<String>,
    #[serde(deserialize_with = "lax::yes")]
    violent: bool,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct MilestoneSpec {
    #[serde(deserialize_with = "lax::text")]
    title: String,
    #[serde(deserialize_with = "lax::text")]
    when: String,
    #[serde(deserialize_with = "lax::list")]
    routes: Vec<RouteSpec>,
    #[serde(deserialize_with = "lax::list")]
    hints: Vec<String>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct SeedSpec {
    #[serde(deserialize_with = "lax::text")]
    name: String,
    #[serde(deserialize_with = "lax::text")]
    desc: String,
    #[serde(deserialize_with = "lax::text")]
    place: String,
    #[serde(deserialize_with = "lax::text")]
    secret: String,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct OutlineSpec {
    #[serde(deserialize_with = "lax::yes")]
    own_body_back: bool,
    #[serde(deserialize_with = "lax::text")]
    premise: String,
    #[serde(deserialize_with = "lax::text")]
    goal: String,
    #[serde(deserialize_with = "lax::text")]
    first_aim: String,
    #[serde(deserialize_with = "lax::text")]
    tone: String,
    #[serde(deserialize_with = "lax::text")]
    art_style: String,
    #[serde(deserialize_with = "lax::text")]
    defeat: String,
    #[serde(deserialize_with = "lax::text")]
    opening: String,
    #[serde(deserialize_with = "lax::number")]
    start_hour: i32,
    /// These two only for sequels.
    #[serde(deserialize_with = "lax::text")]
    title: String,
    #[serde(deserialize_with = "lax::number")]
    days_later: i32,
    #[serde(deserialize_with = "lax::list")]
    rules: Vec<String>,
    #[serde(deserialize_with = "lax::list")]
    endings: Vec<String>,
    #[serde(deserialize_with = "lax::list")]
    milestones: Vec<MilestoneSpec>,
    #[serde(deserialize_with = "lax::list")]
    places: Vec<SeedSpec>,
    #[serde(deserialize_with = "lax::list")]
    items: Vec<SeedSpec>,
    #[serde(deserialize_with = "lax::list")]
    people: Vec<SeedSpec>,
    #[serde(deserialize_with = "lax::any")]
    change: ChangeSpec,
}

/// The "place" of story items the hero has from the beginning.
const CARRIED: &str = "player";

fn same(a: &str, b: &str) -> bool {
    let n = |s: &str| s.to_lowercase().trim().trim_start_matches("the ").to_string();
    n(a) == n(b)
}

/// An outline, and how play begins.
#[derive(Clone, Serialize, Deserialize)]
pub struct Plan {
    pub outline: Outline,
    pub opening: String,
    pub hour: i32,
}

const CHANGE: &str = r#"
This story hangs on a CHANGE of the hero's body early on. "change" is REQUIRED, beside the rest:
"change": {"place": "exact name of the key place where it waits: never the first, and a separate place next door to it",
 "cause": "exact name of the item or person in your lists that does it, which starts at that place; empty if the place itself does",
 "how": "the ordinary things to do there that set it off. Any one of them is enough, the first time: touching, picking up, putting on, reading, signing, answering, drinking, or just staying. NO wish, password, right answer, second visit, permission or being alone may be needed",
 "form": FORM (the new body, exactly as settled; "minutes" 0; "way_back" says only that there is one),
 "tell": "2-3 sentences: what is seen and felt as the body changes, whatever set it off, told as in a fairy tale; anybody in a human shape stays decently dressed. Nobody named",
 "elsewhere": "2 sentences: how the cause finds the hero if they never go there: it is delivered, handed over, or its maker comes to them",
 "first_aim": "the hero's errand as one sentence, which cannot be finished anywhere but at that place and names it. No hint of what waits"}
The first milestone is this change and nothing else. No other milestone can be done before it, so nothing met earlier may give away the way back.
"tone" and "art_style" are used from the first line on, so they mustn't mention or hint at the change.
"#;

/// Is this a change the program can bring about by itself?
fn sound(c: &ChangeSpec, o: &OutlineSpec) -> bool {
    let at = o.places.iter().position(|p| same(&p.name, &c.place));
    at.is_some_and(|i| i > 0) && !c.tell.is_empty() && !(c.form.species.is_empty() && c.form.sex.is_empty())
}

/// Turns an adventure file into a story that can be won, and makes sure of it.
pub async fn outline(llm: &Llm, a: &Adventure) -> Result<Plan> {
    let mut user = a.for_prompt();
    if a.get("OPENING").is_empty() {
        user += "\nThis adventure has no OPENING section. Leave \"opening\" empty: it is written later.";
    }
    if a.change_by().is_some() {
        user += CHANGE;
    }
    let mut spec: OutlineSpec = llm
        .json(Call { role: "outline", system: format!("{WORLD}\n{OUTLINE}"), user, max_tokens: 9000, temperature: 0.6 })
        .await?;
    // It is easily forgotten at the end of so long an answer, and the story can't move without it.
    if a.change_by().is_some() && !sound(&spec.change, &spec) {
        let list = |v: &[SeedSpec]| {
            v.iter().map(|s| format!("- {} (at {}): {}", s.name, s.place, s.desc)).collect::<Vec<_>>().join("\n")
        };
        let user = format!(
            "{}\nTHE STORY\n{}\nPLACES, the first being where it opens\n{}\nITEMS\n{}\nPEOPLE\n{}\n{CHANGE}\nAnswer with \
             one JSON object holding only \"change\".",
            a.for_prompt(),
            spec.premise,
            list(&spec.places),
            list(&spec.items),
            list(&spec.people)
        );
        let call =
            Call { role: "change", system: format!("{WORLD}\n{SHAPES}"), user, max_tokens: 1500, temperature: 0.6 };
        spec.change = llm.json::<OutlineSpec>(call).await?.change;
        ensure!(sound(&spec.change, &spec), "the story came back without its change");
    }
    let opening = a.get("OPENING").to_string();
    let hour = if (1..24).contains(&spec.start_hour) { spec.start_hour } else { 8 };
    Ok(Plan { outline: check_outline(spec, a)?, opening, hour })
}

/// The first words of an adventure that has none of its own. The writer isn't shown the author's notes: shown them, it
/// says them over again to the player, surprises and all.
pub async fn opening(llm: &Llm, a: &Adventure, plan: &Plan, hero: &PersonSpec) -> Result<String> {
    let o = &plan.outline;
    let Some(first) = o.places.first() else { return Ok(String::new()) };
    let system = "You write the opening of a text adventure in the manner of Infocom: 2 short paragraphs, 70 to 130 words in \
                  all, second person, present tense. Begin in the middle of something the hero is doing with their hands \
                  at this moment. Work in where they are, their trade, today's errand, why it matters, and the name of the \
                  place it takes them to. Name particular things and people, by their proper names. Plain, concrete, dry. \
                  Don't name the hero. Don't sum up their life, their place in society or what they have never thought \
                  about, and don't foretell anything: their body is the one they have always had. Nobody appears or speaks \
                  but those listed under THERE, and the hero has nothing but what CARRIES lists. It ends with the hero still at the place where it opens, the errand not yet \
                  begun: they haven't set off. Answer with one JSON object: {\"opening\": \"\"}";
    let people: Vec<String> = o
        .people
        .iter()
        .filter(|p| same(&p.place, &first.name))
        .map(|p| format!("{}, {}", p.name, clip(&p.desc, 160)))
        .collect();
    let things: Vec<&str> = hero.carries.iter().map(|i| i.name.as_str()).collect();
    // Of what chance settled, only the world is known to everybody.
    let world = a.get("GUIDELINES").lines().rev().find_map(|l| l.strip_prefix("World: ")).unwrap_or_default();
    let user = format!(
        "WORLD: {world}\nWHERE IT OPENS: {}. {}\nTHERE: {}\nTHE HERO: {}, {}. {}\nCARRIES: {}\nTODAY'S ERRAND: {}",
        first.name,
        first.desc,
        if people.is_empty() { "nobody of note".into() } else { people.join("; ") },
        hero.class,
        hero.gender,
        hero.background,
        things.join(", "),
        o.first_aim
    );
    let mut best = String::new();
    for again in
        ["", "\nWrite it afresh, about this one morning only, with no general statements about the hero or the world."]
    {
        let user = format!("{user}{again}");
        let call = Call { role: "opening", system: system.into(), user, max_tokens: 900, temperature: 0.8 };
        let t = llm.json::<OutlineSpec>(call).await?.opening;
        if !t.trim().is_empty() {
            best = t;
            if !a.echoed(&best) {
                break;
            }
        }
    }
    ensure!(!best.is_empty(), "the opening came back empty");
    Ok(best)
}

pub struct Sequel {
    pub plan: Plan,
    pub title: String,
    pub days: i64,
    /// The time between has given the hero their own body back.
    pub own_body: bool,
}
/// The next book. `history` is what became of the last one; `wish` is anything the player asked for.
pub async fn sequel(
    llm: &Llm,
    old: &Adventure,
    new: Option<&Adventure>,
    w: &World,
    history: &str,
    wish: &str,
) -> Result<Sequel> {
    let mut u = format!("{history}\n\nROOMS THAT EXIST\n");
    for r in w.rooms.values().filter(|r| r.visited) {
        u += &format!("- {}\n", r.name);
    }
    if let Some(a) = new {
        u += &format!("\nNEW ADVENTURE FILE\n{}\n", a.for_prompt());
    }
    if !wish.is_empty() {
        u += &format!("\nWISH: {}\n", clip(wish, 1000));
    }
    let system =
        format!("{WORLD}\n{OUTLINE}\n{SEQUEL}\nTHE LAST BOOK WAS\n{}\n{}", old.get("GUIDELINES"), scene::outline(w));
    let ask = || Call { role: "sequel", system: system.clone(), user: u.clone(), max_tokens: 9000, temperature: 0.8 };
    let mut last = None;
    for _ in 0..2 {
        let spec: OutlineSpec = llm.json(ask()).await?;
        // The file's own opening speaks to its own hero, so it is only a last resort.
        let opening = match new.map(|a| a.get("OPENING")).filter(|_| spec.opening.trim().is_empty()) {
            Some(o) => o.to_string(),
            None => spec.opening.clone(),
        };
        let own_body = spec.own_body_back;
        let title = match new {
            Some(a) => a.title().to_string(),
            None if spec.title.is_empty() => "What Came After".into(),
            None => clip(&spec.title, 60),
        };
        let hour = if (1..24).contains(&spec.start_hour) { spec.start_hour } else { 8 };
        let days = spec.days_later.clamp(0, 36500) as i64;
        match check_outline(spec, new.unwrap_or(old)) {
            Ok(mut outline) => {
                // The old rooms don't count against the new story's size.
                outline.max_rooms += w.rooms.len();
                return Ok(Sequel { plan: Plan { outline, opening, hour }, title, days, own_body });
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("no sequel came")))
}
/// Lets the new outline find people, places and things that already exist under the names it uses.
pub fn claim(w: &World, o: &Outline) -> Vec<Event> {
    let mut ev = vec![];
    for p in o.places.iter().filter(|p| w.find_by_plot(&p.name).is_none()) {
        if let Some(r) = w.rooms.values().find(|r| r.visited && same(&r.name, &p.name)) {
            ev.push(Event::RoomAdded { room: Box::new(Room { plot: p.name.clone(), ..r.clone() }) });
        }
    }
    for p in o.people.iter().filter(|p| w.find_by_plot(&p.name).is_none()) {
        if let Some(a) = w.actors.values().find(|a| a.id != PC && !a.dead && same(&a.name, &p.name)) {
            ev.push(Event::ActorAdded { actor: Box::new(Actor { plot: p.name.clone(), ..a.clone() }) });
        }
    }
    for p in o.items.iter().filter(|p| w.find_by_plot(&p.name).is_none()) {
        if let Some(i) = w.items.values().find(|i| i.holder != Holder::Gone && same(&i.name, &p.name)) {
            ev.push(Event::ItemAdded { item: Box::new(Item { plot: p.name.clone(), ..i.clone() }) });
        }
    }
    ev
}

fn check_outline(s: OutlineSpec, a: &Adventure) -> Result<Outline> {
    let seeds = |v: Vec<SeedSpec>, max: usize| -> Vec<Seed> {
        let mut out: Vec<Seed> = vec![];
        for x in v.into_iter().filter(|x| !x.name.is_empty()) {
            if out.len() < max && !out.iter().any(|o| same(&o.name, &x.name)) {
                out.push(Seed { name: x.name, desc: x.desc, place: x.place, secret: x.secret });
            }
        }
        out
    };
    let mut places = seeds(s.places, 16);
    // The errand leads straight there, so it is the first place to be built.
    let change = a.change_by().filter(|_| !s.change.tell.is_empty()).and_then(|by| {
        let at = places.iter().position(|p| same(&p.name, &s.change.place)).filter(|i| *i > 0)?;
        places[1..=at].rotate_right(1);
        let place = places[1].name.clone();
        let mut form = FormSpec { minutes: 0, ..s.change.form.clone() }.make(0);
        if form.way_back.is_empty() {
            form.way_back = "there is one, for whoever finds it".into();
        }
        let c = &s.change;
        Some((
            Change {
                place,
                cause: c.cause.clone(),
                how: c.how.clone(),
                form,
                tell: c.tell.clone(),
                elsewhere: c.elsewhere.clone(),
                by,
            },
            c.first_aim.clone(),
        ))
    });
    ensure!(places.len() >= 3, "the story outline came back with too few places");
    let mut items = seeds(s.items, 16);
    let mut people = seeds(s.people, 12);
    // Everything needs a real place to start from. Strays are spread along the way.
    for (i, x) in items.iter_mut().chain(people.iter_mut()).enumerate() {
        if ["player", "the player", CARRIED].iter().any(|p| same(&x.place, p)) {
            x.place = CARRIED.into();
            continue;
        }
        x.place = match places.iter().find(|p| same(&p.name, &x.place)) {
            Some(p) => p.name.clone(),
            None => places[(i + 1) % places.len()].name.clone(),
        };
    }
    let change = change.map(|(mut c, aim)| {
        let cause = items.iter_mut().chain(people.iter_mut()).find(|x| same(&x.name, &c.cause));
        c.cause = match cause {
            Some(x) => {
                x.place = c.place.clone();
                x.name.clone()
            }
            None => String::new(),
        };
        (c, aim)
    });
    let known =
        |n: &String| places.iter().chain(&items).chain(&people).find(|s| same(&s.name, n)).map(|s| s.name.clone());
    let mut milestones: Vec<Milestone> = s
        .milestones
        .into_iter()
        .filter(|m| !m.title.is_empty())
        .take(8)
        .map(|m| Milestone {
            id: String::new(),
            when: if m.when.is_empty() { m.title.clone() } else { m.when },
            title: m.title,
            hints: m.hints.into_iter().take(3).collect(),
            routes: m
                .routes
                .into_iter()
                .filter(|r| !r.how.is_empty())
                .map(|r| Route { how: r.how, needs: r.needs.iter().filter_map(known).collect(), violent: r.violent })
                .collect(),
            points: 0,
            done: false,
        })
        .collect();
    ensure!(milestones.len() >= 2, "the story outline came back without a way to win");
    let n = milestones.len() as i32;
    for (i, m) in milestones.iter_mut().enumerate() {
        m.id = format!("m{}", i + 1);
        let each = 60 / (n - 1).max(1);
        m.points = if i as i32 == n - 1 { 100 - story::BONUS - each * (n - 1) } else { each };
        if !m.routes.iter().any(|r| !r.violent) {
            m.routes.push(Route { how: format!("by wit or persuasion: {}", m.when), needs: vec![], violent: false });
        }
    }
    let or = |x: String, y: &str| if x.is_empty() { y.to_string() } else { x };
    Ok(Outline {
        max_rooms: a.max_rooms().max(places.len() + 6),
        danger: a.danger().into(),
        art_style: or(a.get("ART STYLE").to_string(), &or(s.art_style, "Muted storybook illustration, few colours.")),
        defeat: or(a.get("DEFEAT").to_string(), &s.defeat),
        premise: s.premise,
        goal: s.goal,
        first_aim: match &change {
            Some((_, aim)) if !aim.is_empty() => aim.clone(),
            _ => s.first_aim,
        },
        change: change.map(|c| c.0),
        tone: s.tone,
        rules: s.rules.into_iter().take(10).collect(),
        endings: s.endings.into_iter().take(4).collect(),
        milestones,
        places,
        items,
        people,
    })
}

/// The player's character. `wish` is whatever they said about who they want to be.
pub async fn hero(llm: &Llm, a: &Adventure, wish: &str, plan: Option<&Plan>) -> Result<PersonSpec> {
    // Worked out apart from the story, a cooper there is a surveyor here.
    let part = plan.map(|p| {
        let o = &p.outline;
        let has: Vec<String> =
            o.items.iter().filter(|i| i.place == CARRIED).map(|i| format!("{}: {}", i.name, i.desc)).collect();
        format!(
            "THE STORY ALREADY WRITTEN, which this hero must fit in trade, errand and belongings: {}\nTheir errand: \
             {}\nIt gives them, so put these in \"carries\" under these names: {}\n\"background\" and \"desc\" are \
             how things stand on the ordinary morning BEFORE anything in the story has happened: the hero has their own \
             body, trade and good name, exactly as the adventure's PLAYER section has them, and knows of nothing to come.",
            o.premise,
            o.first_aim,
            has.join("; ")
        )
    });
    let user = format!(
        "{}\n{}\n{}",
        a.for_prompt(),
        part.unwrap_or_default(),
        if wish.is_empty() {
            "The player has left it to you: invent a fitting name.".to_string()
        } else {
            format!("THE PLAYER SAYS THEY ARE: {}", clip(wish, 600))
        }
    );
    let system = format!("{WORLD}\n{SHAPES}\n{HERO}");
    let mut p: PersonSpec = llm.json(Call { role: "hero", system, user, max_tokens: 3000, temperature: 0.7 }).await?;
    if p.name.is_empty() || p.name.eq_ignore_ascii_case("ask") {
        p.name = "Stranger".into();
    }
    Ok(p)
}
/// Outlines sometimes list the hero among the people, who would then meet themselves.
pub fn only_one_hero(o: &mut Outline, hero: &str) {
    let hero = hero.to_lowercase();
    let is = |n: &str| n.to_lowercase().split_whitespace().all(|w| hero.split_whitespace().any(|h| h == w));
    o.people.retain(|p| p.name.trim().is_empty() || !is(&p.name));
}
pub fn install_hero(w: &World, p: &PersonSpec, room: &str) -> Vec<Event> {
    let mut a = p.make(PC.into(), Some(room.into()));
    a.mind = None;
    let mut ev = vec![Event::ActorAdded { actor: Box::new(a) }];
    let mut w = w.clone();
    for i in p.carries.iter().take(8).filter(|i| !i.name.is_empty()) {
        let mut item = i.make(w.next_id("i"), Holder::Actor(PC.into()));
        // The hero's things and the story's things may be the same things under slightly different names.
        let mine = w.outline.items.iter().filter(|x| x.place == CARRIED && w.find_by_plot(&x.name).is_none());
        item.plot = mine.map(|x| x.name.clone()).find(|n| alike(n, &item.name)).unwrap_or_default();
        let e = Event::ItemAdded { item: Box::new(item) };
        w.apply(&e);
        ev.push(e);
    }
    for x in w.outline.items.clone().iter().filter(|x| x.place == CARRIED) {
        if w.find_by_plot(&x.name).is_none() {
            let e = Event::ItemAdded { item: Box::new(story_item(x).make(w.next_id("i"), Holder::Actor(PC.into()))) };
            w.apply(&e);
            ev.push(e);
        }
    }
    ev
}

/// "Josse's blue button" and "blue button" are one thing.
fn alike(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let last = |s: &str| s.split_whitespace().last().unwrap_or("").to_string();
    // "Mother's letter" and "undelivered letter from Josse's mother".
    let words = |s: &str| -> std::collections::BTreeSet<String> {
        let s = s.replace('\u{2019}', "'").replace("'s", "");
        s.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2).map(Into::into).collect()
    };
    let (x, y) = (words(&a), words(&b));
    let within = x.len().min(y.len()) > 1 && (x.is_subset(&y) || y.is_subset(&x));
    a.contains(&b) || b.contains(&a) || last(&a) == last(&b) || within
}
/// A title made into an ordinary name, but for the people in it.
fn common(w: &World, name: &str) -> String {
    let name = name.strip_prefix("The ").or(name.strip_prefix("the ")).unwrap_or(name);
    let person = |s: &str| {
        let s = s.trim_end_matches("'s").trim_end_matches("\u{2019}s");
        let hero = w.actors.get(PC).map(|a| &a.name);
        w.outline.people.iter().map(|p| &p.name).chain(hero).any(|p| p.split_whitespace().any(|n| n == s))
    };
    // A word the story also writes small is an ordinary one; "Ulm" never is.
    let o = &w.outline;
    let told =
        o.items.iter().chain(&o.places).map(|s| format!("{} {}", s.desc, s.secret)).collect::<Vec<_>>().join(" ");
    let told = format!("{told} {} {}", o.premise, o.rules.join(" "));
    let small: std::collections::HashSet<&str> = told.split(|c: char| !c.is_alphanumeric()).collect();
    let word = |s: &str| {
        let l = s.to_lowercase();
        if !person(s) && small.contains(l.trim_end_matches("'s")) { l } else { s.to_string() }
    };
    name.split_whitespace().map(word).collect::<Vec<_>>().join(" ")
}
fn story_item(x: &Seed) -> ItemSpec {
    let name = x.name.to_lowercase();
    ItemSpec { name, desc: x.desc.clone(), plot: x.name.clone(), weight: 2, ..ItemSpec::default() }
}

/// What a room about to be built is for.
#[derive(Debug, Clone)]
pub struct Brief {
    /// The room and exit it is reached by; `None` for the opening room.
    pub from: Option<(Id, String)>,
    pub seed: Option<Seed>,
    pub kind: &'static str,
    pub exits: usize,
}

/// A hint that no longer names a place it turned out not to lead to.
fn without(hint: &str, place: &str) -> String {
    if hint.to_lowercase().contains(&place.to_lowercase()) { String::new() } else { hint.to_string() }
}
/// The exits of a room not yet built that can't lead where they say, given where everything else lies.
fn crooked(w: &World, here: &Bearings, note: &str, r: &RoomSpec) -> Vec<(usize, String)> {
    let mut v = vec![];
    for (i, x) in r.exits.iter().enumerate() {
        let label = direction(&x.label).unwrap_or(&x.label);
        let id = x.to.trim_matches(['[', ']']);
        let (what, name) = match w.rooms.get(id) {
            Some(r) => (id.to_string(), r.name.clone()),
            None if x.place.is_empty() => continue,
            None => (w.find_by_plot(&x.place).unwrap_or(x.place.clone()), x.place.clone()),
        };
        // The author may lay out the key places as they please.
        let said = !note.is_empty() && note.to_lowercase().contains(&name.to_lowercase());
        if !said && !here.allows(label, &what) {
            v.push((i, name));
        }
    }
    v
}

/// Was this room imagined for a world that has since grown another way? Rooms are built several at a time, and two
/// of them may each have claimed the same neighbour.
pub fn outdated(w: &World, a: &Adventure, b: &Brief, r: &RoomSpec) -> bool {
    let Some((from, label)) = &b.from else { return false };
    let here = Bearings::beyond(w, &chart(a, w), from, label);
    let note = b.seed.as_ref().and_then(|s| author_note(a, &s.name)).unwrap_or_default();
    b.seed.as_ref().is_some_and(|s| !here.allows_self(&s.name)) || !crooked(w, &here, note, r).is_empty()
}
/// The same room without what it wrongly claims about its neighbours.
pub fn straightened(w: &World, a: &Adventure, b: &Brief, mut r: RoomSpec) -> RoomSpec {
    let Some((from, label)) = &b.from else { return r };
    let here = Bearings::beyond(w, &chart(a, w), from, label);
    let note = b.seed.as_ref().and_then(|s| author_note(a, &s.name)).unwrap_or_default().to_string();
    disclaim(w, &here, &note, &mut r);
    r
}
fn disclaim(w: &World, here: &Bearings, note: &str, r: &mut RoomSpec) {
    for (i, name) in crooked(w, here, note, r) {
        let x = &mut r.exits[i];
        x.hint = without(&x.hint, &name);
        (x.place, x.to) = (String::new(), String::new());
    }
}

/// When every way on is closed to the player and the story has places left, one more is found, and it says where it
/// goes. Returns the direction, the place, and the event.
pub fn road(w: &World, room: &str) -> Option<(String, String, Event)> {
    let next = w.unplaced().first().map(|p| p.name.clone())?;
    let r = w.rooms.get(room).filter(|_| w.open_roads() == 0)?;
    let free = |d: &&str| {
        // Not where some neighbour already lies.
        let taken = Bearings::of(w, room, "").nearest(d);
        !r.exits.iter().any(|x| x.label == **d) && !taken
    };
    let compass = || world::DIRECTIONS[..8].iter().map(|d| d.0);
    let label =
        compass().find(|d| free(d)).or_else(|| compass().find(|d| !r.exits.iter().any(|x| x.label == *d)))?.to_string();
    let hint = format!("the way to {next}");
    let to = ExitTo::Stub { hint: hint.clone(), place: next.clone() };
    let exit = Exit { label: label.clone(), to, barrier: None, needs: None, max_size: None, hint };
    Some((label, next, Event::ExitSet { room: room.into(), exit }))
}

/// Does the room answer to the name the player knew it by?
fn is_that_place(label: &str, r: &RoomSpec) -> bool {
    let name = r.name.to_lowercase();
    let last = label.to_lowercase().split_whitespace().last().map(str::to_string).unwrap_or_default();
    let desc = r.desc.to_lowercase();
    // The last word is the thing: "hut" in "the alder hut". Early in the text means it is what is described.
    name.contains(&last)
        || desc.split_whitespace().take(25).any(|w| w.trim_matches(|c: char| !c.is_alphabetic()) == last)
}
fn title_case(s: &str) -> String {
    let words = s.split_whitespace().filter(|w| !matches!(w.to_lowercase().as_str(), "the" | "a" | "into" | "to"));
    words.map(zi_core::tick::cap_first).collect::<Vec<_>>().join(" ")
}

/// Does an exit's label say what is there, as "alder hut" does and "north" and "back" don't?
pub fn names_a_place(label: &str) -> bool {
    direction(label).is_none_or(|d| d == "in") && label != "back"
}

const KINDS: [&str; 6] = ["discovery", "atmosphere", "puzzle", "person", "discovery", "danger"];
pub fn kind_for(n: usize, w: &World) -> &'static str {
    let k = KINDS[n % KINDS.len()];
    if k == "danger" && (w.outline.danger == "gentle" || w.turn < 4) { "atmosphere" } else { k }
}

/// The author's own paragraph about something, if there is one.
pub fn author_note<'a>(a: &'a Adventure, name: &str) -> Option<&'a str> {
    ["PLACES", "CAST", "ITEMS"]
        .iter()
        .flat_map(|s| {
            a.get(s)
                .split("\n\n")
                .flat_map(|p| if p.lines().all(|l| l.contains(':')) { p.lines().collect() } else { vec![p] })
        })
        .find(|p| p.split_once(':').is_some_and(|(n, _)| same(n.trim_start_matches(['-', ' ']), name)))
}

/// How the author says the key places lie: "South is the road back to Linnet Cross. North goes into the Hazel Walk."
/// Only a clause that begins with a direction and names a place in full counts; the rest is too easily misread.
pub fn chart(a: &Adventure, w: &World) -> Vec<[String; 3]> {
    let mut v = vec![];
    for p in &w.outline.places {
        let note = author_note(a, &p.name).and_then(|n| n.split_once(':')).map_or("", |n| n.1);
        for clause in note.split(['.', ',', ';', '\n']) {
            let clause = clause.trim().to_lowercase();
            let way = clause.split_whitespace().next().filter(|d| map::vector(d).is_some());
            let bare = |n: &str| n.to_lowercase().trim_start_matches("the ").to_string();
            let first = |q: &&Seed| clause.find(&bare(&q.name)).unwrap_or(usize::MAX);
            let to = w.outline.places.iter().filter(|q| q.name != p.name && first(q) < usize::MAX).min_by_key(first);
            if let (Some(way), Some(to)) = (way, to) {
                v.push([p.name.clone(), way.to_string(), to.name.clone()]);
            }
        }
    }
    v
}

/// May this key place turn up behind any exit the story likes? Not if the author has said where it lies.
pub fn free(a: &Adventure, w: &World, place: &str) -> bool {
    ways(a, w, place).is_empty()
}
/// Every way out of a key place by the author's account, whether said there or at the other end of it.
pub fn ways(a: &Adventure, w: &World, place: &str) -> Vec<(String, String)> {
    let chart = chart(a, w);
    let mut v: Vec<(String, String)> = vec![];
    let mut add = |way: &str, to: &str| {
        if !v.iter().any(|x| x.0 == way || x.1 == to) {
            v.push((way.into(), to.into()));
        }
    };
    for [from, way, to] in chart.iter().filter(|c| c[0] == place) {
        let _ = from;
        add(way, to);
    }
    for [from, way, _] in chart.iter().filter(|c| c[2] == place) {
        if let Some(back) = opposite(way) {
            add(back, from);
        }
    }
    v
}

pub async fn room(llm: &Llm, a: &Adventure, w: &World, b: &Brief, opening: &str) -> Result<RoomSpec> {
    let mut u = String::new();
    u += "ROOMS SO FAR\n";
    for r in w.rooms.values() {
        let stubs: Vec<&str> =
            r.exits.iter().filter(|x| matches!(x.to, ExitTo::Stub { .. })).map(|x| x.label.as_str()).collect();
        let loose = if stubs.is_empty() { String::new() } else { format!(" (unexplored ways: {})", stubs.join(", ")) };
        u += &format!("[{}] {}, {}{loose}\n", r.id, r.name, r.region);
    }
    if let Some((from, label)) = &b.from
        && let Some(r) = w.rooms.get(from)
    {
        let hint = r.exits.iter().find(|x| x.label == *label).map(|x| match &x.to {
            ExitTo::Stub { hint, .. } => hint.as_str(),
            _ => "",
        });
        u += &format!(
            "\nTHE PLAYER COMES FROM [{from}] {}: {}\nby going {label:?}. From there one can tell: {}\n",
            r.name,
            r.desc,
            hint.unwrap_or("")
        );
        if b.seed.is_none() && names_a_place(label) {
            let what =
                if label == "in" { "THE INSIDE OF WHAT IS TOLD OF ABOVE".into() } else { format!("{label:?} ITSELF") };
            u += &format!(
                "THIS PLACE IS {what}, which the player has just gone into, through or up to, not somewhere \
                 beyond or near it. Name it for that, describe it from there, and keep to what was said of it above.\n"
            );
        }
        if let Some(back) = opposite(label) {
            u += &format!("The way back is {back}; don't list it, or use that direction.\n");
        }
    }
    let mut names: Vec<&str> = w.actors.values().filter(|a| a.id != PC).map(|a| a.name.as_str()).collect();
    names.extend(w.outline.people.iter().map(|p| p.name.as_str()));
    names.sort();
    names.dedup();
    u += &format!(
        "\nPEOPLE THE WORLD ALREADY HAS, elsewhere (anybody new needs a different name): {}\n",
        names.join(", ")
    );
    let here = b.from.as_ref().map(|(from, label)| Bearings::beyond(w, &chart(a, w), from, label)).unwrap_or_default();
    if b.from.is_some() {
        u += "\nWHERE THINGS LIE FROM THIS NEW PLACE, in rooms. Exits must agree with this: join up only with what is 1 or \
              2 away and in that very direction, and mention nothing else as being next door\n";
        for (id, r) in &w.rooms {
            if let Some(t) = here.tell(id) {
                u += &format!("- [{id}] {}: {t}\n", r.name);
            }
        }
        for p in w.unplaced() {
            if let Some(t) = here.tell(&p.name) {
                u += &format!("- {} (not built yet): {t}\n", p.name);
            }
        }
    }
    u += "\nKEY PLACES OF THE STORY\n";
    for p in w.outline.places.iter().filter(|p| b.seed.as_ref().is_none_or(|s| s.name != p.name)) {
        let built = w.find_by_plot(&p.name).map(|i| format!(" (built: [{i}])")).unwrap_or_default();
        u += &format!("- {}{built}: {}\n", p.name, clip(&p.desc, 160));
    }
    match &b.seed {
        Some(s) => {
            u += &format!("\nTHIS IS THE KEY PLACE {:?}: {} {}\n", s.name, s.desc, s.secret);
            if let Some(n) = author_note(a, &s.name) {
                u += &format!("The author says: {n}\n");
            }
            let from = b.from.as_ref().and_then(|f| w.rooms.get(&f.0)).map(|r| r.plot.clone()).unwrap_or_default();
            let out: Vec<String> = ways(a, w, &s.name)
                .into_iter()
                .filter(|x| x.1 != from)
                .map(|(way, to)| format!("{way} to {to}"))
                .collect();
            if !out.is_empty() {
                u += &format!(
                    "These ways out are settled. All of them must be in \"exits\", with \"place\", and in \"desc\", however \
                     many exits are asked for: {}\n",
                    out.join("; ")
                );
            }
            for (what, seeds) in [("STORY THING", &w.outline.items), ("STORY PERSON", &w.outline.people)] {
                for x in seeds.iter().filter(|x| same(&x.place, &s.name) && w.find_by_plot(&x.name).is_none()) {
                    let hides = if x.secret.is_empty() { String::new() } else { format!(" SECRET: {}", x.secret) };
                    let note = author_note(a, &x.name).map(|n| format!(" The author says: {n}")).unwrap_or_default();
                    u += &format!("{what} here: {:?}: {}{hides}{note}\n", x.name, x.desc);
                }
            }
        }
        None => {
            u += &format!(
                "\nTHIS IS AN ORDINARY PLACE between the key ones. Its flavour: {}.\n",
                match b.kind {
                    "discovery" => "discovery. Something here rewards curiosity, perhaps a clue to one of the secrets",
                    "puzzle" =>
                        "puzzle. Something here can be worked out or put to use, with more than one sensible answer",
                    "person" => "person. Somebody is here with an errand and an opinion of their own",
                    "danger" =>
                        "danger. Something here could hurt the player, and could be avoided, tricked or reasoned with",
                    _ => "atmosphere. A place to notice things, with one detail that matters later",
                }
            );
            let next: Vec<String> = w.unplaced().iter().take(3).map(|p| p.name.clone()).collect();
            if !next.is_empty() {
                u += &format!(
                    "Not far from here, still unvisited: {}. Exits may hint at them. Don't build them now.\n",
                    next.join(", ")
                );
            }
            u += &format!(
                "Secrets a clue might touch on: {}\n",
                w.outline
                    .places
                    .iter()
                    .chain(&w.outline.people)
                    .map(|p| p.secret.as_str())
                    .filter(|s| !s.is_empty())
                    .take(6)
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
        }
    }
    if b.from.is_none() {
        let name = b.seed.as_ref().map(|s| s.name.as_str()).unwrap_or("the place described");
        u += &format!(
            "\nTHE PLAYER HAS JUST READ THIS AND IS STANDING IN IT NOW:\n{opening}\n\nBuild {name:?}, the very place \
             where that happens, not one near it. Its fixed features, its people and its ways out are the ones just \
             described, in the same directions. What the player is said to carry is NOT in the room.\n"
        );
    }
    u += &format!("\nGive exactly {} further exit(s).", b.exits);
    if b.exits == 0 && b.from.is_some() {
        u += " This place is the end of the way, unless it joins an existing room.";
    }
    let system = format!("{WORLD}\n{SHAPES}\n{ROOM}\n{}", scene::outline(w));
    let ask = |user: String| Call { role: "room", system: system.clone(), user, max_tokens: 4000, temperature: 0.9 };
    let mut r: RoomSpec = llm.json(ask(u.clone())).await?;
    // Whoever walks to the hut must find the hut.
    if let Some((_, label)) = b.from.as_ref().filter(|f| b.seed.is_none() && names_a_place(&f.1) && f.1 != "in")
        && !is_that_place(label, &r)
    {
        u += &format!("\nYou answered with {:?}, which is somewhere else. Describe {label:?} itself.", r.name);
        r = llm.json(ask(u.clone())).await?;
        if !is_that_place(label, &r) {
            r.name = title_case(label);
        }
    }
    let note = b.seed.as_ref().and_then(|s| author_note(a, &s.name)).unwrap_or_default().to_string();
    let wrong = crooked(w, &here, &note, &r);
    if !wrong.is_empty() {
        let list: Vec<String> = wrong
            .iter()
            .map(|(i, name)| {
                let id = w.find_by_plot(name).or(w.rooms.values().find(|r| r.name == *name).map(|r| r.id.clone()));
                let t = here.tell(&id.unwrap_or(name.clone())).unwrap_or_default();
                format!("{} to {name}, which lies {t}", r.exits[*i].label)
            })
            .collect();
        u += &format!(
            "\nYou answered with {:?}, but these exits point the wrong way: {}. Give the same room again with exits that \
             agree with where things lie, leading somewhere new instead, and a \"desc\" that matches them.",
            r.name,
            list.join("; ")
        );
        // The first answer will do, if need be, without those exits' claims.
        if let Ok(again) = llm.json::<RoomSpec>(ask(u)).await
            && !again.name.is_empty()
            && again.desc.len() > 20
        {
            r = again;
        }
        disclaim(w, &here, &note, &mut r);
    }
    // "Alder Bank, The Lendings": the region is told elsewhere.
    if let Some((name, region)) = r.name.split_once(", ")
        && !region.is_empty()
        && r.region.to_lowercase().contains(&region.to_lowercase())
    {
        r.name = name.to_string();
    }
    ensure!(!r.name.is_empty() && r.desc.len() > 20, "a room came back empty");
    Ok(r)
}

/// Exits known to lead to a place that has since been built are simply joined to it.
pub fn join_up(w: &World, chart: &[[String; 3]]) -> Vec<Event> {
    let mut w = w.clone();
    let mut ev = vec![];
    let loose: Vec<(Id, Exit)> =
        w.rooms.values().flat_map(|r| r.exits.iter().map(|x| (r.id.clone(), x.clone()))).collect();
    for (room, x) in loose {
        let ExitTo::Stub { place, .. } = &x.to else { continue };
        let Some(to) = w.find_by_plot(place).filter(|t| *t != room && w.rooms.contains_key(t)) else { continue };
        // What was promised before anybody knew where the place would be may turn out to point the wrong way.
        // Between two key places the author's word stands, if the author has said anything.
        let said = chart.iter().any(|[a, way, b]| same(a, &w.rooms[&room].plot) && *way == x.label && same(b, place));
        if !said && !Bearings::of(&w, &room, &x.label).allows(&x.label, &to) {
            let ExitTo::Stub { hint, .. } = &x.to else { continue };
            let hint = without(hint, place);
            let exit = Exit { hint: hint.clone(), to: ExitTo::Stub { hint, place: String::new() }, ..x.clone() };
            let e = Event::ExitSet { room, exit };
            w.apply(&e);
            ev.push(e);
            continue;
        }
        let there = Exit { to: ExitTo::Room { id: to.clone() }, ..x.clone() };
        let mut new = vec![Event::ExitSet { room: room.clone(), exit: there }];
        if let Some(back) = opposite(&x.label) {
            let free = w.rooms[&to]
                .exits
                .iter()
                .find(|o| o.label == back)
                .is_none_or(|o| matches!(&o.to, ExitTo::Stub { place, .. } if place.is_empty()));
            // It may have its own way back, not joined yet.
            let own = w.rooms[&to].exits.iter().any(
                |o| matches!(&o.to, ExitTo::Stub { place, .. } if !place.is_empty() && same(place, &w.rooms[&room].plot)),
            );
            if free && !own && w.way(&to, &room).is_none() {
                let exit = Exit {
                    label: back.into(),
                    to: ExitTo::Room { id: room.clone() },
                    hint: String::new(),
                    ..x.clone()
                };
                new.push(Event::ExitSet { room: to.clone(), exit });
            }
        }
        for e in new {
            w.apply(&e);
            ev.push(e);
        }
    }
    ev
}

/// Puts a described room into the world, joined up properly, with everything the story needs in it.
pub fn install_room(start: &World, a: &Adventure, b: &Brief, s: &RoomSpec) -> (Id, Vec<Event>) {
    let mut w = start.clone();
    let mut ev: Vec<Event> = vec![];
    let id = w.next_id("r");
    let push = |w: &mut World, ev: &mut Vec<Event>, e: Event| {
        w.apply(&e);
        ev.push(e);
    };
    let mut exits: Vec<Exit> = vec![];
    let mut links: Vec<(Id, Exit)> = vec![];
    if let Some((from, label)) = &b.from {
        let old = w.rooms.get(from).and_then(|r| r.exits.iter().find(|x| x.label == *label)).cloned();
        let plain = Exit {
            label: label.clone(),
            to: ExitTo::Room { id: id.clone() },
            barrier: None,
            needs: None,
            max_size: None,
            hint: String::new(),
        };
        let there = Exit { to: ExitTo::Room { id: id.clone() }, ..old.unwrap_or(plain) };
        let way_out = names_a_place(label) && s.exits.iter().any(|x| direction(&x.label) == Some("out"));
        let back = opposite(label).unwrap_or(if way_out { "out" } else { "back" }).to_string();
        exits.push(Exit { label: back, to: ExitTo::Room { id: from.clone() }, hint: String::new(), ..there.clone() });
        links.push((from.clone(), there));
    }
    // More exits than were asked for are kept, because the description mentions them, until the world is full.
    let limit = if w.full() { exits.len() + b.exits.max(1) } else { 6 };
    for x in &s.exits {
        let label = direction(&x.label).map(str::to_string).unwrap_or_else(|| clip(&x.label, 40).to_lowercase());
        if label.is_empty() || exits.iter().any(|e| e.label == label) || exits.len() >= limit.max(1) {
            continue;
        }
        let barrier =
            (!x.barrier.is_empty()).then(|| Barrier { desc: clip(&x.barrier, 80), open: false, key: clip(&x.key, 60) });
        // "The rotten lid, shoved aside" bars nobody, and a boat is there to be used.
        let barrier = barrier.filter(|b| {
            let d = b.desc.to_lowercase();
            !b.carries()
                && !["aside", "ajar", "standing open", "propped open", "wide open"].iter().any(|o| d.contains(o))
        });
        let mut e = Exit {
            label: label.clone(),
            to: ExitTo::Stub {
                hint: clip(&x.hint, 200),
                place: w
                    .outline
                    .places
                    .iter()
                    .find(|p| same(&p.name, &x.place))
                    .map(|p| p.name.clone())
                    .unwrap_or_default(),
            },
            barrier,
            needs: Cap::from_word(&x.needs).filter(|c| matches!(c, Cap::Climb | Cap::Swim | Cap::Fly | Cap::Squeeze)),
            hint: clip(&x.hint, 120),
            max_size: Size::from_word(&x.max_size).filter(|m| *m < Size::Large),
        };
        // Joining up with a room that has a loose end pointing this way.
        if let Some(r) = w.rooms.get(x.to.trim_matches(['[', ']']))
            && let Some(back) = opposite(&label)
            && !b.from.as_ref().is_some_and(|f| f.0 == r.id)
            && r.exits.iter().find(|o| o.label == back).is_none_or(|o| matches!(o.to, ExitTo::Stub { .. }))
        {
            e.to = ExitTo::Room { id: r.id.clone() };
            links.push((
                r.id.clone(),
                Exit { label: back.into(), to: ExitTo::Room { id: id.clone() }, hint: String::new(), ..e.clone() },
            ));
        }
        exits.push(e);
    }
    // The author's own ways out, if they were left out: without them half a map may be out of reach.
    if let Some(s) = &b.seed {
        for (way, place) in ways(a, &w, &s.name) {
            let there = w.outline.places.iter().any(|p| p.name == place);
            let led = exits.iter().any(|e| match &e.to {
                ExitTo::Stub { place: p, .. } => same(p, &place),
                ExitTo::Room { id } => w.rooms.get(id).is_some_and(|r| same(&r.plot, &place)),
            });
            if there && !led && !exits.iter().any(|e| e.label == way) {
                let hint = format!("the way to {place}");
                let to = ExitTo::Stub { hint: hint.clone(), place };
                exits.push(Exit { label: way, to, barrier: None, needs: None, max_size: None, hint });
            }
        }
    }
    let room = Room {
        id: id.clone(),
        // The story refers to its key places by name.
        name: clip(b.seed.as_ref().map(|x| &x.name).unwrap_or(&s.name), 50),
        desc: clip(&s.desc.replace('\n', " "), 900),
        look: clip(&s.look, 300),
        region: clip(&s.region, 60),
        folk: clip(&s.folk, 300),
        dark: s.dark,
        exits,
        plot: b.seed.as_ref().map(|s| s.name.clone()).unwrap_or_default(),
        kind: b.kind.into(),
        ..Room::default()
    };
    push(&mut w, &mut ev, Event::RoomAdded { room: Box::new(room) });
    for (room, exit) in links {
        push(&mut w, &mut ev, Event::ExitSet { room, exit });
    }

    let place = b.seed.as_ref().map(|s| s.name.as_str()).unwrap_or("");
    // A story name counts only for things that belong here and aren't in the world already.
    let plot = |w: &World, claimed: &str, name: &str, seeds: &[Seed]| -> Result<String, ()> {
        let hit = seeds.iter().find(|x| same(&x.name, claimed) || same(&x.name, name));
        match hit {
            Some(x) if w.find_by_plot(&x.name).is_some() || !same(&x.place, place) => Err(()),
            Some(x) => Ok(x.name.clone()),
            None => Ok(String::new()),
        }
    };
    let here = Holder::Room(id.clone());
    // Containers first, so there is something to put things into.
    let mut items: Vec<&ItemSpec> = s.items.iter().filter(|i| !i.name.is_empty()).take(9).collect();
    items.sort_by_key(|i| !i.container);
    for i in items {
        if w.outline.people.iter().any(|x| same(&x.name, &i.name)) {
            continue;
        }
        let Ok(p) = plot(&w, &i.plot, &i.name, &w.outline.items) else { continue };
        let holder = w
            .held_by(&here)
            .find(|c| c.container && !i.inside.is_empty() && same(&c.name, &i.inside))
            .map(|c| Holder::Item(c.id.clone()))
            .unwrap_or(here.clone());
        let mut item = Item { plot: p, ..i.make(w.next_id("i"), holder) };
        // The outline writes "The Ring" and "Tax Seal"; the player is told of a ring and a tax seal.
        if !item.plot.is_empty() && same(&item.name, &item.plot) {
            item.name = common(&w, &item.name);
        }
        push(&mut w, &mut ev, Event::ItemAdded { item: Box::new(item) });
    }
    for p in s.people.iter().filter(|p| !p.name.is_empty()).take(4) {
        let Ok(name) = plot(&w, &p.plot, &p.name, &w.outline.people) else { continue };
        if w.actors.values().any(|a| same(&a.name, &p.name)) || w.outline.items.iter().any(|x| same(&x.name, &p.name)) {
            continue;
        }
        let mut p = PersonSpec { plot: name, ..p.clone() };
        if b.kind != "danger" && p.plot.is_empty() && stance(&p.stance) == Some(Stance::Hostile) {
            p.stance = "wary".into();
        }
        for e in add_person(&w, &p, &id) {
            push(&mut w, &mut ev, e);
        }
    }
    // The story's own things must be here even if the model forgot them.
    if b.seed.is_some() {
        for x in w.outline.items.clone().iter().filter(|x| same(&x.place, place)) {
            if w.find_by_plot(&x.name).is_none() {
                let i = story_item(x);
                let item = i.make(w.next_id("i"), here.clone());
                push(&mut w, &mut ev, Event::ItemAdded { item: Box::new(item) });
            }
        }
        for x in w.outline.people.clone().iter().filter(|x| same(&x.place, place)) {
            if w.find_by_plot(&x.name).is_none() {
                let p = PersonSpec {
                    name: x.name.clone(),
                    desc: x.desc.clone(),
                    secrets: vec![x.secret.clone()].into_iter().filter(|s| !s.is_empty()).collect(),
                    plot: x.name.clone(),
                    ..PersonSpec::default()
                };
                for e in add_person(&w, &p, &id) {
                    push(&mut w, &mut ev, e);
                }
            }
        }
    }
    for e in join_up(&w, &chart(a, &w)) {
        push(&mut w, &mut ev, e);
    }
    // Never let the story run out of road.
    if w.pc().room.is_some()
        && let Some((_, _, e)) = road(&w, &id)
    {
        push(&mut w, &mut ev, e);
    }
    (id, ev)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_directions_off_the_page() {
        let a = Adventure::parse("wood", include_str!("../../../adventures/the-changing-wood.txt")).unwrap();
        let mut w = World::default();
        let seed = |n: &str| Seed { name: n.into(), ..Seed::default() };
        w.outline.places =
            ["Edge Stone", "Linnet Cross", "Hazel Walk", "Ferry", "Mere", "Copper Spring"].map(seed).into();
        let c = chart(&a, &w);
        let has = |x: [&str; 3]| c.contains(&x.map(String::from));
        assert!(has(["Edge Stone", "south", "Linnet Cross"]) && has(["Hazel Walk", "east", "Ferry"]), "{c:?}");
        assert!(has(["Linnet Cross", "north", "Edge Stone"]) && has(["Copper Spring", "north", "Ferry"]), "{c:?}");
    }

    /// Two key places joined by a door, and a third that nothing leads to.
    fn shut_in(needs: Option<Cap>) -> World {
        let mut w = World::default();
        let seed = |n: &str| Seed { name: n.into(), ..Seed::default() };
        w.outline.places = ["Quay", "Office", "Sela's Barge"].map(seed).into();
        let exit = |label: &str, to| Exit {
            label: label.into(),
            to,
            barrier: None,
            needs: None,
            max_size: None,
            hint: String::new(),
        };
        let hatch = Exit { needs, ..exit("west", ExitTo::Stub { hint: "a hatch".into(), place: String::new() }) };
        for (id, name, exits) in [
            ("r1", "Quay", vec![exit("east", ExitTo::Room { id: "r2".into() })]),
            ("r2", "Office", vec![exit("west", ExitTo::Room { id: "r1".into() }), hatch]),
        ] {
            let r = Room { id: id.into(), name: name.into(), plot: name.into(), exits, ..Room::default() };
            w.apply(&Event::RoomAdded { room: Box::new(r) });
        }
        let base = Form::human("male", "", "");
        let pc = Actor { id: PC.into(), name: "Jack".into(), room: Some("r1".into()), base, ..Actor::default() };
        w.apply(&Event::ActorAdded { actor: Box::new(pc) });
        w
    }
    #[test]
    fn a_way_the_hero_cannot_use_is_no_way() {
        assert!(road(&shut_in(None), "r1").is_none(), "there is a way on already");
        let mut w = shut_in(Some(Cap::Squeeze));
        let (way, place, e) = road(&w, "r1").expect("shut in, so a road is found");
        assert_eq!(place, "Sela's Barge");
        assert_ne!(way, "east");
        w.apply(&e);
        assert_eq!(w.open_roads(), 1);
        assert!(road(&w, "r1").is_none());
    }
    #[test]
    fn story_things_have_ordinary_names() {
        let mut w = World::default();
        w.outline.people = vec![Seed { name: "Josse Adair".into(), ..Seed::default() }];
        w.outline.premise = "A ring, a button and a psalter of the abbey.".into();
        assert_eq!(common(&w, "The Ring"), "ring");
        assert_eq!(common(&w, "Josse's Button"), "Josse's button");
        assert_eq!(common(&w, "Psalter of Saint Ulm"), "psalter of Saint Ulm");
    }

    #[test]
    fn one_letter_is_not_two() {
        assert!(alike("mother's letter", "undelivered letter from Josse's mother"));
        assert!(!alike("brass lamp", "brass bell"));
    }
    #[test]
    fn the_authors_ways_out_are_known_from_either_end() {
        let a = Adventure::parse("wood", include_str!("../../../adventures/the-changing-wood.txt")).unwrap();
        let mut w = World::default();
        w.outline.places = ["Edge Stone", "Hazel Walk", "Long Table", "Ferry", "The Mere"]
            .map(|n| Seed { name: n.into(), ..Seed::default() })
            .into();
        let has = |place: &str, way: &str, to: &str| ways(&a, &w, place).contains(&(way.into(), to.into()));
        assert!(has("Hazel Walk", "north", "Long Table") && has("Hazel Walk", "east", "Ferry"));
        assert!(!free(&a, &w, "Ferry"));
        w.outline.places.push(Seed { name: "Charcoal Clearing".into(), ..Seed::default() });
        assert!(free(&a, &w, "Charcoal Clearing"));
        let has = |place: &str, way: &str, to: &str| ways(&a, &w, place).contains(&(way.into(), to.into()));
        // Said only at the other end of it.
        assert!(has("Ferry", "east", "The Mere"), "{:?}", ways(&a, &w, "Ferry"));
    }
}
