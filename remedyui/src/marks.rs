//! The page view's annotations and the PDF file. Text marks (highlight, underline, strikeout,
//! squiggly) and notes are PDF annotations: they are taken off the pages when a file opens, so
//! the view draws and edits them, and written back as annotations when it is saved. Drawings,
//! shapes, text boxes and pictures are placed into the page itself on save, where every viewer
//! shows them and text boxes stay searchable. Other annotations (links, form fields, stamps,
//! other apps' drawings) are never touched.

use crate::pdf::{Error, other};
use pdfium_render::prelude::*;
use remedy_ui::core::{Color, Point, Rect};
use remedy_ui::pages::{Annotation, AnnotationKind, Shape};
use std::path::Path;

/// One page's displayed points (origin top-left, y down, /Rotate applied) to PDF user space:
/// an affine map, so it carries rotation and crop offsets.
#[derive(Clone, Copy)]
pub(crate) struct Map {
    origin: (f32, f32),
    x: (f32, f32),
    y: (f32, f32),
}

impl Map {
    pub(crate) fn of(page: &PdfPage) -> Result<Map, Error> {
        // Inside every page: PDFium converts points on the page itself.
        const STEP: f32 = 50.0;
        let at = |x, y| crate::pdf::to_user(page, x, y).map(|(a, b)| (a.value, b.value));
        let o = at(0.0, 0.0)?;
        let ex = at(STEP, 0.0)?;
        let ey = at(0.0, STEP)?;
        Ok(Map {
            origin: o,
            x: ((ex.0 - o.0) / STEP, (ex.1 - o.1) / STEP),
            y: ((ey.0 - o.0) / STEP, (ey.1 - o.1) / STEP),
        })
    }

    fn user(&self, p: Point) -> (PdfPoints, PdfPoints) {
        (
            PdfPoints::new(self.origin.0 + p.x * self.x.0 + p.y * self.y.0),
            PdfPoints::new(self.origin.1 + p.x * self.x.1 + p.y * self.y.1),
        )
    }

    fn shown(&self, ux: PdfPoints, uy: PdfPoints) -> Point {
        let (dx, dy) = (ux.value - self.origin.0, uy.value - self.origin.1);
        let det = self.x.0 * self.y.1 - self.y.0 * self.x.1;
        Point::new(
            (dx * self.y.1 - dy * self.y.0) / det,
            (self.x.0 * dy - self.x.1 * dx) / det,
        )
    }

    /// A displayed rectangle in user space.
    fn user_rect(&self, r: Rect) -> PdfRect {
        let corners = [r.min, Point::new(r.max.x, r.min.y), r.max, Point::new(r.min.x, r.max.y)]
            .map(|p| self.user(p));
        let xs = corners.map(|c| c.0.value);
        let ys = corners.map(|c| c.1.value);
        let lo = |v: [f32; 4]| v.into_iter().fold(f32::INFINITY, f32::min);
        let hi = |v: [f32; 4]| v.into_iter().fold(f32::NEG_INFINITY, f32::max);
        PdfRect::new_from_values(lo(ys), lo(xs), hi(ys), hi(xs))
    }

    /// A user-space rectangle as displayed.
    fn shown_rect(&self, r: PdfRect) -> Rect {
        let pts = [
            self.shown(r.left(), r.top()),
            self.shown(r.right(), r.top()),
            self.shown(r.left(), r.bottom()),
            self.shown(r.right(), r.bottom()),
        ];
        bounds(&pts)
    }
}

