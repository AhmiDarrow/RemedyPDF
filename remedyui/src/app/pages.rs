//! Changing a PDF's pages: turning, adding, copying, moving, removing and extracting them.
//! Each change goes into the window's undo history with its exact inverse, and the marks on
//! the pages move with them.

use super::{Shell, dialogs, file_name};
use crate::document::Document;
use crate::pdf::{Error, PdfFile};
use crate::source::Tiles;
use remedy_ui::core::{Point, Rect, Size};
use remedy_ui::host::FileDialog;
use remedy_ui::pages::{Annotation, AnnotationKind};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

/// A change to the pages, which runs forward (do, redo) or back (undo).
#[derive(Clone)]
enum Change {
    Turn { page: usize, quarters: i32 },
    Remove { page: usize, kept: Rc<RefCell<Vec<u8>>> },
    Insert { page: usize, pdf: Rc<Vec<u8>>, password: Option<String>, count: Rc<Cell<usize>> },
    Blank { page: usize, like: usize },
    Move { from: usize, to: usize },
}

impl Change {
    /// Runs the change, returning the marks pages brought in hold (an inserted file's).
    fn run(&self, file: &PdfFile, forward: bool) -> Result<Vec<Annotation>, Error> {
        match (self, forward) {
            (Change::Turn { page, quarters }, f) => {
                file.rotate_page(*page, if f { *quarters } else { -quarters })?;
            }
            (Change::Remove { page, kept }, true) => *kept.borrow_mut() = file.take_pages(*page, 1)?,
            (Change::Remove { page, kept }, false) => {
                file.put_pages(*page, &kept.borrow(), None)?;
            }
            (Change::Insert { page, pdf, password, count }, true) => {
                let (n, marks) = file.put_pages(*page, pdf, password.as_deref())?;
                count.set(n);
                return Ok(marks);
            }
            (Change::Insert { page, count, .. }, false) => {
                file.take_pages(*page, count.get())?;
            }
            (Change::Blank { page, like }, true) => file.insert_blank(*page, *like)?,
            (Change::Blank { page, .. }, false) => {
                file.take_pages(*page, 1)?;
            }
            (Change::Move { from, to }, f) => {
                let (a, b) = if f { (*from, *to) } else { (*to, *from) };
                let one = file.take_pages(a, 1)?;
                file.put_pages(b, &one, None)?;
            }
        }
        Ok(Vec::new())
    }
}

/// The marks with their pages renumbered by `to`; a mark whose page is gone (None) goes too.
fn renumber(marks: &[Annotation], to: impl Fn(usize) -> Option<usize>) -> Vec<Annotation> {
    marks
        .iter()
        .filter_map(|a| {
            let mut a = a.clone();
            a.page = to(a.page)?;
            Some(a)
        })
        .collect()
}

/// A point on a page `height` tall, after the page turns a quarter clockwise.
fn quarter(p: Point, height: f32) -> Point {
    Point::new(height - p.y, p.x)
}

fn quarter_rect(r: Rect, height: f32) -> Rect {
    let (a, b) = (quarter(r.min, height), quarter(r.max, height));
    Rect::new(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
}

/// A picture turned a quarter clockwise.
fn quarter_image(image: &remedy_ui::paint::Image) -> remedy_ui::paint::Image {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            // (x, y) lands at column h-1-y, row x.
            let to = (x * h + (h - 1 - y)) * 4;
            let from = (y * w + x) * 4;
            out[to..to + 4].copy_from_slice(&image.pixels[from..from + 4]);
        }
    }
    remedy_ui::paint::Image::new(image.height, image.width, Arc::from(out))
}

