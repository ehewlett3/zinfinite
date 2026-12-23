//! What models get wrong often enough that code puts it right, in new worlds and in old saves alike.

use crate::adventure::Adventure;
use crate::build::author_note;
use crate::scene;
use zi_core::*;

fn words(s: &str) -> Vec<String> {
    let v = s.to_lowercase().replace('\u{2019}', "'");
    v.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}
/// Whole words only, so that "Bram's hut" isn't Bram.
fn says(text: &[String], what: &str) -> bool {
    let what = words(what);
    !what.is_empty() && text.windows(what.len()).any(|w| w == what)
}
/// What somebody goes by: "Josse" for Josse Adair, but never "Tax" for Tax Clerk Orrin, who shares that word with a barge.
fn called(w: &World, a: &Actor) -> Vec<String> {
    const TITLES: [&str; 28] = [
        "the",
        "captain",
        "widow",
        "priest",
        "priestess",
        "old",
        "young",
        "big",
        "little",
        "master",
        "mistress",
        "judge",
        "doctor",
        "brother",
        "sister",
        "father",
        "mother",
        "lord",
        "lady",
        "king",
        "queen",
        "clerk",
        "guard",
        "sir",
        "uncle",
        "aunt",
        "mr",
        "mrs",
    ];
    let mut v = vec![a.name.clone()];
    let first = a.name.split_whitespace().next().unwrap_or("").trim_end_matches('.');
    let l = first.to_lowercase();
    let title = TITLES.contains(&l.as_str())
        || words(&a.class).contains(&l)
        || a.name.split_whitespace().count() > 2
        || w.rooms.values().any(|r| words(&r.name).contains(&l));
    if first.len() > 2 && first.starts_with(char::is_uppercase) && !title {
        v.push(first.into());
    }
    v
}

/// "Jack is sitting by the heron" is true for a minute; what is noted about a room is told for ever after.
pub fn passing(w: &World, note: &str) -> bool {
    let t = words(note);
    t.first().is_some_and(|f| f == "you") || w.actors.values().any(|a| called(w, a).iter().any(|n| says(&t, n)))
}

/// The fixed description of a place, without whatever it says of people who aren't there just now.
pub fn described(w: &World, r: &Room) -> String {
    if w.realm().is_some() {
        return w.told(r);
    }
    let mut gone = vec![];
    for a in w.actors.values().filter(|a| a.id != PC && (a.dead || a.room.as_deref() != Some(&r.id))) {
        gone.extend(called(w, a));
        let s = &a.body().species;
        // "Grey heron" is somebody; "heron nests" are nests.
        if s.contains(' ') && !s.contains("human") {
            gone.push(s.clone());
        }
    }
    // Nor of story things that have been carried off.
    for i in w.items.values().filter(|i| !i.plot.is_empty() && w.room_of(&i.id).as_deref() != Some(&r.id)) {
        gone.extend(std::iter::once(&i.name).chain(&i.aliases).filter(|n| n.trim().contains(' ')).cloned());
    }
    for i in w.carried(PC).iter().filter(|i| !i.plot.is_empty()) {
        gone.extend(std::iter::once(&i.name).chain(&i.aliases).filter(|n| n.trim().contains(' ')).cloned());
    }
    // Nor of a heron who has been a man again since.
    for p in &w.outline.people {
        let Some((_, was)) = p.desc.split_once("at present a ") else { continue };
        let was = was.split([';', ',', '.']).next().unwrap_or("").split(" with ").next().unwrap_or("");
        let who = w.actors.values().find(|a| a.plot == p.name);
        if was.contains(' ') && who.is_some_and(|a| !a.body().species.contains(was)) {
            gone.push(was.into());
        }
    }
    let hit = |s: &str| {
        let t = words(s);
        gone.iter().any(|g| says(&t, g))
    };
    if !hit(&r.desc) {
        return r.desc.clone();
    }
    let mut out: Vec<String> = vec![];
    for s in r.desc.trim().split_inclusive(". ") {
        let s = s.trim();
        if !hit(s) {
            out.push(s.into());
            continue;
        }
        let kept: Vec<&str> = s.split(", and ").filter(|c| !hit(c)).collect();
        if !kept.is_empty() && !hit(s.split(", and ").next().unwrap_or("")) {
            out.push(format!("{}.", kept.join(", and ").trim_end_matches('.')));
        }
    }
    if out.is_empty() { r.desc.clone() } else { out.join(" ") }
}

