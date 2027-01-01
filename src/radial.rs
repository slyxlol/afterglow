//! The quick menu: a blob in the top left corner of the screen, with bubbles that pop out of it while a key is held.
//! Moving to a bubble and letting go of the key does what it stands for. A short press leaves the menu open for a click.
//! Pushing the mouse into the corner lets a small logo peek out, and pulling the mouse away from there opens the menu too.

use crate::sound::{Live, Pop};
use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus::{
    FlushIntentionSync, FontStyleRegular, GdipCreateBitmapFromScan0, GdipCreateFont, GdipCreateFontFamilyFromName, GdipCreateSolidFill, GdipDeleteBrush,
    GdipDeleteFont, GdipDeleteFontFamily, GdipDeleteGraphics, GdipDisposeImage, GdipDrawString, GdipFillEllipse, GdipFillPie, GdipFlush,
    GdipGetImageGraphicsContext, GdipMeasureString, GdipResetWorldTransform, GdipScaleWorldTransform, GdipSetSmoothingMode, GdipSetTextRenderingHint,
    GdipTranslateWorldTransform, GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, GpBitmap, GpFont, GpGraphics, MatrixOrderPrepend, RectF,
    SmoothingModeAntiAlias, TextRenderingHintAntiAlias, UnitPixel,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON};
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE,
    RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

// Sizes are for a 96 DPI screen and scaled when used. The corner of the screen is 0,0.
const WIDTH: f32 = 520.0;
const HEIGHT: f32 = 372.0;
/// From the corner to the middle of every bubble, and between two of them in degrees.
const REACH: f32 = 262.0;
const BETWEEN: f32 = 14.8;
const BUBBLE: f32 = 27.0;
/// How much bigger one gets under the mouse.
const GROWS: f32 = 0.2;
/// The middle of the logo on the blob.
const LOGO: f32 = 47.0;
/// How big the blob is when it only peeks out of the corner, and how far the mouse has to be pulled to open it.
const PEEK: f32 = 0.42;
const PULL: f32 = 42.0;
/// Closer to the corner than this, no bubble is meant.
const NEAR: f32 = 150.0;
/// Shapes that come closer than this flow into each other.
const GOO: f32 = 46.0;

// In seconds.
/// A press that is shorter leaves the menu open.
const TAP: f32 = 0.22;
/// A menu that was left open closes by itself when nobody uses it.
const FORGOTTEN: f32 = 8.0;
const LEAVES: f32 = 0.34;
/// The logo in the corner goes away when nothing happens.
const PEEKS: f32 = 2.5;

/// When the menu was opened last, for a bookmark of that moment.
pub static OPENED: AtomicI64 = AtomicI64::new(0);
static OPEN: AtomicBool = AtomicBool::new(false);

// For tests, which never touch the real mouse and keyboard: a new place of the pointer, and letting go of the key.
const WM_TEST_POINT: u32 = WM_APP + 1;
const WM_TEST_RELEASE: u32 = WM_APP + 2;

pub enum Sign {
    Icon(char),
    Text(String),
    Record,
    Stop,
}

pub struct Bubble {
    /// The command of the main window.
    pub id: usize,
    pub sign: Sign,
    pub label: String,
}

pub struct Setup {
    pub bubbles: Vec<Bubble>,
    /// The key that is held.
    pub key: u32,
    pub volume: u32,
    pub on: bool,
    pub recording: bool,
    pub window: crate::Window,
    /// Only peeks out of the corner at first.
    pub corner: bool,
}

/// A length of time that fits in a bubble.
pub fn short(seconds: u32) -> String {
    if seconds % 60 == 0 { format!("{}m", seconds / 60) } else { format!("{seconds}s") }
}

/// Where it peeks out: the top left corner of one of the monitors.
static PEEKS_AT: Mutex<(i32, i32)> = Mutex::new((0, 0));

/// Whether the mouse was just pushed into the top left corner of a monitor.
/// With another monitor next to it the mouse goes on there, but then it slid along the edge.
fn pushed(last: (i32, i32), now: (i32, i32), screen: &RECT) -> bool {
    let inside = |(x, y): (i32, i32)| (screen.left..screen.right).contains(&x) && (screen.top..screen.bottom).contains(&y);
    let (x, y) = (now.0 - screen.left, now.1 - screen.top);
    if inside(now) {
        return x <= 6 && y <= 6;
    }
    inside(last) && (x < 0 && (0..=3).contains(&y) || y < 0 && (0..=3).contains(&x))
}

/// Whether the menu may peek out on the monitor with this corner.
fn is_wanted(wanted: &str, screen: &RECT) -> bool {
    match wanted {
        "off" => false,
        "all" => true,
        "main" => (screen.left, screen.top) == (0, 0),
        id => crate::screens::all().iter().any(|s| s.id == id && s.corner() == (screen.left, screen.top)),
    }
}

