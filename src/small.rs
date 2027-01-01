//! Makes a copy of the newest clip that is small enough for Discord. It runs as a process of its own
//! (`Afterglow.exe small`), so nothing of it stays in the memory of the recorder.

use crate::buffer::{Packet, SECOND};
use crate::mp4::set_video_attributes;
use crate::toast::Look;
use crate::{game, mp4, nvidia, sound, toast, video};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, POINT};
use windows::Win32::Graphics::Direct3D11::{D3D11_DECODER_PROFILE_HEVC_VLD_MAIN, ID3D11Texture2D, ID3D11VideoDevice};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_HDROP;
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CreateMutexW, GetCurrentProcess, SetPriorityClass};
use windows::Win32::UI::Shell::DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};
use windows::core::{HSTRING, Interface, Result, w};

/// Free Discord accounts can send 20 MB per file since August 2026. A bit less, to be safe.
const LIMIT: u64 = 19_900_000;
/// Added to the name of the clip.
const MARK: &str = " Discord";
/// Added to that until the copy is complete.
const PART: &str = " part";
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// Makes the copy next to a clip, or else the newest one, and puts it on the clipboard, to paste into a chat.
/// `volume` is for Afterglow's own sounds.
pub fn run(folder: &Path, volume: u32, clip: Option<PathBuf>) {
    let _single = unsafe {
        let single = CreateMutexW(None, false, w!("AfterglowDiscordCopy"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Pressed again while the last one is still being made.
            return;
        }
        let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
        crate::screens::be_sharp();
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        single
    };
    let (text, notes, copy) = match clip.or_else(|| newest(folder)) {
        None => ("No clip to copy yet", sound::PROBLEM, None),
        Some(clip) => match copy_of(&clip).and_then(|c| to_clipboard(&c).map(|_| c).map_err(|e| e.message().to_string())) {
            Ok(copy) => ("Copied|Press Ctrl+V in Discord", sound::SAVED, Some(copy)),
            Err(e) => {
                crate::log(&format!("Discord copy: {e}"));
                ("Could not make the Discord copy", sound::PROBLEM, None)
            }
        },
    };
    let toast = toast::show(text, if copy.is_some() { Look::On } else { Look::Problem }, copy);
    sound::play(notes, volume);
    clean_up(folder);
    let _ = toast.join();
}

/// Every video in the folder and the folders of the games in it, with the time it was last written.
fn videos(folder: &Path) -> Vec<(SystemTime, PathBuf, u64)> {
    fn look(folder: &Path, deeper: bool, found: &mut Vec<(SystemTime, PathBuf, u64)>) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let (path, Ok(info)) = (entry.path(), entry.metadata()) else { continue };
            if info.is_dir() {
                if deeper {
                    look(&path, false, found);
                }
            } else if let (true, Ok(time)) = (path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")), info.modified()) {
                found.push((time, path, info.len()));
            }
        }
    }
    let mut found = Vec::new();
    look(folder, true, &mut found);
    found
}

/// Where the Discord copy of a clip is, if there is one.
pub fn copy_name(clip: &Path) -> PathBuf {
    clip.with_file_name(format!("{}{MARK}.mp4", clip.file_stem().unwrap_or_default().to_string_lossy()))
}

/// How many bytes all videos take, with the copies.
pub fn total(folder: &Path) -> u64 {
    videos(folder).iter().map(|v| v.2).sum()
}

/// Newest first with their size in bytes, without the copies.
pub fn clips(folder: &Path) -> Vec<(PathBuf, u64)> {
    let mut found = videos(folder);
    found.retain(|(_, path, _)| !path.file_stem().is_some_and(|n| n.to_string_lossy().contains(MARK)));
    found.sort();
    found.into_iter().rev().map(|f| (f.1, f.2)).collect()
}

/// Deletes copies that were not used for a day: Discord has its own by then. A copy stays if its clip is gone, because
/// then it is all that is left, and that also leaves alone files that only happen to be named like a copy.
pub fn clean_up(folder: &Path) {
    for (time, path, _) in videos(folder) {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let Some(clip) = name.strip_suffix(MARK).or_else(|| name.strip_suffix(PART)?.strip_suffix(MARK)) else { continue };
        if time.elapsed().is_ok_and(|age| age > KEEP) && path.with_file_name(format!("{clip}.mp4")).exists() {
            let _ = std::fs::remove_file(&path);
        }
    }
}

