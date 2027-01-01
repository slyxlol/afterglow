use std::path::{Path, PathBuf};
use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW};

/// Where the quick menu peeks out: nowhere, on every monitor, or on the main one.
pub const CORNERS: [&str; 3] = ["off", "all", "main"];
pub const SECONDS: std::ops::RangeInclusive<u32> = 5..=1200;
/// In percent. Quiet microphones need more than 100.
pub const MIC_VOLUMES: std::ops::RangeInclusive<u32> = 0..=300;
/// In percent.
pub const PC_VOLUMES: std::ops::RangeInclusive<u32> = 0..=200;
/// In percent.
pub const OWN_VOLUMES: std::ops::RangeInclusive<u32> = 0..=100;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub replay_seconds: u32,
    pub bitrate_mbps: u32,
    pub fps: u32,
    /// The id of the monitor to record, from `screens`. Empty is the main one.
    pub monitor: String,
    /// None keeps the screen's own size.
    pub video_size: Option<(u32, u32)>,
    /// Off keeps the game's shape and adds black bars.
    pub stretch: bool,
    /// Takes a third less memory and space, but some players cannot open it.
    pub hevc: bool,
    /// Off leaves the mouse cursor out of the video.
    pub mouse: bool,
    /// Keeps the replay on the drive of the output folder instead of in memory.
    pub drive: bool,
    /// Off records only the microphone.
    pub pc_sound: bool,
    /// Leaves other apps, such as a voice chat, out while a game is running.
    pub game_only: bool,
    /// How loud the game and other apps are in the video.
    pub pc_volume: u32,
    pub mic: bool,
    /// Left out with the hotkey, until it is pressed again.
    pub mic_muted: bool,
    pub mic_volume: u32,
    /// The id Windows gives the microphone. Empty is the one chosen in Windows.
    pub mic_device: String,
    /// The id of the speakers or headset whose sound is recorded, or empty for the one chosen in Windows.
    pub output_device: String,
    /// Also saves the game and the microphone as sound files of their own, for editing.
    pub mic_file: bool,
    /// Of the sounds Afterglow itself makes.
    pub own_volume: u32,
    pub save_key: Hotkey,
    pub record_key: Hotkey,
    pub on_off_key: Hotkey,
    pub discord_key: Hotkey,
    /// Only taken while the microphone is recorded.
    pub mic_key: Hotkey,
    /// Takes a screenshot.
    pub shot_key: Hotkey,
    /// Opens the quick menu while it is held.
    pub quick_key: Hotkey,
    /// On which monitors it also peeks out when the mouse is pushed into the corner: one of `CORNERS` or the id of a monitor.
    pub corner: String,
    /// Starts without the settings window.
    pub autostart: bool,
    /// Whether it is turned on then.
    pub autostart_on: bool,
    /// Turns on when a game opens and off when it closes.
    pub auto_on_off: bool,
    pub output: PathBuf,
    /// Clips made without a game go in a folder of their own, like those of a game.
    pub desktop_folder: bool,
    /// A notice comes when the clips take this many GB. 0 is never.
    pub clips_limit: u32,
    /// How big the settings window is. The window itself keeps it inside the screen.
    pub window_size: (u32, u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hotkey {
    pub text: String,
    pub modifiers: u32,
    pub vk: u32,
}

/// Keys with a symbol, and what is on them on a US keyboard. The file has these, so it can be read with any keyboard.
const SYMBOLS: [(u32, char); 11] =
    [(0xBA, ';'), (0xBB, '='), (0xBC, ','), (0xBD, '-'), (0xBE, '.'), (0xBF, '/'), (0xC0, '`'), (0xDB, '['), (0xDC, '\\'), (0xDD, ']'), (0xDE, '\'')];

/// Other keys, with their names here and in the file.
const KEYS: [(u32, &str); 27] = [
    (0x13, "Pause"), (0x91, "Scroll Lock"), (0x2D, "Insert"), (0x2E, "Delete"), (0x24, "Home"), (0x23, "End"), (0x21, "Page Up"), (0x22, "Page Down"),
    (0x25, "Left"), (0x26, "Up"), (0x27, "Right"), (0x28, "Down"), (0x60, "Num 0"), (0x61, "Num 1"), (0x62, "Num 2"), (0x63, "Num 3"), (0x64, "Num 4"),
    (0x65, "Num 5"), (0x66, "Num 6"), (0x67, "Num 7"), (0x68, "Num 8"), (0x69, "Num 9"), (0x6A, "Num Multiply"), (0x6B, "Num Plus"), (0x6D, "Num Minus"),
    (0x6E, "Num Dot"), (0x6F, "Num Divide"),
];

fn symbol(vk: u32) -> Option<char> {
    SYMBOLS.iter().find(|s| s.0 == vk).map(|s| s.1)
}

impl Hotkey {
    /// The text for the file.
    fn saved(&self) -> String {
        symbol(self.vk).map_or(self.text.clone(), |s| words(self.modifiers) + &s.to_string())
    }

    /// Windows gives the key to Afterglow alone, so it stops working everywhere else.
    pub fn takes_a_key(&self) -> bool {
        !(0x70..=0x87).contains(&self.vk) && self.modifiers & 3 == 0
    }
}

/// Where the settings are. In a folder with a config.txt of another program, they get a file of their own.
pub fn file(folder: &Path) -> PathBuf {
    let file = folder.join("config.txt");
    let other = std::fs::read(&file).is_ok_and(|t| !t.is_empty() && !String::from_utf8_lossy(&t).contains("replay_seconds"));
    if other { folder.join("afterglow-config.txt") } else { file }
}

/// Reads the config, creating it on first run. no_chip picks lighter settings for that first run.
pub fn load(path: &Path, no_chip: bool) -> Result<Config, String> {
    if !path.exists() {
        let mut first = defaults(folder_of(path));
        if no_chip {
            (first.bitrate_mbps, first.fps, first.video_size) = (10, 30, Some((1280, 720)));
        }
        save(path, &first)?;
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    parse(&text, folder_of(path)).map_err(|e| format!("{e}\n\nFix it in this file, or delete the file to go back to the defaults:\n{}", path.display()))
}

pub fn save(path: &Path, config: &Config) -> Result<(), String> {
    std::fs::write(path, to_text(config, folder_of(path))).map_err(|e| format!("Cannot write {}: {e}", path.display()))
}

fn folder_of(path: &Path) -> &Path {
    path.parent().unwrap_or(Path::new("."))
}

fn defaults(base: &Path) -> Config {
    Config {
        replay_seconds: 60,
        bitrate_mbps: 20,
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
        // Recording a voice is something to choose.
        mic: false,
        mic_muted: false,
        mic_volume: 100,
        mic_device: String::new(),
        output_device: String::new(),
        mic_file: false,
        own_volume: 100,
        save_key: hotkey_from(2, 0x79).unwrap(),
        record_key: hotkey_from(2, 0x78).unwrap(),
        on_off_key: hotkey_from(2, 0x77).unwrap(),
        discord_key: hotkey_from(2, 0x76).unwrap(),
        mic_key: hotkey_from(2, 0x75).unwrap(),
        shot_key: hotkey_from(2, 0x7A).unwrap(),
        // Above Tab, so the left hand can hold it.
        quick_key: hotkey_from(2, 0xC0).unwrap(),
        corner: CORNERS[1].into(),
        autostart: false,
        autostart_on: false,
        auto_on_off: false,
        output: base.join("Recordings"),
        desktop_folder: false,
        clips_limit: 50,
        window_size: (1000, 700),
    }
}

fn to_text(c: &Config, base: &Path) -> String {
    let size = c.video_size.map_or("screen".into(), |(w, h)| format!("{w}x{h}"));
    // Folders next to the app stay relative, so the app can be moved.
    let output = match c.output.strip_prefix(base) {
        Ok(p) if p.as_os_str().is_empty() => Path::new("."),
        Ok(p) => p,
        Err(_) => &c.output,
    };
    format!(
        "# Written by the settings window. Click the Afterglow icon near the clock.\n\
         replay_seconds = {}\nbitrate_mbps = {}\nfps = {}\nmonitor = {}\nvideo_size = {size}\nstretch = {}\nhevc = {}\nmouse = {}\nreplay_in = {}\npc_sound = {}\ngame_sound_only = {}\noutput_device = {}\npc_volume = {}\nmic = {}\nmic_muted = {}\nmic_volume = {}\nmic_device = {}\nmic_own_file = {}\nafterglow_volume = {}\n\
         save_replay_key = {}\nrecord_key = {}\non_off_key = {}\ndiscord_copy_key = {}\nmic_key = {}\nscreenshot_key = {}\nquick_menu_key = {}\nquick_menu_corner = {}\nstart_with_windows = {}\nstart_turned_on = {}\nauto_on_off = {}\noutput_folder = {}\ndesktop_folder = {}\nclips_limit_gb = {}\nsettings_window_size = {}x{}\n",
        c.replay_seconds,
        c.bitrate_mbps,
        c.fps,
        c.monitor,
        if c.stretch { "on" } else { "off" },
        if c.hevc { "on" } else { "off" },
        if c.mouse { "on" } else { "off" },
        if c.drive { "drive" } else { "ram" },
        if c.pc_sound { "on" } else { "off" },
        if c.game_only { "on" } else { "off" },
        c.output_device,
        c.pc_volume,
        if c.mic { "on" } else { "off" },
        if c.mic_muted { "on" } else { "off" },
        c.mic_volume,
        c.mic_device,
        if c.mic_file { "on" } else { "off" },
        c.own_volume,
        c.save_key.saved(),
        c.record_key.saved(),
        c.on_off_key.saved(),
        c.discord_key.saved(),
        c.mic_key.saved(),
        c.shot_key.saved(),
        c.quick_key.saved(),
        c.corner,
        if c.autostart { "on" } else { "off" },
        if c.autostart_on { "on" } else { "off" },
        if c.auto_on_off { "on" } else { "off" },
        output.display(),
        if c.desktop_folder { "on" } else { "off" },
        c.clips_limit,
        c.window_size.0,
        c.window_size.1
    )
}

fn parse(text: &str, base: &Path) -> Result<Config, String> {
    let mut c = defaults(base);
    // Notepad may save a byte order mark.
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=').ok_or(format!("Bad line in the settings: {line}"))?;
        let (key, value) = (key.trim(), value.trim());
        let number = |min: u32, max: u32| match value.parse::<u32>() {
            Ok(n) if (min..=max).contains(&n) => Ok(n),
            _ => Err(format!("{key} must be a whole number from {min} to {max}")),
        };
        let switch = || match value {
            "on" => Ok(true),
            "off" => Ok(false),
            _ => Err(format!("{key} must be on or off")),
        };
        match key {
            "replay_seconds" => c.replay_seconds = number(*SECONDS.start(), *SECONDS.end())?,
            "bitrate_mbps" => c.bitrate_mbps = number(1, 150)?,
            "fps" => c.fps = number(10, 240)?,
            "monitor" => c.monitor = value.into(),
            "video_size" => c.video_size = parse_size(value)?,
            "stretch" => c.stretch = switch()?,
            "hevc" => c.hevc = switch()?,
            "mouse" => c.mouse = switch()?,
            "replay_in" => {
                c.drive = match value {
                    "drive" => true,
                    "ram" => false,
                    _ => return Err("replay_in must be ram or drive".into()),
                }
            }
            "pc_sound" => c.pc_sound = switch()?,
            "game_sound_only" => c.game_only = switch()?,
            "pc_volume" => c.pc_volume = number(*PC_VOLUMES.start(), *PC_VOLUMES.end())?,
            "mic" => c.mic = switch()?,
            "mic_muted" => c.mic_muted = switch()?,
            "mic_volume" => c.mic_volume = number(*MIC_VOLUMES.start(), *MIC_VOLUMES.end())?,
            "mic_device" => c.mic_device = value.into(),
            "output_device" => c.output_device = value.into(),
            "mic_own_file" => c.mic_file = switch()?,
            "afterglow_volume" => c.own_volume = number(*OWN_VOLUMES.start(), *OWN_VOLUMES.end())?,
            "save_replay_key" => c.save_key = parse_hotkey(value)?,
            "record_key" => c.record_key = parse_hotkey(value)?,
            "on_off_key" => c.on_off_key = parse_hotkey(value)?,
            "discord_copy_key" => c.discord_key = parse_hotkey(value)?,
            "mic_key" => c.mic_key = parse_hotkey(value)?,
            // From a version that had them.
            "short_clip_key" | "short_clip_seconds" => {}
            "screenshot_key" => c.shot_key = parse_hotkey(value)?,
            "quick_menu_corner" => {
                // It was a switch for a short time.
                c.corner = if value == "on" || value.is_empty() { CORNERS[1] } else { value }.into()
            }
            "quick_menu_key" => c.quick_key = parse_hotkey(value)?,
            "start_with_windows" => c.autostart = switch()?,
            "start_turned_on" => c.autostart_on = switch()?,
            "desktop_folder" => c.desktop_folder = switch()?,
            "clips_limit_gb" => c.clips_limit = number(0, 100_000)?,
            "auto_on_off" => c.auto_on_off = switch()?,
            "output_folder" if !value.is_empty() => c.output = base.join(value),
            "settings_window_size" => {
                // Not worth stopping the app for, so anything else means the normal size.
                let size = value.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                c.window_size = size.unwrap_or(c.window_size);
            }
            _ => return Err(format!("Unknown setting: {line}")),
        }
    }
    // Settings from before these keys existed may use their normal ones for something else.
    let mut taken = vec![c.save_key.clone(), c.record_key.clone(), c.on_off_key.clone(), c.discord_key.clone()];
    for key in [&mut c.mic_key, &mut c.shot_key, &mut c.quick_key] {
        if taken.contains(key) {
            *key = (0x70..=0x7B).filter_map(|vk| hotkey_from(2, vk).ok()).find(|k| !taken.contains(k)).unwrap();
        }
        taken.push(key.clone());
    }
    Ok(c)
}

fn parse_size(text: &str) -> Result<Option<(u32, u32)>, String> {
    if text.eq_ignore_ascii_case("screen") {
        return Ok(None);
    }
    // H.264 needs even sizes, and graphics card encoders stop at 4096.
    let side = |s: &str| s.trim().parse::<u32>().ok().filter(|n| n % 2 == 0 && (256..=4096).contains(n));
    let size = text.split_once(['x', 'X']).and_then(|(w, h)| Some((side(w)?, side(h)?)));
    size.map(Some).ok_or(format!("video_size must be like 1920x1080 or screen, not {text}"))
}

fn parse_hotkey(text: &str) -> Result<Hotkey, String> {
    let bad = || format!("Unknown hotkey: {text}. Use something like Ctrl+F10 or Ctrl+Shift+S");
    let (mut modifiers, mut vk) = (0, None);
    for part in text.split('+').map(|p| p.trim().to_ascii_uppercase()) {
        match part.as_str() {
            "ALT" => modifiers |= 1,
            "CTRL" => modifiers |= 2,
            "SHIFT" => modifiers |= 4,
            _ if vk.is_some() => return Err(bad()),
            p if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => vk = Some(p.as_bytes()[0] as u32),
            p if SYMBOLS.iter().any(|s| p == s.1.to_string()) => vk = SYMBOLS.iter().find(|s| p == s.1.to_string()).map(|s| s.0),
            p if KEYS.iter().any(|k| k.1.eq_ignore_ascii_case(p)) => vk = KEYS.iter().find(|k| k.1.eq_ignore_ascii_case(p)).map(|k| k.0),
            p => match p.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
                Some(n @ 1..=24) => vk = Some(0x6F + n),
                _ => return Err(bad()),
            },
        }
    }
    hotkey_from(modifiers, vk.ok_or_else(bad)?)
}

