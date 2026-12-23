//! A hand-made six-room world, played without any AI.

use std::collections::BTreeMap;
use zi_core::combat::{exchange, fit_to_player, forecast};
use zi_core::dice::*;
use zi_core::magic::{cant_cast, cast, reshape};
use zi_core::parse::{Fast, parse};
use zi_core::tick::tick;
use zi_core::world::opposite;
use zi_core::*;

fn room(id: &str, exits: &[(&str, &str)]) -> Event {
    Event::RoomAdded {
        room: Box::new(Room {
            id: id.into(),
            name: format!("Room {id}"),
            exits: exits
                .iter()
                .map(|(l, to)| Exit {
                    label: l.to_string(),
                    to: ExitTo::Room { id: to.to_string() },
                    barrier: None,
                    needs: None,
                    max_size: None,
                    hint: String::new(),
                })
                .collect(),
            visited: true,
            ..Room::default()
        }),
    }
}
fn person(id: &str, name: &str, at: &str) -> Actor {
    let mut a = Actor {
        id: id.into(),
        name: name.into(),
        level: 1,
        base: Form::human("female", "adult", "slight"),
        room: Some(at.into()),
        mind: (id != PC).then(Mind::default),
        ..Actor::default()
    };
    a.hp = a.max_hp();
    a
}
fn fox() -> Form {
    Form {
        species: "red fox".into(),
        size: Size::Small,
        caps: vec![Cap::Walk, Cap::Squeeze, Cap::SeeInDark],
        mods: BTreeMap::from([(Stat::Strength, -5), (Stat::Agility, 4)]),
        natural_weapon: Some(("teeth".into(), 4)),
        ..Form::default()
    }
}
fn spell(name: &str, kind: SpellKind) -> Spell {
    Spell { name: name.into(), kind, cost: 2, die: 6, ..Spell::default() }
}
fn events() -> Vec<Event> {
    let item =
        |id: &str, name: &str, holder: Holder| Item { id: id.into(), name: name.into(), holder, ..Item::default() };
    let mut mage = person("n21", "Osric", "r2");
    mage.spells = vec![
        Spell { form: Some(fox()), minutes: 60, ..spell("Vulpine Jest", SpellKind::Transform) },
        spell("Ember", SpellKind::Harm),
    ];
    mage.power = mage.max_power();
    let mut pc = person(PC, "Wren", "r1");
    pc.spells = vec![
        spell("Ember", SpellKind::Harm),
        Spell { form: Some(fox()), kind_to_target: true, minutes: 30, ..spell("Fox Coat", SpellKind::Transform) },
        Spell { form: Some(fox()), ..spell("Fox Curse", SpellKind::Transform) },
        spell("Unmake", SpellKind::Dispel),
    ];
    pc.power = pc.max_power();
    vec![
        room("r1", &[("north", "r2"), ("east", "r3")]),
        room("r2", &[("south", "r1"), ("up", "r4")]),
        room("r3", &[("west", "r1"), ("through the hedge", "r5")]),
        room("r4", &[("down", "r2")]),
        room("r5", &[("back through the hedge", "r3"), ("down", "r6")]),
        room("r6", &[("up", "r5")]),
        Event::ItemAdded { item: Box::new(item("i10", "tin lamp", Holder::Room("r1".into()))) },
        Event::ItemAdded {
            item: Box::new(Item { damage: 8, weight: 4, ..item("i11", "old sword", Holder::Actor(PC.into())) }),
        },
        Event::ItemAdded {
            item: Box::new(Item { container: true, ..item("i12", "leather bag", Holder::Room("r1".into())) }),
        },
        Event::ItemAdded {
            item: Box::new(Item {
                portable: false,
                weight: 300,
                ..item("i13", "iron anvil", Holder::Room("r1".into()))
            }),
        },
        Event::ItemAdded {
            item: Box::new(Item {
                slot: "body".into(),
                worn: true,
                ..item("i14", "green coat", Holder::Actor(PC.into()))
            }),
        },
        Event::ActorAdded { actor: Box::new(pc) },
        Event::ActorAdded { actor: Box::new(person("n20", "Mara Venn", "r3")) },
        Event::ActorAdded { actor: Box::new(mage) },
    ]
}
fn world() -> World {
    World::project(&events())
}
fn run(w: &mut World, ev: &[Event]) {
    ev.iter().for_each(|e| w.apply(e));
}

