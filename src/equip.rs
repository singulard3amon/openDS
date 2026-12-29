//! Equipment: what the hero wields and wears, and the stats it yields.
//!
//! Slots follow CharaInitParam (`equip_Wep_Right`, `equip_Wep_Left`, `equip_Helm`,
//! `equip_Armer`, `equip_Gaunt`, `equip_Leg`, `equip_Accessory01/02`), then each hand's second
//! weapon (`equip_Subwep_Right/Left`), which the D-pad swaps into the hand as in DS1. Spare
//! weapons count towards the equip load only. Armour adds
//! EquipParamProtector defences, poise (`saDurability`), status resistances, weight and
//! `residentSpEffectId*`; weapons add weight and `residentSpEffectId*`, the left hand's
//! shield supplies the guard; rings (EquipParamAccessory) add their `refId` SpEffect.
//!
//! Equip load is `(40 + Endurance) x equipWeightChangeRate` of the active SpEffects
//! (Havel's Ring 1.5). The load ratio picks the roll: up to 25% light roll (a00_0700..0703),
//! 50% mid roll (0710..), 100% fat roll (0720..), above that the overloaded flop (0730..) and
//! walking only. Tier clips were identified by their TAE: attack-cancel windows open at 0.80 /
//! 1.10 / 1.60 s and i-frames last 0.30 / 0.40 / 0.63 s.
use crate::combat::{self, Guard};
use crate::gameparam::GameParams;
use crate::inventory::{Item, ItemKind};

pub const SLOT_NAMES: [&str; SLOTS] = ["R Weapon 1", "L Weapon 1", "Head", "Chest", "Hands", "Legs", "Ring 1", "Ring 2", "R Weapon 2", "L Weapon 2"];
/// All slots, and the first `WORN` of them, which the hero wears and holds (the model).
pub const SLOTS: usize = 10;
pub const WORN: usize = 8;
pub const RIGHT: usize = 0;
pub const LEFT: usize = 1;
pub const CHEST: usize = 3;
/// Each hand's second weapon slot.
pub const RIGHT2: usize = 8;
pub const LEFT2: usize = 9;
/// Slot order in the equipment menu: DS1 lists each hand's two weapons together.
pub const MENU_ORDER: [usize; SLOTS] = [0, 8, 1, 9, 2, 3, 4, 5, 6, 7];

/// A cell of DS1's equipment screen (menu.drb I02-00 `button{row}_{col}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cell {
    /// An equipment slot (index into [`Equipment::ids`]).
    Slot(usize),
    /// One of the five usable-item slots.
    Quick(usize),
    Arrow(usize),
    Bolt(usize),
}

/// The equipment screen by rows, as DS1 lays it out: the right hand's two weapons and the
/// five usable items; the left hand's two weapons, two arrow and two bolt slots; head, chest,
/// hands, legs and the two rings. A column index carries over between rows (the cells line
/// up: a usable item above an arrow, a ring above a ring).
pub const GRID: [&[Cell]; 3] = [
    &[Cell::Slot(RIGHT), Cell::Slot(RIGHT2), Cell::Quick(0), Cell::Quick(1), Cell::Quick(2), Cell::Quick(3), Cell::Quick(4)],
    &[Cell::Slot(LEFT), Cell::Slot(LEFT2), Cell::Arrow(0), Cell::Arrow(1), Cell::Bolt(0), Cell::Bolt(1)],
    &[Cell::Slot(2), Cell::Slot(3), Cell::Slot(4), Cell::Slot(5), Cell::Slot(6), Cell::Slot(7)],
];

/// The DS1 name of a cell's slot (menu FMG 1120xx), as shown under the grid.
pub fn cell_name(c: Cell) -> &'static str {
    match c {
        Cell::Slot(RIGHT) | Cell::Slot(RIGHT2) => "Right Hand",
        Cell::Slot(LEFT) | Cell::Slot(LEFT2) => "Left Hand",
        Cell::Slot(2) => "Head",
        Cell::Slot(3) => "Chest",
        Cell::Slot(4) => "Hands",
        Cell::Slot(5) => "Legs",
        Cell::Slot(_) => "Ring",
        Cell::Quick(_) => "Usable Item",
        Cell::Arrow(_) => "Arrow",
        Cell::Bolt(_) => "Bolt",
    }
}
/// The Estus Flask (goods 201), in the first usable-item slot from the start.
pub const ESTUS: i64 = 201;
/// DS1's usable-item slots.
pub const ITEM_SLOTS: usize = 5;
/// Ammunition slots: two arrows, then two bolts ([`Cell::Arrow`], [`Cell::Bolt`]).
pub const AMMO_SLOTS: usize = 4;
/// EquipParamWeapon `weaponCategory` of arrows and of bolts.
pub const ARROW_CATEGORY: i64 = 13;
pub const BOLT_CATEGORY: i64 = 14;
/// CharaInitParam ammunition per ammo slot: (id field, count field).
const INIT_AMMO: [(&str, &str); AMMO_SLOTS] = [("equip_Arrow", "arrowNum"), ("equip_SubArrow", "subArrowNum"), ("equip_Bolt", "boltNum"), ("equip_SubBolt", "subBoltNum")];

