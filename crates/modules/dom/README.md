# `dom` — a page drawn from a value

```code
link "dom" as dom

send Render {
    into = "#app"
    styles = {
        ".cart"  = { "max-width" = "24rem", padding = "1rem 1.4rem" }
        ".total" = { "font-weight" = "600" }
    }
    tree = {
        tag = "section"
        attrs = { class = "cart" }
        children = [
            { tag = "h1", children = ["Sepet"] }
            { tag = "p", attrs = { class = "total" }, children = ["Toplam: $total TL"] }
        ]
    }
} to dom get r
assert r.ok
```

## The handlers

`Render { into?, styles?, page?, tree } → RenderResult { ok }` replaces the
selected page contents and stylesheet. `ok` is false when `into` matched
nothing. `page` names the page being shown — see *Which page this is* below.

`ReadFilePart { handle, start, length, then } → ReadFilePartResult { ok }`
and `ForgetFile { handle } → ForgetFileResult { existed }` read a large
chosen file in parts — see *A large file, in parts* below.

`Download { uri, name } → DownloadResult { ok }` starts a browser download for
an already fetched `data:` or `blob:` URI. The page uses a temporary anchor and
removes it immediately, so the action stays inside the user's gesture and
does not leave a hidden node behind. `name` is the suggested filename.

`into` is a CSS selector, `"body"` by default; `ok` is false when it matched
nothing. `styles` replaces the sheet set last time rather than stacking a new
one, so an application can restyle itself.

One handler, one payload. The rules and the tree travel together, because
they describe one page.

## Which page this is

A redraw keeps the reader where they had scrolled to, which is right while
they stay on a page and wrong when they open another: it would start in its
middle. The two look the same from here, so the application says which it is
by naming the page:

```code
send Render { into = "#app", page = "item:" + id, tree = tree } to dom
```

The same name as the last render keeps the scroll. A new name starts at the
top. A name shown before is a way back, and returns to where that page was
left; the pages opened after it are forgotten, so opening one of them again
starts at its top. The caret is not carried from one page to another.

Name what a person would call another page: a list, one item, the settings. A
sheet, a menu or a filter over the same page is not one. Without `page`, every
render keeps the scroll.

## The tree is a value, not markup

A node is `{ tag, attrs?, children? }` and a string is a text node. That is
the whole vocabulary: **no raw HTML, no event handlers, no property
assignment.** A tree built out of someone's name or a translated string is
data all the way to the page and cannot become code on the way — the page's
half is held to the same rule, and `<`/`>` are escaped even inside JSON
strings so a serialised tree can never close a tag.

`tree` may also be a **string**, taken as JSON already in this shape and
passed through untouched — for an application that built the text itself.

## A click is a particle

A node may say what an event on it *means* — a whole particle, written where
the node is:

```code
{ tag = "button", on = { click = { _class = "Remove", id = 7 } } }
{ tag = "input",  on = { input = "Typed" } }
```

Fields and all, exactly as the handler will receive them. `on = { click =
"Add" }` is the short way of writing `{ _class = "Add" }`, for an event with
nothing else to say.

When it happens the page sends that back, adding what the element holds — the
text a reader typed, or whatever the application wrote on the node — as
`value`, unless the particle already names one:

```code
Remove { id ∈ Number } =>
    return Done
Typed { value ∈ String } =>
    draft = value
    return Noted {}
```

So one shape serves every component. A text box carries what the reader typed,
a list what was chosen, a button whatever the application put on it — and a
button that needs to say *which* row it belongs to says so in the particle
rather than smuggling it through a value.

A **file box** — `{ tag = "input", attrs = { type = "file" }, on = { change =
"Chosen" } }` — is the one element whose value is not what it holds: the
browser's `value` is a path it made up. So on `change` the file is read and
the particle carries it as `file`: `{ name, type, size, data_base64 }`, with
`value` the file's name like any other box's text. A file over 12 MB, or
one that cannot be read, arrives with `data_base64 = ""` and `refused`
saying why — the program is told rather than left waiting. One file per
change; a box with `multiple` sends its first.

