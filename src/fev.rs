//! FMOD Designer event project (FEV1) and FSB sound bank readers.
use crate::{fmt_err, Rd, Result};

/// Project name stored at the start of an FEV1 file.
pub fn project_name(d: &[u8]) -> Option<String> {
    if !d.starts_with(b"FEV1") {
        return None;
    }
    let r = Rd::new(d, false);
    let len = r.u32(0x10).ok()? as usize;
    if len == 0 || len > 256 {
        return None;
    }
    let s = r.slice(0x14, len).ok()?;
    Some(String::from_utf8_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]).into_owned())
}

/// Event-file header summary.
#[derive(Debug, Clone)]
pub struct Fev {
    pub version: u32,
    pub name: String,
    /// Strings found in the file that look like wave-bank / file names (`*.fsb`).
    pub banks: Vec<String>,
}

pub fn parse_fev(d: &[u8]) -> Result<Fev> {
    let Some(name) = project_name(d) else { return fmt_err("not an FEV1 file") };
    let r = Rd::new(d, false);
    let version = r.u32(4)?;
    let mut banks = Vec::new();
    // Length-prefixed strings: scan for `u32 len` followed by printable text ending in ".fsb".
    let mut i = 0x14;
    while i + 8 < d.len() {
        let len = u32::from_le_bytes(d[i..i + 4].try_into().unwrap()) as usize;
        if (5..200).contains(&len) && i + 4 + len <= d.len() && d[i + 3 + len] == 0 {
            let s = &d[i + 4..i + 3 + len];
            if s.iter().all(|c| c.is_ascii_graphic()) && s.to_ascii_lowercase().ends_with(b".fsb") {
                banks.push(String::from_utf8_lossy(s).into_owned());
                i += 4 + len;
                continue;
            }
        }
        i += 1;
    }
    Ok(Fev { version, name, banks })
}

#[derive(Debug, Clone)]
pub struct Sample {
    pub name: String,
    pub length_samples: u32,
    pub data_len: u32,
    pub mode: u32,
    pub freq: u32,
    pub channels: u16,
    /// Loop points in samples (music loops between them).
    pub loop_start: u32,
    pub loop_end: u32,
    /// Absolute offset of the sample's data in the FSB file.
    pub offset: usize,
}

/// FSB4 sample mode bits.
pub const MODE_PCM16: u32 = 0x10;
pub const MODE_MPEG: u32 = 0x200;
pub const MODE_MULTICHANNEL: u32 = 0x0400_0000;

#[derive(Debug, Clone)]
pub struct Fsb {
    pub version: u8,
    pub mode: u32,
    pub samples: Vec<Sample>,
    /// Raw sample data region.
    pub data_offset: usize,
    pub data_len: usize,
}

/// FSB3/FSB4 headers. Sample payload decoding (PCM/MP3/IMA ADPCM/XMA) is left to the audio backend.
pub fn parse_fsb(d: &[u8]) -> Result<Fsb> {
    if d.len() < 0x30 || &d[..3] != b"FSB" {
        return fmt_err("not an FSB file");
    }
    let r = Rd::new(d, false);
    let version = d[3] - b'0';
    if version != 3 && version != 4 {
        return fmt_err(format!("unsupported FSB version {version}"));
    }
    let count = r.u32(4)? as usize;
    let dir_len = r.u32(8)? as usize;
    let data_len = r.u32(12)? as usize;
    let mode = r.u32(0x14)?;
    let base = if version == 3 { 0x18 } else { 0x30 };
    let mut samples = Vec::with_capacity(count);
    let mut o = base;
    let mut data = base + dir_len;
    for _ in 0..count {
        let size = r.u16(o)? as usize;
        if size < 0x1E || o + size > base + dir_len {
            return fmt_err("bad FSB sample header");
        }
        let name = r.cstr(o + 2, false).map(|s| s.chars().take(30).collect::<String>())?;
        samples.push(Sample {
            name,
            length_samples: r.u32(o + 0x20)?,
            data_len: r.u32(o + 0x24)?,
            mode: r.u32(o + 0x30)?,
            freq: r.u32(o + 0x34)?,
            channels: r.u16(o + 0x3E).unwrap_or(1),
            loop_start: r.u32(o + 0x28)?,
            loop_end: r.u32(o + 0x2C)?,
            offset: data,
        });
        data += samples.last().map_or(0, |s: &Sample| s.data_len as usize);
        o += size;
    }
    Ok(Fsb { version, mode, samples, data_offset: base + dir_len, data_len })
}

