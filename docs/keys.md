# Keys and commands

Part of the [yavcpdf](README.md) documentation.

## Keys

Every key can be changed under `[keys]` in the
[configuration](configuration.md#key-bindings).

Most motions take a count first, such as `10j` or `42G`. With a tool in hand,
the digits pick a colour instead, so counts don't work then.

> [!TIP]
> Press <kbd>:</kbd> to see nearly every action with its keys, and type to filter them.

Some actions have more keys than shown here, such as the arrow keys,
<kbd>PageUp</kbd>, <kbd>PageDown</kbd>, <kbd>Home</kbd> and <kbd>End</kbd>.
[`src/default_config.toml`](https://github.com/araaha/yavcpdf/blob/main/src/default_config.toml)
lists them all.

### Moving around

| Keys | Action |
| --- | --- |
| <kbd>h</kbd> <kbd>j</kbd> <kbd>k</kbd> <kbd>l</kbd> | Scroll |
| <kbd>Ctrl</kbd>+<kbd>D</kbd> / <kbd>Ctrl</kbd>+<kbd>U</kbd> | Scroll half a screen down / up |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> / <kbd>Ctrl</kbd>+<kbd>B</kbd>, <kbd>Space</kbd> / <kbd>Shift</kbd>+<kbd>Space</kbd> | Scroll a screen down / up |
| <kbd>J</kbd> / <kbd>K</kbd> | Next / previous page |
| <kbd>g</kbd> <kbd>g</kbd> / <kbd>G</kbd> | First page / end; `NG` goes to page N |
| <kbd>0</kbd>, <kbd>^</kbd> / <kbd>$</kbd> / <kbd>z</kbd> <kbd>z</kbd> | Left edge / right edge / centre |
| <kbd>=</kbd>, <kbd>+</kbd> / <kbd>-</kbd> | Zoom in / out |
| <kbd>W</kbd> / <kbd>H</kbd> | Fit width / fit height |
| <kbd>Tab</kbd> | [Table of contents](features.md#table-of-contents): <kbd>j</kbd> <kbd>k</kbd> move, <kbd>/</kbd> filters, <kbd>Enter</kbd> or a click goes, <kbd>Tab</kbd> closes |
| <kbd>Alt</kbd>+<kbd>O</kbd> / <kbd>Alt</kbd>+<kbd>I</kbd> | Jump back / forward; the last 100 places are kept per document |
| <kbd>Ctrl</kbd>+<kbd>6</kbd> (<kbd>Ctrl</kbd>+<kbd>^</kbd>) | Switch to the [previous document](features.md#opening-files), and back |

### Searching

| Keys | Action |
| --- | --- |
| <kbd>/</kbd> / <kbd>?</kbd> | Search forward / backward |
| <kbd>n</kbd> / <kbd>N</kbd> | Next / previous match |
| <kbd>s</kbd> <kbd>s</kbd> / <kbd>s</kbd> <kbd>g</kbd> / <kbd>s</kbd> <kbd>w</kbd> / <kbd>s</kbd> <kbd>a</kbd> | Search the selected text on Google Scholar / Google / Wikipedia / arXiv ([configurable](configuration.md#searching-the-web)) |

Spaces count. `on ` with a space after it finds the word "on" but not "once",
and ` on` with a space before it finds words that start with "on".
Two spaces only match two or more. Many PDFs leave a gap between words instead of
storing spaces, and a gap counts as one space however wide it is.

### Marks, bookmarks and portals

| Keys | Action |
| --- | --- |
| <kbd>m</kbd> and a key | Set a mark |
| <kbd>'</kbd> or <kbd>`</kbd> and a key | Go to a mark |
| <kbd>'</kbd> <kbd>'</kbd> | Jump back |
| <kbd>M</kbd> | Name a bookmark here |
| <kbd>g</kbd> <kbd>b</kbd> | List the bookmarks (see below) |
| <kbd>p</kbd> / <kbd>g</kbd> <kbd>p</kbd> / <kbd>d</kbd> <kbd>p</kbd> / <kbd>e</kbd> <kbd>p</kbd> | Make, go to (or back from), delete or edit a [portal](features.md#portals), from either end |
| <kbd>F12</kbd> | Show or hide the portal window |

In the bookmark list, <kbd>j</kbd> <kbd>k</kbd> move, <kbd>Enter</kbd>,
<kbd>l</kbd> or a click jumps (<kbd>Alt</kbd>+<kbd>O</kbd> comes back),
<kbd>/</kbd> filters, and <kbd>d</kbd> or <kbd>Delete</kbd> deletes.
<kbd>Esc</kbd> clears the filter, then closes; <kbd>q</kbd> closes.

### Hints, references and links

| Keys | Action |
| --- | --- |
| <kbd>f</kbd> | Select text by [hint](features.md#hints) |
| <kbd>y</kbd> | Copy the selection, with its lines joined and hyphenation undone (`view.copy_reflow = false` keeps the lines) |
| <kbd>.</kbd> | [Repeat](features.md#repeat) the last highlight, underline, strike-through or copy, on a word picked by hint if nothing is selected |
| <kbd>F</kbd> | Follow a link by hint; your notes and the PDF's comments are among the hints |
| <kbd>g</kbd> <kbd>d</kbd>, <kbd>Ctrl</kbd>+<kbd>]</kbd>, middle click | [Smart jump](features.md#smart-jump) |
| <kbd>g</kbd> <kbd>o</kbd>, <kbd>Alt</kbd>+<kbd>C</kbd>, right click | [Overview](features.md#overview) |
| <kbd>g</kbd> <kbd>r</kbd> | [Show what refers to](features.md#where-is-this-referred-to) something on the page; <kbd>n</kbd> / <kbd>N</kbd> step through |
| <kbd>i</kbd> | Fill in a [form field](features.md#forms), press a button, or sign a signature field |

### Visual mode

<kbd>v</kbd> and <kbd>V</kbd> start [visual mode](features.md#visual-mode), by
character or by line. These keys work only inside it, and are set under
`[keys.visual]`.

| Keys | Action |
| --- | --- |
| <kbd>h</kbd> <kbd>l</kbd> / <kbd>j</kbd> <kbd>k</kbd> (or the arrows) | One character along the reading order / one line up or down in the lane, on to the next lane or page at its end |
| <kbd>w</kbd> / <kbd>b</kbd> / <kbd>e</kbd> / <kbd>g</kbd> <kbd>e</kbd> | Next word / start of word / end of word / end of the word before; take a count, e.g. <kbd>3</kbd> <kbd>w</kbd> |
| <kbd>0</kbd>, <kbd>^</kbd> / <kbd>$</kbd> | First / last glyph of the line the caret is on |
| <kbd>}</kbd> / <kbd>{</kbd> | End / start of the paragraph, then of the next / previous one; take a count |
| <kbd>)</kbd> / <kbd>(</kbd> | End / start of the sentence, then of the next / previous one; take a count |
| <kbd>i</kbd> <kbd>p</kbd> / <kbd>i</kbd> <kbd>s</kbd> | Select the whole [paragraph / sentence](features.md#visual-mode); again for one more, or <kbd>2</kbd> <kbd>i</kbd> <kbd>p</kbd> for two |
| <kbd>i</kbd> <kbd>(</kbd> or <kbd>i</kbd> <kbd>)</kbd> | Select the text inside the brackets around the caret |
| <kbd>i</kbd> <kbd>[</kbd> or <kbd>i</kbd> <kbd>]</kbd> | Select the text inside the square brackets around the caret |
| <kbd>i</kbd> <kbd>"</kbd> | Select the text inside the double quotes around the caret |
| <kbd>a</kbd> <kbd>(</kbd> or <kbd>a</kbd> <kbd>)</kbd> | Select the brackets around the caret and the text inside them |
| <kbd>a</kbd> <kbd>[</kbd> or <kbd>a</kbd> <kbd>]</kbd> | Select the square brackets around the caret and the text inside them |
| <kbd>a</kbd> <kbd>"</kbd> | Select the double quotes around the caret and the text inside them |
| <kbd>f</kbd> | Move the caret to a word by hint |
| <kbd>o</kbd> | Move the caret to the other end |
| <kbd>H</kbd> / <kbd>U</kbd> / <kbd>S</kbd> | Highlight / underline / strike through, and leave |
| <kbd>C</kbd> | [Comment](features.md#comments) on the selection, and leave |
| <kbd>y</kbd> | Copy and leave |
| <kbd>Y</kbd> | Copy an [image](features.md#copying-an-image) of the box round the selection, and leave |
| <kbd>D</kbd> | Save that image as a PNG file in `view.image_dir`, and leave |
| <kbd>.</kbd> | [Repeat](features.md#repeat) the last highlight, underline, strike-through or copy on the selection |
| <kbd>v</kbd> / <kbd>V</kbd> | Switch to character-wise (stream) / line-wise (whole lines inside the lane), or leave if already in it |
| <kbd>Esc</kbd>, <kbd>Ctrl</kbd>+<kbd>C</kbd> | Leave and clear the selection |

### Visual block

<kbd>Ctrl</kbd>+<kbd>Q</kbd> marks a box on the current page and copies the
text inside it. One hint label from the grid of the place keys picks where it
starts; you then stretch it with the keys below. They work only while the box
is marked, and are set under `[keys.block]`. A count in front repeats a move,
as in visual mode (<kbd>3</kbd><kbd>w</kbd>,
<kbd>1</kbd><kbd>0</kbd><kbd>j</kbd>).

| Keys | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>Q</kbd> | Show the grid and pick a label where the box starts ([Visual block](features.md#visual-block)) |
| <kbd>h</kbd> <kbd>l</kbd> / <kbd>j</kbd> <kbd>k</kbd> (or the arrows) | Glide the active corner left or right / down or up while held, at `hints.block_speed`; with a count, move it that many steps of `hints.block_step` page points |
| Hold <kbd>s</kbd> with them | Glide slower, at `hints.block_slow_speed` |
| <kbd>w</kbd> / <kbd>b</kbd> | Move the active corner right / left by `hints.block_jump` page points |
| <kbd>Ctrl</kbd>+<kbd>D</kbd> / <kbd>Ctrl</kbd>+<kbd>U</kbd> | Move the active corner down / up by `hints.block_jump` page points |
| <kbd>e</kbd> | Move the active corner right by half of `hints.block_jump` |
| <kbd>0</kbd> or <kbd>^</kbd> / <kbd>$</kbd> | Move the active corner to the left / right edge of the page as shown (a lone <kbd>0</kbd>; after a digit it is part of the count) |
| <kbd>o</kbd> | Make the other corner the active one |
| <kbd>y</kbd> | Copy the text inside the box, as lines, and leave |
| <kbd>Y</kbd> | Copy an [image](features.md#copying-an-image) of the box, and leave |
| <kbd>D</kbd> | Save that image as a PNG file in `view.image_dir`, and leave |
| <kbd>p</kbd> | Make the box the end of the [portal](features.md#portals) being made, and leave; with none started, start one at the box |
| <kbd>Esc</kbd>, <kbd>Ctrl</kbd>+<kbd>C</kbd> | Leave, including while picking from the grid |

### Annotating

| Keys | Action |
| --- | --- |
| <kbd>t</kbd> <kbd>h</kbd> / <kbd>t</kbd> <kbd>u</kbd> / <kbd>t</kbd> <kbd>s</kbd> | Highlight / underline / strike-through tool |
| <kbd>t</kbd> <kbd>d</kbd> / <kbd>t</kbd> <kbd>e</kbd> / <kbd>t</kbd> <kbd>n</kbd> | Draw / erase / sticky note tool |
| <kbd>t</kbd> <kbd>f</kbd> | Fill & sign tool |
| <kbd>t</kbd> <kbd>T</kbd> / <kbd>D</kbd> / <kbd>C</kbd> / <kbd>X</kbd> / <kbd>O</kbd> / <kbd>L</kbd> / <kbd>S</kbd> | Fill & sign: text, date, check, cross, dot, line, signature |
| <kbd>t</kbd> <kbd>t</kbd> | Show or hide the hotbar; the tool stays in hand |
| <kbd>1</kbd>–<kbd>5</kbd>, <kbd>[</kbd> <kbd>]</kbd> | With a tool: colour; thinner / thicker (fill & sign: smaller / larger, up to what fits the page) |
| <kbd>g</kbd> <kbd>h</kbd> / <kbd>g</kbd> <kbd>u</kbd> / <kbd>g</kbd> <kbd>s</kbd> | Highlight / underline / strike through the selection, without a tool |
| <kbd>g</kbd> <kbd>c</kbd> | [Comment](features.md#comments) on the selection: on the mark under it, else on a new highlight |
| <kbd>a</kbd> <kbd>n</kbd> / <kbd>t</kbd> / <kbd>d</kbd> / <kbd>c</kbd> / <kbd>x</kbd> / <kbd>o</kbd> / <kbd>l</kbd> / <kbd>s</kbd> | [Place](features.md#fill--sign) a note, text, date, check, cross, dot, line or signature from the keyboard |
| <kbd>g</kbd> <kbd>a</kbd> | [List your annotations](features.md#the-list) |
| <kbd>e</kbd> <kbd>a</kbd> | [Edit an annotation](features.md#editing-annotations) by hint |
| <kbd>d</kbd> <kbd>a</kbd> | Delete an annotation by hint |
| <kbd>u</kbd> / <kbd>Ctrl</kbd>+<kbd>R</kbd> | Undo / redo; the last 100 steps are kept per document (`undo_history`) |
| <kbd>P</kbd> <kbd>p</kbd> / <kbd>P</kbd> <kbd>u</kbd> | Write a copy [with a password](features.md#protecting-a-copy-with-a-password), or without one |

### View

| Keys | Action |
| --- | --- |
| <kbd>T</kbd> / <kbd>S</kbd> | Next [theme](configuration.md#themes) / swap between the two in `theme_pair` |
| <kbd>></kbd> / <kbd><</kbd> | Rotate the pages clockwise / counter-clockwise; kept per document |
| <kbd>D</kbd> / <kbd>g</kbd> <kbd>D</kbd> | Pages side by side / with the first page alone, like a book; kept per document |
| <kbd>g</kbd> <kbd>l</kbd> / <kbd>g</kbd> <kbd>i</kbd> | Tint the links / the form fields |
| <kbd>Ctrl</kbd>+<kbd>S</kbd> / <kbd>Alt</kbd>+<kbd>F</kbd> | Show or hide the status line / fullscreen |
| (no key) | `toggle_recolor`: recolour the pages in the theme's colours, or not; also `:recolor` |
| <kbd>F5</kbd> | [Presentation mode](features.md#presentation-mode) |

### Everything else

| Keys | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>T</kbd> | Open a file with the file chooser |
| <kbd>R</kbd> | Reload |
| <kbd>:</kbd> | Command menu |
| <kbd>q</kbd>, <kbd>Z</kbd> <kbd>Q</kbd>, <kbd>Z</kbd> <kbd>Z</kbd>, <kbd>Ctrl</kbd>+<kbd>W</kbd> | Quit |
| <kbd>Esc</kbd>, <kbd>Ctrl</kbd>+<kbd>C</kbd> | Cancel (see below) |

<kbd>Esc</kbd> closes whatever is open: a bar, hints, the contents or a panel.
With nothing open, it takes back the last thing you started: typed keys, the
overview, a jump, a portal, the selection, a tool or a search. Its action is
called `cancel`.

## Commands and the `:` menu

<kbd>:</kbd> opens a menu of every command and nearly every action, each with
its keys on the right. Type to filter it.

> [!TIP]
> Letters in order are enough: `tgl` finds `toggle_links`. Press <kbd>Tab</kbd>
> to choose it, then <kbd>Enter</kbd> to run it.

### Commands

**Moving and opening**

| Command | Action |
| --- | --- |
| `:N` | Go to page N |
| `:label LABEL` | Go to the next page printed with that label, such as `xii` or `A-3`. With no label, show this page's label |
| `:offset N` | Label the pages from N pages before page 1: the first N are `i`, `ii`, `iii`..., the next is `1`. Kept for the document; `:offset 0` goes back to the PDF's own labels. With no number, show the offset |
| `:e FILE`, `:edit FILE`, `:open [FILE]` | Open a file; `:open` alone shows the file chooser |
| `:recent` | List the recent files |
| `:reload` | Reload the document |
| `:toc` | Open the table of contents |

**Marks and bookmarks**

| Command | Action |
| --- | --- |
| `:marks` | List the marks, and count the bookmarks |
| `:bookmark NAME`, `:bm NAME` | Bookmark this place; an existing name moves here |
| `:bookmarks` | List the bookmarks, as <kbd>g</kbd> <kbd>b</kbd> does |

**View**

| Command | Action |
| --- | --- |
| `:zoom PERCENT` | Set the zoom |
| `:theme NAME` | Switch theme; an unknown name lists them |
| `:swap-theme` | Swap between the two themes in `theme_pair` |
| `:recolor [on\|off]` | Recolour the pages in the theme's colours, or not; not saved |
| `:rotate [90\|180\|270\|0\|cw\|ccw]` | Rotate the pages; alone, a quarter turn clockwise. The PDF itself is never changed |
| `:twopage [on\|off]` | Show pages in pairs, or one at a time |
| `:cover [on\|off]` | In pairs, keep the first page alone, like a book cover |
| `:hotbar` | Show or hide the hotbar |
| `:noh`, `:nohlsearch` | Clear the search highlight |
| `:present` | Start or leave presentation mode |

**Annotations, forms and copies**

| Command | Action |
| --- | --- |
| `:annotations` | List your annotations, as <kbd>g</kbd> <kbd>a</kbd> does |
| `:sign` | Draw a new signature |
| `:clearform` | Clear everything filled into the form (undo brings it back) |
| `:print [PAGES]` | [Print](features.md#printing) with your annotations and form values |
| `:print! [PAGES]` | Print the file without your annotations and form values |
| `:export [FILE]` | Write a copy with your annotations and form values |
| `:export-notes [FILE]` | Write your highlights and notes to a Markdown file |
| `:protect [FILE]` | Write a copy with a password |
| `:unprotect [FILE]` | Write a copy without its password |

Add `!` (`:export!`, `:protect!`, …) to replace an existing file. See
[Exporting](features.md#exporting-annotations-and-forms) and
[Protecting a copy](features.md#protecting-a-copy-with-a-password).

**Information and quitting**

| Command | Action |
| --- | --- |
| `:info` | Show the document's properties (see below) |
| `:messages` | Show this session's [messages](features.md#messages) |
| `:w`, `:write` | Save your position, marks, bookmarks, history, portals and annotations now |
| `:q`, `:quit`, `:q!`, `:wq`, `:x` | Quit |

Any action can also be run by name, such as `:zoom_in`, and `:zoom_in 3` gives
it a count.

### The `:info` panel

`:info` shows the file and its size, the page count, the current page's size
(with its paper name, such as A4, when it's close to one), the PDF version, the
title, author, subject, keywords, creator, producer and dates. It also says
whether the PDF is encrypted, and has a form, an outline, digital signatures or
tags. Empty rows are left out.

- <kbd>j</kbd> <kbd>k</kbd>, the arrows, or <kbd>Ctrl</kbd>+<kbd>N</kbd>
  <kbd>Ctrl</kbd>+<kbd>P</kbd> move the highlight. <kbd>g</kbd> and
  <kbd>G</kbd> go to the first and last row.
- <kbd>y</kbd> copies the highlighted value in full and keeps the panel open.
- <kbd>Esc</kbd>, <kbd>Ctrl</kbd>+<kbd>C</kbd>, <kbd>q</kbd> or a click outside
  closes it.

`:messages` works the same way, with the time as each row's name.

### Using the menu

- **Choosing.** <kbd>Up</kbd> <kbd>Down</kbd>, <kbd>Ctrl</kbd>+<kbd>N</kbd>
  <kbd>Ctrl</kbd>+<kbd>P</kbd> and <kbd>Tab</kbd> <kbd>Shift</kbd>+<kbd>Tab</kbd>
  choose an entry and put it in the field, so the field always shows what
  <kbd>Enter</kbd> will run. A click on an entry runs it.
- **Paging.** <kbd>Ctrl</kbd>+<kbd>D</kbd> and <kbd>Ctrl</kbd>+<kbd>U</kbd> (or
  <kbd>PageDown</kbd> and <kbd>PageUp</kbd>) move by half a page of entries.
- **What runs.** <kbd>Enter</kbd> runs the highlighted entry, or what you typed
  if nothing is highlighted.
- **Automatic choice.** When what you typed matches only one command, it's
  highlighted for you. Commands that quit, print, export or protect, and the
  `delete_*` actions, are never picked this way: type them in full.
- **Arguments.** After a command and a space, the menu lists its arguments:
  theme names, folders and PDFs for `:e` and `:open`, and files for `:export`.
  <kbd>Tab</kbd> completes what they have in common. Choosing a folder goes
  into it.
- **Count.** When not everything fits, a count such as `3/85` shows.

The menu's own keys (the arrows, <kbd>Ctrl</kbd>+<kbd>N</kbd>,
<kbd>Ctrl</kbd>+<kbd>P</kbd>, <kbd>Tab</kbd>, <kbd>Ctrl</kbd>+<kbd>D</kbd>,
<kbd>Ctrl</kbd>+<kbd>U</kbd>, <kbd>PageDown</kbd>, <kbd>PageUp</kbd>) can't be
rebound.

## Editing text

Wherever you type (the <kbd>/</kbd>, <kbd>?</kbd> and <kbd>:</kbd> bars, notes,
filters and the password field), these keys edit the text:

| Keys | Action |
| --- | --- |
| <kbd>←</kbd> <kbd>→</kbd> | Move the cursor |
| <kbd>Ctrl</kbd>+<kbd>←</kbd> <kbd>Ctrl</kbd>+<kbd>→</kbd>, <kbd>Alt</kbd>+<kbd>B</kbd> <kbd>Alt</kbd>+<kbd>F</kbd> | Move by word |
| <kbd>Home</kbd> <kbd>End</kbd>, <kbd>Ctrl</kbd>+<kbd>A</kbd> <kbd>Ctrl</kbd>+<kbd>E</kbd> | Move to the start / end |
| <kbd>Ctrl</kbd>+<kbd>Backspace</kbd>, <kbd>Ctrl</kbd>+<kbd>Delete</kbd> | Erase a word back / forward |
| <kbd>Ctrl</kbd>+<kbd>W</kbd> | Erase back to the last space |
| <kbd>Ctrl</kbd>+<kbd>U</kbd> / <kbd>Ctrl</kbd>+<kbd>K</kbd> | Erase to the start / end |
| <kbd>Ctrl</kbd>+<kbd>Z</kbd> | Clear the [password](features.md#password-protected-pdfs) field |
| <kbd>Ctrl</kbd>+<kbd>P</kbd> / <kbd>Ctrl</kbd>+<kbd>N</kbd> | In the search bars, recall an older / newer search |

They can be rebound under `[keys.edit]`.

**Search history.** Your last 100 searches are remembered, without repeats.
<kbd>Ctrl</kbd>+<kbd>P</kbd> steps back through them and
<kbd>Ctrl</kbd>+<kbd>N</kbd> forward. As in Vim, if you've typed something
first, only searches that start with it are shown.
