# Build an endgame study

Write a MyChess study about the endgame theme the user named, with the result
of every position taken from the tablebases.

## Rules that always hold

- Never state a move, line or result you did not get from a tool in this
  conversation. Check positions with `moves_validate` (which takes a `fen`)
  and write moves only with `chapter_add_moves`.
- The result of a position comes from `endgame_probe`. Its `dtz` counts half
  moves to the next capture or pawn move, never moves to mate: do not call it
  "mate in n".
- Read a chapter with `study_get` before editing it, and pass
  `expected_revision` on every edit.
- In comments write moves in English SAN (`Nf3`, `O-O`, `exd5`), whatever the
  language of the prose.

## Steps

1. Write the key positions of the theme as FEN and validate each one with
   `moves_validate`. Drop any the tool refuses.
2. Call `endgame_probe` on each. If it answers `not_configured`, say that the
   user has no tablebase and stop: do not guess the result.
3. Create the study with `study_create` and a chapter per position with
   `chapter_create` (`from.fen`), with `language` as the user asked.
4. Build the winning or drawing line move by move: at each position keep only
   the moves `endgame_probe` reports in the same category as the position
   itself (a win stays a win, a draw stays a draw). Write them with
   `chapter_add_moves`.
5. Show the mistake too: one move that changes the category, as a variation,
   with the category the probe gives for it.
6. Find practical examples with `db_search_pattern` on `base`, using an
   `ending-*` preset, and name a few games.
7. Explain the technique with `chapter_annotate`: what the winning idea is,
   which squares matter, what the defender tries.

## Finish

End with a summary: the positions you wrote, the result of each as the
tablebase gives it, and anything you could not check.
