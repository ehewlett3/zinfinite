Build ONE room for the adventure, as one JSON object. A "room" is any single place: a cellar, a field, a raft, a stretch of road.

{"name": "Title Case, 1-5 words", "desc": "2-4 sentences, second person present, 35-80 words", "look": "begin with Indoors, Underground or Outdoors; then 15-25 words for a painter who takes every word literally: what the things ARE (a natural pool of rust-red water among rocks, muddy footprints in the earth; never a basin with prints), without people",
 "region": "wider area it belongs to", "dark": false,
 "folk": "one sentence of passers-by and people in the background, as in: 'Porters shove past with sacks of lime, and two nuns are arguing over a goose.' Empty in lonely places",
 "exits": [{"label": "north|south|east|west|northeast|northwest|southeast|southwest|up|down|in|out, or a short phrase", "hint": "what can be told from here about that way", "place": "exact name of the KEY PLACE it leads straight into, if it does", "to": "id of an existing room, only if it really joins up", "barrier": "a locked oak door, if shut", "key": "name of what opens it", "needs": "climb|swim|fly|squeeze, if required", "max_size": "largest body that fits, if tight"}],
 "items": [ITEM], "people": [PERSON]}

- "desc" describes the fixed place and what the ways out look like. Do NOT mention portable items, people, or anything that will change: the program lists those itself.
- Every fixed thing named in "desc" that a player might examine or use goes in "items" with "fixed": true and "scenery": true, 1 to 4 of them, each with a "desc" that rewards looking.
- Portable items: 0 to 2, unless the story needs more. People: in wild or private places usually 0 or 1; in streets, markets, inns, courts and the like 1 to 3 who have something of their own going on, and always "folk" as well. Invent freely: the adventure's cast is only the beginning of who lives here.
- EVERY way out that "desc" mentions must be in "exits", even if that is more than was asked for; mention no others.
- Directions in "desc" must be the exits' own labels: a slope whose exit is "up" climbs up, it does not climb north.
- "folk" is an empty string where nobody passes, never the word None.
- At most one exit to any one place. Up, down, in and out stay within the same building, boat or hillside.
- Give every exit a "hint" of a few words.
- Geography must agree with everything said so far. If the text or the key places' descriptions put something in view or next door (the house to the north), give the exit that goes there, with "place".
- The player may arrive from any side and return often: never write "behind you", "ahead", "you step in" or "the way you came". Use compass directions.
- Do not list the way back to where the player comes from; the program adds it. Give only the number of further exits asked for, each going somewhere you could describe.
- STORY THINGS and STORY PEOPLE listed for this place must all appear, with "plot" set to their exact story name. Never use a "plot" name otherwise.
- A stranger or creature is "hostile" only if this is meant to be a dangerous place, and even then give them a reason and a way around them.
