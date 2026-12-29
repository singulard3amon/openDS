//! Sound: a software mixer that the platform's audio thread pulls from ([`Mixer::mix`]), the
//! game's FSB sound banks ([`Audio`], decoded with [`crate::mp3`]), and [`Cues`], which turn
//! what changed in the world this frame into sounds (DS1's own samples from `frpg_main`).
//!
//! The mixer owns no platform code: the player wraps it in an SDL audio callback. Music is
//! decoded from MP3 on the fly (a 5-minute track would be 50 MB as PCM); effects are decoded
//! once and cached.
use crate::fev::{self, Fsb};
use crate::mp3::{self, Pcm};
use crate::vfs::{FileSpan, Vfs};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

/// Output rate asked of the platform (the device may pick another; see [`Mixer::set_rate`]).
pub const RATE: u32 = 44100;
/// Voices mixed at once; the oldest effect stops when a new one needs room.
pub const MAX_VOICES: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    Sfx = 0,
    Music = 1,
    /// Looping area ambience: at the effects volume, but never dropped for a new effect.
    Ambience = 2,
}

/// A streamed MP3 track (music): frames are decoded as the mixer reaches them.
pub struct Stream {
    data: Arc<Vec<u8>>,
    /// The sample's bytes in `data`.
    start: usize,
    end: usize,
    at: usize,
    first: mp3::Header,
    dec: mp3::Decoder,
    /// Decoded interleaved samples; `buf_frame` is the stream frame index of `buf[0]`.
    buf: Vec<i16>,
    buf_frame: usize,
    /// Total sample frames (the FSB length) and channels.
    frames: usize,
    channels: usize,
}

impl Stream {
    pub fn new(data: Arc<Vec<u8>>, s: &fev::Sample) -> Option<Stream> {
        let (start, end) = (s.offset, s.offset + s.data_len as usize);
        let (_, first) = mp3::next_frame(data.get(start..end)?, 0, None)?;
        Some(Stream { data, start, end, at: start, first, dec: mp3::Decoder::default(), buf: Vec::new(), buf_frame: 0, frames: s.length_samples as usize, channels: first.channels })
    }

    /// Decodes until stream frame `f` is buffered; false past the end.
    fn fill(&mut self, f: usize) -> bool {
        while f >= self.buf_frame + self.buf.len() / self.channels {
            // Drop what the mixer has passed (keep one frame for interpolation).
            let keep_from = f.saturating_sub(1).max(self.buf_frame);
            let drop = (keep_from - self.buf_frame) * self.channels;
            if drop > 0 {
                self.buf.drain(..drop.min(self.buf.len()));
                self.buf_frame = keep_from;
            }
            let d = &self.data[self.start..self.end];
            let Some((pos, h)) = mp3::next_frame(d, self.at - self.start, Some(&self.first)) else { return false };
            self.dec.frame(&d[pos..pos + h.len], &mut self.buf);
            self.at = self.start + pos + h.len;
        }
        true
    }

    /// A whole MP3 file (a converted movie's sound, `tools/convert_movies.sh`), streamed like
    /// music: past an ID3v2 tag and the encoder's Xing/Info frame (a silent frame carrying the
    /// stream's length), so the sound starts with the picture.
    pub fn from_mp3(data: Arc<Vec<u8>>) -> Option<Stream> {
        let mut start = 0;
        if data.len() >= 10 && &data[..3] == b"ID3" {
            let s = &data[6..10];
            start = 10 + ((s[0] as usize & 0x7f) << 21 | (s[1] as usize & 0x7f) << 14 | (s[2] as usize & 0x7f) << 7 | (s[3] as usize & 0x7f));
        }
        let (pos, first) = mp3::next_frame(data.get(start..)?, 0, None)?;
        start += pos;
        let head = &data[start..(start + first.len).min(data.len())];
        if head.windows(4).any(|w| w == b"Xing" || w == b"Info") {
            start += first.len;
        }
        // Its length: every frame's samples.
        let (mut frames, mut at) = (0, 0);
        while let Some((p, h)) = mp3::next_frame(&data[start..], at, Some(&first)) {
            frames += h.samples();
            at = p + h.len;
        }
        let end = data.len();
        Some(Stream { data, start, end, at: start, first, dec: mp3::Decoder::default(), buf: Vec::new(), buf_frame: 0, frames, channels: first.channels })
    }

    fn rewind(&mut self) {
        self.at = self.start;
        self.dec = mp3::Decoder::default();
        self.buf.clear();
        self.buf_frame = 0;
    }
}

enum Source {
    Pcm(Arc<Pcm>),
    Stream(Box<Stream>),
}

impl Source {
    fn channels(&self) -> usize {
        match self {
            Source::Pcm(p) => p.channels.max(1) as usize,
            Source::Stream(s) => s.channels,
        }
    }

    fn rate(&self) -> u32 {
        match self {
            Source::Pcm(p) => p.rate,
            Source::Stream(s) => s.first.rate,
        }
    }

    fn frames(&self) -> usize {
        match self {
            Source::Pcm(p) => p.frames(),
            Source::Stream(s) => s.frames,
        }
    }

