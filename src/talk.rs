//! NPC conversations: runs DS1 talk ESDs (`/script/talk/{map}.talkesdbnd`) against game state.
//!
//! Function/command ids were inferred from the shipped scripts (`opends <game> esd` prints
//! them with their English text):
//! - f1 distance to player, f2 current conversation finished, f3 NPC hostile, f5 NPC attacked
//!   by the player (1315 uses, nearly all `f5() || f3()` leading to the hit reaction),
//!   f6 NPC HP percent, f8 angle NPC->player (degrees), f9 NPC was attacked, f14 talk button
//!   pressed at the armed prompt (every conversation start: `f14() && f1() <= 2 && f8() <= 45`),
//!   f15 event flag, f19 player dead, f23 talk-menu result, f31 NPC dead.
//! - c1_0 debug print, c1_1 speak a conversation (TalkParam id), c1_6 arm the talk prompt with
//!   its text (10010200 "Talk"; -1 disarms), c1_11 set event flag, c1_19 add a
//!   menu entry (index, text id; the menu opens when the state's enter commands finish),
//!   c1_20 clear menu entries, c1_22 open the shop for ShopLineupParam rows (first, last);
//!   f25(11) is 1 while that shop is open.
//! - c1_17(kind, message, ...) opens the engine's generic dialog with event text `message`:
//!   kind 8 asks Yes/No (Oscar: "Help the knight?"), kind 7 is a notice with OK. The dialog is
//!   modal like the talk menu; f21 is 1 while it is open and f22 its answer (1 Yes / OK,
//!   2 No, 0 cancelled).
//!
//! A conversation is a run of consecutive TalkParam rows (`id`, `id + 1`, ...), each one line.
//! Unknown ids answer 0 / are ignored and are logged once per NPC.
use crate::esd::{self, Env, Esd, Machine, Val};
use crate::fmg::{self, Fmg};
use crate::gameparam::GameParams;
use crate::vfs::Vfs;
use std::collections::{HashMap, HashSet};

/// Dialogue and menu text: patch FMGs override base ones.
#[derive(Default)]
pub struct TalkText {
    /// Dialogue tables, searched in order (patches first).
    talk: Vec<HashMap<i32, String>>,
    /// Menu / event text tables, searched in order.
    menu: Vec<HashMap<i32, String>>,
    /// TalkParam id -> FMG message id.
    msg_ids: HashMap<i32, i32>,
    /// TalkParam id -> its spoken line (`voiceId`, see [`voice_event`]).
    voice_ids: HashMap<i32, i32>,
    /// Floor message text (`menu.msgbnd` FMG 2: the Asylum's tutorial lines from 9000, the
    /// developers' messages, the message templates).
    floor: HashMap<i32, String>,
    /// Item names for the texts' tags ("Reinforce <?gdsparam@200?>" -> "Reinforce Estus
    /// Flask"); the game sets them after loading.
    pub names: crate::inventory::ItemNames,
}

/// A talk line's voice for the game to play: the TalkParam `voiceId` and the NPC saying it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceLine {
    pub voice: i32,
    pub npc: usize,
    pub pos: [f32; 3],
}

/// The FMOD event of voice `voice`: `v` and its nine digits (`v810000000`).
pub fn voice_event(voice: i32) -> String {
    format!("v{voice:09}")
}

/// The streamed banks that may hold voice `voice`: its first digit is the area of the map
/// bank (0 -> `frpg_sm10` ... 8 -> `frpg_sm18`; 3860 of the 3888 TalkParam voices), the DLC's
/// lines (256..261) are in `fdlc_sm12`. Of the other 28, 22 are cutscene voices in the scenes'
/// banks (522xxxxxx in `frpg_p150110`.., 8440017xx in `frpg_p180001`), 6 DLC lines have no
/// recording at all.
pub fn voice_banks(voice: i32) -> [String; 2] {
    [format!("frpg_sm1{}", (voice / 100_000_000).clamp(0, 9)), "fdlc_sm12".to_string()]
}

/// BND ids in `menu.msgbnd`: talk patch, talk.
const TALK_FMGS: [i32; 2] = [104, 1];
/// Event text, menu text and dialog tables (patches first).
const MENU_FMGS: [i32; 8] = [101, 30, 124, 76, 123, 77, 102, 78];
/// Floor message text.
const FLOOR_FMG: i32 = 2;

impl TalkText {
    pub fn load(vfs: &Vfs, gp: &GameParams) -> TalkText {
        let mut t = TalkText::default();
        match crate::character::read_bnd(vfs, "/msg/ENGLISH/menu.msgbnd.dcx") {
            Ok(files) => {
                let get = |id: i32| files.iter().find(|f| f.id == id).and_then(|f| fmg::parse(&f.data).ok());
                TALK_FMGS.into_iter().filter_map(get).for_each(|f| t.add_talk(f));
                MENU_FMGS.into_iter().filter_map(get).for_each(|f| t.add_menu(f));
                t.floor = get(FLOOR_FMG).map(|f| f.entries.into_iter().collect()).unwrap_or_default();
            }
            Err(e) => crate::logln!("talk text: {e}"),
        }
        for id in gp.ids("TalkParam") {
            if let Some(m) = gp.int("TalkParam", id, "msgId") {
                t.msg_ids.insert(id as i32, m as i32);
            }
            if let Some(v) = gp.int("TalkParam", id, "voiceId").filter(|&v| v > 0) {
                t.voice_ids.insert(id as i32, v as i32);
            }
        }
        crate::logln!("talk text: {} dialogue + {} menu tables, {} TalkParams", t.talk.len(), t.menu.len(), t.msg_ids.len());
        t
    }

    /// Appends a dialogue table with lower priority than those already added.
    pub fn add_talk(&mut self, f: Fmg) {
        self.talk.push(f.entries.into_iter().collect());
    }

    pub fn add_menu(&mut self, f: Fmg) {
        self.menu.push(f.entries.into_iter().collect());
    }

