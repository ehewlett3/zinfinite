//! The old-fashioned parser, after Infocom's: "it", "again", "take all but the lamp", several commands on a line, and
//! "Which button do you mean?" It answers only what the program can settle by itself; everything else goes to the
//! referee.

use crate::model::*;
use crate::world::{World, direction};

#[derive(Debug, Clone, PartialEq)]
pub enum Fast {
    Look,
    Inventory,
    Wait,
    Go {
        exit: usize,
    },
    /// Back to a place already seen, however far.
    Travel(Id),
    /// A compass direction with nothing that way.
    NoWay {
        dir: String,
    },
    Take(Id),
    Drop(Id),
    ExamineItem(Id),
    ExamineActor(Id),
    Open(Id),
    Close(Id),
    Wear(Id),
    Remove(Id),
    Attack(Id),
    /// Spell number in the player's list, and its target.
    Cast(usize, Id),
    /// "Take all", "drop the cup and the spoon".
    TakeMany(Vec<Id>),
    DropMany(Vec<Id>),
    Put(Id, Id),
    PutMany(Vec<Id>, Id),
    Light(Id),
    Douse(Id),
    Read(Id),
    /// The verb is plain, but not what it is to be done to. The answer completes it (see [`answer`]).
    Which {
        verb: String,
        names: Vec<String>,
    },
}

const NOISE: [&str; 9] = ["the", "a", "an", "my", "this", "that", "some", "to", "at"];

/// Small words that never change what a command means.
const FILLER: [&str; 22] = [
    "the", "a", "an", "my", "this", "that", "some", "to", "at", "with", "on", "in", "into", "onto", "around", "of",
    "from", "using", "please", "inside", "against", "for",
];
/// Different ways of saying the same thing, by the one that rules are written with.
const SAME: [(&str, &str); 22] = [
    ("take", "get grab fetch catch seize"),
    ("push", "press shove"),
    ("pull", "tug drag yank"),
    ("examine", "x inspect describe study"),
    ("attack", "hit kill fight stab strike slay punch"),
    ("throw", "hurl toss chuck cast"),
    ("break", "smash shatter destroy wreck demolish"),
    ("say", "shout yell scream utter call"),
    ("douse", "extinguish snuff"),
    ("light", "ignite activate"),
    ("put", "insert place stick"),
    ("give", "hand offer feed"),
    ("read", "peruse skim"),
    ("rub", "touch feel pat stroke"),
    ("turn", "twist rotate crank"),
    ("tie", "fasten attach knot"),
    ("untie", "unfasten detach"),
    ("exit", "leave disembark"),
    ("enter", "board"),
    ("attack", "murder"),
    ("eat", "consume devour"),
    ("drink", "sip swallow"),
];
/// The words of a name that count.
pub fn plain(s: &str) -> Vec<String> {
    words(s).into_iter().filter(|w| !FILLER.contains(&w.as_str())).collect()
}
/// The words that count in a typed command, with its verb put the way rules put it.
pub fn bare(s: &str) -> Vec<String> {
    let mut v = words(s);
    if v.first().is_some_and(|w| w == "please") {
        v.remove(0);
    }
    let going = |w: &str| matches!(w, "go" | "walk" | "run" | "head" | "travel" | "climb");
    let last = v.last().and_then(|l| direction(l));
    // "Go to the north", "climb down", "n", "leave".
    let way = match (v.len(), v.first().map(String::as_str).unwrap_or("")) {
        (1, "enter") => Some("in"),
        (1, "leave" | "exit" | "disembark") => Some("out"),
        (1, _) => last,
        (2, "get" | "step") if v[1] == "out" || v[1] == "in" => last,
        (_, w) if going(w) && v[1..v.len() - 1].iter().all(|w| w == "to" || w == "the") => last,
        _ => None,
    };
    if let Some(d) = way {
        return vec![d.into()];
    }
    let two = (v.first().map(String::as_str).unwrap_or(""), v.get(1).map(String::as_str).unwrap_or(""));
    let verb = match two {
        ("pick", "up") => Some("take"),
        ("take", "off") => Some("remove"),
        ("put" | "set" | "lay", "down") => Some("drop"),
        ("look" | "gaze" | "stare" | "peer", "at" | "in" | "into" | "inside") => Some("examine"),
        (
            "get" | "climb" | "go" | "step" | "hop" | "jump" | "walk" | "crawl",
            "in" | "into" | "inside" | "aboard" | "onto" | "through",
        ) => Some("enter"),
        ("get" | "go" | "step", "on") => Some("enter"),
        ("get" | "climb" | "step", "out" | "off") => Some("exit"),
        ("turn" | "switch", "on") => Some("light"),
        ("turn" | "switch", "off") | ("put" | "blow", "out") => Some("douse"),
        _ => None,
    };
    if let Some(verb) = verb {
        v.splice(..2, [verb.to_string()]);
    } else if matches!(two.0, "turn" | "switch")
        && let Some(end @ ("on" | "off")) = v.last().map(String::as_str)
    {
        let verb = if end == "on" { "light" } else { "douse" };
        v.pop();
        v[0] = verb.into();
    } else if let Some(w) = v.first_mut()
        && let Some((verb, _)) = SAME.iter().find(|(_, all)| all.split(' ').any(|x| x == w))
    {
        *w = verb.to_string();
    }
    let kept: Vec<String> = v.iter().filter(|w| !FILLER.contains(&w.as_str())).cloned().collect();
    if kept.is_empty() { v } else { kept }
}
/// Is this a word that [`bare`] would leave as it is?
pub fn stands(word: &str, first: bool) -> bool {
    if first {
        ["enter", "exit"].contains(&word) || bare(word) == [word] || direction(word) == Some(word)
    } else {
        !FILLER.contains(&word)
    }
}
/// Every word a thing can be called by.
pub fn vocabulary(name: &str, aliases: &[String]) -> Vec<String> {
    std::iter::once(name).chain(aliases.iter().map(String::as_str)).flat_map(words).collect()
}

