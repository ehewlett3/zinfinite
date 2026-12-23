//! Describing the world: to the player in the program's own words, and to the models.

use crate::spec::clip;
use crate::store::{Shown, Turn};
use crate::tidy;
use crate::ui::Style;
use zi_core::tick::{cap_first, the};
use zi_core::*;

pub fn list(v: &[String]) -> String {
    match v {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
fn plural(name: &str) -> bool {
    let n = name.split(" of ").next().unwrap_or(name);
    const STUFF: [&str; 12] =
        ["oil", "water", "bread", "honey", "cheese", "string", "chalk", "toast", "money", "paper", "food", "sand"];
    let last = n.split_whitespace().next_back().unwrap_or("");
    STUFF.contains(&last) || n.ends_with('s') && !n.ends_with("ss") && !n.ends_with("us")
}
/// "Josse's button", "Excalibur" and "Letter Patent" go without an article; "Spring key" is a key.
fn named(name: &str) -> bool {
    let mut words = name.split_whitespace();
    let first = words.next().unwrap_or("");
    let last = words.next_back().unwrap_or(first);
    let own = first.ends_with("'s") || first.ends_with("s'") || first.ends_with("\u{2019}s");
    first.starts_with(char::is_uppercase) && (own || last.starts_with(char::is_uppercase))
}
pub fn a(name: &str) -> String {
    if let Some(rest) = name.strip_prefix("The ") {
        format!("the {rest}")
    } else if named(name) {
        name.into()
    } else if plural(name) {
        format!("some {name}")
    } else {
        magic::with_article(name)
    }
}

/// The crowd, when there is one. Streets empty at night.
fn folk(w: &World) -> Option<&str> {
    let r = w.here()?;
    let f = tidy::crowd(&r.folk);
    (!f.is_empty() && w.day_and_time().1 != "night").then_some(f)
}

/// The room as printed on arrival or by `look`. `full` is false for places seen before in brief mode.
pub fn room_text(w: &World, full: bool) -> Vec<Shown> {
    let Some(r) = w.here() else { return vec![] };
    let mut out = vec![];
    let mut say = |style, text: String| out.push(Shown { style, text });
    if let Some(realm) = w.realm() {
        return if w.lit() {
            written_room(w, r, full)
        } else {
            say(Style::Room, "Darkness".into());
            say(Style::Text, realm.dark.warning.clone());
            out
        };
    }
    if !w.lit() {
        say(Style::Room, "Darkness".into());
        say(Style::Text, "It is pitch dark. You can make out nothing but the ways your feet might find.".into());
        return out;
    }
    say(Style::Room, r.name.clone());
    if full {
        let mut d = tidy::described(w, r).trim().to_string();
        for c in lasting(w, r) {
            d.push(' ');
            d.push_str(&cap_first(c.trim()));
            if !d.ends_with(['.', '!', '?']) {
                d.push('.');
            }
        }
        // Whatever the description forgot to say about the ways out.
        let low = d.to_lowercase();
        let quiet: Vec<String> = r
            .exits
            .iter()
            .filter(|x| !low.contains(&x.label.to_lowercase()))
            .map(|x| match &x.to {
                // A road put in for the story's sake says where it goes.
                ExitTo::Stub { place, .. } if !place.is_empty() && x.hint.contains(place.as_str()) => {
                    format!("{} (to {place})", x.label)
                }
                _ => x.label.clone(),
            })
            .collect();
        if !quiet.is_empty() {
            // The others are in the description, and this must not read as if there were none.
            let also = if quiet.len() < r.exits.len() { "also " } else { "" };
            d.push_str(&format!(" You can {also}go {}.", list(&quiet)));
        }
        say(Style::Text, d);
    }
    let mut lines = vec![];
    for i in w.held_by(&Holder::Room(r.id.clone())).filter(|i| !i.scenery) {
        lines.push(lies(w, i));
    }
    for i in w.held_by(&Holder::Room(r.id.clone())).filter(|i| i.scenery && i.open) {
        let c = contents(w, i);
        if !c.is_empty() {
            lines.push(c.trim().into());
        }
    }
    if !lines.is_empty() {
        say(Style::Text, lines.join("\n"));
    }
    if let Some(f) = folk(w).filter(|_| full) {
        say(Style::Text, cap_first(f));
    }
    let people: Vec<String> = w.people_here().iter().map(|p| presence(w, p)).collect();
    if !people.is_empty() {
        say(Style::Text, people.join("\n"));
    }
    out
}
/// A place written in advance is told exactly as it was written, and so is what lies there.
fn written_room(w: &World, r: &Room, full: bool) -> Vec<Shown> {
    let mut out = vec![Shown { style: Style::Room, text: r.name.clone() }];
    if full {
        // A drawing may begin with spaces.
        let mut d = w.told(r).trim_end().trim_start_matches('\n').to_string();
        for c in &r.changes {
            d = format!("{d} {}", cap_first(c.trim()));
        }
        out.push(Shown { style: Style::Text, text: d });
    }
    let here = Holder::Room(r.id.clone());
    let mut lines: Vec<String> = w.held_by(&here).filter(|i| !i.scenery && !i.hidden).map(|i| lies(w, i)).collect();
    for c in w.held_by(&here).filter(|i| i.scenery && i.open && !i.hidden) {
        // What is still where it was first put says so itself.
        let inside = Holder::Item(c.id.clone());
        let (told, rest): (Vec<&Item>, Vec<&Item>) =
            w.held_by(&inside).filter(|i| !i.hidden && !i.scenery).partition(|i| !i.first.is_empty());
        lines.extend(told.iter().map(|i| lies(w, i)));
        if !rest.is_empty() {
            let v: Vec<String> = rest.iter().map(|i| a(&i.name)).collect();
            lines.push(format!("{} the {} you can see {}.", in_or_on(&c.name), c.name, list(&v)));
        }
    }
    lines.extend(w.people_here().iter().filter_map(|p| match &p.mind {
        _ if !p.shown.is_empty() && p.hp > 0 => Some(p.shown.clone()),
        // One with nothing to be shown by is in the description already.
        Some(m) if p.hp > 0 && !m.companion && p.form.is_none() => None,
        _ => Some(presence(w, p)),
    }));
    if !lines.is_empty() {
        out.push(Shown { style: Style::Text, text: lines.join("\n") });
    }
    out
}
/// How a thing lying in the room is told.
fn lies(w: &World, i: &Item) -> String {
    let own = if i.first.is_empty() { &i.lying } else { &i.first };
    if !own.is_empty() {
        return format!("{own}{}", contents(w, i));
    }
    let is = if plural(&i.name) { "are" } else { "is" };
    let lit = if i.light && i.lamp.is_some() && w.realm().is_some() { " (providing light)" } else { "" };
    format!("There {is} {}{lit} here.{}", a(&i.name), contents(w, i))
}
/// What has changed about a place for good.
fn lasting<'a>(w: &'a World, r: &'a Room) -> impl DoubleEndedIterator<Item = &'a String> {
    r.changes.iter().filter(|c| !tidy::passing(w, c))
}
fn contents(w: &World, i: &Item) -> String {
    if !i.container || !i.open {
        return String::new();
    }
    let v: Vec<String> =
        w.held_by(&Holder::Item(i.id.clone())).filter(|x| !x.hidden && !x.scenery).map(|x| a(&x.name)).collect();
    if v.is_empty() {
        String::new()
    } else {
        format!(" {} the {} you can see {}.", in_or_on(&i.name), i.name, list(&v))
    }
}
fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_lowercase().chain(c).collect()).unwrap_or_default()
}
/// What somebody can be seen doing, unless it was thought up for another place or other company.
fn doing<'a>(w: &World, p: &'a Actor) -> Option<&'a str> {
    let s = p.mind.as_ref()?.plan.first()?;
    let still = matches!(s.act, Act::Work | Act::Wait | Act::Guard | Act::Sleep);
    let shown = s.shown.to_lowercase();
    let afar = w.rooms.values().any(|r| p.room.as_ref() != Some(&r.id) && shown.contains(&r.name.to_lowercase()));
    (still && !s.shown.is_empty() && !afar && !tidy::passing(w, &s.shown)).then_some(s.shown.as_str())
}
fn presence(w: &World, p: &Actor) -> String {
    let n = cap_first(&the(&p.name));
    // Somebody who looks human isn't announced as anything else.
    let shape = p
        .form
        .as_ref()
        .filter(|f| f.species != "human")
        .map(|f| format!(", in the shape of {},", magic::with_article(&f.species)))
        .unwrap_or_default();
    let m = p.mind.as_ref();
    if p.hp <= 0 {
        return format!("{n}{shape} lies here, past fighting.");
    }
    if m.is_some_and(|m| m.stance == Stance::Hostile && !m.beaten) {
        return format!("{n}{shape} is here, and means you harm.");
    }
    // Notes for the storyteller say "the hero"; the screen says "you".
    let to_you = |s: String| {
        ["the hero", "the player"].iter().fold(s, |s, h| s.replace(&format!("{h}'s"), "your").replace(h, "you"))
    };
    let doing = doing(w, p).map(|s| to_you(lower_first(s.trim_end_matches('.'))));
    match doing {
        Some(d) => format!("{n}{shape} is here, {d}."),
        None if m.is_some_and(|m| m.companion) => format!("{n}{shape} is with you."),
        None => format!("{n}{shape} is here."),
    }
}

