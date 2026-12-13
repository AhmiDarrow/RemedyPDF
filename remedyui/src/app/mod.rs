//! The window: menus, toolbar, pages, find bar, navigator and status line.

mod dialogs;
pub mod look;
mod pages;
pub mod recovery;
pub mod update;

use crate::document::Document;
use crate::pdf::{self, Error};
use remedy_ui::core::{Color, Rect};
use remedy_ui::extra::{Swatch, SwatchOptions};
use remedy_ui::host::{DropEffect, FileDialog};
use remedy_ui::input::{Buttons, Chord, Key, Modifiers, Platform, PointerPhase};
use remedy_ui::layout::Align;
use remedy_ui::nav::Commands;
use remedy_ui::pages::{
    Annotation, AnnotationKind, AnnotationStyle, Fit, PageHit, PageInput, PageMode,
    PageView, Rotation, Shape, Spread, Tool, ZoomStep, page_view,
};
use remedy_ui::reactive::{Persist, Signal};
use remedy_ui::update::{Release, UpdateState};
use remedy_ui::widgets::{self as w, MenuItem};
use remedy_ui::{App, CloseReason, El, Ui, Window};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub const NAME: &str = "RemedyPDF";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const COARSE: f32 = 0.15;
const FINE: f32 = 0.01;
const DEFAULT_ZOOM: f32 = if cfg!(target_os = "android") {
    1.0
} else {
    1.25
};
const ZOOM_RANGE: (f32, f32) = (0.1, 8.0);
const SCALES: [(&str, f32); 5] = [
    ("Compact (90%)", 0.9),
    ("Default (100%)", 1.0),
    ("Comfortable (115%)", 1.15),
    ("Large (130%)", 1.3),
    ("Extra large (150%)", 1.5),
];
/// The editing tools: name, tool, and the color (from `COLORS`) it starts with.
const TOOLS: [(&str, Tool, usize); 13] = [
    ("Select", Tool::Select, 0),
    ("Hand", Tool::Hand, 0),
    ("Highlight", Tool::Highlight, 0),
    ("Underline", Tool::Underline, 4),
    ("Strike", Tool::Strikeout, 4),
    ("Squiggly", Tool::Squiggly, 4),
    ("Draw", Tool::Ink, 2),
    ("Note", Tool::Note, 0),
    ("Text", Tool::FreeText, 5),
    ("Box", Tool::Shape(Shape::Rect), 4),
    ("Oval", Tool::Shape(Shape::Ellipse), 4),
    ("Line", Tool::Shape(Shape::Line), 4),
    ("Arrow", Tool::Shape(Shape::Arrow), 4),
];
const COLORS: [(&str, [u8; 3]); 6] = [
    ("Yellow", [255, 214, 0]),
    ("Green", [0, 176, 80]),
    ("Blue", [33, 118, 255]),
    ("Pink", [236, 64, 122]),
    ("Red", [220, 38, 38]),
    ("Black", [0, 0, 0]),
];
/// Line width and text size, points.
const SIZES: [(&str, f32, f32); 3] = [("Small", 1.0, 9.0), ("Medium", 2.0, 12.0), ("Large", 4.0, 18.0)];

/// Said when a save, a picture or a page is still being worked on.
const STILL_WORKING: &str = "Still working on the last change: try again in a moment";

fn tool_index(tool: Tool) -> usize {
    TOOLS.iter().position(|t| t.1 == tool).unwrap_or(0)
}

fn color_of(index: usize) -> Color {
    let [r, g, b] = COLORS[index.min(COLORS.len() - 1)].1;
    Color::rgba8(r, g, b, 255)
}

const EXTENSIONS: [&str; 22] = [
    "pdf", "epub", "xps", "oxps", "cbz", "cbr", "fb2", "mobi", "svg", "docx", "html", "htm",
    "xhtml", "txt", "png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp",
];

/// What is remembered between runs.
#[derive(Serialize, Deserialize)]
struct Prefs {
    theme: String,
    book: bool,
    scale: f32,
    #[serde(default = "yes")]
    auto_update: bool,
    /// The editing tools bar is up.
    #[serde(default)]
    tools: bool,
    /// The page thumbnails are up.
    #[serde(default)]
    thumbs: bool,
}

fn yes() -> bool {
    true
}

impl Default for Prefs {
    fn default() -> Self {
        let scale = if cfg!(target_os = "android") {
            1.15
        } else {
            1.0
        };
        Prefs {
            theme: "normal".into(),
            book: false,
            scale,
            auto_update: true,
            tools: false,
            thumbs: false,
        }
    }
}

fn prefs_key() -> Persist {
    Persist::new("prefs")
}

/// How many documents keep the page they were left at.
const PLACES_KEPT: usize = 200;

/// The page each recently read document was left at, the latest last. Documents left on
/// their first page are not kept.
#[derive(Serialize, Deserialize, Default)]
struct Places {
    left_at: Vec<(PathBuf, usize)>,
}

fn places_key() -> Persist {
    Persist::new("places")
}

/// A document's path as the places list keys it: the same file, however it was reached.
fn place_of(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The open document.
#[derive(Clone)]
struct Open {
    document: Rc<Document>,
    view: PageView,
    /// Where it was opened from, or last saved to.
    path: PathBuf,
    /// Writing `path` changes the person's own file. Not so for a document opened on
    /// Android, which is the app's copy: saving that asks where to write.
    writable: bool,
}

struct OpenRequest {
    id: u64,
    path: PathBuf,
    resume: Option<recovery::Note>,
}

pub struct Shell {
    app: App,
    window: Window,
    ui: Ui,
    open: RefCell<Option<Open>>,
    /// Bumped when `open` changes, for the text that reads it.
    changed: Signal<u64>,
    dirty: Signal<bool>,
    theme: Signal<String>,
    scale: Signal<f32>,
    book: Signal<bool>,
    filter: Signal<String>,
    brightness: Signal<f32>,
    contrast: Signal<f32>,
    reader: Signal<bool>,
    full: Signal<bool>,
    finding: Signal<bool>,
    busy: Signal<bool>,
    loading: Signal<bool>,
    open_request: Cell<u64>,
    recovering: Cell<bool>,
    /// A passing message that takes the status line's place.
    message: Signal<Option<String>>,
    said: Cell<u64>,
    commands: Commands,
    update: Signal<UpdateState>,
    auto_update: Signal<bool>,
    update_failures: Cell<u32>,
    update_checking: Cell<bool>,
    update_check_visible: Cell<bool>,
    /// The person asked for the update now in hand (Check for Updates, or Install).
    update_asked: Cell<bool>,
    /// The newer release found, and its verified download once there is one.
    release: RefCell<Option<Release>>,
    downloaded: RefCell<Option<PathBuf>>,
    /// Page edits (the PDF's own content) made since it was opened, less those undone.
    revision: Cell<i64>,
    /// What was last saved or opened: the revision and the annotations.
    saved: RefCell<(i64, Vec<Annotation>)>,
    /// The document holds unsaved changes brought back from a recovery copy.
    recovered: Cell<bool>,
    /// Bumped for each document shown: an undo step for another document does nothing.
    shown: Cell<u64>,
    /// The editing tool, as an index into `TOOLS`.
    tool: Signal<usize>,
    /// Each tool's color, as an index into `COLORS`.
    tool_colors: RefCell<[usize; TOOLS.len()]>,
    color: Signal<Option<usize>>,
    /// Line width and text size, as an index into `SIZES`.
    size: Signal<usize>,
    editing: Signal<bool>,
    thumbs: Signal<bool>,
    /// Where the pages go.
    stage: RefCell<Option<El>>,
    /// The find field, while the bar is up.
    find_field: RefCell<Option<remedy_ui::view::TextField>>,
}

pub type Handle = Rc<Shell>;

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| "document".into(), |n| n.to_string_lossy().into_owned())
}

fn percent(v: f32) -> i32 {
    (v * 100.0).round() as i32
}

impl Shell {
    // ---- Small helpers ----

    fn view(&self) -> Option<PageView> {
        self.open.borrow().as_ref().map(|o| o.view.clone())
    }

    fn current(&self) -> Option<Open> {
        self.open.borrow().clone()
    }

    pub fn say(self: &Rc<Self>, message: impl Into<String>) {
        let n = self.said.get() + 1;
        self.said.set(n);
        self.message.set(Some(message.into()));
        let shell = Rc::downgrade(self);
        self.ui
            .after(std::time::Duration::from_millis(3000), move || {
                if let Some(shell) = shell.upgrade()
                    && shell.said.get() == n
                {
                    shell.message.set(None);
                }
            });
    }

    fn save_prefs(&self) {
        if let Some(store) = self.app.persist_store() {
            let prefs = Prefs {
                theme: self.theme.get_untracked().unwrap_or_default(),
                book: self.book.get_untracked().unwrap_or(false),
                scale: self.scale.get_untracked().unwrap_or(1.0),
                auto_update: self.auto_update.get_untracked().unwrap_or(true),
                tools: self.editing.get_untracked().unwrap_or(false),
                thumbs: self.thumbs.get_untracked().unwrap_or(false),
            };
            // A preference that cannot be written is only forgotten.
            let _ = store.save(&prefs_key(), &prefs);
        }
    }