pub fn newest(folder: &Path) -> Option<PathBuf> {
    // Fails while Afterglow still writes the file.
    let finished = |p: &PathBuf| std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(p).is_ok();
    // A replay is saved within seconds. A recording that goes on is left out.
    for _ in 0..40 {
        let first = clips(folder).into_iter().next()?.0;
        if finished(&first) {
            return Some(first);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    clips(folder).into_iter().map(|c| c.0).find(finished)
}

fn copy_of(clip: &Path) -> std::result::Result<PathBuf, String> {
    let size = std::fs::metadata(clip).map_err(|e| e.to_string())?.len();
    let plays = plays_hevc();
    let fits = size <= LIMIT;
    if fits && (plays || !is_hevc(clip)) {
        return Ok(clip.into());
    }
    let name = |end: &str| clip.with_file_name(format!("{}{MARK}{end}.mp4", clip.file_stem().unwrap_or_default().to_string_lossy()));
    let copy = name("");
    if !copy.exists() {
        let text = if game::current().is_some() { "Making a Discord copy|Slower while you play" } else { "Making a Discord copy" };
        toast::show(text, Look::On, None);
        // Gets its real name when it is complete.
        let part = name(PART);
        let made = make(clip, &part, plays).and_then(|_| std::fs::rename(&part, &copy).map_err(|e| e.to_string()));
        if made.is_err() {
            let _ = std::fs::remove_file(&part);
            if fits {
                // Others may still be able to play it.
                return Ok(clip.into());
            }
        }
        made?;
    } else if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&copy) {
        // Used again, so its day starts again.
        let _ = file.set_modified(SystemTime::now());
    }
    Ok(copy)
}

/// What a file list on the clipboard looks like: a header, then the paths, each ending in a zero, and one more zero.
fn file_list(path: &Path) -> Vec<u8> {
    let header = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, pt: POINT::default(), fNC: false.into(), fWide: true.into() };
    let mut data = unsafe { std::slice::from_raw_parts(&header as *const _ as *const u8, size_of::<DROPFILES>()) }.to_vec();
    data.extend(path.as_os_str().encode_wide().chain([0, 0]).flat_map(u16::to_le_bytes));
    data
}

fn to_clipboard(path: &Path) -> Result<()> {
    let data = file_list(path);
    unsafe {
        // The clipboard needs a window as its owner.
        let owner = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None)?;
        // Another app may have it open for a moment.
        let mut opened = OpenClipboard(Some(owner));
        for _ in 0..20 {
            if opened.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
            opened = OpenClipboard(Some(owner));
        }
        opened?;
        let put = || -> Result<()> {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, data.len())?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(memory) as *mut u8, data.len());
            let _ = GlobalUnlock(memory);
            // Windows owns the memory now.
            SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(memory.0)))?;
            Ok(())
        };
        let result = put();
        let _ = CloseClipboard();
        result
    }
}

/// Whether the graphics card can play HEVC. Discord only plays it with such a card: on a GTX 980 Ti, which can record it
/// but not play it, the copies had no picture.
fn plays_hevc() -> bool {
    let check = || -> Result<bool> {
        let device: ID3D11VideoDevice = video::create_device(None)?.0.cast()?;
        unsafe { Ok(device.CheckVideoDecoderFormat(&D3D11_DECODER_PROFILE_HEVC_VLD_MAIN, DXGI_FORMAT_NV12)?.as_bool()) }
    };
    check().unwrap_or(false)
}

/// Looks for the name of the format. Chance can put it in the picture too, then the clip only gets a copy it didn't need.
fn is_hevc(clip: &Path) -> bool {
    std::fs::read(clip).is_ok_and(|data| data.windows(4).any(|w| w == b"hvc1" || w == b"hev1"))
}