/// The ammo slot index of an arrow or bolt cell.
pub fn ammo_index(c: Cell) -> Option<usize> {
    match c {
        Cell::Arrow(k) => Some(k),
        Cell::Bolt(k) => Some(2 + k),
        _ => None,
    }
}

/// EquipParamWeapon `weaponCategory` of weapon `id`.
pub fn weapon_category(gp: &GameParams, id: i64) -> Option<i64> {
    gp.resolve("EquipParamWeapon", id).and_then(|r| gp.int("EquipParamWeapon", r, "weaponCategory"))
}

/// Whether goods `id` can go into a usable-item slot (EquipParamGoods `isEquip`: consumables,
/// soapstones, the Darksign; not keys, materials or spells).
pub fn goods_equippable(gp: &GameParams, id: i64) -> bool {
    gp.resolve("EquipParamGoods", id).and_then(|r| gp.int("EquipParamGoods", r, "isEquip")) == Some(1)
}

/// Whether goods `id` goes into a free usable-item slot when picked up (`isAutoEquip`).
pub fn goods_auto_equip(gp: &GameParams, id: i64) -> bool {
    gp.resolve("EquipParamGoods", id).and_then(|r| gp.int("EquipParamGoods", r, "isAutoEquip")) == Some(1)
}

/// A CharaInitParam row's arrows and bolts with their counts, by ammo slot (-1, 0 when none).
pub fn init_ammo(gp: &GameParams, row: i64) -> [(i64, u32); AMMO_SLOTS] {
    let mut out = [(-1, 0); AMMO_SLOTS];
    if let Some(r) = gp.resolve("CharaInitParam", row) {
        for (o, (id, num)) in out.iter_mut().zip(INIT_AMMO) {
            if let Some(i) = gp.int("CharaInitParam", r, id).filter(|&i| i > 0) {
                *o = (i, gp.int("CharaInitParam", r, num).unwrap_or(1).max(1) as u32);
            }
        }
    }
    out
}

/// Owned arrows (`bolt` false) or bolts for ammo slot `k`, not already in the other slot of
/// the pair.
pub fn ammo_candidates(gp: &GameParams, inv: &[Item], e: &Equipment, k: usize) -> Vec<Item> {
    let cat = if k < 2 { ARROW_CATEGORY } else { BOLT_CATEGORY };
    let other = e.ammo[k ^ 1];
    inv.iter().filter(|it| it.kind == ItemKind::Weapon && it.num > 0 && it.id != other && weapon_category(gp, it.id) == Some(cat)).copied().collect()
}
/// Attunement slots at most: 10 from Attunement 50, one more each from the White Seance Ring
/// and the Darkmoon Seance Ring (fextralife's Attunement page; C05's twelve slot cells).
pub const SPELL_SLOTS: usize = 12;

/// Attunement slots spell `id` takes (Magic `slotLength`: 1, or 2 for the largest).
pub fn slot_cost(gp: &GameParams, id: i64) -> usize {
    gp.resolve("Magic", id).and_then(|r| gp.int("Magic", r, "slotLength")).unwrap_or(1).max(1) as usize
}

/// Slots the worn rings add: their SpEffect's `changeMagicSlot` (the White Seance Ring 114,
/// SpEffect 2040, and the Darkmoon Seance Ring 149, SpEffect 2310: one each).
pub fn ring_slots(gp: &GameParams, e: &Equipment) -> usize {
    (0..SLOTS)
        .filter(|&s| slot_kind(s) == ItemKind::Accessory && e.ids[s] > 0)
        .filter_map(|s| gp.resolve("EquipParamAccessory", e.ids[s]).and_then(|r| gp.int("EquipParamAccessory", r, "refId")))
        .filter_map(|sp| gp.float("SpEffectParam", sp, "changeMagicSlot"))
        .map(|n| n.max(0.0) as usize)
        .sum()
}

