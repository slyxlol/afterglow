#![windows_subsystem = "windows"]

mod audio;
mod buffer;
mod config;
mod drive;
mod duplicate;
mod encoder;
mod field;
mod game;
mod glass;
mod marks;
mod menu;
mod mp4;
mod nvidia;
mod pack;
mod pointer;
mod radial;
mod report;
mod scale;
mod screens;
mod settings;
mod shot;
mod small;
mod sound;
mod toast;
mod trim;
mod video;

use buffer::{Buffer, Shared};
use config::Config;
use game::Game;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread::JoinHandle;
use toast::Look;
use windows::Win32::Foundation::*;
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
use windows::Win32::System::SystemInformation::{GetLocalTime, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

const WM_TRAY: u32 = WM_APP + 1;
const WM_NOTICE: u32 = WM_APP + 2;
/// With 1 when new settings were saved, and 0 when the window closed.
const WM_SETTINGS_DONE: u32 = WM_APP + 3;
const WM_SETTINGS_ACTIVE: u32 = WM_APP + 4;

// Shared by the hotkeys and the tray menu.
pub const SAVE: usize = 1;
pub const RECORD: usize = 2;
const FOLDER: usize = 3;
const SETTINGS: usize = 4;
const QUIT: usize = 5;
pub const ON_OFF: usize = 6;
const SMALL: usize = 7;
const MIC: usize = 9;
const SHOT: usize = 10;
/// The quick menu, and what only it can do.
pub const QUICK: usize = 11;
const SAVE_SHORT: usize = 12;
const BOOKMARK: usize = 13;
const LATEST: usize = 14;
/// The quick menu peeks out of the corner.
const PEEK: usize = 15;
/// The timer that gives back start-up memory.
const TRIM: usize = 2;
/// The timer that looks whether the mouse is pushed into the corner.
const CORNER: usize = 3;
/// Whether this process records. Turning it on or off starts another one.
pub static ON: AtomicBool = AtomicBool::new(false);
/// Whether everything is being recorded to a file now.
pub static ROLLING: AtomicBool = AtomicBool::new(false);

// In icon/app.res.
const ICON_ON: usize = 3;
const ICON_OFF: usize = 4;

/// Current time in 100 ns units, on the same clock the sound device uses.
pub fn now() -> i64 {
    static FREQUENCY: OnceLock<i64> = OnceLock::new();
    unsafe {
        let frequency = *FREQUENCY.get_or_init(|| {
            let mut f = 0;
            let _ = QueryPerformanceFrequency(&mut f);
            f
        });
        let mut ticks = 0;
        let _ = QueryPerformanceCounter(&mut ticks);
        (ticks as i128 * buffer::SECOND as i128 / frequency as i128) as i64
    }
}

/// Where this app is now. It can be moved to another folder while it runs, and Rust only knows where it was started.
pub fn own_path() -> std::io::Result<PathBuf> {
    let started = std::env::current_exe()?;
    // Also after an update: the new app is there then, and this one has another name.
    if started.exists() {
        return Ok(started);
    }
    let (mut name, mut length) = ([0; 1024], 1024);
    unsafe { QueryFullProcessImageNameW(GetCurrentProcess(), PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut length)? };
    Ok(String::from_utf16_lossy(&name[..length as usize]).into())
}

fn app_folder() -> PathBuf {
    own_path().ok().and_then(|p| p.parent().map(Into::into)).unwrap_or_default()
}

/// Appends to log.txt next to the app, with the time.
pub fn log(text: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(report::log_file()) {
        let t = unsafe { GetLocalTime() };
        let line = format!("{}-{:02}-{:02} {:02}:{:02}:{:02}  {text}\n", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
        // In one go, or lines written at the same moment get mixed.
        let _ = f.write_all(line.as_bytes());
    }
}

/// Keeps the newest lines of a log that got long: enough for about 6 hours of playing.
fn trim_log(file: &Path) {
    const MOST: usize = 128 * 1024;
    let Ok(text) = std::fs::read(file) else { return };
    if text.len() > MOST {
        let rest = &text[text.len() - MOST / 2..];
        let line = rest.iter().position(|b| *b == b'\n').map_or(0, |n| n + 1);
        let _ = std::fs::write(file, &rest[line..]);
    }
}

/// A message for the user, sent from a worker thread to the window.
struct Notice {
    title: &'static str,
    /// The saved files when `ok`, one per line.
    text: String,
    ok: bool,
    recording_ended: bool,
}

#[derive(Clone, Copy)]
struct Window(HWND);
// Only used with PostMessageW, which any thread may call.
unsafe impl Send for Window {}

impl Window {
    fn notify(self, notice: Notice) {
        log(&format!("{}: {}", notice.title, notice.text));
        let raw = Box::into_raw(Box::new(notice));
        unsafe {
            if PostMessageW(Some(self.0), WM_NOTICE, WPARAM(0), LPARAM(raw as isize)).is_err() {
                drop(Box::from_raw(raw));
            }
        }
    }
}

struct App {
    window: Window,
    /// Off only shows the tray icon: nothing is captured, and only the hotkeys for on/off, Discord and the quick menu are taken.
    on: bool,
    config: Config,
    shared: Shared,
    recording: bool,
    /// Files still being written. Quitting waits for them.
    writers: Vec<JoinHandle<()>>,
    /// Recording, on, off.
    icons: [HICON; 3],
    /// The game that was seen while on. When it closes, Afterglow turns off.
    game: Option<Game>,
    /// The process of a game the user turned Afterglow off in, so it stays off.
    skip: u32,
    /// Why the screen could not be captured, for when that is also why a replay is missing.
    problem: String,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// The hidden window of the app. Another one takes its place when new settings were saved.
    static WINDOW: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    /// Set when new settings were saved, to start again with them.
    static RESTART: Cell<bool> = const { Cell::new(false) };
    /// Set to start the app again, turned the other way.
    static SWITCH: Cell<bool> = const { Cell::new(false) };
    /// The next `App::skip`.
    static SKIP: Cell<u32> = const { Cell::new(0) };
}

impl App {
    fn write_in_background(&mut self, work: impl FnOnce(Window) + Send + 'static) {
        self.writers.retain(|w| !w.is_finished());
        let window = self.window;
        self.writers.push(std::thread::spawn(move || {
            start_com();
            work(window);
        }));
    }

    /// The game being played, also while the user is briefly in another window.
    fn playing(&self) -> Option<Game> {
        game::current().or(self.game.filter(Game::is_running))
    }

    /// The folder and the start of the name for a new file: sorted by game when there is one.
    fn place(&self, kind: &str) -> (PathBuf, String) {
        let folder = &self.config.output;
        match self.playing().and_then(|g| g.name()) {
            Some(name) if kind == "Replay" => (folder.join(&name), name),
            Some(name) => (folder.join(&name), format!("{name} {}", kind.to_lowercase())),
            None if self.config.desktop_folder => (folder.join("Desktop"), kind.into()),
            None => (folder.clone(), kind.into()),
        }
    }

    /// Answers the key at once. The clip is safe from here on, but writing it can take seconds.
    fn saving(&self, text: &'static str) {
        let volume = self.config.own_volume;
        std::thread::spawn(move || sound::play(sound::SAVED, volume));
        toast::show(text, Look::On, None);
    }

    fn nothing_yet(&self, title: &'static str) {
        let text = if self.problem.is_empty() { "Nothing captured yet".into() } else { self.problem.clone() };
        self.window.notify(Notice { title, text, ok: false, recording_ended: false });
    }

    fn take_screenshot(&mut self) {
        if !self.shared.lock().unwrap().has_video() {
            return self.nothing_yet("Screenshot not saved");
        }
        let volume = self.config.own_volume;
        std::thread::spawn(move || sound::play(sound::SAVED, volume));
        // There is no notification before it is saved, or it would be in the picture.
        let (folder, kind) = self.place("Screenshot");
        let shape = self.config.video_size.filter(|_| self.config.stretch);
        let window = self.window;
        *video::SHOT.lock().unwrap() = Some(Box::new(move |shot| {
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
            let save = || -> Result<PathBuf> {
                let path = mp4::new_path(&folder, &kind, "png")?;
                shot?.save(&path, shape)?;
                Ok(path)
            };
            window.notify(match save() {
                Ok(p) => Notice { title: "Screenshot saved", text: p.display().to_string(), ok: true, recording_ended: false },
                Err(e) => Notice { title: "Screenshot not saved", text: e.message().to_string(), ok: false, recording_ended: false },
            });
        }));
    }

    /// Saves the replay, or only its last seconds.
    fn save_replay(&mut self, last: Option<u32>) {
        let Some(mut snapshot) = self.shared.lock().unwrap().snapshot() else {
            return self.nothing_yet("Replay not saved");
        };
        if let Some(seconds) = last {
            snapshot = snapshot.last(seconds);
        }
        self.saving("Saving replay");
        let (folder, kind) = self.place("Replay");
        self.write_in_background(move |window| {
            // Low priority, so writing the file does not disturb the game.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            }
            window.notify(match mp4::save_replay(&folder, &kind, snapshot) {
                Ok(p) => Notice { title: "Replay saved", text: p.display().to_string(), ok: true, recording_ended: false },
                Err(text) => Notice { title: "Replay not saved", text, ok: false, recording_ended: false },
            });
        });
    }

    fn toggle_recording(&mut self) {
        if self.recording {
            self.recording = false;
            self.shared.lock().unwrap().stop_recording();
            self.saving("Saving recording");
        } else {
            self.recording = true;
            let volume = self.config.own_volume;
            std::thread::spawn(move || sound::play(sound::ON, volume));
            toast::show("Recording started", Look::On, None);
            let (sender, events) = mpsc::channel();
            self.shared.lock().unwrap().start_recording(sender);
            let (folder, kind) = self.place("Recording");
            self.write_in_background(move |window| {
                window.notify(match mp4::record(&folder, &kind, events) {
                    Ok(files) => {
                        let names: Vec<_> = files.iter().map(|p| p.display().to_string()).collect();
                        Notice {
                            title: "Recording saved",
                            text: names.join("\n"),
                            ok: !files.is_empty(),
                            recording_ended: false,
                        }
                    }
                    Err(text) => Notice { title: "Recording stopped", text, ok: false, recording_ended: true },
                });
            });
        }
        self.tray(NIM_MODIFY, None);
    }

    /// Marks the moment at which the quick menu was opened. The clips that have it in them remember it.
    fn bookmark(&self) {
        if !self.shared.lock().unwrap().has_video() {
            return self.nothing_yet("No bookmark");
        }
        marks::add(radial::OPENED.load(Ordering::Relaxed));
        toast::show(if self.recording { "Bookmarked" } else { "Bookmarked|Save a clip to keep it" }, Look::On, None);
    }

    /// Shows the quick menu, with what is useful now. From the corner it only peeks out first.
    fn quick_menu(&self, corner: bool) {
        use radial::{Bubble, Sign};
        let c = &self.config;
        let bubble = |id, sign, label: &str| Bubble { id, sign, label: label.into() };
        let latest = bubble(LATEST, Sign::Icon('\u{E768}'), "Open latest clip");
        let bubbles = if self.on {
            let mut all = Vec::new();
            if let Some(short) = short_replay(c.replay_seconds) {
                all.push(bubble(SAVE_SHORT, Sign::Text(radial::short(short)), &format!("Save last {short} seconds")));
            }
            let length = match c.replay_seconds {
                60 => "minute".into(),
                s if s % 60 == 0 => format!("{} minutes", s / 60),
                s => format!("{s} seconds"),
            };
            all.push(bubble(SAVE, Sign::Text(radial::short(c.replay_seconds)), &format!("Save last {length}")));
            all.push(if self.recording { bubble(RECORD, Sign::Stop, "Stop recording") } else { bubble(RECORD, Sign::Record, "Start recording") });
            all.push(match c.mic {
                true if c.mic_muted => bubble(MIC, Sign::Icon('\u{EC54}'), "Turn my voice on"),
                true => bubble(MIC, Sign::Icon('\u{E720}'), "Turn my voice off"),
                false => bubble(SHOT, Sign::Icon('\u{E722}'), "Take a screenshot"),
            });
            all.extend([bubble(BOOKMARK, Sign::Icon('\u{E7C1}'), "Bookmark this moment"), latest]);
            all
        } else {
            vec![bubble(ON_OFF, Sign::Icon('\u{E7E8}'), "Turn Afterglow on"), latest, bubble(SETTINGS, Sign::Icon('\u{E713}'), "Open Afterglow")]
        };
        radial::open(radial::Setup { bubbles, key: c.quick_key.vk, volume: c.own_volume, on: self.on, recording: self.recording, window: self.window, corner });
    }

    /// Leaves the microphone out, or adds it again. The replay goes on.
    fn toggle_mic(&mut self) {
        let muted = !self.config.mic_muted;
        self.config.mic_muted = muted;
        audio::MUTED.store(muted, Ordering::Relaxed);
        let volume = self.config.own_volume;
        std::thread::spawn(move || sound::play(if muted { sound::OFF } else { sound::ON }, volume));
        if muted { toast::show("Microphone is off", Look::Off, None) } else { toast::show("Microphone is on", Look::On, None) };
        self.tray(NIM_MODIFY, None);
        // Kept, or a voice could be in clips again after a restart without the user knowing.
        let file = config::file(&app_folder());
        let saved = config::load(&file, false).and_then(|c| config::save(&file, &Config { mic_muted: muted, ..c }));
        if let Err(e) = saved {
            log(&format!("Microphone key: {e}"));
        }
    }

    fn finish_files(&mut self) {
        self.recording = false;
        self.shared.lock().unwrap().stop_recording();
        for w in self.writers.drain(..) {
            let _ = w.join();
        }
    }

    fn tray(&self, action: NOTIFY_ICON_MESSAGE, notice: Option<&Notice>) {
        ROLLING.store(self.recording, Ordering::Relaxed);
        settings::refresh();
        fn copy(text: &str, to: &mut [u16]) {
            let room = to.len() - 1;
            for (slot, c) in to[..room].iter_mut().zip(text.encode_utf16()) {
                *slot = c;
            }
        }
        let muted = self.config.mic && self.config.mic_muted;
        let (icon, tip) = match (self.on, self.recording) {
            (false, _) => (2, "Afterglow: off"),
            (true, true) if muted => (0, "Afterglow: recording, microphone off"),
            (true, true) => (0, "Afterglow: recording"),
            (true, false) if muted => (1, "Afterglow: on, microphone off"),
            (true, false) => (1, "Afterglow: on"),
        };
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window.0,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: self.icons[icon],
            ..Default::default()
        };
        copy(tip, &mut data.szTip);
        if let Some(n) = notice {
            data.uFlags |= NIF_INFO;
            data.dwInfoFlags = NIIF_NOSOUND | if n.ok { NIIF_INFO } else { NIIF_ERROR };
            copy(n.title, &mut data.szInfoTitle);
            copy(&n.text, &mut data.szInfo);
        }
        let _ = unsafe { Shell_NotifyIconW(action, &data) };
    }

    /// Tells when the clips take more room than the user wants. Called after one was saved.
    fn watch_size(&self) {
        /// The size that was told last.
        static TOLD: AtomicU64 = AtomicU64::new(0);
        let (folder, limit, window) = (self.config.output.clone(), (self.config.clips_limit as u64) << 30, self.window);
        if limit == 0 {
            return;
        }
        std::thread::spawn(move || {
            // The notification about the clip itself goes first.
            std::thread::sleep(std::time::Duration::from_secs(5));
            let total = small::total(&folder);
            if total < limit {
                TOLD.store(0, Ordering::Relaxed);
            } else if is_too_much(total, limit, TOLD.load(Ordering::Relaxed)) {
                TOLD.store(total, Ordering::Relaxed);
                let text = format!("They take {}. Time to delete some.", settings::file_size(total));
                window.notify(Notice { title: "Lots of clips", text, ok: false, recording_ended: false });
            }
        });
    }

    fn show(&mut self, n: Notice) {
        if n.recording_ended {
            self.recording = false;
            self.shared.lock().unwrap().stop_recording();
        }
        // Some games hide everything on top of them, so there is a sound too. `saving` played the one for a clip.
        if !n.ok {
            let volume = self.config.own_volume;
            std::thread::spawn(move || sound::play(sound::PROBLEM, volume));
        }
        if n.title == "Screen capture problem" {
            self.problem = n.text.clone();
        }
        // A short reason is shown right away. Windows' own notification has the long ones.
        let text = if !n.ok && n.text.chars().count() <= 70 { format!("{}|{}", n.title, n.text) } else { n.title.into() };
        let clip = n.ok.then(|| n.text.lines().next().unwrap_or_default().into());
        toast::show(text, if n.ok { Look::On } else { Look::Problem }, clip);
        if n.ok {
            settings::look_again();
            self.watch_size();
        }
        // Windows keeps its own notification, so a problem can be read after the game.
        self.tray(NIM_MODIFY, (!n.ok).then_some(&n));
    }
}

/// Where the window opens in a test, which runs beside the real app and never takes the keyboard. Never in a release.
pub fn testing() -> Option<(i32, i32)> {
    let at = if cfg!(debug_assertions) { std::env::var("AFTERGLOW_TEST_AT").ok()? } else { return None };
    let (x, y) = at.split_once(',')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

/// The name of the hidden window, by which another start finds it. Only one can run.
fn class() -> PCWSTR {
    if testing().is_some() { w!("AfterglowTest") } else { w!("Afterglow") }
}

/// Whether to tell about `total` bytes of clips, after telling about `told` bytes: at the limit, and after every tenth of it on top.
fn is_too_much(total: u64, limit: u64, told: u64) -> bool {
    limit > 0 && total >= limit && (told == 0 || total >= told + limit / 10)
}

/// How long the shorter replay of the quick menu is, if the whole one is long enough for that.
fn short_replay(whole: u32) -> Option<u32> {
    [30, 15, 5].into_iter().find(|s| *s < whole)
}

/// An icon from `icon/app.res`.
pub fn load_icon(id: usize, size: i32) -> Result<HICON> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let icon = LoadImageW(Some(instance), PCWSTR(id as _), IMAGE_ICON, size, size, LR_DEFAULTCOLOR)?;
        Ok(HICON(icon.0))
    }
}

