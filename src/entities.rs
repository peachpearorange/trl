//! Entity types and spawnable definitions for the game.

use {crate::{engine::prelude::*, faction::Faction, level::Item, quest},
     std::{borrow::Cow, collections::VecDeque}};

// ============ DIALOGUE ============

#[derive(Debug)]
pub struct DialogueTree {
  pub nodes: &'static [DialogueNode]
}

impl DialogueTree {
  pub fn find(&self, name: &str) -> &DialogueNode {
    self.nodes.iter().find(|n| n.name == name).unwrap_or(&self.nodes[0])
  }

  pub fn visible_choices(
    &self,
    node_name: &str,
    quests: &quest::QuestLog
  ) -> Vec<&DialogueChoice> {
    self.find(node_name).choices.iter().filter(|c| c.condition.check(quests)).collect()
  }
}

#[derive(Debug)]
pub struct DialogueNode {
  pub name: &'static str,
  pub text: &'static str,
  pub choices: &'static [DialogueChoice]
}

#[derive(Debug)]
pub struct DialogueChoice {
  pub text: &'static str,
  pub next: Option<&'static str>,
  pub on_select: &'static [QuestAction],
  pub condition: DialogueCondition
}

#[derive(Debug, Clone, Copy)]
pub enum QuestAction {
  Start(quest::QuestId),
  SetStage(quest::QuestId, quest::StageId),
  GiveItems(&'static [(Item, u32)]),
  TakeItem(Item),
}

#[derive(Debug, Clone, Copy)]
pub enum DialogueCondition {
  Always,
  QuestInactive(quest::QuestId),
  QuestActive(quest::QuestId),
  QuestStageAtLeast(quest::QuestId, quest::StageId),
  QuestCompleted(quest::QuestId)
}

impl DialogueCondition {
  pub fn check(&self, quests: &quest::QuestLog) -> bool {
    match *self {
      DialogueCondition::Always => true,
      DialogueCondition::QuestInactive(id) => quests.stage(id).is_none(),
      DialogueCondition::QuestActive(id) => quests.is_active(id),
      DialogueCondition::QuestStageAtLeast(id, min) => quests.stage_at_least(id, min),
      DialogueCondition::QuestCompleted(id) => quests.is_completed(id)
    }
  }
}

pub const fn dialogue_tree(nodes: &'static [DialogueNode]) -> DialogueTree {
  DialogueTree { nodes }
}

pub const fn node(
  name: &'static str,
  text: &'static str,
  choices: &'static [DialogueChoice]
) -> DialogueNode {
  DialogueNode { name, text, choices }
}

pub const fn go(text: &'static str, next: &'static str) -> DialogueChoice {
  DialogueChoice {
    text,
    next: Some(next),
    on_select: &[],
    condition: DialogueCondition::Always
  }
}

pub const fn end(text: &'static str) -> DialogueChoice {
  DialogueChoice {
    text,
    next: None,
    on_select: &[],
    condition: DialogueCondition::Always
  }
}

// ============ POSITION ============

/// Where an object is. `w` is the world (galaxy location) it belongs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pos {
  /// In the active zone (merged-zone coordinates).
  At { x: i32, y: i32, z: usize, w: i32 },
  /// World not active; coordinates are local to `w`.
  Dormant { x: i32, y: i32, z: usize, w: i32 },
  Nowhere
}

impl Pos {
  pub fn xyzw(x: i32, y: i32, z: usize, w: i32) -> Self { Pos::At { x, y, z, w } }
  /// Tile coordinates when in the active zone.
  pub fn at(&self) -> Option<(i32, i32, usize)> {
    match *self {
      Pos::At { x, y, z, .. } => Some((x, y, z)),
      _ => None
    }
  }
  /// Move to another tile in the same world.
  pub fn move_to(&mut self, x: i32, y: i32, z: usize) {
    let w = match *self {
      Pos::At { w, .. } | Pos::Dormant { w, .. } => w,
      Pos::Nowhere => 0
    };
    *self = Pos::At { x, y, z, w };
  }
}

// ============ GEAR / LOADOUT ============

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gear {
  Weapon(Item),
  Armor(Item),
  Grenade(Item),
  Device(Item),
  Loot(Item),
  InnateGun { damage: i32 },
  InnateGrenadeThrow { min_range: i32 },
  InnateSporeEmit,
  InnateGrab,
  NaturalArmor { dr: i32 }
}

impl Gear {
  pub fn is_weapon(self) -> bool { matches!(self, Gear::Weapon(_)) }
  pub fn is_armor(self) -> bool {
    matches!(self, Gear::Armor(_) | Gear::NaturalArmor { .. })
  }
  pub fn is_grenade(self) -> bool { matches!(self, Gear::Grenade(_)) }
  pub fn is_ability(self) -> bool {
    matches!(
      self,
      Gear::InnateGun { .. }
        | Gear::InnateGrenadeThrow { .. }
        | Gear::InnateSporeEmit
        | Gear::InnateGrab
    )
  }

  pub fn weapon_capacity_bonus(self) -> u32 { 0 }
  pub fn grenade_capacity_bonus(self) -> u32 { 0 }
}

#[derive(Clone, Copy, Debug)]
pub struct GearSlot {
  pub gear: Gear,
  pub count: u32,
  pub cooldown: u32,
  pub timer: u32
}

impl GearSlot {
  pub const fn passive(gear: Gear) -> Self {
    Self { gear, count: 1, cooldown: 0, timer: 0 }
  }
  pub const fn ability(gear: Gear, cooldown: u32) -> Self {
    Self { gear, count: 1, cooldown, timer: 0 }
  }
  pub const fn stacked(gear: Gear, count: u32) -> Self {
    Self { gear, count, cooldown: 0, timer: 0 }
  }
}

#[derive(Clone, Debug, Default)]
pub struct Loadout {
  pub gear: Cow<'static, [GearSlot]>
}
impl Loadout {
  pub fn new(gear: impl Into<Cow<'static, [GearSlot]>>) -> Self {
    Self { gear: gear.into() }
  }
  pub const fn from_gear(gear: &'static [GearSlot]) -> Self {
    Self { gear: Cow::Borrowed(gear) }
  }
  pub fn weapon(&self) -> Option<Item> {
    self.gear.iter().find_map(|s| match s.gear {
      Gear::Weapon(item) => Some(item),
      _ => None
    })
  }
  pub fn weapon_attack_bonus(&self) -> i32 {
    self.weapon().map(|w| w.attack_bonus()).unwrap_or(0)
  }
  pub fn armor_item(&self) -> Option<Item> {
    self.gear.iter().find_map(|s| match s.gear {
      Gear::Armor(item) => Some(item),
      _ => None
    })
  }
  pub fn armor_dr(&self) -> i32 {
    self
      .gear
      .iter()
      .map(|s| match s.gear {
        Gear::Armor(item) => item.defense_bonus(),
        Gear::NaturalArmor { dr } => dr,
        _ => 0
      })
      .sum()
  }

