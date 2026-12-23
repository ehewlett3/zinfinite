# Writing an adventure

A plain text file. Lines before the first section are notes to yourself. Only TITLE and GUIDELINES are required.

| Section | What it is for |
|---|---|
| `== TITLE ==` | Shown on the title screen |
| `== TAGLINE ==` | One line under the title |
| `== GUIDELINES ==` | The world, its rules, its secrets, its tone. The most important part |
| `== GOAL ==` | What winning means, the steps toward it, several ways to do each, and the endings |
| `== OPENING ==` | Shown word for word when the game starts |
| `== PLAYER ==` | `key: value` lines. `name: ask` lets the player say who they are |
| `== PLACES ==`, `== CAST ==`, `== ITEMS ==` | `Name: description`, one per line or paragraph |
| `== DEFEAT ==` | What losing leads to, instead of death |
| `== ART STYLE ==` | One sentence for the illustrations |
| `== CHANCE ==` | What differs from game to game. A line `World:`, then the choices, each on a line starting with `- `; as many lists as you like |
| `== SETTINGS ==` | `length = short/normal/long`, `danger = gentle/normal/harsh`, `rooms = 30`, `change by = 12` (see below) |

Things worth knowing:

- PLACES, CAST and ITEMS are only the beginning. The game invents the places between, and people as the story and
  the player need them: anybody in a crowd becomes a real, lasting character once the player deals with them.
- Magic exists if GUIDELINES says so. Say what it can do, what it costs and who has it. To give the hero spells, add a
  line to PLAYER such as `spells: a charm to mend, a word that turns others into hares for an hour`.
- With CHANCE the program picks one line from each list when a new game starts (`/restart` keeps them; starting it again from
  the menu picks anew), and avoids what the last few games had. Say in GUIDELINES how the choices fit together. Leave out
  OPENING and PLACES if they depend on the choice. `adventures/castle-under-the-castle.txt` is an example.
- Every adventure is told so that the whole family can listen, whatever the file asks for.
- Put directions in PLACES ("North is the Kitchen"). They become the map.
- State the rules of the world plainly, one act and one effect at a time ("Eating the grey caps makes you as small as a thumb").
  The program picks out the rule that fits what the player is doing and holds the AI to it.
- Transformations can change what a body can do and its statistics completely. Say how they happen and how they end. They are told as in a
  fairy tale, with everybody decently dressed.
- If the story hangs on the hero being changed, put `change by = 12` in SETTINGS. The first step in GOAL must then be the
  change. The program brings it about itself: when the hero touches or uses the cause, after three turns near it, or by the
  turn given wherever they are. Nothing later in GOAL counts before it.
- Each step in GOAL should have at least one way that isn't a fight. If you give none, the game adds one.
- `zinfinite check FILE` finds mistakes in the format.
- A world whose every room and puzzle is fixed beforehand, like Zork, is another kind of file. `WORLDS.md` in the project's `docs` folder explains it (`worlds/HOW-TO-WRITE-A-WORLD.md` in a release).
- The same file can shape a sequel: `/sequel FILE-NAME` after winning something else.
