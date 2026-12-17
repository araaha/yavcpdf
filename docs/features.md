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
<kbd>3</kbd> <kbd>w</kbd>. They cross page boundaries, and the view scrolls to
keep the caret in sight, centred vertically when
`view.follow_centred` is on. The caret follows the order the page is read in:
its text is laid out in lines and, where the page has columns, in lanes, one
column after the other, and each lane is read from its top to its foot.
<kbd>h</kbd> and <kbd>l</kbd> go along that order, so at the end of a line they
go on to the next, at the foot of a column to the head of the next, and at the
end of a page to the next page. <kbd>w</kbd>, <kbd>b</kbd>, <kbd>e</kbd>,
<kbd>0</kbd> and <kbd>$</kbd> follow the same order. <kbd>j</kbd> and
<kbd>k</kbd> go to the line below or above in the lane the caret is in, keeping
the column the caret aimed at; at the foot of a lane <kbd>j</kbd> goes to the
top line of the next one (the next page's first when it was the last), and
<kbd>k</kbd> goes back the same way. <kbd>k</kbd> right after <kbd>j</kbd>
returns to the glyph it started from. The full list is in
[Keys](keys.md#keys).

**What gets selected.** However you select, with the mouse, with
<kbd>f</kbd> or in visual mode, you get the text between the two ends in that
order: the rest of the first line, the lines in between, whole lanes and pages
among them, and the last line up to the end. It does not matter which end the
selection began at; <kbd>o</kbd> swaps them and changes nothing it covers.
<kbd>V</kbd> widens it to the whole line at each end, and only to lines of the
lane the end is in, so in one column it takes none of the other's text. A figure
set into a paragraph is just another lane, read where it stands. A selection
that is just running text copies with its lines joined (see `view.copy_reflow`),
with a blank line between lanes when it is copied as laid out (reflowed, it has
only the paragraph breaks it finds). A gap as wide as a cell between two pieces of
text in a line, as in a table, copies as a tab and a table copies one row per
line; text with a tab is never joined. A highlight is stored with its
rectangles and found again from them when it is opened; one whose text no longer
matches what it was made from stays as drawn and cannot be changed with the keys.
A stacked fraction, a numerator over a horizontal rule over a denominator,
copies inline as `numerator/denominator`, in parentheses when a part is more
than one term, such as `λµr/(µ2r+µ2i)`. This needs the rule to be drawn in the
PDF and some of both its numerator and its denominator to be selected. The
selection is always what <kbd>l</kbd> goes over from one end to the other, and
the count in the status bar is what <kbd>y</kbd> copies.

**Jumping by hint.** <kbd>f</kbd> puts hints on the words in view. Pick one and
the caret moves there while the other end stays put, so the selection grows or
shrinks to include that word. <kbd>Esc</kbd> during the hints goes back to
visual mode as it was.

**Finishing.**

- <kbd>y</kbd> copies the selection and leaves.
- <kbd>Y</kbd> copies an [image](#copying-an-image) of the box round the selection and leaves.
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

- Vertical and turned text is read one column at a time, from left to right on
  the page, each along the way its glyphs are written; vertical Japanese, which
  runs its columns from right to left, comes out with its columns in the
  opposite order.
- A figure set into a paragraph is read where it stands, as a lane of its own
  beside the paragraph.
- A caption or margin note that is only a few lines long, or closer to the text
  beside it than about the height of a line, can be taken for part of that text:
  its lines are then read and copied together with the lines beside them.
- Keys are read one at a time here, so a multi-key binding (such as `yy`) does
  nothing.
- A web search whose keys start with a visual-mode key can't be used here.

## Marking a region

<kbd>r</kbd> copies the text inside a box you mark on the page, which is
handy where a selection would take a whole column or run into the next one. It
is made in two steps, both from the keyboard.

1. The grid of the place keys (`hints.grid_size`) is drawn over the current
   page. Type the label of the cell for the first corner: the corner is the top
   left of that cell on screen. A filled square marks it, and the status bar asks for the opposite one.
2. Type the label of a second cell. The box runs from the first corner to the
   far corner of that cell, the one that lies away from the first, so the box always holds the whole
   second cell: pick the last cell of a row or a column and the box reaches the
   page's right or bottom edge. The grid only covers the part of the page in
   view, so zoom out, or move the corner with the keys below, to reach a part
   that is off screen.

The box is drawn in the theme's `selection` colour with a border. The active
corner is the larger filled square and the other a small hollow one, and the
status bar reads `region corner 1 of 2` or `region corner 2 of 2`. The box is
kept in page points, so zooming and scrolling do not move it, and it stays on
one page: it cannot cross pages, also in two-page view. Rotating the pages,
changing the page layout and reloading the document cancel it.

- <kbd>h</kbd>, <kbd>j</kbd>, <kbd>k</kbd>, <kbd>l</kbd> and the arrows move the
  active corner by `hints.region_step` page points (4 by default), and never off
  the page. The directions are those on
  screen, whatever the rotation.
- <kbd>o</kbd> makes the other corner the active one.
- <kbd>y</kbd> copies the text and leaves. The status bar says how many lines were
  copied, or that there is no text in the box or that the page's text is not
  read yet, in which case the box stays so you can move it.
- <kbd>Y</kbd> copies an [image](#copying-an-image) of the box and leaves; it needs no text, so it works on a scanned page.
- <kbd>Esc</kbd> or <kbd>Ctrl</kbd>+<kbd>C</kbd> cancels, at every step.
- The keys that highlight a selection do nothing on a region, and say so.

**What is copied.** The glyphs whose centre is inside the box, in the order of
the page's layout (see [visual mode](#visual-mode)), a line of the layout to a
line of text with its line breaks kept. Nothing is joined into paragraphs and no
hyphen is undone; `view.copy_reflow` does not apply. A gap between glyphs of a
line is a space. Each line is indented by how far its left edge lies from the
leftmost line's, in spaces of the median glyph width. Text that stands on
one row of the page but that the layout puts in two columns comes out as two
lines, in the layout's order. The
keys are under `[keys.region]` ([Configuration](configuration.md)).

## Copying an image

<kbd>Y</kbd> copies a picture of a marked [region](#marking-a-region), or in
[visual mode](#visual-mode) of the box round the selection, to the clipboard:
the way to take an equation, a figure or a table as it is. In visual mode the
box is the one round the selected glyphs, with 2 points to spare so that no
glyph is cut; a selection across pages has no image, and says so.

- It is the page as the PDF draws it, in the PDF's own colours whatever the
  theme, at `view.image_dpi` (600 by default). The PDF's own annotations and the
  form values you have typed, once they are applied, are in it; your highlights,
  underlines, drawings and notes, which yavcpdf keeps beside the PDF, are not.
  If a form is still being updated, <kbd>Y</kbd> says so: press it again.
- Fonts come only from the PDF and the renderer's built-in fallbacks, not from
  the fonts installed on your system: text in a font that is neither embedded
  nor covered by those (Chinese or Korean without an embedded font, say) can be
  blank in the image though the screen shows it.
- The image is turned as the page is shown, so a rotated page gives a rotated
  image.
- It has at most 8 million pixels and 4096 on a side. A box that would be larger
  is rendered at a lower resolution, and the status bar says which.
  A box under 2 points on a side has no image.
- The clipboard takes the image only in the frame of the key press (on Wayland
  the window must be focused), so <kbd>Y</kbd> waits up to a second for the
  render and copies at once, which is nearly always enough. If it takes longer,
  the status bar says `rendering the image...`, and then `image ready, press the key again to copy it`; press
  <kbd>Y</kbd> again, without moving the box, to copy it. Moving the corner,
  changing the selection, the page or the rotation, reloading, or filling in the
  form drops it.
- yavcpdf cannot see whether the clipboard took the image: the status bar says
  it was sent. Some clipboards drop an image whose PNG is over 16 MiB, which
  only a very large, noisy picture reaches. The image is gone when yavcpdf
  exits, unless a clipboard manager keeps it.

## Hints

Hints put a short label on things so you can pick one by typing it. They cover
the part of the current page that's on screen.

**Selecting words.** <kbd>f</kbd> labels every word. Type the label of the first
word, then the label of the last word, or press <kbd>Enter</kbd> to select just
the first. With the highlight, underline or strike-through tool in hand, the
text is marked straight away; otherwise <kbd>y</kbd> copies it.

**Following links.** <kbd>F</kbd> numbers every link, from 1. Type a number to
follow it. It's taken as soon as no longer number could match, and
<kbd>Enter</kbd> takes it at once (useful for 1 when there's also a 12).

A link to a spot in the document lands on the top of that spot's line of text,
here and in the overview. If the page's text isn't loaded yet, it uses the exact
spot the link gives.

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
entry by reading the whole document's text.

You land where `view.jump_position` says, the middle of the window by default.
<kbd>Alt</kbd>+<kbd>O</kbd> takes you back.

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
match. The view goes to the first one after where you are.

- <kbd>n</kbd> and <kbd>N</kbd> step through them.
- The status line says `Figure 3: 2/5 references`, or
  `no references to Figure 3`.
- <kbd>Esc</kbd> or `:noh` clears them, as for a search.
- <kbd>Alt</kbd>+<kbd>O</kbd> takes you back.

The caption or entry itself isn't counted. It needs the text of every page, so
on a large document it may say `reading the text of the pages…` first;
<kbd>Esc</kbd> stops the wait. Reloading the document clears the highlights.

## Messages

`:messages` lists every status message of the session, with its time. Long
messages wrap, so you can read a config error in full. <kbd>y</kbd> copies the
highlighted one.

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
it points to is marked by a band across the window.

While it's open:

- <kbd>j</kbd>, <kbd>k</kbd>, the half-page and screen keys, and the wheel over
  it scroll it.
- <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>PageDown</kbd> and
  <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>PageUp</kbd> step through other possible
  targets.
- <kbd>Enter</kbd> or a click on it goes there.
- <kbd>Esc</kbd>, <kbd>Ctrl</kbd>+<kbd>C</kbd> or a click beside it closes it.
- Any other key closes it and then does what it usually does, so <kbd>h</kbd>
  and <kbd>l</kbd> close it and scroll the page.

`[overview]` in the configuration sets its size, place and zoom.

## Table of contents

<kbd>Tab</kbd> opens the table of contents, which comes from the PDF's
bookmarks.

A PDF without bookmarks, such as a Google Docs export, gets one from its printed
contents pages, as long as their entries are links. A PDF with neither has no
table of contents.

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

- Text with no mark under it gets a new highlight in the hotbar colour, with the
  comment. An empty comment makes nothing. A selection over several pages gets
  one highlight on each, the comment on the first, as one undo step.
- Text that is marked already gets the comment on that mark, not a second one:
  its colour, style and text stay. A mark counts as under the selection when it
  covers a glyph of it; with several, the one over most of the selection is
  used, and a mark that only covers part of the selection is not extended. A
  selection over several pages with a mark on any of them comments that mark.
- A mark that has a comment already opens the bar with it, to change.
- The comment is also set by [editing](#editing-annotations) the mark: click
  it, or <kbd>e</kbd> <kbd>a</kbd> and <kbd>Enter</kbd>. Clearing the text
  removes the comment and keeps the mark.

A mark with a comment shows the same icon as a sticky note, in the mark's
colour and of the same size (`view.note_icon_size` sets both, 20 points by
default), in the margin of the page nearer the middle
of the mark, level with its first line and always on the page; icons that would
overlap move down. The pointer on the icon or on the mark shows the comment in
the same popup as a note, and on the icon also outlines the mark; it counts as
on the icon a few points beyond its edge. Comments are among the <kbd>F</kbd>
hints like notes: picking one keeps the comment shown until the next click or
<kbd>Esc</kbd>. With the sticky note tool in hand every comment is shown.
Clicking the icon edits the mark, as clicking the mark does (<kbd>Enter</kbd>
then opens the comment). The eraser on an icon erases the mark. A drag that
starts on an icon still selects text.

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

These cover the visible page with a grid of labelled cells
(`hints.grid_size`, 50 page points by default). Type a label to drop a preview
at the cell's labelled corner (it can extend beyond the cell), then:

- <kbd>h</kbd> <kbd>j</kbd> <kbd>k</kbd> <kbd>l</kbd> nudge it by
  `hints.place_step` (4 page points by default).
- <kbd>[</kbd> and <kbd>]</kbd> make it smaller or larger. A note has a fixed
  size. New text (<kbd>a</kbd> <kbd>t</kbd>) starts at `hotbar.fill_size` when its cell is
  chosen, rather than at the size last set with <kbd>[</kbd> and <kbd>]</kbd>.
- <kbd>Enter</kbd> places it. A note or text then asks for its text.
- <kbd>Esc</kbd> or <kbd>Ctrl</kbd>+<kbd>C</kbd> cancels.

These keys are the `[keys.place]` actions and work only while placing.

**Staying on the page.** Items are always kept on their page. One near an edge
is moved in; one bigger than the page is pinned to its top-left corner.
Resizing an item while placing it keeps it where you put it: it only moves in
from the edge while it would not fit. Text, marks and signatures keep growing while
they fit the page (the smallest text is 4 points); at the largest that does, the
status bar says so. A signature for a form field is kept on the page and stops growing
at its field. An item placed on a page too small for the size you grew it to
is placed at the largest size that fits, and the status bar says so.

Text grows to the right as you type, and moves left if it reaches the right
edge, so it ends on it. Only text wider than the whole page wraps onto new lines. If a different
interface font makes the text need more lines, it moves up to stay on the page.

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
- <kbd>w</kbd> <kbd>b</kbd> <kbd>e</kbd> move one end of a highlight,
  underline or strike-through by a word, as in [visual mode](#visual-mode).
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
you are, go to the other place, and press <kbd>p</kbd> again. The view returns,
and the portal window (<kbd>F12</kbd>) shows the other end of the nearest
portal.

## Opening files

<kbd>Ctrl</kbd>+<kbd>T</kbd> or `:open` shows the desktop's file chooser. It uses
the [XDG portal](https://flatpak.github.io/xdg-desktop-portal/) when there is
one, so a backend such as `xdg-desktop-portal-termfilechooser` works. If you
cancel, or no chooser can be shown, it says "no file chosen".

<kbd>Ctrl</kbd>+<kbd>^</kbd> (also <kbd>Ctrl</kbd>+<kbd>6</kbd>) switches back
to the document you had open before, where you left it. Press it again to come
back. The previous document stays in memory, so switching is instant unless its
file or your config changed.

The previous document isn't remembered between sessions; until you open a
second one, it says "no previous document".

A document shows its pages as soon as their sizes are read. The rest (page
labels, the outline, links and the PDF's own notes) is read meanwhile and
appears a moment later; on a long book the status bar may show page numbers
before their labels. What needs it waits for it: the table of contents,
`:info`, `:label`, `:export-notes`, clicks, and the link, smart-jump and overview
hints. If it can't be read, the status bar says so, the table of contents and
link hints keep saying so, and the pages stay readable.

**Page labels.** `:label LABEL` jumps to the next page printed with that label
(ignoring case and surrounding spaces), and `:N` or `NG` go to the N-th page of the file. A
PDF without page labels shows the position as the label, so printed numbers are
shifted from it when a book has front matter. `:offset N` says that N pages come
before the page printed 1: those pages are labelled `i`, `ii`, `iii`... and the
rest `1`, `2`, `3`..., so with `:offset 32`, position 67 is labelled 35. The
offset is kept for the document and replaces the PDF's own labels until
`:offset 0`. `:offset` alone shows it.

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
