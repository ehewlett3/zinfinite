//! The Royal Puzzle of Zork III: a room of sandstone blocks on a six by six floor, which slide when pushed.
//! The rules, the layout and the words are Infocom's (see THIRD-PARTY in the release).

use crate::event::Event;
use crate::model::*;
use crate::world::World;

/// 0 is floor, 1 marble, -1 sandstone, -2 sandstone with the good ladder on its west side, -3 with the bad one.
const START: [i32; 36] = [
    0, -1, 0, 0, -1, 0, //
    -1, 0, 1, 0, -2, 0, //
    0, 0, 0, 0, 1, 0, //
    -3, 0, 0, -1, -1, 0, //
    0, 0, -1, 0, 0, 0, //
    1, 1, 0, 0, 0, 1,
];
/// Where the player stands (1 to 36; 0 before they have been in), whether anything has moved yet, whether the way in
/// is blocked, and whether the steel door is open.
pub const FLAGS: [&str; 4] = ["CPHERE", "CP-PUSHED", "CP-BLOCKED", "CP-FLAG"];

type Floor = [i32; 36];

/// Where a thing lies that has been hidden here from the start.
const NICHE: i32 = 22;
/// The neighbouring square that way, if it is on the floor.
fn next(at: i32, dir: &str) -> Option<i32> {
    let (x, y) = ((at - 1) % 6, (at - 1) / 6);
    let (dx, dy) = match dir {
        "north" => (0, -1),
        "south" => (0, 1),
        "east" => (1, 0),
        "west" => (-1, 0),
        "northeast" => (1, -1),
        "northwest" => (-1, -1),
        "southeast" => (1, 1),
        "southwest" => (-1, 1),
        _ => return None,
    };
    let (x, y) = (x + dx, y + dy);
    ((0..6).contains(&x) && (0..6).contains(&y)).then_some(y * 6 + x + 1)
}
fn cell(f: &Floor, at: Option<i32>) -> i32 {
    at.map(|a| f[a as usize - 1]).unwrap_or(1)
}
/// Pushing a wall: the floor afterwards, where the block went, and where the player stands. `Err` is what they feel.
fn slide(f: &Floor, at: i32, dir: &str) -> Result<(Floor, i32, i32), &'static str> {
    let block = cell(f, next(at, dir));
    let Some(from) = next(at, dir).filter(|_| block != 1) else { return Err("The wall doesn't budge.") };
    if block == 0 {
        return Err("There is only a passage in that direction.");
    }
    let to = next(from, dir);
    if cell(f, to) != 0 {
        return Err("The wall barely gives.");
    }
    let to = to.unwrap_or(from);
    let mut f = *f;
    f[from as usize - 1] = 0;
    f[to as usize - 1] = block;
    Ok((f, to, from))
}
/// Walking: straight on if the square is clear, and round a corner only if there is room to.
fn walk(f: &Floor, at: i32, dir: &str) -> Option<i32> {
    let to = next(at, dir).filter(|t| f[*t as usize - 1] == 0)?;
    let sides: Vec<&str> = ["north", "south"]
        .into_iter()
        .filter_map(|d| dir.strip_prefix(d).map(|e| (d, e)))
        .filter(|(_, e)| !e.is_empty())
        .flat_map(|(d, e)| [d, e])
        .collect();
    (sides.is_empty() || sides.iter().any(|d| cell(f, next(at, d)) == 0)).then_some(to)
}

fn floor(w: &World) -> Floor {
    let mut f = START;
    for (i, c) in f.iter_mut().enumerate() {
        // Kept one up, because nought is what a flag is when nobody has set it.
        let n = w.flag(&format!("cp{}", i + 1));
        if n != 0 {
            *c = n - 10;
        }
    }
    f
}
fn lies(w: &World, i: &Item) -> i32 {
    w.flags.get(&format!("cp lies {}", i.id)).copied().unwrap_or(NICHE)
}
/// From one square to another, leaving what lay there behind and finding what lies here.
fn go(w: &World, to: i32) -> Vec<Event> {
    let here = Holder::Room(w.realm().map(|r| r.puzzle.clone()).unwrap_or_default());
    let mut ev = vec![Event::FlagSet { flag: "CPHERE".into(), to }];
    for i in w.held_by(&here) {
        let at = format!("cp lies {}", i.id);
        if !i.hidden {
            ev.push(Event::FlagSet { flag: at, to: w.flag("CPHERE") });
            ev.push(Event::ItemHidden { item: i.id.clone(), hidden: true });
        } else if lies(w, i) == to {
            ev.push(Event::ItemHidden { item: i.id.clone(), hidden: false });
        }
    }
    ev
}
/// Coming in by the hole (1) or by the steel door (33).
pub fn enter(w: &World, at: i32) -> Vec<Event> {
    go(w, at)
}

