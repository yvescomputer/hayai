# How Hayai is built

## The one rule

App code never runs on the thread that shows frames. Everything else follows from that.

```
 app thread                                     render thread (the main thread)
 ----------                                     -------------------------------
 signals -> effects patch nodes                 platform: windows, input, refreshes
 layout (dirty branches only)                   driver: layers, scrolling, springs, loops, timing
 paint (what changed)           --- Commit -->  renderer: draws the layers
 handlers, widgets, timers     <-- AppEvent --
```

* A **node** (`ui::Node`) is an element. The tree is built once. A signal that changes patches one node.
* A **layer** (`scene::Props` + `scene::Content`) is what the render thread knows. Content is uploaded once and
  stays there. Moving, fading, springing, looping and scrolling a layer only changes the 64 bytes per layer
  written each frame. Only elements that need one have a layer: `.layer()`, `.clip()`, `.opacity()`, `.spring()`, ...
* A **commit** is applied as a whole between two frames.

## Files

| File | What it does |
|---|---|
| `src/app.rs` | `run`, windows, the app thread's loop |
| `src/reactive.rs` | signals, effects, memos, scopes |
| `src/task.rs` | timers, background work, futures, `mailbox` for threads that report again and again |
| `src/files.rs`, `platform/*watch.rs` | folders for apps, whole writes, changes from outside, values kept between starts |
| `src/ui/mod.rs` | nodes, the `El` builder, dirty marking |
| `src/ui/nodes.rs` | where nodes live, and the numbers that stand for them |
| `src/driver.rs`, `src/scrolling.rs` | the render thread: applies commits, moves layers, decides when to draw, scrolling |
| `src/driver/reuse.rs` | parts of the last frame that go into the next one as they are |
| `src/ui/layout.rs` | `measure` (cached) and `arrange`, in logical pixels |
| `src/ui/paint.rs` | nodes to `Content` and `Props`, in physical pixels |
| `src/ui/batch.rs` | the order of shapes and text that needs the fewest draws |
| `src/ui/input.rs` | hit testing, hover, press, focus, event bubbling |
| `src/ui/grid.rs` | grids: tracks, spans, as many columns as fit |
| `src/ui/place.rs` | where elements are on screen: sticky, z, zoom, hit tests |
| `src/ui/list.rs` | virtual lists, groups and tiles, 8 rows per layer |
| `src/ui/table.rs` | tables on top of `list` |
| `src/ui/gesture.rs` | drags, swipes, drag and drop, sorting by hand, panes |
| `src/ui/overlay.rs`, `menus.rs` | popovers, tooltips, dialogs, menus |
| `src/ui/anim.rs`, `src/motion.rs` | enter, exit, glide, shared elements, keyframes: app side and render side |
| `src/ui/widget.rs` | `trait Widget` for elements that measure and draw themselves |
| `src/ui/canvas.rs` | `canvas`, `path`, the `Painter` |
| `src/ui/path.rs`, `svg_path.rs` | paths, strokes and turning them into coverage; svg path data |
| `src/ui/icon.rs` | `icon`: small svgs in one colour |
| `src/ui/image.rs`, `decode.rs` | pictures: loading in the background, sharing, memory; the file formats |
| `src/ui/shader.rs` | `shader` and its `params` |
| `src/ui/res.rs` | textures on their way to the render thread, the texture a drawing's paths share |
| `src/ui/semantics.rs` | what an element means: role, name, states, values, text |
| `src/ui/focus.rs` | keyboard focus: order, groups, scopes, the ring |
| `src/ui/shortcut.rs` | shortcuts, chords and named commands |
| `src/a11y/` | the tree for assistive technology: `mod.rs` keeps it, `atspi.rs` speaks for Linux, `adapters.rs` for macOS and Windows |
| `src/text/` | text. `mod.rs`: styles, caches. `unicode.rs`, `bidi.rs`, `ucd.rs` (made by `tools/ucd.py`): the standards. `fonts.rs`, `system.rs`: families and fallbacks. `shape.rs`: text to glyphs. `layout.rs`: lines, places, carets. `doc.rs`: long texts that change, on top of `rope.rs` and `tree.rs`. `raster.rs`, `png.rs`: glyph pictures. `atlas.rs`, `paint.rs`: getting them on screen |
| `src/ui/edit/` | text fields, the editor, find, highlighting |
| `src/ui/rich.rs`, `markdown.rs` | styled text, links, elements in lines; Markdown |
| `src/ui/picking.rs` | selecting text that is not in a field, with pointer and keyboard, and copying it |
| `src/kit/` | finished components in several looks, see [The kit](#the-kit) |
| `src/scene.rs` | the data that crosses the threads |
| `src/driver.rs` | render thread, platform independent |
| `src/render/` | `trait Renderer` and its backends |
| `src/render/soft.rs`, `soft/` | the renderer on the CPU: first picture, no GPU, tests |
| `src/headless.rs` | an app without window and GPU, for counting what things cost |
| `src/platform/` | one module per windowing system |
| `src/platform/linux_*.rs` | what Wayland and X11 share: keyboard layouts, cursors, forms of copied data, the frame Hayai draws, D-Bus |
| `src/platform/glibc.rs`, `linux_sched.rs` | what the C library and drivers keep in memory; how the scheduler treats our threads |
| `src/dev/` | live reload, inspector, profiler: only with the feature `dev` |
| `tools/hayai/` | the command line tool `hayai` |
| `apps/notes/` | a real app made with the kit, a crate of its own in the workspace |
| `tools/winres/` | icon, version details and manifest for a Windows program |
| `src/testing.rs`, `testing/picture.rs` | running apps in tests, comparing pictures |
| `src/system.rs` | the desktop's preferences, file dialogs, notifications |
| `src/ui/frame.rs` | the title bar and shadow for desktops that draw none |

## Rules that keep it fast

1. Nothing on the render thread waits for app code, except `Driver::wait_for` with its small limits.
2. No work per frame in proportion to the size of the app: only to what is visible or moving.
   `Driver::awake` lists the layers that may move; do not scan all layers.
3. No allocation in the per-frame path once warmed up (`Frame` is reused).
4. Things that can be animated without painting (`Props`) must not cause painting.
5. Elements pay only for what they use: rare things live in `Ext`, not in `Node`.
6. Idle means asleep: no polling, no timers that tick for nothing.
7. Memory for the largest case is made when that case comes: blur pictures, the glyph atlas (it grows), blocks of GPU memory
   (1 MB first, 4 MB later). The one kept for good is what a normal window needs.
8. A click, a key or a hover that changes nothing costs no frame, and only windows with news are drawn.
9. Launch: nothing may delay the first picture that can be done later (system fonts, portals, accessibility).

## Rules that keep it correct

* `ui(|u| ...)` borrows the whole tree. Never call app code (handlers, closures, `Drop` of app values) inside.
  Collect calls, leave `ui`, then call them.
* A `Widget` is borrowed while its own `event` runs: a handler it calls must not use `with_widget` on the same
  element right away. Collect such calls and run them after the borrow (`post`-free: return them, or use a queue).
* Numbers of elements, signals and layers are used again. Those of elements and signals say how often (`Nodes`, `Slot`), so what
  is done to one that is gone does nothing: a timer or a late answer cannot hit its successor. Ids that come straight from the
  tree may use `nodes.at`, which only checks in debug builds. Layers have no such count: the ops of a commit apply in their
  order, `Op::Remove` among them, and at the next op the driver lets go of all it knew about a removed layer.
* When a scope ends, its cleanups run first, then the bodies of its effects go (with the scopes that `each` or `swap` keep in them), then values.
  So a cleanup can read whatever was around it.
* An effect that changes what it also reads runs for ever and is stopped with a panic. Functions that apps call from effects and that touch signals
  of their own (`toast`, dialogs) do so in `untrack`.
* Numbers from apps are healed where they come in (`base::sane`, `Style`'s setters): behind that nothing is NaN, infinite or so
  large that adding to it overflows. New setters have to do that too.
* Scroll positions are physical pixels. `Commit::sizes` says for which scale the app laid out, and the driver converts them when
  a window comes to a screen with another one.
* Lengths on the app side are logical pixels, everything in `scene`/`render` is physical. Convert in `paint.rs`.
* Every renderer draws the same picture. Shaders are compiled ahead (`shaders/build.sh`) and checked in.
* Colours are sRGB with straight alpha in instances, blended premultiplied.

## Layout, lists, gestures, overlays, motion

`examples/layout.rs` shows all of it.

**Layout** is one pass from the top: `measure` answers from a small cache, `arrange` hands out places. Rows and columns
have `gap`, `wrap`, `grow_by`, `shrink`, `align`, `align_self`, `Align::Baseline`, `aspect`, `min_*`/`max_*`; every length
is pixels or `Len::Part(0.5)`. `grid(3)`, `grid([Track::Px(200.0), Track::Fr(1.0)])`, `grid(Columns::Fill(180.0))` with
`span`, `rows`, `auto_rows`. `sticky(top)` keeps an element in view while its parent is, `z(n)` orders layers next to
each other.

* What is painted follows the order of the tree. Own content of a layer lies below its child layers, so an element that
  comes after a layer and touches it is made a layer when it is painted (`Ui::promote`). Movements are not seen by this:
  what another layer only touches while it moves needs `.layer()` itself.
* `measure` keeps the last answers of an element. They hold for another width only if nothing in it leans on that
  (`Style::leans`: parts of a width, `aspect`) and it did not overflow (`fits`). A box of fixed size keeps changes to itself,
  unless its first line of text is what its neighbours are aligned by (`Ui::leads`). `any_change_lays_out_like_starting_over`
  in `ui/layout_tests.rs` checks all of this against layout without memory.
* Words stay whole in a row that is too narrow (`Ui::fit_row`): what shrinks or grows by itself gets at least the width of its longest word, the rest of
  the row gives in first. `.shrink(1.0)`, a `w` or `one_line` say that it may be less. Only asked when something is tight.
* Scrolling content is painted in parts (`send_chunks`), and lists put their rows in tiles. Neither is a node.
* Far down in a long list positions count from `Ext::origin`, or `f32` would run out of digits.

**Lists**: `list(count, 64.0, build)` or `list(count, about(80.0), build)` for rows of any height, `.sideways()`,
`sections(..)` with headers that stay, `tiles(..)`. `scroll_to_row`, `stick_to_end`, `refresh`. Rows of unknown height
count with the estimate until they are built; what differs is kept in a Fenwick tree, and when something above the view
turns out different the scroll position moves along (`Op::ScrollShift`), so nothing visible jumps.

* A signal that `build` itself reads rebuilds the 8 rows of that tile. Put reads into closures of properties instead.
* Rows out of reach are dropped with their signals. Only the ones with focus or in a drag are kept.
* `list_of(items, key, size, build)` is a list whose rows belong to items: found by their keys they keep their state, get
  the new item through a signal and, with `.moving(spring, motion)`, glide, come and go. One row per tile. Scrolled down,
  the row in view that moved least stays where it is (`rearrange`), and the rest is there at once.
* `each(items, key, build)` is for up to some hundred items: elements stay with their item and can glide.

**Tables**: `table(count, 36.0, [column("Name", 200.0, |row| ..).sortable().frozen(), ..]).look(..).sort(signal).tint(..)
.rows(..).build()`. Sorting is the app's: read the order in `cell`, and it is built again when the signal changes.

**Gestures**: a press becomes a drag after 4 pixels (`Press`), and the innermost element that wants the direction gets
it. `on_drag`, `on_swipe`, `on_long_press`, `on_double_click`, `on_right_click`, `on_scroll`, `on_pinch`, `pan`,
`drag_source`/`drop_target::<T>`, `each(..).reorder(..)`, `split`. Every gesture that sent `Phase::Start` ends with `End`
or `Cancel` (Escape, the window lost the pointer): put things back on `Cancel`. If its element goes away meanwhile, nobody is told any more.

* What follows the pointer does so on the render thread (`Props::follow`). The app is told, but nothing waits for it.
* `reorder` sets `spring` and `glide` of the elements itself.
* What `drag_source` shows sits where it was taken; something lower than its source, a label for example, flies beside the pointer.
* The panes of a `split` give in together when there is no room for the smallest size of both.

**Overlays** are children of one element above the window's root (`Win::host`), placed after layout in `place_floats`:
`overlay(anchor).side(..).align(..).open(build)`, `popover`, `tooltip`, `menu`, `context_menu`, `menu_at`, `dialog`. They
stay inside the window, unless `OverlayPlace::outside` or `MenuLook { outside: true, .. }` gives them a `WindowKind::Popup`:
then the system places them, glass becomes a plain fill, they do not follow a moving anchor, and in tests they are a window
of their own (`TestApp::windows`). They close with their anchor, a click outside, Escape, or `Overlay::close`; signals of
the content live a moment longer, because the click that closed it may still run.

* `OverlayPlace::above` puts notices in front of dialogs, `within_part(x, y)` a dialog somewhere other than the middle, and `sparse` lets
  the pointer through where an overlay is empty. `may_close` is asked before Escape or a click outside closes it.
* `menu_while` and `context_menu_while` tell with a signal whether the menu is open, for the look of what opened it.

**Motion**: `enter`, `exit`, `transition`, `glide`, `shared(name)`, `play(Keys)`, `visible`, `child_if`, `swap`. All of it
is one start value and a spring on the render thread, no repainting. A leaving element (`Ui::leaving`) keeps its place on
screen but not in the layout and takes no input. Its signals and effects go at once, so it stays as it was, and lists in it
build no more rows.

* What never stops (`Loop`, `Keys::forever`) rests while neither the layer nor what sticks out of it is in view. Keyframes count
  their time in f64: they also run after weeks.
* A `transition` of something that is there when its window opens is not played then, only an `enter` is: a list of 20 rows should not
  delay or wobble the first picture. `Ext::enter_later` waits for the second time.
* `shared` names must be unique among what is visible. In lists give the name to the picture, not to the row.
* `set_reduced_motion(true)`, the system's setting or `HAYAI_REDUCED_MOTION=1`: movement is skipped, fades stay.

**Scrolling** is decided in the driver: the area under the pointer that can still move gets the wheel, and keeps it until
a pause of 250 ms. `contain_scroll`, `scrollbars(Bars::..)`, `rubber`, `zoomable`. An element with `wants_scroll` (swipes,
`on_scroll`) is asked in the same order.

## Accessibility and the keyboard

Everything with `on_click` can be reached with Tab, pressed with Enter and Space, and is a button to a screen reader.
Say what it is if it is something else:

```rust
row().on_click(flip).role(Role::Switch).checked(move || on.get()).child(text("Wireless"))
col().focusable().role(Role::Slider).labelled_by(caption).number(move || (v.get(), 0.0, 100.0))
    .on_assist(move |a| if let Assist::SetNumber(n) = a { v.set(*n); true } else { false })
announce("Saved", Say::Polite);
```

* **Names** come from the text inside. `.label("Close")` names what shows none, `.labelled_by(el)` takes a caption's
  text, a tooltip describes, and names a button that has no other name. Icons and pictures without a label: icons are decoration, pictures are
  reported as a problem; `.semantics(|s| s.hidden = true)` leaves decoration out.
* **States**: `.checked .selected .expanded .disabled .number .value .describe`, the rest through `.semantics(|s| ..)`
  (`level`, `place`, `busy`, `invalid`, `required`, `modal`, ...). A widget fills in the same `Semantics` in `Widget::semantics`.
* **Lists to choose from** are a `ListBox` of `ListBoxOption`s. A field that keeps the focus while the arrow keys move through one says at which
  row they are with `.active_item(..)`; screen readers follow that, so it need not be announced.
* **Reading out**: `.live(Say::Polite)` for text that changes, `Role::Status` and `Role::Alert` do it by themselves.
* **Requests** arrive as `Event::Assist` or in `.on_assist(..)`. Clicking, focus, scrolling into view and expanding work without it. Sliders
  that take the arrow keys can be stepped; to be set to a number they have to handle `SetNumber`.
* **Text fields** fill in `Semantics::text` (text, selection, lines with the left edge of every character, all in bytes and logical
  pixels) and handle `SetText`, `Insert` and `Select`. While one has focus, shortcuts that would type something wait.
* **Focus** follows the order of the tree. The ring appears only while the keyboard is used (`set_focus_ring`, `.focus_ring(false)`).
  `.autofocus()`, `.skip_tab()`, `.keep_focus()` for buttons of an editor, `.focus_scope()` for anything Tab must not leave; focus goes
  back when the scope closes. If the focused element goes away, the nearest one left takes over.
* **Groups** are one stop for Tab, and arrows move inside: tab lists, toolbars, menus, radio groups, trees and lists by their role, others with
  `.arrow_keys(..)`. Lists build the rows the keys go to, however far. What scrolls and has nothing to focus inside takes focus itself.
* **Shortcuts**: `.shortcut("ctrl+shift+k", f)`; "ctrl" is the command key on a Mac, "control" is always control, "ctrl+k ctrl+s" is a chord.
  `.command("Close tab", "ctrl+w", f)` also has a name: `commands(window)` lists everything that can be done right now, for a command
  palette or a cheat sheet. Behind something modal they rest.

How it works: nobody listening means `Ui::a11y` is `None` and costs one branch per change. Once somebody listens, whatever changes an
element calls `mark_meaning`, and `sync_a11y` works out only those again, after layout. The result is an `Update` (new and changed `Item`s, what is
gone, focus, messages), the same for all systems. Adapters keep a copy and answer from it on their own thread, so a busy app does not hang the screen reader.

* **Linux**: AT-SPI over `platform/linux_dbus.rs`. Starts 400 ms after the first picture and joins the accessibility bus only while
  `org.a11y.Status` says that something listens. `HAYAI_A11Y=1` turns it on at once, `0` off.
* **macOS, Windows**: AccessKit's adapters, asked for the first time by the system itself. On Windows the adapter has to be made before
  the window is shown. They have no tables, and native views inside a window are not part of the tree there.
* Without the feature `a11y` (on by default) focus, shortcuts and roles stay; only the adapters are left out.

Pitfalls: a new way to change what an element says, shows or where it is has to end in `mark_meaning` (layout, text and visibility do already);
`any_order_of_changes_adds_up` finds what is forgotten. A backdrop with `on_click` is a button without a name: hide it. `ui()` is
borrowed while names are worked out, so `Widget::semantics` must not call into the tree. The padding of a scrolling element is kept free when focus scrolls to something.

Checking: `TestApp::assert_accessible()` finds controls without a name, state or focus (`accessibility_problems(window)` lists them, `semantic_tree` shows
everything). `bench/a11y.sh` uses `examples/access` through AT-SPI and with real key presses, in a D-Bus session of its own;
`bench/mac/a11y.sh` does the same on a Mac, from inside the app.

## Values of properties

A property takes a plain value, a closure or a signal (`trait Prop<T, M>`). What may stand for a `T` is listed in `ui/mod.rs`
(`trait IntoProp<T>`: `&str` for `String`, `Color` for `Fill`, ...). It is a list and not `Into`, because only then is
`0.5` known to be an `f32`, without a warning. A new type for a property that has a `From` needs a line there too.

## Changes in place

A signal that changes costs as much as what it changes, whatever else is on the screen.

* **Signals and effects** hold links to each other (`reactive.rs`). Subscribing and letting go take the same time with one
  reader or 100,000, and an effect that reads the same as last time keeps its links. Of the effects that wait, the outer ones
  run first, so none runs that is about to be dropped. A memo is worked out when somebody reads it, so it is never behind.
* **Frames**: a layer and all in it put into the next frame what they put into the last, unless `Driver::changed` was called for
  one of them (`driver/reuse.rs`). New code in the driver that changes how a layer looks or what it contains has to call it,
  or `all_changed` for a whole window: forgetting it shows as an old picture. In tests every frame is compared with one made from scratch (`Driver::compare`).
* **Layout** stops at boxes whose width and height are both given in pixels: they go to `Ui::relayout`, and nothing around
  them is looked at. A table of fixed cells should say so with `.size(w, h)`.
* **Painting**: every node remembers which shapes and glyphs of its layer are its own (`Spot`). When it changes it is painted
  again into the same places and sent as a `scene::Patch`. Text that changes gets a few spare glyphs. The first change paints
  the whole layer once more, to find out what varies.
* `Batcher` (`ui/batch.rs`) moves boxes in front of text they do not touch, so a table is two draws and not thousands. What an
  element may cover later is part of that (`Spot::area`), so a patch never changes the order of things.
  Text alone in a box may cover all of the box, and up to 4 pixels more at the sides once some text in the layer needed it.
  Text that keeps growing past that paints the whole layer: give it a wider box.
* **Rows of a list** are built several views ahead, but those more than a quarter of the view away sleep (`Scope::sleep`): their
  effects wait, however often something changes, and run once when the row comes near (`Ui::wake_rows`). A test that looks at
  such a row sees what it showed when it fell asleep. Rows with the focus or under the pointer's button stay awake.
* **Glyphs** of the same font and size share a table of their pictures, and the last one used is at hand
  (`Strikes` in `text/paint.rs`): a text that changes looks up its letters without hashing the font again.
* The driver and Vulkan: from 12 small runs in a row on, shapes and glyphs of any number of layers go to the GPU in one call
  (`Stretch` in `render/vulkan.rs`, `shaders/many.*`). They share their code with `shape.frag` and `glyph.frag` through
  `shape.glsl` and `glyph.glsl`.
* Where a layer begins with one opaque colour over the whole window, Vulkan clears to that colour and draws nothing below it
  (`Gpu::ground`). A background without round corners, border or gradient is therefore almost free.
* **Only what changed is drawn again** (Vulkan): `render/damage.rs` compares a frame with the last one and finds the box around
  all that differs. Each picture of the swapchain remembers where it is out of date (`Target::old`), and just that box is drawn
  on top of what is still in it, bigger where glass or a blur looks at it. Whatever changes a picture without a change in the
  frame has to say so through `Gpu::now`: patches, textures and shaders do. Forgetting it shows as an old picture;
  `a_part_looks_like_the_whole` (needs a GPU) is the test to extend.

Which call to use when a node changes:

| Call | When |
|---|---|
| `mark_paint` | it looks different, same place: colour, border, shadow |
| `mark_text`, `mark_layout` | its size may change |
| `mark_moved(id, deep)` | layout gave it another place |
| `mark_inside` | children came or went |
| `mark_structure` | it was hidden or shown, or got a layer or another `z`: paints the layer from scratch |

Forgetting `mark_structure` where instances come or go is the mistake to look out for. It shows as an old picture, and
`patches_end_up_with_the_same_picture_as_painting_everything` in `ui/tests.rs` is the test to extend.

A renderer that can change content it already has says so with `patches()` and gets `patch()`. Vulkan keeps content that
changes once per frame in flight and applies a patch to each copy when no frame reads it. For renderers without it the
driver keeps a copy and uploads it again.

`on_frame(|dt| ...)` runs app code once per refresh, for content that is different every time. It asks the render thread for
each refresh, so nothing ticks while the window is not shown. To move or fade things use springs and loops instead: they
need no app code at all.

`Node::loose`: something inside may reach beyond the node's box. Where it is not set, a pointer outside of the box
skips everything inside.
* **Resizing a window** (Wayland): new swapchains take several milliseconds, so from the second size in a row on the picture
  is made as large as the largest screen, or a quarter bigger than a window beyond that (`Renderer::resize_within`), and a `wp_viewport` shows the part that is in use.
  250 ms after the last size it gets one that fits (`Driver::roomy`). A shader must therefore take the size of the picture from
  `viewport`, never from the window.

## Text

Text goes through five steps, and each keeps what it made:

1. **Words.** Text is cut into pieces of one style, direction, script and font, and those into words. Each word is shaped
   once (harfrust) and found again by its hash, whatever text it is in.
2. **`Shaped`**: all words of a text in a row, with widths and the places where lines may break. Knows nothing of a width.
3. **`TextLayout`**: lines for one width: one walk over the words, nothing is shaped again. The last widths are kept.
4. **Pictures** of glyphs in the atlas, at four places within a pixel. Drawn on first use.
5. **Instances**: `paint` looks each glyph up and writes 24 bytes.

Line breaks follow UAX 14, direction UAX 9, characters and words UAX 29 (Unicode 17). `HAYAI_UCD=<folder of tools/ucd.py>
cargo test text::` runs the standards' own tests: all pass.

**Fonts.** Inter is built in. Everything else is looked for on the thread "fonts" when a text first needs it (Linux:
fontconfig, macOS: Core Text, Windows: the font folders). Until then text shows in what is there; when a font arrives, only
nodes that wait for one are laid out again. `TestApp::wait_fonts` waits, and `picture` does so itself.

**Looks.** Letters blend as in Chrome on Linux: light text is lifted a little (`glyph.frag`, `soft/paint.rs`; both have to say
the same). Where nothing is scaled, horizontal strokes move to whole pixels (`Path::fit`), as with light hinting;
at every other scale shapes are exact. Subpixel order, grey or none, and hinting off come from the desktop's settings, asked for after launch.
Macs have grey text with stems as bold as Core Text's.

**Atlas.** 64 pages. Layers say which pages they use, unused ones are given back. When all are in use, the least used page is
emptied and only the layers on it are painted again. Glyphs over 96 pixels are textures of their own,
and those over 3000 are stretched.

```rust
text("..").family(font("Iosevka, monospace")).font(15.0, 600.0).italic().tracking(-0.01).word_spacing(0.1).feature("ss01", 1).axis("wdth", 90.0)
text("..").max_lines(3).ellipsis(Ellipsis::Middle).justified().tab_width(4.0).lang("ja").text_dir(Dir::Rtl)
let f = load_font(bytes).unwrap();                       // Vec<u8> or &'static [u8]; None: not a font
set_ui_font(f);                                         // text without a font uses it; what it lacks comes from Inter
let g = f.placed(|l| l.whole());                         // the same font, its letters placed in their lines as in browsers
let h = f.placed(|l| l.with(0.9, 0.25).whole());         // also with another ascent and descent, as fractions of the size
set_fallback_fonts([symbols]);                          // loaded fonts to ask for what a font lacks, before Inter and the system's
rich(Rich::new().text("Read ").link("the guide", url).text(" or press ").code("Ctrl+K").element(chip("New")))
rich(Rich::new().element_for(formula, "x^2", Some(above))) // stands on the letters' line, and is copied and read as those words
markdown(&source, &Markdown::new(ink))
markdown(answer, &look)                                  // a signal, or a closure: text that is still arriving. Only its last block is made again
col().children([..]).selectable()                        // also with Shift and arrows; .unselectable() inside; selected_text(), clear_selection()
set_selection_look(SelectionLook { radius: Some(0.0), tight: true }) // square, and only as high as the letters. .selection_look(..) for one field
set_text_smoothing(Some(Smoothing::Gray))                // None: what the desktop says
```

**For editors and widgets.** `cx.text(..)` in `MeasureCx` and `PaintCx`, or `with_text(|t| t.paragraph(..))` in event handlers,
give a `TextLayout`: `hit`, `caret` (two of them between directions), `selection`, `beside` (left and right as seen),
`vertical` (with a remembered x), `line_start`, `line_end`, `line_range`, `line_rect`, `paragraph_at`. `next_grapheme`, `next_word`,
`word_at` and so on work on plain text. `Document` has the same for texts of any length, with one layout per paragraph:

```rust
let mut d = Document::new(&file, style);
d.fit(&style, cx.scale, width);                          // cheap when nothing changed
let (shown, moved) = d.prepare(cx.text_system(), top, bottom); // lays out what is seen; add `moved` to the scroll position
cx.draw_document(&mut d, x, y, top, bottom);
d.replace(a..b, "typed");                                // costs its paragraph
d.set_spans(paragraph, highlights);                      // colours cost nothing, fonts and sizes its layout
```

An element that edits text itself asks `EditCommand::of_key(&key, code)` what a key means on this platform, gets the entries of an Edit menu
as `Event::Edit`, and scrolls with `drift` while a selection is dragged beyond the edge.

### Pitfalls

* `TextLayout` and `Document` are in physical pixels, `TextStyle` in logical ones. `max_w` as well: multiply with the scale.
* `TextPos` is a byte and a side: at a soft line break one byte has two places. Keep the `TextPos`, not only the byte.
* Spans are sorted, do not overlap, and lie between characters. Elements in a line stand in the text as U+FFFC.
* Ask for a layout whenever it is needed instead of keeping it: a kept one misses fonts that arrive later (`is_waiting`).
* Backgrounds and marks are shapes and have to be written before the glyphs of the same text.
* Never keep atlas places. `paint` and `mask` also tell the atlas that a page is still in use.
* `Document::height` is partly a guess until a paragraph was seen. `with_text` cannot be called while painting or measuring.
* A glyph's `flags` 1 is a colour picture: only the alpha of its colour counts.
* Not there: hyphenation from dictionaries, breaking Thai, Lao, Khmer or Burmese between words (a run without spaces is cut where the line is full),
  vertical text.

## Text editing

`src/ui/edit/`. `mod.rs`: `Field` and the builders. `buffer.rs`: `TextBuffer`, undo. `keys.rs`: shortcuts to `EditCommand`s.
`act.rs`: keys, pointer, clipboard, input methods. `view.rs`: what is on screen. `code.rs`, `find.rs`, `light.rs`, `number.rs`.

```rust
input(name).hint("Name").max_len(40).on_submit(|t| save(t));      // name: Signal<String>
input(mail).filter(|c| c != ' ').validate(|s| (!s.contains('@')).then(|| "No address".into()));   // .editing().error()
input(card).format(|s| groups_of_four(s));                         // the cursor stays with its digit
input("").password().reveal_password(eye);                        // eye: Signal<bool>
number(amount, 0.0..=500.0, 1.0);                                  // Signal<f64>: typing, arrows, dragging
editor("").lines(3, 8);                                            // grows, then scrolls

let buffer = TextBuffer::from(Rope::open(path)?);                  // text, undo, is_modified
let field = editor(&buffer).family(Font::MONO).wrap_lines(false).code(Code::default()).highlight(rule)
    .line_numbers(dim, bright).current_line(c).caret(c, 2.0).selection_bg(c).find_colors(all, one);
let e = field.editing();                                           // Editing: what the app can do with it
e.run(EditCommand::ToggleComment); e.insert("x"); e.select(0..4); e.selections(); e.line_column(); e.scroll_to_line(99);
e.find(Find::new("word").case(true)); e.find_here(); e.find_next(false); e.finding(); e.replace_all_found("other");
```

Fields look like nothing but text; the rest is up to the app (`examples/fields.rs`, `examples/editor.rs`). Handlers of the app
(`on_key`) get a key before the field does. `caret_rect()` is for lists of suggestions. The right button opens a small menu,
which `context_menu` replaces.

**Rope** (`text/rope.rs`) holds the text: pieces of up to 4 KB of shared buffers in a tree (`text/tree.rs`) that is never changed,
only made anew along one path. So a copy is free, can go to another thread, and is an old version for undo. The tree counts
bytes and line feeds, so lines are found in no time. `Document` puts the heights of lines on top in a second tree. Lines nobody has seen
have an estimated height, and what is in view stays there when an estimate above it turns out wrong (`State::anchor`).

**On screen** a field is the element of the app, a scrolling area in it, and in that layers of about 8 lines each (`Tile`). Every layer
has a hash of all it shows (`look_of`): only when it changes is the layer painted. Line numbers are sticky layers of their own, cursors
as well. Blinking is a keyframe animation that sleeps between changes (`Keys::still`) and ends after 12 rounds without a key, gliding a spring,
and dragging beyond the edge `Op::Drift`: none of them needs the app thread. The position of the area is kept in f64
(`Ext::exact`, with `origin` moving along), since a million lines are too many pixels for f32. `Commit::ready` says how far lines have been made, and
the render thread does not scroll further.
The cursor glides when it is moved, but not while writing: there it is where the letter is, and a key costs one frame instead of thirty.

**What is shown is not always the text**: what an input method composes and the dots of a password are only in `State::doc`. `State::out`
and `back` turn places in the buffer into places on screen and back.

**Highlighting** works line by line: `Highlight::new(|state, line, spans| state)`. Lines in view are coloured before they are painted.
`Highlight::lines(|state, line, cursor, look| state)` also says how whole lines look (`LineLook`): other sizes, lines of a list below each other
(`hang`), blocks, bars, icons in the place of text (`Sign`), and what shows only next to the cursor. While the button is down nothing of that changes,
or the text would move away under the pointer. Such things live in `Lights`, spans and `hang` in the `Document`, because they change the layout.
States are kept for every 64th line and found out in the background as far as a bit below the view; after a jump far down, lines are first coloured with a guess.

### Pitfalls

* Colouring can change heights, so `State::place` colours before it decides which lines fit.
* A `Signal<String>` is copied with every edit. For more than some 100 KB give the editor a `TextBuffer`.
* `on_change` is for edits by the user. For everything, read `buffer.text()` in an effect.
* Fields run app code (filters, `on_change`). Never hold a borrow of `Field::st` or be in `ui(..)` while that can happen.
* Everything a tile paints has to be part of its hash.
* A line is laid out up to 100,000 bytes. The rest of it is there, but not shown.
* `Editing::line_column` counts from 1, lines everywhere else from 0. A column is one character.
* Tab leaves a field. With `code` it indents; Escape and then Tab leaves.

## Graphics

What every renderer draws, beyond shapes, glyphs and glass:

* **Sprites**: part of a texture in a (smooth) rounded box, multiplied by `tint`. `flags` 1: the texture is coverage (A8)
  and `tint` the colour, or with 2 a gradient as in `Shape`. Textures are premultiplied; `tint` is straight. Scaled down they need mipmaps.
* **Groups** (`render::Group`): see the comment at `Draw::BeginGroup`. A layer gets one if it blends, blurs, fades at its
  edges, asks for it, or is see-through while its parts may overlap. Only what the group really covers is touched.
* **Shaders**: the app writes `fn pixel(at: vec2f) -> vec4f` in WGSL: `at` in logical pixels from the top left, the
  result is straight sRGB with alpha. It can use `size` (vec2f, logical pixels), `time` (f32, seconds, from 0 again every two hours), `scale` (f32) and
  `param(i)` (16 floats). Renderers multiply with the layer's opacity, clip and the box's rounded corners.
  A shader that does not compile leaves the last good version in place. Bindings of its own are refused. `render/wgsl.rs`
  turns it into what the GPU takes, and for the CPU into a program `soft/shader.rs` runs 64 pixels at a time.
* **Glass**: `Glass::behind` is the part of the picture a panel blurs. `render::together` finds panels whose blur the Vulkan renderer can make
  in one go: nothing may be drawn in between over what the later ones show, so `Draw::Runs::box_` has to be around everything it draws.
* **Shadows** reach as far as `shadow_reach` says, in `scene.rs`, `common.glsl` and `hayai.metal`. Every box around a shadow uses it.
* `fill_kind` 4 is an inner shadow. More than one shadow: further shapes without a fill.
* Glyph `flags` 2: coverage of an icon or a small path, drawn without the contrast text gets.

### Elements

```rust
image("cat.jpg").size(80.0, 80.0).radius(16.0).fit(Fit::Cover).placeholder(grey).on_load(|r| ...)
picture(bytes)                         // decoded ahead, or shown in many places: image(picture.clone())
ImageSource::rgba(w, h, pixels)        // straight alpha
icon("M5 12l5 5L20 7").color(ink)      // path data in a 24x24 box, or a whole <svg>
path(p).filled(fill)                   // or .stroked(Stroke::new(2.0).cap(Cap::Round).dash(&[6.0, 4.0], 0.0), fill)
canvas(move |p| { p.fill(&area, tint); p.stroke(&line, 2.0, ink); p.text(x, y, (0.5, 0.0), "Mon", style) })
shader("fn pixel(at: vec2f) -> vec4f { ... }").params(move || [speed.get(), 0.5])
el.blend(Blend::Multiply).blur(8.0).fade_edges(top, right, bottom, left)
el.add_shadow(Shadow { .. }).inner_shadow(Shadow { .. })
el.shadows(move || theme.get().raised())                 // the whole list, following signals; `inner_shadows` likewise
```

* **Pictures** are read on up to four threads, the newest request first, and only up to the size they are shown at. The
  same source is one texture. The last use gone, it stays for up to 5 seconds (96 MB at most) and is then freed.
  Beyond `set_image_memory` new ones come in lower resolution.
* **Paths** become coverage on the CPU, at the pixels of the screen and with exact areas. Small ones that stay the same go to the glyph
  atlas and cost as much as a letter; larger or changing ones share one texture per element. `ui/res.rs` packs them: several textures
  if one would get too big, and what is wider than 8192 pixels is drawn smaller and stretched. Numbers that are not finite draw nothing.
* **Large pictures** go to the render thread at 4 GB per second at most, so that several do not arrive in the same frame.
* **Shaders** also get `hash`, `noise`, `fbm`, `rotate`, `box_distance`, `cover` (distance to coverage) and `blend`
  (mixes colours in Oklab), unless the code has its own. One that uses `time` runs while it can be seen, and only then.
  `check_shader(code)` tells what is wrong without a window.
* **Cargo features** `images`, `svg` and `shaders` are on by default. Without them their crates are not built. Apps that do not use them do not grow anyway: only `shader()` reaches the translator (`wgsl::needed`), keep it so.
  Icons, paths and canvas need none of them.

### Pitfalls

* A canvas has no size of its own. When its drawing changes, its layer is painted again: give a busy one `.layer()`.
* A group with a blend or blur is a picture of its own first. Something blended inside it only sees that group, so `Multiply` over
  an empty part of it is just the colour.
* Only the innermost rounded clip counts. It turns with its element.
* Second and further outer shadows do not show behind glass.
* A picture with `.blur()` gets see-through edges, as in CSS. Clip a slightly larger one if they should stay full.
* Not read in svgs: `<text>` and embedded pictures; icons also leave out gradients, masks and styles in `<style>`.
* A test of the renderer needs `HAYAI_VALIDATE=1`. naga's output is patched for the validation layer (`without_strides`).

## The kit

`hayai::kit` is written with what every app has, except for a few helpers marked `pub(crate)`. Apps that do not call it do not carry it.

| File | What it does |
|---|---|
| `tokens.rs` | `Look`, `Skin` (a look and the app's wishes), `Tokens` (the finished values), `Part`, `State`, `Face` |
| `looks/` | one file per look: `tokens()` makes the values, `draw()` answers how a part looks in a state. `mod.rs` has the common answers |
| `wear.rs` | what components share: `control`, `wear`, `fit`, `typed`, `inked` |
| `small.rs`, `button.rs`, `choose.rs`, `select.rs`, `slider.rs`, `field.rs`, `progress.rs`, `icons.rs` | controls |
| `panels.rs`, `toast.rs`, `menus.rs`, `palette.rs` | dialogs, sheets, alerts, `popup`, messages, menus and their bar, all commands |
| `nav.rs`, `tabs.rs`, `bars.rs`, `window.rs` | sidebar, crumbs, pages, steps, tabs, toolbar, title bar, split view, a whole window |
| `fold.rs`, `lists.rs` | accordion, tree, `Selection`, lists and tables with it |
| `date.rs`, `color.rs`, `extras.rs`, `chart.rs` | calendar and fields for days and times, colours, places for files, empty places, groups of people, tours, charts |

* **Looks.** `set_look` for the app, `with_look` for part of it. The finished `Tokens` are in a signal, everything that shows them is an
  effect, so a change of look patches nodes and builds nothing.
* **Omarchy** follows the desktop: colours and `shell.toml` (the theme's, then `~/.config/omarchy/shell.toml`, both watched) from `system().theme`,
  Hyprland's rounding from `system().corners`. `Theme::setting("font.base-size")` reads a value; what makes no sense there counts as not said.
  Numbers and states are those of Omarchy's own controls (`/usr/share/omarchy/shell/Ui`): fills and lines of the text's colour, bold for what
  is chosen, no shadows. A border of two colours at an angle becomes one from top to bottom.
* **Mac and Fluent** take the accent of the system only on their own system, and only there `Tokens::home` lets panels be the system's glass
  (`Face::native`). Numbers of Fluent come from WinUI's sources, see `docs/FLUENT.md`; those of Mac are measured in the pictures of Apple's
  Human Interface Guidelines for macOS 26, not on a Mac.
* **Habits** that are no colours or sizes are in `Tokens::ways`: where a list has its check mark, whether it opens over its button, how a spinner looks.
* **`Face::foot`** makes the outline stronger along one edge, as Windows draws its controls. It lies on the outline (`Falls::Edge`), not inside of it.
* **Whole windows**: `Look::app_window(options)` with `app_window(title, side, tools, content)`. On a Mac and on Windows the kit takes the place of the
  title bar, elsewhere the desktop keeps its own. In a narrow window the side gives its place to the content; a button and F9 bring it back, on top of it. A `back_button` among the tools stands before the title.
  `page` and `app_window` fill nothing themselves, or Mica could not be seen. `Look::window` is for windows
  with the usual title bar.
* **`theme()`** knows where it is called: `with_look` runs its closure `under` a signal, effects made in there remember it (`Slot::ambient` in
  `reactive.rs`). What is built later (list rows, `child_if`, popovers, tooltips) keeps it through effects or `carry`. Handlers of an
  app do not have it: they see the look of the app.
* **A part has a `Face`**: fill, outline, shadows, material, opacity, scale, and `wash`, which is laid over it. Hover and press belong into `wash`,
  `scale` and `opacity`: those are springs on the render thread. A new fill or outline changes at once. `redraw` wraps `draw`, for an app
  that wants one part to be different.
* **What the app sets stays.** `keep` in `wear.rs` updates a value only as long as nobody else changed it. If the app sets just the value the look has
  at that moment, the two cannot be told apart.
* **Being disabled** is done once, in `Tokens::face`. Inner parts use `unfaded`, or they would fade twice.
* **Right to left**: `Skin::rtl`. `El::mirror` turns around rows, alignment, padding and pins of one element's own children; `fit` does that for the kit's
  own elements, an app does it for its rows with `.mirror(|| theme().rtl)`. Sliders count from the left themselves.
* **`theme()` is a memo**, so what is built right after `set_look` already finds the new words and sizes.
* **Overlays**: all of them are `ui::overlay` with a face. `within(x, y)` says where in the window a sheet, a message or the palette is;
  `stays` and `modal` say what closes them. A tour is two: a cover whose hole is an element with a shadow 6000 wide, and a bubble.
* **Title bars**: `app_window` arranges a window as the system does. `title_bar` is only the bar, for apps with `decorations: false` everywhere; it draws
  the buttons a look has. Both use the same buttons of Windows, and `title_zone` for what the desktop has to know.
* **Lists that choose** share `Selection`: signals for what is chosen, where it began and where the keyboard is. Rows are numbers; an app that sorts
  its rows sets it anew, or lets it `follow` a list of names, ids or whatever stays the same about a row. Only rows that are on screen exist, so choosing all of 100,000 costs nothing.
  `on_click` is told of every plain click on a row, also on the one that is already chosen: narrow windows open what was clicked.
* **The palette** shows first what was written as whole pieces of words, then what the app adds (`open_palette_with`), and guesses last, so that Enter
  does nothing that nobody wrote. `Command`s belong to elements: give those for a text to its editor, and they are only offered when there is one.
* **Dates** have no time zone and no dependency: `Date` counts days (`number`), only `today` asks the system. Words, their order and the first day of the
  week come from `Tokens::names`.
* **Charts** are two canvases, the scale and the marks, so that only the marks are drawn while they move. `thin` leaves the lowest and highest point of each
  pixel, so no peak is lost; on the way from old to new numbers `Rough` moves these instead of all points. What follows the pointer are elements on layers:
  nothing is drawn again. A chart says its range and last value to screen readers, the arrow keys go through the points.
  `Tokens::series` has eight colours whose neighbours differ also for people who see fewer colours; four of the light ones are pale on white, which is
  why names and numbers never have the colour of their series.
* `El::hug` (crate only): a control keeps its width in a column. `.align_self(Align::Stretch)` makes it wide.
* `ROUND` as a radius draws true circles. Smoothed corners at half the height would look like a square with soft corners.
* Sliders use `slide_along`: the layer follows the pointer on the render thread (`Props::follow`) but not out of `follow_room`.

A new component: an element, `control(el, ink)` for its state, `fit` for sizes, `wear` with a `Part` for the drawing, a role and a name. Add the part to
`draw` in `looks/mod.rs`; the looks change what they do differently. Then it goes into a page of `examples/gallery.rs`, which is also the test:
`tests/kit.rs` opens every page in every look and both directions, and compares the first with `tests/pictures` (`HAYAI_BLESS=1` accepts a new look) and
`SHOTS=/tmp/x cargo test --test kit shots -- --ignored` draws it in all looks and a dozen Omarchy themes, if they are installed,
(`PAGE=Charts` another page, `DO="Open,right:Row 1,over:Plot,key:ctrl+k"` what to press before)
and `side_by_side` instead of `shots` puts controls, menus, dialogs and windows of all looks into pictures to compare (three tests have that in their name).

## The first picture, and drawing on the CPU

Starting a GPU driver takes 100 to 200 ms, 90% of the launch. `render/soft.rs` draws until then, about 5 to 10 ms after `main`.
Then `Driver::set_renderer` gives everything to the GPU: contents, glyphs and pictures are copied over, the new renderer
draws the same frame, and the old one stays until every window has shown it. If no GPU comes, the CPU goes on
(`Driver::keep_renderer`); Vulkan drivers that run on the CPU themselves are refused for it.
`HAYAI_RENDERER=cpu` or `gpu` picks one.

**If the GPU fails** later (driver updated, reset, unplugged, out of memory), the CPU takes over in the same way and a new GPU is started
(`driver/renderers.rs`). After three failures within a minute the CPU keeps the job. Contents are still in the driver; pictures and
paths, which it does not keep, are asked for again (`AppEvent::Lost`). `HAYAI_LOSE=100` fails after every 100 frames.

**How it draws** (`render/soft/`). A frame becomes a list of operations, sorted into tiles of 256 x 64 pixels. A tile whose
operations hash to the same as last time is left alone. In the others, everything below the last thing that covers the
whole tile is skipped. A tile is drawn in the processor's cache and carried out once. Blur needs finished pixels of other
tiles, so every blur splits the frame into two phases; it is kept while nothing behind it changes. `pool.rs` shares the tiles
out to up to 12 threads. Kernels are written eight pixels at a time (`lanes.rs`); `fast!` compiles each twice, for AVX2 and for
any processor.

**On Wayland** (`shm.rs`) pages of shared memory go to the same surface the GPU uses later. Each has its own hashes, since it
may be two frames old. The desktop is told only about tiles that changed.

To keep in mind:

* `soft/*` and `shaders/*` say the same thing twice. Change both together, then compare: differences up to 3 of 255 are
  rounding, more can be seen when the GPU takes over. `cargo test soft` compares with checked in pictures.
* A custom shader that covers more than 300,000 pixels runs for every second, fourth or eighth one only, except in tests of Hayai
  itself. A loop ends after 20,000 rounds. What the CPU cannot run leaves the element empty and is said once.
* `draws_the_same_as_the_cpu` (needs a GPU) compares both renderers on random frames, also under validation and with other drivers;
  the comment above it says how. `HAYAI_SHOW=1` keeps the two pictures and the elements of the first difference.
* Anything new in a `Frame` or `Layer` that changes pixels has to go into the hash of its operation (`Work::list`), or tiles stay old.
* Never make a Vulkan swapchain for a window while the CPU still draws to it. Afterwards the desktop refuses its pages.
* Nothing may start a thread or load a library while the first picture is made. Loading the GPU driver holds a lock in the
  C library that new threads wait for, so it starts after the first picture.
* The thread that set up the GPU stays around for two seconds. NVIDIA's driver tidies up when it ends and blocks the next
  swapchain for 10 to 20 ms.
* The first picture is laid out for a guessed scale (`wayland/screens.rs`), from the screens; the desktop tells the real one later.
* `bench/probe takeover <ms> -- <command>` in `bench/desk.sh` lists every new picture on the screen and how much it differs from the one
  before. `SWAY="60 output * scale 2;..."` makes trouble on the way.

## Testing apps

`hayai::testing::TestApp` runs an app without a window, on the test's thread. Input takes the same path as on a desktop,
animations and scrolling run in the real driver, and pictures come from the software renderer.

```rust
let mut app = TestApp::new(300.0, 200.0, || my_app());      // or TestApp::with(WindowOptions, scale, build)
app.click(app.get("More"));                                 // found by label or text; get_role(Role::Button, "More")
app.advance_ms(80);                                         // time only passes here and in settle()
app.settle();                                               // until nothing moves any more
app.assert_inside(app.get("Title"), app.get_role(Role::Dialog, "Settings"));
app.picture().assert_like("tests/pictures/more.png", Tolerance::default());
```

* Input: `move_to`, `press`, `release`, `click`, `click_at`, `hover`, `drag`, `wheel`, `key`, `key_with`, `type_text`, `input`.
* Looking: `elements`, `find`, `get`, `find_role`, `get_role`, `focused`, `on_screen`, `semantics`, `tree` (everything as text), `assert_rect`,
  `assert_inside`, `assert_apart`, `assert_accessible`, `picture`, `picture_of`. `clipboard` and `requests` hold what went to the desktop.
* `resize` also changes the scale. `windows` and `use_window` are for more than one window, `wait_background` for work on other threads.
* Pictures: `HAYAI_BLESS=1` accepts what is there now. Look at it before checking it in. After a failure the new picture and a map
  of the differences are in `target/pictures`.

To keep in mind:

* One `TestApp` per thread at a time. Threads of your own that `post` do not reach it; use `background`.
* `settle` gives up after 10 s of the app's time, so an endless animation does not hang it. Use `advance` there.
* Large custom shaders are coarser in the pictures than on a GPU, see [above](#the-first-picture-and-drawing-on-the-cpu).

## Linux

`linux_loop.rs` picks Wayland if it is there, otherwise X11 (see [below](#x11)).

`src/platform/wayland/`: `mod.rs` has the loop, the other files one subject each. Events of the desktop only write into
`State`; the loop then reads it in a fixed order: input, sizes, what the app asked for, the next frame. What may take
long runs on helper threads and answers through the wake-up handle or `task::ticket`: keyboard layouts (libxkbcommon, loaded
at run time), reading the clipboard, everything on D-Bus (`linux_dbus.rs`), the theme file.

For apps, on every platform that has it:

* `system()`: signals `dark`, `accent`, `high_contrast`, `reduced_motion`, `text_scale` and `theme` (the colours of the
  Omarchy theme by name, `None` elsewhere). The theme is known before the first frame, the rest a moment later; all follow
  changes. Without anyone asking, less movement is applied to Hayai's own animations 0.3 s after the start.
* `zoom()` and `set_zoom(z)`: everything larger or smaller, as in a browser. A window is laid out in `size / zoom` pixels at
  `scale * zoom`, so app code never notices. What the desktop says and hears (pointer, popup anchors, text cursor, zones,
  screen readers, saved window sizes) is translated where it enters and leaves: `input.rs`, `Request::zoom`, `a11y`.
* `FileDialog::open()/folder()/save(name)...show(|files| ..)`, `Notification::new(title, text)...show()/on_click(|c| ..)`.
* `window_state(id)`: signal with `active`, `maximized`, `fullscreen`, `tiled`, `needs_frame`. `this_window()` while building.
* `Request`s: `CopyText`, `PasteText` (answer: `Event::Paste`), `CopyImage`/`PasteImage` (PNG and the like, as they are),
  `CopySelection`/`PasteSelection` (middle click), `StartDrag`, `ResizeWindow`, `WindowMenu`, `Size`, `Activate`, `Icon`, `OpenUrl`.
* `El::on_paste(|p| ..)` is asked with pictures and files of a paste, from the focused element outwards (`Ui::pastes`). Only if nobody
  takes them does a field get the text. The platform reads pictures only when somebody there would take them.
* The side buttons of a mouse are `PointerButton::Back` and `PointerButton::Forward`.
* `El::on_drop(|d| ..)` takes files and text; it returns a signal that is true while something droppable is above it.
* Text fields ask for the input method with `Request::Ime(window, Some(caret))` while they are focused, `None` after, and
  should say what is around the caret with `Request::ImeText`. They get `Event::Ime`.
* Popups: `WindowKind::Popup { parent, anchor }` with `WindowOptions::place` (side, alignment, gap). They may leave the parent,
  flip and slide at the screen's edges, and close on Escape, on a click elsewhere and with their parent. Width or height
  0 means as large as the content, and follows it. That goes for every window; the first one then opens a little later.

To keep in mind:

* `WindowOptions::backdrop` blurs what is behind the window where the desktop can (Hyprland), tinted with the background.
* A window can only be see-through if its background was when it opened. Popups with a shadow need room for it: pad the
  content and set `Place::margin` to the same, so the anchor counts from what one sees.
* A popup needs a click or key press shortly before, or the desktop may close it at once.
* The frame Hayai draws belongs to the window's surface but not to its size; `WindowState::margin()` is the shadow around it.
  `HAYAI_DECORATIONS=client` shows it on desktops that draw their own. Hyprland calls every window maximised and tiled.
* A popup opened together with its parent waits until that is on screen, and so do all requests for it (`State::order`).
* The threads that make frames ask for turns of 0.1 ms (`linux_sched.rs`, any program may, from Linux 6.12 on). They then get a
  processor sooner while others keep all of them busy: about a third fewer late frames.
* Before the C library makes a heap for every thread, `glibc::few_heaps` limits them to two; `OnlyNvidia` keeps Mesa and LLVM
  out while NVIDIA's EGL is loaded. Together 30 MB. Whoever sets the variables or `GLIBC_TUNABLES` decides instead.
* The very first launch with a new driver compiles its shaders and shows about 70 MB more, of the driver's compiler.
* Texts for the desktop go through `wire()`: a zero in one ends the app, more than 4 KB the connection.
* `src/platform/touch.rs` makes clicks, scrolling and zooming out of fingers, here and on Windows.
* Tests must not reach the user's services: programs in `bench/desk.sh` find no message bus, `bench/platform.sh` has a message bus of its own, with `bench/portal.py` on it.

### Panels

`WindowKind::Panel` is a layer surface on Wayland and a dock, desktop or notification window with struts on X11. What a panel or a popup opens (menus,
tooltips, selects) becomes a popup window of its own, since it would not fit (`Win::tight`, `ui/overlay.rs`). A panel for one screen closes with it;
one without a screen comes back on another. `Request::Panel` changes all but the screen.

### X11

`src/platform/x11/`: `mod.rs` has the loop, in the same order as on Wayland; `window.rs`, `pointer.rs`, `keyboard.rs`, `cursor.rs`, `data.rs` (clipboard,
dragging), `ime.rs` and `screens.rs` one subject each. libxcb is loaded at run time, so apps start on machines without it.

* Everything inside is in pixels. The scale comes from `HAYAI_SCALE`, the desktop's settings (XSETTINGS) or `Xft.dpi`, is the same on all screens and
  follows changes.
* Vulkan drivers read the connection on threads of their own and could take an event from a loop that is about to sleep. So they get a second one
  (`gpu_line`), and a window has to be known to the server before they hear of it.
* The next frame is timed with `PresentNotifyMSC`, always one after the last refresh by number: servers answer "the next one" with the current one.
* Mouse, touchpad and touch come through XInput 2 only. A grab for a menu belongs to one window; `regrab` moves it when menus open and close.
* `ime.rs` speaks XIM itself. Most input methods do not say when they took a key, only when they have no use for it. A key is never typed twice
  when they go away, but the last ones may be lost.
* Large copies come and go in pieces, one step per event. Nothing waits for another app, except up to 0.7 s for a clipboard manager at the end.
* Without a compositor nothing is see-through: windows lose shadow and round corners, popups are cut into shape. When one starts, windows grow by their shadow.
* Software pictures go through shared memory (`soft/ximage.rs`), or in messages if the server is elsewhere.

`PLATFORM_ON=x11 bench/platform.sh` tests it, `bench/desk.sh bench/x11.sh <command>` gives a private X desktop. Pitfalls: Xwayland crashes without the
extensions Composite or XFIXES, and Xlib programs hang when their input method is killed (Openbox did).

## The notes app

`apps/notes` is there to use the framework as others would. What was awkward became a part of the framework, not of the app.

* **`disk.rs`** is one thread that gets orders (`Do`) and tells news. It alone touches the folder, so orders cannot overtake each other. Before a save it
  looks at the file: another program's version is kept beside it. A deleted note goes to `.trash`.
* **`store.rs`** keeps all notes in memory as signals and lists. Searching runs on other threads, the newest question wins. An index in the cache folder has
  title, tags, preview and text of every note, so the list is there with the first picture; the folder is compared a moment later.
* **`live.rs`** is Markdown as it is written: a `Highlight::lines` that hides marks away from the cursor.
* **`ui.rs`** is all of the window, **`capture.rs`** the small one (`hayai-notes --capture`, for a shortcut of the desktop).
* `cargo run --release -p hayai-notes --example many /tmp/notes 10000` writes notes to try it with, `cargo run --release -p hayai-notes /tmp/notes` opens them.
  `NOTES=/tmp/notes cargo test --release -p hayai-notes -- --ignored speed --nocapture` measures.

## Files and memory

```rust
let memory = Memory::open(state_folder("notes").join("state.json"));   // values and window sizes from one start to the next
run(memory.window("main", options), move || {
    memory.keep_window("main");
    let side = memory.signal("side", || 240.0f32);
    watch_files(folder, move |changed| ..);                            // empty: look at everything again
    ..
});
write_file(path, text)?;                                               // the old file or the new one, never half of it
at_end(move || save_what_is_left());                                   // last window closed, session over, SIGTERM
```

* `watch_files` begins with an empty list, so what changed before it listened is not missed. It has a thread that sleeps in inotify, FSEvents or
  `ReadDirectoryChangesW`. Only the one for Linux was ever run.
* `at_end` also runs after a panic. `local_time` turns the time of a file into date, hour and minute.
* Signals only write to a pipe; a thread runs what `at_end` was given and then ends the app the way it was asked to.

## Developer tools

`tools/hayai` is a crate of its own without dependencies: `cargo install --path tools/hayai`, then `hayai new <name>`,
`hayai dev`, `hayai build`, `hayai doctor`. Everything inside the app sits behind the feature `dev`. The core calls hooks such as
`crate::dev::painted(..)`; without the feature these are the empty functions of `src/dev/off.rs`, and `dev::Site` has no size.

**Live reload.** `hayai dev` builds once with cargo and itself as `RUSTC_WRAPPER`, which records the command for the app's own crate.
Hayai and all dependencies end up in one shared library, `target/hayai/<name>/libhayai_dev.so`. From then on a save runs rustc for
that one crate only and makes a small library; the running host loads it, calls the app's `main` again, and `run` hands over
the new `build` instead of opening a window. The new tree takes the place of the old one in the same window. Rules:

* `persist("key", || initial)` keeps a value, also when Hayai itself changed and the program had to restart. A key used more than
  once is counted in order. Types: numbers, `bool`, `char`, `String`, `Option`, `Vec`, tuples, or your own with `keep!(struct T { a, b })`,
  `keep!(enum E { A, B })` (`trait Keep`). If what was kept does not fit the type any more, the initial value is used.
* A plain `signal(..)` made directly in the first window's `build` is kept too if it has one of these types and its initial value in
  the source is still the same. It is found by the text of its line. Signals made later (in effects, list rows) start over.
* Scroll positions and focus are kept by the line that made the element; not over a restart.
* `tweak!(18.0)` marks a number, colour or text to be changed without compiling. In other builds it is just the value.
* Old libraries stay loaded, so old code never points nowhere. Statics of the app start fresh with each version. Timers, tasks and
  background results of the old version are dropped. Threads the app started itself go on running old code.
* What the app does before `run` happens again with each reload; what it does after `run` happens only at the real end.
* Only the first window is rebuilt. Others stay as they are until they are opened again.
* Files used with `include_str!` and `include_bytes!` count as source. Pictures shown from a path are read again when they change.
* A panic in app code is shown in the window under `hayai dev` and the app goes on. Elsewhere the app ends: the panic is on
  stderr, exit code 101 (or an abort, whatever the profile says), and when nobody reads stderr the desktop's notifications (Linux) or a
  message box (Windows) tell the user.
* The app gets orders over stdin, so it cannot read stdin itself while under `hayai dev`. Linux works; macOS is written but was
  never run; Windows is refused, `cargo run --features hayai/dev` still has the inspector.

**Inspector and profiler** (Ctrl+Shift+I, Cmd+Shift+I or F12 in builds with `dev`). They are made with Hayai, in a second tree per window
(`Win::over`) that is laid out, hit and drawn on its own above the app's. Whatever they create carries `Site::tool`, and hooks leave
that out of what they show. Create things for the tools inside `dev::as_tool(..)`. Functions that make elements or signals need
`#[cfg_attr(feature = "dev", track_caller)]`, or the inspector shows a line in Hayai instead of the app's. `.click_through()` is public:
the pointer ignores the element and everything in it. The time of the app thread includes painting the tools' own panel when both happen at once.
A click on a source line opens the editor in `HAYAI_EDITOR` (`"code -g {file}:{line}"`), or else copies the place.
`HAYAI_RECORD=file.json` records from launch to end for ui.perfetto.dev or chrome://tracing, as does the button.

**Packing.** `hayai build` uses your `[profile.release]` and fills in what is missing (fat LTO, one unit, abort, strip). It puts into `target/dist`
a `.tar.gz` with desktop file, icons and `install.sh` on Linux, an `.app` on macOS, an `.exe` with icon on Windows. Names and icons come
from `[package.metadata.hayai]`: `name`, `id` (must be the window's `app_id`), `icon` (start of the file names, `assets/icon` finds
`icon-256.png` and `icon-512.png`), `categories`, `actions` (what else a launcher offers: `[["capture", "New quick note", "--capture"]]`). It refuses a program that contains the tools.

## macOS

`src/platform/macos/`: `mod.rs` has the loop and the windows, `view.rs` the view that takes input and text (`NSTextInputClient`),
`stage.rs` the system's views between Hayai's pictures, `native.rs` real controls, `menu.rs` the menu bar, `system.rs` preferences,
panels and notifications, `data.rs` clipboard and dragging. The renderer is `src/render/metal.rs` with `shaders/hayai.metal`,
which macOS compiles when it is first used (about 0.3 s once per Mac, under 2 ms from its cache after that).

```rust
col().native()                                              // Liquid Glass from macOS 26 on, NSVisualEffectView before
row().native_glass(NativeGlass { clear: true, tint: Some(c), merge: 24.0 })   // glass closer than `merge` flows together
mac::native_switch(on)  mac::native_slider(0.0, 1.0, v)  mac::native_button("Save", || ..)
mac::native_view(|mtm| view)                                // any NSView; made on the main thread
mac::with_native::<NSSlider>(el, |s| ..)                    // and changed there later
menu_bar([AppMenu::new("View", [AppMenuItem::new("Bigger", || ..).keys("cmd+k"), AppMenuItem::separator()])])
WindowOptions { decorations: false, traffic_lights: Some((24.0, 24.0)), backdrop: Backdrop::Mica, .. }
```

* **Levels** (`render/levels.rs`): a `CAMetalLayer` cannot have system glass in its middle, so a frame with system items is cut into
  pictures on top of each other: Hayai, glass, controls, Hayai, and so on. Levels are only as big as what they show, and items that
  do not overlap share one. Without system items there is one layer and none of this costs anything.
* **In step**: while the window is being resized and whenever a system view moves, pictures are presented inside the Core Animation
  transaction, so they appear together with it. Otherwise they go straight to the display.
* **The menu bar** is there without asking: app, Edit, Window. Edit works on Hayai's fields and on system controls. Menus of yours called
  Edit or Window replace these.
* **Text** is as bold as AppKit draws it: Core Graphics thickens stems by `min(0.6, ppem * (0.01155 + 0.00501 * step))` pixels, `step` being
  how light the ink is (0 to 4), measured with `bench/mac/text.m`. `Font::SANS`, `"system-ui"` is San Francisco with Apple's spacing
  per size; the default stays Inter, like everywhere.
* **Bundle**: `tools/mac-bundle.sh <program> <name> <identifier> [version] [icon.png] [folder]`. Notifications only work from one.

### Pitfalls

* System glass and controls are cut to rectangles only, cannot be rotated or blurred, and see nothing of other system glass. Inside a group
  (blend, blur, faded edges) Hayai draws the glass itself. Hayai's own glass above system glass only sees the pictures of its own level.
* `mac::objc2_app_kit` only has the classes Hayai uses. For others an app adds `objc2-app-kit` with their features to its own Cargo.toml.
* The closure of `native_view` runs on the main thread, signals live on the app thread. `let set = mac::on_app(move |v| signal.set(v))`
  before it gives a function to call from there, `mac::connect(&control, mtm, move |c| set(c.integerValue()))` tells when the user did something.
* A control key in a text field goes to the system first, which has its own uses for it (Control-B is "one to the left").
  Apps ask for `mods.command()`.
* `ResizeWindow`, `WindowMenu`, `CopySelection`, `PasteSelection` do nothing. `text_scale` is always 1.
* An open panel takes one list of file endings, all filters together. Save panels let the user choose from macOS 15 on.

### Checking without a screen

`bench/mac/run.sh <example> <commands>` runs an example behind all other windows, without taking the keyboard, even on a locked Mac.
`bench/mac/pilot.m` lists what it can do: clicks, trackpad scrolling, pinching, keys, marked text, drops, menus, pictures of windows, CPU and memory.
`HAYAI_HZ=120` stands in for a sleeping display (it ticks all the time, about 0.8% CPU), `HAYAI_BACKGROUND` keeps windows behind and uses
a clipboard of its own, `HAYAI_OLD_GLASS` shows the look before macOS 26, `HAYAI_SHOTS=<folder>` keeps the pictures the tests draw.

## Windows

`src/platform/windows.rs` has the windows and the loop, `windows/` one subject per file. `logic.rs` is what can be computed
without Windows (sizes, title bar hits, keys, clipboard formats, wheel); its tests run on every system. Needs Windows 10 1703.

`proc`, which Windows calls, only notes what happened in cells. `tick` does the work: from the main loop, and from inside
Windows' own loops (resizing, menus, dialogs, dragging), so the app keeps drawing during them. Whatever starts such a
loop is posted to the window and never called from `tick`. Frames follow the refresh of the monitor the window is on.

The first frame comes from the software renderer, through a DIB, while the graphics card gets ready on a helper thread.
Without Vulkan 1.3 it stays that way; `HAYAI_RENDERER=cpu` forces it. See-through windows are the hard case: Vulkan's surface has no alpha on
Windows, so `render/vulkan/compose.rs` lets Vulkan draw into a texture shared with Direct3D 11, which shows it with DirectComposition.

For apps:

* `WindowOptions::backdrop`: `Backdrop::Mica`, `MicaAlt`, `Acrylic`. Give the window a see-through background; from
  Windows 11 22H2 on the system draws the material, everywhere else the background is laid on a solid colour. Mica for windows that stay, Acrylic
  for what opens and closes.
* `.native()` is the acrylic of Windows inside the app. It is solid while "Transparency effects" is off.
* `decorations: false` with `.title_zone(..)`: moving, snapping, the snap layouts above `Zone::Maximize`, the window menu, shadow and round
  corners stay the system's.
* The title bar turns dark with the window's own background, not with the system.
* Fields for passwords do without input methods.
* The font "system-ui" is Segoe UI Variable (Segoe UI on Windows 10), "ui-monospace" Cascadia Mono or Consolas. Smoothing follows the
  ClearType settings (off, grey, RGB, BGR) but not its contrast; on see-through windows it is always grey.
* Icon, version details and manifest, in `build.rs`: `hayai_winres::Program::new().icon("icon.png").name("..").embed()`
  (`tools/winres`, needs no Windows SDK). Without a build script, `hayai build` adds the icon alone. Put
  `#![cfg_attr(windows, windows_subsystem = "windows")]` on top of `main.rs`, or a console opens too.
* Notifications have no buttons. `CopySelection` and `PasteSelection` do nothing.
* Sizes, colours and curves of Windows' own controls: [FLUENT.md](FLUENT.md).

Trying it on Linux: `bench/win/check.sh` runs a real program in Wine against windows, input, clipboard, dragging, dialogs and
pictures of the screen (`SCALE=1.5`, `HAYAI_RENDERER=cpu`, `LAYOUT=de`); `bench/desk.sh bench/win/test.sh [filter]` runs the unit tests as a
Windows program. `bench/win/env.sh` says which tools they expect. Pitfalls:

* Never start `Xwayland -displayfd`, or a second Hyprland with Xwayland on: they may take over `:0` and remove the user's socket.
  `bench/win/run.sh` gives its X server a private `/tmp/.X11-unix` for the same reason.
* Wine cannot show backdrops, see-through windows, snap layouts, touch, dead keys or AltGr. Those need a real PC.
* Wine's Vulkan mixes up the handles of `VkWin32KeyedMutexAcquireReleaseInfoKHR`; the test for compose.rs takes the mutex itself.
* Proton's screen keyboard (`tabtip.exe`) crashes programs with accessibility in Wine's own code, so `run.sh` turns it off.

## Style

Short code, few comments, and those say why. Plain words. Builders on `El` in the file of the feature
(`impl El { ... }` can be in any module). New dependencies need a good reason: binary size and launch time count.
Public things get one-line docs. Tests next to the code.

## Checking

The code in docs/GUIDE.md is compiled by `cargo test --doc`: keep it right when the API changes.

* `cargo test`
* `bench/desk.sh <command>` runs a command in a private 4K desktop without a screen, so nothing shows up on yours.
  `DESK_HZ=60` changes the refresh rate. Inside, `grim file.png` takes a picture and `swaymsg` controls windows.
* `SIZE="1200x800 480x640" SCALE="1 1.5 2" DO="at 90 60;click;type tea" bench/desk.sh bench/shoot.sh out.png <program>`: pictures of a window. What
  `DO` may contain is in `bench/drive`; `press ctrl+k` and `type words` are keys.
* `bench/desk.sh bench/check.sh`: the demo under Vulkan validation through resizes and scale changes.
* `bench/torture.sh [seconds] [cpu|gpu|valid|lavapipe|lavapipe-valid|lost...]`: two windows full of everything that can be drawn,
  with each renderer, under validation, with Mesa's driver, and with a GPU that fails again and again.
* `bench/platform.sh [part...]`: typing, clipboard, input method, popups, dragging, windows, dialogs and more, from outside.
  `examples/trouble.rs` is the app that does odd things there: it panics, hangs, asks for impossible sizes, closes what never opened.
  Its part `storm` (`SEEDS="7 8"`) opens, changes and closes windows faster than the desktop answers; `desks` is about tiling, scales,
  screens and hidden workspaces in Hyprland, and compares the edges of the picture with the window's, pixel by pixel.
  `PLATFORM_ON=hyprland` does the same in a Hyprland that cannot see your session (`bench/hypr.sh`). `bench/drive` plays the
  user, `bench/wl_proxy.py` hides parts of the desktop's protocols from an app and plays fingers.
* Tests with random input use `testing::dice()`: `HAYAI_ROUNDS=100` runs them longer, `HAYAI_SEED` repeats a failure.
  `src/ui/chaos_tests.rs` throws everything a desktop can send at an app that keeps changing its mind: add what you build to its `world`.
  The others check one part against a slow and simple version of it: signals (`any_graph_..`), layout (`any_change_..`), lists
  (`any_list_..`) and the driver, whose app is played by the dice (`any_commits_..`).
* `bench/dev.sh [build]`: `hayai new`, live reload with mistakes and panics, and packing, the way someone uses them.
* `bench/edit.sh [part...]`: text fields and the editor with real keys, mouse, clipboard and input method.
* `bench/run.sh hayai gpui electron`: launch, latency, scrolling and memory of the same list in all three.
* `bench/compare.sh dash5` (or `dash20`, `springs`, `open`, `resize`, `scroll`, `rich`, `type`, `latency`, `launch`): one hard case in all three, taking turns.
  The screens are in `examples/bench_scenes.rs`, `bench/gpui/src/scenes.rs` and `bench/electron/scenes.html`. Change all three or none.
  `chat`, `table`, `graph` and `page` are like screens of real apps: `examples/scenes/apps.rs`, `bench/gpui/src/apps.rs` and
  `bench/electron/apps.js`, with the same words from `bench/prose.js`. `layers` (5,000, one moves) and `burn` (keeps the GPU
  busy, `BURN=`) are only for Hayai.
  `bench/probe` measures from outside, through the desktop. It brings a keyboard, because GPUI slows windows without
  the focus down to 30 frames per second. `gpums` is the GPU's time per frame as `nvidia-smi` sees it, once a second and
  rounded to a percent, so only good for large differences. `GAPS=1` lists late pictures. `PROBE=`, `GPUI=`, `ELECTRON=`, `BIN=` say where the programs are.
* `bench/guard.sh`: run it before pushing changes to signals, layout, painting or the driver. It fails if one of them got
  slower. It counts instructions and allocations, not time, so other work on the PC does not matter.
* `examples/bench_core.rs`: what it runs. `LOOP="tree 10k: 20% change"` repeats one step, for a profile.
  `hayai::headless` is the app without window and GPU behind it.
* `HAYAI_TRACE=1` prints launch steps and frame statistics.
