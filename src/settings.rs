//! The window of the app: its pages at the top, the clips first, and the settings on the other pages. Drawn by the app itself. It exists only while open.

use crate::audio::MUTED;
use crate::buffer::SECOND;
use crate::config::{self, Config, Hotkey};
use crate::field::{self, Field};
use crate::screens;
use crate::trim::{self, End, Trimmer};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus::{
    DashCapFlat, CombineModeReplace, FillModeAlternate, GdipSetClipRectI, GdipAddPathArc, GdipClosePathFigure, CombineModeIntersect, GdipSaveGraphics, GdipRestoreGraphics, GpPath, GdipCreateFromHDC, GdipCreatePath, GdipCreatePen1,
    GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath, GdipDeletePen, GdipDrawEllipse, GdipDrawLine, GdipDrawLines, 
    GdipDrawPath, GdipFillEllipse, GdipFillPath, GdipFillPolygon, GdipSetInterpolationMode, GdipSetPenLineCap197819, GdipSetPenLineJoin, GdipSetSmoothingMode, GdiplusShutdown, GdiplusStartup,
    GdiplusStartupInput, GpGraphics, InterpolationModeHighQualityBicubic, LineCapRound, LineJoinRound, PointF, SmoothingModeAntiAlias, UnitPixel,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

// The windows crate has it under the common controls, which nothing else here needs.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// A trimmed clip is ready.
pub const WM_TRIMMED: u32 = WM_APP + 1;
/// The next picture of the clip that is played while trimming.
pub const WM_PLAYS: u32 = WM_APP + 8;
/// The timer that looks whether other recorders closed.
/// The timer that moves the background. It runs only while something there moves.
const MOVING: usize = 3;

// Colours as 0xRRGGBB. Black, white and what is in between. Only what can go wrong is red.
const BACK: u32 = 0x080808;
/// What can be clicked, and the same under the mouse.
const PANEL: u32 = 0x1A1A1A;
const RAISED: u32 = 0x2C2C2C;
const TRACK: u32 = 0x3A3A3A;
const TEXT: u32 = 0xEDEDED;
const WHITE: u32 = 0xFFFFFF;
const DIM: u32 = 0x8E8E8E;
/// Text and signs on white.
const INK: u32 = 0x000000;
const ERROR: u32 = 0xFF4B3E;

// Positions are for a 96 DPI screen and scaled when used.
const WIDTH: i32 = 1000;
const HEIGHT: i32 = 700;
/// The smallest size where everything still fits.
const MIN: (i32, i32) = (960, 600);
/// The strip with the pages, and the space for the big words over the clips.
const HEADER_HEIGHT: i32 = 72;
const SKY_HEIGHT: i32 = 240;
/// Free space at both sides.
const LEFT: i32 = 40;
const MARGIN: i32 = 40;
/// Half of the space between the two columns of settings.
const GUTTER: i32 = 28;
/// Free space between the edge of a picture and the text on it.
const INSET: i32 = 14;
const FOOTER: i32 = 64;

/// Every page: its name, and the titles on it with their column and where they start.
const PAGES: [(&str, &[(i32, i32, &str)]); 5] = [
    ("Clips", &[]),
    ("Video", &[(0, 100, "Instant replay"), (0, 300, "On screen"), (1, 100, "Picture")]),
    ("Sound", &[(0, 100, "Game sound"), (0, 330, "Afterglow's own sounds"), (1, 100, "Your voice")]),
    ("Keys", &[(0, 100, "Catch the moment"), (1, 100, "Quick menu"), (1, 254, "On and off")]),
    ("More", &[(0, 100, "Starting up"), (1, 100, "Your files")]),
];
const CLIPS: usize = 0;
const VIDEO: usize = 1;
const SOUND: usize = 2;
const HOTKEYS: usize = 3;
const APP: usize = 4;
/// The narrowest a clip's card gets, the space between two and the room under the picture.
const CARD: i32 = 200;
const GAP: i32 = 20;
const CAPTION: i32 = 50;
/// Where the first row of clips starts.
const CLIPS_TOP: i32 = 296;
/// The size clips' pictures are made in.
const PICTURE: (i32, i32) = (400, 225);
/// How round everything is: hardly.
const ROUND: i32 = 2;
/// How close to the edge the mouse resizes the window.
const EDGE: i32 = 6;
const CLEARS: &str = "starts the replay over and ends a recording. Its file is kept.";

// Fonts, in the order they are created.
const TITLE: usize = 0;
const PLAIN: usize = 1;
const SMALL: usize = 2;
const HEADING: usize = 3;
const ICON: usize = 4;
const BOLD: usize = 5;

const BITRATES: std::ops::RangeInclusive<u32> = 1..=150;
const QUALITIES: [(u32, &str); 5] =
    [(5, "Very low"), (10, "Low"), (20, "Medium"), (28, "High"), (50, "Very high")];
const STORAGES: [&str; 2] = ["RAM", "Drive"];
const PC_SOUNDS: [&str; 3] = ["Everything", "Game only", "Off"];
/// In GB. 0 is never.
const LIMITS: [u32; 7] = [0, 10, 25, 50, 100, 200, 500];
const RATES: [u32; 6] = [30, 50, 60, 120, 144, 240];
/// None is the game's own size.
const SIZES: [Option<(u32, u32)>; 5] =
    [None, Some((1280, 720)), Some((1920, 1080)), Some((2560, 1440)), Some((3840, 2160))];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    /// Opens a page.
    Page(usize),
    Minimize,
    /// Fills the screen, or goes back to the size before.
    Maximize,
    Close,
    /// The buttons under the big words: save the replay, record everything, and turn the app on or off.
    SaveNow,
    RecordNow,
    Power,
    Stretch,
    Hevc,
    Mouse,
    Length,
    Quality,
    Monitor,
    Resolution,
    Rate,
    Bitrate,
    PcSound,
    PcDevice,
    PcVolume,
    Mic,
    MicDevice,
    MicVolume,
    MicFile,
    OwnVolume,
    SaveKey,
    RecordKey,
    OnOffKey,
    DiscordKey,
    MicKey,
    ShotKey,
    QuickKey,
    Corner,
    Startup,
    Auto,
    Browse,
    DesktopFolder,
    Limit,
    Storage,
    /// Closes other recorders.
    /// Looks for a new version, then shows it.
    /// Shows the log in its folder.
    /// Opens the page for donations.
    /// Plays a clip of the list.
    Play(usize),
    /// Copies it for Discord.
    ForDiscord(usize),
    /// Asks first, then deletes it for good, not to the Recycle Bin.
    Delete(usize),
    /// Deletes only the Discord copy of a clip.
    DeleteCopy(usize),
    /// Opens it to cut it shorter.
    Trim(usize),
    /// The picture: plays what will be kept.
    TrimPlay,
    /// A bookmark of it: plays from there.
    Flag(usize),
    /// Where the shorter clip starts and stops, and what to do with it.
    TrimStart,
    TrimStop,
    TrimSave,
    TrimBack,
    /// Starts choosing several clips, and what to do with them. Clicking a clip chooses it then.
    Select,
    SelectAll,
    SelectStop,
    DeleteSelected,
    Folder,
    /// Shows only the clips of one game.
    Games,
    Save,
    Cancel,
}

use Item::*;

/// What a control looks like.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Slide,
    Pick,
    Switch,
    Key,
    Path,
}

use Kind::{Key, Path as Place, Pick, Slide, Switch};

/// Every setting: its page, what it looks like, its column and where it starts, in Tab order.
const ITEMS: [(Item, usize, Kind, i32, i32); 31] = [
    (Length, VIDEO, Slide, 0, 190),
    (Storage, VIDEO, Pick, 0, 236),
    (Monitor, VIDEO, Pick, 0, 340),
    (Mouse, VIDEO, Switch, 0, 390),
    (Quality, VIDEO, Pick, 1, 140),
    (Bitrate, VIDEO, Slide, 1, 218),
    (Resolution, VIDEO, Pick, 1, 264),
    (Stretch, VIDEO, Switch, 1, 314),
    (Rate, VIDEO, Pick, 1, 364),
    (Hevc, VIDEO, Switch, 1, 414),
    (PcSound, SOUND, Pick, 0, 140),
    (PcDevice, SOUND, Pick, 0, 190),
    (PcVolume, SOUND, Slide, 0, 268),
    (OwnVolume, SOUND, Slide, 0, 398),
    (Mic, SOUND, Switch, 1, 140),
    (MicDevice, SOUND, Pick, 1, 190),
    (MicVolume, SOUND, Slide, 1, 268),
    (MicFile, SOUND, Switch, 1, 314),
    (SaveKey, HOTKEYS, Key, 0, 140),
    (RecordKey, HOTKEYS, Key, 0, 192),
    (ShotKey, HOTKEYS, Key, 0, 244),
    (DiscordKey, HOTKEYS, Key, 0, 296),
    (QuickKey, HOTKEYS, Key, 1, 140),
    (Corner, HOTKEYS, Pick, 1, 192),
    (OnOffKey, HOTKEYS, Key, 1, 294),
    (MicKey, HOTKEYS, Key, 1, 346),
    (Startup, APP, Switch, 0, 140),
    (Auto, APP, Switch, 0, 190),
    (Browse, APP, Place, 1, 140),
    (DesktopFolder, APP, Switch, 1, 190),
    (Limit, APP, Pick, 1, 240),
];

/// What a setting does, shown when the mouse rests on its name.
fn about(item: Item) -> Option<&'static str> {
    Some(match item {
        Length => "How much of your game is saved when you press the save key. Longer takes more room.",
        Bitrate => "Higher looks sharper, but makes bigger files and takes more room.",
        Quality => "Quick choices for the bit rate above.",
        Monitor => "The monitor that is recorded. Main monitor is the one chosen in Windows.",
        Resolution => "The size of the video. In-game keeps the size your game runs at.",
        Rate => "How smooth the video is, in pictures a second. 60 is good for most games. Higher is heavier for your PC.",
        Stretch => "Stretches the picture over the whole video, so there are no black bars.",
        Hevc => "Files are about a third smaller. Some players and editors can't open them.",
        Mouse => "Shows the mouse in your clips. Turn it off if the mouse disappears in an old game.",
        PcVolume => "How loud the game and other apps are in your clips. What you hear stays the same.",
        Limit => "You get a notice when your clips take up this much. Nothing is deleted by itself.",
        DesktopFolder => "Puts clips made without a game in a folder named Desktop, instead of loose between your game folders.",
        PcSound => "Game only leaves Discord and music out of your clips while a game is open. Off records just your microphone, if that is on. You still hear everything yourself.",
        Mic => "Adds your voice to your clips.",
        PcDevice => "The speakers or headset whose sound is recorded. With Game only, it doesn't matter while a game is open.",
        MicDevice => "The microphone that is recorded.",
        MicVolume => "How loud your voice is in your clips.",
        MicFile => "Also saves your voice and the game as two sound files next to the clip, for editing.",
        OwnVolume => "How loud Afterglow's own sounds are, like the one for a saved replay. They play when you let go.",
        RecordKey => "Records everything from the first press until you press it again.",
        SaveKey => "Saves what just happened, as far back as the replay length.",
        ShotKey => "Saves a picture of your screen as a PNG, in the same folder as your clips. Works while Afterglow is on.",
        QuickKey => "Hold it, move to a bubble and let go. It opens in the top left of your screen, also over games.",
        Corner => "Push the mouse into the top left corner of a monitor, and a small logo peeks out. Pull the mouse away from it to open the menu. Never in games.",
        DiscordKey => "Makes a copy under 20 MB of your newest clip. Paste it in Discord with Ctrl+V.",
        MicKey => "Leaves your voice out of your clips until you press it again. Works while Record my voice is on, on the Sound page.",
        OnOffKey => "Turns Afterglow itself on or off. It only keeps a replay while it is on.",
        Browse => "The folder for your clips. Click it to pick another one.",
        Storage => "RAM is best for most PCs. Drive needs less RAM, but writes to your drive all the time.",
        Startup => "Opens Afterglow with Windows and keeps a replay right away. With the switch below on, it waits for a game first.",
        Auto => "Turns Afterglow on when a game opens, and off when it closes.",
        _ => return None,
    })
}

/// Where everything is in a window of this size.
#[derive(Clone, Copy)]
struct Layout {
    width: i32,
    height: i32,
    /// How far the clips are scrolled down.
    scroll: i32,
    /// Whether there is something to show under the settings: Save and Cancel, or an error.
    footer: bool,
    /// Where the ends of the clip that is being trimmed are, from 0 to 1.
    cut: (f32, f32),
    /// Whether the big words are there, like over the clips.
    sky: bool,
    /// Whether the app is on. There are more buttons then.
    on: bool,
}

impl Layout {
    fn right(self) -> i32 {
        self.width - MARGIN
    }

    /// Where the big words end. They move up with the clips, until only the pages are left.
    fn header(self) -> i32 {
        if self.sky { (SKY_HEIGHT - self.scroll).max(HEADER_HEIGHT) } else { HEADER_HEIGHT }
    }

    /// The end of the space for clips.
    fn bottom(self) -> i32 {
        if self.footer { self.height - FOOTER } else { self.height }
    }

    /// The left and right end of a column of settings.
    fn column(self, n: i32) -> (i32, i32) {
        let middle = self.width / 2;
        if n == 0 { (LEFT, middle - GUTTER) } else { (middle + GUTTER, self.right()) }
    }

    fn area(self, item: Item) -> [i32; 4] {
        let (r, foot) = (self.right(), self.height - FOOTER + 12);
        match item {
            Page(n) => {
                let l = 222 + n as i32 * 82;
                [l, 18, l + 78, 54]
            }
            Minimize | Maximize | Close => {
                let l = self.width - 12 - 36 * [Close, Maximize, Minimize].iter().position(|i| *i == item).map_or(1, |n| n as i32 + 1);
                [l, 18, l + 36, 54]
            }
            SaveNow | RecordNow | Power => {
                let t = 164 - self.scroll;
                let (l, width) = match item {
                    SaveNow => (LEFT, 132),
                    RecordNow => (LEFT + 142, 156),
                    _ if self.on => (LEFT + 308, 104),
                    _ => (LEFT, 132),
                };
                [l, t, l + width, t + 44]
            }
            Save => [r - 124, foot, r, foot + 40],
            Cancel => [r - 224, foot, r - 134, foot + 40],
            SelectAll => [r - 388, foot, r - 278, foot + 40],
            SelectStop => [r - 268, foot, r - 178, foot + 40],
            DeleteSelected => [r - 168, foot, r, foot + 40],
            Folder | Select | Games => {
                let t = CLIPS_TOP - 46 - self.scroll;
                let (from, to) = match item {
                    Folder => (116, 0),
                    Select => (202, 126),
                    _ => (400, 212),
                };
                [r - from, t, r - to, t + 34]
            }
            TrimPlay => self.trim_box(),
            TrimStart | TrimStop | TrimSave | TrimBack => {
                let t = self.trim_box()[3];
                match item {
                    TrimStart => [self.cut_at(self.cut.0) - 14, t + 40, self.cut_at(self.cut.0), t + 68],
                    TrimStop => [self.cut_at(self.cut.1), t + 40, self.cut_at(self.cut.1) + 14, t + 68],
                    TrimSave => [r - 124, t + 80, r, t + 120],
                    _ => [r - 224, t + 80, r - 134, t + 120],
                }
            }
            Play(n) | ForDiscord(n) | Delete(n) | DeleteCopy(n) | Trim(n) => {
                let [l, t, r, b] = self.card(n);
                let icons = b - CAPTION + 10;
                match item {
                    Delete(_) => [r - 26, icons, r, icons + 28],
                    ForDiscord(_) => [r - 54, icons, r - 28, icons + 28],
                    Trim(_) => [r - 82, icons, r - 56, icons + 28],
                    DeleteCopy(_) => [r - 110, icons, r - 84, icons + 28],
                    _ => [l, t, r, b],
                }
            }
            _ => {
                let (.., kind, column, t) = *ITEMS.iter().find(|i| i.0 == item).unwrap();
                let (l, r) = self.column(column);
                match kind {
                    Slide => [l, t, r, t + 28],
                    Pick => [r - 210, t, r, t + 36],
                    Switch => [r - 46, t + 5, r, t + 31],
                    Key => [r - 150, t, r, t + 40],
                    Place => [l + 80, t, r, t + 36],
                }
            }
        }
    }

    /// Where the name of a setting is. Sliders have it above them.
    fn name_area(self, item: Item) -> [i32; 4] {
        let [l, t, r, b] = self.area(item);
        match item {
            // There is a note in between.
            Length => [l, t - 48, r - 90, t - 26],
            Bitrate | MicVolume | PcVolume | OwnVolume => [l, t - 28, r - 90, t - 6],
            _ => [self.column(ITEMS.iter().find(|i| i.0 == item).unwrap().3).0, t, l - 6, b],
        }
    }

    /// The picture of the clip that is being trimmed, in the middle. What is under it needs the rest.
    fn trim_box(self) -> [i32; 4] {
        let (wide, top) = (self.right() - LEFT, HEADER_HEIGHT + 20);
        let height = (wide * 9 / 16).min(self.bottom() - top - 132);
        let side = (wide - height * 16 / 9) / 2;
        [LEFT + side, top, self.right() - side, top + height]
    }

