# Changelog

All notable changes to RemedyPDF are documented in this file.

## [2.2.0] - 2026-12-13

- **Pick up where you left off.** A document opens at the page you last read.
- **Drop to open.** Drop a document on the window to open it.
- Pictures you place stand upright as the camera took them (phone photos came in sideways), and very large photos are kept at a sensible size, so documents stay quick and saved files stay small.
- A text box added near the bottom of a page stays on the page.
- After a wrong password, the message says the password is not right.
- Find says "No matches" when nothing is found, and Save, Close and Open tell you when a change is still being finished instead of doing nothing.
- Keyboard Shortcuts lists the page commands.

## [2.1.0] - 2026-12-08

RemedyPDF becomes an editor.

- **Mark up any document.** A tools bar (Edit, or Ctrl+E) for highlight, underline, strikeout and squiggly underline, drawing, notes, text boxes, boxes, ovals, lines, arrows and pictures, in six colors and three sizes. Select text and pick a mark to mark it.
- Marks stay movable, resizable and editable until you save: drag, drag a corner, arrow keys to nudge, Delete, Enter for a comment or the text. Ctrl+Z and Ctrl+Y undo and redo every edit.
- Highlights, underlines, strikeouts and notes are saved as real PDF annotations that other apps read, and are editable again when a PDF is reopened. Drawings, shapes, text and pictures are written into the page.
- Text you add is saved in RemedyPDF's own font, so any language it writes is kept as real, searchable text (it was Helvetica, which lost most non-Latin letters).
- Marks on e-books, comics, images and other formats are written into the PDF they save as.
- **Pages:** rotate (saved in the file), insert a blank page, duplicate, move up and down, delete, extract a page to its own PDF, and insert the pages of another PDF (password-protected ones too). All undoable.
- **Page thumbnails** (Pages, or F4).
- Faster: saving runs in the background, and PDFs open without loading every page to measure it.
- On RemedyUI 3.0.1.

## [2.0.2] - 2026-12-03

- Keep unsaved edits when another document finishes opening and ignore superseded open requests.
- Keep a recovery note available when its document fails to open or its password prompt is canceled.
- Share an in-flight update check and prevent duplicate downloads.

## [2.0.1] - 2026-11-29

- Updated to RemedyUI 1.3.1.

## [2.0.0] - 2026-11-26

RemedyPDF is now a native app for Windows, Linux and Android.

- Rebuilt in Rust on RemedyUI, with PDFium for PDFs. No Python, and every part has a permissive licence.
- Linux is new. Android is now a real app (APK) instead of a source download.
- Updates install automatically by default, and only when signed with RemedyPDF's update key. The app never restarts over unsaved changes, and reopens your document.
- RemedyPDF 1.x on Windows updates to 2.0 from inside the app, into the same folder.

Known issue (Android): text that arrives in a very fast burst can lose letters.