impl Fsb {
    /// The sample named `name` (with or without `.wav`, any case).
    pub fn find(&self, name: &str) -> Option<&Sample> {
        let want = name.trim_end_matches(".wav");
        self.samples.iter().find(|s| s.name.trim_end_matches(".wav").eq_ignore_ascii_case(want))
    }
}

/// The wave an event plays, for simple one-sound events such as map music: an event's name is
/// the game's sound id ("m100100001"), not the wave's (Burg's Bell Gargoyles event plays wave
/// `m100000001`). Its first sound definition's first wave (else the definition's own name).
pub fn event_wave(d: &[u8], event: &str) -> Option<String> {
    let (name, waves) = definitions(d).into_iter().nth(event_definition(d, event)?)?;
    Some(waves.into_iter().next().unwrap_or(name))
}

/// Every wave event `event` may play (FMOD picks one): its sound definition's waves (the
/// hollows' `c250001001` walks on `c2500_foot1`..`4`). A definition without waves is its own.
pub fn event_waves(d: &[u8], event: &str) -> Vec<String> {
    let Some(index) = event_definition(d, event) else { return Vec::new() };
    let Some((name, waves)) = definitions(d).into_iter().nth(index) else { return Vec::new() };
    if waves.is_empty() {
        return vec![name];
    }
    waves
}

/// An event's own mix settings (FMOD Designer's event properties), read from its record: after
/// the name and the 16-byte GUID come the volume (linear, +0), the mode (+28: 0x10 3D, 0x08 2D)
/// and the 3D distances (+36 max, +40 min). DS1's events also name the max distance as their
/// user properties `playDistance` / `stopDistance`: beyond it they aren't played.
/// - The hero's footstep `c000002001`: 0.63, 3D, 2.1 .. 29 m.
/// - The Asylum cell's flies `a180100001`: 0.198, 3D, 2 .. 14 m.
/// - The Asylum's ambience bed `a180000002`: 0.315, 2D.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventProps {
    pub volume: f32,
    pub three_d: bool,
    pub min_dist: f32,
    pub max_dist: f32,
}

impl EventProps {
    /// The event's gain heard `dist` m away: its volume, then for 3D events FMOD's inverse
    /// rolloff (full within the min distance, `min / dist` beyond), faded out over the last
    /// fifth of the max distance and silent past it.
    pub fn gain(&self, dist: f32) -> f32 {
        if !self.three_d {
            return self.volume;
        }
        if dist >= self.max_dist {
            return 0.0;
        }
        let roll = if dist <= self.min_dist { 1.0 } else { self.min_dist / dist };
        let edge = ((self.max_dist - dist) / (0.2 * self.max_dist)).clamp(0.0, 1.0);
        self.volume * roll * edge
    }
}

/// The mix settings of event `event` in the FEV `d` (see [`EventProps`]).
pub fn event_props(d: &[u8], event: &str) -> Option<EventProps> {
    let at = event_record(d, event)? + 16;
    let r = Rd::new(d, false);
    let (volume, mode, max_dist, min_dist) = (r.f32(at).ok()?, r.u32(at + 28).ok()?, r.f32(at + 36).ok()?, r.f32(at + 40).ok()?);
    let three_d = mode & 0x10 != 0;
    let sane = (0.0..=4.0).contains(&volume) && (!three_d || (min_dist >= 0.0 && max_dist > min_dist && max_dist < 1.0e5));
    sane.then_some(EventProps { volume, three_d, min_dist, max_dist })
}

/// Where event `event`'s record continues after its name (u32 length incl. NUL, then the name).
fn event_record(d: &[u8], event: &str) -> Option<usize> {
    let mut rec = ((event.len() + 1) as u32).to_le_bytes().to_vec();
    rec.extend_from_slice(event.as_bytes());
    rec.push(0);
    Some(d.windows(rec.len()).position(|w| w == rec.as_slice())? + rec.len())
}

/// The index of event `event`'s first sound definition:
/// - an event record is its name (u32 length incl. NUL, then the name), a 16-byte GUID and
///   properties; the definition index is the u16 after the marker `ff ff 00 00 01 00 xx xx`
///   within the next few hundred bytes.
fn event_definition(d: &[u8], event: &str) -> Option<usize> {
    let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
    let at = event_record(d, event)?;
    let body = d.get(at..(at + 400).min(d.len()))?;
    let m = find(body, &[0xff, 0xff, 0, 0, 1, 0])?;
    Some(u16::from_le_bytes([*body.get(m + 8)?, *body.get(m + 9)?]) as usize)
}

