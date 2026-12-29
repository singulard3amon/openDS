//! SpEffect runtime (SpEffectParam): timed character effects and status buildup.
//!
//! Field semantics, read from the PTDE rows (3110/5250 poison, 6620/5263 toxic, 5024/6400
//! bleed, 2010 attack buff, 103/113/1302 cures, 570.. regeneration):
//! - `effectEndurance`: seconds the effect lasts; -1 = until cleared; 0 = instant.
//! - `motionInterval`: seconds between HP/stamina ticks; 0 = only on application.
//! - `changeHpPoint` / `changeHpRate`: HP lost per tick (points / percent of max HP); negative
//!   values heal (Estus -300, regeneration -10 per second, -100% = full heal).
//! - `changeStaminaPoint`: stamina lost per tick (same sign convention).
//! - `poizonAttackPower`, `registIllness`, `registBlood`, `registCurse`: buildup of poison,
//!   toxic, bleed and curse. The effect only starts once the target's gauge reaches its
//!   resistance (NpcParam `resist_*`, armour `resist*` for the hero); -99999 cures the status.
//! - `spCategory` / `categoryPriority`: within a category the lower priority wins (paramdef:
//!   "同一カテゴリ内での優先度（低い方が優先）"). The Rusted Iron Ring's 2120 (category 1000,
//!   priority 3) keeps out shallow water's 4100 (1000, priority 4).
//! - `moveType`: changes how the character moves (MoveParam's player rows; 4 = slowed, the
//!   water and swamp hit materials' 4100 and the slime shots' 5230).
//! - `replaceSpEffectId`: added when the effect's life runs out (not when it is cured). The
//!   swamp's 4020 (0.06 s) becomes 4021, its poison buildup.
//! - While active: `physicsAttackPowerRate`/`physicsAttackPower` scale/add to physical attack,
//!   `neutralDamageCutRate` scales damage taken, `staminaRecoverChangeSpeed` adds to stamina
//!   regeneration per second (toxic: -15), `maxHpRate` caps HP (curse: 0.5).
//!
//! Gauges decay by [`GAUGE_DECAY`] per second (fextralife, Poison); an afflicted status ignores
//! further buildup until it ends (approximation).
use crate::gameparam::GameParams;

/// Status ailments with a buildup gauge, in SpEffectParam field order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Poison = 0,
    Toxic = 1,
    Bleed = 2,
    Curse = 3,
}

pub const STATUSES: [Status; 4] = [Status::Poison, Status::Toxic, Status::Bleed, Status::Curse];
const BUILDUP_FIELDS: [&str; 4] = ["poizonAttackPower", "registIllness", "registBlood", "registCurse"];
/// Buildup values at or below this cure the status (the params use -99999).
const CURE_BELOW: f32 = -9999.0;
/// Gauge points lost per second: "If the exposure stops, the bar will slowly decrease by 5
/// point per second" (fextralife, Poison).
pub const GAUGE_DECAY: f32 = 5.0;

impl Status {
    pub fn name(self) -> &'static str {
        ["poison", "toxic", "bleed", "curse"][self as usize]
    }
}

/// One SpEffectParam row, reduced to the fields the runtime uses.
#[derive(Debug, Clone, PartialEq)]
pub struct Def {
    pub id: i64,
    /// Seconds; `f32::INFINITY` until cleared, 0 for instant effects.
    pub duration: f32,
    /// Seconds between ticks (0 = only on application).
    pub interval: f32,
    pub hp_point: f32,
    pub hp_rate: f32,
    pub stamina_point: f32,
    pub buildup: [f32; 4],
    pub atk_rate: f32,
    pub atk_add: f32,
    pub dmg_cut: f32,
    pub stamina_regen: f32,
    pub max_hp_rate: f32,
    /// Defence multipliers (physical, magic, fire, lightning): DS1's area scaling raises
    /// them with HP (7007: x2.06).
    pub def_rate: [f32; 4],
    /// Equip load multiplier (equipWeightChangeRate, Havel's Ring 1.5).
    pub weight_rate: f32,
    /// Added to every animation id while active (animIdOffset): the mimic's closed chest is
    /// 5421, +10000 (the a01_ set).
    pub anim_offset: i64,
    /// Effects of one category (spCategory, 0 none) replace each other: the mimic's states.
    pub category: i64,
    /// categoryPriority: within a category the lower one wins.
    pub priority: i64,
    /// moveType (0 normal; 4 slowed: MoveParam 1005).
    pub move_type: i64,
    /// replaceSpEffectId: added when this effect's life runs out (0 none).
    pub replace: i64,
    /// behaviorId: a BehaviorParam attack made on the bearer at each tick (0 none): lava's
    /// 4030/4031 burn with AtkParam_Npc 5090/5091 (250 and 30 fire) every 0.5 s.
    pub behavior: i64,
}