    /// Sample frame `f` as (left, right); None past the end.
    fn frame(&mut self, f: usize) -> Option<(f32, f32)> {
        if f >= self.frames() {
            return None;
        }
        let ch = self.channels();
        let (buf, i) = match self {
            Source::Pcm(p) => (&p.samples[..], f * ch),
            Source::Stream(s) => {
                if !s.fill(f) {
                    return None;
                }
                (&s.buf[..], (f - s.buf_frame) * ch)
            }
        };
        let l = *buf.get(i)? as f32;
        let r = if ch > 1 { *buf.get(i + 1)? as f32 } else { l };
        Some((l, r))
    }

    fn rewind(&mut self) {
        if let Source::Stream(s) = self {
            s.rewind();
        }
    }
}

pub struct Voice {
    id: u32,
    bus: Bus,
    src: Source,
    /// Position in source frames.
    pos: f64,
    gain: [f32; 2],
    looped: bool,
    /// Fade: gain multiplier now and its change per output frame (negative = fading out).
    level: f32,
    fade: f32,
}

/// Commands from the game thread to the mixer.
pub enum Cmd {
    Play(Box<Voice>),
    /// Stop a voice, fading over `secs` (0 = at once).
    Stop { id: u32, secs: f32 },
    StopBus { bus: Bus, secs: f32 },
    Volume { bus: Bus, gain: f32 },
    /// A voice's left/right gain (a looping emitter as the hero moves).
    Gain { id: u32, gain: [f32; 2] },
}

/// The mixing half, run by the audio thread.
pub struct Mixer {
    rx: Receiver<Cmd>,
    voices: Vec<Voice>,
    rate: u32,
    volume: [f32; 3],
}

impl Mixer {
    pub fn new(rate: u32) -> (Mixer, Sender<Cmd>) {
        let (tx, rx) = channel();
        (Mixer { rx, voices: Vec::new(), rate: rate.max(1), volume: [1.0, 0.7, 1.0] }, tx)
    }

    /// The device's actual rate.
    pub fn set_rate(&mut self, rate: u32) {
        self.rate = rate.max(1);
    }

    pub fn voices(&self) -> usize {
        self.voices.len()
    }

    fn command(&mut self, c: Cmd) {
        let frames = |secs: f32, rate: u32| (secs * rate as f32).max(1.0);
        match c {
            Cmd::Play(v) => {
                if self.voices.len() >= MAX_VOICES {
                    if let Some(i) = self.voices.iter().position(|v| v.bus == Bus::Sfx) {
                        self.voices.remove(i);
                    } else {
                        return;
                    }
                }
                self.voices.push(*v);
            }
            Cmd::Stop { id, secs } => {
                let rate = self.rate;
                for v in self.voices.iter_mut().filter(|v| v.id == id) {
                    v.fade = -v.level / frames(secs, rate);
                }
            }
            Cmd::StopBus { bus, secs } => {
                let rate = self.rate;
                for v in self.voices.iter_mut().filter(|v| v.bus == bus) {
                    v.fade = -v.level / frames(secs, rate);
                }
            }
            Cmd::Volume { bus, gain } => self.volume[bus as usize] = gain.clamp(0.0, 1.0),
            Cmd::Gain { id, gain } => {
                for v in self.voices.iter_mut().filter(|v| v.id == id) {
                    v.gain = gain;
                }
            }
        }
    }

    /// Fills `out` (interleaved stereo) with the mix of every voice.
    pub fn mix(&mut self, out: &mut [i16]) {
        while let Ok(c) = self.rx.try_recv() {
            self.command(c);
        }
        let frames = out.len() / 2;
        let mut acc = vec![0.0f32; frames * 2];
        let rate = self.rate as f64;
        for v in self.voices.iter_mut() {
            let step = v.src.rate() as f64 / rate;
            let vol = self.volume[if v.bus == Bus::Music { Bus::Music } else { Bus::Sfx } as usize];
            for k in 0..frames {
                let i = v.pos as usize;
                let t = (v.pos - i as f64) as f32;
                let Some(a) = v.src.frame(i) else {
                    if v.looped && i > 0 {
                        v.src.rewind();
                        v.pos = 0.0;
                        continue;
                    }
                    v.level = 0.0;
                    v.fade = -1.0;
                    break;
                };
                let b = v.src.frame(i + 1).unwrap_or(a);
                let g = v.level * vol;
                acc[2 * k] += (a.0 + (b.0 - a.0) * t) * v.gain[0] * g;
                acc[2 * k + 1] += (a.1 + (b.1 - a.1) * t) * v.gain[1] * g;
                v.pos += step;
                if v.fade != 0.0 {
                    v.level = (v.level + v.fade).clamp(0.0, 1.0);
                    if v.level <= 0.0 {
                        break;
                    }
                }
            }
        }
        self.voices.retain(|v| v.level > 0.0);
        for (o, a) in out.iter_mut().zip(&acc) {
            *o = a.round().clamp(-32768.0, 32767.0) as i16;
        }
    }
}

/// A sound bank: the FSB file (whole, or only its header with `span` to read samples from)
/// and its decoded effects.
struct Bank {
    data: Arc<Vec<u8>>,
    span: Option<FileSpan>,
    /// The bank's FEV event project (header-only banks), to find an event's wave.
    fev: Option<Vec<u8>>,
    /// The last track read from a header-only bank, kept so coming back to it is free.
    track: Option<(String, Arc<Vec<u8>>, fev::Sample)>,
    fsb: Fsb,
    cache: HashMap<String, Option<Arc<Pcm>>>,
    /// Event name -> the waves it picks from (empty: the bank lacks it), resolved once.
    events: HashMap<String, Vec<String>>,
    /// Event name -> its volume and 3D distances (FEV), resolved once.
    props: HashMap<String, Option<fev::EventProps>>,
}