/// The spells among `inv` (goods with a Magic row), in the game's order (Magic `sortId`).
pub fn owned_spells(gp: &GameParams, inv: &[Item]) -> Vec<i64> {
    let mut v: Vec<(i64, i64)> = inv
        .iter()
        .filter(|it| it.kind == ItemKind::Goods && it.num > 0)
        .filter_map(|it| gp.resolve("Magic", it.id).map(|r| (gp.int("Magic", r, "sortId").unwrap_or(it.id), it.id)))
        .collect();
    v.sort_unstable();
    v.dedup_by_key(|x| x.1);
    v.into_iter().map(|x| x.1).collect()
}

/// Why a spell can't be attuned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttuneError {
    /// Not a spell (no Magic row).
    NotSpell,
    /// Already in as many slots as there are copies carried.
    Attuned,
    /// Not enough free slots for its `slotLength`.
    NoRoom,
}
/// CharaInitParam's attuned spells (the Sorcerer's Soul Arrow, the Pyromancer's Fireball, the
/// Cleric's Heal).
const INIT_SPELLS: [&str; 7] = ["equip_Spell_01", "equip_Spell_02", "equip_Spell_03", "equip_Spell_04", "equip_Spell_05", "equip_Spell_06", "equip_Spell_07"];

/// A CharaInitParam row's attuned spells (goods ids, -1 empty).
pub fn init_spells(gp: &GameParams, row: i64) -> [i64; SPELL_SLOTS] {
    let mut out = [-1; SPELL_SLOTS];
    if let Some(r) = gp.resolve("CharaInitParam", row) {
        for (o, f) in out.iter_mut().zip(INIT_SPELLS) {
            if let Some(i) = gp.int("CharaInitParam", r, f).filter(|&i| i > 0) {
                *o = i;
            }
        }
    }
    out
}

/// Casts of spell `id` per rest (Magic `maxQuantity`: Fireball 8, Soul Arrow 30, Heal 5).
pub fn spell_casts(gp: &GameParams, id: i64) -> u32 {
    gp.resolve("Magic", id).and_then(|r| gp.int("Magic", r, "maxQuantity")).unwrap_or(0).max(0) as u32
}

/// Whether weapon `w` is a catalyst for spell `id`: Magic `ezStateBehaviorType` 0 sorcery
/// (catalysts, `enableMagic`), 1 miracle (talismans, `enableMiracle`), 2 pyromancy (the
/// Pyromancy Flame, `enableSorcery`).
pub fn casts_with(gp: &GameParams, w: i64, id: i64) -> bool {
    let Some(kind) = gp.resolve("Magic", id).map(|r| gp.int("Magic", r, "ezStateBehaviorType").unwrap_or(0)) else { return false };
    let field = match kind {
        0 => "enableMagic",
        1 => "enableMiracle",
        _ => "enableSorcery",
    };
    gp.resolve("EquipParamWeapon", w).and_then(|r| gp.int("EquipParamWeapon", r, field)) == Some(1)
}

/// CharaInitParam field per slot.
const INIT_FIELDS: [&str; SLOTS] = ["equip_Wep_Right", "equip_Wep_Left", "equip_Helm", "equip_Armer", "equip_Gaunt", "equip_Leg", "equip_Accessory01", "equip_Accessory02", "equip_Subwep_Right", "equip_Subwep_Left"];
/// EquipParamProtector flag per armour slot (2..=5).
const ARMOR_FLAGS: [&str; 4] = ["headEquip", "bodyEquip", "armEquip", "legEquip"];
const RESIDENT: [&str; 3] = ["residentSpEffectId", "residentSpEffectId2", "residentSpEffectId3"];
const WEAPON_RESIDENT: [&str; 3] = ["residentSpEffectId", "residentSpEffectId1", "residentSpEffectId2"];

/// What an empty slot holds: Fists (EquipParamWeapon 900000) and the bare head/body/arms/legs
/// (EquipParamProtector 900000..903000, weight and defence 0); rings are simply absent.
pub const BARE: [i64; SLOTS] = [900000, 900000, 900000, 901000, 902000, 903000, -1, -1, 900000, 900000];

/// Whether `id` in `slot` is the empty state (bare piece, -1, or the 0 older saves hold).
pub fn is_bare(slot: usize, id: i64) -> bool {
    id <= 0 || BARE.get(slot) == Some(&id)
}

