//! Drawing: shapes by this app itself, text by GDI+.
use std::cell::{Cell, RefCell};
use std::ptr::null_mut;

pub type Color = u32;
type P = *mut core::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Point { pub x: f32, pub y: f32 }

pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect { Rect { x, y, w, h } }
impl Rect {
    pub fn right(&self) -> f32 { self.x + self.w }
    pub fn bottom(&self) -> f32 { self.y + self.h }
    pub fn has(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.right() && y >= self.y && y < self.bottom() }
    pub fn meets(&self, o: &Rect) -> bool { self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom() }
    /// Grown to whole pixels, plus one all round.
    pub fn whole(&self) -> Rect {
        let (x, y) = (self.x.floor() - 1.0, self.y.floor() - 1.0);
        rect(x, y, self.right().ceil() + 1.0 - x, self.bottom().ceil() + 1.0 - y)
    }
}

pub const fn rgb(r: u32, g: u32, b: u32) -> Color { 0xFF00_0000 | r << 16 | g << 8 | b }
pub fn alpha(a: i32, c: Color) -> Color { (a.clamp(0, 255) as u32) << 24 | c & 0xFF_FFFF }
pub fn blend(a: Color, b: Color, part: f32) -> Color {
    let part = part.clamp(0.0, 1.0);
    let mix = |s: u32| { let (a, b) = ((a >> s & 255) as f32, (b >> s & 255) as f32); ((a + (b - a) * part) as u32) << s };
    0xFF00_0000 | mix(16) | mix(8) | mix(0)
}
pub fn lighter(c: Color) -> Color { let up = |s: u32| { let v = c >> s & 255; (v + (255 - v) / 3) << s }; 0xFF00_0000 | up(16) | up(8) | up(0) }

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const [usize; 3], output: P) -> i32;
    fn GdipCreateFromHDC(dc: P, g: *mut P) -> i32;
    fn GdipDeleteGraphics(g: P) -> i32;
    fn GdipSetTextRenderingHint(g: P, hint: i32) -> i32;
    fn GdipSetClipRect(g: P, x: f32, y: f32, w: f32, h: f32, mode: i32) -> i32;
    fn GdipFlush(g: P, how: i32) -> i32;
    fn GdipCreateSolidFill(c: Color, brush: *mut P) -> i32;
    fn GdipDeleteBrush(b: P) -> i32;
    fn GdipCreateFontFamilyFromName(name: *const u16, collection: P, family: *mut P) -> i32;
    fn GdipGetGenericFontFamilySansSerif(family: *mut P) -> i32;
    fn GdipCreateFont(family: P, size: f32, style: i32, unit: i32, font: *mut P) -> i32;
    fn GdipCreateStringFormat(flags: i32, language: u16, format: *mut P) -> i32;
    fn GdipSetStringFormatAlign(f: P, a: i32) -> i32;
    fn GdipSetStringFormatLineAlign(f: P, a: i32) -> i32;
    fn GdipSetStringFormatTrimming(f: P, t: i32) -> i32;
    fn GdipDrawString(g: P, s: *const u16, n: i32, font: P, r: *const Rect, format: P, brush: P) -> i32;
    fn GdipMeasureString(g: P, s: *const u16, n: i32, font: P, r: *const Rect, format: P, out: *mut Rect, chars: *mut i32, lines: *mut i32) -> i32;
}

#[derive(Clone, Copy)]
pub enum Font { Title, Big, Bold, Normal, Tiny, Button }
#[derive(Clone, Copy)]
pub enum Align { Left, Middle, Right }

/// Fonts and text layouts, made once.
pub struct Kit { fonts: [P; 6], formats: [P; 3] }

impl Kit {
    pub fn new() -> Kit {
        unsafe {
            let mut token = 0;
            GdiplusStartup(&mut token, &[1, 0, 0], null_mut());
            let mut family = null_mut();
            let name: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
            if GdipCreateFontFamilyFromName(name.as_ptr(), null_mut(), &mut family) != 0 { GdipGetGenericFontFamilySansSerif(&mut family); }
            let fonts = [(17.0, 1), (18.0, 1), (11.0, 1), (9.5, 0), (8.0, 1), (10.0, 1)].map(|(size, style)| { let mut f = null_mut(); GdipCreateFont(family, size, style, 3, &mut f); f });
            let formats = [0, 1, 2].map(|a| {
                let mut f = null_mut();
                GdipCreateStringFormat(0x1000, 0, &mut f);
                GdipSetStringFormatAlign(f, a);
                GdipSetStringFormatLineAlign(f, 1);
                GdipSetStringFormatTrimming(f, 3);
                f
            });
            Kit { fonts, formats }
        }
    }
}