impl Bank {
    /// The bytes holding sample `s`, and `s` relative to them.
    fn bytes(&self, s: &fev::Sample) -> Option<(Arc<Vec<u8>>, fev::Sample)> {
        match &self.span {
            None => Some((self.data.clone(), s.clone())),
            Some(span) => {
                let d = span.read(s.offset as u64, s.data_len as usize).ok()?;
                (d.len() == s.data_len as usize).then(|| (Arc::new(d), fev::Sample { offset: 0, ..s.clone() }))
            }
        }
    }
}

/// The game side: banks, decoding and commands to the mixer. Without an output (no device,
/// `--no-audio`, tests) every call is a cheap no-op.
pub struct Audio {
    tx: Option<Sender<Cmd>>,
    banks: HashMap<String, Bank>,
    next: u32,
    music: Option<(String, u32)>,
    /// Random state for picking an event's wave variant.
    next_pick: u32,
}

impl Audio {
    pub fn new(tx: Option<Sender<Cmd>>) -> Audio {
        Audio { tx, banks: HashMap::new(), next: 1, music: None, next_pick: 1 }
    }

    pub fn enabled(&self) -> bool {
        self.tx.is_some()
    }

    /// Reads `/sound/<bank>.fsb` (once).
    pub fn load_bank(&mut self, vfs: &Vfs, bank: &str) -> bool {
        if !self.enabled() {
            return false;
        }
        if self.banks.contains_key(bank) {
            return true;
        }
        let path = format!("/sound/{bank}.fsb");
        let Ok(data) = vfs.read(&path) else {
            crate::logln!("sound bank {path} missing");
            return false;
        };
        match fev::parse_fsb(&data) {
            Ok(fsb) => {
                let fev = vfs.read(&format!("/sound/{bank}.fev")).ok();
                self.banks.insert(bank.to_string(), Bank { data: Arc::new(data), span: None, fev, track: None, fsb, cache: HashMap::new(), events: HashMap::new(), props: HashMap::new() });
                true
            }
            Err(e) => {
                crate::logln!("sound bank {path}: {e}");
                false
            }
        }
    }

    /// Opens `/sound/<bank>.fsb` reading only its directory; samples are read from the archive
    /// when played. For the map `sm` banks (up to 126 MB, mostly voices and cutscene tracks).
    pub fn open_bank(&mut self, vfs: &Vfs, bank: &str) -> bool {
        if !self.enabled() {
            return false;
        }
        if self.banks.contains_key(bank) {
            return true;
        }
        let path = format!("/sound/{bank}.fsb");
        let Some(span) = vfs.locate(&path) else {
            crate::logln!("sound bank {path} missing");
            return false;
        };
        let head = span.read(0, 0x30).ok().filter(|h| h.len() == 0x30 && h.starts_with(b"FSB4"));
        let dir = head.map(|h| u32::from_le_bytes([h[8], h[9], h[10], h[11]]) as usize);
        match dir.and_then(|n| span.read(0, 0x30 + n).ok()).map(|h| fev::parse_fsb(&h)) {
            Some(Ok(fsb)) => {
                self.banks.insert(bank.to_string(), Bank { data: Arc::new(Vec::new()), span: Some(span), fev: vfs.read(&format!("/sound/{bank}.fev")).ok(), track: None, fsb, cache: HashMap::new(), events: HashMap::new(), props: HashMap::new() });
                true
            }
            Some(Err(e)) => {
                crate::logln!("sound bank {path}: {e}");
                false
            }
            None => {
                crate::logln!("sound bank {path}: unreadable header");
                false
            }
        }
    }

    /// Frees every bank but `keep`.
    pub fn retain_banks(&mut self, keep: &[&str]) {
        self.banks.retain(|name, _| keep.contains(&name.as_str()));
    }

    pub fn has_bank(&self, bank: &str) -> bool {
        self.banks.contains_key(bank)
    }

    pub fn has_sample(&self, bank: &str, name: &str) -> bool {
        self.banks.get(bank).is_some_and(|b| b.fsb.find(name).is_some())
    }

    /// The music track playing (or fading in).
    pub fn music_name(&self) -> Option<&str> {
        self.music.as_ref().map(|(n, _)| n.as_str())
    }

    /// Frees a bank (a playing stream keeps its own reference to the data).
    pub fn drop_bank(&mut self, bank: &str) {
        self.banks.remove(bank);
    }

