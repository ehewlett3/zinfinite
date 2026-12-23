//! One adventure being played: turns, and the work done between them.
//!
//! A turn is worked out on a copy of the world ([`Work`]) and saved in one go. If anything fails
//! before that, nothing happened. Rooms, plans, summaries and pictures are made in the background
//! and arrive as [`Bg`] messages, which are only looked at between turns (or while a turn waits
//! for a room).

use crate::adventure::Adventure;
use crate::build::{self, Brief, Plan};
use crate::config::Config;
use crate::lax;
use crate::llm::{Call, Llm};
use crate::ops::{self, Op, find};
use crate::pictures::{Job, Painter};
use crate::scene;
use crate::spec::*;
use crate::store::{Shown, Store, Turn};
use crate::tidy;
use crate::ui::*;
use anyhow::{Context, Result, anyhow};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use zi_core::dice::{self, Band, Rng, Roll};
use zi_core::parse::{Fast, near, parse};
use zi_core::realm::Heard;
use zi_core::tick::{self, cap_first, the};
use zi_core::*;

mod hitch;
mod written;
use hitch::hitch;
use written::{free, mentioned};

const WORLD: &str = include_str!("../../../prompts/world.md");
const SHAPES: &str = include_str!("../../../prompts/shapes.md");
const REFEREE: &str = include_str!("../../../prompts/referee.md");
const NARRATOR: &str = include_str!("../../../prompts/narrator.md");
const MINDS: &str = include_str!("../../../prompts/minds.md");
const DEFEAT: &str = include_str!("../../../prompts/defeat.md");
const ENDING: &str = include_str!("../../../prompts/ending.md");
const REPAIR: &str = include_str!("../../../prompts/repair.md");
const SUMMARY: &str = include_str!("../../../prompts/summary.md");
const PICTURE: &str = include_str!("../../../prompts/picture.md");
const CHANGE: &str = include_str!("../../../prompts/change.md");
const JUDGE: &str = include_str!("../../../prompts/judge.md");
const SUMMARISE_EVERY: i64 = 10;

