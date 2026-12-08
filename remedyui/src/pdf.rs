//! PDF documents on PDFium. Points everywhere here are the page as displayed: origin top-left,
//! y down, the page's own /Rotate already applied (what `PageSource` and the Python app use).

use crate::marks::{self, Map};
use crate::secure;
use crate::source::{Pages, Tiles};
use lopdf::Permissions;
use pdfium_render::prelude::*;
use remedy_ui::core::{Rect, Size};
use remedy_ui::pages::{Annotation, PageText, TextRun};
use remedy_ui::paint::Image;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

#[derive(Debug)]
pub enum Error {
    /// Protected, and the password is missing or wrong.
    Password,
    /// No pages.
    Empty,
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Password => f.write_str("a password is needed, or it is wrong"),
            Error::Empty => f.write_str("the document has no pages"),
            Error::Other(why) => f.write_str(why),
        }
    }
}
impl std::error::Error for Error {}

pub(crate) fn other(e: impl std::fmt::Display) -> Error {
    Error::Other(e.to_string())
}

/// Where PDFium is loaded from. On Windows it ships beside the executable. It is never
/// searched for in the working directory, where a document's folder could plant one.
#[cfg(windows)]
fn library_path() -> Result<PathBuf, String> {
    let mut dir = std::env::current_exe().map_err(|e| e.to_string())?;
    dir.pop();
    let mut path = Pdfium::pdfium_platform_library_name_at_path(&dir);
    if cfg!(debug_assertions) && !path.exists() {
        path = Pdfium::pdfium_platform_library_name_at_path(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/pdfium"
        ));
    }
    Ok(path)
}

/// In the APK, where the system finds the app's own libraries by name.
#[cfg(target_os = "android")]
fn library_path() -> Result<PathBuf, String> {
    Ok(PathBuf::from("libpdfium.so"))
}

/// On Linux the library is part of the program, so that an update replacing the one signed
/// file replaces both. It is written once to the person's cache, under its checksum.
#[cfg(target_os = "linux")]
fn library_path() -> Result<PathBuf, String> {
    use sha2::Digest as _;
    const LIBRARY: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/pdfium/linux-x64/libpdfium.so"
    ));
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .ok_or("there is no cache folder (HOME is not set)")?;
    let digest: String = sha2::Sha256::digest(LIBRARY)
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    let folder = cache.join("remedypdf");
    let path = folder.join(format!("libpdfium-{digest}.so"));
    // A file that is not exactly the library (cut short, or changed) is written again.
    if !std::fs::read(&path).is_ok_and(|found| found == LIBRARY) {
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        crate::secure::write_atomic(&path, LIBRARY).map_err(|e| e.to_string())?;
    }
    Ok(path)
}

fn library() -> Result<&'static Pdfium, Error> {
    static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();
    PDFIUM
        .get_or_init(|| {
            Pdfium::bind_to_library(library_path()?)
                .map(Pdfium::new)
                .map_err(|e| format!("PDFium did not load: {e}"))
        })
        .as_ref()
        .map_err(|e| Error::Other(e.clone()))
}

pub struct PdfFile {
    doc: Mutex<PdfDocument<'static>>,
    /// Cached: the UI thread asks while a worker may hold the document.
    sizes: Mutex<Vec<Size>>,
    /// Set when the file was opened with a password; saving protects it again.
    protection: Option<(String, Permissions)>,
    /// The text marks and notes taken off the pages when the file was read.
    found: Vec<Annotation>,
}

/// Pixels per point used to convert coordinates through PDFium's integer pixel space.
const PRECISION: f32 = 100.0;

fn px(points: f32) -> Pixels {
    (points * PRECISION).round() as Pixels
}

fn precise(page: &PdfPage) -> PdfRenderConfig {
    PdfRenderConfig::new().set_fixed_size(px(page.width().value), px(page.height().value))
}

/// Displayed point to PDF user space.
pub(crate) fn to_user(page: &PdfPage, x: f32, y: f32) -> Result<(PdfPoints, PdfPoints), Error> {
    page.pixels_to_points(px(x), px(y), &precise(page))
        .map_err(other)
}

impl PdfFile {
    pub fn open(path: &Path, password: Option<&str>) -> Result<PdfFile, Error> {
        Self::from_bytes(std::fs::read(path).map_err(other)?, password)
    }