    /// Registers a TalkParam row (normally loaded from GameParam).
    pub fn add_param(&mut self, talk_id: i32, msg_id: i32) {
        self.msg_ids.insert(talk_id, msg_id);
    }

    /// Registers a TalkParam row's voice (normally loaded from GameParam).
    pub fn add_voice(&mut self, talk_id: i32, voice_id: i32) {
        self.voice_ids.insert(talk_id, voice_id);
    }

    /// The voice of a TalkParam line, if it has one.
    pub fn voice(&self, talk_id: i32) -> Option<i32> {
        self.voice_ids.get(&talk_id).copied()
    }

    /// Text spoken for a TalkParam id (falls back to the id itself as message id).
    pub fn line(&self, talk_id: i32) -> Option<&str> {
        let m = self.msg_ids.get(&talk_id).copied().unwrap_or(talk_id);
        self.talk.iter().find_map(|t| t.get(&m)).map(String::as_str)
    }

    pub fn menu(&self, msg: i32) -> Option<&str> {
        self.menu.iter().find_map(|t| t.get(&msg)).map(String::as_str)
    }

    /// A floor message's text.
    pub fn floor(&self, msg: i32) -> Option<&str> {
        self.floor.get(&msg).map(String::as_str)
    }

    /// The conversation starting at `talk_id`: it and the consecutive rows after it.
    pub fn conversation(&self, talk_id: i32) -> Vec<i32> {
        let mut v = vec![talk_id];
        while v.len() < 100 && self.msg_ids.contains_key(&(talk_id + v.len() as i32)) {
            v.push(talk_id + v.len() as i32);
        }
        v
    }
}

/// Per-frame facts about one NPC and the player.
#[derive(Debug, Clone, Copy)]
pub struct TalkInput {
    pub dist: f32,
    /// Angle between the NPC's facing and the direction to the player, degrees.
    pub npc_angle: f32,
    /// Talk / confirm button pressed this frame.
    pub interact: bool,
    /// Menu cursor movement this frame (-1 up, +1 down).
    pub nav: i32,
    /// Back button pressed this frame (closes menus).
    pub cancel: bool,
    pub hostile: bool,
    pub attacked: bool,
    pub hp_pct: f32,
    pub npc_dead: bool,
    pub player_dead: bool,
}

impl Default for TalkInput {
    fn default() -> Self {
        TalkInput { dist: 1e9, npc_angle: 0.0, interact: false, nav: 0, cancel: false, hostile: false, attacked: false, hp_pct: 100.0, npc_dead: false, player_dead: false }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TalkEvent {
    /// A spoken line: TalkParam id and text (if found).
    Line(i32, Option<String>),
    /// The conversation finished (or was cut off).
    LineEnd,
    /// Talk button armed (prompt shown) or disarmed.
    Prompt(bool),
    /// Talk menu opened / cursor moved: entries and selected index.
    Menu(Vec<String>, usize),
    /// Menu closed with this result (entry index, 0 = cancelled).
    MenuClosed(i32),
    /// A change to the player's items (the Fire Keeper's reinforcement).
    Item(ItemRequest),
    /// Shop opened for ShopLineupParam rows first..=last.
    Shop(i64, i64),
}

/// Global event flags (shared by every script and, later, EMEVD).
pub type Flags = HashMap<i64, bool>;

/// Conversation state visible to the script.
#[derive(Debug, Default)]
pub struct TalkState {
    /// Conversation the talk button starts.
    pub armed: Option<i32>,
    /// Remaining lines of the current conversation (front = shown) and seconds left on it.
    pub lines: Vec<i32>,
    pub left: f32,
    /// Menu entries (result index, text id); `cursor` is Some while the menu is open.
    pub entries: Vec<(i32, i32)>,
    pub cursor: Option<usize>,
    pub result: i32,
    /// Entries were added this state: the menu opens once its enter commands finish.
    pending_menu: bool,
    /// Open shop's ShopLineupParam range (until the game closes it).
    pub shop: Option<(i64, i64)>,
    /// Generic dialog (`c1_17`) message while it is open, and its last answer (f22).
    pub dialog: Option<i32>,
    pub dialog_result: i32,
    unknown: HashSet<(i32, i64)>,
}

/// One NPC's running talk script.
pub struct Talker {
    pub machine: Machine,
    pub s: TalkState,
    failed: bool,
}

struct TalkEnv<'a> {
    t: &'a mut TalkState,
    inp: TalkInput,
    flags: &'a mut Flags,
    text: &'a TalkText,
    items: &'a Owned,
    out: &'a mut Vec<TalkEvent>,
}

/// What the player owns, for scripts' `f16(type, id)`: (DS1 item type 0 weapon, 1 armour,
/// 2 ring, 3 goods; id). The Estus Flask is its level's goods id: 201 + 2 x level, or the
/// empty one (200 + 2 x level) with no charges left.
pub type Owned = HashSet<(i32, i32)>;

/// A script's change to the player's items, for the game to make.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ItemRequest {
    /// `c1_52(type, id, delta)`: the count changes by `delta` (the Fire Keeper takes a soul: -1).
    Change { kind: i32, id: i32, delta: i32 },
    /// `c1_59(from, to, n)`: goods `from` become `to` (the Estus Flask reinforced: 201 -> 203).
    Replace { from: i32, to: i32 },
    /// `c1_66(n)`: the hero learns gesture `n` (DS1's index, goods 9000 + n names it). Twelve
    /// NPCs teach the nine a new character lacks, each right after `c1_65(3, 9000 + n, 1)`.
    Gesture(u8),
}

/// Seconds a line stays up: reading time from its length.
pub fn line_secs(text: Option<&str>) -> f32 {
    (1.5 + text.map_or(0, |s| s.chars().count()) as f32 * 0.06).clamp(2.0, 10.0)
}