  pub fn grenade_slots(&self) -> Vec<(usize, Item)> {
    self
      .gear
      .iter()
      .enumerate()
      .filter_map(|(i, s)| match s.gear {
        Gear::Grenade(item) => Some((i, item)),
        _ => None
      })
      .collect()
  }

  pub fn grenade_at(&self, idx: usize) -> Option<Item> {
    self.grenade_slots().get(idx).map(|&(_, item)| item)
  }

  pub fn device_slots(&self) -> Vec<(usize, Item)> {
    self
      .gear
      .iter()
      .enumerate()
      .filter_map(|(i, s)| match s.gear {
        Gear::Device(item) => Some((i, item)),
        _ => None
      })
      .collect()
  }

  pub fn gun_mut(&mut self) -> Option<&mut GearSlot> {
    self.gear.to_mut().iter_mut().find(|s| matches!(s.gear, Gear::InnateGun { .. }))
  }

  pub fn grenade_throw_mut(&mut self) -> Option<&mut GearSlot> {
    self
      .gear
      .to_mut()
      .iter_mut()
      .find(|s| matches!(s.gear, Gear::InnateGrenadeThrow { .. }))
  }

  pub fn spore_mut(&mut self) -> Option<&mut GearSlot> {
    self.gear.to_mut().iter_mut().find(|s| matches!(s.gear, Gear::InnateSporeEmit))
  }

  pub fn grab_mut(&mut self) -> Option<&mut GearSlot> {
    self.gear.to_mut().iter_mut().find(|s| matches!(s.gear, Gear::InnateGrab))
  }

  pub fn weapon_count(&self) -> u32 {
    self.gear.iter().filter(|s| s.gear.is_weapon()).count() as u32
  }

  pub fn grenade_count(&self) -> u32 {
    self.gear.iter().filter(|s| s.gear.is_grenade()).map(|s| s.count).sum()
  }

  pub fn max_weapons(&self) -> u32 {
    1 + self.gear.iter().map(|s| s.gear.weapon_capacity_bonus()).sum::<u32>()
  }

  pub fn max_grenades(&self) -> u32 {
    3 + self.gear.iter().map(|s| s.gear.grenade_capacity_bonus()).sum::<u32>()
  }

  pub fn is_valid(&self) -> bool {
    self.weapon_count() <= self.max_weapons()
      && self.grenade_count() <= self.max_grenades()
  }

  pub fn can_add(&self, gear: Gear) -> bool { self.rejection_reason(gear).is_none() }

  pub fn rejection_reason(&self, gear: Gear) -> Option<String> {
    match gear {
      Gear::Weapon(_) if self.weapon_count() >= self.max_weapons() => {
        Some(format!("weapon slot full ({}/{})", self.weapon_count(), self.max_weapons()))
      }
      Gear::Armor(_) if self.armor_item().is_some() => Some("armor slot full".into()),
      Gear::Grenade(_) if self.grenade_count() >= self.max_grenades() => Some(format!(
        "grenade slots full ({}/{})",
        self.grenade_count(),
        self.max_grenades()
      )),
      _ => None
    }
  }

  pub fn equip_weapon(&mut self, item: Item) {
    self.gear.to_mut().push(GearSlot::passive(Gear::Weapon(item)));
  }

  pub fn unequip_weapon(&mut self) -> Option<Item> {
    let w = self.weapon();
    self.gear.to_mut().retain(|s| !s.gear.is_weapon());
    w
  }

  pub fn equip_armor(&mut self, item: Item) {
    self.gear.to_mut().push(GearSlot::passive(Gear::Armor(item)));
  }

  pub fn unequip_armor(&mut self) -> Option<Item> {
    let a = self.armor_item();
    self.gear.to_mut().retain(|s| !matches!(s.gear, Gear::Armor(_)));
    a
  }

  pub fn equip_grenade(&mut self, item: Item) {
    self.gear.to_mut().push(GearSlot::passive(Gear::Grenade(item)));
  }

  pub fn unequip_grenade_at(&mut self, slot_idx: usize) -> Option<Item> {
    let slots: Vec<usize> = self
      .gear
      .iter()
      .enumerate()
      .filter(|(_, s)| s.gear.is_grenade())
      .map(|(i, _)| i)
      .collect();
    slots.get(slot_idx).map(|&real_idx| {
      let gear = self.gear.to_mut();
      let item = match gear[real_idx].gear {
        Gear::Grenade(item) => item,
        _ => unreachable!()
      };
      gear.remove(real_idx);
      item
    })
  }

  pub fn equip_device(&mut self, item: Item) {
    self.gear.to_mut().push(GearSlot::stacked(Gear::Device(item), 1));
  }

  pub fn unequip_device_at(&mut self, slot_idx: usize) -> Option<Item> {
    let slots: Vec<usize> = self
      .gear
      .iter()
      .enumerate()
      .filter(|(_, s)| matches!(s.gear, Gear::Device(_)))
      .map(|(i, _)| i)
      .collect();
    slots.get(slot_idx).map(|&real_idx| {
      let gear = self.gear.to_mut();
      let item = match gear[real_idx].gear {
        Gear::Device(item) => item,
        _ => unreachable!()
      };
      gear.remove(real_idx);
      item
    })
  }

  pub fn remove_grenade_by_item(&mut self, item: Item) {
    if let Some(idx) = self.gear.iter().position(|s| s.gear == Gear::Grenade(item)) {
      self.gear.to_mut().remove(idx);
    }
  }

  pub fn remove_device_by_item(&mut self, item: Item) {
    if let Some(idx) = self.gear.iter().position(|s| s.gear == Gear::Device(item)) {
      self.gear.to_mut().remove(idx);
    }
  }

  pub fn retain_gear(&mut self, keep: impl FnMut(&GearSlot) -> bool) {
    self.gear.to_mut().retain(keep);
  }

