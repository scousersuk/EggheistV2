//! Auto map detection: while the Aniimo window is in front, grab its picture twice a second and
//! work out which Egg Heist layout its map screen shows.
//!
//! The game hides rooms you have not been to, but always shows the yellow door (where you start)
//! and the blue door. Their offset on screen gives the direction and the zoom; the floor shown so
//! far must then line up with the bundled `maps/layout-N.png` placed on those two doors.
//!
//! Capture never touches the game: no handle to its process, no messages to its window, no hooks,
//! injection or memory reads, so its anti-cheat has nothing to see. It copies the game's part of
//! the screen as a screenshot tool does, with this app's own windows painted over as fog.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use image::{imageops, RgbaImage};

/// After a map is found, checking stops for this long, then the app goes home and checks again.
pub const GO_HOME_AFTER: Duration = Duration::from_secs(15 * 60);

/// Frames are shrunk to this width before they are read.
const WORK_W: u32 = 960;
/// Map pictures are shrunk to this size on their long side.
const REF_MAX: u32 = 640;
/// Door directions further apart than this, in degrees, rule a map out.
const MAX_TURN: f32 = 8.0;
/// Lowest floor overlap (0..1) that counts as a match.
const MIN_SCORE: f32 = 0.5;
/// The best map must beat the second best by this much.
const MIN_MARGIN: f32 = 0.1;
/// Frames in a row that must agree before the result changes.
const AGREE: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Off,
    /// Aniimo is not the window in front.
    NoGame,
    /// The game window came back black: capture does not work on this setup.
    Blank,
    Watching,
    /// Found this layout; checking is stopped until "Check again", the home screen or the timer.
    Stopped(u32),
}

impl Status {
    pub fn label(self) -> String {
        match self {
            Status::Off => "Auto".into(),
            Status::NoGame => "Auto · no game".into(),
            Status::Blank => "Auto · blank".into(),
            Status::Watching => "Auto · watching".into(),
            Status::Stopped(layout) => format!("Auto · {layout}"),
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Status::Off => "Auto-detect is off. Click to open the map you have open in the game automatically.",
            Status::NoGame => "Auto-detect is on. Waiting for the Aniimo window to be in front.",
            Status::Blank => "Auto-detect is on, but the game window captures as black. Try windowed or borderless mode.",
            Status::Watching => "Auto-detect is on. Open the map in the game; it is checked while the game is in front.",
            Status::Stopped(_) => "Auto-detect found this layout and stopped checking. It goes home and checks again after 15 minutes, or use Check again. Click to turn auto-detect off.",
        }
    }
}

/// A bundled map and where its doors are, as fractions of the picture.
#[derive(Clone)]
pub struct MapSpec {
    pub layout: u32,
    pub path: PathBuf,
    pub yellow: (f32, f32),
    pub blue: (f32, f32),
}

/// A map's floor at REF_MAX size, with its doors in the same pixels.
pub struct MapRef {
    layout: u32,
    w: usize,
    h: usize,
    floor: Vec<bool>,
    yellow: (f32, f32),
    blue: (f32, f32),
}

/// What a frame shows: floor, what is not fogged, and the door icons.
pub struct View {
    w: usize,
    h: usize,
    floor: Vec<bool>,
    seen: Vec<bool>,
    yellow: (f32, f32),
    /// Blue patches: the blue door, and maybe key icons.
    blues: Vec<(f32, f32)>,
}

/// Light, low-saturation pixels: the beige rooms and grey corridors.
fn is_floor(p: [u8; 4]) -> bool {
    let max = p[0].max(p[1]).max(p[2]);
    let min = p[0].min(p[1]).min(p[2]);
    max >= 130 && max - min <= 60
}

/// Walls and the dark edge round visited rooms. Unvisited fog is bluer, the alarm glow redder.
fn is_dark(p: [u8; 4]) -> bool {
    let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
    r.max(g).max(b) <= 100 && b - r <= 15 && (r - g).abs() <= 12
}