/// Looks where the mouse is. Called all the time, on one thread.
pub fn is_pushed(wanted: &str) -> bool {
    thread_local! {
        static LAST: Cell<(i32, i32)> = const { Cell::new((-1, -1)) };
        /// The corner it came from last, until the mouse was away from it.
        static STAYS: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    }
    let mut at = POINT::default();
    if unsafe { GetCursorPos(&mut at) }.is_err() {
        return false;
    }
    let now = (at.x, at.y);
    let last = LAST.replace(now);
    if last == now {
        return false;
    }
    if STAYS.get().is_some_and(|(x, y)| (now.0 - x).abs() > 90 || (now.1 - y).abs() > 90) {
        STAYS.set(None);
    }
    // The monitor it is on now, and the one it came from.
    let screens = [now, last].map(|(x, y)| crate::screens::around(POINT { x, y }));
    let Some(screen) = screens.into_iter().flatten().find(|s| pushed(last, now, s)) else { return false };
    let corner = (screen.left, screen.top);
    if STAYS.get() == Some(corner) || unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0 {
        return false;
    }
    if OPEN.load(Ordering::Relaxed) || crate::game::current().is_some() || !is_wanted(wanted, &screen) {
        return false;
    }
    STAYS.set(Some(corner));
    if now.0 < corner.0 || now.1 < corner.1 {
        // Caught, so it can be felt that the corner is there. Another push goes on to the other monitor.
        let caught = (corner.0 + 1, corner.1 + 1);
        let _ = unsafe { SetCursorPos(caught.0, caught.1) };
        LAST.set(caught);
    }
    *PEEKS_AT.lock().unwrap() = corner;
    true
}

/// Opens it on its own thread. Does nothing when it is open already.
pub fn open(setup: Setup) {
    if OPEN.swap(true, Ordering::Relaxed) {
        return;
    }
    OPENED.store(crate::now(), Ordering::Relaxed);
    std::thread::spawn(move || {
        if let Err(e) = unsafe { run(&setup) } {
            crate::log(&format!("Quick menu: {}", e.message()));
        }
        OPEN.store(false, Ordering::Relaxed);
    });
}

/// A value that swings to where it should be.
#[derive(Clone, Copy, Default)]
struct Spring {
    at: f32,
    speed: f32,
}

impl Spring {
    fn step(&mut self, to: f32, pull: f32, brake: f32, seconds: f32) {
        // In small steps, or a slow moment would make it fly away.
        let steps = (seconds / 0.004).ceil().max(1.0);
        let dt = seconds / steps;
        for _ in 0..steps as i32 {
            self.speed += ((to - self.at) * pull - self.speed * brake) * dt;
            self.at += self.speed * dt;
        }
    }
}

/// How the menu looks at one moment.
struct Look {
    /// Since it was first seen.
    time: f32,
    /// When the bubbles began to come out. None while it only peeks out of the corner.
    opened: Option<f32>,
    blob: Spring,
    /// How far every bubble is out, and how much the mouse is on it.
    out: Vec<Spring>,
    hover: Vec<Spring>,
    /// The bubble that was chosen, and how long ago.
    picked: Option<(usize, f32)>,
    /// Since it began to close.
    leaving: Option<f32>,
    pointer: (f32, f32),
    /// Follows the pointer slowly.
    lean: (f32, f32),
}

impl Look {
    fn new(count: usize) -> Self {
        Look {
            time: 0.0,
            opened: None,
            blob: Spring::default(),
            out: vec![Spring::default(); count],
            hover: vec![Spring::default(); count],
            picked: None,
            leaving: None,
            pointer: (LOGO + 12.0, LOGO + 12.0),
            lean: (0.7, 0.7),
        }
    }

    /// The angle of a bubble in degrees, from the top edge of the screen. The others make room for the one under the mouse.
    fn angle(&self, n: usize) -> f32 {
        let first = 45.0 - BETWEEN * (self.out.len() as f32 - 1.0) / 2.0;
        let pushed: f32 = self.hover.iter().enumerate().map(|(i, h)| (n as f32 - i as f32).signum() * if i == n { 0.0 } else { h.at * 1.6 }).sum();
        (first + BETWEEN * n as f32 + pushed).clamp(7.5, 82.5)
    }

    /// The middle and the radius of a bubble.
    fn bubble(&self, n: usize) -> (f32, f32, f32) {
        let (sin, cos) = self.angle(n).to_radians().sin_cos();
        let out = self.out[n].at;
        let far = 52.0 + (REACH - 52.0) * out;
        // They never stand quite still.
        let far = far + (self.time * 1.7 + n as f32 * 1.3).sin() * 1.6 * out;
        (cos * far, sin * far, (BUBBLE * (0.15 + 0.85 * out) * (1.0 + GROWS * self.hover[n].at)).max(0.0))
    }

    /// The bubble that is meant by the pointer.
    fn aimed(&self) -> Option<usize> {
        let (x, y) = self.pointer;
        if x.hypot(y) < NEAR || self.leaving.is_some() || self.opened.is_none() {
            return None;
        }
        let angle = y.atan2(x).to_degrees();
        let apart = |n: &usize| (self.angle(*n) - angle).abs();
        (0..self.out.len()).min_by(|a, b| apart(a).total_cmp(&apart(b))).filter(|n| apart(n) < BETWEEN)
    }