    pub fn from_bytes(bytes: Vec<u8>, password: Option<&str>) -> Result<PdfFile, Error> {
        let pdfium = library()?;
        let load = |b: Vec<u8>| pdfium.load_pdf_from_byte_vec(b, None).map_err(other);
        let (doc, protection) = match pdfium.load_pdf_from_byte_vec(bytes.clone(), None) {
            Ok(doc) => {
                if matches!(
                    doc.permissions().security_handler_revision(),
                    Ok(PdfSecurityHandlerRevision::Unprotected)
                ) {
                    (doc, None)
                } else {
                    // Restrictions only, no password to open. Saved unprotected, as 1.x does.
                    (
                        load(secure::unlock(&bytes, "").map_err(other)?.bytes)?,
                        None,
                    )
                }
            }
            Err(PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError)) => {
                let password = password.ok_or(Error::Password)?;
                let unlocked = secure::unlock(&bytes, password).map_err(|e| match e
                    .downcast_ref::<lopdf::Error>()
                {
                    Some(lopdf::Error::InvalidPassword) => Error::Password,
                    _ => other(e),
                })?;
                (
                    load(unlocked.bytes)?,
                    Some((password.to_owned(), unlocked.permissions)),
                )
            }
            Err(e) => return Err(other(e)),
        };
        let sizes = sizes_of(&doc);
        if sizes.is_empty() {
            return Err(Error::Empty);
        }
        let found = marks::take(&doc);
        Ok(PdfFile {
            doc: Mutex::new(doc),
            sizes: Mutex::new(sizes),
            protection,
            found,
        })
    }

    /// The text marks and notes the file held when it was read.
    pub fn annotations(&self) -> Vec<Annotation> {
        self.found.clone()
    }

    fn doc(&self) -> MutexGuard<'_, PdfDocument<'static>> {
        self.doc.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_protected(&self) -> bool {
        self.protection.is_some()
    }

    /// Writes Helvetica text whose first baseline starts at (x, y). `color` is RGB.
    pub fn add_text(
        &self,
        page: usize,
        x: f32,
        y: f32,
        text: &str,
        size: f32,
        color: [u8; 3],
    ) -> Result<(), Error> {
        let mut doc = self.doc();
        let font = doc.fonts_mut().helvetica();
        let mut page = doc.pages().get(page as _).map_err(other)?;
        let map = Map::of(&page)?;
        let color = PdfColor::new(color[0], color[1], color[2], 255);
        for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.is_empty()) {
            let at = remedy_ui::core::Point::new(x, y + n as f32 * size * 1.2);
            marks::place_text(&doc, &mut page, &map, at, line, font, size, color)?;
        }
        Ok(())
    }

    /// Places a picture inside `area`, keeping its proportions, centred.
    pub fn add_image(&self, page: usize, area: Rect, picture: &Path) -> Result<(), Error> {
        let picture = marks::picture(picture)?;
        let doc = self.doc();
        let mut page = doc.pages().get(page as _).map_err(other)?;
        let map = Map::of(&page)?;
        marks::place_image(&doc, &mut page, &map, area, &picture)
    }

    /// Saves with `marks` written into it (the document in memory stays without them),
    /// protecting it again if the file was opened with a password.
    pub fn save(&self, path: &Path, marks: &[Annotation]) -> Result<(), Error> {
        let mut bytes = self.doc().save_to_bytes().map_err(other)?;
        if !marks.is_empty() {
            let mut copy = library()?
                .load_pdf_from_byte_vec(bytes, None)
                .map_err(other)?;
            marks::write(&mut copy, marks)?;
            bytes = copy.save_to_bytes().map_err(other)?;
        }
        self.finish(bytes, path)
    }

    /// Saves the pages `range` as a PDF of their own at `path`, with their `marks` and the
    /// same protection.
    pub fn extract(
        &self,
        range: std::ops::Range<usize>,
        marks: &[Annotation],
        path: &Path,
    ) -> Result<(), Error> {
        let bytes = self.pages_as_pdf(range.clone())?;
        let mut doc = library()?
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(other)?;
        let marks: Vec<Annotation> = marks
            .iter()
            .filter(|m| range.contains(&m.page))
            .cloned()
            .map(|mut m| {
                m.page -= range.start;
                m
            })
            .collect();
        marks::write(&mut doc, &marks)?;
        let bytes = doc.save_to_bytes().map_err(other)?;
        self.finish(bytes, path)
    }

    /// Protects `bytes` again if the file was opened with a password, and writes them.
    fn finish(&self, bytes: Vec<u8>, path: &Path) -> Result<(), Error> {
        let bytes = match &self.protection {
            Some((password, permissions)) => {
                secure::protect(&bytes, password, *permissions).map_err(other)?
            }
            None => bytes,
        };
        secure::write_atomic(path, &bytes).map_err(other)
    }

    fn sizes(&self) -> MutexGuard<'_, Vec<Size>> {
        self.sizes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the page sizes again after pages were added, removed or turned.
    fn resized(&self, doc: &PdfDocument) {
        *self.sizes() = sizes_of(doc);
    }

    // ---- Pages ----
    // Each change has an exact inverse, so undo keeps no copy of the whole file: removed
    // pages are kept as a small PDF of their own.

    /// Turns a page by `quarters` quarter turns clockwise (negative: counterclockwise).
    pub fn rotate_page(&self, page: usize, quarters: i32) -> Result<(), Error> {
        const TURNS: [PdfPageRenderRotation; 4] = [
            PdfPageRenderRotation::None,
            PdfPageRenderRotation::Degrees90,
            PdfPageRenderRotation::Degrees180,
            PdfPageRenderRotation::Degrees270,
        ];
        let doc = self.doc();
        let mut p = doc.pages().get(page as _).map_err(other)?;
        let now = p
            .rotation()
            .map_or(0, |r| (r.as_degrees() / 90.0).round() as i32);
        p.set_rotation(TURNS[(now + quarters).rem_euclid(4) as usize]);
        drop(p);
        self.resized(&doc);
        Ok(())
    }

    /// The pages `range` as a PDF of their own.
    pub fn pages_as_pdf(&self, range: std::ops::Range<usize>) -> Result<Vec<u8>, Error> {
        if range.is_empty() {
            return Err(other("no pages"));
        }
        let doc = self.doc();
        let mut out = library()?.create_new_pdf().map_err(other)?;
        out.pages_mut()
            .copy_page_range_from_document(&doc, range.start as _..=(range.end - 1) as _, 0)
            .map_err(other)?;
        out.save_to_bytes().map_err(other)
    }

    /// Removes `count` pages from `page` on, returning them as a PDF of their own.
    pub fn take_pages(&self, page: usize, count: usize) -> Result<Vec<u8>, Error> {
        if count >= self.count() {
            return Err(other("a document keeps at least one page"));
        }
        let kept = self.pages_as_pdf(page..page + count)?;
        let doc = self.doc();
        for _ in 0..count {
            doc.pages()
                .get(page as _)
                .map_err(other)?
                .delete()
                .map_err(other)?;
        }
        self.resized(&doc);
        Ok(kept)
    }

    /// Puts every page of the PDF `bytes` in at `page`, returning how many there were and
    /// the text marks and notes they hold (on their new page numbers) for the view.
    /// `password` opens a protected one.
    pub fn put_pages(
        &self,
        page: usize,
        bytes: &[u8],
        password: Option<&str>,
    ) -> Result<(usize, Vec<Annotation>), Error> {
        let source = PdfFile::from_bytes(bytes.to_vec(), password)?;
        let count = source.count();
        let from = source.doc();
        let mut doc = self.doc();
        doc.pages_mut()
            .copy_page_range_from_document(&from, 0..=(count - 1) as _, page as _)
            .map_err(other)?;
        self.resized(&doc);
        let marks = source
            .found
            .iter()
            .cloned()
            .map(|mut m| {
                m.page += page;
                m
            })
            .collect();
        Ok((count, marks))
    }

    /// Adds a blank page at `page`, the size of page `like`.
    pub fn insert_blank(&self, page: usize, like: usize) -> Result<(), Error> {
        let size = self.size(like).unwrap_or(Size::new(612.0, 792.0));
        let mut doc = self.doc();
        doc.pages_mut()
            .create_page_at_index(
                PdfPagePaperSize::Custom(PdfPoints::new(size.width), PdfPoints::new(size.height)),
                page as _,
            )
            .map_err(other)?;
        self.resized(&doc);
        Ok(())
    }

    fn page_runs(&self, page: usize) -> Option<PageText> {
        let doc = self.doc();
        let page = doc.pages().get(page as _).ok()?;
        let text = page.text().ok()?;
        let config = precise(&page);
        let place = |r: PdfRect| -> Option<Rect> {
            let a = page.points_to_pixels(r.left(), r.top(), &config).ok()?;
            let b = page.points_to_pixels(r.right(), r.bottom(), &config).ok()?;
            let p = |v: Pixels| v as f32 / PRECISION;
            Some(Rect::new(
                p(a.0.min(b.0)),
                p(a.1.min(b.1)),
                p(a.0.max(b.0)),
                p(a.1.max(b.1)),
            ))
        };
        let runs: Vec<TextRun> = text
            .segments()
            .iter()
            .filter_map(|segment| {
                let text: Vec<char> = segment.text().chars().collect();
                let boxes: Vec<Rect> = segment.chars().map_or_else(
                    |_| Vec::new(),
                    |chars| {
                        chars
                            .iter()
                            .filter_map(|c| place(c.loose_bounds().ok()?))
                            .collect()
                    },
                );
                // PDFium ends a word placed on its own with the space it infers. The view
                // joins runs with a space itself, so an edge space would make two, and a
                // search for words across runs would miss.
                let lead = text.iter().take_while(|c| c.is_whitespace()).count();
                let trail = text[lead..].iter().rev().take_while(|c| c.is_whitespace()).count();
                let kept = lead..text.len() - trail;
                if kept.is_empty() {
                    return None;
                }
                let words: String = text[kept.clone()].iter().collect();
                if boxes.len() == text.len() {
                    let boxes = boxes[kept].to_vec();
                    let whole = boxes.iter().copied().reduce(Rect::union)?;
                    let mut run = TextRun::new(words, whole);
                    run.chars = boxes;
                    Some(run)
                } else {
                    Some(TextRun::new(words, place(segment.bounds())?))
                }
            })
            .collect();
        (!runs.is_empty()).then_some(PageText { runs })
    }
}