pub fn shove(w: &World, dir: &str) -> (String, Vec<Event>) {
    let (f, at) = (floor(w), w.flag("CPHERE").max(1));
    let (after, block, stand) = match slide(&f, at, dir) {
        Ok(s) => s,
        Err(why) => return (why.into(), vec![]),
    };
    let mut said = String::from("The wall slides forward and you follow it");
    let mut ev = vec![];
    if w.flag("CP-PUSHED") == 0 {
        said += "...\n\nThe architecture of this region is getting complex, so that further descriptions will be diagrams \
                 of the immediate vicinity in a 3x3 grid. The walls here are rock, but of two different types - \
                 sandstone and marble. The following notations will be used:\n\n  .. = your position (middle of \
                 grid)\n  MM = marble wall\n  SS = sandstone wall\n  ?? = unknown (blocked by walls)";
        ev.push(Event::FlagSet { flag: "CP-PUSHED".into(), to: 1 });
    } else {
        said += " to this position:";
    }
    for i in 0..36 {
        if after[i] != f[i] {
            ev.push(Event::FlagSet { flag: format!("cp{}", i + 1), to: after[i] + 10 });
        }
    }
    let side = Holder::Room(w.realm().map(|r| r.id("CP-OUT")).unwrap_or_default());
    let here = Holder::Room(w.realm().map(|r| r.puzzle.clone()).unwrap_or_default());
    let crushed: Vec<Id> = w
        .items
        .values()
        .filter(|i| i.hidden && i.holder == here && lies(w, i) == block)
        .map(|i| i.id.clone())
        .collect();
    if !crushed.is_empty() {
        said = format!("You hear a soft \"snap\" from behind the wall you were pushing. {said}");
    }
    for item in crushed {
        ev.push(Event::FlagSet { flag: format!("cp lies {item}"), to: 0 });
        ev.push(Event::ItemMoved { item: item.clone(), to: side.clone() });
        ev.push(Event::ItemHidden { item, hidden: false });
    }
    if block == 1 {
        ev.push(Event::FlagSet { flag: "CP-BLOCKED".into(), to: 1 });
    } else if f[0] != 0 && after[0] == 0 {
        ev.push(Event::FlagSet { flag: "CP-BLOCKED".into(), to: 0 });
    }
    let mut now = w.clone();
    ev.iter().for_each(|e| now.apply(e));
    ev.extend(go(&now, stand));
    (said, ev)
}
/// A step within the puzzle, or why there is none. Going up and out and through the door is the room's own business.
pub fn step(w: &World, dir: &str) -> Result<Vec<Event>, String> {
    let at = w.flag("CPHERE").max(1);
    if dir == "west" && at == 33 {
        return Err("The metal door bars the way.".into());
    }
    match (dir, walk(&floor(w), at, dir)) {
        (_, Some(to)) => Ok(go(w, to)),
        ("up", _) if at == 1 => Err("The exit is too far above your head.".into()),
        ("up", _) => Err("There is no way up.".into()),
        ("down", _) => Err("There's no way down here.".into()),
        _ => Err("There is a wall there.".into()),
    }
}
/// The good ladder stands beside the hole.
pub fn ladder(w: &World) -> bool {
    w.flag("CPHERE") == 1 && floor(w)[1] == -2
}

pub fn view(w: &World) -> String {
    let (f, at) = (floor(w), w.flag("CPHERE").max(1));
    let side = |d: &str| cell(&f, next(at, d));
    let draw = |c: i32| match c {
        0 => "  ",
        1 => "MM",
        _ => "SS",
    };
    let corner = |a: &str, b: &str| {
        if side(a) != 0 && side(b) != 0 { "??" } else { draw(side(&format!("{a}{b}"))) }
    };
    let mut s = if w.flag("CP-PUSHED") == 0 && at == 1 {
        "You are in a small square room bounded to the north and west with marble walls and to the east and south with \
         sandstone walls."
            .into()
    } else {
        format!(
            "      +{} {} {}+\nWest  +{} .. {}+  East\n      +{} {} {}+",
            corner("north", "west"),
            draw(side("north")),
            corner("north", "east"),
            draw(side("west")),
            draw(side("east")),
            corner("south", "west"),
            draw(side("south")),
            corner("south", "east"),
        )
    };
    match at {
        1 => s += "\nIn the ceiling above you is a large circular opening.",
        22 => s += "\nThe center of the floor here is noticeably depressed.",
        33 => {
            let d = if w.flag("CP-FLAG") != 0 { "open" } else { "closed" };
            s += &format!(
                "\nIn the center of the west wall is a steel door which is {d}. On one side of the door is a narrow slot."
            );
        }
        _ => {}
    }
    for (d, l) in [("east", -2), ("west", -3)] {
        if side(d) == l {
            s += &format!("\nThere is a ladder here, firmly attached to the {d} wall.");
        }
    }
    s
}

/// The shortest way through, for the tests: from the hole to the book, and then to the door or back up the ladder.
/// Each move is a direction, with "push " before it when a wall is pushed.
pub fn solve(by_door: bool) -> Option<Vec<String>> {
    use std::collections::{HashMap, VecDeque};
    type State = (Floor, i32, bool);
    let start: State = (START, 1, false);
    let mut from: HashMap<State, (State, String)> = HashMap::new();
    let mut q = VecDeque::from([start]);
    while let Some(s @ (f, at, book)) = q.pop_front() {
        if book && if by_door { at == 33 } else { at == 1 && f[1] == -2 } {
            let (mut path, mut s) = (vec![], s);
            while s != start {
                let (before, how) = from[&s].clone();
                path.push(how);
                s = before;
            }
            path.reverse();
            return Some(path);
        }
        let mut found = vec![];
        for d in ["north", "south", "east", "west"] {
            if let Ok((g, _, to)) = slide(&f, at, d) {
                found.push(((g, to, book || to == 22), format!("push {d} wall")));
            } else if let Some(to) = walk(&f, at, d) {
                found.push(((f, to, book || to == 22), d.to_string()));
            }
        }
        for (n, how) in found {
            if n != start && !from.contains_key(&n) {
                from.insert(n, (s, how));
                q.push_back(n);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_can_be_solved_both_ways() {
        let out = solve(false).expect("the ladder can be brought to the hole");
        assert!(out.iter().any(|m| m.starts_with("push")));
        assert!(solve(true).is_some());
    }
}