    /// Where a part of the clip is on the line under its picture.
    fn cut_at(self, part: f32) -> i32 {
        let (l, r) = (LEFT + 8, self.right() - 8);
        l + (part * (r - l) as f32) as i32
    }

    fn columns(self) -> i32 {
        ((self.right() - LEFT + GAP) / (CARD + GAP)).max(1)
    }

    fn card_size(self) -> (i32, i32) {
        let width = (self.right() - LEFT + GAP) / self.columns() - GAP;
        (width, width * 9 / 16 + CAPTION)
    }

    /// A clip with its name under it.
    fn card(self, n: usize) -> [i32; 4] {
        let (width, height) = self.card_size();
        let (column, row) = (n as i32 % self.columns(), n as i32 / self.columns());
        let (l, t) = (LEFT + column * (width + GAP), CLIPS_TOP + row * (height + GAP) - self.scroll);
        [l, t, l + width, t + height]
    }

    fn max_scroll(self, clips: usize) -> i32 {
        let rows = (clips as i32 + self.columns() - 1) / self.columns();
        (CLIPS_TOP + rows * (self.card_size().1 + GAP) - self.bottom()).max(0)
    }

    /// Where the middle of a slider's knob can be: left and right end.
    fn track(self, item: Item) -> (i32, i32) {
        let [l, _, r, _] = self.area(item);
        (l + 10, r - 10)
    }
}

/// The settings being edited.
#[derive(Clone, PartialEq, Debug)]
struct Draft {
    config: Config,
    /// Ids and names, looked up when the page is opened.
    microphones: Vec<(String, String)>,
    outputs: Vec<(String, String)>,
    monitors: Vec<(String, String)>,
    /// The monitors without the main one.
    others: Vec<(String, String)>,
}

impl Draft {
    fn new(config: &Config) -> Self {
        Draft { config: config.clone(), microphones: Vec::new(), outputs: Vec::new(), monitors: Vec::new(), others: Vec::new() }
    }

    /// What a list has to choose from, as ids and names, and the id it is now. The one chosen in Windows has no id.
    fn choices(&self, item: Item) -> (Vec<(String, String)>, String) {
        let c = &self.config;
        // Their names are their ids.
        let named = |names: Vec<String>| (names.into_iter().map(|n| (n.clone(), n)).collect(), self.label(item));
        let (first, list, current) = match item {
            Quality => return named(QUALITIES.map(|q| q.1.into()).into()),
            Resolution => return named(sizes(screens::size(&c.monitor)).into_iter().map(size_name).collect()),
            Storage => return named(STORAGES.map(String::from).into()),
            PcSound => return named(PC_SOUNDS.map(String::from).into()),
            Rate => return (RATES.map(|n| (n.to_string(), format!("{n} FPS"))).into(), c.fps.to_string()),
            Limit => return (LIMITS.map(|n| (n.to_string(), limit_name(n))).into(), c.clips_limit.to_string()),
            Corner => return (self.corners(), c.corner.clone()),
            Monitor => ("Main monitor", &self.monitors, &c.monitor),
            PcDevice => ("Windows default", &self.outputs, &c.output_device),
            _ => ("Windows default", &self.microphones, &c.mic_device),
        };
        let mut all = vec![(String::new(), first.to_string())];
        all.extend(list.iter().cloned());
        (all, current.clone())
    }

    fn choose(&mut self, item: Item, id: &str) {
        match item {
            Rate => self.config.fps = id.parse().unwrap_or(self.config.fps),
            Limit => self.config.clips_limit = id.parse().unwrap_or(self.config.clips_limit),
            Quality => self.config.bitrate_mbps = QUALITIES.iter().find(|q| q.1 == id).map_or(self.config.bitrate_mbps, |q| q.0),
            Resolution => {
                let all = sizes(screens::size(&self.config.monitor));
                self.config.video_size = all.into_iter().find(|s| size_name(*s) == id).unwrap_or(self.config.video_size);
            }
            Storage => self.config.drive = id == STORAGES[1],
            PcSound => (self.config.pc_sound, self.config.game_only) = (id != PC_SOUNDS[2], id == PC_SOUNDS[1]),
            Monitor => self.config.monitor = id.into(),
            Corner => self.config.corner = id.into(),
            PcDevice => self.config.output_device = id.into(),
            _ => self.config.mic_device = id.into(),
        }
    }

    /// Where the quick menu can peek out. The main monitor is there without its name.
    fn corners(&self) -> Vec<(String, String)> {
        let names = ["Never", "Every monitor", "Main monitor"];
        let mut all: Vec<_> = config::CORNERS.iter().zip(names).map(|(id, name)| (id.to_string(), name.to_string())).collect();
        all.extend(self.others.iter().cloned());
        all
    }

    /// Moves a value one step, for the arrow keys.
    fn step(&mut self, item: Item, up: bool) {
        let corners = if item == Corner { self.corners() } else { Vec::new() };
        let c = &mut self.config;
        let nudge = |value: u32, by: u32| if up { value + by } else { value.saturating_sub(by) };
        match item {
            Length => {
                c.replay_seconds = nudge(c.replay_seconds, 5).clamp(*config::SECONDS.start(), *config::SECONDS.end())
            }
            Bitrate => c.bitrate_mbps = nudge(c.bitrate_mbps, 1).clamp(*BITRATES.start(), *BITRATES.end()),
            Quality => c.bitrate_mbps = next(&QUALITIES.map(|q| q.0), c.bitrate_mbps, up),
            Rate => c.fps = next(&RATES, c.fps, up),
            Limit => c.clips_limit = next(&LIMITS, c.clips_limit, up),
            Resolution => c.video_size = next(&sizes(screens::size(&c.monitor)), c.video_size, up),
            // The game's own size has nothing to stretch.
            Stretch if c.video_size.is_some() => c.stretch = !c.stretch,
            Hevc => c.hevc = !c.hevc,
            Mouse => c.mouse = !c.mouse,
            Corner => {
                let at = corners.iter().position(|m| m.0 == c.corner).unwrap_or(0);
                c.corner = corners[if up { (at + 1).min(corners.len() - 1) } else { at.saturating_sub(1) }].0.clone();
            }
            DesktopFolder => c.desktop_folder = !c.desktop_folder,
            Storage => c.drive = up,
            PcSound => {
                let at = next(&[0, 1, 2], pc_sound(c), up);
                (c.pc_sound, c.game_only) = (at < 2, at == 1);
            }
            Mic => c.mic = !c.mic,
            MicFile if c.mic => c.mic_file = !c.mic_file,
            OwnVolume => {
                c.own_volume = nudge(c.own_volume, 5).clamp(*config::OWN_VOLUMES.start(), *config::OWN_VOLUMES.end())
            }
            Startup => (c.autostart, c.autostart_on) = (!c.autostart, !c.auto_on_off),
            PcVolume if c.pc_sound => {
                c.pc_volume = nudge(c.pc_volume, 5).clamp(*config::PC_VOLUMES.start(), *config::PC_VOLUMES.end())
            }
            // A game turns it on, so it does not have to be on from the start.
            Auto => (c.auto_on_off, c.autostart_on) = (!c.auto_on_off, c.auto_on_off),
            PcDevice if c.pc_sound => c.output_device = next_device(&self.outputs, &c.output_device, up),
            MicDevice if c.mic => c.mic_device = next_device(&self.microphones, &c.mic_device, up),
            Monitor => c.monitor = next_device(&self.monitors, &c.monitor, up),
            MicVolume if c.mic => {
                c.mic_volume = nudge(c.mic_volume, 5).clamp(*config::MIC_VOLUMES.start(), *config::MIC_VOLUMES.end())
            }
            _ => {}
        }
    }

    /// Sets a slider from a mouse position.
    fn slide(&mut self, item: Item, x: i32, (left, right): (i32, i32)) {
        let part = ((x - left) as f32 / (right - left) as f32).clamp(0.0, 1.0);
        let value = |r: std::ops::RangeInclusive<u32>| (*r.start() as f32 + part * (r.end() - r.start()) as f32).round() as u32;
        match item {
            Length => self.config.replay_seconds = value(config::SECONDS).next_multiple_of(5).min(*config::SECONDS.end()),
            Bitrate => self.config.bitrate_mbps = value(BITRATES),
            MicVolume if self.config.mic => self.config.mic_volume = value(config::MIC_VOLUMES) / 5 * 5,
            PcVolume if self.config.pc_sound => self.config.pc_volume = value(config::PC_VOLUMES) / 5 * 5,
            OwnVolume => self.config.own_volume = value(config::OWN_VOLUMES) / 5 * 5,
            _ => {}
        }
    }

    /// Where the slider knob is, from 0 to 1.
    fn part(&self, item: Item) -> f32 {
        let (value, range) = match item {
            Length => (self.config.replay_seconds, config::SECONDS),
            MicVolume => (self.config.mic_volume, config::MIC_VOLUMES),
            PcVolume => (self.config.pc_volume, config::PC_VOLUMES),
            OwnVolume => (self.config.own_volume, config::OWN_VOLUMES),
            _ => (self.config.bitrate_mbps, BITRATES),
        };
        (value - range.start()) as f32 / (range.end() - range.start()) as f32
    }

    fn label(&self, item: Item) -> String {
        let c = &self.config;
        match item {
            Length => format!("{}:{:02}", c.replay_seconds / 60, c.replay_seconds % 60),
            Bitrate => format!("{} Mbps", c.bitrate_mbps),
            PcDevice if c.output_device.is_empty() => "Windows default".into(),
            PcDevice => device_name(&self.outputs, &c.output_device),
            MicDevice if c.mic_device.is_empty() => "Windows default".into(),
            MicDevice => device_name(&self.microphones, &c.mic_device),
            Monitor if c.monitor.is_empty() => "Main monitor".into(),
            Monitor => device_name(&self.monitors, &c.monitor),
            Corner => device_name(&self.corners(), &c.corner),
            MicVolume => format!("{}%", c.mic_volume),
            PcVolume => format!("{}%", c.pc_volume),
            OwnVolume if c.own_volume == 0 => "Off".into(),
            OwnVolume => format!("{}%", c.own_volume),
            Quality => {
                QUALITIES.iter().find(|q| q.0 == c.bitrate_mbps).map_or("Custom", |q| q.1).into()
            }
            Rate => format!("{} FPS", c.fps),
            Limit => limit_name(c.clips_limit),
            PcSound => PC_SOUNDS[pc_sound(c)].into(),
            Storage => STORAGES[c.drive as usize].into(),
            Resolution => size_name(c.video_size),
            SaveKey => c.save_key.text.clone(),
            RecordKey => c.record_key.text.clone(),
            OnOffKey => c.on_off_key.text.clone(),
            DiscordKey => c.discord_key.text.clone(),
            MicKey => c.mic_key.text.clone(),
            ShotKey => c.shot_key.text.clone(),
            QuickKey => c.quick_key.text.clone(),
            _ => String::new(),
        }
    }
}

/// The id of the next device in the list. The first choice, without an id, is the one chosen in Windows.
fn next_device(list: &[(String, String)], current: &str, up: bool) -> String {
    let at = list.iter().position(|d| d.0 == current).map_or(0, |n| n + 1);
    let at = if up { (at + 1).min(list.len()) } else { at.saturating_sub(1) };
    if at == 0 { String::new() } else { list[at - 1].0.clone() }
}

fn device_name(list: &[(String, String)], id: &str) -> String {
    list.iter().find(|d| d.0 == id).map_or("Not plugged in", |d| &d.1).into()
}

/// Which of the choices for the sound of the PC is set.
fn pc_sound(c: &Config) -> usize {
    if !c.pc_sound { 2 } else { c.game_only as usize }
}

/// Splits "VALORANT 2026-12-28 08-36-38" into the game and a friendly time. None for a renamed clip.
fn name_and_time(name: &str, today: (i32, i32, i32)) -> Option<(&str, String)> {
    if let Some((name, _)) = name.split_once(trim::MARK) {
        // Only the day, because there is no room for more.
        return name_and_time(name, today).map(|(game, time)| (game, format!("Trimmed  {}", time.split([',']).next().unwrap().split("  ").next().unwrap())));
    }
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mut parts = name.rsplitn(3, ' ');
    let (time, date, game) = (parts.next()?, parts.next()?, parts.next()?);
    let numbers = |s: &str| s.split('-').map(|n| n.parse::<i32>().ok()).collect::<Option<Vec<_>>>();
    let [year, month, day] = numbers(date)?[..] else { return None };
    let [hour, minute, _] = numbers(time)?[..] else { return None };
    let name = MONTHS.get(usize::try_from(month - 1).ok()?)?;
    let day = match days(today) - days((year, month, day)) {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ if year == today.0 => format!("{name} {day}"),
        _ => format!("{name} {day}, {year}"),
    };
    Some((game, format!("{day}  {hour:02}:{minute:02}")))
}

/// The game of a clip has a folder of its own in the folder for clips.
fn game_of(clip: &Path, folder: &Path) -> Option<String> {
    let game = clip.strip_prefix(folder).ok()?.parent()?.to_string_lossy().into_owned();
    (!game.is_empty()).then_some(game)
}

/// The size of a file, counted like Windows does in its folders.
fn limit_name(gb: u32) -> String {
    if gb == 0 { "Never".into() } else { format!("{gb} GB") }
}

pub fn file_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1048576.0;
    if mb >= 1000.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{} MB", mb.ceil()) }
}

/// Counts days, so two dates can be compared.
fn days((year, month, day): (i32, i32, i32)) -> i32 {
    // Years start in March here, so a leap day is the last one.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day
}

/// The usual sizes, and for a very wide screen also its own shape at two of them.
fn sizes((width, height): (u32, u32)) -> Vec<Option<(u32, u32)>> {
    let mut all = SIZES.to_vec();
    if width > height * 2 {
        let wide = [1080, 1440].map(|h| (width * h / height & !1, h));
        all.extend(wide.into_iter().filter(|s| s.0 <= 4096).map(Some));
        all.sort();
    }
    all
}

fn size_name(size: Option<(u32, u32)>) -> String {
    match size {
        None => "In-game".into(),
        Some((3840, 2160)) => "4K".into(),
        size @ Some((_, h)) if SIZES.contains(&size) => format!("{h}p"),
        Some((w, h)) if w > h * 2 => format!("{h}p wide"),
        Some((w, h)) => format!("{w} x {h}"),
    }
}

/// The nearest listed value above or below. Stays put at the ends.
fn next<T: PartialOrd + Copy>(list: &[T], current: T, up: bool) -> T {
    let found = if up { list.iter().find(|v| **v > current) } else { list.iter().rev().find(|v| **v < current) };
    found.copied().unwrap_or(current)
}

/// A picture of a clip, freed when it is no longer near the visible ones.
pub struct Picture(pub HBITMAP);

// A bitmap can be used from any thread, one at a time.
unsafe impl Send for Picture {}

impl Drop for Picture {
    fn drop(&mut self) {
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

/// Clips with their pictures. None is one that is still being made.
type Pictures = Arc<Mutex<Vec<(PathBuf, Option<Picture>)>>>;

/// Windows makes the picture, the same one as in its folders.
fn picture(clip: &Path, dpi: i32) -> Result<Picture> {
    let size = SIZE { cx: PICTURE.0 * dpi / 96, cy: PICTURE.1 * dpi / 96 };
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(clip), None)?;
        item.GetImage(size, SIIGBF_THUMBNAILONLY).map(Picture)
    }
}

