//! Soft, quick notes with a little echo. Made when they are played, so no sound file is needed.

use std::f32::consts::TAU;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use windows::Win32::Media::Audio::*;
use windows::core::{PCWSTR, PSTR};

const RATE: usize = 44_100;
/// Silence first, because Bluetooth earbuds miss the start of a sound while they wake up.
const WAKE: f32 = 0.4;
/// Seconds between two notes, how fast the last one fades, and the time left for the echo.
const GAP: f32 = 0.035;
const FADE: f32 = 0.15;
const TAIL: f32 = 1.3;
/// The lowest note, a D.
const BASE: f32 = 293.665;
const ECHO: f32 = 0.3;
/// Delay in seconds and strength of each reflection.
const REFLECTIONS: [(f32, f32); 4] = [(0.0297, 0.74), (0.0371, 0.71), (0.0411, 0.69), (0.0437, 0.67)];

pub struct Sound {
    /// Semitones above `BASE`.
    notes: &'static [i32],
    /// The loudest moment, where 1 is the most a file can hold.
    volume: f32,
}

pub const SAVED: Sound = Sound { notes: &[0, 4, 7, 11, 14], volume: 0.3 };
pub const ON: Sound = Sound { notes: &[0, 7], volume: 0.2 };
pub const OFF: Sound = Sound { notes: &[7, 0], volume: 0.2 };
pub const PROBLEM: Sound = Sound { notes: &[1, 0, 1, 0], volume: 0.3 };

/// Returns when the sound has faded out. `volume` is in percent.
pub fn play(mut sound: Sound, volume: u32) {
    if volume == 0 {
        return;
    }
    sound.volume *= volume as f32 / 100.0;
    let file = wav(&samples(&sound));
    let _ = unsafe { PlaySoundW(PCWSTR(file.as_ptr() as _), None, SND_MEMORY | SND_SYNC | SND_NODEFAULT) };
}

fn samples(sound: &Sound) -> Vec<i16> {
    let rate = RATE as f32;
    let mut dry = vec![0f32; ((WAKE + GAP * sound.notes.len() as f32 + TAIL) * rate) as usize];
    for (n, note) in sound.notes.iter().enumerate() {
        let hz = BASE * 2f32.powf(*note as f32 / 12.0);
        let last = n + 1 == sound.notes.len();
        let (loud, fade) = if last { (0.3, FADE) } else { (0.24, FADE * 0.4) };
        let start = WAKE + n as f32 * GAP;
        for (i, out) in dry.iter_mut().enumerate().skip((start * rate).ceil() as usize) {
            let t = i as f32 / rate - start;
            let tone = (TAU * hz * t).sin() * (-t / fade).exp();
            let overtone = 0.08 * (TAU * hz * 2.0 * t).sin() * (-t / (fade * 0.6)).exp();
            // The short rise avoids a click.
            *out += (tone + overtone) * loud * (t / 0.003).min(1.0);
        }
    }
    let mut all = dry.clone();
    for (delay, strength) in REFLECTIONS {
        let delay = (delay * rate).round() as usize;
        let mut line = vec![0f32; dry.len()];
        let mut soft = 0.0;
        for i in 0..dry.len() {
            let back = if i >= delay { line[i - delay] } else { 0.0 };
            soft += 0.45 * (back - soft);
            line[i] = dry[i] + strength * soft;
            all[i] += ECHO * 0.5 * strength * soft;
        }
    }
    let count = all.len();
    for (i, v) in all.iter_mut().enumerate() {
        *v *= ((count - i - 1) as f32 / (rate * 0.15)).min(1.0);
    }
    let peak = all.iter().fold(0f32, |p, v| p.max(v.abs()));
    all.iter().map(|v| (v / peak * sound.volume * i16::MAX as f32) as i16).collect()
}

/// The small sounds of the quick menu. They must come at once and over each other, which `play` can't do.
#[derive(Clone, Copy)]
pub enum Pop {
    Open,
    /// A bubble comes out.
    Bubble(usize),
    /// The mouse is on a bubble.
    Hover(usize),
    Pick,
    Close,
}

/// A tone that glides from one pitch to another while it fades.
#[derive(Clone, Copy)]
struct Tone {
    from: f32,
    to: f32,
    fade: f32,
    loud: f32,
    /// Samples played.
    at: usize,
    turn: f32,
}

impl Tone {
    fn next(&mut self) -> f32 {
        let t = self.at as f32 / RATE as f32;
        let hz = self.to + (self.from - self.to) * (-t / (self.fade * 0.6)).exp();
        self.turn = (self.turn + hz / RATE as f32).fract();
        self.at += 1;
        // The short rise avoids a click.
        (TAU * self.turn).sin() * (-t / self.fade).exp() * self.loud * (t / 0.002).min(1.0)
    }

    fn is_over(&self) -> bool {
        self.at as f32 / RATE as f32 > self.fade * 7.0
    }
}

fn tones(pop: Pop) -> Vec<Tone> {
    // Notes that sound good in any order.
    let note = |n: usize| BASE * 2f32.powf([0, 2, 4, 7, 9, 12, 14, 16][n.min(7)] as f32 / 12.0);
    let tone = |from: f32, to: f32, fade: f32, loud: f32| Tone { from, to, fade, loud, at: 0, turn: 0.0 };
    match pop {
        Pop::Open => vec![tone(90.0, 240.0, 0.11, 0.22)],
        Pop::Bubble(n) => vec![tone(note(n) * 0.7, note(n) * 1.5, 0.022, 0.07)],
        Pop::Hover(n) => vec![tone(note(n) * 1.8, note(n) * 2.0, 0.035, 0.13), tone(note(n) * 4.0, note(n) * 4.0, 0.012, 0.03)],
        Pop::Pick => vec![tone(BASE, BASE * 3.0, 0.07, 0.2), tone(BASE * 3.0, BASE * 4.0, 0.10, 0.08)],
        Pop::Close => vec![tone(260.0, 100.0, 0.07, 0.16)],
    }
}

