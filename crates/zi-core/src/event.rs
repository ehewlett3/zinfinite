//! Everything that can happen, and nothing else can.

use crate::model::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "e", rename_all = "snake_case")]
pub enum Event {
    OutlineSet {
        outline: Box<Outline>,
    },
    RoomAdded {
        room: Box<Room>,
    },
    /// Points an existing exit somewhere, or adds the exit if the label is new.
    ExitSet {
        room: Id,
        exit: Exit,
    },
    BarrierSet {
        room: Id,
        label: String,
        open: bool,
    },
    RoomChanged {
        room: Id,
        note: String,
    },
    RoomRewritten {
        room: Id,
        desc: String,
    },
    Visited {
        room: Id,
    },
    ItemAdded {
        item: Box<Item>,
    },
    ItemMoved {
        item: Id,
        to: Holder,
    },
    ItemWorn {
        item: Id,
        worn: bool,
    },
    ItemOpened {
        item: Id,
        open: bool,
    },
    ItemLocked {
        item: Id,
        locked: bool,
    },
    ItemRewritten {
        item: Id,
        name: String,
        desc: String,
    },
    ActorAdded {
        actor: Box<Actor>,
    },
    ActorMoved {
        actor: Id,
        room: Id,
    },
    HpChanged {
        actor: Id,
        by: i32,
    },
    Died {
        actor: Id,
    },
    PowerChanged {
        actor: Id,
        by: i32,
    },
    SpellLearned {
        actor: Id,
        spell: Box<Spell>,
    },
    ConditionAdded {
        actor: Id,
        condition: Condition,
    },
    ConditionEnded {
        actor: Id,
        name: String,
    },
    /// `None` returns the actor to the body they were born in.
    FormChanged {
        actor: Id,
        form: Option<Box<Form>>,
    },
    StatChanged {
        actor: Id,
        stat: Stat,
        by: i32,
    },
    XpGained {
        by: i32,
    },
    LevelGained {
        stat: Stat,
    },
    FeelingChanged {
        actor: Id,
        by: i32,
    },
    StanceSet {
        actor: Id,
        stance: Stance,
    },
    CompanionSet {
        actor: Id,
        joined: bool,
    },
    Beaten {
        actor: Id,
    },
    Met {
        actor: Id,
    },
    Recognised {
        actor: Id,
        species: String,
    },
    Learned {
        actor: Id,
        fact: String,
    },
    PlanSet {
        actor: Id,
        goal: String,
        plan: Vec<Step>,
        turn: u32,
    },
    /// The current step is finished.
    StepDone {
        actor: Id,
    },
    /// One turn spent on a step that lasts several.
    StepSpent {
        actor: Id,
    },
    MilestoneDone {
        id: String,
    },
    RouteAdded {
        milestone: String,
        route: Route,
    },
    ScoreGained {
        points: i32,
        why: String,
    },
    HintGiven,
    TimePassed {
        minutes: i64,
    },
    TurnTaken,
    Progress,
    Ended {
        how: Ending,
        text: String,
    },
    /// A sequel begins in the same world: a new story to win, everything else as it was.
    BookBegun {
        outline: Box<Outline>,
        title: String,
        /// The adventure file it was shaped by, if the player gave one.
        source: String,
    },
    /// A turn spent within reach of what will change the hero.
    ChangeNeared,
    /// The player chose to keep exploring after winning.
    Continued,
    /// A light is put on or out.
    ItemLit {
        item: Id,
        on: bool,
    },
    /// Turns of light left in it.
    FuelLeft {
        item: Id,
        left: i32,
    },
    ItemHidden {
        item: Id,
        hidden: bool,
    },
    ItemFixed {
        item: Id,
        fixed: bool,
    },
    /// Out of the world, but not dead.
    ActorLeft {
        actor: Id,
    },
    ActorShown {
        actor: Id,
        shown: String,
    },
    /// Something about a written world, and the turn on which something in it is due.
    FlagSet {
        flag: String,
        to: i32,
    },
    ClockSet {
        clock: String,
        due: Option<u32>,
    },
}
