# nosbar's own icons

Icons drawn for this shell, for what the bar's icon font (Phosphor Bold) has no clear glyph for. They sit next to
its glyphs in the same row, so they are drawn as its family. The numbers are measured on the font, in a 24-unit
grid (its em is the whole 24 x 24 box).

## The file

One SVG per icon, `kebab-name.svg`, in this folder. This header, always the same:

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.25" stroke-linecap="round" stroke-linejoin="round">
```

- One colour, `currentColor`. Only the coverage is used: the bar paints it in the colour of the text around it, so
  no greys, no `opacity`, no gradients.
- `path`, `circle`, `rect`, `line` and, where something has to be cut out around a mark, a `mask` (white keeps,
  black cuts). No `text`, no fonts, no `style`, no links.

## Measures

| | units | in the font |
|---|---|---|
| Stroke | **2.25**, the only weight | 2.24 to 2.27 in every glyph measured |
| Caps and joins | round | round |
| Widest ink | 1.875 to 22.125 (20.25) | camera, monitor, circle of record |
| Centre lines at the edge | **3** and **21** | the same |
| A circle | r 9 (centre line), ink 20.25 | record |
| A square | centre lines 4.125 and 19.875 | stop: 4.5 and 19.5 |
| A wide box (screen, window, card) | 3 to 21 wide, 4.125 or 5.25 to 18.75 or 19.875 high | monitor, app window |
| Corner of a box | rx **1.5** (centre line) for a big one, **0.75** for one of 9 or less | 1.5 monitor, 0.75 stop |
| A dot | r **1.125** to **1.5** | 0.9 in the window glyph, which is lost at 16 px |
| A solid mark (record, play) | r 3 to 4.5, or a triangle with a 1.5 stroke of its own to round it | |
| Middle | (12, 12), by eye: a triangle goes 0.75 to the right | the same |

## The grid that keeps them sharp

The box from 3 to 21 is fitted to whole pixels when an icon is drawn (`ui/icons.rs`): at 16 px and scale 4/3 it is
exactly 16 px, a stroke is 2 px, and **1.125 units are one pixel**. So every straight stroke, across or upright, has
its centre line on this grid, in x and in y:

`3  4.125  5.25  6.375  7.5  8.625  9.75  10.875  12  13.125  14.25  15.375  16.5  17.625  18.75  19.875  21`

A line that is off it is grey at both sides. Curves, slants and dots go where they look best.

A box that comes out one pixel off, 15 or 17 px, is drawn at 16 too: 17 pt at 4/3 and 20 pt at scale 1 are as sharp as
16 pt. From 18 px on it keeps its size, or it would be smaller than the glyph of the font beside it.

12 px is the least an icon is drawn at; one with a mark in its corner wants 16.

## What makes them work at 16 px

- **Air**: 2.25 units (2 px) between the edges of two strokes, 4.5 between centre lines. 1.125 (1 px) is the least, and
  only inside a small mark.
- **Three ideas at most**: the thing, and one mark that says what of it. The mark goes in the bottom right corner (or
  where it means something), and what is under it is cut 1.5 around it.
- **Silhouette first**: two neighbours must differ in outline, not only in what is inside.
- **On and off are the same drawing**, and off has one mark more, the one that leaves the subject whole:
  - **The slash of the font**, `M4.5 3.75 19.5 20.25`, for the system's sound and the microphone (the VPN and the unpin
    too), with 1.5 of air at each side of it cut out of the drawing:

```svg
<mask id="m"><path fill="#fff" stroke="none" d="M0 0h24v24H0z"/><path stroke="#000" stroke-width="5.25" d="M4.5 3.75 19.5 20.25"/></mask>
<g mask="url(#m)">…the drawing…</g>
<path d="M4.5 3.75 19.5 20.25"/>
```

    What is left beside the slash and is smaller than about 2 units goes too: cut it in the mask.
  - **A small x**, 4.5 across, for the pointer and the webcam. The slash goes along the pointer and hides it, and under
    18 px it destroyed the person of the webcam. The x goes where the drawing has room: the bottom right corner of the
    pointer, cut out of it like the slash (`M16.5 16.5l4.5 4.5M21 16.5l-4.5 4.5`), and the empty corner of the webcam's
    screen, top left.
  - **A closed eye** for hidden controls (`controls-hidden`): the eye of `controls` with its lid down and three lashes,
    over the same buttons. What can be shown closed needs no mark.

- **Solid only for small marks**: the record dot, a play triangle, the knob of a slider, a filled half that says
  "this side". Never a filled body, except pause, resume and stop, which are solid everywhere.
- No letters or digits, unless the content is the name itself (GIF, MP4): then they are drawn as strokes too, 1.75
  wide, at least 7 units high.

## Using one

`ui/icons.rs` has the list: a constant, its code point and its file. The constant goes wherever a glyph of the font
goes (`k::glyph(ic::ZOOM_HERE, 16.0)`, `k::ghost`, `k::icons`, `k::either`, `k::round`…).
`SHOTS=folder scripts/dev/cargo-prueba test --profile prueba --lib icon_shots -- --ignored --test-threads 1` writes the
contact sheets (`ONLY=mic,webcam` only those); the tests check that each one parses, follows this header, draws something
and stays in its box.
