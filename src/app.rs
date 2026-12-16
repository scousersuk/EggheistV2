use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Id, Key, Layout, Order, Pos2, Rect,
    RichText, Sense, Stroke, StrokeKind, TextureHandle, UiBuilder, Vec2,
};

use crate::collect::{COLLECTIBLES, SEASONS};
use crate::data::{self, CAVES, difficulty_label, difficulty_title, door_groups, door_reach_label, DoorGroup, DoorWay, Dungeon, Spot, APP_VERSION};
use crate::detect::{self, Detector};
use crate::route::{self, Px, WalkGrid};
use crate::update::{self, Phase, Updater};

const BG: Color32 = Color32::from_rgb(7, 7, 6);
const SURFACE: Color32 = Color32::from_rgb(24, 22, 19);
const FG: Color32 = Color32::from_rgb(236, 230, 218);
const MUTED: Color32 = Color32::from_rgb(164, 156, 140);
const ACCENT: Color32 = Color32::from_rgb(227, 155, 58);
const BLUE: Color32 = Color32::from_rgb(74, 163, 255);
const ORANGE: Color32 = Color32::from_rgb(255, 154, 26);
const GREEN: Color32 = Color32::from_rgb(64, 186, 104);
const BORDER: Color32 = Color32::from_rgb(58, 52, 44);
const DEFAULT_FEED: &str = "https://github.com/scousersuk/EggheistV2/releases/latest/download/version.json";
/// Where updates used to live; copies that still point there move to GitHub on start-up.
const OLD_FEED: &str = "https://arrow-prism-mint-orbit.grok.me";

fn feed_or_default(feed: &str) -> String {
    let old = feed.trim().trim_end_matches("/version.json").trim_end_matches('/');
    if old.is_empty() || old == OLD_FEED { DEFAULT_FEED.into() } else { feed.to_string() }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WinMode { Normal, OnTop, OverGame, ShowButton }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop { Key(usize), Egg(usize) }

enum Screen { Home, Map(MapState), Hidden(MapState) }

struct MapState {
    id: u32,
    stops: Vec<Stop>,
    chrome: bool,
    scale: f32,
    pan: Vec2,
    fitted: bool,
    fit: f32,
    zoom: f32,
    over_game: bool,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct WindowSave { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub difficulty: String,
    pub door: bool,
    pub key: bool,
    pub egg: bool,
    pub fade: u8,
    pub on_top: bool,
    pub feed: String,
    pub window: Option<WindowSave>,
    pub show_x: f32,
    pub show_y: f32,
    #[serde(default)] pub zooms: HashMap<u32, f32>,
    #[serde(default)] pub skipped_update: String,
    #[serde(default)] pub collectibles: HashMap<String, u8>,
    #[serde(default)] pub collect_picks: HashMap<String, Vec<u8>>,
    /// Home card width set with Ctrl + mouse wheel; 0 means fit every map on screen.
    #[serde(default)] pub card_w: f32,
    /// Open the map the game is showing, found from the game window's picture.
    #[serde(default)] pub auto_detect: bool,
    /// Show the Caves Tide Pearl altars; on unless turned off, also for settings saved before 3.5.
    #[serde(default = "yes")] pub altar: bool,
    /// Show the Caves key room teleports.
    #[serde(default = "yes")] pub teleport: bool,
}

fn yes() -> bool { true }

impl Default for Settings {
    fn default() -> Self {
        Self {
            difficulty: "chaos".into(),
            door: true,
            key: true,
            egg: true,
            fade: 0,
            on_top: false,
            feed: DEFAULT_FEED.into(),
            window: None,
            show_x: 0.0,
            show_y: 0.0,
            zooms: HashMap::new(),
            skipped_update: String::new(),
            collectibles: HashMap::new(),
            collect_picks: HashMap::new(),
            card_w: 0.0,
            auto_detect: false,
            altar: true,
            teleport: true,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let mut settings = fs::read_to_string(config_dir().join("settings.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
            .unwrap_or_default();
        if settings.collect_picks.is_empty() {
            for (key, state) in settings.collectibles.iter() {
                if *state > 0 {
                    settings.collect_picks.insert(key.clone(), vec![*state - 1]);
                }
            }
            settings.collectibles.clear();
        }
        settings.feed = feed_or_default(&settings.feed);
        settings
    }
}

struct Marks { blue: TextureHandle, orange: TextureHandle, key: TextureHandle, egg: TextureHandle, altar: TextureHandle, teleport: TextureHandle, teleport_maybe: TextureHandle }

pub struct HeistApp {
    dungeons: Vec<Dungeon>,
    assets: PathBuf,
    settings: Settings,
    screen: Screen,
    diff_open: bool,
    cog_open: bool,
    collect_open: bool,
    /// Show only the Caves (Crystal Cavern) maps of the chosen difficulty.
    caves_only: bool,
    collect_edit: HashSet<String>,
    compare: Option<DoorWay>,
    arrow_focus: usize,
    diff_rect: Rect,
    diff_pop_rect: Rect,
    cog_rect: Rect,
    cog_pop_rect: Rect,
    thumbs: HashMap<u32, TextureHandle>,
    thumb_i: usize,
    map_tex: Option<(u32, TextureHandle)>,
    collect_tex: HashMap<String, TextureHandle>,
    marks: Option<Marks>,
    grids: HashMap<u32, WalkGrid>,
    route: Vec<Px>,
    route_key: String,
    /// The last picked stop has no walkable path on the map (Caves key rooms reached through passages the map does not show).
    route_missing: bool,
    applied: WinMode,
    saved_inner: Option<Vec2>,
    saved_outer: Option<Pos2>,
    show_pos: Pos2,
    updater: Updater,
    hotkey: Arc<AtomicBool>,
    styled: bool,
    update_declined: bool,
    update_started: bool,
    installing: bool,
    feed_open: bool,
    detector: Detector,
    /// Better entrance per map id, filled in by a background thread at startup.
    door_picks: Arc<Mutex<HashMap<u32, data::DoorPick>>>,
    /// The background thread has gone through every map (a map whose picture failed to load has no pick).
    door_picks_done: Arc<AtomicBool>,
    /// Layout auto-detect last opened; a map picked by hand stays until the game shows another.
    auto_last: Option<u32>,
}

pub fn load_icon() -> Option<egui::IconData> {
    let img = image::load_from_memory_with_format(include_bytes!("../assets/egg.ico"), image::ImageFormat::Ico).ok()?.to_rgba8();
    let width = img.width();
    let height = img.height();
    if width < 16 || height < 16 {
        return None;
    }
    Some(egui::IconData { rgba: img.into_raw(), width, height })
}

fn config_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("AniimoChaosEggHeistMaps");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/AniimoChaosEggHeistMaps");
    }
    std::env::temp_dir().join("AniimoChaosEggHeistMaps")
}

fn asset_root() -> PathBuf {
    if let Ok(dir) = std::env::var("HEIST_ASSETS") {
        let path = PathBuf::from(dir);
        if path.join("maps").is_dir() {
            return path;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("maps").is_dir() {
                return dir.to_path_buf();
            }
        }
    }
    PathBuf::from("/workspace/public")
}

/// The walkable grid of a map, from its picture and its upper-floor picture if there is one.
fn load_grid(assets: &std::path::Path, dungeon: &Dungeon) -> Option<WalkGrid> {
    let read = |rel: &str| image::open(assets.join(rel.trim_start_matches('/'))).ok().map(|img| img.to_rgba8());
    let layout = read(&dungeon.src)?;
    let upper = read(&format!("maps/upper-{}.png", dungeon.layout)).or_else(|| read(&format!("maps/layout-upper-{}.png", dungeon.layout)));
    Some(route::grid_from(&layout, upper.as_ref()))
}

impl HeistApp {
    pub fn new(cc: &eframe::CreationContext<'_>, mut settings: Settings) -> Self {
        let hotkey = Arc::new(AtomicBool::new(false));
        start_hotkey(cc.egui_ctx.clone(), hotkey.clone());
        let show_pos = if settings.show_x != 0.0 || settings.show_y != 0.0 {
            pos2(settings.show_x, settings.show_y)
        } else {
            pos2(1100.0, 980.0)
        };
        let mut updater = Updater::new(&settings.feed);
        updater.feed_draft = settings.feed.clone();
        updater.check(&settings.feed);
        if settings.collect_picks.is_empty() {
            for (key, state) in settings.collectibles.iter() {
                if *state > 0 {
                    settings.collect_picks.insert(key.clone(), vec![*state - 1]);
                }
            }
            settings.collectibles.clear();
        }
        let dungeons = data::load_dungeons();
        let assets = asset_root();
        let maps = dungeons
            .iter()
            .map(|d| detect::MapSpec {
                layout: d.layout,
                path: assets.join(d.src.trim_start_matches('/')),
                yellow: (d.orange.x as f32, d.orange.y as f32),
                blue: (d.door.x as f32, d.door.y as f32),
            })
            .collect();
        let detector = Detector::new(cc.egui_ctx.clone(), maps, settings.auto_detect);
        // Each map's better entrance takes up to a third of a second to walk out, so all are done once, off the UI thread.
        let door_picks = Arc::new(Mutex::new(HashMap::new()));
        let door_picks_done = Arc::new(AtomicBool::new(false));
        {
            let (picks, done, list, root, ctx) = (door_picks.clone(), door_picks_done.clone(), dungeons.clone(), assets.clone(), cc.egui_ctx.clone());
            std::thread::spawn(move || {
                for dungeon in &list {
                    let Some(grid) = load_grid(&root, dungeon) else { continue };
                    let pick = route::best_door(&grid, dungeon);
                    if let Ok(mut picks) = picks.lock() { picks.insert(dungeon.id, pick); }
                    ctx.request_repaint();
                }
                done.store(true, Ordering::SeqCst);
                ctx.request_repaint();
            });
        }
        Self {
            dungeons,
            assets,
            detector,
            door_picks,
            door_picks_done,
            auto_last: None,
            settings,
            screen: Screen::Home,
            diff_open: false,
            cog_open: false,
            collect_open: false,
            caves_only: false,
            collect_edit: HashSet::new(),
            compare: None,
            arrow_focus: 0,
            diff_rect: Rect::NOTHING,
            diff_pop_rect: Rect::NOTHING,
            cog_rect: Rect::NOTHING,
            cog_pop_rect: Rect::NOTHING,
            thumbs: HashMap::new(),
            thumb_i: 0,
            map_tex: None,
            collect_tex: HashMap::new(),
            marks: None,
            grids: HashMap::new(),
            route: Vec::new(),
            route_key: String::new(),
            route_missing: false,
            applied: WinMode::Normal,
            saved_inner: None,
            saved_outer: None,
            show_pos,
            updater,
            hotkey,
            styled: false,
            update_declined: false,
            update_started: false,
            installing: false,
            feed_open: false,
        }
    }

    fn persist(&mut self) {
        if let Some(dir) = config_dir().parent() {
            let _ = fs::create_dir_all(config_dir());
            let _ = dir;
        }
        let _ = fs::create_dir_all(config_dir());
        self.settings.show_x = self.show_pos.x;
        self.settings.show_y = self.show_pos.y;
        if let Ok(text) = serde_json::to_string_pretty(&self.settings) {
            let _ = fs::write(config_dir().join("settings.json"), text);
        }
    }

    fn shown(&self) -> Vec<Dungeon> {
        let maps = data::maps_for(&self.dungeons, &self.settings.difficulty);
        let maps = if self.caves_only { data::only_caves(maps) } else { maps };
        maps.into_iter().cloned().collect()
    }

    fn has_caves(&self) -> bool {
        data::maps_for(&self.dungeons, &self.settings.difficulty).iter().any(|d| d.zone == CAVES)
    }

    fn desired_win(&self) -> WinMode {
        if matches!(self.screen, Screen::Hidden(_)) {
            WinMode::ShowButton
        } else if matches!(&self.screen, Screen::Map(state) if state.over_game) {
            WinMode::OverGame
        } else if self.settings.on_top {
            WinMode::OnTop
        } else {
            WinMode::Normal
        }
    }

    fn toggle_hide(&mut self) {
        self.screen = match std::mem::replace(&mut self.screen, Screen::Home) {
            Screen::Map(state) => Screen::Hidden(state),
            Screen::Hidden(state) => Screen::Map(state),
            other => other,
        };
    }

    fn open_map(&mut self, id: u32) {
        let zoom = self.settings.zooms.get(&id).copied().unwrap_or(1.0);
        self.screen = Screen::Map(MapState {
            id,
            stops: Vec::new(),
            chrome: true,
            scale: 1.0,
            pan: Vec2::ZERO,
            fitted: false,
            fit: 1.0,
            zoom,
            over_game: false,
        });
        self.map_tex = None;
        self.route.clear();
        self.route_key.clear();
        self.compare = None;
    }

    fn close_map(&mut self) {
        if let Screen::Map(state) = &self.screen {
            self.settings.zooms.insert(state.id, state.zoom);
        }
        self.screen = Screen::Home;
        self.map_tex = None;
        self.route.clear();
        self.persist();
    }

    fn read_image(&self, src: &str) -> Result<image::RgbaImage, ()> {
        let rel = src.trim_start_matches('/');
        let path = self.assets.join(rel);
        image::open(path).map(|img| img.to_rgba8()).map_err(|_| ())
    }

    fn ensure_marks(&mut self, ctx: &egui::Context) {
        if self.marks.is_some() {
            return;
        }
        let load = |file: &str, name: &str| self.read_image(file).ok().map(|img| upload(ctx, name, &img));
        if let (Some(blue), Some(orange), Some(key), Some(egg), Some(altar), Some(teleport), Some(teleport_maybe)) = (
            load("marks/door-blue.png", "mark-blue"),
            load("marks/door-orange.png", "mark-orange"),
            load("marks/key.png", "mark-key"),
            load("marks/egg.png", "mark-egg"),
            load("marks/altar.png", "mark-altar"),
            load("marks/teleport.png", "mark-teleport"),
            load("marks/teleport-maybe.png", "mark-teleport-maybe"),
        ) {
            self.marks = Some(Marks { blue, orange, key, egg, altar, teleport, teleport_maybe });
        }
    }

    fn grid_for(&mut self, dungeon: &Dungeon) -> Option<WalkGrid> {
        if let Some(grid) = self.grids.get(&dungeon.id) {
            return Some(grid.clone());
        }
        let grid = load_grid(&self.assets, dungeon)?;
        self.grids.insert(dungeon.id, grid.clone());
        Some(grid)
    }

    fn ensure_route(&mut self, dungeon: &Dungeon, stops: &[Stop]) {
        let key = format!("{}:{:?}", dungeon.id, stops.iter().map(|s| match s { Stop::Key(i) => (*i as i32) + 1, Stop::Egg(i) => -((*i as i32) + 1) }).collect::<Vec<_>>());
        if key == self.route_key {
            return;
        }
        self.route_key = key;
        self.route.clear();
        self.route_missing = false;
        if stops.is_empty() {
            return;
        }
        let Some(grid) = self.grid_for(dungeon) else { return };
        let last = stops[stops.len() - 1];
        let from = if stops.len() == 1 { dungeon.orange } else { stop_spot(dungeon, stops[stops.len() - 2]) };
        // A Caves key room has no drawn corridor out, so a route chained from it falls back to starting at the yellow door.
        let to = stop_spot(dungeon, last);
        match route::route_pixels(&grid, from, to).or_else(|| if stops.len() > 1 { route::route_pixels(&grid, dungeon.orange, to) } else { None }) {
            Some(path) => self.route = path,
            None => self.route_missing = true,
        }
    }

    fn pick_stop(&mut self, target: Stop) {
        let Screen::Map(state) = &mut self.screen else { return };
        state.stops = next_stops(std::mem::take(&mut state.stops), target);
    }

    /// Opens the layout the game shows, keeping hide, over-game and header as they were.
    fn auto_open(&mut self, ctx: &egui::Context, layout: u32) {
        let Some(dungeon) = self.dungeons.iter().find(|d| d.layout == layout).cloned() else { return };
        let (open, hidden, chrome, over_game) = match &self.screen {
            Screen::Map(s) => (Some(s.id), false, s.chrome, s.over_game),
            Screen::Hidden(s) => (Some(s.id), true, s.chrome, s.over_game),
            Screen::Home => (None, false, true, false),
        };
        let repeat = self.auto_last == Some(layout);
        self.auto_last = Some(layout);
        // Already shown, or the user moved to another map by hand since: leave it.
        if open == Some(dungeon.id) || (repeat && open.is_some()) { return; }
        if !dungeon.difficulties.contains(&self.settings.difficulty) {
            // Nightmare and Chaos share layouts, so the current difficulty stays whenever it has this map.
            if let Some(difficulty) = data::DIFFICULTIES.iter().find(|d| dungeon.difficulties.iter().any(|x| x == *d)) {
                self.settings.difficulty = difficulty.to_string();
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(difficulty_title(difficulty)));
            }
        }
        if dungeon.zone != CAVES { self.caves_only = false; }
        self.open_map(dungeon.id);
        if let Screen::Map(state) = &mut self.screen { state.chrome = chrome; state.over_game = over_game; }
        if hidden { self.toggle_hide(); }
        self.persist();
    }

    fn toggle_auto(&mut self) {
        self.settings.auto_detect = !self.settings.auto_detect;
        self.detector.set_on(self.settings.auto_detect);
        self.auto_last = None;
        self.persist();
    }
}

impl eframe::App for HeistApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        match self.desired_win() {
            WinMode::OverGame | WinMode::ShowButton => [0.0, 0.0, 0.0, 0.0],
            _ => [7.0 / 255.0, 7.0 / 255.0, 6.0 / 255.0, 1.0],
        }
    }

    fn save(&mut self, _storage: &mut dyn eframe::Storage) { self.persist(); }
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) { self.capture_window(); self.persist(); }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.styled { style(ctx); self.styled = true; }
        if self.hotkey.swap(false, Ordering::SeqCst) { self.toggle_hide(); }
        // 15 minutes after a find: home, ready for the next run. A hidden map stays hidden so the window does not pop up over the game.
        if self.detector.take_home() && matches!(self.screen, Screen::Map(_)) { self.close_map(); }
        // The home screen always checks for a new map.
        if matches!(self.screen, Screen::Home) { self.detector.resume(); }
        if let Some(layout) = self.detector.take_hit() { self.auto_open(ctx, layout); }
        self.updater.poll();
        if self.updater.busy() { ctx.request_repaint_after(std::time::Duration::from_millis(80)); }
        self.dismiss_popups(ctx);
        self.pump_thumb(ctx);
        self.sync_window(ctx);
        self.keys(ctx);
        let transparent = matches!(self.desired_win(), WinMode::OverGame | WinMode::ShowButton);
        let frame = if transparent { Frame::NONE.fill(Color32::TRANSPARENT) } else { Frame::NONE.fill(BG) };
        match &self.screen {
            Screen::Hidden(_) => self.show_button(ctx),
            Screen::Home => self.home(ctx, frame),
            Screen::Map(_) => self.map_screen(ctx, frame),
        }
        self.update_prompt(ctx);
    }
}