/// Somebody's looks, without what they happened to be doing when they were first described.
pub fn looks(desc: &str) -> String {
    let still = ["has", "have", "wears", "wear", "is", "are"];
    let keep = |(i, s): &(usize, &str)| {
        let t = words(s);
        let who = t.first().is_some_and(|f| ["he", "she", "they", "it"].contains(&f.as_str()));
        *i == 0 || !who || t.get(1).is_some_and(|v| still.contains(&v.as_str()))
    };
    let v: Vec<&str> = desc.trim().split_inclusive(". ").enumerate().filter(keep).map(|(_, s)| s.trim()).collect();
    v.join(" ")
}

/// Is there really a crowd? Models write "None; it is quiet" where nothing was wanted.
pub fn crowd(folk: &str) -> &str {
    let first = words(folk).into_iter().next().unwrap_or_default();
    if ["none", "empty", "n"].contains(&first.as_str()) { "" } else { folk }
}

/// Somebody the story knows as a changed human, but who was made as if born a beast. Nothing could ever
/// have changed them back.
pub fn own_body(w: &World, a: &Actor) -> Option<Actor> {
    let seed = w.outline.people.iter().find(|p| !a.plot.is_empty() && p.name == a.plot)?;
    let was = words(&seed.desc);
    let species = a.base.species.to_lowercase();
    if a.form.is_some()
        || a.dead
        || was.first().is_none_or(|x| x != "human")
        || ["human", "man", "woman"].iter().any(|h| species.contains(h))
    {
        return None;
    }
    let sex = match was.get(1).map(String::as_str) {
        Some("man") => "male",
        Some("woman") => "female",
        _ => a.base.sex.as_str(),
    };
    let first = seed.desc.split([';', '.']).next().unwrap_or("");
    let first = first.split(", at present").next().unwrap_or("").split(", now ").next().unwrap_or("");
    let mut b = a.clone();
    let mut now = a.base.clone();
    now.desc = looks(&a.desc);
    // The numbers a body gives are the beast's; the person's own come back with their shape.
    for s in [Stat::Strength, Stat::Agility, Stat::Vitality] {
        if let Some(v) = b.stats.insert(s, 10) {
            now.sets.entry(s).or_insert(v);
        }
    }
    b.form = Some(now);
    b.base = Form::human(sex, "", "");
    b.desc = format!("{first}.");
    Some(b)
}

/// Where somebody's own business may take them. The people of a story have to be findable, and a changed one is
/// where the story says; the rest go next door, or wherever the author mentions.
pub fn may_go(w: &World, adv: &Adventure, a: &Actor, room: &str) -> bool {
    let joined = a.mind.as_ref().is_some_and(|m| m.companion);
    let Some(seed) = w.outline.people.iter().find(|p| !a.plot.is_empty() && p.name == a.plot) else { return true };
    let Some(home) = w.find_by_plot(&seed.place) else { return true };
    let Some(r) = w.rooms.get(room) else { return false };
    let note = words(&format!("{} {}", seed.desc, author_note(adv, &seed.name).unwrap_or_default()));
    joined
        || room == home
        || says(&note, r.name.trim_start_matches("The "))
        || a.form.is_none() && w.way(&home, room).is_some()
}

/// Run when a game is opened: old saves get what new worlds are now made with.
pub fn mend(w: &World, adv: &Adventure) -> Vec<Event> {
    let mut ev = vec![];
    for a in w.actors.values().filter(|a| a.id != PC) {
        let Some(b) = own_body(w, a) else { continue };
        let home = w.outline.people.iter().find(|p| p.name == a.plot).and_then(|p| w.find_by_plot(&p.place));
        let lost = b.room.as_ref().is_some_and(|r| *r != w.here_id() && !may_go(w, adv, &b, r));
        ev.push(Event::ActorAdded { actor: Box::new(b) });
        if let Some(room) = home.filter(|_| lost) {
            ev.push(Event::ActorMoved { actor: a.id.clone(), room });
        }
    }
    ev
}

