# Usage

```sh
yavcpdf [OPTIONS] [FILE]
```

Give it a PDF to open. With no file, yavcpdf reopens the last document you had
open.

If there's no last document, or it's gone or won't open, you get a blank page
instead (the status bar says why). It lists your recent files: type a row's
label, move with <kbd>j</kbd> <kbd>k</kbd> and press <kbd>Enter</kbd>, or click
one. `:open` and `:e` open any other file. A file named on the command line
that won't open is an error.

While a document is open, it reloads whenever the file changes.

To read a PDF from standard input, use `-`: `curl -s URL | yavcpdf -`. See
[Reading from standard input](features.md#reading-from-standard-input).
A password-protected PDF asks for its
[password](features.md#password-protected-pdfs).

## Options

| Option | Effect |
| --- | --- |
| `--page N` | Open at page N |
| `--password PW` | The password of an encrypted PDF; without it, or if it's wrong, a menu asks |
| `--geometry WxH[+X+Y]` | The window's size in points, and optionally its position |
| `--fullscreen` / `--no-fullscreen` | Override `view.fullscreen` this time |
| `--statusbar` / `--no-statusbar` | Override `statusbar.visible` this time |
| `-h`, `--help` | Print the options, and where the config and data are kept |
| `-V`, `--version` | Print the version |

If you give both forms of an option, the last one wins. `view.fullscreen` and
`statusbar.visible` only apply at startup, not when the config reloads.

**Window size.** `--geometry 1000x700` sets the size, and
`--geometry 1000x700+40+30` the position too. Sizes and offsets go up to 16384.
Negative offsets, which X11 uses to count from the right or bottom edge, aren't
supported. On Wayland the compositor decides where windows go, so the position
may be ignored.

On Windows, and on macOS when not started from a terminal, `--help` and errors
show in a dialog.

## First keys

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
| <kbd>v</kbd> / <kbd>V</kbd> | Visual mode: select text from the keyboard, by character / by line |
| <kbd>Alt</kbd>+<kbd>O</kbd> / <kbd>Alt</kbd>+<kbd>I</kbd> | Jump back / forward |
| <kbd>t</kbd> <kbd>h</kbd> / <kbd>t</kbd> <kbd>u</kbd> / <kbd>t</kbd> <kbd>s</kbd> / <kbd>t</kbd> <kbd>n</kbd> / <kbd>t</kbd> <kbd>f</kbd> | Highlight, underline, strike-through, sticky note, fill & sign tool |
| <kbd>g</kbd> <kbd>h</kbd> / <kbd>g</kbd> <kbd>u</kbd> / <kbd>g</kbd> <kbd>s</kbd> | Highlight / underline / strike through the selection |
| <kbd>u</kbd> / <kbd>Ctrl</kbd>+<kbd>R</kbd> | Undo / redo |
| <kbd>:</kbd> / <kbd>q</kbd> | Command menu / quit |

Every key and command is in [Keys and commands](keys.md), and any key can be
[rebound](configuration.md#key-bindings).