fn make(clip: &Path, copy: &Path, hevc: bool) -> std::result::Result<(), String> {
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| e.message().to_string())? };
    let work = || {
        // Encoders went up to 11% over what they were asked for, and a second try takes as long as the first.
        let mut room = LIMIT * 88 / 100;
        // Encoders can miss the size they are asked for, so it is checked and tried again smaller.
        for _ in 0..3 {
            // From the best looking one to the one that works everywhere.
            let best = if hevc {
                shrink(clip, copy, room, How::Nvidia).or_else(|_| shrink(clip, copy, room, How::Hevc))
            } else {
                Err(String::new())
            };
            best.or_else(|_| shrink(clip, copy, room, How::H264))
                .or_else(|_| shrink(clip, copy, room, How::Cpu))?;
            let size = std::fs::metadata(copy).map_err(|e| e.to_string())?.len();
            if size <= LIMIT {
                return Ok(());
            }
            room = room * LIMIT / size * 98 / 100;
        }
        Err("The copy did not get small enough for Discord.".to_string())
    };
    let result = work();
    let _ = unsafe { MFShutdown() };
    result
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    /// HEVC with B-frames, which look much better at this size. Windows does not offer them.
    Nvidia,
    /// The next two use a chip through Windows, so any brand of graphics card works.
    Hevc,
    H264,
    /// H.264 without a chip.
    Cpu,
}

#[derive(Debug, PartialEq)]
struct Plan {
    width: u32,
    height: u32,
    fps: u32,
    video_bitrate: u32,
    /// Bytes per second. AAC only allows a few values.
    audio_rate: u32,
}

/// The best picture for the room there is. Fewer sharp frames look better than many blurry ones.
fn plan(room: u64, duration: i64, (width, height): (u32, u32), fps: u32, how: How) -> Option<Plan> {
    // The file needs a little for its index.
    let total = (room * 8 * 96 / 100) as f64 / (duration.max(1) as f64 / SECOND as f64);
    let audio_rate = if total > 1_200_000.0 { 16_000 } else { 12_000 };
    let video_bitrate = (total - audio_rate as f64 * 8.0).min(20_000_000.0) as u32;
    let (most_height, most_fps) = match video_bitrate {
        ..300_000 => return None,
        300_000..1_000_000 => (480, 30),
        1_000_000..1_800_000 => (720, 30),
        1_800_000..5_000_000 if how == How::Nvidia => (1080, 60),
        1_800_000..5_000_000 if how == How::Hevc => (1080, 30),
        1_800_000..5_000_000 => (720, 60),
        _ => (1080, 60),
    };
    let (width, height) = if height > most_height { (width * most_height / height, most_height) } else { (width, height) };
    Some(Plan { width: width / 2 * 2, height: height / 2 * 2, fps: fps.clamp(1, most_fps), video_bitrate, audio_rate })
}

fn shrink(clip: &Path, copy: &Path, room: u64, how: How) -> std::result::Result<(), String> {
    unsafe { shrink_file(clip, copy, room, how) }.map_err(|e| e.message().to_string())?.ok_or_else(|| {
        "This clip is too long for Discord. Pick one of up to 6 minutes.".to_string()
    })
}