/// The kept picture: where its pixels are, and its size.
#[derive(Clone, Copy)]
pub struct Picture { pub dc: P, pub pixels: *mut u32, pub w: i32, pub h: i32 }

type Box4 = (i32, i32, i32, i32); // left, top, right, bottom
fn cut(a: Box4, b: Box4) -> Option<Box4> {
    let c = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3));
    if c.0 < c.2 && c.1 < c.3 { Some(c) } else { None }
}
/// Splits boxes so that none overlap, because see-through colours may only be drawn once per pixel.
fn apart(list: &[Box4]) -> Vec<Box4> {
    let mut out: Vec<Box4> = Vec::new();
    for b in list {
        let mut left = vec![*b];
        for o in out.clone() {
            left = left.into_iter().flat_map(|p| match cut(p, o) {
                None => vec![p],
                Some(c) => [(p.0, p.1, p.2, c.1), (p.0, c.3, p.2, p.3), (p.0, c.1, c.0, c.3), (c.2, c.1, p.2, c.3)].into_iter().filter(|x| x.0 < x.2 && x.1 < x.3).collect(),
            }).collect();
        }
        out.extend(left);
    }
    out
}

/// One round of drawing. Shapes are drawn straight into the picture, which is much quicker than asking Windows, and GDI+ does the text.
pub struct Gfx<'a> { g: P, kit: &'a Kit, to: Picture, clips: RefCell<Vec<Vec<Box4>>>, shift: Cell<(f32, f32)> }
impl Drop for Gfx<'_> { fn drop(&mut self) { unsafe { GdipFlush(self.g, 1); GdipDeleteGraphics(self.g); } } }

fn mix(under: u32, c: Color, a: u32) -> u32 {
    // Two colour channels at a time; `a` runs from 0 to 256.
    let (rb, g) = (under & 0xFF00FF, under & 0xFF00);
    let (rb, g) = (rb * (256 - a) + (c & 0xFF00FF) * a, g * (256 - a) + (c & 0xFF00) * a);
    0xFF00_0000 | rb >> 8 & 0xFF00FF | g >> 8 & 0xFF00
}

/// How far a point is from the edge of a rounded box. Negative inside.
fn away(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, radius: f32) -> f32 {
    let (qx, qy) = ((x - cx).abs() - hw + radius, (y - cy).abs() - hh + radius);
    if qx > 0.0 && qy > 0.0 { (qx * qx + qy * qy).sqrt() - radius } else { qx.max(qy) - radius }
}