    fn send(&self, c: Cmd) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(c);
        }
    }

    fn id(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        self.next
    }

    /// Decoded effect `name` of a loaded bank (cached).
    pub fn sample(&mut self, bank: &str, name: &str) -> Option<Arc<Pcm>> {
        let b = self.banks.get_mut(bank)?;
        if let Some(p) = b.cache.get(name) {
            return p.clone();
        }
        let p = b.fsb.find(name).and_then(|s| b.bytes(s)).and_then(|(d, s)| fev::decode_sample(&d, &s)).map(Arc::new);
        if p.is_none() {
            crate::logln!("sound {bank}/{name} not found");
        }
        b.cache.insert(name.to_string(), p.clone());
        p
    }

    /// Drops a decoded wave from `bank`'s cache (a voice line, heard once: the `sm` banks hold
    /// up to 1664 of them). A voice still playing keeps its own copy.
    pub fn forget(&mut self, bank: &str, name: &str) {
        if let Some(b) = self.banks.get_mut(bank) {
            b.cache.remove(name);
        }
    }

    /// Plays effect `name` from `bank` at `gain`, panned -1 (left) .. 1 (right).
    pub fn play(&mut self, bank: &str, name: &str, gain: f32, pan: f32) -> Option<u32> {
        if !self.enabled() {
            return None;
        }
        let pcm = self.sample(bank, name)?;
        let id = self.id();
        let pan = pan.clamp(-1.0, 1.0);
        let gain = [gain * (1.0 - pan.max(0.0)), gain * (1.0 + pan.min(0.0))];
        self.send(Cmd::Play(Box::new(Voice { id, bus: Bus::Sfx, src: Source::Pcm(pcm), pos: 0.0, gain, looped: false, level: 1.0, fade: 0.0 })));
        Some(id)
    }

    /// Plays the game's sound `event` (`p180101100`, `o854901001`) from `bank`: the wave its FEV
    /// event names, else a wave of that name or its first variant (`o854901001a`). Returns the
    /// voice and the sound's length in seconds.
    pub fn play_event(&mut self, bank: &str, event: &str, gain: f32) -> Option<(u32, f32)> {
        self.play_event_at(bank, event, gain, 0.0)
    }

    /// A wave event `event` plays in `bank`: one of its variants, picked at random as FMOD
    /// does (the list is cached).
    fn event_wave(&mut self, bank: &str, event: &str) -> Option<String> {
        self.next_pick = self.next_pick.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        let pick = (self.next_pick >> 16) as usize;
        let b = self.banks.get_mut(bank)?;
        if !b.events.contains_key(event) {
            let mut waves: Vec<String> = b.fev.as_deref().map(|f| fev::event_waves(f, event)).unwrap_or_default();
            waves.retain(|w| b.fsb.find(w).is_some());
            if waves.is_empty() {
                waves.extend([event.to_string(), format!("{event}a")].into_iter().filter(|w| b.fsb.find(w).is_some()).take(1));
            }
            b.events.insert(event.to_string(), waves);
        }
        let waves = &b.events[event];
        (!waves.is_empty()).then(|| waves[pick % waves.len()].clone())
    }

    /// Event `event`'s own volume and 3D distances in `bank` (its FEV), if it has them.
    pub fn event_props(&mut self, bank: &str, event: &str) -> Option<fev::EventProps> {
        let b = self.banks.get_mut(bank)?;
        if !b.props.contains_key(event) {
            let p = b.fev.as_deref().and_then(|f| fev::event_props(f, event));
            b.props.insert(event.to_string(), p);
        }
        b.props[event]
    }

    /// Whether `bank` has a sound for `event`.
    pub fn has_event(&mut self, bank: &str, event: &str) -> bool {
        self.enabled() && self.event_wave(bank, event).is_some()
    }

    /// [`Audio::play_event`] panned -1 (left) .. 1 (right).
    pub fn play_event_at(&mut self, bank: &str, event: &str, gain: f32, pan: f32) -> Option<(u32, f32)> {
        if !self.enabled() {
            return None;
        }
        let wave = self.event_wave(bank, event)?;
        let pcm = self.sample(bank, &wave)?;
        let secs = pcm.samples.len() as f32 / (pcm.rate.max(1) as f32 * pcm.channels.max(1) as f32);
        let id = self.id();
        let pan = pan.clamp(-1.0, 1.0);
        let gain = [gain * (1.0 - pan.max(0.0)), gain * (1.0 + pan.min(0.0))];
        self.send(Cmd::Play(Box::new(Voice { id, bus: Bus::Sfx, src: Source::Pcm(pcm), pos: 0.0, gain, looped: false, level: 1.0, fade: 0.0 })));
        Some((id, secs))
    }

    /// Loops the game's sound `event` from `bank`, fading in over `fade_in` seconds: an area's
    /// ambience bed (MSB sound type 0: `a180000002` "turtorial" streamed from `frpg_sm18`,
    /// `a180100001` "fry" from `frpg_m18`). Header-only banks stream it; loaded banks decode.
    pub fn loop_event(&mut self, bank: &str, event: &str, gain: f32, fade_in: f32) -> Option<u32> {
        if !self.enabled() {
            return None;
        }
        let wave = self.event_wave(bank, event)?;
        let streamed = self.banks.get(bank)?.span.is_some();
        let (src, rate) = if streamed {
            let b = self.banks.get(bank)?;
            let (d, s) = b.bytes(b.fsb.find(&wave)?)?;
            let stream = Stream::new(d, &s)?;
            let rate = stream.first.rate as f32;
            (Source::Stream(Box::new(stream)), rate)
        } else {
            let pcm = self.sample(bank, &wave)?;
            let rate = pcm.rate as f32;
            (Source::Pcm(pcm), rate)
        };
        let id = self.id();
        let fade = if fade_in > 0.0 { 1.0 / (fade_in * rate.max(1.0)) } else { 0.0 };
        self.send(Cmd::Play(Box::new(Voice { id, bus: Bus::Ambience, src, pos: 0.0, gain: [gain; 2], looped: true, level: if fade > 0.0 { 1e-4 } else { 1.0 }, fade })));
        Some(id)
    }

    /// Sets a playing voice's gain at `pan` -1 (left) .. 1 (right).
    pub fn set_gain(&mut self, id: u32, gain: f32, pan: f32) {
        let pan = pan.clamp(-1.0, 1.0);
        self.send(Cmd::Gain { id, gain: [gain * (1.0 - pan.max(0.0)), gain * (1.0 + pan.min(0.0))] });
    }

    /// Fades voice `id` out over `secs`.
    pub fn stop(&mut self, id: u32, secs: f32) {
        self.send(Cmd::Stop { id, secs });
    }

    /// Streams `name` (an FMOD event of a bank opened with `open_bank`, or a wave) from `bank` as
    /// looping music, fading in; the previous track fades out.
    /// Playing the track already playing does nothing.
    pub fn music(&mut self, bank: &str, name: &str, gain: f32, fade_in: f32) {
        if !self.enabled() || self.music.as_ref().is_some_and(|(n, _)| n == name) {
            return;
        }
        self.stop_music(fade_in.max(0.5));
        let Some(b) = self.banks.get_mut(bank) else { return };
        let bytes = match &b.track {
            Some((n, d, s)) if n == name => Some((d.clone(), s.clone())),
            _ => {
                // `name` is an event (the game's sound id); its wave may be named otherwise.
                let wave = b.fev.as_deref().and_then(|f| fev::event_wave(f, name));
                let sample = wave.as_deref().and_then(|w| b.fsb.find(w)).or_else(|| b.fsb.find(name));
                let got = sample.and_then(|s| b.bytes(s));
                if let (Some((d, s)), Some(_)) = (&got, &b.span) {
                    b.track = Some((name.to_string(), d.clone(), s.clone()));
                }
                got
            }
        };
        let Some(stream) = bytes.and_then(|(d, s)| Stream::new(d, &s)) else {
            crate::logln!("music {bank}/{name} not found");
            // Remembered so the caller asking every frame doesn't retry.
            self.music = Some((name.to_string(), 0));
            return;
        };
        let id = self.id();
        let rate = stream.first.rate as f32;
        let fade = if fade_in > 0.0 { 1.0 / (fade_in * rate) } else { 0.0 };
        self.send(Cmd::Play(Box::new(Voice { id, bus: Bus::Music, src: Source::Stream(Box::new(stream)), pos: 0.0, gain: [gain; 2], looped: true, level: if fade > 0.0 { 1e-4 } else { 1.0 }, fade })));
        self.music = Some((name.to_string(), id));
    }

    /// Plays a whole MP3 file once on the music bus (a movie's sound); its voice.
    pub fn play_mp3(&mut self, data: Arc<Vec<u8>>, gain: f32) -> Option<u32> {
        if !self.enabled() {
            return None;
        }
        let stream = Stream::from_mp3(data)?;
        let id = self.id();
        self.send(Cmd::Play(Box::new(Voice { id, bus: Bus::Music, src: Source::Stream(Box::new(stream)), pos: 0.0, gain: [gain; 2], looped: false, level: 1.0, fade: 0.0 })));
        Some(id)
    }

    pub fn stop_music(&mut self, secs: f32) {
        if let Some((_, id)) = self.music.take() {
            self.send(Cmd::Stop { id, secs });
        }
    }

    pub fn stop_all(&mut self, secs: f32) {
        self.music = None;
        self.send(Cmd::StopBus { bus: Bus::Music, secs });
        self.send(Cmd::StopBus { bus: Bus::Sfx, secs });
        self.send(Cmd::StopBus { bus: Bus::Ambience, secs });
    }
}

