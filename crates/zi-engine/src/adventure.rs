//! Adventure files: plain text in `== SECTIONS ==`.

use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use zi_core::dice::Rng;

const KNOWN: [&str; 13] = [
    "TITLE",
    "TAGLINE",
    "GUIDELINES",
    "GOAL",
    "OPENING",
    "PLAYER",
    "PLACES",
    "CAST",
    "ITEMS",
    "DEFEAT",
    "ART STYLE",
    "SETTINGS",
    "CHANCE",
];

/// The adventures that come with the program.
const BUILT_IN: [(&str, &str); 6] = [
    ("castle-under-the-castle", include_str!("../../../adventures/castle-under-the-castle.txt")),
    ("house-below-the-hill", include_str!("../../../adventures/house-below-the-hill.txt")),
    ("the-changing-wood", include_str!("../../../adventures/the-changing-wood.txt")),
    ("zork1", include_str!("../../../adventures/zork1.txt")),
    ("zork2", include_str!("../../../adventures/zork2.txt")),
    ("zork3", include_str!("../../../adventures/zork3.txt")),
];

#[derive(Debug, Clone, Default)]
pub struct Adventure {
    pub slug: String,
    pub source: String,
    pub sections: BTreeMap<String, String>,
}

impl Adventure {
    pub fn parse(slug: &str, source: &str) -> Result<Adventure> {
        let source = source.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let mut sections: BTreeMap<String, String> = BTreeMap::new();
        let mut at: Option<String> = None;
        for line in source.lines() {
            let t = line.trim();
            if t.len() > 5 && t.starts_with("==") && t.ends_with("==") {
                let name = t.trim_matches(['=', ' ']).to_uppercase();
                if sections.contains_key(&name) {
                    bail!("the section == {name} == appears twice");
                }
                sections.insert(name.clone(), String::new());
                at = Some(name);
            } else if let Some(s) = at.as_ref().and_then(|a| sections.get_mut(a)) {
                s.push_str(line);
                s.push('\n');
            }
        }
        for v in sections.values_mut() {
            *v = v.trim().to_string();
        }
        let a = Adventure { slug: slug.into(), source, sections };
        for need in ["TITLE", "GUIDELINES"] {
            if a.get(need).is_empty() {
                bail!("there is no == {need} == section");
            }
        }
        Ok(a)
    }
    /// What CHANCE leaves open: each `Name:` with the `- ` lines below it.
    pub fn chances(&self) -> Vec<(String, Vec<String>)> {
        let mut out: Vec<(String, Vec<String>)> = vec![];
        for l in self.get("CHANCE").lines().map(str::trim).filter(|l| !l.is_empty()) {
            match (l.strip_prefix("- "), l.strip_suffix(':'), out.last_mut()) {
                (Some(o), _, Some(c)) => c.1.push(o.trim().into()),
                (None, Some(name), _) => out.push((name.into(), vec![])),
                // A long choice may run over several lines.
                (None, None, Some(c)) if !c.1.is_empty() => {
                    let last = c.1.last_mut().expect("just checked");
                    *last += &format!(" {l}");
                }
                _ => {}
            }
        }
        out.retain(|c| !c.1.is_empty());
        out
    }
    /// The same adventure with everything in CHANCE settled. The program chooses, because a model asked for something
    /// random gives its favourites. The choices join GUIDELINES, so a saved game keeps them. `recent` is what earlier
    /// games got, oldest first; the later half of a list's worth isn't given again yet.
    pub fn settled(&self, seed: u64, recent: &mut Vec<String>) -> Adventure {
        let chances = self.chances();
        if chances.is_empty() {
            return self.clone();
        }
        let mut rng = Rng::new(seed);
        let mut told = String::from("\n\nSETTLED BY CHANCE for this game. Keep to these exactly:\n");
        for (name, options) in &chances {
            let lately: Vec<&String> =
                recent.iter().rev().filter(|r| options.contains(r)).take(options.len() / 2).collect();
            let open: Vec<&String> = options.iter().filter(|o| !lately.contains(o)).collect();
            let got = open[(rng.draw() % open.len() as u64) as usize].clone();
            told += &format!("{name}: {got}\n");
            recent.retain(|r| *r != got);
            recent.push(got);
        }
        let mut sections = self.sections.clone();
        sections.remove("CHANCE");
        *sections.entry("GUIDELINES".into()).or_default() += told.trim_end();
        let source = sections.iter().map(|(k, v)| format!("== {k} ==\n{v}\n\n")).collect();
        Adventure { slug: self.slug.clone(), source, sections }
    }
    pub fn load(file: &Path) -> Result<Adventure> {
        let meta = std::fs::metadata(file).with_context(|| format!("reading {}", file.display()))?;
        if meta.len() > 256 * 1024 {
            bail!("{} is too long for an adventure (the limit is 256 KB)", file.display());
        }
        let s = std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
        let slug = file.file_stem().and_then(|s| s.to_str()).unwrap_or("adventure");
        Self::parse(slug, &s)
    }
    pub fn get(&self, section: &str) -> &str {
        self.sections.get(section).map(String::as_str).unwrap_or("")
    }
    pub fn title(&self) -> &str {
        self.get("TITLE").lines().next().unwrap_or("Untitled")
    }
    pub fn setting(&self, key: &str) -> Option<&str> {
        self.get("SETTINGS").lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            k.trim().eq_ignore_ascii_case(key).then_some(v.trim())
        })
    }
    pub fn max_rooms(&self) -> usize {
        let by_length = match self.setting("length") {
            Some("short") => 18,
            Some("long") => 45,
            _ => 30,
        };
        self.setting("rooms").and_then(|r| r.parse().ok()).unwrap_or(by_length).clamp(8, 80)
    }
    /// `change by = 12`: the story hangs on a change of the hero's body, which comes by this turn at the latest.
    pub fn change_by(&self) -> Option<u32> {
        self.setting("change by")?.parse().ok().map(|n: u32| n.clamp(3, 200))
    }
    /// Does this say the author's notes over again? The notes are for the storyteller, and full of what is to come.
    pub fn echoed(&self, text: &str) -> bool {
        const RUN: usize = 6;
        let words = |s: &str| -> Vec<String> {
            s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(Into::into).collect()
        };
        let mine = words(text);
        ["GUIDELINES", "GOAL", "PLAYER", "DEFEAT"].iter().any(|s| {
            let notes = words(self.get(s));
            let runs: std::collections::HashSet<&[String]> = notes.windows(RUN).collect();
            mine.windows(RUN).any(|r| runs.contains(r))
        })
    }
    pub fn danger(&self) -> &str {
        self.setting("danger").filter(|d| ["gentle", "normal", "harsh"].contains(d)).unwrap_or("normal")
    }
    /// The player is asked who they are when the file says so.
    pub fn asks_name(&self) -> bool {
        self.get("PLAYER").lines().any(|l| {
            l.split_once(':').is_some_and(|(k, v)| {
                k.trim().eq_ignore_ascii_case("name") && v.trim().to_lowercase().starts_with("ask")
            })
        })
    }
    /// Everything but the parts the compiler has no use for.
    pub fn for_prompt(&self) -> String {
        let order =
            ["TITLE", "GUIDELINES", "GOAL", "PLACES", "CAST", "ITEMS", "PLAYER", "DEFEAT", "ART STYLE", "OPENING"];
        order
            .iter()
            .filter(|s| !self.get(s).is_empty())
            .map(|s| format!("== {s} ==\n{}\n", self.get(s).replace("name: ask", "name: (the player chooses)")))
            .collect::<Vec<_>>()
            .join("\n")
    }
    /// Things worth telling the author. None of them stop the game.
    pub fn warnings(&self) -> Vec<String> {
        let mut w = vec![];
        for s in self.sections.keys().filter(|s| !KNOWN.contains(&s.as_str())) {
            w.push(format!("== {s} == isn't a section this program knows; it will be ignored"));
        }
        for (s, what) in [
            ("GOAL", "the end-goal will be worked out from the guidelines"),
            ("OPENING", "the opening will be written for you"),
            ("PLAYER", "the hero will be worked out from the guidelines"),
            ("PLACES", "the key places will be invented"),
        ] {
            // A world written in advance has all of these already.
            if self.get(s).is_empty() && self.setting("world").is_none() {
                w.push(format!("no == {s} ==: {what}"));
            }
        }
        if !self.get("CHANCE").is_empty() && self.chances().is_empty() {
            w.push(
                "CHANCE has no choices in it: write `Name:` on a line, then each choice on a line starting with `- `"
                    .into(),
            );
        }
        for (name, _) in self.chances().iter().filter(|c| c.1.len() == 1) {
            w.push(format!("in CHANCE, {name} has only one choice"));
        }
        if self.setting("change by").is_some() && self.change_by().is_none() {
            w.push("in SETTINGS, `change by` should be a number of turns".into());
        }
        for l in self.get("SETTINGS").lines().filter(|l| !l.trim().is_empty()) {
            if !l.contains('=') {
                w.push(format!("in SETTINGS, {l:?} is not in the form `key = value`"));
            }
        }
        w
    }
}