/// None when the clip is too long.
#[allow(non_upper_case_globals)] // Windows' own names
unsafe fn shrink_file(clip: &Path, copy: &Path, room: u64, how: How) -> Result<Option<()>> {
    let hevc = matches!(how, How::Nvidia | How::Hevc);
    unsafe {
        let attributes = || -> Result<IMFAttributes> {
            let mut a = None;
            MFCreateAttributes(&mut a, 3)?;
            Ok(a.unwrap())
        };
        let (reading, writing) = (attributes()?, attributes()?);
        reading.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let device = if how == How::Cpu { None } else { Some(video::create_device(None)?.0) };
        if let Some(device) = &device {
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.unwrap();
            manager.ResetDevice(device, token)?;
            for a in [&reading, &writing] {
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
            }
        }
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(clip), &reading)?;
        let duration = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
        let duration = duration.Anonymous.Anonymous.Anonymous.uhVal as i64;

        let (mut video, mut audio) = (None, None);
        for stream in 0.. {
            let Ok(kind) = reader.GetNativeMediaType(stream, 0) else { break };
            match kind.GetGUID(&MF_MT_MAJOR_TYPE)? {
                MFMediaType_Video if video.is_none() => video = Some((stream, kind)),
                MFMediaType_Audio if audio.is_none() => audio = Some(stream),
                _ => reader.SetStreamSelection(stream, false)?,
            }
        }
        let (video, native) = video.ok_or(windows::core::Error::from(MF_E_INVALIDMEDIATYPE))?;
        let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let rate = native.GetUINT64(&MF_MT_FRAME_RATE)?;
        let source_fps = ((rate >> 32) as f64 / (rate as u32).max(1) as f64).round() as u32;
        let whole = [(size >> 32) as u32, size as u32];
        let Some(plan) = plan(room, duration, whole.into(), source_fps, how) else { return Ok(None) };
        let mut nvidia = match &device {
            Some(d) if how == How::Nvidia => {
                Some(nvidia::Encoder::new(d, whole, [plan.width, plan.height], plan.fps, plan.video_bitrate)?)
            }
            _ => None,
        };

        // The reader makes the picture smaller, except for the NVIDIA encoder, which does that sharper.
        let [width, height] = if nvidia.is_some() { whole } else { [plan.width, plan.height] };
        let nv12 = MFCreateMediaType()?;
        nv12.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        nv12.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        nv12.SetUINT64(&MF_MT_FRAME_SIZE, mp4::pack(width, height))?;
        reader.SetCurrentMediaType(video, None, &nv12)?;

        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(copy), None, &writing)?;
        let small = MFCreateMediaType()?;
        set_video_attributes(&small, plan.width, plan.height, plan.fps)?;
        small.SetGUID(&MF_MT_SUBTYPE, if hevc { &MFVideoFormat_HEVC } else { &MFVideoFormat_H264 })?;
        small.SetUINT32(&MF_MT_AVG_BITRATE, plan.video_bitrate)?;
        let profile = if hevc { eAVEncH265VProfile_Main_420_8.0 } else { eAVEncH264VProfile_High.0 };
        small.SetUINT32(&MF_MT_MPEG2_PROFILE, profile as u32)?;
        if let Some(n) = &nvidia {
            small.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &n.header)?;
        }
        let video_out = writer.AddStream(&small)?;
        set_video_attributes(&nv12, plan.width, plan.height, plan.fps)?;
        // Busy moments may borrow from calm ones, and fewer keyframes leave more room for the rest.
        let how = attributes()?;
        how.SetUINT32(&CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32)?;
        how.SetUINT32(&CODECAPI_AVEncCommonMeanBitRate, plan.video_bitrate)?;
        how.SetUINT32(&CODECAPI_AVEncCommonMaxBitRate, plan.video_bitrate * 2)?;
        how.SetUINT32(&CODECAPI_AVEncMPVGOPSize, plan.fps * 5)?;
        how.SetUINT32(&CODECAPI_AVEncCommonQualityVsSpeed, 100)?;
        if nvidia.is_some() {
            // Same type in and out: it is encoded already.
            writer.SetInputMediaType(video_out, &small, None)?;
        } else {
            writer.SetInputMediaType(video_out, &nv12, &how)?;
        }

        let mut audio_out = None;
        if let Some(audio) = audio {
            let pcm = MFCreateMediaType()?;
            pcm.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            pcm.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            reader.SetCurrentMediaType(audio, None, &pcm)?;
            let pcm = reader.GetCurrentMediaType(audio)?;
            let aac = MFCreateMediaType()?;
            aac.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            aac.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            aac.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            aac.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, plan.audio_rate)?;
            for same in [&MF_MT_AUDIO_NUM_CHANNELS, &MF_MT_AUDIO_SAMPLES_PER_SECOND] {
                aac.SetUINT32(same, pcm.GetUINT32(same)?)?;
            }
            let out = writer.AddStream(&aac)?;
            writer.SetInputMediaType(out, &pcm, None)?;
            audio_out = Some((audio, out));
        }
        writer.BeginWriting()?;

        let frame = SECOND / plan.fps as i64;
        let mut open = 1 + audio_out.is_some() as u32;
        let mut next = 0;
        let mut count = 0;
        let write = |p: Packet, decode: i64| -> Result<()> {
            let sample = mp4::sample(p.pts, frame, p.key, &p.data)?;
            sample.SetUINT64(&MFSampleExtension_DecodeTimestamp, decode as u64)?;
            writer.WriteSample(video_out, &sample)
        };
        while open > 0 {
            let (mut stream, mut flags, mut time, mut sample) = (0, 0, 0, None);
            let all = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
            reader.ReadSample(all, 0, Some(&mut stream), Some(&mut flags), Some(&mut time), Some(&mut sample))?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                open -= 1;
            }
            let Some(sample) = sample else { continue };
            if stream == video {
                if let Some(device) = &device
                    && count % 60 == 0
                {
                    // The game goes first while it is being played, but that makes a copy take minutes.
                    // In another window the user is waiting for the copy.
                    let priority = if game::current().is_some() { -7 } else { 0 };
                    let _ = device.cast::<IDXGIDevice>()?.SetGPUThreadPriority(priority);
                }
                count += 1;
                // Leaves out frames for a lower frame rate. A quarter frame of slack keeps small time errors out.
                if time + frame / 4 < next {
                    continue;
                }
                next = (next + frame).max(time);
                if let Some(n) = &mut nvidia {
                    let picture: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
                    let mut texture: Option<ID3D11Texture2D> = None;
                    picture.GetResource(&ID3D11Texture2D::IID, &mut texture as *mut _ as *mut _)?;
                    n.encode(&texture.unwrap(), picture.GetSubresourceIndex()?, time, write)?;
                    continue;
                }
                sample.SetSampleDuration(frame)?;
                writer.WriteSample(video_out, &sample)?;
            } else if let Some((_, out)) = audio_out {
                writer.WriteSample(out, &sample)?;
            }
        }
        if let Some(n) = &mut nvidia {
            n.finish(write)?;
        }
        writer.Finalize()?;
        Ok(Some(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_fits_the_room() {
        let at = |seconds: i64| plan(LIMIT, seconds * SECOND, (2560, 1440), 60, How::H264);
        let minute = at(60).unwrap();
        assert_eq!((minute.width, minute.height, minute.fps), (1280, 720, 60));
        for (how, fps) in [(How::Nvidia, 60), (How::Hevc, 30)] {
            let hevc = plan(LIMIT, 60 * SECOND, (2560, 1440), 60, how).unwrap();
            assert_eq!((hevc.width, hevc.height, hevc.fps), (1920, 1080, fps));
        }
        assert_eq!(at(20).unwrap().height, 1080);
        assert_eq!((at(120).unwrap().height, at(120).unwrap().fps), (720, 30));
        assert_eq!((at(300).unwrap().width, at(300).unwrap().height), (852, 480));
        assert!(at(360).is_some() && at(600).is_none());
        for s in [5, 60, 200, 360] {
            let p = at(s).unwrap();
            assert!((p.video_bitrate as u64 / 8 + p.audio_rate as u64) * (s as u64) < LIMIT);
        }
        // Never made bigger.
        let p = plan(LIMIT, 10 * SECOND, (640, 360), 30, How::H264).unwrap();
        assert_eq!((p.width, p.height, p.fps), (640, 360, 30));
    }

    #[test]
    fn newest_clip_is_never_a_copy() {
        let folder = std::env::temp_dir().join(format!("afterglow-small-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("GAME")).unwrap();
        assert_eq!(newest(&folder), None);
        for name in ["old.mp4", "GAME\\new.mp4", "GAME\\new Discord.mp4", "note.txt"] {
            std::fs::write(folder.join(name), "x").unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(newest(&folder), Some(folder.join("GAME\\new.mp4")));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_old_copies_of_clips_are_deleted() {
        let folder = std::env::temp_dir().join(format!("afterglow-clean-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("GAME")).unwrap();
        let add = |name: &str, hours: u64| {
            let file = std::fs::File::create(folder.join(name)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(hours * 60 * 60)).unwrap();
        };
        let kept = ["GAME\\a.mp4", "b.mp4", "b Discord.mp4", "gone Discord.mp4", "My Discord party.mp4", "a Discord.txt"];
        for (name, hours) in kept.into_iter().zip([99, 99, 23, 99, 99, 99]) {
            add(name, hours);
        }
        let deleted = ["GAME\\a Discord.mp4", "b Discord part.mp4"];
        for name in deleted {
            add(name, 25);
        }
        clean_up(&folder);
        assert!(kept.iter().all(|n| folder.join(n).exists()));
        assert!(!deleted.iter().any(|n| folder.join(n).exists()));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn file_list_holds_the_path() {
        let data = file_list(Path::new("D:\\a.mp4"));
        assert_eq!(data[0], 20); // where the path starts
        assert_eq!(data.len(), 20 + (8 + 2) * 2);
        assert_eq!(&data[20..24], [b'D', 0, b':', 0]);
    }
}
