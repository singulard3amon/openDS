//! TAE animation event tracks (DS1, version 0x1000B): per-animation lists of timed events.
//!
//! Event argument layouts depend on the event type; args are exposed as raw bytes.
use crate::{fmt_err, Rd, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub start: f32,
    pub end: f32,
    pub kind: u32,
    pub args: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub id: u32,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, Default)]
pub struct Tae {
    pub id: u32,
    pub animations: Vec<Animation>,
    /// Animations that borrow another's clip and events (anim file type 1): animation id ->
    /// the full id it plays (`group * 10000 + id`). The scimitar's backstab a28_3400 is
    /// a23_3400, the straight sword's.
    pub references: std::collections::HashMap<u32, u32>,
    /// Animations with their own clip (anim file type 0): animation id -> the hkx file's
    /// lowercase stem. Usually the id's own `a00_IIII`, but not always: the Undead Burg's
    /// portcullis (o1201) plays a00_0003 as its 4, which the scripts ask for.
    pub files: std::collections::HashMap<u32, String>,
    /// Animations with their own clip that loop by default (the anim file record's byte at +12):
    /// an object playing one as its MSB default animation keeps playing it. Sen's swinging
    /// blades (o5000's 0-2) do; its boulders (o5010) and the Burg's portcullis (o1201) don't.
    pub loops: std::collections::HashSet<u32>,
}

impl Tae {
    pub fn animation(&self, id: u32) -> Option<&Animation> {
        self.animations.iter().find(|a| a.id == id)
    }
}

/// Typed view of the common DS1 event types. Names follow community research and are
/// tentative; unknown kinds stay `Other` with raw args.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EventKind {
    /// 0: jump table / cancel window (`id` selects which action may interrupt).
    JumpTable { id: i32 },
    /// 1: attack hitbox active (`behavior` indexes BehaviorParam).
    Attack { behavior: i32 },
    /// 2: bullet/projectile spawn.
    Bullet { behavior: i32 },
    /// 96..=121: visual effect spawn.
    Sfx { id: i32 },
    /// 128..=130: sound playback.
    Sound { category: i32, id: i32 },
    Other(u32),
}

impl Event {
    pub fn arg_i32(&self, k: usize) -> i32 {
        self.args.get(k * 4..k * 4 + 4).map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn classify(&self) -> EventKind {
        match self.kind {
            0 => EventKind::JumpTable { id: self.arg_i32(0) },
            1 => EventKind::Attack { behavior: self.arg_i32(2) },
            2 => EventKind::Bullet { behavior: self.arg_i32(2) },
            96..=121 => EventKind::Sfx { id: self.arg_i32(0) },
            128..=130 => EventKind::Sound { category: self.arg_i32(0), id: self.arg_i32(1) },
            k => EventKind::Other(k),
        }
    }

    pub fn active(&self, t: f32) -> bool {
        t >= self.start && t < self.end
    }
}

impl Animation {
    /// Events whose start time falls in (t0, t1] (fired this frame).
    pub fn fired(&self, t0: f32, t1: f32) -> impl Iterator<Item = &Event> {
        self.events.iter().filter(move |e| e.start > t0 && e.start <= t1 || (t0 <= 0.0 && e.start == 0.0 && t1 > 0.0))
    }

    /// True when an event of `kind` covers time `t`.
    pub fn in_window(&self, kind: u32, t: f32) -> bool {
        self.events.iter().any(|e| e.kind == kind && e.active(t))
    }

    /// Behaviour judge id (arg 2) of the attack window (type 1) covering `t`.
    pub fn attack_at(&self, t: f32) -> Option<i32> {
        self.events.iter().find(|e| e.kind == 1 && e.active(t)).map(|e| e.arg_i32(2))
    }

    /// Backstab/riposte strike (event type 304: [dummy poly, behaviour judge]) covering `t`.
    pub fn throw_at(&self, t: f32) -> Option<i32> {
        self.events.iter().find(|e| e.kind == 304 && e.active(t)).map(|e| e.arg_i32(1))
    }

    /// True when a JumpTable (type 0) window with `id` covers `t`. Player ids seen in the
    /// PTDE TAEs: 4 = light attack / combo may start, 16 = roll may start, 11 = locomotion
    /// may take over (always the latest of the three). Enemies: 78/79 = AI may act again.
    pub fn jump_open(&self, id: i32, t: f32) -> bool {
        self.events.iter().any(|e| e.kind == 0 && e.arg_i32(0) == id && e.active(t))
    }