impl Tiles for PdfFile {
    fn count(&self) -> usize {
        self.sizes().len()
    }

    fn size(&self, page: usize) -> Option<Size> {
        self.sizes().get(page).copied()
    }

    fn runs(&self, page: usize) -> Option<PageText> {
        self.page_runs(page)
    }

    /// The part `region` of a page at `scale` pixels per point, as `width` x `height` pixels.
    fn render_tile(
        &self,
        page: usize,
        region: Rect,
        scale: f32,
        width: u32,
        height: u32,
    ) -> Result<Image, Error> {
        let doc = self.doc();
        let page = doc.pages().get(page as _).map_err(other)?;
        let scaled = |v: f32| (v * scale).round() as Pixels;
        // The whole page at this scale, shifted so the tile's corner is the bitmap's corner.
        let config = PdfRenderConfig::new()
            .set_fixed_size(scaled(page.width().value), scaled(page.height().value))
            .set_origin(-scaled(region.min.x), -scaled(region.min.y))
            .set_reverse_byte_order(true);
        let mut bitmap = PdfBitmap::empty(width as Pixels, height as Pixels, PdfBitmapFormat::BGRA)
            .map_err(other)?;
        page.render_into_bitmap_with_config(&mut bitmap, &config)
            .map_err(other)?;
        let pixels = bitmap.as_raw_bytes();
        if pixels.len() != width as usize * height as usize * 4 {
            return Err(other("PDFium returned a bitmap of the wrong size"));
        }
        Ok(Image::new(width, height, Arc::from(pixels)))
    }
}