impl TalkEnv<'_> {
    fn speak(&mut self, talk_id: i32) {
        self.t.lines = self.text.conversation(talk_id);
        self.show_line();
    }

    fn show_line(&mut self) {
        let Some(&id) = self.t.lines.first() else { return };
        let s = self.text.line(id).map(|s| expand_tags(s, &self.text.names));
        crate::logln!("talk: line {id}: {}", s.as_deref().unwrap_or("<missing>"));
        self.t.left = line_secs(s.as_deref());
        self.out.push(TalkEvent::Line(id, s));
    }

    fn menu_event(&mut self) {
        let items = self.t.entries.iter().map(|e| expand_tags(entry_text(self.text, e.1), &self.text.names)).collect();
        self.out.push(TalkEvent::Menu(items, self.t.cursor.unwrap_or(0)));
    }
}

/// Text ids of the generic dialog's buttons (not FMG ids).
const YES: i32 = -100;
const NO: i32 = -101;
const OK: i32 = -102;

/// The generic dialog's buttons in DS1's words (menu FMG 76: 3002 "YES", 3003 "NO", 3000
/// "OK"; Oscar's question in part 1 at 8:20).
fn entry_text(text: &TalkText, id: i32) -> &str {
    match id {
        YES => text.menu(3002).unwrap_or("YES"),
        NO => text.menu(3003).unwrap_or("NO"),
        OK => text.menu(3000).unwrap_or("OK"),
        _ => text.menu(id).unwrap_or("..."),
    }
}

impl Env for TalkEnv<'_> {
    fn call(&mut self, id: i64, args: &[f64]) -> f64 {
        let b = |c: bool| c as i32 as f64;
        let i = &self.inp;
        match id {
            1 => i.dist as f64,
            2 => b(self.t.lines.is_empty()),
            3 => b(i.hostile),
            // Gates on talk-button arming / ambient lines: "no conversation in progress".
            4 | 32 => b(self.t.lines.is_empty()),
            5 => b(i.attacked),
            6 => i.hp_pct as f64,
            8 => i.npc_angle as f64,
            9 => b(i.attacked),
            // The script starts the conversation itself (c1_1) when this reads 1.
            14 => b(i.interact && self.t.armed.is_some()),
            15 => b(args.first().is_some_and(|f| self.flags.get(&(*f as i64)).copied().unwrap_or(false))),
            // f16(type, id): the player owns that item (the Fire Keeper's souls 390..396, the
            // Estus Flask's level 200..215).
            16 => b(matches!(args, [t, id, ..] if self.items.contains(&(*t as i32, *id as i32)))),
            19 => b(i.player_dead),
            21 => b(self.t.dialog.is_some()),
            22 => self.t.dialog_result as f64,
            23 => self.t.result as f64,
            // Engine menu of a type open (11 = shop).
            25 => b(args.first() == Some(&11.0) && self.t.shop.is_some()),
            31 => b(i.npc_dead),
            26 | 27 => 0.0,
            _ => {
                if self.t.unknown.insert((0, id)) {
                    crate::logln!("talk: unknown function f{id}{args:?} -> 0");
                }
                0.0
            }
        }
    }

    fn command(&mut self, bank: i32, id: i32, args: &[Val]) {
        let n = |k: usize| args.get(k).map_or(0.0, Val::num) as i64;
        match (bank, id) {
            (1, 0) => crate::logln!("talk debug: {args:?}"),
            (1, 1) => self.speak(n(0) as i32),
            (1, 6) => {
                let p = (n(0) >= 0).then_some(n(0) as i32);
                if p.is_some() != self.t.armed.is_some() {
                    self.out.push(TalkEvent::Prompt(p.is_some()));
                }
                self.t.armed = p;
            }
            // Shop menus call this between entries (likely adds the engine's own entries).
            (1, 10) => self.t.pending_menu = true,
            (1, 11) => {
                self.flags.insert(n(0), n(1) != 0);
            }
            // AddTalkListData(index, text, required flag): shown only while that flag is on
            // (-1: always), as the bonfire's Level Up waits for 11810000 (the Asylum left).
            (1, 19) => {
                let need = args.get(2).map_or(-1, |a| a.num() as i64);
                if need < 0 || crate::event::flag(self.flags, need) {
                    self.t.entries.push((n(0) as i32, n(1) as i32));
                }
                self.t.pending_menu = true;
            }
            (1, 20) => self.t.entries.clear(),
            (1, 52) => self.out.push(TalkEvent::Item(ItemRequest::Change { kind: n(0) as i32, id: n(1) as i32, delta: n(2) as i32 })),
            (1, 59) => self.out.push(TalkEvent::Item(ItemRequest::Replace { from: n(0) as i32, to: n(1) as i32 })),
            (1, 66) if (0..16).contains(&n(0)) => self.out.push(TalkEvent::Item(ItemRequest::Gesture(n(0) as u8))),
            // c1_65(3, 9000 + n, 1) comes with every c1_66(n): the gesture's goods row [?]
            // whether DS1 shows it in the item box.
            (1, 65) => crate::logln!("talk: gesture goods {args:?}"),
            (1, 17) => {
                let msg = n(1) as i32;
                self.t.entries = if n(0) == 8 { vec![(1, YES), (2, NO)] } else { vec![(1, OK)] };
                self.t.dialog = Some(msg);
                self.t.dialog_result = 0;
                self.t.pending_menu = true;
                let s = self.text.menu(msg).map(|s| expand_tags(s, &self.text.names));
                crate::logln!("talk: dialog {msg}: {}", s.as_deref().unwrap_or("<missing>"));
                self.out.push(TalkEvent::Line(msg, s));
            }
            (1, 22) => {
                self.t.shop = Some((n(0), n(1)));
                self.out.push(TalkEvent::Shop(n(0), n(1)));
            }
            // Talk-session / menu bookkeeping with no visible effect here.
            (1, 5) | (1, 8) | (1, 9) | (1, 36) | (1, 67) => {}
            _ => {
                if self.t.unknown.insert((bank, id as i64)) {
                    crate::logln!("talk: unhandled command c{bank}_{id}{args:?} (shops/items: phase 4.7)");
                }
            }
        }
    }

    fn waiting(&self) -> bool {
        self.t.cursor.is_some() || self.t.pending_menu
    }
}

