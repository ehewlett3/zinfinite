# Working on Zinfinite

`docs/FRONTEND.md` covers the terminal and web side, `docs/ADVENTURES.md` how adventures are written, `docs/WORLDS.md` how worlds
are that were written in advance.

## What it is meant to be
- Code keeps the world and rolls the dice. A model proposes; `ops.rs` checks every change before it happens.
- Any service that speaks OpenAI's protocol can tell the story. DeepSeek Flash, thinking off, is the default for every role.
- The program acts only when it can do the thing. Anything it could only refuse goes to the AI, with the reason (`Work::hitch`):
  the AI may see a way, or say no more gracefully. Refusals written by an author are kept. Without an AI, the plain refusal stands.
- A sensible idea nobody foresaw should work, even if it makes a puzzle easier. The means have to be real.
- Pictures are small and cheap, drawn only while somebody can see them, and never at a cost without being asked for.
- Fit for the whole family (`prompts/world.md`). Adventures that ship with the program have to be as well.
- The look and manners of a 1980s text adventure: a prompt, a status line, short exact sentences.

## How it fits together
- `crates/zi-core`: rules only, no I/O. `World::apply(&Event)` is the one way state changes. Dice, bodies, combat,
  magic, NPC turns (`tick`), the old-fashioned parser (`parse`), story bookkeeping (`story`).
- `crates/zi-engine`:
  - `session` title screen, slash commands, replay. `game` one adventure: turns and background work.
  - `ops` what a model may do to the world, each checked by code. `spec` the shapes it may describe, clamped.
  - `build` outline, hero, rooms, sequels. `scene` the world as text, for the player and for prompts.
  - `llm` model client (and scripted fake). `lax` forgiving JSON. `store` SQLite. `pictures`, `export`, `adventure`.
  - `setup` the first-run and `/config` conversation: text AI, pictures, who may reach the browser interface.
- `prompts/*.md` are compiled in. `world.md` comes first in most of them so the service can cache it.
- `crates/zinfinite`: terminal, owner process, web. The contract with the engine is `zi-engine/src/ui.rs`.

### A turn
Slash command, or `parse` handles it in code with no AI (moving, taking, examining: instant and free), or:
referee (JSON: check, outcomes for every result, ops) -> code rolls and applies -> everyone else's turn -> narrator
(streamed) -> saved in one transaction -> background: neighbouring rooms, NPC plans, milestone judge, summary, pictures.
The referee commits to all outcomes before the dice are thrown. An error before the save means nothing happened.

### Worlds written in advance
`zi-core/src/realm.rs` runs the rules of a world file; `zi-engine/src/realm.rs` reads it, `game/written.rs` plays it and
`game/hitch.rs` hands over what the program can't do. `prompts/realm.md` tells the referee its limits. `bring_about`, `slip_past` and
`overcome` in `ops.rs` are how it lets an unforeseen solution through; they can't win the game or score twice.
`zi-core/src/puzzle.rs` is the Royal Puzzle. `tests/written.rs` plays all three Zorks from beginning to end without an AI
(`ZINFINITE_TRANSCRIPT=1 cargo test --test written zork_one -- --nocapture` shows the game).

### Things that are easy to break
- Keys (`setup.rs`): a key goes only to the service its shape or the player names, never to several in turn. While one may
  be typed, `UiEvent::Private` masks the line and keeps it out of the history; every client shares that line.
  Save settings with `Config::change`, which rereads the file, or a web password set meanwhile is lost.
- `web.network` opens port 7843 on IPv4 only, and `web::gate` refuses anybody who isn't local. Keep both.
- New ids come from one counter, so a room built in the background is installed only between turns, or into the turn
  that is waiting for it. Never apply its events to a different world from the one that made them.
- Pictures (`Game::paint`): one per place and look, on arrival; nothing while staying put. `Game::illustrate` composes one
  from the story (`prompts/picture.md`). One that may cost money (`PictureConfig::paid`) must never draw unasked.
- The map (`zi-core/src/map.rs`): `survey` lists only visited places and lays them out, `draw` is `/map`, and browsers get the
  same data as `UiEvent::Map` JSON and draw SVG (`app.js`). Passages too tangled to draw get a letter at both ends,
  listed under the map. Links between key places outweigh invented ones.
- Geography: `map::Bearings` works out where every place lies from a spot. `build::room` tells the model, asks once more if
  an exit points the wrong way, then drops that claim; `join_up` and `Game::brief` check it too. Before this, an invented
  room next to the Mere joined on to places three rooms west in 6 of 6 tries; afterwards in 0 of 12. `build::chart` reads directions out of the author's PLACES notes
  (clauses starting with a compass word and naming a place in full). Old saves keep their
  crooked links.
- An exit named after a thing ("alder hut") builds that very thing, never the next key place (`build::names_a_place`).
- After undo, restore or sequel, `epoch` changes and late background results are thrown away.
- With `cast` or `attack`, the rules apply the effect; the referee's own change_form/damage ops are dropped.
- Key places take their name from the outline, because milestones refer to them by it.
- Nothing may write to standard error during play. Use `log_line` (`<data>/engine.log`).