    /// Writes down the page the open document is at, for the next time it opens.
    fn remember_place(&self) {
        let (Some(open), Some(store)) = (self.current(), self.app.persist_store()) else {
            return;
        };
        // A recovery copy is not the person's file.
        if self.recovered.get() {
            return;
        }
        let page = open.view.current_page().get_untracked().unwrap_or(0);
        let key = place_of(&open.path);
        let mut places: Places = store.load(&places_key()).ok().flatten().unwrap_or_default();
        let known = places.left_at.iter().position(|(p, _)| *p == key);
        if known.is_none() && page == 0 {
            return;
        }
        if let Some(at) = known {
            places.left_at.remove(at);
        }
        if page > 0 {
            places.left_at.push((key, page));
        }
        let extra = places.left_at.len().saturating_sub(PLACES_KEPT);
        places.left_at.drain(..extra);
        // Forgotten if it cannot be written: the document opens on its first page.
        let _ = store.save(&places_key(), &places);
    }

    /// The page `path` was left at, if it was left past its first.
    fn place(&self, path: &Path) -> Option<usize> {
        let store = self.app.persist_store()?;
        let places: Places = store.load(&places_key()).ok().flatten()?;
        let key = place_of(path);
        let found = places.left_at.iter().rev().find(|(p, _)| *p == key);
        found.map(|(_, page)| *page)
    }

    // ---- Opening and closing ----

    /// Runs `then` now, or after the person has saved or discarded unsaved changes.
    fn keeping_changes(self: &Rc<Self>, question: &str, then: impl Fn(&Handle) + Clone + 'static) {
        if !self.dirty.get_untracked().unwrap_or(false) {
            then(self);
            return;
        }
        dialogs::unsaved(self, question, then);
    }

    pub fn choose_file(self: &Rc<Self>) {
        let shell = self.clone();
        let mut dialog = FileDialog::default();
        dialog.title = "Open Document".into();
        let all = EXTENSIONS.iter().map(|e| (*e).to_owned()).collect();
        dialog.filters = vec![("Documents".into(), all)];
        for (name, list) in [
            ("PDF", &["pdf"][..]),
            ("EPUB", &["epub"]),
            ("XPS", &["xps", "oxps"]),
            ("Comic Book", &["cbz", "cbr"]),
            ("FictionBook", &["fb2"]),
            ("MOBI", &["mobi"]),
            ("SVG", &["svg"]),
            ("Word", &["docx"]),
            ("HTML", &["html", "htm", "xhtml"]),
            ("Text", &["txt"]),
            (
                "Images",
                &["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp"],
            ),
        ] {
            dialog
                .filters
                .push((name.into(), list.iter().map(|e| (*e).to_owned()).collect()));
        }
        self.app
            .file_dialog(Some(&self.window), dialog, move |paths| {
                if let Some(path) = paths.into_iter().next() {
                    shell.open_path(path);
                }
            });
    }

    pub fn open_path(self: &Rc<Self>, path: PathBuf) {
        if self.busy.get_untracked().unwrap_or(false) {
            self.say(STILL_WORKING);
        } else {
            self.begin_load(path, None);
        }
    }

    fn cancel_load(&self) {
        self.open_request
            .set(self.open_request.get().wrapping_add(1));
        self.loading.set(false);
    }

    fn begin_load(self: &Rc<Self>, path: PathBuf, resume: Option<recovery::Note>) {
        self.cancel_load();
        let request = Rc::new(OpenRequest {
            id: self.open_request.get(),
            path,
            resume,
        });
        self.load(request, None, 0);
    }

    /// Reads the file off the UI thread. A failure leaves the current document as it was.
    fn load(self: &Rc<Self>, request: Rc<OpenRequest>, password: Option<String>, tries: u32) {
        if request.id != self.open_request.get() {
            return;
        }
        self.loading.set(true);
        let shell = self.clone();
        let from = request.path.clone();
        self.app.background(
            move || Document::open(&from, password.as_deref()),
            move |result| {
                if request.id != shell.open_request.get() {
                    return;
                }
                shell.loading.set(false);
                match result {
                    Ok(document) => {
                        let document = Rc::new(document);
                        shell.keeping_changes(
                            "Save before opening another document?",
                            move |shell| {
                                if request.id == shell.open_request.get() {
                                    shell.show(document.clone(), &request);
                                }
                            },
                        );
                    }
                    Err(Error::Password) if tries < 3 => {
                        dialogs::password(&shell, tries, move |shell, password| {
                            shell.load(request.clone(), Some(password), tries + 1);
                        });
                    }
                    Err(e) => {
                        let why = match e {
                            // Only after the password was asked for and not accepted.
                            Error::Password => "the password is not right".to_owned(),
                            Error::Empty => "the document has no pages".to_owned(),
                            Error::Other(why) => why,
                        };
                        dialogs::problem(
                            &shell,
                            format!("Could not open {}:\n{why}", file_name(&request.path)),
                        );
                    }
                }
            },
        );
    }