impl<'a> Gfx<'a> {
    /// Draws only inside these boxes.
    pub fn new(to: Picture, kit: &'a Kit, only: &[Rect]) -> Gfx<'a> {
        let whole = (0, 0, to.w, to.h);
        let list: Vec<Box4> = only.iter().filter_map(|r| cut((r.x as i32, r.y as i32, r.right().ceil() as i32, r.bottom().ceil() as i32), whole)).collect();
        let area = apart(&list);
        let mut g = null_mut();
        unsafe {
            windows_sys::Win32::Graphics::Gdi::GdiFlush();
            GdipCreateFromHDC(to.dc, &mut g);
            GdipSetTextRenderingHint(g, 5);
        }
        let x = Gfx { g, kit, to, clips: RefCell::new(vec![area]), shift: Cell::new((0.0, 0.0)) };
        x.limit();
        x
    }
    /// Tells GDI+ about the current boxes.
    fn limit(&self) {
        let c = self.clips.borrow();
        let list = c.last().unwrap();
        if list.is_empty() { unsafe { GdipSetClipRect(self.g, -9.0, -9.0, 1.0, 1.0, 0); } }
        for (i, b) in list.iter().enumerate() { unsafe { GdipSetClipRect(self.g, b.0 as f32, b.1 as f32, (b.2 - b.0) as f32, (b.3 - b.1) as f32, if i == 0 { 0 } else { 2 }); } }
    }
    pub fn flush(&self) { unsafe { GdipFlush(self.g, 1); windows_sys::Win32::Graphics::Gdi::GdiFlush(); } }
    pub fn place(&self, x: f32, y: f32) { self.shift.set((x, y)) }
    fn put(&self, r: Rect) -> Rect { let s = self.shift.get(); rect(r.x + s.0, r.y + s.1, r.w, r.h) }
    pub fn clip(&self, r: Rect) {
        let r = self.put(r);
        let b = (r.x.round() as i32, r.y.round() as i32, r.right().round() as i32, r.bottom().round() as i32);
        let next = self.clips.borrow().last().unwrap().iter().filter_map(|c| cut(*c, b)).collect();
        self.clips.borrow_mut().push(next);
        self.limit();
    }
    pub fn unclip(&self) { self.clips.borrow_mut().pop(); self.limit() }

    /// Goes over the pixels in a box, row by row, giving each row as a slice with its place.
    fn rows(&self, r: Rect, mut f: impl FnMut(i32, i32, &mut [u32])) {
        let b = (r.x.floor() as i32, r.y.floor() as i32, r.right().ceil() as i32, r.bottom().ceil() as i32);
        for c in self.clips.borrow().last().unwrap() {
            let Some(c) = cut(*c, b) else { continue };
            for y in c.1..c.3 { f(c.0, y, unsafe { std::slice::from_raw_parts_mut(self.to.pixels.add((y * self.to.w + c.0) as usize), (c.2 - c.0) as usize) }) }
        }
    }

    pub fn round(&self, c: Color, r: Rect, radius: f32) {
        let r = self.put(r);
        if r.w <= 0.0 || r.h <= 0.0 { return }
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        let (cx, cy, hw, hh) = (r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0, r.h / 2.0);
        let strong = c >> 24;
        let full = strong + (strong >> 7);
        self.rows(r, |x0, y, row| {
            let py = y as f32 + 0.5;
            let dy = (py - cy).abs() - hh;
            // Away from the corners and edges the row is one colour.
            let inset = if dy < -radius - 0.5 { 1.0 } else if dy < -1.0 { radius + 1.0 } else { f32::MAX };
            let from = ((r.x + inset).ceil() - x0 as f32).clamp(0.0, row.len() as f32) as usize;
            let to = ((r.right() - inset).floor() - x0 as f32).clamp(0.0, row.len() as f32) as usize;
            let (from, to) = if to > from { (from, to) } else { (0, 0) };
            let edge = |row: &mut [u32], i: usize| {
                let cover = (0.5 - away((x0 + i as i32) as f32 + 0.5, py, cx, cy, hw, hh, radius)).clamp(0.0, 1.0);
                if cover > 0.0 { row[i] = mix(row[i], c, (cover * full as f32) as u32) }
            };
            for i in 0..from { edge(row, i) }
            for i in to..row.len() { edge(row, i) }
            if full == 256 { row[from..to].fill(c) } else { for p in &mut row[from..to] { *p = mix(*p, c, full) } }
        });
    }
    /// A line along the edge of a rounded box, one pixel wide.
    pub fn outline(&self, c: Color, r: Rect, radius: f32) {
        let r = self.put(r);
        let (cx, cy, hw, hh) = (r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0, r.h / 2.0);
        self.rows(rect(r.x - 1.0, r.y - 1.0, r.w + 2.0, r.h + 2.0), |x0, y, row| {
            let py = y as f32 + 0.5;
            let near = (py - cy).abs() - hh > -1.6;
            let corner = (py - cy).abs() - hh > -radius - 1.0;
            let side = if near { f32::MAX } else if corner { radius + 2.0 } else { 2.0 };
            for i in 0..row.len() {
                let px = (x0 + i as i32) as f32 + 0.5;
                if px > r.x + side && px < r.right() - side { continue }
                let cover = 1.0 - away(px, py, cx, cy, hw, hh, radius).abs();
                if cover > 0.0 { row[i] = mix(row[i], c, (cover * 256.0) as u32) }
            }
        });
    }
    /// A plain box in whole pixels.
    pub fn fill(&self, c: Color, r: Rect) {
        let r = self.put(r);
        let strong = c >> 24;
        let r = rect(r.x.round(), r.y.round(), r.w.round().max(1.0), r.h.round().max(1.0));
        if strong < 255 { self.flush() }
        self.rows(r, |_, _, row| if strong == 255 { row.fill(c) } else { for p in row { *p = mix(*p, c, strong + (strong >> 7)) } });
    }
    pub fn dot(&self, c: Color, x: f32, y: f32, radius: f32) { self.round(c, rect(x - radius, y - radius, radius * 2.0, radius * 2.0), radius) }

    /// A line through points that go from left to right.
    pub fn lines(&self, c: Color, w: f32, points: &[Point]) {
        let s = self.shift.get();
        let half = w / 2.0;
        let b = points.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, p| (b.0.min(p.x + s.0), b.1.min(p.y + s.1), b.2.max(p.x + s.0), b.3.max(p.y + s.1)));
        let (x0, y0) = ((b.0 - half - 1.0).floor().max(-2.0) as i32, (b.1 - half - 1.0).floor().max(-2.0) as i32);
        let (x1, y1) = ((b.2 + half + 1.0).ceil().min(self.to.w as f32 + 2.0) as i32, (b.3 + half + 1.0).ceil().min(self.to.h as f32 + 2.0) as i32);
        if x1 <= x0 || y1 <= y0 { return }
        let wide = (x1 - x0) as usize;
        // Collected first, so that where two pieces meet isn't drawn twice.
        let mut cover = vec![0u8; wide * (y1 - y0) as usize];
        for k in points.windows(2) {
            let (a, d) = ((k[0].x + s.0, k[0].y + s.1), (k[1].x - k[0].x, k[1].y - k[0].y));
            let long = (d.0 * d.0 + d.1 * d.1).max(1e-6);
            let clamp = |v: f32, lo: i32, hi: i32| (v as i32).clamp(lo, hi);
            let (l, r) = (clamp((a.0.min(a.0 + d.0) - half - 1.0).floor(), x0, x1), clamp((a.0.max(a.0 + d.0) + half + 1.0).ceil(), x0, x1));
            let (t, u) = (clamp((a.1.min(a.1 + d.1) - half - 1.0).floor(), y0, y1), clamp((a.1.max(a.1 + d.1) + half + 1.0).ceil(), y0, y1));
            for y in t..u {
                for x in l..r {
                    let v = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
                    let part = ((v.0 * d.0 + v.1 * d.1) / long).clamp(0.0, 1.0);
                    let (ex, ey) = (v.0 - d.0 * part, v.1 - d.1 * part);
                    let far = ex * ex + ey * ey;
                    if far >= (half + 0.5) * (half + 0.5) { continue }
                    let v = ((half + 0.5 - far.sqrt()).min(1.0) * 255.0) as u8;
                    let at = &mut cover[(y - y0) as usize * wide + (x - x0) as usize];
                    *at = (*at).max(v);
                }
            }
        }
        let strong = c >> 24;
        self.rows(rect(x0 as f32, y0 as f32, wide as f32, (y1 - y0) as f32), |x, y, row| {
            let from = (y - y0) as usize * wide + (x - x0) as usize;
            for (p, v) in row.iter_mut().zip(&cover[from..]) { if *v > 0 { *p = mix(*p, c, (*v as u32 * strong + 254) / 254) } }
        });
    }