fn start_com() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn open(target: &std::path::Path) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL) };
}

fn menu_command(window: HWND) -> usize {
    let (on, recording, save_key, record_key, on_off_key, discord_key) = APP.with_borrow(|a| {
        let a = a.as_ref().unwrap();
        let c = &a.config;
        (a.on, a.recording, c.save_key.text.clone(), c.record_key.text.clone(), c.on_off_key.text.clone(), c.discord_key.text.clone())
    });
    let mic = APP.with_borrow(|a| a.as_ref().map(|a| a.config.clone()).filter(|c| c.mic));
    let entry = |id: usize, text: &str, key: &str| (id, text.to_string(), key.to_string());
    let line = || entry(0, "", "");
    let mut entries = vec![entry(ON_OFF, if on { "Turn off" } else { "Turn on" }, &on_off_key), line()];
    if on {
        entries.extend([entry(SAVE, "Save replay", &save_key), entry(RECORD, if recording { "Stop recording" } else { "Start recording" }, &record_key)]);
        if let Some(c) = mic {
            entries.push(entry(MIC, if c.mic_muted { "Turn microphone on" } else { "Turn microphone off" }, &c.mic_key.text));
        }
        entries.push(line());
    }
    entries.extend([
        entry(SMALL, "Copy last clip for Discord", &discord_key),
        entry(FOLDER, "Open recordings folder", ""),
        entry(SETTINGS, "Open Afterglow", ""),
        entry(QUIT, "Quit", ""),
    ]);
    menu::show(&entries, None).unwrap_or_else(|| windows_menu(window, &entries))
}

