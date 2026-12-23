//! Turns in a world that was written down in advance ([`zi_core::realm`]). The rules of that world and the parser
//! settle whatever they can, in its author's own words. Only what they make nothing of goes to the referee, who is
//! shown the rules and can set one off, but can't change how the world works.

use super::*;
use crate::realm;
use zi_core::puzzle;
use zi_core::realm::{Heard, Rule};

const REALM: &str = include_str!("../../../../prompts/realm.md");
const DEATHS: &str = "deaths";

/// "Pat", "Pat Smith": somebody's name and nothing else.
fn only_a_name(wish: &str) -> bool {
    let words: Vec<&str> = wish.split_whitespace().collect();
    !wish.contains([',', '.', ';'])
        && (words.len() < 2 || words.len() < 4 && words.iter().all(|w| w.starts_with(char::is_uppercase)))
}

impl Game {
    pub(super) async fn begin_written(
        cfg: Config,
        llm: Arc<Llm>,
        out: Out,
        painter: Arc<Painter>,
        adv: Adventure,
        wish: &str,
        mut shown: Vec<Shown>,
    ) -> Result<Game> {
        let name = adv.setting("world").unwrap_or_default().to_string();
        let file = realm::load(&name, &crate::session::dirs(&cfg))?;
        let hero = if only_a_name(wish) {
            realm::adventurer(wish.trim())
        } else {
            out.busy(Some("Working out who you are")).await;
            build::hero(&llm, &adv, wish, None).await.unwrap_or_else(|_| realm::adventurer(""))
        };
        let mut w = World::default();
        let mut ev = file.install(&w, &name);
        ev.push(Event::TimePassed { minutes: file.hour() * 60 });
        ev.iter().for_each(|e| w.apply(e));
        let start = w.realm().map(|r| r.start.clone()).unwrap_or_default();
        // Whatever they say they carry, this world begins with empty hands.
        let hero = PersonSpec { carries: vec![], ..hero };
        for e in build::install_hero(&w, &hero, &start).into_iter().chain([Event::Visited { room: start.clone() }]) {
            w.apply(&e);
            ev.push(e);
        }
        for s in scene::room_text(&w, true) {
            out.block(s.style, s.text.clone()).await;
            shown.push(s);
        }
        let store = Store::create(&cfg.saves_dir(), adv.title(), &adv.slug, &adv.source)?;
        if let Some(seed) = cfg.seed {
            store.set("seed", &seed.to_string())?;
        }
        let mut g = Game::new(cfg, llm, out, painter, store, adv);
        g.w = w;
        g.save_turn(Turn { shown, ..Turn::default() }, &ev)?;
        Ok(g)
    }

    /// The world that follows this one, begun by the same hero with empty hands.
    pub(super) async fn next_written(&mut self, next: &str) -> Result<()> {
        let dirs = crate::session::dirs(&self.cfg);
        let file = realm::load(next, &dirs)?;
        let adv = crate::adventure::all(&dirs).into_iter().find(|a| a.setting("world") == Some(next));
        let adv = adv.with_context(|| format!("there is no adventure for the world {next}"))?;
        let mut k = self.work("");
        k.shown.clear();
        for mut e in file.install(&k.w, next) {
            if let Event::BookBegun { title, source, .. } = &mut e {
                *title = adv.title().into();
                *source = adv.source.clone();
            }
            k.add(e);
        }
        let whole = (k.w.pc().max_hp(), k.w.pc().max_power());
        k.add(Event::HpChanged { actor: PC.into(), by: whole.0 });
        k.add(Event::PowerChanged { actor: PC.into(), by: whole.1 });
        let start = k.w.realm().map(|r| r.start.clone()).unwrap_or_default();
        k.add(Event::ActorMoved { actor: PC.into(), room: start });
        self.out.send(UiEvent::Clear).await;
        self.show(&mut k, Style::Title, adv.title().to_uppercase()).await;
        self.show(&mut k, Style::Text, adv.get("OPENING").to_string()).await;
        self.come_in(&mut k).await;
        self.store.bookmark(&format!("end of book {}", k.w.book))?;
        self.commit(k, "")?;
        self.shape_by_book();
        Ok(())
    }

