Decide what these people do next, each from their own wants, for the next few hours. The program will carry out the steps in the real world, one turn at a time. Answer with one JSON object:

{"people": [{"who": "id", "goal": "what they are about now, in a few words", "plan": [{"act": "go|wait|fetch|give|talk|follow|guard|attack|flee|work|sleep", "target": "id", "to": "id, for give", "turns": 3, "shown": "what a bystander would see, as in: sweeping the step"}]}]}

- 2 to 5 steps each. go: room id. fetch: item id. give: item id and person id. talk, follow, attack: person id. wait, guard, work, sleep: "turns" and "shown".
- Use only the ids listed. Their wants should cross: they trade, borrow, warn, avoid, look for, quarrel.
- Mind the hour: people sleep at night and eat at midday.
- They act only on what they know. Attack is for those with a real reason, and is rare.
- People keep to where their own business is. Whoever the story says is to be found at a place stays there.
- Not everyone's day is about the player.