/// Transitions allowed per frame (pass-through states like `if 1 -> x` resolve at once).
const STEPS_PER_FRAME: usize = 8;

impl Talker {
    pub fn new(esd: &Esd) -> Talker {
        Talker { machine: Machine::new(esd), s: TalkState::default(), failed: false }
    }

    pub fn menu_open(&self) -> bool {
        self.s.cursor.is_some()
    }

    /// Advances lines, the menu and the script; returns what the HUD/log should show.
    pub fn update(&mut self, esd: &Esd, inp: TalkInput, dt: f32, flags: &mut Flags, text: &TalkText) -> Vec<TalkEvent> {
        self.update_owning(esd, inp, dt, flags, text, &Owned::new())
    }

    /// [`Talker::update`] knowing what the player owns (`f16`).
    pub fn update_owning(&mut self, esd: &Esd, inp: TalkInput, dt: f32, flags: &mut Flags, text: &TalkText, items: &Owned) -> Vec<TalkEvent> {
        let mut out = Vec::new();
        if self.failed {
            return out;
        }
        let mut inp = inp;
        let mut env = TalkEnv { t: &mut self.s, inp, flags, text, items, out: &mut out };
        if let Some(c) = env.t.cursor {
            // The menu is modal: the script waits for a choice.
            let n = env.t.entries.len().max(1);
            let pick = if inp.interact { Some(env.t.entries.get(c).map_or(0, |e| e.0)) } else { None };
            let pick = pick.or((inp.cancel || inp.hostile || inp.dist > 10.0).then_some(0));
            if let Some(r) = pick {
                env.t.cursor = None;
                if env.t.dialog.take().is_some() {
                    env.t.dialog_result = r;
                    env.t.entries.clear();
                    env.out.push(TalkEvent::LineEnd);
                } else {
                    env.t.result = r;
                }
                env.out.push(TalkEvent::MenuClosed(r));
            } else if inp.nav != 0 {
                env.t.cursor = Some((c as i32 + inp.nav).rem_euclid(n as i32) as usize);
                env.menu_event();
                return out;
            } else {
                return out;
            }
            inp.interact = false;
        } else if !env.t.lines.is_empty() {
            env.t.left -= dt;
            // Talk button skips to the next line.
            if env.t.left <= 0.0 || inp.interact {
                inp.interact = false;
                env.t.lines.remove(0);
                if env.t.lines.is_empty() {
                    env.out.push(TalkEvent::LineEnd);
                } else {
                    env.show_line();
                }
            }
        }
        env.inp = inp;
        for _ in 0..STEPS_PER_FRAME {
            match self.machine.step(esd, &mut env) {
                Ok(true) if env.t.cursor.is_none() => {}
                Ok(_) => break,
                Err(e) => {
                    crate::logln!("talk {}: script error {e}; disabled", esd.name);
                    self.failed = true;
                    break;
                }
            }
        }
        if std::mem::take(&mut env.t.pending_menu) {
            env.t.cursor = Some(0);
            if env.t.dialog.is_none() {
                env.t.result = 0;
            }
            env.menu_event();
        }
        out
    }
}

/// Parses every script in a map's talk bnd: talk id (from `t{id}.esd`) -> script.
/// The bonfires' talk script, copied per bonfire (t181000, t181001 in the Asylum, ...): its
/// menu (Leave, Level Up, Attune Magic, Kindle, ...).
pub const BONFIRE_TALK: &str = "t100000";

/// A talk menu's entries as the script adds them (`AddTalkListData`): (index, text id, required
/// flag or -1), from the first state that adds any.
pub fn list_entries(esd: &Esd) -> Vec<(i32, i32, i64)> {
    struct Consts;
    impl esd::Env for Consts {
        fn call(&mut self, _: i64, _: &[f64]) -> f64 {
            0.0
        }
        fn command(&mut self, _: i32, _: i32, _: &[esd::Val]) {}
    }
    let mut regs = Default::default();
    for s in esd.groups.iter().flat_map(|g| &g.states) {
        let v: Vec<(i32, i32, i64)> = s
            .enter
            .iter()
            .filter(|c| (c.bank, c.id) == (1, 19))
            .filter_map(|c| {
                let a: Vec<f64> = c.args.iter().map(|x| esd::eval(x, &mut Consts, &mut regs).ok().map(|v| v.num())).collect::<Option<_>>()?;
                Some((*a.first()? as i32, *a.get(1)? as i32, a.get(2).map_or(-1, |&f| f as i64)))
            })
            .collect();
        if !v.is_empty() {
            return v;
        }
    }
    Vec::new()
}

pub fn load_scripts(vfs: &Vfs, map: &str) -> HashMap<i32, Esd> {
    let mut out = HashMap::new();
    let path = format!("/script/talk/{map}.talkesdbnd.dcx");
    let Ok(files) = crate::character::read_bnd(vfs, &path) else { return out };
    for f in files {
        let stem = f.name.rsplit(['\\', '/']).next().unwrap_or(&f.name);
        let Some(id) = stem.strip_prefix('t').and_then(|s| s.strip_suffix(".esd")).and_then(|s| s.parse().ok()) else { continue };
        match esd::parse(&f.data) {
            Ok(e) => {
                out.insert(id, e);
            }
            Err(e) => crate::logln!("{path} {stem}: {e}"),
        }
    }
    crate::logln!("talk scripts for {map}: {}", out.len());
    out
}

/// One talking NPC as the game sees it this frame.
#[derive(Debug, Clone, Copy)]
pub struct TalkNpc {
    /// Caller's NPC index (stable across frames).
    pub index: usize,
    pub talk_id: i32,
    pub pos: [f32; 3],
    /// Facing angle (forward = (sin, cos) in x/z).
    pub facing: f32,
    pub hostile: bool,
    pub attacked: bool,
    pub hp_pct: f32,
    pub dead: bool,
}