impl HeistApp {
    fn capture_window(&mut self) {
        // Position is captured live in sync_window while the window is normal.
    }

    fn dismiss_popups(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.pointer.any_pressed()) {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) else { return };
        if self.diff_open && !menu_stays_open(self.diff_rect, self.diff_pop_rect, pos) {
            self.diff_open = false;
            self.diff_pop_rect = Rect::NOTHING;
        }
        if self.cog_open && !menu_stays_open(self.cog_rect, self.cog_pop_rect, pos) {
            self.cog_open = false;
            self.cog_pop_rect = Rect::NOTHING;
        }
    }

    fn pump_thumb(&mut self, ctx: &egui::Context) {
        if self.thumbs.len() >= self.dungeons.len() { return; }
        let Some(dungeon) = self.dungeons.get(self.thumb_i).cloned() else { self.thumb_i = 0; return; };
        self.thumb_i += 1;
        if self.thumbs.contains_key(&dungeon.id) { return; }
        if let Ok(img) = self.read_image(&dungeon.src) {
            let thumb = image::imageops::thumbnail(&img, 480, 320);
            self.thumbs.insert(dungeon.id, upload(ctx, &format!("thumb-{}", dungeon.id), &thumb));
        }
        ctx.request_repaint();
    }

    fn sync_window(&mut self, ctx: &egui::Context) {
        let desired = self.desired_win();
        if desired != self.applied {
            match desired {
                WinMode::ShowButton => {
                    if let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
                        self.saved_outer = Some(rect.min);
                        self.saved_inner = Some(ctx.input(|i| i.viewport().inner_rect).unwrap_or(rect).size());
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Transparent(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(92.0, 48.0)));
                    // A saved spot can be off this screen (other resolution or scaling), leaving no way back.
                    // shortcut: clamps to the monitor the window is on, starting at 0,0; a monitor left of or above the main one pulls the button back onto the main one.
                    if let Some(mon) = ctx.input(|i| i.viewport().monitor_size) {
                        self.show_pos = show_pos_on_screen(self.show_pos, mon);
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(self.show_pos));
                }
                WinMode::OverGame => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Transparent(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
                }
                WinMode::OnTop => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Transparent(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
                    self.restore_size(ctx);
                }
                WinMode::Normal => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Transparent(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::Normal));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
                    self.restore_size(ctx);
                }
            }
            self.applied = desired;
            if let Some(icon) = load_icon() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(icon))));
            }
        }
        if desired == WinMode::ShowButton {
            if let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
                self.show_pos = rect.min;
            }
        } else if let Some(rect) = ctx.input(|i| i.viewport().outer_rect) {
            let inner = ctx.input(|i| i.viewport().inner_rect).map(|r| r.size()).unwrap_or(vec2(1280.0, 800.0));
            if inner.x > 400.0 && inner.y > 300.0 {
                self.settings.window = Some(WindowSave { x: rect.min.x, y: rect.min.y, w: inner.x, h: inner.y });
            }
        }
    }

    fn restore_size(&self, ctx: &egui::Context) {
        if let (Some(pos), Some(size)) = (self.saved_outer, self.saved_inner) {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() { return; }
        let pressed: Vec<Key> = ctx.input(|input| {
            [Key::Escape, Key::ArrowLeft, Key::ArrowRight, Key::H, Key::M, Key::Enter, Key::Equals, Key::Minus, Key::Num0]
                .into_iter().filter(|key| input.key_pressed(*key)).collect()
        });
        for key in pressed {
            match key {
                Key::Escape => {
                    if self.compare.is_some() { self.compare = None; }
                    else if matches!(self.screen, Screen::Map(_)) { self.close_map(); }
                }
                Key::M | Key::H => if matches!(self.screen, Screen::Map(_) | Screen::Hidden(_)) { self.toggle_hide(); }
                Key::ArrowLeft | Key::ArrowRight => {
                    let dir = if key == Key::ArrowLeft { -1 } else { 1 };
                    if matches!(self.screen, Screen::Map(_)) { self.step_map(dir); } else { self.step_arrow(dir); }
                }
                Key::Enter => self.open_focused_arrow(),
                Key::Equals => self.nudge_zoom(1.2),
                Key::Minus => self.nudge_zoom(0.84),
                Key::Num0 => self.reset_zoom(),
                _ => {}
            }
        }
    }

    fn step_arrow(&mut self, dir: i32) {
        let shown = self.shown();
        let refs: Vec<&Dungeon> = shown.iter().collect();
        let groups = door_groups(&refs);
        if groups.is_empty() { return; }
        let len = groups.len() as i32;
        self.arrow_focus = ((self.arrow_focus as i32 + dir).rem_euclid(len)) as usize;
    }

    fn open_focused_arrow(&mut self) {
        let shown = self.shown();
        let refs: Vec<&Dungeon> = shown.iter().collect();
        let groups = door_groups(&refs);
        let Some(group) = groups.get(self.arrow_focus) else { return };
        if group.maps.len() == 1 { self.open_map(group.maps[0].id); }
        else { self.compare = Some(group.way); }
    }

    fn nudge_zoom(&mut self, factor: f32) {
        if let Screen::Map(state) = &mut self.screen {
            state.zoom = (state.zoom * factor).clamp(0.55, 8.0);
            state.fitted = false;
            self.settings.zooms.insert(state.id, state.zoom);
            self.persist();
        }
    }

    fn reset_zoom(&mut self) {
        if let Screen::Map(state) = &mut self.screen {
            state.zoom = 1.0;
            state.fitted = false;
            state.pan = Vec2::ZERO;
            self.settings.zooms.insert(state.id, 1.0);
            self.persist();
        }
    }

    fn show_button(&mut self, ctx: &egui::Context) {
        let frame = Frame::NONE.fill(Color32::TRANSPARENT);
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(vec2(84.0, 40.0), Sense::click_and_drag());
            if response.dragged() {
                self.show_pos += response.drag_delta();
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(self.show_pos));
            }
            if response.clicked() { self.toggle_hide(); }
            let color = if response.hovered() { ACCENT } else { BLUE };
            ui.painter().rect(rect, CornerRadius::same(8), Color32::from_rgba_unmultiplied(7, 7, 6, 230), Stroke::new(1.5, color), StrokeKind::Inside);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Show", FontId::new(15.0, FontFamily::Proportional), color);
        });
    }

    fn home(&mut self, ctx: &egui::Context, frame: Frame) {
        self.bottom_bar(ctx);
        self.ensure_marks(ctx);
        egui::CentralPanel::default().frame(frame.inner_margin(6.0)).show(ctx, |ui| {
            if self.collect_open {
                ui.label(RichText::new("Tap a version you own. A finished card shows the seasonal picture.").color(MUTED));
                ui.add_space(4.0);
                self.collectible_grid(ui);
            } else {
                let shown = self.shown();
                self.door_advice(ui, &shown);
                let width = ui.available_width();
                let height = ui.available_height();
                // Ctrl + wheel arrives as zoom_delta (egui keeps it out of the scroll area), so it only resizes the cards.
                let zoom = ui.input(|input| input.zoom_delta());
                if zoom != 1.0 && ui.ui_contains_pointer() {
                    let now = card_w(shown.len(), width, height, self.settings.card_w);
                    self.settings.card_w = card_w(shown.len(), width, height, now * zoom);
                    self.persist();
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(height).show(ui, |ui| {
                    ui.set_min_width(width);
                    self.paint_home_grid(ui, &shown, width, height);
                });
            }
        });
        self.draw_difficulty_popup(ctx);
        self.draw_cog_popup(ctx);
        if let Some(way) = self.compare { self.compare_modal(ctx, way); }
    }

    /// The entrance to take before the layout is known: which door wins over the maps shown.
    fn door_advice(&self, ui: &mut egui::Ui, shown: &[Dungeon]) {
        let picks: Vec<data::DoorPick> = {
            let Ok(all) = self.door_picks.lock() else { return };
            shown.iter().filter_map(|d| all.get(&d.id).copied()).collect()
        };
        // Wait for the background thread so the counts never describe half a pool.
        if picks.len() < shown.len() && !self.door_picks_done.load(Ordering::SeqCst) { return; }
        let Some(pool) = data::pool_pick(&picks) else { return };
        let (headline, color) = match (pool.door, pool.yellow.cmp(&pool.blue)) {
            (Some(data::NearDoor::Blue), _) => ("Before you go in: blue door".to_owned(), BLUE),
            (Some(data::NearDoor::Yellow), _) => ("Before you go in: orange door".to_owned(), ORANGE),
            (None, std::cmp::Ordering::Greater) => ("Before you go in: either door, orange wins more maps".to_owned(), ORANGE),
            (None, std::cmp::Ordering::Less) => ("Before you go in: either door, blue wins more maps".to_owned(), BLUE),
            (None, std::cmp::Ordering::Equal) => ("Before you go in: either door".to_owned(), FG),
        };
        let walk = if pool.door.is_some() { format!("average walk to all keys {}% shorter", pool.shorter) } else { "average walk to all keys about the same".to_owned() };
        let pool_name = format!("{}{}", difficulty_label(&self.settings.difficulty), if self.caves_only { " Caves" } else { "" });
        let detail = format!("{pool_name}   ·   {walk}{}", if pool.guessed { " (estimate)" } else { "" });
        let shown_frame = Frame::NONE.fill(SURFACE).stroke(Stroke::new(1.0, ACCENT)).inner_margin(vec2(12.0, 8.0)).corner_radius(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(headline).size(15.0).color(color).strong());
                    ui.label(RichText::new(detail).size(12.0).color(MUTED));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("Even {}", pool.even)).size(13.0).color(MUTED));
                    ui.label(RichText::new(format!("Blue {}", pool.blue)).size(13.0).color(BLUE));
                    ui.label(RichText::new(format!("Orange {}", pool.yellow)).size(13.0).color(ORANGE));
                });
            });
        });
        if pool.guessed {
            shown_frame.response.on_hover_text("Some Caves key rooms are reached through passages the maps do not draw, so those legs count as straight lines.");
        }
        ui.add_space(6.0);
    }

    fn paint_home_grid(&mut self, ui: &mut egui::Ui, shown: &[Dungeon], width: f32, height: f32) {
        if shown.is_empty() { return; }
        let target = card_w(shown.len(), width, height, self.settings.card_w);
        let card_w = ui.ctx().animate_value_with_time(Id::new("home-card-w"), target, 0.12);
        let cols = columns(card_w, width, CARD_GAP).min(MAX_COLS).min(shown.len());
        let grid_w = cols as f32 * (card_w + CARD_GAP) - CARD_GAP;
        // Rows already count the gap; egui's own row spacing on top would push the last row under the bar.
        ui.spacing_mut().item_spacing.y = 0.0;
        for (index, row) in shown.chunks(cols).enumerate() {
            if index > 0 { ui.add_space(CARD_GAP); }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = CARD_GAP;
                ui.add_space(((width - grid_w) / 2.0 - CARD_GAP).max(0.0));
                for dungeon in row {
                    self.home_card(ui, dungeon, card_w, card_h(card_w));
                }
            });
        }
    }

    fn home_card(&mut self, ui: &mut egui::Ui, dungeon: &Dungeon, card_w: f32, card_h: f32) {
        let (rect, response) = ui.allocate_exact_size(vec2(card_w, card_h), Sense::click());
        let hot = response.hovered();
        ui.painter().rect_filled(rect, CornerRadius::same(8), BG);
        // The bottom 16 points are the label line; the map fits above it.
        let image = rect.shrink(4.0);
        let map = doors_fit(Rect::from_min_max(image.min, pos2(image.right(), image.bottom() - 16.0)), dungeon);
        if let Some(thumb) = self.thumbs.get(&dungeon.id) {
            paint_contain(ui.painter(), map, thumb, dungeon.w as f32, dungeon.h as f32);
        }
        self.paint_doors(ui.painter(), map, dungeon);
        let font = FontId::new(13.0, FontFamily::Proportional);
        let name = ui.painter().text(pos2(image.left() + 4.0, image.bottom()), Align2::LEFT_BOTTOM, format!("Layout {}", dungeon.layout), font.clone(), ACCENT);
        let pick = self.door_picks.lock().ok().and_then(|picks| picks.get(&dungeon.id).and_then(|p| p.door));
        let tag = match pick {
            Some(data::NearDoor::Blue) => Some(("  ·  blue", BLUE)),
            Some(data::NearDoor::Yellow) => Some(("  ·  orange", ORANGE)),
            None => None,
        };
        let zone_left = if dungeon.zone.is_empty() {
            image.right()
        } else {
            ui.painter().text(pos2(image.right() - 4.0, image.bottom()), Align2::RIGHT_BOTTOM, &dungeon.zone, font.clone(), BLUE).left()
        };
        if let Some((text, color)) = tag {
            // Narrow cards have no room for both the tag and the zone name; the zone wins.
            let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
            if name.right() + galley.size().x + 4.0 <= zone_left {
                ui.painter().galley(pos2(name.right(), image.bottom() - galley.size().y), galley, color);
            }
        }
        ui.painter().rect_stroke(rect, CornerRadius::same(8), Stroke::new(if hot { 1.5_f32 } else { 1.0 }, if hot { ACCENT } else { BORDER }), StrokeKind::Inside);
        if response.clicked() { self.open_map(dungeon.id); }
    }

    fn paint_doors(&self, painter: &egui::Painter, bounds: Rect, dungeon: &Dungeon) {
        let scale = (bounds.width() / dungeon.w as f32).min(bounds.height() / dungeon.h as f32);
        let marks = self.marks.as_ref();
        paint_mark(painter, marker_rect(bounds, dungeon, dungeon.door, 1.4, scale, Vec2::ZERO), marks.map(|m| &m.blue), true, false, false);
        paint_mark(painter, marker_rect(bounds, dungeon, dungeon.orange, 1.4, scale, Vec2::ZERO), marks.map(|m| &m.orange), false, true, false);
    }
}

