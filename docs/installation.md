# Installation

yavcpdf is built for Linux x86_64 (X11 and Wayland), Windows x86_64, and a
universal macOS app.

## Package managers

### Arch Linux (AUR)

`yavcpdf` builds it from source, and `yavcpdf-bin` installs the release
binary. Use your AUR helper:

```sh
yay -S yavcpdf        # or: paru -S yavcpdf
```

> The two packages conflict with each other. Both install `/usr/bin/yavcpdf`,
> `yavcpdf.desktop`, the reference configuration at
> `/usr/share/doc/yavcpdf/config.toml`, and this documentation in
> `/usr/share/doc/yavcpdf/`.

### Nix

The repository is a flake that builds yavcpdf from source for x86_64 and
aarch64 Linux. Try it without installing:

```sh
nix run github:araaha/yavcpdf -- file.pdf
```

Install it into your profile:

```sh
nix profile install github:araaha/yavcpdf
```

On NixOS or with Home Manager, add the flake as an input and use its package
(or `overlays.default`, which adds `pkgs.yavcpdf`):

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    yavcpdf.url = "github:araaha/yavcpdf";
    yavcpdf.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = { nixpkgs, yavcpdf, ... }: {
    nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ({ pkgs, ... }: {
          environment.systemPackages = [ yavcpdf.packages.${pkgs.stdenv.hostPlatform.system}.default ];
        })
      ];
    };
  };
}
```

For Home Manager, put the same package in `home.packages`. Releases after
0.7.0 include the flake: append a tag, as in `github:araaha/yavcpdf/vX.Y.Z`,
to pin one.

The package installs `yavcpdf.desktop`, the icon, the reference
configuration at `share/doc/yavcpdf/config.toml`, and this documentation in
`share/doc/yavcpdf/`. The binary is wrapped so it
finds the OpenGL, Wayland, X11, xkbcommon and dbus libraries it loads at run
time, and `fc-match` and `xdg-open`. The file chooser still needs
`xdg-desktop-portal` with a backend, which NixOS sets up with
`xdg.portal.enable`.

On other distributions, the OpenGL from Nix can't find your system's GPU
drivers, which NixOS keeps in `/run/opengl-driver`, and yavcpdf stops with
"Found no glutin configs". Start it through
[nixGL](https://github.com/nix-community/nixGL):

```sh
nix run --impure github:nix-community/nixGL -- yavcpdf file.pdf
```

or install yavcpdf another way on those systems.

`nix develop` opens a shell with Rust, clippy, rustfmt and rust-analyzer, in
which `cargo run` works.

## Other methods

### Binary releases

Download `yavcpdf-vX.Y.Z-x86_64-linux.tar.gz` from the
[releases page](https://github.com/araaha/yavcpdf/releases), together with its
`.sha256` file. Each archive contains the `yavcpdf` binary, `yavcpdf.desktop`,
`README.md`, the `docs/` folder, the reference configuration `config.toml`, `LICENSE-MIT`,
`LICENSE-APACHE`, `NOTICE`, `ATTRIBUTION.md` and the `licenses/` directory.
The binary is built on Ubuntu 22.04, so it runs on systems with that glibc
(2.35) or newer.

At run time it needs OpenGL/EGL drivers, Wayland or X11 libraries (libwayland,
libX11, libXcursor, libXi, libXrender, libxkbcommon and libxkbcommon-x11), dbus
and fontconfig (`fc-match`). Optional: `xdg-desktop-portal` with a backend for
the file chooser, and `xdg-utils` (`xdg-open`) for links.

### Windows

Download `yavcpdf-vX.Y.Z-x86_64-windows.zip` from the
[releases page](https://github.com/araaha/yavcpdf/releases), together with its
`.sha256` file. Unzip it anywhere and run `yavcpdf.exe`; with no file given it
opens the last document, or a blank page if there is none, where `:open` or
`:e` open a file. To make it your PDF
viewer, right-click a PDF, choose **Open with → Choose another app**, pick
`yavcpdf.exe` and tick "Always use this app". Links open in your default
browser. Windows may show a SmartScreen warning for the unsigned program:
choose "More info", then "Run anyway".

### macOS

Download `yavcpdf-vX.Y.Z-universal-macos.zip` (one build for Apple silicon and
Intel) from the [releases page](https://github.com/araaha/yavcpdf/releases),
together with its `.sha256` file. Unzip it and move `yavcpdf.app` to
`/Applications`. The app is ad-hoc signed but not notarized, so Gatekeeper
blocks the first launch: open System Settings → Privacy & Security and click
"Open Anyway", or run

```sh
xattr -dr com.apple.quarantine /Applications/yavcpdf.app
```

Run it from Terminal with a file:

```sh
/Applications/yavcpdf.app/Contents/MacOS/yavcpdf file.pdf
open -a yavcpdf --args /absolute/path/to/file.pdf
```

Use an absolute path with `open`: LaunchServices starts the app with `/` as its
working directory.

Double-clicking a PDF in Finder and "Open With" do not open files in yavcpdf
yet, so run it from Terminal with a file, or launch the app on its own, which
opens the last document, or a blank page if there is none, where `:open` or `:e` open a file.

### Settings folders and fonts on each system

`config.toml` and the per-document data (annotations, signature) live in:

| System | Settings and data |
| --- | --- |
| Linux | `~/.config/yavcpdf/` and `~/.local/share/yavcpdf/` |
| Windows | `%APPDATA%\yavcpdf\` for both (`%USERPROFILE%\AppData\Roaming` if `APPDATA` is unset) |
| macOS | `~/Library/Application Support/yavcpdf/` for both |

On every system `$XDG_CONFIG_HOME` and `$XDG_DATA_HOME` win when set.

The `font` setting is looked up with fontconfig's `fc-match`. Windows and macOS
don't have it, so the built-in font is used there unless you install
fontconfig (for example `brew install fontconfig`); a missing `fc-match` is not
an error. `fc-match` installed by Homebrew lives in `/opt/homebrew/bin`, which
is not on `PATH` for an app started from Finder or the Dock, so the `font`
setting only takes effect when yavcpdf is started from a terminal.

### From source

These build instructions are for Linux. Building needs Rust 1.95 or newer. The
build fetches PdfCraft and the egui and winit forks it patches in from GitHub,
so it needs network access. The run-time needs are the same as for the binary
release: OpenGL/EGL drivers, Wayland or X11 libraries, dbus and fontconfig, and
optionally `xdg-desktop-portal` and `xdg-utils`.

```sh
git clone https://github.com/araaha/yavcpdf.git
cd yavcpdf
cargo build --release --locked
```

Then install it by hand:

```sh
install -Dm755 target/release/yavcpdf ~/.local/bin/yavcpdf
install -Dm644 assets/yavcpdf.desktop ~/.local/share/applications/yavcpdf.desktop
xdg-mime default yavcpdf.desktop application/pdf    # to make it the default
```