/// What the HUD shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dialogue {
    /// "Talk" prompt visible.
    pub prompt: bool,
    pub subtitle: Option<String>,
    pub menu: Option<(Vec<String>, usize)>,
    /// The menu is a script's question (`c1_17`: YES / NO or OK) and `subtitle` its text:
    /// DS1 shows it in the dialog band at the bottom (menu.drb F05-00), not as a talk menu.
    pub question: bool,
}

/// Player buttons routed to conversations this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct TalkButtons {
    pub interact: bool,
    pub nav: i32,
    pub cancel: bool,
}

/// All conversations on the current map.
#[derive(Default)]
pub struct TalkSystem {
    pub scripts: HashMap<i32, Esd>,
    pub text: TalkText,
    pub flags: Flags,
    talkers: HashMap<usize, Talker>,
    /// NPC the player is talking to / was last offered.
    focus: Option<usize>,
    pub ui: Dialogue,
    /// Shop a script opened this frame (ShopLineupParam range), for the game to show.
    pub shop_request: Option<(i64, i64)>,
    /// A line began this frame with this voice, for the game to play (DS1's NPCs speak their
    /// lines; the subtitle stays while the voice lasts, [`TalkSystem::hold_line`]).
    pub voice_request: Option<VoiceLine>,
    /// The line being spoken ended or was skipped: its voice stops.
    pub voice_cut: bool,
    /// What the player owns this frame (set by the game before `update`, for `f16`).
    pub items: Owned,
    /// Item changes the scripts made, for the game to apply.
    pub item_requests: Vec<ItemRequest>,
}

/// NPC scripts only run within this distance of the player (metres).
const TALK_RANGE: f32 = 20.0;

impl TalkSystem {
    pub fn load(vfs: &Vfs, gp: &GameParams, map: &str) -> TalkSystem {
        TalkSystem { scripts: load_scripts(vfs, map), text: TalkText::load(vfs, gp), ..Default::default() }
    }

    /// True while a talk menu is open (the hero should not move or attack).
    pub fn menu_open(&self) -> bool {
        self.ui.menu.is_some()
    }

    /// The bonfire menu as the game's script builds it: (index, text) for each entry whose flag
    /// is on. The Asylum's first bonfire: Leave (and Attune Magic with a spell, flag 719);
    /// Firelink: Leave, Level Up, Attune Magic, Kindle, Reverse Hollowing (the reference walkthrough,
    /// part 1, 7:08 and 12:48). Just "Leave" without the script.
    pub fn bonfire_entries(&self) -> Vec<(i32, String)> {
        let mut bonfires: Vec<(&i32, &Esd)> = self.scripts.iter().filter(|(_, e)| e.name.trim_end_matches(".esd") == BONFIRE_TALK).collect();
        bonfires.sort_by_key(|b| b.0);
        let Some((_, esd)) = bonfires.first() else { return vec![(9, "Leave".into())] };
        list_entries(esd)
            .into_iter()
            .filter(|&(_, _, need)| need < 0 || crate::event::flag(&self.flags, need))
            .map(|(i, msg, _)| (i, self.text.menu(msg).unwrap_or("?").to_string()))
            .collect()
    }

    /// NPC `npc`'s current line lasts `secs` (its voice's length): the next follows it.
    pub fn hold_line(&mut self, npc: usize, secs: f32) {
        if let Some(t) = self.talkers.get_mut(&npc).filter(|t| !t.s.lines.is_empty()) {
            t.s.left = secs;
        }
    }

    /// The game closed the shop: the focused NPC's script continues (f25(11) turns 0).
    pub fn close_shop(&mut self) {
        for t in self.talkers.values_mut() {
            t.s.shop = None;
        }
    }

