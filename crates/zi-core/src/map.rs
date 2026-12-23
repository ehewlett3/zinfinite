//! The map of places seen: where each goes on a grid, and a drawing of it in characters.
//!
//! Text-adventure geography rarely fits a grid, so placing is a compromise: every exit pulls its two rooms toward
//! the direction it names, and corridors bend round whatever is left. Browsers draw the same [`Map`] themselves.

use crate::model::*;
use crate::world::{World, direction, opposite};
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Map {
    pub rooms: Vec<Spot>,
    pub links: Vec<Link>,
    /// Ways out that nobody has taken yet.
    pub ways: Vec<Way>,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spot {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub here: bool,
}
/// `a` and `b` index `rooms`. `out` is the exit's label at `a`, `back` at `b`; empty if there is none that way.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Link {
    pub a: usize,
    pub b: usize,
    pub out: String,
    pub back: String,
    pub shut: bool,
    /// Too far to draw: both ends carry this letter instead. Usually empty.
    pub tag: String,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Way {
    pub room: usize,
    pub label: String,
    pub hint: String,
    pub shut: bool,
}

pub fn vector(label: &str) -> Option<(i32, i32)> {
    Some(match direction(label)? {
        "north" => (0, -1),
        "south" => (0, 1),
        "east" => (1, 0),
        "west" => (-1, 0),
        "northeast" | "up" => (1, -1),
        "southwest" | "down" => (-1, 1),
        "northwest" => (-1, -1),
        "southeast" => (1, 1),
        _ => return None,
    })
}

/// Everything the player has seen, and nothing they haven't.
pub fn survey(w: &World) -> Map {
    let here = w.here_id();
    let mut seen: Vec<&Room> = w.rooms.values().filter(|r| r.visited || r.id == here).collect();
    seen.sort_by_key(|r| (r.id[1..].parse::<u32>().unwrap_or(u32::MAX), r.id.clone()));
    let index: HashMap<&str, usize> = seen.iter().enumerate().map(|(i, r)| (r.id.as_str(), i)).collect();
    let mut links: Vec<Link> = vec![];
    let mut ways = vec![];
    for (a, r) in seen.iter().enumerate() {
        for x in w.ways(r) {
            let shut = x.barrier.as_ref().is_some_and(|b| !b.open)
                || !x.when.is_empty() && x.or.is_empty() && !w.holds(&x.when);
            let to = match &x.to {
                ExitTo::Room { id } => index.get(id.as_str()).copied(),
                ExitTo::Stub { .. } => None,
            };
            let Some(b) = to else {
                // In the dark, one can't count the doors.
                if r.visited {
                    ways.push(Way { room: a, label: x.label.clone(), hint: x.hint.clone(), shut });
                }
                continue;
            };
            // Two exits that don't mirror each other are still taken for one passage, if nothing fits better.
            let other = |l: &Link| l.a == b && l.b == a && l.back.is_empty();
            let mirrors = |l: &Link| other(l) && opposite(&l.out) == Some(x.label.as_str());
            let at = links.iter().position(mirrors).or_else(|| links.iter().position(other));
            match at {
                Some(i) => {
                    links[i].back = x.label.clone();
                    links[i].shut |= shut;
                }
                None => links.push(Link { a, b, out: x.label.clone(), back: String::new(), shut, tag: String::new() }),
            }
        }
    }
    links.retain(|l| l.a != l.b);
    let key: Vec<bool> = seen.iter().map(|r| !r.plot.is_empty()).collect();
    let at = place(seen.len(), &links, &key);
    let full: HashSet<Cell> = at.iter().copied().collect();
    // U and D are taken by up and down.
    let mut letters = ('A'..='Z').chain('a'..='z').filter(|c| !"UDud".contains(*c));
    for l in &mut links {
        if tangled(at[l.a], at[l.b], &full) {
            l.tag = letters.next().map(String::from).unwrap_or_default();
        }
    }
    let rooms = seen
        .iter()
        .zip(at)
        .map(|(r, (x, y))| Spot {
            name: if r.visited { r.name.clone() } else { "Somewhere dark".into() },
            x,
            y,
            here: r.id == here,
        })
        .collect();
    Map { rooms, links, ways }
}

type Cell = (i32, i32);

/// Where everything lies as seen from one spot: rooms by id, and key places nobody has built yet by name, as far as
/// some exit already says where they are. East and south count up. Only what is joined to the spot is known.
#[derive(Debug, Default)]
pub struct Bearings {
    at: HashMap<String, Cell>,
}
impl Bearings {
    /// From just beyond an exit of a room, whether or not anything is there yet. That exit itself is no evidence.
    /// `chart` holds what the author says of the key places: from, direction, to.
    pub fn beyond(w: &World, chart: &[[String; 3]], from: &str, label: &str) -> Bearings {
        Self::lay(w, chart, from, Some(label), vector(label).unwrap_or((0, 0)))
    }
    /// From a room, disregarding what one of its exits claims.
    pub fn of(w: &World, room: &str, but: &str) -> Bearings {
        Self::lay(w, &[], room, Some(but), (0, 0))
    }
    fn lay(w: &World, chart: &[[String; 3]], room: &str, but: Option<&str>, step: Cell) -> Bearings {
        let mut names: Vec<String> = w.rooms.keys().cloned().collect();
        names.sort_by_key(|id| (id[1..].parse::<u32>().unwrap_or(u32::MAX), id.clone()));
        let mut index: HashMap<String, usize> = names.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
        let mut links = vec![];
        for id in names.clone() {
            for x in &w.rooms[&id].exits {
                if id == room && Some(x.label.as_str()) == but {
                    continue;
                }
                let to = match &x.to {
                    ExitTo::Room { id } => id.clone(),
                    ExitTo::Stub { place, .. } if place.is_empty() => continue,
                    ExitTo::Stub { place, .. } => w.find_by_plot(place).unwrap_or(place.clone()),
                };
                let b = *index.entry(to.clone()).or_insert_with(|| {
                    names.push(to);
                    names.len() - 1
                });
                let (a, out) = (index[&id], x.label.clone());
                links.push(Link { a, b, out, back: String::new(), shut: false, tag: String::new() });
            }
        }
        for [from, out, to] in chart {
            let [a, b] = [from, to].map(|n| {
                let id = w.find_by_plot(n).unwrap_or(n.clone());
                *index.entry(id.clone()).or_insert_with(|| {
                    names.push(id);
                    names.len() - 1
                })
            });
            let known = |l: &Link| (l.a, l.b) == (a, b) || (l.a, l.b) == (b, a);
            if !links.iter().any(known) {
                links.push(Link { a, b, out: out.clone(), back: String::new(), shut: false, tag: String::new() });
            }
        }
        links.retain(|l| l.a != l.b);
        let key: Vec<bool> = names.iter().map(|n| w.rooms.get(n).is_none_or(|r| !r.plot.is_empty())).collect();
        let cells = place(names.len(), &links, &key);
        let Some(&start) = index.get(room) else { return Bearings::default() };
        // Separate pieces of the world have no direction from one another.
        let mut joined = HashSet::from([start]);
        loop {
            let more: Vec<usize> = links
                .iter()
                .filter(|l| joined.contains(&l.a) != joined.contains(&l.b))
                .flat_map(|l| [l.a, l.b])
                .collect();
            if more.is_empty() {
                break;
            }
            joined.extend(more);
        }
        let me = (cells[start].0 + step.0, cells[start].1 + step.1);
        let at = joined.iter().map(|&i| (names[i].clone(), (cells[i].0 - me.0, cells[i].1 - me.1))).collect();
        Bearings { at }
    }
    pub fn knows(&self, what: &str) -> bool {
        self.at.contains_key(what)
    }
    /// May this place be right here? Yes, unless it is known to lie somewhere else.
    pub fn allows_self(&self, what: &str) -> bool {
        self.at.get(what).is_none_or(|c| c.0.abs().max(c.1.abs()) <= 1)
    }
    /// Is something known to lie one step this way?
    pub fn nearest(&self, label: &str) -> bool {
        vector(label).is_some_and(|v| self.at.values().any(|c| *c == v))
    }
    /// Could an exit with this label lead there? Yes, if nobody knows better.
    pub fn allows(&self, label: &str, what: &str) -> bool {
        let Some(&(dx, dy)) = self.at.get(what) else { return true };
        let far = dx.abs().max(dy.abs());
        let Some(v) = vector(label).filter(|_| far > 0 && !matches!(label, "up" | "down")) else { return far <= 2 };
        let long = (((v.0 * v.0 + v.1 * v.1) * (dx * dx + dy * dy)) as f32).sqrt();
        far <= 2 && (v.0 * dx + v.1 * dy) as f32 / long > 0.7
    }
    /// "2 west, 1 north", or `None` if nobody can tell.
    pub fn tell(&self, what: &str) -> Option<String> {
        let &(x, y) = self.at.get(what)?;
        let mut v = vec![];
        if x != 0 {
            v.push(format!("{} {}", x.abs(), if x > 0 { "east" } else { "west" }));
        }
        if y != 0 {
            v.push(format!("{} {}", y.abs(), if y > 0 { "south" } else { "north" }));
        }
        Some(if v.is_empty() { "right here, above or below".into() } else { v.join(", ") })
    }
}

/// Would a line between these run a long way, or behind other rooms?
fn tangled(a: Cell, b: Cell, full: &HashSet<Cell>) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    match dx.abs().max(dy.abs()) {
        0 | 1 => false,
        2 => {
            // Halfway; where that falls between two cells, either will do.
            let half = |d: i32| [d.div_euclid(2), (d + 1).div_euclid(2)];
            half(dx).iter().all(|x| half(dy).iter().all(|y| full.contains(&(a.0 + x, a.1 + y))))
        }
        _ => true,
    }
}