/// A mark on a page of `size` after the page turns `quarters` quarters clockwise. Text
/// boxes and notes keep reading upright: they move with the page and keep their shape.
fn turned(a: &Annotation, size: Size, quarters: i32) -> Annotation {
    let mut a = a.clone();
    let mut height = size.height;
    let mut width = size.width;
    for _ in 0..quarters.rem_euclid(4) {
        let around = |r: Rect| {
            let c = quarter(r.center(), height);
            let (hw, hh) = (r.width() / 2.0, r.height() / 2.0);
            Rect::new(c.x - hw, c.y - hh, c.x + hw, c.y + hh)
        };
        match &mut a.kind {
            AnnotationKind::Highlight { quads }
            | AnnotationKind::Underline { quads }
            | AnnotationKind::Strikeout { quads }
            | AnnotationKind::Squiggly { quads } => {
                for q in quads.iter_mut() {
                    *q = quarter_rect(*q, height);
                }
            }
            AnnotationKind::Ink { strokes, .. } => {
                for p in strokes.iter_mut().flatten() {
                    *p = quarter(*p, height);
                }
            }
            AnnotationKind::Note { at } => {
                let note = around(Rect::new(at.x, at.y, at.x + 20.0, at.y + 20.0));
                *at = note.min;
            }
            AnnotationKind::FreeText { rect, .. } => *rect = around(*rect),
            AnnotationKind::Shape { from, to, .. } => {
                *from = quarter(*from, height);
                *to = quarter(*to, height);
            }
            AnnotationKind::Image { rect, image } => {
                *rect = quarter_rect(*rect, height);
                *image = quarter_image(image);
            }
            _ => {}
        }
        std::mem::swap(&mut width, &mut height);
    }
    a
}

impl Shell {
    /// The open PDF and its current page, or why the pages cannot change.
    fn pdf_page(self: &Rc<Self>) -> Option<(Arc<PdfFile>, usize, Vec<Annotation>)> {
        let (open, page) = self.editable()?;
        let Document::Pdf(file) = &*open.document else {
            dialogs::problem(
                self,
                "Pages can be changed in a PDF. Save makes one of this document; open it to change its pages.".into(),
            );
            return None;
        };
        let marks = open.view.annotations().get_untracked().unwrap_or_default();
        Some((file.clone(), page, marks))
    }

    /// Makes `change`, shows the pages and `marks_after(marks before, marks brought in)`,
    /// and records it for undo. `go` is the page to show after it.
    fn change_pages(
        self: &Rc<Self>,
        change: Change,
        label: &str,
        go: usize,
        marks_after: impl FnOnce(&[Annotation], Vec<Annotation>) -> Vec<Annotation>,
    ) {
        let Some((file, _, before)) = self.pdf_page() else { return };
        let brought = match change.run(&file, true) {
            Ok(marks) => marks,
            Err(e) => {
                dialogs::problem(self, format!("Could not change the pages: {e}"));
                return;
            }
        };
        let after = marks_after(&before, brought);
        let shown = self.shown.get();
        let step = {
            let shell = Rc::downgrade(self);
            Rc::new(move |forward: bool, marks: &Vec<Annotation>, go: usize| {
                let Some(shell) = shell.upgrade() else { return };
                // A step for a document that is no longer open does nothing.
                if shell.shown.get() != shown {
                    return;
                }
                let Some(open) = shell.current() else { return };
                let Document::Pdf(file) = &*open.document else { return };
                match change.run(file, forward) {
                    Ok(_) => {
                        shell.revision.set(shell.revision.get() + if forward { 1 } else { -1 });
                        shell.pages_changed(marks.clone(), go);
                    }
                    Err(e) => {
                        dialogs::problem(&shell, format!("Could not change the pages: {e}"));
                    }
                }
            })
        };
        let at = self
            .view()
            .and_then(|v| v.current_page().get_untracked().ok())
            .unwrap_or(0);
        self.revision.set(self.revision.get() + 1);
        self.pages_changed(after.clone(), go);
        self.say(label);
        let (undo, redo) = (step.clone(), step);
        self.ui.record_change(
            label,
            None,
            move || undo(false, &before, at),
            move || redo(true, &after, go),
        );
    }

