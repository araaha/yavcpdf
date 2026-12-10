# yavcpdf

A minimal, keyboard-driven PDF viewer for Linux, Windows and macOS.

yavcpdf is a PDF viewer you drive from the keyboard. The whole window is the
document, with a status line at the bottom. It uses PdfCraft's render engine,
and its annotation and form writers for `:export`.

<video src="media/0-hero.mp4" controls muted playsinline preload="metadata"></video>

## Highlights

- **Vim-like** Keys such as `j`, `gg` and `G`, counts like `10j` and `42G`,
  `/` search, marks, and every binding rebindable in a TOML file
- **Every command in reach** `:` opens a menu of the commands and of nearly
  every action, each with its keys on the right, filtered as you type
- **Hints** Select words, follow links and delete or edit annotations by typing a label
- **Smart jump and overview** Go to, or peek at, the figure, table, equation,
  section or citation a reference names, even where the PDF made no link
- **Portals** Mark a place, go to another and come back
- **Annotations** Highlight, underline, strike through, draw, sticky notes, and fill & sign are kept
  beside the PDF and written into a copy on demand
- **Forms** Fill in the text fields, check boxes, radio buttons and drop-downs
  of a PDF form by hint or click, and write the answers into a copy on demand
- **Live reload** The PDF reloads when the file changes, and so does the
  configuration

## Where to go next

- [Installation](installation.md) and [Usage](usage.md) to get started
- The **Tour**, a short video of each part of the viewer
- The reference: [Keys and commands](keys.md), [Features](features.md) and
  [Configuration](configuration.md)