    /// Goes on by this many seconds.
    fn step(&mut self, seconds: f32, hover: Option<usize>) {
        self.time += seconds;
        let gone = self.leaving;
        if let Some(t) = &mut self.leaving {
            *t += seconds;
        }
        if let Some((_, t)) = &mut self.picked {
            *t += seconds;
        }
        match gone {
            None => self.blob.step(if self.opened.is_some() { 1.0 } else { PEEK }, 210.0, 19.0, seconds),
            Some(t) if t > 0.10 => self.blob.step(0.0, 340.0, 36.0, seconds),
            Some(_) => {}
        }
        for n in 0..self.out.len() {
            // One after the other.
            let begins = 0.05 + n as f32 * 0.028;
            let chosen = self.picked.is_some_and(|p| p.0 == n);
            match gone {
                None if self.opened.is_some_and(|o| self.time - o >= begins) => self.out[n].step(1.0, 330.0, 20.0, seconds),
                // The chosen one stays and fades away where it is.
                Some(_) if !chosen => self.out[n].step(0.0, 420.0, 40.0, seconds),
                _ => {}
            }
            self.hover[n].step((hover == Some(n) || chosen) as i32 as f32, 420.0, 27.0, seconds);
        }
        let (x, y) = self.pointer;
        let far = x.hypot(y).max(1.0);
        let follow = 1.0 - (-seconds * 10.0).exp();
        self.lean.0 += (x / far - self.lean.0) * follow;
        self.lean.1 += (y / far - self.lean.1) * follow;
    }

    fn visible(&self) -> f32 {
        let out = self.leaving.map_or(0.0, |t| ((t - LEAVES + 0.16) / 0.16).clamp(0.0, 1.0));
        (self.time / 0.06).min(1.0) * (1.0 - out)
    }
}

/// The distance to two shapes that flow into each other when they are close.
fn flow(a: f32, b: f32, goo: f32) -> f32 {
    let near = (goo - (a - b).abs()).max(0.0) / goo;
    a.min(b) - near * near * goo * 0.25
}