    #[allow(
        clippy::field_reassign_with_default,
        reason = "PageInput is non-exhaustive: it cannot be written out"
    )]
    fn show(self: &Rc<Self>, document: Rc<Document>, request: &OpenRequest) {
        let path = &request.path;
        self.remember_place();
        let view = PageView::new(document.pages());
        view.set_page_mode(PageMode::Paged);
        view.set_zoom_range(ZOOM_RANGE.0, ZOOM_RANGE.1);
        view.set_zoom(DEFAULT_ZOOM, None);
        let mut input = PageInput::default();
        input.wheel_zoom = Some(ZoomStep::Add(FINE));
        input.wheel_zoom_shift = Some(ZoomStep::Add(COARSE));
        input.key_zoom = Some(ZoomStep::Add(COARSE));
        input.reset_zoom = DEFAULT_ZOOM;
        view.set_input(input);
        // The arrows turn pages, as in 1.x, and do not nudge the page sideways.
        use remedy_ui::pages::PageCommand as P;
        let plain = |key| Chord::new(Modifiers::NONE, key);
        view.rebind(P::ScrollLeft, Vec::new());
        view.rebind(P::ScrollRight, Vec::new());
        view.rebind(P::PreviousPage, vec![plain(Key::ArrowLeft)]);
        view.rebind(P::NextPage, vec![plain(Key::ArrowRight)]);
        // The window's commands own the zoom keys.
        view.rebind(P::ZoomIn, Vec::new());
        view.rebind(P::ZoomOut, Vec::new());
        view.rebind(P::ResetZoom, Vec::new());
        if self.book.get_untracked().unwrap_or(false) {
            view.set_spread(Spread::Two);
        }
        // Adding text: a double click, or on a touch screen a long press.
        let shell = Rc::downgrade(self);
        let edit = move |hit: PageHit| {
            if let (Some(shell), Some((page, at))) = (shell.upgrade(), hit.page) {
                shell.text_at(page, at.x, at.y);
            }
        };
        if cfg!(target_os = "android") {
            view.on_long_press(edit);
        } else {
            view.on_double_tap(edit);
        }
        // Reader mode and phones: a tap near either side turns the page.
        let shell = Rc::downgrade(self);
        view.on_tap(move |hit| {
            let Some(shell) = shell.upgrade() else { return };
            if !(cfg!(target_os = "android") || shell.reader.get_untracked().unwrap_or(false)) {
                return;
            }
            let width = shell
                .stage
                .borrow()
                .as_ref()
                .and_then(El::bounds)
                .map_or(0.0, |b| b.width());
            if width > 0.0 {
                let across = hit.at.x / width;
                if let Some(view) = shell.view() {
                    if across <= 0.3 {
                        view.previous_page();
                    } else if across >= 0.7 {
                        view.next_page();
                    }
                }
            }
        });
        // Opening a mark (double-click, Enter, or a note just placed) edits what it says.
        let shell = Rc::downgrade(self);
        view.on_open_annotation(move |a| {
            if let Some(shell) = shell.upgrade() {
                shell.edit_annotation(a);
            }
        });
        if let Document::Pdf(file) = &*document {
            view.set_annotations(file.annotations());
        }
        let label = file_name(path);
        if let Some(stage) = self.stage.borrow().as_ref() {
            stage.clear();
            let pages = page_view(&self.ui, &view, label);
            let thumbs = self.thumbs;
            let rail = {
                let (ui, view) = (self.ui.clone(), view.clone());
                remedy_ui::view::show(&self.ui, move || thumbs.get(), move || {
                    remedy_ui::pages::thumbnails(&ui, &view)
                })
            };
            stage.clone().child(
                w::row(&self.ui)
                    .grow(1.0)
                    .fill_width()
                    .child(rail)
                    .child(pages.clone()),
            );
            // Keys go to the pages: scrolling, copying, selecting.
            self.ui
                .after(std::time::Duration::ZERO, move || pages.focus());
        }
        let unsaved = request.resume.as_ref().is_some_and(|note| note.unsaved);
        let last = view.page_count().saturating_sub(1);
        // Where it was left: by a note (an update, a recovery, a save as PDF), or last read.
        let mut back_at = None;
        if let Some(note) = &request.resume {
            view.go_to_page(note.page.min(last));
        } else if let Some(page) = self.place(path).filter(|p| (1..=last).contains(p)) {
            view.go_to_page(page);
            back_at = Some(page);
        }
        *self.open.borrow_mut() = Some(Open {
            document,
            view,
            path: path.clone(),
            writable: !unsaved && !cfg!(target_os = "android"),
        });
        if unsaved {
            self.recovering.set(false);
            if let Some(data) = self.app.data_dir() {
                recovery::forget(&data);
            }
            self.say("Your unsaved changes were recovered. Save to keep them.");
        } else if let Some(page) = back_at {
            self.say(format!("Back at page {}, where you left off", page + 1));
        }
        self.shown.set(self.shown.get() + 1);
        self.revision.set(0);
        let marks = self
            .view()
            .and_then(|v| v.annotations().get_untracked().ok())
            .unwrap_or_default();
        *self.saved.borrow_mut() = (0, marks);
        self.recovered.set(unsaved);
        self.apply_tool();
        self.refresh_dirty();
        self.finding.set(false);
        self.recolor();
        self.changed.update(|n| *n += 1);
    }

    pub fn close_document(self: &Rc<Self>) {
        if self.busy.get_untracked().unwrap_or(false) {
            self.say(STILL_WORKING);
            return;
        }
        if self.current().is_none() {
            self.cancel_load();
            return;
        }
        self.keeping_changes("Save before closing the document?", |shell| {
            shell.cancel_load();
            shell.remember_place();
            *shell.open.borrow_mut() = None;
            shell.shown.set(shell.shown.get() + 1);
            shell.dirty.set(false);
            shell.finding.set(false);
            if let Some(stage) = shell.stage.borrow().as_ref() {
                stage.clear();
                stage.clone().child(empty(&shell.ui));
            }
            shell.changed.update(|n| *n += 1);
            shell.say("Document closed");
        });
    }

    // ---- Saving ----

    pub fn save(self: &Rc<Self>) {
        self.save_then(|_| {});
    }

    /// Saves, and runs `then` only if the file was written.
    fn save_then(self: &Rc<Self>, then: impl FnOnce(&Handle) + 'static) {
        match self.current() {
            None => self.say("No document open."),
            Some(open)
                if open.writable
                    && open
                        .path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("pdf")) =>
            {
                self.write(open.path, then);
            }
            Some(_) => self.save_as_then(then),
        }
    }

    pub fn save_as(self: &Rc<Self>) {
        if self.current().is_none() {
            self.say("No document open.");
            return;
        }
        self.save_as_then(|_| {});
    }

    fn save_as_then(self: &Rc<Self>, then: impl FnOnce(&Handle) + 'static) {
        let Some(open) = self.current() else { return };
        let suggested = open.path.with_extension("pdf");
        let mut dialog = FileDialog::default();
        dialog.title = "Save As PDF".into();
        dialog.save = true;
        dialog.directory = suggested.parent().map(Path::to_path_buf);
        dialog.file_name = Some(file_name(&suggested));
        dialog.filters = vec![("PDF".into(), vec!["pdf".into()])];
        let shell = self.clone();
        self.app
            .file_dialog(Some(&self.window), dialog, move |paths| {
                if let Some(path) = paths.into_iter().next() {
                    // What is written is always a PDF, so it is named as one.
                    let named = path
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
                    let path = if named {
                        path
                    } else {
                        path.with_extension("pdf")
                    };
                    shell.write(path, then);
                }
            });
    }

    /// Writes the document to `path` off the UI thread: a PDF with its marks written in, any
    /// other format as a PDF of its pages (opened afterwards, so it can be edited).
    fn write(self: &Rc<Self>, path: PathBuf, then: impl FnOnce(&Handle) + 'static) {
        let Some(open) = self.current() else { return };
        if self.busy.get_untracked().unwrap_or(false)
            || (self.loading.get_untracked().unwrap_or(false)
                && matches!(*open.document, Document::Fixed(_)))
        {
            self.say(STILL_WORKING);
            return;
        }
        let marks = open
            .view
            .annotations()
            .get_untracked()
            .unwrap_or_default();
        let revision = self.revision.get();
        let page = open.view.current_page().get_untracked().unwrap_or(0);
        // What the worker writes: the PDF itself, or the pages of any other format.
        let source = match &*open.document {
            Document::Pdf(file) => Ok(file.clone()),
            Document::Fixed(pages) => Err(pages.clone()),
        };
        let (to, written) = (path.clone(), marks.clone());
        let exported = source.is_err();
        self.busy.set(true);
        let shell = self.clone();
        self.app.background(
            move || match source {
                Ok(file) => file.save(&to, &written),
                Err(pages) => pdf::export(&*pages, &to, &written),
            },
            move |result| {
                shell.busy.set(false);
                match result {
                    Ok(()) => {
                        if let Some(open) = shell.open.borrow_mut().as_mut() {
                            open.path.clone_from(&path);
                            // Where a Save dialog (or the desktop) pointed: later saves go there.
                            open.writable = true;
                        }
                        *shell.saved.borrow_mut() = (revision, marks);
                        shell.recovered.set(false);
                        shell.refresh_dirty();
                        shell.changed.update(|n| *n += 1);
                        shell.say(format!("Saved {}", path.display()));
                        if exported {
                            let at = recovery::Note {
                                path: Some(path.clone()),
                                page,
                                unsaved: false,
                                updated: None,
                            };
                            shell.begin_load(path, Some(at));
                        }
                        then(&shell);
                    }
                    // The file on disk and the edits in memory are both as they were.
                    Err(e) => dialogs::problem(
                        &shell,
                        format!("Save failed: {e}\nYour changes are still open."),
                    ),
                }
            },
        );
    }

    /// Unsaved: page edits not saved, or annotations other than those saved.
    fn refresh_dirty(&self) {
        let dirty = self.current().is_some_and(|open| {
            let saved = self.saved.borrow();
            self.recovered.get()
                || self.revision.get() != saved.0
                || open.view.annotations().get_untracked().is_ok_and(|now| now != saved.1)
        });
        if self.dirty.get_untracked().ok() != Some(dirty) {
            self.dirty.set(dirty);
        }
    }

    // ---- Editing ----

    /// The open document and its current page. Marks go on any format: saving writes them
    /// into the PDF (any other format saves as one).
    fn editable(self: &Rc<Self>) -> Option<(Open, usize)> {
        let Some(open) = self.current() else {
            self.say("Open a document first.");
            return None;
        };
        let page = open.view.current_page().get_untracked().unwrap_or(0);
        Some((open, page))
    }

    pub fn add_text(self: &Rc<Self>) {
        if let Some((_, page)) = self.editable() {
            self.text_at(page, 72.0, 72.0);
        }
    }

    /// Asks for text and puts it in a text box whose top-left is (x, y). It can be moved,
    /// resized and changed until the document is saved, when it is written into the page.
    fn text_at(self: &Rc<Self>, page: usize, x: f32, y: f32) {
        if self.editable().is_none() {
            return;
        }
        let title = format!("Add text at ({x:.0}, {y:.0}) on page {}", page + 1);
        dialogs::prompt(
            self,
            title,
            "Text to insert",
            String::new(),
            move |shell, text| {
                if text.trim().is_empty() {
                    return;
                }
                let Some(open) = shell.current() else { return };
                let size = SIZES[shell.size.get_untracked().unwrap_or(1).min(2)].2;
                let lines = text.lines().count().max(1) as f32;
                let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(1) as f32;
                let (width, height) = (longest * size * 0.6 + 8.0, lines * size * 1.3 + 6.0);
                let paper = open.document.pages().page_size(page);
                // Kept on the page where it can be: a box added near the bottom or the
                // right edge moves up or left rather than hanging off the page.
                let x = x.min(paper.width - width).max(0.0);
                let y = y.min(paper.height - height).max(0.0);
                let rect = Rect::new(x, y, x + width, y + height);
                let color = color_of(shell.tool_colors.borrow()[tool_index(Tool::FreeText)]);
                let kind = AnnotationKind::FreeText { rect, text, size };
                let id = open.view.add_annotation(Annotation::new(page, kind, color));
                open.view.select_annotation(Some(id));
                shell.say("Text added: drag to move it, double-click to change it");
            },
        );
    }

    pub fn add_image(self: &Rc<Self>) {
        let Some((_, page)) = self.editable() else {
            return;
        };
        let mut dialog = FileDialog::default();
        dialog.title = "Insert Image".into();
        let kinds = ["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp"]
            .iter()
            .map(|e| (*e).to_owned())
            .collect();
        dialog.filters = vec![("Images".into(), kinds)];
        let shell = self.clone();
        self.app
            .file_dialog(Some(&self.window), dialog, move |paths| {
                let Some(picture) = paths.into_iter().next() else {
                    return;
                };
                shell.busy.set(true);
                let placing = shell.clone();
                shell.app.background(
                    move || crate::marks::picture_pixels(&picture),
                    move |result| {
                        placing.busy.set(false);
                        match result {
                            Ok(image) => placing.place_picture(page, image),
                            Err(e) => dialogs::problem(&placing, format!("Could not read the picture: {e}")),
                        }
                    },
                );
            });
    }

    /// Puts a picture on `page`, fitted into the top-left of the page.
    fn place_picture(self: &Rc<Self>, page: usize, image: remedy_ui::paint::Image) {
        let Some(open) = self.current() else { return };
        let paper = open.document.pages().page_size(page);
        let corner = |side: f32| (side - 72.0).clamp(73.0, 272.0);
        let area = Rect::new(72.0, 72.0, corner(paper.width), corner(paper.height));
        let (w, h) = (image.width.max(1) as f32, image.height.max(1) as f32);
        let fit = (area.width() / w).min(area.height() / h);
        let (w, h) = (w * fit, h * fit);
        let left = area.min.x + (area.width() - w) / 2.0;
        let top = area.min.y + (area.height() - h) / 2.0;
        let rect = Rect::new(left, top, left + w, top + h);
        let kind = AnnotationKind::Image { rect, image };
        let id = open.view.add_annotation(Annotation::new(page, kind, Color::rgba8(0, 0, 0, 255)));
        open.view.select_annotation(Some(id));
        self.say("Picture placed: drag to move it, drag a corner to resize it");
    }

    /// Changes what a mark says: a text box's text, or any other mark's comment.
    fn edit_annotation(self: &Rc<Self>, a: Annotation) {
        let id = a.id;
        match &a.kind {
            AnnotationKind::FreeText { text, .. } => dialogs::prompt(
                self,
                "Text Box".into(),
                "Text",
                text.clone(),
                move |shell, text| {
                    let Some(view) = shell.view() else { return };
                    if text.trim().is_empty() {
                        view.remove_annotation(id);
                    } else {
                        view.update_annotation(id, move |a| {
                            if let AnnotationKind::FreeText { text: now, .. } = &mut a.kind {
                                *now = text;
                            }
                        });
                    }
                },
            ),
            _ => dialogs::prompt(
                self,
                format!("{} Comment", a.kind_name()),
                "Comment",
                a.comment.clone(),
                move |shell, text| {
                    if let Some(view) = shell.view() {
                        view.update_annotation(id, move |a| a.comment = text);
                    }
                },
            ),
        }
    }

    fn selected(&self) -> Option<(PageView, u64)> {
        let view = self.view()?;
        let id = view.selected_annotation().get_untracked().ok().flatten()?;
        Some((view, id))
    }

    pub fn comment_selected(self: &Rc<Self>) {
        match self.selected().and_then(|(v, id)| v.annotation(id)) {
            Some(a) => self.edit_annotation(a),
            None => self.say("Select a mark first: Select tool, then click it"),
        }
    }

    pub fn delete_selected(self: &Rc<Self>) {
        match self.selected() {
            Some((view, id)) => {
                view.remove_annotation(id);
            }
            None => self.say("Select a mark first: Select tool, then click it"),
        }
    }

    pub fn undo(self: &Rc<Self>) {
        if !self.ui.undo_change() {
            self.say("Nothing to undo");
        }
    }

    pub fn redo(self: &Rc<Self>) {
        if !self.ui.redo_change() {
            self.say("Nothing to redo");
        }
    }

    /// Gives the pages the chosen tool and how it draws.
    fn apply_tool(&self) {
        let Some(view) = self.view() else { return };
        let t = self.tool.get_untracked().unwrap_or(0).min(TOOLS.len() - 1);
        view.set_annotation_style(self.style(t));
        view.set_tool(TOOLS[t].1);
    }

    fn style(&self, tool: usize) -> AnnotationStyle {
        let (_, width, text_size) = SIZES[self.size.get_untracked().unwrap_or(1).min(2)];
        AnnotationStyle {
            color: color_of(self.tool_colors.borrow()[tool]),
            width,
            text_size,
        }
    }

    /// The tool changed: its own color comes back.
    fn chose_tool(&self) {
        let t = self.tool.get_untracked().unwrap_or(0).min(TOOLS.len() - 1);
        // The new tool's color is for new marks, not the one selected.
        if let Some(view) = self.view() {
            view.select_annotation(None);
        }
        let color = self.tool_colors.borrow()[t];
        if self.color.get_untracked().ok().flatten() != Some(color) {
            self.color.set(Some(color));
        }
        self.apply_tool();
    }

    /// The color or size changed: new marks get it, and so does the selected one.
    fn chose_style(&self) {
        let t = self.tool.get_untracked().unwrap_or(0).min(TOOLS.len() - 1);
        if let Some(c) = self.color.get_untracked().ok().flatten() {
            self.tool_colors.borrow_mut()[t] = c;
        }
        let style = self.style(t);
        let Some(view) = self.view() else { return };
        view.set_annotation_style(style);
        if let Some((view, id)) = self.selected()
            && let Some(a) = view.annotation(id)
        {
            let mut changed = a.clone();
            if !matches!(changed.kind, AnnotationKind::Image { .. }) {
                changed.color = style.color;
            }
            match &mut changed.kind {
                AnnotationKind::Ink { width, .. } | AnnotationKind::Shape { width, .. } => {
                    *width = style.width;
                }
                AnnotationKind::FreeText { size, .. } => *size = style.text_size,
                _ => {}
            }
            if changed != a {
                view.update_annotation(id, move |now| *now = changed);
            }
        }
    }

    // ---- View ----

    pub fn zoom_by(&self, delta: f32) {
        if let Some(view) = self.view() {
            let now = view.zoom().get_untracked().unwrap_or(DEFAULT_ZOOM);
            view.set_fit(Fit::Free);
            view.set_zoom((now + delta).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1), None);
        }
    }

    pub fn reset_zoom(self: &Rc<Self>) {
        if let Some(view) = self.view() {
            view.set_fit(Fit::Free);
            view.set_zoom(DEFAULT_ZOOM, None);
            self.say(format!("Zoom reset to {}%", percent(DEFAULT_ZOOM)));
        }
    }

    pub fn fit(self: &Rc<Self>, fit: Fit, name: &str) {
        if let Some(view) = self.view() {
            view.fit_once(fit);
            self.say(format!("Fit {name}"));
        }
    }

    fn apply_book(self: &Rc<Self>, on: bool) {
        self.save_prefs();
        if let Some(view) = self.view() {
            view.set_spread(if on { Spread::Two } else { Spread::Single });
            if on {
                // Both pages of the spread in sight.
                view.fit_once(Fit::Page);
                self.say("Book mode (both sides)");
            }
        }
    }

    pub fn rotate(&self, quarters: i32) {
        if let Some(view) = self.view() {
            const TURNS: [Rotation; 4] = [
                Rotation::None,
                Rotation::Clockwise,
                Rotation::Half,
                Rotation::CounterClockwise,
            ];
            let at = TURNS
                .iter()
                .position(|r| *r == view.rotation())
                .unwrap_or(0) as i32;
            view.set_rotation(TURNS[(at + quarters).rem_euclid(4) as usize]);
        }
    }

    fn recolor(&self) {
        if let Some(view) = self.view() {
            view.set_page_filter(look::page_colors(
                &self.theme.get_untracked().unwrap_or_default(),
                &self.filter.get_untracked().unwrap_or_default(),
                self.brightness.get_untracked().unwrap_or(1.0),
                self.contrast.get_untracked().unwrap_or(1.0),
            ));
        }
    }

    fn restyle(&self) {
        let id = self.theme.get_untracked().unwrap_or_default();
        let theme = look::find(&id).theme(self.scale.get_untracked().unwrap_or(1.0));
        self.app.set_theme(theme);
    }

    pub fn set_theme(self: &Rc<Self>, id: &str) {
        let chosen = look::find(id);
        self.theme.set(chosen.id.to_owned());
        self.restyle();
        self.recolor();
        self.save_prefs();
        self.say(format!("Theme: {} (text + page colors)", chosen.label));
    }

    pub fn cycle_theme(self: &Rc<Self>) {
        let now = self.theme.get_untracked().unwrap_or_default();
        self.set_theme(look::next(&now).id);
    }

    pub fn set_scale(self: &Rc<Self>, scale: f32) {
        self.scale.set(scale);
        self.restyle();
        self.save_prefs();
        self.say(format!("UI scale {}%", percent(scale)));
    }

    pub fn set_filter(self: &Rc<Self>, id: &str) {
        self.filter.set(id.to_owned());
        self.recolor();
        self.say(format!("Page: {}", look::filter_label(id)));
    }

    pub fn toggle_invert(self: &Rc<Self>) {
        let on = self.filter.get_untracked().is_ok_and(|f| f == "invert");
        self.set_filter(if on { "none" } else { "invert" });
    }

    pub fn adjust(self: &Rc<Self>, which: Signal<f32>, name: &str, delta: f32) {
        let value = (which.get_untracked().unwrap_or(1.0) + delta).clamp(0.5, 1.5);
        which.set(value);
        self.recolor();
        self.say(format!("{name} {}%", percent(value)));
    }

    pub fn reset_appearance(self: &Rc<Self>) {
        self.filter.set("none".into());
        self.brightness.set(1.0);
        self.contrast.set(1.0);
        self.recolor();
        self.say("Page appearance reset");
    }

    pub fn set_full_screen(self: &Rc<Self>, on: bool) {
        self.full.set(on);
        self.window.set_fullscreen(on);
        if on {
            self.say("Full screen (Esc or F11 to exit)");
        }
    }

    fn apply_reader(self: &Rc<Self>, on: bool) {
        if on {
            self.finding.set(false);
        }
        self.full.set(false);
        self.window.set_fullscreen(on);
        if !on {
            self.say("Reader mode off");
        }
    }

    pub fn toggle_full_screen(self: &Rc<Self>) {
        if self.reader.get_untracked().unwrap_or(false) {
            self.reader.set(false);
        } else {
            self.set_full_screen(!self.full.get_untracked().unwrap_or(false));
        }
    }

    /// Escape: leaves whatever is on top.
    fn escape(self: &Rc<Self>) {
        if self.finding.get_untracked().unwrap_or(false) {
            self.finding.set(false);
            if let Some(view) = self.view() {
                view.find("");
                view.clear_selection();
            }
        } else if self.tool.get_untracked().unwrap_or(0) != 0 {
            self.tool.set(0);
            self.chose_tool();
        } else if self.reader.get_untracked().unwrap_or(false) {
            self.reader.set(false);
        } else if self.full.get_untracked().unwrap_or(false) {
            self.set_full_screen(false);
        }
    }

    // ---- Going places ----

    pub fn go_to(&self, page: usize) {
        if let Some(view) = self.view() {
            view.go_to_page(page.min(view.page_count().saturating_sub(1)));
        }
    }

    pub fn previous(&self) {
        if let Some(view) = self.view() {
            view.previous_page();
        }
    }

    pub fn next(&self) {
        if let Some(view) = self.view() {
            view.next_page();
        }
    }

    pub fn last(&self) {
        self.go_to(usize::MAX);
    }

    pub fn ask_page(self: &Rc<Self>) {
        let Some(view) = self.view() else { return };
        let total = view.page_count();
        let now = view.current_page().get_untracked().unwrap_or(0) + 1;
        dialogs::prompt(
            self,
            "Go to Page".into(),
            &format!("Page (1–{total})"),
            now.to_string(),
            move |shell, text| match text.trim().parse::<usize>() {
                Ok(n) if (1..=total).contains(&n) => shell.go_to(n - 1),
                _ => shell.say(format!("There is no page {}", text.trim())),
            },
        );
    }

    pub fn find(self: &Rc<Self>) {
        if self.current().is_none() {
            return;
        }
        self.finding.set(true);
        let shell = Rc::downgrade(self);
        // The bar is built on the next frame.
        self.ui.after(std::time::Duration::ZERO, move || {
            let field = shell.upgrade().and_then(|s| s.find_field.borrow().clone());
            if let Some(field) = field {
                field.el().focus();
                field.select_all();
            }
        });
    }

    // ---- The status line ----

    /// What the status line says when no message is passing.
    pub fn summary(&self) -> String {
        self.changed.get();
        let theme = look::find(&self.theme.get()).label;
        let Some(open) = self.current() else {
            return "Ready — Open PDF, EPUB, XPS, CBZ…".into();
        };
        let total = open.view.page_count();
        let page = open.view.current_page().get() + 1;
        let book = self.book.get();
        let name = file_name(&open.path);
        let kind = open
            .path
            .extension()
            .map_or_else(|| "PDF".into(), |e| e.to_string_lossy().to_uppercase());
        let dirty = if self.dirty.get() { " •" } else { "" };
        let pages = match (book && page < total).then_some(page + 1) {
            Some(other) => format!("Pages {page}–{other}/{total}"),
            None => format!("Page {page}/{total}"),
        };
        let zoom = percent(open.view.zoom().get());
        let mode = if book { "Book" } else { "Single" };
        let mut line = format!("{name}{dirty}  |  {kind}  |  {pages}  |  Zoom {zoom}%  |  {mode}");
        let filter = self.filter.get();
        if filter != "none" {
            line += &format!("  |  {}", look::filter_label(&filter));
        }
        let (b, c) = (self.brightness.get(), self.contrast.get());
        if (b - 1.0).abs() > 0.01 || (c - 1.0).abs() > 0.01 {
            line += &format!("  |  B{}/C{}", percent(b), percent(c));
        }
        line + &format!("  |  {theme}")
    }

    fn title(&self) -> String {
        self.changed.get();
        match self.current() {
            Some(open) => {
                let dirty = if self.dirty.get() { " •" } else { "" };
                format!("{}{dirty} — {NAME}", file_name(&open.path))
            }
            None => format!("{NAME} {VERSION}"),
        }
    }

    pub fn has_changes(&self) -> bool {
        self.dirty.get_untracked().unwrap_or(false)
    }
}