/// A typical fog colour, used to blank screen parts that are not the game.
const FOG: [u8; 4] = [70, 83, 104, 255];

/// The grey-blue fog over rooms not yet visited.
fn is_fog(p: [u8; 4]) -> bool {
    let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
    r.max(g).max(b) <= 125 && (12..=45).contains(&(b - r)) && b - g <= 30
}

/// The orange panel of the yellow-door icon.
fn is_orange(p: [u8; 4]) -> bool {
    let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
    r >= 200 && r - g >= 60 && r - b >= 100 && g >= 60
}

/// The blue panel of the blue-door icon (key icons are blue too).
fn is_blue(p: [u8; 4]) -> bool {
    let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
    b >= 170 && b - r >= 80 && b - g >= 40
}

/// Connected patches of a mask as (area, centre), biggest first.
fn blobs(mask: &[bool], w: usize) -> Vec<(usize, (f32, f32))> {
    let mut seen = vec![false; mask.len()];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] { continue; }
        seen[start] = true;
        stack.push(start);
        let (mut area, mut sx, mut sy) = (0usize, 0usize, 0usize);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            area += 1;
            sx += x;
            sy += y;
            let mut push = |j: usize| if mask[j] && !seen[j] { seen[j] = true; stack.push(j); };
            if x > 0 { push(i - 1); }
            if x + 1 < w { push(i + 1); }
            if y > 0 { push(i - w); }
            if i + w < mask.len() { push(i + w); }
        }
        out.push((area, (sx as f32 / area as f32, sy as f32 / area as f32)));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