    pub(super) async fn play_written(&mut self, mut k: Work, input: &str) -> Result<()> {
        match k.w.heard(input) {
            Heard::Rule(i, that) => {
                let r = k.w.realm().map(|r| r.rules[i].clone()).unwrap_or_default();
                let r = k.w.about(&r, that.as_deref());
                self.it = that.or_else(|| self.named_by(&k.w, &r)).or(self.it.take());
                k.add(Event::TurnTaken);
                self.fire(&mut k, &r).await;
                k.add(Event::TimePassed { minutes: 1 });
                self.others(&mut k, true).await;
            }
            Heard::Which(ids) => {
                let names = |w: &World| -> Vec<String> {
                    let item = |i: &Id| w.items.get(i).map(|i| i.name.clone());
                    ids.iter().filter_map(|i| item(i).or_else(|| w.actors.get(i).map(|a| a.name.clone()))).collect()
                };
                let verb = zi_core::parse::bare(input).first().cloned().unwrap_or_default();
                let names = names(&k.w);
                return self.ask_which(k, input, verb, names).await;
            }
            Heard::Nothing => {
                let mut fast = parse(&k.w, input);
                if let Some(Fast::Which { verb, names }) = fast {
                    return self.ask_which(k, input, verb, names).await;
                }
                self.it = fast.as_ref().and_then(mentioned).or(self.it.take());
                if self.storyteller()
                    && let Some(why) = fast.as_ref().and_then(|f| hitch(&k.w, f))
                {
                    (k.hitch, fast) = (Some(why), None);
                }
                if let Some(v) = free(&k.w, fast.as_ref()) {
                    for s in v {
                        self.show(&mut k, s.style, s.text).await;
                    }
                    return self.commit(k, input);
                }
                k.add(Event::TurnTaken);
                // With a storyteller, a leaf can be picked in any forest. Without one, this is all there is to say.
                if fast.is_none()
                    && !self.storyteller()
                    && let Some(why) = out_of_sight(&k.w, input)
                {
                    self.show(&mut k, Style::Text, why).await;
                    return self.commit(k, input);
                }
                let done = match fast {
                    Some(f) => self.quick_written(&mut k, f).await?,
                    None => false,
                };
                if !done && !self.storyteller() {
                    let text = "That is beyond the old parser, and no storyteller has been set up to make sense of it. \
                                Try putting it in two or three words, or see /config.";
                    let mut k = self.work(input);
                    self.show(&mut k, Style::Notice, text).await;
                    return self.commit(k, input);
                }
                if !done {
                    self.referee(&mut k, input).await?;
                }
            }
        }
        self.aftermath(&mut k).await;
        self.wrap_up(&mut k).await?;
        if k.won && k.w.ended.is_none() {
            let text = k.shown.last().map(|s| s.text.clone()).unwrap_or_default();
            k.add(Event::Ended { how: Ending::Won, text });
            self.show(&mut k, Style::Title, "**** You have won ****").await;
            let score = score_line(&k.w);
            self.show(&mut k, Style::Notice, score).await;
            let next = k.w.realm().is_some_and(|r| !r.next.is_empty());
            let more = if next { " /sequel begins the next one, with you as its hero." } else { "" };
            self.show(&mut k, Style::Notice, format!("You can /replay the story or /export it.{more}")).await;
        }
        self.commit(k, input)
    }
    /// Is there a model to ask about what the program can't settle?
    pub(super) fn storyteller(&self) -> bool {
        self.llm.is_scripted() || !self.cfg.text_missing()
    }
    fn named_by(&self, w: &World, r: &Rule) -> Option<Id> {
        let realm = w.realm()?;
        let word = r.says.first()?.split_whitespace().find(|p| p.starts_with(|c: char| c.is_ascii_uppercase()))?;
        let near = |id: &Id| w.reachable().iter().any(|i| i.id == *id) || w.people_here().iter().any(|a| a.id == *id);
        word.split('|').map(|n| realm.id(n)).find(near)
    }