pub fn examine_item(w: &World, i: &Item) -> String {
    let mut s =
        if i.desc.is_empty() { format!("You see nothing special about the {}.", i.name) } else { i.desc.clone() };
    if !i.read.is_empty() {
        s = if i.desc.is_empty() { "There is writing on it.".into() } else { format!("{s} There is writing on it.") };
    }
    if let Some(l) = i.lamp.as_ref().filter(|_| i.portable) {
        s += match (i.light, l.flame) {
            (true, true) => " It is burning.",
            (true, false) => " It is on.",
            (false, true) => " It isn't lit.",
            (false, false) => " It is off.",
        };
    }
    if i.container {
        if i.open {
            let c = contents(w, i);
            s.push_str(if c.is_empty() { " It is empty." } else { &c });
        } else {
            s.push_str(if i.locked { " It is locked." } else { " It is closed." });
        }
    }
    s
}
pub fn examine_actor(w: &World, p: &Actor) -> String {
    let mut s = match &p.form {
        Some(f) if f.desc.is_empty() => format!("{} has the body of {}.", p.name, magic::with_article(&f.species)),
        Some(f) if f.species == "human" => tidy::looks(&f.desc),
        Some(f) => format!("{} You know it for {}.", f.desc, p.name),
        None => tidy::looks(&p.desc),
    };
    let held: Vec<String> = w.carried(&p.id).iter().map(|i| a(&i.name)).collect();
    if !held.is_empty() {
        s.push_str(&format!(
            " {} {} {}.",
            cap_first(p.they()),
            if p.they() == "they" { "have" } else { "has" },
            list(&held)
        ));
    }
    if p.hp < p.max_hp() {
        s.push_str(&format!(
            " {} {} {}.",
            cap_first(p.they()),
            if p.they() == "they" { "are" } else { "is" },
            p.health()
        ));
    }
    s
}

