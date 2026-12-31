# How an icon moves

An icon moves only when that says something, and the movement says what the thing does. It is written in the icon's
own SVG, on the parts that move. A program that does not know these attributes draws the icon at rest.

## When it moves

- **A click, or a key that does the same**: the icon of the control that was pressed, once and to its end, wherever the
  pointer goes meanwhile. If the click changes the icon (on to off), the new one moves. The engine does it: the view
  says nothing.
- **What it stands for changes**, and nobody touched it: the view says what that is. `.tells("wifi", state)` moves it
  when `state` is another one, `.counts("notices", many)` when there are more, and `.arrives(…)` also as the window
  that says it opens. A click that brings the same change does not move it twice.
- **The pointer comes over it**: only with `.hints()` on its control, for the few where the movement shows what the
  click will do and cannot be taken back lightly (the trash opens its lid). Never in the bar, the tiles, the
  categories of Ajustes or the dock: the pointer goes by there all the time. `views::icon_tests` has the list.

Ajustes → Animaciones y efectos → Íconos (`animations.icons`) says it for all of them: `used` is the above, `hover`
moves every one also under the pointer, `still` none. Less motion, or no animations: none.

## The two attributes

They go on a `<path>`, `<circle>`, `<rect>`, `<line>` or `<g>`, also inside a `<mask>`:

- **`data-pose="…"`**: where it goes. Under the pointer it is held while it stays; with a click or a change it goes
  there and comes back.
- **`data-play="…"`**: plays once, there and back, and ends at rest.

A part may have both, and an icon may mix parts with one and with the other.

```
data-pose="move 0 -2.25"
data-play="scale 1.25 at 12 9.75 after 60 in 300"
           ^verb ^to     ^around   ^delay   ^how long
```

## What a part can do

| verb | numbers | at rest |
|---|---|---|
| `move X Y` | grid units, y goes down | `0 0` |
| `turn D` | degrees, clockwise, around `at X Y` (without it, 12 12) | `0` |
| `scale K` or `scale KX KY` | times its size, around `at X Y` (without it, 12 12). The stroke grows with it | `1` |
| `fade A` | how much is seen, 0 to 1 | `1` (`0` in a part with `visibility="hidden"`) |
| `draw B` or `draw A B` | the piece of the stroke that is drawn, 0 to 1, from the first point of the path | `0 1` |
| `become SHAPE` | another shape of the same part, with the stroke as wide as always: the `d` of a path with the same commands in the same order, `x y width height rx` of a rect, `cx cy r` of a circle | its own |

After it, in any order, only what is not the usual:

| word | meaning | without it |
|---|---|---|
| `at X Y` | the point it turns or grows around | `12 12` |
| `after MS` | delay, for parts that go one after another | `0` |
| `in MS` | how long it takes, all of it | a pose `200`, a play `320` |
| `out`, `spring`, `even` | the pace: the shell's ease-out, the push of its panels, or constant (something that spins) | `out` |

- **Several at once**: separate them with `;`. Each has its own words: `data-pose="move 0 -2.25; turn 15 at 12 6"`.
- **Steps** (only in a play): more numbers after `>`: `data-play="turn 12 > -12 > 6 at 12 3 in 420"`. It goes through
  them and then to rest; each leg takes the same time.
- **`from`** (only in a play): the part is there at once and comes to rest from it: `from draw 0` (the stroke is
  drawn again), `from move -4.5 0` (it slides in), `from turn -360 at 12 13.5` (one whole turn).
  While its `after` has not passed, it waits at that place.
- **A part that is only seen while it moves** has `visibility="hidden"` and a `fade`:
  `<path visibility="hidden" data-play="fade 1" d="…"/>`.
- **Groups**: what a `<g>` does, all that is in it does, on top of what each part does by itself. A `<g>` with a
  `mask` takes its mask along. Something that moves inside of it leaves the mask where it is; to move the hole, write
  the same movement on the shape inside the `<mask>`. Never write a movement on a single shape that has a `mask`:
  put it in a `<g>`.

## The limits (the tests check them)

- `after` + `in`: 450 at most in a play, 250 in a pose.
- Nothing goes out of the 24 x 24 box in any frame: a part at the edge of the drawing has less than 1.875 units
  to go outwards.
- The same verb of `fade`, `draw` and `become` once per part.

## What makes a good one

- **One idea**, the one of the thing: the dock's tiles hop, the clock's hand turns, the shutter closes. What does not
  change stays still, so that the eye has something to compare with.