/// A moment in a clip, like 1:05.2.
fn moment(time: i64) -> String {
    let tenths = time / 1_000_000;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

/// A length of time in words, like in "your last minute".
fn spoken(seconds: u32) -> String {
    match (seconds / 60, seconds % 60) {
        (1, 0) => "minute".into(),
        (m, 0) => format!("{m} minutes"),
        (0, s) => format!("{s} seconds"),
        (m, s) => format!("{m}:{s:02}"),
    }
}

/// The scale, or a smaller one when the window would not fit on the screen.
fn fitting(dpi: i32, desk: &RECT) -> i32 {
    dpi.min((desk.bottom - desk.top) * 96 / MIN.1).min((desk.right - desk.left) * 96 / MIN.0)
}

fn make_fonts(dpi: i32) -> [HFONT; 6] {
    const TITLES: &str = "Segoe UI Variable Display";
    [(19, 700, TITLES), (14, 400, "Segoe UI"), (12, 400, "Segoe UI"), (31, 900, "Segoe UI Black"), (16, 400, "Segoe MDL2 Assets"), (14, 600, "Segoe UI")].map(|(size, weight, face)| {
        let mut f = LOGFONTW { lfHeight: -size * dpi / 96, lfWeight: weight, ..Default::default() };
        // ClearType gives thin icons coloured edges.
        f.lfQuality = if face == "Segoe MDL2 Assets" { ANTIALIASED_QUALITY } else { CLEARTYPE_QUALITY };
        for (to, from) in f.lfFaceName.iter_mut().zip(face.encode_utf16()) {
            *to = from;
        }
        unsafe { CreateFontIndirectW(&f) }
    })
}

struct Form {
    window: HWND,
    /// The scale of the monitor it is on.
    dpi: Cell<i32>,
    /// The size in pixels.
    size: Cell<(i32, i32)>,
    scroll: Cell<i32>,
    /// What the mouse is on.
    hover: Cell<Option<Item>>,
    /// The setting whose name the mouse is on, and whether it has been there long enough to explain it.
    resting: Cell<(Option<Item>, bool)>,
    gdi_plus: usize,
    fonts: Cell<[HFONT; 6]>,
    field: RefCell<Field>,
    /// When the background moved last, while it does.
    moved: Cell<Option<Instant>>,
    /// Where a test says that the mouse is.
    pointer: Cell<Option<(i32, i32)>>,
    /// Pictures of clips in the size they are shown in, by the bitmap they were made from.
    small: RefCell<Vec<(isize, [i32; 2], Picture)>>,
    /// The page that is open.
    page: Cell<usize>,
    file: PathBuf,
    /// What is saved now.
    original: RefCell<Config>,
    draft: RefCell<Draft>,
    /// Shown in red at the bottom.
    error: RefCell<String>,
    focus: Cell<Option<Item>>,
    /// The focus outline shows only for people using the keyboard.
    keyboard: Cell<bool>,
    dragging: Cell<Option<Item>>,
    /// The hotkey box waiting for a key press.
    listening: Cell<Option<Item>>,
    /// The newest clips, looked up when their page is opened.
    clips: RefCell<Vec<PathBuf>>,
    pictures: Pictures,
    /// The clip that is being cut shorter.
    trim: RefCell<Option<Trimmer>>,
    /// How far beside the end of the clip the mouse took it.
    grab: Cell<i32>,
    /// The clip whose delete button was clicked once.
    deleting: Cell<Option<usize>>,
    /// The clips that are chosen, while several are.
    chosen: RefCell<Option<Vec<PathBuf>>>,
    /// Delete was pressed once for them.
    sure: Cell<bool>,
    /// How big every clip is, in bytes.
    clip_sizes: RefCell<Vec<u64>>,
    /// How many bytes all clips take.
    total: Cell<u64>,
    /// The games that have clips, and the one whose clips are shown. Empty for all of them.
    games: RefCell<Vec<String>>,
    game: RefCell<String>,
    /// Whether the recorded monitor shows HDR.
    hdr: Cell<bool>,
    /// Which clips have a Discord copy.
    copies: RefCell<Vec<bool>>,
    /// How many bookmarks every clip has.
    marks: RefCell<Vec<usize>>,
    /// Changed by the thread that downloads, with what went wrong.
    on_active: Box<dyn Fn(bool)>,
    on_done: Box<dyn Fn(bool)>,
}

thread_local! {
    // Shared out as Rc, because the folder picker delivers more messages to this window while open.
    static FORM: RefCell<Option<Rc<Form>>> = const { RefCell::new(None) };
    /// Where the window opens next, instead of in the middle.
    pub static PLACE: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

fn form() -> Option<Rc<Form>> {
    FORM.with_borrow(|f| f.clone())
}

/// Shows the window. `on_active` tells whether the user is in it, and `on_done` is called with
/// true when new settings were saved, and with false when the window closed.
pub fn open(
    file: &Path,
    config: &Config,
    on_active: impl Fn(bool) + 'static,
    on_done: impl Fn(bool) + 'static,
) -> Result<()> {
    if let Some(f) = form() {
        unsafe {
            if IsIconic(f.window).as_bool() {
                let _ = ShowWindow(f.window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(f.window);
        }
        return Ok(());
    }
    unsafe {
        // Shrinks to fit between the taskbar and the top of a small laptop screen.
        let mut desk = RECT::default();
        let flags = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut desk as *mut _ as _), flags)?;
        let dpi = fitting(screens::dpi(screens::main()), &desk);
        // From the file, because the size may have changed since the app read it.
        let size = config::load(file, false).map_or((WIDTH as u32, HEIGHT as u32), |c| c.window_size);
        let width = (size.0.min(9999) as i32 * dpi / 96).clamp(MIN.0 * dpi / 96, desk.right - desk.left);
        let height = (size.1.min(9999) as i32 * dpi / 96).clamp(MIN.1 * dpi / 96, desk.bottom - desk.top);
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        // Fails harmlessly when it is already registered.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: instance,
            hIcon: LoadIconW(Some(instance), windows::core::PCWSTR(1 as _))?,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("AfterglowSettings"),
            ..Default::default()
        });
        let window = CreateWindowExW(
            WS_EX_APPWINDOW,
            w!("AfterglowSettings"),
            w!("Afterglow"),
            // Windows only resizes a window with a thick frame. WM_NCCALCSIZE hides the frame.
            WS_POPUP | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
            (desk.left + desk.right - width) / 2,
            (desk.top + desk.bottom - height) / 2,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?;
        crate::glass::round(window);

        let mut gdi_plus = 0;
        let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        GdiplusStartup(&mut gdi_plus, &input, std::ptr::null_mut());

        FORM.set(Some(Rc::new(Form {
            window,
            dpi: Cell::new(dpi),
            size: Cell::new((width, height)),
            scroll: Cell::new(0),
            hover: Cell::new(None),
            resting: Cell::default(),
            gdi_plus,
            fonts: Cell::new(make_fonts(dpi)),
            field: RefCell::default(),
            moved: Cell::default(),
            pointer: Cell::default(),
            small: RefCell::default(),
            page: Cell::new(CLIPS),
            file: file.into(),
            original: RefCell::new(config.clone()),
            draft: RefCell::new(Draft::new(config)),
            error: RefCell::default(),
            focus: Cell::new(None),
            keyboard: Cell::new(false),
            dragging: Cell::new(None),
            listening: Cell::new(None),
            clips: RefCell::default(),
            pictures: Pictures::default(),
            trim: RefCell::default(),
            grab: Cell::new(0),
            deleting: Cell::new(None),
            chosen: RefCell::default(),
            sure: Cell::new(false),
            clip_sizes: RefCell::default(),
            total: Cell::default(),
            games: RefCell::default(),
            game: RefCell::default(),
            hdr: Cell::default(),
            copies: RefCell::new(Vec::new()),
            marks: RefCell::default(),
            on_active: Box::new(on_active),
            on_done: Box::new(on_done),
        })));
        if let Some(f) = form() {
            f.look_for_monitors();
            f.look_for_clips();
        }
        // Where it was before the app was turned on or off in it.
        if let Some((x, y)) = PLACE.take() {
            let _ = SetWindowPos(window, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        if let Some((x, y)) = crate::testing() {
            let _ = SetWindowPos(window, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            return Ok(());
        }
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
    }
    Ok(())
}

/// Draws the window again, because the app started or stopped recording.
pub fn refresh() {
    if let Some(f) = form() {
        f.redraw();
    }
}

/// Shows a clip that was just saved.
pub fn look_again() {
    if let Some(f) = form() {
        let _ = unsafe { PostMessageW(Some(f.window), WM_TRIMMED, WPARAM(0), LPARAM(0)) };
    }
}

/// Closes the window before the app is turned on or off. Returns where it was when the user is in it, to open it there again.
pub fn put_away() -> Option<(i32, i32)> {
    let f = form()?;
    let used = is_active() || crate::testing().is_some();
    let mut at = RECT::default();
    let found = unsafe { GetWindowRect(f.window, &mut at) }.is_ok();
    f.close();
    (used && found).then_some((at.left, at.top))
}

/// Whether the user is in the settings.
pub fn is_active() -> bool {
    form().is_some_and(|f| f.window == unsafe { GetForegroundWindow() })
}

fn color(rgb: u32) -> COLORREF {
    COLORREF((rgb & 0xFF) << 16 | rgb & 0xFF00 | rgb >> 16)
}

const CENTER: DRAW_TEXT_FORMAT = DRAW_TEXT_FORMAT(DT_CENTER.0 | DT_VCENTER.0 | DT_SINGLELINE.0);

/// What a button looks like.
#[derive(Clone, Copy)]
enum Look {
    Main,
    Quiet,
    /// Can't be clicked now.
    Resting,
    Outline,
    Danger,
}

/// Draws one frame of the window.
struct Painter<'a> {
    form: &'a Form,
    at: Layout,
    dc: HDC,
    graphics: *mut GpGraphics,
    /// The picture that is drawn on, and the part of it that is drawn now.
    pixels: *mut u32,
    area: [i32; 4],
}

impl Painter<'_> {
    fn px(&self, n: i32) -> i32 {
        n * self.form.dpi.get() / 96
    }

    fn fill(&self, [l, t, r, b]: [i32; 4], rgb: u32) {
        let rect = RECT { left: self.px(l), top: self.px(t), right: self.px(r), bottom: self.px(b) };
        unsafe {
            let brush = CreateSolidBrush(color(rgb));
            FillRect(self.dc, &rect, brush);
            let _ = DeleteObject(brush.into());
        }
    }

    /// The outline of a box with round corners.
    fn round_path(&self, [l, t, r, b]: [i32; 4], radius: i32) -> *mut GpPath {
        let [l, t, r, b] = [l, t, r, b].map(|n| self.px(n) as f32);
        let d = (self.px(radius) * 2) as f32;
        let mut path = std::ptr::null_mut();
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut path);
            for (x, y, start) in [(l, t, 180.0), (r - d, t, 270.0), (r - d, b - d, 0.0), (l, b - d, 90.0)] {
                GdipAddPathArc(path, x, y, d, d, start, 90.0);
            }
            GdipClosePathFigure(path);
        }
        path
    }

    /// A box with round corners, filled or as an outline.
    fn round(&self, area: [i32; 4], radius: i32, rgb: u32, filled: bool) {
        let path = self.round_path(area, radius);
        unsafe {
            if filled {
                self.fill_path(path, 0xFF000000 | rgb);
            } else {
                let mut pen = std::ptr::null_mut();
                GdipCreatePen1(0xFF000000 | rgb, 1.6 * self.form.dpi.get() as f32 / 96.0, UnitPixel, &mut pen);
                GdipDrawPath(self.graphics, pen, path);
                GdipDeletePen(pen);
            }
            GdipDeletePath(path);
        }
    }

    unsafe fn fill_path(&self, path: *mut GpPath, argb: u32) {
        unsafe {
            let mut brush = std::ptr::null_mut();
            GdipCreateSolidFill(argb, &mut brush);
            GdipFillPath(self.graphics, brush as _, path);
            GdipDeleteBrush(brush as _);
        }
    }

    /// A box that lets what is under it through. The color starts with how solid it is.
    fn veil(&self, area: [i32; 4], radius: i32, argb: u32) {
        let path = self.round_path(area, radius);
        unsafe {
            self.fill_path(path, argb);
            GdipDeletePath(path);
        }
    }

    fn button(&self, item: Item, text: &str, look: Look) {
        let area = self.at.area(item);
        let hover = self.hover(item);
        let (back, rgb) = match look {
            Look::Main => (if hover { 0xC8C8C8 } else { WHITE }, INK),
            Look::Danger => (if hover { 0xFF6E63 } else { ERROR }, INK),
            Look::Quiet => (if hover { RAISED } else { PANEL }, TEXT),
            Look::Outline => if hover { (WHITE, INK) } else { (BACK, WHITE) },
            Look::Resting => (PANEL, DIM),
        };
        self.round(area, ROUND, back, true);
        if matches!(look, Look::Outline) && !hover {
            self.round(area, ROUND, WHITE, false);
        }
        self.text(text, area, BOLD, rgb, CENTER);
    }

    fn text(&self, text: &str, [l, t, r, b]: [i32; 4], font: usize, rgb: u32, format: DRAW_TEXT_FORMAT) {
        let mut rect = RECT { left: self.px(l), top: self.px(t), right: self.px(r), bottom: self.px(b) };
        let mut text: Vec<u16> = text.encode_utf16().collect();
        // Only a part of the window may be drawn again.
        if text.is_empty() || !unsafe { RectVisible(self.dc, &rect) }.as_bool() {
            return;
        }
        unsafe {
            SelectObject(self.dc, self.form.fonts.get()[font].into());
            SetTextColor(self.dc, color(rgb));
            DrawTextW(self.dc, &mut text, &mut rect, format | DT_NOPREFIX);
        }
    }

    /// Smooth filled circle.
    fn circle(&self, x: i32, y: i32, radius: i32, rgb: u32) {
        let (x, y, r) = (self.px(x) as f32, self.px(y) as f32, self.px(radius) as f32);
        unsafe {
            let mut brush = std::ptr::null_mut();
            GdipCreateSolidFill(0xFF000000 | rgb, &mut brush);
            GdipFillEllipse(self.graphics, brush as _, x - r, y - r, r * 2.0, r * 2.0);
            GdipDeleteBrush(brush as _);
        }
    }

    /// Smooth connected lines.
    fn lines(&self, points: &[(i32, i32)], rgb: u32) {
        unsafe {
            let mut pen = std::ptr::null_mut();
            GdipCreatePen1(0xFF000000 | rgb, 1.6 * self.form.dpi.get() as f32 / 96.0, UnitPixel, &mut pen);
            for p in points.windows(2) {
                let [a, b] = [p[0], p[1]].map(|(x, y)| (self.px(x) as f32, self.px(y) as f32));
                GdipDrawLine(self.graphics, pen, a.0, a.1, b.0, b.1);
            }
            GdipDeletePen(pen);
        }
    }

    /// The lines behind everything. At rest those over the clips show the logo, as bright as the app is awake.
    fn background(&self) {
        let (width, height) = self.form.size.get();
        let dpi = self.form.dpi.get();
        let mut field = self.form.field.borrow_mut();
        field.resize((width * 96 / dpi + 1) as f32, (height * 96 / dpi + 1) as f32);
        let _ = unsafe { GdiFlush() };
        // The bitmap has this size, and nothing else draws on it now.
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.pixels, width as usize * height as usize) };
        let top = if self.at.sky { self.at.header() as f32 } else { 0.0 };
        let (x, y) = ((self.at.right() - 92) as f32, (150 - self.at.scroll) as f32);
        let awake = match () {
            _ if !self.at.on => 62.0,
            _ if crate::ROLLING.load(Ordering::Relaxed) => 255.0,
            _ => 200.0,
        };
        field.draw(pixels, width as usize, self.area, dpi as f32 / 96.0, |h, v, glow| {
            let rest = if v < top && v > HEADER_HEIGHT as f32 - 12.0 { field::logo(h - x, v - y, 84.0) * awake } else { 0.0 };
            // Not too bright behind text.
            let most = if v < top { 112.0 + 143.0 * ((h - 560.0) / 120.0).clamp(0.0, 1.0) } else { 104.0 };
            let rest = rest.max(27.0);
            rest + (most.max(rest) - rest) * glow
        });
    }

    /// The logo, the name and the pages.
    fn header(&self) {
        const LOGO: i32 = 28;
        if let Ok(icon) = crate::load_icon(5, self.px(LOGO)) {
            unsafe {
                let _ = DrawIconEx(self.dc, self.px(LEFT - 4), self.px((HEADER_HEIGHT - LOGO) / 2), icon, self.px(LOGO), self.px(LOGO), 0, None, DI_NORMAL);
                let _ = DestroyIcon(icon);
            }
        }
        self.text("AFTERGLOW", [LEFT + LOGO + 6, 0, 218, HEADER_HEIGHT - 1], TITLE, WHITE, DT_VCENTER | DT_SINGLELINE);
        for (n, (name, _)) in PAGES.iter().enumerate() {
            let area = self.at.area(Page(n));
            let open = self.form.page.get() == n;
            if open {
                self.round(area, ROUND, WHITE, true);
            }
            self.text(name, area, BOLD, if open { INK } else if self.hover(Page(n)) { WHITE } else { 0xB0B0B0 }, CENTER);
        }
        for item in [Minimize, Maximize, Close] {
            let area @ [l, t, ..] = self.at.area(item);
            if self.hover(item) {
                self.round(area, ROUND, RAISED, true);
            }
            let (x, y) = (l + 13, t + 13);
            match item {
                Minimize => self.lines(&[(x, y + 5), (x + 10, y + 5)], WHITE),
                Maximize if unsafe { IsZoomed(self.form.window) }.as_bool() => {
                    self.round([x, y + 3, x + 7, y + 10], 2, WHITE, false);
                    self.lines(&[(x + 3, y), (x + 10, y), (x + 10, y + 7)], WHITE);
                }
                Maximize => self.round([x, y, x + 10, y + 10], 2, WHITE, false),
                _ => {
                    self.lines(&[(x, y), (x + 10, y + 10)], WHITE);
                    self.lines(&[(x + 10, y), (x, y + 10)], WHITE);
                }
            }
        }
    }

    /// What the app is doing, in big words, and the buttons for it.
    fn hero(&self) {
        let config = self.form.original.borrow();
        let recording = crate::ROLLING.load(Ordering::Relaxed);
        let (title, more) = match () {
            _ if !self.at.on => ("Off".into(), format!("Turn it on to catch your last {}.", spoken(config.replay_seconds))),
            _ if recording => ("Recording".into(), format!("Stop it here or with {}.", config.record_key.text)),
            _ => (format!("Your last {}", spoken(config.replay_seconds)), format!("Always ready. {} saves it, in any game.", config.save_key.text)),
        };
        let line = DT_VCENTER | DT_SINGLELINE;
        // What moved up under the pages is gone.
        let shown = |top: i32| top - self.at.scroll >= HEADER_HEIGHT - 4;
        let at = |t: i32, b: i32| [LEFT, t - self.at.scroll, self.at.right(), b - self.at.scroll];
        if shown(82) {
            self.text(&title.to_uppercase(), at(82, 126), HEADING, WHITE, line);
        }
        if shown(126) {
            self.text(&more, at(126, 148), PLAIN, TEXT, line);
        }
        if !shown(164) {
            return;
        }
        if self.at.on {
            self.button(SaveNow, "Save clip", Look::Main);
            self.button(RecordNow, if recording { "Stop recording" } else { "Record" }, Look::Outline);
            self.button(Power, "Turn off", Look::Outline);
        } else {
            self.button(Power, "Turn on", Look::Main);
        }
    }

    fn hover(&self, item: Item) -> bool {
        self.form.hover.get() == Some(item)
    }

    fn name(&self, item: Item, name: &str, rgb: u32) {
        self.text(name, self.at.name_area(item), PLAIN, rgb, DT_VCENTER | DT_SINGLELINE);
    }

    /// A name and value with a slider under them, and maybe a small note with its color in between.
    fn slider(&self, item: Item, name: &str, draft: &Draft, note: Option<(&str, u32)>) {
        let [l, t, r, b] = self.at.area(item);
        let usable = match item {
            MicVolume => draft.config.mic,
            PcVolume => draft.config.pc_sound,
            _ => true,
        };
        let (rgb, knob_rgb) = if usable { (TEXT, WHITE) } else { (DIM, DIM) };
        let name_area @ [_, top, ..] = self.at.name_area(item);
        self.text(name, name_area, PLAIN, rgb, DT_LEFT);
        self.text(&draft.label(item), [r - 90, top - 4, r, top + 24], if item == Length { TITLE } else { BOLD }, if usable { WHITE } else { DIM }, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        if let Some((note, rgb)) = note {
            self.text(note, [l, top + 22, r, top + 40], SMALL, rgb, DT_SINGLELINE | DT_END_ELLIPSIS);
        }
        let y = (t + b) / 2;
        let (left, right) = self.at.track(item);
        let knob = left + (draft.part(item) * (right - left) as f32) as i32;
        self.fill([l, y - 1, r, y + 1], if usable { 0x4A4A4A } else { TRACK });
        if usable {
            self.fill([l, y - 1, knob, y + 1], WHITE);
        }
        let held = usable && (self.hover(item) || self.form.dragging.get() == Some(item));
        let high = if held { 12 } else { 9 };
        self.fill([knob - 3, y - high, knob + 3, y + high], knob_rgb);
    }

    /// Opens a list of choices.
    fn dropdown(&self, item: Item, name: &str, usable: bool, draft: &Draft) {
        self.name(item, name, if usable { TEXT } else { DIM });
        self.dropdown_value(item, &draft.label(item), usable);
    }

    fn dropdown_value(&self, item: Item, value: &str, usable: bool) {
        let area @ [l, t, r, b] = self.at.area(item);
        let over = usable && self.hover(item);
        self.round(area, ROUND, if over { RAISED } else { PANEL }, true);
        self.text(value, [l + INSET, t, r - 30, b - 1], PLAIN, if usable { TEXT } else { DIM }, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        let y = (t + b) / 2;
        self.lines(&[(r - 22, y - 2), (r - 17, y + 3), (r - 12, y - 2)], if !usable { TRACK } else if over { WHITE } else { DIM });
    }

    fn switch(&self, item: Item, name: &str, usable: bool, on: bool) {
        let [l, t, r, b] = self.at.area(item);
        self.name(item, name, if usable { TEXT } else { DIM });
        self.round([l, t, r, b], ROUND, if on { WHITE } else if usable && self.hover(item) { RAISED } else { PANEL }, true);
        let x = if on { r - 22 } else { l + 4 };
        self.round([x, t + 4, x + 18, b - 4], 1, if !usable { TRACK } else if on { INK } else { DIM }, true);
    }

    /// A folder, or a button with a hotkey or what it does.
    fn link(&self, item: Item, name: &str, value: &str) {
        self.name(item, name, TEXT);
        let listening = self.form.listening.get() == Some(item);
        let is_key = matches!(item, SaveKey | RecordKey | OnOffKey | DiscordKey | MicKey | ShotKey | QuickKey);
        let (value, rgb) = match () {
            _ if listening => ("Press the new keys", DIM),
            // People thought that the keys were fixed.
            _ if is_key && self.hover(item) => ("Click to change", WHITE),
            _ => (value, TEXT),
        };
        let area @ [l, t, r, b] = self.at.area(item);
        if item == Browse {
            self.round(area, ROUND, if self.hover(item) { RAISED } else { PANEL }, true);
            self.text(value, [l + INSET, t, r - INSET, b - 1], PLAIN, TEXT, DT_VCENTER | DT_SINGLELINE | DT_PATH_ELLIPSIS);
        } else if is_key {
            // A key from above, with its front edge under it.
            self.round(area, ROUND, if listening { WHITE } else { TRACK }, true);
            self.round([l + 1, t + 1, r - 1, b - 4], 1, if self.hover(item) { RAISED } else { PANEL }, true);
            self.text(value, [l, t, r, b - 4], BOLD, rgb, CENTER);
        } else {
            self.button(item, value, Look::Quiet);
        }
    }

    /// The button that quits other recorders. The note at its name tells which one runs.
    /// The picture of a clip, or an empty box until there is one.
    fn picture(&self, clip: &Path, area: [i32; 4]) {
        // Most of the time only the background around the mouse is drawn again.
        let [l, t, r, b] = area.map(|n| self.px(n));
        if r < self.area[0] || l > self.area[2] || b < self.area[1] || t > self.area[3] {
            return;
        }
        self.round(area, ROUND, PANEL, true);
        let pictures = self.form.pictures.lock().unwrap();
        if let Some((_, Some(picture))) = pictures.iter().find(|p| p.0 == clip) {
            // What does not fit is cut off at both sides, because not every video is 16:9.
            self.image(picture, area);
        }
    }

    /// A whole picture in a box with round corners. In a big window this takes 5 ms and `image` 58, too slow while dragging.
    fn still(&self, picture: &Picture, area: [i32; 4]) {
        let [l, t, r, b] = area.map(|n| self.px(n));
        unsafe {
            let mut size = BITMAP::default();
            GetObjectW(picture.0.into(), size_of::<BITMAP>() as i32, Some(&mut size as *mut _ as _));
            let scale = ((r - l) as f32 / size.bmWidth as f32).min((b - t) as f32 / size.bmHeight as f32);
            let [width, height] = [size.bmWidth, size.bmHeight].map(|n| (n as f32 * scale).round() as i32);
            let round = CreateRoundRectRgn(l, t, r + 1, b + 1, self.px(2 * ROUND), self.px(2 * ROUND));
            let from = CreateCompatibleDC(Some(self.dc));
            let old = SelectObject(from, picture.0.into());
            let before = SaveDC(self.dc);
            ExtSelectClipRgn(self.dc, Some(round), RGN_AND);
            SetStretchBltMode(self.dc, HALFTONE);
            let _ = StretchBlt(self.dc, (l + r - width) / 2, (t + b - height) / 2, width, height, Some(from), 0, 0, size.bmWidth, size.bmHeight, SRCCOPY);
            let _ = RestoreDC(self.dc, before);
            SelectObject(from, old);
            let _ = DeleteDC(from);
            let _ = DeleteObject(round.into());
        }
    }

    /// A picture that fills a box. Made in the right size only once, because the background moves over it all the time.
    fn image(&self, picture: &Picture, area: [i32; 4]) {
        let [l, t, r, b] = area.map(|n| self.px(n));
        let (wide, high) = (r - l, b - t);
        let key = (picture.0.0 as isize, [wide, high]);
        let mut all = self.form.small.borrow_mut();
        unsafe {
            let (from, to) = (CreateCompatibleDC(Some(self.dc)), CreateCompatibleDC(Some(self.dc)));
            if !all.iter().any(|s| (s.0, s.1) == key) {
                let mut size = BITMAP::default();
                GetObjectW(picture.0.into(), size_of::<BITMAP>() as i32, Some(&mut size as *mut _ as _));
                // What does not fit is left out at both sides.
                let scale = (wide as f32 / size.bmWidth as f32).max(high as f32 / size.bmHeight as f32);
                let (w, h) = ((wide as f32 / scale) as i32, (high as f32 / scale) as i32);
                let small = CreateCompatibleBitmap(self.dc, wide, high);
                let old = (SelectObject(from, picture.0.into()), SelectObject(to, small.into()));
                SetStretchBltMode(to, HALFTONE);
                let _ = StretchBlt(to, 0, 0, wide, high, Some(from), (size.bmWidth - w) / 2, (size.bmHeight - h) / 2, w, h, SRCCOPY);
                SelectObject(from, old.0);
                SelectObject(to, old.1);
                // Another size of it, or a lot of others, were from before the window was resized.
                all.retain(|s| s.0 != key.0);
                if all.len() > 120 {
                    all.clear();
                }
                all.push((key.0, key.1, Picture(small)));
            }
            if let Some((.., small)) = all.iter().find(|s| (s.0, s.1) == key) {
                let old = SelectObject(from, small.0.into());
                let _ = BitBlt(self.dc, l, t, wide, high, Some(from), 0, 0, SRCCOPY);
                SelectObject(from, old);
            }
            let _ = DeleteDC(from);
            let _ = DeleteDC(to);
        }
    }

    /// The clip that is being cut shorter: the picture at the end that was moved last, and both ends on a line.
    fn trimming(&self, trimmer: &Trimmer) {
        let area @ [l, t, r, b] = self.at.trim_box();
        let view = trimmer.view.lock().unwrap();
        self.round(area, ROUND, PANEL, true);
        if let Some(picture) = &view.picture {
            self.still(picture, area);
            if !view.playing && view.video.is_none() && !view.held && !view.unplayable {
                self.play_sign((l + r) / 2, (t + b) / 2, self.hover(TrimPlay));
            }
        } else {
            let text = match () {
                _ if view.failed => "This clip can't be opened. It may still be recording.",
                _ if view.blind => "Windows can't show this video, but you can trim it.",
                _ => "Opening the clip",
            };
            self.text(text, [l + INSET, t, r - INSET, b], PLAIN, DIM, CENTER);
        }
        let usable = view.length > trim::SHORTEST;
        let (l, r) = (LEFT, self.at.right());
        let (from, to) = (self.at.cut_at(self.at.cut.0), self.at.cut_at(self.at.cut.1));
        if usable {
            let line = DT_VCENTER | DT_SINGLELINE;
            self.text(&moment(view.start), [l, b + 12, r, b + 32], PLAIN, TEXT, line);
            self.text(&moment(view.stop), [l, b + 12, r, b + 32], PLAIN, TEXT, line | DT_RIGHT);
            let length = view.stop - view.start;
            let size = file_size((trimmer.bytes as f64 * length as f64 / view.length as f64) as u64);
            self.text(&format!("{} long, about {size}", moment(length)), [l, b + 12, r, b + 32], SMALL, DIM, line | DT_CENTER);
        }
        let y = b + 54;
        self.fill([l + 8, y - 2, r - 8, y + 2], TRACK);
        let note = [l, b + 80, self.at.area(TrimBack)[0] - 8, b + 120];
        if usable {
            self.fill([from, y - 2, to, y + 2], WHITE);
            for (item, x) in [(TrimStart, from - 8), (TrimStop, to)] {
                let held = self.hover(item) || self.form.dragging.get() == Some(item);
                let high = if held { 16 } else { 13 };
                self.fill([x + 1, y - high, x + 7, y + high], WHITE);
            }
            if let Some(at) = view.at {
                let x = self.at.cut_at(at as f32 / view.length as f32);
                self.fill([x - 1, y - 9, x + 1, y + 10], WHITE);
            }
            for (n, mark) in trimmer.marks.iter().enumerate() {
                let x = self.at.cut_at(*mark as f32 / view.length as f32);
                let rgb = if self.hover(Flag(n)) { WHITE } else { DIM };
                self.fill([x, y + 2, x + 1, y + 20], rgb);
                self.fill([x, y + 12, x + 9, y + 20], rgb);
            }
            let help = if view.unplayable {
                "Windows can't play this clip."
            } else if !trimmer.marks.is_empty() {
                "Drag the white ends to keep only the best part. Click a flag to play from your bookmark."
            } else { "Drag the white ends to keep only the best part. Space plays it." };
            self.text(help, note, PLAIN, DIM, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        } else if view.length > 0 {
            self.text("Too short to trim.", note, PLAIN, DIM, DT_VCENTER | DT_SINGLELINE);
        }
        self.button(TrimBack, "Back", Look::Quiet);
        let cut = view.start > 0 || view.stop < view.length;
        self.button(TrimSave, "Save clip", if cut { Look::Main } else { Look::Resting });
    }

    /// A triangle on a dark disc, over the picture.
    fn play_sign(&self, x: i32, y: i32, hover: bool) {
        let scale = self.form.dpi.get() as f32 / 96.0;
        let (x, y) = (self.px(x) as f32, self.px(y) as f32);
        unsafe {
            let (mut disc, mut white) = (std::ptr::null_mut(), std::ptr::null_mut());
            GdipCreateSolidFill(if hover { 0xC0000000 } else { 0x90000000 }, &mut disc);
            GdipCreateSolidFill(0xFF000000 | WHITE, &mut white);
            GdipFillEllipse(self.graphics, disc as _, x - 22.0 * scale, y - 22.0 * scale, 44.0 * scale, 44.0 * scale);
            // A bit to the right, or it looks off.
            let points = [(-6.0, -9.0), (10.0, 0.0), (-6.0, 9.0)].map(|(h, v)| PointF { X: x + h * scale, Y: y + v * scale });
            GdipFillPolygon(self.graphics, white as _, points.as_ptr(), 3, FillModeAlternate);
            GdipDeleteBrush(disc as _);
            GdipDeleteBrush(white as _);
        }
    }

    fn clips(&self, draft: &Draft) {
        let clips = self.form.clips.borrow();
        let chosen = self.form.chosen.borrow();
        let today = unsafe { GetLocalTime() };
        let today = (today.wYear as i32, today.wMonth as i32, today.wDay as i32);
        for (n, path) in clips.iter().enumerate() {
            let [l, t, r, b] = self.at.card(n);
            if b < HEADER_HEIGHT || t > self.at.bottom() {
                continue;
            }
            let below = b - CAPTION;
            self.picture(path, [l, t, r, below]);
            if let Some(bytes) = self.form.clip_sizes.borrow().get(n) {
                let text = file_size(*bytes);
                let area = [r - 22 - 7 * text.len() as i32, below - 30, r - 8, below - 8];
                self.veil(area, ROUND, 0xC8000000);
                self.text(&text, area, SMALL, TEXT, CENTER);
            }
            if let Some(marks @ 1..) = self.form.marks.borrow().get(n) {
                let text = marks.to_string();
                let end = l + 36 + 7 * text.len() as i32;
                self.veil([l + 8, below - 30, end, below - 8], ROUND, 0xC8000000);
                self.text("\u{E7C1}", [l + 10, below - 30, l + 30, below - 8], ICON, TEXT, CENTER);
                self.text(&text, [l + 30, below - 30, end - 4, below - 8], SMALL, TEXT, CENTER);
            }
            if let Some(chosen) = &*chosen {
                let (x, y, on) = (l + 20, t + 20, chosen.contains(path));
                let edge = if on || self.hover(Play(n)) { WHITE } else { DIM };
                self.round([x - 10, y - 10, x + 10, y + 10], ROUND, edge, true);
                self.round([x - 9, y - 9, x + 9, y + 9], 1, if on { WHITE } else { BACK }, true);
                if on {
                    self.round([l, t, r, below], ROUND, WHITE, false);
                    self.lines(&[(x - 4, y), (x - 1, y + 3), (x + 4, y - 3)], INK);
                }
            } else if self.hover(Play(n)) {
                let (x, y) = ((l + r) / 2, (t + below) / 2);
                self.round([x - 22, y - 22, x + 22, y + 22], ROUND, WHITE, true);
                self.text("\u{E768}", [x - 20, y - 22, x + 24, y + 22], ICON, INK, CENTER);
            }
            let file = path.file_stem().unwrap_or_default().to_string_lossy();
            let (name, time) = name_and_time(&file, today).unwrap_or((&file, String::new()));
            // The small line also tells what the icon under the mouse does.
            let asking = self.form.deleting.get() == Some(n);
            let (copy, delete) = (self.hover(ForDiscord(n)), self.hover(Delete(n)));
            let cut = self.hover(Trim(n));
            let (has_copy, delete_copy) = (self.form.copies.borrow().get(n) == Some(&true), self.hover(DeleteCopy(n)));
            let (small, rgb) = match () {
                _ if asking => ("Delete forever?", ERROR),
                _ if cut => ("Trim", WHITE),
                _ if delete => ("Delete", ERROR),
                _ if delete_copy => ("Delete copy", ERROR),
                _ if copy && has_copy => ("For Discord", WHITE),
                _ if copy => ("Copy for Discord", WHITE),
                _ => (time.as_str(), DIM),
            };
            let line = DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;
            let end = if chosen.is_some() { r } else if has_copy { r - 114 } else { r - 86 };
            self.text(name, [l, below + 7, end, below + 27], BOLD, TEXT, line);
            self.text(small, [l, below + 27, end, below + 45], SMALL, rgb, line);
            if chosen.is_some() {
                continue;
            }
            if has_copy {
                // The copy icon with a small cross on its corner.
                let area = self.at.area(DeleteCopy(n));
                let rgb = if delete_copy { ERROR } else { DIM };
                self.clip_icon(DeleteCopy(n), rgb);
                let (x, y) = (area[2] - 7, area[3] - 8);
                self.circle(x, y, 6, BACK);
                self.lines(&[(x - 3, y - 3), (x + 3, y + 3)], rgb);
                self.lines(&[(x + 3, y - 3), (x - 3, y + 3)], rgb);
            }
            self.clip_icon(Trim(n), if cut { WHITE } else { DIM });
            self.clip_icon(ForDiscord(n), if copy { WHITE } else { DIM });
            self.clip_icon(Delete(n), if asking || delete { ERROR } else { DIM });
        }
        let [_, t, _, b] = self.at.area(Folder);
        let count = match clips.len() {
            0 => "Your clips".into(),
            1 => "1 clip".into(),
            n => format!("{n} clips"),
        };
        self.text(&count, [LEFT, t, LEFT + 300, b], TITLE, WHITE, DT_VCENTER | DT_SINGLELINE);
        self.button(Folder, "Open folder", Look::Quiet);
        if chosen.is_none() && !clips.is_empty() {
            self.button(Select, "Select", Look::Quiet);
        }
        if self.form.can_filter() && chosen.is_none() {
            let game = self.form.game.borrow();
            self.dropdown_value(Games, if game.is_empty() { "All games" } else { &game }, true);
        }
        if clips.is_empty() {
            let middle = (CLIPS_TOP + self.at.bottom()) / 2;
            self.text("No clips yet", [LEFT, middle - 34, self.at.right(), middle], TITLE, TEXT, CENTER);
            let text = format!("Play something and press {}, or use Save clip up there.", draft.label(SaveKey));
            self.text(&text, [LEFT, middle, self.at.right(), middle + 26], PLAIN, DIM, CENTER);
        }
        let max = self.at.max_scroll(clips.len());
        if max > 0 {
            let (top, space) = (self.at.header() + 4, self.at.bottom() - self.at.header() - 8);
            let length = (space * space / (space + max)).max(30);
            let y = top + (space - length) * self.at.scroll / max;
            self.round([self.at.width - 12, y, self.at.width - 6, y + length], 3, TRACK, true);
        }
    }

    /// The icon of a button under a clip, 18 wide and high. It is drawn on a grid of 24, like the icons of the pages.
    fn clip_icon(&self, item: Item, rgb: u32) {
        let [l, t, r, b] = self.at.area(item);
        let scale = 18.0 / 24.0 * self.form.dpi.get() as f32 / 96.0;
        let (left, top) = (self.px((l + r) / 2 - 9) as f32, self.px((t + b) / 2 - 9) as f32);
        unsafe {
            let mut pen = std::ptr::null_mut();
            GdipCreatePen1(0xFF000000 | rgb, 1.7 * scale, UnitPixel, &mut pen);
            GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapFlat);
            GdipSetPenLineJoin(pen, LineJoinRound);
            let lines = |points: &[(f32, f32)]| {
                let points: Vec<_> = points.iter().map(|(x, y)| PointF { X: left + x * scale, Y: top + y * scale }).collect();
                GdipDrawLines(self.graphics, pen, points.as_ptr(), points.len() as i32);
            };
            match item {
                // Scissors.
                Trim(_) => {
                    for y in [6.8, 17.2] {
                        GdipDrawEllipse(self.graphics, pen, left + 3.6 * scale, top + (y - 2.8) * scale, 5.6 * scale, 5.6 * scale);
                    }
                    lines(&[(8.7, 8.6), (20.0, 17.6)]);
                    lines(&[(8.7, 15.4), (20.0, 6.4)]);
                }
                Delete(_) => {
                    lines(&[(4.5, 7.0), (19.5, 7.0)]);
                    lines(&[(9.5, 7.0), (9.5, 4.0), (14.5, 4.0), (14.5, 7.0)]);
                    lines(&[(6.5, 7.0), (7.3, 20.0), (16.7, 20.0), (17.5, 7.0)]);
                }
                _ => {
                    let path = crate::glass::rounded(left + 9.0 * scale, top + 9.0 * scale, 11.0 * scale, 11.0 * scale, 2.8 * scale);
                    GdipDrawPath(self.graphics, pen, path);
                    GdipDeletePath(path);
                    lines(&[(5.6, 15.0), (4.6, 14.4), (4.0, 13.2), (4.0, 6.8), (4.8, 4.8), (6.8, 4.0), (13.2, 4.0), (14.4, 4.6), (15.0, 5.6)]);
                }
            }
            GdipDeletePen(pen);
        }
    }

    fn paint(&self) {
        let draft = self.form.draft.borrow();
        let page = self.form.page.get();
        self.fill([0, 0, self.at.width + 1, self.at.height + 1], BACK);
        self.background();
        let trimmer = self.form.trim.borrow();
        match &*trimmer {
            Some(t) => self.trimming(t),
            None if page == CLIPS => {
                // They go away under the big words and the pages.
                let mut state = 0;
                let (top, width) = (self.px(self.at.header()), self.form.size.get().0);
                unsafe {
                    GdipSaveGraphics(self.graphics, &mut state);
                    GdipSetClipRectI(self.graphics, 0, top, width, self.form.size.get().1, CombineModeIntersect);
                    let before = SaveDC(self.dc);
                    IntersectClipRect(self.dc, 0, top, width, self.form.size.get().1);
                    self.clips(&draft);
                    let _ = RestoreDC(self.dc, before);
                    GdipRestoreGraphics(self.graphics, state);
                }
            }
            None => self.settings(page, &draft),
        }
        self.header();
        if self.at.sky {
            self.hero();
        }
        if self.at.footer {
            self.fill([0, self.at.height - FOOTER, self.at.width + 1, self.at.height + 1], 0x101010);
            self.fill([0, self.at.height - FOOTER, self.at.width + 1, self.at.height - FOOTER + 1], RAISED);
            self.footer();
        }
        if let (true, Some(item)) = (self.form.keyboard.get(), self.form.focus.get()) {
            let [l, t, r, b] = self.at.area(item);
            self.round([l - 3, t - 3, r + 3, b + 3], ROUND, WHITE, false);
        }
        if let (Some(item), true) = self.form.resting.get() {
            self.explain(item);
        }
    }

    fn settings(&self, page: usize, draft: &Draft) {
        for (column, top, title) in PAGES[page].1 {
            let (l, r) = self.at.column(*column);
            self.text(title, [l, *top, r, top + 28], TITLE, WHITE, DT_VCENTER | DT_SINGLELINE);
        }
        let hint = |column: i32, t: i32, text: &str, rgb: u32| {
            let (l, r) = self.at.column(column);
            self.text(text, [l, t, r, t + 36], SMALL, rgb, DT_WORDBREAK);
        };
        let ram = draft.config.replay_seconds as u64 * draft.config.bitrate_mbps as u64 / 8;
        let ram = if draft.config.hevc { ram * 2 / 3 } else { ram };
        let (note, rgb) = if draft.config.drive {
            (" on the drive", DIM)
        } else if ram > crate::total_memory() / 8 {
            (", a lot for this PC. Lower the length or bit rate.", ERROR)
        } else {
            (" of RAM", DIM)
        };
        let ram = format!("Up to {ram} MB{note}");
        match page {
            VIDEO => {
                self.slider(Length, "How far back it saves", draft, Some((&ram, rgb)));
                self.dropdown(Storage, "Keep replay in", true, draft);
                self.dropdown(Monitor, "Monitor", true, draft);
                self.switch(Mouse, "Show the mouse", true, draft.config.mouse);
                self.dropdown(Quality, "Quality", true, draft);
                self.slider(Bitrate, "Bit rate", draft, None);
                self.dropdown(Resolution, "Resolution", true, draft);
                // The game's own size has nothing to stretch.
                let usable = draft.config.video_size.is_some();
                self.switch(Stretch, "Stretch to fill", usable, usable && draft.config.stretch);
                self.dropdown(Rate, "Frame rate", true, draft);
                self.switch(Hevc, "Smaller files (HEVC)", true, draft.config.hevc);
                if self.form.hdr.get() {
                    hint(1, 462, "HDR is on, so colors may look wrong.", ERROR);
                }
            }
            SOUND => {
                self.dropdown(PcSound, "Sound to record", true, draft);
                self.dropdown(PcDevice, "Output", draft.config.pc_sound, draft);
                self.slider(PcVolume, "Game volume", draft, None);
                let muted = draft.config.mic && self.form.original.borrow().mic && MUTED.load(Ordering::Relaxed);
                self.switch(Mic, if muted { "Record my voice (off by hotkey)" } else { "Record my voice" }, true, draft.config.mic);
                self.dropdown(MicDevice, "Microphone", draft.config.mic, draft);
                self.slider(MicVolume, "Voice volume", draft, None);
                self.switch(MicFile, "Separate sound files", draft.config.mic, draft.config.mic && draft.config.mic_file);
                self.slider(OwnVolume, "Notification sounds", draft, None);
            }
            HOTKEYS => {
                self.link(SaveKey, "Save the last moments", &draft.label(SaveKey));
                self.link(RecordKey, "Start or stop recording", &draft.label(RecordKey));
                self.link(ShotKey, "Take a screenshot", &draft.label(ShotKey));
                self.link(DiscordKey, "Copy last clip for Discord", &draft.label(DiscordKey));
                self.link(QuickKey, "Hold to open it", &draft.label(QuickKey));
                self.dropdown(Corner, "Peek out of the corner", true, draft);
                self.link(OnOffKey, "Turn Afterglow on or off", &draft.label(OnOffKey));
                self.link(MicKey, "Turn my voice on or off", &draft.label(MicKey));
                hint(1, 406, "Click a key, then press the new one.", DIM);
            }
            APP => {
                self.switch(Startup, "Start with Windows", true, draft.config.autostart);
                self.switch(Auto, "Turn on and off with games", true, draft.config.auto_on_off);
                self.link(Browse, "Save to", &draft.config.output.display().to_string());
                self.switch(DesktopFolder, "Own folder for desktop clips", true, draft.config.desktop_folder);
                self.dropdown(Limit, "Tell me when clips reach", true, draft);
                hint(1, 284, &format!("They take up {} now.", file_size(self.form.total.get())), DIM);
            }
            _ => {}
        }
    }

    /// A small box with what a setting does, under its name, or above it when there is no room.
    fn explain(&self, item: Item) {
        const PAD: i32 = 10;
        let Some(text) = about(item) else { return };
        let [l, t, _, b] = self.at.name_area(item);
        let mut size = RECT { right: self.px(270), ..Default::default() };
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            SelectObject(self.dc, self.form.fonts.get()[SMALL].into());
            DrawTextW(self.dc, &mut wide, &mut size, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
        }
        // Rounded up, or the last word may not fit.
        let [width, height] = [size.right, size.bottom].map(|n| n * 96 / self.form.dpi.get() + 2);
        let box_height = height + 2 * PAD - 4;
        let top = if b + 4 + box_height > self.at.height - 4 { t - 4 - box_height } else { b + 4 };
        let area = [l, top, l + width + 2 * PAD, top + box_height];
        self.round(area, ROUND, TRACK, true);
        self.text(text, [l + PAD, top + PAD - 2, l + PAD + width, top + PAD + height], SMALL, TEXT, DT_WORDBREAK);
    }

    /// What can be done with the chosen clips.
    fn choices(&self, chosen: &[PathBuf]) {
        let [l, t, _, b] = self.at.area(SelectAll);
        self.text(&format!("{} selected", chosen.len()), [LEFT, t, l, b], BOLD, TEXT, DT_VCENTER | DT_SINGLELINE);
        self.button(SelectAll, if chosen.len() < self.form.clips.borrow().len() { "Select all" } else { "Select none" }, Look::Quiet);
        self.button(SelectStop, "Cancel", Look::Quiet);
        match () {
            _ if chosen.is_empty() => self.button(DeleteSelected, "Delete", Look::Resting),
            _ if self.form.sure.get() => self.button(DeleteSelected, "Delete forever?", Look::Danger),
            _ => self.button(DeleteSelected, "Delete", Look::Quiet),
        }
    }

    fn footer(&self) {
        if let (Some(chosen), true) = (&*self.form.chosen.borrow(), self.at.sky) {
            return self.choices(chosen);
        }
        let error = self.form.error.borrow();
        let saving = format!("Saving {CLEARS}");
        let (note, rgb) = if !error.is_empty() { (error.as_str(), ERROR) } else { (saving.as_str(), DIM) };
        let end = if self.form.changed() { self.at.area(Cancel)[0] - 12 } else { self.at.right() };
        self.text(note, [LEFT, self.at.height - FOOTER, end, self.at.height], PLAIN, rgb, DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        if self.form.changed() {
            self.button(Cancel, "Cancel", Look::Quiet);
            self.button(Save, "Save", Look::Main);
        }
    }
}

impl Form {
    fn layout(&self) -> Layout {
        // Rounded up, because sizes in pixels are rounded down.
        let unscaled = |n: i32| (n * 96 + self.dpi.get() - 1) / self.dpi.get();
        let (width, height) = self.size.get();
        let footer = self.changed() || !self.error.borrow().is_empty() || self.chosen.borrow().is_some();
        let cut = self.trim.borrow().as_ref().map_or((0.0, 1.0), |t| {
            let v = t.view.lock().unwrap();
            if v.length == 0 { (0.0, 1.0) } else { (v.start as f32 / v.length as f32, v.stop as f32 / v.length as f32) }
        });
        let sky = self.page.get() == CLIPS && self.trim.borrow().is_none();
        Layout { width: unscaled(width), height: unscaled(height), scroll: self.scroll.get(), footer, cut, sky, on: crate::ON.load(Ordering::Relaxed) }
    }

    /// Whether there is something to save.
    fn changed(&self) -> bool {
        self.draft.borrow().config != *self.original.borrow()
    }

    /// The controls that can be used now.
    fn items(&self) -> Vec<(Item, [i32; 4])> {
        let (at, page) = (self.layout(), self.page.get());
        let choosing = self.chosen.borrow().is_some();
        let mut items: Vec<Item> = (0..PAGES.len()).map(Page).collect();
        if self.trim.borrow().is_some() {
            items.extend([TrimPlay, TrimStart, TrimStop, TrimBack, TrimSave]);
            items.extend((0..self.trim.borrow().as_ref().map_or(0, |t| t.marks.len())).map(Flag));
        } else if page == CLIPS {
            let buttons: &[Item] = if at.on { &[SaveNow, RecordNow, Power] } else { &[Power] };
            items.extend(buttons.iter().filter(|i| at.area(**i)[1] >= HEADER_HEIGHT - 4));
            items.extend([Games].into_iter().filter(|_| self.can_filter() && !choosing));
            items.extend([Select].into_iter().filter(|_| !self.clips.borrow().is_empty() && !choosing));
            items.push(Folder);
            for n in 0..self.clips.borrow().len() {
                items.push(Play(n));
                if !choosing {
                    items.extend([Trim(n), ForDiscord(n), Delete(n)]);
                    if self.copies.borrow().get(n) == Some(&true) {
                        items.push(DeleteCopy(n));
                    }
                }
            }
        } else {
            items.extend(ITEMS.iter().filter(|i| i.1 == page).map(|i| i.0));
        }
        if choosing && at.sky {
            items.extend([SelectAll, SelectStop, DeleteSelected]);
        } else if self.changed() {
            items.extend([Cancel, Save]);
        }
        items.extend([Minimize, Maximize, Close]);
        let area = |i| if let Flag(n) = i { self.flag_area(n) } else { at.area(i) };
        items.into_iter().map(|i| (i, area(i))).collect()
    }

    /// A bookmark under the line of the clip that is being trimmed.
    fn flag_area(&self, n: usize) -> [i32; 4] {
        let trim = self.trim.borrow();
        let Some(trimmer) = &*trim else { return [0; 4] };
        let length = trimmer.view.lock().unwrap().length.max(1);
        let x = self.layout().cut_at(trimmer.marks.get(n).map_or(0.0, |m| *m as f32 / length as f32));
        let y = self.layout().trim_box()[3] + 54;
        [x - 3, y + 8, x + 13, y + 24]
    }

    /// With one game there is nothing to choose.
    fn can_filter(&self) -> bool {
        self.games.borrow().len() > 1
    }

    fn hit(&self, (x, y): (i32, i32)) -> Option<(Item, [i32; 4])> {
        let clips = self.layout().header()..self.layout().bottom();
        // The last one, because the icons are on top of their card.
        self.items().into_iter().rfind(|(i, [l, t, r, b])| {
            (*l..*r).contains(&x) && (*t..*b).contains(&y) && (!matches!(i, Select | Games | Folder | Play(_) | Trim(_) | ForDiscord(_) | Delete(_) | DeleteCopy(_)) || clips.contains(&y))
        })
    }

    /// The setting whose name is there.
    fn name_at(&self, (x, y): (i32, i32)) -> Option<Item> {
        let (at, page) = (self.layout(), self.page.get());
        ITEMS.iter().filter(|i| i.1 == page && about(i.0).is_some()).map(|i| i.0).find(|i| {
            let [l, t, r, b] = at.name_area(*i);
            (l..r).contains(&x) && (t..b).contains(&y)
        })
    }

    /// Hides the explanation, and shows the one of `item` if the mouse stays there.
    fn rest_on(&self, item: Option<Item>) {
        if self.resting.get().0 == item {
            return;
        }
        if self.resting.replace((item, false)).1 {
            self.redraw();
        }
        unsafe {
            if item.is_some() {
                SetTimer(Some(self.window), 1, 450, None);
            } else {
                let _ = KillTimer(Some(self.window), 1);
            }
        }
    }

    fn look_for_sound_devices(&self) {
        let mut draft = self.draft.borrow_mut();
        (draft.microphones, draft.outputs) = (crate::audio::microphones(), crate::audio::outputs());
    }

    fn look_for_monitors(&self) {
        let all = crate::screens::all();
        let names = |all: &[crate::screens::Screen], main: bool| all.iter().filter(|s| main || !s.is_main()).map(|s| (s.id.clone(), s.name.clone())).collect();
        let mut draft = self.draft.borrow_mut();
        (draft.monitors, draft.others) = (names(&all, true), names(&all, false));
        drop(draft);
        self.look_for_hdr();
    }

    fn look_for_hdr(&self) {
        self.hdr.set(screens::is_hdr(&self.draft.borrow().config.monitor));
    }

    /// Lets the user pick from a list under it.
    fn choose(&self, item: Item) {
        match item {
            Monitor | Corner => self.look_for_monitors(),
            MicDevice | PcDevice => self.look_for_sound_devices(),
            _ => {}
        }
        let (all, current) = self.draft.borrow().choices(item);
        if let Some(n) = self.pick(item, &all, &current) {
            self.draft.borrow_mut().choose(item, &all[n].0);
            if item == Monitor {
                self.look_for_hdr();
            }
        }
    }

    /// Shows a list of ids and names under an item. Returns which one was clicked.
    fn pick(&self, item: Item, all: &[(String, String)], current: &str) -> Option<usize> {
        let [l, t, r, b] = self.layout().area(item).map(|n| n * self.dpi.get() / 96);
        let mut corner = POINT { x: l, y: t };
        let _ = unsafe { ClientToScreen(self.window, &mut corner) };
        let under = RECT { left: corner.x, top: corner.y, right: corner.x + r - l, bottom: corner.y + b - t + 3 * self.dpi.get() / 96 };
        let mark = |id: &str| if id == current { "\u{2713}" } else { "" }.to_string();
        let entries: Vec<_> = all.iter().enumerate().map(|(n, (id, name))| (n + 1, name.clone(), mark(id))).collect();
        // Messages of this window go on meanwhile, so nothing may be borrowed here.
        let picked = crate::menu::show(&entries, Some(under)).unwrap_or_else(|| crate::windows_menu(self.window, &entries));
        picked.checked_sub(1)
    }

    fn choose_game(&self) {
        // The newest ones, so the list fits on the screen.
        let games: Vec<_> = self.games.borrow().iter().take(18).cloned().collect();
        let all: Vec<_> = std::iter::once((String::new(), "All games".to_string())).chain(games.into_iter().map(|g| (g.clone(), g))).collect();
        let current = self.game.borrow().clone();
        if let Some(n) = self.pick(Games, &all, &current) {
            self.game.replace(all[n].0.clone());
            self.scroll.set(0);
            self.look_for_clips();
        }
    }

    fn look_for_copies(&self) {
        self.copies.replace(self.clips.borrow().iter().map(|c| crate::small::copy_name(c).exists()).collect());
    }

    fn look_for_clips(&self) {
        let output = self.original.borrow().output.clone();
        let all = crate::small::clips(&output);
        let mut games: Vec<String> = Vec::new();
        for game in all.iter().filter_map(|c| game_of(&c.0, &output)) {
            if !games.contains(&game) {
                games.push(game);
            }
        }
        let mut game = self.game.borrow_mut();
        // Its last clip may be gone.
        if !games.contains(&game) {
            game.clear();
        }
        let shown = all.into_iter().filter(|c| game.is_empty() || game_of(&c.0, &output).as_ref() == Some(&*game));
        let (clips, sizes): (Vec<PathBuf>, Vec<u64>) = shown.unzip();
        drop(game);
        let marks = crate::marks::all();
        let count = |clip: &PathBuf| clip.file_name().and_then(|n| marks.get(&*n.to_string_lossy())).map_or(0, Vec::len);
        self.marks.replace(clips.iter().map(count).collect());
        self.clips.replace(clips);
        self.clip_sizes.replace(sizes);
        self.games.replace(games);
        self.look_for_copies();
        // The list may have moved.
        self.deleting.set(None);
        self.scroll_to(self.scroll.get());
    }

    fn scroll_to(&self, scroll: i32) {
        if self.page.get() != CLIPS {
            return;
        }
        let at = self.layout();
        let clips = self.clips.borrow();
        self.scroll.set(scroll.clamp(0, at.max_scroll(clips.len())));
        let at = self.layout();
        // One row more at both sides, so scrolling shows them right away.
        let near = -at.card_size().1..at.bottom() + at.card_size().1;
        let near: Vec<_> = clips.iter().enumerate().filter(|(n, _)| near.contains(&at.card(*n)[1])).map(|(_, c)| c.clone()).collect();
        self.make_pictures(&near);
        self.redraw();
    }

    /// Makes the missing pictures on a thread of its own, because a sleeping drive takes seconds to wake up.
    fn make_pictures(&self, clips: &[PathBuf]) {
        let mut pictures = self.pictures.lock().unwrap();
        let before = pictures.len();
        pictures.retain(|p| clips.contains(&p.0));
        if pictures.len() < before {
            // A new bitmap can get the number of one that is gone.
            self.small.borrow_mut().clear();
        }
        let missing: Vec<_> = clips.iter().filter(|c| !pictures.iter().any(|p| p.0 == **c)).cloned().collect();
        if missing.is_empty() {
            return;
        }
        pictures.extend(missing.iter().map(|c| (c.clone(), None)));
        let (pictures, window, dpi) = (self.pictures.clone(), self.window.0 as usize, self.dpi.get());
        std::thread::spawn(move || unsafe {
            let ready = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            for clip in missing {
                // Only this thread is left when the window has closed.
                if Arc::strong_count(&pictures) == 1 {
                    break;
                }
                let made = picture(&clip, dpi);
                let mut pictures = pictures.lock().unwrap();
                match made {
                    Ok(made) => {
                        if let Some(p) = pictures.iter_mut().find(|p| p.0 == clip) {
                            p.1 = Some(made);
                        }
                    }
                    // Tried again the next time, since a clip may still be being written.
                    Err(_) => pictures.retain(|p| p.0 != clip),
                }
                drop(pictures);
                let _ = InvalidateRect(Some(HWND(window as _)), None, false);
            }
            if ready {
                CoUninitialize();
            }
        });
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    /// Only how far the clip was played, because the whole window takes too long to do that often.
    fn redraw_played(&self) {
        self.cover();
        let b = self.layout().trim_box()[3];
        let (l, r) = (LEFT, self.layout().right());
        let [left, top, right, bottom] = [l, b + 40, r, b + 68].map(|n| n * self.dpi.get() / 96);
        let _ = unsafe { InvalidateRect(Some(self.window), Some(&RECT { left, top, right, bottom }), false) };
    }

    /// Puts the clip that is played where its picture is.
    fn cover(&self) {
        let area = self.layout().trim_box().map(|n| n * self.dpi.get() / 96);
        if let Some(t) = &mut *self.trim.borrow_mut() {
            t.cover(self.window, area, ROUND * self.dpi.get() / 96);
        }
    }

    fn paint(&self) {
        unsafe {
            let mut paint = PAINTSTRUCT::default();
            let screen = BeginPaint(self.window, &mut paint);
            let area = paint.rcPaint;
            let (wide, high) = (area.right - area.left, area.bottom - area.top);
            // Drawn off screen first, so it does not flicker.
            let (width, height) = self.size.get();
            let dc = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut pixels, None, 0) else {
                let _ = DeleteDC(dc);
                let _ = EndPaint(self.window, &paint);
                return;
            };
            let old = SelectObject(dc, bitmap.into());
            SetBkMode(dc, TRANSPARENT);
            let old_font = SelectObject(dc, self.fonts.get()[0].into());
            IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
            let mut graphics = std::ptr::null_mut();
            GdipCreateFromHDC(dc, &mut graphics);
            GdipSetClipRectI(graphics, area.left, area.top, wide, high, CombineModeReplace);
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
            let part = [area.left, area.top, area.right, area.bottom];
            Painter { form: self, at: self.layout(), dc, graphics, pixels: pixels as _, area: part }.paint();
            GdipDeleteGraphics(graphics);
            let _ = BitBlt(screen, area.left, area.top, wide, high, Some(dc), area.left, area.top, SRCCOPY);
            SelectObject(dc, old_font);
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            let _ = EndPaint(self.window, &paint);
        }
    }

    /// Starts to move the background, until nothing there moves any more.
    fn stir(&self) {
        // The video has the whole attention.
        if self.moved.get().is_none() && self.trim.borrow().is_none() {
            self.moved.set(Some(Instant::now()));
            unsafe { SetTimer(Some(self.window), MOVING, USER_TIMER_MINIMUM, None) };
        }
    }

    /// Where the mouse is, when it is on this window.
    fn mouse(&self) -> Option<(i32, i32)> {
        if crate::testing().is_some() {
            return self.pointer.get();
        }
        let mut at = POINT::default();
        unsafe {
            GetCursorPos(&mut at).ok()?;
            if WindowFromPoint(at) != self.window {
                return None;
            }
            let _ = ScreenToClient(self.window, &mut at);
        }
        Some((at.x * 96 / self.dpi.get(), at.y * 96 / self.dpi.get()))
    }

    /// Moves the background on, and draws only what is different.
    fn drift(&self) {
        let now = Instant::now();
        let seconds = self.moved.get().map_or(0.016, |t| (now - t).as_secs_f32()).clamp(0.001, 0.05);
        let mouse = self.mouse().map(|(x, y)| (x as f32, y as f32));
        let changed = if self.trim.borrow().is_some() { None } else { self.field.borrow_mut().step(seconds, mouse) };
        let Some(area) = changed else {
            self.moved.set(None);
            let _ = unsafe { KillTimer(Some(self.window), MOVING) };
            return;
        };
        self.moved.set(Some(now));
        let [left, top, right, bottom] = area.map(|n| (n * self.dpi.get() as f32 / 96.0) as i32);
        let _ = unsafe { InvalidateRect(Some(self.window), Some(&RECT { left, top, right, bottom }), false) };
    }

    /// Mouse position in unscaled units.
    fn point(&self, lparam: LPARAM) -> (i32, i32) {
        let (x, y) = (lparam.0 as i16 as i32, (lparam.0 >> 16) as i16 as i32);
        (x * 96 / self.dpi.get(), y * 96 / self.dpi.get())
    }

    fn mouse_down(&self, (x, y): (i32, i32)) {
        self.keyboard.set(false);
        self.rest_on(None);
        self.listening.set(None);
        let hit = self.hit((x, y));
        self.focus.set(hit.map(|h| h.0));
        self.redraw();
        if hit.is_none() {
            self.sure.set(false);
            self.deleting.set(None);
        }
        match hit {
            Some((item @ (Length | Bitrate | MicVolume | PcVolume | OwnVolume), _)) => {
                self.dragging.set(Some(item));
                let track = self.layout().track(item);
                self.draft.borrow_mut().slide(item, x, track);
                unsafe { SetCapture(self.window) };
            }
            // It moves only when the mouse does.
            Some((item @ (TrimStart | TrimStop), [l, _, r, _])) => {
                self.grab.set(x - if item == TrimStart { r } else { l });
                self.dragging.set(Some(item));
                unsafe { SetCapture(self.window) };
            }
            Some((item, _)) => self.press(item),
            None => {}
        }
    }

    /// Moves an end of the clip that is being trimmed.
    fn move_end(&self, item: Item, to: impl Fn(&trim::View) -> i64) {
        if let Some(t) = &mut *self.trim.borrow_mut() {
            let time = to(&t.view.lock().unwrap());
            t.go(if item == TrimStart { End::Start } else { End::Stop }, time);
        }
    }

    fn mouse_move(&self, (x, y): (i32, i32)) {
        if let Some(item @ (TrimStart | TrimStop)) = self.dragging.get() {
            let (l, r) = (self.layout().cut_at(0.0), self.layout().cut_at(1.0));
            if let Some(t) = &*self.trim.borrow() {
                t.view.lock().unwrap().held = true;
            }
            self.move_end(item, |v| (x - self.grab.get() - l) as i64 * v.length / (r - l) as i64);
            return self.redraw();
        }
        if let Some(item) = self.dragging.get() {
            let track = self.layout().track(item);
            self.draft.borrow_mut().slide(item, x, track);
            return self.redraw();
        }
        let hover = self.hit((x, y)).map(|h| h.0);
        if self.hover.replace(hover) != hover {
            if self.page.get() == CLIPS {
                // One may have been finished meanwhile.
                self.look_for_copies();
            }
            self.redraw();
        }
        self.rest_on(self.name_at((x, y)));
        // Asks for WM_MOUSELEAVE.
        let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.window, dwHoverTime: 0 };
        let _ = unsafe { TrackMouseEvent(&mut track) };
    }

    fn mouse_up(&self) {
        if let Some(item) = self.dragging.take() {
            let _ = unsafe { ReleaseCapture() };
            if let Some(t) = &mut *self.trim.borrow_mut() {
                t.let_go();
            }
            if item == OwnVolume {
                // Lets the user hear how loud it is now.
                let volume = self.draft.borrow().config.own_volume;
                std::thread::spawn(move || crate::sound::play(crate::sound::SAVED, volume));
            }
        }
    }

    fn press(&self, item: Item) {
        // Anything but the same clip's bin is a no.
        let (deleting, sure) = (self.deleting.take(), self.sure.take());
        match item {
            Select => {
                self.error.borrow_mut().clear();
                self.chosen.replace(Some(Vec::new()));
                self.focus.set(None);
                self.hover.set(None);
            }
            SelectAll => {
                let clips = self.clips.borrow();
                if let Some(chosen) = &mut *self.chosen.borrow_mut() {
                    *chosen = if chosen.len() < clips.len() { clips.clone() } else { Vec::new() };
                }
            }
            SelectStop => self.stop_choosing(),
            DeleteSelected if sure => {
                let chosen = self.chosen.take().unwrap_or_default();
                // One that is open doesn't keep the others.
                let kept = chosen.iter().filter(|c| delete(&files_of(c)).is_err()).count();
                if kept > 0 {
                    *self.error.borrow_mut() = format!("Could not delete {kept} of {}. Close them in other apps and try again.", chosen.len());
                }
                self.stop_choosing();
                self.look_for_clips();
            }
            DeleteSelected => self.sure.set(self.chosen.borrow().as_ref().is_some_and(|c| !c.is_empty())),
            Play(n) if self.chosen.borrow().is_some() => {
                let clip = self.clips.borrow()[n].clone();
                if let Some(chosen) = &mut *self.chosen.borrow_mut() {
                    match chosen.iter().position(|c| *c == clip) {
                        Some(at) => drop(chosen.remove(at)),
                        None => chosen.push(clip),
                    }
                }
            }
            Delete(n) if deleting == Some(n) => {
                let clip = self.clips.borrow()[n].clone();
                *self.error.borrow_mut() = delete(&files_of(&clip)).err().unwrap_or_default();
                self.look_for_clips();
                self.focus.set(None);
            }
            Delete(n) => self.deleting.set(Some(n)),
            // No need to ask, because another one can be made.
            DeleteCopy(n) => {
                let copy = crate::small::copy_name(&self.clips.borrow()[n]);
                *self.error.borrow_mut() = delete(&[copy]).err().unwrap_or_default();
                self.look_for_copies();
                self.hover.set(None);
                self.focus.set(None);
            }
            Minimize => {
                let _ = unsafe { ShowWindow(self.window, SW_MINIMIZE) };
            }
            Maximize => {
                let to = if unsafe { IsZoomed(self.window) }.as_bool() { SW_RESTORE } else { SW_MAXIMIZE };
                let _ = unsafe { ShowWindow(self.window, to) };
                // The button moved away from the mouse.
                self.hover.set(None);
            }
            Close => self.close(),
            // Back to what is saved. The window stays open, like after saving.
            Cancel => {
                self.draft.borrow_mut().config = self.original.borrow().clone();
                self.error.borrow_mut().clear();
                // The button is gone now.
                self.focus.set(None);
                self.hover.set(None);
            }
            Save => self.save(),
            SaveNow => crate::ask(crate::SAVE),
            RecordNow => crate::ask(crate::RECORD),
            // The app starts again for it.
            Power if self.changed() => *self.error.borrow_mut() = "Save or cancel your changes first.".into(),
            Power => crate::ask(crate::ON_OFF),
            Trim(n) => {
                let clip = self.clips.borrow()[n].clone();
                let [l, t, r, b] = Layout { sky: false, ..self.layout() }.trim_box().map(|n| n * self.dpi.get() / 96);
                self.trim.replace(Some(Trimmer::new(clip, self.window, [r - l, b - t])));
                self.focus.set(None);
                self.hover.set(None);
            }
            TrimPlay => {
                if let Some(t) = &mut *self.trim.borrow_mut() {
                    t.play();
                }
            }
            Flag(n) => {
                if let Some(t) = &mut *self.trim.borrow_mut() {
                    t.play_mark(n);
                }
            }
            TrimBack => self.stop_trimming(),
            TrimSave => {
                let wanted = self.trim.borrow().as_ref().and_then(|t| {
                    let v = t.view.lock().unwrap();
                    (v.start > 0 || v.stop < v.length).then(|| [v.start.to_string(), v.stop.to_string(), t.clip.display().to_string()])
                });
                if let Some([start, stop, clip]) = wanted {
                    *self.error.borrow_mut() = crate::start_again(&["trim", &start, &stop, &clip]).err().unwrap_or_default();
                    self.stop_trimming();
                }
            }
            Page(n) => {
                self.stop_trimming();
                self.stop_choosing();
                self.page.set(n);
                if n == VIDEO || n == HOTKEYS {
                    self.look_for_monitors();
                }
                if n == SOUND {
                    self.look_for_sound_devices();
                }
                if n == APP {
                    self.total.set(crate::small::total(&self.original.borrow().output));
                }
                if n == CLIPS {
                    self.scroll.set(0);
                    self.look_for_clips();
                }
            }
            Play(n) => {
                let clip = self.clips.borrow()[n].clone();
                crate::open(&clip);
            }
            ForDiscord(n) => {
                let clip = self.clips.borrow()[n].display().to_string();
                if let Err(e) = crate::start_again(&["small", &clip]) {
                    *self.error.borrow_mut() = e;
                }
            }
            Folder => {
                let folder = self.original.borrow().output.clone();
                let _ = std::fs::create_dir_all(&folder);
                crate::open(&folder);
            }
            Browse => {
                let current = self.draft.borrow().config.output.clone();
                // An error here also means the user pressed Cancel.
                if let Ok(folder) = pick_folder(self.window, &current) {
                    self.draft.borrow_mut().config.output = folder;
                }
            }
            SaveKey | RecordKey | OnOffKey | DiscordKey | MicKey | ShotKey | QuickKey => {
                self.error.borrow_mut().clear();
                self.listening.set(Some(item));
            }
            MicDevice if !self.draft.borrow().config.mic => {}
            PcDevice if !self.draft.borrow().config.pc_sound => {}
            Quality | Resolution | Rate | Limit | Corner | Monitor | Storage | PcSound | MicDevice | PcDevice => self.choose(item),
            Games => self.choose_game(),
            _ => self.draft.borrow_mut().step(item, true),
        }
        self.redraw();
    }

    fn stop_choosing(&self) {
        if self.page.get() == CLIPS {
            self.chosen.replace(None);
            self.focus.set(None);
            self.hover.set(None);
            // The bar at the bottom is gone, so the list may end earlier.
            self.scroll_to(self.scroll.get());
        }
    }

    /// Back to the list. The memory for its pictures is given back.
    fn stop_trimming(&self) {
        if self.trim.take().is_some() {
            self.focus.set(None);
            self.hover.set(None);
            self.look_for_clips();
        }
    }

    fn key(&self, vk: VIRTUAL_KEY) {
        if let Some(item) = self.listening.get() {
            return self.new_hotkey(item, vk);
        }
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        match (vk, self.focus.get()) {
            (VK_ESCAPE, _) if self.trim.borrow().is_some() => self.stop_trimming(),
            (VK_ESCAPE, _) if self.chosen.borrow().is_some() => self.stop_choosing(),
            (VK_ESCAPE, _) => return self.close(),
            // shortcut: goes to the next keyframe only when that is within a second, like in Afterglow's own clips.
            (VK_LEFT, Some(TrimStart)) => self.move_end(TrimStart, |v| v.start - SECOND / 2),
            (VK_RIGHT, Some(TrimStart)) => self.move_end(TrimStart, |v| v.start + SECOND * 5 / 4),
            (VK_LEFT, Some(TrimStop)) => self.move_end(TrimStop, |v| v.stop - SECOND / 10),
            (VK_RIGHT, Some(TrimStop)) => self.move_end(TrimStop, |v| v.stop + SECOND / 10),
            (VK_SPACE, None | Some(TrimPlay | TrimStart | TrimStop)) if self.trim.borrow().is_some() => return self.press(TrimPlay),
            (VK_RETURN, Some(TrimPlay)) => return self.press(TrimPlay),
            (VK_TAB, focus) => {
                let items: Vec<_> = self.items().into_iter().map(|(i, _)| i).collect();
                let count = items.len();
                let at = focus.and_then(|f| items.iter().position(|i| *i == f));
                let at = match (at, down(VK_SHIFT)) {
                    (None, false) => 0,
                    (None, true) => count - 1,
                    (Some(n), false) => (n + 1) % count,
                    (Some(n), true) => (n + count - 1) % count,
                };
                self.focus.set(Some(items[at]));
                self.keyboard.set(true);
                if let item @ (Play(_) | Trim(_) | ForDiscord(_) | Delete(_) | DeleteCopy(_)) = items[at] {
                    // Scrolls to it.
                    let layout = self.layout();
                    let [_, t, _, b] = layout.area(item);
                    let by = (b + GAP - layout.bottom()).max(0).min(t - CLIPS_TOP) + (t - CLIPS_TOP).min(0);
                    self.scroll_to(layout.scroll + by);
                }
            }
            (VK_LEFT | VK_RIGHT, Some(item @ (Length | Quality | Monitor | Resolution | Rate | Limit | Corner | Bitrate | MicVolume | PcVolume | OwnVolume | MicDevice | PcDevice | Storage | PcSound))) => {
                self.draft.borrow_mut().step(item, vk == VK_RIGHT)
            }
            (VK_SPACE | VK_RETURN, Some(item @ (Page(_) | SaveNow | RecordNow | Power | Quality | Resolution | Storage | PcSound | Rate | Monitor | MicDevice | PcDevice | Stretch | Hevc | Mouse | Mic | MicFile | DesktopFolder | Limit | Corner | Startup | Auto | SaveKey | RecordKey | OnOffKey | DiscordKey | MicKey | ShotKey | QuickKey | Browse | Play(_) | Trim(_) | Flag(_) | TrimSave | TrimBack | ForDiscord(_) | Delete(_) | DeleteCopy(_) | Select | SelectAll | SelectStop | DeleteSelected | Folder | Games | Cancel | Minimize | Maximize | Close | Save))) => {
                return self.press(item);
            }
            (VK_RETURN, _) if self.trim.borrow().is_none() => return self.save(),
            _ => {}
        }
        self.redraw();
    }

    fn is_quick_key(&self, vk: u32) -> bool {
        let bit = |k: VIRTUAL_KEY, bit: u32| if unsafe { GetKeyState(k.0 as i32) } < 0 { bit } else { 0 };
        let key = &self.original.borrow().quick_key;
        self.listening.get().is_none() && key.vk == vk && key.modifiers == bit(VK_MENU, 1) | bit(VK_CONTROL, 2) | bit(VK_SHIFT, 4)
    }

    fn new_hotkey(&self, item: Item, vk: VIRTUAL_KEY) {
        // Wait for the main key while Ctrl, Alt, Shift or the Windows key is held.
        if matches!(vk, VK_CONTROL | VK_MENU | VK_SHIFT | VK_LWIN | VK_RWIN) {
            return;
        }
        let bit = |k: VIRTUAL_KEY, bit: u32| if unsafe { GetKeyState(k.0 as i32) } < 0 { bit } else { 0 };
        if vk != VK_ESCAPE {
            match config::hotkey_from(bit(VK_MENU, 1) | bit(VK_CONTROL, 2) | bit(VK_SHIFT, 4), vk.0 as u32) {
                Ok(key) => {
                    let warning = if key.takes_a_key() { format!("Afterglow takes {} for itself now. It won't work in games or for typing.", key.text) } else { String::new() };
                    let mut draft = self.draft.borrow_mut();
                    *match item {
                        SaveKey => &mut draft.config.save_key,
                        RecordKey => &mut draft.config.record_key,
                        DiscordKey => &mut draft.config.discord_key,
                        MicKey => &mut draft.config.mic_key,
                        ShotKey => &mut draft.config.shot_key,
                        QuickKey => &mut draft.config.quick_key,
                        _ => &mut draft.config.on_off_key,
                    } = key;
                    *self.error.borrow_mut() = warning;
                }
                // Keep listening, so another key can be tried right away.
                Err(e) => {
                    *self.error.borrow_mut() = e;
                    return self.redraw();
                }
            }
        }
        self.listening.set(None);
        self.redraw();
    }

    fn check(&self, c: &Config) -> std::result::Result<(), String> {
        // An error is shown on the page where it can be fixed.
        let page = self.page.replace(HOTKEYS);
        let keys = [&c.save_key, &c.record_key, &c.on_off_key, &c.discord_key, &c.shot_key, &c.quick_key, &c.mic_key];
        if (1..keys.len()).any(|i| keys[..i].contains(&keys[i])) {
            return Err("The hotkeys must be different from each other.".into());
        }
        // The last one is not taken without a microphone.
        for Hotkey { text, modifiers, vk } in keys.into_iter().take(if c.mic { 7 } else { 6 }) {
            // The app's own hotkeys are off while this window is open, so a failure means another app.
            unsafe {
                RegisterHotKey(Some(self.window), 1, HOT_KEY_MODIFIERS(*modifiers), *vk)
                    .map_err(|_| format!("{text} is already used by another app. Pick another."))?;
                let _ = UnregisterHotKey(Some(self.window), 1);
            }
        }
        self.page.set(APP);
        std::fs::create_dir_all(&c.output).map_err(|e| format!("Cannot use that folder: {e}"))?;
        self.page.set(page);
        Ok(())
    }

    fn save(&self) {
        let mut config = self.draft.borrow().config.clone();
        // Nothing changed, so there is no reason to clear the replay.
        if !self.changed() {
            return;
        }
        if let Some(size) = self.new_size(&config) {
            config.window_size = size;
        }
        // The hotkey may have changed it meanwhile. One that was just turned on should be heard.
        config.mic_muted = self.original.borrow().mic && MUTED.load(Ordering::Relaxed);
        match self.check(&config).and_then(|()| config::save(&self.file, &config)) {
            // The window stays open, so more can be changed.
            Ok(()) => {
                self.error.borrow_mut().clear();
                self.draft.borrow_mut().config = config.clone();
                self.original.replace(config);
                // The button is gone now.
                self.focus.set(None);
                self.hover.set(None);
                if self.page.get() == CLIPS {
                    self.look_for_clips();
                }
                (self.on_done)(true);
            }
            Err(e) => *self.error.borrow_mut() = e,
        }
        self.redraw();
    }

    /// The size to remember, if it changed. Filling the screen is not remembered, also when it is minimized from there.
    fn new_size(&self, c: &Config) -> Option<(u32, u32)> {
        let at = self.layout();
        let size = (at.width as u32, at.height as u32);
        (size != c.window_size && !unsafe { IsZoomed(self.window).as_bool() || IsIconic(self.window).as_bool() }).then_some(size)
    }

    /// Draws everything in the scale of another monitor, where Windows wants the window in `to`.
    fn rescale(&self, dpi: i32, to: RECT) {
        unsafe {
            let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromRect(&to, MONITOR_DEFAULTTONEAREST), &mut screen);
            let desk = screen.rcWork;
            self.dpi.set(fitting(dpi, &desk));
            for f in self.fonts.replace(make_fonts(self.dpi.get())) {
                let _ = DeleteObject(f.into());
            }
            // Made again in the new size.
            self.pictures.lock().unwrap().clear();
            self.small.borrow_mut().clear();
            let (width, height) = ((to.right - to.left).min(desk.right - desk.left), (to.bottom - to.top).min(desk.bottom - desk.top));
            let _ = SetWindowPos(self.window, None, to.left, to.top, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        self.scroll_to(self.scroll.get());
        self.redraw();
    }

    fn close(&self) {
        // Only the size, so everything else in the file stays as it was.
        if let Ok(mut c) = config::load(&self.file, false) {
            if let Some(size) = self.new_size(&c) {
                c.window_size = size;
                let _ = config::save(&self.file, &c);
            }
        }
        FORM.set(None);
        unsafe {
            let _ = DestroyWindow(self.window);
            for f in self.fonts.get() {
                let _ = DeleteObject(f.into());
            }
            GdiplusShutdown(self.gdi_plus);
        }
        (self.on_done)(false);
    }
}

/// A clip and what belongs to it.
fn files_of(clip: &Path) -> [PathBuf; 4] {
    let [game, microphone] = crate::mp4::part_names(clip);
    [clip.into(), crate::small::copy_name(clip), game, microphone]
}

/// Deletes the files that are there, for good. Stops at the first that can't be deleted, so a clip that is open keeps
/// what belongs to it.
fn delete(files: &[PathBuf]) -> std::result::Result<(), String> {
    for file in files.iter().filter(|f| f.exists()) {
        std::fs::remove_file(file).map_err(|_| "Could not delete it. Close it in other apps and try again.")?;
    }
    Ok(())
}

fn pick_folder(owner: HWND, current: &Path) -> Result<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(current), None) {
            let _ = dialog.SetFolder(&item);
        }
        dialog.Show(Some(owner))?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let text = name.to_string().unwrap_or_default();
        CoTaskMemFree(Some(name.0 as _));
        Ok(text.into())
    }
}