/// The general sound bank: menu, item, combat and voice effects.
pub const MAIN_BANK: &str = "frpg_main";

/// A TAE sound's event names to try, best first: type 1 `c` (voices, swings); 8 sounds by the
/// floor: the TAE's id is the action with stone in its last two digits (1001 walk, 2001 run,
/// 3001 landing, 6001 falling down), and the floor's hit material takes their place (3 soil,
/// 4 wood, 5 grass, 9 iron, 21 water: "asioto-mizu" wading and running, 23 the swamp's
/// "wet_foot4" (frpg_m14), 7 snow (frpg_m11), 28 carpet (frpg_m15) ...; with no floor, or one
/// no bank has, the TAE's own: stone); 5 `s` effects; 3 `o` objects. Armour rattles (9) and
/// the rest are not played.
pub fn anim_sound_names(kind: i32, id: i32, floor: Option<u32>) -> Vec<String> {
    match kind {
        1 => vec![format!("c{id:09}")],
        8 => floor.filter(|&m| m > 1 && m < 100).map(|m| format!("c{:09}", id - id.rem_euclid(100) + m as i32)).into_iter().chain([format!("c{id:09}"), format!("c{:09}", id + 1)]).collect(),
        5 => vec![format!("s{id:09}")],
        3 => vec![format!("o{id:09}")],
        _ => Vec::new(),
    }
}