/// For when the own menu can not be shown.
pub fn windows_menu(window: HWND, entries: &[menu::Entry]) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        for (id, text, key) in entries {
            let kind = if *id == 0 { MF_SEPARATOR } else { MF_STRING };
            let _ = AppendMenuW(menu, kind, *id, &HSTRING::from(if key.is_empty() { text.clone() } else { format!("{text}\t{key}") }));
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Without this the menu does not close when clicking elsewhere.
        let _ = SetForegroundWindow(window);
        let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, window, None);
        let _ = DestroyMenu(menu);
        id.0 as usize
    }
}

/// Installed memory in MB.
pub fn total_memory() -> u64 {
    let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { GlobalMemoryStatusEx(&mut memory) };
    memory.ullTotalPhys >> 20
}

/// Encoding 1080p at 60 FPS takes a chip next to no CPU, even in a cheap laptop, but without one it takes a lot.
fn has_no_chip() -> bool {
    encoder::available(true, false).is_ok_and(|e| e.is_empty())
}

fn unregister_hotkeys(window: HWND) {
    for id in [SAVE, RECORD, ON_OFF, SMALL, MIC, SHOT, QUICK] {
        let _ = unsafe { UnregisterHotKey(Some(window), id as i32) };
    }
}

fn register_hotkeys(window: Window, on: bool, config: &Config) {
    if testing().is_some() {
        return;
    }
    unregister_hotkeys(window.0);
    let keys = [
        (ON_OFF, &config.on_off_key),
        (SMALL, &config.discord_key),
        (QUICK, &config.quick_key),
        (SAVE, &config.save_key),
        (RECORD, &config.record_key),
        (SHOT, &config.shot_key),
        (MIC, &config.mic_key),
    ];
    let count = if !on { 3 } else if config.mic { 7 } else { 6 };
    for (id, key) in keys.into_iter().take(count) {
        let modifiers = HOT_KEY_MODIFIERS(key.modifiers) | MOD_NOREPEAT;
        if unsafe { RegisterHotKey(Some(window.0), id as i32, modifiers, key.vk) }.is_err() {
            window.notify(Notice {
                title: "Hotkey not available",
                text: format!("{} is used by another app. Pick another in Settings.", key.text),
                ok: false,
                recording_ended: false,
            });
        }
    }
}