pub fn inventory(w: &World) -> String {
    let all = w.carried(PC);
    let mut s = String::new();
    let held: Vec<&&Item> = all.iter().filter(|i| !i.worn).collect();
    let worn: Vec<&&Item> = all.iter().filter(|i| i.worn).collect();
    if held.is_empty() {
        s.push_str(if w.pc().can(Cap::Grasp) { "You are empty-handed." } else { "You are carrying nothing." });
    } else {
        s.push_str("You are carrying:");
        for i in held {
            s.push_str(&format!(
                "\n  {}{}",
                a(&i.name),
                if i.open { contents(w, i).replace(" In the", ". In the") } else { String::new() }
            ));
        }
    }
    if !worn.is_empty() {
        s.push_str("\nYou are wearing:");
        for i in worn {
            s.push_str(&format!("\n  {}", a(&i.name)));
        }
    }
    s.push_str(&format!("\n({} of {} pounds)", w.load(PC), w.pc().capacity()));
    s
}

/// The Wizardry page.
pub fn sheet(w: &World) -> String {
    let p = w.pc();
    let b = p.body();
    let mut s = format!("{:<24}level {} {}\n", p.name.to_uppercase(), p.level, p.class);
    let line = |k: &str, v: String| if v.is_empty() { String::new() } else { format!("{k:<12}{v}\n") };
    s += &line("Gender", format!("{} ({})", p.gender, p.pronouns));
    s += &line(
        "Body",
        list(
            &[b.sex.clone(), b.age.clone(), b.species.clone()]
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>(),
        )
        .replace(" and ", ", "),
    );
    s += &line(
        "Size",
        format!("{}{}", b.size.name(), if b.build.is_empty() { String::new() } else { format!(", {}", b.build) }),
    );
    if p.form.is_some() {
        s += &line("Born", format!("{} {}", p.base.sex, p.base.species).trim().into());
        let left = b
            .until
            .map(|u| format!("for about {} more minutes", (u - w.clock).max(1)))
            .unwrap_or("until undone".into());
        s += &line("Changed", left);
        s += &line("Way back", b.way_back.clone());
    }
    s.push('\n');
    for st in Stat::ALL {
        let r = p.reckon(st);
        let why: Vec<String> = r.parts.iter().map(|(n, v)| format!("{n} {v:+}")).collect();
        let why = if why.is_empty() { String::new() } else { format!("   own {}, {}", r.own, why.join(", ")) };
        s += &format!("{:<12}{:>2}{why}\n", st.name(), r.total);
    }
    let (weapon, die) = w.weapon(p);
    s += &format!("\nHit points  {}/{}\n", p.hp, p.max_hp());
    if p.max_power() > 0 {
        s += &format!("Magic       {}/{}\n", p.power, p.max_power());
    }
    s += &format!("Armour      {}\nWeapon      {weapon} (1-{die})\n", w.armour(p));
    s += &format!("Experience  {} (next level at {})\n", p.xp, World::xp_for(p.level));
    s += &format!(
        "Can         {}\n",
        list(&b.caps.iter().filter(|c| p.can(**c)).map(|c| c.phrase().to_string()).collect::<Vec<_>>())
    );
    for c in &p.conditions {
        s += &format!(
            "Condition   {}{}\n",
            c.name,
            if c.desc.is_empty() { String::new() } else { format!(": {}", c.desc) }
        );
    }
    s.trim_end().into()
}
pub fn spells(w: &World) -> String {
    let p = w.pc();
    if p.spells.is_empty() {
        return "You know no magic.".into();
    }
    let mut s = format!("Magic power {} of {}.", p.power, p.max_power());
    for x in &p.spells {
        s += &format!("\n  {:<22} costs {}   {}", x.name, x.cost, x.desc);
        if let Some(why) = magic::cant_cast(p, x) {
            s += &format!("\n{:26}{why}", "");
        }
    }
    s + "\nTo use one: cast NAME, or cast NAME at SOMEBODY."
}
pub fn exits(w: &World) -> String {
    let Some(r) = w.here() else { return String::new() };
    let mut s = "Ways out:".to_string();
    for x in w.ways(r) {
        let known = match &x.to {
            ExitTo::Room { .. } => {
                w.leads(x).and_then(|id| w.rooms.get(id)).filter(|r| r.visited).map(|r| r.name.clone())
            }
            ExitTo::Stub { .. } => None,
        };
        let to = known.unwrap_or_else(|| if x.hint.is_empty() { "somewhere new".into() } else { x.hint.clone() });
        let shut =
            w.blocked(w.pc(), x).map(|b| format!(" ({})", b.trim_end_matches('.').to_lowercase())).unwrap_or_default();
        s += &format!("\n  {}{}{shut}", x.label, if to.is_empty() { String::new() } else { format!(": {to}") });
    }
    s
}
pub fn status(w: &World) -> (String, String) {
    let p = w.pc();
    let left = if w.lit() { w.here().map(|r| r.name.clone()).unwrap_or_default() } else { "Darkness".into() };
    let mp = if p.max_power() > 0 { format!("  MP {}/{}", p.power, p.max_power()) } else { String::new() };
    (left, format!("HP {}/{}{mp}  Score {}  Moves {}", p.hp, p.max_hp(), w.score, w.turn))
}

