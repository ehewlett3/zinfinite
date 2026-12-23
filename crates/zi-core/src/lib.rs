//! The rules of the game. Nothing here touches a network, disk or clock, and nothing here can
//! fail: a bad event or an unknown id is ignored rather than corrupting a save.
//!
//! State changes only one way: an [`Event`] is applied to a [`World`]. A save is a list of events.

pub mod body;
pub mod combat;
pub mod dice;
pub mod event;
pub mod magic;
pub mod map;
pub mod model;
pub mod parse;
pub mod puzzle;
pub mod realm;
pub mod story;
pub mod tick;
pub mod world;

pub use event::Event;
pub use model::*;
pub use world::World;