// ---- Commands, menus and the toolbar ----

type Act = fn(&Handle);

/// Every command: id, label, shortcuts, and what it does.
const COMMANDS: &[(&str, &str, &[&str], Act)] = &[
    ("open", "Open…", &["Primary+O"], |s| s.choose_file()),
    ("save", "Save", &["Primary+S"], |s| s.save()),
    ("save-as", "Save As…", &[], |s| s.save_as()),
    ("close", "Close Document", &["Primary+W"], |s| {
        s.close_document()
    }),
    ("quit", "Quit", &["Primary+Q"], |s| s.app.quit()),
    ("undo", "Undo", &["Primary+Z"], |s| s.undo()),
    ("redo", "Redo", &["Primary+Y", "Primary+Shift+Z"], |s| s.redo()),
    ("add-text", "Add Text…", &["Primary+T"], |s| s.add_text()),
    ("add-image", "Add Image…", &["Primary+Shift+P"], |s| s.add_image()),
    ("comment", "Comment on Mark…", &[], |s| s.comment_selected()),
    ("delete-mark", "Delete Mark", &[], |s| s.delete_selected()),
    ("edit-tools", "Edit Tools", &["Primary+E"], |s| {
        s.editing.update(|on| *on = !*on)
    }),
    ("thumbnails", "Page Thumbnails", &["F4"], |s| {
        s.thumbs.update(|on| *on = !*on)
    }),
    ("rotate-page-right", "Rotate Page Right", &["Primary+Alt+R"], |s| {
        s.rotate_page(1)
    }),
    ("rotate-page-left", "Rotate Page Left", &["Primary+Alt+Shift+R"], |s| {
        s.rotate_page(-1)
    }),
    ("insert-blank", "Insert Blank Page", &[], |s| s.insert_blank()),
    ("duplicate-page", "Duplicate Page", &[], |s| s.duplicate_page()),
    ("insert-file", "Insert Pages from File…", &[], |s| {
        s.choose_insert()
    }),
    ("move-page-up", "Move Page Up", &["Primary+Alt+PageUp"], |s| {
        s.move_page(false)
    }),
    ("move-page-down", "Move Page Down", &["Primary+Alt+PageDown"], |s| {
        s.move_page(true)
    }),
    ("delete-page", "Delete Page", &[], |s| s.delete_page()),
    ("extract-page", "Extract Page…", &[], |s| s.choose_extract()),
    ("find", "Find…", &["Primary+F"], |s| s.find()),
    ("zoom-in", "Zoom In", &["Primary+=", "Primary++"], |s| {
        s.zoom_by(COARSE)
    }),
    ("zoom-out", "Zoom Out", &["Primary+-"], |s| {
        s.zoom_by(-COARSE)
    }),
    (
        "fine-in",
        "Fine Zoom In (1%)",
        &["Primary+Shift+=", "Primary+Alt+="],
        |s| s.zoom_by(FINE),
    ),
    (
        "fine-out",
        "Fine Zoom Out (1%)",
        &["Primary+Shift+-", "Primary+Alt+-"],
        |s| s.zoom_by(-FINE),
    ),
    ("reset-zoom", "Reset Zoom", &["Primary+0"], |s| {
        s.reset_zoom()
    }),
    ("fit-width", "Fit Width", &["Primary+1"], |s| {
        s.fit(Fit::Width, "width")
    }),
    ("fit-page", "Fit Page", &["Primary+2"], |s| {
        s.fit(Fit::Page, "page")
    }),
    ("fit-height", "Fit Height", &["Primary+3"], |s| {
        s.fit(Fit::Height, "height")
    }),
    ("book", "Book Mode", &["Primary+B"], |s| {
        s.book.update(|on| *on = !*on)
    }),
    ("full-screen", "Full Screen", &["F11"], |s| {
        s.toggle_full_screen()
    }),
    ("rotate-right", "Rotate Right", &["Primary+R"], |s| {
        s.rotate(1)
    }),
    ("rotate-left", "Rotate Left", &["Primary+Shift+R"], |s| {
        s.rotate(-1)
    }),
    ("cycle-theme", "Cycle Theme", &["Primary+Shift+T"], |s| {
        s.cycle_theme()
    }),
    (
        "high-contrast",
        "High Contrast",
        &["Primary+Shift+H"],
        |s| s.set_theme("high_contrast"),
    ),
    ("sepia", "Sepia (paper)", &["Primary+Shift+S"], |s| {
        s.set_theme("sepia")
    }),
    ("night", "Night (OLED)", &["Primary+Shift+N"], |s| {
        s.set_theme("night")
    }),
    ("invert", "Invert Page", &["Primary+Shift+I"], |s| {
        s.toggle_invert()
    }),
    (
        "brighter",
        "Brighter page",
        &["Primary+Shift+ArrowUp"],
        |s| s.adjust(s.brightness, "Brightness", 0.05),
    ),
    ("dimmer", "Dimmer page", &["Primary+Shift+ArrowDown"], |s| {
        s.adjust(s.brightness, "Brightness", -0.05)
    }),
    (
        "more-contrast",
        "More contrast",
        &["Primary+Alt+ArrowUp"],
        |s| s.adjust(s.contrast, "Contrast", 0.05),
    ),
    (
        "less-contrast",
        "Less contrast",
        &["Primary+Alt+ArrowDown"],
        |s| s.adjust(s.contrast, "Contrast", -0.05),
    ),
    (
        "reset-appearance",
        "Reset page appearance",
        &["Primary+Shift+0"],
        |s| s.reset_appearance(),
    ),
    ("redraw", "Redraw Page", &["F5"], |s| {
        if let Some(view) = s.view() {
            view.document_changed();
        }
    }),
    // These keys work wherever the focus is. A text field, or the page view scrolling a
    // zoomed page, takes them first.
    (
        "previous",
        "Previous Page",
        &[
            "ArrowLeft",
            "PageUp",
            "Shift+Space",
            "Alt+ArrowLeft",
            "Primary+PageUp",
        ],
        |s| s.previous(),
    ),
    (
        "next",
        "Next Page",
        &[
            "ArrowRight",
            "PageDown",
            "Space",
            "Alt+ArrowRight",
            "Primary+PageDown",
        ],
        |s| s.next(),
    ),
    ("first", "First Page", &["Home", "Primary+Home"], |s| {
        s.go_to(0)
    }),
    ("last", "Last Page", &["End", "Primary+End"], |s| s.last()),
    ("go-to", "Go to Page…", &["Primary+G"], |s| s.ask_page()),
    // Leaves the find bar, reader mode or full screen.
    ("leave", "Leave", &["Escape"], |s| {
        s.escape();
    }),
    ("check-updates", "Check for Updates…", &[], |s| {
        update::check_now(s)
    }),
    ("about", "About", &[], |s| dialogs::about(s)),
    ("shortcuts", "Keyboard Shortcuts", &[], |s| {
        dialogs::shortcuts(s)
    }),
];