fn open_settings() {
    let config = APP.with_borrow(|a| {
        let a = a.as_ref().unwrap();
        a.config.clone()
    });
    // The settings stay open after saving, when a new window has taken the place of the one that opened them.
    let active = |active: bool| {
        let _ = unsafe { PostMessageW(Some(WINDOW.get()), WM_SETTINGS_ACTIVE, WPARAM(active as usize), LPARAM(0)) };
    };
    let done = |saved: bool| {
        let _ = unsafe { PostMessageW(Some(WINDOW.get()), WM_SETTINGS_DONE, WPARAM(saved as usize), LPARAM(0)) };
    };
    if let Err(e) = settings::open(&config::file(&app_folder()), &config, active, done) {
        log(&format!("Settings window: {}", e.message()));
        done(false);
    }
}

/// Does what a hotkey does, for a button in the window.
pub fn ask(what: usize) {
    let _ = unsafe { PostMessageW(Some(WINDOW.get()), WM_COMMAND, WPARAM(what), LPARAM(0)) };
}

/// Starts another process of this app.
fn start_again(arguments: &[&str]) -> std::result::Result<(), String> {
    let app = own_path().map_err(|e| e.to_string())?;
    std::process::Command::new(app).args(arguments).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Turns on when a game is in front, and off after it closed. Runs every few seconds.
fn watch(window: HWND) {
    let found = game::current();
    let switch = APP.with_borrow_mut(|a| {
        let Some(a) = a else { return false };
        match found {
            Some(g) if a.on => {
                a.game = Some(g);
                false
            }
            Some(g) => g.process != a.skip,
            None => a.game.take_if(|g| !g.is_running()).is_some(),
        }
    });
    if switch {
        command(window, ON_OFF);
    }
}

/// Written on every start, so it is still right after the app was moved.
fn set_autostart(on: bool, turned_on: bool) {
    let (key, name) = (w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"), w!("Afterglow"));
    unsafe {
        if !on {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name);
        } else if let Ok(app) = own_path() {
            let command = HSTRING::from(format!("\"{}\" {}", app.display(), if turned_on { "on" } else { "off" }));
            let bytes = (command.len() + 1) as u32 * 2;
            if RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(command.as_ptr() as _), bytes).is_err() {
                log("Could not set Start with Windows");
            }
        }
    }
}

