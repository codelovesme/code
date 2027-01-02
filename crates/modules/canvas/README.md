# `canvas` — bounded 2D drawing in a browser page

```code
link "canvas.a" as canvas

send Draw {
    into = "#aquarium-canvas"
    width = 960
    height = 600
    event = "AquariumTapped"
    commands = [
        { op = "rect", x = 0, y = 0, width = 960, height = 600, fill = "#137aa2" }
        { op = "ellipse", x = 480, y = 280, rx = 44, ry = 22, fill = "#ffad47" }
    ]
} to canvas get frame
```

## Handler

`Draw { into?, width, height, commands, event?, clear?, density? } → CanvasResult { ok, width,
height, view_width, view_height, time, reason? }` clears the canvas, executes
one frame, and answers the logical dimensions, the element's size on the page
in CSS pixels, and the page's clock in milliseconds when the frame was
painted. A scene that should fill the screen without stretching draws its next
frame at `view_width` × `view_height`; one that moves by time rather than by
frame reads the difference between two `time`s. `into` is a canvas selector and defaults to
`#aquarium-canvas`. `width` and `height` define a logical coordinate space
from 1 through 4096. The backing surface tracks the selected canvas's current
size and device pixel ratio, capped at 2, so one frame uses the same
coordinates on a phone and a desktop. `density` overrides that ratio (0.25
to 2, or 3 on a board): `density = 1` gives one backing pixel per CSS pixel, a softer and
cheaper canvas.

`event` may name the class that should receive a primary click. It arrives as
`event { x, y, pointer_type }`, where x/y are converted into logical frame
coordinates. The listener is installed once for each canvas element and reads
the latest frame dimensions and event class.

## Drawing commands

`commands` is limited to 4,000 painted items per frame, counting the commands
inside groups. Each command has an `op` and uses logical coordinates:

- `rect`: `x`, `y`, `width`, `height`, optional `fill`, `stroke`, `line_width`,
  and `alpha`.
- `ellipse`: `x`, `y`, `rx`, `ry`, optional `rotation` in radians, `fill`,
  `stroke`, `line_width`, and `alpha`.
- `poly`: `points = [{ x, y }, …]`, optional `closed`, `fill`, `stroke`,
  `line_width`, and `alpha`. `smooth = true` rounds every corner of an `xy`
  line, which is how a finger's points become a line that looks drawn; two
  points at one place are a dot.
- `path`: `path = [{ op = "move" | "line", x, y }, { op = "bezier", cx1,
  cy1, cx2, cy2, x, y }, { op = "quad", cx, cy, x, y }, { op = "close" }]`,
  with optional `fill`, `stroke`, `line_width`, and `alpha`.
- `text`: `text`, `x`, `y`, optional `size`, `weight` (100 to 900), `font`,
  `align`, `fill`, `stroke` (an outline, under the fill) and `alpha`.
- `picture`: `name`, one held with `Picture`, optional `x`, `y`, `width`,
  `height` (its own size when not given) and `alpha`.
- `group`: `commands = [ … ]`, painted in order inside the group's
  `transform` and `alpha`; groups nest up to eight deep.
- `use`: `name`, a drawing kept earlier with `Keep`.

Any command may carry `transform = [a, b, c, d, e, f]`, the matrix Canvas 2D's
`transform()` takes: a shape can be drawn in its own coordinates and placed,
scaled or turned as a whole, and line widths scale with it. A command's
`alpha` multiplies the alpha of the group it is in.

`Keep { into?, name, commands } → CanvasResult { ok, kept }` stores a drawing
under a name for that canvas, without painting it; `{ op = "use", name }`
paints it inside any later frame, with the command's own `transform` and
`alpha`. Keeping an empty list forgets the name. A canvas keeps at most 1,024
drawings. `add = true` puts the commands behind those the name has, and
`Keep { name, drop = 1 }` lets the last one go: a drawing that grows a line at
a time, and a line taken back, without sending the rest again. A scene sends what changes and refers to what does not — a frame
can be a short list of `use`s.

Geometry may also be sent flat, which is cheaper to build: a `poly` takes
`xy = [x0, y0, x1, y1, …]` in place of `points`, and a `path` takes
`d = ["M", x, y, "L", x, y, "Q", cx, cy, x, y, "C", cx1, cy1, cx2, cy2, x, y,
"Z"]` — SVG's letters — in place of `path`.

`clear = false` on `Draw` paints over the canvas instead of clearing it first,
so a scene can be sent as several frames, back to front, rather than as one
large list.