fn bounds(points: &[Point]) -> Rect {
    // Folded by hand: `Rect::new` orders its corners, so an "empty" start would flip.
    let (mut lo, mut hi) = (Point::new(f32::INFINITY, f32::INFINITY), Point::new(f32::NEG_INFINITY, f32::NEG_INFINITY));
    for p in points {
        lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    Rect::new(lo.x, lo.y, hi.x, hi.y)
}

fn pdf_color(c: Color) -> PdfColor {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    PdfColor::new(byte(c.r), byte(c.g), byte(c.b), byte(c.a))
}

/// Takes the annotations the view edits off every page of `doc` and returns them, in page
/// points. Hidden ones, and every other kind, stay in the document as they are.
pub(crate) fn take(doc: &PdfDocument) -> Vec<Annotation> {
    let mut found = Vec::new();
    for (index, mut page) in doc.pages().iter().enumerate() {
        if page.annotations().is_empty() {
            continue;
        }
        let Ok(map) = Map::of(&page) else { continue };
        let text = page.text().ok();
        let mut taken = Vec::new();
        for (i, a) in page.annotations().iter().enumerate() {
            if a.is_hidden() {
                continue;
            }
            let quads = || -> Vec<Rect> {
                let mut quads: Vec<Rect> = a
                    .attachment_points()
                    .iter()
                    .map(|q| {
                        bounds(&[
                            map.shown(q.x1(), q.y1()),
                            map.shown(q.x2(), q.y2()),
                            map.shown(q.x3(), q.y3()),
                            map.shown(q.x4(), q.y4()),
                        ])
                    })
                    .collect();
                if quads.is_empty()
                    && let Ok(r) = a.bounds()
                {
                    quads.push(map.shown_rect(r));
                }
                quads
            };
            let kind = match a.annotation_type() {
                PdfPageAnnotationType::Highlight => AnnotationKind::Highlight { quads: quads() },
                PdfPageAnnotationType::Underline => AnnotationKind::Underline { quads: quads() },
                PdfPageAnnotationType::Strikeout => AnnotationKind::Strikeout { quads: quads() },
                PdfPageAnnotationType::Squiggly => AnnotationKind::Squiggly { quads: quads() },
                PdfPageAnnotationType::Text => {
                    let Ok(r) = a.bounds() else { continue };
                    AnnotationKind::Note { at: map.shown_rect(r).min }
                }
                // A text mark's pop-up window: the view shows comments itself.
                PdfPageAnnotationType::Popup => {
                    taken.push(i);
                    continue;
                }
                _ => continue,
            };
            let color = a.stroke_color().map_or(Color::rgba8(255, 214, 0, 255), |c| {
                Color::rgba8(c.red(), c.green(), c.blue(), 255)
            });
            let mut mark = Annotation::new(index, kind, color);
            mark.comment = a.contents().unwrap_or_default();
            mark.author = a.creator().filter(|s| !s.is_empty());
            if let (Some(text), AnnotationKind::Highlight { quads }
            | AnnotationKind::Underline { quads }
            | AnnotationKind::Strikeout { quads }
            | AnnotationKind::Squiggly { quads }) = (&text, &mark.kind)
            {
                mark.marked_text = quads
                    .iter()
                    .map(|q| text.inside_rect(map.user_rect(*q)).trim().to_owned())
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            found.push(mark);
            taken.push(i);
        }
        drop(text);
        // Last first, so the indices still point where they did.
        for i in taken.into_iter().rev() {
            let found = page.annotations_mut().get(i);
            if let Ok(a) = found {
                let _ = page.annotations_mut().delete_annotation(a);
            }
        }
    }
    found
}

/// What writing marks needs once per document: the text-box font and its layout.
struct Writer {
    engine: Option<remedy_ui_text::TextEngine>,
    font: Option<PdfFontToken>,
}

/// The face the view writes text boxes in, so saved boxes break their lines where they did
/// on screen. Embedded as a CID font: any language it covers saves as real, searchable text.
fn face() -> &'static [u8] {
    remedy_ui_fonts::REMEDY_SANS_UI
        .iter()
        .find(|f| f.weight == 400)
        .map_or(&[], |f| f.data)
}

impl Writer {
    fn new() -> Writer {
        Writer { engine: None, font: None }
    }

    fn engine(&mut self) -> &mut remedy_ui_text::TextEngine {
        self.engine.get_or_insert_with(|| {
            let mut fonts = remedy_ui_text::FontCollection::new();
            for f in remedy_ui_fonts::REMEDY_SANS_UI {
                let _ = fonts.add_static(f.data);
            }
            remedy_ui_text::TextEngine::new(fonts)
        })
    }

    fn font(&mut self, doc: &mut PdfDocument) -> Result<PdfFontToken, Error> {
        if let Some(f) = self.font {
            return Ok(f);
        }
        let f = doc
            .fonts_mut()
            .load_true_type_from_bytes(face(), true)
            .map_err(other)?;
        self.font = Some(f);
        Ok(f)
    }
}

/// Writes `marks` into `doc`, as [`take`] would read the text marks and notes back.
pub(crate) fn write(doc: &mut PdfDocument, marks: &[Annotation]) -> Result<(), Error> {
    let mut writer = Writer::new();
    for mark in marks {
        write_one(doc, &mut writer, mark)?;
    }
    Ok(())
}

fn write_one(doc: &mut PdfDocument, writer: &mut Writer, mark: &Annotation) -> Result<(), Error> {
    let index = mark.page as PdfPageIndex;
    let font = match &mark.kind {
        AnnotationKind::FreeText { text, .. } if !text.trim().is_empty() => {
            Some(writer.font(doc)?)
        }
        _ => None,
    };
    let mut page = doc.pages().get(index).map_err(other)?;
    let map = Map::of(&page)?;
    let color = pdf_color(mark.color);
    let quads = match &mark.kind {
        AnnotationKind::Highlight { quads }
        | AnnotationKind::Underline { quads }
        | AnnotationKind::Strikeout { quads }
        | AnnotationKind::Squiggly { quads } => Some(quads),
        _ => None,
    };
    if let Some(quads) = quads {
        let annotations = page.annotations_mut();
        let mut a = match &mark.kind {
            AnnotationKind::Highlight { .. } => annotations
                .create_highlight_annotation()
                .map(PdfPageAnnotation::Highlight),
            AnnotationKind::Underline { .. } => annotations
                .create_underline_annotation()
                .map(PdfPageAnnotation::Underline),
            AnnotationKind::Strikeout { .. } => annotations
                .create_strikeout_annotation()
                .map(PdfPageAnnotation::Strikeout),
            _ => annotations
                .create_squiggly_annotation()
                .map(PdfPageAnnotation::Squiggly),
        }
        .map_err(other)?;
        let mut whole: Option<Rect> = None;
        for q in quads {
            // Top-left, top-right, bottom-left, bottom-right, as readers expect them.
            let [tl, tr, bl, br] = [q.min, Point::new(q.max.x, q.min.y), Point::new(q.min.x, q.max.y), q.max]
                .map(|p| map.user(p));
            let points = PdfQuadPoints::new(tl.0, tl.1, tr.0, tr.1, bl.0, bl.1, br.0, br.1);
            attachment_points_mut(&mut a)
                .create_attachment_point_at_end(points)
                .map_err(other)?;
            whole = Some(whole.map_or(*q, |w| w.union(*q)));
        }
        if let Some(w) = whole {
            a.set_bounds(map.user_rect(w)).map_err(other)?;
        }
        a.set_stroke_color(PdfColor::new(color.red(), color.green(), color.blue(), 255))
            .map_err(other)?;
        describe(&mut a, mark)?;
        return Ok(());
    }
    match &mark.kind {
        AnnotationKind::Note { at } => {
            let mut a = page
                .annotations_mut()
                .create_text_annotation(&mark.comment)
                .map(PdfPageAnnotation::Text)
                .map_err(other)?;
            let r = Rect::from_origin_size(*at, remedy_ui::core::Size::new(20.0, 20.0));
            a.set_bounds(map.user_rect(r)).map_err(other)?;
            a.set_stroke_color(PdfColor::new(color.red(), color.green(), color.blue(), 255))
                .map_err(other)?;
            describe(&mut a, mark)?;
        }
        AnnotationKind::Ink { strokes, width } => {
            for stroke in strokes {
                let mut path = Outline::new(strokes_first(stroke));
                for p in stroke.iter().skip(1) {
                    path.line(*p);
                }
                if stroke.len() == 1 {
                    // A dot: a round-capped stroke of no length.
                    path.line(stroke[0]);
                }
                place_path(doc, &mut page, &map, path, color, *width)?;
            }
        }
        AnnotationKind::Shape { shape, from, to, width } => {
            let r = bounds(&[*from, *to]);
            let path = match shape {
                Shape::Rect => {
                    let mut p = Outline::new(r.min);
                    p.line(Point::new(r.max.x, r.min.y));
                    p.line(r.max);
                    p.line(Point::new(r.min.x, r.max.y));
                    p.closed = true;
                    p
                }
                Shape::Ellipse => {
                    let c = r.center();
                    let (rx, ry) = (r.width() / 2.0, r.height() / 2.0);
                    let k = 0.552_284_8;
                    let pt = Point::new;
                    let mut p = Outline::new(pt(c.x + rx, c.y));
                    p.curve(pt(c.x + rx, c.y + ry * k), pt(c.x + rx * k, c.y + ry), pt(c.x, c.y + ry));
                    p.curve(pt(c.x - rx * k, c.y + ry), pt(c.x - rx, c.y + ry * k), pt(c.x - rx, c.y));
                    p.curve(pt(c.x - rx, c.y - ry * k), pt(c.x - rx * k, c.y - ry), pt(c.x, c.y - ry));
                    p.curve(pt(c.x + rx * k, c.y - ry), pt(c.x + rx, c.y - ry * k), pt(c.x + rx, c.y));
                    p.closed = true;
                    p
                }
                Shape::Line | Shape::Arrow => {
                    let mut p = Outline::new(*from);
                    p.line(*to);
                    p
                }
                _ => return Ok(()),
            };
            place_path(doc, &mut page, &map, path, color, *width)?;
            // The arrowhead, as the view draws it.
            let len = ((to.x - from.x).powi(2) + (to.y - from.y).powi(2)).sqrt();
            if *shape == Shape::Arrow && len > 0.0 {
                let (ux, uy) = ((to.x - from.x) / len, (to.y - from.y) / len);
                let head = 10f32.max(width * 3.0).min(len);
                let back = Point::new(to.x - ux * head, to.y - uy * head);
                let (nx, ny) = (-uy * head * 0.5, ux * head * 0.5);
                let mut p = Outline::new(Point::new(back.x + nx, back.y + ny));
                p.line(*to);
                p.line(Point::new(back.x - nx, back.y - ny));
                place_path(doc, &mut page, &map, p, color, *width)?;
            }
        }
        AnnotationKind::FreeText { rect, text, size } => {
            let Some(font) = font else { return Ok(()) };
            let mut style = remedy_ui_text::TextStyle::default();
            style.size = *size;
            let mut options = remedy_ui_text::ParagraphOptions::default();
            options.max_width = Some((rect.width() - 4.0).max(1.0));
            options.snap = false;
            let laid = writer
                .engine()
                .layout(&remedy_ui_text::RichText::plain(text.clone()), &style, options);
            for line in laid.lines() {
                // The view clips the box: a line that starts below it is not shown.
                if rect.min.y + 2.0 + line.top >= rect.max.y {
                    break;
                }
                // Word by word, each where the layout put it: the font's space glyph also
                // stands for the no-break space, so a written space would read back as one.
                // Readers put a plain space between words.
                // shortcut: words are placed left to right; right-to-left lines need their
                // run direction if text boxes get bidi text.
                let line_text = text.get(line.range.clone()).unwrap_or_default();
                let mut start = line.range.start;
                for word in line_text.split(' ') {
                    let from = start;
                    start += word.len() + 1;
                    let word = word.trim_end_matches(['\n', '\r']);
                    if word.is_empty() {
                        continue;
                    }
                    let place = remedy_ui_text::TextPosition {
                        index: from,
                        affinity: remedy_ui_text::Affinity::Downstream,
                    };
                    let x = laid.caret(place, 0.0).min.x;
                    let at = Point::new(rect.min.x + 2.0 + x, rect.min.y + 2.0 + line.baseline);
                    place_text(doc, &mut page, &map, at, word, font, *size, color)?;
                }
            }
        }
        AnnotationKind::Image { rect, image } => {
            let mut rgba = image.pixels.to_vec();
            // The view's pixels are premultiplied; a PDF image is not.
            for px in rgba.as_chunks_mut::<4>().0 {
                let a = px[3] as u32;
                if a != 0 && a != 255 {
                    for c in &mut px[..3] {
                        *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                    }
                }
            }
            let picture = image::RgbaImage::from_raw(image.width, image.height, rgba)
                .ok_or_else(|| other("the picture has the wrong number of pixels"))?;
            place_image(doc, &mut page, &map, *rect, &image::DynamicImage::ImageRgba8(picture))?;
        }
        _ => {}
    }
    Ok(())
}

fn strokes_first(stroke: &[Point]) -> Point {
    stroke.first().copied().unwrap_or(Point::ZERO)
}

fn attachment_points_mut<'a, 'b>(
    a: &'a mut PdfPageAnnotation<'b>,
) -> &'a mut PdfPageAnnotationAttachmentPoints<'b> {
    match a {
        PdfPageAnnotation::Highlight(h) => h.attachment_points_mut(),
        PdfPageAnnotation::Underline(h) => h.attachment_points_mut(),
        PdfPageAnnotation::Strikeout(h) => h.attachment_points_mut(),
        PdfPageAnnotation::Squiggly(h) => h.attachment_points_mut(),
        _ => unreachable!("only text marks are given here"),
    }
}

fn describe(a: &mut PdfPageAnnotation, mark: &Annotation) -> Result<(), Error> {
    if !mark.comment.is_empty() {
        a.set_contents(&mark.comment).map_err(other)?;
    }
    if let Some(author) = &mark.author {
        a.set_creator(author).map_err(other)?;
    }
    Ok(())
}

/// A path in displayed points.
struct Outline {
    start: Point,
    segments: Vec<[Point; 3]>,
    closed: bool,
}

impl Outline {
    fn new(start: Point) -> Outline {
        Outline { start, segments: Vec::new(), closed: false }
    }

    /// A straight segment: a curve whose controls are its ends.
    fn line(&mut self, to: Point) {
        self.segments.push([to, to, to]);
    }

    fn curve(&mut self, c1: Point, c2: Point, to: Point) {
        self.segments.push([c1, c2, to]);
    }
}

/// Strokes `path` onto the page, round-capped as the view draws it.
fn place_path<'a>(
    doc: &PdfDocument<'a>,
    page: &mut PdfPage<'a>,
    map: &Map,
    path: Outline,
    color: PdfColor,
    width: f32,
) -> Result<(), Error> {
    let (x, y) = map.user(path.start);
    let mut object =
        PdfPagePathObject::new(doc, x, y, Some(color), Some(PdfPoints::new(width)), None)
            .map_err(other)?;
    for [c1, c2, to] in &path.segments {
        let (x, y) = map.user(*to);
        if c1 == to && c2 == to {
            object.line_to(x, y).map_err(other)?;
        } else {
            let (ax, ay) = map.user(*c1);
            let (bx, by) = map.user(*c2);
            object.bezier_to(x, y, ax, ay, bx, by).map_err(other)?;
        }
    }
    if path.closed {
        object.close_path().map_err(other)?;
    }
    object.set_line_cap(PdfPageObjectLineCap::Round).map_err(other)?;
    object.set_line_join(PdfPageObjectLineJoin::Round).map_err(other)?;
    object
        .set_fill_and_stroke_mode(PdfPathFillMode::None, true)
        .map_err(other)?;
    page.objects_mut().add_path_object(object).map_err(other)?;
    Ok(())
}