    /// The area under such a line, fading out downwards from `fade.0` to `fade.1`.
    pub fn under(&self, points: &[Point], bottom: f32, fade: (f32, f32), c: Color, from: f32, to: f32) {
        let s = self.shift.get();
        let (left, right) = (points[0].x + s.0, points[points.len() - 1].x + s.0);
        let (l, r) = ((left.floor() as i32).max(0), (right.ceil() as i32).min(self.to.w));
        if r <= l { return }
        let mut k = 0;
        let heights: Vec<f32> = (l..r).map(|x| {
            let x = (x as f32 + 0.5 - s.0).clamp(points[0].x, points[points.len() - 1].x);
            while k + 2 < points.len() && points[k + 1].x < x { k += 1 }
            let (a, b) = (points[k], points[k + 1]);
            a.y + s.1 + (b.y - a.y) * ((x - a.x) / (b.x - a.x).max(1e-4)).clamp(0.0, 1.0)
        }).collect();
        let top = heights.iter().copied().fold(f32::MAX, f32::min);
        let (bottom, fade) = (bottom + s.1, (fade.0 + s.1, fade.1 + s.1));
        self.rows(rect(l as f32, top, (r - l) as f32, bottom - top), |x, y, row| {
            let part = ((y as f32 + 0.5 - fade.0) / (fade.1 - fade.0)).clamp(0.0, 1.0);
            let strong = (from + (to - from) * part) * 256.0 / 255.0;
            for (p, h) in row.iter_mut().zip(&heights[(x - l) as usize..]) {
                let cover = (y as f32 + 1.0 - h).clamp(0.0, 1.0);
                if cover > 0.0 { *p = mix(*p, c, (strong * cover + 0.5) as u32) }
            }
        });
    }