/// Equipped item ids per slot ([`BARE`] when empty), the five usable-item slots (goods ids,
/// -1 empty), the one in use (`quick`, a goods id), the arrows and bolts (weapon ids, -1), and
/// the attuned spells (goods ids, -1) with the one in use and the casts left of each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Equipment {
    pub ids: [i64; SLOTS],
    pub items: [i64; ITEM_SLOTS],
    pub quick: i64,
    pub ammo: [i64; AMMO_SLOTS],
    pub spells: [i64; SPELL_SLOTS],
    /// Index into `spells` of the one in the HUD's spell slot.
    pub spell: usize,
    /// Casts left per attuned spell; a rest refills them ([`Equipment::refill_spells`]).
    pub casts: [u32; SPELL_SLOTS],
}

impl Default for Equipment {
    fn default() -> Equipment {
        Equipment { ids: BARE, items: [ESTUS, -1, -1, -1, -1], quick: ESTUS, ammo: [-1; AMMO_SLOTS], spells: [-1; SPELL_SLOTS], spell: 0, casts: [0; SPELL_SLOTS] }
    }
}

/// A CharaInitParam row's equipment as stored: -1 where the row has none (no weapon in that
/// hand, as opposed to [`BARE`]'s Fists). Rows store empty slots as -1 or 0 (the classes'
/// second ring and spare weapons, every gift row slot); no piece has id 0.
pub fn init_ids(gp: &GameParams, class: i64) -> [i64; SLOTS] {
    let mut ids = [-1; SLOTS];
    if let Some(c) = gp.resolve("CharaInitParam", class) {
        for (id, f) in ids.iter_mut().zip(INIT_FIELDS) {
            if let Some(i) = gp.int("CharaInitParam", c, f).filter(|&i| i > 0) {
                *id = i;
            }
        }
    }
    ids
}

/// The pieces a CharaInitParam row holds, by slot.
pub fn init_pieces(gp: &GameParams, row: i64) -> Vec<(usize, Item)> {
    init_ids(gp, row).iter().enumerate().filter(|&(s, &id)| !is_bare(s, id)).map(|(s, &id)| (s, Item { kind: slot_kind(s), id, num: 1 })).collect()
}

/// True when CharaInitParam row `class` makes a female body (`npcPlayerSex` 0), which
/// picks the armour's female icon and model.
pub fn is_female(gp: &GameParams, class: i64) -> bool {
    gp.int("CharaInitParam", class, "npcPlayerSex") == Some(0)
}

/// Item kind a slot holds.
pub fn slot_kind(slot: usize) -> ItemKind {
    match slot {
        0 | 1 | RIGHT2 | LEFT2 => ItemKind::Weapon,
        2..=5 => ItemKind::Protector,
        _ => ItemKind::Accessory,
    }
}

impl Equipment {
    /// A class's (or human NPC's) starting equipment.
    pub fn from_class(gp: &GameParams, class: i64) -> Equipment {
        let mut e = Equipment::default();
        for (id, i) in e.ids.iter_mut().zip(init_ids(gp, class)) {
            if i >= 0 {
                *id = i;
            }
        }
        e.ammo = init_ammo(gp, class).map(|(id, _)| id);
        e.spells = init_spells(gp, class);
        e.refill_spells(gp);
        e
    }

    /// The spell in the HUD's slot: (slot index, goods id), or the first attuned one.
    pub fn current_spell(&self) -> Option<(usize, i64)> {
        let k = if self.spells.get(self.spell).is_some_and(|&s| s > 0) { self.spell } else { self.spells.iter().position(|&s| s > 0)? };
        Some((k, self.spells[k]))
    }

    /// D-pad up: the next attuned spell. False with fewer than two.
    pub fn cycle_spell(&mut self) -> bool {
        let Some((k, _)) = self.current_spell() else { return false };
        let next = (1..SPELL_SLOTS).map(|d| (k + d) % SPELL_SLOTS).find(|&j| self.spells[j] > 0);
        match next {
            Some(j) if j != k => {
                self.spell = j;
                true
            }
            _ => false,
        }
    }

    /// Slots the attuned spells take.
    pub fn slots_used(&self, gp: &GameParams) -> usize {
        self.spells.iter().filter(|&&s| s > 0).map(|&s| slot_cost(gp, s)).sum()
    }

    /// Attunes a copy of spell `id` (full casts) if `slots` leave room for it and fewer than
    /// `copies` are in already (fextralife: spells "can be attuned to multiple slots for more
    /// total charges"; a spell item stacks to 99 and several vendors sell the same one, one
    /// copy each): the entry it took.
    pub fn attune(&mut self, gp: &GameParams, id: i64, slots: usize, copies: u32) -> Result<usize, AttuneError> {
        if gp.resolve("Magic", id).is_none() {
            return Err(AttuneError::NotSpell);
        }
        if self.spells.iter().filter(|&&s| s == id).count() >= copies as usize {
            return Err(AttuneError::Attuned);
        }
        if self.slots_used(gp) + slot_cost(gp, id) > slots {
            return Err(AttuneError::NoRoom);
        }
        let k = self.spells.iter().position(|&s| s <= 0).ok_or(AttuneError::NoRoom)?;
        self.spells[k] = id;
        self.casts[k] = spell_casts(gp, id);
        Ok(k)
    }