#[test]
fn the_simple_parser_answers_only_when_sure() {
    let w = world();
    assert_eq!(parse(&w, "n"), Some(Fast::Go { exit: 0 }));
    assert_eq!(parse(&w, "go east"), Some(Fast::Go { exit: 1 }));
    assert_eq!(parse(&w, "sw"), Some(Fast::NoWay { dir: "southwest".into() }));
    assert_eq!(parse(&w, "take the lamp"), Some(Fast::Take("i10".into())));
    assert_eq!(parse(&w, "take off coat"), Some(Fast::Remove("i14".into())));
    assert_eq!(parse(&w, "x anvil"), Some(Fast::ExamineItem("i13".into())));
    assert_eq!(parse(&w, "cast fox coat"), Some(Fast::Cast(1, PC.into())));
    assert_eq!(parse(&w, "cast unmake on myself"), Some(Fast::Cast(3, PC.into())));
    for ask in [
        "take lamp and run",
        "hit the anvil with my sword",
        "why is the lamp here?",
        "go away",
        "take sword",
        "ask mara about bells",
        "cast ember on the moon",
    ] {
        assert_eq!(parse(&w, ask), None, "{ask}");
    }
}

#[test]
fn weight_and_hands_decide_what_can_be_carried() {
    let mut w = world();
    assert!(w.cant_take(w.pc(), &w.items["i13"]).is_some());
    assert!(w.cant_take(w.pc(), &w.items["i10"]).is_none());
    let (_, ev) = reshape(&w, w.pc(), Some(fox()));
    run(&mut w, &ev);
    assert_eq!(w.items["i11"].holder, Holder::Actor(PC.into()), "the sword is still in its teeth");
    assert!(w.cant_take(w.pc(), &w.items["i10"]).is_some(), "so there is no room for a lamp");
    run(&mut w, &[Event::ItemMoved { item: "i11".into(), to: Holder::Room("r1".into()) }]);
    assert!(w.cant_take(w.pc(), &w.items["i10"]).is_none(), "until it lets go");
}

#[test]
fn a_new_body_changes_what_you_can_do_and_carry() {
    let mut w = world();
    let before = w.clone();
    let (text, ev) = reshape(&w, w.pc(), Some(fox()));
    run(&mut w, &ev);
    assert!(text.starts_with("You change into a red fox."), "{text}");
    assert!(!w.pc().can(Cap::Speak) && !w.pc().can(Cap::Grasp) && w.pc().can(Cap::Squeeze));
    assert_eq!(w.pc().stat(Stat::Agility), 14);
    assert_eq!(w.weapon(w.pc()).0, "teeth");
    assert_eq!(w.items["i14"].holder, Holder::Room("r1".into()), "the coat fell off");
    assert!(cant_cast(w.pc(), &w.pc().spells[0]).is_some(), "no voice, no words of power");
    let (_, ev) = reshape(&w, w.pc(), None);
    run(&mut w, &ev);
    assert_eq!(w.pc().stats, before.pc().stats);
    assert_eq!(w.pc().body(), before.pc().body());
    assert_eq!(w.pc().hp, before.pc().hp);
}

#[test]
fn a_body_can_change_stats_out_of_all_recognition() {
    let form = |species: &str, size, st, ag, vit| Form {
        species: species.into(),
        size,
        caps: vec![Cap::Walk, Cap::Grasp, Cap::Speak],
        sets: BTreeMap::from([(Stat::Strength, st), (Stat::Agility, ag), (Stat::Vitality, vit)]),
        ..Form::default()
    };
    // The same rules for the player and for anybody else.
    for id in [PC, "n20"] {
        let mut w = world();
        let own = w.actors[id].clone();
        let become_ = |w: &mut World, f: Option<Form>| {
            let (_, ev) = reshape(w, &w.actors[id], f);
            run(w, &ev);
            let a = w.actors[id].clone();
            (a.stat(Stat::Strength), a.stat(Stat::Agility), a.stat(Stat::Iq), a.max_hp(), a.capacity())
        };
        let giant = become_(&mut w, Some(form("stone giant", Size::Huge, 28, 4, 24)));
        assert_eq!((giant.0, giant.1, giant.2), (28, 4, 10), "the mind stays the person's own");
        let mouse = become_(&mut w, Some(form("mouse", Size::Tiny, 1, 18, 4)));
        assert_eq!((mouse.0, mouse.1), (1, 18), "one body replaces another; they don't add up");
        assert!(giant.3 > mouse.3 * 8, "{} against {}", giant.3, mouse.3);
        assert!(giant.4 > 500 && mouse.4 == 0);
        assert!(w.actors[id].hp >= 1, "a wounded giant is not a dead mouse");
        become_(&mut w, None);
        assert_eq!(w.actors[id].stats, own.stats);
        assert_eq!((w.actors[id].hp, w.actors[id].max_hp()), (own.hp, own.max_hp()));
    }
    // And it decides fights.
    let mut w = world();
    let brute = |w: &World| forecast(w, &[&w.actors["n20"]], 500);
    let fair = brute(&w);
    let (_, ev) = reshape(&w, w.pc(), Some(form("mouse", Size::Tiny, 1, 18, 4)));
    run(&mut w, &ev);
    let as_mouse = brute(&w);
    let (_, ev) = reshape(&w, w.pc(), Some(form("stone giant", Size::Huge, 28, 4, 24)));
    run(&mut w, &ev);
    let as_giant = brute(&w);
    assert!(as_mouse > fair + 20 && as_giant < 5, "mouse {as_mouse}, self {fair}, giant {as_giant}");
}