    fn pages_changed(&self, marks: Vec<Annotation>, go: usize) {
        if let Some(view) = self.view() {
            view.document_changed();
            view.set_annotations(marks);
            view.go_to_page(go.min(view.page_count().saturating_sub(1)));
        }
        self.changed.update(|n| *n += 1);
        self.refresh_dirty();
    }

    /// Turns the current page a quarter clockwise (1) or counterclockwise (-1), in the file.
    pub fn rotate_page(self: &Rc<Self>, quarters: i32) {
        let Some((file, page, _)) = self.pdf_page() else { return };
        let size = file.size(page).unwrap_or(Size::new(612.0, 792.0));
        let label = if quarters > 0 { "Page turned right" } else { "Page turned left" };
        self.change_pages(Change::Turn { page, quarters }, label, page, |marks, _| {
            marks
                .iter()
                .map(|a| if a.page == page { turned(a, size, quarters) } else { a.clone() })
                .collect()
        });
    }

    pub fn delete_page(self: &Rc<Self>) {
        let Some((file, page, _)) = self.pdf_page() else { return };
        if file.count() < 2 {
            self.say("A document keeps at least one page");
            return;
        }
        let kept = Rc::default();
        self.change_pages(Change::Remove { page, kept }, "Page deleted", page, |marks, _| {
            renumber(marks, |p| match p.cmp(&page) {
                std::cmp::Ordering::Less => Some(p),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some(p - 1),
            })
        });
    }

    pub fn insert_blank(self: &Rc<Self>) {
        let Some((_, page, _)) = self.pdf_page() else { return };
        let at = page + 1;
        let change = Change::Blank { page: at, like: page };
        self.change_pages(change, "Blank page added", at, |marks, _| {
            renumber(marks, |p| Some(if p >= at { p + 1 } else { p }))
        });
    }

    pub fn duplicate_page(self: &Rc<Self>) {
        let Some((file, page, _)) = self.pdf_page() else { return };
        let pdf = match file.pages_as_pdf(page..page + 1) {
            Ok(pdf) => Rc::new(pdf),
            Err(e) => return dialogs::problem(self, format!("Could not copy the page: {e}")),
        };
        let at = page + 1;
        let change = Change::Insert { page: at, pdf, password: None, count: Rc::default() };
        self.change_pages(change, "Page duplicated", at, |marks, _| {
            let mut out = renumber(marks, |p| Some(if p >= at { p + 1 } else { p }));
            // The copy has the page's marks too, as new marks.
            out.extend(marks.iter().filter(|a| a.page == page).map(|a| {
                let mut copy = a.clone();
                copy.page = at;
                copy.id = 0;
                copy.key = None;
                copy
            }));
            out
        });
    }

    /// Moves the current page one place down (forward) or up.
    pub fn move_page(self: &Rc<Self>, down: bool) {
        let Some((file, page, _)) = self.pdf_page() else { return };
        let to = if down { page + 1 } else { page.wrapping_sub(1) };
        if to >= file.count() {
            self.say(if down { "This is the last page" } else { "This is the first page" });
            return;
        }
        let label = if down { "Page moved down" } else { "Page moved up" };
        self.change_pages(Change::Move { from: page, to }, label, to, |marks, _| {
            renumber(marks, |p| {
                Some(if p == page {
                    to
                } else if p == to {
                    page
                } else {
                    p
                })
            })
        });
    }

    pub fn choose_insert(self: &Rc<Self>) {
        if self.pdf_page().is_none() {
            return;
        }
        let mut dialog = FileDialog::default();
        dialog.title = "Insert Pages from PDF".into();
        dialog.filters = vec![("PDF".into(), vec!["pdf".into()])];
        let shell = self.clone();
        self.app
            .file_dialog(Some(&self.window), dialog, move |paths| {
                if let Some(path) = paths.into_iter().next() {
                    shell.insert_file(path, None);
                }
            });
    }