fn command(window: HWND, id: usize) {
    // Opening a file can deliver other messages to this window, so APP must not be borrowed then.
    match id {
        SAVE => APP.with_borrow_mut(|a| a.as_mut().unwrap().save_replay(None)),
        SAVE_SHORT => APP.with_borrow_mut(|a| {
            let a = a.as_mut().unwrap();
            a.save_replay(short_replay(a.config.replay_seconds))
        }),
        BOOKMARK => APP.with_borrow(|a| a.as_ref().unwrap().bookmark()),
        QUICK => APP.with_borrow(|a| a.as_ref().unwrap().quick_menu(false)),
        PEEK => APP.with_borrow(|a| a.as_ref().unwrap().quick_menu(true)),
        LATEST => {
            let folder = APP.with_borrow(|a| a.as_ref().unwrap().config.output.clone());
            // On its own, because it waits for a clip that is still being saved.
            std::thread::spawn(move || {
                start_com();
                match small::newest(&folder) {
                    Some(clip) => open(&clip),
                    None => drop(toast::show("No clips yet", Look::Off, None)),
                }
            });
        }
        SHOT => APP.with_borrow_mut(|a| a.as_mut().unwrap().take_screenshot()),
        RECORD => APP.with_borrow_mut(|a| a.as_mut().unwrap().toggle_recording()),
        MIC => APP.with_borrow_mut(|a| a.as_mut().unwrap().toggle_mic()),
        FOLDER => {
            let folder = APP.with_borrow(|a| a.as_ref().unwrap().config.output.clone());
            let _ = std::fs::create_dir_all(&folder);
            open(&folder);
        }
        SETTINGS => open_settings(),
        SMALL => {
            let _ = start_again(&["small"]).map_err(|e| log(&format!("Discord copy: {e}")));
        }
        ON_OFF => {
            // Turned off during a game: stay off until the next one.
            let playing = APP.with_borrow(|a| a.as_ref().filter(|a| a.on).and_then(App::playing));
            SKIP.set(playing.map_or(0, |g| g.process));
            // Opened again at the same place by the process that comes next.
            settings::PLACE.set(settings::put_away());
            SWITCH.set(true);
            let _ = unsafe { DestroyWindow(window) };
        }
        QUIT => unsafe {
            let _ = DestroyWindow(window);
        },
        _ => {}
    }
}