impl Default for Def {
    fn default() -> Def {
        Def { id: -1, duration: 0.0, interval: 0.0, hp_point: 0.0, hp_rate: 0.0, stamina_point: 0.0, buildup: [0.0; 4], atk_rate: 1.0, atk_add: 0.0, dmg_cut: 1.0, stamina_regen: 0.0, max_hp_rate: 1.0, def_rate: [1.0; 4], weight_rate: 1.0, anim_offset: 0, category: 0, priority: 0, move_type: 0, replace: 0, behavior: 0 }
    }
}

impl Def {
    /// Reads SpEffectParam row `id` (None for ids <= 0 or missing rows).
    pub fn load(gp: &GameParams, id: i64) -> Option<Def> {
        const T: &str = "SpEffectParam";
        if id <= 0 || !gp.has(T, id) {
            return None;
        }
        let f = |k: &str, d: f32| gp.float(T, id, k).unwrap_or(d);
        let dur = f("effectEndurance", 0.0);
        Some(Def {
            id,
            duration: if dur < 0.0 { f32::INFINITY } else { dur },
            interval: f("motionInterval", 0.0).max(0.0),
            hp_point: f("changeHpPoint", 0.0),
            hp_rate: f("changeHpRate", 0.0),
            stamina_point: f("changeStaminaPoint", 0.0),
            buildup: BUILDUP_FIELDS.map(|k| f(k, 0.0)),
            atk_rate: f("physicsAttackPowerRate", 1.0),
            atk_add: f("physicsAttackPower", 0.0),
            dmg_cut: f("neutralDamageCutRate", 1.0),
            stamina_regen: f("staminaRecoverChangeSpeed", 0.0),
            max_hp_rate: f("maxHpRate", 1.0),
            def_rate: [f("physicsDiffenceRate", 1.0), f("magicDiffenceRate", 1.0), f("fireDiffenceRate", 1.0), f("thunderDiffenceRate", 1.0)],
            weight_rate: f("equipWeightChangeRate", 1.0),
            anim_offset: gp.int(T, id, "animIdOffset").unwrap_or(0),
            category: gp.int(T, id, "spCategory").unwrap_or(0),
            priority: gp.int(T, id, "categoryPriority").unwrap_or(0),
            move_type: gp.int(T, id, "moveType").unwrap_or(0),
            replace: gp.int(T, id, "replaceSpEffectId").unwrap_or(0).max(0),
            behavior: gp.int(T, id, "behaviorId").unwrap_or(0).max(0),
        })
    }

    /// The status this effect builds up (first positive buildup field).
    pub fn status(&self) -> Option<Status> {
        STATUSES.into_iter().find(|&s| self.buildup[s as usize] > 0.0)
    }

    fn cures(&self) -> impl Iterator<Item = Status> + '_ {
        STATUSES.into_iter().filter(|&s| self.buildup[s as usize] <= CURE_BELOW)
    }

    /// HP/stamina change of one tick (positive = loss).
    fn tick(&self, max_hp: f32) -> Change {
        Change { hp: self.hp_point + self.hp_rate / 100.0 * max_hp, stamina: self.stamina_point }
    }

    /// Lasting effect (buff, regeneration) or a cure: used as an item it must go through the
    /// runtime rather than as an instant heal.
    pub fn timed_or_cure(&self) -> bool {
        self.duration > 0.0 || self.cures().next().is_some()
    }

    /// Whether the effect does anything beyond curing.
    fn effective(&self) -> bool {
        self.duration > 0.0 || self.hp_point != 0.0 || self.hp_rate != 0.0 || self.stamina_point != 0.0
    }
}

