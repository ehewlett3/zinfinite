//! The old-fashioned parser. It answers only when there is exactly one thing you could mean;
//! everything else goes to the referee.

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
}

const NOISE: [&str; 9] = ["the", "a", "an", "my", "this", "that", "some", "to", "at"];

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

pub fn parse(w: &World, input: &str) -> Option<Fast> {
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
    let find_exit = |label: &str| room.exits.iter().position(|x| x.label.eq_ignore_ascii_case(label));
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
        let hits: Vec<usize> = (0..room.exits.len()).filter(|i| matches(&r, &room.exits[*i].label, &[])).collect();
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
        ("wear" | "don", _) => ("wear", 1),
        ("remove" | "doff", _) => ("remove", 1),
        ("attack" | "kill" | "fight" | "hit", _) => ("attack", 1),
        _ => return None,
    };
    let noun = rest_after(skip);
    if noun.is_empty() || !w.lit() {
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
    let items: Vec<&Item> = match verb {
        "take" => items.into_iter().filter(|i| !mine(i)).collect(),
        "drop" | "remove" => items.into_iter().filter(|i| mine(i)).collect(),
        _ => items,
    };
    let i = one(items)?;
    // If somebody here would mind, it is not a simple action any more.
    let minded =
        !i.owner.is_empty() && w.people_here().iter().any(|a| a.id == i.owner || a.name.eq_ignore_ascii_case(&i.owner));
    Some(match verb {
        "take" if !minded => Fast::Take(i.id.clone()),
        "drop" => Fast::Drop(i.id.clone()),
        "examine" => Fast::ExamineItem(i.id.clone()),
        "open" if i.container && !i.locked && !minded => Fast::Open(i.id.clone()),
        "close" if i.container => Fast::Close(i.id.clone()),
        "wear" if mine(i) && !i.slot.is_empty() => Fast::Wear(i.id.clone()),
        "remove" if i.worn => Fast::Remove(i.id.clone()),
        _ => return None,
    })
}