/// Built-in adventures, then any the player has added. A file with the same name replaces ours.
pub fn all(dirs: &[PathBuf]) -> Vec<Adventure> {
    let mut found: BTreeMap<String, Adventure> =
        BUILT_IN.iter().filter_map(|(slug, src)| Some((slug.to_string(), Adventure::parse(slug, src).ok()?))).collect();
    for d in dirs {
        let Ok(files) = std::fs::read_dir(d) else { continue };
        for f in files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "txt")) {
            if let Ok(a) = Adventure::load(&f) {
                found.insert(a.slug.clone(), a);
            }
        }
    }
    let mut v: Vec<Adventure> = found.into_values().collect();
    v.sort_by_key(|a| a.title().trim_start_matches("The ").to_string());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "== TITLE ==\nT\n== GUIDELINES ==\nG\n== CHANCE ==\nWorld:\n- sea\n- moor,\n  in rain\n- town\n- hill\n\nForm:\n- fox\n- owl\n";

    #[test]
    fn chance_is_settled_by_the_program_and_kept_in_the_save() {
        let a = Adventure::parse("t", FILE).unwrap();
        assert_eq!(a.chances()[0].1, ["sea", "moor, in rain", "town", "hill"]);
        let mut recent = vec![];
        let mut worlds = vec![];
        for seed in 0..40 {
            let s = a.settled(seed, &mut recent);
            let again = Adventure::parse("t", &s.source).unwrap();
            assert_eq!(again.sections, s.sections);
            assert!(again.get("CHANCE").is_empty());
            let line = s.get("GUIDELINES").lines().find(|l| l.starts_with("World: ")).unwrap().to_string();
            assert!(!worlds.iter().rev().take(2).any(|w| *w == line), "the same world too soon");
            worlds.push(line);
        }
        assert_eq!(recent.len(), 6, "each choice is remembered once");
        worlds.sort();
        worlds.dedup();
        assert_eq!(worlds.len(), 4);
    }

    #[test]
    fn the_adventures_that_come_with_the_program_are_sound() {
        assert_eq!(all(&[]).len(), BUILT_IN.len());
        for a in all(&[]) {
            let known = a.warnings().into_iter().filter(|w| !w.starts_with("no == ")).collect::<Vec<_>>();
            assert!(known.is_empty(), "{}: {known:?}", a.title());
        }
    }

    #[test]
    fn notes_said_over_again_are_noticed() {
        let notes = "A baker who has never had to think about what being large buys him is turned into a sparrow.";
        let file = format!("== TITLE ==\nT\n== GUIDELINES ==\n{notes}\n== SETTINGS ==\nchange by = 12\n");
        let a = Adventure::parse("t", &file).unwrap();
        assert_eq!(a.change_by(), Some(12));
        assert!(a.echoed("You have never had to think about what being large buys you: doors open."));
        assert!(!a.echoed("You wipe the tar off your hands and lift the last hoop from the rack."));
    }
}