impl HeistApp {
    fn collectible_grid(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for season in SEASONS {
            ui.label(RichText::new(self.season_title(season)).size(15.0).color(ACCENT));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
                for item in COLLECTIBLES.iter().filter(|item| item.season == season) {
                    let picks = self.owned_picks(item.key, item.pieces.len());
                    let complete = picks.len() == item.pieces.len();
                    let editing = self.collect_edit.contains(item.key);
                    let images: Vec<Option<TextureHandle>> = item.pieces.iter().map(|piece| self.collect_texture(&ctx, piece.file)).collect();
                    if complete && !editing {
                        let (rect, response) = ui.allocate_exact_size(vec2(188.0, 230.0), Sense::click());
                        ui.painter().rect(rect, CornerRadius::same(10), SURFACE, Stroke::new(1.0, BORDER), StrokeKind::Inside);
                        let image_rect = Rect::from_min_size(rect.min + vec2(12.0, 12.0), vec2(164.0, 150.0));
                        let shown = item.pieces.get(1).unwrap_or(&item.pieces[0]);
                        ui.painter().rect(image_rect, CornerRadius::same(8), BG, Stroke::new(2.0, GREEN), StrokeKind::Inside);
                        if let Some(tex) = self.collect_texture(&ctx, shown.file) {
                            paint_contain_tinted(ui.painter(), image_rect.shrink(8.0), &tex, Color32::WHITE);
                        }
                        ui.painter().text(rect.left_bottom() + vec2(12.0, -32.0), Align2::LEFT_TOP, item.name, FontId::new(13.0, FontFamily::Proportional), FG);
                        ui.painter().text(rect.left_bottom() + vec2(12.0, -16.0), Align2::LEFT_TOP, format!("Complete · {}", item.points), FontId::new(12.0, FontFamily::Proportional), GREEN);
                        paint_complete_tick(ui.painter(), rect);
                        if response.clicked() { self.collect_edit.insert(item.key.to_string()); }
                        continue;
                    }
                    let multi = item.pieces.len() > 2;
                    let size = if multi { vec2(300.0, 292.0) } else { vec2(292.0, 214.0) };
                    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                    let stroke = if picks.is_empty() { Stroke::new(1.0, BORDER) } else { Stroke::new(2.0, BLUE) };
                    ui.painter().rect(rect, CornerRadius::same(10), SURFACE, stroke, StrokeKind::Inside);
                    let slots = piece_slots(rect, item.pieces.len());
                    let hit = if response.clicked() { response.interact_pointer_pos() } else { None };
                    let tick = if complete { Some(paint_complete_tick(ui.painter(), rect)) } else { None };
                    if let (Some(pos), Some(tick)) = (hit, tick) {
                        if tick.contains(pos) { self.collect_edit.remove(item.key); continue; }
                    }
                    for (index, slot) in slots.iter().enumerate() {
                        let selected = picks.contains(&(index as u8));
                        let hot = response.hovered() && response.hover_pos().is_some_and(|pos| slot.contains(pos));
                        ui.painter().rect(*slot, CornerRadius::same(8), BG, Stroke::new(if selected || hot { 2.0 } else { 1.0 }, if selected { BLUE } else if hot { ACCENT } else { BORDER }), StrokeKind::Inside);
                        if let Some(tex) = images.get(index).and_then(|tex| tex.as_ref()) {
                            paint_contain_tinted(ui.painter(), slot.shrink(6.0), tex, if selected { Color32::WHITE } else { Color32::from_white_alpha(72) });
                        }
                        ui.painter().text(pos2(slot.center().x, slot.bottom() - 8.0), Align2::CENTER_BOTTOM, item.pieces[index].label, FontId::new(11.0, FontFamily::Proportional), if selected { BLUE } else { MUTED });
                        if hit.is_some_and(|pos| slot.contains(pos)) { self.toggle_pick(item.key, index as u8, item.pieces.len()); }
                    }
                    let status = if picks.is_empty() { "Not owned".to_string() } else if complete { "Complete".to_string() } else { format!("{} of {}", picks.len(), item.pieces.len()) };
                    let status_color = if complete { GREEN } else if picks.is_empty() { MUTED } else { BLUE };
                    ui.painter().text(rect.left_bottom() + vec2(12.0, -32.0), Align2::LEFT_TOP, item.name, FontId::new(13.0, FontFamily::Proportional), FG);
                    ui.painter().text(rect.left_bottom() + vec2(12.0, -16.0), Align2::LEFT_TOP, format!("{status} · {}", item.points), FontId::new(12.0, FontFamily::Proportional), status_color);
                }
            });
            ui.add_space(14.0);
            }
            ui.add_space(66.0);
        });
    }

    /// "Season 2 · 40 of 110 points"
    fn season_title(&self, season: u8) -> String {
        let items = || COLLECTIBLES.iter().filter(move |item| item.season == season);
        let owned: u16 = items().filter(|item| self.owned_any(item.key, item.pieces.len())).map(|item| item.points).sum();
        let total: u16 = items().map(|item| item.points).sum();
        format!("Season {season} · {owned} of {total} points")
    }

    fn owned_picks(&self, key: &str, count: usize) -> Vec<u8> {
        self.settings.collect_picks.get(key).map(|picks| picks.iter().copied().filter(|index| (*index as usize) < count).collect()).unwrap_or_default()
    }
    fn owned_any(&self, key: &str, count: usize) -> bool { !self.owned_picks(key, count).is_empty() }

    fn toggle_pick(&mut self, key: &str, index: u8, count: usize) {
        let mut picks = flip_owned(self.owned_picks(key, count), index);
        if picks.len() != count { self.collect_edit.remove(key); }
        if picks.is_empty() { self.settings.collect_picks.remove(key); } else { self.settings.collect_picks.insert(key.to_string(), picks); }
        self.persist();
    }

    fn collect_texture(&mut self, ctx: &egui::Context, file: &str) -> Option<TextureHandle> {
        if let Some(tex) = self.collect_tex.get(file) { return Some(tex.clone()); }
        let img = self.read_image(&format!("collectibles/{file}")).ok()?;
        let tex = upload(ctx, &format!("collect-{file}"), &img);
        self.collect_tex.insert(file.to_string(), tex.clone());
        Some(tex)
    }

    fn bottom_bar(&mut self, ctx: &egui::Context) {
        let frame = Frame::NONE.fill(BG).inner_margin(egui::Margin::symmetric(8, 6));
        egui::TopBottomPanel::bottom("bar").frame(frame).show(ctx, |ui| {
            let line = ui.clip_rect();
            ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, BORDER));
            let shown = self.shown();
            let refs: Vec<&Dungeon> = shown.iter().collect();
            let groups = door_groups(&refs);
            if self.arrow_focus >= groups.len() { self.arrow_focus = 0; }
            let font = FontId::new(15.0, FontFamily::Proportional);
            let diff_label = difficulty_label(&self.settings.difficulty).to_string();
            let diff_w = (ui.painter().layout_no_wrap(diff_label, font.clone(), ACCENT).size().x + 46.0).max(104.0);
            let col_w = (ui.painter().layout_no_wrap("Collectibles".to_string(), font.clone(), ACCENT).size().x + 28.0).max(132.0);
            let caves_w = if self.has_caves() { ui.painter().layout_no_wrap(CAVES.to_string(), font.clone(), FG).size().x + 32.0 } else { 0.0 };
            let on_w = (ui.painter().layout_no_wrap("On top".to_string(), font.clone(), FG).size().x + 28.0).max(76.0);
            let auto_w = (ui.painter().layout_no_wrap(self.detector.status().label(), font, FG).size().x + 28.0).max(76.0);
            let cog_w = BAR_H;
            let gap = 8.0;
            let arrows_w = arrow_row_width(&groups);
            let right_w = cog_w + gap + on_w + gap + auto_w;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                self.difficulty_button(ui, diff_w);
                self.collect_button(ui, col_w);
                if caves_w > 0.0 { self.caves_button(ui, caves_w); }
                let rest = (ui.available_width() - right_w - gap).max(0.0);
                let pad = ((rest - arrows_w) * 0.5).max(0.0);
                ui.add_space(pad);
                self.paint_arrows(ui, &groups);
                ui.add_space(pad);
                self.cog_button(ui);
                self.on_top_button(ui, on_w);
                self.auto_button(ui, auto_w);
            });
        });
    }

    fn difficulty_button(&mut self, ui: &mut egui::Ui, width: f32) {
        let (rect, response) = ui.allocate_exact_size(vec2(width, BAR_H), Sense::click());
        let hot = self.diff_open || response.hovered();
        ui.painter().rect(rect, CornerRadius::same(8), SURFACE, Stroke::new(1.0, if hot { ACCENT } else { BORDER }), StrokeKind::Inside);
        ui.painter().text(rect.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, difficulty_label(&self.settings.difficulty), FontId::new(15.0, FontFamily::Proportional), ACCENT);
        self.diff_rect = rect;
        if response.clicked() { self.diff_open = !self.diff_open; self.cog_open = false; }
    }

    fn collect_button(&mut self, ui: &mut egui::Ui, width: f32) {
        let on = self.collect_open;
        let (rect, response) = ui.allocate_exact_size(vec2(width, BAR_H), Sense::click());
        ui.painter().rect(rect, CornerRadius::same(8), SURFACE, Stroke::new(1.0, if on || response.hovered() { ACCENT } else { BORDER }), StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Collectibles", FontId::new(15.0, FontFamily::Proportional), if on { ACCENT } else { FG });
        if response.clicked() { self.collect_open = !self.collect_open; self.diff_open = false; self.cog_open = false; self.compare = None; }
    }

    fn caves_button(&mut self, ui: &mut egui::Ui, width: f32) {
        let on = self.caves_only && !self.collect_open;
        let (rect, response) = ui.allocate_exact_size(vec2(width, BAR_H), Sense::click());
        ui.painter().rect(rect, CornerRadius::same(8), SURFACE, Stroke::new(1.0, if on || response.hovered() { ACCENT } else { BORDER }), StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, CAVES, FontId::new(15.0, FontFamily::Proportional), if on { ACCENT } else { FG });
        if response.on_hover_text("Show only the Crystal Cavern maps").clicked() {
            self.caves_only = !self.caves_only || self.collect_open;
            self.collect_open = false;
            self.diff_open = false;
            self.cog_open = false;
            self.compare = None;
            self.arrow_focus = 0;
        }
    }

    fn on_top_button(&mut self, ui: &mut egui::Ui, width: f32) {
        let on = self.settings.on_top;
        let (rect, response) = ui.allocate_exact_size(vec2(width, BAR_H), Sense::click());
        ui.painter().rect(rect, CornerRadius::same(8), SURFACE, Stroke::new(1.0, if on || response.hovered() { ACCENT } else { BORDER }), StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, "On top", FontId::new(15.0, FontFamily::Proportional), if on { ACCENT } else { FG });
        if response.on_hover_text("Keep this window above the game").clicked() { self.settings.on_top = !self.settings.on_top; self.persist(); }
    }

    fn auto_button(&mut self, ui: &mut egui::Ui, width: f32) {
        let status = self.detector.status();
        let on = self.settings.auto_detect;
        let (rect, response) = ui.allocate_exact_size(vec2(width, BAR_H), Sense::click());
        ui.painter().rect(rect, CornerRadius::same(8), SURFACE, Stroke::new(1.0, if on || response.hovered() { ACCENT } else { BORDER }), StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, status.label(), FontId::new(15.0, FontFamily::Proportional), if on { ACCENT } else { FG });
        if response.on_hover_text(status.hint()).clicked() { self.toggle_auto(); }
    }

    fn paint_arrows(&mut self, ui: &mut egui::Ui, groups: &[DoorGroup<'_>]) {
        for (index, group) in groups.iter().enumerate() {
            if index > 0 { ui.add_space(if groups[index - 1].way == group.way { 0.0 } else { 8.0 }); }
            let caption = if group.maps.len() == 1 { group.maps[0].layout.to_string() } else { format!("{} maps", group.maps.len()) };
            let active = self.compare == Some(group.way) || self.arrow_focus == index;
            if arrow_button(ui, group.way, &caption, group.maps.len() == 1, active).clicked() {
                self.arrow_focus = index;
                if group.maps.len() == 1 { self.open_map(group.maps[0].id); }
                else if self.compare == Some(group.way) { self.compare = None; }
                else { self.compare = Some(group.way); }
            }
        }
    }

    fn cog_button(&mut self, ui: &mut egui::Ui) {
        let (rect, response) = ui.allocate_exact_size(vec2(BAR_H, BAR_H), Sense::click());
        let hot = self.cog_open || response.hovered();
        ui.painter().rect(rect, CornerRadius::same(8), SURFACE, Stroke::new(1.0, if hot { ACCENT } else { BORDER }), StrokeKind::Inside);
        paint_cog(ui.painter(), rect.center(), if hot { ACCENT } else { FG });
        self.cog_rect = rect;
        if response.on_hover_text("Door, key and egg rings, and updates").clicked() { self.cog_open = !self.cog_open; self.diff_open = false; }
    }
}

impl HeistApp {
    fn draw_difficulty_popup(&mut self, ctx: &egui::Context) {
        if !self.diff_open {
            self.diff_pop_rect = Rect::NOTHING;
            return;
        }
        let pos = self.diff_rect.left_top();
        let mut picked = None;
        let area = egui::Area::new(Id::new("diff-pop")).order(Order::Foreground).fixed_pos(pos).pivot(Align2::LEFT_BOTTOM).show(ctx, |ui| {
            Frame::NONE.fill(SURFACE).stroke(Stroke::new(1.0, BORDER)).inner_margin(6.0).corner_radius(8.0).show(ui, |ui| {
                for difficulty in data::DIFFICULTIES {
                    if difficulty == self.settings.difficulty { continue; }
                    if ui.add(egui::Button::new(RichText::new(difficulty_label(difficulty)).size(15.0).color(FG)).fill(SURFACE).min_size(vec2(self.diff_rect.width() - 12.0, 34.0))).clicked() {
                        picked = Some(difficulty.to_string());
                    }
                }
            });
        });
        self.diff_pop_rect = area.response.rect;
        if let Some(difficulty) = picked {
            self.settings.difficulty = difficulty;
            self.diff_open = false;
            self.compare = None;
            self.persist();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(difficulty_title(&self.settings.difficulty)));
        }
    }

    fn draw_cog_popup(&mut self, ctx: &egui::Context) {
        if !self.cog_open {
            self.cog_pop_rect = Rect::NOTHING;
            return;
        }
        let pos = self.cog_rect.right_top();
        let mut toggles = Vec::new();
        let mut check = false;
        let area = egui::Area::new(Id::new("cog-pop")).order(Order::Foreground).fixed_pos(pos).pivot(Align2::RIGHT_BOTTOM).show(ctx, |ui| {
            Frame::NONE.fill(SURFACE).stroke(Stroke::new(1.0, BORDER)).inner_margin(10.0).corner_radius(8.0).show(ui, |ui| {
                ui.set_min_width(220.0);
                ui.label(RichText::new("Blue rings").color(MUTED).size(12.0));
                for (label, on) in [("Door", self.settings.door), ("Key", self.settings.key), ("Egg", self.settings.egg)] {
                    if ring_toggle(ui, label, on).clicked() { toggles.push(label); }
                }
                ui.add_space(4.0);
                ui.label(RichText::new("Caves").color(MUTED).size(12.0));
                if ring_toggle(ui, "Tide Pearl altars", self.settings.altar)
                    .on_hover_text("Altars where a Tide Pearl can be. A pearl brings low tide sooner.")
                    .clicked() { toggles.push("Altar"); }
                if ring_toggle(ui, "Key room teleports", self.settings.teleport)
                    .on_hover_text("Gold: teleport out of a key room. Grey: possible teleport into a key room, not confirmed; only some are live each run.")
                    .clicked() { toggles.push("Teleport"); }
                ui.add_space(8.0);
                ui.label(RichText::new(format!("Version {APP_VERSION}")).color(MUTED).size(12.0));
                match &self.updater.phase {
                    Phase::Downloading { pct, .. } => {
                        ui.label(format!("Downloading update {:.0}%", pct * 100.0));
                    }
                    Phase::Available { version, .. } => {
                        ui.label(format!("Update {version} is ready."));
                        if ui.button("Download update").clicked() { check = false; toggles.push("download"); }
                    }
                    _ => {
                        if ui.button("Check for update").clicked() { check = true; }
                    }
                }
                match &self.updater.phase {
                    Phase::Checking => { ui.label("Checking for an update…"); }
                    Phase::Current => { ui.label(RichText::new("This is the latest version.").color(MUTED)); }
                    Phase::Failed(text) => { ui.label(RichText::new(text).color(Color32::from_rgb(255, 140, 120)).size(12.0)); }
                    _ => {}
                }
            });
        });
        self.cog_pop_rect = area.response.rect;
        let download = toggles.iter().any(|label| *label == "download");
        for label in toggles {
            match label {
                "Door" => self.settings.door = !self.settings.door,
                "Key" => self.settings.key = !self.settings.key,
                "Egg" => self.settings.egg = !self.settings.egg,
                "Altar" => self.settings.altar = !self.settings.altar,
                "Teleport" => self.settings.teleport = !self.settings.teleport,
                _ => {}
            }
            self.persist();
        }
        if download {
            self.update_declined = false;
            self.update_started = true;
            self.updater.download();
        }
        if check { self.updater.check(&self.settings.feed); }
    }

    fn map_screen(&mut self, ctx: &egui::Context, frame: Frame) {
        let Screen::Map(state) = &self.screen else { return };
        let id = state.id;
        let Some(dungeon) = self.dungeons.iter().find(|dungeon| dungeon.id == id).cloned() else { self.close_map(); return; };
        let stops = match &self.screen { Screen::Map(state) => state.stops.clone(), _ => Vec::new() };
        self.ensure_route(&dungeon, &stops);
        self.ensure_marks(ctx);
        if self.map_tex.as_ref().map(|(id, _)| *id) != Some(dungeon.id) {
            if let Ok(img) = self.read_image(&dungeon.src) {
                self.map_tex = Some((dungeon.id, upload(ctx, &format!("map-{}", dungeon.id), &img)));
            }
        }
        let tex = self.map_tex.as_ref().filter(|(id, _)| *id == dungeon.id).map(|(_, handle)| handle.clone());
        let mut fit_now = None;
        let mut toggle_chrome = false;
        let mut pick = None;
        let mut zoom = None;
        let mut drag = Vec2::ZERO;
        let mut step = 0;
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let chrome = matches!(&self.screen, Screen::Map(state) if state.chrome);
            if chrome { self.map_header(ui, &dungeon); }
            let footer_h = if chrome { 72.0 } else { 8.0 };
            let available = ui.available_size();
            let map_h = (available.y - footer_h).max(80.0);
            let rail_w = if chrome { 248.0 } else { 0.0 };
            let gap = if rail_w > 0.0 { 8.0 } else { 0.0 };
            let map_w = (available.x - rail_w - gap).max(80.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (rect, response) = ui.allocate_exact_size(vec2(map_w, map_h), Sense::click_and_drag());
                if let Some(tex) = &tex {
                    let (mut scale, mut pan, fitted) = match &self.screen {
                        Screen::Map(state) => (state.scale, state.pan, state.fitted),
                        _ => (1.0, Vec2::ZERO, false),
                    };
                    if !fitted {
                        let fit = fit_scale(rect, dungeon.w as f32, dungeon.h as f32);
                        let zoom_m = match &self.screen { Screen::Map(state) => state.zoom, _ => 1.0 };
                        scale = fit * zoom_m;
                        pan = Vec2::ZERO;
                        fit_now = Some((fit, scale));
                    }
                    let scroll = ui.input(|input| input.smooth_scroll_delta.y);
                    if response.hovered() && scroll.abs() > 0.0 { zoom = Some(scroll); }
                    if response.dragged() { drag = response.drag_delta(); }
                    // Clip to the map area so a zoomed map never covers the header or the tools.
                    let painter = ui.painter_at(rect);
                    paint_map(&painter, rect, tex, dungeon.w as f32, dungeon.h as f32, scale, pan, self.settings.fade);
                    paint_route(&painter, rect, &self.route, dungeon.w as f32, dungeon.h as f32, scale, pan);
                    let markers = self.marker_hits(&painter, rect, &dungeon, scale, pan);
                    if self.shown().len() > 1 {
                        for (dir, side) in [(-1, rect.left() + 30.0), (1, rect.right() - 30.0)] {
                            let hit = Rect::from_center_size(pos2(side, rect.center().y), vec2(44.0, 44.0));
                            let button = ui.interact(hit, Id::new(("map-step", dir)), Sense::click())
                                .on_hover_text(if dir < 0 { "Previous map  (Left arrow)" } else { "Next map  (Right arrow)" });
                            let hot = button.hovered();
                            ui.painter().circle(hit.center(), 21.0, Color32::from_black_alpha(if hot { 220 } else { 150 }), Stroke::new(if hot { 1.5 } else { 1.0 }, if hot { ACCENT } else { BORDER }));
                            ui.painter().text(hit.center() - vec2(0.0, 2.0), Align2::CENTER_CENTER, if dir < 0 { "<" } else { ">" }, FontId::new(24.0, FontFamily::Proportional), if hot { ACCENT } else { FG });
                            if button.clicked() { step = dir; }
                        }
                    }
                    if response.double_clicked() { toggle_chrome = true; }
                    else if response.clicked() {
                        if let Some(pos) = response.interact_pointer_pos() {
                            pick = markers.into_iter().rev().find(|(hit, _)| hit.contains(pos)).map(|(_, stop)| stop);
                        }
                    }
                } else {
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "This map file is missing next to the program.", FontId::new(16.0, FontFamily::Proportional), FG);
                }
                if rail_w > 0.0 {
                    ui.add_space(gap);
                    self.collect_rail(ui, rail_w, map_h);
                }
            });
            if chrome { self.map_tools(ui, &dungeon); }
        });
        if let Some((fit, scale)) = fit_now {
            if let Screen::Map(state) = &mut self.screen {
                if state.id == dungeon.id { state.fitted = true; state.fit = fit; state.scale = scale; }
            }
        }
        if let Some(scroll) = zoom {
            if let Screen::Map(state) = &mut self.screen {
                let factor = (scroll * 0.002).exp();
                state.zoom = (state.zoom * factor).clamp(0.55, 8.0);
                state.scale = state.fit * state.zoom;
                self.settings.zooms.insert(state.id, state.zoom);
            }
        }
        if drag != Vec2::ZERO {
            if let Screen::Map(state) = &mut self.screen { state.pan += drag; }
        }
        if toggle_chrome {
            if let Screen::Map(state) = &mut self.screen { state.chrome = !state.chrome; }
        }
        if let Some(stop) = pick { self.pick_stop(stop); }
        if step != 0 { self.step_map(step); }
        self.draw_cog_popup(ctx);
    }

    fn map_header(&mut self, ui: &mut egui::Ui, dungeon: &Dungeon) {
            ui.horizontal(|ui| {
                if chip(ui, "Back", false).clicked() { self.close_map(); }
                let shown = self.shown();
                let index = shown.iter().position(|item| item.id == dungeon.id).unwrap_or(0);
                ui.label(RichText::new(dungeon.name()).size(20.0).color(FG).strong());
                ui.label(RichText::new(format!("{} of {}   ·   Click an egg or a key", index + 1, shown.len().max(1))).color(MUTED).size(13.0));
                if self.route_missing {
                    ui.label(RichText::new("·   No walking path on the map to this room").color(ACCENT).size(13.0));
                }
                let pick = self.door_picks.lock().ok().and_then(|picks| picks.get(&dungeon.id).copied());
                if let Some(pick) = pick {
                    let (text, color) = match pick.door {
                        Some(data::NearDoor::Blue) => (format!("Enter by the blue door: {}% shorter to all keys", 100 - (100.0 * pick.blue / pick.yellow).round() as i32), BLUE),
                        Some(data::NearDoor::Yellow) => (format!("Enter by the orange door: {}% shorter to all keys", 100 - (100.0 * pick.yellow / pick.blue).round() as i32), ORANGE),
                        None => ("Either door: same walk to all keys".to_owned(), FG),
                    };
                    let shown = ui.label(RichText::new(format!("·   {text}{}", if pick.guessed { " (estimate)" } else { "" })).color(color).size(13.0).strong());
                    if pick.guessed {
                        shown.on_hover_text("Some key rooms here are reached through passages the map does not draw, so those legs are counted as straight lines.");
                    }
                }
            });
    }

    fn map_tools(&mut self, ui: &mut egui::Ui, dungeon: &Dungeon) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Transparency").color(MUTED));
            let mut fade = self.settings.fade as f32;
            if ui.add(egui::Slider::new(&mut fade, 0.0..=80.0).show_value(false)).changed() {
                self.settings.fade = fade.round() as u8;
                self.persist();
            }
            ui.label(RichText::new(format!("{}%", self.settings.fade)).color(FG));
            if chip(ui, "−", false).clicked() { self.nudge_zoom(0.84); }
            let pct = match &self.screen { Screen::Map(state) => format!("{}%", (state.zoom * 100.0).round() as i32), _ => "100%".into() };
            if chip(ui, &pct, false).on_hover_text("Fit the whole map").clicked() { self.reset_zoom(); }
            if chip(ui, "+", false).clicked() { self.nudge_zoom(1.2); }
            if chip(ui, "Hide", false).on_hover_text("Hide the map. M, or Ctrl+M while the game is focused.").clicked() { self.toggle_hide(); }
            let over = matches!(&self.screen, Screen::Map(state) if state.over_game);
            if chip(ui, "Over game", over).clicked() {
                if let Screen::Map(state) = &mut self.screen {
                    state.over_game = !state.over_game;
                    if state.over_game { self.settings.on_top = true; }
                }
            }
            let status = self.detector.status();
            if chip(ui, &status.label(), self.settings.auto_detect).on_hover_text(status.hint()).clicked() { self.toggle_auto(); }
            if matches!(status, detect::Status::Stopped(_))
                && chip(ui, "Check again", false).on_hover_text("Look at the game's map again").clicked()
            {
                self.auto_last = None;
                self.detector.resume();
            }
            self.cog_button(ui);
            let _ = dungeon;
        });
    }

    fn step_map(&mut self, dir: i32) {
        let Screen::Map(state) = &self.screen else { return };
        let (id, chrome, over_game) = (state.id, state.chrome, state.over_game);
        let shown = self.shown();
        let Some(index) = shown.iter().position(|item| item.id == id) else { return };
        let next = (index as i32 + dir).rem_euclid(shown.len() as i32) as usize;
        let zoom = self.settings.zooms.get(&id).copied();
        if let Some(zoom) = zoom { self.settings.zooms.insert(id, zoom); }
        self.open_map(shown[next].id);
        if let Screen::Map(state) = &mut self.screen { state.chrome = chrome; state.over_game = over_game; }
    }

    fn collect_rail(&mut self, ui: &mut egui::Ui, width: f32, height: f32) {
        let ctx = ui.ctx().clone();
        // Every map shares one drop pool: show the whole current season, plus what you own from older seasons.
        let mut sections: Vec<(String, Vec<RailEntry>)> = SEASONS.iter().map(|&season| (self.season_title(season), Vec::new())).collect();
        for item in COLLECTIBLES {
            let picks = self.owned_picks(item.key, item.pieces.len());
            if picks.is_empty() && item.season != SEASONS[0] { continue; }
            let complete = picks.len() == item.pieces.len();
            let shown = if complete { item.pieces.get(1).unwrap_or(&item.pieces[0]) } else {
                let index = picks.iter().copied().min().unwrap_or(0) as usize;
                &item.pieces[index.min(item.pieces.len() - 1)]
            };
            let entry = RailEntry {
                name: item.name.to_string(),
                complete,
                marks: item.pieces.iter().enumerate().map(|(index, piece)| {
                    let label = if piece.label == "Seasonal" { "Collector's".to_string() } else { piece.label.to_string() };
                    (label, picks.contains(&(index as u8)))
                }).collect(),
                image: self.collect_texture(&ctx, shown.file),
            };
            if let Some(section) = SEASONS.iter().position(|&season| season == item.season) { sections[section].1.push(entry); }
        }
        sections.retain(|(_, entries)| !entries.is_empty());
        layout_collect_rail(ui, width, height, &sections);
    }

    fn marker_hits(&self, painter: &egui::Painter, rect: Rect, dungeon: &Dungeon, scale: f32, pan: Vec2) -> Vec<(Rect, Stop)> {
        let marks = self.marks.as_ref();
        let mut hits = Vec::new();
        let place = |spot: Spot, factor: f32| marker_rect(rect, dungeon, spot, factor, scale, pan);
        paint_mark(painter, place(dungeon.door, 1.4), marks.map(|m| &m.blue), self.settings.door, false, false);
        paint_mark(painter, place(dungeon.orange, 1.4), marks.map(|m| &m.orange), false, true, false);
        // Caves-only marks, drawn first so the clickable keys and eggs stay on top. Not route stops:
        // which altars hold a pearl and which entrances are live changes each run.
        // A little larger than keys: these pictures carry no ring, and their badge has a wide glow margin.
        let caves_marks = |show: bool, spots: &[Spot], size: f32, tex: Option<&TextureHandle>| {
            if show { for spot in spots { paint_mark(painter, place(*spot, size), tex, false, false, false); } }
        };
        caves_marks(self.settings.altar, &dungeon.altars, 1.3, marks.map(|m| &m.altar));
        caves_marks(self.settings.teleport, &dungeon.tp_maybe, 1.15, marks.map(|m| &m.teleport_maybe));
        caves_marks(self.settings.teleport, &dungeon.tp_exits, 1.3, marks.map(|m| &m.teleport));
        let chosen = match &self.screen { Screen::Map(state) => state.stops.clone(), _ => Vec::new() };
        for (index, spot) in dungeon.keys.iter().enumerate() {
            let hit = place(*spot, 1.0);
            let on = chosen.iter().any(|stop| matches!(stop, Stop::Key(i) if *i == index));
            paint_mark(painter, hit, marks.map(|m| &m.key), self.settings.key || on, false, on);
            hits.push((hit, Stop::Key(index)));
        }
        for (index, spot) in dungeon.eggs.iter().enumerate() {
            let hit = place(*spot, 1.0);
            let on = chosen.iter().any(|stop| matches!(stop, Stop::Egg(i) if *i == index));
            paint_mark(painter, hit, marks.map(|m| &m.egg), self.settings.egg || on, false, on);
            hits.push((hit, Stop::Egg(index)));
        }
        hits
    }

    fn compare_modal(&mut self, ctx: &egui::Context, way: DoorWay) {
        self.ensure_marks(ctx);
        let shown = self.shown();
        let refs: Vec<&Dungeon> = shown.iter().collect();
        let Some(group) = door_groups(&refs).into_iter().find(|group| group.way == way) else { self.compare = None; return; };
        let maps: Vec<Dungeon> = group.maps.into_iter().cloned().collect();
        let mut open = None;
        let mut close = false;
        egui::Area::new(Id::new("compare")).order(Order::Foreground).fixed_pos(ctx.screen_rect().min).show(ctx, |ui| {
            let rect = ctx.screen_rect();
            let (full, _) = ui.allocate_exact_size(rect.size(), Sense::click());
            ui.painter().rect_filled(full, CornerRadius::ZERO, Color32::from_black_alpha(170));
            let gap = 12.0;
            let count = maps.len().max(1) as f32;
            let card_w = ((full.width() - 56.0 - 32.0 - gap * (count - 1.0)) / count).max(120.0);
            // Cards only as tall as the tallest map at this width, so there is no blank band above and below.
            let map_h = maps.iter().map(|d| (card_w - 16.0) * d.h as f32 / d.w.max(1) as f32).fold(0.0, f32::max);
            let card_h = (map_h + 44.0).min(full.height() - 56.0 - 94.0);
            let panel = Rect::from_center_size(full.center(), vec2(full.width() - 56.0, card_h + 94.0));
            ui.painter().rect(panel, CornerRadius::same(12), BG, Stroke::new(1.0, BORDER), StrokeKind::Inside);
            ui.painter().text(panel.min + vec2(20.0, 16.0), Align2::LEFT_TOP, format!("Blue door is {} the yellow door", way.label()), FontId::new(22.0, FontFamily::Proportional), FG);
            ui.painter().text(panel.min + vec2(20.0, 46.0), Align2::LEFT_TOP, "Near is the shorter gap between the doors. Pick the map that matches.", FontId::new(14.0, FontFamily::Proportional), MUTED);
            if chip_at(ui, panel.right_top() + vec2(-88.0, 16.0), "Close").clicked() { close = true; }
            let body = Rect::from_min_max(panel.min + vec2(16.0, 78.0), panel.max - vec2(16.0, 16.0));
            for (index, dungeon) in maps.iter().enumerate() {
                let card = Rect::from_min_size(pos2(body.left() + index as f32 * (card_w + gap), body.top()), vec2(card_w, body.height()));
                let response = ui.interact(card, Id::new(("compare-card", dungeon.id)), Sense::click());
                ui.painter().rect(card, CornerRadius::same(10), SURFACE, Stroke::new(if response.hovered() { 1.5 } else { 1.0 }, if response.hovered() { ACCENT } else { BORDER }), StrokeKind::Inside);
                let image = Rect::from_min_max(card.min + vec2(8.0, 8.0), pos2(card.right() - 8.0, card.bottom() - 36.0));
                ui.painter().rect_filled(image, CornerRadius::same(6), BG);
                let image = doors_fit(image, dungeon);
                if let Some(thumb) = self.thumbs.get(&dungeon.id) { paint_contain(ui.painter(), image, thumb, dungeon.w as f32, dungeon.h as f32); }
                self.paint_doors(ui.painter(), image, dungeon);
                let reach = door_reach_label(index, maps.len());
                ui.painter().text(card.left_bottom() + vec2(12.0, -28.0), Align2::LEFT_TOP, reach, FontId::new(16.0, FontFamily::Proportional), ACCENT);
                ui.painter().text(card.right_bottom() + vec2(-12.0, -28.0), Align2::RIGHT_TOP, dungeon.name(), FontId::new(14.0, FontFamily::Proportional), MUTED);
                if response.clicked() { open = Some(dungeon.id); }
            }
        });
        if close { self.compare = None; }
        if let Some(id) = open { self.compare = None; self.open_map(id); }
    }

    fn update_prompt(&mut self, ctx: &egui::Context) {
        let hidden = matches!(self.screen, Screen::Hidden(_));
        match update_view(&self.updater.phase, self.update_declined, &self.settings.skipped_update, self.update_started) {
            UpdateView::Install => self.install_ready(ctx),
            UpdateView::Progress if !hidden => self.download_prompt(ctx),
            UpdateView::Error if !hidden => self.update_error(ctx),
            UpdateView::Ask { beta } if !hidden => self.ask_update(ctx, beta),
            _ => {}
        }
    }

    fn ask_update(&mut self, ctx: &egui::Context, beta: bool) {
        let Phase::Available { version, notes, .. } = &self.updater.phase else { return };
        let version = version.clone();
        let notes = notes.clone();
        let mut act = None;
        update_card(ctx, |ui| {
            ui.label(RichText::new(format!("Update {version}")).size(18.0).color(FG).strong());
            if !notes.is_empty() {
                ui.label(RichText::new(&notes).color(MUTED));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if beta {
                    if ui.button(RichText::new("Install").color(ACCENT)).clicked() { act = Some(true); }
                    if ui.button("Skip").clicked() { act = Some(false); }
                } else {
                    if ui.button(RichText::new("Update").color(ACCENT)).clicked() { act = Some(true); }
                    if ui.button("Not now").clicked() { self.update_declined = true; }
                }
            });
        });
        match act {
            Some(true) => {
                self.update_started = true;
                self.updater.download();
            }
            Some(false) => {
                self.settings.skipped_update = version;
                self.persist();
            }
            None => {}
        }
    }

    fn download_prompt(&mut self, ctx: &egui::Context) {
        let pct = match &self.updater.phase {
            Phase::Downloading { pct, .. } => *pct,
            _ => 0.0,
        };
        update_card(ctx, |ui| {
            ui.label(RichText::new("Downloading update").size(18.0).color(FG).strong());
            ui.add_space(8.0);
            let (bar, _) = ui.allocate_exact_size(vec2(280.0, 8.0), Sense::hover());
            ui.painter().rect_filled(bar, CornerRadius::same(4), BORDER);
            let fill = Rect::from_min_size(bar.min, vec2(bar.width() * pct.clamp(0.0, 1.0), bar.height()));
            ui.painter().rect_filled(fill, CornerRadius::same(4), ACCENT);
            ui.label(RichText::new(format!("{:.0}%", pct * 100.0)).color(MUTED));
        });
    }

    fn update_error(&mut self, ctx: &egui::Context) {
        let Phase::Failed(text) = &self.updater.phase else { return };
        let text = text.clone();
        let mut close = false;
        update_card(ctx, |ui| {
            ui.label(RichText::new("The update did not finish").size(18.0).color(FG).strong());
            ui.label(RichText::new(&text).color(Color32::from_rgb(255, 140, 120)));
            if ui.button("Close").clicked() { close = true; }
        });
        if close {
            self.update_started = false;
            self.updater.phase = Phase::Idle;
        }
    }

    fn install_ready(&mut self, ctx: &egui::Context) {
        if self.installing {
            return;
        }
        let Phase::Ready { path, sha256, .. } = &self.updater.phase else { return };
        let (path, sha256) = (path.clone(), sha256.clone());
        self.installing = true;
        self.persist();
        match update::install_and_restart(&path, &sha256) {
            Ok(()) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                std::thread::sleep(std::time::Duration::from_millis(400));
                std::process::exit(0);
            }
            Err(err) => {
                self.installing = false;
                self.update_started = true;
                self.updater.phase = Phase::Failed(err);
            }
        }
    }
}