/// Something finished in the background. `epoch` tells whether it still belongs to this history.
#[allow(clippy::large_enum_variant)]
pub enum Bg {
    Room { epoch: u64, brief: Brief, result: Result<RoomSpec> },
    Minds { epoch: u64, who: Vec<Id>, result: Result<MindsAnswer> },
    Summary { epoch: u64, result: Result<SummaryAnswer> },
    Judge { epoch: u64, screen: String, result: Result<JudgeAnswer> },
    Repair { epoch: u64, result: Result<RepairAnswer> },
    Painted { key: String, result: Result<(), String> },
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct MindsAnswer {
    #[serde(deserialize_with = "lax::list")]
    people: Vec<MindAnswer>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct MindAnswer {
    #[serde(deserialize_with = "lax::text")]
    who: String,
    #[serde(deserialize_with = "lax::text")]
    goal: String,
    #[serde(deserialize_with = "lax::list")]
    plan: Vec<StepSpec>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PictureAnswer {
    #[serde(deserialize_with = "lax::text")]
    picture: String,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SummaryAnswer {
    #[serde(deserialize_with = "lax::text")]
    summary: String,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct JudgeAnswer {
    #[serde(deserialize_with = "lax::list")]
    done: Vec<Claim>,
}
/// A milestone said to be done, and the words on the player's screen that show it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Claim {
    #[serde(deserialize_with = "lax::text")]
    id: String,
    #[serde(deserialize_with = "lax::text")]
    seen: String,
}
/// Asked for proof, a judge finds that less has been done; and the proof has to be there.
fn proven(seen: &str, screen: &str) -> bool {
    let words = |s: &str| -> Vec<String> {
        s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(Into::into).collect()
    };
    let (seen, screen) = (words(seen), words(screen));
    seen.len() >= 4 && screen.windows(4).any(|w| seen.windows(4).any(|s| s == w))
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct RepairAnswer {
    #[serde(deserialize_with = "lax::list")]
    routes: Vec<RepairRoute>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RepairRoute {
    #[serde(deserialize_with = "lax::text")]
    milestone: String,
    #[serde(deserialize_with = "lax::text")]
    how: String,
    #[serde(deserialize_with = "lax::list")]
    needs: Vec<String>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Factor {
    #[serde(deserialize_with = "lax::text")]
    why: String,
    #[serde(deserialize_with = "lax::number")]
    points: i32,
}
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct CheckSpec {
    #[serde(deserialize_with = "lax::text")]
    stat: String,
    #[serde(deserialize_with = "lax::text")]
    difficulty: String,
    #[serde(deserialize_with = "lax::list")]
    factors: Vec<Factor>,
    #[serde(deserialize_with = "lax::text")]
    against: String,
    #[serde(deserialize_with = "lax::text")]
    against_stat: String,
}
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Strike {
    #[serde(deserialize_with = "lax::text")]
    target: String,
    #[serde(deserialize_with = "lax::text")]
    spell: String,
    #[serde(deserialize_with = "lax::list")]
    factors: Vec<Factor>,
}
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Outcome {
    #[serde(deserialize_with = "lax::text")]
    tell: String,
    #[serde(deserialize_with = "lax::list")]
    ops: Vec<Op>,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Beaten {
    #[serde(deserialize_with = "lax::text")]
    tell: String,
    #[serde(deserialize_with = "lax::text")]
    wakes: String,
    #[serde(deserialize_with = "lax::list")]
    ops: Vec<Op>,
}
impl Outcome {
    fn blank(&self) -> bool {
        self.tell.is_empty() && self.ops.is_empty()
    }
}
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Outcomes {
    #[serde(deserialize_with = "lax::any")]
    always: Outcome,
    #[serde(deserialize_with = "lax::any")]
    triumph: Outcome,
    #[serde(deserialize_with = "lax::any")]
    success: Outcome,
    #[serde(deserialize_with = "lax::any")]
    failure: Outcome,
    #[serde(deserialize_with = "lax::any")]
    disaster: Outcome,
}
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Reaction {
    #[serde(deserialize_with = "lax::text")]
    who: String,
    #[serde(deserialize_with = "lax::text")]
    does: String,
    #[serde(deserialize_with = "lax::text")]
    says: String,
}
impl Verdict {
    /// Nothing in it that could be told or done.
    fn empty(&self) -> bool {
        self.outcomes.always.blank()
            && self.outcomes.success.blank()
            && self.attack.is_none()
            && self.cast.is_none()
            && self.people.is_empty()
            && self.why_not.is_empty()
    }
}
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Verdict {
    #[serde(deserialize_with = "lax::text")]
    reading: String,
    /// The rule of the world this sets off. Asked for because one that has to be written out is not overlooked.
    #[serde(deserialize_with = "lax::text")]
    #[allow(dead_code)]
    rule: String,
    #[serde(deserialize_with = "lax::text")]
    goes: String,
    #[serde(deserialize_with = "lax::any")]
    possible: Option<bool>,
    #[serde(deserialize_with = "lax::text")]
    why_not: String,
    #[serde(deserialize_with = "lax::any")]
    check: Option<CheckSpec>,
    #[serde(deserialize_with = "lax::any")]
    attack: Option<Strike>,
    #[serde(deserialize_with = "lax::any")]
    cast: Option<Strike>,
    #[serde(deserialize_with = "lax::any")]
    outcomes: Outcomes,
    #[serde(deserialize_with = "lax::list")]
    people: Vec<Reaction>,
    #[serde(deserialize_with = "lax::number")]
    minutes: i32,
}
fn factors(v: &[Factor]) -> Vec<(String, i32)> {
    v.iter().map(|f| (clip(&f.why, 60), f.points)).collect()
}

/// Where everything shown goes.
#[derive(Clone)]
pub struct Out(pub mpsc::Sender<UiEvent>);
impl Out {
    pub async fn send(&self, e: UiEvent) {
        let _ = self.0.send(e).await;
    }
    pub async fn block(&self, style: Style, text: impl Into<String>) {
        self.send(UiEvent::Block { style, text: text.into() }).await;
    }
    pub async fn notice(&self, text: impl Into<String>) {
        self.block(Style::Notice, text).await;
    }
    pub async fn busy(&self, what: Option<&str>) {
        self.send(UiEvent::Busy { what: what.map(str::to_string) }).await;
    }
}

/// A turn being worked out.
struct Work {
    w: World,
    ev: Vec<Event>,
    shown: Vec<Shown>,
    rolls: Vec<Roll>,
    /// What the narrator is to tell, in order.
    facts: Vec<String>,
    /// People who have already acted.
    busy: Vec<Id>,
    rng: Rng,
    won: bool,
    died: bool,
    moved: bool,
    /// Why the program couldn't simply do what was typed, for the referee.
    hitch: Option<String>,
    /// The referee says the story's change of body is set off. It is told by itself once the turn is.
    change_now: bool,
}
impl Work {
    fn add(&mut self, e: Event) {
        self.w.apply(&e);
        self.ev.push(e);
    }
    fn extend(&mut self, v: Vec<Event>) {
        for e in v {
            self.add(e);
        }
    }
}

/// Does this passage tell of that change? It shares some of its longer words, if so.
fn tells(passage: &str, change: &str) -> bool {
    let long = |s: &str| -> BTreeSet<String> {
        s.to_lowercase().split(|c: char| !c.is_alphabetic()).filter(|w| w.chars().count() > 4).map(Into::into).collect()
    };
    let (a, b) = (long(passage), long(change));
    let need = (b.len() / 5).clamp(1, 5);
    a.intersection(&b).count() >= need
}

/// Which moment a picture was asked for at.
struct Asked {
    key: String,
    turn: i64,
    caption: String,
}

pub struct Game {
    pub cfg: Config,
    llm: Arc<Llm>,
    pub out: Out,
    pub store: Store,
    adv: Arc<Adventure>,
    pub w: World,
    pub line: Vec<Turn>,
    bg: UnboundedSender<Bg>,
    pub inbox: UnboundedReceiver<Bg>,
    deferred: VecDeque<Bg>,
    epoch: u64,
    /// Exits being built, and the story place each will be.
    building: BTreeMap<(Id, String), Option<String>>,
    failed_rooms: BTreeMap<(Id, String), u32>,
    /// Exits whose room was thrown away once because it no longer fitted.
    rebuilt: BTreeSet<(Id, String)>,
    idle: BTreeSet<Id>,
    thinking: bool,
    judging: bool,
    summarising: bool,
    repairing: bool,
    painter: Arc<Painter>,
    pub viewers: usize,
    /// The picture that belongs on screen now.
    wanted: String,
    /// The place whose picture has been seen to, and whether it was lit. Nothing more is drawn until that changes.
    pictured: Option<(Id, bool)>,
    /// Neighbours drawn ahead since the player came here.
    ahead: BTreeSet<Id>,
    picture_trouble: bool,
    /// The picture last asked for, until it is ready.
    asked: Option<Asked>,
    pub show_rolls: bool,
    pub verbose: bool,
    /// What "it" means, and a question of ours waiting for its answer: the verb, and what it could be done to.
    it: Option<Id>,
    which: Option<(String, Vec<String>)>,
}

/// The outline is the slow part of starting, so one made from the same text is used again.
async fn plan_for(llm: &Llm, cfg: &Config, a: &Adventure) -> Result<Plan> {
    let key = Rng::keyed(7, 1, &a.source).draw();
    let file = cfg.data_dir.join("outlines").join(format!("{}-{key:016x}.json", a.slug));
    if let Ok(s) = std::fs::read_to_string(&file)
        && let Ok(p) = serde_json::from_str(&s)
    {
        return Ok(p);
    }
    let p = match build::outline(llm, a).await {
        Ok(p) => p,
        Err(_) => build::outline(llm, a).await?,
    };
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
        let _ = std::fs::write(&file, serde_json::to_string(&p)?);
    }
    Ok(p)
}

impl Game {
    fn new(cfg: Config, llm: Arc<Llm>, out: Out, painter: Arc<Painter>, store: Store, adv: Adventure) -> Game {
        let (bg, inbox) = mpsc::unbounded_channel();
        Game {
            show_rolls: cfg.play.show_rolls,
            cfg,
            llm,
            out,
            store,
            adv: Arc::new(adv),
            w: World::default(),
            line: vec![],
            bg,
            inbox,
            deferred: VecDeque::new(),
            epoch: 0,
            building: BTreeMap::new(),
            failed_rooms: BTreeMap::new(),
            rebuilt: BTreeSet::new(),
            idle: BTreeSet::new(),
            thinking: false,
            judging: false,
            summarising: false,
            repairing: false,
            painter,
            viewers: 0,
            wanted: String::new(),
            pictured: None,
            ahead: BTreeSet::new(),
            picture_trouble: false,
            asked: None,
            verbose: true,
            it: None,
            which: None,
        }
    }

    // ---------------------------------------------------------------- beginning

    pub async fn begin(
        cfg: Config,
        llm: Arc<Llm>,
        out: Out,
        painter: Arc<Painter>,
        adv: Adventure,
        wish: &str,
    ) -> Result<Game> {
        out.send(UiEvent::Clear).await;
        out.send(UiEvent::Picture { path: None, caption: String::new(), asked: false }).await;
        let mut shown = vec![Shown { style: Style::Title, text: adv.title().to_uppercase() }];
        for (style, text) in [(Style::Notice, adv.get("TAGLINE")), (Style::Text, adv.get("OPENING"))] {
            if !text.is_empty() {
                shown.push(Shown { style, text: text.into() });
            }
        }
        for s in &shown {
            out.block(s.style, s.text.clone()).await;
        }
        if adv.setting("world").is_some() {
            return Game::begin_written(cfg, llm, out, painter, adv, wish, shown).await;
        }
        out.busy(Some("Building the world (this first part takes the longest)")).await;
        // An author who wrote the opening has settled who the hero is. Otherwise the story does, and the hero comes after.
        let (plan, hero) = if adv.get("OPENING").is_empty() {
            let mut plan = plan_for(&llm, &cfg, &adv).await.context("working out the story")?;
            let hero = build::hero(&llm, &adv, wish, Some(&plan)).await.context("working out who you are")?;
            build::only_one_hero(&mut plan.outline, &hero.name);
            plan.opening = build::opening(&llm, &adv, &plan, &hero).await.context("writing the opening")?;
            (plan, hero)
        } else {
            let (plan, hero) = tokio::join!(plan_for(&llm, &cfg, &adv), build::hero(&llm, &adv, wish, None));
            (plan.context("working out the story")?, hero.context("working out who you are")?)
        };
        if adv.get("OPENING").is_empty() && !plan.opening.is_empty() {
            let s = Shown { style: Style::Text, text: plan.opening.clone() };
            out.block(s.style, s.text.clone()).await;
            shown.push(s);
        }
        let mut w = World::default();
        let mut ev = vec![
            Event::OutlineSet { outline: Box::new(plan.outline) },
            Event::TimePassed { minutes: plan.hour as i64 * 60 },
        ];
        ev.iter().for_each(|e| w.apply(e));
        out.busy(Some("Building the first room")).await;
        let brief = Brief { from: None, seed: w.outline.places.first().cloned(), kind: "opening", exits: 3 };
        let spec = build::room(&llm, &adv, &w, &brief, &plan.opening).await.context("building the first room")?;
        let (id, e) = build::install_room(&w, &adv, &brief, &spec);
        e.iter().for_each(|e| w.apply(e));
        ev.extend(e);
        for e in build::install_hero(&w, &hero, &id) {
            w.apply(&e);
            ev.push(e);
        }
        let more = std::iter::once(Event::Visited { room: id })
            .chain(w.people_here().iter().map(|a| Event::Met { actor: a.id.clone() }).collect::<Vec<_>>());
        for e in more {
            w.apply(&e);
            ev.push(e);
        }
        for s in scene::room_text(&w, true) {
            out.block(s.style, s.text.clone()).await;
            shown.push(s);
        }
        if !w.outline.first_aim.is_empty() {
            let e = Event::Learned { actor: PC.into(), fact: w.outline.first_aim.clone() };
            w.apply(&e);
            ev.push(e);
        }
        let store = Store::create(&cfg.saves_dir(), adv.title(), &adv.slug, &adv.source)?;
        let mut g = Game::new(cfg, llm, out, painter, store, adv);
        g.w = w;
        g.save_turn(Turn { shown, ..Turn::default() }, &ev)?;
        Ok(g)
    }
    pub fn load(cfg: Config, llm: Arc<Llm>, out: Out, painter: Arc<Painter>, id: &str) -> Result<Game> {
        let store = Store::open(&cfg.saves_dir(), id)?;
        let source = store.get("adventure")?.unwrap_or_default();
        let slug = store.get("slug")?.unwrap_or_default();
        let adv = Adventure::parse(&slug, &source)?;
        let mut g = Game::new(cfg, llm, out, painter, store, adv);
        g.reload()?;
        let ev = if g.w.realm().is_some() { vec![] } else { tidy::mend(&g.w, &g.adv) };
        if !ev.is_empty() && g.w.ended.is_none() {
            g.settle(ev)?;
        }
        Ok(g)
    }
    /// After the head has moved: everything in flight belongs to a history that didn't happen.
    fn reload(&mut self) -> Result<()> {
        self.epoch += 1;
        self.building.clear();
        self.failed_rooms.clear();
        self.rebuilt.clear();
        self.idle.clear();
        self.deferred.clear();
        (self.it, self.which) = (None, None);
        (self.thinking, self.judging, self.summarising, self.repairing) = (false, false, false, false);
        self.w = self.store.world()?;
        self.line = self.store.lineage()?;
        self.shape_by_book();
        Ok(())
    }
    /// Later rooms take after the file of the book being played.
    fn shape_by_book(&mut self) {
        let source = if self.w.book_source.is_empty() {
            self.store.get("adventure").ok().flatten().unwrap_or_default()
        } else {
            self.w.book_source.clone()
        };
        if let Ok(a) = Adventure::parse(&self.adv.slug, &source) {
            self.adv = Arc::new(a);
        }
    }
    /// Begins the next book where the last one ended: in the same world, with the same hero.
    pub async fn sequel(&mut self, file: Option<Adventure>, wish: &str) -> Result<()> {
        let won = self.w.epilogue || matches!(self.w.ended, Some((Ending::Won, _)));
        if !won {
            return Err(anyhow!("this story isn't finished yet; win it first"));
        }
        let next = self.w.realm().map(|r| r.next.clone()).unwrap_or_default();
        let written = file.as_ref().and_then(|f| f.setting("world")).map(str::to_string);
        if let Some(next) = written.or((file.is_none() && wish.is_empty() && !next.is_empty()).then_some(next)) {
            self.next_written(&next).await?;
            self.status().await;
            self.between_turns().await;
            return Ok(());
        }
        self.out.busy(Some("Imagining the next book (this takes half a minute)")).await;
        let ending = self.line.iter().rev().flat_map(|t| t.shown.iter().rev()).skip_while(|s| s.style != Style::Title);
        let ending = ending.skip(1).find(|s| s.style == Style::Text).map(|s| s.text.clone()).unwrap_or_default();
        let history = format!(
            "HOW IT ENDED\n{ending}\n\n{}\n{}\n{}\nPEOPLE THE HERO HAS MET\n{}",
            self.context(&self.w, 6),
            scene::scene(&self.w, true),
            scene::elsewhere(&self.w),
            who(&self.w)
        );
        let s = build::sequel(&self.llm, &self.adv, file.as_ref(), &self.w, &history, wish).await?;
        let mut k = self.work("");
        k.shown.clear();
        let outline = s.plan.outline;
        let source = file.as_ref().map(|a| a.source.clone()).unwrap_or_default();
        let first = outline.places[0].clone();
        k.extend(build::claim(&k.w, &outline));
        k.add(Event::BookBegun { outline: Box::new(outline), title: s.title.clone(), source });
        let aim = k.w.outline.first_aim.clone();
        k.add(Event::Learned { actor: PC.into(), fact: aim });
        let to_hour = (s.plan.hour as i64 * 60 - k.w.clock).rem_euclid(1440);
        k.add(Event::TimePassed { minutes: s.days * 1440 + to_hour });
        if s.own_body && k.w.pc().form.is_some() {
            let op = Op { op: "restore_form".into(), target: PC.into(), ..Op::default() };
            let a = ops::apply_all(&k.w, &[op]);
            k.extend(a.events);
        }
        let whole = (k.w.pc().max_hp(), k.w.pc().max_power());
        k.add(Event::HpChanged { actor: PC.into(), by: whole.0 });
        k.add(Event::PowerChanged { actor: PC.into(), by: whole.1 });
        // Where it opens: a place that exists, or a new one at the end of a road from here.
        let from = k.w.here_id();
        let to = match k.w.find_by_plot(&first.name).filter(|r| k.w.rooms.contains_key(r)) {
            Some(id) => id,
            None => {
                let label = format!("the road to {}", first.name);
                let exits = 3;
                let brief = Brief { from: Some((from.clone(), label)), seed: Some(first), kind: "opening", exits };
                let adv = file.as_ref().unwrap_or(&self.adv);
                let spec = build::room(&self.llm, adv, &k.w, &brief, &s.plan.opening).await?;
                let (id, ev) = build::install_room(&k.w, adv, &brief, &spec);
                k.extend(ev);
                id
            }
        };
        // If it opens in a dead end, there must still be a way into the new story.
        if k.w.stubs() == 0
            && let Some(p) = k.w.unplaced().first().map(|p| (*p).clone())
        {
            let stub = ExitTo::Stub { hint: clip(&p.desc, 160), place: p.name.clone() };
            let label = format!("the road to {}", p.name);
            let exit = Exit { label, to: stub, barrier: None, ..Exit::default() };
            k.add(Event::ExitSet { room: to.clone(), exit });
        }
        let friends: Vec<Id> =
            k.w.actors
                .values()
                .filter(|a| !a.dead && a.mind.as_ref().is_some_and(|m| m.companion))
                .map(|a| a.id.clone())
                .collect();
        for id in std::iter::once(PC.to_string()).chain(friends) {
            k.add(Event::ActorMoved { actor: id, room: to.clone() });
        }
        self.out.send(UiEvent::Clear).await;
        let title = format!("BOOK {}: {}", number(k.w.book + 1), s.title.to_uppercase());
        self.show(&mut k, Style::Title, title).await;
        self.show(&mut k, Style::Text, s.plan.opening).await;
        self.arrive(&mut k).await;
        self.store.bookmark(&format!("end of book {}", k.w.book))?;
        self.commit(k, "")?;
        self.shape_by_book();
        self.out.busy(None).await;
        self.status().await;
        self.between_turns().await;
        Ok(())
    }

    /// Shows the last few turns again, after loading or undoing.
    pub async fn redraw(&mut self, turns: usize) {
        self.out.send(UiEvent::Clear).await;
        let from = self.line.len().saturating_sub(turns);
        for s in self.line[from..].iter().flat_map(|t| &t.shown) {
            self.out.block(s.style, s.text.clone()).await;
        }
        self.status().await;
        self.wanted.clear();
        self.pictured = None;
        self.ahead.clear();
        if let Some(t) = self.line.iter().rev().find(|t| !t.picture.is_empty()) {
            let path = Some(self.store.images().join(&t.picture));
            self.out.send(UiEvent::Picture { path, caption: t.caption.clone(), asked: false }).await;
            // An illustration asked for here is not replaced by the plain picture of the place.
            if self.w.here().is_some_and(|r| r.name == t.caption) {
                self.pictured = Some((self.w.here_id(), self.w.lit()));
            }
        } else {
            self.out.send(UiEvent::Picture { path: None, caption: String::new(), asked: false }).await;
        }
        self.between_turns().await;
    }
    pub async fn status(&self) {
        let (left, right) = scene::status(&self.w);
        self.out.send(UiEvent::Status { left, right }).await;
        self.out.send(UiEvent::Map { json: serde_json::to_string(&map::survey(&self.w)).ok() }).await;
    }

    fn save_turn(&mut self, mut t: Turn, ev: &[Event]) -> Result<()> {
        t.parent = self.line.last().map(|l| l.id);
        t.seq = self.line.last().map(|l| l.seq + 1).unwrap_or(0);
        t.room = self.w.here().map(|r| r.name.clone()).unwrap_or_default();
        if let Some(l) = self.line.last()
            && l.room == t.room
        {
            (t.picture, t.caption) = (l.picture.clone(), l.caption.clone());
        }
        t.id = self.store.commit(&t, ev)?;
        self.line.push(t);
        let _ = self.store.log_calls(&self.llm.drain_log());
        Ok(())
    }
    /// Something settled between turns.
    fn settle(&mut self, ev: Vec<Event>) -> Result<()> {
        if ev.is_empty() {
            return Ok(());
        }
        self.store.append(&ev)?;
        ev.iter().for_each(|e| self.w.apply(e));
        Ok(())
    }
    async fn say_later(&mut self, style: Style, text: String) {
        self.out.block(style, text.clone()).await;
        if let Some(t) = self.line.last_mut() {
            t.shown.push(Shown { style, text });
            let _ = self.store.set_shown(t.id, &t.shown);
        }
    }

    // ---------------------------------------------------------------- a turn

    /// Plays one line of ordinary input. On an error nothing has happened.
    pub async fn play(&mut self, input: &str) -> Result<()> {
        self.out.block(Style::Echo, input).await;
        if let Some((Ending::Died, _)) = &self.w.ended {
            self.out.notice("You are dead. /undo takes back the last turn, /restore goes to a saved point, /restart begins again.").await;
            return Ok(());
        }
        let r = self.play_line(input).await;
        self.out.busy(None).await;
        if r.is_ok() {
            self.status().await;
            self.between_turns().await;
        }
        r
    }
    /// A line may hold several commands, each a turn of its own, as long as the program understands them. Anything else
    /// is prose, and goes to the referee whole.
    async fn play_line(&mut self, input: &str) -> Result<()> {
        let mut line = input.trim().to_string();
        if let Some((verb, names)) = self.which.take()
            && let Some(whole) = zi_core::parse::answer(&verb, &names, &line)
        {
            line = whole;
        }
        for n in 0..12 {
            let (first, rest) = zi_core::parse::split(&line);
            let own = rest.is_some() && first.split_whitespace().count() <= 8 && self.simple(first);
            let (now, later) = if own { (first, rest.map(str::to_string)) } else { (line.as_str(), None) };
            let mut now = zi_core::parse::pronouns(&self.w, now, self.it.as_deref());
            if ["again", "g"].contains(&now.to_lowercase().as_str())
                && let Some(t) = self.line.iter().rev().find(|t| !t.input.is_empty())
            {
                now = t.input.clone();
            }
            if n > 0 {
                self.out.block(Style::Echo, now.clone()).await;
            }
            let (hp, foes) = (self.w.pc().hp, self.w.foes_here().len());
            self.play_inner(&now).await?;
            let Some(later) = later else { break };
            let trouble = self.which.is_some() || self.w.pc().hp < hp || self.w.foes_here().len() > foes;
            if trouble || self.w.ended.is_some() {
                self.out.notice("[The rest of what you typed can wait.]").await;
                break;
            }
            line = later;
        }
        Ok(())
    }
    /// Is this something the program can do without asking anybody?
    fn simple(&self, line: &str) -> bool {
        let line = zi_core::parse::pronouns(&self.w, line, self.it.as_deref());
        ["again", "g"].contains(&line.to_lowercase().as_str())
            || self.w.heard(&line) != Heard::Nothing
            || parse(&self.w, &line).is_some()
            || self.w.realm().is_some() && !self.storyteller() && written::out_of_sight(&self.w, &line).is_some()
    }
    /// Asks which of several things was meant. That takes no time.
    async fn ask_which(&mut self, mut k: Work, input: &str, verb: String, names: Vec<String>) -> Result<()> {
        let named: Vec<String> = names.iter().map(|n| the(n)).collect();
        let (last, rest) = named.split_last().map(|(l, r)| (l.clone(), r.join(", "))).unwrap_or_default();
        self.show(&mut k, Style::Text, format!("Which do you mean, {rest} or {last}?")).await;
        self.which = Some((verb, names));
        self.commit(k, input)
    }
    async fn show(&self, k: &mut Work, style: Style, text: impl Into<String>) {
        let text = text.into();
        self.out.block(style, text.clone()).await;
        k.shown.push(Shown { style, text });
    }

    fn work(&self, input: &str) -> Work {
        Work {
            w: self.w.clone(),
            ev: vec![],
            shown: vec![Shown { style: Style::Echo, text: input.into() }],
            rolls: vec![],
            facts: vec![],
            busy: vec![],
            rng: Rng::keyed(self.store.seed(), self.w.turn, input),
            won: false,
            died: false,
            moved: false,
            hitch: None,
            change_now: false,
        }
    }
    async fn play_inner(&mut self, input: &str) -> Result<()> {
        let mut k = self.work(input);
        if self.w.ended.is_some() {
            k.add(Event::Continued);
        }
        if k.w.realm().is_some() {
            return self.play_written(k, input).await;
        }
        let mut fast = parse(&k.w, input);
        if let Some(Fast::Which { verb, names }) = fast {
            return self.ask_which(k, input, verb, names).await;
        }
        self.it = fast.as_ref().and_then(mentioned);
        // Waiting twice means waiting for something, and that is for the referee to bring about.
        if matches!(fast, Some(Fast::Wait))
            && self.line.last().is_some_and(|t| matches!(parse(&k.w, &t.input), Some(Fast::Wait)))
        {
            fast = None;
        }
        // The program does things. When all it could do is say no, that is for the referee, who may know better.
        if self.storyteller()
            && let Some(why) = fast.as_ref().and_then(|f| hitch(&k.w, f))
        {
            (k.hitch, fast) = (Some(why), None);
        }
        // Looking at things is free.
        if let Some(v) = free(&k.w, fast.as_ref()) {
            for s in v {
                self.show(&mut k, s.style, s.text).await;
            }
            return self.commit(k, input);
        }
        k.add(Event::TurnTaken);
        let danger = !k.w.foes_here().is_empty();
        let done = match fast {
            Some(f) => self.quick(&mut k, f, danger).await?,
            None => false,
        };
        if !done {
            self.referee(&mut k, input).await?;
        }
        self.bring_change(&mut k).await;
        self.wrap_up(&mut k).await?;
        self.commit(k, input)
    }
    fn commit(&mut self, k: Work, input: &str) -> Result<()> {
        self.idle.retain(|i| k.w.actors.get(i).is_some_and(|a| !a.dead));
        self.w = k.w;
        let touched = k.ev.iter().any(|e| match e {
            Event::Visited { room } => self.w.rooms.get(room).is_some_and(|r| !r.plot.is_empty()),
            Event::ItemMoved { item, .. } => self.w.items.get(item).is_some_and(|i| !i.plot.is_empty()),
            Event::Learned { actor, .. } => actor == PC,
            Event::Beaten { .. } | Event::Died { .. } | Event::FormChanged { .. } => true,
            _ => false,
        });
        self.save_turn(Turn { input: input.into(), shown: k.shown, rolls: k.rolls, ..Turn::default() }, &k.ev)?;
        if touched && self.w.ended.is_none() && !self.w.epilogue && self.w.realm().is_none() {
            self.start_judge();
        }
        Ok(())
    }

    /// Brings about the change of body the story hangs on, if the player has touched what does it, or has been near it
    /// or away from it for long enough. Left to a model it came late or never.
    async fn bring_change(&mut self, k: &mut Work) {
        let Some(c) = k.w.awaited_change().cloned() else { return };
        if !k.w.foes_here().is_empty() || k.w.pc().hp <= 0 {
            return;
        }
        let near = k.w.near_the_change();
        if near {
            k.add(Event::ChangeNeared);
        }
        let cause = k.w.find_by_plot(&c.cause).unwrap_or_default();
        let touched = k.change_now
            || k.ev.iter().any(|e| match e {
                Event::ItemWorn { item, worn: true } => *item == cause,
                Event::ItemMoved { item, to: Holder::Actor(a) } => *item == cause && a == PC,
                _ => false,
            });
        if !touched && !k.w.change_is_due() {
            return;
        }
        let set_off = match (near || k.change_now, c.elsewhere.is_empty()) {
            (false, false) => format!("wherever the hero is, it finds them. {}", c.elsewhere),
            _ if touched => format!("what the hero has just done. ({})", c.how),
            _ => format!(
                "a touch the hero did not mean. While they do what they typed and nothing else, the cause itself slips, \
                 falls, spills or reaches out against them. (What would have done it too: {})",
                c.how
            ),
        };
        let (note, ev) = magic::reshape(&k.w, k.w.pc(), Some(c.form.clone()));
        let seen_by: Vec<Actor> = k.w.people_here().into_iter().cloned().collect();
        let who: Vec<String> = seen_by
            .iter()
            .map(|a| {
                let m = a.mind.clone().unwrap_or_default();
                format!("{} ({}), {} {} Manner: {}", a.name, a.pronouns, a.desc, m.personality, m.manner)
            })
            .collect();
        let screen: Vec<&str> = k.shown.iter().map(|s| s.text.as_str()).collect();
        let user = format!(
            "THE LAST LINES ON THE SCREEN\n{}\n{}\n\nWHERE: {}\nPRESENT: {}\nTHE HERO UNTIL NOW: {}, {}. {}\nSET OFF BY: {set_off}\n\
             THE CHANGE: {}\nTHE NEW BODY: {} {}, {}. {} It can: {}.\nCLOTHES AND THINGS: {note}\n\nTell the change.",
            scene::recent(&self.line, 1, 500),
            screen.join("\n"),
            k.w.here().map(|r| r.name.as_str()).unwrap_or_default(),
            if who.is_empty() { "nobody".into() } else { who.join("; ") },
            k.w.pc().name,
            k.w.pc().class,
            k.w.pc().desc,
            c.tell,
            c.form.sex,
            c.form.species,
            c.form.build,
            c.form.desc,
            scene::list(&c.form.caps.iter().map(|c| c.phrase().to_string()).collect::<Vec<_>>()),
        );
        self.out.busy(Some("Something is happening")).await;
        let mut told = None;
        for _ in 0..2 {
            let (system, user) = (format!("{WORLD}\n{CHANGE}"), user.clone());
            let call = Call { role: "changing", system, user, max_tokens: 900, temperature: 0.8 };
            // Heard out before it is shown, because one that leaves out the change is no use.
            if let Ok(t) = self.llm.stream(call, &mut |_| {}).await
                && tells(&t, &format!("{} {} {}", c.tell, c.form.desc, c.form.species))
            {
                told = Some(clip(&quoted(&t), 6000));
                break;
            }
        }
        self.out.busy(None).await;
        let told = told.unwrap_or_else(|| format!("{} {note} {}", c.tell, c.form.desc));
        self.show(k, Style::Text, told).await;
        k.extend(ev);
        for a in seen_by {
            let fact = format!(
                "saw {} change into {} with their own eyes",
                k.w.pc().name,
                magic::with_article(&c.form.species)
            );
            k.add(Event::Learned { actor: a.id, fact });
        }
    }

    /// Simple things the program can do by itself. False means the referee must decide after all.
    async fn quick(&mut self, k: &mut Work, f: Fast, danger: bool) -> Result<bool> {
        let pc = k.w.pc().clone();
        let text = |s: String| Shown { style: Style::Text, text: s };
        let mut said: Vec<Shown> = vec![];
        let mut minutes = 1;
        match f {
            Fast::NoWay { dir } => said.push(text(format!("There is no way {dir} from here."))),
            Fast::Go { exit } => {
                if danger {
                    return Ok(false);
                }
                let Some(x) = k.w.here().and_then(|r| r.exits.get(exit)).cloned() else { return Ok(false) };
                if let Some(b) = x.barrier.as_ref().filter(|b| !b.open && !b.key.is_empty() && pc.can(Cap::Grasp))
                    && let Some(key) = k.w.carried(PC).iter().find(|i| {
                        let (n, key) = (i.name.to_lowercase(), b.key.to_lowercase());
                        n == key || i.plot.to_lowercase() == key || key.trim_start_matches("the ") == n
                    })
                {
                    said.push(text(format!("(first opening the way with the {})", key.name)));
                    let here = k.w.here_id();
                    k.add(Event::BarrierSet { room: here, label: x.label.clone(), open: true });
                } else if let Some(why) = k.w.blocked(&pc, &x) {
                    let shut = x.barrier.as_ref().is_some_and(|b| !b.open && b.key.is_empty());
                    if shut && pc.can(Cap::Grasp) {
                        return Ok(false);
                    }
                    self.show(k, Style::Text, why).await;
                    k.add(Event::TimePassed { minutes: 1 });
                    self.others(k, true).await;
                    return Ok(true);
                }
                for s in said {
                    self.show(k, s.style, s.text).await;
                }
                self.walk(k, exit).await?;
                k.add(Event::TimePassed { minutes: 5 });
                self.others(k, true).await;
                return Ok(true);
            }
            Fast::Travel(to) => {
                let path = k.w.path(&pc, &k.w.here_id(), &to, true);
                let Some(path) = path.filter(|p| !p.is_empty() && !danger) else { return Ok(false) };
                self.travel(k, &path).await;
                k.add(Event::TimePassed { minutes: 5 * path.len() as i64 });
                self.others(k, true).await;
                return Ok(true);
            }
            Fast::Take(i) => {
                let item = k.w.items[&i].clone();
                // "Take chit" is not about the chit window.
                let typed = k.shown.first().map(|s| s.text.to_lowercase()).unwrap_or_default();
                if !item.portable && !typed.contains(&item.name.to_lowercase()) {
                    return Ok(false);
                }
                if let Some(why) = k.w.cant_take(&pc, &item) {
                    said.push(text(why));
                } else {
                    k.add(Event::ItemMoved { item: i, to: Holder::Actor(PC.into()) });
                    said.push(text(if pc.can(Cap::Grasp) {
                        "Taken.".into()
                    } else {
                        format!("You pick up the {} as best you can without hands.", item.name)
                    }));
                }
            }
            Fast::Drop(i) => {
                let here = k.w.here_id();
                k.add(Event::ItemMoved { item: i, to: Holder::Room(here) });
                said.push(text("Dropped.".into()));
            }
            Fast::Open(i) => {
                let item = k.w.items[&i].clone();
                // "With something in it that shifts", and nothing on record: the referee says what it is.
                let told = item.desc.to_lowercase();
                let hints = ["inside", "something", "contain", "holds", "holding", "rattle", "shift", "full of"];
                let empty = k.w.held_by(&Holder::Item(i.clone())).next().is_none();
                if !pc.can(Cap::Grasp) || !item.open && empty && hints.iter().any(|h| told.contains(h)) {
                    return Ok(false);
                } else if item.open {
                    said.push(text("It is already open.".into()));
                } else {
                    k.add(Event::ItemOpened { item: i.clone(), open: true });
                    let inside: Vec<String> = k.w.held_by(&Holder::Item(i)).map(|x| scene::a(&x.name)).collect();
                    said.push(text(if inside.is_empty() {
                        format!("You open the {}. It is empty.", item.name)
                    } else {
                        format!("Opening the {} reveals {}.", item.name, scene::list(&inside))
                    }));
                }
            }
            Fast::Close(i) => {
                k.add(Event::ItemOpened { item: i, open: false });
                said.push(text("Closed.".into()));
            }
            Fast::Wear(i) => {
                if !pc.can(Cap::Grasp) {
                    return Ok(false);
                }
                let item = k.w.items[&i].clone();
                let clash = k.w.carried(PC).iter().find(|o| o.worn && o.slot == item.slot).map(|o| o.name.clone());
                if let Some(c) = clash {
                    said.push(text(format!("You are already wearing the {c}.")));
                } else {
                    k.add(Event::ItemWorn { item: i, worn: true });
                    said.push(text(format!("You put on the {}.", item.name)));
                }
            }
            Fast::Remove(i) => {
                said.push(text(format!("You take off the {}.", k.w.items[&i].name)));
                k.add(Event::ItemWorn { item: i, worn: false });
            }
            Fast::Wait => {
                said.push(text("Time passes.".into()));
                minutes = 15;
            }
            Fast::Attack(t) if k.w.foes_here().iter().any(|f| f.id == t) => {
                self.strike(k, &t, &[]).await;
                k.add(Event::TimePassed { minutes: 1 });
                self.others(k, false).await;
                self.narrate(k, None).await;
                return Ok(true);
            }
            Fast::Cast(n, t) => {
                let kind = pc.spells.get(n).is_some_and(|s| s.kind_to_target);
                if t != PC && !kind && !k.w.foes_here().iter().any(|f| f.id == t) {
                    return Ok(false);
                }
                if let Some(why) = pc.spells.get(n).and_then(|s| magic::cant_cast(&pc, s)) {
                    said.push(text(why));
                } else {
                    self.spell(k, n, &t, &[]).await;
                    k.add(Event::TimePassed { minutes: 1 });
                    self.others(k, false).await;
                    self.narrate(k, None).await;
                    return Ok(true);
                }
            }
            Fast::TakeMany(ids) => {
                if ids.is_empty() {
                    said.push(text("There is nothing here to take.".into()));
                }
                let mut lines = vec![];
                for i in ids {
                    let item = k.w.items[&i].clone();
                    let why = k.w.cant_take(&pc, &item);
                    if why.is_none() {
                        k.add(Event::ItemMoved { item: i, to: Holder::Actor(PC.into()) });
                    }
                    lines.push(format!("{}: {}", item.name, why.unwrap_or("Taken.".into())));
                }
                said.extend((!lines.is_empty()).then(|| text(lines.join("\n"))));
            }
            Fast::DropMany(ids) => {
                let here = k.w.here_id();
                let lines: Vec<String> = ids.iter().map(|i| format!("{}: Dropped.", k.w.items[i].name)).collect();
                for item in ids {
                    k.add(Event::ItemMoved { item, to: Holder::Room(here.clone()) });
                }
                said.push(text(if lines.is_empty() { "You have nothing to drop.".into() } else { lines.join("\n") }));
            }
            Fast::PutMany(ids, c) => {
                let lines: Vec<String> = ids.iter().map(|i| format!("{}: Done.", k.w.items[i].name)).collect();
                for item in ids {
                    k.add(Event::ItemMoved { item, to: Holder::Item(c.clone()) });
                }
                said.push(text(if lines.is_empty() {
                    "You have nothing to put there.".into()
                } else {
                    lines.join("\n")
                }));
            }
            Fast::Put(i, c) => {
                if k.w.inside(&c, &i) {
                    said.push(text("You can't put a thing inside itself.".into()));
                } else {
                    k.add(Event::ItemMoved { item: i, to: Holder::Item(c) });
                    said.push(text("Done.".into()));
                }
            }
            Fast::Light(i) => {
                let item = k.w.items[&i].clone();
                if let Some(why) = k.w.cant_light(&item) {
                    said.push(text(why));
                } else {
                    let dark = !k.w.lit();
                    k.add(Event::ItemLit { item: i, on: true });
                    let how = if item.lamp.is_some_and(|l| l.flame) { "lit" } else { "on" };
                    said.push(text(format!("The {} is now {how}.", item.name)));
                    if dark && k.w.lit() {
                        said.extend(scene::room_text(&k.w, true));
                        let room = k.w.here_id();
                        k.add(Event::Visited { room });
                    }
                }
            }
            Fast::Douse(i) => {
                let item = k.w.items[&i].clone();
                if item.light {
                    k.add(Event::ItemLit { item: i, on: false });
                    let how = if item.lamp.is_some_and(|l| l.flame) { "out" } else { "off" };
                    said.push(text(format!("The {} is now {how}.", item.name)));
                    if !k.w.lit() {
                        said.push(text("It is now pitch black.".into()));
                    }
                } else {
                    said.push(text("It isn't lit.".into()));
                }
            }
            _ => return Ok(false),
        }
        for s in said {
            self.show(k, s.style, s.text).await;
        }
        k.add(Event::TimePassed { minutes });
        self.others(k, true).await;
        Ok(true)
    }

    async fn roll_line(&self, k: &mut Work, r: Roll, extra: &str) {
        if self.show_rolls {
            self.show(k, Style::Roll, format!("{}{extra}", r.line())).await;
        }
        k.rolls.push(r);
    }
    /// The player hits somebody.
    async fn strike(&mut self, k: &mut Work, target: &str, f: &[(String, i32)]) {
        let Some((blow, ev)) = combat::exchange(&k.w, &mut k.rng, PC, target, f) else {
            k.facts.push("The blow comes to nothing: there is nobody there to fight.".into());
            return;
        };
        let level = k.w.actors.get(target).map(|a| a.level).unwrap_or(1);
        k.facts.push(tick::describe(&k.w, &blow));
        k.extend(ev);
        if !blow.felled && !blow.broke && k.w.foes_here().iter().all(|a| a.id != target) {
            k.add(Event::StanceSet { actor: target.into(), stance: Stance::Hostile });
        }
        let extra = if blow.damage > 0 { format!(" [{} damage.]", blow.damage) } else { String::new() };
        if blow.felled || blow.broke {
            k.add(Event::XpGained { by: 10 + 5 * level });
        }
        self.roll_line(k, blow.roll, &extra).await;
    }
    async fn spell(&mut self, k: &mut Work, n: usize, target: &str, f: &[(String, i32)]) {
        let me = k.w.pc().clone();
        let Some(s) = me.spells.get(n) else { return };
        if let Some(why) = magic::cant_cast(&me, s) {
            k.facts.push(why);
            return;
        }
        let Some(c) = magic::cast(&k.w, &mut k.rng, PC, n, target, f) else {
            k.facts.push("The spell finds nothing to work on.".into());
            return;
        };
        k.facts.push(c.text);
        k.extend(c.events);
        let good = c.roll.band.good();
        if target != PC && !s.kind_to_target && !c.felled && k.w.actors.get(target).is_some_and(|a| a.hp > 0) {
            let id: Id = target.into();
            if good {
                k.add(Event::StanceSet { actor: id, stance: Stance::Hostile });
            } else {
                // A spell that missed is an insult, not yet a war.
                k.add(Event::StanceSet { actor: id.clone(), stance: Stance::Wary });
                k.add(Event::FeelingChanged { actor: id, by: -2 });
            }
        }
        k.add(Event::XpGained {
            by: if c.felled {
                15
            } else if good {
                3
            } else {
                1
            },
        });
        self.roll_line(k, c.roll, "").await;
    }

    /// Goes through an exit, building what is beyond it if that isn't ready, and prints the place.
    async fn walk(&mut self, k: &mut Work, exit: usize) -> Result<()> {
        let from = k.w.here_id();
        let Some(x) = k.w.here().and_then(|r| r.exits.get(exit)).cloned() else { return Ok(()) };
        let to = match x.to {
            ExitTo::Room { id } => id,
            ExitTo::Stub { .. } => {
                let (brief, spec) = self.await_room(&k.w, &from, &x.label).await?;
                let (id, ev) = build::install_room(&k.w, &self.adv, &brief, &spec);
                k.extend(ev);
                id
            }
        };
        self.travel(k, &[to]).await;
        Ok(())
    }
    /// Along a path of rooms, with whoever travels with the player and can keep up.
    async fn travel(&mut self, k: &mut Work, path: &[Id]) {
        for to in path {
            let from = k.w.here_id();
            let friends: Vec<Id> =
                k.w.people_in(&from)
                    .iter()
                    .filter(|a| a.mind.as_ref().is_some_and(|m| m.companion) && a.hp > 0)
                    .filter(|a| k.w.path(a, &from, to, false).is_some_and(|p| p.len() == 1))
                    .map(|a| a.id.clone())
                    .collect();
            for id in std::iter::once(PC.to_string()).chain(friends) {
                k.add(Event::ActorMoved { actor: id, room: to.clone() });
            }
        }
        self.arrive(k).await;
    }
    async fn arrive(&mut self, k: &mut Work) {
        k.moved = true;
        let first = k.w.here().is_some_and(|r| !r.visited);
        for s in scene::room_text(&k.w, first || self.verbose) {
            self.show(k, s.style, s.text).await;
        }
        if first && k.w.lit() {
            let room = k.w.here_id();
            k.add(Event::Visited { room });
            k.add(Event::XpGained { by: 2 });
        }
    }
    /// Everybody else's turn.
    async fn others(&mut self, k: &mut Work, print: bool) {
        let before = k.w.pc().hp;
        let t = tick::tick(&k.w, &mut k.rng, &k.busy);
        k.extend(t.events);
        self.idle.extend(t.idle);
        if print {
            if !t.seen.is_empty() {
                self.show(k, Style::Text, t.seen.join(" ")).await;
            }
        } else {
            k.facts.extend(t.seen);
        }
        let lost = before - k.w.pc().hp;
        if lost > 0 {
            self.show(k, Style::Roll, format!("[You lose {lost} hit point{}.]", if lost == 1 { "" } else { "s" }))
                .await;
        }
    }

    fn context(&self, w: &World, recent: usize) -> String {
        let (summary, _) = self.store.summary(&self.line);
        let mut s = String::new();
        if !summary.is_empty() {
            s += &format!("THE STORY SO FAR\n{summary}\n\n");
        }
        if !w.journal.is_empty() {
            let j: Vec<&str> = w.journal.iter().rev().take(14).rev().map(String::as_str).collect();
            s += &format!("THE PLAYER KNOWS\n- {}\n\n", j.join("\n- "));
        }
        s += &scene::recent(&self.line, recent, 700);
        s
    }

    async fn referee(&mut self, k: &mut Work, input: &str) -> Result<()> {
        self.out.busy(Some("Thinking")).await;
        let mut user = format!(
            "{}\n{}\n{}\n\nTHE RECORD\n{}",
            scene::milestones(&k.w),
            scene::elsewhere(&k.w),
            self.context(&k.w, 6),
            scene::scene(&k.w, true)
        );
        if k.w.needs_nudge()
            && let Some(m) = k.w.next_milestone()
        {
            user += &format!(
                "\nTHE STORY HAS STALLED. If it fits, let something here point the player toward: {}\n",
                m.hints.first().unwrap_or(&m.title)
            );
            k.add(Event::Progress);
        }
        let mut waits = String::new();
        if matches!(parse(&k.w, input), Some(Fast::Wait)) {
            waits = "\nThey keep waiting: jump ahead (\"minutes\" up to 600) to the next thing that is due or promised, and \
                     make it happen now, with its ops."
                .into();
        }
        let near = near(&k.w, input);
        if let Some(n) = &near {
            waits += &format!("\n{n} is right here. Going up to them stays in this place: no \"goes\" and no move.");
        }
        // The commonest way back in old tales, and the one the referee most likes to talk its way out of.
        let low = input.to_lowercase();
        for a in k.w.people_here().iter().filter(|a| a.form.is_some() && a.name.contains(' ')) {
            let first = a.name.split_whitespace().next().unwrap_or("").to_lowercase();
            let whole = ["full name", "whole name"].iter().any(|n| low.contains(n)) && low.contains(&first);
            if whole || low.contains(&a.name.to_lowercase()) {
                waits += &format!(
                    "\n{0}, who is in a borrowed body, has just had their whole name used. If THE WORLD'S RULES say \
                     that this ends a change and the player said it aloud to them, it ends now, willing or not: \
                     restore_form (target: {1}), in \"always\", without a check.",
                    a.name, a.id
                );
            }
        }
        let laws = scene::laws(&k.w, input);
        if !laws.is_empty() {
            waits += &format!(
                "\nRULES OF THIS WORLD THAT MAY BE MET NOW:\n- {}\nIf what the player does is the act one of these names, \
                 copy the rule into \"rule\" and its effect happens THIS TURN, in \"always\", without a check, the first time, \
                 whether or not the player knows of it and exactly as the rule has it: change_form for a new body, and nothing \
                 milder. A condition such as \"without leaving something\" is judged by what they have already done, not by what \
                 they might do later. If the act is a different one, leave \"rule\" empty.",
                laws.join("\n- ")
            );
        }
        if let Some(c) = k.w.awaited_change().filter(|_| k.w.near_the_change()) {
            waits += &format!(
                "\nTHE CHANGE WAITS HERE, in {}. What sets it off: {} If what the player does now is anything like that, it \
                 happens NOW, in \"always\", without a check, whoever is watching: {{\"op\": \"change_form\", \"target\": \"pc\"}} \
                 and nothing more, for the program knows the body and tells the change itself afterwards: \"tell\" stops at what sets it off. Don't ask for a wish, a password, a better answer or \
                 another try, and let nobody warn them off. If they are only looking or talking, let what is said or seen \
                 draw them to it.",
                if c.cause.is_empty() { &c.place } else { &c.cause },
                c.how
            );
        } else if let Some(c) = k.w.awaited_change() {
            waits += &format!(
                "\nThe player's errand can only be finished at {}. Whoever is asked about it, or offered what it is \
                 about, sends them there by name; nobody takes it off their hands elsewhere.",
                c.place
            );
        }
        if k.w.pc().form.is_some() {
            waits += "\nThe player is in a CHANGED BODY. If one of the world's rules says what somebody changed can't say, \
                      write or be known by, it holds now, whatever they type: put in \"tell\" what comes out of their mouth \
                      instead, and let people answer that, not what was meant. If they look at themselves, \"tell\" what \
                      the record says of the new body, part by part.";
        }
        if let Some(why) = &k.hitch {
            user += &format!("\nWHY THE PROGRAM DIDN'T SIMPLY DO IT: {why}\n");
        }
        let (told, rules) = if k.w.realm().is_some() { self.workings(&k.w) } else { Default::default() };
        user += &told;
        // Said last, because rules further up get lost in a long prompt.
        user += &format!(
            "\nTHE PLAYER TYPES: {}\n{waits}\nBefore you answer: fill \"goes\" if any part of their words has them set off for somewhere, or \
             sets going a boat or the like that they have got into, and do the rest \
             of what they say as well. If they want to be taken somewhere, and somebody has \
             agreed or been paid, they ARRIVE this turn, whatever was said before about tides, hours or waiting: put \
             the time in \"minutes\" and a \"move\" op (to: exit label or name of the place) in the ops. If what they \
             ask was already agreed, it now happens; don't agree again. When what they do meets one of the world's rules, it works now, with its op, whatever anybody present \
             would prefer. What the player only thinks or remembers, nobody hears. \
             People remember what they have seen, read and said here: they don't ask again.\n\nAnswer in JSON.",
            clip(input, 1000)
        );
        let ask = |user| Call {
            role: "referee",
            system: if k.w.realm().is_some() {
                self.written_system()
            } else {
                format!("{WORLD}\n{SHAPES}\n{REFEREE}\n{}", scene::outline(&k.w))
            },
            user,
            max_tokens: 5000,
            temperature: 0.7,
        };
        let mut v: Verdict = self.llm.json(ask(user.clone())).await?;
        let works = |v: &Verdict| {
            let named = v.rule.trim().trim_matches(['[', ']']);
            rules.iter().any(|(r, can)| *can && r.id == named)
        };
        if v.empty() && !works(&v) {
            // Most often it named a rule that can't be used yet, and left it at that.
            user += "\n\nYou were asked this once already and gave nothing that could be used. If you want to name a rule that is \
                     marked (not now), leave \"rule\" empty instead, and say in \"tell\" (under \"always\") what comes of trying.";
            v = self.llm.json(ask(user)).await?;
        }
        // One of the world's own rules, however it was put: it works as the world's author meant it to.
        let named = v.rule.trim().trim_matches(['[', ']']);
        if let Some((r, _)) = rules.iter().find(|(r, can)| *can && r.id == named) {
            self.fire(k, r).await;
            k.add(Event::TimePassed { minutes: 1 });
            self.others(k, true).await;
            return Ok(());
        }
        if v.empty() {
            return Err(anyhow!("the referee had no answer to that; try putting it another way"));
        }
        if v.cast.is_some() || v.attack.is_some() {
            // The rules settle blows and spells. Left in, these would make the same thing happen twice.
            v.check = None;
            let twice = ["change_form", "restore_form", "add_condition", "damage", "heal", "kill", "restore_power"];
            v.outcomes.always.ops.retain(|o| !twice.contains(&o.op.as_str()));
        }
        // Trying isn't reaching: a milestone counts only where the attempt has come off.
        let not_yet = |o: &mut Outcome| o.ops.retain(|o| o.op != "milestone");
        not_yet(&mut v.outcomes.failure);
        not_yet(&mut v.outcomes.disaster);
        if v.check.is_some() || v.possible == Some(false) {
            not_yet(&mut v.outcomes.always);
        }
        if near.is_some() {
            v.goes.clear();
            let o = &mut v.outcomes;
            for o in [&mut o.always, &mut o.triumph, &mut o.success, &mut o.failure, &mut o.disaster] {
                o.ops.retain(|o| {
                    let me = o.who.is_empty() || find(&k.w, &o.who).as_deref() == Some(PC);
                    !(o.op == "reveal_exit" || me && matches!(o.op.as_str(), "move" | "carry_off"))
                });
            }
        }
        // Setting out for somewhere that has just been given an open way in means going in.
        let first = input.split_whitespace().next().unwrap_or("").to_lowercase();
        let going = ["go", "enter", "walk", "run", "climb", "swim", "cross", "head", "crawl", "return", "ride"];
        if near.is_none() && v.goes.trim().is_empty() && going.contains(&first.as_str()) {
            let new = v.outcomes.always.ops.iter().find(|o| o.op == "reveal_exit" && o.barrier.is_empty());
            v.goes = new.map(|o| o.target.clone()).unwrap_or_default();
        }
        // Whoever builds what lies beyond a new way must know what the player was making for.
        let o = &mut v.outcomes;
        for op in [&mut o.always, &mut o.triumph, &mut o.success].into_iter().flat_map(|o| &mut o.ops) {
            if op.op == "reveal_exit" {
                op.text += &format!(" (The player typed: {})", clip(input, 120));
            }
        }
        // Said to be going, so they go, even if the ops forgot it.
        let gone = |o: &Outcome| o.ops.iter().any(|o| o.op == "move" || o.op == "carry_off");
        let all = [&v.outcomes.always, &v.outcomes.triumph, &v.outcomes.success, &v.outcomes.failure];
        if !v.goes.trim().is_empty() && v.possible != Some(false) && !all.into_iter().any(gone) {
            let op = Op { op: "move".into(), to: v.goes.clone(), ..Op::default() };
            if v.check.is_some() {
                v.outcomes.triumph.ops.push(op.clone());
                v.outcomes.success.ops.push(op);
            } else {
                v.outcomes.always.ops.push(op);
            }
        }
        // "A staircase climbs up the east side", but nobody listed it as a way out.
        if let Some(r) = k.w.here().filter(|_| k.w.realm().is_none()) {
            let desc = r.desc.to_lowercase();
            let climbs = ["stair", "ladder", "steps", "hatch", "trapdoor"].iter().any(|s| desc.contains(s));
            let o = &mut v.outcomes;
            for o in [&mut o.always, &mut o.triumph, &mut o.success] {
                let way = o
                    .ops
                    .iter()
                    .filter(|o| o.op == "move" && (o.who.is_empty() || o.who == PC))
                    .find_map(|o| world::direction(if o.to.is_empty() { &o.target } else { &o.to }));
                let Some(d) = way.filter(|d| !r.exits.iter().any(|x| x.label == **d)) else { continue };
                let told = desc.split(|c: char| !c.is_alphanumeric()).any(|w| w == d);
                let known = o.ops.iter().any(|o| o.op == "reveal_exit" && world::direction(&o.target) == Some(d));
                if (told || climbs && matches!(d, "up" | "down")) && !known {
                    let text = format!("what lies {d} from {}, as described there", r.name);
                    o.ops.insert(0, Op { op: "reveal_exit".into(), target: d.into(), text, ..Op::default() });
                }
            }
        }
        k.facts.push(format!("The player: {}", v.reading));
        let mut walk = None;
        let cfg = self.cfg.clone();
        let settle = |k: &mut Work, o: &Outcome, walk: &mut Option<usize>| {
            if !o.tell.is_empty() {
                k.facts.push(o.tell.clone());
            }
            // The body in the story's own change is settled, whatever the referee would make of it.
            let mine = |o: &&Op| {
                let whom = if o.target.is_empty() { &o.who } else { &o.target };
                o.op == "change_form" && (whom.is_empty() || find(&k.w, whom).as_deref() == Some(PC))
            };
            let due = k.w.awaited_change().filter(|_| o.ops.iter().any(|o| mine(&o)));
            let due = due.is_some();
            let ops: Vec<Op> = o.ops.iter().filter(|o| !due || !mine(o)).cloned().collect();
            let a = ops::apply_all(&k.w, &ops);
            k.extend(a.events);
            k.facts.extend(a.notes);
            k.change_now |= due;
            for r in a.refused {
                log_line(&cfg, &format!("refused: {r}"));
                k.facts.push(format!("BUT THIS DID NOT HAPPEN, so don't tell it: {r}"));
            }
            k.won |= a.won;
            k.died |= a.died;
            *walk = walk.or(a.walk);
        };
        if v.possible == Some(false) {
            k.facts.push(format!("It can't be done: {}", v.why_not));
            // Looking for a thing can still make the thing real.
            let keep = ["create_item", "learn"];
            let ops = v.outcomes.always.ops.iter().filter(|o| keep.contains(&o.op.as_str())).cloned().collect();
            settle(k, &Outcome { tell: String::new(), ops }, &mut walk);
        } else {
            settle(k, &v.outcomes.always, &mut walk);
            if let Some(c) = &v.check {
                let me = k.w.pc().clone();
                let foe = find(&k.w, &c.against).filter(|f| f != PC).and_then(|f| k.w.actors.get(&f)).cloned();
                let against = foe.as_ref().map(|f| (f, Stat::from_word(&c.against_stat).unwrap_or(Stat::Iq)));
                let stat = Stat::from_word(&c.stat).unwrap_or(Stat::Luck);
                let base = dice::difficulty(&c.difficulty);
                let r = dice::check(&mut k.rng, &clip(&v.reading, 80), stat, base, &me, against, &factors(&c.factors));
                let band = r.band;
                self.roll_line(k, r, "").await;
                let o = &v.outcomes;
                let (best, next) = match band {
                    Band::Triumph => (&o.triumph, &o.success),
                    Band::Success => (&o.success, &o.triumph),
                    Band::Failure => (&o.failure, &o.disaster),
                    Band::Disaster => (&o.disaster, &o.failure),
                };
                k.facts.push(format!("The attempt: {}.", band.name().to_uppercase()));
                settle(k, if best.blank() { next } else { best }, &mut walk);
                let by = match band {
                    Band::Triumph => 7,
                    Band::Success => 4,
                    _ => 1,
                };
                k.add(Event::XpGained { by });
            }
            if let Some(s) = v.attack.as_ref().filter(|s| !s.target.is_empty()) {
                match find(&k.w, &s.target).filter(|t| t != PC && k.w.people_here().iter().any(|a| a.id == *t)) {
                    Some(t) => self.strike(k, &t, &factors(&s.factors)).await,
                    None => k.facts.push("There is nobody like that here to fight.".into()),
                }
            }
            if let Some(s) = v.cast.as_ref().filter(|s| !s.spell.is_empty()) {
                let n = k.w.pc().spells.iter().position(|x| x.name.eq_ignore_ascii_case(&s.spell));
                let t = if s.target.is_empty() { Some(PC.to_string()) } else { find(&k.w, &s.target) };
                let near = |t: &Id| t == PC || k.w.people_here().iter().any(|a| a.id == *t);
                match (n, t.filter(near)) {
                    (Some(n), Some(t)) => self.spell(k, n, &t, &factors(&s.factors)).await,
                    (None, _) => k.facts.push("The player knows no such spell, and nothing comes of it.".into()),
                    _ => k.facts.push("The spell finds nobody to work on.".into()),
                }
            }
        }
        for p in v.people.iter().take(5) {
            let Some(a) = find(&k.w, &p.who).and_then(|i| k.w.actors.get(&i)).filter(|a| a.id != PC).cloned() else {
                continue;
            };
            if a.room != k.w.pc().room {
                k.facts.push(format!("{} is not here, and neither hears nor answers.", a.name));
                continue;
            }
            if a.dead || a.hp <= 0 {
                continue;
            }
            let mut s = format!("{}: {}", a.name, p.does);
            if !p.says.is_empty() {
                if a.can(Cap::Speak) {
                    s += &format!(" They say, in their own words: {}", p.says);
                    let fact = format!("{} said to the player: {}", a.name, clip(&p.says, 240));
                    k.add(Event::Learned { actor: a.id.clone(), fact });
                } else {
                    s += &format!(" They cannot speak, but convey: {}", p.says);
                }
            }
            k.facts.push(s);
            // An enemy who has only talked still gets their blow in.
            if a.mind.as_ref().is_none_or(|m| m.stance != Stance::Hostile) {
                k.busy.push(a.id.clone());
            }
        }
        k.add(Event::TimePassed { minutes: v.minutes.clamp(1, 600) as i64 });

        if let Some(x) = walk {
            let before = k.w.clone();
            // The room must exist before the telling begins, or a failure would leave half a turn.
            let label = before.here().and_then(|r| r.exits.get(x)).cloned();
            let ready = match &label {
                Some(Exit { to: ExitTo::Stub { .. }, label, .. }) => {
                    let (b, s) = self.await_room(&k.w, &before.here_id(), label).await?;
                    let (_, ev) = build::install_room(&k.w, &self.adv, &b, &s);
                    k.extend(ev);
                    true
                }
                Some(_) => true,
                None => false,
            };
            if let Some(dir) = label.as_ref().map(|x| x.label.clone()).filter(|_| k.w.realm().is_some()) {
                // The going is told by the place gone to.
                if k.facts.len() > 1 {
                    self.narrate(k, Some(&before)).await;
                }
                self.step(k, &dir).await;
                self.others(k, true).await;
                return Ok(());
            }
            k.facts.push("The player then leaves this place.".into());
            self.narrate(k, Some(&before)).await;
            if ready {
                k.facts.clear();
                self.walk(k, x).await?;
            }
            self.others(k, true).await;
        } else {
            let here = self.w.here_id();
            self.others(k, false).await;
            let carried_off = k.w.here_id() != here;
            let before = carried_off.then(|| self.w.clone());
            self.narrate(k, before.as_ref()).await;
            if k.died {
            } else if carried_off && k.w.realm().is_some() {
                self.come_in(k).await;
            } else if carried_off {
                self.arrive(k).await;
            }
        }
        Ok(())
    }

    /// Tells `k.facts` as a story. If the narrator can't be reached the facts are printed bare.
    async fn narrate(&mut self, k: &mut Work, as_of: Option<&World>) {
        let w = as_of.unwrap_or(&k.w);
        let user = format!(
            "{}\n\nTHE RECORD, as things stand now\n{}\nTHE PLAYER TYPED: {}\n\nWHAT HAPPENED, in order\n- {}\n\nTell it to the player as \"you\": {} is \"you\", \
             except when somebody says the name aloud. Speech goes in double quotation marks.\n",
            scene::recent(&self.line, 4, 500),
            scene::scene(w, false),
            k.shown.first().map(|s| s.text.as_str()).unwrap_or(""),
            k.facts.join("\n- "),
            w.pc().name
        );
        let call = Call {
            role: "narrator",
            system: format!("{WORLD}\n{NARRATOR}\n\nTONE: {}\n", w.outline.tone),
            user,
            max_tokens: 700,
            temperature: 0.9,
        };
        let text = self.stream(call).await;
        match text {
            Ok(text) => k.shown.push(Shown { style: Style::Text, text }),
            Err(_) => {
                let plain: Vec<String> = k
                    .facts
                    .iter()
                    .filter(|f| !f.starts_with("BUT THIS") && !f.starts_with("The player:"))
                    .map(|f| cap_first(f))
                    .collect();
                self.show(k, Style::Text, plain.join(" ")).await;
            }
        }
    }
    async fn stream(&self, call: Call) -> Result<String> {
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let out = self.out.clone();
        let show = async move {
            let mut open = false;
            while let Some(d) = rx.recv().await {
                let d = if open { d } else { d.trim_start().to_string() };
                if d.is_empty() {
                    continue;
                }
                if !open {
                    out.busy(None).await;
                    out.send(UiEvent::StreamStart { style: Style::Text }).await;
                    open = true;
                }
                let clean: String = quoted(&d).chars().filter(|c| !c.is_control() || *c == '\n').collect();
                out.send(UiEvent::StreamDelta { text: clean }).await;
            }
            if open {
                out.send(UiEvent::StreamEnd).await;
            }
        };
        let ask = async {
            let tx = tx;
            let mut on = |d: &str| {
                let _ = tx.send(d.to_string());
            };
            self.llm.stream(call, &mut on).await
        };
        let (r, _) = tokio::join!(ask, show);
        Ok(clip(&quoted(&r?), 6000))
    }

    /// What follows from the turn: falling, rising, scoring, winning.
    async fn wrap_up(&mut self, k: &mut Work) -> Result<()> {
        // The change is what the first milestone waits for, however it came about.
        if k.w.outline.change.is_some()
            && k.w.pc().form.is_some()
            && let Some(m) = k.w.outline.milestones.first().filter(|m| !m.done)
        {
            let id = m.id.clone();
            k.extend(vec![Event::MilestoneDone { id }, Event::XpGained { by: 30 }]);
        }
        let met: Vec<Event> = if k.w.lit() {
            k.w.people_here()
                .iter()
                .filter(|a| a.mind.as_ref().is_some_and(|m| !m.met))
                .map(|a| Event::Met { actor: a.id.clone() })
                .collect()
        } else {
            vec![]
        };
        k.extend(met);
        if k.w.pc().hp <= 0 {
            self.fall(k).await;
        }
        let pc = k.w.pc();
        if pc.xp >= World::xp_for(pc.level) && pc.hp > 0 && k.w.ended.is_none() {
            let stat = k.rolls.last().map(|r| r.stat).unwrap_or(Stat::Vitality);
            k.add(Event::LevelGained { stat });
            let line = format!("[You have reached level {}. Your {} goes up.]", k.w.pc().level, stat.name());
            self.show(k, Style::Notice, line).await;
        }
        let gained = k.w.score - self.w.score;
        if gained != 0 {
            let s = if gained.abs() == 1 { "" } else { "s" };
            let way = if gained > 0 { "up" } else { "down" };
            self.show(k, Style::Notice, format!("[Your score has just gone {way} by {} point{s}.]", gained.abs()))
                .await;
        }
        if k.won && k.w.ended.is_none() && k.w.realm().is_none() {
            self.finish(k).await;
        }
        Ok(())
    }
    async fn finish(&mut self, k: &mut Work) {
        self.out.busy(Some("Writing the ending")).await;
        let user = format!(
            "GOAL: {}\nPOSSIBLE ENDINGS: {}\n{}\n{}\n{}\nWHAT HAS JUST HAPPENED\n{}\n",
            k.w.outline.goal,
            k.w.outline.endings.join(" / "),
            scene::milestones(&k.w),
            self.context(&k.w, 6),
            scene::scene(&k.w, true),
            k.shown.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join("\n"),
        );
        let system = format!("{WORLD}\n{ENDING}\n{}", scene::outline(&k.w));
        let r = self.stream(Call { role: "ending", system, user, max_tokens: 1000, temperature: 0.9 }).await;
        let text = match r {
            Ok(t) => {
                k.shown.push(Shown { style: Style::Text, text: t.clone() });
                t
            }
            Err(_) => {
                let t = format!("It is done. {}", k.w.outline.goal);
                self.show(k, Style::Text, t.clone()).await;
                t
            }
        };
        k.add(Event::Ended { how: Ending::Won, text });
        self.show(k, Style::Title, "**** You have won ****").await;
        self.show(k, Style::Notice, score_line(&k.w)).await;
        self.show(k, Style::Notice, "You can go on exploring as long as you like, /replay the story or /export it. Whenever you are ready, /sequel begins the next book.").await;
    }

    /// The player has no hit points left. Usually that is the start of worse trouble, not the end.
    async fn fall(&mut self, k: &mut Work) {
        let old_foes: Vec<Id> = self.w.foes_here().iter().map(|a| a.id.clone()).collect();
        let deadly =
            k.w.foes_here()
                .iter()
                .any(|f| f.mind.as_ref().is_some_and(|m| m.deadly) && old_foes.contains(&f.id) && !k.moved);
        let limit = if k.w.outline.danger == "harsh" { 18 } else { 13 } - dice::bonus(k.w.pc().stat(Stat::Luck)) / 2;
        if deadly && k.w.outline.danger != "gentle" && k.rng.two_d20() < limit {
            k.add(Event::Died { actor: PC.into() });
            k.add(Event::Ended { how: Ending::Died, text: String::new() });
            self.show(k, Style::Title, "**** You have died ****").await;
            self.show(k, Style::Notice, score_line(&k.w)).await;
            self.show(
                k,
                Style::Notice,
                "/undo takes back the last turn, /restore goes to a saved point, /restart begins again.",
            )
            .await;
            return;
        }
        self.out.busy(Some("You are not dead")).await;
        let user = format!(
            "HOW THIS ADVENTURE TREATS DEFEAT: {}\n{}\n{}\nWHAT HAS JUST HAPPENED\n{}\n\nAnswer in JSON.",
            k.w.outline.defeat,
            scene::elsewhere(&k.w),
            scene::scene(&k.w, true),
            k.facts.join("\n")
        );
        let system = format!("{WORLD}\n{SHAPES}\n{DEFEAT}\n{}", scene::outline(&k.w));
        let call = Call { role: "defeat", system, user, max_tokens: 1500, temperature: 0.9 };
        let here = k.w.here_id();
        let foes: Vec<Id> = k.w.foes_here().iter().map(|a| a.id.clone()).collect();
        let answer = self.llm.json::<Beaten>(call).await.ok().filter(|o| !o.tell.is_empty());
        k.facts.clear();
        match answer {
            Some(o) => {
                let ok = ["carry_off", "take", "add_condition", "change_form", "change_feeling", "set_stance", "learn"];
                let ops: Vec<Op> = o.ops.into_iter().filter(|o| ok.contains(&o.op.as_str())).take(4).collect();
                let a = ops::apply_all(&k.w, &ops);
                k.facts.push(format!("The player goes down, beaten but alive. Then: {}", o.tell));
                k.extend(a.events);
                k.facts.extend(a.notes);
                k.facts.extend(a.refused.into_iter().map(|r| format!("BUT THIS DID NOT HAPPEN: {r}")));
                if let Some(room) = find(&k.w, &o.wakes).filter(|r| k.w.rooms.contains_key(r) && *r != k.w.here_id()) {
                    k.add(Event::ActorMoved { actor: PC.into(), room });
                }
                let name = k.w.here().map(|r| r.name.clone()).unwrap_or_default();
                k.facts.push(format!(
                    "They come round in this place, and the telling ends there and nowhere else: {name}."
                ));
            }
            None => {
                let safe = k.w.rooms.values().find(|r| r.visited && r.id != here).map(|r| r.id.clone());
                if let Some(room) = safe {
                    k.add(Event::ActorMoved { actor: PC.into(), room });
                }
                k.facts.push("The player goes down, beaten, and wakes later somewhere safer, sore and alone.".into());
            }
        }
        let back = (k.w.pc().max_hp() / 3).max(1);
        k.add(Event::HpChanged { actor: PC.into(), by: back });
        let until = Some(k.w.clock + 240);
        let mods = BTreeMap::from([(Stat::Strength, -2), (Stat::Agility, -2)]);
        let desc = "aching from a beating".to_string();
        let battered = Condition { name: "battered".into(), desc, mods, blocks: vec![], until };
        k.add(Event::ConditionAdded { actor: PC.into(), condition: battered });
        // Whoever did it has made their point.
        for f in foes {
            k.add(Event::Beaten { actor: f });
        }
        k.add(Event::TimePassed { minutes: 60 });
        self.narrate(k, None).await;
        if k.w.here_id() != here {
            self.arrive(k).await;
        }
    }

    // ---------------------------------------------------------------- between turns

    pub async fn between_turns(&mut self) {
        while let Some(b) = self.deferred.pop_front() {
            self.receive(b).await;
        }
        // A world written in advance needs no more making.
        if self.w.realm().is_none() {
            self.build_ahead().await;
            self.start_minds();
            self.start_summary();
            self.start_repair();
        }
        self.paint().await;
    }

    fn brief(&self, w: &World, from: &str, label: &str) -> Brief {
        let reserved: Vec<&String> = self.building.values().flatten().collect();
        let waiting: Vec<&Seed> = w.unplaced().into_iter().filter(|s| !reserved.contains(&&s.name)).collect();
        let coming_key = reserved.len();
        let plain = w.rooms.values().filter(|r| r.plot.is_empty()).count() + self.building.len() - coming_key;
        let key = w.rooms.len() + self.building.len() - plain;
        let loose = w.open_roads().saturating_sub(self.building.len());
        let due = plain >= key || w.full() || loose <= 1;
        // An exit that is known to lead somewhere leads there, whatever is due.
        let place = w.rooms.get(from).and_then(|r| r.exits.iter().find(|x| x.label == label)).map(|x| match &x.to {
            ExitTo::Stub { place, .. } => place.as_str(),
            _ => "",
        });
        let named = waiting.iter().find(|s| Some(s.name.as_str()) == place);
        // "The alder hut" is the alder hut, not whichever place the story wants next.
        // And "a ladder to the hold" goes to the hold.
        let told = place.is_some_and(str::is_empty)
            && w.rooms
                .get(from)
                .and_then(|r| r.exits.iter().find(|x| x.label == label))
                .is_some_and(|x| !x.hint.is_empty());
        let itself = build::names_a_place(label) || told && matches!(label, "up" | "down" | "out");
        // Nor does a key place turn up on the wrong side of the world from where it is known to be.
        let lie = map::Bearings::beyond(w, &build::chart(&self.adv, w), from, label);
        // Where the author has said how to get to it, that is how: the road to the village is no way into the scullery.
        // Should the hero ever be shut in, `build::road` makes a way.
        let next = waiting
            .iter()
            .find(|s| build::free(&self.adv, w, &s.name) && (!lie.knows(&s.name) || lie.allows(label, &s.name)));
        let seed = named.or(next.filter(|_| due && !itself)).map(|s| (*s).clone());
        let n = w.rooms.len() + self.building.len();
        let exits = if w.full() && waiting.is_empty() {
            0
        } else if w.full() || loose > 6 {
            1
        } else {
            1 + n % 2
        };
        Brief { from: Some((from.into(), label.into())), seed, kind: build::kind_for(n, w), exits }
    }
    /// The world with what is being built already pencilled in, so that rooms made at the same time know of each other.
    fn pencilled(&self, w: &World) -> World {
        let mut w = w.clone();
        for ((room, label), seed) in &self.building {
            let old = w.rooms.get(room).and_then(|r| r.exits.iter().find(|x| x.label == *label)).cloned();
            let (Some(seed), Some(x)) = (seed, old) else { continue };
            if let ExitTo::Stub { hint, .. } = &x.to {
                let exit = Exit { to: ExitTo::Stub { hint: hint.clone(), place: seed.clone() }, ..x.clone() };
                w.apply(&Event::ExitSet { room: room.clone(), exit });
            }
        }
        w
    }
    fn start_room(&mut self, w: &World, from: &str, label: &str) {
        if let Some(b) = self.reserve(w, from, label) {
            self.launch(w, b);
        }
    }
    fn reserve(&mut self, w: &World, from: &str, label: &str) -> Option<Brief> {
        let at = (from.to_string(), label.to_string());
        if self.building.contains_key(&at) {
            return None;
        }
        let brief = self.brief(&self.pencilled(w), from, label);
        self.building.insert(at, brief.seed.as_ref().map(|s| s.name.clone()));
        Some(brief)
    }
    fn launch(&self, w: &World, brief: Brief) {
        let w = self.pencilled(w);
        let (llm, adv, w, bg, epoch) = (self.llm.clone(), self.adv.clone(), w, self.bg.clone(), self.epoch);
        tokio::spawn(async move {
            let result = build::room(&llm, &adv, &w, &brief, "").await;
            let _ = bg.send(Bg::Room { epoch, brief, result });
        });
    }
    /// Every way out of here gets something at the end of it before the player looks.
    async fn build_ahead(&mut self) {
        let chart = build::chart(&self.adv, &self.w);
        if let Err(e) = self.settle(build::join_up(&self.w, &chart)) {
            log_line(&self.cfg, &format!("joining rooms: {e:#}"));
        }
        // Old saves too can be shut in with half the story out of reach.
        if self.building.is_empty()
            && self.w.ended.is_none()
            && let Some((way, place, e)) = build::road(&self.w, &self.w.here_id())
            && self.settle(vec![e]).is_ok()
        {
            self.say_later(
                Style::Text,
                format!("You notice a way {way} from here that you had missed. It leads to {place}."),
            )
            .await;
        }
        let w = self.w.clone();
        let Some(r) = w.here() else { return };
        let mut briefs = vec![];
        for x in r.exits.iter().filter(|x| matches!(x.to, ExitTo::Stub { .. })) {
            // Somebody else's exit is already being built into the same place: join up when it is done.
            if let ExitTo::Stub { place, .. } = &x.to
                && !place.is_empty()
                && self.building.values().flatten().any(|p| p == place)
            {
                continue;
            }
            let tried = self.failed_rooms.get(&(r.id.clone(), x.label.clone())).copied().unwrap_or(0);
            if tried < 2 {
                briefs.extend(self.reserve(&w, &r.id, &x.label));
            }
        }
        // All are settled on before any is described.
        for b in briefs {
            self.launch(&w, b);
        }
    }
    async fn await_room(&mut self, w: &World, from: &str, label: &str) -> Result<(Brief, RoomSpec)> {
        self.out.busy(Some("Finding out what lies that way")).await;
        for again in 0..3 {
            self.start_room(w, from, label);
            while let Some(b) = self.inbox.recv().await {
                match b {
                    Bg::Room { epoch, brief, result }
                        if epoch == self.epoch && brief.from.as_ref().is_some_and(|f| f.0 == from && f.1 == label) =>
                    {
                        self.building.remove(&(from.to_string(), label.to_string()));
                        match result {
                            // The place may have turned up elsewhere in the meantime.
                            Ok(_) if brief.seed.as_ref().is_some_and(|s| w.find_by_plot(&s.name).is_some()) => break,
                            Ok(s) if again == 0 && build::outdated(w, &self.adv, &brief, &s) => break,
                            Ok(s) => {
                                let s = build::straightened(w, &self.adv, &brief, s);
                                return Ok((brief, s));
                            }
                            Err(e) => return Err(e.context("finding out what lies that way")),
                        }
                    }
                    other => self.deferred.push_back(other),
                }
            }
        }
        Err(anyhow!("that way could not be built"))
    }

    fn start_minds(&mut self) {
        if self.thinking || self.idle.is_empty() || self.w.ended.is_some() {
            return;
        }
        let w = &self.w;
        let near = |id: &Id| w.actors.get(id).is_some_and(|a| a.room.as_deref() == Some(&w.here_id()));
        let mut who: Vec<Id> =
            self.idle
                .iter()
                .filter(|i| {
                    w.actors.get(*i).and_then(|a| a.mind.as_ref()).is_some_and(|m| {
                        m.plan.is_empty() && (m.last_plan == 0 || w.turn.saturating_sub(m.last_plan) >= 4)
                    })
                })
                .cloned()
                .collect();
        who.sort_by_key(|i| !near(i));
        who.truncate(4);
        if who.is_empty() {
            return;
        }
        let (day, time) = w.day_and_time();
        let mut u = format!("NOW: day {day}, {time}.\n\nPLACES\n");
        for r in w.rooms.values() {
            u += &format!("[{}] {}\n", r.id, r.name);
        }
        u += "\nTHINGS LYING ABOUT\n";
        for i in w.items.values().filter(|i| i.portable) {
            if let Holder::Room(r) = &i.holder {
                u += &format!("[{}] {} in {r}\n", i.id, i.name);
            }
        }
        u += &format!("\nPEOPLE\n[pc] {}, the player, at {}\n", w.pc().name, w.here_id());
        for a in w.actors.values().filter(|a| a.id != PC && !a.dead) {
            u += &format!("[{}] {} at {}\n", a.id, a.name, a.room.clone().unwrap_or_default());
        }
        u += "\nPLAN FOR THESE\n";
        for a in who.iter().filter_map(|i| w.actors.get(i)) {
            let m = a.mind.clone().unwrap_or_default();
            let has: Vec<String> = w.carried(&a.id).iter().map(|i| format!("[{}] {}", i.id, i.name)).collect();
            let knows: Vec<&str> = m.knows.iter().rev().take(6).map(String::as_str).collect();
            u += &format!(
                "[{}] {}, {}, a {}. {} Wants: {} Lately: {} {:?} to the player, feeling {:+}. Knows: {} Has: {}\n",
                a.id,
                a.name,
                a.class,
                a.body().species,
                m.personality,
                m.motive,
                m.goal,
                m.stance,
                m.feeling,
                knows.join("; "),
                scene::list(&has)
            );
        }
        u += "\nAnswer in JSON.";
        let system = format!("{WORLD}\n{MINDS}\n{}", scene::outline(w));
        let (llm, bg, epoch) = (self.llm.clone(), self.bg.clone(), self.epoch);
        self.thinking = true;
        tokio::spawn(async move {
            let call = Call { role: "minds", system, user: u, max_tokens: 2000, temperature: 0.9 };
            let result = llm.json(call).await;
            let _ = bg.send(Bg::Minds { epoch, who, result });
        });
    }
    fn start_summary(&mut self) {
        let last = self.store.summary(&self.line);
        let now = self.line.last().map(|t| t.seq).unwrap_or(0);
        if self.summarising || now - last.1 < SUMMARISE_EVERY {
            return;
        }
        let user = format!(
            "SO FAR\n{}\n\n{}\nAnswer in JSON.",
            last.0,
            scene::recent(&self.line, (now - last.1) as usize + 1, 900)
        );
        let (llm, bg, epoch) = (self.llm.clone(), self.bg.clone(), self.epoch);
        self.summarising = true;
        tokio::spawn(async move {
            let call = Call { role: "summary", system: SUMMARY.into(), user, max_tokens: 900, temperature: 0.3 };
            let result = llm.json(call).await;
            let _ = bg.send(Bg::Summary { epoch, result });
        });
    }
    fn start_judge(&mut self) {
        if self.judging {
            return;
        }
        let screen = self.context(&self.w, 5);
        let user = format!(
            "{}\n{}\n{screen}\n{}\nAnswer in JSON.",
            scene::milestones(&self.w),
            scene::elsewhere(&self.w),
            scene::scene(&self.w, true)
        );
        let system = format!("{JUDGE}\n{}", scene::outline(&self.w));
        let (llm, bg, epoch) = (self.llm.clone(), self.bg.clone(), self.epoch);
        self.judging = true;
        tokio::spawn(async move {
            let result = llm.json(Call { role: "judge", system, user, max_tokens: 600, temperature: 0.0 }).await;
            let _ = bg.send(Bg::Judge { epoch, screen, result });
        });
    }
    fn start_repair(&mut self) {
        let stuck = self.w.stuck();
        if self.repairing || stuck.is_empty() || self.w.ended.is_some() || self.w.epilogue {
            return;
        }
        let names: Vec<String> = stuck.iter().map(|m| format!("[{}] {}", m.id, m.title)).collect();
        let seeds: Vec<String> = self.w.outline.places.iter().map(|s| s.name.clone()).collect();
        let user = format!(
            "STUCK: {}\n{}\n{}\n{}\nSTORY PLACES: {}\nAnswer in JSON.",
            names.join("; "),
            scene::milestones(&self.w),
            scene::elsewhere(&self.w),
            self.context(&self.w, 4),
            seeds.join(", ")
        );
        let system = format!("{WORLD}\n{REPAIR}\n{}", scene::outline(&self.w));
        let (llm, bg, epoch) = (self.llm.clone(), self.bg.clone(), self.epoch);
        self.repairing = true;
        tokio::spawn(async move {
            let result = llm.json(Call { role: "repair", system, user, max_tokens: 900, temperature: 0.7 }).await;
            let _ = bg.send(Bg::Repair { epoch, result });
        });
    }

    /// Takes in something finished in the background.
    pub async fn receive(&mut self, b: Bg) {
        if let Err(e) = self.receive_inner(b).await {
            self.out.notice(format!("[{e:#}]")).await;
        }
        let _ = self.store.log_calls(&self.llm.drain_log());
    }
    async fn receive_inner(&mut self, b: Bg) -> Result<()> {
        match b {
            Bg::Room { epoch, brief, result } if epoch == self.epoch => {
                let Some(at) = brief.from.clone() else { return Ok(()) };
                self.building.remove(&at);
                let open =
                    self.w.rooms.get(&at.0).is_some_and(|r| {
                        r.exits.iter().any(|x| x.label == at.1 && matches!(x.to, ExitTo::Stub { .. }))
                    });
                let taken = brief.seed.as_ref().is_some_and(|s| self.w.find_by_plot(&s.name).is_some());
                match result {
                    // The world has grown another way since this was begun. Once more, knowing better.
                    Ok(s)
                        if open
                            && !taken
                            && build::outdated(&self.w, &self.adv, &brief, &s)
                            && self.rebuilt.insert(at.clone()) =>
                    {
                        let w = self.w.clone();
                        self.start_room(&w, &at.0, &at.1);
                    }
                    Ok(s) if open && !taken => {
                        let s = build::straightened(&self.w, &self.adv, &brief, s);
                        let (_, ev) = build::install_room(&self.w, &self.adv, &brief, &s);
                        self.settle(ev)?;
                        self.paint().await;
                    }
                    // Quietly tried again on the next turn, or when the player goes that way.
                    Err(_) => *self.failed_rooms.entry(at).or_default() += 1,
                    _ => {}
                }
            }
            Bg::Minds { epoch, who, result } if epoch == self.epoch => {
                self.thinking = false;
                let answers = result.map(|r| r.people).unwrap_or_default();
                let mut ev = vec![];
                for id in who {
                    self.idle.remove(&id);
                    let mine = answers.iter().find(|a| find(&self.w, &a.who).as_ref() == Some(&id));
                    let mut plan: Vec<Step> = vec![];
                    for s in mine.map(|m| m.plan.as_slice()).unwrap_or_default().iter().take(5) {
                        let Some(act) = act(&s.act) else { continue };
                        let target = find(&self.w, &s.target).unwrap_or_default();
                        let to = find(&self.w, &s.to).unwrap_or_default();
                        let w = &self.w;
                        let me = w.actors.get(&id);
                        let may = |r: Option<Id>| {
                            r.zip(me)
                                .is_some_and(|(r, a)| a.room.as_ref() == Some(&r) || tidy::may_go(w, &self.adv, a, &r))
                        };
                        let ok = match act {
                            Act::Go => may(Some(target.clone())),
                            Act::Fetch
                                if w.awaited_change()
                                    .is_some_and(|c| w.find_by_plot(&c.cause).as_ref() == Some(&target)) =>
                            {
                                false
                            }
                            Act::Fetch => w.items.contains_key(&target) && may(w.room_of(&target)),
                            Act::Talk | Act::Follow if target == PC => {
                                me.is_some_and(|a| a.form.is_none() || a.room == w.pc().room)
                            }
                            Act::Talk if w.actors.get(&target).is_none_or(|b| !may(b.room.clone())) => false,
                            Act::Give => w.items.contains_key(&target) && w.actors.contains_key(&to),
                            Act::Talk | Act::Follow | Act::Attack => w.actors.contains_key(&target) && target != id,
                            _ => true,
                        };
                        if ok {
                            let turns = s.turns.clamp(1, 20) as u32;
                            plan.push(Step { act, target, to, turns, shown: clip(&s.shown, 100) });
                        }
                    }
                    if plan.is_empty() {
                        let (target, to, shown) = (String::new(), String::new(), String::new());
                        plan.push(Step { act: Act::Wait, target, to, turns: 8, shown });
                    }
                    let goal = mine.map(|m| clip(&m.goal, 200)).unwrap_or_default();
                    ev.push(Event::PlanSet { actor: id, goal, plan, turn: self.w.turn });
                }
                self.settle(ev)?;
            }
            Bg::Summary { epoch, result } if epoch == self.epoch => {
                self.summarising = false;
                if let Ok(s) = result
                    && !s.summary.is_empty()
                {
                    self.store.note(&s.summary)?;
                }
            }
            Bg::Judge { epoch, screen, result } if epoch == self.epoch => {
                self.judging = false;
                let ops: Vec<Op> = result
                    .map(|r| r.done)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|m| proven(&m.seen, &screen))
                    .map(|m| Op { op: "milestone".into(), target: m.id, ..Op::default() })
                    .collect();
                let a = ops::apply_all(&self.w, &ops);
                if a.events.is_empty() || self.w.ended.is_some() {
                    return Ok(());
                }
                let before = self.w.score;
                self.settle(a.events)?;
                let n = self.w.score - before;
                self.say_later(Style::Notice, format!("[Your score has just gone up by {n} points.]")).await;
                self.status().await;
                if a.won {
                    let mut k = self.work("");
                    k.shown.clear();
                    k.won = true;
                    self.finish(&mut k).await;
                    self.commit(k, "")?;
                    self.out.busy(None).await;
                }
            }
            Bg::Repair { epoch, result } if epoch == self.epoch => {
                self.repairing = false;
                let o = &self.w.outline;
                let known = |n: &String| {
                    o.places.iter().chain(&o.items).chain(&o.people).any(|s| s.name.eq_ignore_ascii_case(n))
                };
                let mut ev: Vec<Event> = result
                    .map(|r| r.routes)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|r| !r.how.is_empty() && o.milestones.iter().any(|m| m.id == r.milestone))
                    .map(|r| Event::RouteAdded {
                        milestone: r.milestone,
                        route: Route {
                            how: clip(&r.how, 400),
                            needs: r.needs.into_iter().filter(known).collect(),
                            violent: false,
                        },
                    })
                    .collect();
                if ev.is_empty() {
                    // Leave the way open and let the referee judge it.
                    for m in self.w.stuck() {
                        let how = format!("any sensible way to bring this about: {}", m.when);
                        let route = Route { how, needs: vec![], violent: false };
                        ev.push(Event::RouteAdded { milestone: m.id.clone(), route });
                    }
                }
                self.settle(ev)?;
            }
            Bg::Painted { key, result } => match (result, self.asked.take_if(|a| a.key == key)) {
                // The story may have gone on since: it belongs where it began.
                (Ok(()), Some(a)) => self.hang_at(&key, a.turn, a.caption, true).await?,
                (Ok(()), None) if key == self.wanted => self.hang(&key).await?,
                (Ok(()), None) => {}
                // The pictures of places are made by other means, and go on.
                (Err(e), Some(_)) if self.cfg.pictures.by_codex() => {
                    self.out.notice(format!("[That picture could not be drawn: {e}.]")).await;
                }
                (Err(e), _) if !self.picture_trouble => {
                    self.picture_trouble = true;
                    self.out.notice(format!("[No pictures: {e}. The story goes on without them.]")).await;
                }
                (Err(_), _) => {}
            },
            _ => {}
        }
        Ok(())
    }

    // ---------------------------------------------------------------- pictures

    /// Shows a finished picture and remembers that this turn had it.
    async fn hang(&mut self, key: &str) -> Result<()> {
        let caption = self.w.here().map(|r| r.name.clone()).unwrap_or_default();
        let turn = self.line.last().map_or(0, |t| t.id);
        self.hang_at(key, turn, caption, false).await
    }
    async fn hang_at(&mut self, key: &str, turn: i64, caption: String, asked: bool) -> Result<()> {
        let file = format!("{key}.jpg");
        let path = Some(self.store.images().join(&file));
        self.out.send(UiEvent::Picture { path, caption: caption.clone(), asked }).await;
        if let Some(t) = self.line.iter_mut().find(|t| t.id == turn) {
            self.store.set_picture(t.id, &file, &caption)?;
            (t.picture, t.caption) = (file, caption);
        }
        Ok(())
    }
    /// The same place looking the same way has the same key, and so the same picture.
    fn job(&self, w: &World) -> Job {
        let prompt = scene::picture_notes(w);
        let key = format!("{}-{:016x}", w.here_id(), Rng::keyed(3, 0, &prompt).draw());
        let file = self.store.images().join(format!("{key}.jpg"));
        Job {
            key,
            prompt,
            teller: Some((self.llm.clone(), scene::in_style(w, ""))),
            file,
            asked: false,
            done: self.bg.clone(),
        }
    }
    /// The newest picture there is of this place.
    fn last_picture(&self) -> Option<String> {
        let prefix = format!("{}-", self.w.here_id());
        let files = std::fs::read_dir(self.store.images()).ok()?;
        files
            .flatten()
            .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.file_name().into_string().ok()?)))
            .filter(|(_, n)| n.starts_with(&prefix) && n.ends_with(".jpg"))
            .max()
            .map(|(_, n)| n.trim_end_matches(".jpg").to_string())
    }
    /// On coming to a place, its picture: the one there is if it looks the same, a new one if it has changed.
    /// Then those of the places next door, so that walking into one shows its picture at once.
    /// Staying put draws nothing. A service that costs money draws only for [`Game::illustrate`].
    pub async fn paint(&mut self) {
        if self.cfg.pictures.mode == "off" || self.viewers == 0 {
            return;
        }
        let free = self.cfg.pictures.mode == "auto" && !self.cfg.pictures.paid() && !self.picture_trouble;
        let here = (self.w.here_id(), self.w.lit());
        let mut jobs = vec![];
        if self.pictured.as_ref() != Some(&here) {
            self.pictured = Some(here);
            self.ahead.clear();
            let now = self.job(&self.w);
            // Until a new one is ready, an older picture of the same place is better than the last place's.
            let ready = if now.file.exists() { Some(now.key.clone()) } else { self.last_picture() };
            match ready {
                Some(key) => {
                    let _ = self.hang(&key).await;
                }
                None if !free => {
                    self.out.send(UiEvent::Picture { path: None, caption: String::new(), asked: false }).await
                }
                None => {}
            }
            self.wanted = now.key.clone();
            if free && !now.file.exists() {
                jobs.push(now);
            }
        } else if !free {
            return;
        }
        if free && let Some(r) = self.w.here() {
            for x in &r.exits {
                if let ExitTo::Room { id } = &x.to
                    && !self.ahead.contains(id)
                {
                    let mut w = self.w.clone();
                    w.apply(&Event::ActorMoved { actor: PC.into(), room: id.clone() });
                    let j = self.job(&w);
                    if !j.file.exists() {
                        jobs.push(j);
                    }
                }
            }
            let next = r.exits.iter().filter_map(|x| match &x.to {
                ExitTo::Room { id } => Some(id.clone()),
                _ => None,
            });
            self.ahead.extend(next);
        }
        if !jobs.is_empty() {
            self.painter.want(jobs);
        }
    }
    /// A picture of this moment and all that led to it, because the player asked. Asking again draws another.
    pub async fn illustrate(&mut self) -> &'static str {
        if self.asked.is_some() && self.cfg.pictures.by_codex() {
            return "[Still drawing the last one.]";
        }
        self.picture_trouble = false;
        self.out.busy(Some("Composing the picture")).await;
        let user = format!("{}\n{}\nAnswer in JSON.", self.context(&self.w, 8), scene::scene(&self.w, false));
        let call = Call { role: "picture", system: PICTURE.into(), user, max_tokens: 400, temperature: 0.7 };
        let told: PictureAnswer = self.llm.json(call).await.unwrap_or_default();
        self.out.busy(None).await;
        // Already in the painter's words, unless there was no answer.
        let (prompt, teller) = if told.picture.is_empty() {
            let j = self.job(&self.w);
            (j.prompt, j.teller)
        } else {
            (scene::in_style(&self.w, &clip(&told.picture, 900)), None)
        };
        let turn = self.line.last().map_or(0, |t| t.id);
        let images = self.store.images();
        let name = |n: usize| format!("{}-told-{turn}-{n}", self.w.here_id());
        let key = (1..).map(name).find(|k| !images.join(format!("{k}.jpg")).exists()).unwrap_or_default();
        self.wanted = key.clone();
        let caption = self.w.here().map(|r| r.name.clone()).unwrap_or_default();
        self.asked = Some(Asked { key: key.clone(), turn, caption });
        self.pictured = Some((self.w.here_id(), self.w.lit()));
        let file = images.join(format!("{key}.jpg"));
        self.painter.want(vec![Job { key, prompt, teller, file, asked: true, done: self.bg.clone() }]);
        if self.cfg.pictures.by_codex() {
            "[Drawing the story as it stands. It takes about a minute; go on meanwhile.]"
        } else {
            "[Drawing the story as it stands.]"
        }
    }
    /// Shows the last picture once more. False if there has been none.
    pub async fn picture_again(&mut self) -> bool {
        let file = |t: &&crate::store::Turn| self.store.images().join(&t.picture);
        let Some(t) = self.line.iter().rev().find(|t| !t.picture.is_empty() && file(t).exists()) else { return false };
        self.out.send(UiEvent::Picture { path: Some(file(&t)), caption: t.caption.clone(), asked: true }).await;
        true
    }
    /// Tries again after trouble, or after pictures have been turned back on.
    pub fn retry_pictures(&mut self) {
        self.picture_trouble = false;
        self.pictured = None;
    }

    // ---------------------------------------------------------------- moving about in history

    pub fn undo(&mut self) -> Result<bool> {
        let Some(p) = self.line.last().and_then(|t| t.parent) else { return Ok(false) };
        self.store.set_head(p)?;
        self.reload()?;
        Ok(true)
    }
    pub fn go_to(&mut self, turn: i64) -> Result<()> {
        self.store.set_head(turn)?;
        self.reload()
    }
    pub fn hint(&mut self) -> Result<String> {
        if self.w.epilogue || self.w.ended.is_some() {
            return Ok("The story is over. There is nothing left to hint at.".into());
        }
        let Some(m) = self.w.next_milestone() else { return Ok("You need no hints.".into()) };
        let hints = &m.hints;
        let n = self.w.hints.min(hints.len().saturating_sub(1));
        let text = hints.get(n).cloned().unwrap_or_else(|| m.title.clone());
        let more = if n + 1 < hints.len() {
            " (/hint again for a plainer one)".to_string()
        } else {
            let unseen: Vec<&str> = self.w.unplaced().iter().map(|p| p.name.as_str()).collect();
            if unseen.is_empty() { String::new() } else { format!("\nYou have yet to see: {}.", unseen.join(", ")) }
        };
        self.settle(vec![Event::HintGiven])?;
        Ok(format!("{text}{more}"))
    }
}

/// Standard error would land in the middle of the player's screen.
/// Some answers set speech in asterisks.
fn quoted(s: &str) -> String {
    s.replace("**", "").replace('*', "\"")
}
fn log_line(cfg: &Config, what: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(cfg.data_dir.join("engine.log")) {
        let _ = writeln!(f, "{what}");
    }
}
fn number(n: u32) -> String {
    let words = ["ONE", "TWO", "THREE", "FOUR", "FIVE", "SIX", "SEVEN", "EIGHT", "NINE", "TEN"];
    words.get(n as usize - 1).map(|w| w.to_string()).unwrap_or(n.to_string())
}
pub fn score_line(w: &World) -> String {
    let rank = if w.rank().is_empty() { String::new() } else { format!(" This gives you the rank of {}.", w.rank()) };
    format!("Your score is {} of a possible {}, in {} moves.{rank}", w.score, w.max_score(), w.turn)
}
pub fn who(w: &World) -> String {
    let v: Vec<String> = w
        .actors
        .values()
        .filter(|a| a.mind.as_ref().is_some_and(|m| m.met))
        .map(|a| {
            let m = a.mind.clone().unwrap_or_default();
            let how = match m.feeling {
                _ if a.dead => "dead",
                _ if m.companion => "travelling with you",
                3.. => "devoted to you",
                1..=2 => "well disposed to you",
                0 => "of no fixed opinion about you",
                -2..=-1 => "cool toward you",
                _ => "no friend of yours",
            };
            let shape =
                a.form.as_ref().map(|f| format!(", now {}", magic::with_article(&f.species))).unwrap_or_default();
            format!(
                "{}{}{shape}: {how}.",
                cap_first(&the(&a.name)),
                if a.class.is_empty() { String::new() } else { format!(", {}", a.class) }
            )
        })
        .collect();
    if v.is_empty() { "You have met nobody yet.".into() } else { v.join("\n") }
}
