# Attribution

This file lists the third-party assets compiled into the yavcpdf binary through its dependencies. The
yavcpdf source contains no other third-party assets than the colour palettes listed in the last section (hex values only). Each was checked against the dependency tree
(`cargo tree -e features`) and the bytes of a build of the binary. The pdfcraft crates and the
patched lopdf and vello crates are taken from https://github.com/storytold/pdfcraft, and the patched hayro
crates (and craft-pdf) from https://github.com/storytold/craft-libs, each at the commit pinned in
`Cargo.toml` or `Cargo.lock`, the egui crates from https://github.com/storytold/egui. The full licence texts are in
[licenses/](licenses/), as pointed to by [NOTICE](NOTICE).

## Compiled in through dependencies (22)

| Crate | File | Title | Author | Licence | Source | Used for |
|---|---|---|---|---|---|---|
| `epaint_default_fonts` 0.37.0 | `fonts/Ubuntu-Light.ttf` | Ubuntu Light | Canonical Ltd. / Dalton Maag | Ubuntu-font-1.0 | https://design.ubuntu.com/font | egui fallback fonts (eframe feature default_fonts) |
| `epaint_default_fonts` 0.37.0 | `fonts/Hack-Regular.ttf` | Hack Regular | Source Foundry Authors (derived from Bitstream Vera / DejaVu) | MIT AND Bitstream-Vera | https://github.com/source-foundry/Hack | egui fallback fonts (eframe feature default_fonts) |
| `epaint_default_fonts` 0.37.0 | `fonts/egui-icons.ttf` | egui icons (monochrome emoji-icon-font subset) | John Slegers | MIT | https://github.com/jslegers/emoji-icon-font | Small special-icon subset embedded by egui default_fonts; retained in FontDefinitions::default(). Provenance: https://github.com/storytold/egui/blob/6d518fc799681571963842f95b55a6b68431b15a/crates/epaint_default_fonts/fonts/egui-icons.txt; complete MIT copyright and permission text in NOTICE and licenses/egui-emoji-icon-font-mit-license.txt. |
| `hayro-interpret` 0.7.0 | `src/font/generated/metrics.rs` | Standard-14 font metrics and encodings (as Rust tables) (non-visual data, AGENTS.md §1.1) | Adobe (Core 14 AFM metrics, PDF specification encodings); tables by The Hayro Authors | MIT OR Apache-2.0 | ISO 32000-2 Annex D; Adobe Core14 AFM files (via vendored hayro-interpret) | Glyph widths and encodings for non-embedded standard fonts. Non-visual data, allowed by AGENTS.md §1.1 |
| `hayro-interpret` 0.7.0 | `assets/FoxitDingbats.pfb` | FoxitDingbats (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitFixed.pfb` | FoxitFixed (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitFixedBold.pfb` | FoxitFixedBold (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitFixedBoldItalic.pfb` | FoxitFixedBoldItalic (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitFixedItalic.pfb` | FoxitFixedItalic (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitSans.pfb` | FoxitSans (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitSansBold.pfb` | FoxitSansBold (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitSansBoldItalic.pfb` | FoxitSansBoldItalic (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitSansItalic.pfb` | FoxitSansItalic (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitSerif.pfb` | FoxitSerif (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitSerifBold.pfb` | FoxitSerifBold (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitSerifBoldItalic.pfb` | FoxitSerifBoldItalic (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitSerifItalic.pfb` | FoxitSerifItalic (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/FoxitSymbol.pfb` | FoxitSymbol (standard-14 substitute font) | Foxit Software Inc. / PDFium Authors | BSD-3-Clause | https://pdfium.googlesource.com/pdfium (via hayro-interpret 0.7.0 assets/) | Renders non-embedded standard-14 fonts |
| `hayro-interpret` 0.7.0 | `assets/CGATS001Compat-v2-micro.icc` | CGATS001Compat v2 micro ICC profile | Clinton Ingram (saucecontrol/Compact-ICC-Profiles) | CC0-1.0 | https://github.com/saucecontrol/Compact-ICC-Profiles | Default CMYK colour conversion |
| `craft-pdf` 0.1.0 | `src/fonts/std14_metrics.rs` | Standard-14 font advance widths and encodings (as Rust tables) | Adobe (Core14 AFM metrics, PDF specification encodings); tables generated by the PdfCraft contributors | MIT OR Apache-2.0 | ISO 32000-2 Annex D and the Adobe Core14 AFM metrics. Generated by joining the published WinAnsi, Symbol and ZapfDingbats encodings (code to glyph name) with the per-glyph advance widths, then spot-checked against the specification by hand in the tests of crates/pdf/src/fonts/std14.rs (craft-libs). Data only: the code that reads these tables lives in std14.rs, so that ordinary edits do not churn this file's hash. | Advance widths for the fourteen standard fonts, which a PDF may name without embedding. Non-visual data, not a typeface: the item AGENTS.md 1.1 permits, held first-party so generated appearance streams and the renderer agree. |
| `hayro-cmap` 0.1.0 | `assets/cmaps.brotli` | Adobe CMap resources (predefined CJK CMaps) | Adobe | BSD-3-Clause | https://github.com/adobe-type-tools/cmap-resources (via hayro-cmap 0.1.0 assets/) | Character-code mapping tables required to read CJK PDFs. Non-visual data, allowed by AGENTS.md §1.1 |
| `pdfcraft-fonts` 0.23.1 | `assets/fonts/Inter-Regular.ttf` | Inter Regular | The Inter Project Authors | OFL-1.1 | https://github.com/rsms/inter (via assets/fonts/ of PdfCraft) | PdfCraft's font for text it writes into PDFs that the standard fonts cannot encode. Licence in licenses/Inter-OFL.txt |

## Colour palettes in the source

The built-in themes in `src/themes/` use the published colour values of these palettes. Only the hex values
are taken; the theme layout and the mapping of colours to keys are our own.

| Theme | Palette | Author | Licence | Source |
|---|---|---|---|---|
| `gruvbox_dark`, `gruvbox_light` (`src/themes/`); also the role colours of `dark` and `light` in `src/default_config.toml` and the `ERROR_RED` fallback in `src/config.rs` | gruvbox | Pavel Pertsev | MIT (licenses/gruvbox-MIT.txt) | https://github.com/morhetz/gruvbox |
| `nord` | Nord | Sven Greb | MIT (licenses/nord-MIT.txt) | https://github.com/nordtheme/nord |
| `catppuccin_mocha`, `catppuccin_latte` | Catppuccin | Catppuccin | MIT (licenses/catppuccin-MIT.txt) | https://github.com/catppuccin/catppuccin |