struct RailEntry {
    name: String,
    complete: bool,
    marks: Vec<(String, bool)>,
    image: Option<TextureHandle>,
}

struct RailPlaced { header: Rect, cards: Vec<Rect>, tick_right: f32 }

fn layout_collect_rail(ui: &mut egui::Ui, width: f32, height: f32, sections: &[(String, Vec<RailEntry>)]) -> RailPlaced {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(10), SURFACE, Stroke::new(1.0, BORDER), StrokeKind::Inside);
    let inner = rect.shrink(8.0);
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)).id_salt("collect-rail"));
    let mut header = Rect::NOTHING;
    let mut cards = Vec::new();
    let mut tick_right: f32 = 0.0;
    // Picture column: 56 points so the art stays readable; text starts after it.
    const TEXT_X: f32 = 68.0;
    egui::ScrollArea::vertical().max_height(inner.height().max(40.0)).auto_shrink([false, false]).id_salt("collect-rail-scroll").show(&mut child, |ui| {
        ui.set_min_width(inner.width() - 8.0);
        for (title, entries) in sections {
        let title = ui.label(RichText::new(title).size(13.0).color(ACCENT).strong()).rect;
        if header == Rect::NOTHING { header = title; }
        for entry in entries {
            let owned = entry.marks.iter().any(|(_, on)| *on);
            let color = if entry.complete { GREEN } else if owned { BLUE } else { MUTED };
            let font = FontId::new(10.0, FontFamily::Proportional);
            let text_w = (inner.width() - 8.0 - TEXT_X - 4.0).max(40.0);
            let mut rows = 1.0;
            let mut used = 0.0;
            for (label, _) in &entry.marks {
                let need = 18.0 + ui.painter().layout_no_wrap(label.clone(), font.clone(), FG).size().x;
                if used > 0.0 && used + need > text_w { rows += 1.0; used = need; } else { used += need; }
            }
            let row_h = (30.0_f32 + rows * 16.0).max(68.0);
            let (row, _) = ui.allocate_exact_size(vec2(inner.width() - 8.0, row_h), Sense::hover());
            ui.painter().rect(row, CornerRadius::same(8), BG, Stroke::new(if owned { 1.5 } else { 1.0 }, if owned { color } else { BORDER }), StrokeKind::Inside);
            let image = Rect::from_min_size(pos2(row.left() + 6.0, row.center().y - 28.0), vec2(56.0, 56.0));
            if let Some(tex) = &entry.image { paint_contain_tinted(ui.painter(), image, tex, if owned { Color32::WHITE } else { Color32::from_white_alpha(150) }); }
            ui.painter().text(row.min + vec2(TEXT_X, 6.0), Align2::LEFT_TOP, &entry.name, FontId::new(12.0, FontFamily::Proportional), if owned { color } else { FG });
            let mut tick_at = row.min + vec2(TEXT_X, 26.0);
            for (label, on) in &entry.marks {
                let need = 18.0 + ui.painter().layout_no_wrap(label.clone(), font.clone(), FG).size().x;
                if tick_at.x + need > row.right() - 4.0 { tick_at.x = row.left() + TEXT_X; tick_at.y += 16.0; }
                let tick_color = if *on { color } else { MUTED };
                let center = tick_at + vec2(6.0, 6.0);
                if *on {
                    ui.painter().circle_filled(center, 6.0, tick_color);
                    let stroke = Stroke::new(1.5, Color32::from_rgb(7, 7, 6));
                    ui.painter().line_segment([center + vec2(-3.0, 0.2), center + vec2(-0.8, 2.4)], stroke);
                    ui.painter().line_segment([center + vec2(-0.8, 2.4), center + vec2(3.4, -2.8)], stroke);
                } else {
                    ui.painter().circle_stroke(center, 6.0, Stroke::new(1.2, MUTED));
                }
                ui.painter().text(tick_at + vec2(15.0, 0.0), Align2::LEFT_TOP, label, font.clone(), tick_color);
                tick_at.x += need;
                tick_right = tick_right.max(tick_at.x.min(row.right()));
            }
            cards.push(row);
            ui.add_space(6.0);
        }
        ui.add_space(4.0);
        }
    });
    RailPlaced { header, cards, tick_right }
}

