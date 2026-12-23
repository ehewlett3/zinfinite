//! The front end of Zinfinite: terminal client, owner process and web server around the
//! engine's event stream. See `docs/FRONTEND.md`.

pub mod cli;
pub mod client;
pub mod fetch;
pub mod owner;
pub mod screen;
pub mod web;

/// `bytes` random bytes as hex, for tokens and picture ids.
pub fn random_hex(bytes: usize) -> String {
    let mut raw = vec![0u8; bytes];
    // No randomness means no safe tokens at all, so stop.
    getrandom::fill(&mut raw).expect("the operating system provides randomness");
    raw.iter().map(|b| format!("{b:02x}")).collect()
}
pub mod tools;