/// The first command on a line, and the rest of it: "n. take lamp then go east". Prose is left alone by whoever calls.
pub fn split(line: &str) -> (&str, Option<&str>) {
    if line.contains(['"', '\u{201c}']) {
        return (line, None);
    }
    let low = line.to_ascii_lowercase();
    let cut = [". ", "; ", ", then ", " and then ", " then "]
        .iter()
        .filter_map(|s| low.find(s).map(|at| (at, at + s.len())))
        .min();
    match cut {
        Some((a, b)) if !line[..a].trim().is_empty() && !line[b..].trim().is_empty() => {
            (line[..a].trim(), Some(line[b..].trim()))
        }
        _ => (line, None),
    }
}

/// "It" is whatever was last spoken of, while it is here.
pub fn pronouns(w: &World, line: &str, it: Option<&str>) -> String {
    let Some(name) = it.and_then(|id| {
        let item = w.reachable().into_iter().find(|i| i.id == id).map(|i| i.name.clone());
        item.or_else(|| w.people_here().into_iter().find(|a| a.id == id).map(|a| a.name.clone()))
    }) else {
        return line.into();
    };
    // Only in a short command: in a sentence it may be anything.
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() > 6 || line.contains(['"', '\u{201c}', '?']) {
        return line.into();
    }
    let known = |p: &str| ["it", "them", "him", "her"].contains(&p.to_lowercase().trim_end_matches(['.', '!']));
    let person = w.actors.contains_key(it.unwrap_or_default());
    let n = parts.iter().filter(|p| known(p)).count();
    if n != 1 || parts.iter().any(|p| !person && ["him", "her"].contains(&p.to_lowercase().as_str())) {
        return line.into();
    }
    parts.iter().map(|p| if known(p) { name.as_str() } else { p }).collect::<Vec<_>>().join(" ")
}