fn piece_slots(rect: Rect, count: usize) -> Vec<Rect> {
    let inner = Rect::from_min_max(rect.min + vec2(10.0, 10.0), pos2(rect.max.x - 10.0, rect.max.y - 48.0));
    if count <= 2 {
        let gap = 8.0;
        let width = (inner.width() - gap) / 2.0;
        let height = inner.height().min(width);
        return (0..count).map(|index| Rect::from_min_size(pos2(inner.left() + index as f32 * (width + gap), inner.top()), vec2(width, height))).collect();
    }
    let top = Rect::from_min_size(inner.min, vec2(inner.width(), inner.height() * 0.56));
    let rest = count.saturating_sub(1).max(1) as f32;
    let gap = 8.0;
    let y = top.bottom() + 8.0;
    let height = (inner.bottom() - y).max(36.0);
    let width = (inner.width() - gap * (rest - 1.0)) / rest;
    let mut slots = vec![top];
    for index in 0..rest as usize {
        slots.push(Rect::from_min_size(pos2(inner.left() + index as f32 * (width + gap), y), vec2(width, height)));
    }
    slots
}

fn paint_complete_tick(painter: &egui::Painter, rect: Rect) -> Rect {
    let center = rect.right_bottom() + vec2(-22.0, -22.0);
    painter.circle_filled(center, 13.0, GREEN);
    let stroke = Stroke::new(2.4, Color32::from_rgb(7, 7, 6));
    painter.line_segment([center + vec2(-6.0, 0.5), center + vec2(-1.5, 5.0)], stroke);
    painter.line_segment([center + vec2(-1.5, 5.0), center + vec2(7.0, -6.0)], stroke);
    Rect::from_center_size(center, vec2(28.0, 28.0))
}