extern "system" fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let default = || unsafe { DefWindowProcW(window, message, wparam, lparam) };
    match message {
        WM_NCCALCSIZE if wparam.0 != 0 => return LRESULT(0),
        // -1 keeps Windows from drawing the hidden frame.
        WM_NCACTIVATE => return unsafe { DefWindowProcW(window, message, wparam, LPARAM(-1)) },
        _ => {}
    }
    let Some(f) = form() else { return default() };
    match message {
        WM_PAINT => {
            f.cover();
            f.paint();
        }
        WM_PLAYS => f.redraw_played(),
        WM_ERASEBKGND => return LRESULT(1),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = f.point(lparam);
            f.field.borrow_mut().click(x as f32, y as f32);
            f.stir();
            f.mouse_down((x, y));
        }
        WM_MOUSEMOVE => {
            f.pointer.set(Some(f.point(lparam)));
            f.stir();
            f.mouse_move(f.point(lparam));
        }
        // Over the part that moves the window.
        WM_NCMOUSEMOVE => {
            f.stir();
            return default();
        }
        WM_TIMER if wparam.0 == MOVING => f.drift(),
        WM_MOUSELEAVE => {
            if crate::testing().is_none() {
                f.pointer.set(None);
            }
            f.hover.set(None);
            f.rest_on(None);
            f.redraw();
        }
        WM_MOUSEWHEEL => {
            f.hover.set(None);
            f.scroll_to(f.scroll.get() - (wparam.0 >> 16) as i16 as i32 * 80 / 120);
        }
        WM_TIMER => {
            let _ = unsafe { KillTimer(Some(window), 1) };
            f.resting.set((f.resting.get().0, true));
            f.redraw();
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => f.mouse_up(),
        // The app's own hotkeys are off in this window, but this one is tried out here. Holding the key repeats it.
        WM_KEYDOWN | WM_SYSKEYDOWN if f.is_quick_key(wparam.0 as u32) => {
            if lparam.0 & 1 << 30 == 0 {
                crate::ask(crate::QUICK);
            }
        }
        WM_KEYDOWN => {
            f.rest_on(None);
            f.key(VIRTUAL_KEY(wparam.0 as u16))
        }
        // Alt combinations and F10 arrive here. Alt+F4 still closes the window otherwise.
        WM_SYSKEYDOWN if f.listening.get().is_some() => f.key(VIRTUAL_KEY(wparam.0 as u16)),
        WM_ACTIVATE => {
            let active = wparam.0 & 0xFFFF != 0;
            (f.on_active)(active);
            // Something may have been plugged in meanwhile.
            if active && [VIDEO, HOTKEYS].contains(&f.page.get()) {
                f.look_for_monitors();
                f.redraw();
            }
            if active && f.page.get() == SOUND {
                f.look_for_sound_devices();
                f.redraw();
            }
            // A clip may have been saved or deleted meanwhile.
            if active && f.page.get() == CLIPS {
                f.look_for_clips();
                f.redraw();
            }
            return default();
        }
        WM_KILLFOCUS => {
            f.listening.set(None);
            f.redraw();
        }
        WM_SIZE if wparam.0 as u32 != SIZE_MINIMIZED => {
            f.size.set((lparam.0 as u16 as i32, (lparam.0 >> 16) as u16 as i32));
            f.scroll_to(f.scroll.get());
            f.redraw();
        }
        WM_GETMINMAXINFO => {
            let limits = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
            limits.ptMinTrackSize = POINT { x: MIN.0 * f.dpi.get() / 96, y: MIN.1 * f.dpi.get() / 96 };
            // Without this a full window would cover the taskbar.
            let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if unsafe { GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut screen) }.as_bool() {
                let (all, work) = (screen.rcMonitor, screen.rcWork);
                limits.ptMaxPosition = POINT { x: work.left - all.left, y: work.top - all.top };
                limits.ptMaxSize = POINT { x: work.right - work.left, y: work.bottom - work.top };
            }
        }
        // The edges resize the window. The header moves it, except for its buttons.
        WM_NCHITTEST => {
            let mut corner = RECT::default();
            let _ = unsafe { GetWindowRect(window, &mut corner) };
            let (x, y) = (lparam.0 as i16 as i32 - corner.left, (lparam.0 >> 16) as i16 as i32 - corner.top);
            let full = unsafe { IsZoomed(window) }.as_bool();
            let edge = if full { 0 } else { EDGE * f.dpi.get() / 96 };
            let (left, right) = (x < edge, x >= corner.right - corner.left - edge);
            let (top, bottom) = (y < edge, y >= corner.bottom - corner.top - edge);
            let side = match (left, right, top, bottom) {
                (true, _, true, _) => HTTOPLEFT,
                (_, true, true, _) => HTTOPRIGHT,
                (true, _, _, true) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (true, ..) => HTLEFT,
                (_, true, ..) => HTRIGHT,
                (_, _, true, _) => HTTOP,
                (_, _, _, true) => HTBOTTOM,
                _ => 0,
            };
            if side != 0 {
                return LRESULT(side as isize);
            }
            let point = (x * 96 / f.dpi.get(), y * 96 / f.dpi.get());
            let header = point.1 < f.layout().header() && f.hit(point).is_none();
            return LRESULT(if header { HTCAPTION } else { HTCLIENT } as isize);
        }
        // It is on a monitor with another scale now.
        WM_DPICHANGED => f.rescale(wparam.0 as u16 as i32, unsafe { *(lparam.0 as *const RECT) }),
        WM_TRIMMED if f.page.get() == CLIPS => f.look_for_clips(),
        WM_CLOSE => f.close(),
        _ => return default(),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_have_a_game_and_a_size() {
        let folder = Path::new("D:\\Clips");
        assert_eq!(game_of(Path::new("D:\\Clips\\VALORANT\\a.mp4"), folder), Some("VALORANT".into()));
        assert_eq!(game_of(Path::new("D:\\Clips\\a.mp4"), folder), None);
        assert_eq!([300_000, 50 << 20, 1500 << 20].map(file_size), ["1 MB", "50 MB", "1.5 GB"]);
    }

    #[test]
    fn every_setting_is_explained_at_its_own_name() {
        for (width, height) in [MIN, (WIDTH, HEIGHT), (1400, 900)] {
            let at = Layout { width, height, footer: false, ..NORMAL };
            for page in [VIDEO, SOUND, HOTKEYS, APP] {
                let items: Vec<_> = ITEMS.iter().filter(|i| i.1 == page).map(|i| i.0).collect();
                let areas: Vec<_> = items.iter().flat_map(|i| [at.name_area(*i), at.area(*i)]).collect();
                assert!(items.iter().all(|i| about(*i).is_some()));
                for (n, a) in areas.iter().enumerate() {
                    assert!(a[0] < a[2] && a[1] < a[3], "{:?}", items[n / 2]);
                    for b in &areas[..n] {
                        assert!(a[0] >= b[2] || b[0] >= a[2] || a[1] >= b[3] || b[1] >= a[3], "{:?} overlaps", items[n / 2]);
                    }
                }
            }
        }
    }

    const NORMAL: Layout = Layout { width: WIDTH, height: HEIGHT, scroll: 0, footer: true, cut: (0.0, 1.0), sky: true, on: true };

    #[test]
    fn clip_names_split_into_game_and_time() {
        let read = |name| name_and_time(name, (2027, 1, 1));
        assert_eq!(read("My Game 2027-01-01 08-36-38"), Some(("My Game", "Today  08:36".into())));
        assert_eq!(read("My Game 2026-12-31 08-36-38"), Some(("My Game", "Yesterday  08:36".into())));
        assert_eq!(read("My Game 2026-12-28 08-36-38"), Some(("My Game", "Dec 28, 2026  08:36".into())));
        assert_eq!(read("My Game 2026-12-28 08-36-38 trimmed"), Some(("My Game", "Trimmed  Dec 28".into())));
        assert_eq!(read("My Game 2027-01-01 08-36-38 trimmed (2)"), Some(("My Game", "Trimmed  Today".into())));
        for renamed in ["my best ace", "ace", "a 2026-00-10 08-36-38", "a 2026-13-10 08-36-38", "a b-c-d 1-2-3", ""] {
            assert_eq!(read(renamed), None, "{renamed}");
        }
        assert_eq!(days((2028, 3, 1)) - days((2028, 2, 28)), 2);
        assert_eq!(days((2027, 3, 1)) - days((2027, 2, 28)), 1);
    }

    fn draft() -> Draft {
        let key = |vk| config::hotkey_from(2, vk).unwrap();
        Draft::new(&Config {
            replay_seconds: 60,
            bitrate_mbps: 26,
            fps: 60,
            monitor: String::new(),
            video_size: Some((1920, 1080)),
            stretch: true,
            hevc: false,
            mouse: true,
            drive: false,
            pc_sound: true,
            game_only: false,
            pc_volume: 100,
            mic: false,
            mic_muted: false,
            mic_volume: 100,
            mic_device: String::new(),
            output_device: String::new(),
            mic_file: false,
            own_volume: 100,
            save_key: key(0x46),
            record_key: key(0x78),
            on_off_key: key(0x77),
            discord_key: key(0x76),
            mic_key: key(0x75),
            shot_key: key(0x7A),
            quick_key: key(0xC0),
            corner: "all".into(),
            autostart: false,
            autostart_on: false,
            auto_on_off: false,
            output: "X:\\clips".into(),
            desktop_folder: false,
            clips_limit: 50,
            window_size: (1000, 700),
        })
    }

    #[test]
    fn arrows_go_to_the_nearest_choice_and_stop_at_the_ends() {
        let mut d = draft();
        assert_eq!(d.label(Quality), "Custom");
        d.step(Quality, true);
        assert_eq!((d.config.bitrate_mbps, d.label(Quality)), (28, "High".into()));
        d.step(Quality, false);
        assert_eq!(d.config.bitrate_mbps, 20);
        for _ in 0..5 {
            d.step(Rate, true);
        }
        assert_eq!(d.config.fps, 240);
    }

    #[test]
    fn resolutions_run_from_in_game_to_4k() {
        let mut d = draft();
        d.config.video_size = None;
        let mut names = vec![d.label(Resolution)];
        for _ in 0..5 {
            d.step(Resolution, true);
            names.push(d.label(Resolution));
        }
        assert_eq!(names, ["In-game", "720p", "1080p", "1440p", "4K", "4K"]);
    }

    #[test]
    fn wide_screens_get_their_own_sizes() {
        assert_eq!(sizes((1568, 1080)), SIZES);
        let names: Vec<_> = sizes((3440, 1440)).into_iter().map(size_name).collect();
        assert_eq!(names, ["In-game", "720p", "1080p", "1440p", "1080p wide", "1440p wide", "4K"]);
        assert_eq!(sizes((5120, 1440)).len(), 6, "too wide for the encoder at 1440p");
    }

    #[test]
    fn stretch_works_with_every_fixed_size() {
        let mut d = draft();
        d.config.video_size = Some((3840, 2160));
        d.step(Stretch, true);
        assert!(!d.config.stretch);
        d.config.video_size = None;
        d.step(Stretch, true);
        assert!(!d.config.stretch, "not used with In-game");
    }

    #[test]
    fn sliders_stay_in_range() {
        let mut d = draft();
        for (item, range) in [(Length, config::SECONDS), (Bitrate, BITRATES)] {
            let (left, right) = NORMAL.track(item);
            for (x, value) in [(-500, range.start()), (left, range.start()), (right, range.end()), (9999, range.end())] {
                d.slide(item, x, (left, right));
                assert_eq!(if item == Length { d.config.replay_seconds } else { d.config.bitrate_mbps }, *value);
            }
        }
        d.slide(Length, 9999, (0, 100));
        d.step(Length, true);
        assert_eq!(d.label(Length), "20:00");
        let (left, right) = NORMAL.track(Length);
        for x in left..right {
            d.slide(Length, x, (left, right));
            assert_eq!(d.config.replay_seconds % 5, 0);
        }
    }

    #[test]
    fn microphones_start_with_the_windows_default() {
        let mut d = draft();
        d.microphones = vec![("1".into(), "One".into()), ("2".into(), "Two".into())];
        d.step(MicDevice, true);
        assert_eq!(d.label(MicDevice), "Windows default", "the microphone is off");
        d.config.mic = true;
        let names = [true, true, true, false, false, false].map(|up| {
            d.step(MicDevice, up);
            d.label(MicDevice)
        });
        assert_eq!(names, ["One", "Two", "Two", "One", "Windows default", "Windows default"]);
        d.config.mic_device = "gone".into();
        assert_eq!(d.label(MicDevice), "Not plugged in");
        d.step(MicDevice, true);
        assert_eq!(d.label(MicDevice), "One");
    }

    #[test]
    fn pc_sound_goes_from_everything_to_off() {
        let mut d = draft();
        let seen = [true, true, true, false, false, false].map(|up| {
            d.step(PcSound, up);
            (d.label(PcSound), d.config.pc_sound, d.config.game_only)
        });
        let [all, game, off] = [("Everything".into(), true, false), ("Game only".into(), true, true), ("Off".into(), false, false)];
        assert_eq!(seen, [game.clone(), off.clone(), off, game, all.clone(), all]);
    }

    #[test]
    fn started_with_windows_it_waits_for_a_game_only_when_games_turn_it_on() {
        let mut d = draft();
        let seen = [Startup, Auto, Auto, Startup].map(|item| {
            d.step(item, true);
            (d.config.autostart, d.config.autostart_on)
        });
        assert_eq!((seen[0], seen[1], seen[2], seen[3].0), ((true, true), (true, false), (true, true), false));
    }

    #[test]
    fn pc_volume_needs_the_sound_of_the_pc() {
        let mut d = draft();
        d.config.pc_sound = false;
        d.slide(PcVolume, 0, (0, 100));
        assert_eq!(d.label(PcVolume), "100%", "nothing is recorded");
        d.config.pc_sound = true;
        d.slide(PcVolume, 9999, (0, 100));
        assert_eq!(d.label(PcVolume), "200%");
    }

    #[test]
    fn every_choice_of_a_list_can_be_picked() {
        let mut d = draft();
        for item in [Quality, Resolution, Storage, PcSound, Rate] {
            for (id, name) in d.choices(item).0 {
                d.choose(item, &id);
                assert_eq!((d.label(item), d.choices(item).1), (name, id));
            }
        }
        d.config.bitrate_mbps = 33;
        assert_eq!(d.choices(Quality).1, "Custom", "nothing is marked");
    }

    #[test]
    fn an_open_clip_keeps_its_other_files() {
        use std::os::windows::fs::OpenOptionsExt;
        let files = ["clip", "copy", "missing"].map(|n| std::env::temp_dir().join(format!("afterglow-delete-{}-{n}", std::process::id())));
        for file in &files[..2] {
            std::fs::write(file, "x").unwrap();
        }
        let open = std::fs::OpenOptions::new().read(true).share_mode(0).open(&files[0]).unwrap();
        assert!(delete(&files).is_err());
        assert!(files[1].exists());
        drop(open);
        delete(&files).unwrap();
        assert!(files.iter().all(|f| !f.exists()));
    }

    #[test]
    fn lists_start_with_the_one_chosen_in_windows() {
        let mut d = draft();
        d.monitors = vec![("1".into(), "One".into())];
        let (all, current) = d.choices(Monitor);
        assert_eq!(all, [("", "Main monitor"), ("1", "One")].map(|(id, name)| (id.into(), name.into())));
        assert_eq!(current, "");
        d.choose(Monitor, "1");
        assert_eq!((d.label(Monitor), d.label(MicDevice)), ("One".into(), "Windows default".into()));
        assert_eq!(d.choices(MicDevice).0.len(), 1);
        d.others = vec![("2".into(), "Tall".into())];
        assert_eq!((d.choices(Corner).0.len(), d.label(Corner)), (4, "Every monitor".into()));
        d.step(Corner, true);
        assert_eq!(d.config.corner, "main");
        d.step(Corner, true);
        d.step(Corner, true);
        assert_eq!((d.config.corner.as_str(), d.label(Corner)), ("2", "Tall".into()));
        d.choose(Corner, "off");
        assert_eq!(d.label(Corner), "Never");
        d.outputs = vec![("3".into(), "Headset".into())];
        d.choose(PcDevice, "3");
        assert_eq!((d.label(PcDevice), d.config.mic_device.as_str()), ("Headset".into(), ""));
        assert_eq!(d.choices(Rate).1, "60");
        d.choose(Rate, "50");
        assert_eq!((d.config.fps, d.label(Rate)), (50, "50 FPS".into()));
    }

    #[test]
    fn microphone_volume_needs_the_microphone_on() {
        let mut d = draft();
        d.slide(MicVolume, 9999, (0, 100));
        assert_eq!(d.label(MicVolume), "100%");
        d.step(Mic, true);
        d.slide(MicVolume, 9999, (0, 100));
        d.step(MicVolume, true);
        assert_eq!(d.label(MicVolume), "300%");
        d.slide(MicVolume, 0, (0, 100));
        assert_eq!(d.label(MicVolume), "0%");
        d.slide(OwnVolume, 52, (0, 100));
        assert_eq!(d.label(OwnVolume), "50%");
        d.slide(OwnVolume, 0, (0, 100));
        assert_eq!(d.label(OwnVolume), "Off");
    }

    #[test]
    fn the_length_is_said_in_words() {
        assert_eq!([60, 30, 300, 95].map(spoken), ["minute", "30 seconds", "5 minutes", "1:35"]);
    }

    /// Checks that none of them are on each other or outside of the window.
    fn apart(at: Layout, items: &[Item]) {
        let areas: Vec<_> = items.iter().map(|i| (i, at.area(*i))).collect();
        for (n, (a, [l, t, r, b])) in areas.iter().enumerate() {
            assert!(*l >= 0 && *t >= 0 && l < r && t < b && *r <= at.width, "{a:?}");
            for (c, [l2, t2, r2, b2]) in &areas[n + 1..] {
                assert!(r <= l2 || r2 <= l || b <= t2 || b2 <= t, "{a:?} overlaps {c:?} at {}x{}", at.width, at.height);
            }
        }
    }

    #[test]
    fn controls_do_not_overlap() {
        for (width, height) in [MIN, (WIDTH, HEIGHT), (1100, 900), (2560, 1400)] {
            for on in [true, false] {
                let at = Layout { width, height, on, ..NORMAL };
                let top: Vec<Item> = (0..PAGES.len()).map(Page).chain([Minimize, Maximize, Close]).collect();
                let bottom = [Cancel, Save];
                // The sky and the clips.
                let buttons: &[Item] = if on { &[SaveNow, RecordNow, Power] } else { &[Power] };
                apart(at, &[&top[..], &bottom, buttons, &[Games, Select, Folder]].concat());
                apart(at, &[SelectAll, SelectStop, DeleteSelected]);
                assert!(at.area(Folder)[1] >= SKY_HEIGHT && at.area(Folder)[3] <= at.card(0)[1]);
                assert!(at.area(Power)[3] < SKY_HEIGHT - 20);
                // The icons are on top of their own card, so the cards are checked apart.
                apart(at, &(0..6).map(Play).collect::<Vec<_>>());
                apart(at, &(0..6).flat_map(|n| [Trim(n), ForDiscord(n), Delete(n), DeleteCopy(n)]).collect::<Vec<_>>());
                // The settings, between the pages and the buttons at the bottom.
                let at = Layout { sky: false, ..at };
                for page in [VIDEO, SOUND, HOTKEYS, APP] {
                    let items: Vec<_> = ITEMS.iter().filter(|i| i.1 == page).map(|i| i.0).collect();
                    apart(at, &[top.clone(), bottom.to_vec(), items.clone()].concat());
                    for i in items {
                        assert!(at.area(i)[1] > HEADER_HEIGHT && at.area(i)[3] <= at.bottom(), "{i:?}");
                        // No title is on it or on its name.
                        for (column, t, title) in PAGES[page].1 {
                            let (l, r) = at.column(*column);
                            for a in [at.area(i), at.name_area(i)] {
                                assert!(a[0] >= r || a[2] <= l || a[1] >= t + 28 || a[3] <= *t, "{i:?} is on {title}");
                            }
                        }
                    }
                }
                // The ends of a clip stay apart, also when they are at the same place.
                let trimming = Layout { cut: (0.5, 0.5), ..at };
                apart(trimming, &[top.clone(), bottom.to_vec(), vec![TrimPlay, TrimStart, TrimStop, TrimBack, TrimSave]].concat());
                assert!(trimming.trim_box()[3] > 250 && trimming.area(TrimSave)[3] <= at.bottom());
                // The last clip can be scrolled into view, and the sky never covers it.
                let at = Layout { sky: true, ..at };
                let end = Layout { scroll: at.max_scroll(50), ..at };
                assert!(end.card(49)[3] <= end.bottom() && end.card(49)[1] >= end.header());
            }
        }
    }
}