/// The bank and event an animation sound plays: the first of [`anim_sound_names`] that one of
/// `banks` (in order: the character's own, frpg_main, the area's) has.
pub fn pick_anim_sound(kind: i32, id: i32, floor: Option<u32>, banks: &[&str], mut has: impl FnMut(&str, &str) -> bool) -> Option<(String, String)> {
    anim_sound_names(kind, id, floor).into_iter().find_map(|n| banks.iter().find(|b| has(b, &n)).map(|b| (b.to_string(), n)))
}
/// Title and system music.
pub const TITLE_BANK: &str = "frpg_smain";
pub const TITLE_MUSIC: &str = "config";

/// What the cue detector compares between frames.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snap {
    pub drinking: bool,
    pub items: u32,
    pub hp: f32,
    /// Attacks that hurt the hero so far ([`crate::actor::Hero::hits_taken`]).
    pub hits: u32,
    pub dead: bool,
    /// The hero's attack hit window is open (the blade is moving).
    pub swinging: bool,
    pub guard_hits: bool,
    pub npc_hits: u32,
    pub npc_dead: usize,
    pub souls: i64,
    /// Which menu is open (0 none) and its selection.
    pub menu: (u8, usize),
    pub shop: bool,
    /// The hero is poisoned, toxic, bleeding, cursed ([`crate::speffect::STATUSES`] order).
    pub statuses: [bool; 4],
}

impl Snap {
    pub fn of(w: &crate::game::World) -> Snap {
        let hero = w.hero.as_ref().map(|(_, h)| h);
        let menu = if let Some(s) = w.item_menu {
            // The item menu and its questions move the cursor too (each state its own number).
            use crate::game::ItemPopup;
            let p = match w.item_popup {
                None => 0,
                Some(ItemPopup::Menu(k)) => 1 + k,
                Some(ItemPopup::Move) => 5,
                Some(ItemPopup::Reset { ok }) => 6 + ok,
                Some(ItemPopup::Drop { n, ok }) => 10 + ok + 2 * n as usize,
            };
            (1, s * 100_000 + p)
        } else if let Some(m) = &w.shop {
            (2, m.sel)
        } else if let Some(m) = &w.equip_menu {
            (3, m.slot * 1000 + m.pick.as_ref().map_or(999, |p| p.1))
        } else if let Some(m) = &w.level_menu {
            (4, m.sel)
        } else {
            (0, 0)
        };
        Snap {
            // The drinking stage of the drink clip (or the timer drink without clips).
            drinking: hero.is_some_and(|h| h.estus.drinking > 0.0 || matches!(h.action, crate::actor::Action::Drink(1))),
            items: w.inventory.items.iter().map(|i| i.num).sum(),
            hp: hero.map_or(0.0, |h| h.hp),
            hits: hero.map_or(0, |h| h.hits_taken),
            dead: hero.is_some_and(|h| h.dead()),
            swinging: hero.is_some_and(|h| h.attack_active),
            guard_hits: hero.is_some_and(|h| matches!(h.action, crate::actor::Action::GuardHit)),
            npc_hits: w.npcs.iter().map(|n| n.hit_by).sum(),
            npc_dead: w.npcs.iter().filter(|n| n.dead()).count(),
            souls: w.progress.souls,
            menu,
            shop: w.shop.is_some(),
            statuses: crate::speffect::STATUSES.map(|s| hero.is_some_and(|h| h.effects.afflicted(s))),
        }
    }
}

/// A sound to play from [`MAIN_BANK`], at a gain.
pub type Cue = (&'static str, f32);

/// The sound of status `s` taking hold (frpg_main's `abnormal-status-*` waves).
pub fn status_sound(s: crate::speffect::Status) -> Option<&'static str> {
    use crate::speffect::Status;
    match s {
        Status::Poison => Some("abnormal-status-poison"),
        Status::Toxic => Some("abnormal-status-epidemic"),
        Status::Bleed => Some("abnormal-status-blood"),
        Status::Curse => None,
    }
}

/// Which map track plays. A track keeps playing until the hero has been out of its region for
/// `MusicPicker::LINGER` seconds, so walking along a region's edge (Firelink's is a 14 m
/// sphere) doesn't restart it again and again.
#[derive(Debug, Default)]
pub struct MusicPicker {
    current: Option<String>,
    outside: f32,
}

impl MusicPicker {
    pub const LINGER: f32 = 4.0;

    /// `want`: the track for where the hero is now. Returns the track to play.
    pub fn update(&mut self, want: Option<String>, dt: f32) -> Option<&str> {
        match want {
            Some(w) => {
                self.current = Some(w);
                self.outside = 0.0;
            }
            None => {
                self.outside += dt;
                if self.outside >= Self::LINGER {
                    self.current = None;
                }
            }
        }
        self.current.as_deref()
    }
}

/// Turns state changes into sounds.
#[derive(Default)]
pub struct Cues {
    prev: Option<Snap>,
}

impl Cues {
    pub fn update(&mut self, now: Snap) -> Vec<Cue> {
        let out = match self.prev.take() {
            Some(p) => self.diff(&p, &now),
            None => Vec::new(),
        };
        self.prev = Some(now);
        out
    }

    /// Forgets the last frame (a new map: nothing to compare with).
    pub fn reset(&mut self) {
        self.prev = None;
    }