fn upload(ctx: &egui::Context, name: &str, img: &image::RgbaImage) -> TextureHandle {
    let color = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
    ctx.load_texture(name, color, egui::TextureOptions::LINEAR)
}

fn paint_contain(painter: &egui::Painter, rect: Rect, tex: &TextureHandle, w: f32, h: f32) {
    let scale = (rect.width() / w).min(rect.height() / h);
    let size = vec2(w, h) * scale;
    painter.image(tex.id(), Rect::from_center_size(rect.center(), size), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

fn paint_contain_tinted(painter: &egui::Painter, rect: Rect, tex: &TextureHandle, tint: Color32) {
    let size = tex.size_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    painter.image(tex.id(), Rect::from_center_size(rect.center(), size * scale), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
}

fn paint_map(painter: &egui::Painter, view: Rect, tex: &TextureHandle, w: f32, h: f32, scale: f32, pan: Vec2, fade: u8) {
    let size = vec2(w, h) * scale;
    let rect = Rect::from_center_size(view.center() + pan, size);
    let alpha = ((100u8.saturating_sub(fade)) as f32 / 100.0 * 255.0) as u8;
    painter.image(tex.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_white_alpha(alpha));
}

fn paint_route(painter: &egui::Painter, view: Rect, route: &[Px], w: f32, h: f32, scale: f32, pan: Vec2) {
    if route.len() < 2 { return; }
    let pts: Vec<Pos2> = route.iter().map(|px| image_to_screen(view, w, h, scale, pan, px.x, px.y)).collect();
    painter.add(egui::Shape::line(pts.clone(), Stroke::new(7.0, Color32::from_rgba_unmultiplied(74, 163, 255, 90))));
    painter.add(egui::Shape::line(pts, Stroke::new(3.0, BLUE)));
}

fn marker_rect(view: Rect, dungeon: &Dungeon, spot: Spot, factor: f32, scale: f32, pan: Vec2) -> Rect {
    let center = image_to_screen(view, dungeon.w as f32, dungeon.h as f32, scale, pan, spot.x as f32 * dungeon.w as f32, spot.y as f32 * dungeon.h as f32);
    let size = (dungeon.ring as f32 * factor * dungeon.w as f32 * scale).max(18.0);
    Rect::from_center_size(center, vec2(size, size))
}

/// Map area inside `bounds`, shrunk just enough that the door rings (drawn wider than their marker) stay inside.
fn doors_fit(bounds: Rect, dungeon: &Dungeon) -> Rect {
    let mut map = bounds;
    for _ in 0..8 {
        let scale = fit_scale(map, dungeon.w as f32, dungeon.h as f32);
        let mut over = Vec2::ZERO;
        for (spot, reach) in [(dungeon.door, 0.75), (dungeon.orange, 1.05)] {
            let mark = marker_rect(map, dungeon, spot, 1.4, scale, Vec2::ZERO);
            let r = mark.width() * reach + (mark.width() * 0.08).clamp(2.0, 8.0) / 2.0;
            let c = mark.center();
            over.x = over.x.max(bounds.left() + r - c.x).max(c.x + r - bounds.right());
            over.y = over.y.max(bounds.top() + r - c.y).max(c.y + r - bounds.bottom());
        }
        if over.x <= 0.5 && over.y <= 0.5 { break; }
        map = map.shrink2(over.max(Vec2::ZERO) + Vec2::splat(0.5));
    }
    map
}

fn image_to_screen(view: Rect, w: f32, h: f32, scale: f32, pan: Vec2, x: f32, y: f32) -> Pos2 {
    view.center() + pan - vec2(w, h) * scale * 0.5 + vec2(x, y) * scale
}

fn stop_spot(dungeon: &Dungeon, stop: Stop) -> Spot {
    match stop {
        Stop::Key(index) => dungeon.keys.get(index).copied().unwrap_or(dungeon.orange),
        Stop::Egg(index) => dungeon.eggs.get(index).copied().unwrap_or(dungeon.orange),
    }
}

fn paint_mark(painter: &egui::Painter, rect: Rect, tex: Option<&TextureHandle>, blue: bool, orange: bool, chosen: bool) {
    if orange { painter.circle_stroke(rect.center(), rect.width() * 1.05, Stroke::new((rect.width() * 0.08).clamp(2.0, 8.0), ORANGE)); }
    if blue || chosen { painter.circle_stroke(rect.center(), rect.width() * 0.75, Stroke::new((rect.width() * 0.07).clamp(2.0, 7.0), BLUE)); }
    if let Some(tex) = tex {
        painter.image(tex.id(), Rect::from_center_size(rect.center(), rect.size() * 0.82), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
}

/// Keeps the 92x48 Show window fully on a `mon`-sized screen, clear of a 60-point taskbar.
fn show_pos_on_screen(pos: Pos2, mon: Vec2) -> Pos2 {
    pos2(pos.x.clamp(0.0, (mon.x - 92.0).max(0.0)), pos.y.clamp(0.0, (mon.y - 48.0 - 60.0).max(0.0)))
}

/// Height of every bottom-bar button.
const BAR_H: f32 = 44.0;

/// Card size beyond the map picture: 4 point inset each side, plus the 16 point label line.
const CARD_PAD: Vec2 = vec2(8.0, 24.0);
const CARD_GAP: f32 = 6.0;
/// Shape of every card's map area, the middle of the maps' own shapes (0.7 to 1.7), so all cards line up.
const CARD_ASPECT: f32 = 1.2;
const MIN_CARD_W: f32 = 120.0;
/// More than 5 a row makes the maps too small to read.
const MAX_COLS: usize = 5;

fn card_h(card_w: f32) -> f32 {
    (card_w - CARD_PAD.x) / CARD_ASPECT + CARD_PAD.y
}

fn columns(card_w: f32, width: f32, gap: f32) -> usize {
    (((width + gap) / (card_w + gap)).floor() as usize).max(1)
}

/// Widest card that still leaves room for 2 a row.
fn max_card_w(n: usize, width: f32) -> f32 {
    if n < 2 { width } else { (width - CARD_GAP) / 2.0 }.max(MIN_CARD_W)
}

/// Card width shown: the saved Ctrl + wheel size (0 = fit the screen), kept between 5 and 2 a row.
fn card_w(n: usize, width: f32, height: f32, saved: f32) -> f32 {
    let want = if saved > 0.0 { saved } else { fit_card_w(n, width, height, CARD_GAP) };
    let min = ((width - CARD_GAP * (MAX_COLS as f32 - 1.0)) / MAX_COLS as f32).max(MIN_CARD_W);
    want.clamp(min.min(max_card_w(n, width)), max_card_w(n, width))
}

/// Biggest card width that fits all `n` cards on screen; if none fits, the smallest (the grid then scrolls).
fn fit_card_w(n: usize, width: f32, height: f32, gap: f32) -> f32 {
    (1..=n.max(1))
        .map(|cols| {
            let rows = n.max(1).div_ceil(cols) as f32;
            let by_width = (width - gap * (cols as f32 - 1.0)) / cols as f32;
            let by_height = ((height - gap * (rows - 1.0)) / rows - CARD_PAD.y) * CARD_ASPECT + CARD_PAD.x;
            by_width.min(by_height)
        })
        .fold(MIN_CARD_W, f32::max)
        .min(max_card_w(n, width))
}

fn fit_scale(rect: Rect, w: f32, h: f32) -> f32 {
    if w <= 1.0 || h <= 1.0 { return 1.0; }
    (rect.width() / w).min(rect.height() / h)
}

fn arrow_row_width(groups: &[DoorGroup<'_>]) -> f32 {
    if groups.is_empty() { return 0.0; }
    let mut w = 0.0;
    for (index, group) in groups.iter().enumerate() {
        if index > 0 { w += if groups[index - 1].way == group.way { 8.0 } else { 16.0 }; }
        w += if group.maps.len() == 1 { 40.0 } else { 54.0 };
    }
    w
}

fn arrow_button(ui: &mut egui::Ui, way: DoorWay, caption: &str, single: bool, active: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(if single { 40.0 } else { 54.0 }, BAR_H), Sense::click());
    let color = if active || response.hovered() { ACCENT } else { FG };
    ui.painter().rect(rect, CornerRadius::same(8), SURFACE, Stroke::new(1.0, if active || response.hovered() { ACCENT } else { BORDER }), StrokeKind::Inside);
    paint_way_arrow(ui.painter(), rect.center() + vec2(0.0, -6.0), way, color);
    ui.painter().text(rect.center() + vec2(0.0, 12.0), Align2::CENTER_CENTER, caption, FontId::new(10.0, FontFamily::Proportional), MUTED);
    response
}

/// Tail and tip of the website arrow, in pixels from its center. 0° points right.
fn way_arrow_ends(way: DoorWay) -> (Vec2, Vec2) {
    let angle = way.deg().to_radians();
    let rot = |p: Vec2| vec2(p.x * angle.cos() - p.y * angle.sin(), p.x * angle.sin() + p.y * angle.cos());
    (rot(vec2(-10.0, 0.0)), rot(vec2(8.0, 0.0)))
}

fn paint_way_arrow(painter: &egui::Painter, center: Pos2, way: DoorWay, color: Color32) {
    let (tail, tip) = way_arrow_ends(way);
    let stroke = Stroke::new(2.2, color);
    painter.line_segment([center + tail, center + tip], stroke);
    let angle = way.deg().to_radians();
    let rot = |p: Vec2| vec2(p.x * angle.cos() - p.y * angle.sin(), p.x * angle.sin() + p.y * angle.cos());
    painter.line_segment([center + rot(vec2(1.5, -5.5)), center + tip], stroke);
    painter.line_segment([center + rot(vec2(1.5, 5.5)), center + tip], stroke);
}

fn chip(ui: &mut egui::Ui, text: &str, on: bool) -> egui::Response {
    let width = (text.len() as f32 * 8.0 + 28.0).max(44.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
    ui.painter().rect(rect, CornerRadius::same(8), SURFACE, Stroke::new(1.0, if on || response.hovered() { ACCENT } else { BORDER }), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::new(14.0, FontFamily::Proportional), if on { ACCENT } else { FG });
    response
}

fn chip_at(ui: &mut egui::Ui, pos: Pos2, text: &str) -> egui::Response {
    let rect = Rect::from_min_size(pos, vec2(72.0, 32.0));
    let response = ui.interact(rect, Id::new(("chip", text, pos.x as i32)), Sense::click());
    ui.painter().rect(rect, CornerRadius::same(8), SURFACE, Stroke::new(1.0, if response.hovered() { ACCENT } else { BORDER }), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::new(14.0, FontFamily::Proportional), FG);
    response
}

#[derive(Debug, PartialEq, Eq)]
enum UpdateView {
    Hidden,
    Ask { beta: bool },
    Progress,
    Install,
    Error,
}

fn update_view(phase: &Phase, declined: bool, skipped: &str, started: bool) -> UpdateView {
    match phase {
        Phase::Ready { .. } => UpdateView::Install,
        Phase::Downloading { .. } => UpdateView::Progress,
        Phase::Failed(_) if started => UpdateView::Error,
        Phase::Available { version, beta, .. } if !declined && version != skipped => UpdateView::Ask { beta: *beta },
        _ => UpdateView::Hidden,
    }
}

fn update_card(ctx: &egui::Context, add: impl FnOnce(&mut egui::Ui)) {
    egui::Area::new(Id::new("update-ask")).order(Order::Foreground).anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0)).show(ctx, |ui| {
        Frame::NONE.fill(BG).stroke(Stroke::new(1.0, BORDER)).inner_margin(16.0).corner_radius(12.0).show(ui, |ui| {
            ui.set_min_width(360.0);
            ui.set_max_width(460.0);
            add(ui);
        });
    });
}

fn next_stops(mut stops: Vec<Stop>, target: Stop) -> Vec<Stop> {
    if stops.last() == Some(&target) {
        stops.pop();
    } else {
        stops.push(target);
        if stops.len() > 2 {
            stops.remove(0);
        }
    }
    stops
}

fn flip_owned(mut picks: Vec<u8>, index: u8) -> Vec<u8> {
    if let Some(pos) = picks.iter().position(|pick| *pick == index) {
        picks.remove(pos);
    } else {
        picks.push(index);
    }
    picks
}

fn menu_stays_open(button: Rect, menu: Rect, click: Pos2) -> bool {
    button.contains(click) || menu.contains(click)
}

fn ring_toggle(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(200.0, 28.0), Sense::click());
    let color = if on { BLUE } else { MUTED };
    ui.painter().circle(rect.left_center() + vec2(8.0, 0.0), 7.0, if on { BLUE } else { Color32::TRANSPARENT }, Stroke::new(1.5, color));
    ui.painter().text(rect.left_center() + vec2(24.0, 0.0), Align2::LEFT_CENTER, label, FontId::new(14.0, FontFamily::Proportional), FG);
    response
}

fn paint_cog(painter: &egui::Painter, center: Pos2, color: Color32) {
    painter.circle_stroke(center, 7.0, Stroke::new(1.8, color));
    for i in 0..8 {
        let angle = i as f32 * std::f32::consts::TAU / 8.0;
        let dir = vec2(angle.cos(), angle.sin());
        painter.line_segment([center + dir * 8.0, center + dir * 12.0], Stroke::new(2.0, color));
    }
}

fn style(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals { dark_mode: true, panel_fill: BG, window_fill: BG, extreme_bg_color: BG, ..egui::Visuals::dark() });
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.text_styles.insert(egui::TextStyle::Body, FontId::new(15.0, FontFamily::Proportional));
    style.text_styles.insert(egui::TextStyle::Button, FontId::new(15.0, FontFamily::Proportional));
    ctx.set_style(style);
}

fn start_hotkey(ctx: egui::Context, hotkey: Arc<AtomicBool>) {
    #[cfg(windows)]
    {
        std::thread::spawn(move || unsafe {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, MOD_CONTROL, MOD_NOREPEAT, VK_M};
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};
            if RegisterHotKey(std::ptr::null_mut(), 1, MOD_CONTROL | MOD_NOREPEAT, VK_M as u32) == 0 { return; }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_HOTKEY {
                    hotkey.store(true, Ordering::SeqCst);
                    ctx.request_repaint();
                }
            }
        });
    }
    #[cfg(not(windows))]
    { let _ = (ctx, hotkey); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_fits_the_screen_and_keeps_two_a_row() {
        // 1229x600 points is a 1080p screen at 125% scaling, below the bar; 22 Chaos maps.
        let w = fit_card_w(22, 1229.0, 600.0, CARD_GAP);
        let cols = columns(w, 1229.0, CARD_GAP);
        let rows = 22_usize.div_ceil(cols) as f32;
        assert!(rows * card_h(w) + CARD_GAP * (rows - 1.0) <= 600.0, "all 22 fit, card {w}, {cols} a row");
        // Never more than 5 a row: the fit size and the smallest Ctrl + wheel size both stop at 5.
        for saved in [0.0, 1.0] {
            assert_eq!(columns(card_w(22, 1229.0, 600.0, saved), 1229.0, CARD_GAP), 5, "saved {saved}");
        }
        assert_eq!(columns(card_w(3, 1229.0, 600.0, 0.0), 1229.0, CARD_GAP), 3, "3 maps: one row, as big as fits");
        // Zoomed all the way in, still 2 a row, also on a narrow window.
        for width in [1229.0, 500.0, 250.0] {
            assert!(columns(max_card_w(22, width), width, CARD_GAP) >= 2, "width {width}");
        }
        assert_eq!(fit_card_w(36, 800.0, 100.0, CARD_GAP), MIN_CARD_W, "too many to fit: smallest size, the grid scrolls");
        assert_eq!(fit_card_w(1, 1229.0, 600.0, CARD_GAP), (600.0 - CARD_PAD.y) * CARD_ASPECT + CARD_PAD.x, "one map fills the height");
    }

    #[test]
    fn door_rings_stay_inside_the_card() {
        for dungeon in crate::data::load_dungeons() {
            for bounds in [Rect::from_min_size(Pos2::ZERO, vec2(292.0, 240.0)), Rect::from_min_size(Pos2::ZERO, vec2(112.0, 93.0)), Rect::from_min_size(Pos2::ZERO, vec2(751.0, 626.0))] {
                let map = doors_fit(bounds, &dungeon);
                let scale = fit_scale(map, dungeon.w as f32, dungeon.h as f32);
                for (spot, reach) in [(dungeon.door, 0.75), (dungeon.orange, 1.05)] {
                    let mark = marker_rect(map, &dungeon, spot, 1.4, scale, Vec2::ZERO);
                    let ring = Rect::from_center_size(mark.center(), Vec2::splat(2.0 * (mark.width() * reach + (mark.width() * 0.08).clamp(2.0, 8.0) / 2.0)));
                    assert!(bounds.expand(0.5).contains_rect(ring), "layout {} ring {ring:?} outside {bounds:?}", dungeon.layout);
                }
                assert!(map.width() > bounds.width() * 0.6, "layout {}: map kept big, {map:?}", dungeon.layout);
            }
        }
    }

    #[test]
    fn old_update_site_moves_to_github() {
        for old in ["", "https://arrow-prism-mint-orbit.grok.me", "https://arrow-prism-mint-orbit.grok.me/", "https://arrow-prism-mint-orbit.grok.me/version.json"] {
            assert_eq!(feed_or_default(old), DEFAULT_FEED, "{old:?}");
        }
        assert_eq!(feed_or_default("https://example.com/feed.json"), "https://example.com/feed.json", "a custom feed is kept");
    }

    #[test]
    fn show_button_stays_on_a_small_screen() {
        // The default spot (1100, 980) is below the bottom of a 1536x864 screen (1080p at 125%).
        let p = show_pos_on_screen(pos2(1100.0, 980.0), vec2(1536.0, 864.0));
        assert_eq!(p, pos2(1100.0, 756.0));
        assert_eq!(show_pos_on_screen(pos2(-50.0, 10.0), vec2(1920.0, 1080.0)), pos2(0.0, 10.0));
        assert_eq!(show_pos_on_screen(pos2(400.0, 500.0), vec2(1920.0, 1080.0)), pos2(400.0, 500.0));
    }

    fn sample(name: &str, complete: bool, marks: &[(&str, bool)]) -> RailEntry {
        RailEntry {
            name: name.into(),
            complete,
            marks: marks.iter().map(|(label, on)| (label.to_string(), *on)).collect(),
            image: None,
        }
    }

    #[test]
    fn collect_rail_stacks_from_the_top_of_the_panel() {
        let ctx = egui::Context::default();
        let mut placed = None;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 720.0))),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let _ = ui.allocate_exact_size(vec2(900.0, 640.0), Sense::hover());
                    let sections = vec![("Season 1 · 60 of 200 points".to_string(), vec![
                        sample("Evercrystal Egg", false, &[("Standard", true), ("Collector's", false)]),
                        sample("Prismatic Iris", true, &[("Standard", true), ("Sol", true), ("Lun", true), ("Dark", true)]),
                    ])];
                    placed = Some(layout_collect_rail(ui, 248.0, 640.0, &sections));
                });
            });
        });
        let placed = placed.expect("rail");
        let first = placed.cards[0];
        let second = placed.cards[1];
        assert!(placed.header.top() < first.top(), "title should sit above the card");
        assert!(first.top() - placed.header.bottom() < 24.0, "card should start just under the title, got {}", first.top() - placed.header.bottom());
        assert!((placed.header.left() - first.left()).abs() < 24.0, "title and card should share the left side");
        assert!(first.width() > 200.0, "card should fill the rail, width {}", first.width());
        assert!(second.top() >= first.bottom() - 1.0, "second collectible should be below the first");
        assert!(placed.tick_right <= first.right() + 1.0 || placed.tick_right <= second.right() + 1.0);
        assert!(first.center().y < 220.0, "first card should be near the top, y {}", first.center().y);
    }

    #[test]
    fn every_mark_picture_ships() {
        // ensure_marks loads all or none, so one missing file would hide every mark.
        for name in ["door-blue", "door-orange", "key", "egg", "altar", "teleport", "teleport-maybe"] {
            let img = image::open(format!("marks/{name}.png")).unwrap_or_else(|_| panic!("marks/{name}.png"));
            assert!(img.width() >= 64 && img.height() >= 64, "{name}");
        }
    }

    #[test]
    fn window_icon_is_the_egg() {
        let icon = load_icon().expect("egg icon");
        assert!(icon.width >= 64 && icon.height >= 64, "{}x{}", icon.width, icon.height);
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
        let opaque = icon.rgba.chunks(4).filter(|px| px[3] > 200).count();
        assert!(opaque > 400, "the egg picture should be visible, opaque pixels {opaque}");
    }

    #[test]
    fn finished_download_still_installs() {
        let ready = Phase::Ready { version: "3.2.3".into(), path: PathBuf::from("heist-rust.zip"), sha256: String::new() };
        let downloading = Phase::Downloading { version: "3.2.3".into(), pct: 0.4 };
        let available = Phase::Available { version: "3.2.3".into(), notes: "Fix".into(), url: "https://example.com/heist-rust.zip".into(), beta: false, sha256: String::new() };
        assert_eq!(update_view(&ready, true, "3.2.3", true), UpdateView::Install);
        assert_eq!(update_view(&downloading, true, "", true), UpdateView::Progress);
        assert_eq!(update_view(&available, false, "", false), UpdateView::Ask { beta: false });
        assert_eq!(update_view(&available, false, "3.2.3", false), UpdateView::Hidden);
        assert_eq!(update_view(&Phase::Failed("no".into()), false, "", true), UpdateView::Error);
        assert_eq!(update_view(&Phase::Failed("no".into()), false, "", false), UpdateView::Hidden);
    }

    #[test]
    fn direction_arrows_match_the_website() {
        let (tail, tip) = way_arrow_ends(data::DoorWay::E);
        assert!(tip.x > tail.x + 8.0, "east arrow should point right");
        assert!(tip.y.abs() < 0.1 && tail.y.abs() < 0.1);
        let (tail, tip) = way_arrow_ends(data::DoorWay::N);
        assert!(tip.y < tail.y - 8.0, "north arrow should point up");
        let (tail, tip) = way_arrow_ends(data::DoorWay::W);
        assert!(tip.x < tail.x - 8.0, "west arrow should point left");
        let (tail, tip) = way_arrow_ends(data::DoorWay::S);
        assert!(tip.y > tail.y + 8.0, "south arrow should point down");
    }

    #[test]
    fn route_keeps_only_the_latest_line() {
        let key = Stop::Key(0);
        let egg = Stop::Egg(1);
        let other = Stop::Egg(2);
        assert_eq!(next_stops(vec![], key), vec![key]);
        assert_eq!(next_stops(vec![key], egg), vec![key, egg]);
        assert_eq!(next_stops(vec![key, egg], other), vec![egg, other]);
        assert_eq!(next_stops(vec![key, egg], egg), vec![key]);
    }

    #[test]
    fn owned_versions_toggle_and_save() {
        assert_eq!(flip_owned(vec![], 0), vec![0]);
        assert_eq!(flip_owned(vec![0], 1), vec![0, 1]);
        assert_eq!(flip_owned(vec![0, 1], 0), vec![1]);
        let mut settings = Settings::default();
        settings.door = false;
        settings.key = true;
        settings.egg = false;
        settings.collect_picks.insert("evercrystal".into(), vec![0]);
        let saved = serde_json::to_string(&settings).unwrap();
        let loaded: Settings = serde_json::from_str(&saved).unwrap();
        assert!(!loaded.door && loaded.key && !loaded.egg);
        // Settings saved before the altar toggle existed still show altars.
        let old = saved.replace(",\"altar\":true", "");
        assert!(!old.contains("altar") && serde_json::from_str::<Settings>(&old).unwrap().altar);
        assert_eq!(loaded.collect_picks.get("evercrystal").unwrap(), &vec![0]);
    }

    fn pointer(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    fn run_ui(ctx: &egui::Context, events: Vec<egui::Event>, mut body: impl FnMut(&egui::Context)) {
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                events,
                ..Default::default()
            },
            |ctx| body(ctx),
        );
    }

    #[test]
    fn cog_ring_toggles_turn_off_and_back_on() {
        let ctx = egui::Context::default();
        let button = Rect::from_min_size(pos2(1100.0, 700.0), vec2(56.0, 56.0));
        let labels = ["Door", "Key", "Egg"];
        let mut rings = [true, true, true];
        let mut menu = Rect::NOTHING;
        let mut rows = [Rect::NOTHING; 3];
        let draw = |ui: &mut egui::Ui, rings: &[bool; 3], rows: &mut [Rect; 3], flipped: &mut Option<usize>| {
            ui.set_min_width(220.0);
            ui.label("Blue rings");
            for (index, label) in labels.iter().enumerate() {
                let response = ring_toggle(ui, label, rings[index]);
                rows[index] = response.rect;
                if response.clicked() {
                    *flipped = Some(index);
                }
            }
        };
        run_ui(&ctx, vec![], |ctx| {
            let area = egui::Area::new(Id::new("cog-pop")).fixed_pos(button.right_top()).pivot(Align2::RIGHT_BOTTOM).show(ctx, |ui| {
                let mut flipped = None;
                draw(ui, &rings, &mut rows, &mut flipped);
            });
            menu = area.response.rect;
        });
        run_ui(&ctx, vec![], |ctx| {
            let area = egui::Area::new(Id::new("cog-pop")).fixed_pos(button.right_top()).pivot(Align2::RIGHT_BOTTOM).show(ctx, |ui| {
                let mut flipped = None;
                draw(ui, &rings, &mut rows, &mut flipped);
            });
            menu = area.response.rect;
        });
        assert!(menu.width() > 180.0, "menu was {menu:?}");
        assert!(!menu_stays_open(button, menu, pos2(12.0, 12.0)));
        for index in 0..3 {
            let click = rows[index].center();
            assert!(menu_stays_open(button, menu, click), "{} click {click:?} missed menu {menu:?}", labels[index]);
            run_ui(&ctx, vec![egui::Event::PointerMoved(click), pointer(click, true)], |ctx| {
                let mut flipped = None;
                let _ = egui::Area::new(Id::new("cog-pop")).fixed_pos(button.right_top()).pivot(Align2::RIGHT_BOTTOM).show(ctx, |ui| {
                    draw(ui, &rings, &mut rows, &mut flipped);
                });
            });
            run_ui(&ctx, vec![pointer(click, false)], |ctx| {
                let mut flipped = None;
                let _ = egui::Area::new(Id::new("cog-pop")).fixed_pos(button.right_top()).pivot(Align2::RIGHT_BOTTOM).show(ctx, |ui| {
                    draw(ui, &rings, &mut rows, &mut flipped);
                });
                if let Some(hit) = flipped {
                    rings[hit] = !rings[hit];
                }
            });
            assert!(!rings[index], "{} stayed on", labels[index]);
            let click = rows[index].center();
            run_ui(&ctx, vec![egui::Event::PointerMoved(click), pointer(click, true)], |ctx| {
                let mut flipped = None;
                let _ = egui::Area::new(Id::new("cog-pop")).fixed_pos(button.right_top()).pivot(Align2::RIGHT_BOTTOM).show(ctx, |ui| {
                    draw(ui, &rings, &mut rows, &mut flipped);
                });
            });
            run_ui(&ctx, vec![pointer(click, false)], |ctx| {
                let mut flipped = None;
                let _ = egui::Area::new(Id::new("cog-pop")).fixed_pos(button.right_top()).pivot(Align2::RIGHT_BOTTOM).show(ctx, |ui| {
                    draw(ui, &rings, &mut rows, &mut flipped);
                });
                if let Some(hit) = flipped {
                    rings[hit] = !rings[hit];
                }
            });
            assert!(rings[index], "{} did not turn back on", labels[index]);
        }
    }
}