fn register(shell: &Handle) {
    let primary = if shell.ui.platform() == Platform::Apple {
        "Cmd"
    } else {
        "Ctrl"
    };
    for (id, label, keys, act) in COMMANDS {
        let chords = keys
            .iter()
            .filter_map(|k| k.replace("Primary", primary).parse::<Chord>().ok())
            .collect();
        let weak = Rc::downgrade(shell);
        let act = *act;
        shell.commands.add(id, *label, chords, None, move || {
            if let Some(shell) = weak.upgrade() {
                act(&shell);
            }
        });
    }
    // Holding the key keeps going.
    for id in [
        "zoom-in", "zoom-out", "fine-in", "fine-out", "previous", "next", "brighter", "dimmer",
    ] {
        shell.commands.set_repeats(id, true);
    }
}

fn menus(shell: &Handle) -> Vec<MenuItem> {
    let item = |id: &str| shell.commands.menu_item(id);
    let items = |ids: &[&str]| -> Vec<MenuItem> {
        ids.iter()
            .map(|id| {
                if id.is_empty() {
                    MenuItem::separator()
                } else {
                    item(id)
                }
            })
            .collect()
    };
    let themes = look::LOOKS
        .iter()
        .map(|l| {
            let (s, s2, id) = (shell.clone(), shell.clone(), l.id);
            MenuItem::radio(
                l.label,
                move || s.theme.get() == id,
                move || s2.set_theme(id),
            )
        })
        .collect();
    let mut appearance: Vec<MenuItem> = look::FILTERS
        .iter()
        .map(|(id, label)| {
            let (s, s2, id) = (shell.clone(), shell.clone(), *id);
            MenuItem::radio(
                *label,
                move || s.filter.get() == id,
                move || s2.set_filter(id),
            )
        })
        .collect();
    appearance.push(MenuItem::separator());
    appearance.extend(items(&[
        "brighter",
        "dimmer",
        "more-contrast",
        "less-contrast",
        "reset-appearance",
    ]));
    let scales = SCALES
        .iter()
        .map(|(label, scale)| {
            let (s, s2, scale) = (shell.clone(), shell.clone(), *scale);
            MenuItem::radio(
                *label,
                move || (s.scale.get() - scale).abs() < 0.001,
                move || s2.set_scale(scale),
            )
        })
        .collect();

    let (b, b2) = (shell.clone(), shell.clone());
    let (f, f2) = (shell.clone(), shell.clone());
    let mut view = items(&[
        "zoom-in",
        "zoom-out",
        "fine-in",
        "fine-out",
        "reset-zoom",
        "",
        "fit-width",
        "fit-page",
        "fit-height",
        "",
    ]);
    view.push(
        MenuItem::check("Book Mode", move || b.book.get(), move |on| b2.book.set(on))
            .shortcut("Ctrl+B"),
    );
    view.push(
        MenuItem::check(
            "Full Screen",
            move || f.full.get(),
            move |on| f2.set_full_screen(on),
        )
        .shortcut("F11"),
    );
    view.extend(items(&["", "rotate-right", "rotate-left", ""]));
    view.push(MenuItem::submenu("Visibility Theme", themes));
    view.extend(items(&[
        "cycle-theme",
        "high-contrast",
        "sepia",
        "night",
        "",
    ]));
    view.push(MenuItem::submenu("Page Appearance", appearance));
    view.extend(items(&["invert", ""]));
    let (t, t2) = (shell.clone(), shell.clone());
    view.push(
        MenuItem::check(
            "Page Thumbnails",
            move || t.thumbs.get(),
            move |on| t2.thumbs.set(on),
        )
        .shortcut("F4"),
    );
    view.push(MenuItem::submenu("UI Scale", scales));
    view.push(item("redraw"));

    let (a, a2) = (shell.clone(), shell.clone());
    let mut help = items(&["about", "check-updates"]);
    help.push(MenuItem::check(
        "Install Updates Automatically",
        move || a.auto_update.get(),
        move |on| {
            a2.auto_update.set(on);
            a2.save_prefs();
            // Turning it on takes the update already found.
            if on && matches!(a2.update.get_untracked(), Ok(UpdateState::Available(_))) {
                update::download(&a2);
            }
        },
    ));
    help.push(item("shortcuts"));

    vec![
        MenuItem::submenu(
            "File",
            items(&["open", "save", "save-as", "close", "", "quit"]),
        ),
        MenuItem::submenu(
            "Edit",
            items(&[
                "undo",
                "redo",
                "",
                "add-text",
                "add-image",
                "comment",
                "delete-mark",
                "",
                "edit-tools",
                "find",
            ]),
        ),
        MenuItem::submenu(
            "Page",
            items(&[
                "rotate-page-right",
                "rotate-page-left",
                "",
                "insert-blank",
                "duplicate-page",
                "insert-file",
                "",
                "move-page-up",
                "move-page-down",
                "",
                "delete-page",
                "extract-page",
            ]),
        ),
        MenuItem::submenu("View", view),
        MenuItem::submenu("Go", items(&["previous", "next", "first", "last", "go-to"])),
        MenuItem::submenu("Help", help),
    ]
}