    /// Earliest start of a JumpTable window with any of `ids`.
    pub fn jump_start(&self, ids: &[i32]) -> Option<f32> {
        self.events.iter().filter(|e| e.kind == 0 && ids.contains(&e.arg_i32(0))).map(|e| e.start).min_by(f32::total_cmp)
    }

    /// Invulnerability window: type 307 (a PC behaviour) of kind 4 (roll 0.133-0.433 s,
    /// get-ups...: [0, 4, 504]).
    pub fn iframes(&self) -> Option<(f32, f32)> {
        self.events.iter().find(|e| e.kind == 307 && e.arg_i32(0) == 0 && e.arg_i32(1) == 4).map(|e| (e.start, e.end))
    }

    /// A PC behaviour strike (type 307 of kind 8: [0, 8, BehaviorParam_PC row], the kick's
    /// 410) covering `t`. Unlike [`attack_at`](Self::attack_at) the row is not per weapon.
    pub fn pc_behavior_at(&self, t: f32) -> Option<i32> {
        self.events.iter().find(|e| e.kind == 307 && e.arg_i32(1) == 8 && e.active(t)).map(|e| e.arg_i32(2))
    }
}

pub fn parse(d: &[u8]) -> Result<Tae> {
    if !d.starts_with(b"TAE ") {
        return fmt_err("not a TAE");
    }
    let r = Rd::new(d, false);
    if r.u32(8)? != 0x1000B {
        return fmt_err("unsupported TAE version");
    }
    let id = r.u32(0x50)?;
    let count = r.u32(0x54)? as usize;
    let table = r.u32(0x58)? as usize;
    if count > d.len() / 8 {
        return fmt_err("TAE animation count exceeds file size");
    }
    let mut animations = Vec::with_capacity(count);
    let mut references = std::collections::HashMap::new();
    let mut files = std::collections::HashMap::new();
    let mut loops = std::collections::HashSet::new();
    for i in 0..count {
        let anim_id = r.u32(table + i * 8)?;
        let a = r.u32(table + i * 8 + 4)? as usize;
        let n = r.u32(a)? as usize;
        let headers = r.u32(a + 4)? as usize;
        if n > d.len() / 12 {
            return fmt_err("TAE event count exceeds file size");
        }
        let mut raw = Vec::with_capacity(n);
        for k in 0..n {
            let h = headers + k * 12;
            let (s, e, data) = (r.u32(h)? as usize, r.u32(h + 4)? as usize, r.u32(h + 8)? as usize);
            raw.push((r.f32(s)?, r.f32(e)?, r.u32(data)?, r.u32(data + 4)? as usize, data));
        }
        let mut starts: Vec<usize> = raw.iter().map(|e| e.4).collect();
        starts.sort_unstable();
        let events = raw
            .iter()
            .map(|&(start, end, kind, args_off, data)| {
                // Arguments run until the next event record (bounded), or 16 bytes when last.
                let next = starts.iter().copied().find(|&o| o > data).unwrap_or(args_off + 16);
                let len = next.saturating_sub(args_off).min(64);
                Event { start, end, kind, args: d.get(args_off..args_off + len).unwrap_or(&[]).to_vec() }
            })
            .collect();
        animations.push(Animation { id: anim_id, events });
        // Record word 6: the anim file. Type 1 imports another animation (id at +12); type 0
        // names its hkx (UTF-16 at the offset in +8, "a00_0003.HKXwin").
        if let Some(af) = r.u32(a + 24).ok().map(|o| o as usize) {
            match r.u32(af).ok() {
                Some(1) => {
                    if let Ok(to) = r.u32(af + 12) {
                        references.insert(anim_id, to);
                    }
                }
                Some(0) => {
                    if let Some(stem) = r.u32(af + 8).ok().and_then(|o| utf16_stem(d, o as usize)) {
                        files.insert(anim_id, stem);
                    }
                    if d.get(af + 12).is_some_and(|&b| b != 0) {
                        loops.insert(anim_id);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(Tae { id, animations, references, files, loops })
}

/// The lowercase stem ("a00_0003") of the NUL-terminated UTF-16 file name at `at`.
fn utf16_stem(d: &[u8], at: usize) -> Option<String> {
    if at == 0 {
        return None;
    }
    let units: Vec<u16> = d.get(at..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).take(260).collect();
    let name = String::from_utf16(&units).ok()?;
    let stem = name.rsplit(['\\', '/']).next()?.split('.').next()?.to_lowercase();
    (!stem.is_empty()).then_some(stem)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny() -> Vec<u8> {
        let mut d = vec![0u8; 0x100];
        d[..4].copy_from_slice(b"TAE ");
        let put = |d: &mut Vec<u8>, o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut d, 8, 0x1000B);
        put(&mut d, 0x50, 7);
        put(&mut d, 0x54, 1);
        put(&mut d, 0x58, 0x60);
        put(&mut d, 0x60, 3); // animation id
        put(&mut d, 0x64, 0x70); // animation record
        put(&mut d, 0x70, 1); // one event
        put(&mut d, 0x74, 0x80); // event headers
        put(&mut d, 0x80, 0xA0); // start time offset
        put(&mut d, 0x84, 0xA4); // end time offset
        put(&mut d, 0x88, 0xB0); // event data
        d[0xA4..0xA8].copy_from_slice(&1.5f32.to_le_bytes());
        put(&mut d, 0xB0, 0xC7);
        put(&mut d, 0xB4, 0xB8);
        put(&mut d, 0xB8, 0x003A003A);
        d
    }

    #[test]
    fn parses_events() {
        let t = parse(&tiny()).unwrap();
        let e = &t.animation(3).unwrap().events[0];
        assert_eq!((e.start, e.end, e.kind), (0.0, 1.5, 0xC7));
        assert_eq!(&e.args[..4], &0x003A003Au32.to_le_bytes());
    }

    #[test]
    fn reads_animation_references() {
        let mut d = tiny();
        d.resize(0x120, 0);
        let put = |d: &mut Vec<u8>, o: usize, v: u32| d[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut d, 0x70 + 24, 0x100); // anim file record
        put(&mut d, 0x100, 1); // type 1: reference
        put(&mut d, 0x10C, 233400);
        let t = parse(&d).unwrap();
        assert_eq!(t.references.get(&3), Some(&233400));
        // Type 0 (a named hkx) is no reference; it names its file.
        d.resize(0x140, 0);
        put(&mut d, 0x100, 0);
        assert!(parse(&d).unwrap().references.is_empty());
        put(&mut d, 0x108, 0x110);
        for (k, c) in "a00_0003.HKXwin".encode_utf16().enumerate() {
            d[0x110 + k * 2..0x112 + k * 2].copy_from_slice(&c.to_le_bytes());
        }
        assert_eq!(parse(&d).unwrap().files.get(&3).map(String::as_str), Some("a00_0003"));
        assert!(parse(&tiny()).unwrap().references.is_empty());
        // Its byte at +12 says it loops by default (a reference's +12 is its target instead).
        put(&mut d, 0x10C, 0);
        assert!(parse(&d).unwrap().loops.is_empty());
        d[0x10C] = 1;
        assert!(parse(&d).unwrap().loops.contains(&3));
    }

    #[test]
    fn event_semantics() {
        let mk = |kind, start, end, args: &[i32]| Event { start, end, kind, args: args.iter().flat_map(|a| a.to_le_bytes()).collect() };
        assert_eq!(mk(1, 0.2, 0.4, &[0, 0, 1500, 0]).classify(), EventKind::Attack { behavior: 1500 });
        assert_eq!(mk(128, 0.0, 0.1, &[1, 6000]).classify(), EventKind::Sound { category: 1, id: 6000 });
        assert_eq!(mk(0, 0.0, 1.0, &[4]).classify(), EventKind::JumpTable { id: 4 });
        assert_eq!(mk(999, 0.0, 1.0, &[]).classify(), EventKind::Other(999));
        let a = Animation { id: 1, events: vec![mk(1, 0.2, 0.4, &[]), mk(128, 0.0, 0.1, &[])] };
        assert!(a.in_window(1, 0.3) && !a.in_window(1, 0.4) && !a.in_window(1, 0.1));
        assert_eq!(a.fired(0.0, 0.25).count(), 2);
        assert_eq!(a.fired(0.25, 0.5).count(), 0);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse(b"nope").is_err());
        let mut d = tiny();
        d[0x54..0x58].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse(&d).is_err());
    }
}
