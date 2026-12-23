# Writing a whole world in advance

An ordinary adventure is a sketch, and the AI fills it in as you play. A *world file* is the opposite: every room, thing, person
and puzzle is written down, and the program runs it by its own rules. The three Zork games are made this way
(`adventures/worlds/zork1.toml` and the others), and they are the best examples to learn from.

## Who does what

1. The program tries what the player typed: its own commands first (going, taking, looking, fighting), then the world's rules.
2. **If it can do the thing, it does it**, at once and without asking anybody.
3. **If it could only refuse, it asks the AI instead**, and says why it was stuck. "You can't see any leaf here" is never the last
   word in a forest. The AI may allow it, half allow it, or refuse it with better grace.
4. A refusal *you* wrote as a rule is kept as you wrote it.

The AI can set off one of your rules when the player's idea amounts to the same thing, and may let a good idea through that you
didn't think of. It can't invent treasures, tools, doors or people. Without an AI set up, the program gives its plain refusals, and a
world can still be played to the end.

## The two files

`adventures/my-world.txt` is a short ordinary adventure file with `world = my-world` under `== SETTINGS ==`. It needs a TITLE and
GUIDELINES, and takes TAGLINE, OPENING and PLAYER as well. The world is in `adventures/worlds/my-world.toml`. Put both in your own
adventures folder (`zinfinite config` names it). `zinfinite check my-world.txt` reads both and lists the mistakes.

A small one, complete:

```toml
start = "HALL"
max_score = 10
goal = "Get the lamp-lighter's ring."
notes = "The well is dry. The bucket would bear a child, not a grown person."
flags = ["DOOR-SHUT"]                      # true from the start

[let]                                      # conditions with a name
READY = "has:LAMP, burning:LAMP"

[dark]
warning = "It is dark. Something breathes."
chance = 50                                # percent, each step from dark to dark
death = "It wasn't breathing for its health."

[death]
lives = 2                                  # -1: any number
penalty = 5
wakes = "HALL"
message = "*** That was the end of you ***"
again = "Or not quite."
last = "This time it was."

[room.HALL]
name = "Hall"
text = "A bare hall. {door}"
[room.HALL.exits]
south = { to = "CELLAR", if = "!DOOR-SHUT", else = "The door is shut." }
north = "=Only a painted door, and badly painted."
[room.HALL.slots]
door = [
  { if = "DOOR-SHUT", text = "A door to the south is shut." },
  { text = "A door to the south is open." },
]

[room.CELLAR]
name = "Cellar"
dark = true
text = "A low cellar."
points = 5                                 # for getting here
note = "The AI is told this. The player isn't."
[room.CELLAR.exits]
north = "HALL"

[item.LAMP]
name = "brass lamp"
words = ["lantern"]
in = "HALL"
first = "A brass lamp hangs on a nail."
lamp = { left = 200, says = [[20, "The lamp flickers."], [0, "The lamp goes out."]] }

[item.RING]
name = "silver ring"
in = "CELLAR"
worn = "finger"

[[rule]]
do = ["open ?south door", "push ?south door"]
at = ["HALL"]
if = "DOOR-SHUT"
text = "It opens with a groan."
then = ["clear DOOR-SHUT"]
note = "Anything that would really force an old door will do."

[[rule]]
do = ["rub RING"]
if = "has:RING, READY"
text = "The lamp burns gold, and somebody says thank you."
then = ["score 5 the ring", "win"]

[[step]]                                   # for /hint: three hints, from vague to plain
title = "Get into the cellar"
done = "!DOOR-SHUT"
hints = ["You haven't tried everything here.", "Doors open.", "Open the door."]
```

Names you make up (HALL, LAMP, DOOR-SHUT) are in capitals.

## Rooms, things and people

**Room**: `name`, `text`, `region` (a group: `at:REGION` in conditions), `dark`, `water` (things dropped here are lost), `sacred` (the
prowler stays out), `points`, `note`, `look` (for the painter), `exits`, `slots`. A `{word}` in the text is replaced by the first
line of that slot whose `if` holds.

**Exit**: a room; `"=text"` for a way that is never open; or `{ to, if, else, or, secret }`. `else` is said when `if` doesn't
hold, and `or` is a room it leads to instead. With `secret`, the way isn't there at all until that holds.

**Thing**: `name`, `words` (other nouns and adjectives), `in` (a room, container or person), `desc`, `first` (how it is told
until somebody moves it), `lying` (afterwards), `read`, `weight`, `points` (for first taking it), `home` (for putting it in the
container that the top-level `home` names), `worn` (where on the body), `weapon`.
Yes or no: `fixed` can't be taken; `scenery` is already in the room's text, so it isn't listed; `holds`, `open`, `locked`;
`hidden` until a rule shows it; `shining` gives light. `lamp = { left, says }` can be lit.