    /// Does a rule: tells it, applies it, and takes the player where it leads.
    pub(super) async fn fire(&mut self, k: &mut Work, r: &Rule) {
        let lit = k.w.lit();
        let d = k.w.carry_out(r, &mut k.rng);
        for t in d.text {
            self.show(k, Style::Text, t).await;
        }
        k.extend(d.events);
        k.died |= d.died;
        k.won |= d.won;
        if k.died || k.won {
        } else if let Some(dir) = d.walk {
            self.step(k, dir).await;
        } else if d.moved {
            self.come_in(k).await;
        } else if lit && !k.w.lit() {
            self.show(k, Style::Text, "It is now pitch black.").await;
        } else if !lit && k.w.lit() {
            self.look(k).await;
        }
    }
    async fn look(&mut self, k: &mut Work) {
        for s in scene::room_text(&k.w, true) {
            self.show(k, s.style, s.text).await;
        }
    }

    /// Simple things. False means the referee must decide after all.
    async fn quick_written(&mut self, k: &mut Work, f: Fast) -> Result<bool> {
        match f {
            Fast::NoWay { dir } => self.step(k, &dir).await,
            Fast::Go { exit } => {
                let Some(dir) = k.w.here().and_then(|r| r.exits.get(exit)).map(|x| x.label.clone()) else {
                    return Ok(false);
                };
                self.step(k, &dir).await;
            }
            Fast::Travel(to) => {
                let Some(path) = k.w.path(k.w.pc(), &k.w.here_id(), &to, true).filter(|p| !p.is_empty()) else {
                    self.show(k, Style::Text, "You can't see how to get there from here.").await;
                    return Ok(true);
                };
                for (n, next) in path.iter().enumerate() {
                    if n > 0 {
                        self.others(k, true).await;
                        self.aftermath(k).await;
                        k.add(Event::TurnTaken);
                    }
                    let (hp, lines) = (k.w.pc().hp, k.shown.len());
                    let dir = k.w.here().and_then(|r| {
                        r.exits.iter().find(|x| k.w.leads(x) == Some(next) && k.w.blocked(k.w.pc(), x).is_none())
                    });
                    let Some(dir) = dir.map(|x| x.label.clone()) else { break };
                    self.step(k, &dir).await;
                    // Whatever happens on the way is a reason to stop and look.
                    let told = k.shown[lines..].iter().filter(|s| s.style == Style::Notice).count() > 0;
                    let stop = k.w.here_id() != *next || k.w.pc().hp < hp || told || !k.w.foes_here().is_empty();
                    if stop || k.died || k.won || k.w.ended.is_some() {
                        break;
                    }
                }
            }
            Fast::Take(i) if !k.w.items[&i].portable => {
                let text = format!("The {} isn't something you could carry off.", k.w.items[&i].name);
                self.show(k, Style::Text, text).await;
            }
            Fast::Attack(t) => {
                self.strike(k, &t, &[]).await;
                let told = k.facts.split_off(0).join(" ");
                self.show(k, Style::Text, told).await;
            }
            Fast::Wait => {
                self.show(k, Style::Text, "Time passes...").await;
                for _ in 0..2 {
                    let lines = k.shown.len();
                    self.others(k, true).await;
                    self.aftermath(k).await;
                    if k.shown.len() > lines || k.died || k.won {
                        return Ok(true);
                    }
                    k.add(Event::TurnTaken);
                }
            }
            f => return self.quick(k, f, false).await,
        }
        k.add(Event::TimePassed { minutes: 1 });
        if !k.died && !k.won {
            self.others(k, true).await;
        }
        Ok(true)
    }

