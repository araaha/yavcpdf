# Configuration

Part of the [yavcpdf](../README.md) documentation.

`config.toml` in the config folder (`~/.config/yavcpdf/` on Linux, other systems:
see the [Settings folders table](../README.md#installation) under Installation),
reloaded while the viewer runs. Put only what you want to change in it:
[`src/default_config.toml`](../src/default_config.toml) holds every setting with
its default. The AUR packages install it as
`/usr/share/doc/yavcpdf/config.toml`, and the Nix package as
`share/doc/yavcpdf/config.toml` in its output (with `nix profile`,
`~/.nix-profile/share/doc/yavcpdf/config.toml`). A short example:

```toml
view.border = 2.0         # width of every interface outline, 0 to 8

[themes.dark]
background = "#000000"    # around and between the pages
link = "#0000ff55"        # links to places in the document

[keys]
quit = ["q"]              # ZQ, ZZ and Ctrl-W no longer quit
```

`view.border` sets the width of every interface outline, 0 to 8.
`undo_history` (default 100) is how many undo steps, and as many redo steps, are kept for each
document between sessions; the oldest go first. Undo within a session has no limit. With 0 the
history is forgotten when the document is closed.
`view.jump_position` is where a
jump puts its target, as a percentage of the window height from the bottom (0)
to the top (100); the default is 50, the middle. The overview opens with its place at the same
share of its own height, and <kbd>Enter</kbd> from it puts the place, moved by however far you scrolled, at that share of the window.
Destinations at the very top of a page, common in LaTeX/hyperref chapter and section links, show the page top at that height, so at 50 the end of the previous page fills the upper half of the window; set 100 for the old top-of-window behaviour.
At values near 0 the target sits at the bottom edge, so what follows it is below the window.
`overview.zoom` (default `"view"`) is how the overview is zoomed. `"view"` uses the zoom of the view, follows it as it changes, and keeps the
view's horizontal position, or moves to the place's page when that is not in sight in two-page layout. A number (range 0.25 to 4) is the share of the overview's width that the
page's width fills: 1 fits the width, 2 zooms in to twice that, 0.5 shows twice as much around the place; it does not follow the zoom
of the view. With a number the page is always centred on its middle; above 1 its sides are cut off and the overview cannot be scrolled sideways.
`view.caret` is the look of the visual-mode caret: `"bar"` (default) is a line on the edge of the
character, `"block"` fills the whole character and `"outline"` draws its box. An unknown value is reported as a config error.
`view.two_page` (default false) shows pages side by side in pairs, and `view.cover_alone` (default true) keeps
the first page alone on the right of the spine, as in a printed book; the second applies only in two-page mode.
A lone cover or a trailing page is fit with the width of a full spread, so it keeps its place beside the spine.

## Searching the web

Select text (for example with <kbd>f</kbd>) and press <kbd>s</kbd> <kbd>s</kbd> to
search it on Google Scholar. The text is read as for copying, with its lines joined, and
opens in your browser. A count is ignored, and the selection is kept so that
you can search it elsewhere too. The sites are under `[web_search]`:

```toml
[web_search]
scholar = { keys = "ss", url = "https://scholar.google.com/scholar?q={}" }
```

Each site has `keys`, a key sequence written as under [Key bindings](#key-bindings),
and `url`, an `http://` or `https://` address in which every `{}` is replaced by
the text, percent-encoded. A site's settings merge with the defaults, so you can change
just its keys (`scholar = { keys = "sx" }`) or just its `url`, add a site under a new
name, or turn a default off with `keys = ""`. A url without `{}` or with another scheme,
or keys that can't be read, make the configuration fail to load. Keys that an action already uses, or
that an earlier site (by name) uses, are reported and skipped. A site key may begin another binding, such as
`g` and `gg`: the shorter one then runs after a short pause.

## Key bindings

Keys are written as in vim, for example `j`, `gg`, `<C-f>`, `<A-o>`, `<S-space>`
or `<esc>`.

> [!IMPORTANT]
> A list under `[keys]` **replaces** all of that action's default keys.

The actions of a mode are in a table of their own: `left = [...]` under `[keys.visual]` is the
caret's move left in visual mode. The tables are `[keys.visual]`, `[keys.annotation]`, `[keys.edit]`,
`[keys.place]`, `[keys.fill]`, `[keys.tool]` and `[keys.overview]`; in `[keys.visual]`, `enter` starts visual mode
and in `[keys.overview]`, `open` shows the overview. `visual_line`, `edit_annotation`, `edit_portal` and
`goto_overview` stay beside the other actions under `[keys]`.
The `:` name of an action in a table is `table_name`, so `[keys.tool] highlight` is `:tool_highlight`, except that
`[keys.visual] enter` is `:visual` and `[keys.overview] open` is `:overview`.

```toml
[keys]
quit = ["q"]

[keys.visual]
left = ["h", "<left>"]
enter = ["v"]
```

Esc and <kbd>Ctrl</kbd>+<kbd>C</kbd> are the `cancel` action. The `[keys.edit]`
actions (see [Editing text](keys.md#editing-text)) apply in the bars, the contents and
choice filters and the password field only, and a key that types a character can't be used for them.

The [`:info`](keys.md#commands-and-the--menu) panel copies the highlighted value with the `yank` binding,
sequences such as `yy` included; a key that doesn't continue a sequence counts on its own. In the panel
the closing keys (`cancel`, <kbd>Ctrl</kbd>+<kbd>C</kbd> and <kbd>q</kbd>) come first, even in the middle of
a sequence, so it can always be closed; then `yank` and the keys that begin it; then the keys that move.
With `yank = ["j"]`, <kbd>j</kbd> copies and the arrows still move; with `yank = ["gy"]`, <kbd>g</kbd>
waits for the <kbd>y</kbd> and no longer goes to the first row.

`hint_select` (select by hint) is on <kbd>f</kbd> by default; <kbd>v</kbd> is `enter` under `[keys.visual]` and
<kbd>V</kbd> is `visual_line`. The `[keys.visual]` actions (`left`, `right`, `down`,
`up`, `word`, `back`, `end`, `line_start`, `line_end`,
`swap`, `highlight`, `underline`, `strike`, `hint`) work only in [visual mode](features.md#visual-mode), like the
`[keys.place]` actions while placing, so they can share keys with normal mode.
The `[keys.annotation]` actions (`left`, `right`, `up`, `down`,
`smaller`, `larger`, `text`, `delete`, `word_forward`,
`word_back`, `word_end`, `swap_end`) work only while
[editing an annotation](features.md#editing-annotations), likewise. Keys are matched one at a time there, so
only single-stroke bindings work; digits recolour what has a colour and otherwise count the move keys.
In visual mode keys are matched one at a time, so a multi-key binding (such as `yy` for `yank`, or for a
`[keys.visual]` action) has no effect there, and a web search whose keys start with a visual-mode key can't be used in it.

## Themes

Colours are in the themes, and one key is enough to change one. `dark`, `light`,
`gruvbox_dark`, `gruvbox_light`, `nord`, `catppuccin_mocha` and `catppuccin_latte`
ship built in, so they need nothing in your config; `theme` names the one in use, <kbd>T</kbd> cycles
through them, `:theme NAME` picks one, and <kbd>S</kbd> or `:swap-theme` switches between the two named in
`theme_pair` (default `["dark", "light"]`): to the second if the first is in use, else to the first; a name
that is not under `[themes]` is an error in the status bar. `background` is what shows around and
between the pages, and `page` is the sheet itself. `recolor = false` shows the
document's own colours.

`toggle_recolor` (or `:recolor [on|off]`) overrides `recolor` at run time. It has
no key by default: bind it under `[keys]`, e.g. `toggle_recolor = ["gR"]`. The
choice holds across `T` and `:theme` switches and until the next toggle; it is
not saved in the PDF or the sidecar, and a new session starts from the theme again.

`hint_key1` (the key of a hint to press next) and `hint_key2` (the keys after it) are tables, like the
status bar roles: `hint_key1 = { background = "#fabd2f", text = "#242424" }`. Before 0.12 they were four
separate keys (`hint_key1_background`, `hint_key1_text`, ...); a theme that still uses them fails to load
with an error naming the old key.

`caret` is the colour of the visual-mode caret and is optional. A colour the theme gives is used as
written for every `view.caret` type. Without it the caret uses `page_text`, and a block uses `page_text`
at about 40% opacity so the letter under it stays visible. For a block, a colour with transparency,
e.g. `caret = "#ebdbb288"`, keeps the letter readable.

`overview_band` is the translucent colour of the band across the overview at the place it shows now (it moves with the
next and previous candidate) (`#RRGGBBAA`) and is optional; without it the band is the dark theme's accent at 25% opacity.

## The status bar

The status bar is a row of flat coloured blocks. `[[statusbar.left]]` and `[[statusbar.right]]` are lists of tables, one
per block, drawn in the order given from the left edge and from the right edge. A table has:

- `text`: a template with `{fields}`: `{page}` `{pages}` `{label}` `{percent}` `{zoom}` `{chapter}` `{title}` `{file}` `{mode}`
  `{pending}` `{search}` `{selection}` `{message}`. `{mode}` is only the name of the mode in capitals, such as `VISUAL` or `HINT`, and `NORMAL` when no other mode or tool is on, and `{search}` is only the match counter (`3/41`), never the query or a reference's label, and empty when nothing matches. A block whose fields are all empty is dropped.
- `style` (default `"auto"`): a role of the theme, which gives the block its colours. `"auto"` takes the role of the first
  field with one: `{mode}` has the `mode_*` role of the current mode, and
  `{message}` is `info`, `warn` or `error` by the severity of the message. A block with no such field is neutral. `style` may also be a name of your own, such as `"file"`, given colours in the
  theme as `roles.file = { background = "...", text = "..." }`; a theme that does not define it draws the block neutral.
  `"mode"` gives the block the role of the current mode (the one `{mode}` gets) whatever its fields, so
  `{ text = "{file}", style = "mode" }` follows the mode's colour. `auto` and `mode` are reserved style names: a role of
  your own with one of these names cannot be chosen by `style`.
- `invert` (default `false`): swap the background and the text colour of the block's role, for any `style`. A block with no
  role (neutral) swaps the neutral colours, so it shows the neutral text colour as its background.
  `{ text = "{file}", style = "mode", invert = true }` is the file name with the mode role's two colours swapped: its text
  colour as the background and its background colour as the text.
- `priority` (default 0): when the window is too narrow, whole blocks are dropped, the lowest priority first, until the rest
  fit. A block is never cut short. The defaults give the mode 100 and the page 90, so they stay longest.

Setting `left` or `right` in your config replaces the whole list. Before 0.11 they were strings (`left = "..."`); that
form is gone, and a config that still uses it fails to load with an error naming `[[statusbar.left]]`. The roles are `mode_normal` (normal mode and the overview), `mode_visual`,
`mode_hint`, `mode_place`, `mode_edit`, `mode_tool`, `info`, `warn` and `error`. A theme gives each as
`[themes.NAME.roles]` entries `warn = { background = "#fabd2f", text = "#242424" }`; a role it leaves out is derived from the
theme's other colours, so a theme written before roles still loads.

## What is stored where

Position, marks, bookmarks, the jump history, the rotation, the two-page layout and cover setting, portals, annotations, the values filled into a form and the undo and redo history are kept in
`{hash}.json` in the data folder (`~/.local/share/yavcpdf/` on Linux, other
systems: see the [Settings folders table](../README.md#installation) under Installation).
The PDF itself is never changed, so other viewers don't show them. A file keeps
its data when it moves, and when it is rebuilt at the same path.

The searches typed in the `/` and `?` bars are shared by all documents, in
`search_history` in the same folder, readable by you alone; delete the file to
forget them.