/// HP and stamina change (positive = loss, negative = gain).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Change {
    pub hp: f32,
    pub stamina: f32,
}

impl std::ops::AddAssign for Change {
    fn add_assign(&mut self, o: Change) {
        self.hp += o.hp;
        self.stamina += o.stamina;
    }
}

/// Result of [`Effects::apply`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Outcome {
    /// Started (or refreshed) the effect.
    Applied,
    /// Added buildup; the gauge is at this fraction of the resistance.
    Built(Status, f32),
    /// The gauge filled: the status effect started.
    Triggered(Status),
    /// Immune (resistance 0 or less) or already afflicted.
    Resisted,
    /// Cured statuses and nothing else.
    Cured,
}

/// Combined modifiers of the active effects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mods {
    pub atk_rate: f32,
    pub atk_add: f32,
    pub dmg_cut: f32,
    pub stamina_regen: f32,
    pub max_hp_rate: f32,
    pub weight_rate: f32,
}

impl Default for Mods {
    fn default() -> Mods {
        Mods { atk_rate: 1.0, atk_add: 0.0, dmg_cut: 1.0, stamina_regen: 0.0, max_hp_rate: 1.0, weight_rate: 1.0 }
    }
}

impl Mods {
    /// Physical attack after the attack modifiers.
    pub fn attack(&self, phys: f32) -> f32 {
        (phys * self.atk_rate + self.atk_add).max(0.0)
    }
}

#[derive(Debug, Clone)]
struct Active {
    def: Def,
    age: f32,
    next: f32,
    /// From equipment: never expires and survives [`Effects::clear_all`].
    resident: bool,
}

/// Active effects and status gauges of one character.
#[derive(Debug, Clone, Default)]
pub struct Effects {
    active: Vec<Active>,
    pub gauge: [f32; 4],
    /// Gauge size per status; 0 or less = immune.
    pub resist: [f32; 4],
    /// Effects due to be added because one ran out ([`Def::replace`]); the owner loads and
    /// applies them ([`Effects::take_replacements`]).
    replacements: Vec<i64>,
    /// BehaviorParam attacks due on the bearer ([`Def::behavior`], [`Effects::take_behaviors`]).
    behaviors: Vec<i64>,
}

impl Effects {
    pub fn with_resist(resist: [f32; 4]) -> Effects {
        Effects { resist, ..Effects::default() }
    }

    /// Applies an effect to a character with `max_hp`. Returns the outcome and the immediate
    /// HP/stamina change (first tick) the caller must apply.
    pub fn apply(&mut self, def: &Def, max_hp: f32) -> (Outcome, Change) {
        let mut cured = false;
        for s in def.cures() {
            self.gauge[s as usize] = 0.0;
            self.active.retain(|a| a.def.status() != Some(s));
            cured = true;
        }
        let mut outcome = Outcome::Applied;
        if let Some(s) = def.status() {
            let k = s as usize;
            if self.resist[k] <= 0.0 || self.afflicted(s) {
                return (Outcome::Resisted, Change::default());
            }
            self.gauge[k] += def.buildup[k];
            if self.gauge[k] < self.resist[k] {
                return (Outcome::Built(s, self.gauge[k] / self.resist[k]), Change::default());
            }
            self.gauge[k] = 0.0;
            outcome = Outcome::Triggered(s);
        } else if cured && !def.effective() {
            return (Outcome::Cured, Change::default());
        }
        if def.category != 0 {
            // A better (lower) priority of the same category keeps this one out.
            if self.active.iter().any(|a| a.def.category == def.category && a.def.id != def.id && a.def.priority < def.priority) {
                return (Outcome::Resisted, Change::default());
            }
            // The same priority replaces (the mimic's chest and awake states, resident or not).
            // A worse-priority resident stays, outranked: equipment comes back only with the
            // equipment.
            self.active.retain(|a| a.def.category != def.category || a.def.id == def.id || (a.resident && a.def.priority > def.priority));
        }
        if let Some(a) = self.active.iter_mut().find(|a| a.def.id == def.id) {
            // Re-applying refreshes the duration without an extra tick, and the ticks keep
            // their beat: lava's 0.2 s burn, renewed every frame it is stood in, still burns
            // every 0.5 s. (One-shot effects never tick again: interval 0 would spin the
            // update loop.)
            a.next = if a.def.interval > 0.0 { (a.next - a.age).max(0.0) } else { f32::INFINITY };
            a.age = 0.0;
            return (outcome, Change::default());
        }
        let first = def.tick(max_hp);
        if def.behavior > 0 {
            self.behaviors.push(def.behavior);
        }
        if def.duration > 0.0 {
            self.active.push(Active { def: def.clone(), age: 0.0, next: if def.interval > 0.0 { def.interval } else { f32::INFINITY }, resident: false });
        }
        (outcome, first)
    }