    /// Takes every copy of spell `id` out of its slots. False if none was attuned.
    pub fn unattune(&mut self, id: i64) -> bool {
        let mut any = false;
        for k in 0..SPELL_SLOTS {
            if self.spells[k] == id {
                (self.spells[k], self.casts[k], any) = (-1, 0, true);
            }
        }
        any
    }

    /// Fewer slots than the spells take (a Seance ring taken off): the last attuned ones go,
    /// as DS1 warns ("Loss of attunement slots will cause ... to be removed"). The removed ids.
    pub fn fit_spells(&mut self, gp: &GameParams, slots: usize) -> Vec<i64> {
        let mut out = Vec::new();
        while self.slots_used(gp) > slots {
            let Some(k) = self.spells.iter().rposition(|&s| s > 0) else { break };
            out.push(self.spells[k]);
            self.spells[k] = -1;
            self.casts[k] = 0;
        }
        out
    }

    /// Every attuned spell back to its full casts (a rest at a bonfire).
    pub fn refill_spells(&mut self, gp: &GameParams) {
        for (c, &s) in self.casts.iter_mut().zip(&self.spells) {
            *c = if s > 0 { spell_casts(gp, s) } else { 0 };
        }
    }

    /// Whether either hand holds a catalyst for spell `id` (else the HUD dims it).
    pub fn can_cast(&self, gp: &GameParams, id: i64) -> bool {
        [RIGHT, LEFT].iter().any(|&h| casts_with(gp, self.ids[h], id))
    }

    /// Swaps `hand`'s ([`RIGHT`] or [`LEFT`]) weapon with its second slot; an empty second slot
    /// leaves the hand bare (Fists), as in DS1. False when both are the same.
    pub fn swap(&mut self, hand: usize) -> bool {
        let spare = hand + RIGHT2;
        if hand > LEFT || self.ids[hand] == self.ids[spare] {
            return false;
        }
        self.ids.swap(hand, spare);
        true
    }

    /// Puts CharaInitParam row `row`'s pieces ([`init_pieces`]: a gift's ring) into the slots
    /// that are still bare. Returns the pieces that found no bare slot (inventory only).
    pub fn add_init(&mut self, gp: &GameParams, row: i64) -> Vec<Item> {
        let mut left = Vec::new();
        for (s, it) in init_pieces(gp, row) {
            if is_bare(s, self.ids[s]) {
                self.ids[s] = it.id;
            } else {
                left.push(it);
            }
        }
        left
    }

    /// Equipped items (not the bare pieces) as inventory entries.
    pub fn items(&self) -> Vec<Item> {
        self.ids.iter().enumerate().filter(|&(s, &id)| !is_bare(s, id)).map(|(s, &id)| Item { kind: slot_kind(s), id, num: 1 }).collect()
    }
}

/// Whether `item` can go into `slot`: weapons in either hand, armour in its own slot
/// (EquipParamProtector head/body/arm/legEquip), rings in either ring slot.
pub fn fits(gp: &GameParams, slot: usize, item: Item) -> bool {
    if item.kind != slot_kind(slot) || slot >= SLOTS {
        return false;
    }
    let Some(row) = gp.resolve(item.kind.table(), item.id) else { return false };
    match slot {
        2..=5 => gp.int("EquipParamProtector", row, ARMOR_FLAGS[slot - 2]) == Some(1),
        // Arrows and bolts go in their own slots, not in a hand.
        0 | 1 | RIGHT2 | LEFT2 => !matches!(gp.int("EquipParamWeapon", row, "weaponCategory"), Some(ARROW_CATEGORY | BOLT_CATEGORY)),
        _ => true,
    }
}

/// Owned items that can go into `slot`, in inventory order. Copies equipped in other slots
/// are not offered (two of the same ring need two in the inventory).
pub fn candidates(gp: &GameParams, inv: &[Item], e: &Equipment, slot: usize) -> Vec<Item> {
    inv.iter()
        .filter(|it| !is_bare(slot, it.id) && fits(gp, slot, **it))
        .filter(|it| {
            let elsewhere = e.ids.iter().enumerate().filter(|&(s, &id)| s != slot && slot_kind(s) == it.kind && id == it.id).count();
            it.num as usize > elsewhere
        })
        .copied()
        .collect()
}