  pub fn lootable_items(&self) -> Vec<(Item, u32)> {
    self
      .gear
      .iter()
      .filter_map(|s| match s.gear {
        Gear::Weapon(item)
        | Gear::Armor(item)
        | Gear::Grenade(item)
        | Gear::Device(item)
        | Gear::Loot(item) => Some((item, s.count)),
        _ => None
      })
      .collect()
  }
}

// ============ OBJECT MODEL ============

/// Wall construction material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
  Stone,
  Wood,
  Metal
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreatureKind {
  Alien,
  Rat,
  Robot,
  Human
}

/// Identity and SS13-style flavor text shown on hover.
#[derive(Clone, Debug, Default)]
pub struct Named {
  pub name: Cow<'static, str>,
  pub flavor: Cow<'static, str>
}

impl Named {
  pub const fn s(name: &'static str, flavor: &'static str) -> Self {
    Self { name: Cow::Borrowed(name), flavor: Cow::Borrowed(flavor) }
  }
}

impl From<&'static str> for Named {
  fn from(name: &'static str) -> Self { Self::s(name, "") }
}

impl From<String> for Named {
  fn from(name: String) -> Self { Self { name: Cow::Owned(name), flavor: Cow::Borrowed("") } }
}

/// How an object looks: a tile-sized mask sprite (black → first colour,
/// white → second), a plain sprite, or a character in `color`.
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
  pub ch: char,
  pub color: Color,
  /// Asset path relative to `assets/`.
  pub texture: Option<&'static str>,
  pub palette: Option<(Color, Color)>
}

impl Default for Glyph {
  fn default() -> Self { Glyph::from_char(' ', Color::WHITE) }
}

impl Glyph {
  pub const fn from_char(ch: char, color: Color) -> Self { Self { ch, color, texture: None, palette: None } }
  pub const fn sprite(path: &'static str, ch: char, color: Color) -> Self { Self { ch, color, texture: Some(path), palette: None } }
  pub const fn recolor_sprite(path: &'static str, ch: char, primary: Color, secondary: Color) -> Self {
    Self { ch, color: primary, texture: Some(path), palette: Some((primary, secondary)) }
  }
  /// Colour used for this thing's name in the log.
  pub fn ink(&self) -> Color { self.palette.map_or(self.color, |p| p.0) }
}

#[derive(Clone, Copy, Debug)]
pub struct Stats {
  pub hp: i32,
  pub max_hp: i32,
  pub attack: i32,
  /// Moves per real-time second.
  pub move_speed: f32,
  pub attack_speed: f32
}

/// Sprite animation. `idle` is the standing texture; `idle_frames` alternate
/// with it when stationary, `walk_frames` while moving.
#[derive(Clone, Copy, Debug)]
pub struct WalkAnim {
  pub idle: &'static str,
  pub idle_frames: &'static [&'static str],
  pub walk_frames: &'static [&'static str],
  pub interval: u64,
  pub idle_interval: u64
}

#[derive(Clone, Copy, Debug)]
pub struct Door {
  pub open: bool,
  pub airlock: bool,
  /// Clock time an airlock was opened (it closes itself later).
  pub opened_at: Option<u64>
}

#[derive(Clone, Copy, Debug)]
pub struct Chest {
  pub opened: bool,
  /// Exact contents instead of proc-gen loot.
  pub fixed: Option<&'static [(Item, u32)]>
}

/// Connects decks: (deck, x, y) per floor; `current_z` is this one's deck.
#[derive(Clone, Debug)]
pub struct Elevator {
  pub current_z: usize,
  pub floors: Cow<'static, [(usize, i32, i32)]>
}

/// Lingering area effect that damages whatever shares its tile each tick.
#[derive(Clone, Copy, Debug)]
pub struct DamageCloud {
  pub damage_per_tick: i32,
  pub ticks_remaining: u32,
  pub tick_interval: u32,
  pub tick_timer: u32
}

/// A grenade in flight, moving `tiles_per_turn` per sim step along a line.
#[derive(Clone, Copy, Debug)]
pub struct Grenade {
  pub dir: Vec2,
  pub pos: Vec2,
  pub target: Vec2,
  pub tiles_per_turn: f32,
  pub item: Item
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FollowerState {
  Available,
  Following,
  Dismissed
}

#[derive(Clone, Copy, Debug)]
pub struct Follower {
  pub state: FollowerState,
  /// Tile the NPC returns to when dismissed (set when first materialized).
  pub home: (i32, i32, usize),
  pub move_timer: u32
}

/// Cached path: next steps toward `cached_goal`.
#[derive(Clone, Debug, Default)]
pub struct Path {
  pub steps: VecDeque<(i32, i32)>,
  pub cached_goal: Option<(i32, i32)>
}

/// What drives a creature.
#[derive(Clone, Debug)]
pub enum Mind {
  Player,
  Enemy {
    /// Sim steps since the last attack / move.
    since_attack: u32,
    since_move: u32,
    /// Chance per move of stepping somewhere random instead of toward the player.
    drift: f32
  },
  Npc {
    /// Step to a random neighbour every `interval` sim steps.
    wander: Option<(u32, u32)>,
    dialogue: Option<&'static DialogueTree>,
    follower: Option<Follower>
  }
}

#[derive(Clone, Debug)]
pub struct Creature {
  pub stats: Stats,
  pub loadout: Loadout,
  pub faction: Faction,
  pub race: Option<CreatureKind>,
  pub mind: Mind,
  pub anim: Option<WalkAnim>,
  /// Secondary colour jumps to a random hue every this many sim steps.
  pub polychromatic: Option<u32>,
  /// (grabber, turns left)
  pub grabbed: Option<(Id, u32)>,
  /// Turns left (0 = not).
  pub invisible: u32,
  pub phasing: u32,
  pub path: Path
}

impl Creature {
  pub fn is_enemy(&self) -> bool { matches!(self.mind, Mind::Enemy { .. }) }
  pub fn is_player(&self) -> bool { matches!(self.mind, Mind::Player) }
  pub fn dialogue(&self) -> Option<&'static DialogueTree> {
    match self.mind {
      Mind::Npc { dialogue, .. } => dialogue,
      _ => None
    }
  }
  pub fn follower(&self) -> Option<&Follower> {
    match &self.mind {
      Mind::Npc { follower, .. } => follower.as_ref(),
      _ => None
    }
  }
  pub fn follower_mut(&mut self) -> Option<&mut Follower> {
    match &mut self.mind {
      Mind::Npc { follower, .. } => follower.as_mut(),
      _ => None
    }
  }
}

