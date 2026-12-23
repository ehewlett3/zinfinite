//! Keeping the story reachable: which routes still work, what to build next, when to nudge.

use crate::model::*;
use crate::world::World;

/// Turns without progress before the world offers a lead.
pub const NUDGE_AFTER: u32 = 15;

/// Turns within reach of the story's change of body before it happens of itself.
pub const LINGER: u32 = 3;

/// Points for doing something clever, kind or brave, over a whole book.
pub const BONUS: i32 = 10;

impl World {
    /// Lost for good: destroyed, or a person who has died.
    fn lost(&self, name: &str) -> bool {
        self.items.values().any(|i| i.plot.eq_ignore_ascii_case(name) && i.holder == Holder::Gone)
            || self.actors.values().any(|a| a.plot.eq_ignore_ascii_case(name) && a.dead)
    }
    pub fn route_open(&self, r: &Route) -> bool {
        !r.needs.iter().any(|n| self.lost(n))
    }
    pub fn next_milestone(&self) -> Option<&Milestone> {
        self.outline.milestones.iter().find(|m| !m.done)
    }
    /// Milestones still to do that no longer have any way to be done, or only bloody ones.
    pub fn stuck(&self) -> Vec<&Milestone> {
        self.outline
            .milestones
            .iter()
            .filter(|m| !m.done && !m.routes.iter().any(|r| !r.violent && self.route_open(r)))
            .collect()
    }
    /// Winning counts once most of the way there has been travelled, by whatever road.
    pub fn may_win(&self) -> bool {
        let before = self.outline.milestones.len().saturating_sub(1);
        let done = self.outline.milestones.iter().take(before).filter(|m| m.done).count();
        done * 2 >= before
    }
    /// Only the ending is left.
    pub fn ready_to_end(&self) -> bool {
        self.outline.milestones.iter().filter(|m| !m.done).count() == 1 && self.may_win()
    }
    /// The change of body the story is still waiting for.
    pub fn awaited_change(&self) -> Option<&Change> {
        let c = self.outline.change.as_ref()?;
        let waiting = self.outline.milestones.first().is_some_and(|m| !m.done);
        (waiting && self.pc().form.is_none() && self.ended.is_none() && !self.epilogue).then_some(c)
    }
    /// Is the player where the change can happen: in its place, or with the thing or person that does it?
    pub fn near_the_change(&self) -> bool {
        let Some(c) = self.awaited_change() else { return false };
        let cause = self.find_by_plot(&c.cause).unwrap_or_default();
        self.here().is_some_and(|r| r.plot.eq_ignore_ascii_case(&c.place))
            || self.reachable().iter().any(|i| i.id == cause)
            || self.people_here().iter().any(|a| a.id == cause)
    }
    pub fn change_is_due(&self) -> bool {
        self.awaited_change().is_some_and(|c| self.near_change >= LINGER || self.turn >= c.by)
    }
    /// Why this milestone can't count yet, if it can't. In a story that hangs on a change, that comes first, and only
    /// a real change of body will do.
    pub fn too_soon(&self, m: &Milestone) -> Option<&'static str> {
        self.outline.change.as_ref()?;
        let first = self.outline.milestones.first()?;
        if first.id == m.id {
            return self.pc().form.is_none().then_some("the player's body has not been changed");
        }
        (!first.done).then_some("the change of body has to come first")
    }
    /// Unexplored ways that the player, in the body they have, could get to and take. What needs a key doesn't count.
    pub fn open_roads(&self) -> usize {
        let who = self.pc();
        let mut seen = std::collections::BTreeSet::from([self.here_id()]);
        let mut todo = vec![self.here_id()];
        let mut n = 0;
        while let Some(r) = todo.pop().and_then(|id| self.rooms.get(&id)) {
            for x in &r.exits {
                let mut x = x.clone();
                if x.barrier.as_ref().is_some_and(|b| b.key.is_empty()) {
                    x.barrier = None;
                }
                if self.blocked(who, &x).is_some() {
                    continue;
                }
                match x.to {
                    ExitTo::Stub { .. } => n += 1,
                    ExitTo::Room { id } if seen.insert(id.clone()) => todo.push(id),
                    ExitTo::Room { .. } => {}
                }
            }
        }
        n
    }
    /// Key places not yet in the world, in story order.
    pub fn unplaced(&self) -> Vec<&Seed> {
        self.outline.places.iter().filter(|p| self.find_by_plot(&p.name).is_none()).collect()
    }
    pub fn stubs(&self) -> usize {
        self.rooms.values().flat_map(|r| &r.exits).filter(|x| matches!(x.to, ExitTo::Stub { .. })).count()
    }
    /// Should the next new room be one the story needs? Every second one is, until they run out,
    /// and always when loose ends are running short.
    pub fn next_place(&self) -> Option<&Seed> {
        let waiting = self.unplaced();
        let first = *waiting.first()?;
        let plain = self.rooms.values().filter(|r| r.plot.is_empty()).count();
        let key = self.rooms.len() - plain;
        (plain >= key || self.stubs() <= waiting.len() || self.full()).then_some(first)
    }
    /// The world is as big as it should get; new rooms should only close loops.
    pub fn full(&self) -> bool {
        self.rooms.len() + self.unplaced().len() >= self.outline.max_rooms.max(12)
    }
    pub fn needs_nudge(&self) -> bool {
        !self.epilogue
            && self.realm().is_none()
            && self.ended.is_none()
            && self.turn.saturating_sub(self.last_progress) >= NUDGE_AFTER
    }
    /// The milestones, and a little kept back for cleverness.
    pub fn max_score(&self) -> i32 {
        if let Some(r) = self.realm() {
            return r.max.max(1);
        }
        self.outline.milestones.iter().map(|m| m.points).sum::<i32>().max(1) + BONUS
    }
    /// What is still to be had for cleverness in this book.
    pub fn bonus_left(&self) -> i32 {
        let earned: i32 = self.outline.milestones.iter().filter(|m| m.done).map(|m| m.points).sum();
        (BONUS - (self.score - earned)).clamp(0, BONUS)
    }
    pub fn rank(&self) -> &str {
        if let Some(r) = self.realm() {
            return r.ranks.iter().rev().find(|r| self.score >= r.0).map(|r| r.1.as_str()).unwrap_or("");
        }
        match self.score * 100 / self.max_score() {
            i32::MIN..=9 => "Passer-by",
            10..=29 => "Curious Stranger",
            30..=49 => "Wanderer",
            50..=69 => "Seasoned Adventurer",
            70..=89 => "Person of Consequence",
            _ => "Legend in These Parts",
        }
    }
    pub fn xp_for(level: i32) -> i32 {
        50 * level * (level + 1) / 2
    }
}