    fn diff(&self, p: &Snap, n: &Snap) -> Vec<Cue> {
        let mut c = Vec::new();
        // Menus.
        if n.menu.0 != p.menu.0 {
            c.push(if n.menu.0 == 0 { ("CURSOL_CANCEL", 0.6) } else { ("CURSOL_SELECT", 0.6) });
        } else if n.menu.0 != 0 && n.menu.1 != p.menu.1 {
            // Equipment: a list opened or closed inside the menu.
            let picked = n.menu.0 == 3 && (n.menu.1 % 1000 == 999) != (p.menu.1 % 1000 == 999);
            c.push(if picked { ("CURSOL_OK", 0.6) } else { ("CURSOL_MOVE", 0.5) });
        }
        if n.items > p.items {
            c.push(if n.shop { ("CURSOL_OK", 0.7) } else { ("ITEMGET", 0.8) });
        }
        // The hero's drink, swings, hurts and death and every blow sound from the animations'
        // own sounds (TAE: the gulp, the whoosh, the thud and his voice) and the blows' hit
        // sounds by material ([`crate::combat::HitSound`]), heard where they happen. (These
        // cues played them flat, loud and twice: every blow sounded like a blade in flesh.)
        if n.souls > p.souls && n.npc_dead > p.npc_dead {
            c.push(("soul-suck", 0.6));
        }
        // A status taking hold: frpg_main's abnormal-status-poison, -epidemic (toxic), -blood
        // (the bleed's burst). The curse has none of its own.
        for (k, s) in crate::speffect::STATUSES.into_iter().enumerate() {
            if n.statuses[k] && !p.statuses[k] {
                if let Some(name) = status_sound(s) {
                    c.push((name, 0.8));
                }
            }
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Poison taking hold plays its sound once; staying poisoned plays nothing more.
    #[test]
    fn a_status_taking_hold_sounds_once() {
        let mut c = Cues::default();
        let calm = Snap::default();
        let poisoned = Snap { statuses: [true, false, false, false], ..Snap::default() };
        assert!(c.update(calm.clone()).is_empty());
        assert_eq!(c.update(poisoned.clone()), vec![("abnormal-status-poison", 0.8)]);
        assert!(c.update(poisoned).is_empty());
        assert!(c.update(calm).is_empty(), "cured: silent");
        assert_eq!(status_sound(crate::speffect::Status::Curse), None);
    }

    /// The inventory's item menu clicks as its cursor moves, and so does the drop count.
    #[test]
    fn the_item_menu_moves_the_cursor_sound() {
        use crate::game::{ItemPopup, World};
        let mut w = World::new(crate::gameparam::GameParams::default(), 60.0);
        w.item_menu = Some(0);
        let mut c = Cues::default();
        c.update(Snap::of(&w));
        let mut step = |w: &mut World, p| {
            w.item_popup = p;
            c.update(Snap::of(w))
        };
        for p in [Some(ItemPopup::Menu(0)), Some(ItemPopup::Menu(1)), Some(ItemPopup::Drop { n: 1, ok: 0 }), Some(ItemPopup::Drop { n: 2, ok: 0 }), None] {
            assert_eq!(step(&mut w, p), vec![("CURSOL_MOVE", 0.5)], "{p:?}");
        }
    }

    /// A converted movie's sound: 0.2 s of 440 Hz, mono, 48 kHz (ffmpeg + LAME, as
    /// `tools/convert_movies.sh`), with LAME's ID3 tag and Info frame in front.
    #[test]
    fn a_movie_mp3_plays_from_its_first_sound_frame_to_its_end() {
        let hex: String = include_str!("../tests/data/tone.mp3.hex").split_whitespace().collect();
        let d: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        assert_eq!(&d[..3], b"ID3");
        let mut s = Stream::from_mp3(Arc::new(d.clone())).unwrap();
        assert_eq!((s.first.rate, s.channels), (48000, 1));
        // Past the tag and the Info frame: the first frame it decodes is sound.
        assert!(!d[s.start..s.start + s.first.len].windows(4).any(|w| w == b"Info"));
        // 0.2 s at 48 kHz is 9600 samples, in whole 1152-sample frames (LAME pads both ends).
        assert_eq!(s.frames % 1152, 0);
        assert!((9600..9600 + 3 * 1152).contains(&s.frames), "{}", s.frames);
        let mut src = Source::Stream(Box::new(Stream::from_mp3(Arc::new(d)).unwrap()));
        let peak = (0..s.frames).filter_map(|f| src.frame(f)).map(|(l, _)| l.abs()).fold(0.0, f32::max);
        assert!(peak > 3000.0, "a tone, not silence: {peak}");
        assert!(src.frame(s.frames).is_none(), "it ends");
        assert!(s.fill(0));
        // No sound device: nothing to play.
        assert_eq!(Audio::new(None).play_mp3(Arc::new(vec![]), 1.0), None);
    }

    /// Pacing along a region's edge keeps one track; leaving for good stops it.
    #[test]
    fn music_picker_lingers_at_region_edges() {
        let mut p = MusicPicker::default();
        let mut starts = 0;
        let mut was: Option<String> = None;
        for frame in 0..600 {
            let inside = (frame / 20) % 2 == 0; // in and out every 1/3 s
            let now = p.update(inside.then(|| "m100200000".to_string()), 1.0 / 60.0).map(str::to_string);
            if now.is_some() && now != was {
                starts += 1;
            }
            was = now;
        }
        assert_eq!(starts, 1);
        for _ in 0..(MusicPicker::LINGER * 60.0) as usize + 1 {
            was = p.update(None, 1.0 / 60.0).map(str::to_string);
        }
        assert_eq!(was, None);
        assert_eq!(p.update(Some("m100100000".into()), 0.016), Some("m100100000"), "a new region starts at once");
    }

    fn tone(rate: u32, frames: usize, channels: u16, v: i16) -> Arc<Pcm> {
        Arc::new(Pcm { rate, channels, samples: vec![v; frames * channels as usize] })
    }

    fn voice(id: u32, pcm: Arc<Pcm>, gain: f32) -> Box<Voice> {
        Box::new(Voice { id, bus: Bus::Sfx, src: Source::Pcm(pcm), pos: 0.0, gain: [gain; 2], looped: false, level: 1.0, fade: 0.0 })
    }

    #[test]
    fn voices_mix_resample_and_end() {
        let (mut m, tx) = Mixer::new(44100);
        tx.send(Cmd::Play(voice(1, tone(22050, 100, 1, 1000), 1.0))).unwrap();
        tx.send(Cmd::Play(voice(2, tone(44100, 100, 2, -300), 0.5))).unwrap();
        let mut out = vec![0i16; 2 * 150];
        m.mix(&mut out);
        // Both playing: 1000 - 150; then only the 22 kHz voice (twice as long at 44.1 kHz).
        assert_eq!(&out[..4], &[850, 850, 850, 850]);
        assert_eq!(out[2 * 120], 1000, "the 44.1 kHz voice ended after 100 frames");
        assert_eq!(m.voices(), 1);
        m.mix(&mut out);
        assert_eq!(m.voices(), 0, "the 22 kHz voice ended after 200 output frames");
        assert!(out[2 * 60..].iter().all(|&s| s == 0));
        // Mono pans to both sides; output clips instead of wrapping.
        tx.send(Cmd::Play(voice(3, tone(44100, 10, 1, 30000), 1.0))).unwrap();
        tx.send(Cmd::Play(voice(4, tone(44100, 10, 1, 30000), 1.0))).unwrap();
        m.mix(&mut out[..4]);
        assert_eq!(&out[..4], &[32767; 4]);
    }

    #[test]
    fn stop_fades_out_and_music_volume_applies() {
        let (mut m, tx) = Mixer::new(1000);
        let mut v = voice(7, tone(1000, 10_000, 1, 1000), 1.0);
        v.bus = Bus::Music;
        v.looped = true;
        tx.send(Cmd::Play(v)).unwrap();
        tx.send(Cmd::Volume { bus: Bus::Music, gain: 0.5 }).unwrap();
        let mut out = vec![0i16; 2 * 10];
        m.mix(&mut out);
        assert_eq!(out[0], 500);
        tx.send(Cmd::Stop { id: 7, secs: 0.1 }).unwrap();
        let mut out = vec![0i16; 2 * 200];
        m.mix(&mut out);
        assert!(out[2 * 50] < out[0] && out[2 * 50] > 0, "fading");
        assert_eq!(m.voices(), 0, "gone after the fade");
    }

    #[test]
    fn effects_beyond_the_voice_limit_replace_the_oldest() {
        let (mut m, tx) = Mixer::new(44100);
        for i in 0..MAX_VOICES as u32 + 5 {
            tx.send(Cmd::Play(voice(i, tone(44100, 1000, 1, 10), 1.0))).unwrap();
        }
        let mut out = vec![0i16; 8];
        m.mix(&mut out);
        assert_eq!(m.voices(), MAX_VOICES);
    }

    #[test]
    fn cues_follow_the_world() {
        let mut c = Cues::default();
        let base = Snap { hp: 500.0, items: 3, ..Default::default() };
        assert!(c.update(base.clone()).is_empty(), "nothing to compare on the first frame");
        let names = |v: Vec<Cue>| v.into_iter().map(|c| c.0).collect::<Vec<_>>();
        assert!(c.update(Snap { drinking: true, ..base.clone() }).is_empty(), "the drink's gulp is its clip's own");
        assert_eq!(names(c.update(Snap { items: 4, ..base.clone() })), ["ITEMGET"]);
        assert_eq!(names(c.update(Snap { items: 4, menu: (1, 0), ..base.clone() })), ["CURSOL_SELECT"]);
        assert_eq!(names(c.update(Snap { items: 4, menu: (1, 1), ..base.clone() })), ["CURSOL_MOVE"]);
        assert_eq!(names(c.update(Snap { items: 4, ..base.clone() })), ["CURSOL_CANCEL"]);
        assert!(c.update(Snap { items: 4, hp: 400.0, hits: 1, swinging: true, guard_hits: true, ..base.clone() }).is_empty(), "hurts, swings and blocks sound from the clips and the blows");
        let kill = names(c.update(Snap { items: 4, hp: 0.0, hits: 2, dead: true, npc_hits: 1, npc_dead: 1, souls: 50, ..base }));
        assert_eq!(kill, ["soul-suck"]);
    }
}