/// The FEV's sound definition table, in order (events name a definition by its index): each
/// definition's name (the part after "/<folder>/") and its waves' file stems (FMOD plays one).
/// - The table: u32 count, then per definition its name (u32 length incl. NUL, then
///   "/<folder>/<name>"), a u32 (its config), the u32 wave count and the waves: u32 type, u32
///   weight, then for type 0 (a wave file) the file ("bank/<bank>/<wave>.wav") and bank names
///   (length-prefixed) and two u32s (index, length); type 1 (an oscillator) two u32s; types 2
///   (silence) and 3 (a programmer sound) nothing.
/// - Names may hold spaces ("iron-cut-stoneL fragmentA", "door_iron_o Copy"): a scan for
///   "/<folder>/<name>" strings that skipped them shifted every later definition, so the hero's
///   swing (`c000004200`) played a blood splash and his rolls and sits a pained voice.
/// - The table is the first "/<folder>/..." name, preceded by its count, whose records parse.
pub fn definitions(d: &[u8]) -> Vec<(String, Vec<String>)> {
    let u32_at = |i: usize| d.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    // A length-prefixed, NUL-terminated printable string at `i`: (text, next offset).
    let text = |i: usize| -> Option<(String, usize)> {
        let n = u32_at(i)?;
        let s = d.get(i + 4..i + 4 + n)?;
        let (body, nul) = s.split_at(n.checked_sub(1)?);
        (nul == [0] && body.iter().all(|&c| (0x20..0x7f).contains(&c))).then(|| (String::from_utf8_lossy(body).into_owned(), i + 4 + n))
    };
    let table = |at: usize| -> Option<Vec<(String, Vec<String>)>> {
        let count = u32_at(at)?;
        if !(1..=100_000).contains(&count) {
            return None;
        }
        let mut i = at + 4;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let (path, next) = text(i)?;
            if !path.starts_with('/') {
                return None;
            }
            let waves_n = u32_at(next + 4)?;
            i = next + 8;
            let mut waves = Vec::new();
            for _ in 0..waves_n {
                let ty = u32_at(i)?;
                i += 8;
                match ty {
                    0 => {
                        let (file, next) = text(i)?;
                        let (_bank, next) = text(next)?;
                        i = next + 8;
                        let stem = file.rsplit('/').next().unwrap_or(&file);
                        waves.push(stem.strip_suffix(".wav").unwrap_or(stem).to_string());
                    }
                    1 => i += 8,
                    2 | 3 => {}
                    _ => return None,
                }
            }
            out.push((path.rsplit('/').next().unwrap_or(&path).to_string(), waves));
        }
        Some(out)
    };
    (8..d.len())
        .filter(|&i| d[i] == b'/' && d[i - 3..i] == [0, 0, 0])
        .find_map(|i| table(i - 8))
        .unwrap_or_default()
}

/// Decodes one sample of the FSB file `d` to 16-bit PCM: MP3 (nearly all of DS1's sound) or
/// PCM16. Multichannel (5.1 cutscene) tracks and other codecs give `None`.
pub fn decode_sample(d: &[u8], s: &Sample) -> Option<crate::mp3::Pcm> {
    let data = d.get(s.offset..s.offset + s.data_len as usize)?;
    if s.mode & MODE_MULTICHANNEL != 0 {
        return None;
    }
    if s.mode & MODE_MPEG != 0 {
        let (mut pcm, _) = crate::mp3::decode(data)?;
        // The header's length is exact; MP3 frames round it up.
        let want = s.length_samples as usize * pcm.channels as usize;
        if want > 0 && pcm.samples.len() > want {
            pcm.samples.truncate(want);
        }
        return Some(pcm);
    }
    if s.mode & MODE_PCM16 != 0 {
        let samples = data.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        return Some(crate::mp3::Pcm { rate: s.freq, channels: s.channels.max(1), samples });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_gain_rolls_off_inversely_and_stops_at_max_distance() {
        let p = EventProps { volume: 0.5, three_d: true, min_dist: 2.0, max_dist: 20.0 };
        assert_eq!(p.gain(1.0), 0.5, "full within the min distance");
        assert_eq!(p.gain(4.0), 0.25, "min / dist beyond");
        assert!(p.gain(19.0) < 0.5 * 2.0 / 19.0, "fading out near the max");
        assert_eq!(p.gain(20.0), 0.0);
        assert_eq!(EventProps { three_d: false, ..p }.gain(50.0), 0.5, "2D: just its volume");
    }
}
