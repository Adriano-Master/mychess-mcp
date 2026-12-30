# Annotating a MyChess study

How to write annotations the study tools accept. The server stores what you
send; it does not rewrite your prose.

## Move glyphs (NAGs)

`nags` takes either the symbol or `$n`; both store the same glyph.

| Symbol | NAG | Meaning |
|---|---|---|
| `!` | `$1` | good move |
| `?` | `$2` | mistake |
| `!!` | `$3` | brilliant move |
| `??` | `$4` | blunder |
| `!?` | `$5` | interesting move |
| `?!` | `$6` | dubious move |
| `=` | `$10` | equal position |
| `~` | `$13` | unclear position |
| `+=` | `$14` | White is slightly better |
| `=+` | `$15` | Black is slightly better |
| `+/-` | `$16` | White is clearly better |
| `-/+` | `$17` | Black is clearly better |
| `+-` | `$18` | White has a winning advantage |
| `-+` | `$19` | Black has a winning advantage |
| `ZZ` | `$22` | White is in zugzwang |
| `zz` | `$23` | Black is in zugzwang |
| `+>` | `$40` | White has the attack |
| `->` | `$41` | Black has the attack |
| `=/&` | `$44` | compensation for the material |
| `N` | `$146` | novelty |

One or two glyphs per move is enough: a glyph for the quality of the move
(`!`, `?!`, `??`) and at most one for the resulting position (`+=`, `+-`).

## Arrows and squares

Marks go in the `arrows` and `squares` fields, never in the comment text: a
`[%cal ...]` or `[%csl ...]` written inside a comment is removed and reported
as a warning. An arrow names two squares (`e2e4`), a square names one (`d5`).

| Colour | Code | Use it for |
|---|---|---|
| Green | `G` | the plan, the move to play, the good square |
| Red | `R` | the threat, the weakness, the move that loses |
| Yellow | `Y` | an alternative, something to watch |
| Blue | `B` | structure: a file, a diagonal, a square to remember |

Three or four marks per position read well; a dozen read as noise.

## Comments

- `comment` goes after the move, `comment_before` in front of it. Use
  `comment_before` for "the plan of the whole line" and `comment` for "what
  this move does".
- At most 4000 characters, no control characters.
- `[%eval]`, `[%clk]` and `[%emt]` written in the text are removed. An
  evaluation reaches the study only through `engine_analyze` with `insert`,
  which writes it with the engine and the depth.
- Write the prose in the language of the study (its `language`), and keep it
  about ideas: what the move attacks, what it prepares, what to do if the
  opponent answers differently.

## Moves inside a comment

Always write moves in **English SAN**, whatever the language of the prose:
`Nf3`, `Qxd5`, `O-O`, `exd5`, `e8=Q+`, `Rfd1`. Do not translate the piece
letters (not `Cf3`, not `Sf3`) and do not use figurines. Squares are always
`a1`-`h8`. English SAN is what the tools validate, so a reader — and the
server — can check every move you mention.

Give a whole line, not a bare move, when the point needs it: "6...e5 7.Nb3 Be7
is the main line" says more than "e5".
