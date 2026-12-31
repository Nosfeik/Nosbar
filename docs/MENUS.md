# The menus

What opens from the bar (the dashboard, the menus of its icons, the lists, power, tools, notices, the volume and the menu of the dock) is one family. It is made of the pieces in `shell/src/views/notch/pieces.rs`, and three rules hold in all of it: what the accent says, how a menu meets the bar, and how big a thing to click is. Ajustes, the editors and the controls of a recording are not in it: they keep `kit.rs`.

## The pieces

`use super::pieces::{self as p, size, Is, Over};`. A page asks for a piece and says what it is; it writes no color, no corner and no size of its own.

- **What it is on**, `Over`: the black of the window, or a card. It gives the color at rest.
- **What it says**, `Is`: the only way to the accent (below). Pointer, press and the mark of the keyboard come with the piece.
- Boxes: `window`, `card`, `heading`, `section`, `fact`. To press: `button`, `named`, `tile`, `swatch`, `switched`, `counter`. One of several: `cells`. Rows: `row` (no box at rest), `boxed`, `arrow`, `cell` and `joined`, which makes one box of a row and what is at its end. `notice`, for the list and for the toast.
- `level` is every slider there is, and `Track` reads the pointer for it. It has two faces, and `notch.slider` says which: `fill` (the default, a gray box up to the ghost) or `line` (a line in the accent). It is not in Ajustes: `nosbar settings set notch.slider line`.

`scripts/dev/cargo-prueba test --profile prueba --lib pieces_shots -- --ignored --test-threads 1` draws them all in `shell/target/visual/pieces/`.

## The three pinks

"Pink" is whatever accent there is. Each says one thing:

1. **Full** (`Is::Chosen`): the chosen one among several. One in a group: the tab on screen, the profile in use, the network, the sound output.
2. **Soft** (`Is::On`, its glyph in the accent): something that is on. There may be five at once.
3. **A soft gray box with the ghost** (`Is::Here`): where you are in a list.

An action is never pink: the main one of a group is `Is::Main`, a step lighter. Red is for what cannot be undone and is already asking. A Bluetooth device that is connected is the chosen one of its list, as a network is; with two or more, none is, and each is something that is on.

The soft accent is worked out from the accent, never copied (`palette::soft_accent`): a fifth of it over the card, and more until it is told from a button and from one under the pointer. In light a blue or a turquoise gets more of its hue instead, since its glyph would not be read on anything darker. `what_is_on_reads_with_any_accent` tries it with every hue a wallpaper can give.

## Dark and light

A color is a `Pair` in `theme/palette.rs`, (dark, light), one table per palette. A view asks for the token and never for the theme. What the light one needs that the dark one does not is in the tokens too:

- **The accent has two forms.** `k::accent()` is what goes under something, with `k::on_accent()` on it. `k::accent_ink()` is the accent when it is what is read: a text, a glyph, the ghost. In the dark they are the same; in light the ink is as dark as it takes to be read on the darkest thing of the menus. On something that is on it is `p::on_ink()`.
- **A switch that is off** has its own track and knob (`track`, `knob`; `track_low`, `knob_low` for the one of Ajustes): on paper a track as pale as a button is lost.
- **Shadows**: `k::shadows()` for what floats, with a hairline in light, and `k::lifted()` for what is in the hand.

Everything that is read is 4.5 to 1 or more in light, on `bg`, `pane`, `common` and `common_hover`, with every accent there is: `every_token_reads_on_every_surface` and `the_accent_reads_wherever_it_is`. What may be less: `line`, `dots` and the tracks, which are not read, and the glyph of an empty list (`k::faint`).

## Themes

`notch.palette` names a theme: `nosbar`, `midnight`, `glass`, or a file of `~/.config/nosbar/themes/`. All of them are a `Skin` (`theme/skin.rs`): a background and an accent for each half, any token said by hand, and what is not a color (`Shape`, `Surface`, `Motion`). `derive.rs` makes the tokens of the table above from it, and holds them to the same floors: what would not be read is moved as little as it takes, and the editor shows from what to what. The ones of the shell are tables, and come out of `derive` as they went in (`the_ones_of_the_shell_come_out_as_they_went_in`), so exporting one gives a file like any other.