extern "system" fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
    let taskbar_created = *TASKBAR_CREATED.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    match message {
        WM_HOTKEY => command(window, wparam.0),
        WM_COMMAND => command(window, wparam.0 & 0xFFFF),
        WM_TRAY if lparam.0 as u32 == WM_LBUTTONUP => command(window, SETTINGS),
        WM_TRAY if lparam.0 as u32 == WM_RBUTTONUP => command(window, menu_command(window)),
        // Once: about 20 MB is used only while the graphics driver and encoder start, so Windows can have it back.
        // Later it would push the replay itself out of memory.
        WM_TIMER if wparam.0 == TRIM => unsafe {
            let _ = KillTimer(Some(window), TRIM);
            let _ = K32EmptyWorkingSet(GetCurrentProcess());
        },
        WM_TIMER if wparam.0 == CORNER => {
            let wanted = APP.with_borrow(|a| a.as_ref().map(|a| a.config.corner.clone()));
            if radial::is_pushed(&wanted.unwrap_or_default()) {
                command(window, PEEK);
            }
        }
        WM_TIMER => watch(window),
        WM_NOTICE => {
            let notice = unsafe { Box::from_raw(lparam.0 as *mut Notice) };
            APP.with_borrow_mut(|a| {
                if let Some(a) = a {
                    a.show(*notice);
                }
            });
        }
        // Windows is shutting down: finish the video file first, or it would be unreadable.
        WM_ENDSESSION if wparam.0 != 0 => {
            APP.with_borrow_mut(|a| {
                if let Some(a) = a {
                    a.finish_files();
                }
            });
        }
        WM_SETTINGS_DONE if wparam.0 != 0 => {
            RESTART.set(true);
            let _ = unsafe { DestroyWindow(window) };
        }
        // Off while the user is in the settings, so the current keys can be pressed into its hotkey boxes.
        WM_SETTINGS_ACTIVE if wparam.0 != 0 => unregister_hotkeys(window),
        WM_SETTINGS_ACTIVE | WM_SETTINGS_DONE => {
            let (on, config) = APP.with_borrow(|a| a.as_ref().map(|a| (a.on, a.config.clone())).unwrap());
            register_hotkeys(Window(window), on, &config);
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        // Explorer restarted, so the tray icon has to be added again.
        m if m == taskbar_created => APP.with_borrow(|a| {
            if let Some(a) = a {
                a.tray(NIM_ADD, None);
            }
        }),
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// Runs until the user quits, turns it on or off, or saves new settings.
fn run(on: bool, show_settings: bool, skip: u32) -> std::result::Result<(), String> {
    let text = |e: windows::core::Error| e.message().to_string();
    unsafe {
        if on {
            MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(text)?;
        }
        let config = config::load(&config::file(&app_folder()), on && has_no_chip())?;
        set_autostart(config.autostart, config.autostart_on);
        audio::MUTED.store(config.mic_muted, Ordering::Relaxed);
        // On its own, because a sleeping drive takes seconds to wake up.
        let folder = config.output.clone();
        std::thread::spawn(move || small::clean_up(&folder));

        let instance: HINSTANCE = GetModuleHandleW(None).map_err(text)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: instance,
            lpszClassName: class(),
            ..Default::default()
        };
        RegisterClassW(&class);
        // Never shown. It only receives hotkeys and tray clicks.
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class.lpszClassName,
            w!("Afterglow"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(text)?;
        let window = Window(hwnd);
        WINDOW.set(hwnd);

        let shared: Shared = Arc::new(Mutex::new(Buffer::new(config.replay_seconds, config.mic && config.mic_file)));
        let tray_size = GetSystemMetrics(SM_CXSMICON);
        let app = App {
            window,
            on,
            config: config.clone(),
            shared: shared.clone(),
            recording: false,
            writers: Vec::new(),
            icons: [
                load_icon(2, tray_size).map_err(text)?,
                load_icon(ICON_ON, tray_size).map_err(text)?,
                load_icon(ICON_OFF, tray_size).map_err(text)?,
            ],
            game: game::current().filter(|_| on && config.auto_on_off),
            skip,
            problem: String::new(),
        };
        app.tray(NIM_ADD, None);
        APP.set(Some(app));

        // Otherwise it happens when the user leaves the settings.
        if !settings::is_active() {
            register_hotkeys(window, on, &config);
        }
        if config.auto_on_off {
            SetTimer(Some(hwnd), 1, 3000, None);
        }
        if on {
            SetTimer(Some(hwnd), TRIM, 4000, None);
        }
        if config.corner != config::CORNERS[0] && testing().is_none() {
            SetTimer(Some(hwnd), CORNER, 30, None);
        }
        if show_settings {
            open_settings();
        }

        let stop = Arc::new(AtomicBool::new(false));
        let mut workers = Vec::new();
        if on {
            if config.drive {
                let (shared, stop, folder) = (shared.clone(), stop.clone(), config.output.clone());
                workers.push(std::thread::spawn(move || {
                    drive::run(&shared, &folder, &stop, |e| {
                        window.notify(Notice {
                            title: "Cannot keep the replay on the drive",
                            text: e.into(),
                            ok: false,
                            recording_ended: false,
                        })
                    });
                }));
            }
            workers.push(std::thread::spawn({
                let (shared, stop, config) = (shared.clone(), stop.clone(), config.clone());
                move || {
                    start_com();
                    video::run(&shared, &config, &stop, |e| {
                        window.notify(Notice {
                            title: "Screen capture problem",
                            text: e.into(),
                            ok: false,
                            recording_ended: false,
                        })
                    });
                }
            }));
            workers.push(std::thread::spawn({
                let stop = stop.clone();
                move || {
                    start_com();
                    audio::run(&shared, &config, &stop, |e| {
                        window.notify(Notice {
                            title: "Microphone problem",
                            text: e.into(),
                            ok: false,
                            recording_ended: false,
                        })
                    });
                }
            }));
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        if let Some(mut app) = APP.take() {
            app.tray(NIM_DELETE, None);
            app.finish_files();
        }
        stop.store(true, Ordering::Relaxed);
        for w in workers {
            let _ = w.join();
        }
        if on {
            let _ = MFShutdown();
        }
    }
    Ok(())
}

fn start() -> std::result::Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().is_some_and(|a| a == "small") {
        let config = config::load(&config::file(&app_folder()), false)?;
        small::run(&config.output, config.own_volume, arguments.get(1).map(Into::into));
        return Ok(());
    }
    if let [what, clip, width] = &arguments[..]
        && what == "look"
    {
        trim::look(clip.as_ref(), width.parse().unwrap_or(0));
        return Ok(());
    }
    if arguments.first().is_some_and(|a| a == "trim") {
        let config = config::load(&config::file(&app_folder()), false)?;
        trim::run(&arguments[1..], config.own_volume);
        return Ok(());
    }
    let on = arguments.first().is_none_or(|a| a != "off");
    ON.store(on, Ordering::Relaxed);
    let skip = arguments.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let single = unsafe {
        let single = CreateMutexW(None, false, if testing().is_some() { w!("AfterglowTest") } else { w!("AfterglowSingleInstance") });
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Opened again: the running one shows its settings.
            if let Ok(running) = FindWindowW(class(), None) {
                let mut process = 0;
                GetWindowThreadProcessId(running, Some(&mut process));
                let _ = AllowSetForegroundWindow(process);
                if PostMessageW(Some(running), WM_COMMAND, WPARAM(SETTINGS), LPARAM(0)).is_ok() {
                    return Ok(());
                }
            }
            return Err("Afterglow is already running. Right-click its icon near the clock to turn it on or off.".into());
        }
        screens::be_sharp();
        // The folder picker only works on this kind of thread.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        single
    };
    trim_log(&report::log_file());
    log(&format!("Afterglow {} is {}", env!("CARGO_PKG_VERSION"), if on { "on" } else { "off" }));
    // Opened by the user, not turned on or off by the process before this one, which tells it by itself.
    // Turned on or off in the window, which opens at the same place again.
    let place = arguments.get(2).and_then(|a| a.strip_prefix("at:")?.split_once(',')).and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
    settings::PLACE.set(place);
    let mut opened = arguments.is_empty() || place.is_some();
    if opened && place.is_none() {
        toast::show("Afterglow is on", Look::On, None);
    }
    loop {
        run(on, std::mem::take(&mut opened), skip)?;
        if SWITCH.take() {
            // A new process, because the video and graphics code stays in memory until this one ends.
            if let Ok(single) = single {
                let _ = unsafe { CloseHandle(single) };
            }
            let place = settings::PLACE.take().map(|(x, y)| format!("at:{x},{y}"));
            let skip = SKIP.get().to_string();
            let arguments: Vec<&str> = [if on { "off" } else { "on" }, &skip].into_iter().chain(place.as_deref()).collect();
            start_again(&arguments)?;
            let toast = if on { toast::show("Afterglow is off", Look::Off, None) } else { toast::show("Afterglow is on", Look::On, None) };
            let volume = config::load(&config::file(&app_folder()), false).map_or(100, |c| c.own_volume);
            sound::play(if on { sound::OFF } else { sound::ON }, volume);
            let _ = toast.join();
            return Ok(());
        }
        if !RESTART.take() {
            return Ok(());
        }
    }
}

fn main() {
    if let Err(e) = start() {
        log(&e);
        let text = HSTRING::from(e);
        unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), w!("Afterglow"), MB_ICONERROR) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_about_the_size_at_the_limit_and_then_rarely() {
        assert!(!is_too_much(99, 100, 0) && is_too_much(100, 100, 0));
        assert!(!is_too_much(109, 100, 100) && is_too_much(110, 100, 100));
        assert!(!is_too_much(1000, 0, 0), "never");
    }

    #[test]
    fn a_long_log_keeps_its_newest_lines() {
        let file = std::env::temp_dir().join(format!("afterglow-log-{}.txt", std::process::id()));
        std::fs::write(&file, "short\n").unwrap();
        trim_log(&file);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "short\n");
        std::fs::write(&file, (0..20_000).map(|n| format!("line {n}\n")).collect::<String>()).unwrap();
        trim_log(&file);
        let left = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(left.len() <= 64 * 1024 && left.starts_with("line ") && left.ends_with("line 19999\n"));
    }
}
