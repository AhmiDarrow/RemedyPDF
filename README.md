# RemedyPDF

**A fast, multi-format document viewer and editor for Windows, Linux and Android.**

Read PDFs, e-books, comics, Office documents and images in one place, and mark them up: highlight, underline, draw, comment, add text and pictures, and rearrange pages, with undo for every step.

[![Latest release](https://img.shields.io/github/v/release/AhmiDarrow/RemedyPDF)](https://github.com/AhmiDarrow/RemedyPDF/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20Android-0078D6)](https://github.com/AhmiDarrow/RemedyPDF/releases/latest)
[![Built with RemedyUI](https://img.shields.io/badge/built%20with-RemedyUI-8A2BE2)](#built-with-remedyui)

<p align="center">
  <img src="resources/icon.png" alt="RemedyPDF icon" width="96" height="96" />
</p>

<p align="center">
  <strong>Mark up anything · Page tools · Undo everything · Book and reader modes · Nine themes · Signed auto-update</strong>
</p>

<p align="center">
  <strong>Built with <a href="#built-with-remedyui">RemedyUI</a></strong>: a native Rust app on every platform.
</p>

---

## Why

Most of us keep several programs around just to open documents: one for PDFs, another for e-books, another for comics, and yet another to scribble on them. **RemedyPDF** opens them all, reads comfortably, and lets you mark up any of them without getting in the way.

## Features

### Reading

| Area | Details |
|------|---------|
| **Formats** | PDF, EPUB, XPS/OXPS, CBZ, CBR, FB2, HTML, TXT, SVG, DOCX, MOBI, and PNG, JPG, BMP, GIF, TIFF and WEBP images |
| **Reading** | Book mode (two pages side by side), reader mode, fit width / page / height, view rotation, full screen |
| **Thumbnails** | A page rail to jump around (**Pages**, or F4) |
| **Pick up where you left off** | A document opens at the page you last read; drop a document on the window to open it |
| **Comfort** | Nine themes, page filters (invert, sepia and more), brightness and contrast |
| **Zoom** | 15% steps, or 1% for fine control |
| **Find** | Search the text of a document; copy text from the page |
| **Passwords** | Password-protected PDFs open, and stay protected when saved (AES-256) |

### Marking up

Press **Edit** (Ctrl+E) for the tools bar.

| Tool | What it does |
|------|--------------|
| **Highlight, Underline, Strike, Squiggly** | Mark text: select it, then pick the tool (or pick the tool and drag over the text) |
| **Draw** | Freehand ink |
| **Note** | A sticky note with a comment |
| **Text** | A text box; double-click a page (hold it on a touch screen) or Ctrl+T also adds text |
| **Box, Oval, Line, Arrow** | Shapes |
| **Image…** | Places a picture (Ctrl+Shift+P) |

Six colors and three sizes. Until you save, every mark can be moved, resized by a corner, nudged with the arrow keys, recolored, commented on (Enter) and deleted (Delete). **Ctrl+Z / Ctrl+Y** undo and redo every change, page changes included.

**How marks are saved.** Highlights, underlines, strikeouts, squiggly underlines and notes are saved as standard PDF annotations: other PDF apps show them, and RemedyPDF can edit them again when you reopen the file. Drawings, shapes, text boxes and pictures are written into the page itself, so every viewer shows them exactly; text you add stays real, searchable text in any language the app's font covers.

**Any format.** Marks work on e-books, comics, images and every other format too. Saving those writes a PDF with your marks in it.

### Pages

The **Page** menu: rotate right / left (saved in the file), insert a blank page, duplicate, move up / down, delete, extract a page to its own PDF, and insert the pages of another PDF (password-protected ones too). Every page change can be undone.

### And

| Area | Details |
|------|---------|
| **Save as PDF** | Anything RemedyPDF opens can be saved as a PDF |
| **Keyboard** | Help → Keyboard Shortcuts lists every shortcut |
| **Updates** | Signed updates from GitHub Releases, installed automatically unless you turn that off |

## Built with RemedyUI

Since 2.0, RemedyPDF runs on **[RemedyUI](https://github.com/AhmiDarrow/RemedyUI)**, Ahmi Darrow's own Rust UI engine. The window, the page view and its annotation tools, text rendering, accessibility, undo history and the signed updater come from RemedyUI:

- **Native, with no Python.** The 1.x releases were a Python app; 2.0 replaced all of it.
- **One app on Windows, Linux and Android**, drawn by the same engine.
- **Permissive licences throughout.** PDFs are handled by PDFium.
- **Same engine as [Hearth](https://github.com/AhmiDarrow/Hearth)**, [SecretSticky](https://github.com/AhmiDarrow/SecretSticky), [SecretFolder](https://github.com/AhmiDarrow/SecretFolder), [GuitarRemedy](https://github.com/AhmiDarrow/GuitarRemedy) and [VoiceRemedy](https://github.com/AhmiDarrow/VoiceRemedy).

## Install

Download from **[Releases](https://github.com/AhmiDarrow/RemedyPDF/releases/latest)**.

### Windows (10 or later, 64-bit)

Run `RemedyPDF_<version>_x64-setup.exe`, or unpack the portable zip. The installer is not code-signed, so Windows may warn you the first time. RemedyPDF 1.x updates to the latest version from inside the app.

### Linux (x86-64)

Needs glibc 2.28 or newer (Debian 10, RHEL 8, Ubuntu 20.04 and later).

```bash
tar -xzf RemedyPDF-<version>-linux-x86_64.tar.gz --strip-components=1 -C ~/.local
```

### Android (8 or later, ARM)

Install `RemedyPDF_<version>_universal.apk`. Android asks you once to allow RemedyPDF to install updates, and Google Play Protect may offer to scan the app.

### Updates

RemedyPDF checks for updates and installs only files signed with its update key. On Windows and Linux it installs them by itself and reopens your document, and it never restarts over unsaved changes. Android asks you to confirm each one. Turn this off with **Help → Install Updates Automatically**.

## Known issues

- **Text boxes** lay out right-to-left scripts (Arabic, Hebrew) left to right when saved.
- **Android:** text that arrives in a very fast burst can lose letters. Typing one key at a time lost none in testing.
- **Android:** secure connections are checked against the certificates built into Android. Certificates you add or switch off in Android's settings are not taken into account, and revoked website certificates are not detected. Updates are still protected by their signature.

## Development

RemedyPDF 2.0 and later is the Rust app in `remedyui/`, on [RemedyUI](https://github.com/AhmiDarrow/RemedyUI) 3.0.1 (pinned in `remedyui/Cargo.toml`). Building needs PDFium from [pdfium-binaries](https://github.com/bblanchon/pdfium-binaries) in `remedyui/pdfium/`.

```bash
cd remedyui
cargo test              # the app's screens, editing and updates
python tests/pdf.py     # also encryption, formats, reflow and xps
cargo run --release
```

The Python tests use PyMuPDF only as a reference to compare against. It is not part of the app. Packages are built with `cargo remedy package` (see `remedyui/remedy.toml`).

## Stack

- **Rust** + **RemedyUI** (windows, text, pages and annotations, accessibility, undo, updates)
- **Documents:** PDFium for PDFs, with RemedyPDF's own readers for e-books, DOCX and XPS
- **Updates:** minisign-signed GitHub Releases

## About

Hi I'm Ahmi, hope this helps!

- GitHub: [github.com/AhmiDarrow](https://github.com/AhmiDarrow)
- This project: [AhmiDarrow/RemedyPDF](https://github.com/AhmiDarrow/RemedyPDF)
- Releases: [github.com/AhmiDarrow/RemedyPDF/releases](https://github.com/AhmiDarrow/RemedyPDF/releases)
- Support: [patreon.com/cw/AhmiDarrow](https://www.patreon.com/cw/AhmiDarrow) — thank you!

## License

[MIT](LICENSE) © Ahmi Darrow. Third-party notices ship with each package.