/// The speakers, open for as long as there can be small sounds.
pub struct Live(Option<Sender<Pop>>);

impl Live {
    /// `volume` is in percent.
    pub fn new(volume: u32) -> Self {
        if volume == 0 {
            return Live(None);
        }
        let (sender, pops) = channel();
        std::thread::spawn(move || unsafe { mix(&pops, volume as f32 / 100.0) });
        Live(Some(sender))
    }

    pub fn play(&self, pop: Pop) {
        if let Some(sender) = &self.0 {
            // Fails only when there are no speakers.
            let _ = sender.send(pop);
        }
    }
}

/// Keeps the speakers fed until the sender is gone and everything faded out.
unsafe fn mix(pops: &Receiver<Pop>, volume: f32) {
    /// Together 40 ms, which is how late a sound can be.
    const PARTS: usize = 4;
    const SIZE: usize = RATE / 100;
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE as u32,
        nAvgBytesPerSec: RATE as u32 * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    unsafe {
        let mut out = HWAVEOUT::default();
        if waveOutOpen(Some(&mut out), WAVE_MAPPER, &format, None, None, CALLBACK_NULL) != 0 {
            return;
        }
        let mut sounds = vec![[0i16; SIZE]; PARTS];
        let mut heads: Vec<WAVEHDR> =
            sounds.iter_mut().map(|s| WAVEHDR { lpData: PSTR(s.as_mut_ptr() as _), dwBufferLength: SIZE as u32 * 2, ..Default::default() }).collect();
        let size = size_of::<WAVEHDR>() as u32;
        for head in &mut heads {
            waveOutPrepareHeader(out, head, size);
            head.dwFlags |= WHDR_DONE;
        }
        let (mut playing, mut wanted): (Vec<Tone>, bool) = (Vec::new(), true);
        // The last ones still have to be heard.
        let mut rest = PARTS + 2;
        while rest > 0 {
            loop {
                match pops.try_recv() {
                    Ok(pop) => playing.extend(tones(pop)),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        wanted = false;
                        break;
                    }
                }
            }
            for (head, sound) in heads.iter_mut().zip(&mut sounds) {
                let flags = std::ptr::read_volatile(&raw const head.dwFlags as *const [u8; 4]);
                if u32::from_ne_bytes(flags) & WHDR_DONE == 0 {
                    continue;
                }
                for sample in sound.iter_mut() {
                    let all: f32 = playing.iter_mut().map(Tone::next).sum();
                    *sample = (all.clamp(-1.0, 1.0) * volume * i16::MAX as f32) as i16;
                }
                playing.retain(|t| !t.is_over());
                head.dwFlags &= !WHDR_DONE;
                if waveOutWrite(out, head, size) != 0 {
                    // The speakers are gone.
                    wanted = false;
                    playing.clear();
                }
                if !wanted && playing.is_empty() {
                    rest = rest.saturating_sub(1);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        waveOutReset(out);
        for head in &mut heads {
            waveOutUnprepareHeader(out, head, size);
        }
        waveOutClose(out);
    }
}

/// A 16-bit mono WAV file in memory.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let size = samples.len() as u32 * 2;
    let mut file = Vec::with_capacity(44 + size as usize);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36 + size).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    file.extend_from_slice(&(RATE as u32).to_le_bytes());
    file.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
    file.extend_from_slice(b"\x02\0\x10\0data");
    file.extend_from_slice(&size.to_le_bytes());
    file.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_small_sounds_are_soft_and_do_not_click() {
        let all = [Pop::Open, Pop::Bubble(0), Pop::Bubble(5), Pop::Hover(0), Pop::Hover(5), Pop::Pick, Pop::Close];
        for (n, pop) in all.into_iter().enumerate() {
            let mut tones = tones(pop);
            let mut samples = Vec::new();
            while tones.iter().any(|t| !t.is_over()) {
                samples.push(tones.iter_mut().map(Tone::next).sum::<f32>());
            }
            let peak = samples.iter().fold(0f32, |p, v| p.max(v.abs()));
            assert!((0.02..0.3).contains(&peak), "{n}: peak {peak}");
            assert!(samples[0].abs() < 0.001 && samples.last().unwrap().abs() < 0.001, "{n}");
            assert!(samples.len() < RATE, "{n}");
        }
    }

    #[test]
    fn sounds_are_not_too_loud_and_start_and_end_without_a_click() {
        for (name, sound) in [("saved", SAVED), ("on", ON), ("off", OFF), ("problem", PROBLEM)] {
            let s = samples(&sound);
            let peak = s.iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!((6_000..10_000).contains(&peak), "{name}: peak {peak}");
            assert!(s[0].abs() < 50 && s.last().unwrap().abs() < 50);
            assert_eq!(wav(&s).len(), 44 + s.len() * 2);
            // To listen to them, set AFTERGLOW_TONES to a folder.
            if let Some(folder) = std::env::var_os("AFTERGLOW_TONES") {
                std::fs::write(std::path::Path::new(&folder).join(name).with_extension("wav"), wav(&s)).unwrap();
            }
        }
    }
}