**Person**: `name`, `words`, `in`, `desc`, `shown` (how they are told in the room), and for the AI to play them by: `nature`,
`manner`, `goal`, `secret`, `pronouns`, `species`. For fights: `stance` (`friendly`, `neutral`, `wary`, `hostile`), `strength`, `agility`,
`vitality`, `level`, `claws`, `deadly`, `blows`. `mute` people don't talk.

**The whole world**, at the top of the file: `start`, `hour`, `premise`, `tone`, `goal`, `notes` (for the AI, everywhere), `max_score`,
`ranks`, `home`, `danger`, `art_style`, `next` (the adventure that `/sequel` leads to), `flags`, `puzzle`. `[prowler]` is
somebody who wanders about and steals; see the thief in `zork1.toml`.

## Rules

A rule runs when something is typed (`do`) or happens (`on`), in the rooms in `at` (all, if none are given), if `if` holds. For typed
lines the first rule that fits wins. All rules that fit an event run, in order. `chance` is a percentage, `once` means one time ever,
`id` is needed only for `pick`, and `note` tells the AI what else would do.

### What is typed

| In a pattern | Fits |
|---|---|
| `open`, `open\|push` | that word, or either |
| `?big` | the word, or nothing |
| `LAMP`, `LAMP\|TORCH` | anything the player might call that thing or person, if it is here |
| `ANY`, `TREASURE` | something the player carries; the second only if it has `points` |
| `NUMBER` | a number up to 999 |
| `*` | one or more words of any kind |

In `then`, `THAT` stands for the thing or number that was named, and `{that}` for its name in the text. Leave out *the*, *a*, *my*, *with*,
*to*, *on* and other small words: the parser drops them. It also puts everyday verbs into one form ("get" is `take`, "hit" is
`attack`). `check` says so if a pattern uses a word that never gets through.

### When it happens

`enter`, `leave`, `leave north`, `turn` (every turn), `clock NAME` (when that clock runs out).

### Conditions

A comma means *and*, `|` means *or* (and binds tighter), `!` means *not*. `GRATE-OPEN, has:KEY|has:PICK, !at:CAVE`

| | |
|---|---|
| `FLAG`, or a name from `[let]` | it is set, or holds |
| `FLAG=3`, `<`, `>`, `<=`, `>=` | a flag as a number. Also `things`, `load` (carried), `hoard` (brought home), `turn`, `score` |
| `has:THING`, `worn:THING` | the player carries it, wears it |
| `at:ROOM`, `at:REGION`, `seen:ROOM` | the player is there, has been there |
| `here:THING`, `here:PERSON` | within reach; in the room |
| `in:THING:PLACE` | it is in that room, container or person; `here` for this room. Also `in:PERSON:ROOM` |
| `lying:ROOM` | something that can be carried lies there |
| `open:`, `hidden:`, `gone:`, `burning:`, `shining:` | of a thing: open; hidden; out of the game; alight and in this room; alight anywhere |
| `beaten:`, `angry:`, `gone:` | of a person: past fighting; hostile; dead or nowhere |
| `due:CLOCK` | it is running |
| `lit`, `fight`, `always`, `never` | there is light; there is an enemy here |

### Effects

| | |
|---|---|
| `say TEXT` | |
| `when CONDITION: EFFECT` | only if that holds by now |
| `set FLAG`, `set FLAG 4`, `clear`, `toggle`, `add FLAG 1` | |
| `move THING PLACE` | a room, container, person, `me`, `here` or `nowhere`. Shows it if it was hidden. Also `move PERSON ROOM` |
| `pour PLACE PLACE` | everything loose goes from one to the other; `pour me here` empties the hands |
| `show`, `hide`, `open`, `close`, `light`, `douse`, `fix`, `free` THING | `fix`: it can't be taken any more |
| `rename THING new name: how it lies there now` | |
| `stands PERSON text` | how they are told from now on |
| `kill`, `anger`, `calm`, `join`, `part` PERSON | `join`: they go where the player goes |
| `go ROOM`, `go ROOM\|ROOM` | the player is there; one of them by chance |
| `walk DIRECTION`, `flee` | as if they had typed it; by whichever way is open |
| `stay` | in a `leave` rule: they don't get away |
| `score 5 what for`, `hurt 3`, `die`, `win` | |
| `clock NAME 4`, `stop NAME` | in four turns |
| `pick a\|b\|b` | run one of the rules with these ids, by chance. Repeat one to make it likelier |
| `under NAME MINUTES text` | a condition of the player's. `frozen` stops them doing anything, `fenced` stops them walking |
| `spill`, `rob PLACE A\|B` | something falls from the player's hands; one of these goes from them to there |
| `curse ROOM` | everything of theirs with a `home` goes there |
| `brighten`, `darken` ROOM | |
| `learn FACT` | goes into the player's notes |
| `push DIRECTION` | in the `puzzle` room: the sliding blocks of the Royal Puzzle in Zork III |

## Making sure it can be won

`crates/zi-engine/tests/written.rs` plays each Zork to its end from a list of commands, with no AI. `check` finds names that
belong to nothing, flags that nothing sets, words that can't be typed and scores that don't add up.