`fill` and `stroke` may each be a CSS color or a gradient value:
`{ type = "linear", x0, y0, x1, y1, stops = [{ at, color }, …] }`, or
`{ type = "radial", x0, y0, r0, x1, y1, r1, stops = [{ at, color }, …] }`
between two circles. Every shape also takes `line_cap` (`round`, `butt`,
`square`) and `line_join` (`round`, `bevel`, `miter`); both are `round` when
not given.
Unsupported commands are ignored; malformed frames return `ok = false` with a
short reason. Values are data sent to the Canvas 2D API, never executable
JavaScript or HTML.

Any command may say `erase = true`: it takes away instead of painting. In a
group with `layer = true` it takes away only what that group painted — the
group is painted on a sheet of its own and laid over the frame whole — so a
drawing over a photo is rubbed out and the photo is not.

## Pictures

`Picture { name, url | handle | image_base64, content_type?, then } →
CanvasResult { ok }` reads a picture and holds it under a name; `then` is told
once it can be drawn, with `ok`, `width`, `height` (as it is seen: the turn a
phone wrote in its Exif is applied), `size` and `content_type`, or `ok = false`
and a `reason`: `unreachable` (no connection), `missing`, or `unreadable` (not a
picture this browser can show). A `url` is asked with the page's own cookies; a
`handle` is a file `dom`'s file box holds. `Picture { name }` alone lets it go.
At most 8 are held.

## A board: a drawing one looks at closer, and draws on

`Draw { board = { width, height, margin?, whole? }, commands, above?, touch? }`
takes the place of `width` and `height`. The board has a size of its own (a
photo's pixels, up to 32,768 a side) and stands whole in the middle of the
element, `margin` CSS pixels from its edges; `commands` are in its coordinates
and end at its edges. `above` is painted after them and may go beyond (handles,
a frame). The answer's `zoom` is how many CSS pixels one of the board's units
is, so a handle can be drawn the same size however close one looks; `middle_x`
and `middle_y` are the place on the board in the middle of the element.

`touch = { event, pen? = { stroke, line_width, erase? } }` makes the element
answer fingers, a mouse and a pencil. Two fingers (or the wheel, with Ctrl to
come closer) look closer and move it: the module does that by itself, and
`board.whole = true` goes back to the whole. The `event` particle carries
`kind`, `zoom`, and:

- `line` — with a `pen`: `points = [x0, y0, …]` of the line just drawn. **The
  module paints it under the finger while it is drawn**, so it never waits for
  the program; it stays until the next `Draw`, which should hold it. It is
  painted at the end of the group marked `live = true` (at the top of
  `commands`), and its points are in that group's own coordinates.
- `tap`, `start`, `move`, `end` — without a `pen`: `x`, `y` on the board. A
  finger that goes less than 6 pixels is a `tap`; `move` comes once a frame.
- `view` — how it is looked at has changed, or the element's size has.

```code
send Draw {
    into = "#sheet"
    board = { width = 4032, height = 3024 }
    touch = { event = "Touched", pen = { stroke = "#e5342b", line_width = 24 } }
    commands = [
        { op = "picture", name = "photo" }
        { op = "group", layer = true, live = true, commands = [{ op = "use", name = "ink" }] }
    ]
} to canvas

Touched { kind ∈ String, points ∈ Array of { id ∈ Number, x ∈ Number, y ∈ Number }, … } =>
    if kind = "line"
        send Keep { into = "#sheet", name = "ink", add = true, commands = [{ op = "poly", xy = points, smooth = true, stroke = "#e5342b", line_width = 24 }] } to canvas
    return Done
```

`Measure { text, size?, weight?, font? } → CanvasResult { ok, width }` says how
wide a line of text is painted.

## A file of it

`Export { into?, width, height, commands, content_type?, quality?, background?,
like?, then } → CanvasResult { ok }` paints the commands once more at exactly
`width` × `height` pixels and makes a file: `image/jpeg` (at `quality`, 0.92) or
`image/png`. `into` is the canvas whose kept drawings `use` paints. `then` is
told `ok`, `handle`, `size`, `width`, `height` and `content_type`, or `ok =
false` and a `reason`; the bytes are read with `dom`'s `ReadFilePart { handle }`
and let go with `ForgetFile`, as those of a chosen file.

`like` names the picture it was made of: when and where it was taken and by
which camera go with it into a JPEG, with the turn taken out.

One canvas holds 16 million points at most here, because an iPhone's browser
refuses more. A larger file is painted in strips and always comes out as a JPEG
(`content_type` says so): a phone's 48-megapixel photo keeps its size.
`most_points` sets that limit lower. Colours are sRGB.

## Where it works

This module draws only in a browser. A machine build answers every handler
with an `Exception` whose `source` is `"canvas"` and whose message explains
that a page is required.

## Building

```bash
cargo rustc --target wasm32-unknown-unknown --release --crate-type staticlib
```