- **Big enough**: one pixel is 1.125 units at 16 px. A move under 1.5 units or a scale under 1.12 is not seen.
  2.25 is a good step, 3.375 a big one.
- **A pose ends on the grid** of `STYLE.md` (moves of 1.125, 2.25, 3.375), or its straight lines are grey for as
  long as the pointer is there. A play may go anywhere, it does not stay.
- A pose is for a state you can hold (opened, lifted, grown, pointed); a play for something that happens (a click,
  a beat, a turn).
- One after another: 40 to 70 ms between parts. More than four parts, 30.
- Neighbours in a row do not move the same way.
- An off icon draws its mark: the slash with `data-play="from draw 0 in 300"` on its line, the small x the same in 320,
  and the same on the black line of the mask, if there is one. The eye of `controls-hidden` closes (`from become`) and then
  its lashes are drawn.
  What the on one does (the waves, the voice) is what the off one has not.
- A part with a `transform` of its own moves and turns in the 24-unit grid all the same; only the numbers of a
  `become` are its own, before the `transform`.

## Five worked examples

The record dot beats once:

```svg
<circle cx="12" cy="12" r="9"/>
<circle cx="12" cy="12" r="4.5" fill="currentColor" stroke="none" data-play="scale 0.7 > 1.2 in 400"/>
```

The dock's tiles hop one after another:

```svg
<rect x="5.25" y="14.25" … data-play="move 0 -3.375 in 260"/>
<rect x="10.3" y="14.25" … data-play="move 0 -3.375 after 70 in 260"/>
<rect x="15.375" y="14.25" … data-play="move 0 -3.375 after 140 in 260"/>
```

The hand of the stopwatch goes all the way around, and its button is pressed:

```svg
<circle cx="12" cy="13.5" r="7.5"/>
<path d="M9.75 3h4.5" data-play="move 0 1.125 in 160"/>
<path d="M12 13.5V9.75" data-play="from turn -360 at 12 13.5 in 420"/>
```

The notch grows and stays grown while the pointer is over (the same path, with other numbers):

```svg
<path d="M7.5 4.125H4.5a1.5 1.5 0 0 0-1.5 1.5v12.75… h-3v4.5a2.25 2.25 0 0 1-2.25 2.25h-4.5…z"
      data-pose="become M6.375 4.125H4.5a1.5 1.5 0 0 0-1.5 1.5v12.75… h-1.875v6.75a2.25 2.25 0 0 1-2.25 2.25h-6.75…z spring"/>
```

The sound comes out of the speaker, and a second wave that is not there at rest goes after the first:

```svg
<path d="M3 8.625h4.125L12 4.5v15l-4.875-4.125H3z"/>
<path d="M16.5 8.3a5.6 5.6 0 0 1 0 7.4" data-play="from fade 0 after 40 in 200"/>
<path d="M19.6 5.9a9.6 9.6 0 0 1 0 12.2" visibility="hidden" data-play="fade 1 after 120 in 320"/>
```

## Seeing it

The film strip (the frames at 0, 25, 50, 75 and 100 %, and the way back of a pose; 16 and 24 px and one bigger, scale
1 and 4/3, dark and light) and the moving sheet (an MP4 in which each icon plays in its turn, big and at its real
size). Both say of each icon whether it is right, with the same checks as the tests. Of the list of `ui/icons.rs`:

```sh
SHOTS=folder ONLY=dock,notch scripts/dev/cargo-prueba test --profile prueba --lib icon_film -- --ignored --nocapture --test-threads 1
SHOTS=folder ONLY=dock,notch scripts/dev/cargo-prueba test --profile prueba --lib icon_movie -- --ignored --nocapture --test-threads 1
```

`FILES="a.svg b.svg"` instead of `ONLY` takes any files, also ones that are not in the list yet. Every movement of the
list is checked by the tests of `ui::icon_motion`.

## Known

- The still drawing and the rest frame of a movement can differ in one pixel at the edge of a mask (`icons::still` and
  `Moves::raster` round it differently). `recorder/zoom-keep-all` has 5.24 instead of 5.25 in its mask only to go around it.

## A glyph of the font

It has no parts, and moves whole. The ones that are pressed to do something (delete, copy, undo, close, back) and the
ones that tell something have their usual movement (`icon_motion::usual`); a view may say another one, on the button or
on the glyph:
`k::ghost(g::X, …).moves(icon_motion::QUARTER_TURN)`, or `NUDGE_RIGHT` and its sisters, `POP`, or a play written like
the ones above (only `move`, `turn` and `scale`). For the rows where some would move and some would not.