/// Stats contributed by the equipment.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EquipStats {
    pub def_phys: f32,
    pub def_elem: [f32; 3],
    pub poise: f32,
    pub resist: [f32; 4],
    pub weight: f32,
    pub guard: Option<Guard>,
    /// Always-on SpEffects (armour, weapons, rings).
    pub resident: Vec<i64>,
    /// What a blow on the hero sounds like: his chest armour's EquipParamProtector
    /// `defenseMaterial` (58 leather, 56/57 metal), flesh without one ([`combat::HitSound`]).
    pub material: i64,
}

pub fn stats(gp: &GameParams, e: &Equipment) -> EquipStats {
    let mut s = EquipStats { material: combat::FLESH_MATERIAL, ..EquipStats::default() };
    for (slot, &id) in e.ids.iter().enumerate() {
        if id < 0 {
            continue;
        }
        let kind = slot_kind(slot);
        let t = kind.table();
        let Some(row) = gp.resolve(t, id) else { continue };
        let f = |k: &str| gp.float(t, row, k).unwrap_or(0.0);
        s.weight += f("weight").max(0.0);
        match kind {
            ItemKind::Protector => {
                s.def_phys += f("defensePhysics").max(0.0);
                for (d, k) in s.def_elem.iter_mut().zip(["defenseMagic", "defenseFire", "defenseThunder"]) {
                    *d += f(k).max(0.0);
                }
                s.poise += f("saDurability").max(0.0);
                for (r, k) in s.resist.iter_mut().zip(["resistPoison", "resistDisease", "resistBlood", "resistCurse"]) {
                    *r += f(k).max(0.0);
                }
                s.resident.extend(crate::speffect::ids_of(gp, t, row, &RESIDENT));
                if slot == CHEST {
                    s.material = gp.int(t, row, "defenseMaterial").filter(|&m| m > 0).unwrap_or(combat::FLESH_MATERIAL);
                }
            }
            // A spare weapon only weighs.
            ItemKind::Weapon if slot >= WORN => {}
            ItemKind::Weapon => {
                if slot == LEFT {
                    s.guard = combat::guard_of(gp, id);
                }
                s.resident.extend(crate::speffect::ids_of(gp, t, row, &WEAPON_RESIDENT));
            }
            ItemKind::Accessory => s.resident.extend(crate::speffect::ids_of(gp, t, row, &["refId"])),
            ItemKind::Goods => {}
        }
    }
    s.resident.sort_unstable();
    s.resident.dedup();
    s
}

/// Equip load (40 + Endurance), scaled by the active SpEffects' equipWeightChangeRate.
pub fn equip_load(endurance: i64, rate: f32) -> f32 {
    crate::progress::equip_load(endurance) * rate
}