/// What is told about somebody, for a painter: their body as it is now.
pub fn figure(a: &Actor) -> String {
    match &a.form {
        Some(f) if !f.desc.is_empty() => looks(&f.desc),
        Some(f) => scene::a(&f.species),
        None => looks(&a.desc),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wood() -> World {
        let mut w = World::default();
        let base = Form { species: "grey heron".into(), ..Form::default() };
        let looks = "A tall grey heron with a strip of blue at its neck. It watches you with one eye.";
        let josse = Actor {
            id: "n1".into(),
            name: "Josse Adair".into(),
            plot: "Josse Adair".into(),
            desc: looks.into(),
            room: Some("r2".into()),
            base,
            ..Actor::default()
        };
        let desc = "The water widens. A low island lies out, its alders hung with heron nests, and a tall grey heron \
                    stands there with a strip of blue. Reeds lean west.";
        for (id, desc) in [("r1", desc), ("r2", "A landing.")] {
            let r = Room { id: id.into(), name: format!("Place {id}"), desc: desc.into(), ..Room::default() };
            w.apply(&Event::RoomAdded { room: Box::new(r) });
        }
        w.apply(&Event::ActorAdded { actor: Box::new(josse) });
        let pc = Actor { id: PC.into(), name: "Jack".into(), room: Some("r1".into()), ..Actor::default() };
        w.apply(&Event::ActorAdded { actor: Box::new(pc) });
        let desc = "Human man, thirty, at present a grey heron; lanky.".into();
        w.outline.people = vec![Seed { name: "Josse Adair".into(), desc, ..Seed::default() }];
        w
    }

    #[test]
    fn nobody_is_described_where_they_are_not() {
        let mut w = wood();
        let d = described(&w, &w.rooms["r1"]);
        assert_eq!(d, "The water widens. A low island lies out, its alders hung with heron nests. Reeds lean west.");
        w.apply(&Event::ActorMoved { actor: "n1".into(), room: "r1".into() });
        assert!(described(&w, &w.rooms["r1"]).contains("grey heron"));
        let mut back = own_body(&w, &w.actors["n1"]).unwrap();
        assert!(back.form.take().is_some());
        let mut man = w.clone();
        man.apply(&Event::ActorAdded { actor: Box::new(back) });
        assert!(!described(&man, &man.rooms["r1"]).contains("grey heron"), "he is a man again");
        assert!(passing(&w, "Jack is sitting beside the heron, the letter in his hand."));
        assert!(passing(&w, "You are up to your knees in it."));
        assert!(!passing(&w, "Jack's boat has sunk at its mooring."));
    }
    #[test]
    fn a_changed_man_can_be_changed_back() {
        let w = wood();
        let b = own_body(&w, &w.actors["n1"]).unwrap();
        assert_eq!((b.base.species.as_str(), b.base.sex.as_str()), ("human", "male"));
        assert_eq!(b.desc, "Human man, thirty.");
        assert_eq!(b.form.as_ref().unwrap().desc, "A tall grey heron with a strip of blue at its neck.");
        assert!(own_body(&w, &b).is_none());
    }
    #[test]
    fn small_words() {
        assert_eq!(looks("Red-haired. She sits on a limb. She has a tail."), "Red-haired. She has a tail.");
        assert_eq!(crowd("None; the knoll is quiet."), "");
        assert_eq!(crowd("Nobody passes here for long."), "Nobody passes here for long.");
    }
    #[test]
    fn a_title_is_not_a_name() {
        let mut w = wood();
        let desc = "Gangplanks run south toward the tax barge. A brass seal lies on the altar.";
        let r = Room { id: "r3".into(), name: "Guild Barge".into(), desc: desc.into(), ..Room::default() };
        w.apply(&Event::RoomAdded { room: Box::new(r) });
        let orrin =
            Actor { id: "n9".into(), name: "Tax Clerk Orrin".into(), room: Some("r2".into()), ..Actor::default() };
        w.apply(&Event::ActorAdded { actor: Box::new(orrin) });
        assert_eq!(described(&w, &w.rooms["r3"]), desc);
        let (name, plot, holder) = ("brass seal".into(), "Tax Seal".into(), Holder::Actor(PC.into()));
        let seal = Item { id: "i9".into(), name, plot, holder, ..Item::default() };
        w.apply(&Event::ItemAdded { item: Box::new(seal) });
        assert_eq!(described(&w, &w.rooms["r3"]), "Gangplanks run south toward the tax barge.");
    }
}
