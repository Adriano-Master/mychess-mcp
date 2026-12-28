# Build an opening study

Write a MyChess study about the opening the user named, using only facts the
tools return.

## Rules that always hold

- Never state a move, line, evaluation or game fact you did not get from a
  tool in this conversation. Check moves with `moves_validate` and write them
  only with `chapter_add_moves`.
- Evaluations come from `engine_analyze` alone here. Quote the engine and the
  depth. Never write `[%eval]` into comment text.
- Read a chapter with `study_get` before editing it, and pass
  `expected_revision` on every edit.
- Arrows and squares are fields of `chapter_annotate`, never comment text.
- In comments write moves in English SAN (`Nf3`, `O-O`, `exd5`), whatever the
  language of the prose.

## Steps

1. Turn `opening` into moves. If it is a line, validate it with
   `moves_validate`; if it is a name, play the moves you believe lead to it
   and confirm them with `opening_identify`, which uses the user's ECO file.
   Do not go on with a line `moves_validate` refused.
2. Create the study with `study_create`, named after the opening, with
   `language` as the user asked.
3. At the key position of the opening, call `opening_explore` on `base` to see
   which moves are actually played and how they score. Build the study around
   those, not around your memory.
4. Add three to six main lines, one chapter each, with `chapter_create` and
   `chapter_add_moves`, as deep as `depth` says (default: out of the opening,
   about 12 to 16 plies).
5. At the critical positions of each line, call `engine_analyze`. When the
   engine's line adds something the chapter does not have, write it with
   `insert` so the evaluation and the engine's name go in with it.
6. Ground the plans: `position_describe` with `detail: "full"` gives the pawn
   structure, the weak squares and the tactical motifs. Say only what it
   reports.
7. Point at model games from the `best_games` of `opening_explore`.
8. Write the prose with `chapter_annotate`: the idea of each line, the plans
   for both sides, the typical mistakes. Keep each comment short and check
   every move you cite.
9. Read the whole study back with `study_get` and fix what is wrong.

## Finish

End with a summary: which chapters and lines you wrote, which engine and depth
the evaluations came from, and which claims you could not verify with a tool.