#[test]
fn spells_change_self_and_others_and_wear_off() {
    let start = world();
    let (mut own, mut other, mut back) = (0, 0, 0);
    for seed in 0..400 {
        let mut w = start.clone();
        run(&mut w, &[Event::ActorMoved { actor: "n20".into(), room: "r1".into() }]);
        let c = cast(&w, &mut Rng::new(seed), PC, 1, PC, &[]).unwrap();
        let mut a = w.clone();
        run(&mut a, &c.events);
        if a.pc().body().species == "red fox" {
            own += 1;
            run(&mut a, &[Event::TimePassed { minutes: 90 }]);
            let t = tick(&a, &mut Rng::new(1), &[]);
            run(&mut a, &t.events);
            assert_eq!(a.pc().body().species, "human", "it wears off");
        }
        let c = cast(&w, &mut Rng::new(seed), PC, 2, "n20", &[]).unwrap();
        run(&mut w, &c.events);
        assert!(w.pc().power < start.pc().power);
        other += (w.actors["n20"].body().species == "red fox") as i32;
        back += (w.pc().body().species == "red fox") as i32;
    }
    assert!(own > 300, "changing yourself is usually easy: {own}");
    assert!((150..280).contains(&other), "others resist: {other}");
    assert!(back > 5, "and sometimes it rebounds: {back}");
}

#[test]
fn an_enemy_mage_can_transform_you() {
    let mut w = world();
    run(
        &mut w,
        &[
            Event::ActorMoved { actor: PC.into(), room: "r2".into() },
            Event::StanceSet { actor: "n21".into(), stance: Stance::Hostile },
        ],
    );
    let mut turned = 0;
    for seed in 0..200 {
        let mut a = w.clone();
        let mut rng = Rng::new(seed);
        for _ in 0..4 {
            let t = tick(&a, &mut rng, &[]);
            run(&mut a, &t.events);
        }
        turned += a.pc().form.is_some() as i32;
    }
    assert!((60..190).contains(&turned), "{turned}");
}

#[test]
fn people_walk_real_routes_and_carry_real_things() {
    let mut w = world();
    let step = |act, target: &str, to: &str| Step {
        act,
        target: target.into(),
        to: to.into(),
        turns: 1,
        shown: String::new(),
    };
    run(
        &mut w,
        &[Event::PlanSet {
            actor: "n20".into(),
            goal: "return the lamp".into(),
            plan: vec![step(Act::Fetch, "i10", ""), step(Act::Give, "i10", "n21"), step(Act::Go, "r4", "")],
            turn: 0,
        }],
    );
    let mut seen = vec![];
    for i in 0..8 {
        let t = tick(&w, &mut Rng::new(i), &[]);
        run(&mut w, &t.events);
        seen.extend(t.seen);
    }
    assert_eq!(w.items["i10"].holder, Holder::Actor("n21".into()));
    assert_eq!(w.actors["n20"].room.as_deref(), Some("r4"));
    assert!(seen.contains(&"Mara Venn arrives from the east.".to_string()), "{seen:?}");
    assert!(seen.contains(&"Mara Venn picks up the tin lamp.".to_string()), "{seen:?}");
    assert!(seen.contains(&"Mara Venn leaves north.".to_string()), "{seen:?}");
}

#[test]
fn dice_match_the_published_odds_and_repeat_after_undo() {
    assert_eq!([14, 19, 24, 28, 32].map(chance), [81, 62, 38, 23, 11]);
    let r = |t, s: &str| Rng::keyed(7, t, s).two_d20();
    assert_eq!(r(3, "climb the wall"), r(3, "  Climb  the WALL"));
    assert!((0..20).any(|t| r(t, "climb") != r(t + 1, "climb")));
    let f: Vec<_> = (0..9).map(|i| (format!("{i}"), 9)).collect();
    assert_eq!(trim_factors(&f).iter().map(|f| f.1).sum::<i32>(), 8);
}