// ------------------------------------------------------------------ for the models

fn stat_line(p: &Actor) -> String {
    Stat::ALL.iter().map(|s| format!("{} {}", s.name(), p.stat(*s))).collect::<Vec<_>>().join(", ")
}
fn body_line(p: &Actor, secrets: bool) -> String {
    let b = p.body();
    let can: Vec<String> = b.caps.iter().filter(|c| p.can(**c)).map(|c| c.phrase().into()).collect();
    let was = p
        .form
        .as_ref()
        .filter(|f| secrets || p.id == PC || f.species != "human")
        .map(|_| format!(" NOT their own body (born {} {}).", p.base.sex, p.base.species))
        .unwrap_or_default();
    let cond: Vec<String> = p.conditions.iter().map(|c| format!("{} ({})", c.name, c.desc)).collect();
    let cond = if cond.is_empty() { String::new() } else { format!(" Conditions: {}.", cond.join("; ")) };
    format!(
        "body now: {} {}, {}, {}. {}{was} Can: {}.{cond}",
        b.sex,
        b.species,
        b.size.name(),
        b.build,
        b.desc,
        list(&can)
    )
}
fn item_line(i: &Item) -> String {
    let mut t = vec![];
    if !i.portable {
        t.push("fixed".to_string());
    } else {
        t.push(format!("{} lb, {}", i.weight, i.size.name()));
    }
    if i.container {
        t.push(
            if i.locked {
                "locked"
            } else if i.open {
                "open"
            } else {
                "closed"
            }
            .into(),
        );
    }
    for (on, s) in [(i.worn, "worn"), (i.light, "gives light")] {
        if on {
            t.push(s.into());
        }
    }
    if i.damage > 0 {
        t.push(format!("weapon d{}", i.damage));
    }
    if !i.owner.is_empty() {
        t.push(format!("belongs to {}", i.owner));
    }
    let inside = match &i.holder {
        Holder::Item(c) => format!(" (inside {c})"),
        _ => String::new(),
    };
    let mut desc = i.desc.clone();
    if !i.read.is_empty() {
        desc += &format!(" Written on it: {}", clip(&i.read, 200));
    }
    format!("[{}] {} ({}){inside}: {}", i.id, i.name, t.join(", "), desc.trim())
}