/// How badly a link fits between two cells.
fn strain(l: &Link, a: Cell, b: Cell, taken: &HashMap<Cell, usize>) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let far = dx.abs().max(dy.abs());
    let mut s = (far - 1) as f32 + 0.1 * (dx.abs().min(dy.abs())) as f32;
    let turn = |label: &str, dx: i32, dy: i32| {
        let Some(v) = vector(label) else { return 0.0 };
        let cos = (v.0 * dx + v.1 * dy) as f32 / (((v.0 * v.0 + v.1 * v.1) * (dx * dx + dy * dy)) as f32).sqrt();
        let weight = if matches!(label, "up" | "down") { 0.4 } else { 3.0 };
        weight * (1.0 - cos)
    };
    s += turn(&l.out, dx, dy) + turn(&l.back, -dx, -dy);
    if far > 1 && (dx == 0 || dy == 0 || dx.abs() == dy.abs()) {
        let step = (dx.signum(), dy.signum());
        s += (1..far).filter(|i| taken.contains_key(&(a.0 + step.0 * i, a.1 + step.1 * i))).count() as f32 * 2.0;
    }
    s
}

/// Passages between two places for which `key` holds are the author's own, and pull harder than the others.
fn place(n: usize, links: &[Link], key: &[bool]) -> Vec<Cell> {
    let mut at: Vec<Option<Cell>> = vec![None; n];
    let mut taken: HashMap<Cell, usize> = HashMap::new();
    let of = |i: usize| links.iter().filter(move |l| l.a == i || l.b == i);
    let cost = |i: usize, c: Cell, at: &[Option<Cell>], taken: &HashMap<Cell, usize>| -> f32 {
        of(i)
            .filter_map(|l| {
                let (a, b) = if l.a == i { (Some(c), at[l.b]) } else { (at[l.a], Some(c)) };
                let (a, b) = (a?, b?);
                let pull = if key[l.a] && key[l.b] { 3.0 } else { 1.0 };
                Some(if a == b { 50.0 } else { pull * strain(l, a, b, taken) })
            })
            .sum()
    };
    let around = |i: usize, at: &[Option<Cell>], r: i32| -> Vec<Cell> {
        let mut v = vec![];
        for l in of(i) {
            if let Some((x, y)) = at[if l.a == i { l.b } else { l.a }] {
                v.extend((-r..=r).flat_map(|dy| (-r..=r).map(move |dx| (x + dx, y + dy))));
            }
        }
        v.sort();
        v.dedup();
        v
    };
    // Outward from the first room; separate pieces go below one another.
    for start in 0..n {
        if at[start].is_some() {
            continue;
        }
        let low = taken.keys().map(|c| c.1).max().map_or(0, |y| y + 2);
        at[start] = Some((0, low));
        taken.insert((0, low), start);
        let mut queue = VecDeque::from([start]);
        while let Some(i) = queue.pop_front() {
            for l in of(i) {
                let j = if l.a == i { l.b } else { l.a };
                if at[j].is_some() {
                    continue;
                }
                let mut r = 2;
                let best = loop {
                    let free = around(j, &at, r).into_iter().filter(|c| !taken.contains_key(c));
                    let best = free
                        .map(|c| (cost(j, c, &at, &taken), c))
                        .min_by(|a, b| a.0.total_cmp(&b.0).then((a.1.1, a.1.0).cmp(&(b.1.1, b.1.0))));
                    match best {
                        Some(b) => break b.1,
                        None => r += 2,
                    }
                };
                at[j] = Some(best);
                taken.insert(best, j);
                queue.push_back(j);
            }
        }
    }
    // Then let every room settle where it is pulled least, trading places if that helps.
    for _ in 0..8 {
        let mut moved = false;
        for i in 0..n {
            let from = at[i].unwrap_or_default();
            let now = cost(i, from, &at, &taken);
            let mut best = (0.05, from);
            for c in around(i, &at, 2) {
                let other = taken.get(&c).copied();
                if other == Some(i) {
                    continue;
                }
                let gain = match other {
                    None => now - cost(i, c, &at, &taken),
                    Some(j) => {
                        let before = now + cost(j, c, &at, &taken);
                        let mut t = at.clone();
                        (t[i], t[j]) = (Some(c), Some(from));
                        before - cost(i, c, &t, &taken) - cost(j, from, &t, &taken)
                    }
                };
                if gain > best.0 {
                    best = (gain, c);
                }
            }
            if best.1 != from {
                match taken.insert(best.1, i) {
                    Some(j) => {
                        at[j] = Some(from);
                        taken.insert(from, j);
                    }
                    None => {
                        taken.remove(&from);
                    }
                }
                at[i] = Some(best.1);
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    let at: Vec<Cell> = at.into_iter().flatten().collect();
    let (x0, y0) = (at.iter().map(|c| c.0).min().unwrap_or(0), at.iter().map(|c| c.1).min().unwrap_or(0));
    at.into_iter().map(|(x, y)| (x - x0, y - y0)).collect()
}

// Boxes of 13 by 4 with gaps of 3 and 2: five across fit an 80-column screen.
const BOX: (i32, i32) = (13, 4);
const STEP: (i32, i32) = (16, 6);
const EDGE: (i32, i32) = (3, 2);
const ACROSS: i32 = 5;
const DOWN: i32 = 7;
const NORTH: u8 = 1;
const EAST: u8 = 2;
const SOUTH: u8 = 4;
const WEST: u8 = 8;
const SIDES: [(u8, i32, i32); 4] = [(NORTH, 0, -1), (EAST, 1, 0), (SOUTH, 0, 1), (WEST, -1, 0)];

fn corner(s: &Spot) -> Cell {
    (EDGE.0 + s.x * STEP.0, EDGE.1 + s.y * STEP.1)
}
/// The square of wall an exit leaves by, and which side that is.
fn port(s: &Spot, label: &str, toward: &Spot) -> (Cell, u8) {
    let (x, y) = corner(s);
    let (right, low) = (x + BOX.0 - 1, y + BOX.1 - 1);
    match direction(label).unwrap_or("") {
        "north" => ((x + 6, y), NORTH),
        "south" => ((x + 6, low), SOUTH),
        "east" => ((right, y + 1), EAST),
        "west" => ((x, y + 1), WEST),
        "northeast" => ((x + 11, y), NORTH),
        "northwest" => ((x + 1, y), NORTH),
        "southeast" => ((x + 11, low), SOUTH),
        "southwest" => ((x + 1, low), SOUTH),
        "up" => ((x + 8, y), NORTH),
        "down" => ((x + 4, low), SOUTH),
        _ => {
            let (dx, dy) = (toward.x - s.x, toward.y - s.y);
            match () {
                _ if dy < 0 && dy.abs() >= dx.abs() => ((x + 4, y), NORTH),
                _ if dy > 0 && dy.abs() >= dx.abs() => ((x + 8, low), SOUTH),
                _ if dx < 0 => ((x, y + 2), WEST),
                _ => ((right, y + 2), EAST),
            }
        }
    }
}

/// The map in box-drawing characters, at most 78 columns wide, round where the player is.
pub fn draw(m: &Map) -> String {
    let (cols, rows) =
        (m.rooms.iter().map(|r| r.x).max().unwrap_or(0) + 1, m.rooms.iter().map(|r| r.y).max().unwrap_or(0) + 1);
    let (wide, high) = (EDGE.0 * 2 + cols * STEP.0, EDGE.1 * 2 + rows * STEP.1);
    let mut wall: HashSet<Cell> = HashSet::new();
    let mut ink: HashMap<Cell, char> = HashMap::new();
    for r in &m.rooms {
        let (x, y) = corner(r);
        let b: Vec<char> = if r.here { "╔═╗║╚╝" } else { "┌─┐│└┘" }.chars().collect();
        let lines = fold(&r.name, BOX.0 as usize - 2, BOX.1 as usize - 2);
        for j in 0..BOX.1 {
            for i in 0..BOX.0 {
                wall.insert((x + i, y + j));
                let c = match (i, j) {
                    (0, 0) => b[0],
                    (12, 0) => b[2],
                    (0, 3) => b[4],
                    (12, 3) => b[5],
                    (_, 0 | 3) => b[1],
                    (0 | 12, _) => b[3],
                    _ => lines.get(j as usize - 1).and_then(|l| l.chars().nth(i as usize - 1)).unwrap_or(' '),
                };
                ink.insert((x + i, y + j), c);
            }
        }
    }
    let mut paths: HashMap<Cell, u8> = HashMap::new();
    let mut doors: Vec<(Cell, char)> = vec![];
    let mark = |label: &str, side: u8, shut: bool, here: bool| match (label, side) {
        _ if shut => '+',
        ("up", _) => 'u',
        ("down", _) => 'd',
        (_, NORTH) => {
            if here {
                '╧'
            } else {
                '┴'
            }
        }
        (_, SOUTH) => {
            if here {
                '╤'
            } else {
                '┬'
            }
        }
        (_, EAST) => {
            if here {
                '╟'
            } else {
                '├'
            }
        }
        _ => {
            if here {
                '╢'
            } else {
                '┤'
            }
        }
    };
    let step = |c: Cell, side: u8| {
        let d = SIDES.iter().find(|s| s.0 == side).unwrap_or(&SIDES[0]);
        (c.0 + d.1, c.1 + d.2)
    };
    let back = |side: u8| if side > EAST { side >> 2 } else { side << 2 };
    // What stands beside a door keeps its square: corridors go round it.
    let mut sign = |r: &Spot, label: &str, to: &Spot, shut: bool, c: char, wall: &mut HashSet<Cell>| {
        let (p, side) = port(r, label, to);
        let at = step(p, side);
        if wall.insert(at) || c != '?' {
            ink.insert(at, c);
        }
        doors.push((p, mark(label, side, shut, r.here)));
    };
    for l in &m.links {
        if let Some(c) = l.tag.chars().next() {
            sign(&m.rooms[l.a], &l.out, &m.rooms[l.b], l.shut, c, &mut wall);
            sign(&m.rooms[l.b], &l.back, &m.rooms[l.a], l.shut, c, &mut wall);
        }
    }
    for w in &m.ways {
        // With nothing to point at, unnamed ways leave to the right.
        let r = &m.rooms[w.room];
        sign(r, &w.label, r, w.shut, '?', &mut wall);
    }
    // Short links first, so that they get the straight way.
    let mut order: Vec<&Link> = m.links.iter().filter(|l| l.tag.is_empty()).collect();
    order.sort_by_key(|l| {
        let (a, b) = (&m.rooms[l.a], &m.rooms[l.b]);
        (a.x - b.x).abs() + (a.y - b.y).abs()
    });
    for l in order {
        let (ra, rb) = (&m.rooms[l.a], &m.rooms[l.b]);
        let (pa, sa) = port(ra, &l.out, rb);
        // A way that only goes one way arrives wherever is handiest.
        let (pb, sb) = port(rb, &l.back, ra);
        let (from, to) = (step(pa, sa), step(pb, sb));
        let Some(path) = route((from, sa), (to, back(sb)), &wall, &paths, (wide, high)) else { continue };
        doors.push((pa, mark(&l.out, sa, l.shut, ra.here)));
        doors.push((pb, mark(&l.back, sb, l.shut, rb.here)));
        let mut came = back(sa);
        for (i, c) in path.iter().enumerate() {
            let goes = path
                .get(i + 1)
                .and_then(|n| SIDES.iter().find(|s| (c.0 + s.1, c.1 + s.2) == *n))
                .map_or(back(sb), |s| s.0);
            *paths.entry(*c).or_default() |= came | goes;
            came = back(goes);
        }
    }
    for (c, mask) in paths {
        // Which sides are open: N E S W are bits 1 2 4 8.
        const LINES: [char; 16] = ['·', '│', '─', '└', '│', '│', '┌', '├', '─', '┘', '─', '┴', '┐', '┤', '┬', '┼'];
        ink.insert(c, LINES[mask as usize & 15]);
    }
    for (c, d) in doors {
        ink.insert(c, d);
    }
    // Show the part round the player, in whole boxes.
    let me = m.rooms.iter().find(|r| r.here).map_or((0, 0), |r| (r.x, r.y));
    let window = |me: i32, n: i32, max: i32| if n <= max { 0 } else { (me - max / 2).clamp(0, n - max) };
    let (cx, cy) = (window(me.0, cols, ACROSS), window(me.1, rows, DOWN));
    let (x0, y0) = (EDGE.0 + cx * STEP.0 - 1, cy * STEP.1);
    let (x1, y1) = ((x0 + 78).min(wide), if rows <= DOWN { high } else { y0 + DOWN * STEP.1 + EDGE.1 });
    let mut lines: Vec<String> = (y0..y1)
        .map(|y| (x0..x1).map(|x| ink.get(&(x, y)).copied().unwrap_or(' ')).collect::<String>().trim_end().to_string())
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let first = lines.iter().position(|l| !l.is_empty()).unwrap_or(0);
    let mut s = lines[first..].join("\n");
    s += "\n\nThe double box is you.  ? not yet explored  + shut  u d up, down";
    if m.links.iter().any(|l| !l.tag.is_empty()) {
        s += "\nToo long to draw, marked with the same letter at both ends:";
        for l in m.links.iter().filter(|l| !l.tag.is_empty()) {
            s += &format!("\n  {}  {} - {}", l.tag, m.rooms[l.a].name, m.rooms[l.b].name);
        }
    }
    let more: Vec<&str> =
        [(cx > 0, "west"), (cx + ACROSS < cols, "east"), (cy > 0, "north"), (cy + DOWN < rows, "south")]
            .iter()
            .filter(|m| m.0)
            .map(|m| m.1)
            .collect();
    if !more.is_empty() {
        s += &format!("\nThe map goes on to the {}.", more.join(" and "));
    }
    s
}

/// A square and the way one is going there.
type Facing = (Cell, u8);

/// The cheapest corridor between two squares: short, with few corners, crossing others but never running along them.
fn route(
    (from, out): (Cell, u8),
    (to, into): (Cell, u8),
    wall: &HashSet<Cell>,
    paths: &HashMap<Cell, u8>,
    (wide, high): Cell,
) -> Option<Vec<Cell>> {
    let mut best: HashMap<Facing, (u32, Option<Facing>)> = HashMap::from([((from, out), (0, None))]);
    let mut heap = BinaryHeap::from([Reverse((0u32, from, out))]);
    while let Some(Reverse((cost, c, dir))) = heap.pop() {
        if c == to && (dir == into || c == from) {
            let mut v = vec![];
            let mut at = Some((c, dir));
            while let Some(s) = at {
                if v.last() != Some(&s.0) {
                    v.push(s.0);
                }
                at = best.get(&s).and_then(|b| b.1);
            }
            v.reverse();
            return Some(v);
        }
        if best.get(&(c, dir)).is_some_and(|b| b.0 < cost) {
            continue;
        }
        let mut steps: Vec<(Cell, u8, u32)> = vec![];
        for (side, dx, dy) in SIDES {
            let n = (c.0 + dx, c.1 + dy);
            let turn = if side == dir { 0 } else { 3 };
            if n.0 < 0 || n.1 < 0 || n.0 >= wide || n.1 >= high || wall.contains(&n) {
                continue;
            }
            let along = match paths.get(&n) {
                None => 0,
                Some(m) if m & side == 0 => 4,
                Some(_) => 9,
            };
            steps.push((n, side, 1 + turn + along));
        }
        if c == to {
            steps.push((c, into, 3));
        }
        for (n, d, by) in steps {
            let total = cost + by;
            if best.get(&(n, d)).is_none_or(|b| total < b.0) {
                best.insert((n, d), (total, Some((c, dir))));
                heap.push(Reverse((total, n, d)));
            }
        }
    }
    None
}

/// A name in a few short lines, cut only if it must be.
fn fold(name: &str, width: usize, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = vec![String::new()];
    for word in name.split_whitespace() {
        let last = lines.last_mut().expect("never empty");
        let used = last.chars().count();
        if used > 0 && used + 1 + word.chars().count() > width {
            lines.push(word.to_string());
        } else {
            if used > 0 {
                last.push(' ');
            }
            last.push_str(word);
        }
    }
    let lost = lines.len() > max;
    lines.truncate(max);
    if lost && lines.last().is_some_and(|l| matches!(l.as_str(), "of" | "the" | "and")) {
        lines.pop();
    }
    let n = lines.len();
    for (i, l) in lines.iter_mut().enumerate() {
        let long = l.chars().count() > width;
        if long || (lost && i + 1 == n) {
            let mut cut = l.chars().take(width - 1).collect::<String>();
            for small in [" of", " the", " and"] {
                cut = cut.trim_end().trim_end_matches(small).to_string();
            }
            *l = cut.trim_end_matches(|c: char| !c.is_alphanumeric()).to_string() + ".";
        }
    }
    lines
}