/// `modifiers` uses the RegisterHotKey bits: 1 Alt, 2 Ctrl, 4 Shift.
pub fn hotkey_from(modifiers: u32, vk: u32) -> Result<Hotkey, String> {
    let name = match vk {
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        _ if KEYS.iter().any(|k| k.0 == vk) => KEYS.iter().find(|k| k.0 == vk).unwrap().1.into(),
        _ => {
            let Some(symbol) = symbol(vk) else {
                return Err("That key can't be a hotkey. Try another one.".into());
            };
            // What is on the key of the user's own keyboard. The highest bit marks an accent.
            let own = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) } & 0xFFFF;
            char::from_u32(own).filter(|c| !c.is_control()).unwrap_or(symbol).to_string()
        }
    };
    Ok(Hotkey { text: words(modifiers) + &name, modifiers, vk })
}

fn words(modifiers: u32) -> String {
    let mut text = String::new();
    for (bit, word) in [(2, "Ctrl+"), (1, "Alt+"), (4, "Shift+")] {
        if modifiers & bit != 0 {
            text += word;
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_settings_read_back_the_same() {
        let base = Path::new("X:\\app");
        let mut c = defaults(base);
        assert_eq!(parse(&to_text(&c, base), base), Ok(c.clone()));
        c.video_size = None;
        c.stretch = false;
        c.monitor = "6c1e-5b09-4352".into();
        c.hevc = true;
        c.drive = true;
        c.mouse = false;
        c.pc_volume = 150;
        c.autostart_on = true;
        c.desktop_folder = true;
        c.clips_limit = 200;
        c.mic = true;
        c.mic_muted = true;
        c.mic_volume = 250;
        c.pc_sound = false;
        c.game_only = true;
        c.mic_file = true;
        c.own_volume = 35;
        c.mic_device = "{0.0.1.00000000}.{22e123ab-b54f}".into();
        c.output_device = "{0.0.0.00000000}.{33e123ab-b54f}".into();
        c.autostart = true;
        c.auto_on_off = true;
        c.window_size = (900, 700);
        c.save_key = hotkey_from(6, 0x46).unwrap();
        c.on_off_key = hotkey_from(3, 0x4F).unwrap();
        c.discord_key = hotkey_from(3, 0x44).unwrap();
        c.mic_key = hotkey_from(2, 0xBB).unwrap();
        c.shot_key = hotkey_from(3, 0x4C).unwrap();
        c.quick_key = hotkey_from(1, 0x58).unwrap();
        c.corner = "6c1e-5b09-4352".into();
        for output in ["X:\\app", "X:\\app\\My Clips", "E:\\Clips"] {
            c.output = output.into();
            // Compared as text, because "X:\app\." and "X:\app" are the same folder.
            let read = parse(&to_text(&c, base), base).unwrap();
            assert_eq!(to_text(&read, base), to_text(&c, base));
        }
    }

    #[test]
    fn leaves_the_file_of_another_program_alone() {
        let folder = std::env::temp_dir().join(format!("afterglow-config-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let normal = folder.join("config.txt");
        assert_eq!(file(&folder), normal);
        load(&normal, false).unwrap();
        assert_eq!(file(&folder), normal, "its own");
        std::fs::write(&normal, "customProcName=false\r\n").unwrap();
        let own = file(&folder);
        assert_eq!(own, folder.join("afterglow-config.txt"));
        load(&own, false).unwrap();
        assert_eq!(std::fs::read_to_string(&normal).unwrap(), "customProcName=false\r\n");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn rejects_bad_values() {
        for bad in ["fps = 0", "stretch = maybe", "mic = yes", "replay_in = on", "mic_volume = 301", "pc_volume = 201", "mouse = yes", "fps = abc", "nonsense", "typo_key = 1", "record_key = Ctrl+", "record_key = A+B"] {
            assert!(parse(bad, Path::new(".")).is_err(), "{bad}");
        }
    }

    #[test]
    fn video_sizes() {
        assert_eq!(parse_size("1280x720"), Ok(Some((1280, 720))));
        assert_eq!(parse_size("screen"), Ok(None));
        for bad in ["1920", "1921x1080", "0x0", "9999x9999", "x"] {
            assert!(parse_size(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hotkeys() {
        let k = parse_hotkey("Ctrl + shift+F10").unwrap();
        assert_eq!((k.modifiers, k.vk), (6, 0x79));
        assert_eq!(parse_hotkey("Alt+s").unwrap().vk, b'S' as u32);
        for (vk, symbol) in SYMBOLS {
            let k = parse_hotkey(&format!("Ctrl+{symbol}")).unwrap();
            assert_eq!((k.vk, k.saved()), (vk, format!("Ctrl+{symbol}")));
            assert!(!k.takes_a_key() && hotkey_from(4, vk).unwrap().takes_a_key());
        }
        for (vk, name) in KEYS {
            let k = parse_hotkey(name).unwrap();
            assert_eq!((k.vk, k.saved()), (vk, name.to_string()));
        }
        assert!(parse_hotkey("F").unwrap().takes_a_key() && !parse_hotkey("F9").unwrap().takes_a_key());
        assert_eq!(parse_hotkey("Shift+num 5").unwrap().text, "Shift+Num 5");
        assert!(hotkey_from(0, 0x14).is_err(), "Caps Lock");
    }

    #[test]
    fn a_new_key_does_not_take_one_in_use() {
        let mic = |text| parse(text, Path::new(".")).unwrap().mic_key.text;
        assert_eq!(mic("record_key = Ctrl+F9"), "Ctrl+F6");
        assert_eq!(mic("record_key = Ctrl+F6\nsave_replay_key = Ctrl+F1"), "Ctrl+F2");
        assert_eq!(parse("save_replay_key = Ctrl+F11", Path::new(".")).unwrap().shot_key.text, "Ctrl+F1");
    }

    #[test]
    fn absolute_output_folder_wins() {
        let c = parse("\u{feff}output_folder = E:\\Clips", Path::new("D:\\app")).unwrap();
        assert_eq!(c.output, Path::new("E:\\Clips"));
    }
}