#[test]
fn encounters_are_cut_down_to_size() {
    let w = world();
    let mut ogre = person("n99", "ogre", "r1");
    ogre.level = 9;
    ogre.base.size = Size::Huge;
    ogre.base.natural_weapon = Some(("fists".into(), 12));
    ogre.stats.insert(Stat::Strength, 22);
    ogre.spells = vec![Spell { die: 14, ..spell("Doom", SpellKind::Harm) }];
    assert!(forecast(&w, &[&ogre], 1000) > 90);
    let fair = fit_to_player(&w, ogre, false, "normal");
    let odds = forecast(&w, &[&fair], 1000);
    assert!(odds <= 27, "{odds}");
}

/// Thousands of random events and turns: nothing is duplicated, nobody is stranded, and
/// replaying the events gives exactly the same world.
#[test]
fn random_play_never_corrupts_the_world() {
    for seed in 0..60u64 {
        let mut rng = Rng::new(seed);
        let mut log = events();
        let mut w = World::project(&log);
        let count = w.items.len();
        for _ in 0..150 {
            let items: Vec<Id> = w.items.keys().cloned().collect();
            let actors: Vec<Id> = w.actors.keys().cloned().collect();
            let i = items[rng.draw() as usize % items.len()].clone();
            let j = items[rng.draw() as usize % items.len()].clone();
            let a = actors[rng.draw() as usize % actors.len()].clone();
            let r = format!("r{}", rng.die(7)); // r7 doesn't exist
            let mut ev = match rng.die(9) {
                1 => vec![Event::ItemMoved { item: i, to: Holder::Item(j) }],
                2 => vec![Event::ItemMoved { item: i, to: Holder::Actor(a) }],
                3 => vec![Event::ItemMoved { item: i, to: Holder::Room(r) }]
                    .into_iter()
                    .filter(|_| w.rooms.contains_key("r7"))
                    .collect(),
                4 => vec![Event::ActorMoved { actor: a, room: r }],
                5 => reshape(&w, &w.actors[&a], Some(fox())).1,
                6 => reshape(&w, &w.actors[&a], None).1,
                7 => exchange(&w, &mut rng, PC, "n20", &[]).map(|x| x.1).unwrap_or_default(),
                8 => vec![Event::HpChanged { actor: a, by: rng.die(40) - 20 }, Event::TimePassed { minutes: 10 }],
                _ => cast(&w, &mut rng, "n21", 0, &a, &[]).map(|c| c.events).unwrap_or_default(),
            };
            ev.push(Event::TurnTaken);
            run(&mut w, &ev);
            log.extend(ev);
            let t = tick(&w, &mut rng, &[]);
            run(&mut w, &t.events);
            log.extend(t.events);
            assert_eq!(w.items.len(), count);
            for i in w.items.values() {
                assert!(w.room_of(&i.id).is_some(), "{} is nowhere: {:?}", i.name, i.holder);
            }
            for a in w.actors.values() {
                assert!(w.rooms.contains_key(a.room.as_ref().unwrap()));
                assert!((0..=a.max_hp()).contains(&a.hp), "{} {}/{}", a.name, a.hp, a.max_hp());
            }
        }
        assert_eq!(World::project(&log), w);
        let json = serde_json::to_string(&log).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Event>>(&json).unwrap(), log);
    }
}

#[test]
fn every_way_has_a_way_back() {
    for (l, _, b) in zi_core::world::DIRECTIONS {
        assert_eq!(opposite(b), Some(l));
    }
}