/// Draws the shapes, every pixel from its distance to them. `pixels` has premultiplied colors.
fn shapes(pixels: &mut [u32], width: usize, scale: f32, look: &Look) {
    let size = look.blob.at.max(0.0);
    let t = look.time;
    // The blob is made of a few circles that wander around. One of them leans to the pointer.
    let round = |angle: f32, far: f32| (angle.cos() * far * size, angle.sin() * far * size);
    let (a, b) = (round(0.35 + (t * 0.9).sin() * 0.25, 62.0), round(1.2 + (t * 0.7 + 2.0).sin() * 0.25, 62.0));
    let lobes = [
        (16.0 * size, 16.0 * size, 94.0 * size),
        (a.0, a.1, (58.0 + (t * 1.3).sin() * 3.0) * size),
        (b.0, b.1, (58.0 + (t * 1.1 + 1.0).sin() * 3.0) * size),
        (look.lean.0 * 78.0 * size, look.lean.1 * 78.0 * size, 50.0 * size),
    ];
    let bubbles: Vec<_> = (0..look.out.len())
        .map(|n| {
            let (x, y, r) = look.bubble(n);
            let flash = look.picked.filter(|p| p.0 == n).map_or(0.0, |p| (1.0 - p.1 / LEAVES).clamp(0.0, 1.0));
            (x, y, r, look.hover[n].at.clamp(0.0, 1.2), flash)
        })
        .collect();
    let dark = ((size - 0.6) / 0.4).clamp(0.0, 1.0);
    // Nothing is drawn further away while it only peeks out.
    let far = if look.opened.is_none() { 170.0 * size + 8.0 } else { f32::MAX };
    for (row, line) in pixels.chunks_exact_mut(width).enumerate() {
        let y = (row as f32 + 0.5) / scale;
        for (column, pixel) in line.iter_mut().enumerate() {
            let x = (column as f32 + 0.5) / scale;
            if x > far || y > far {
                *pixel = 0;
                continue;
            }
            // A soft shade, so the menu can be read on a bright screen too.
            let near = (1.0 - (x * x + y * y).sqrt() / 365.0).max(0.0);
            let mut alpha = near * near * (3.0 - 2.0 * near) * 0.55 * dark;
            let mut light = 0.0;

            let mut blob = f32::MAX;
            for (i, (cx, cy, r)) in lobes.iter().enumerate() {
                let d = ((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt() - r;
                blob = if i == 0 { d } else { flow(blob, d, 34.0) };
            }
            let (mut edge, mut white, mut hot) = (blob, 0.0f32, 0.0f32);
            for &(cx, cy, r, hover, flash) in &bubbles {
                let d = ((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt() - r;
                if d > 90.0 {
                    continue;
                }
                edge = edge.min(flow(blob, d, GOO));
                let around = (-d.max(0.0) / 13.0).exp();
                hot = hot.max(hover.min(1.0) * around);
                light += hover * 0.5 * around * around.sqrt();
                if flash > 0.0 {
                    white = white.max(flash * (0.5 - d * scale).clamp(0.0, 1.0));
                    // A ring that runs away from it.
                    let ring = (d - (1.0 - flash) * 30.0) / 2.2;
                    light += flash * 0.7 * (-ring * ring).exp();
                }
            }
            let light = light.min(1.0);
            alpha = alpha * (1.0 - light) + light;
            let mut color = light;

            let inside = (0.5 - edge * scale).clamp(0.0, 1.0);
            if inside > 0.0 {
                // A thin line of light around it, and a bit of it inside, like on a drop.
                let line = (1.0 - ((edge + 1.1) * scale.max(1.0) / 1.15).abs()).clamp(0.0, 1.0);
                let drop = (edge / 9.0).exp();
                let gray = (0.035 + drop * (0.07 + 0.2 * hot) + line * (0.26 + 0.74 * hot)).min(1.0);
                let gray = gray + (1.0 - gray) * white;
                color = color * (1.0 - inside) + gray * inside;
                alpha = alpha * (1.0 - inside) + inside;
            }
            let (color, alpha) = ((color * 255.0) as u32, (alpha * 255.0 + 0.5) as u32);
            let color = color.min(alpha);
            *pixel = alpha << 24 | color << 16 | color << 8 | color;
        }
    }
}

/// Where the menu is drawn.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    size: SIZE,
    pixels: *mut u32,
    image: *mut GpBitmap,
    graphics: *mut GpGraphics,
    /// For icons, for the short texts in bubbles, and for the labels.
    fonts: [*mut GpFont; 3],
    scale: f32,
}

const ICONS: usize = 0;
const SHORT: usize = 1;
const LABEL: usize = 2;

impl Canvas {
    unsafe fn new(scale: f32) -> Result<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let size = SIZE { cx: (WIDTH * scale) as i32, cy: (HEIGHT * scale) as i32 };
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size.cx,
                    biHeight: -size.cy,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0)?;
            let old = SelectObject(dc, bitmap.into());
            const PREMULTIPLIED: i32 = 0xE200B;
            let (mut image, mut graphics) = (std::ptr::null_mut(), std::ptr::null_mut());
            GdipCreateBitmapFromScan0(size.cx, size.cy, size.cx * 4, PREMULTIPLIED, Some(pixels as _), &mut image);
            GdipGetImageGraphicsContext(image as _, &mut graphics);
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAlias);
            let fonts = [(w!("Segoe MDL2 Assets"), 20.0), (w!("Segoe UI Black"), 15.0), (w!("Segoe UI Semibold"), 15.0)].map(|(name, size)| {
                let (mut family, mut font) = (std::ptr::null_mut(), std::ptr::null_mut());
                GdipCreateFontFamilyFromName(name, std::ptr::null_mut(), &mut family);
                GdipCreateFont(family, size, FontStyleRegular.0, UnitPixel, &mut font);
                GdipDeleteFontFamily(family);
                font
            });
            Ok(Canvas { dc, bitmap, old, size, pixels: pixels as _, image, graphics, fonts, scale })
        }
    }

    unsafe fn draw(&self, setup: &Setup, look: &Look, own_pointer: bool) {
        unsafe {
            let pixels = std::slice::from_raw_parts_mut(self.pixels, (self.size.cx * self.size.cy) as usize);
            shapes(pixels, self.size.cx as usize, self.scale, look);
            self.logo(setup, look);
            for (n, bubble) in setup.bubbles.iter().enumerate() {
                self.sign(&bubble.sign, look, n);
                self.label(&bubble.label, look, n);
            }
            if own_pointer && look.leaving.is_none() && look.pointer.0.hypot(look.pointer.1) > 96.0 && look.hover.iter().all(|h| h.at < 0.5) {
                GdipScaleWorldTransform(self.graphics, self.scale, self.scale, MatrixOrderPrepend);
                let (x, y) = look.pointer;
                self.disc((x, y, 5.0), 0x60000000);
                self.disc((x, y, 3.5), 0xFFFFFFFF);
                GdipResetWorldTransform(self.graphics);
            }
            GdipFlush(self.graphics, FlushIntentionSync);
        }
    }

    unsafe fn disc(&self, (x, y, r): (f32, f32, f32), color: u32) {
        unsafe {
            let mut brush = std::ptr::null_mut();
            GdipCreateSolidFill(color, &mut brush);
            GdipFillEllipse(self.graphics, brush as _, x - r, y - r, 2.0 * r, 2.0 * r);
            GdipDeleteBrush(brush as _);
        }
    }

    /// The disc that is cut in two. It looks at the pointer, and its halves move apart when the menu opens.
    unsafe fn logo(&self, setup: &Setup, look: &Look) {
        let grown = look.blob.at;
        if grown <= 0.02 {
            return;
        }
        let color = if setup.recording { 0xFFFF4B3E } else if setup.on { 0xFFFFFFFF } else { 0xFF707070 };
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let cut = ((look.time - 0.12) / 0.3).clamp(0.0, 1.0);
        let cut = 1.0 - (1.0 - cut).powi(3);
        let radius = 27.0 * grown * (1.0 + 0.02 * (look.time * 2.1).sin());
        // Wider while a bubble is chosen.
        let open = 1.0 + look.hover.iter().map(|h| h.at).fold(0.0, f32::max) * 0.45;
        let (along, away) = (radius * 0.115 * cut * half, radius * 0.0865 * cut * open * half);
        let (x, y) = ((LOGO + look.lean.0 * 7.0) * grown, (LOGO + look.lean.1 * 7.0) * grown);
        unsafe {
            GdipScaleWorldTransform(self.graphics, self.scale, self.scale, MatrixOrderPrepend);
            let mut brush = std::ptr::null_mut();
            GdipCreateSolidFill(color, &mut brush);
            for (way, start) in [(1.0, 135.0), (-1.0, 315.0)] {
                let (x, y) = (x + (along - away) * way, y - (along + away) * way);
                GdipFillPie(self.graphics, brush as _, x - radius, y - radius, 2.0 * radius, 2.0 * radius, start, 180.0);
            }
            GdipDeleteBrush(brush as _);
            GdipResetWorldTransform(self.graphics);
        }
    }

    unsafe fn sign(&self, sign: &Sign, look: &Look, n: usize) {
        let (x, y, r) = look.bubble(n);
        let shown = ((look.out[n].at - 0.55) / 0.35).clamp(0.0, 1.0);
        let hover = look.hover[n].at.clamp(0.0, 1.0);
        if shown <= 0.0 {
            return;
        }
        // Dark on the white of a chosen bubble.
        let flash = look.picked.filter(|p| p.0 == n).map_or(0.0, |p| (1.0 - p.1 / LEAVES).clamp(0.0, 1.0));
        let gray = ((200.0 + 55.0 * hover) * if flash > 0.45 { 0.0 } else { 1.0 }) as u32;
        let alpha = ((shown * 255.0) as u32) << 24;
        let (color, red) = (alpha | gray << 16 | gray << 8 | gray, alpha | 0xFF4B3E);
        unsafe {
            GdipScaleWorldTransform(self.graphics, self.scale, self.scale, MatrixOrderPrepend);
            GdipTranslateWorldTransform(self.graphics, x, y, MatrixOrderPrepend);
            GdipScaleWorldTransform(self.graphics, r / BUBBLE, r / BUBBLE, MatrixOrderPrepend);
            match sign {
                Sign::Icon(icon) => self.text(&icon.to_string(), ICONS, color, None),
                Sign::Text(text) => self.text(text, SHORT, color, None),
                Sign::Record => self.disc((0.0, 0.0, 8.0), red),
                Sign::Stop => crate::glass::fill(self.graphics, [-7.0, -7.0, 14.0, 14.0], 2.0, (red, red), true),
            }
            GdipResetWorldTransform(self.graphics);
        }
    }

    /// What the bubble under the mouse does, on its outer side.
    unsafe fn label(&self, label: &str, look: &Look, n: usize) {
        let shown = (look.hover[n].at * 1.4 - 0.4).clamp(0.0, 1.0) * look.leaving.map_or(1.0, |t| (1.0 - t / 0.2).max(0.0));
        if shown <= 0.0 {
            return;
        }
        let (sin, cos) = look.angle(n).to_radians().sin_cos();
        unsafe {
            GdipScaleWorldTransform(self.graphics, self.scale, self.scale, MatrixOrderPrepend);
            let (width, height) = (self.measure(label, LABEL).Width + 14.0, 28.0);
            let far = REACH + BUBBLE * (1.0 + GROWS) + 10.0 + (1.0 - shown) * -8.0;
            let (x, y) = (cos * far - (1.0 - cos) * width / 2.0, sin * far - (1.0 - sin) * height / 2.0);
            let (x, y) = (x.max(10.0), y.max(8.0));
            let back = ((shown * 235.0) as u32) << 24 | 0x080808;
            crate::glass::fill(self.graphics, [x, y, width, height], 3.0, (back, back), true);
            self.text(label, LABEL, ((shown * 255.0) as u32) << 24 | 0xFFFFFF, Some((x + width / 2.0, y + height / 2.0)));
            GdipResetWorldTransform(self.graphics);
        }
    }

    unsafe fn measure(&self, text: &str, font: usize) -> RectF {
        let (text, room, mut bounds) = (HSTRING::from(text), RectF { X: 0.0, Y: 0.0, Width: 2000.0, Height: 200.0 }, RectF::default());
        unsafe { GdipMeasureString(self.graphics, &text, -1, self.fonts[font], &room, std::ptr::null(), &mut bounds, &mut 0, &mut 0) };
        bounds
    }

    /// Around a point, or around 0,0.
    unsafe fn text(&self, text: &str, font: usize, color: u32, middle: Option<(f32, f32)>) {
        unsafe {
            let (x, y) = middle.unwrap_or_default();
            let bounds = self.measure(text, font);
            let place = RectF { X: x - bounds.Width / 2.0, Y: y - bounds.Height / 2.0, Width: bounds.Width + 2.0, Height: bounds.Height + 2.0 };
            let mut brush = std::ptr::null_mut();
            GdipCreateSolidFill(color, &mut brush);
            GdipDrawString(self.graphics, &HSTRING::from(text), -1, self.fonts[font], &place, std::ptr::null(), brush as _);
            GdipDeleteBrush(brush as _);
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            for font in self.fonts {
                GdipDeleteFont(font);
            }
            GdipDeleteGraphics(self.graphics);
            GdipDisposeImage(self.image as _);
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

unsafe fn run(setup: &Setup) -> Result<()> {
    unsafe {
        let mut gdi_plus = 0;
        let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        GdiplusStartup(&mut gdi_plus, &input, std::ptr::null_mut());
        // The key opens it on the main monitor, where the game is.
        let (x, y) = if setup.corner { *PEEKS_AT.lock().unwrap() } else { (0, 0) };
        let at = POINT { x, y };
        let scale = crate::screens::dpi(MonitorFromPoint(at, MONITOR_DEFAULTTOPRIMARY)) as f32 / 96.0;
        let result = Canvas::new(scale).and_then(|canvas| live(setup, &canvas, at));
        GdiplusShutdown(gdi_plus);
        result
    }
}

/// How far the mouse moved, from what Windows sends about the device itself. A game may hold the cursor at one place.
unsafe fn moved(message: &MSG) -> (i32, i32) {
    let mut data = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    unsafe {
        let read = GetRawInputData(HRAWINPUT(message.lParam.0 as _), RID_INPUT, Some(&mut data as *mut _ as _), &mut size, size_of::<RAWINPUTHEADER>() as u32);
        if read == u32::MAX || read == 0 || data.data.mouse.usFlags.0 & MOUSE_MOVE_ABSOLUTE.0 != 0 {
            return (0, 0);
        }
        (data.data.mouse.lLastX, data.data.mouse.lLastY)
    }
}

unsafe fn live(setup: &Setup, canvas: &Canvas, at: POINT) -> Result<()> {
    unsafe {
        let test = crate::testing().is_some();
        let down = |key: u32| GetAsyncKeyState(key as i32) < 0;
        // On the desktop the real cursor goes to the blob. In a game, which may hide or hold it, the menu has a pointer of its own.
        let mut cursor = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        let _ = GetCursorInfo(&mut cursor);
        let real = !test && (setup.corner || crate::game::current().is_none()) && cursor.flags.0 & CURSOR_SHOWING.0 != 0;

        let class = w!("AfterglowQuickMenu");
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        });
        // It never takes the keyboard away from the game, and in a game clicks go through it.
        let mut style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if !real || setup.corner {
            style |= WS_EX_TRANSPARENT;
        }
        let corner = if test { POINT { x: GetSystemMetrics(SM_XVIRTUALSCREEN), y: 300 } } else { at };
        let size = canvas.size;
        let window = CreateWindowExW(style, class, w!("Afterglow"), WS_POPUP, corner.x, corner.y, size.cx, size.cy, None, None, Some(instance), None)?;
        if !test {
            // Seen on the monitor, but not in clips.
            let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
        }
        let mouse = |flags, target| RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: flags, hwndTarget: target };
        if !real && !test {
            RegisterRawInputDevices(&[mouse(RIDEV_INPUTSINK, window)], size_of::<RAWINPUTDEVICE>() as u32)?;
        }
        let mut look = Look::new(setup.bubbles.len());
        if setup.corner {
            look.pointer = (1.0, 1.0);
        } else {
            look.opened = Some(0.0);
        }
        if real && !setup.corner {
            let _ = SetCursorPos((look.pointer.0 * canvas.scale) as i32, (look.pointer.1 * canvas.scale) as i32);
        }
        let sounds = Live::new(setup.volume);
        sounds.play(if setup.corner { Pop::Bubble(0) } else { Pop::Open });

        // A short press leaves it open. The same key, a click or Esc ends it then.
        let (mut held, mut left_open) = (test && !setup.corner || !test && down(setup.key), setup.corner || !test && !down(setup.key));
        let (mut clicking, mut hover, mut used) = (down(VK_LBUTTON.0 as u32), None, 0.0);
        let (mut popped, mut shown, mut test_held) = (0, false, !setup.corner);
        // The button was down when the menu was pulled out, so letting go of it chooses.
        let mut dragging = false;
        let mut last = Instant::now();
        let result = loop {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                match message.message {
                    WM_INPUT => {
                        let (x, y) = moved(&message);
                        let (x, y) = (look.pointer.0 + x as f32 * 0.6, look.pointer.1 + y as f32 * 0.6);
                        // It stays close, so going back is as quick.
                        let far = x.max(1.0).hypot(y.max(1.0));
                        let keep = (REACH / far).min(1.0);
                        look.pointer = ((x.max(6.0)) * keep, (y.max(6.0)) * keep);
                        used = look.time;
                    }
                    WM_TEST_POINT if test => (look.pointer, used) = ((message.wParam.0 as f32, message.lParam.0 as f32), look.time),
                    WM_TEST_RELEASE if test => test_held = false,
                    _ => {}
                }
                DispatchMessageW(&message);
            }
            if real {
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                let at = ((at.x - corner.x) as f32 / canvas.scale, (at.y - corner.y) as f32 / canvas.scale);
                if at != look.pointer {
                    (look.pointer, used) = (at, look.time);
                }
            }

            // The push that opened it may still go on. It ends in the corner, also with another monitor next to it.
            if real && look.opened.is_none() && look.time < 0.4 && (look.pointer.0 < 0.0 || look.pointer.1 < 0.0) {
                let _ = SetCursorPos(corner.x + 1, corner.y + 1);
                look.pointer = (1.0, 1.0);
            }
            let (x, y) = look.pointer;
            let (away, outside) = (x.hypot(y), x < 0.0 || y < 0.0);
            if look.leaving.is_none() && look.opened.is_none() {
                // Along an edge of the screen the mouse is just on its way to somewhere else.
                let pulled = away > PULL && !outside;
                let along = pulled && (x.min(y) < 4.0 || away > REACH + 130.0);
                if outside || along || look.time - used > PEEKS {
                    look.leaving = Some(0.0);
                } else if pulled {
                    look.opened = Some(look.time);
                    OPENED.store(crate::now(), Ordering::Relaxed);
                    sounds.play(Pop::Open);
                    if real {
                        // Clicks went through it until now.
                        SetWindowLongPtrW(window, GWL_EXSTYLE, (style & !WS_EX_TRANSPARENT).0 as isize);
                    }
                    clicking = !test && down(VK_LBUTTON.0 as u32);
                    dragging = clicking;
                }
            } else if look.leaving.is_none() {
                // The real cursor can also be somewhere else on the screen.
                let aimed = look.aimed().filter(|_| !real || look.pointer.0.hypot(look.pointer.1) < REACH + 130.0);
                if aimed != hover {
                    hover = aimed;
                    if let Some(n) = hover {
                        sounds.play(Pop::Hover(n));
                    }
                }
                let was_held = held;
                held = if test { test_held } else { down(setup.key) };
                let click = !test && down(VK_LBUTTON.0 as u32);
                let (clicked, pressed) = (click && !clicking || dragging && !click && hover.is_some(), held && !was_held);
                dragging &= click;
                clicking = click;
                let mut done = clicked || left_open && pressed || !test && down(VK_ESCAPE.0 as u32);
                if was_held && !held && !left_open {
                    if look.time < TAP && hover.is_none() && !test { left_open = true } else { done = true }
                }
                // Nobody holds a key when it came from the corner, so moving on closes it.
                let moved_on = setup.corner && (outside || away > REACH + 150.0);
                if done || moved_on || left_open && look.time - used > FORGOTTEN {
                    look.leaving = Some(0.0);
                    match hover.filter(|_| done && !(!test && down(VK_ESCAPE.0 as u32))) {
                        Some(n) => {
                            look.picked = Some((n, 0.0));
                            sounds.play(Pop::Pick);
                            let _ = PostMessageW(Some(setup.window.0), WM_COMMAND, WPARAM(setup.bubbles[n].id), LPARAM(0));
                        }
                        None => sounds.play(Pop::Close),
                    }
                    if real && !setup.corner {
                        let _ = SetCursorPos(cursor.ptScreenPos.x, cursor.ptScreenPos.y);
                    }
                }
            }
            // Every bubble pops when it comes out.
            if look.leaving.is_none() && popped < look.out.len() && look.out[popped].at > 0.5 {
                sounds.play(Pop::Bubble(popped));
                popped += 1;
            }

            let now = Instant::now();
            look.step((now - last).as_secs_f32().min(0.05), hover);
            last = now;
            if look.leaving.is_some_and(|t| t >= LEAVES) {
                break Ok(());
            }
            canvas.draw(setup, &look, !real);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: (look.visible() * 255.0) as u8,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            if let Err(e) = UpdateLayeredWindow(window, None, Some(&corner), Some(&size), Some(canvas.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA) {
                break Err(e);
            }
            if !shown {
                let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
                shown = true;
            }
            // In step with the monitor, but at most about 120 times a second.
            std::thread::sleep(Duration::from_millis(6));
            let _ = DwmFlush();
        };
        if !real && !test {
            let _ = RegisterRawInputDevices(&[mouse(RIDEV_REMOVE, HWND::default())], size_of::<RAWINPUTDEVICE>() as u32);
        }
        let _ = DestroyWindow(window);
        let _ = UnregisterClassW(class, Some(instance));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(count: usize) -> Look {
        let mut look = Look::new(count);
        look.opened = Some(0.0);
        for _ in 0..240 {
            look.step(1.0 / 120.0, None);
        }
        look
    }

    #[test]
    fn bubbles_are_on_the_screen_and_apart() {
        for count in [1, 3, 5, 6] {
            let mut look = opened(count);
            for hover in std::iter::once(None).chain((0..count).map(Some)) {
                for _ in 0..120 {
                    look.step(1.0 / 120.0, hover);
                }
                for n in 0..count {
                    let (x, y, r) = look.bubble(n);
                    assert!(x - r > 0.0 && y - r > 0.0 && x + r < WIDTH && y + r < HEIGHT, "{n} of {count}");
                    for other in 0..n {
                        let (a, b, s) = look.bubble(other);
                        assert!((x - a).hypot(y - b) > r + s, "{other} and {n} of {count} with {hover:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn only_a_push_into_the_corner_counts() {
        // A tall monitor at the left of the main one, with their tops at the same height.
        let main = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let tall = RECT { left: -1080, top: 0, right: 0, bottom: 1920 };
        assert!(pushed((400, 300), (0, 0), &main) && pushed((3, 2), (1, 5), &main));
        // To the monitor at the left, along the top edge.
        assert!(pushed((300, 90), (-500, 0), &main));
        // Through the middle of that edge, along the top, and on the other monitor.
        assert!(!pushed((300, 500), (-50, 480), &main) && !pushed((900, 0), (300, 0), &main));
        assert!(!pushed((-300, 0), (-500, 0), &main) && !pushed((-300, 0), (-1080, 0), &main));
        // The corner of the tall one, its other corners, and from there to the main one.
        assert!(pushed((-700, 300), (-1080, 0), &tall) && pushed((-700, 300), (-1076, 4), &tall));
        assert!(!pushed((-700, 300), (-1, 0), &tall) && !pushed((-700, 300), (-1080, 1919), &tall) && !pushed((-700, 2), (40, 0), &tall));
        // With a monitor above it.
        assert!(pushed((300, 90), (0, -400), &main) && !pushed((300, 90), (200, -400), &main));
    }

    #[test]
    fn it_only_peeks_out_before_it_is_pulled() {
        let mut look = Look::new(6);
        look.pointer = (200.0, 200.0);
        for _ in 0..240 {
            look.step(1.0 / 120.0, None);
        }
        assert!((look.blob.at - PEEK).abs() < 0.01 && look.out.iter().all(|o| o.at == 0.0) && look.aimed().is_none());
        let (width, mut pixels) = (WIDTH as usize, vec![1; (WIDTH * HEIGHT) as usize]);
        shapes(&mut pixels, width, 1.0, &look);
        let shown = pixels.iter().enumerate().filter(|p| *p.1 != 0);
        assert!(shown.clone().count() > 1000 && shown.clone().all(|(n, _)| n % width < 90 && n / width < 90));
    }

    #[test]
    fn a_direction_means_its_bubble() {
        let mut look = opened(6);
        for n in 0..6 {
            let (x, y, _) = look.bubble(n);
            for far in [0.62, 1.0, 1.3] {
                look.pointer = (x * far, y * far);
                assert_eq!(look.aimed(), Some(n));
            }
            look.pointer = (x * 0.4, y * 0.4);
            assert_eq!(look.aimed(), None);
        }
    }

    #[test]
    fn it_is_gone_when_it_closed() {
        let mut look = opened(6);
        look.leaving = Some(0.0);
        for _ in 0..(LEAVES * 120.0) as i32 + 1 {
            look.step(1.0 / 120.0, None);
        }
        assert!(look.visible() == 0.0 && look.out.iter().all(|o| o.at < 0.1));
    }

    /// To look at it, set AFTERGLOW_MENU to a folder. The pictures have raw pixels, with their size in the name.
    #[test]
    fn draws_without_a_screen() {
        let bubble = |sign, label: &str| Bubble { id: 0, sign, label: label.into() };
        let setup = Setup {
            bubbles: vec![
                bubble(Sign::Text("30s".into()), "Save last 30 seconds"),
                bubble(Sign::Text("1m".into()), "Save last minute"),
                bubble(Sign::Record, "Start recording"),
                bubble(Sign::Icon('\u{E720}'), "Turn my voice off"),
                bubble(Sign::Icon('\u{E7C1}'), "Bookmark this moment"),
                bubble(Sign::Icon('\u{E768}'), "Open latest clip"),
            ],
            key: 0,
            volume: 0,
            on: true,
            recording: false,
            window: crate::Window(HWND::default()),
            corner: false,
        };
        unsafe {
            let mut gdi_plus = 0;
            GdiplusStartup(&mut gdi_plus, &GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() }, std::ptr::null_mut());
            let canvas = Canvas::new(1.0).unwrap();
            let mut look = Look::new(6);
            look.opened = Some(0.0);
            let mut slowest = 0.0f32;
            for frame in 0..170 {
                let hover = match frame { 60..90 => Some(1), 90..120 => Some(4), 120.. => Some(0), _ => None };
                if let Some(n) = hover {
                    let (x, y, _) = look.bubble(n);
                    look.pointer = (x, y);
                }
                if frame == 150 {
                    (look.leaving, look.picked) = (Some(0.0), Some((0, 0.0)));
                }
                look.step(1.0 / 60.0, hover);
                let start = Instant::now();
                canvas.draw(&setup, &look, frame < 60);
                slowest = slowest.max(start.elapsed().as_secs_f32());
                let pixels = std::slice::from_raw_parts(canvas.pixels, (canvas.size.cx * canvas.size.cy) as usize);
                assert!(pixels.iter().all(|p| (p >> 16 & 255) <= p >> 24 && (p & 255) <= p >> 24), "brighter than its alpha");
                if let Some(folder) = std::env::var_os("AFTERGLOW_MENU") {
                    let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
                    std::fs::write(std::path::Path::new(&folder).join(format!("{frame:03}_{}x{}.raw", canvas.size.cx, canvas.size.cy)), bytes).unwrap();
                }
            }
            println!("slowest picture {:.1} ms", slowest * 1000.0);
            drop(canvas);
            GdiplusShutdown(gdi_plus);
        }
    }
}
