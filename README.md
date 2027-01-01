<div align="center">
  <h1>yavcpdf</h1>
  <p>A minimal, keyboard-driven PDF viewer</p>

  [![Linux](https://img.shields.io/badge/Linux-131415?style=for-the-badge&logo=linux&logoColor=white)](#installation)
  [![Windows](https://img.shields.io/badge/Windows-131415?style=for-the-badge&logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI%2BPHBhdGggZmlsbD0iI2ZmZmZmZiIgZD0iTTAgMGgxMXYxMUgwek0xMyAwaDExdjExSDEzek0wIDEzaDExdjExSDB6TTEzIDEzaDExdjExSDEzeiIvPjwvc3ZnPg==)](#installation)
  [![macOS](https://img.shields.io/badge/macOS-131415?style=for-the-badge&logo=apple&logoColor=white)](#installation)
  [![Build status](https://img.shields.io/github/actions/workflow/status/araaha/yavcpdf/release.yml?style=for-the-badge&logo=github&logoColor=white&label=build)](https://github.com/araaha/yavcpdf/actions/workflows/release.yml)
  [![Latest release](https://img.shields.io/github/v/release/araaha/yavcpdf?style=for-the-badge&logo=github&logoColor=white)](https://github.com/araaha/yavcpdf/releases)
  [![Nix flake](https://img.shields.io/badge/Nix-flake-131415?style=for-the-badge&logo=nixos&logoColor=white)](#package-managers)
  [![AUR version](https://img.shields.io/aur/version/yavcpdf?style=for-the-badge&logo=archlinux&logoColor=white)](https://aur.archlinux.org/packages/yavcpdf)
  [![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue?style=for-the-badge)](LICENSE-MIT)

  <a href="#installation">Install</a> · <a href="#usage">Usage</a> · <a href="https://yavcpdf.github.io/tour-reading.html">Tour</a> · <a href="https://yavcpdf.github.io/keys.html">Keys</a> · <a href="https://yavcpdf.github.io/configuration.html">Configuration</a> · <a href="https://yavcpdf.github.io">Docs</a>
</div>

yavcpdf is a PDF viewer you drive from the keyboard. The whole window is the
document, with a status line at the bottom. It uses PdfCraft's render engine,
and its annotation and form writers for `:export`.

https://github.com/user-attachments/assets/9895c9b9-81cb-4ec5-91cd-6c0546bdb202

Highlights
----------

- **Vim-like** Keys such as `j`, `gg` and `G`, counts like `10j` and `42G`,
  `/` search, marks, and every binding rebindable in a TOML file
- **Every command in reach** `:` opens a menu of the commands and of nearly
  every action, each with its keys on the right, filtered as you type
- **Hints** Select words, follow links and delete or edit annotations by typing a label
- **Smart jump and overview** Go to, or peek at, the figure, table, equation,
  section or citation a reference names, even where the PDF made no link
- **Portals** Mark a place, go to another and come back
- **Annotations** Highlight, underline, strike through (with a one-line comment on the text, <kbd>g</kbd> <kbd>c</kbd>), draw, sticky notes, and fill & sign are kept
  beside the PDF and written into a copy on demand
- **Forms** Fill in the text fields, check boxes, radio buttons and drop-downs
  of a PDF form by hint or click, and write the answers into a copy on demand
- **Printing** `:print` sends the document, or some of its pages, to your printer
  through `lp`
- **Live reload** The PDF reloads when the file changes, and so does the
  configuration

Installation
------------

yavcpdf is built for Linux x86_64 (X11 and Wayland), Windows x86_64, and a
universal macOS app.

- **Arch Linux** `yay -S yavcpdf` or `yay -S yavcpdf-bin` (AUR)
- **Nix** `nix run github:araaha/yavcpdf`
- **Linux, Windows, macOS** Download an archive from the
  [releases page](https://github.com/araaha/yavcpdf/releases)
- **From source** `cargo build --release --locked` (Rust 1.95 or newer)

Each method, its run-time needs and the settings folders on each system are in
[Installation](https://yavcpdf.github.io/installation.html).

Usage
-----

```sh
yavcpdf [OPTIONS] [FILE]
```

With no file, yavcpdf reopens the last document; `yavcpdf -` reads the PDF
from standard input. `yavcpdf --help` lists the options, and
[Usage](https://yavcpdf.github.io/usage.html) describes them.

### First keys

> [!TIP]
> Press <kbd>:</kbd> to see nearly every action with its keys, and type to filter them.

| Keys | Action |
| --- | --- |
| <kbd>h</kbd> <kbd>j</kbd> <kbd>k</kbd> <kbd>l</kbd> | Scroll |
| <kbd>J</kbd> / <kbd>K</kbd> | Next / previous page |
| <kbd>g</kbd> <kbd>g</kbd> / <kbd>G</kbd> | First page / end; `NG` goes to page N |
| <kbd>=</kbd>, <kbd>+</kbd> / <kbd>-</kbd> / <kbd>W</kbd> / <kbd>H</kbd> | Zoom in / zoom out / fit width / fit height |
| <kbd>/</kbd> / <kbd>?</kbd>, <kbd>n</kbd> / <kbd>N</kbd> | Search forward / backward, next / previous match |
| <kbd>Tab</kbd> | Table of contents |
| <kbd>g</kbd> <kbd>d</kbd> / <kbd>g</kbd> <kbd>o</kbd> | Smart jump / overview, by hint |
| <kbd>F</kbd> / <kbd>f</kbd> / <kbd>i</kbd> | Follow a link / select text / fill in a form field, by hint |
| <kbd>v</kbd> / <kbd>V</kbd> | Visual mode: select and extend text by character / by line from the keyboard |
| <kbd>Ctrl</kbd>+<kbd>Q</kbd> | Visual block: mark a box on the page (one hint label, then move to stretch it) and copy the text inside it; <kbd>Y</kbd> there, or in visual mode, copies an image of the box and <kbd>D</kbd> saves it as a PNG file |
| <kbd>Alt</kbd>+<kbd>O</kbd> / <kbd>Alt</kbd>+<kbd>I</kbd> | Jump back / forward |
| <kbd>t</kbd> <kbd>h</kbd> / <kbd>t</kbd> <kbd>u</kbd> / <kbd>t</kbd> <kbd>s</kbd> / <kbd>t</kbd> <kbd>n</kbd> / <kbd>t</kbd> <kbd>f</kbd> | Highlight, underline, strike-through, sticky note, fill & sign tool |
| <kbd>g</kbd> <kbd>h</kbd> / <kbd>g</kbd> <kbd>u</kbd> / <kbd>g</kbd> <kbd>s</kbd> | Highlight / underline / strike through the selection |
| <kbd>g</kbd> <kbd>c</kbd> | Comment on the selection |
| <kbd>.</kbd> | Repeat the last highlight, underline, strike-through or copy |
| <kbd>u</kbd> / <kbd>Ctrl</kbd>+<kbd>R</kbd> | Undo / redo |
| <kbd>:</kbd> / <kbd>q</kbd> | Command menu / quit |

Every key, every `:` command and the editing keys of the bars are in
[Keys and commands](https://yavcpdf.github.io/keys.html), and each can be rebound under `[keys]`.

Documentation
-------------

The documentation is at **<https://yavcpdf.github.io>**: installation, usage, a video tour of
each part of the viewer, and the reference for the
[keys and commands](https://yavcpdf.github.io/keys.html), [features](https://yavcpdf.github.io/features.html) and
[configuration](https://yavcpdf.github.io/configuration.html). The same pages are in
[docs/](docs/) and in the release archives.

Engine
------

The viewer uses PdfCraft's engine crates
(<https://github.com/storytold/pdfcraft>), pinned to a commit in `Cargo.toml`.
To update, run `scripts/update-pdfcraft.sh [rev]`; without a rev it takes the
current `main`. It changes every pdfcraft rev in `Cargo.toml` together, compares
`[patch.crates-io]` with PdfCraft's, and runs the tests and clippy. If it
reports a difference in the patch list, change `[patch.crates-io]` to match
upstream's and run it again.

yavcpdf is based on PdfCraft by the ArtCraft team. It is not made, sponsored or
endorsed by them.

Not supported
-------------

- Writing annotations or form values into the PDF itself; they leave only through `:export`
- JavaScript in PDFs (form scripts, formatting and validation), submitting a
  form, password and signature fields
- More than one document per window
- A print dialog or a print preview; [`:print`](docs/features.md#printing) takes its printer and options from the settings
- Panning the overview sideways on its own: in `"view"` it follows the main view's x, and with a numeric `overview.zoom` above 1 the page's edges are hidden
- Marking the whole entry in the overview for a citation by author and year, or past the end of its column or page
- Reloading a document read from standard input
- Rectangular (block) selection with the mouse; a [visual block](docs/features.md#visual-block) (<kbd>Ctrl</kbd>+<kbd>Q</kbd>) is marked with the keys, stays on one page and copies plain lines; vertical writing (turned text is read column by column from left to right, so Japanese columns come out in the opposite order); a figure set into a paragraph is read where it stands, beside the paragraph; a caption or margin note that is only a few lines long, or very close to the text beside it, can be read together with that text, line by line
- Your highlights, underlines, drawings and notes in the image <kbd>Y</kbd> copies or <kbd>D</kbd> saves of a visual block or a selection: it shows the PDF as it draws itself; and knowing whether the clipboard took it
- Text in a font that is neither embedded nor among the renderer's built-in fallbacks (Chinese or Korean without an embedded font, say) can be blank in the image <kbd>Y</kbd> copies or <kbd>D</kbd> saves, though the screen shows it through an installed font
- Comments of more than one line, comments on a mark that was in the PDF already (they show read-only), and comments through the highlight tools or <kbd>g</kbd> <kbd>h</kbd>, <kbd>g</kbd> <kbd>u</kbd>, <kbd>g</kbd> <kbd>s</kbd> on text that is marked already (they add another mark)
- Text in scanned documents; there is no OCR, and smart jump needs text
- Copying a stacked fraction inline when its bar is not a drawn rule (it copies as laid out), or when only one of its parts is selected

VS
--

- **zathura** is a plugin-based document viewer with a minimal interface and
  vim-like keys.
- **sioyek** is a PDF viewer for research papers, with a command menu, smart
  jump and portals.
- **mupdf** is a lightweight PDF viewer and library with a small interface.
- **yavcpdf** is a small, keyboard-driven viewer with annotations that are
  drawn and exported into the PDF, fill & sign, and fillable forms.

License
-------

yavcpdf is free software, licensed under either of
[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

It is based on PdfCraft and bundles third-party material under its own
licenses. See [NOTICE](NOTICE), [ATTRIBUTION.md](ATTRIBUTION.md) and
[licenses/](licenses/).