#[derive(Clone, Debug)]
pub enum Kind {
  /// Furniture, decor, rocks: just a glyph (maybe solid).
  Prop,
  Tree,
  Wall(Material),
  Door(Door),
  Chest(Chest),
  Bed,
  CraftingTable,
  FlightConsole,
  LoadoutConsole,
  Elevator(Elevator),
  /// An item lying on the ground; walking over it picks it up.
  Item(Item),
  Cloud(DamageCloud),
  Grenade(Grenade),
  Creature(Box<Creature>),
  /// A dead creature shrinking away.
  Corpse
}

/// Render-only state, owned by the view code.
#[derive(Clone, Debug, Default)]
pub struct Visual {
  pub ready: bool,
  /// Interpolated tile position shown this frame.
  pub display: Vec2,
  pub prev: Vec2,
  pub last_pos: Vec2,
  pub move_start: Option<u64>,
  /// FOV fade, 0 (hidden) to 1.
  pub fade: f32,
  /// Bump-attack nudge: direction and start frame.
  pub lunge: Option<(Vec2, u64)>,
  /// Frames of white damage flash left.
  pub flash: u32,
  pub prev_hp: i32,
  /// Loot arc: from tile, start frame.
  pub drop: Option<(Vec2, u64)>,
  /// Death shrink start frame.
  pub shrink_start: Option<u64>
}

/// Index into [`Objects`] (generation-checked).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Id {
  pub index: u32,
  pub generation: u32
}

#[derive(Clone, Debug)]
pub struct Object {
  pub pos: Pos,
  pub name: Named,
  pub glyph: Glyph,
  /// Blocks movement.
  pub solid: bool,
  /// Blocks line of sight.
  pub opaque: bool,
  /// Shown on the navigation compass.
  pub compass: bool,
  pub light: Option<u32>,
  pub kind: Kind,
  pub vis: Visual
}

/// Generational arena of objects.
#[derive(Clone, Default)]
pub struct Objects {
  slots: Vec<(u32, Option<Object>)>,
  free: Vec<u32>
}

impl Objects {
  pub fn insert(&mut self, o: Object) -> Id {
    if let Some(i) = self.free.pop() {
      let slot = &mut self.slots[i as usize];
      slot.1 = Some(o);
      Id { index: i, generation: slot.0 }
    } else {
      self.slots.push((0, Some(o)));
      Id { index: self.slots.len() as u32 - 1, generation: 0 }
    }
  }
  pub fn remove(&mut self, id: Id) -> Option<Object> {
    let slot = self.slots.get_mut(id.index as usize)?;
    if slot.0 != id.generation || slot.1.is_none() {
      return None;
    }
    slot.0 += 1;
    self.free.push(id.index);
    slot.1.take()
  }
  pub fn get(&self, id: Id) -> Option<&Object> {
    self.slots.get(id.index as usize).filter(|s| s.0 == id.generation).and_then(|s| s.1.as_ref())
  }
  pub fn get_mut(&mut self, id: Id) -> Option<&mut Object> {
    self.slots.get_mut(id.index as usize).filter(|s| s.0 == id.generation).and_then(|s| s.1.as_mut())
  }
  pub fn contains(&self, id: Id) -> bool { self.get(id).is_some() }
  pub fn iter(&self) -> impl Iterator<Item = (Id, &Object)> {
    self.slots.iter().enumerate().filter_map(|(i, (g, o))| o.as_ref().map(|o| (Id { index: i as u32, generation: *g }, o)))
  }
  pub fn iter_mut(&mut self) -> impl Iterator<Item = (Id, &mut Object)> {
    self.slots.iter_mut().enumerate().filter_map(|(i, (g, o))| o.as_mut().map(|o| (Id { index: i as u32, generation: *g }, o)))
  }
  pub fn ids(&self) -> Vec<Id> { self.iter().map(|(id, _)| id).collect() }
}

impl Object {
  pub fn new(name: Named, glyph: Glyph, kind: Kind) -> Self {
    Object { pos: Pos::Nowhere, name, glyph, solid: false, opaque: false, compass: false, light: None, kind, vis: Visual::default() }
  }

  pub fn creature(&self) -> Option<&Creature> {
    match &self.kind {
      Kind::Creature(c) => Some(c),
      _ => None
    }
  }
  pub fn creature_mut(&mut self) -> Option<&mut Creature> {
    match &mut self.kind {
      Kind::Creature(c) => Some(c),
      _ => None
    }
  }
  pub fn at(&self) -> Option<(i32, i32, usize)> { self.pos.at() }

  /// Something the player can use with Space / bumping.
  pub fn interactive(&self) -> bool {
    match &self.kind {
      Kind::Tree | Kind::Door(_) | Kind::Elevator(_) | Kind::FlightConsole | Kind::LoadoutConsole | Kind::CraftingTable | Kind::Bed => true,
      Kind::Chest(c) => !c.opened,
      Kind::Creature(c) => c.dialogue().is_some() || c.follower().is_some(),
      _ => false
    }
  }

  // ---- builders ----

  pub fn at_pos(mut self, x: i32, y: i32, z: usize, w: i32) -> Self {
    self.pos = Pos::xyzw(x, y, z, w);
    self
  }
  pub fn named(mut self, n: Named) -> Self {
    self.name = n;
    self
  }
  pub fn glyph(mut self, g: Glyph) -> Self {
    self.glyph = g;
    self
  }
  pub fn solid(mut self, s: bool) -> Self {
    self.solid = s;
    self
  }
  pub fn opaque(mut self) -> Self {
    self.opaque = true;
    self
  }
  pub fn compass(mut self) -> Self {
    self.compass = true;
    self
  }
  pub fn light(mut self, radius: u32) -> Self {
    self.light = Some(radius);
    self
  }
  pub fn elevator(mut self, e: Elevator) -> Self {
    self.kind = Kind::Elevator(e);
    self
  }
  fn with_creature(mut self, f: impl FnOnce(&mut Creature)) -> Self {
    if let Some(c) = self.creature_mut() {
      f(c);
    }
    self
  }
  pub fn stats(self, s: Stats) -> Self { self.with_creature(|c| c.stats = s) }
  pub fn gear(self, l: Loadout) -> Self { self.with_creature(|c| c.loadout = l) }
  pub fn race(self, r: CreatureKind) -> Self { self.with_creature(|c| c.race = Some(r)) }
  pub fn anim(self, a: WalkAnim) -> Self { self.with_creature(|c| c.anim = Some(a)) }
  pub fn polychromatic(self, interval: u32) -> Self { self.with_creature(|c| c.polychromatic = Some(interval)) }
  pub fn drift(self, d: f32) -> Self {
    self.with_creature(|c| {
      if let Mind::Enemy { drift, .. } = &mut c.mind {
        *drift = d;
      }
    })
  }
  pub fn dialogue(self, tree: &'static DialogueTree) -> Self {
    self.with_creature(|c| {
      if let Mind::Npc { dialogue, .. } = &mut c.mind {
        *dialogue = Some(tree);
      }
    })
  }