## Checking it
    cargo test                                  # no network
    cargo clippy --all-targets -- -D warnings
    cargo fmt --check
    zinfinite check adventures/*.txt
    printf '1\n\nlook\n' | zinfinite play       # real AI, no screen; good for scripts
    ZINFINITE_TRACE=/tmp/t.log zinfinite play   # every prompt and answer
Point `ZINFINITE_DATA` and `ZINFINITE_CONFIG` somewhere temporary for tests.

### Trying it out without the API key
Real play costs money; trying things out needn't. The stand-in is the `claude` program (Claude Code), running Haiku on your own
Claude plan (`llm::STAND_IN`, `Llm::ask_claude`). It gets no tools, settings, project or API key, only the prompt.

    zinfinite playtest the-changing-wood --turns 8 --dir DIR              # Haiku is the game's AI and the player too
    zinfinite playtest --carry-on --turns 8 --dir DIR       # the same game, further on
    printf '3\n\nlook\n' | zinfinite play --stand-in DIR    # play it yourself; menu numbers as on the title screen

It ends with a report: when the body changed, milestones, places out of reach, doubled exits, what the engine refused, what the
player complained of, and the map. `DIR/trace.log` has every prompt and answer with its time. DIR can't be the real data folder.
To look into a real game, copy its folder from `saves/` into `DIR/saves/` and carry on from there.
Starting a game takes about two minutes, mostly the outline; a refereed turn about 10 seconds. It counts against the plan's limits,
the same ones as Claude Code. `--model luna` uses Luna through Codex
instead (see below). Haiku thinks before every answer, and nothing in `claude -p`
stops it (tried December 2026: `--effort low`, `--thinking disabled`, `MAX_THINKING_TOKENS=0`, `CLAUDE_CODE_DISABLE_THINKING`, asking
it not to). Over the API, `"thinking": {"type": "disabled"}` does, by Anthropic's documentation. Haiku is not DeepSeek: judge the engine and the scenario by it, not the prose.

### Luna on a ChatGPT plan
`crates/zi-engine/src/codex.rs`, chosen by LUNA in `/config text` (`base_url = "codex-cli"`); DeepSeek stays the default, and BACK
returns to it. One `codex app-server` is kept running and each question is a new ephemeral conversation, streamed.
- Tools, plugins, agents and the rest are switched off, which also cuts the overhead from 10,000 tokens a call to 2,700. The
  player's `~/.codex/AGENTS.md` can't be kept out, so Luna is told to ignore it. After a Codex update, check that nothing new is on.
- It refuses to run if Codex is signed in with an API key, and passes no environment keys on, so it can't cost money by the word.
- There is no limit on the length of an answer and no temperature. When the allowance is used up the game says so; it never
  falls back to DeepSeek by itself, which would spend credit unasked.
- Median seconds over 3 games, Luna against Haiku: referee 3.5 / 7.0, narrator 2.2 / 5.1, room 14 / 17, outline 86 / 74.
- Luna gives a field twice or breaks lines inside strings now and then; `lax::read` copes. It is terser than Haiku, and its
  referee sometimes does more than was typed ("take pattern" also walked to the next room).
- It stops at 100% of either of the plan's windows, because beyond them OpenAI goes on out of credits (`codex::spent`).
- *Pictures*: `pictures.illustrate = "codex"` (CODEX in `/config pictures`) draws `/illustrate` only; `provider` still does the
  places. `codex::draw` starts a Codex of its own with the image tool on, takes the picture from the event, and deletes the copy
  Codex keeps in `~/.codex/generated_images`. About 45 s and 8,700 tokens; the painter doesn't wait for it, and only one is drawn at
  a time.
- `crates/zinfinite/tests/luna.rs` has a pretend Codex.

## Lessons from watching games
Each of these stopped a game from being won, and is now guarded against. Don't undo them casually.
- *Moving goalposts*: people kept asking for one more form or token. See NO MOVING THE GOALPOSTS in `referee.md`, and
  the FINALE note in `scene::milestones`, which appears when only the last milestone is left.
- *Told but not done*: a boat "cast off" while the player stayed on the steps, then the tide was "not ready yet" for
  40 moves. See NOBODY KEEPS THE PLAYER WAITING.
- *A key place no exit led to*: unreached key places are listed for the referee, the player may set out for one by
  name, and the last `/hint` names them.
- *Getting lost*: `go to PLACE` walks back to any place already seen; `/exits` shows what lies each way.
- *Words and a move in one line*: "tell him I'm going back" only talked. The reminder after THE PLAYER TYPES covers it.
- *Restarting from the browser* (`owner/reboot.rs`): the owner finishes writing, lets its runtime go and `exec`s the
  program on disk as `owner --again`. Sessions pass through a private file in the runtime folder; the open game through
  `resume` in the data folder. `/ping` answers with the run's id, so the page knows when to reload.
- *Pictures in the terminal* (`screen/ascii.rs`, `View::show`): `UiEvent::Picture.asked` marks the answer to
  `/illustrate`; the hub gives it to whichever terminal asked. Characters are chosen by where their ink lies, at eight
  points a cell. If the player is typing or reading when it arrives, a line says it is ready instead.
- *Tidying in code* (`tidy.rs`): notes about a room that name a person are refused and never shown; descriptions drop
  people who aren't there; people's looks drop what they were doing; story people first met in another shape get their
  own body to return to (`born`, or `own_body` for old saves, run by `Game::load`); plans can't take story people away
  from where the story puts them (`may_go`). Found by reading a whole real game; worth doing again.
- *Painters are literal*: "a red basin ringed with prints" came out as a washtub among framed prints. Every place's notes
  go through `prompts/paint.md` first (`pictures::worded`), once per picture. Art styles must not name plants or places:
  "pale birch" planted birches everywhere.
- *Asking is not enough*: rules about moving worked only some of the time until the referee had to fill a field (`goes`)
  and code made it happen. Prefer a field the code acts on to another rule in the prompt.
- *Random means the program draws* (`Adventure::settled`): a model asked for a random setting gives its favourites. The CHANCE lists are drawn in code, avoiding recent draws (`<data>/chance/`), and written into GUIDELINES, so the save
  holds the result.
- *A new body keeps the old age* (`change_form` in `ops.rs`) unless the answer says it is older; asking in the prompt didn't work.
- *Openings go missing*: with no OPENING section the outline left it blank in 4 games of 4, so `build::outline` insists and,
  if need be, asks for it alone.
- *Endings that play themselves*: walking into the tower won the game. The last milestone needs a deed of the player's own
  (`judge.md`, `scene::milestones`), and `ending.md` may not invent one.
- *Rules lost in a long prompt*: the arrival rule only worked once it was repeated right after THE PLAYER TYPES.
- *A change that never came* (5 games of one adventure, 1 change, on move 53): one outline wanted a spoken wish, one had the errand end
  before the hero got near, one ticked the milestone off with no change of body, after which it could never happen. `change by` in
  SETTINGS now makes the outline fill `Outline.change`, and code acts on it (`Game::bring_change`, `World::change_is_due`): on
  touching the cause, after `story::LINGER` turns near it, or by the turn given. The referee only says when; the body is the outline's.
  No other milestone counts first (`World::too_soon`).
- *A change nobody was told of*: the narrator, given it among other facts, answered the question asked and left it out. It now has a
  call of its own (`prompts/change.md`, role "changing"), checked by `tells`, and the outline's own words stand in if that fails.
- *Three milestones at once*: the judge took what the record said for what the player knew. It must now quote the screen, and code
  looks the words up (`proven`).
- *The world's rules overlooked*: a player ate three times from a table that turns whoever eats there into a giant, and nothing
  happened, though the rule was in the prompt. `scene::laws` now picks out the rules that name what the player is doing and puts
  them after THE PLAYER TYPES, and the referee has to fill in `rule`.
- *A boat that barred the way*: rooms came back with "a flat boat on a rope" as a barrier, and the player was told they had
  crossed but stayed put. `Barrier::carries` makes anything that ferries people no barrier, and a referee's `move` opens
  whatever has no lock.
- *The author's exits left out*: a room was built without its way to the next key place. `build::ways` reads them off the page
  from both ends, tells the room builder, and adds any still missing.
- *Still wading*: a heron who became a man again went on standing on one leg. A new body or a new companion drops the old plan.
- *"Give me a trade and a place"*: asked about their best friend, the hero was told to supply one. See THE HERO HAS A PAST in
  `referee.md`.
- *Woke in one place, stood in another*: whoever tells a defeat must name a listed room (`wakes`), and the code moves them there.
- *Shut in*: five of ten key places had no way to them, because a hatch that only a small body fits counted as a road.
  `World::open_roads` counts what this hero can use from here; at none, `build::road` adds a way that names where it goes. Old saves too.
- *Rooms built side by side* claimed each other in contrary directions. All neighbours are now settled on first and pencilled in
  (`Game::pencilled`); a room that no longer fits when it arrives is asked for once more (`build::outdated`).
- *The author's notes read out to the player*: whoever writes the opening no longer sees GUIDELINES (`build::opening`), and
  `Adventure::echoed` checks. The hero is made after the story, not beside it: the story had a cooper, the sheet a surveyor.
- *Tax Clerk Orrin* made every sentence about the tax barge vanish while he was elsewhere (`tidy::called`).
- Score: milestones add up to 90, and at most 10 come from `award` (`story::BONUS`), so 100 is the most there is.

## Releasing
Raise `version` in `Cargo.toml`, run `cargo check` so that `Cargo.lock` follows, and push a tag such as `v0.1.0`.
`.github/workflows/release.yml` builds for Linux, macOS and Windows and leaves a draft release to look over and publish.
`packaging/pack.py` makes each archive, with the licences of everything compiled in. The installers fetch the latest
published release and check it against `SHA256SUMS`.

## Not tested or not done
- Balance: the rules have been watched in play, never tuned by simulation.
- The `gemini` picture provider with a real key; a real 16-colour terminal.
- Small local models have had little testing. Which ones can keep a game together is worth finding out.
- Leaving and rejoining a running game, and restarting the program from the browser, exist on Linux and macOS only.