    /// Removes effect `id`; returns whether it was active.
    pub fn clear(&mut self, id: i64) -> bool {
        let n = self.active.len();
        self.active.retain(|a| a.def.id != id);
        n != self.active.len()
    }

    /// Removes every effect except the equipment's and empties the gauges (respawn, rest).
    pub fn clear_all(&mut self) {
        self.active.retain(|a| a.resident);
        self.gauge = [0.0; 4];
        self.replacements.clear();
        self.behaviors.clear();
    }

    /// Replaces the always-on effects of the equipment. They never expire; periodic ones
    /// (regeneration) keep ticking.
    pub fn set_resident(&mut self, defs: &[Def]) {
        self.active.retain(|a| !a.resident);
        for d in defs {
            let def = Def { duration: f32::INFINITY, ..d.clone() };
            let next = if def.interval > 0.0 { def.interval } else { f32::INFINITY };
            self.active.push(Active { def, age: 0.0, next, resident: true });
        }
    }

    /// The animation id offset of the active effects (the last applied one that has any).
    pub fn anim_offset(&self) -> i64 {
        self.active.iter().rev().map(|a| a.def.anim_offset).find(|&o| o != 0).unwrap_or(0)
    }

    /// Ids of the equipment effects.
    pub fn resident_ids(&self) -> Vec<i64> {
        self.active.iter().filter(|a| a.resident).map(|a| a.def.id).collect()
    }

    /// Advances time: periodic ticks, expiry and gauge decay. Returns the HP/stamina change.
    pub fn update(&mut self, dt: f32, max_hp: f32) -> Change {
        let mut total = Change::default();
        for a in &mut self.active {
            a.age += dt;
            while a.next <= a.age && a.next <= a.def.duration {
                total += a.def.tick(max_hp);
                if a.def.behavior > 0 {
                    self.behaviors.push(a.def.behavior);
                }
                a.next += a.def.interval;
            }
        }
        for a in self.active.iter().filter(|a| a.age >= a.def.duration && a.def.replace > 0) {
            self.replacements.push(a.def.replace);
        }
        self.active.retain(|a| a.age < a.def.duration);
        for g in &mut self.gauge {
            *g = (*g - GAUGE_DECAY * dt).max(0.0);
        }
        total
    }

    /// Nothing active and every gauge empty (no per-frame work needed).
    pub fn idle(&self) -> bool {
        self.active.is_empty() && self.gauge == [0.0; 4] && self.replacements.is_empty() && self.behaviors.is_empty()
    }

    /// The effects that ran out and are replaced ([`Def::replace`]), oldest first.
    pub fn take_replacements(&mut self) -> Vec<i64> {
        std::mem::take(&mut self.replacements)
    }

    /// The BehaviorParam attacks due on the bearer since the last call ([`Def::behavior`]).
    pub fn take_behaviors(&mut self) -> Vec<i64> {
        std::mem::take(&mut self.behaviors)
    }

