# Features

Part of the [yavcpdf](README.md) documentation.

## Presentation mode

Press <kbd>F5</kbd> (or type `:present`) to present. The window goes
fullscreen and shows one page at a time, fit to the screen, with nothing else
around it.

The document's own annotations still show: highlights, ink, notes, fill & sign
items and signatures. Tints, links, search matches and the portal window don't.

It starts on the page in the middle of your view. The next two pages and the
previous one are rendered ahead of time, so turning a page is instant.

| Keys | Action |
| --- | --- |
| <kbd>J</kbd>, <kbd>j</kbd>, <kbd>l</kbd>, <kbd>Space</kbd>, <kbd>PageDown</kbd>, <kbd>Down</kbd>, <kbd>Right</kbd>, left click, wheel down | Next page |
| <kbd>K</kbd>, <kbd>k</kbd>, <kbd>h</kbd>, <kbd>Shift</kbd>+<kbd>Space</kbd>, <kbd>Backspace</kbd>, <kbd>PageUp</kbd>, <kbd>Up</kbd>, <kbd>Left</kbd>, wheel up | Previous page |
| <kbd>g</kbd> <kbd>g</kbd>, <kbd>Home</kbd> / <kbd>G</kbd>, <kbd>End</kbd> | First / last page |
| `N` <kbd>G</kbd>, `N` <kbd>Enter</kbd> | Page N |
| <kbd>t</kbd> / <kbd>r</kbd> | Show or hide the timer / restart it |
| <kbd>Esc</kbd>, <kbd>Ctrl</kbd>+<kbd>C</kbd>, <kbd>q</kbd>, <kbd>F5</kbd> | Leave (<kbd>Esc</kbd> and <kbd>Ctrl</kbd>+<kbd>C</kbd> first drop a count or a typed <kbd>g</kbd>) |

The wheel turns one page per notch, or per flick on a trackpad. Every other key
does nothing, including <kbd>:</kbd>, <kbd>Ctrl</kbd>+<kbd>W</kbd> and
<kbd>Z</kbd><kbd>Z</kbd>. The page re-fits when you resize the window.

The timer sits in a corner and counts from the start of the presentation, as
`mm:ss` (or `h:mm:ss` after an hour). Set `presentation.timer = true` to show it
from the start.

When you leave, everything comes back as it was: fullscreen, the status bar,
the hotbar, your tool and the zoom. You land at the top of the last page shown,
or back where you were if you never left the first page. The whole presentation
adds at most one entry to the jump history.

On the blank page, presentation mode just says "no document open".

## Visual mode

Visual mode selects text from the keyboard. <kbd>v</kbd> selects by character,
<kbd>V</kbd> by line.

If something is already selected (with <kbd>f</kbd> or the mouse), visual mode
starts from it, with the caret at its end; <kbd>V</kbd> grows it to whole lines.
Otherwise, hints appear on the words (one per line for <kbd>V</kbd>) and the one
you pick becomes the selection.

**Moving.** The motions work as in Vim and take a count, such as
<kbd>3</kbd> <kbd>w</kbd>. The caret moves in reading order: down one column,
then the next, then on to the next page.

- <kbd>h</kbd>, <kbd>l</kbd>, <kbd>w</kbd>, <kbd>b</kbd>, <kbd>e</kbd> and
  <kbd>g</kbd> <kbd>e</kbd> carry on past the end of a line, a column or a page.
- <kbd>0</kbd> and <kbd>$</kbd> go to the start and end of the line.
- <kbd>j</kbd> and <kbd>k</kbd> stay in their column until it runs out, then go
  on to the next or previous one. <kbd>k</kbd> right after <kbd>j</kbd> takes
  you back to the character you started from.