/// The player has been asked "Which do you mean?" Is this the answer? Then the whole command.
pub fn answer(verb: &str, names: &[String], line: &str) -> Option<String> {
    let said = plain(line);
    let fits: Vec<&String> = names.iter().filter(|n| said.iter().all(|w| vocabulary(n, &[]).contains(w))).collect();
    match fits[..] {
        [one] if !said.is_empty() => Some(format!("{verb} {one}")),
        _ => None,
    }
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Every word typed must belong to the thing's name, and its last word (the noun) or an alias
/// must be among them, unless only one word was typed and it is unique.
fn matches(typed: &[String], name: &str, aliases: &[String]) -> bool {
    !typed.is_empty()
        && std::iter::once(name).chain(aliases.iter().map(String::as_str)).any(|n| {
            let have = words(n);
            typed.iter().all(|t| have.contains(t))
        })
}

fn one<T>(mut v: Vec<T>) -> Option<T> {
    if v.len() == 1 { v.pop() } else { None }
}

/// The one person right here that "go to Tansy" or "sit beside the heron and wait" makes for.
pub fn near(w: &World, input: &str) -> Option<String> {
    const GO: [&str; 8] = ["go", "walk", "run", "head", "return", "swim", "leave", "follow"];
    const STAY: [&str; 7] = ["approach", "step", "move", "sit", "stand", "kneel", "crouch"];
    const PATH: [&str; 11] = ["over", "up", "back", "beside", "by", "near", "next", "close", "down", "with", "closer"];
    let all = words(input);
    let verb = all.first()?.as_str();
    let mut parts = all[1..].split(|x| matches!(x.as_str(), "and" | "then"));
    let skip = |x: &&String| !NOISE.contains(&x.as_str()) && !PATH.contains(&x.as_str());
    let whom: Vec<String> = parts.next()?.iter().filter(skip).cloned().collect();
    let on = parts.any(|p| p.iter().any(|x| GO.contains(&x.as_str()) || direction(x).is_some_and(|d| d.len() > 4)));
    // A way out by that name is the better guess.
    let way = w.here()?.exits.iter().any(|x| matches(&whom, &x.label, &[]));
    if !(GO[..5].contains(&verb) || STAY.contains(&verb)) || !w.lit() || way || on {
        return None;
    }
    let is = |a: &&Actor| matches(&whom, &a.name, &a.aliases) || matches(&whom, &a.body().species, &[]);
    one(w.people_here().into_iter().filter(is).collect()).map(|a| a.name.clone())
}

/// If one of them goes by exactly these words, that one is meant.
fn exact<'a>(typed: &[String], v: Vec<&'a Item>) -> Vec<&'a Item> {
    let whole = |i: &&&Item| std::iter::once(&i.name).chain(&i.aliases).any(|n| words(n) == typed);
    let hit: Vec<&Item> = v.iter().filter(whole).copied().collect();
    if hit.len() == 1 { hit } else { v }
}
fn minded(w: &World, i: &Item) -> bool {
    !i.owner.is_empty() && w.people_here().iter().any(|a| a.id == i.owner || a.name.eq_ignore_ascii_case(&i.owner))
}

