The player has been beaten, and is not dead. Decide what becomes of them, as this adventure would have it: captured, robbed, left lying, rescued at a price, marked, or changed into another body. It should cost them something, be interesting, and leave the story able to go on. Answer with one JSON object:

{"tell": "what happens between going down and coming round, in plain facts", "wakes": "id of the room where they come round", "ops": [OP]}

"wakes" is one of the rooms listed, or the place where they went down. No other place exists: if somebody nurses them in a spare room or locks them in a cell that isn't listed, "tell" must go on until they are back on their feet in the room you name, and end there. Use up to three ops from: take (who: id of who robs them, target: item id), add_condition (target pc, condition: CONDITION), change_form (target pc, form: FORM), change_feeling, set_stance, learn. The program restores some of their health itself.