/// A ride north, a hollow west of it, and a far bank three rooms east: the wood of the first real game.
#[test]
fn far_places_are_not_next_door() {
    let mut w = World::default();
    let stub = |label: &str, place: &str| Exit {
        label: label.into(),
        to: ExitTo::Stub { hint: String::new(), place: place.into() },
        barrier: None,
        needs: None,
        max_size: None,
        hint: String::new(),
    };
    for (id, exits) in [
        ("r1", vec![("north", "r2"), ("west", "r3")]),
        ("r2", vec![("south", "r1"), ("east", "r4"), ("north", "r7")]),
        ("r3", vec![("east", "r1")]),
        ("r4", vec![("west", "r2"), ("east", "r5")]),
        ("r5", vec![("west", "r4"), ("east", "r6")]),
        ("r6", vec![("west", "r5")]),
        ("r7", vec![("south", "r2")]),
    ] {
        w.apply(&room(id, &exits));
    }
    w.apply(&Event::ExitSet { room: "r3".into(), exit: stub("north", "Bough-Beds") });
    let far = map::Bearings::beyond(&w, &[], "r5", "east");
    assert!(!far.allows("north", "Bough-Beds"), "{far:?}");
    assert!(!far.allows("east", "r7"), "{far:?}");
    assert!(far.allows("north", "Somewhere unheard of"));
    let chart = [["r1", "south", "Linnet Cross"].map(String::from)];
    assert!(far.allows("east", "Linnet Cross"), "nobody has said where it is");
    assert!(!map::Bearings::beyond(&w, &chart, "r5", "east").allows("east", "Linnet Cross"));
    let table = map::Bearings::of(&w, "r7", "west");
    assert!(table.allows("west", "Bough-Beds"), "{table:?}");
    // A claim is no evidence for itself.
    w.apply(&Event::ExitSet { room: "r6".into(), exit: stub("north", "Bough-Beds") });
    assert!(!map::Bearings::of(&w, "r6", "north").allows("north", "Bough-Beds"));
}

#[test]
fn the_map_shows_what_was_seen_and_nothing_else() {
    let mut w = world();
    let here = w.here_id();
    for r in w.rooms.values_mut() {
        r.visited = r.id == here;
    }
    let m = map::survey(&w);
    assert_eq!(m.rooms.len(), 1);
    assert!(m.links.is_empty() && !m.ways.is_empty(), "{m:?}");
    let ids: Vec<Id> = w.rooms.keys().cloned().collect();
    for room in ids {
        w.apply(&Event::Visited { room });
    }
    let m = map::survey(&w);
    assert_eq!(m.rooms.len(), w.rooms.len());
    let cells: std::collections::HashSet<_> = m.rooms.iter().map(|r| (r.x, r.y)).collect();
    assert_eq!(cells.len(), m.rooms.len(), "no two rooms on one spot");
    for l in &m.links {
        let (a, b) = (&m.rooms[l.a], &m.rooms[l.b]);
        if l.out == "north" {
            assert!(b.y < a.y, "{m:?}");
        }
        if l.out == "east" {
            assert!(b.x > a.x, "{m:?}");
        }
    }
    let t = map::draw(&m);
    assert!(t.lines().all(|l| l.chars().count() <= 78), "{t}");
    assert!(t.contains('╔'), "{t}");
}

#[test]
fn going_up_to_somebody_is_not_going_away() {
    let mut w = World::default();
    w.apply(&room("r1", &[("north", "r2")]));
    w.apply(&room("r2", &[("south", "r1")]));
    let heron = Form { species: "grey heron".into(), ..Form::default() };
    for (id, name, base) in [(PC, "Jack", Form::human("", "", "")), ("n1", "Josse Adair", heron)] {
        let room = Some("r1".to_string());
        let a = Actor { id: id.into(), name: name.into(), base, room, ..Actor::default() };
        w.apply(&Event::ActorAdded { actor: Box::new(a) });
    }
    let near = |s: &str| parse::near(&w, s).is_some();
    assert!(near("go to Josse") && near("sit beside the heron and pull out the letter from his mother"));
    assert!(!near("go to Josse and then go north") && !near("go to Josse, then north") && !near("go north"));
    assert!(!near("ask Josse to go home"));
}

#[test]
fn a_changed_body_drops_what_the_old_one_was_doing() {
    let mut w = World::default();
    w.apply(&room("r1", &[]));
    w.apply(&Event::ActorAdded { actor: Box::new(person("n1", "Josse", "r1")) });
    let wading = |w: &mut World| {
        w.actors.get_mut("n1").unwrap().mind.as_mut().unwrap().plan =
            vec![serde_json::from_str(r#"{"act":"work"}"#).unwrap()];
    };
    let idle = |w: &World| w.actors["n1"].mind.as_ref().unwrap().plan.is_empty();
    wading(&mut w);
    w.apply(&Event::FormChanged { actor: "n1".into(), form: Some(Box::new(fox())) });
    assert!(idle(&w));
    wading(&mut w);
    w.apply(&Event::CompanionSet { actor: "n1".into(), joined: true });
    assert!(idle(&w));
}

#[test]
fn whoever_keeps_a_human_shape_keeps_their_clothes() {
    let mut w = world();
    let coat = |w: &World| w.items["i14"].holder.clone();
    let before = coat(&w);
    let small = Form { size: Size::Tiny, ..Form::human("female", "", "") };
    let (_, ev) = reshape(&w, w.pc(), Some(small));
    run(&mut w, &ev);
    assert_eq!(coat(&w), before);
}