/// The page's /Rotate in degrees. Added text and pictures are turned by this much so they
/// read upright.
fn turn(page: &PdfPage) -> f32 {
    page.rotation().map(|r| r.as_degrees()).unwrap_or(0.0)
}

/// Writes one line of text whose baseline starts at `at` (displayed points).
#[allow(clippy::too_many_arguments, reason = "the document, the page and the text's own properties")]
pub(crate) fn place_text<'a>(
    doc: &PdfDocument<'a>,
    page: &mut PdfPage<'a>,
    map: &Map,
    at: Point,
    text: &str,
    font: PdfFontToken,
    size: f32,
    color: PdfColor,
) -> Result<(), Error> {
    let degrees = turn(page);
    let (ux, uy) = map.user(at);
    let mut object =
        PdfPageTextObject::new(doc, text, font, PdfPoints::new(size)).map_err(other)?;
    object.set_fill_color(color).map_err(other)?;
    object.rotate_counter_clockwise_degrees(degrees).map_err(other)?;
    object.translate(ux, uy).map_err(other)?;
    page.objects_mut().add_text_object(object).map_err(other)?;
    Ok(())
}

/// Places a picture inside `area` (displayed points), keeping its proportions, centred.
pub(crate) fn place_image<'a>(
    doc: &PdfDocument<'a>,
    page: &mut PdfPage<'a>,
    map: &Map,
    area: Rect,
    picture: &image::DynamicImage,
) -> Result<(), Error> {
    let (w, h) = (picture.width() as f32, picture.height() as f32);
    let fit = (area.width() / w).min(area.height() / h);
    if !(fit > 0.0 && fit.is_finite()) {
        return Err(other("the picture or the area is empty"));
    }
    let (w, h) = (w * fit, h * fit);
    let left = area.min.x + (area.width() - w) / 2.0;
    let bottom = area.min.y + (area.height() + h) / 2.0;
    let (ux, uy) = map.user(Point::new(left, bottom));
    let degrees = turn(page);
    // shortcut: JPEGs are stored decoded (same pixels, bigger file); use
    // FPDFImageObj_LoadJpegFile if file size matters.
    let mut object = PdfPageImageObject::new(doc, picture).map_err(other)?;
    object.scale(w, h).map_err(other)?;
    object.rotate_counter_clockwise_degrees(degrees).map_err(other)?;
    object.translate(ux, uy).map_err(other)?;
    page.objects_mut().add_image_object(object).map_err(other)?;
    Ok(())
}