The `file` also says **`last_modified`** (unix seconds, the browser's own
field — a pasted image says now), and a JPEG whose Exif block says when or
where it was taken carries **`photo`**: `{ taken_local, offset, lat, lon }`
— the camera's wall clock as `"YYYY-MM-DD HH:MM:SS"`, its offset in
minutes when the camera wrote one (`null` when it did not: a wall clock
with no zone is not moved to a guessed one), and GPS degrees when there are
any. A photo that says none of these has no `photo`.

A **video** (QuickTime or MP4) carries **`video`**: `{ seconds, codec,
taken_local, offset, make, model, live_id }`, those it says — read from its
`moov` box alone, wherever that is in the file. `taken_local` and `offset`
are Apple's creation date: a copy an iPhone makes when a page picks the
video keeps them, while the container's own time becomes the moment it was
picked. `live_id` pairs it with its Live Photo.

**A large file, in parts.** A file over 12 MB still arrives with `refused`,
and also with a **`handle`**: the page keeps it (the last sixteen), and the
program reads it a part at a time —

```code
send ReadFilePart { handle = file.handle, start = 0, length = 4194304, then = { _class = "PartRead", upload = id } } to dom
```

`ReadFilePartResult { ok }` answers at once (`ok` false for a handle it does
not hold); the part arrives later as the `then` particle with `handle`,
`start`, `length` (fewer at the end), `size` (the whole file's),
`data_base64` and its `sha256` — or `refused` when it could not be read.
`ForgetFile { handle } → ForgetFileResult { existed }` lets it go. The file
is never read whole.

A **paste** — `on = { paste = "Pasted" }`, on a text box or any element —
fires only when the clipboard carries a file (a copied screenshot, say): the
first one arrives as `file` exactly as from a file box, and the browser does
not paste it as text. Pasted text fires nothing here; it changes the box,
and the box's `input` says so.

A **key event** — `on = { keydown = "Pressed" }` — adds `key` to the
particle (`"Escape"`, `"Enter"`, `"a"`), since "a key was pressed" is never
what an application wanted to know.

A **tick box** says whether it is ticked, as `checked`, and a `<details>` whose
`toggle` is listened to says whether it is `open`: neither is what the element
holds. A tick box or a radio button sends a `value` too when one was written on
it.

**Keys a node takes for itself.** A key event tells the program and the browser
does what it always does with the key. `keys` is for the ones that should do
something else instead:

```code
{ tag = "textarea", keys = { Escape = "Leave", "mod+Enter" = "Run", Tab = "Indent" } }
```

Each is a particle or its class, sent when that key is pressed in the node, and
the browser then leaves the key alone. `ctrl+`, `shift+`, `alt+` and `meta+` go
before the key; `mod+` is Ctrl or a Mac's Command. A key that is not named is
not touched. Taking `Tab` keeps a keyboard user in the box, so give them another
way out and say it on the page.

**Typing for the reader.** `Type { into, text, replace? } → TypeResult { ok }` puts
text at the caret of the box `into` names, in place of what is selected and of `replace`
characters before the caret, as if it had been typed: undo takes it back,
and the box's `input` follows. A box with `caret = true` says, when a character
is typed, what is `before` the caret on its line. The two together are how an
editor turns `!=` into `≠`.

**What is already on the page.** `Read { from } → ReadResult { text }` answers
the text of the element a selector finds, null when there is none: data the page
was served with. `Select { from } → SelectResult { ok }` selects that text for
the reader, for a copy the browser refused to do.

**The caret survives a render.** Every render is a new tree, and the node
the reader was typing in goes with the old one — so the page remembers
where the caret was as a path of child positions, and after the render the
node at the same path, if it is the same kind of node, gets it back, caret
and selection too. An application may redraw whenever it likes while
someone types.

A node with **`autofocus`** in its `attrs` is focused once the render has
put it on the page, ahead of the caret coming back — for opening a dialog
on its first box. The application says on *which* render: leave the mark
on and each redraw pulls the caret back there.

An open native dialog marked **`aria-modal="true"`** is a keyboard focus
scope. `Tab` and `Shift+Tab` wrap through its controls, and when a redraw
removes it, focus returns to the control that opened it (or its replacement).

**A listener is never a function, and nothing is held between renders.** `on`
is data like every other field: this module serialises it and forgets it.
There is no table of live listeners to grow, go stale or be swept, and a page
redrawn a thousand times costs one render.

## A gesture is a particle too

These names in `on` are read by the page rather than forwarded as events, so
a program is not woken for every point a finger passes:

```code
{ tag = "li", on = { swipeleft = { _class = "Remove", id = 7 }, doubletap = "Cycle" } }
{ tag = "ul", on = { reorder = "Move" }, children = [...] }
```

- **`swipeleft` / `swiperight`** — a press and a release at least 40px along
  the one axis, within 800ms, and at most half as far along the other. Sent
  like any event, with what the element holds as `value`.
- **`doubletap`** — two releases within 350ms, neither having travelled more
  than 10px. Sent with `value` the same way. A `click` on the same node still
  fires on each tap; give a node one or the other.
- **`reorder`** — on a *container*: a child pressed, carried 8px or more —
  up or down; a press that sets off sideways is left to the child, so a
  `swipeleft` on it still lands — and let go among its siblings. Sent with **`from`** and **`at`**, the child's
  position among the children before and after (`to` is a keyword, so it is
  not a field a handler could bind) — and nothing is moved on the page. The program holds the list, so the program reorders it and draws.
  While it is carried the child wears `data-code-dragging`, for the program's
  own styles to pick up.
- **`longreorder`** — the same reorder particle, but only after the child has
  been held for 450ms. Until then vertical movement is left to the browser's
  scroll handling; once armed, the child wears `data-code-dragging` and can be
  carried among its siblings.

- **`longpress`** — a press held still (within 10px) for 450ms. Sent while
  the finger is still down, with `value` like any event; the click its
  release may make is swallowed, the finger that stays down no longer
  scrolls the page, and the phone gives a short buzz where the
  browser allows it (Android's vibration; on iOS 18+ the tap a switch
  control gives), so a row can `click` to open and
  `longpress` for more. A right click, or the browser's own long-press menu
  (Android), is the same gesture: sent once, and the browser's menu is not
  shown. iOS Safari says nothing else about a finger that stays, so this is
  the one way a page hears it there; a node that has one wants
  `"-webkit-touch-callout" = "none"` and `"user-select" = "none"` in its
  styles, or the phone selects its words first. On something that can be
  carried (`data-carry`, below) a mouse held still is about to carry it, and
  only the right click is the gesture.

- **`carry`** — on a *container*: whatever inside it wears **`data-carry`**
  can be picked up with a mouse or a pen and let go on whatever wears
  **`data-place`**, in any list of the container — from one column of a board
  to another. Sent with **`item`** and **`place`**, what the two marks say;
  let go anywhere else, or `Escape`, sends nothing and it goes back. The page
  moves the thing under the pointer and the program draws where it belongs,
  so nothing is drawn in between: meanwhile the container wears
  `data-code-carrying`, the thing `data-code-dragging` and the place under
  the pointer `data-code-over`, for the program's styles — a place shown only
  while something is carried is a rule on `[data-code-carrying]`. Of places
  inside each other the innermost counts. A finger scrolls the page and
  carries nothing; `longpress` is the way there.

```code
{ tag = "div", on = { carry = "Dropped" }, children = [
    { tag = "ul", attrs = { "data-place" = "todo" }, children = [{ tag = "li", attrs = { "data-carry" = "7" }, children = ["Buy paint"] }] }
    { tag = "ul", attrs = { "data-place" = "done" }, children = [] }
] }
```

- **`resize`** — how large the node is on the page, in whole pixels:
  **`width`** and **`height`**, once when it has been drawn and again when
  that has changed and stood still for 120ms. A stylesheet here has no media
  queries, so this is how a program learns that it has room for more than a
  phone has: an empty `div` as wide as the page is enough. A node that is not
  shown says nothing.

- **`seen`** — whether any of the node can be seen: **`seen`** is a Boolean,
  said once when it has been drawn and again when that changes. It is `false`
  while the node is scrolled out of sight or hidden, and while the page is
  behind another tab. A drawing that moves rests until it is looked at:

```code
going = false

Looked { seen ∈ Boolean } =>
    if seen and not going, emit Tick
    going = seen
    return Done

Tick =>
    if not going, return Done
    send Draw { width = 400, height = 300, commands = [] } to canvas
    send Delay { ms = 16, then = "Tick" } to clock
    return Done

send Render { tree = { tag = "canvas", attrs = { id = "aquarium-canvas" }, on = { seen = "Looked" } } } to page
```

- **`viewport`** — on a map or a timeline: one finger (or a mouse) carries
  it, two fingers pinch it, a wheel zooms it. While it moves the page moves
  the node's first child itself (a CSS transform), and when it is let go —
  or a wheel has been still for 180ms — one particle says what happened:
  **`dx`**, **`dy`** (pixels carried), **`scale`** (2 = twice as big),
  **`x`**, **`y`** (the point it was zoomed about) and **`width`**,
  **`height`** (the node's size), all in the node's own pixels. A point
  `p` of the old view is now at `(p − (x, y)) × scale + (x, y) + (dx, dy)`.
  The program redraws at its new view and the page lets go of its own
  transform a moment later. A press that hardly moved is a tap: the
  child's own `click` still lands; after a real carry it does not.

A gesture is read from pointer events, so it needs the browser not to take
the pointer for a scroll first: a list swiped across says `"touch-action" =
"pan-y"` in its styles, and one whose rows are carried says `"none"`. Nothing
is held between renders here either — what a gesture remembers lives on the
node and goes when the node does.

## Appearance travels with it, but not on the nodes

A node says what it *is*:

```code
{ tag = "p", attrs = { class = "total" }, children = ["Toplam: $total TL"] }
```

No colour, no position, no spacing. Those are in `styles`, once, keyed by
selector — **in the same particle**, so there is no stylesheet file to keep
in step with the application and nothing to serve beside it.

That split is the point. Written onto every node, appearance would make the
code that builds a page *be* the page's design, which is what it must not
turn into. A genuinely per-node value — a bar's width computed from data — is
an ordinary attribute (`attrs = { style = "width: 40%" }`) and needs nothing
from this module.

`styles` is a value, not CSS text: selector to properties to values. So there
is no stylesheet to parse, and nothing that could end a rule early and start
a different one. The page drops `{`, `}`, `<` and `>` from every name and
value on top of that.

## What the page has to supply

One imported function, and it is the only thing this module can reach: it
takes the payload and the selector, and answers whether the selector matched.
A page that supplies nothing gets a link error naming it, rather than a
module that silently draws nowhere.

The page's half is small — parse the JSON, create elements, set attributes,
append children — and it must refuse anything else. An `on*` attribute, an
`innerHTML`, a property set by name: none of those can be reachable, or the
guarantee above is gone.

Going the other way it calls `code_event_fire`, having written the class and
the value into the runtime's own buffers (`code_event_class`,
`code_event_text`, and the two capacities). The buffers are the runtime's so
that nothing trusts an address or a length that came from outside — the reads
stay inside the program's own arrays, bounded by capacities it set.

That is containment, not a boundary: a page and the module it loaded share one
memory, and a page that wanted to could write to it directly. It keeps an
honest page's mistake from becoming a corrupt value the application works
with. What protects an application from the page it runs in is on the other
side of the network.

## Where it works

**A browser.** On a machine every handler answers an `Exception` saying so.
The module is still linkable there, so one application can be built both ways
and ask [`Linked`](../../../docs/reference/hosting.md#linked) which it is.

For wasm it is built as an archive linked into the program:

```bash
cargo rustc --target wasm32-unknown-unknown --release --crate-type staticlib
```

## Why the wasm half brings no standard library

**It is most of the size** — about 25 KB against 245 KB, per module. A web
application links several modules by definition, so the module that is *for*
the web is the one that must bring nothing: its wasm half is `no_std` and
hand-written against `code_abi.h`.

For a while it was worse than a size question. Every archive Rust produces
carries a panic handler and an unwinding personality, so two Rust modules in
one program define them twice and the link failed outright. Nothing can be
done about that from inside a module — a `staticlib` must carry a panic
handler, and the program that links them is not Rust and has none to offer —
so `code build` allows the duplicate and checks the case that actually
matters, two modules sharing an export prefix, by name instead.

The lasting fix for the size is a `no_std` mode for `code-native`, at which
point this module collapses back into one implementation. Until then: **a
module meant for wasm brings no standard library.**