/// "Take all but the lamp", "drop cup, plate and spoon". `None` unless every one of them is plain.
fn several(w: &World, input: &str) -> Option<Fast> {
    if input.contains(['"', '\u{201c}', ';', '?', '.']) || !w.lit() {
        return None;
    }
    let low = input.to_lowercase();
    let low = low.trim();
    let (take, rest) = [("take ", true), ("get ", true), ("pick up ", true), ("drop ", false), ("put down ", false)]
        .iter()
        .find_map(|(v, t)| low.strip_prefix(v).map(|r| (*t, r)))
        .or_else(|| low.strip_prefix("put ").map(|r| (false, r)))?;
    let into = low.starts_with("put ") && !low.starts_with("put down ");
    let (rest, into) = if into {
        let (what, c) = [" into ", " in ", " on "].iter().find_map(|p| rest.rsplit_once(p))?;
        let t: Vec<String> = words(c).into_iter().filter(|x| !NOISE.contains(&x.as_str())).collect();
        let open = |i: &&Item| i.container && i.open && matches(&t, &i.name, &i.aliases);
        (what, Some(one(exact(&t, w.reachable().into_iter().filter(open).collect()))?.id.clone()))
    } else {
        (rest, None)
    };
    // "Take everything from the table".
    let from = [" from ", " out of ", " off "].iter().find_map(|p| take.then(|| rest.rsplit_once(p)).flatten());
    let (rest, from) = match from {
        Some((what, c)) => {
            let t: Vec<String> = words(c).into_iter().filter(|x| !NOISE.contains(&x.as_str())).collect();
            let open = |i: &&Item| i.container && i.open && matches(&t, &i.name, &i.aliases);
            (what, Some(one(exact(&t, w.reachable().into_iter().filter(open).collect()))?.id.clone()))
        }
        None => (rest, None),
    };
    let can: Vec<&Item> = w
        .reachable()
        .into_iter()
        .filter(
            |i| if take { i.portable && w.carrier_of(&i.id).is_none() } else { i.holder == Holder::Actor(PC.into()) },
        )
        .filter(|i| from.as_ref().is_none_or(|c| i.holder == Holder::Item(c.clone())))
        .collect();
    let find = |s: &str| {
        let t: Vec<String> = words(s).into_iter().filter(|x| !NOISE.contains(&x.as_str())).collect();
        one(exact(&t, can.iter().copied().filter(|i| matches(&t, &i.name, &i.aliases)).collect())).map(|i| i.id.clone())
    };
    let named = |s: &str| -> Option<Vec<Id>> {
        s.split(',').flat_map(|p| p.split(" and ")).filter(|p| !p.trim().is_empty()).map(find).collect()
    };
    let first = rest.split([' ', ',']).next().unwrap_or("");
    let ids: Vec<Id> = if matches!(first, "all" | "everything") {
        let but = rest[first.len()..].trim();
        let except = ["but ", "except for ", "except "]
            .iter()
            .find_map(|b| but.strip_prefix(b))
            .or(but.is_empty().then_some(""));
        // "All the cakes" are the things that answer to "cakes" or "cake".
        let kind: Vec<String> = match except {
            Some(_) => vec![],
            None => words(but).into_iter().filter(|x| !NOISE.contains(&x.as_str())).collect(),
        };
        let singular: Vec<String> = kind.iter().map(|k| k.strip_suffix('s').unwrap_or(k).to_string()).collect();
        let of = |i: &Item| {
            kind.is_empty() || matches(&kind, &i.name, &i.aliases) || matches(&singular, &i.name, &i.aliases)
        };
        let can: Vec<&Item> = can.iter().copied().filter(|i| of(i)).collect();
        if can.is_empty() && !kind.is_empty() {
            return None;
        }
        let but = named(except.unwrap_or(""))?;
        // What sits in something that will be taken comes along with it.
        let whole = |i: &&&Item| !matches!(&i.holder, Holder::Item(c) if can.iter().any(|x| x.id == *c));
        can.iter()
            .filter(|i| !but.contains(&i.id) && !i.worn && !i.scenery && !minded(w, i))
            .filter(whole)
            .map(|i| i.id.clone())
            .collect()
    } else if rest.contains(',') || rest.contains(" and ") {
        named(rest)?
    } else {
        return None;
    };
    if ids.iter().filter_map(|i| w.items.get(i)).any(|i| take && minded(w, i)) {
        return None;
    }
    Some(match into {
        Some(c) => Fast::PutMany(ids.into_iter().filter(|i| *i != c && !w.inside(&c, i)).collect(), c),
        None if take => Fast::TakeMany(ids),
        None => Fast::DropMany(ids),
    })
}
/// "Put the coin in the box". Only into something open that is made to hold things.
fn put(w: &World, all: &[String]) -> Option<Fast> {
    let cut = all.iter().position(|x| matches!(x.as_str(), "in" | "into" | "inside" | "on" | "onto"))?;
    let bare = |v: &[String]| v.iter().filter(|x| !NOISE.contains(&x.as_str())).cloned().collect::<Vec<_>>();
    let (what, into) = (bare(all.get(1..cut)?), bare(all.get(cut + 1..)?));
    let pick = |t: &[String], f: &dyn Fn(&Item) -> bool| {
        one(exact(t, w.reachable().into_iter().filter(|i| f(i) && matches(t, &i.name, &i.aliases)).collect()))
    };
    let i = pick(&what, &|i| i.holder == Holder::Actor(PC.into()))?;
    let c = pick(&into, &|i| i.container)?;
    (w.lit() && c.open && c.id != i.id && !minded(w, c)).then(|| Fast::Put(i.id.clone(), c.id.clone()))
}