  // ---- bases ----

  fn creature_base(mind: Mind, faction: Faction) -> Self {
    let c = Creature {
      stats: Stats { hp: 10, max_hp: 10, attack: 1, move_speed: 3.0, attack_speed: 1.0 },
      loadout: Loadout::default(),
      faction,
      race: None,
      mind,
      anim: None,
      polychromatic: None,
      grabbed: None,
      invisible: 0,
      phasing: 0,
      path: Path::default()
    };
    Object::new(Named::default(), Glyph::default(), Kind::Creature(Box::new(c)))
  }

  pub fn enemy_base() -> Self {
    Self::creature_base(Mind::Enemy { since_attack: 0, since_move: 0, drift: 0.0 }, Faction::Hostile).solid(true)
  }

  pub fn npc_base() -> Self {
    Self::creature_base(Mind::Npc { wander: Some((0, 8)), dialogue: None, follower: None }, Faction::Neutral)
  }

  pub fn player() -> Self { Self::creature_base(Mind::Player, Faction::Player).solid(true) }

  pub fn structure() -> Self { Object::new(Named::default(), Glyph::default(), Kind::Prop).solid(true) }
  pub fn structure_passable() -> Self { Object::new(Named::default(), Glyph::default(), Kind::Prop) }

  fn prop(solid: bool, path: &'static str, ch: char, p: Color, s: Color, name: &'static str, flavor: &'static str) -> Self {
    Object::new(Named::s(name, flavor), Glyph::recolor_sprite(path, ch, p, s), Kind::Prop).solid(solid)
  }

  fn enemy(race: CreatureKind, name: Named, stats: Stats, glyph: Glyph, gear: Vec<GearSlot>) -> Self {
    Self::enemy_base().race(race).named(name).stats(stats).glyph(glyph).gear(Loadout::new(gear))
  }
}

// ============ BLUEPRINTS ============

const DOOR_CLOSED_PRI: Color = Color::srgb(0.34, 0.37, 0.41);
const DOOR_CLOSED_SEC: Color = Color::srgb(0.52, 0.55, 0.58);
const DOOR_OPEN_PRI: Color = Color::srgb(0.48, 0.55, 0.58);
const DOOR_OPEN_SEC: Color = Color::srgb(0.72, 0.78, 0.82);
pub const AIRLOCK_PRI: Color = Color::srgb(0.58, 0.61, 0.64);
pub const AIRLOCK_SEC: Color = Color::srgb(0.52, 0.55, 0.58);

pub fn door_glyph(open: bool, airlock: bool) -> Glyph {
  match (airlock, open) {
    (true, true) => Glyph::recolor_sprite("textures/space_qud/airlock open.png", '/', AIRLOCK_PRI, AIRLOCK_SEC),
    (true, false) => Glyph::recolor_sprite("textures/space_qud/airlock closed.png", '+', AIRLOCK_PRI, AIRLOCK_SEC),
    (false, true) => Glyph::recolor_sprite("textures/space_qud/door open (2).png", '/', DOOR_OPEN_PRI, DOOR_OPEN_SEC),
    (false, false) => Glyph::recolor_sprite("textures/space_qud/door closed (1).png", '+', DOOR_CLOSED_PRI, DOOR_CLOSED_SEC)
  }
}