crate::source::page_source!(PdfFile);

/// Every page's size as displayed, read without loading the pages.
fn sizes_of(doc: &PdfDocument) -> Vec<Size> {
    let pages = doc.pages();
    (0..pages.len())
        .map(|i| {
            pages.page_size(i).map_or(Size::new(612.0, 792.0), |r| {
                Size::new(r.width().value, r.height().value)
            })
        })
        .collect()
}

/// Saves any document as a PDF of page pictures at twice its size, as 1.x exports, with
/// `marks` written on its pages.
pub fn export(pages: &dyn Pages, path: &Path, marks: &[Annotation]) -> Result<(), Error> {
    let mut doc = library()?.create_new_pdf().map_err(other)?;
    for index in 0..pages.count() {
        let size = pages.size(index).ok_or(Error::Empty)?;
        let (width, height) = (
            (size.width * 2.0).round() as u32,
            (size.height * 2.0).round() as u32,
        );
        let whole = Rect::new(0.0, 0.0, size.width, size.height);
        let tile = pages.render_tile(index, whole, 2.0, width.max(1), height.max(1))?;
        let picture = image::RgbaImage::from_raw(tile.width, tile.height, tile.pixels.to_vec())
            .ok_or_else(|| other("a page was drawn at the wrong size"))?;
        let picture =
            image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(picture).into_rgb8());
        let mut page = doc
            .pages_mut()
            .create_page_at_end(PdfPagePaperSize::Custom(
                PdfPoints::new(size.width),
                PdfPoints::new(size.height),
            ))
            .map_err(other)?;
        let mut object = PdfPageImageObject::new(&doc, &picture).map_err(other)?;
        object.scale(size.width, size.height).map_err(other)?;
        page.objects_mut().add_image_object(object).map_err(other)?;
    }
    marks::write(&mut doc, marks)?;
    let bytes = doc.save_to_bytes().map_err(other)?;
    secure::write_atomic(path, &bytes).map_err(other)
}