/// A quiet toolbar button with a tooltip.
fn tool_button(shell: &Handle, label: &str, tip: &str, act: Act) -> El {
    let weak = Rc::downgrade(shell);
    let el = w::button(&shell.ui, label.to_owned(), move || {
        if let Some(shell) = weak.upgrade() {
            act(&shell);
        }
    })
    .variant("quiet");
    w::tooltip(&el, tip.to_owned());
    el
}

fn toolbar(shell: &Handle) -> El {
    let ui = &shell.ui;
    let button = |label: &str, tip: &str, act: Act| tool_button(shell, label, tip, act);
    let zoom = shell.clone();
    let book_button = w::toggle_button(ui, "Book", shell.book);
    w::tooltip(&book_button, "Book mode — two pages side by side (Ctrl+B)");
    let reader_button = w::toggle_button(ui, "Reader", shell.reader);
    w::tooltip(
        &reader_button,
        "Reader mode — only the page; tap the edges to turn (Esc to leave)",
    );
    w::wrap(ui)
        .gap(remedy_ui::view::Space::S1)
        .padding(remedy_ui::view::Space::S1)
        .align(Align::Center)
        .child(button("Open", "Open document (Ctrl+O)", |s| {
            s.choose_file()
        }))
        .child(button("Save", "Save (Ctrl+S)", |s| s.save()))
        .child(w::divider(ui, true))
        .child(button(
            "Zoom −",
            "Zoom out 15% (Ctrl+-); Ctrl+wheel for 1%",
            |s| s.zoom_by(-COARSE),
        ))
        .child(
            w::text(ui, move || {
                zoom.changed.get();
                let now = zoom.view().map_or(DEFAULT_ZOOM, |v| v.zoom().get());
                format!("{}%", percent(now))
            })
            .data_text(),
        )
        .child(button(
            "Zoom +",
            "Zoom in 15% (Ctrl++); Ctrl+wheel for 1%",
            |s| s.zoom_by(COARSE),
        ))
        .child(button("Reset", "Reset zoom (Ctrl+0)", |s| s.reset_zoom()))
        .child(button("Fit W", "Fit width (Ctrl+1)", |s| {
            s.fit(Fit::Width, "width")
        }))
        .child(button("Fit", "Fit page (Ctrl+2)", |s| {
            s.fit(Fit::Page, "page")
        }))
        .child(w::divider(ui, true))
        .child(book_button)
        .child(button(
            "Theme",
            "Cycle visibility theme (Ctrl+Shift+T)",
            |s| s.cycle_theme(),
        ))
        .child(button("Find", "Find (Ctrl+F)", |s| s.find()))
        .child(reader_button)
        .child(w::divider(ui, true))
        .child({
            let edit = w::toggle_button(ui, "Edit", shell.editing);
            w::tooltip(&edit, "Edit tools: highlight, draw, notes, text, shapes (Ctrl+E)");
            edit
        })
        .child({
            let pages = w::toggle_button(ui, "Pages", shell.thumbs);
            w::tooltip(&pages, "Page thumbnails (F4)");
            pages
        })
}

