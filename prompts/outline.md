Read the adventure below and lay out its story so that it can be won. Answer with one JSON object:

{"premise": "3-6 sentences: the situation and the truth behind it",
 "goal": "one sentence: what winning means",
 "first_aim": "one sentence the player could work out from the opening",
 "tone": "how to tell it, in one or two sentences",
 "art_style": "one sentence on the medium and colours of small, low-colour illustrations; no weather, places, plants or people",
 "rules": ["4-8 rules of this world that decide what can happen, including how its magic and transformations work"],
 "defeat": "what losing a fight or failing badly leads to here, instead of death",
 "start_hour": 8, "opening": "ONLY if the adventure has no OPENING section: 2-3 short paragraphs, second person, that begin the story; otherwise empty",
 "endings": ["1-3 possible endings, a sentence each"],
 "milestones": [{"title": "short", "when": "what has to be true for this to count as done",
   "routes": [{"how": "one way to do it", "needs": ["exact names of the places, items and people it depends on"], "violent": false}],
   "hints": ["a vague nudge", "a clearer one", "plainly what to do"]}],
 "places": [{"name": "Key Place", "desc": "what it is, what can be found there, what it leads to", "secret": "what only the game knows"}],
 "items": [{"name": "Thing", "desc": "what it is and does", "place": "exact name of the key place where it starts, or \"player\" if the hero has it from the beginning", "secret": ""}],
 "people": [{"name": "Name", "desc": "species, looks, manner, what they want, what they know, how they feel about the player, any magic they have", "place": "exact name of the key place where they start", "secret": "what they hide"}]}

- 4 to 7 milestones in order. The LAST milestone is winning itself.
- No milestone may be finished already when the story opens, or by merely reading one thing in the first room.
- Every milestone has at least two different routes, at least one with "violent": false.
- 8 to 14 places in the order a player would sensibly meet them. The FIRST is the exact spot where the OPENING happens, and whoever and whatever the OPENING shows there starts there.
- Each place is somewhere of its own that can be walked to from its neighbours. A pool, an altar or a stone inside another place belongs in that place's "desc", not in the list.
- The hero is not in "people". What the errand delivers or needs from the start is an item with the place "player".
- Everybody has a proper name, the rival and the friend included, and whoever the opening or an errand depends on is in "people". Never a bare "Rival" or "Clerk".
- Use the adventure's own places, items, people and names where it gives them. Keep every fact.
- Clues to each secret are to be found in at least two places.