The view scrolls to keep the caret in sight; `view.follow_centred` keeps it
vertically centred. The full list of motions is in [Keys](keys.md#keys).

- <kbd>}</kbd> and <kbd>{</kbd> go to the end and start of the paragraph. Press
  again for the next or previous one.
- <kbd>)</kbd> and <kbd>(</kbd> do the same for sentences.

**Selecting whole pieces.** These keys work like Vim's text objects.

- <kbd>i</kbd> <kbd>p</kbd> selects the whole paragraph, and <kbd>i</kbd>
  <kbd>s</kbd> the whole sentence.
  - A selection that touches several of them grows to take each one in full.
  - Press again to add one more, on the side the caret is on.
  - A count takes several, such as <kbd>2</kbd> <kbd>i</kbd> <kbd>p</kbd>.
- <kbd>i</kbd> <kbd>(</kbd>, <kbd>i</kbd> <kbd>[</kbd> and <kbd>i</kbd>
  <kbd>"</kbd> select the text inside the brackets, square brackets or double
  quotes around the caret.
  - With <kbd>a</kbd> in place of <kbd>i</kbd>, such as <kbd>a</kbd>
    <kbd>(</kbd>, the brackets or quotes are selected too. No space beside them
    is.
  - <kbd>a</kbd> <kbd>(</kbd> right after <kbd>i</kbd> <kbd>(</kbd> adds the
    brackets of the same pair, and <kbd>i</kbd> <kbd>(</kbd> right after
    <kbd>a</kbd> <kbd>(</kbd> takes them off. The other keys work the same way.
  - Press again, or type a count, to go one pair further out. If what you have
    selected is already all that is inside a pair, the first press goes further
    out too. The caret alone does not count, so <kbd>i</kbd> <kbd>[</kbd> on the
    1 of [1] selects the 1.
  - <kbd>V</kbd> selection turns into selection by character.
  - If there is no such pair, the status bar says so.

**What gets selected.** Everything between the two ends, in reading order. This
is the same with the mouse, <kbd>f</kbd> or visual mode, and it doesn't matter
which end you started from. <kbd>o</kbd> moves the caret to the other end.

With <kbd>V</kbd>, both ends stretch to whole lines. A line stops at the edge of
its column, so you don't pick up text from the column beside it.

**What gets copied.** The number of characters in the status bar is what
<kbd>y</kbd> copies.

- Running text is joined into paragraphs, unless you turn off
  `view.copy_reflow`. The line breaks are then kept, with a blank line between
  columns.
- A table copies one row per line, with a tab between cells.
- A stacked fraction copies on one line, such as `λµr/(µ2r+µ2i)`. This works
  when the PDF draws the fraction's line and you've selected some of both the
  top and the bottom.

**Saved highlights.** If the PDF's text changes under a highlight, the highlight
stays where it was drawn, but you can't adjust its ends with the keys any more.

**Jumping by hint.** <kbd>f</kbd> puts hints on the words in view. Pick one and
the caret moves there while the other end stays put, so the selection grows or
shrinks to include that word. <kbd>Esc</kbd> during the hints goes back to
visual mode as it was.

**Finishing.**

- <kbd>y</kbd> copies the selection and leaves.
- <kbd>Y</kbd> copies an [image](#copying-an-image) of the box round the selection and leaves.
- <kbd>D</kbd> saves that image as a file and leaves.
- <kbd>H</kbd>, <kbd>U</kbd> and <kbd>S</kbd> highlight, underline or strike
  through the selection in the current hotbar colour, and leave.
- <kbd>C</kbd> writes a [comment](#comments) on the selection, and leaves.
- The [web search keys](configuration.md#searching-the-web) search the selection
  and stay in visual mode.
- <kbd>Esc</kbd> or <kbd>Ctrl</kbd>+<kbd>C</kbd> leaves and clears the selection.

Only the visual-mode keys work while you're in it; any other key is ignored,
with a note in the status bar. They live under `[keys.visual]`, so they can
reuse keys that mean something else in normal mode.

The status bar shows `VISUAL` or `VISUAL LINE`. The caret is a bar by default,
so you can spot it without relying on colour. `view.caret` changes its shape
([Configuration](configuration.md)) and the theme's `caret` its colour
([Themes](configuration.md#themes)). To see how many characters are selected,
add the `{selection}` field to the status bar.

A few limits:

- Vertical and turned text is read column by column from left to right, so
  the columns of vertical Japanese come out in the opposite order.
- A figure set into a paragraph is read as a column of its own.
- A short caption or margin note, or one very close to the main text, can get
  mixed in with the lines beside it.
- Only the keys that move the caret, text objects and web searches can have
  multi-key bindings here. Another multi-key binding (such as `yy`) does nothing.
- A web search whose keys start with a visual-mode key can't be used here. Nor
  can one with the same keys as a text object or a motion, such as `ip` or `ge`,
  or keys that start one, such as `i`, `a` or `g`.
- Paragraphs and sentences are a guess from how the page looks. A displayed
  equation or a stacked fraction can split one.
- A paragraph stops at the end of its page.
- Brackets and quotes are only looked for inside the caret's paragraph.
- Quotes means double quotes, not single ones.

### Repeat

<kbd>.</kbd> does your last highlight, underline, strike-through or copy again.

- With nothing selected, pick a word from the hints. If you made the last
  selection with a text object, it is used again from that word, with the same
  count. After <kbd>i</kbd> <kbd>s</kbd> <kbd>H</kbd>, <kbd>.</kbd> highlights
  the sentence you pick. Otherwise only the word is taken.
- With text selected, it acts on that selection.
- Marks take the current hotbar colour, and <kbd>u</kbd> undoes one repeat.

The text object counts only if it was the last thing to change the selection.
Pressing it again adds up, so <kbd>i</kbd> <kbd>p</kbd> <kbd>i</kbd>
<kbd>p</kbd> repeats as <kbd>2</kbd> <kbd>i</kbd> <kbd>p</kbd>.

Comments, deleting, images and marks made with the <kbd>t</kbd> tools are not
repeated. What can be repeated is forgotten when you quit.

## Visual block

<kbd>Ctrl</kbd>+<kbd>Q</kbd> copies the text inside a box you mark on the
page. It's handy when a selection would take in too much, such as a whole column.

A grid of labelled cells appears over the page. Type a label to start the box
at the centre of that label. It has no size yet: move the active corner to
stretch it.

The grid covers only what's on screen. To reach further, zoom out first, or move
the corner afterwards with the keys below. `hints.grid_size` sets the size of the
cells.

The active corner is the larger, filled square, and the status bar says which
of the two it is. Zooming and scrolling don't move the box. It stays on one
page, even in two-page view, and goes away if you rotate the pages, change the
page layout or reload.

- Hold <kbd>h</kbd>, <kbd>j</kbd>, <kbd>k</kbd>, <kbd>l</kbd> or an arrow to
  glide the active corner. Hold two to go diagonally, and <kbd>s</kbd> as well to
  go slower.
- <kbd>w</kbd> and <kbd>b</kbd> move it right and left by `hints.block_jump`
  page points (40 by default). <kbd>e</kbd> moves it right by half of that.
- <kbd>Ctrl</kbd>+<kbd>D</kbd> and <kbd>Ctrl</kbd>+<kbd>U</kbd> move it down and
  up by `hints.block_jump`.
- <kbd>0</kbd> or <kbd>^</kbd> and <kbd>$</kbd> move it to the left and right
  edge of the page as you see it, whatever the rotation. The height stays.
- A count in front repeats a move: <kbd>3</kbd><kbd>w</kbd>,
  <kbd>1</kbd><kbd>0</kbd><kbd>j</kbd>. A <kbd>0</kbd> after a digit is part of
  the count.
- <kbd>o</kbd> switches to the other corner.
- <kbd>y</kbd> copies the text and leaves. If there's no text in the box, or the
  page's text isn't loaded yet, the status bar says so and the box stays.
- <kbd>Y</kbd> copies an [image](#copying-an-image) of the box and leaves. It
  works on scanned pages too, but the box needs some size first.
- <kbd>D</kbd> saves that image as a file and leaves.
- <kbd>p</kbd> ends the [portal](#portals) being made on the box, or starts
  one there, and leaves.
- <kbd>Esc</kbd> or <kbd>Ctrl</kbd>+<kbd>C</kbd> cancels.

You can't highlight a block; those keys just say so.

**Speed.** The corner glides at `hints.block_speed`, 200 page points per second
by default, and at `hints.block_slow_speed` (25) while you hold <kbd>s</kbd>.

For an exact distance, type a count first: <kbd>3</kbd><kbd>l</kbd> moves it by
three steps of `hints.block_step` page points (4 by default). If you keep holding
the key, it then glides.

To move in steps only, set `block_speed = 0`. Each press is then one step, and
holding the key repeats it at your keyboard's repeat rate.

**What is copied.** Every character whose centre is inside the box. Line breaks,
indentation and hyphens stay as they are on the page, whatever
`view.copy_reflow` says. If the box spans two columns, they're copied one after
the other, not side by side.

The keys are under `[keys.block]` ([Configuration](configuration.md)).

## Copying an image

<kbd>Y</kbd> copies a picture to the clipboard, which is the easiest way to take
an equation, a figure or a table as it is. It works in
[visual block](#visual-block), and in [visual mode](#visual-mode) on the box round
the selection. A selection across pages can't be copied as an image.

**What's in it.** The page in the PDF's own colours, whatever your theme, and
turned the way you see it. The PDF's own annotations and the form values you've
filled in are included. Your highlights, underlines, drawings and notes aren't.

**Size.** `view.image_dpi` sets the resolution (600 by default). An image can
have up to 8 million pixels and 4096 on a side. A larger box gets a lower
resolution, and the status bar says which. A box under 2 points on a side is too
small to copy.

**If it's slow.** <kbd>Y</kbd> waits up to a second for the image, which is
nearly always enough. If it needs longer, the status bar tells you when it's
ready; press <kbd>Y</kbd> again to copy it. Changing the box, the selection, the
page, the rotation or the form in the meantime means starting over.

**Saving it.** <kbd>D</kbd> saves the same picture as a PNG file instead, in
the folder `view.image_dir` (`~/Downloads` by default; it is made if it's
missing). The file is named after the document, the page and a number, such as
`2201.11903-p5-1.png`. The page is its place in the file. The number is the next
free one, so no file is ever replaced. The status bar shows where it went.

One press is enough, even if the image takes a while: it is saved when it's
ready. Until then, these cancel it, and the status bar says so:

- moving the box or changing the selection
- rotating the page, or opening or reloading a document
- leaving the mode, with <kbd>Esc</kbd> or any other way

Pressing <kbd>Y</kbd> before it's ready copies the image instead of saving it.
Once the file is being written, it can't be cancelled. If you quit, yavcpdf
takes a few seconds at most to finish the save. If the save fails, the status
bar says why and the box stays.

A few limits:

- If a form is still being updated, <kbd>Y</kbd> and <kbd>D</kbd> say so. Press the key again.
- Fonts installed on your system aren't used. Text in a font the PDF doesn't
  embed, often Chinese or Korean, can be blank in the image even though you see
  it on screen.
- Only for <kbd>Y</kbd>: on Wayland the window must be focused.
- Only for <kbd>Y</kbd>: the status bar says the image was sent, but yavcpdf can't tell whether the
  clipboard took it. Some clipboards drop images over 16 MiB, which is rare.
- Only for <kbd>Y</kbd>: the image is gone when you quit, unless a clipboard manager keeps it.

## Hints

Hints put a short label on things so you can pick one by typing it. They only
cover what's on screen:

- If the top or bottom of the current page is cut off, every page showing gets
  hints. So when you're between two pages, both do.
- If you can see the current page from top to bottom, only that page gets hints,
  however far you zoom out. In two-page view, the page beside it gets them too.

The current page is the one whose number the status bar shows.

**Selecting words.** <kbd>f</kbd> labels every word. Type the label of the first
word, then the label of the last word, or press <kbd>Enter</kbd> to select just
the first. With the highlight, underline or strike-through tool in hand, the
text is marked straight away; otherwise <kbd>y</kbd> copies it.

**Following links.** <kbd>F</kbd> numbers every link, from 1. Type a number to
follow it. It's taken as soon as no longer number could match, and
<kbd>Enter</kbd> takes it at once (useful for 1 when there's also a 12).

A link to a spot in the document lands on the top of that spot's line of text.
The overview can go a little further, to the heading or caption the spot belongs
to. If the page's text isn't loaded yet, it uses the exact
spot the link gives.

The overview of a link to a figure, table, algorithm or listing marks its
caption instead, when the caption is on that page. See
[Overview](#overview).

A link on a citation like `[12]` lands on the start of that entry in the
bibliography, here and in the overview, even if the link's own spot is a little
off. This needs the entry to be on the page the link points to, and only one
line there to start with that number. It also works when the brackets are split
over two lines, as in `[12,` and `14]`.

Some books put the link for a chapter in the gap between "CHAPTER 1" and its title
on the contents page. The link then covers both lines.

Some PDFs have links that point to the wrong page. When a link's text names
a section, figure or table, like `[9.3]` or `Table 4`, and the page it points to
doesn't have it but another page does, the viewer goes to that page and says so
in the status bar. If the link's text has a title too, like `§1. Curves` on a
contents page, the other page must have that title with the number. Equations, citations and other references are not checked for
a wrong page.
Until the text of the whole document has been read, a link is followed as it is.
With `view.prefetch_text = false`, the whole text is read only on <kbd>g</kbd>
<kbd>r</kbd> or a smart jump, so links are followed as they are until then.

**How labels look.** Each label has two parts: the key to press next, in the
theme's `hint_key1` colours, and the keys after it, in `hint_key2`. As you type,
the next key takes the first colours.

**Label size.** Labels shrink as you zoom out, and also where words are packed
tightly, so that each label stays no taller than its word and no wider than the
gap to the next one. At the smallest size, crowded labels overlap.

The settings for this:

- `hints.font_size` is the size in points at 100% zoom, and the largest a label
  gets.
- `hints.min_font_size` (default 4) is the smallest a label ever gets.
- `hints.scale_factor` (default 1.0) multiplies the size after the fitting. Above
  1, labels can overlap nearby words.
- `hints.scale = false` keeps every label at `font_size` times `scale_factor`.

## Smart jump

<kbd>g</kbd> <kbd>d</kbd> labels the references on the page, whether or not the
PDF made them links. Pick one to go to what it names.

It knows references such as `Figure 3`, `Table 2`, `Section 3.1`,
`Theorem 1.2`, `Eq. (4)`, `(4)`, `[12]`, `Smith et al., 2020`, and `[3.2]` on
its own for a section. It finds the caption, heading, equation or bibliography
entry by reading the whole document's text. A theorem or the like is found with
its number first too, as in `1.2 Theorem.`

What comes after the comma in `[8, 7.6]` or `[73, §1.4]` is a place in the cited
work: item 7.6 of work 8, and section 1.4 of work 73. It gets no hint. Only the 8
and the 73 do, and they go to the bibliography.

`Section [3]`, `Figure [3]` and `Table [3]` can mean section, figure or table 3, or
work 3 in the bibliography. You get a hint for each: the one on the word goes to the
section, figure or table, and the one on the number goes to the bibliography.

A month and a year on their own, such as `May 2020`, are read as a date, not a
reference. Most copyright notices, such as `© Smith 2009` or `Made Up Press, LLC
2009`, get no hint either.

Most intervals and lists of values, such as `[0, 1]`, `[1, n]` and `[1, ∞]`, get
no hint. `[1, 2]` can be an interval or two citations. It is read as citations,
unless `∈` or the word "interval" comes right before it.

An equation is found by its number at the end of a line. The number must be on
a line of its own, or set clearly further apart than the line's other words. A
number written right after the equation, as close as a word space, is missed.

A bare number such as `(1)` is taken as an equation only if the document has an
equation with that number:

- A number after a colon or semicolon, as in "were: (1) … ; (2) …", is taken as
  a list item and gets no hint.
- Other bare numbers get a hint until the whole document has been read in the
  background. After that, only the numbers of real equations do.
- The reading starts when the document opens. With
  `view.prefetch_text = false`, it is read only when you follow a reference or
  press <kbd>g</kbd> <kbd>r</kbd>, so bare numbers keep their hints until then.

You land where `view.jump_position` says, the middle of the window by default.
<kbd>Alt</kbd>+<kbd>O</kbd> takes you back.

In a PDF whose table of contents was read from printed page numbers, a chapter or
section is found by those. `Section 2` is then the one in the chapter you are in,
and on the contents page it is the one on that line. This can go wrong where the
text means another chapter or another book, as in `Section 2 of Chapter IV`.

> [!NOTE]
> Smart jump makes a good guess, not a certain one. It misses a reference split
> over two lines, and a scanned document has no text to read.

### Where is this referred to?

<kbd>g</kbd> <kbd>r</kbd> works the other way round. It labels what the page
defines and that something elsewhere refers to: captions, numbered headings,
equation numbers and bibliography entries. References written on the page, such
as `see [3.5]`, are labelled too, so you can find the other places that cite the
same thing without going there first.

Pick one and every reference to it in the document is highlighted like a search
match, along with the thing itself: its caption, heading, equation number or
bibliography entry. The view goes to the first one after where you are.

- <kbd>n</kbd> and <kbd>N</kbd> step through them.
- The status line says `Figure 3: 2/5 places`, or
  `no references to Figure 3`.
- <kbd>Esc</kbd> or `:noh` clears them, as for a search.
- <kbd>Alt</kbd>+<kbd>O</kbd> takes you back.

The thing itself counts as one place, so you can step between it and the
references. It is the same place smart jump takes you to. This needs the text of
every page, so on a large document it may say `reading the text of the pages…`
first; <kbd>Esc</kbd> stops the wait. Reloading the document clears the highlights.

## Messages

`:messages` lists every status message of the session, with its time. Long
messages wrap, so you can read a config error in full. <kbd>y</kbd> copies the
highlighted one.

A message leaves the status bar after 6 seconds; the
[`timeout` setting](configuration.md#the-status-bar) changes that.

When the config has a problem, the status bar shows it on one line, such as
`unknown key "view.nice"`. A longer problem points you to `:messages`, and
several problems are shown as a count.

A message repeated in a row is listed once. With nothing logged yet, it says
`no messages yet`.

## Overview

The overview shows what a reference points to in a small window over the page,
so you can read a figure or a citation without losing your place. It finds the
same targets as smart jump.

Open it with <kbd>g</kbd> <kbd>o</kbd> and a hint, or a right click. The place
it points to is marked by a band over its text, and no wider than that text.

- A heading in larger type than the text is marked with all its lines. For a
  chapter, that includes both "Chapter 1" and the title under it.
- Other text is marked from the line the link points at to the line where the
  sentence ends, with any equations in between. That is a guess from the periods
  and the spacing. A mark never goes on to the next page.
- Only the first line is marked for a heading in type about as large as the text,
  an entry of a list of contents, or a sentence that is very long.
- A numbered equation is marked at its full height, without its number.
- A figure, table, algorithm or listing has its whole caption marked, when the
  caption is on that page, and <kbd>Enter</kbd> goes there.
- A theorem, lemma, definition or similar is marked up to the end of its first
  sentence.
- For a link on a number such as `2.17`, a heading or statement that starts with
  that number is marked, if it is near where the link points. If the link points
  at the foot of a page, that can be the top of the next page.
- A footnote is marked with all its lines on that page, when you open the link
  on its raised number or symbol.

For a citation such as `[12]`, the whole entry is marked, not just its first
line. An entry that continues in the next column or on the next page is marked
only up to where it breaks off. For a citation by author and year, such as
"Smith (2019)", often only the first line or two are marked.

Set `overview.mark = "box"` to get an outline around the text instead of a band.
The window moves sideways if needed to show what is marked.

Some links, often in a table of contents, name a page but no spot on it. The
overview then marks the heading on that page that reads like the link's text,
all of its lines if it wraps. If no heading clearly matches, it shows the top of
the page with no band. There is no band either when a link points
at blank space with no heading or caption next to it.

While the hints show, the pages they lead to are drawn in the background, so the
overview usually opens with its page ready. A right click gets no such head
start, so a scanned page can take a moment to appear.

While it's open:

- <kbd>j</kbd>, <kbd>k</kbd>, the half-page and screen keys, and the wheel over
  it scroll it.
- <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>PageDown</kbd> and
  <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>PageUp</kbd> step through other possible
  targets.
- <kbd>Enter</kbd> or a click on it goes there.
- <kbd>p</kbd> keeps it as a [portal](#portals) from where you are to the place
  Enter would go to, and closes it. If you started a portal with <kbd>p</kbd>,
  it ends there instead.
- <kbd>Esc</kbd>, <kbd>Ctrl</kbd>+<kbd>C</kbd> or a click beside it closes it.
- Any other key closes it and then does what it usually does, so <kbd>h</kbd>
  and <kbd>l</kbd> close it and scroll the page.

`[overview]` in the configuration sets its size, place and zoom, and how
it marks the place.

## Table of contents

<kbd>Tab</kbd> opens the table of contents, which comes from the PDF's
bookmarks. It opens with the entry you are in highlighted, in the middle.

- <kbd>j</kbd> / <kbd>k</kbd> move, and <kbd>/</kbd> filters by title.
- <kbd>Enter</kbd>, <kbd>l</kbd> or a click goes to the entry.
- The wheel scrolls the list.
- <kbd>Tab</kbd>, <kbd>q</kbd>, <kbd>Esc</kbd> or a click outside closes it.

A PDF without bookmarks gets one from its printed contents pages:

- If the entries there are links, as in a Google Docs export, it uses the links.
- If they are not, as in a scanned book, it uses the page numbers printed beside
  them. This needs text in the scan, a page headed "Contents", and headings that
  mostly read the same in the book as they do there. Some entries can still be a
  page or so off. Entries with a page number such as `vii` are left
  out. The table is ready once the whole document has been read.

A PDF with none of these has no table of contents.

## Annotations

Annotations are kept beside the PDF, never in it. See
[What is stored where](configuration.md#what-is-stored-where), and
[Exporting](#exporting-annotations-and-forms) to write them into a copy.

### Tools

Pick a tool from the hotbar:

| Keys | Tool |
| --- | --- |
| <kbd>t</kbd> <kbd>h</kbd> | Highlight: a translucent box over the text |
| <kbd>t</kbd> <kbd>u</kbd> | Underline |
| <kbd>t</kbd> <kbd>s</kbd> | Strike-through |
| <kbd>t</kbd> <kbd>d</kbd> | Draw |
| <kbd>t</kbd> <kbd>e</kbd> | Erase |
| <kbd>t</kbd> <kbd>n</kbd> | Sticky note |
| <kbd>t</kbd> <kbd>f</kbd> | Fill & sign |

Everything is drawn in the hotbar colour; the digits pick it.

You can also mark text you've already selected (with <kbd>f</kbd>, say) without
picking a tool: <kbd>g</kbd> <kbd>h</kbd> highlights it, <kbd>g</kbd>
<kbd>u</kbd> underlines it and <kbd>g</kbd> <kbd>s</kbd> strikes it through.

### Comments

A highlight, underline or strike-through can carry a comment, one line of text.
With text selected (in normal or [visual mode](#visual-mode)), <kbd>g</kbd>
<kbd>c</kbd> or <kbd>C</kbd> opens the `Comment:` bar. <kbd>Enter</kbd> keeps
the comment and <kbd>Esc</kbd> changes nothing.

- **Unmarked text** gets a new highlight in the hotbar colour. If you leave the
  comment empty, nothing is added. A selection over several pages gets a
  highlight on each, with the comment on the first; one undo takes it all back.
- **If any of it is already marked**, the comment goes on that mark instead. With
  several marks, it goes on the one covering most of the selection. The mark
  itself doesn't change, even if you selected more than it covers.
- **To change a comment**, do the same again, or [edit](#editing-annotations) the
  mark: click it, or press <kbd>e</kbd> <kbd>a</kbd>, then <kbd>Enter</kbd>.
  Clearing the text removes the comment and keeps the mark.

A mark with a comment gets an icon in the nearer margin, in the mark's colour.
The icon's bottom lines up with the bottom of the mark's first line; icons that
would overlap move down. `view.note_icon_size` sets their size, and that of
sticky notes.

**Reading comments.** Point at the icon or the mark to see the comment. Pointing
at the icon also outlines the mark. You can also pick a comment with
<kbd>F</kbd>, which keeps it shown until you click or press <kbd>Esc</kbd>. With
the sticky note tool in hand, every comment is shown.

**Using the icon.** Clicking it edits the mark, and the eraser on it erases the
mark. You can still start selecting text from on top of one.

### The list

<kbd>g</kbd> <kbd>a</kbd> (or `:annotations`) lists every annotation in
document order. Each row shows the page, the colour, the kind and the text,
with the comment of a highlight, underline or strike-through after it.

- <kbd>/</kbd> filters by text and comment.
- <kbd>Enter</kbd>, <kbd>l</kbd> or a click jumps there.
- <kbd>d</kbd> or <kbd>Delete</kbd> deletes the highlighted one, and
  <kbd>u</kbd> brings it back.
- <kbd>e</kbd> edits it.

Undo and redo carry on after you reopen the document: the last 100 steps are
kept (`undo_history`).

### Sticky notes

With <kbd>t</kbd> <kbd>n</kbd>, click a place and type the note. Its text shows
when the pointer is over it, and all notes show while the tool is in hand. Click
a note to edit it.

Notes also appear among the <kbd>F</kbd> link hints. Picking one keeps its text
shown until you press <kbd>Esc</kbd> or click elsewhere.

### Notes in the PDF

Comments the PDF already has (sticky notes, free text and other markup with
text) show their author and text when the pointer is over them. They're
read-only. Click one, or pick it with <kbd>F</kbd>, to keep it shown.

Replies show in the popup of the note they answer. These comments are never
saved or exported again. Their popups are hidden while the draw, erase, note or
fill tool is in hand.

### Fill & sign

Pick an item, then click where it goes. Or press <kbd>f</kbd> and pick a word to
put the item just after it. To move an item, undo it and place it again, or
[edit it](#editing-annotations).

**Your signature.** The first time, you draw it on a pad with the mouse.
<kbd>u</kbd> removes the last stroke, <kbd>Enter</kbd> keeps it and
<kbd>Esc</kbd> cancels. It's saved for every document in `signature.json` in the
data folder (see [Settings folders](installation.md#settings-folders-and-fonts-on-each-system)),
readable by you alone. `:sign` draws a new one.

**Placing from the keyboard.** You don't need a tool in hand:

| Keys | Item |
| --- | --- |
| <kbd>a</kbd> <kbd>n</kbd> | Sticky note |
| <kbd>a</kbd> <kbd>t</kbd> | Text |
| <kbd>a</kbd> <kbd>d</kbd> | Date |
| <kbd>a</kbd> <kbd>c</kbd> / <kbd>x</kbd> / <kbd>o</kbd> / <kbd>l</kbd> | Check, cross, dot, line |
| <kbd>a</kbd> <kbd>s</kbd> | Signature |

These put a grid of labelled cells over the pages that get [hints](#hints)
(`hints.grid_size`, 50 page points by default). Type a label to drop a preview
there. Text, dates and signatures start at the centre of the label; the other
items are centred on it. Then:

- <kbd>h</kbd> <kbd>j</kbd> <kbd>k</kbd> <kbd>l</kbd> nudge it by
  `hints.place_step` (4 page points by default).
- <kbd>[</kbd> and <kbd>]</kbd> make it smaller or larger. A note has a fixed
  size. New text (<kbd>a</kbd> <kbd>t</kbd>) starts at `hotbar.fill_size` when its cell is
  chosen, rather than at the size last set with <kbd>[</kbd> and <kbd>]</kbd>.
- <kbd>Enter</kbd> places it. A note or text then asks for its text.
- <kbd>Esc</kbd> or <kbd>Ctrl</kbd>+<kbd>C</kbd> cancels.

These keys are the `[keys.place]` actions and work only while placing.

**Staying on the page.** Items always stay on their page. One near an edge is
moved in just enough to fit, and goes back if you make it smaller again. One too
big for the page is pinned to its top-left corner.

Text, marks and signatures can grow as long as they fit the page. A signature in
a form field stops at the size of the field. The status bar says when an item
can't grow further. The smallest text is 4 points. If you place an item on a page too small for its
size, it shrinks to fit, and the status bar says so.

**Long text.** Text grows to the right as you type. When it reaches the edge of
the page it moves left, and it only wraps once it's wider than the whole page.
If a different interface font makes it need more lines, it moves up to stay on
the page.

The exported PDF has the same line breaks, so other viewers show the text the
same way.

## Editing annotations

You can change an annotation after placing it. <kbd>e</kbd> <kbd>a</kbd> labels
the annotations on the page; type one, click one with no tool in hand, or press
<kbd>e</kbd> in the <kbd>g</kbd> <kbd>a</kbd> list.

The status bar then reads `EDIT` and the annotation gets an outline. Only these
keys work (the `[keys.annotation]` actions):

- <kbd>h</kbd> <kbd>j</kbd> <kbd>k</kbd> <kbd>l</kbd> move it by
  `hints.place_step`, times a count. Highlights, underlines and strike-throughs
  sit on their text and don't move.
- <kbd>[</kbd> and <kbd>]</kbd> change the size of text, a date, a mark or a
  signature, and the thickness of ink. Text and marks grow while they fit the
  page, and the status bar says when they can't grow further. Growing beside an
  edge and then shrinking again returns the item to where it was.
- <kbd>w</kbd>, <kbd>b</kbd>, <kbd>e</kbd> and <kbd>g</kbd> <kbd>e</kbd> move
  one end of a highlight, underline or strike-through by a word, as in
  [visual mode](#visual-mode).
  <kbd>o</kbd> switches which end moves.
- <kbd>1</kbd>, <kbd>2</kbd>, … recolour a highlight, underline,
  strike-through, ink or note. For those, digits recolour instead of counting.
- <kbd>Enter</kbd> edits the text of a note, text or date, or the comment of a
  highlight, underline or strike-through, and ends editing.
- <kbd>d</kbd> deletes it.
- <kbd>Esc</kbd> leaves and keeps the changes.

The mouse works too. Drag the annotation to move it, or drag a corner of text,
a date, a mark or a signature to resize it.

The whole session is one undo step, so <kbd>u</kbd> afterwards puts the
annotation back as it was, and <kbd>Ctrl</kbd>+<kbd>R</kbd> redoes it.

## Forms

A PDF with a form shows its fields as they are. Press <kbd>i</kbd> to label the
fields on the page, or click one with no tool in hand. Hidden and read-only
fields get no label.

**Text fields** open a bar with the current text. <kbd>Enter</kbd> keeps it and
<kbd>Esc</kbd> drops it.

- A text that's too long for the field stays in the bar for you to shorten.
- A multi-line field is edited on one line: type `\n` for a line break and
  `\\` for a backslash.
- A value the form refuses (letters in a number field, say) is undone, and the
  status bar says why.

**Check boxes** toggle. **Radio buttons** select the one you pick.

**Drop-downs and lists** open a panel of their options, with a ✓ by the chosen
ones.

- <kbd>j</kbd> <kbd>k</kbd> (or the arrows, or <kbd>Ctrl</kbd>+<kbd>N</kbd>
  <kbd>Ctrl</kbd>+<kbd>P</kbd>) move. <kbd>Ctrl</kbd>+<kbd>D</kbd> and
  <kbd>Ctrl</kbd>+<kbd>U</kbd> move by ten, <kbd>g</kbd> and <kbd>G</kbd> go to
  the first and last.
- <kbd>/</kbd> filters the options.
- <kbd>Enter</kbd> or <kbd>l</kbd> chooses and closes. The first row, `(none)`,
  clears the choice.
- In a list that allows several choices, <kbd>Space</kbd> marks or unmarks an
  option and <kbd>Enter</kbd> keeps the marked ones.
- A drop-down you can type in shows a last row, `use "text"`, to use what you
  typed in the filter.
- <kbd>Esc</kbd>, <kbd>q</kbd> or <kbd>Tab</kbd> close the panel without
  changing anything. The mouse works too.

A value that isn't one of the options (set by another viewer, say) gets a
ticked row of its own, so you can keep it.

**Buttons** do what the PDF says, unless that's a script. They can reset the
form, go to a page or a place, open a web link, and show or hide fields. Other
buttons say why they do nothing.

**Calculated fields** using Acrobat's built-in sums, products, averages,
minimums and maximums update when their inputs change. Calculations written as
scripts don't.

**Undo.** <kbd>u</kbd> and <kbd>Ctrl</kbd>+<kbd>R</kbd> go through your
changes. `:clearform` clears the whole form in one step that undo takes back.

**Where it's kept.** What you fill in is kept beside the PDF, like annotations,
in a file only you can read. The undo history is kept there too, so a value you
cleared stays until newer steps push it out; set `undo_history = 0` to keep no
history between sessions.

The pages are drawn from a filled-in copy in memory, so a page may take a moment
to refresh after a change.

> [!NOTE]
> **JavaScript never runs.** Scripts that format, check, calculate or react to
> a click do nothing, and a button that needs one says so. Forms can't be
> submitted, and nothing is ever sent. Password fields can't be filled in,
> because what you typed would be stored as plain text.

### Signature fields

Picking a signature field shows your saved signature in it, scaled to fit.

- <kbd>h</kbd> <kbd>j</kbd> <kbd>k</kbd> <kbd>l</kbd> move it, and <kbd>[</kbd>
  <kbd>]</kbd> resize it.
- <kbd>Enter</kbd> signs exactly as shown, and <kbd>Esc</kbd> cancels.

With no saved signature, the pad opens first. Picking a field you've already
signed replaces your signature, and undo brings the old one back. Read-only
fields and fields the PDF has already signed can't be picked.

The signature leaves the viewer through `:export`. It's a drawing, not a
cryptographic signature.

## Portals

A portal links where you're reading to somewhere else. Press <kbd>p</kbd> where
you are, go to the other place, and press <kbd>p</kbd> again. Both ends are the
middle of the screen when you press <kbd>p</kbd>. The view returns, and the
portal window (<kbd>F12</kbd>) shows the other end of the nearest portal. A dot in
the margin marks where a portal starts, and a ring marks where it ends (with the
box outlined, if it ends in one). The window says which end it shows: "to p. 7"
or "back: from p. 2".
You can also press <kbd>p</kbd> in the [overview](#overview) to keep what it
shows.

The other end can be a box. Mark one with [Visual block](#visual-block), then
press <kbd>p</kbd> in place of the second <kbd>p</kbd>. The portal window then
shows the whole box in the middle, outlined, and <kbd>g</kbd><kbd>p</kbd> puts
its centre in the middle of your view. A box with no size is kept as a point.
Press <kbd>p</kbd> in a box with no portal started and one starts at the middle
of the box.

- A portal counts when either end is within a screen of the middle of your view.
  If both a start and an end are that near, the start counts, unless they're
  the two ends of one portal: then the nearer one counts. Further away, the
  window and <kbd>g</kbd><kbd>p</kbd>, <kbd>d</kbd><kbd>p</kbd> and
  <kbd>e</kbd><kbd>p</kbd> say "no portal here", or "no portals" if you have made none.
- Near the start, <kbd>g</kbd><kbd>p</kbd> goes to the end. Near the end, it goes
  back to the start, and the window shows the start.
- <kbd>g</kbd><kbd>p</kbd> and the window put the other end where
  `view.jump_position` says, the middle by default. A box always goes in the
  middle, so it shows whole.
- <kbd>d</kbd><kbd>p</kbd> deletes the portal from either end. <kbd>e</kbd><kbd>p</kbd>
  from either end moves its end to where you go next; the start stays.
- Keys typed in the portal window work as in the main window. The wheel does
  nothing there.

## Opening files

<kbd>Ctrl</kbd>+<kbd>T</kbd> or `:open` shows the desktop's file chooser. It uses
the [XDG portal](https://flatpak.github.io/xdg-desktop-portal/) when there is
one, so a backend such as `xdg-desktop-portal-termfilechooser` works. If you
cancel, or no chooser can be shown, it says "no file chosen".

You can keep reading while another file opens. It takes the place of the current
one when it is ready. A slow one shows "loading" and its name in the status bar.

- If you open something else before it is ready, only the newer one opens.
- The new document waits until you finish what you are typing or drawing.
- Closing the recent files list or the password menu cancels what you picked in
  it.

<kbd>Ctrl</kbd>+<kbd>^</kbd> (also <kbd>Ctrl</kbd>+<kbd>6</kbd>) switches back
to the document you had open before, where you left it. Press it again to come
back. The previous document stays in memory, so switching is instant unless its
file or your config changed.

The previous document isn't remembered between sessions; until you open a
second one, it says "no previous document".

**Large documents.** The pages show first. Page labels, the table of contents,
links and the PDF's own notes follow a moment later, and anything that needs
them waits. If they can't be read, the status bar says so and you can still read
the pages.

**Page labels.** A label is the number printed on the page, which often differs
from its position in the file: a book's page 1 may come after 32 pages of front
matter.

- `:label LABEL` goes to the next page with that label. Case and surrounding
  spaces don't matter.
- `:N` and `NG` go to the N-th page of the file.
- `:offset N` adds labels when the PDF has none, or wrong ones. N is how many
  pages come before the one printed 1. Those are labelled `i`, `ii`, `iii`...
  and the rest `1`, `2`, `3`... With `:offset 32`, the 67th page is labelled 35.
- `:offset` alone shows the offset, and `:offset 0` goes back to the PDF's own
  labels. The offset is remembered for each document.

Without labels of any kind, a page's label is its position in the file.

## Reading from standard input

`yavcpdf -` reads the PDF from standard input, for example
`curl -s URL | yavcpdf -`. It's called `stdin` in the title, the status bar and
`:info`.

Your position, marks and annotations are kept by the PDF's content, so piping
the same PDF again brings them back.

Some things don't work without a file:

- It isn't added to the recent files, reopened at start, or switched back to
  with <kbd>Ctrl</kbd>+<kbd>^</kbd>.
- `:reload` can't reload it.
- `:export`, `:export-notes`, `:protect` and `:unprotect` need you to give a
  file name.

The window shows the document once all the input has arrived, and doesn't
respond until then, which you'll notice on a slow download. Empty input, or a
terminal, is an error. A file named `-` is opened as `./-`.

## Password-protected PDFs

A PDF that needs a password opens a menu that asks for it. This happens however
you open it, and also after a reload if the old password no longer works.

Type the password (it shows as bullets) and press <kbd>Enter</kbd>. A wrong one
keeps the menu open and says "wrong password".

- Every key types, <kbd>u</kbd> included. The usual
  [editing keys](keys.md#editing-text) and pasting work.
- <kbd>Ctrl</kbd>+<kbd>Z</kbd> clears the field.
- <kbd>Esc</kbd> closes the menu and keeps the document you had open. At start,
  with nothing to go back to, it quits.

The password is kept in memory only.

## Protecting a copy with a password

<kbd>P</kbd> <kbd>p</kbd> (`:protect`) writes a copy of the document with a
password. <kbd>P</kbd> <kbd>u</kbd> (`:unprotect`) writes a copy without one.
The open document is never changed.

**Where it goes.** Beside the document as `<name>-protected.pdf` or
`<name>-unprotected.pdf`, or wherever you say: `:protect ~/copy.pdf`. An
existing file is only replaced with `:protect!` or `:unprotect!`, and the
document itself never is.

**The password.** You type the new password twice. It both opens the copy and is
its owner password, with AES-256 encryption and no restrictions. An empty
password is refused. Protecting a document that already has a password changes
it.

**The owner password.** If you opened the document with only its user password,
you'll be asked for the owner password first. You won't be asked if you opened
it as the owner, or if both passwords are the same.

**Cancelling.** <kbd>Esc</kbd> cancels at any step. Nothing is written until
you've typed the password twice.

Keep in mind:

- The copy is a rewrite of the file, so a digital signature in it no longer
  verifies. You'll be told when there is one.
- Annotations and form values aren't written into the copy; use `:export` for
  that. The copy still opens in yavcpdf with your annotations.

## Exporting annotations and forms

### As a PDF

`:export` writes a copy of the document with your annotations and form values
in it, as `<name>-annotated.pdf` beside the document, or wherever you say.

- Annotations become real PDF annotations, so other viewers show them. The
  comment of a highlight, underline or strike-through is the contents of that
  annotation; without one, the marked text is.
- Form values become the fields' real values, and the form stays fillable.
- Fill & sign items are black in the copy, whatever colour the theme shows.
- Rotation isn't applied: it's only how yavcpdf shows the pages.

An existing file is only replaced with `:export!`, and the document itself
never is.

### As Markdown

`:export-notes` writes your highlights, underlines, strike-throughs and notes to
`<name>-notes.md`, or wherever you say. `:export-notes!` replaces an existing
file.

The file has a heading for the document and a `## Page` heading for each page.
Each highlight is a `>` quote, starting with `(underline)` or
`(strike-through)` when it's one of those. A note is plain text, placed under
the highlight it's next to. The comment of a highlight is a plain paragraph
under its quote, before those notes, and is written even where the mark has no
text.

Ink and fill & sign items are left out. With nothing to export, no file is
written.

## Printing

`:print` sends the document to your default printer, with your highlights,
notes, other annotations and form values, as `:export` writes them. It uses
`lp`, so you need a working print system (CUPS), or
[another command](configuration.md#common-settings). Windows has no `lp`, so
you have to set one there.

- `:print 3-7,12` prints only those pages. Count pages from 1 at the start of
  the file. These aren't the [page labels](#opening-files) printed on the pages.
  Pages print in order, each once.
- `:print!` prints the file without your annotations and form values. It takes
  pages too.

The status bar says when the job has been sent, or what went wrong. "Sent"
means the command accepted it, not that it has printed. You can keep reading
meanwhile, but only one job is sent at a time.

A print command that is still running after 5 minutes is stopped, and the status
bar says so. If you quit while a job is being sent, yavcpdf waits up to 5 seconds
and then stops the command.

A password-protected PDF prints only if you opened it with its owner password.
The printer then gets a copy without the password, and your print system may
keep that copy for a while. With only the user password, it isn't printed: start
yavcpdf again with `--password` and the owner password.

There's no print dialog, and no key for printing.