/// Things that stay put for a whole game, so the service can cache them.
pub fn outline(w: &World) -> String {
    let o = &w.outline;
    let mut s =
        format!("\nTHIS ADVENTURE\nPremise: {}\nGoal: {}\nTone: {}\nThe world's rules:\n", o.premise, o.goal, o.tone);
    for r in &o.rules {
        s += &format!("- {r}\n");
    }
    s
}
/// The world's rules that name what the player is doing here. Among eight long rules a model overlooks the one that
/// matters: a player ate three times from a table that turns whoever eats there into a giant, and nothing happened.
pub fn laws(w: &World, input: &str) -> Vec<String> {
    const DULL: [&str; 14] =
        ["the", "and", "for", "you", "your", "with", "from", "into", "that", "this", "her", "his", "them", "who"];
    let stems = |s: &str| -> std::collections::BTreeSet<String> {
        s.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 2 && !DULL.contains(w))
            .map(|w| {
                let cut = |e: &str, n: usize| w.strip_suffix(e).filter(|s| s.len() >= n);
                cut("ing", 3).or(cut("s", 3)).or(cut("ed", 3)).unwrap_or(w).trim_end_matches('e').to_string()
            })
            .collect()
    };
    let does = stems(input);
    let place = w.here().map(|r| stems(&r.name)).unwrap_or_default();
    let mut found: Vec<(usize, String)> = vec![];
    for clause in w.outline.rules.iter().flat_map(|r| r.split([';', '\n'])).flat_map(|c| c.split(". ")) {
        let c = stems(clause);
        let hits = does.intersection(&c).count();
        let all = c.iter().filter(|x| does.contains(*x) || place.contains(*x)).count();
        if hits > 0 && all > 1 {
            found.push((all, clause.trim().trim_end_matches('.').to_string()));
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().take(3).map(|f| f.1).collect()
}
/// The rules of a written world that bear on this place, for the referee.
pub fn workings(w: &World) -> String {
    let Some(r) = w.realm() else { return String::new() };
    let mut s = String::from("\nTHE WORKINGS (secret from the player)\n");
    for n in [r.notes.get(""), r.notes.get(&w.here_id())].into_iter().flatten().filter(|n| !n.trim().is_empty()) {
        s += &format!("{}\n", n.trim());
    }
    for (x, can) in w.workings() {
        let ways: Vec<String> = x.says.iter().take(4).map(|p| words(w, p)).collect();
        let now = if can { "" } else { " (not now)" };
        let what = if !x.text.is_empty() { clip(&x.text, 160) } else { x.then.join("; ") };
        s += &format!("- [{}]{now} {} -> {what}", x.id, ways.join(" / "));
        if !x.note.is_empty() {
            s += &format!(" ({})", x.note);
        }
        s.push('\n');
    }
    for i in w.held_by(&Holder::Room(w.here_id())).filter(|i| i.hidden) {
        s += &format!("Hidden here, and to be found only by a rule: {}\n", i.name);
    }
    s
}
/// A rule's pattern as somebody would say it.
fn words(w: &World, pattern: &str) -> String {
    let named = |p: &str| {
        let first = p.trim_start_matches('?').split('|').next().unwrap_or("");
        if !first.starts_with(|c: char| c.is_ascii_uppercase()) {
            return if first == "*" { "...".into() } else { first.to_string() };
        }
        let id = w.realm().map(|r| r.id(first)).unwrap_or_default();
        let item = w.items.get(&id).map(|i| the(&i.name));
        item.or_else(|| w.actors.get(&id).map(|a| the(&a.name))).unwrap_or_default()
    };
    pattern.split_whitespace().map(named).collect::<Vec<_>>().join(" ")
}
pub fn milestones(w: &World) -> String {
    let mut s = String::new();
    if w.realm().is_some() {
        return s;
    }
    if !w.unplaced().is_empty() {
        s += "KEY PLACES not yet reached (the player can set out for one by name: use move, with to: its name)\n";
        for p in w.unplaced() {
            s += &format!("- {}: {}\n", p.name, clip(&p.desc, 140));
        }
    }
    s += "MILESTONES (secret from the player)\n";
    for m in &w.outline.milestones {
        if m.done {
            s += &format!("[{}] DONE {}\n", m.id, m.title);
        } else if let Some(why) = w.too_soon(m).filter(|_| w.outline.milestones.first().is_some_and(|f| f.id != m.id)) {
            s += &format!("[{}] {} | not yet: {why}\n", m.id, m.title);
        } else if w.outline.milestones.last().is_some_and(|l| l.id == m.id) && w.ready_to_end() {
            s += &format!(
                "[{}] {} | done when: {}\nTHIS IS THE FINALE. Everything before it is done. Any decisive act of the \
                 player's toward the goal or one of the endings should bring it about NOW, with this milestone's op; \
                 people help rather than ask for more. Getting there is not doing it: leave the deed itself to the player. If the player seems unsure, let somebody say plainly what \
                 last thing is wanted.\n",
                m.id, m.title, m.when
            );
        } else {
            let how: Vec<&str> = m.routes.iter().filter(|r| w.route_open(r)).map(|r| r.how.as_str()).collect();
            s += &format!("[{}] {} | done when: {} | ways: {}\n", m.id, m.title, m.when, how.join(" / "));
        }
    }
    s
}

/// `secrets` is true for the referee and false for the narrator.
pub fn scene(w: &World, secrets: bool) -> String {
    let (day, time) = w.day_and_time();
    let mut s = format!("NOW: day {day}, {time}.\n");
    let p = w.pc();
    s += &format!(
        "THE PLAYER [pc]: {}, {}, {} ({}). {} {}\n  {}\n  {}. Level {}, {} ({}/{} HP).\n",
        p.name,
        p.gender,
        p.class,
        p.pronouns,
        p.desc,
        p.background,
        body_line(p, secrets),
        stat_line(p),
        p.level,
        p.health(),
        p.hp,
        p.max_hp()
    );
    if !p.spells.is_empty() {
        let v: Vec<String> = p.spells.iter().map(|x| format!("{} (cost {}): {}", x.name, x.cost, x.desc)).collect();
        s += &format!("  Spells, with {} power left: {}\n", p.power, v.join("; "));
    }
    for i in w.carried(PC) {
        s += &format!("  carries {}\n", item_line(i));
    }
    let Some(r) = w.here() else { return s };
    s += &format!(
        "PLACE [{}] {}{}: {}\n",
        r.id,
        r.name,
        if w.lit() { "" } else { " (pitch dark: they can't see)" },
        tidy::described(w, r)
    );
    for c in lasting(w, r) {
        s += &format!("  changed: {c}\n");
    }
    if let Some(f) = folk(w) {
        s += &format!("  also about, nobody in particular yet: {f}\n");
    }
    for x in &r.exits {
        if !secrets && !w.holds(&x.secret) {
            continue;
        }
        let to = match &x.to {
            ExitTo::Room { id } => w.rooms.get(id).map(|r| format!("[{id}] {}", r.name)).unwrap_or_default(),
            ExitTo::Stub { hint, place } if place.is_empty() => format!("unexplored: {hint}"),
            ExitTo::Stub { hint, place } => format!("{place}, not yet seen: {hint}"),
        };
        s += &format!("  way {:?} to {to}", x.label);
        if !x.when.is_empty() && x.or.is_empty() {
            let open = w.holds(&x.when) && w.holds(&x.secret);
            s += if open { " (open)" } else { " (CLOSED to the player as things stand)" };
        }
        if let Some(b) = &x.barrier {
            s += &format!(", {} {}", b.desc, if b.open { "(open)" } else { "(SHUT)" });
            if secrets && !b.key.is_empty() {
                s += &format!(", opened by {}", b.key);
            }
        }
        if let Some(n) = x.needs {
            s += &format!(", needs a body that can {}", n.phrase());
        }
        if let Some(m) = x.max_size {
            s += &format!(", fits nothing bigger than {}", m.name());
        }
        s.push('\n');
    }
    for i in w.reachable().iter().filter(|i| w.carrier_of(&i.id).is_none()) {
        s += &format!("  thing {}\n", item_line(i));
    }
    for a in w.people_here() {
        let m = a.mind.clone().unwrap_or_default();
        s += &format!(
            "PERSON [{}] {} ({}): {} {}. {} Manner: {}. {:?}, feeling toward the player {:+}, {}.\n  {}\n",
            a.id,
            a.name,
            a.pronouns,
            a.desc,
            a.class,
            m.personality,
            m.manner,
            m.stance,
            m.feeling,
            a.health(),
            body_line(a, secrets)
        );
        if p.form.is_some() {
            let knows = m.knows_forms.contains(&p.body().species);
            s += &format!("  {} recognise the player in this body.\n", if knows { "DOES" } else { "does NOT" });
        }
        if let Some(d) = doing(w, a) {
            s += &format!("  doing: {d}\n");
        }
        if m.companion {
            s += "  travels with the player by choice\n";
        }
        if secrets {
            s += &format!("  {}\n  wants: {} Now: {}\n", stat_line(a), m.motive, m.goal);
            for k in m.knows.iter().rev().take(8) {
                s += &format!("  knows: {k}\n");
            }
            for k in &m.secrets {
                s += &format!("  HIDES: {k}\n");
            }
            for x in &a.spells {
                s += &format!("  can cast {}: {}\n", x.name, x.desc);
            }
            for i in w.carried(&a.id) {
                s += &format!("  carries {}\n", item_line(i));
            }
        }
    }
    s
}
/// Everyone and everywhere else, briefly.
pub fn elsewhere(w: &World) -> String {
    let here = w.here_id();
    let mut s = String::from("ELSEWHERE\n");
    for r in w.rooms.values().filter(|r| r.visited && r.id != here) {
        s += &format!("room [{}] {}\n", r.id, r.name);
    }
    for a in w.actors.values().filter(|a| a.id != PC && a.room.as_ref() != Some(&here)) {
        let at = a.room.as_ref().and_then(|r| w.rooms.get(r)).map(|r| r.name.as_str()).unwrap_or("away");
        s += &format!("person [{}] {}, {} at {at}\n", a.id, a.name, if a.dead { "dead," } else { "" });
    }
    s
}
/// The last few turns as the player saw them.
pub fn recent(turns: &[Turn], n: usize, chars: usize) -> String {
    let mut s = String::from("RECENTLY ON THE PLAYER'S SCREEN\n");
    for t in turns.iter().rev().take(n).rev() {
        if !t.input.is_empty() {
            s += &format!("> {}\n", t.input);
        }
        for b in t.shown.iter().filter(|b| matches!(b.style, Style::Text | Style::Room)) {
            s += &crate::spec::clip(&b.text, chars);
            s.push('\n');
        }
    }
    s
}
/// What a picture of this place should show, as notes for whoever words it for the painter ([`crate::pictures`]).
/// Only what the player can see. The same notes mean the same picture.
pub fn picture_notes(w: &World) -> String {
    let Some(r) = w.here() else { return String::new() };
    if !w.lit() {
        return "PLACE: almost total darkness, a few dim edges of a room".into();
    }
    let changed: Vec<&str> = lasting(w, r).rev().take(3).map(String::as_str).collect();
    let mut s = format!("PLACE: {} {}\nTIME: {}\n", r.look, tidy::described(w, r), w.day_and_time().1);
    if !changed.is_empty() {
        s += &format!("CHANGED: {}\n", changed.join(" "));
    }
    let floor = Holder::Room(r.id.clone());
    let lying: Vec<&str> = w.held_by(&floor).filter(|i| !i.scenery).take(4).map(|i| i.name.as_str()).collect();
    if !lying.is_empty() {
        s += &format!("LYING THERE: {}\n", lying.join(", "));
    }
    let who: Vec<String> = w.people_here().iter().take(3).map(|a| tidy::figure(a)).collect();
    if who.is_empty() {
        return s + "PEOPLE AND LARGE ANIMALS: none\n";
    }
    s + &format!("PEOPLE AND LARGE ANIMALS: {}\n- {}\n", who.len(), who.join("\n- "))
}
pub fn in_style(w: &World, scene: &str) -> String {
    // Older worlds have this in their style, and the painter plants birches everywhere.
    let style = w.outline.art_style.replace("pale birch", "pale cream").replace(" woodland", "");
    format!("{scene} Painted as: {style} The picture fills the whole frame, without lettering.")
}

/// Things lie on a table and in a sack.
fn in_or_on(name: &str) -> &'static str {
    const FLAT: [&str; 13] = [
        "table",
        "bench",
        "workbench",
        "desk",
        "stand",
        "altar",
        "pedestal",
        "shelf",
        "tray",
        "mat",
        "counter",
        "bed",
        "pentagram",
    ];
    if FLAT.iter().any(|f| name.split(' ').any(|w| w == *f)) { "On" } else { "In" }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capital_letter_does_not_make_a_name() {
        assert_eq!(a("Spring key"), "a Spring key");
        assert_eq!(a("Josse's button"), "Josse's button");
        assert_eq!(a("Excalibur"), "Excalibur");
        assert_eq!(a("spare oil"), "some spare oil");
    }
    #[test]
    fn the_rule_that_matters_is_put_before_the_referee() {
        let mut w = World::default();
        w.outline.rules = vec![
            "Drinking from the Copper Spring gives the shape of the last creature that drank there; eating from the \
             Long Table without leaving something makes you tall as the oaks."
                .into(),
            "A loan ends when it is given back.".into(),
        ];
        let r = Room { id: "r1".into(), name: "Long Table".into(), ..Room::default() };
        w.apply(&Event::RoomAdded { room: Box::new(r) });
        let pc = Actor { id: PC.into(), name: "Jack".into(), room: Some("r1".into()), ..Actor::default() };
        w.apply(&Event::ActorAdded { actor: Box::new(pc) });
        let found = laws(&w, "eat a pear");
        assert!(found.len() == 1 && found[0].contains("tall as the oaks"), "{found:?}");
        assert!(laws(&w, "look at the sky").is_empty());
    }
}