A view does nothing for them, as long as its colors are tokens. `store.rs` has the files, `schemes.rs` reads what others write (base16, a terminal's, a list of colors, a wallpaper), and `views/settings_themes.rs` is the page. `Shape::radius`, `Shape::border` and `Motion::easing` are carried and not drawn yet; `theme::wears()` gives them.

## Glass

`theme::is_glass()`: the panes show what is behind the window (`ui/glass.rs`), and what is on them are veils. A view does nothing for it if it says what each fill is:

- **`k::surface()`** is what a pane is made of, for `Style::fill`: an island, a window of the notch, a menu, the dock. `k::surface_thin()` if it floats and is under 40 tall. No pane goes on another one. `k::bg()` is only a color: letters on something full, a cover.
- **`k::well()`** is a card, a hollow in the pane; **`k::gel()`** the chosen one, the accent as a drop.
- **`k::pane()`, `common()`, `common_hover()`, `line()`, `p::raised()`** have an alpha there. Two of them, one over the other, are `theme::laid`; as opaque colors, for what cannot let anything through, they are `theme::tone`: what each looks like where it is hardest to read on.
- **What is read** is held to that: the body of a pane never passes `theme::BODY`, so each veil has one worst look for every wallpaper (`theme/veil.rs`, `contrast_on_glass`, `the_gallery_reads_on_glass`).
- **What marks the chosen one** of `cells` and `segments` is a lens (`kit::Lens`): its two ends are springs, so it stretches as it goes. On its way it is clear and what it passes over keeps its ink.
- **Under the pointer** a control gets a line of light in its rim (`k::under_pointer`).
- **`k::over(ink)`** is what floats over its own page for a while and has to hide it: a card in the hand, what the pointer reads in a graph. The only pane there is on another one.
- **Nothing covers**: what passes behind something is cut there (`Transition::around`), what goes past the end of a list ends with it, and a card that is half out is fainter.
- **The tabs of a page** whose change is a transition mark the chosen one with the same drop (`Transition::liquid`): the box a `transition_lens` shows in goes on two springs.
- **With more contrast** there is no glass: it is black or white, with its edges.

## Bigger text, more contrast, less motion

Ajustes → General → Accesibilidad (`views/settings_access.rs`), each one the system's until it is chosen there. A view does nothing for them, as long as it takes its sizes, colors and times from the pieces.

- **Bigger text** (`accessibility.text`) is a bigger logical pixel: `ui::scale::Scale` has the scale of the monitor and the size of the text in it. `factor()` is for a view, `surface()` for what goes to the compositor or comes from it, `told()` for a length of a view that the compositor is told. So a view has a smaller screen and the same design, and everything in it grows: a control is never under its 45 pixels. It grows until the screen is 1024 by 640 for a view (`scale::LEAST`). The camera's window does not (`scale::PICTURES`). `every_surface_holds_its_text_bigger` goes over all of them.
- **More contrast** (`accessibility.contrast`) is another table of the same tokens (`palette::sharper`): 7 to 1 for what is read, 3 to 1 for `line`, `dots` and the tracks. The three pinks get a shape each (`pieces::edged`): chosen is a full box, on has a thick edge in the accent, here one in the color of the text, and what can't be used is an edge with nothing in it.
- **Less motion** (`animations.reduced`) is `Motion::Reduced`: no value glides, nothing slides, and a page comes and goes with a fade of 60 ms where it is (`transition::SHORT`, which `scaled_ms` never goes past then). `nothing_moves_with_less_motion` counts the frames.

## The joint with the bar

A menu and its bar are one black shape, painted by two windows: the bar fills its own strip along the menu, and the menu starts exactly where the bar ends, with two curves of 16 towards it and a line of 2 on its free sides only.

- `union.rs` is only numbers: what of the bar is black for a menu (`black`: 40 past each end, and a gap of 45 or less up to the next island is filled) and where the menu goes (`place`, `cap`: 32 from a corner of the screen, and what does not fit scrolls).
- `frame.rs` says what each thing comes out of (`Spot`) and builds the box (`window`). `frame::hangs` tells the bar what hangs from it.
- What comes out of the notch of a bar on top is that notch, grown. Without a bar there, it comes out of the edge of the screen.
- The dock of Hyprland does the same for the menu of an app (`dock::beyond`). GNOME's is Dash to Dock, whose menu is its own.
- The bars of the other styles have no islands: what opens beside them floats, as it always did.

With `notch.outline` the line around the bar goes on around what hangs from it (`contour.rs`; `frame::hung` asks for `contour::of_bar`): it is outside of the black, so a menu covers it where they meet and it never crosses a joint.

`seam_tests.rs` puts the two windows in one picture at every moment of opening and closing, and fails if a pixel of the wallpaper shows between them.

## The dashboard

600 x 717 beside a bar that stands, 1128 x 436 under one on top, for all of its pages. The tabs are its first row. `frame::room()` is what a page has: its `size`, the `corner` the tabs take under a bar on top, and `upright`. A page is laid out in both, on screens down to 1280 x 720, and gives what is elastic. From one tab to another the page slides and the tabs stay.

## The click rule

**What looks like a box is what is clicked, all of it.** Nothing is under 48 on its shorter side, or 45 in the rows of the small menus and a few more (`size::LEAST`). Two things to click are 6 apart, or 3 if they are cells of one box. What hangs from the top edge answers from the first row of the screen.

`focus::clicks::nothing_that_is_clicked_is_small` opens every surface with everything it can have, in both bars, at 1, 1.25, 4/3, 1.5, 1.6 and 5/3, and measures all that takes a click. It has no exceptions. To see what a new surface has under the rule:

```sh
NOSBAR_SURFACE=notch_pop/wifi scripts/dev/cargo-prueba test --profile prueba --lib what_is_small -- --ignored --nocapture
```