    /// One step that way, or why not.
    pub(super) async fn step(&mut self, k: &mut Work, dir: &str) {
        let pc = k.w.pc().clone();
        let puzzle = k.w.realm().is_some_and(|r| !r.puzzle.is_empty() && r.puzzle == k.w.here_id());
        if puzzle {
            let out = dir == "up" && puzzle::ladder(&k.w)
                || dir == "west" && k.w.flag("CPHERE") == 33 && k.w.flag("CP-FLAG") != 0;
            if out {
                if dir == "up" {
                    self.show(k, Style::Text, "With the help of the ladder, you exit the puzzle.").await;
                }
            } else {
                match puzzle::step(&k.w, dir) {
                    Ok(ev) => {
                        k.extend(ev);
                        self.look(k).await;
                    }
                    Err(why) => self.show(k, Style::Text, why).await,
                }
                return;
            }
        }
        let (here, mut stay) = (k.w.here_id(), false);
        let mut at_the_door = k.w.stirring("leave", &mut k.rng);
        at_the_door.extend(k.w.stirring(&format!("leave {dir}"), &mut k.rng));
        for r in at_the_door {
            // One may already have settled it.
            if !k.w.applies(&r) {
                continue;
            }
            let d = k.w.carry_out(&r, &mut k.rng);
            for t in d.text {
                self.show(k, Style::Text, t).await;
            }
            k.extend(d.events);
            k.died |= d.died;
            stay |= d.stay;
        }
        if stay && !k.died && k.w.here_id() == here {
            return;
        }
        if k.died || k.w.here_id() != here {
            if !k.died {
                self.come_in(k).await;
            }
            return;
        }
        let Some(r) = k.w.here() else { return };
        let Some(x) = r.exits.iter().find(|x| x.label == dir && k.w.holds(&x.secret)).cloned() else {
            let why = r.walls.get(dir).cloned().unwrap_or_else(|| "You can't go that way.".into());
            self.show(k, Style::Text, why).await;
            return;
        };
        if let Some(why) = k.w.blocked(&pc, &x) {
            self.show(k, Style::Text, why).await;
            return;
        }
        let Some(to) = k.w.leads(&x).cloned() else { return };
        let dark = !k.w.lit();
        let friends: Vec<Id> =
            k.w.people_here()
                .iter()
                .filter(|a| a.mind.as_ref().is_some_and(|m| m.companion) && a.hp > 0)
                .map(|a| a.id.clone())
                .collect();
        for actor in std::iter::once(PC.to_string()).chain(friends) {
            k.add(Event::ActorMoved { actor, room: to.clone() });
        }
        let (into, grue) = k.w.realm().map(|r| (r.puzzle == to, r.dark.clone())).unwrap_or_default();
        if into {
            let at = if dir == "down" { 1 } else { 33 };
            k.extend(puzzle::enter(&k.w, at));
        }
        // It walks in the dark, and so did the player.
        if dark && !k.w.lit() && grue.chance > 0 && !k.w.holds("REPELLENT") && k.rng.die(100) <= grue.chance {
            self.show(k, Style::Text, grue.death).await;
            k.died = true;
            return;
        }
        self.come_in(k).await;
    }
    /// The player finds themselves somewhere: what it looks like, and what that sets off.
    pub(super) async fn come_in(&mut self, k: &mut Work) {
        for _ in 0..6 {
            k.moved = true;
            let Some(r) = k.w.here().cloned() else { return };
            for s in scene::room_text(&k.w, !r.visited || self.verbose) {
                self.show(k, s.style, s.text).await;
            }
            if !r.visited && k.w.lit() {
                k.add(Event::Visited { room: r.id.clone() });
                k.add(Event::XpGained { by: 2 });
            }
            let been = format!("been {}", r.id);
            if r.points != 0 && k.w.flag(&been) == 0 {
                k.add(Event::FlagSet { flag: been, to: 1 });
                k.add(Event::ScoreGained { points: r.points, why: r.name.clone() });
            }
            for r in k.w.stirring("enter", &mut k.rng) {
                if !k.w.applies(&r) {
                    continue;
                }
                let d = k.w.carry_out(&r, &mut k.rng);
                for t in d.text {
                    self.show(k, Style::Text, t).await;
                }
                k.extend(d.events);
                k.died |= d.died;
                k.won |= d.won;
                if d.moved || k.died {
                    break;
                }
            }
            if k.died || k.won || k.w.here_id() == r.id {
                return;
            }
        }
    }

