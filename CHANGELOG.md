# Changelog

All notable changes to RemedyPDF are documented in this file.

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