    /// How the character moves: the `moveType` of the active effects, an effect counting only
    /// when no other of its category has a better (lower) priority (the Rusted Iron Ring
    /// keeps water's slowdown out). 0 = normal.
    pub fn move_type(&self) -> i64 {
        let beaten = |a: &Active| a.def.category != 0 && self.active.iter().any(|b| b.def.category == a.def.category && b.def.priority < a.def.priority);
        self.active.iter().filter(|a| a.def.move_type != 0 && !beaten(a)).map(|a| a.def.move_type).next().unwrap_or(0)
    }

    pub fn has(&self, id: i64) -> bool {
        self.active.iter().any(|a| a.def.id == id)
    }

    /// Active effect ids.
    pub fn ids(&self) -> Vec<i64> {
        self.active.iter().map(|a| a.def.id).collect()
    }

    /// Whether status `s` is currently in effect.
    pub fn afflicted(&self, s: Status) -> bool {
        self.active.iter().any(|a| a.def.status() == Some(s))
    }

    /// How much of status `s`'s effect is left (1 just afflicted .. 0 running out); None when
    /// it is not in effect. DS1's gauge shows it as the yellow bar over the full build-up.
    pub fn status_left(&self, s: Status) -> Option<f32> {
        self.active.iter().find(|a| a.def.status() == Some(s)).map(|a| if a.def.duration > 0.0 { (1.0 - a.age / a.def.duration).clamp(0.0, 1.0) } else { 1.0 })
    }

    /// Gauge fill (0..1) per status, for the HUD.
    pub fn fill(&self) -> [f32; 4] {
        std::array::from_fn(|k| if self.resist[k] > 0.0 { (self.gauge[k] / self.resist[k]).clamp(0.0, 1.0) } else { 0.0 })
    }

    pub fn mods(&self) -> Mods {
        let mut m = Mods::default();
        for a in &self.active {
            m.atk_rate *= a.def.atk_rate;
            m.atk_add += a.def.atk_add;
            m.dmg_cut *= a.def.dmg_cut;
            m.stamina_regen += a.def.stamina_regen;
            m.max_hp_rate *= a.def.max_hp_rate;
            m.weight_rate *= a.def.weight_rate;
        }
        m
    }
}