    /// Runs nearby NPC scripts. Buttons go to the nearest scripted NPC; returns true if the
    /// talk button was used by a conversation (so the hero shouldn't also act on it).
    pub fn update(&mut self, npcs: &[TalkNpc], hero: [f32; 3], hero_dead: bool, buttons: TalkButtons, dt: f32) -> bool {
        let dist = |n: &TalkNpc| ((n.pos[0] - hero[0]).powi(2) + (n.pos[1] - hero[1]).powi(2) + (n.pos[2] - hero[2]).powi(2)).sqrt();
        let near: Vec<(&TalkNpc, f32)> = npcs.iter().filter(|n| self.scripts.contains_key(&n.talk_id)).map(|n| (n, dist(n))).filter(|(_, d)| *d < TALK_RANGE).collect();
        // Keep the focus while its menu/conversation runs, otherwise the nearest NPC.
        let busy = self.focus.and_then(|f| self.talkers.get(&f)).is_some_and(|t| t.menu_open() || !t.s.lines.is_empty());
        if !busy || !near.iter().any(|(n, _)| Some(n.index) == self.focus) {
            self.focus = near.iter().min_by(|a, b| a.1.total_cmp(&b.1)).map(|(n, _)| n.index);
        }
        let mut used = false;
        for (n, d) in near {
            let esd = &self.scripts[&n.talk_id];
            let t = self.talkers.entry(n.index).or_insert_with(|| Talker::new(esd));
            let to_hero = (hero[0] - n.pos[0]).atan2(hero[2] - n.pos[2]);
            let mut ang = (to_hero - n.facing).to_degrees().rem_euclid(360.0);
            if ang > 180.0 {
                ang = 360.0 - ang;
            }
            let focus = Some(n.index) == self.focus;
            let b = if focus { buttons } else { TalkButtons::default() };
            let was_busy = t.menu_open() || !t.s.lines.is_empty() || t.s.armed.is_some();
            let inp = TalkInput { dist: d, npc_angle: ang, interact: b.interact, nav: b.nav, cancel: b.cancel, hostile: n.hostile, attacked: n.attacked, hp_pct: n.hp_pct, npc_dead: n.dead, player_dead: hero_dead };
            let ev = t.update_owning(esd, inp, dt, &mut self.flags, &self.text, &self.items);
            used |= focus && b.interact && was_busy;
            for e in ev {
                match e {
                    TalkEvent::Line(id, s) => {
                        self.ui.subtitle = Some(s.unwrap_or_default());
                        // A new line cuts the last one's voice; a Yes/No dialog's text has none.
                        self.voice_cut = true;
                        self.voice_request = if t.s.dialog == Some(id) { None } else { self.text.voice(id).map(|voice| VoiceLine { voice, npc: n.index, pos: n.pos }) };
                    }
                    TalkEvent::LineEnd => {
                        self.ui.subtitle = None;
                        self.voice_cut = true;
                    }
                    TalkEvent::Menu(items, c) => {
                        self.ui.menu = Some((items, c));
                        self.ui.question = t.s.dialog.is_some();
                    }
                    TalkEvent::MenuClosed(r) => {
                        crate::logln!("talk: menu result {r}");
                        self.ui.menu = None;
                        self.ui.question = false;
                    }
                    TalkEvent::Prompt(_) => {}
                    TalkEvent::Item(r) => {
                        crate::logln!("talk: item {r:?}");
                        self.item_requests.push(r);
                    }
                    TalkEvent::Shop(a, b) => {
                        crate::logln!("talk: shop {a}..={b}");
                        self.shop_request = Some((a, b));
                    }
                }
            }
            if focus {
                self.ui.prompt = t.s.armed.is_some() && !t.menu_open() && t.s.lines.is_empty();
            }
        }
        if self.focus.is_none() {
            self.ui = Dialogue::default();
        }
        used
    }
}
/// Expands FromSoftware message tags: `<?gdsparam@2010?>` becomes the goods item's name
/// ("Used <?gdsparam@2010?>" -> "Used Dungeon Cell Key"). Other tags (button glyphs such as
/// `<?conclusion?>`) are dropped so no raw markup reaches the screen.
/// Set when the player uses a pad: button tags show the pad's icons, not the keyboard's keys.
pub static PAD_GLYPHS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What a message's button tag stands for: the key in DS1 PTDE's default PC layout
/// (`docs/DEV_MODE.md`), or with a pad its icon in the menu font (dsfont24's `DSFont24_1000`
/// page: U+2460 Y, 2461 X, 2462 B, 2463 A, 2464 D-pad, 2465 BACK, 2466 RB, 2467 RT, 2468 LB,
/// 2469 LT, 246A RS, 246B LS, 246D D-pad left/right, 246E D-pad up/down, 246F START).
pub fn button_tag(tag: &str, pad: bool) -> Option<&'static str> {
    let (key, icon) = match tag {
        "conclusion" => ("Q", "\u{2463}"),
        "cancel" => ("Space", "\u{2462}"),
        "commando" => ("E", "\u{2461}"),
        "viewChange" => ("Left Alt", "\u{2460}"),
        "categoryChangeR" => ("H", "\u{2466}"),
        "shortCutR" => ("U", "\u{2467}"),
        "categoryChangeL" => ("Left Shift", "\u{2468}"),
        "shortCutL" => ("Tab", "\u{2469}"),
        "spinReset" => ("O", "\u{246a}"),
        "selectAll" => ("Arrows", "\u{2464}"),
        "selectLR" => ("C / V", "\u{246d}"),
        "selectUD" => ("R / F", "\u{246e}"),
        "selectU" => ("R", "\u{246e}"),
        "selectD" => ("F", "\u{246e}"),
        "slectMenuSwitch" => ("G", "\u{2465}"),
        "startMenuSwitch" => ("Esc", "\u{246f}"),
        _ => return None,
    };
    Some(if pad { icon } else { key })
}

