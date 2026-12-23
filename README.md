# Zinfinite

Text adventures in the old manner, told by an AI that has to follow the rules.

    You are standing in a field of ripe barley at the foot of Gannet Hill. To the north is the house that was
    your great-aunt Prudence's and is now, according to a solicitor's letter in your pocket, yours.

    > read the note under the milk bottle

A prompt, a dungeon lamp, a character sheet, dice, a map that draws itself as you explore, and people with lives of their
own. You can type anything. Program code keeps the world and rolls the dice; the AI imagines, judges and narrates. So the
door you locked stays locked, and what you dropped in the well is still in the well.

It runs in a terminal on Linux, macOS and Windows, or in a browser with pictures beside the text.

## Install

**Linux and macOS**, in a terminal:

    curl -fsSL https://raw.githubusercontent.com/ehewlett3/zinfinite/main/install.sh | sh

**Windows 10 and 11**, in PowerShell:

    irm https://raw.githubusercontent.com/ehewlett3/zinfinite/main/install.ps1 | iex

Then type `zinfinite`. Running the same line again updates it. No administrator rights are needed.

Or download the archive for your system from the
[releases page](https://github.com/ehewlett3/zinfinite/releases) and run the program inside. If macOS or Windows warns that it
comes from an unknown developer, that is because the program isn't signed; on a Mac, right-click it and choose Open.

To build it yourself, install [Rust](https://rustup.rs) and a C compiler, then run
`cargo build --release` in this folder. The program is `target/release/zinfinite`.

To remove it, delete the program (`~/.local/bin/zinfinite`, or `%LOCALAPPDATA%\Programs\zinfinite` on Windows).
`zinfinite config` shows where your settings and saved games are.

## Choose who tells the story

The first time, the game asks for a text AI. It tries out what you give it, and saves it only if it works.

| | What to do | Cost |
|---|---|---|
| **On your own computer** | Install [Ollama](https://ollama.com), fetch a model with it, and type `OLLAMA` | Free and private. Needs a good graphics card; small models are quicker to lose the thread |
| **Online** | Paste an API key from [DeepSeek](https://platform.deepseek.com), OpenAI, Anthropic, Gemini or OpenRouter | About a third of a US cent a turn with DeepSeek, which the game was made with |
| **On a ChatGPT plan** | Install OpenAI's Codex program, run `codex login`, and type `LUNA` | Uses your plan's Codex allowance |

Any other service that speaks OpenAI's protocol works too: type its address. `/config` on the title screen changes your mind
later, and `zinfinite costs` adds up what has been spent.

What you type and the state of the story are sent to the AI you choose, and nowhere else. Keys are kept in the settings file on
your computer, unencrypted.

## Play

Type what you want to do: `open the chest`, `ask the miller about the bell`, `n`. The old short forms work: `L`, `I`, `X LAMP`,
`Z`, `G`, `SAVE`, `RESTORE`, `UNDO`. `/help` lists the rest.

- `/map` shows where you have been, `/hint` gives a nudge, `/journal` remembers for you.
- `/theme green`, `amber`, `blue` and `white` are one-colour screens. `/theme color` gives each kind of text its own.
- Every turn is saved as it happens. On Linux and macOS, leaving the terminal leaves the game where it was: run
  `zinfinite` again from anywhere, SSH included. On Windows, choose it again on the title screen.
- When you have won, `/sequel` begins the next book in the same world with the same hero.

Three new adventures come with it, all suitable for the family:

- **The House Below the Hill**: you have inherited a sinking house and the government office underneath it.
- **The Changing Wood**: your friend has walked into a wood that lends shapes.
- **The Castle Under the Castle**: a treasure hunt, a little different every time.

And three old ones, complete, room for room and puzzle for puzzle:

- **Zork I**, **Zork II** and **Zork III**, by Marc Blank, Dave Lebling, Bruce Daniels and Tim Anderson (Infocom, 1980 to 1982),
  adapted, unofficially, from the source that Microsoft released under the MIT licence.

In these the program itself knows how everything works, so most turns are instant and cost nothing. Only what the old parser would
have refused goes to the AI. You can pick a leaf in the forest now, or talk the troll into something, and a good idea may solve a puzzle in
a way its authors never thought of.

The game asks the AI to keep every story fit for the whole family. An AI can still surprise you, so with
young children, play along.

## In a browser, with pictures

    zinfinite web

It asks for a password the first time. Then open http://127.0.0.1:7843. It is the same screen as the terminal, with the picture
and the map beside it. `/config network` on the title screen lets other computers and phones in your home join in;
connections from the internet are refused. On the home network the traffic is not encrypted, the password included.

Pictures are optional and can come from:

- **This computer, free.** `zinfinite setup-pictures` fetches the picture maker, about 5 GB. It is ready-made for
  Linux and Windows PCs and Macs with Apple chips, and wants a graphics card with about 5 GB of free memory.
- **Gemini or OpenAI**, with a key. These cost money, so they draw only when you type `/illustrate`.
- **A ChatGPT plan**: type `CODEX` when asked about pictures. It too draws only for `/illustrate`.

In a terminal, `/illustrate` paints the scene in characters.

## Write your own

An adventure is one plain text file. [docs/ADVENTURES.md](docs/ADVENTURES.md) says how. Put yours in the `adventures` folder inside
the data folder that `zinfinite config` names (`~/.local/share/zinfinite/adventures/` on Linux and macOS,
`%LOCALAPPDATA%\zinfinite\adventures\` on Windows), and it appears on the title screen. `zinfinite check my-adventure.txt` looks
it over for mistakes. A whole world can be laid down in advance too, as Zork is: [docs/WORLDS.md](docs/WORLDS.md).

## Help out

Bug reports are welcome, above all from systems we can't try ourselves. [docs/DEVELOPING.md](docs/DEVELOPING.md) explains the code
and how to try things without spending money.

## Licence

[MIT](LICENSE), adventures included. The Zork adventures are adapted from the
original source, copyright (c) 2025 Microsoft, under [the same licence](adventures/worlds/LICENSE-ZORK.txt)
([Microsoft's announcement](https://opensource.microsoft.com/blog/2025/11/20/preserving-code-that-shaped-generations-zork-i-ii-and-iii-go-open-source/),
and the source of [I](https://github.com/historicalsource/zork1), [II](https://github.com/historicalsource/zork2) and
[III](https://github.com/historicalsource/zork3)). That licence grants no rights to trademarks. The name Zork is used here only to say
which games these are; the adaptations are unofficial, neither made nor endorsed by Microsoft, Activision or the original authors.
`zinfinite licences` prints both licences. The browser page contains xterm.js, under its own MIT licence. Zinfinite is a homage to
the text adventures of the 1980s. It is not connected with Infocom, its successors or the makers of any other game or AI service.