    /// Everything the world does by itself at the end of a turn.
    async fn aftermath(&mut self, k: &mut Work) {
        let lit = k.w.lit();
        if !k.died && !k.won && k.w.pc().hp > 0 {
            self.stir(k).await;
        }
        if k.died || k.w.pc().hp <= 0 {
            return self.perish(k).await;
        }
        if lit && !k.w.lit() {
            let warning = k.w.realm().map(|r| r.dark.warning.clone()).unwrap_or_default();
            self.show(k, Style::Text, format!("It is now pitch black. {warning}").trim().to_string()).await;
        }
        // The first time a treasure is held, and whatever has come home or gone from there.
        let held: Vec<Item> =
            k.w.items
                .values()
                .filter(|i| i.points != 0 && k.w.carrier_of(&i.id).as_deref() == Some(PC))
                .filter(|i| k.w.flag(&format!("had {}", i.id)) == 0)
                .cloned()
                .collect();
        for i in held {
            k.add(Event::FlagSet { flag: format!("had {}", i.id), to: 1 });
            k.add(Event::ScoreGained { points: i.points, why: i.name });
        }
        let (was, now) = (k.w.flag("hoard"), k.w.hoard());
        if was != now {
            k.add(Event::FlagSet { flag: "hoard".into(), to: now });
            k.add(Event::ScoreGained { points: now - was, why: "treasures brought home".into() });
        }
        let done: Vec<Id> =
            k.w.outline
                .milestones
                .iter()
                .filter(|m| !m.done && !m.proof.is_empty() && k.w.holds(&m.proof))
                .map(|m| m.id.clone())
                .collect();
        for id in done {
            k.extend(vec![Event::MilestoneDone { id }, Event::XpGained { by: 15 }]);
        }
    }
    async fn stir(&mut self, k: &mut Work) {
        let due: Vec<String> = k.w.clocks.iter().filter(|(_, t)| **t <= k.w.turn).map(|(c, _)| c.clone()).collect();
        for clock in due {
            k.add(Event::ClockSet { clock: clock.clone(), due: None });
            for r in k.w.stirring(&format!("clock {clock}"), &mut k.rng) {
                self.fire(k, &r).await;
                if k.died || k.won {
                    return;
                }
            }
        }
        for r in k.w.stirring("turn", &mut k.rng) {
            // One may have undone the reason for another.
            if k.w.applies(&r) {
                self.fire(k, &r).await;
            }
            if k.died || k.won {
                return;
            }
        }
        let (ev, said) = k.w.burn();
        k.extend(ev);
        for s in said {
            self.show(k, Style::Text, s).await;
        }
        self.prowl(k).await;
    }