/// The editing tools, their color and size, and what acts on the selected mark.
fn tools_bar(shell: &Handle) -> El {
    let ui = &shell.ui;
    let button = |label: &str, tip: &str, act: Act| tool_button(shell, label, tip, act);
    let names: Vec<&str> = TOOLS.iter().map(|t| t.0).collect();
    let tools = w::segmented(ui, "Tool", &names, shell.tool);
    let swatches = Signal::new(
        COLORS
            .iter()
            .map(|(name, [r, g, b])| Swatch::new(Color::rgba8(*r, *g, *b, 255), *name))
            .collect(),
    );
    let colors = remedy_ui::extra::color_swatch_grid(
        ui,
        "Color",
        swatches,
        shell.color,
        SwatchOptions::default().columns(COLORS.len()).size(20.0),
    );
    let sizes: Vec<&str> = SIZES.iter().map(|s| s.0).collect();
    let sizes = w::segmented(ui, "Size", &sizes, shell.size);
    let (tool, style) = (Rc::downgrade(shell), Rc::downgrade(shell));
    let (chosen, color, size) = (shell.tool, shell.color, shell.size);
    // The first run only reads: the bar is built again when shown, and that changes nothing.
    let first = Cell::new(true);
    let first_style = Cell::new(true);
    w::wrap(ui)
        .gap(remedy_ui::view::Space::S1)
        .padding(remedy_ui::view::Space::S1)
        .align(Align::Center)
        .child(tools)
        .child(w::divider(ui, true))
        .child(colors)
        .child(sizes)
        .child(w::divider(ui, true))
        .child(button("Image…", "Place a picture (Ctrl+Shift+P)", |s| s.add_image()))
        .child(button("Comment", "Comment on the selected mark (Enter)", |s| {
            s.comment_selected()
        }))
        .child(button("Delete", "Delete the selected mark (Delete)", |s| {
            s.delete_selected()
        }))
        .child(button("Undo", "Undo (Ctrl+Z)", |s| s.undo()))
        .child(button("Redo", "Redo (Ctrl+Y)", |s| s.redo()))
        .bind(move || {
            chosen.get();
            if !first.replace(false)
                && let Some(shell) = tool.upgrade()
            {
                shell.chose_tool();
            }
        })
        .bind(move || {
            color.get();
            size.get();
            if !first_style.replace(false)
                && let Some(shell) = style.upgrade()
            {
                shell.chose_style();
            }
        })
}

fn find_bar(shell: &Handle) -> El {
    let ui = shell.ui.clone();
    let field = w::text_input(&ui, "Find in document").placeholder("Find in document…");
    let weak = Rc::downgrade(shell);
    let asked: Rc<RefCell<String>> = Rc::default();
    let source = field.clone();
    let field = field.on_submit(move || {
        let Some(view) = weak.upgrade().and_then(|s| s.view()) else {
            return;
        };
        let text = source.value().trim().to_owned();
        // Enter again goes to the next match.
        if *asked.borrow() == text {
            view.find_next();
        } else {
            asked.borrow_mut().clone_from(&text);
            view.find(&text);
        }
    });
    *shell.find_field.borrow_mut() = Some(field.clone());
    let step = |forward: bool| {
        let weak = Rc::downgrade(shell);
        move || {
            if let Some(view) = weak.upgrade().and_then(|s| s.view()) {
                if forward {
                    view.find_next();
                } else {
                    view.find_previous();
                }
            }
        }
    };
    let status = shell.clone();
    let close = Rc::downgrade(shell);
    w::row(&ui)
        .gap(remedy_ui::view::Space::S2)
        .padding(remedy_ui::view::Space::S2)
        .align(Align::Center)
        .child(field.el().grow(1.0))
        .child(w::icon_button(
            &ui,
            w::Icon::ChevronUp,
            "Previous match",
            step(false),
        ))
        .child(w::icon_button(
            &ui,
            w::Icon::ChevronDown,
            "Next match",
            step(true),
        ))
        .child(
            w::text(&ui, move || {
                status.changed.get();
                let Some(view) = status.view() else {
                    return String::new();
                };
                let found = view.search_status().get();
                match (found.query.is_empty(), found.matches, found.done) {
                    (true, ..) => String::new(),
                    (_, 0, false) => "Searching…".into(),
                    (_, 0, true) => "No matches".into(),
                    (_, 1, true) => "1 match".into(),
                    (_, n, _) => match found.current {
                        Some(at) => format!("{} of {n}", at + 1),
                        None => format!("{n} matches"),
                    },
                }
            })
            .width(96.0),
        )
        .child(w::icon_button(
            &ui,
            w::Icon::Close,
            "Close find (Esc)",
            move || {
                if let Some(shell) = close.upgrade() {
                    shell.escape();
                }
            },
        ))
}

fn navigator(shell: &Handle) -> El {
    let ui = &shell.ui;
    let field = w::text_input(ui, "Page number");
    let weak = Rc::downgrade(shell);
    let source = field.clone();
    let field = field.on_submit(move || {
        let Some(shell) = weak.upgrade() else { return };
        match source.value().trim().parse::<usize>() {
            Ok(n) if n >= 1 => shell.go_to(n - 1),
            _ => shell.say("Type a page number"),
        }
    });
    // The field follows the page shown.
    let (shown, writer) = (shell.clone(), field.clone());
    let input = field.el().width(72.0).bind(move || {
        shown.changed.get();
        let page = shown.view().map_or(1, |v| v.current_page().get() + 1);
        writer.set_value(&page.to_string());
    });
    let total = shell.clone();
    let button = |label: &str, act: Act| {
        let weak = Rc::downgrade(shell);
        w::button(ui, label.to_owned(), move || {
            if let Some(shell) = weak.upgrade() {
                act(&shell);
            }
        })
    };
    w::row(ui)
        .gap(remedy_ui::view::Space::S2)
        .padding(remedy_ui::view::Space::S1)
        .align(Align::Center)
        .justify(remedy_ui::layout::Justify::Center)
        .child(button("◀ Prev", |s| s.previous()))
        .child(w::text(ui, "Page"))
        .child(input)
        .child(w::text(ui, move || {
            total.changed.get();
            format!("/ {}", total.view().map_or(1, |v| v.page_count()))
        }))
        .child(button("Next ▶", |s| s.next()).variant("primary"))
}

fn empty(ui: &Ui) -> El {
    let hint = if cfg!(target_os = "android") {
        "Hold a page to add text"
    } else {
        "Or drop a document here. Double-click a page to add text."
    };
    w::empty_state(ui, "Open a PDF, EPUB, DOCX or image to begin", hint).grow(1.0)
}

fn footer(shell: &Handle) -> El {
    let ui = &shell.ui;
    let status = shell.clone();
    let line = w::text(ui, move || {
        status.message.get().unwrap_or_else(|| status.summary())
    })
    .variant("muted");
    let (busy, loading) = (shell.busy, shell.loading);
    let working = remedy_ui::view::show(ui, move || busy.get() || loading.get(), {
        let ui = ui.clone();
        move || w::spinner(&ui, "Working…")
    });
    w::row(ui)
        .gap(remedy_ui::view::Space::S2)
        .padding(remedy_ui::view::Space::S1)
        .align(Align::Center)
        .child(working)
        .child(line)
}