/// Roll tier for a load ratio: 0 light, 1 mid, 2 fat, 3 overloaded.
pub fn roll_tier(ratio: f32) -> usize {
    match ratio {
        r if r <= 0.25 => 0,
        r if r <= 0.5 => 1,
        r if r <= 1.0 => 2,
        _ => 3,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::gameparam::tests::table;

    pub(crate) fn params() -> GameParams {
        let mut gp = GameParams::default();
        table(
            &mut gp,
            "CharaInitParam",
            &["equip_Wep_Right", "equip_Wep_Left", "equip_Helm", "equip_Armer", "equip_Gaunt", "equip_Leg", "equip_Accessory01", "equip_Accessory02"],
            &[(3000, &[201000.0, 1450000.0, 210000.0, 211000.0, -1.0, -1.0, 100.0, -1.0])],
        );
        table(&mut gp, "EquipParamWeapon", &["weight", "enableGuard", "physGuardCutRate", "residentSpEffectId", "residentSpEffectId1"], &[(201000, &[3.0, 0.0, 0.0, -1.0, -1.0]), (1450000, &[2.0, 1.0, 100.0, -1.0, -1.0])]);
        table(
            &mut gp,
            "EquipParamProtector",
            &["weight", "defensePhysics", "defenseMagic", "defenseFire", "defenseThunder", "saDurability", "resistPoison", "resistBlood", "headEquip", "bodyEquip", "residentSpEffectId", "residentSpEffectId2"],
            &[(210000, &[4.5, 22.0, 12.0, 13.0, 7.0, 6.0, 9.0, 13.0, 1.0, 0.0, -1.0, -1.0]), (211000, &[11.0, 40.0, 20.0, 25.0, 15.0, 16.0, 18.0, 20.0, 0.0, 1.0, 6200.0, -1.0])],
        );
        table(&mut gp, "EquipParamAccessory", &["refId", "weight"], &[(100, &[2000.0, 0.0])]);
        gp
    }

    #[test]
    fn class_equipment_yields_defence_poise_weight_and_residents() {
        let gp = params();
        let e = Equipment::from_class(&gp, 3000);
        assert_eq!(e.ids, [201000, 1450000, 210000, 211000, 902000, 903000, 100, -1, 900000, 900000], "empty slots are bare");
        assert_eq!(e.items().len(), 5, "bare pieces are not items");
        let s = stats(&gp, &e);
        assert_eq!((s.def_phys, s.poise, s.weight), (62.0, 22.0, 20.5));
        assert_eq!(s.def_elem, [32.0, 38.0, 22.0]);
        assert_eq!(s.resist, [27.0, 0.0, 33.0, 0.0]);
        assert_eq!(s.guard.map(|g| g.cut), Some(100.0));
        assert_eq!(s.resident, [2000, 6200], "ring + armour effects");
        assert_eq!(Equipment::from_class(&gp, 1).ids, BARE);
        assert!(Equipment::default().items().is_empty());
        assert!(is_bare(0, 900000) && is_bare(3, 901000) && is_bare(6, -1) && !is_bare(2, 901000) && !is_bare(0, 201000));
        // Upgraded weapons and empty slots.
        let bare = Equipment { ids: [201005, -1, -1, -1, -1, -1, -1, -1, -1, -1], ..Default::default() };
        let s = stats(&gp, &bare);
        assert_eq!((s.weight, s.guard), (3.0, None));
        // A spare shield weighs but does not guard.
        let spare = Equipment { ids: [-1, -1, -1, -1, -1, -1, -1, -1, -1, 1450000], ..Default::default() };
        let s = stats(&gp, &spare);
        assert_eq!((s.weight, s.guard.is_some()), (2.0, false));
    }

    #[test]
    fn the_dpad_swaps_a_hand_with_its_second_weapon() {
        let gp = params();
        let mut e = Equipment::from_class(&gp, 3000);
        // No second right weapon: the hand goes bare, and back.
        assert!(e.swap(RIGHT));
        assert_eq!((e.ids[RIGHT], e.ids[RIGHT2]), (900000, 201000));
        assert!(e.swap(RIGHT));
        assert_eq!((e.ids[RIGHT], e.ids[RIGHT2]), (201000, 900000));
        e.ids[LEFT2] = 1450000;
        assert!(!e.swap(LEFT), "the same shield in both slots: nothing to swap");
        assert!(!e.swap(2), "only hands swap");
        assert!(fits(&gp, RIGHT2, Item { kind: ItemKind::Weapon, id: 201000, num: 1 }) && slot_kind(LEFT2) == ItemKind::Weapon);
        assert_eq!(MENU_ORDER.iter().copied().collect::<std::collections::BTreeSet<_>>().len(), SLOTS, "the menu lists every slot once");
    }

    #[test]
    fn items_fit_only_their_slots() {
        let gp = params();
        let helm = Item { kind: ItemKind::Protector, id: 210000, num: 1 };
        let sword = Item { kind: ItemKind::Weapon, id: 201000, num: 1 };
        let ring = Item { kind: ItemKind::Accessory, id: 100, num: 1 };
        assert!(fits(&gp, 2, helm) && !fits(&gp, 3, helm));
        assert!(fits(&gp, RIGHT, sword) && fits(&gp, LEFT, sword) && !fits(&gp, 2, sword));
        assert!(fits(&gp, 6, ring) && fits(&gp, 7, ring) && !fits(&gp, 0, ring));
        assert!(!fits(&gp, 2, Item { kind: ItemKind::Protector, id: 999, num: 1 }), "unknown item");
        assert!(!fits(&gp, 9, ring));
    }

    #[test]
    fn candidates_are_owned_fitting_and_not_worn_elsewhere() {
        let gp = params();
        let it = |kind, id, num| Item { kind, id, num };
        let inv = [it(ItemKind::Weapon, 201000, 1), it(ItemKind::Protector, 210000, 1), it(ItemKind::Protector, 211000, 1), it(ItemKind::Accessory, 100, 1), it(ItemKind::Goods, 380, 3)];
        let mut e = Equipment::default();
        assert_eq!(candidates(&gp, &inv, &e, 2), [inv[1]]);
        assert_eq!(candidates(&gp, &inv, &e, 3), [inv[2]]);
        assert!(candidates(&gp, &inv, &e, 4).is_empty());
        let bare = [it(ItemKind::Protector, 900000, 1)];
        assert!(candidates(&gp, &bare, &e, 2).is_empty(), "the bare head is not offered");
        e.ids[RIGHT] = 201000;
        e.ids[6] = 100;
        assert_eq!(candidates(&gp, &inv, &e, RIGHT), [inv[0]], "its own slot still offers it");
        assert!(candidates(&gp, &inv, &e, LEFT).is_empty(), "the only sword is in the right hand");
        assert!(candidates(&gp, &inv, &e, 7).is_empty());
        let two = [it(ItemKind::Accessory, 100, 2)];
        assert_eq!(candidates(&gp, &two, &e, 7).len(), 1);
    }

    #[test]
    fn load_ratio_picks_the_roll() {
        assert_eq!(equip_load(12, 1.0), 52.0);
        assert_eq!(equip_load(12, 1.5), 78.0);
        assert_eq!([0.1, 0.25, 0.3, 0.5, 0.75, 1.0, 1.01].map(roll_tier), [0, 0, 1, 1, 2, 2, 3]);
    }

    /// Attune Magic: a spell takes its Magic `slotLength` slots, once per copy carried; no room, no
    /// attunement; a Seance ring's SpEffect `changeMagicSlot` adds a slot, and losing it takes
    /// the last attuned spells out.
    #[test]
    fn spells_fill_attunement_slots_by_their_length() {
        let mut gp = GameParams::default();
        table(&mut gp, "Magic", &["slotLength", "maxQuantity", "sortId"], &[(3000, &[1.0, 30.0, 10.0]), (3010, &[1.0, 20.0, 20.0]), (4500, &[2.0, 1.0, 5.0])]);
        table(&mut gp, "EquipParamAccessory", &["refId", "weight"], &[(114, &[2040.0, 0.0])]);
        table(&mut gp, "SpEffectParam", &["changeMagicSlot"], &[(2040, &[1.0])]);
        assert_eq!((slot_cost(&gp, 3000), slot_cost(&gp, 4500), slot_cost(&gp, 9999)), (1, 2, 1));
        let mut e = Equipment::default();
        assert_eq!(e.attune(&gp, 3000, 2, 1), Ok(0));
        assert_eq!(e.casts[0], 30, "attuned with full casts");
        assert_eq!(e.attune(&gp, 3000, 2, 1), Err(AttuneError::Attuned), "one copy carried, one slot");
        assert_eq!(e.attune(&gp, 4500, 2, 1), Err(AttuneError::NoRoom), "two slots, one free");
        assert_eq!(e.attune(&gp, 1234, 9, 1), Err(AttuneError::NotSpell));
        // Two copies: two slots.
        assert_eq!(e.attune(&gp, 3000, 2, 2), Ok(1));
        assert!(e.unattune(3000) && e.spells[..2] == [-1, -1], "every copy comes out");
        assert_eq!(e.attune(&gp, 3000, 2, 1), Ok(0));
        assert_eq!(e.attune(&gp, 3010, 2, 1), Ok(1));
        assert_eq!(e.slots_used(&gp), 2);
        assert!(e.unattune(3000) && !e.unattune(3000));
        assert_eq!((e.spells[0], e.casts[0]), (-1, 0));
        // The White Seance Ring: one slot more, room for the two-slot spell.
        assert_eq!(ring_slots(&gp, &e), 0);
        e.ids[6] = 114;
        let slots = 2 + ring_slots(&gp, &e);
        assert_eq!(slots, 3);
        assert_eq!(e.attune(&gp, 4500, slots, 1), Ok(0), "the first free entry");
        assert_eq!(e.slots_used(&gp), 3);
        // Off again: the last attuned entry goes.
        e.ids[6] = -1;
        assert_eq!(e.fit_spells(&gp, 2 + ring_slots(&gp, &e)), vec![3010]);
        assert_eq!(&e.spells[..2], &[4500, -1]);
        assert_eq!(e.fit_spells(&gp, 2), Vec::<i64>::new());
        // The spells among the inventory, in Magic sortId order.
        let inv = [Item { kind: ItemKind::Goods, id: 3010, num: 1 }, Item { kind: ItemKind::Goods, id: 380, num: 1 }, Item { kind: ItemKind::Goods, id: 3000, num: 1 }, Item { kind: ItemKind::Goods, id: 4500, num: 1 }];
        assert_eq!(owned_spells(&gp, &inv), vec![4500, 3000, 3010]);
    }
}