/// Reads up to `fields` SpEffect ids from a row (0/-1 = unused).
pub fn ids_of(gp: &GameParams, table: &str, row: i64, fields: &[&str]) -> Vec<i64> {
    fields.iter().filter_map(|k| gp.int(table, row, k)).filter(|&id| id > 0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameparam::tests::table;

    fn poison() -> Def {
        // SpEffect 3110 (poison weapon): 55 buildup, 4 HP/s for 180 s.
        Def { id: 3110, duration: 180.0, interval: 1.0, hp_point: 4.0, buildup: [55.0, 0.0, 0.0, 0.0], ..Def::default() }
    }

    #[test]
    fn loads_rows_and_reads_permanent_durations() {
        let mut gp = GameParams::default();
        table(
            &mut gp,
            "SpEffectParam",
            &["effectEndurance", "motionInterval", "changeHpPoint", "poizonAttackPower", "registBlood", "physicsAttackPowerRate", "neutralDamageCutRate"],
            &[(3110, &[180.0, 1.0, 4.0, 55.0, 0.0, 1.0, 1.0]), (2010, &[-1.0, 0.0, 0.0, 0.0, 0.0, 1.5, 1.0]), (103, &[0.0, 0.0, 0.0, -99999.0, 0.0, 1.0, 1.0])],
        );
        let p = Def::load(&gp, 3110).unwrap();
        assert_eq!((p.duration, p.interval, p.hp_point, p.status()), (180.0, 1.0, 4.0, Some(Status::Poison)));
        let b = Def::load(&gp, 2010).unwrap();
        assert!(b.duration.is_infinite() && b.atk_rate == 1.5 && b.status().is_none());
        assert_eq!(Def::load(&gp, 103).unwrap().cures().collect::<Vec<_>>(), [Status::Poison]);
        assert!(Def::load(&gp, 0).is_none() && Def::load(&gp, 999).is_none() && Def::load(&gp, -1).is_none());
        // Missing fields fall back to neutral values.
        assert_eq!(Def::load(&gp, 3110).unwrap().max_hp_rate, 1.0);
    }

    #[test]
    fn buildup_fills_the_gauge_then_poisons_and_ticks() {
        let mut e = Effects::with_resist([100.0, 100.0, 100.0, 0.0]);
        let p = poison();
        let (o, c) = e.apply(&p, 500.0);
        assert!(matches!(o, Outcome::Built(Status::Poison, f) if (f - 0.55).abs() < 1e-5));
        assert_eq!(c, Change::default());
        assert!(!e.afflicted(Status::Poison));
        let (o, c) = e.apply(&p, 500.0);
        assert_eq!(o, Outcome::Triggered(Status::Poison));
        assert_eq!(c.hp, 4.0, "first tick on application");
        assert!(e.afflicted(Status::Poison) && e.gauge[0] == 0.0);
        // Further hits while poisoned do not stack.
        assert_eq!(e.apply(&p, 500.0).0, Outcome::Resisted);
        // 10 seconds: 10 more ticks.
        let mut lost = 0.0;
        for _ in 0..40 {
            lost += e.update(0.25, 500.0).hp;
        }
        assert!((lost - 40.0).abs() < 1e-3, "{lost}");
        // Runs out after 180 s in total.
        assert!(e.afflicted(Status::Poison));
        for _ in 0..680 {
            e.update(0.25, 500.0);
        }
        assert!(!e.afflicted(Status::Poison), "expired");
    }

    /// Shallow water's 4100 (category 1000, priority 4, moveType 4) against the Rusted Iron
    /// Ring's 2120 (1000, priority 3, moveType 0), as in PTDE's SpEffectParam.
    #[test]
    fn a_better_priority_of_the_category_keeps_the_slowdown_out() {
        let water = Def { id: 4100, duration: 0.1, category: 1000, priority: 4, move_type: 4, ..Def::default() };
        let ring = Def { id: 2120, category: 1000, priority: 3, ..Def::default() };
        let mut e = Effects::default();
        assert_eq!(e.apply(&water, 100.0).0, Outcome::Applied);
        assert_eq!(e.move_type(), 4, "wading");
        e.update(0.2, 100.0);
        assert_eq!(e.move_type(), 0, "out of the water once it runs out");
        e.set_resident(std::slice::from_ref(&ring));
        assert_eq!(e.apply(&water, 100.0).0, Outcome::Resisted);
        assert_eq!((e.move_type(), e.resident_ids()), (0, vec![2120]), "the ring stays and wins");
        // A better priority outranks the ring without taking it off for good.
        let better = Def { id: 1510, duration: 1.0, category: 1000, priority: 2, move_type: 3, ..Def::default() };
        e.apply(&better, 100.0);
        assert_eq!((e.move_type(), e.resident_ids()), (3, vec![2120]));
        e.update(2.0, 100.0);
        assert_eq!(e.move_type(), 0, "the ring again");
    }

    /// The swamp's 4020 (0.06 s) turns into 4021 (its poison buildup) when it runs out; a cure
    /// or a respawn adds nothing.
    #[test]
    fn an_effect_that_runs_out_is_replaced() {
        let swamp = Def { id: 4020, duration: 0.06, replace: 4021, ..Def::default() };
        let mut e = Effects::default();
        e.apply(&swamp, 100.0);
        e.update(1.0 / 30.0, 100.0);
        assert!(e.take_replacements().is_empty(), "still running");
        e.update(1.0 / 30.0, 100.0);
        assert_eq!(e.take_replacements(), vec![4021]);
        assert!(e.take_replacements().is_empty(), "taken once");
        e.apply(&swamp, 100.0);
        assert!(e.clear(4020));
        e.update(1.0, 100.0);
        assert!(e.take_replacements().is_empty(), "cleared, not run out");
        e.apply(&swamp, 100.0);
        e.update(1.0, 100.0);
        e.clear_all();
        assert!(e.take_replacements().is_empty() && e.idle());
    }

    #[test]
    fn immune_targets_and_gauge_decay() {
        let mut e = Effects::with_resist([999.0, 0.0, 66.0, 0.0]);
        let toxic = Def { id: 6620, duration: 600.0, interval: 1.0, hp_point: 6.0, stamina_regen: -15.0, buildup: [0.0, 55.0, 0.0, 0.0], ..Def::default() };
        assert_eq!(e.apply(&toxic, 100.0).0, Outcome::Resisted, "resistance 0 = immune");
        e.apply(&poison(), 100.0);
        assert_eq!(e.gauge[0], 55.0);
        e.update(5.0, 100.0);
        assert_eq!(e.gauge[0], 55.0 - 5.0 * GAUGE_DECAY);
        e.update(1000.0, 100.0);
        assert_eq!(e.gauge[0], 0.0);
        assert_eq!(e.fill(), [0.0; 4]);
    }

    #[test]
    fn bleed_procs_once_as_a_percentage_of_max_hp() {
        // SpEffect 6400: 30 bleed buildup, 30% max HP, duration 2 s < interval 3 s.
        let bleed = Def { id: 6400, duration: 2.0, interval: 3.0, hp_rate: 30.0, buildup: [0.0, 0.0, 30.0, 0.0], ..Def::default() };
        let mut e = Effects::with_resist([0.0, 0.0, 60.0, 0.0]);
        assert!(matches!(e.apply(&bleed, 1000.0).0, Outcome::Built(Status::Bleed, _)));
        let (o, c) = e.apply(&bleed, 1000.0);
        assert_eq!((o, c.hp), (Outcome::Triggered(Status::Bleed), 300.0));
        assert_eq!(e.update(5.0, 1000.0).hp, 0.0, "no second tick");
        assert!(!e.afflicted(Status::Bleed));
    }

    /// Lava's burn (4030: 0.2 s, every 0.5 s, behaviour 5090), renewed every frame it is stood
    /// in, strikes on contact and then every 0.5 s; stepped out of, it strikes at most once more
    /// in its last 0.2 s, then runs out.
    #[test]
    fn a_renewed_effect_keeps_its_beat_and_attacks_its_bearer() {
        let lava = Def { id: 4030, duration: 0.2, interval: 0.5, behavior: 5090, ..Def::default() };
        let mut e = Effects::default();
        let mut hits = Vec::new();
        for f in 0..60 {
            e.apply(&lava, 100.0);
            e.update(1.0 / 30.0, 100.0);
            hits.extend(e.take_behaviors().into_iter().map(|b| (f, b)));
        }
        assert!(hits.iter().all(|h| h.1 == 5090));
        let frames: Vec<i32> = hits.iter().map(|h| h.0).collect();
        assert_eq!(frames.len(), 4, "on contact, then at 0.5, 1.0 and 1.5 s: {frames:?}");
        assert!(frames.windows(2).skip(1).all(|w| (14..=16).contains(&(w[1] - w[0]))), "every 0.5 s: {frames:?}");
        let mut after = 0;
        for f in 0..30 {
            e.update(1.0 / 30.0, 100.0);
            let n = e.take_behaviors().len();
            assert!(n == 0 || f < 6, "only within the last 0.2 s");
            after += n;
        }
        assert!(after <= 1 && !e.has(4030), "out of the lava: {after} more, then none");
    }

    #[test]
    fn cures_buffs_heals_and_refresh() {
        let mut e = Effects::with_resist([10.0; 4]);
        e.apply(&poison(), 100.0);
        assert!(e.afflicted(Status::Poison));
        let cure = Def { id: 103, buildup: [CURE_BELOW * 10.0, 0.0, 0.0, 0.0], ..Def::default() };
        assert_eq!(e.apply(&cure, 100.0).0, Outcome::Cured);
        assert!(!e.afflicted(Status::Poison) && e.ids().is_empty());
        // Permanent attack buff until cleared.
        let buff = Def { id: 2010, duration: f32::INFINITY, atk_rate: 1.5, dmg_cut: 0.8, ..Def::default() };
        assert_eq!(e.apply(&buff, 100.0).0, Outcome::Applied);
        e.update(1e6, 100.0);
        let m = e.mods();
        assert_eq!((m.attack(100.0), m.dmg_cut), (150.0, 0.8));
        assert!(e.clear(2010) && !e.clear(2010) && e.mods() == Mods::default());
        // Regeneration: -10 HP/s for 60 s; re-applying refreshes the duration.
        let regen = Def { id: 570, duration: 60.0, interval: 1.0, hp_point: -10.0, ..Def::default() };
        assert_eq!(e.apply(&regen, 100.0).1.hp, -10.0);
        assert_eq!(e.update(50.0, 100.0).hp, -500.0);
        assert_eq!(e.apply(&regen, 100.0).1, Change::default(), "refresh: no extra tick");
        assert_eq!(e.update(50.0, 100.0).hp, -500.0, "still running after the refresh");
        // A one-shot timed marker (SpEffect 35, re-applied by a looping clip) refreshes without
        // ticking: interval 0 must not spin the update loop.
        let marker = Def { id: 35, duration: 0.1, hp_point: -1.0, ..Def::default() };
        e.apply(&marker, 100.0);
        e.update(0.05, 100.0);
        e.apply(&marker, 100.0);
        assert_eq!(e.update(0.05, 100.0).hp, 0.0);
        assert!(e.has(35));
        e.clear(35);
        // Same category replaces (the mimic: chest 5421 -> awake 5420), and gives the offset.
        let chest = Def { id: 5421, duration: f32::INFINITY, anim_offset: 10000, category: 100, ..Def::default() };
        let awake = Def { id: 5420, duration: f32::INFINITY, category: 100, ..Def::default() };
        e.set_resident(std::slice::from_ref(&chest));
        assert_eq!(e.anim_offset(), 10000);
        e.apply(&awake, 100.0);
        assert!(e.has(5420) && !e.has(5421) && e.anim_offset() == 0);
        e.set_resident(&[]);
        e.clear(5420);
        // Instant full heal is not kept.
        let full = Def { id: 100, hp_rate: -100.0, ..Def::default() };
        assert_eq!(e.apply(&full, 400.0).1.hp, -400.0);
        assert!(!e.has(100));
        e.clear_all();
        assert!(e.ids().is_empty() && e.idle());
    }

    #[test]
    fn resident_effects_stay_through_respawn_and_tick() {
        let mut e = Effects::with_resist([10.0; 4]);
        // Havel's Ring (finite endurance in the row does not matter) and a regen ring.
        let havel = Def { id: 2000, duration: 5.0, weight_rate: 1.5, ..Def::default() };
        let regen = Def { id: 2210, interval: 1.0, hp_point: -2.0, ..Def::default() };
        e.set_resident(&[havel.clone(), regen]);
        e.apply(&poison(), 100.0);
        assert_eq!(e.mods().weight_rate, 1.5);
        assert_eq!(e.update(10.0, 100.0).hp, 10.0 * 4.0 - 10.0 * 2.0, "poison and regen tick");
        assert!(e.has(2000), "resident effects never expire");
        e.clear_all();
        assert_eq!(e.ids(), [2000, 2210]);
        assert_eq!(e.resident_ids(), [2000, 2210]);
        // Re-equipping replaces the set.
        e.set_resident(&[havel]);
        assert_eq!(e.ids(), [2000]);
        e.set_resident(&[]);
        assert!(e.idle() && e.mods() == Mods::default());
    }

    #[test]
    fn ids_of_skips_unused_slots() {
        let mut gp = GameParams::default();
        table(&mut gp, "AtkParam_Npc", &["spEffectId0", "spEffectId1", "spEffectId2"], &[(1, &[5250.0, 0.0, -1.0])]);
        assert_eq!(ids_of(&gp, "AtkParam_Npc", 1, &["spEffectId0", "spEffectId1", "spEffectId2", "missing"]), [5250]);
        assert!(ids_of(&gp, "AtkParam_Npc", 2, &["spEffectId0"]).is_empty());
    }
}