    /// The thief's turn.
    async fn prowl(&mut self, k: &mut Work) {
        let Some(p) = k.w.realm().and_then(|r| r.prowler.clone()) else { return };
        let Some(thief) = k.w.actors.get(&p.who).cloned() else { return };
        let den = Holder::Room(p.den.clone());
        let stash = |w: &World| -> Vec<Id> { w.held_by(&den).filter(|i| i.hidden).map(|i| i.id.clone()).collect() };
        let beaten = thief.dead || thief.hp <= 0 || thief.mind.as_ref().is_some_and(|m| m.beaten);
        if beaten {
            if thief.room.is_none() {
                return;
            }
            let here = thief.room.clone().unwrap_or_default();
            for i in k.w.carried(&p.who).iter().map(|i| i.id.clone()).collect::<Vec<_>>() {
                k.add(Event::ItemMoved { item: i, to: Holder::Room(here.clone()) });
            }
            k.add(Event::ActorLeft { actor: p.who.clone() });
            self.show(k, Style::Text, "Almost as soon as the thief is beaten, a cloud of sinister black fog envelops him, and when the fog lifts, he has disappeared.").await;
            let hoard = stash(&k.w);
            let names: Vec<String> = hoard.iter().map(|i| scene::a(&k.w.items[i].name)).collect();
            hoard.into_iter().for_each(|item| k.add(Event::ItemHidden { item, hidden: false }));
            if !names.is_empty() && k.w.here_id() == p.den {
                let text = "As the thief is beaten, the power of his magic decreases, and his treasures reappear:";
                self.show(k, Style::Text, format!("{text} {}.", scene::list(&names))).await;
            }
            return;
        }
        let here = k.w.here_id();
        let with_me = thief.room.as_ref() == Some(&here);
        let calm = Event::StanceSet { actor: p.who.clone(), stance: Stance::Wary };
        if here == p.den {
            if !with_me {
                k.add(Event::ActorMoved { actor: p.who.clone(), room: here });
                k.add(Event::StanceSet { actor: p.who.clone(), stance: Stance::Hostile });
                self.show(k, Style::Text, p.defends).await;
            }
            return;
        }
        // Out of sight he carries his takings home.
        if !with_me {
            for i in k.w.carried(&p.who).iter().filter(|i| i.home > 0).map(|i| i.id.clone()).collect::<Vec<_>>() {
                k.add(Event::ItemMoved { item: i.clone(), to: den.clone() });
                if p.opens.contains(&i) {
                    k.add(Event::ItemOpened { item: i.clone(), open: true });
                }
                k.add(Event::ItemHidden { item: i, hidden: true });
            }
            let hunting = thief.mind.as_ref().is_some_and(|m| m.stance == Stance::Hostile);
            if hunting {
                k.add(calm);
                k.add(Event::HpChanged { actor: p.who.clone(), by: thief.max_hp() });
            }
            let fit = k.w.here().is_some_and(|r| r.dark && !r.sacred && r.kind != "water");
            if fit && k.rng.die(100) <= p.chance {
                k.add(Event::ActorMoved { actor: p.who.clone(), room: here });
                if k.w.lit() {
                    self.show(k, Style::Text, p.arrives).await;
                }
            } else if thief.room.is_some() {
                k.add(Event::ActorLeft { actor: p.who.clone() });
            }
            return;
        }
        if k.w.foes_here().iter().any(|f| f.id == p.who) || k.rng.die(100) > 40 {
            return;
        }
        let mine = |i: &&Item| {
            let on_floor = i.holder == Holder::Room(here.clone()) && !i.hidden && i.portable;
            // Nobody is robbed of the light they see by.
            i.home > 0
                && !i.light
                && (on_floor || k.w.carrier_of(&i.id).as_deref() == Some(PC))
                && k.w.realm().is_some_and(|r| !k.w.inside(&i.id, &r.home))
        };
        let loot: Vec<Id> = k.w.items.values().filter(mine).map(|i| i.id.clone()).collect();
        let told = if loot.is_empty() { p.leaves } else { p.steals };
        for item in loot {
            k.add(Event::ItemMoved { item, to: Holder::Actor(p.who.clone()) });
        }
        k.add(Event::ActorLeft { actor: p.who.clone() });
        if k.w.lit() {
            self.show(k, Style::Text, told).await;
        }
    }

    /// Death, which in these worlds is an inconvenience the first few times.
    async fn perish(&mut self, k: &mut Work) {
        let Some(d) = k.w.realm().map(|r| r.death.clone()) else { return };
        k.died = false;
        self.show(k, Style::Title, d.message.clone()).await;
        if d.penalty != 0 {
            k.add(Event::ScoreGained { points: -d.penalty, why: "dying".into() });
        }
        let deaths = k.w.flag(DEATHS) + 1;
        k.add(Event::FlagSet { flag: DEATHS.into(), to: deaths });
        if d.lives >= 0 && deaths > d.lives {
            if !d.last.is_empty() {
                self.show(k, Style::Text, d.last).await;
            }
            k.add(Event::Died { actor: PC.into() });
            k.add(Event::Ended { how: Ending::Died, text: String::new() });
            let score = score_line(&k.w);
            self.show(k, Style::Notice, score).await;
            let help = "/undo takes back the last turn, /restore goes to a saved point, /restart begins again.";
            self.show(k, Style::Notice, help).await;
            return;
        }
        self.show(k, Style::Text, d.again.trim_end().to_string()).await;
        // What was carried is strewn about: treasure below ground, the rest above.
        let deep: Vec<Id> =
            k.w.rooms
                .values()
                .filter(|r| r.visited && r.dark && !r.sacred && r.kind != "water" && r.id != k.w.here_id())
                .map(|r| r.id.clone())
                .collect();
        for i in k.w.carried(PC).into_iter().cloned().collect::<Vec<_>>() {
            let among = if i.home > 0 && !deep.is_empty() { &deep } else { &d.scatter };
            let to = match d.fixed.get(&i.id) {
                Some(r) => r.clone(),
                None if among.is_empty() => continue,
                None => among[(k.rng.die(among.len() as i32) - 1) as usize].clone(),
            };
            k.add(Event::ItemMoved { item: i.id, to: Holder::Room(to) });
        }
        for t in &d.then {
            let r = Rule { then: vec![t.clone()], ..Rule::default() };
            let done = k.w.carry_out(&r, &mut k.rng);
            k.extend(done.events);
        }
        for c in k.w.pc().conditions.clone() {
            k.add(Event::ConditionEnded { actor: PC.into(), name: c.name });
        }
        let hurt = k.w.pc().max_hp() - k.w.pc().hp;
        k.add(Event::HpChanged { actor: PC.into(), by: hurt });
        k.add(Event::ActorMoved { actor: PC.into(), room: d.wakes.clone() });
        self.come_in(k).await;
    }