/// Fills a window with the app. `first` is a file to open at once.
pub fn build(app: &App, ui: &Ui, window: &Window, first: Option<PathBuf>) -> Handle {
    let prefs: Prefs = app
        .persist_store()
        .and_then(|s| s.load(&prefs_key()).ok().flatten())
        .unwrap_or_default();
    let shell = Rc::new(Shell {
        app: app.clone(),
        window: window.clone(),
        ui: ui.clone(),
        open: RefCell::new(None),
        changed: Signal::new(0),
        dirty: Signal::new(false),
        theme: Signal::new(prefs.theme),
        scale: Signal::new(prefs.scale.clamp(0.85, 1.75)),
        book: Signal::new(prefs.book),
        filter: Signal::new("none".into()),
        brightness: Signal::new(1.0),
        contrast: Signal::new(1.0),
        reader: Signal::new(false),
        full: Signal::new(false),
        finding: Signal::new(false),
        busy: Signal::new(false),
        message: Signal::new(None),
        said: Cell::new(0),
        commands: Commands::new(),
        update: Signal::new(UpdateState::Idle),
        auto_update: Signal::new(prefs.auto_update),
        update_failures: Cell::new(0),
        update_asked: Cell::new(false),
        release: RefCell::new(None),
        downloaded: RefCell::new(None),
        loading: Signal::new(false),
        open_request: Cell::new(0),
        recovering: Cell::new(false),
        update_checking: Cell::new(false),
        update_check_visible: Cell::new(false),
        revision: Cell::new(0),
        saved: RefCell::new((0, Vec::new())),
        recovered: Cell::new(false),
        shown: Cell::new(0),
        tool: Signal::new(0),
        tool_colors: RefCell::new(TOOLS.map(|t| t.2)),
        color: Signal::new(Some(TOOLS[0].2)),
        size: Signal::new(1),
        editing: Signal::new(prefs.tools),
        thumbs: Signal::new(prefs.thumbs),
        stage: RefCell::new(None),
        find_field: RefCell::new(None),
    });
    register(&shell);
    shell.commands.attach(ui);
    shell.restyle();

    let reader = shell.reader;
    let chrome = move || !reader.get();
    let owner = shell.clone();
    let menu = remedy_ui::view::show(ui, chrome, {
        let (ui, shell) = (ui.clone(), Rc::downgrade(&shell));
        move || match shell.upgrade() {
            Some(shell) => w::menu_bar(&ui, menus(&shell)),
            None => w::row(&ui),
        }
    });
    let tools = remedy_ui::view::show(ui, chrome, {
        let (ui, shell) = (ui.clone(), Rc::downgrade(&shell));
        move || shell.upgrade().map_or_else(|| w::row(&ui), |s| toolbar(&s))
    });
    let banner = remedy_ui::view::show(ui, chrome, {
        let (ui, shell) = (ui.clone(), Rc::downgrade(&shell));
        move || {
            shell
                .upgrade()
                .map_or_else(|| w::row(&ui), |s| update::banner(&s, &ui))
        }
    });
    let editing = shell.editing;
    let edit_tools = remedy_ui::view::show(ui, move || chrome() && editing.get(), {
        let (ui, shell) = (ui.clone(), Rc::downgrade(&shell));
        move || shell.upgrade().map_or_else(|| w::row(&ui), |s| tools_bar(&s))
    });
    let finder = shell.clone();
    let finding = shell.finding;
    let find = remedy_ui::view::show(ui, move || finding.get(), move || find_bar(&finder));
    let stage = w::column(ui).grow(1.0).fill_width().child(empty(ui));
    *shell.stage.borrow_mut() = Some(stage.clone());
    // The mouse's side buttons turn pages.
    let weak = Rc::downgrade(&shell);
    let stage = stage.on_pointer(move |e| {
        let Some(shell) = weak.upgrade() else {
            return false;
        };
        if e.phase != PointerPhase::Down {
            return false;
        }
        if e.buttons.contains(Buttons::BACK) {
            shell.previous();
        } else if e.buttons.contains(Buttons::FORWARD) {
            shell.next();
        } else {
            return false;
        }
        true
    });
    let nav = remedy_ui::view::show(ui, chrome, {
        let (ui, shell) = (ui.clone(), Rc::downgrade(&shell));
        move || {
            shell
                .upgrade()
                .map_or_else(|| w::row(&ui), |s| navigator(&s))
        }
    });
    let footer = remedy_ui::view::show(ui, chrome, {
        let (ui, shell) = (ui.clone(), Rc::downgrade(&shell));
        move || shell.upgrade().map_or_else(|| w::row(&ui), |s| footer(&s))
    });

    let title = shell.clone();
    // A document dropped on the window opens, as if picked in Open.
    let (accepts, drops) = (Rc::downgrade(&shell), Rc::downgrade(&shell));
    let dropped = |drag: &remedy_ui::view::Drag| -> Option<PathBuf> {
        drag.data.files.iter().find(|p| opens(p) && p.is_file()).cloned()
    };
    let root = w::column(ui)
        .grow(1.0)
        .fill_width()
        .on_drop(
            move |drag, _| {
                let idle = |s: Handle| !s.busy.get_untracked().unwrap_or(false);
                let open = accepts.upgrade().is_some_and(idle);
                if open && !drag.from_this_app() && dropped(drag).is_some() {
                    DropEffect::Copy
                } else {
                    DropEffect::None
                }
            },
            move |drag, _, _| {
                if let (Some(shell), Some(path)) = (drops.upgrade(), dropped(drag)) {
                    shell.open_path(path);
                }
            },
        )
        .child(menu)
        .child(tools)
        .child(edit_tools)
        .child(banner)
        .child(find)
        .child(stage)
        .child(nav)
        .child(footer);
    // What was last applied to the window and the pages, for Book and Reader mode.
    let applied = Cell::new((shell.book.get_untracked().unwrap_or(false), false));
    let book = shell.book;
    let (dirty, busy, loading) = (shell.dirty, shell.busy, shell.loading);
    // Unsaved follows the annotations, whatever changed them (a tool, undo, a dialog).
    let (watch, changed) = (Rc::downgrade(&shell), shell.changed);
    let root = root.bind(move || {
        changed.get();
        let Some(shell) = watch.upgrade() else { return };
        if let Some(view) = shell.view() {
            let _ = view.annotations().get();
        }
        shell.refresh_dirty();
    });
    // The bars are remembered however they were turned on; hiding the tools puts them down.
    let (bars, editing, thumbs) = (Rc::downgrade(&shell), shell.editing, shell.thumbs);
    let root = root.bind(move || {
        let (on, _) = (editing.get(), thumbs.get());
        let Some(shell) = bars.upgrade() else { return };
        shell.save_prefs();
        if !on && shell.tool.get_untracked().unwrap_or(0) != 0 {
            shell.tool.set(0);
            shell.chose_tool();
        }
    });
    let waiting = Rc::downgrade(&shell);
    let root = root.bind(move || {
        if !dirty.get() && !busy.get() && !loading.get() {
            let weak = waiting.clone();
            if let Some(shell) = waiting.upgrade() {
                shell.ui.after(std::time::Duration::ZERO, move || {
                    if let Some(shell) = weak.upgrade() {
                        update::install_when_safe(&shell);
                    }
                });
            }
        }
    });
    ui.root().child(root.bind(move || {
        let now = (book.get(), reader.get());
        let was = applied.replace(now);
        if was != now {
            let weak = Rc::downgrade(&title);
            // After this update: applying changes more of the window.
            title.ui.after(std::time::Duration::ZERO, move || {
                let Some(shell) = weak.upgrade() else { return };
                if was.0 != now.0 {
                    shell.apply_book(now.0);
                }
                if was.1 != now.1 {
                    shell.apply_reader(now.1);
                }
            });
        }
        let text = title.title();
        title.window.set_title(text);
        // The window holds the app's state for as long as it is open.
        let _ = &owner;
    }));

    let weak = Rc::downgrade(&shell);
    window.on_close_request(move |reason| {
        let Some(shell) = weak.upgrade() else {
            return true;
        };
        shell.remember_place();
        if !shell.has_changes() {
            return true;
        }
        shell.keeping_changes("Save before quitting?", move |shell| {
            shell.dirty.set(false);
            match reason {
                CloseReason::Quit => shell.app.quit_now(),
                _ => shell.window.close(),
            }
        });
        false
    });

    let mut first = first;
    let mut resume = None;
    if let Some(data) = app.data_dir()
        && let Some(note) = recovery::read(&data)
    {
        let updated = note
            .updated
            .as_deref()
            .is_some_and(|v| v.trim_start_matches('v') == VERSION);
        // A note an update left is only for the version it installed.
        if note.updated.is_none() || updated {
            if updated {
                shell.say(format!("Updated to v{VERSION}"));
            }
            if let Some(path) = note.path.as_ref().filter(|p| p.is_file()) {
                first = Some(path.clone());
                shell.recovering.set(note.unsaved);
                resume = Some(note);
            }
        }
        if !shell.recovering.get() {
            recovery::forget(&data);
        }
    }
    // Phones end apps out of sight without a word; this is the last moment to keep things.
    if cfg!(target_os = "android") {
        let weak = Rc::downgrade(&shell);
        app.on_leaving(move || {
            if let Some(shell) = weak.upgrade() {
                shell.remember_place();
                recovery::note(&shell, None);
            }
        });
        let weak = Rc::downgrade(&shell);
        app.on_return(move || {
            if let Some(shell) = weak.upgrade()
                && !shell.recovering.get()
                && let Some(data) = shell.app.data_dir()
            {
                // Back without having been ended: this run still owns its edits.
                recovery::forget(&data);
            }
        });
    }
    if let Some(path) = first {
        shell.begin_load(path, resume);
    }
    shell
}

/// Runs the app: `first` is a document to open, `update_now` looks for an update at once.
pub fn launch(first: Option<PathBuf>, update_now: bool) -> Result<(), String> {
    let config = remedy_ui::AppConfig::new(NAME).app_id("com.ahmidarrow.remedypdf");
    remedy_ui::run(config, move |app| {
        let spec = remedy_ui::WindowSpec::new(NAME)
            .size(1100.0, 800.0)
            .min_size(320.0, 480.0)
            .persist_geometry("main");
        let handle = app.clone();
        app.open(spec, move |ui, window| {
            let shell = build(&handle, ui, window, first);
            // Tests build the window without this, so they never reach the network.
            update::start(&shell, update_now);
        });
    })
    .map_err(|e| e.to_string())
}

/// True for a file the app opens, by its extension.
pub fn opens(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| EXTENSIONS.iter().any(|k| e.eq_ignore_ascii_case(k)))
}