pub fn expand_tags(s: &str, names: &crate::inventory::ItemNames) -> String {
    let pad = PAD_GLYPHS.load(std::sync::atomic::Ordering::Relaxed);
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find("<?") {
        out.push_str(&rest[..a]);
        let Some(b) = rest[a..].find("?>") else {
            out.push_str(&rest[a..]);
            return out;
        };
        let tag = &rest[a + 2..a + b];
        rest = &rest[a + b + 2..];
        if let Some(id) = tag.strip_prefix("gdsparam@").and_then(|v| v.parse::<i64>().ok()) {
            out.push_str(&names.name(crate::inventory::ItemKind::Goods, id));
        } else if let Some(k) = button_tag(tag, pad) {
            out.push_str(k);
            // A key's name, unlike an icon, needs a space before a word ("Press Qto open").
            if !pad && rest.starts_with(|c: char| c.is_alphanumeric()) {
                out.push(' ');
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::esd::{Cmd, Cond, Group, State};
    use TalkEvent::*;

    fn int(v: i32) -> Vec<u8> {
        let mut c = vec![0x82];
        c.extend(v.to_le_bytes());
        c
    }

    /// `f{id}() {op} v` as bytecode.
    fn cmp(id: i32, op: u8, v: i32) -> Vec<u8> {
        let mut c = int(id);
        c.push(0x84);
        c.extend(int(v));
        c.extend([op, 0xA1]);
        c
    }

    fn cmd(id: i32, args: &[i32]) -> Cmd {
        Cmd { bank: 1, id, args: args.iter().map(|a| [int(*a), vec![0xA1]].concat()).collect() }
    }

    fn st(id: i64, enter: Vec<Cmd>, exit: Vec<Cmd>, conds: Vec<(Vec<u8>, usize)>) -> State {
        let conds = conds.into_iter().map(|(expr, to)| Cond { target: Some((0, to)), pass: vec![], subconds: vec![], expr }).collect();
        State { id, conds, enter, exit, during: vec![] }
    }

    const TRUE: [u8; 2] = [0x41, 0xA1];

    /// Arm the talk button when near; greeting conversation; Talk/Leave menu; farewell + flag.
    fn script() -> Esd {
        let menu = vec![cmd(19, &[1, 15000010, -1]), cmd(19, &[4, 15000005, -1]), cmd(10, &[0, 0, 0])];
        let states = vec![
            st(0, vec![], vec![], vec![(cmp(1, 0x91, 3), 1)]),
            st(1, vec![cmd(6, &[10010200])], vec![], vec![(cmp(14, 0x95, 1), 2), (cmp(1, 0x94, 3), 4)]),
            st(2, vec![cmd(1, &[14000200, -1, -1]), cmd(6, &[-1])], vec![], vec![(cmp(2, 0x95, 1), 5)]),
            st(3, vec![cmd(1, &[14000300, -1, -1]), cmd(11, &[71010043, 1])], vec![], vec![(cmp(2, 0x95, 1), 4)]),
            st(4, vec![cmd(6, &[-1])], vec![], vec![(TRUE.to_vec(), 0)]),
            st(5, menu, vec![cmd(20, &[])], vec![(cmp(23, 0x95, 1), 3), (TRUE.to_vec(), 4)]),
        ];
        Esd { name: "t1".into(), groups: vec![Group { id: 1, states }] }
    }

    fn text() -> TalkText {
        let mut t = TalkText::default();
        t.add_talk(Fmg { entries: vec![(14000200, "Hello".into())] });
        t.add_talk(Fmg { entries: vec![(14000200, "Base".into()), (14000201, "Second".into()), (14000300, "Bye".into())] });
        t.add_menu(Fmg { entries: vec![(15000010, "Talk".into()), (15000005, "Leave".into())] });
        [14000200, 14000201, 14000300].into_iter().for_each(|i| t.add_param(i, i));
        t
    }

    fn s(x: &str) -> Option<String> {
        Some(x.into())
    }

    #[test]
    fn message_tags_expand_to_item_names() {
        let mut names = crate::inventory::ItemNames::default();
        names.insert(crate::inventory::ItemKind::Goods, 2010, "Dungeon Cell Key");
        assert_eq!(expand_tags("Used <?gdsparam@2010?>", &names), "Used Dungeon Cell Key");
        assert_eq!(expand_tags("Press <?conclusion?>to open", &names), "Press Q to open");
        assert_eq!(expand_tags("<?cancel?> : Backstep", &names), "Space : Backstep");
        assert_eq!(expand_tags("<?bmsg?> ahead", &names), " ahead", "not a button");
        assert_eq!(button_tag("categoryChangeR", true), Some("\u{2466}"), "the pad's RB");
        assert_eq!(expand_tags("No tags", &names), "No tags");
        assert_eq!(expand_tags("Broken <?tag", &names), "Broken <?tag");
    }

    #[test]
    fn conversation_menu_and_flags() {
        let (esd, text, mut flags) = (script(), text(), Flags::new());
        let mut t = Talker::new(&esd);
        let mut go = |inp: TalkInput, dt: f32| t.update(&esd, inp, dt, &mut flags, &text);
        let far = TalkInput { dist: 10.0, ..Default::default() };
        let near = TalkInput { dist: 2.0, ..far };
        let press = TalkInput { interact: true, ..near };
        assert!(go(TalkInput { interact: true, ..far }, 0.1).is_empty(), "button does nothing far away");
        assert_eq!(go(near, 0.1), vec![Prompt(true)]);
        // Patch text wins; the conversation is the run of consecutive TalkParam rows.
        assert_eq!(go(press, 0.1), vec![Line(14000200, s("Hello")), Prompt(false)]);
        assert!(go(near, 0.1).is_empty());
        assert_eq!(go(press, 0.1), vec![Line(14000201, s("Second"))], "button skips a line");
        let menu = vec!["Talk".to_string(), "Leave".to_string()];
        assert_eq!(go(near, 30.0), vec![LineEnd, Menu(menu.clone(), 0)]);
        assert_eq!(go(TalkInput { nav: 1, ..near }, 0.1), vec![Menu(menu.clone(), 1)]);
        assert!(go(near, 0.1).is_empty(), "menu is modal");
        assert_eq!(go(TalkInput { nav: 1, ..near }, 0.1), vec![Menu(menu, 0)], "cursor wraps");
        assert_eq!(go(press, 0.1), vec![MenuClosed(1), Line(14000300, s("Bye"))]);
        assert_eq!(go(near, 30.0), vec![LineEnd, Prompt(true)]);
        drop(go);
        assert_eq!(flags.get(&71010043), Some(&true));
    }

    #[test]
    fn an_npc_teaching_a_gesture_hands_it_to_the_game() {
        // Solaire's teaching state: c1_65(3, 9007, 1), c1_66(7).
        let states = vec![st(0, vec![cmd(65, &[3, 9007, 1]), cmd(66, &[7])], vec![], vec![])];
        let esd = Esd { name: "t3".into(), groups: vec![Group { id: 1, states }] };
        let (text, mut flags) = (text(), Flags::new());
        let mut t = Talker::new(&esd);
        let near = TalkInput { dist: 2.0, ..Default::default() };
        assert_eq!(t.update(&esd, near, 0.1, &mut flags, &text), vec![Item(ItemRequest::Gesture(7))]);
    }

    #[test]
    fn shop_opens_and_the_script_waits_until_it_closes() {
        // f25(11) == 0, i.e. "the shop is closed".
        let mut closed = int(25);
        closed.extend(int(11));
        closed.push(0x85);
        closed.extend(int(0));
        closed.extend([0x95, 0xA1]);
        let states = vec![st(0, vec![cmd(22, &[1100, 1199])], vec![], vec![(closed, 1)]), st(1, vec![cmd(11, &[500, 1])], vec![], vec![])];
        let esd = Esd { name: "t2".into(), groups: vec![Group { id: 1, states }] };
        let (text, mut flags) = (text(), Flags::new());
        let mut t = Talker::new(&esd);
        let near = TalkInput { dist: 2.0, ..Default::default() };
        assert_eq!(t.update(&esd, near, 0.1, &mut flags, &text), vec![Shop(1100, 1199)]);
        assert_eq!(t.s.shop, Some((1100, 1199)));
        t.update(&esd, near, 0.1, &mut flags, &text);
        assert!(flags.is_empty(), "waits while the shop is open");
        t.s.shop = None;
        t.update(&esd, near, 0.1, &mut flags, &text);
        assert_eq!(flags.get(&500), Some(&true));
    }

    #[test]
    fn yes_no_dialog_waits_for_the_answer() {
        // Oscar (t181602 state 20): c1_17(8, 10020040, 3, 4, 1), then f22: 1 -> help, 0/2 -> refuse.
        let states = vec![
            st(0, vec![cmd(17, &[8, 10020040, 3, 4, 1])], vec![], vec![(cmp(22, 0x95, 0), 2), (cmp(22, 0x95, 2), 2), (cmp(22, 0x95, 1), 1)]),
            st(1, vec![cmd(11, &[71810051, 1])], vec![], vec![]),
            st(2, vec![cmd(11, &[71810052, 1])], vec![], vec![]),
        ];
        let esd = Esd { name: "t181602".into(), groups: vec![Group { id: 1, states }] };
        let mut text = text();
        text.add_menu(Fmg { entries: vec![(10020040, "Help the knight?".into())] });
        let near = TalkInput { dist: 2.0, ..Default::default() };
        let yes_no = vec!["YES".to_string(), "NO".to_string()];
        for (nav, flag) in [(0, 71810051), (1, 71810052)] {
            let (mut t, mut flags) = (Talker::new(&esd), Flags::new());
            assert_eq!(t.update(&esd, near, 0.1, &mut flags, &text), vec![Line(10020040, s("Help the knight?")), Menu(yes_no.clone(), 0)]);
            assert!(t.menu_open() && t.s.dialog == Some(10020040));
            assert!(t.update(&esd, near, 5.0, &mut flags, &text).is_empty() && flags.is_empty(), "waits for the answer");
            if nav != 0 {
                assert_eq!(t.update(&esd, TalkInput { nav, ..near }, 0.1, &mut flags, &text), vec![Menu(yes_no.clone(), 1)]);
            }
            let ev = t.update(&esd, TalkInput { interact: true, ..near }, 0.1, &mut flags, &text);
            assert_eq!(ev, vec![LineEnd, MenuClosed(nav + 1)]);
            assert_eq!((t.s.dialog, t.s.dialog_result), (None, nav + 1));
            assert_eq!(flags.keys().collect::<Vec<_>>(), [&flag]);
        }
        // Cancelling answers 0 (refuse); a notice (kind 7) has a single OK.
        let (mut t, mut flags) = (Talker::new(&esd), Flags::new());
        t.update(&esd, near, 0.1, &mut flags, &text);
        t.update(&esd, TalkInput { cancel: true, ..near }, 0.1, &mut flags, &text);
        assert_eq!(flags.get(&71810052), Some(&true));
        let notice = Esd { name: "t2".into(), groups: vec![Group { id: 1, states: vec![st(0, vec![cmd(17, &[7, 10010730, 1, 0, 2])], vec![], vec![])] }] };
        let mut t = Talker::new(&notice);
        assert_eq!(t.update(&notice, near, 0.1, &mut flags, &text), vec![Line(10010730, None), Menu(vec!["OK".to_string()], 0)]);
    }

    #[test]
    fn menu_cancel_and_walk_away() {
        let (esd, text, mut flags) = (script(), text(), Flags::new());
        let mut t = Talker::new(&esd);
        let near = TalkInput { dist: 2.0, ..Default::default() };
        t.update(&esd, near, 0.1, &mut flags, &text);
        t.update(&esd, TalkInput { interact: true, ..near }, 0.1, &mut flags, &text);
        t.update(&esd, near, 30.0, &mut flags, &text);
        t.update(&esd, near, 30.0, &mut flags, &text);
        assert!(t.menu_open());
        let ev = t.update(&esd, TalkInput { cancel: true, ..near }, 0.1, &mut flags, &text);
        assert_eq!(ev, vec![MenuClosed(0), Prompt(true)]);
        assert!(flags.is_empty());
        let ev = t.update(&esd, TalkInput { dist: 9.0, ..near }, 0.1, &mut flags, &text);
        assert_eq!(ev, vec![Prompt(false)]);
        assert!(line_secs(Some("hi")) >= 2.0 && line_secs(Some(&"x".repeat(500))) <= 10.0);
    }

    #[test]
    fn system_routes_buttons_to_nearest_npc() {
        let mut sys = TalkSystem { text: text(), ..Default::default() };
        sys.scripts.insert(7, script());
        let npc = |index, x: f32| TalkNpc { index, talk_id: 7, pos: [x, 0.0, 0.0], facing: 0.0, hostile: false, attacked: false, hp_pct: 100.0, dead: false };
        let npcs = [npc(0, 2.5), npc(1, 1.0), TalkNpc { talk_id: 99, ..npc(2, 0.5) }];
        let press = TalkButtons { interact: true, ..Default::default() };
        assert!(!sys.update(&npcs, [0.0; 3], false, TalkButtons::default(), 0.1));
        assert!(sys.ui.prompt);
        assert!(sys.update(&npcs, [0.0; 3], false, press, 0.1), "button used by the conversation");
        assert_eq!(sys.ui.subtitle.as_deref(), Some("Hello"));
        assert!(sys.talkers[&1].s.lines.len() == 2 && sys.talkers[&0].s.lines.is_empty(), "only the nearest NPC talks");
        assert!(!sys.talkers.contains_key(&2), "NPC without a script is ignored");
        sys.update(&npcs, [0.0; 3], false, TalkButtons::default(), 30.0);
        sys.update(&npcs, [0.0; 3], false, TalkButtons::default(), 30.0);
        assert!(sys.menu_open() && sys.ui.menu.as_ref().unwrap().0 == ["Talk", "Leave"]);
        assert!(!sys.update(&npcs, [100.0, 0.0, 0.0], false, TalkButtons::default(), 0.1));
        assert_eq!(sys.ui, Dialogue::default(), "walking away clears the HUD");
    }
}