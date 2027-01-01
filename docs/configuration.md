# Configuration

Part of the [yavcpdf](README.md) documentation.

yavcpdf reads `config.toml` from its config folder: `~/.config/yavcpdf/` on
Linux (other systems are in the
[Settings folders table](installation.md#settings-folders-and-fonts-on-each-system)).
Changes apply as soon as you save; there's no need to restart.

Put only what you want to change in it. Every setting and its default is in
[`src/default_config.toml`](https://github.com/araaha/yavcpdf/blob/main/src/default_config.toml).
The packages also install that file: as `/usr/share/doc/yavcpdf/config.toml`
from the AUR, and as `share/doc/yavcpdf/config.toml` from Nix
(`~/.nix-profile/share/doc/yavcpdf/config.toml` with `nix profile`).

A short example:

```toml
view.border = 2.0         # width of every interface outline, 0 to 8

[themes.dark]
background = "#000000"    # around and between the pages
link = "#0000ff55"        # links to places in the document

[keys]
quit = ["q"]              # ZQ, ZZ and Ctrl-W no longer quit
```

## Common settings

**`view.border`** is the width of every outline in the interface, from 0 to 8.

**`undo_history`** (default 100) is how many undo steps, and as many redo steps,
are kept for each document between sessions. Within a session, undo has no
limit. With 0, the history is forgotten when you close the document.

**`view.jump_position`** (default 50) is where a jump puts its target: a
percentage of the window's height, from the bottom (0) to the top (100). At 50
the target is in the middle. The overview, portal jumps and the portal window
use the same setting.

Links to the top of a page, common for chapters in LaTeX documents, show that
page's top at this height, so at 50 the end of the previous page fills the
upper half. Set 100 to put targets at the top of the window instead.

**`overview.zoom`** (default `"view"`) is how the overview is zoomed.

- `"view"` uses the main view's zoom, follows it as it changes, and keeps its
  sideways position unless it has to move to show the marked place.
- A number from 0.25 to 4 is how much of the overview's width the page fills: 1
  fits the width, 2 zooms in twice as much, 0.5 shows twice as much around the
  place. The page is centred unless it has to move to show the marked place,
  and above 1 its sides are cut off.

**`overview.mark`** (default `"band"`) is how the overview marks the place it
shows.

- `"band"` tints the line of text from one side of the overview to the other. For
  a citation such as `[12]` it tints the whole entry, and only as wide as the
  entry.
- `"box"` draws an outline around just the text, in the theme's `ui_accent`
  colour.

Where no line of text is found, both mark a strip across the overview.

**`view.image_dpi`** (default 600, from 36 to 1200) is the resolution of the
image <kbd>Y</kbd> copies of a [visual block or a selection](features.md#copying-an-image).
It is lowered for a box that would have over 8 million pixels or over 4096 on a
side. The keys are `yank_image` under `[keys.block]` and `[keys.visual]`.

**`view.image_dir`** (default `"~/Downloads"`) is the folder <kbd>D</kbd> saves
that image in. Give a full path or one that starts with `~/`; anything else is
an error. The folder is made when it's missing. The key is `save_image` under
`[keys.block]` and `[keys.visual]`.

**`view.note_icon_size`** (default 20, from 4 to 72) is the size, in page
points, of the icons of sticky notes and [comments](features.md#comments). It
applies to the notes you already have, and to the ones `:export` writes. A note
near the edge of the page is moved in so that it shows whole.

**`view.caret`** is the shape of the visual-mode caret: `"bar"` (default), a
line at the edge of the character; `"block"`, which fills the character; or
`"outline"`, its box.

**`print_command`** (default `["lp"]`) is what [`:print`](features.md#printing)
runs. Give the program first, then each argument as its own string:

```toml
print_command = ["lp", "-d", "office", "-o", "sides=two-sided-long-edge"]
```

It isn't run through a shell, so `~`, `$VARIABLES` and pipes don't work. The PDF
arrives on the command's standard input. When you name pages, `-P 3-7,12` is
added at the end, so `-P` must mean pages to your command. `lpr` doesn't qualify,
as its `-P` names the printer. For such a command, set a wrapper script that
reads `-P` and passes the pages on in the command's own way. Start the command
in the script with `exec`, so that yavcpdf can stop it.

**`view.follow_centred`** (default false) keeps what you're moving vertically
centred in the window. That covers visual mode, search, editing an annotation,
the place preview and the active corner of a visual block. When it's off, the view
scrolls only when what you're moving would leave the screen. Either way, moving
or resizing an annotation with the mouse doesn't re-centre the view.

**`view.two_page`** (default false) shows the pages side by side.
**`view.cover_alone`** (default true) then keeps the first page alone on the
right, as in a printed book.

**`view.texture_budget_mb`** (default 256) is how much memory, in megabytes,
pages already drawn can use. Kept pages show again at once when you scroll
back or jump back to them. If the memory is full, the pages you saw longest
ago are dropped first, and when you go back to one it is blank for a moment
while it's drawn again.

On a high-resolution screen, or when you zoom in a lot, each page takes much
more memory. Raise this setting if pages flicker when you go back to them; try
512 or 1024. Half of the budget at most goes to drawing the pages just before
and after the view ahead of time.

## Searching the web

Select some text (with <kbd>f</kbd>, say) and press <kbd>s</kbd> <kbd>s</kbd>
to search for it on Google Scholar in your browser. The selection stays, so you
can search it somewhere else too.

The sites are under `[web_search]`:

```toml
[web_search]
scholar = { keys = "ss", url = "https://scholar.google.com/scholar?q={}" }
```

Each site has:

- `keys`, written as in [Key bindings](#key-bindings).
- `url`, an `http://` or `https://` address. Every `{}` in it is replaced by
  the selected text.

Your settings merge with the defaults, so you can change just a site's keys
(`scholar = { keys = "sx" }`) or just its `url`. To add a site, give it a new
name. To turn a default site off, set `keys = ""`.

A `url` without `{}` or with another scheme stops the config from loading. Keys
that another action or an earlier site already uses are reported and skipped.

## Key bindings

Keys are written as in Vim: `j`, `gg`, `<C-f>`, `<A-o>`, `<S-space>` or
`<esc>`.

> [!IMPORTANT]
> A list under `[keys]` **replaces** all of that action's default keys.

```toml
[keys]
quit = ["q"]

[keys.visual]
left = ["h", "<left>"]
enter = ["v"]
```

### Keys for each mode

The keys that only work in one mode have a table of their own:

| Table | Works |
| --- | --- |
| `[keys.visual]` | In [visual mode](features.md#visual-mode); `enter` starts it |
| `[keys.block]` | In [visual block](features.md#visual-block); `enter` starts it |
| `[keys.annotation]` | While [editing an annotation](features.md#editing-annotations) |
| `[keys.place]` | While [placing an item](features.md#fill--sign) from the keyboard |
| `[keys.edit]` | Where you [type text](keys.md#editing-text) |
| `[keys.fill]`, `[keys.tool]` | With the fill & sign tool, and with the other tools |
| `[keys.overview]` | In the overview; `open` opens it |

Because these keys only work in their mode, they can reuse keys that mean
something else in normal mode.

In the `:` menu, an action from a table is called `table_name`: `highlight` under
`[keys.tool]` is `:tool_highlight`. The exceptions are `[keys.visual] enter`,
which is `:visual`, `[keys.block] enter`, which is `:block`, and `[keys.overview] open`, which is `:overview`.

A few things to know:

- <kbd>Esc</kbd> and <kbd>Ctrl</kbd>+<kbd>C</kbd> are the `cancel` action.
- A key that types a character can't be used under `[keys.edit]`.
- Under `[keys.block]`, keys are read one at a time, so only single-key bindings
  work there.
- In visual mode, only the keys that move the caret, the text objects (such as
  `inside_paragraph`) and web searches can have multi-key bindings.
- In the [`:info`](keys.md#the-info-panel) panel, `yank` copies, and the
  closing keys always work first. With `yank = ["gy"]`, <kbd>g</kbd> waits for
  the <kbd>y</kbd> and no longer goes to the first row.

## Themes

All the colours come from the theme. These ship built in:

- `dark` and `light`
- `gruvbox_dark` and `gruvbox_light`
- `nord`
- `catppuccin_mocha` and `catppuccin_latte`

`theme` names the one in use. <kbd>T</kbd> cycles through them, and
`:theme NAME` picks one. <kbd>S</kbd> (or `:swap-theme`) switches between the
two in `theme_pair`, which is `["dark", "light"]` by default.

Some of the colours a theme sets:

- `background` shows around and between the pages, and `page` is the paper.
- `recolor = false` shows the document in its own colours.
- `hint_key1` is the key of a hint to press next, and `hint_key2` the keys
  after it. Each is a table, such as
  `hint_key1 = { background = "#fabd2f", text = "#242424" }`.
- `caret` is the visual-mode caret. It's optional: without it, the caret is
  the page's text colour, and a block caret is see-through so the letter under
  it stays readable.
- `overview_band` (`#RRGGBBAA`, optional) marks the place in the overview when
  `overview.mark` is `"band"`.

**Recolouring on the fly.** `:recolor [on|off]` (or the `toggle_recolor` action)
overrides the theme's `recolor` until you toggle it again, even across theme
changes. It isn't saved. It has no key by default; bind one with, for example,
`toggle_recolor = ["gR"]`.

**Old themes.** Before 0.12, the hint colours were four separate keys
(`hint_key1_background`, `hint_key1_text`, …). A theme that still uses them
fails to load, with an error naming the old key.

## The status bar

The status bar is a row of coloured blocks. `[[statusbar.left]]` and
`[[statusbar.right]]` list them, drawn in order from each edge. Each block has:

- **`text`**: what to show, with fields in braces: `{page}` `{pages}`
  `{label}` `{percent}` `{zoom}` `{chapter}` `{title}` `{file}` `{mode}`
  `{pending}` `{search}` `{selection}` `{message}`. A block whose fields are all
  empty isn't shown.
- **`style`** (default `"auto"`): which of the theme's roles gives the block its
  colours. See below.
- **`invert`** (default `false`): swaps the block's background and text colours.
- **`priority`** (default 0): when the window is too narrow, the lowest-priority
  blocks are dropped first. Blocks are never cut short. The mode has 100 and the
  page 90 by default, so they stay longest.
- **`timeout`**: how many milliseconds the block stays once its text stops
  changing, up to 10000 (10 seconds). It comes back when the text changes. 0
  keeps it, which is the default for every block without `{message}`.

In a block with `{message}`, only the message disappears, `timeout` milliseconds
after it came: 6000 unless you set it. With 0 it stays until the next message.
To make messages leave sooner, set `timeout` in that block. List your other blocks
for that side too, as your list replaces the default one:

```toml
[[statusbar.right]]
text = "{message}"
timeout = 3000   # 3 seconds
```

A few fields need explaining. `{mode}` is the mode's name in capitals, such as
`VISUAL`, or `NORMAL`. `{search}` is only the match counter, such as `3/41`.

**Styles.** With `"auto"`, the block takes its colours from its first field
that has a role: `{mode}` uses the current mode's role, and `{message}` uses
`info`, `warn` or `error`. A block with neither is neutral. `"mode"` always uses
the current mode's role, so `{ text = "{file}", style = "mode" }` changes
colour with the mode.

You can also invent a style, such as `"file"`, and give it colours in the theme
with `roles.file = { background = "...", text = "..." }`.

**Roles.** The built-in roles are `mode_normal`, `mode_visual`, `mode_hint`,
`mode_place`, `mode_edit`, `mode_tool`, `info`, `warn` and `error`. A theme sets
them under `[themes.NAME.roles]`, such as
`warn = { background = "#fabd2f", text = "#242424" }`. A role it leaves out is
worked out from its other colours.

Setting `left` or `right` replaces the whole list. Before 0.11 they were
strings; a config that still uses that form fails to load, with an error naming
`[[statusbar.left]]`.

## What is stored where

yavcpdf never changes the PDF. What it remembers for each document is kept in
`{hash}.json` in the data folder: `~/.local/share/yavcpdf/` on Linux (other
systems are in the
[Settings folders table](installation.md#settings-folders-and-fonts-on-each-system)).

That includes your position, marks, bookmarks, jump history, rotation,
two-page layout, portals, annotations, form values, and the undo and redo
history. Other viewers don't see any of it until you [`:export`](features.md#exporting-annotations-and-forms).

A file keeps its data when it's moved, and when it's rebuilt at the same path.

Your searches are shared by all documents, in `search_history` in the same
folder, readable only by you. Delete the file to forget them.

The size your window had when it opened is kept in `window` in the same folder,
so the next start can get the pages ready sooner. It does not change the size the
window opens at. You can delete the file at any time.