fn walk(idle: &'static str, frame2: &'static [&'static str]) -> WalkAnim {
  WalkAnim { idle, idle_frames: frame2, walk_frames: frame2, interval: 20, idle_interval: 20 }
}

macro_rules! rgb {
  ($r:expr, $g:expr, $b:expr) => {
    Color::srgb($r, $g, $b)
  };
}

fn stats(hp: i32, attack: i32, move_speed: f32, attack_speed: f32) -> Stats { Stats { hp, max_hp: hp, attack, move_speed, attack_speed } }

impl Object {
  // ---- enemies ----

  pub fn rat_soldier() -> Self {
    Self::enemy(
      CreatureKind::Rat,
      Named::s("Rat Soldier", "A wiry rat-person clutching a crude spear. Smells like wet fur and old iron."),
      stats(10, 3, 2.1, 1.0),
      Glyph::recolor_sprite("textures/space_qud/gunman .png", 'r', rgb!(0.72, 0.48, 0.28), rgb!(0.95, 0.78, 0.55)),
      vec![GearSlot::passive(Gear::Weapon(Item::CombatSpear)), GearSlot::stacked(Gear::Loot(Item::GoldCoin), 2)]
    )
  }

  pub fn armored_rat_soldier() -> Self {
    Self::enemy(
      CreatureKind::Rat,
      Named::s("Armored Rat Soldier", "A rat-person in battered leather armor, gripping a crude spear. The hide smells worse than the iron."),
      stats(10, 3, 1.9, 1.0),
      Glyph::recolor_sprite("textures/space_qud/mogussy.png", 'r', rgb!(0.55, 0.42, 0.28), rgb!(0.82, 0.68, 0.45)),
      vec![
        GearSlot::passive(Gear::Weapon(Item::CombatSpear)),
        GearSlot::passive(Gear::NaturalArmor { dr: 1 }),
        GearSlot::stacked(Gear::Loot(Item::GoldCoin), 3)
      ]
    )
  }

  pub fn robot() -> Self {
    Self::enemy(
      CreatureKind::Robot,
      Named::s("Robot", "A damaged security robot. Its threat-response routines are still very much active."),
      stats(15, 4, 2.0, 0.8),
      Glyph::recolor_sprite("textures/space_qud/robo.png", 'R', rgb!(0.28, 0.52, 0.58), rgb!(0.55, 0.82, 0.88)),
      vec![GearSlot::stacked(Gear::Loot(Item::GoldCoin), 4)]
    )
  }

  pub fn wack_robot() -> Self {
    Self::enemy(
      CreatureKind::Robot,
      Named::s("Salvage Bot", "A repurposed salvage drone running corrupted directives. Approaches everything as scrap."),
      stats(8, 3, 2.3, 1.2),
      Glyph::recolor_sprite("textures/space_qud/wack robo.png", 'R', rgb!(0.62, 0.38, 0.18), rgb!(0.88, 0.68, 0.32)),
      vec![GearSlot::stacked(Gear::Loot(Item::GoldCoin), 2)]
    )
  }

  pub fn alien_runner() -> Self {
    Self::enemy(
      CreatureKind::Alien,
      Named::s("Xel-Naran Hunter", "A fast-moving predator native to Xel-Nara IV. Moves in bursts. Closes distance before you can react."),
      stats(5, 3, 12.0, 1.5),
      Glyph::recolor_sprite("textures/space_qud/alien1.png", 'x', rgb!(0.18, 0.72, 0.22), rgb!(0.92, 0.82, 0.18)),
      vec![GearSlot::stacked(Gear::Device(Item::StealthDevice), 1), GearSlot::stacked(Gear::Loot(Item::GoldCoin), 1)]
    )
    .drift(0.3)
    .anim(walk("textures/space_qud/alien1.png", &["textures/space_qud/alien1 frame 2.png"]))
  }

  pub fn lava_crab() -> Self {
    Self::enemy(
      CreatureKind::Alien,
      Named::s(
        "Scorch Crawler",
        "A heat-adapted crustacean from Pyros Maw. Its shell has fused with volcanic rock over generations. Barely slowed by flame."
      ),
      stats(14, 5, 4.0, 0.9),
      Glyph::recolor_sprite("textures/space_qud/crab alien.png", 'c', rgb!(0.85, 0.25, 0.05), rgb!(1.0, 0.55, 0.0)),
      vec![
        GearSlot::ability(Gear::InnateGrab, 8),
        GearSlot::passive(Gear::NaturalArmor { dr: 3 }),
        GearSlot::stacked(Gear::Loot(Item::GoldCoin), 3)
      ]
    )
    .drift(0.05)
  }

  pub fn mantis_alien() -> Self {
    Self::enemy(
      CreatureKind::Alien,
      Named::s(
        "Crystal Mantis",
        "A translucent predator that haunts crystal caves, nearly invisible until it strikes. Razor forelegs. Extremely fast."
      ),
      stats(6, 5, 10.0, 2.0),
      Glyph::recolor_sprite("textures/space_qud/mantis alien.png", 'M', rgb!(0.65, 0.90, 0.95), rgb!(0.20, 0.55, 0.70)),
      vec![GearSlot::stacked(Gear::Device(Item::StealthDevice), 1), GearSlot::stacked(Gear::Loot(Item::GoldCoin), 2)]
    )
    .drift(0.5)
    .anim(walk("textures/space_qud/mantis alien.png", &["textures/space_qud/mantis alien frame 2.png"]))
  }

  pub fn crab_alien() -> Self {
    Self::enemy(
      CreatureKind::Alien,
      Named::s(
        "Xel-Naran Crawler",
        "A broad-shelled crustacean that lurks in alien undergrowth. Its claws can crush bone. Slow but armored."
      ),
      stats(10, 4, 3.5, 0.8),
      Glyph::recolor_sprite("textures/space_qud/crab alien.png", 'c', rgb!(0.55, 0.18, 0.72), rgb!(0.92, 0.72, 0.18)),
      vec![
        GearSlot::ability(Gear::InnateGrab, 8),
        GearSlot::passive(Gear::NaturalArmor { dr: 1 }),
        GearSlot::stacked(Gear::Loot(Item::GoldCoin), 2)
      ]
    )
    .drift(0.1)
  }

  pub fn mushroom_creature() -> Self {
    Self::enemy(
      CreatureKind::Alien,
      Named::s("Mycelid", "An ambulatory fungal mass. Moves with unsettling purpose. Its gills swell with spores."),
      stats(6, 2, 2.0, 0.6),
      Glyph::recolor_sprite("textures/space_qud/mushroom.png", 'm', rgb!(0.42, 0.28, 0.18), rgb!(0.82, 0.72, 0.55)),
      vec![GearSlot::ability(Gear::InnateSporeEmit, 40), GearSlot::stacked(Gear::Loot(Item::GoldCoin), 1)]
    )
  }

  pub fn grenade_thrower() -> Self {
    Self::enemy(
      CreatureKind::Human,
      Named::s("Grenadier", "A wiry soldier bristling with grenades. Keeps its distance."),
      stats(8, 2, 2.0, 0.8),
      Glyph::recolor_sprite("textures/space_qud/gunman .png", 'g', rgb!(0.22, 0.48, 0.22), rgb!(0.60, 0.78, 0.42)),
      vec![GearSlot::ability(Gear::InnateGrenadeThrow { min_range: 3 }, 25), GearSlot::stacked(Gear::Loot(Item::GoldCoin), 3)]
    )
  }

  pub fn gunman() -> Self {
    Self::enemy(
      CreatureKind::Human,
      Named::s("Gunman", "A sharp-eyed mercenary with a revolver. Shoots first."),
      stats(8, 3, 2.0, 1.0),
      Glyph::recolor_sprite("textures/space_qud/gunman .png", 'g', rgb!(0.42, 0.52, 0.68), rgb!(0.72, 0.82, 0.92)),
      vec![GearSlot::ability(Gear::InnateGun { damage: 4 }, 15), GearSlot::stacked(Gear::Loot(Item::GoldCoin), 4)]
    )
  }

  pub fn robot_dog() -> Self {
    Self::enemy(
      CreatureKind::Robot,
      Named::s("Guard Dog", "A battered patrol drone on four legs. Its mounted gun tracks movement."),
      stats(10, 2, 3.0, 1.0),
      Glyph::recolor_sprite("textures/space_qud/robot dog with gun.png", 'd', rgb!(0.42, 0.44, 0.48), rgb!(0.85, 0.75, 0.15)),
      vec![GearSlot::ability(Gear::InnateGun { damage: 3 }, 12), GearSlot::stacked(Gear::Loot(Item::GoldCoin), 3)]
    )
  }

  pub fn turret() -> Self {
    Self::enemy(
      CreatureKind::Robot,
      Named::s("Turret", "A ceiling-mounted autoturret. It can't move, but its tracking is relentless."),
      stats(12, 1, 0.0, 1.0),
      Glyph::recolor_sprite("textures/space_qud/turret1.png", 't', rgb!(0.5, 0.5, 0.5), rgb!(0.8, 0.2, 0.2)),
      vec![GearSlot::ability(Gear::InnateGun { damage: 5 }, 10)]
    )
  }

  pub fn polychromatic_sheep() -> Self {
    Self::npc_base()
      .race(CreatureKind::Alien)
      .named(Named::s(
        "Polychromatic Sheep",
        "Its wool blazes with impossible color, shifting through the spectrum like oil on water. What you see is not what it is."
      ))
      .stats(stats(7, 2, 1.5, 1.0))
      .glyph(Glyph::recolor_sprite("textures/space_qud/sheep.png", 's', rgb!(0.90, 0.82, 0.72), rgb!(1.0, 0.0, 0.0)))
      .polychromatic(12)
      .gear(Loadout::new(vec![GearSlot::stacked(Gear::Loot(Item::GoldCoin), 1)]))
  }

  // ---- clouds ----

  fn cloud(p: Color, s: Color, name: &'static str, flavor: &'static str, damage_per_tick: i32, ticks: u32, interval: u32) -> Self {
    Object::new(
      Named::s(name, flavor),
      Glyph::recolor_sprite("textures/space_qud/checkerboard pattern.png", '*', p, s),
      Kind::Cloud(DamageCloud { damage_per_tick, ticks_remaining: ticks, tick_interval: interval, tick_timer: 0 })
    )
  }
  pub fn spore_cloud() -> Self {
    Self::cloud(rgb!(0.30, 0.72, 0.22), rgb!(0.18, 0.48, 0.12), "Spore Cloud", "A drifting cloud of toxic fungal spores.", 1, 4, 5)
  }
  pub fn explosion_cloud() -> Self {
    Self::cloud(rgb!(0.95, 0.55, 0.10), rgb!(0.72, 0.22, 0.06), "Explosion", "Roiling flame and shrapnel.", 3, 2, 2)
  }
  pub fn frost_cloud() -> Self {
    Self::cloud(rgb!(0.55, 0.85, 1.0), rgb!(0.25, 0.55, 0.85), "Frost Burst", "A shattering wave of crystallized air.", 2, 3, 2)
  }
  pub fn lightning_cloud() -> Self {
    Self::cloud(rgb!(1.0, 0.92, 0.4), rgb!(0.9, 0.7, 0.1), "Lightning Strike", "Arcing bolts that leave the air tasting of copper.", 5, 1, 1)
  }
  pub fn void_cloud() -> Self {
    Self::cloud(rgb!(0.6, 0.2, 0.9), rgb!(0.3, 0.05, 0.5), "Void Tear", "A bruise in space that pulls at everything nearby.", 2, 4, 2)
  }

  // ---- structures and furniture ----

  pub fn space_cat() -> Self {
    Self::prop(false, "textures/space_qud/space cat.png", 'c', rgb!(0.92, 0.82, 0.62), rgb!(0.52, 0.36, 0.26), "Space cat", "Judges your piloting from a warm bulkhead. Offers no corrections.")
  }
  pub fn boulder() -> Self {
    Self::prop(true, "textures/space_qud/rock.png", 'o', rgb!(0.32, 0.30, 0.28), rgb!(0.58, 0.55, 0.50), "Boulder", "A massive rock. Immovable.")
  }
  pub fn thruster() -> Self {
    Self::prop(true, "textures/space_qud/thruster.png", '>', rgb!(0.72, 0.38, 0.08), rgb!(0.75, 0.75, 0.72), "Thruster", "A directional thruster assembly. Keeps the ship moving.")
  }
  pub fn laser_sword() -> Self {
    Self::prop(false, "textures/space_qud/laser sword.png", '/', rgb!(0.18, 0.08, 0.52), rgb!(0.42, 0.82, 0.98), "Laser Sword", "An energy blade, dormant. Still hums faintly.")
  }
  pub fn table() -> Self {
    Self::prop(true, "textures/space_qud/table.png", 't', rgb!(0.48, 0.34, 0.18), rgb!(0.72, 0.58, 0.36), "Table", "A sturdy table.")
  }
  pub fn chair() -> Self {
    Self::prop(false, "textures/space_qud/chair (1).png", 'h', rgb!(0.60, 0.62, 0.65), rgb!(0.72, 0.18, 0.14), "Chair", "A chair. Something to sit on.")
  }
  pub fn locker() -> Self {
    Self::prop(true, "textures/space_qud/locker (2).png", 'l', rgb!(0.32, 0.38, 0.42), rgb!(0.62, 0.68, 0.72), "Locker", "A metal locker. Whatever was inside is long gone.")
  }
  pub fn crate_obj() -> Self {
    Self::prop(true, "textures/space_qud/crate.png", 'c', rgb!(0.42, 0.32, 0.18), rgb!(0.72, 0.60, 0.38), "Crate", "A battered storage crate. Probably empty.")
  }
  pub fn door() -> Self {
    Object::new(Named::s("Door", "Press Space to open."), door_glyph(false, false), Kind::Door(Door { open: false, airlock: false, opened_at: None }))
      .solid(true)
      .opaque()
  }
  pub fn airlock_door() -> Self {
    Object::new(Named::s("Door", "Press Space to open."), door_glyph(false, true), Kind::Door(Door { open: false, airlock: true, opened_at: None }))
      .solid(true)
      .opaque()
  }
  pub fn flight_console() -> Self {
    let o = Self::prop(true, "textures/space_qud/computer .png", 'C', rgb!(0.18, 0.34, 0.52), rgb!(0.32, 0.88, 0.45), "Flight Console", "Navigation computer. Plot a course to a destination.");
    Object { kind: Kind::FlightConsole, ..o }
  }
  pub fn loadout_console() -> Self {
    let o = Self::prop(true, "textures/space_qud/locker (1).png", 'Q', rgb!(0.25, 0.38, 0.52), rgb!(0.55, 0.75, 0.88), "Loadout Console", "Manage your equipped weapon and armor from your collected gear.");
    Object { kind: Kind::LoadoutConsole, ..o }
  }
  pub fn loot_chest() -> Self {
    let o = Self::prop(true, "textures/space_qud/crate.png", '&', rgb!(0.72, 0.52, 0.28), rgb!(0.42, 0.32, 0.22), "Chest", "Someone stashed supplies here.");
    Object { kind: Kind::Chest(Chest { opened: false, fixed: None }), ..o }
  }
  pub fn bed() -> Self {
    let o = Self::prop(true, "textures/space_qud/bed.png", 'b', rgb!(0.52, 0.38, 0.22), rgb!(0.88, 0.84, 0.72), "Bed", "A place to sleep. Looks like it hasn't been used in a while.");
    Object { kind: Kind::Bed, ..o }.compass()
  }
  pub fn crafting_table() -> Self {
    let o = Self::prop(true, "textures/space_qud/crafting table.png", 'C', rgb!(0.38, 0.42, 0.48), rgb!(0.62, 0.62, 0.62), "Crafting Table", "A workbench for assembling equipment from salvaged parts.");
    Object { kind: Kind::CraftingTable, ..o }
  }
  pub fn supply_cache(contents: &'static [(Item, u32)]) -> Self {
    let o = Self::prop(true, "textures/space_qud/crate.png", 'S', rgb!(0.28, 0.42, 0.52), rgb!(0.52, 0.75, 0.88), "Supply Cache", "A sealed cache. Whoever left this behind had plans they didn't finish.");
    Object { kind: Kind::Chest(Chest { opened: false, fixed: Some(contents) }), ..o }
  }
  pub fn mushroom(primary: Color, secondary: Color, name: &'static str) -> Self {
    Self::prop(false, "textures/space_qud/mushroom.png", 'm', primary, secondary, name, "A large fungal growth rooted in the alien soil.")
  }
  pub fn torch(radius: u32) -> Self { Object::new(Named::default(), Glyph::default(), Kind::Prop).light(radius) }
  pub fn wall(material: Material) -> Self { Object::new(Named::default(), Glyph::default(), Kind::Wall(material)).solid(true) }

  pub fn tree() -> Self {
    let o = Self::prop(false, "textures/space_qud/tree.png", 'T', rgb!(0.14, 0.42, 0.16), rgb!(0.38, 0.62, 0.24), "Tree", "A sturdy tree. Could be chopped for wood.");
    Object { kind: Kind::Tree, ..o }.opaque()
  }
  pub fn tree2() -> Self { Self::tree().glyph(Glyph::recolor_sprite("textures/space_qud/tree2.png", 'T', rgb!(0.14, 0.42, 0.16), rgb!(0.38, 0.62, 0.24))) }
  pub fn random_tree() -> Self { if rand::random::<bool>() { Self::tree() } else { Self::tree2() } }

  pub fn ground_item(item: Item) -> Self {
    let (p, s) = item.loot_colors();
    Object::new(Named::from(item.name()), Glyph::recolor_sprite(item.loot_texture(), '*', p, s), Kind::Item(item))
  }

  // ---- elevators and stairs ----

  fn stairs(down: bool, p: Color, s: Color, name: &'static str, flavor: &'static str, current_z: usize, floors: Vec<(usize, i32, i32)>) -> Self {
    let (path, ch) = if down { ("textures/space_qud/stairs.png", '>') } else { ("textures/space_qud/stairs up.png", '<') };
    Self::prop(false, path, ch, p, s, name, flavor).elevator(Elevator { current_z, floors: Cow::Owned(floors) }).compass()
  }

  pub fn elevator_obj(current_z: usize, floors: Vec<(usize, i32, i32)>) -> Self {
    Self::prop(true, "textures/space_qud/elevator.png", 'E', rgb!(0.42, 0.46, 0.50), rgb!(1.0, 0.85, 0.10), "Elevator", "Vertical transport. Choose a deck.")
      .elevator(Elevator { current_z, floors: Cow::Owned(floors) })
      .compass()
  }
  pub fn cave_entrance(surface_x: i32, surface_y: i32, cave_x: i32, cave_y: i32) -> Self {
    let floors = vec![(0, surface_x, surface_y), (1, cave_x, cave_y)];
    Self::stairs(true, rgb!(0.35, 0.32, 0.28), rgb!(0.55, 0.50, 0.40), "Cave Entrance", "A dark opening leads underground.", 0, floors)
  }
  pub fn cave_exit(surface_x: i32, surface_y: i32, cave_x: i32, cave_y: i32) -> Self {
    let floors = vec![(0, surface_x, surface_y), (1, cave_x, cave_y)];
    Self::stairs(false, rgb!(0.55, 0.50, 0.40), rgb!(0.35, 0.32, 0.28), "Cave Exit", "Daylight filters in from above.", 1, floors)
  }
  /// Stairway from cave level `z` down to `z + 1` (landing at `below_x/y`).
  pub fn passage_down(z: usize, x: i32, y: i32, below_x: i32, below_y: i32) -> Self {
    let floors = vec![(z, x, y), (z + 1, below_x, below_y)];
    Self::stairs(true, rgb!(0.28, 0.25, 0.22), rgb!(0.48, 0.42, 0.34), "Descending Passage", "A narrow shaft winds down into deeper dark.", z, floors)
  }
  /// Counterpart of [`Self::passage_down`], placed on level `z + 1`.
  pub fn passage_up(z: usize, x: i32, y: i32, below_x: i32, below_y: i32) -> Self {
    let floors = vec![(z, x, y), (z + 1, below_x, below_y)];
    Self::stairs(false, rgb!(0.48, 0.42, 0.34), rgb!(0.28, 0.25, 0.22), "Ascending Passage", "Cooler air drifts down from the level above.", z + 1, floors)
  }

  // ---- NPCs ----

  pub fn defined_npc(named: Named, stats: Stats, loadout: Loadout, glyph: Glyph, dialogue: &'static DialogueTree) -> Self {
    Self::npc_base().named(named).stats(stats).gear(loadout).glyph(glyph).dialogue(dialogue)
  }

  /// A recruitable companion (home is set where it first appears).
  pub fn as_follower(obj: Self) -> Self {
    obj.with_creature(|c| {
      if let Mind::Npc { follower, .. } = &mut c.mind {
        *follower = Some(Follower { state: FollowerState::Available, home: (0, 0, 0), move_timer: 0 });
      }
    })
  }
}

pub const fn npc_person_glyph(ch: char, primary: Color, secondary: Color) -> Glyph {
  Glyph::recolor_sprite("textures/space_qud/person (2).png", ch, primary, secondary)
}

pub const fn npc_robo_glyph(ch: char, primary: Color, secondary: Color) -> Glyph {
  Glyph::recolor_sprite("textures/space_qud/robo (1).png", ch, primary, secondary)
}