    /// What the referee is told besides the usual about a world like this, and the rules it may set off.
    pub(super) fn workings(&self, w: &World) -> (String, Vec<(Rule, bool)>) {
        let rules: Vec<(Rule, bool)> = w.workings().into_iter().map(|(r, can)| (r.clone(), can)).collect();
        (scene::workings(w), rules)
    }
    pub(super) fn written_system(&self) -> String {
        format!("{WORLD}\n{REFEREE}\n{REALM}\n{}", scene::outline(&self.w))
    }
}

/// A plain command about something that is in this world, but not to be seen here just now.
pub(super) fn out_of_sight(w: &World, input: &str) -> Option<String> {
    const DEEDS: [&str; 14] = [
        "take", "drop", "examine", "open", "close", "read", "put", "search", "move", "push", "pull", "light", "douse",
        "wear",
    ];
    let words = zi_core::parse::bare(input);
    let (verb, rest) = words.split_first()?;
    if !DEEDS.contains(&verb.as_str()) || rest.is_empty() || rest.len() > 8 {
        return None;
    }
    if !w.lit() {
        return Some("It's too dark to see!".into());
    }
    let knows = |i: &Item, s: &str| zi_core::parse::vocabulary(&i.name, &i.aliases).iter().any(|v| v == s);
    let near = w.reachable();
    // The noun is the last word that belongs to anything at all.
    let gone = rest.iter().find(|s| {
        let here = near.iter().any(|i| knows(i, s))
            || w.people_here().iter().any(|a| zi_core::parse::vocabulary(&a.name, &a.aliases).contains(s));
        let told = w.here().is_some_and(|r| w.told(r).to_lowercase().contains(s.as_str()));
        !here && !told && w.items.values().any(|i| knows(i, s))
    })?;
    Some(format!("You can't see any {gone} here!"))
}

/// What costs no time, because it is only looking.
pub(super) fn free(w: &World, fast: Option<&Fast>) -> Option<Vec<Shown>> {
    let one = |style, text| Some(vec![Shown { style, text }]);
    match fast? {
        Fast::Look => Some(scene::room_text(w, true)),
        Fast::Inventory => one(Style::Sheet, scene::inventory(w)),
        Fast::ExamineItem(i) => one(Style::Text, scene::examine_item(w, &w.items[i])),
        Fast::ExamineActor(a) => one(Style::Text, scene::examine_actor(w, &w.actors[a])),
        Fast::Read(i) => one(Style::Text, w.items[i].read.clone()),
        _ => None,
    }
}
/// The thing or person a command was about, which "it" will mean next.
pub(super) fn mentioned(f: &Fast) -> Option<Id> {
    match f {
        Fast::Take(i)
        | Fast::Drop(i)
        | Fast::Open(i)
        | Fast::Close(i)
        | Fast::Wear(i)
        | Fast::Remove(i)
        | Fast::ExamineItem(i)
        | Fast::ExamineActor(i)
        | Fast::Light(i)
        | Fast::Douse(i)
        | Fast::Read(i)
        | Fast::Put(i, _)
        | Fast::Attack(i) => Some(i.clone()),
        _ => None,
    }
}