    /// A gauge bar with round ends, starting at the lower left. It turns from one colour into the other towards the right.
    pub fn arc(&self, a: Color, b: Color, w: f32, r: Rect, room: f32, sweep: f32) {
        let r = self.put(r);
        let (cx, cy, radius, half) = (r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0, w / 2.0);
        let end = |deg: f32| { let t = deg.to_radians(); (radius * t.cos(), radius * t.sin()) };
        let (first, last) = (end(135.0), end(135.0 + sweep));
        let strong = a >> 24;
        let g = half + 1.0;
        let (inner, outer) = ((radius - g).max(0.0).powi(2), (radius + g).powi(2));
        let turn = std::f32::consts::TAU;
        self.rows(rect(r.x - g, r.y - g, r.w + g * 2.0, r.h + g * 2.0), |x0, y, row| {
            let vy = y as f32 + 0.5 - cy;
            for (i, p) in row.iter_mut().enumerate() {
                let vx = (x0 + i as i32) as f32 + 0.5 - cx;
                let far = vx * vx + vy * vy;
                if far < inner || far > outer { continue }
                let mut angle = vy.atan2(vx) - 0.75 * std::f32::consts::PI;
                if angle < 0.0 { angle += turn }
                let gap = if angle <= sweep.to_radians() { (far.sqrt() - radius).abs() }
                    else { ((vx - first.0).powi(2) + (vy - first.1).powi(2)).min((vx - last.0).powi(2) + (vy - last.1).powi(2)).sqrt() };
                let cover = (half + 0.5 - gap).clamp(0.0, 1.0);
                if cover <= 0.0 { continue }
                let c = if a == b { a } else { blend(a, b, (vx + cx - r.x + room) / (r.w + room * 2.0)) };
                *p = mix(*p, c, (cover * (strong + (strong >> 7)) as f32) as u32);
            }
        });
    }

    pub fn text(&self, s: &str, font: Font, c: Color, r: Rect, align: Align) {
        let r = self.put(r);
        // Whole pixels, so text looks the same whichever part is redrawn.
        let r = rect(r.x, r.y.round(), r.w, r.h);
        let b = (r.x.floor() as i32, r.y as i32, r.right().ceil() as i32, r.bottom().ceil() as i32);
        if !self.clips.borrow().last().unwrap().iter().any(|c| cut(*c, b).is_some()) { return }
        let t: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let mut b = null_mut();
            GdipCreateSolidFill(c, &mut b);
            GdipDrawString(self.g, t.as_ptr(), t.len() as i32, self.kit.fonts[font as usize], &r, self.kit.formats[align as usize], b);
            GdipDeleteBrush(b);
        }
    }
    pub fn width(&self, s: &str, font: Font) -> f32 {
        let t: Vec<u16> = s.encode_utf16().collect();
        let (mut out, mut a, mut b) = (Rect::default(), 0, 0);
        unsafe { GdipMeasureString(self.g, t.as_ptr(), t.len() as i32, self.kit.fonts[font as usize], &Rect::default(), null_mut(), &mut out, &mut a, &mut b); }
        out.w
    }
}