    /// Puts the pages of the PDF at `path` after the current page.
    fn insert_file(self: &Rc<Self>, path: PathBuf, password: Option<String>) {
        let Some((_, page, _)) = self.pdf_page() else { return };
        let pdf = match std::fs::read(&path) {
            Ok(bytes) => Rc::new(bytes),
            Err(e) => {
                return dialogs::problem(self, format!("Could not read {}: {e}", file_name(&path)));
            }
        };
        // A protected file asks for its password first.
        let probe = PdfFile::from_bytes(pdf.to_vec(), password.as_deref());
        if let Err(Error::Password) = probe {
            let tries = u32::from(password.is_some());
            dialogs::password(self, tries, move |shell, password| {
                shell.insert_file(path.clone(), Some(password));
            });
            return;
        }
        if let Err(e) = probe {
            return dialogs::problem(self, format!("Could not open {}: {e}", file_name(&path)));
        }
        drop(probe);
        let at = page + 1;
        let count = Rc::new(Cell::new(0));
        let added = count.clone();
        let change = Change::Insert { page: at, pdf, password, count };
        let label = format!("Pages added from {}", file_name(&path));
        self.change_pages(change, &label, at, move |marks, brought| {
            let n = added.get();
            let mut out = renumber(marks, |p| Some(if p >= at { p + n } else { p }));
            out.extend(brought.into_iter().map(|mut a| {
                a.id = 0;
                a
            }));
            out
        });
    }

    pub fn choose_extract(self: &Rc<Self>) {
        let Some((_, page, _)) = self.pdf_page() else { return };
        let Some(open) = self.current() else { return };
        let stem = open
            .path
            .file_stem()
            .map_or_else(|| "document".into(), |s| s.to_string_lossy().into_owned());
        let mut dialog = FileDialog::default();
        dialog.title = "Extract Page".into();
        dialog.save = true;
        dialog.directory = open.path.parent().map(Path::to_path_buf);
        dialog.file_name = Some(format!("{stem} - page {}.pdf", page + 1));
        dialog.filters = vec![("PDF".into(), vec!["pdf".into()])];
        let shell = self.clone();
        self.app
            .file_dialog(Some(&self.window), dialog, move |paths| {
                let Some(path) = paths.into_iter().next() else { return };
                let path = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                    path
                } else {
                    path.with_extension("pdf")
                };
                let Some((file, _, marks)) = shell.pdf_page() else { return };
                shell.busy.set(true);
                let done = shell.clone();
                let to = path.clone();
                shell.app.background(
                    move || file.extract(page..page + 1, &marks, &to),
                    move |result: Result<(), Error>| {
                        done.busy.set(false);
                        match result {
                            Ok(()) => done.say(format!("Page {} saved as {}", page + 1, path.display())),
                            Err(e) => dialogs::problem(&done, format!("Could not extract the page: {e}")),
                        }
                    },
                );
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_quarter_turns_come_back() {
        let size = Size::new(600.0, 800.0);
        let mut a = Annotation::new(
            0,
            AnnotationKind::Shape {
                shape: remedy_ui::pages::Shape::Arrow,
                from: Point::new(10.0, 20.0),
                to: Point::new(300.0, 500.0),
                width: 2.0,
            },
            remedy_ui::core::Color::rgba8(0, 0, 0, 255),
        );
        a = turned(&a, size, 1);
        let AnnotationKind::Shape { from, .. } = a.kind else { unreachable!() };
        // A quarter clockwise: the left edge becomes the top, at x = height - y.
        assert_eq!(from, Point::new(780.0, 10.0));
        a = turned(&a, Size::new(800.0, 600.0), 3);
        let AnnotationKind::Shape { from, to, .. } = a.kind else { unreachable!() };
        assert_eq!((from, to), (Point::new(10.0, 20.0), Point::new(300.0, 500.0)));
    }
}