/// Patches whose centres lie within `reach` of a bigger one, added into it; biggest first.
fn join(parts: Vec<(usize, (f32, f32))>, reach: f32) -> Vec<(usize, (f32, f32))> {
    let mut out: Vec<(usize, (f32, f32))> = Vec::new();
    for (a, (x, y)) in parts {
        match out.iter_mut().find(|g| (g.1 .0 - x).hypot(g.1 .1 - y) <= reach) {
            Some(g) => {
                let n = (g.0 + a) as f32;
                g.1 = ((g.1 .0 * g.0 as f32 + x * a as f32) / n, (g.1 .1 * g.0 as f32 + y * a as f32) / n);
                g.0 += a;
            }
            None => out.push((a, (x, y))),
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

fn shrink(img: &RgbaImage, long: u32) -> RgbaImage {
    let scale = long as f32 / img.width().max(img.height()) as f32;
    if scale >= 1.0 { return img.clone(); }
    let w = ((img.width() as f32 * scale).round() as u32).max(1);
    let h = ((img.height() as f32 * scale).round() as u32).max(1);
    imageops::resize(img, w, h, imageops::FilterType::Triangle)
}

pub fn view_of(img: &RgbaImage) -> Option<View> {
    let small = shrink(img, WORK_W);
    let w = small.width() as usize;
    let px: Vec<[u8; 4]> = small.pixels().map(|p| p.0).collect();
    // An icon panel is a few hundred pixels at 1080p; skip specks.
    // The player arrow and the door's white pillars cut a panel in pieces: join pieces close together.
    let min_icon = (w * w / 60_000).max(4);
    let icons = |test: fn([u8; 4]) -> bool| -> Vec<(f32, f32)> {
        let mask: Vec<bool> = px.iter().map(|p| test(*p)).collect();
        join(blobs(&mask, w), w as f32 / 60.0).into_iter().filter(|b| b.0 >= min_icon).take(4).map(|b| b.1).collect()
    };
    // The map screen's backdrop is fog: menus and the world with orange and blue bits are not.
    let rest = px.iter().filter(|p| !is_floor(**p) && !is_dark(**p)).count();
    let fog = px.iter().filter(|p| is_fog(**p)).count();
    if (fog as f32) < 0.6 * rest as f32 { return None; }
    let yellow = *icons(is_orange).first()?;
    let blues = icons(is_blue);
    if blues.is_empty() { return None; }
    Some(View {
        w,
        h: small.height() as usize,
        floor: px.iter().map(|p| is_floor(*p)).collect(),
        seen: px.iter().map(|p| is_floor(*p) || is_dark(*p)).collect(),
        yellow,
        blues,
    })
}

pub fn load_ref(spec: &MapSpec) -> Option<MapRef> {
    let small = shrink(&image::open(&spec.path).ok()?.to_rgba8(), REF_MAX);
    let (w, h) = (small.width() as usize, small.height() as usize);
    Some(MapRef {
        layout: spec.layout,
        w,
        h,
        floor: small.pixels().map(|p| is_floor(p.0)).collect(),
        yellow: (spec.yellow.0 * w as f32, spec.yellow.1 * h as f32),
        blue: (spec.blue.0 * w as f32, spec.blue.1 * h as f32),
    })
}

pub fn load_refs(maps: &[MapSpec]) -> Vec<MapRef> { maps.iter().filter_map(load_ref).collect() }

/// Floor overlap (0..1) of the map laid on screen so its doors sit on the door icons,
/// counted only where the screen is not fogged. None when the doors point another way.
fn fit(r: &MapRef, v: &View, blue: (f32, f32)) -> Option<f32> {
    let (sx, sy) = (blue.0 - v.yellow.0, blue.1 - v.yellow.1);
    let (rx, ry) = (r.blue.0 - r.yellow.0, r.blue.1 - r.yellow.1);
    let (sl, rl) = (sx.hypot(sy), rx.hypot(ry));
    if sl < 8.0 || rl < 1.0 { return None; }
    let turn = (sy.atan2(sx) - ry.atan2(rx)).to_degrees().rem_euclid(360.0);
    if turn.min(360.0 - turn) > MAX_TURN { return None; }
    let k = sl / rl; // screen pixels per map pixel
    let x0 = (v.yellow.0 - r.yellow.0 * k).max(0.0) as usize;
    let y0 = (v.yellow.1 - r.yellow.1 * k).max(0.0) as usize;
    let x1 = ((v.yellow.0 + (r.w as f32 - r.yellow.0) * k).max(0.0) as usize).min(v.w);
    let y1 = ((v.yellow.1 + (r.h as f32 - r.yellow.1) * k).max(0.0) as usize).min(v.h);
    let (mut both, mut either) = (0u32, 0u32);
    for y in y0..y1 {
        let my = (r.yellow.1 + (y as f32 - v.yellow.1) / k).floor();
        if my < 0.0 || my >= r.h as f32 { continue; }
        let row = my as usize * r.w;
        for x in x0..x1 {
            let i = y * v.w + x;
            if !v.seen[i] { continue; }
            let mx = (r.yellow.0 + (x as f32 - v.yellow.0) / k).floor();
            let on_map = mx >= 0.0 && mx < r.w as f32 && r.floor[row + mx as usize];
            let on_screen = v.floor[i];
            if on_map && on_screen { both += 1; }
            if on_map || on_screen { either += 1; }
        }
    }
    (either > 0).then(|| both as f32 / either as f32)
}

/// Best layout with its score and lead over the runner-up.
pub fn rank(refs: &[MapRef], v: &View) -> Option<(u32, f32, f32)> {
    let mut scores: Vec<(u32, f32)> = refs
        .iter()
        .filter_map(|r| v.blues.iter().filter_map(|b| fit(r, v, *b)).reduce(f32::max).map(|s| (r.layout, s)))
        .collect();
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    let best = *scores.first()?;
    Some((best.0, best.1, best.1 - scores.get(1).map_or(0.0, |s| s.1)))
}

pub fn pick(refs: &[MapRef], v: &View) -> Option<u32> {
    rank(refs, v).filter(|r| r.1 >= MIN_SCORE && r.2 >= MIN_MARGIN).map(|r| r.0)
}

struct Shared {
    status: Status,
    hit: Option<u32>,
    /// The layout found and when; no capture runs while this is set.
    stopped: Option<(u32, Instant)>,
    /// The stop timer ran out: the app should go home.
    home: bool,
}

pub struct Detector {
    on: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
}

impl Detector {
    pub fn new(ctx: egui::Context, maps: Vec<MapSpec>, on: bool) -> Self {
        let detector = Detector {
            on: Arc::new(AtomicBool::new(on)),
            shared: Arc::new(Mutex::new(Shared { status: Status::Off, hit: None, stopped: None, home: false })),
        };
        let (flag, shared) = (detector.on.clone(), detector.shared.clone());
        std::thread::spawn(move || watch(ctx, maps, flag, shared));
        detector
    }

    pub fn set_on(&self, on: bool) {
        self.on.store(on, Ordering::SeqCst);
        if let Ok(mut s) = self.shared.lock() { (s.stopped, s.home) = (None, false); }
    }

    /// Starts checking again after a find. Does nothing while a find still waits to be taken.
    pub fn resume(&self) {
        let Ok(mut s) = self.shared.lock() else { return };
        if s.hit.is_some() || s.stopped.is_none() { return; }
        s.stopped = None;
        s.status = Status::Watching;
    }

    /// True once, when the stop timer runs out.
    pub fn take_home(&self) -> bool { self.shared.lock().map(|mut s| std::mem::take(&mut s.home)).unwrap_or(false) }

    pub fn status(&self) -> Status {
        if !self.on.load(Ordering::SeqCst) { return Status::Off; }
        // Read the stop flag itself: the thread's stored status can lag a resume by one pass.
        self.shared.lock().map(|s| match (s.stopped, s.status) {
            (Some((layout, _)), _) => Status::Stopped(layout),
            (None, Status::Stopped(_)) => Status::Watching,
            (None, status) => status,
        }).unwrap_or(Status::Off)
    }

    /// A layout the game just showed, once per time the map appears or changes.
    pub fn take_hit(&self) -> Option<u32> { self.shared.lock().ok()?.hit.take() }
}

fn watch(ctx: egui::Context, maps: Vec<MapSpec>, on: Arc<AtomicBool>, shared: Arc<Mutex<Shared>>) {
    let mut refs: Option<Vec<MapRef>> = None;
    // A find stops all capture until `Detector::resume` or GO_HOME_AFTER, then it starts fresh.
    let (mut last, mut streak) = (None, 0u32);
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let stopped = {
            let Ok(mut s) = shared.lock() else { return };
            match s.stopped {
                Some((_, at)) if at.elapsed() >= GO_HOME_AFTER => {
                    (s.stopped, s.home) = (None, true);
                    ctx.request_repaint();
                    None
                }
                other => other.map(|(layout, _)| layout),
            }
        };
        let status = if !on.load(Ordering::SeqCst) {
            (last, streak) = (None, 0);
            Status::Off
        } else if let Some(layout) = stopped {
            (last, streak) = (None, 0);
            Status::Stopped(layout)
        } else {
            match capture::game_frame() {
                // Running but behind another window (often this app).
                None if capture::game_running() => Status::Watching,
                None => Status::NoGame,
                Some(frame) if frame.pixels().all(|p| p.0[0].max(p.0[1]).max(p.0[2]) < 8) => Status::Blank,
                Some(frame) => {
                    let refs = refs.get_or_insert_with(|| load_refs(&maps));
                    let found = view_of(&frame).and_then(|view| pick(refs, &view));
                    if found == last { streak += 1; } else { last = found; streak = 1; }
                    match found {
                        Some(layout) if streak >= AGREE => {
                            // Auto may have been turned off during the capture; `set_on` clears under the same lock.
                            if let Ok(mut s) = shared.lock() {
                                if on.load(Ordering::SeqCst) {
                                    (s.hit, s.stopped) = (Some(layout), Some((layout, Instant::now())));
                                }
                            }
                            Status::Stopped(layout)
                        }
                        _ => Status::Watching,
                    }
                }
            }
        };
        let Ok(mut s) = shared.lock() else { return };
        if s.status != status || s.hit.is_some() {
            s.status = status;
            ctx.request_repaint();
        }
    }
}

#[cfg(windows)]
mod capture {
    use image::RgbaImage;
    use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, INVALID_HANDLE_VALUE, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC,
        ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowExW, GetClientRect, GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible,
    };

    /// Whether any Unity window belongs to Aniimo.exe, in front or not.
    pub fn game_running() -> bool {
        let class: Vec<u16> = "UnityWndClass\0".encode_utf16().collect();
        let mut hwnd = std::ptr::null_mut();
        loop {
            hwnd = unsafe { FindWindowExW(std::ptr::null_mut(), hwnd, class.as_ptr(), std::ptr::null()) };
            if hwnd.is_null() { return false; }
            if is_game(hwnd) { return true; }
        }
    }

    /// Whether the window belongs to Aniimo.exe. Reads the process list (as Task Manager does) and
    /// never opens the game's process. Not cached: about a millisecond, and process ids get reused.
    fn is_game(hwnd: HWND) -> bool {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        pid != 0 && exe_name(pid).is_some_and(|n| n.eq_ignore_ascii_case("aniimo.exe"))
    }

    /// The exe file name of a running process, from a process list snapshot.
    pub(super) fn exe_name(pid: u32) -> Option<String> {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE { return None; }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut name = None;
            let mut ok = Process32FirstW(snap, &mut e) != 0;
            while ok {
                if e.th32ProcessID == pid {
                    let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                    name = Some(String::from_utf16_lossy(&e.szExeFile[..len]));
                    break;
                }
                ok = Process32NextW(snap, &mut e) != 0;
            }
            CloseHandle(snap);
            name
        }
    }

    /// The game's client area as shown on screen, only while Aniimo is the window in front.
    pub fn game_frame() -> Option<RgbaImage> {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() || unsafe { IsIconic(hwnd) } != 0 || !is_game(hwnd) { return None; }
        window_frame(hwnd)
    }

    /// The screen under the window's client area, with this app's own windows painted over as fog.
    /// A plain screen copy: nothing is asked of the window or its process.
    pub fn window_frame(hwnd: HWND) -> Option<RgbaImage> {
        unsafe {
            // Real pixels on scaled displays, for this thread only.
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let mut rect: RECT = std::mem::zeroed();
            if GetClientRect(hwnd, &mut rect) == 0 { return None; }
            let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
            if w < 64 || h < 64 { return None; }
            let mut at = POINT { x: 0, y: 0 };
            if ClientToScreen(hwnd, &mut at) == 0 { return None; }
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() { return None; }
            let mem = CreateCompatibleDC(screen);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(mem, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            let mut out = None;
            if !dib.is_null() && !bits.is_null() {
                let old = SelectObject(mem, dib);
                if BitBlt(mem, 0, 0, w, h, screen, at.x, at.y, SRCCOPY) != 0 {
                    let bgra = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
                    let rgba: Vec<u8> = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
                    out = RgbaImage::from_raw(w as u32, h as u32, rgba);
                }
                SelectObject(mem, old);
                DeleteObject(dib);
            }
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), screen);
            let mut img = out?;
            for r in own_windows(hwnd) {
                let (x0, y0) = ((r.left - at.x).clamp(0, w), (r.top - at.y).clamp(0, h));
                let (x1, y1) = ((r.right - at.x).clamp(0, w), (r.bottom - at.y).clamp(0, h));
                for y in y0..y1 {
                    for x in x0..x1 { img.put_pixel(x as u32, y as u32, image::Rgba(super::FOG)); }
                }
            }
            Some(img)
        }
    }

    /// Screen rectangles of this app's visible windows in front of the game: the overlay must not
    /// be read as the game. Windows are listed front to back, so the list stops at the game.
    fn own_windows(game: HWND) -> Vec<RECT> {
        struct Walk { game: HWND, out: Vec<RECT> }
        unsafe extern "system" fn add(hwnd: HWND, walk: LPARAM) -> BOOL {
            let walk = &mut *(walk as *mut Walk);
            if hwnd == walk.game { return 0; }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let mut r: RECT = std::mem::zeroed();
            if pid == GetCurrentProcessId() && IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 && GetWindowRect(hwnd, &mut r) != 0 {
                walk.out.push(r);
            }
            1
        }
        let mut walk = Walk { game, out: Vec::new() };
        unsafe { EnumWindows(Some(add), &mut walk as *mut Walk as LPARAM) };
        walk.out
    }
}