/// A placed picture is kept at most this many pixels on its longer side: sharp on a whole
/// page, without holding (and saving) every pixel of a camera photo.
const MOST_PIXELS: u32 = 2400;

/// Reads a picture file for placing on a page, upright as its EXIF orientation says (as
/// phone photos need). The format is read from the file, not its name.
pub fn picture(path: &Path) -> Result<image::DynamicImage, Error> {
    use image::ImageDecoder as _;
    let mut decoder = image::ImageReader::open(path)
        .map_err(other)?
        .with_guessed_format()
        .map_err(other)?
        .into_decoder()
        .map_err(other)?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder).map_err(other)?;
    picture.apply_orientation(orientation);
    Ok(picture)
}

/// Reads a picture file as the view draws it: premultiplied RGBA, upright, and no larger
/// than `MOST_PIXELS` on its longer side.
pub fn picture_pixels(path: &Path) -> Result<remedy_ui::paint::Image, Error> {
    let mut picture = picture(path)?;
    if picture.width().max(picture.height()) > MOST_PIXELS {
        let filter = image::imageops::FilterType::Triangle;
        picture = picture.resize(MOST_PIXELS, MOST_PIXELS, filter);
    }
    let picture = picture.into_rgba8();
    let (width, height) = picture.dimensions();
    let mut pixels = picture.into_raw();
    for px in pixels.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a != 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
    Ok(remedy_ui::paint::Image::new(width, height, pixels.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JPEG `width` x `height` that says it is to be turned a quarter clockwise.
    fn turned_jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut jpeg = Vec::new();
        image::DynamicImage::new_rgb8(width, height)
            .write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
            .unwrap();
        // EXIF with one entry: Orientation (274), SHORT, 6 (a quarter clockwise).
        let mut tiff = b"MM\0*\0\0\0\x08\0\x01".to_vec();
        tiff.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0]);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let mut out = jpeg[..2].to_vec();
        out.extend_from_slice(&[0xff, 0xe1]);
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    #[test]
    fn pictures_are_placed_upright_and_not_too_large() {
        let folder = tempfile::tempdir().unwrap();
        // Named as a PNG: the file's own bytes say what it is.
        let photo = folder.path().join("photo.png");
        std::fs::write(&photo, turned_jpeg(40, 20)).unwrap();
        let placed = picture_pixels(&photo).unwrap();
        assert_eq!((placed.width, placed.height), (20, 40));

        let big = folder.path().join("big.png");
        image::DynamicImage::new_rgba8(4800, 1200).save(&big).unwrap();
        let placed = picture_pixels(&big).unwrap();
        assert_eq!((placed.width, placed.height), (MOST_PIXELS, MOST_PIXELS / 4));
    }
}