pub fn parse(w: &World, input: &str) -> Option<Fast> {
    if let Some(many) = several(w, input) {
        return Some(many);
    }
    if input.contains(['"', '\u{201c}', ',', ';', '?']) {
        return None;
    }
    let all: Vec<String> = words(input);
    let joined = all.join(" ");
    match joined.as_str() {
        "" => return None,
        "l" | "look" | "look around" => return Some(Fast::Look),
        "i" | "inv" | "inventory" => return Some(Fast::Inventory),
        "z" | "wait" => return Some(Fast::Wait),
        _ => {}
    }
    let room = w.here()?;
    let open = |x: &Exit| w.holds(&x.secret);
    let find_exit = |label: &str| room.exits.iter().position(|x| x.label.eq_ignore_ascii_case(label) && open(x));
    let rest_after = |n: usize| all[n..].iter().filter(|x| !NOISE.contains(&x.as_str())).cloned().collect::<Vec<_>>();

    let moving = matches!(all[0].as_str(), "go" | "walk" | "run" | "head");
    let dir_words = if moving { rest_after(1) } else { all.clone() };
    if dir_words.len() == 1
        && let Some(d) = direction(&dir_words[0])
    {
        return Some(match find_exit(d) {
            Some(exit) => Fast::Go { exit },
            None => Fast::NoWay { dir: d.into() },
        });
    }
    if moving || matches!(all[0].as_str(), "enter" | "follow") {
        let r = rest_after(1);
        let hits: Vec<usize> = (0..room.exits.len())
            .filter(|i| matches(&r, &room.exits[*i].label, &[]) && open(&room.exits[*i]))
            .collect();
        if let Some(exit) = one(hits) {
            return Some(Fast::Go { exit });
        }
        let seen = w.rooms.values().filter(|x| x.visited && x.id != room.id && matches(&r, &x.name, &[]));
        return one(seen.collect::<Vec<_>>()).map(|x| Fast::Travel(x.id.clone()));
    }

    // "cast ember on the guard", "cast hare on me", "cast mend"
    if all[0] == "cast" {
        let cut = all.iter().skip(1).position(|x| matches!(x.as_str(), "on" | "at" | "upon")).map(|p| p + 1);
        let (sp, tg) = (&all[1..cut.unwrap_or(all.len())], cut.map(|c| rest_after(c + 1)));
        let sp: Vec<String> = sp.iter().filter(|x| !NOISE.contains(&x.as_str())).cloned().collect();
        let me = w.pc();
        let known = one((0..me.spells.len()).filter(|i| matches(&sp, &me.spells[*i].name, &[])).collect())?;
        let target = match tg {
            None if me.spells[known].kind_to_target => PC.to_string(),
            None => one(w.foes_here())?.id.clone(),
            Some(t) if matches!(t.join(" ").as_str(), "me" | "myself" | "self") => PC.into(),
            Some(t) => {
                one(w.people_here().into_iter().filter(|a| matches(&t, &a.name, &a.aliases)).collect())?.id.clone()
            }
        };
        return Some(Fast::Cast(known, target));
    }

    let (verb, skip) = match (all[0].as_str(), all.get(1).map(String::as_str)) {
        ("pick", Some("up")) => ("take", 2),
        ("put", Some("on")) => ("wear", 2),
        ("take", Some("off")) => ("remove", 2),
        ("look", Some("at")) => ("examine", 2),
        ("put", Some("down")) => ("drop", 2),
        ("get" | "take" | "grab", _) => ("take", 1),
        ("drop", _) => ("drop", 1),
        ("x" | "examine" | "inspect", _) => ("examine", 1),
        ("open", _) => ("open", 1),
        ("close" | "shut", _) => ("close", 1),
        ("light" | "ignite", _) => ("light", 1),
        ("turn" | "switch", Some("on")) => ("light", 2),
        ("extinguish" | "douse", _) => ("douse", 1),
        ("turn" | "switch", Some("off")) | ("put" | "blow", Some("out")) => ("douse", 2),
        ("read", _) => ("read", 1),
        ("look", Some("in" | "inside")) => ("examine", 2),
        ("put" | "insert" | "place", _) => return put(w, &all),
        ("wear" | "don", _) => ("wear", 1),
        ("remove" | "doff", _) => ("remove", 1),
        ("attack" | "kill" | "fight" | "hit", _) => ("attack", 1),
        _ => return None,
    };
    let mut noun = rest_after(skip);
    // "Turn the lamp on".
    if matches!(all[0].as_str(), "turn" | "switch") && noun.last().is_some_and(|l| l == "on" || l == "off") {
        noun.pop();
    }
    // A lamp in the hand can be found in the dark.
    if noun.is_empty() || !w.lit() && verb != "light" {
        return None;
    }
    let items: Vec<&Item> = w.reachable().into_iter().filter(|i| matches(&noun, &i.name, &i.aliases)).collect();
    let people: Vec<&Actor> = w.people_here().into_iter().filter(|a| matches(&noun, &a.name, &a.aliases)).collect();
    // "examine guard" with a guard and a guard's helmet in the room is a real question.
    if !items.is_empty() && !people.is_empty() {
        return None;
    }
    if let Some(a) = one(people) {
        return match verb {
            "examine" => Some(Fast::ExamineActor(a.id.clone())),
            "attack" => Some(Fast::Attack(a.id.clone())),
            _ => None,
        };
    }
    let mine = |i: &Item| i.holder == Holder::Actor(PC.into());
    let whole = items.len();
    let items: Vec<&Item> = match verb {
        "take" => items.into_iter().filter(|i| !mine(i)).collect(),
        "drop" | "remove" => items.into_iter().filter(|i| mine(i)).collect(),
        "read" => items.into_iter().filter(|i| !i.read.is_empty()).collect(),
        "light" | "douse" => items.into_iter().filter(|i| i.lamp.is_some()).collect(),
        _ => items,
    };
    let items = exact(&noun, items);
    if items.len() > 1 && items.len() < 7 {
        let names: Vec<String> = items.iter().map(|i| i.name.clone()).collect();
        if names.iter().any(|n| *n != names[0]) {
            return Some(Fast::Which { verb: verb.into(), names });
        }
    }
    // Things nobody could tell apart: any will do.
    let i = if items.len() > 1 && items.len() == whole { items[0] } else { one(items)? };
    // If somebody here would mind, it is not a simple action any more.
    let minded =
        !i.owner.is_empty() && w.people_here().iter().any(|a| a.id == i.owner || a.name.eq_ignore_ascii_case(&i.owner));
    Some(match verb {
        "take" if !minded => Fast::Take(i.id.clone()),
        "drop" => Fast::Drop(i.id.clone()),
        "examine" => Fast::ExamineItem(i.id.clone()),
        "open" if i.container && !i.locked && !minded => Fast::Open(i.id.clone()),
        "close" if i.container => Fast::Close(i.id.clone()),
        "light" => Fast::Light(i.id.clone()),
        "douse" => Fast::Douse(i.id.clone()),
        "read" => Fast::Read(i.id.clone()),
        "wear" if mine(i) && !i.slot.is_empty() => Fast::Wear(i.id.clone()),
        "remove" if i.worn => Fast::Remove(i.id.clone()),
        _ => return None,
    })
}