#[cfg(not(windows))]
mod capture {
    pub fn game_frame() -> Option<image::RgbaImage> { None }
    pub fn game_running() -> bool { false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn a_find_waits_for_resume_and_home_fires_once() {
        let d = Detector::new(egui::Context::default(), Vec::new(), false);
        {
            let mut s = d.shared.lock().unwrap();
            (s.hit, s.stopped) = (Some(57), Some((57, Instant::now())));
        }
        d.resume();
        assert!(d.shared.lock().unwrap().stopped.is_some(), "a find not yet taken keeps checking stopped");
        assert_eq!(d.take_hit(), Some(57));
        d.resume();
        assert!(d.shared.lock().unwrap().stopped.is_none());
        d.shared.lock().unwrap().home = true;
        assert!(d.take_home());
        assert!(!d.take_home());
    }

    fn specs() -> Vec<MapSpec> {
        crate::data::load_dungeons()
            .iter()
            .map(|d| MapSpec {
                layout: d.layout,
                path: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(d.src.trim_start_matches('/')),
                yellow: (d.orange.x as f32, d.orange.y as f32),
                blue: (d.door.x as f32, d.door.y as f32),
            })
            .collect()
    }

    fn refs() -> Vec<MapRef> {
        let specs = specs();
        let refs = load_refs(&specs);
        assert_eq!(refs.len(), specs.len(), "every map image loads");
        refs
    }

    fn fixture(name: &str) -> RgbaImage {
        image::open(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata").join(name)).unwrap().to_rgba8()
    }

    /// The game's own map screen, at the start of a run and mid-run: layout 57.
    #[test]
    fn reads_real_game_screenshots() {
        let refs = refs();
        // 75: Caves, player arrow over the yellow door, run start.
        for (name, want) in [("game-57-start.webp", 57), ("game-57-midrun.webp", 57), ("game-75-start.webp", 75)] {
            let frame = fixture(name);
            let start = std::time::Instant::now();
            let view = view_of(&frame).expect("door icons found");
            let ranked = rank(&refs, &view);
            eprintln!("{name}: {ranked:?} in {:?}", start.elapsed());
            assert_eq!(pick(&refs, &view), Some(want), "{name}: {ranked:?}");
        }
    }

    /// Draws a game-like map screen: fog, the map revealed within `reach` map pixels of the yellow
    /// door (1835-pixel pictures), and the two door icons.
    fn fake_screen(spec: &MapSpec, reach: f32) -> RgbaImage {
        let map = image::open(&spec.path).unwrap().to_rgba8();
        let (mw, mh) = (map.width() as f32, map.height() as f32);
        let (yx, yy, bx, by) = (spec.yellow.0 * mw, spec.yellow.1 * mh, spec.blue.0 * mw, spec.blue.1 * mh);
        // The game's default zoom is about 0.64 screen pixels per map pixel; less if the doors would not fit.
        let k = 0.64f32.min(800.0 / (bx - yx).abs().max(1.0)).min(800.0 / (by - yy).abs().max(1.0));
        let (ox, oy) = (960.0 - (yx + bx) / 2.0 * k, 540.0 - (yy + by) / 2.0 * k);
        let mut frame = RgbaImage::from_pixel(1920, 1080, Rgba(FOG));
        for y in 0..1080u32 {
            for x in 0..1920u32 {
                let (mx, my) = ((x as f32 - ox) / k, (y as f32 - oy) / k);
                if mx < 0.0 || my < 0.0 || mx >= mw || my >= mh { continue; }
                if (mx - yx).hypot(my - yy) > reach { continue; }
                let p = map.get_pixel(mx as u32, my as u32).0;
                // Revealed but empty space is the dark edge, not black.
                frame.put_pixel(x, y, if p[0].max(p[1]).max(p[2]) < 40 { Rgba([52, 54, 58, 255]) } else { Rgba(p) });
            }
        }
        for ((cx, cy), fill) in [((yx, yy), Rgba([240, 130, 60, 255])), ((bx, by), Rgba([70, 110, 225, 255]))] {
            let (cx, cy) = ((ox + cx * k) as i64, (oy + cy * k) as i64);
            imageops::overlay(&mut frame, &RgbaImage::from_pixel(30, 44, Rgba([245, 245, 245, 255])), cx - 15, cy - 22);
            imageops::overlay(&mut frame, &RgbaImage::from_pixel(20, 32, fill), cx - 10, cy - 16);
        }
        frame
    }

    /// Every map, at the start of a run (only the yellow-door room shown) and mid-run: never the
    /// wrong layout, and found once enough of the map is uncovered.
    #[test]
    fn fake_screens_never_name_the_wrong_map() {
        let refs = refs();
        for (reach, need_all) in [(170.0, false), (600.0, true)] {
            let mut found = 0;
            for spec in specs() {
                let view = view_of(&fake_screen(&spec, reach)).expect("door icons found");
                let ranked = rank(&refs, &view);
                match pick(&refs, &view) {
                    Some(layout) => {
                        assert_eq!(layout, spec.layout, "reach {reach}: layout {} read as {layout} {ranked:?}", spec.layout);
                        found += 1;
                    }
                    None => {
                        assert!(!need_all, "reach {reach}: layout {} not found {ranked:?}", spec.layout);
                        eprintln!("reach {reach}: layout {} undecided {ranked:?}", spec.layout);
                    }
                }
            }
            eprintln!("reach {reach}: {found} of {} found", refs.len());
        }
    }

    /// The game is recognised from the process list, without opening its process.
    #[cfg(windows)]
    #[test]
    fn names_a_process_from_the_process_list() {
        let me = std::env::current_exe().unwrap();
        let name = capture::exe_name(std::process::id()).expect("own process listed");
        assert!(me.file_name().unwrap().to_string_lossy().eq_ignore_ascii_case(&name), "{name}");
    }

    /// Run with HEIST_HWND=<window handle> HEIST_OUT=<png>: captures that window the way the game is captured.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn capture_window() {
        let hwnd = std::env::var("HEIST_HWND").unwrap().parse::<usize>().unwrap() as windows_sys::Win32::Foundation::HWND;
        let refs = refs();
        let start = std::time::Instant::now();
        let frame = capture::window_frame(hwnd).expect("captured");
        let found = view_of(&frame).and_then(|v| rank(&refs, &v));
        println!("one tick: {:?} for {}x{}", start.elapsed(), frame.width(), frame.height());
        println!("match: {found:?}");
        assert!(frame.pixels().any(|p| p.0[0].max(p.0[1]).max(p.0[2]) >= 8), "frame is black");
        frame.save(std::env::var("HEIST_OUT").unwrap()).unwrap();
    }

    /// Run with HEIST_SHOTS=<folder of screenshots>: lists what each would match.
    /// Screenshots without the game's map open must match nothing.
    #[test]
    #[ignore]
    fn screenshots() {
        let refs = refs();
        let mut dirs = vec![PathBuf::from(std::env::var("HEIST_SHOTS").expect("set HEIST_SHOTS"))];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() { dirs.push(p); continue; }
                if !matches!(p.extension().and_then(|x| x.to_str()), Some("png" | "jpg" | "jpeg" | "webp")) { continue; }
                let Ok(img) = image::open(&p) else { continue };
                let view = view_of(&img.to_rgba8());
                let ranked = view.as_ref().and_then(|v| rank(&refs, v));
                let picked = view.as_ref().and_then(|v| pick(&refs, v));
                println!("{picked:?}\t{}\t{}", ranked.map_or("-".into(), |r| format!("{} {:.2} lead {:.2}", r.0, r.1, r.2)), p.display());
            }
        }
    }
}
