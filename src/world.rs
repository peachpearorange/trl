//! The simulated world: every object, the active tile zone, the galaxy and
//! the bookkeeping the rules need (clock, FOV, tile index, log, quests).
//! Game rules live in `sim.rs`, `actions.rs` and `abilities.rs`; this file
//! holds the data and the helpers they share.

use {crate::{active_zone::ActiveZone,
             combat::FlowField,
             engine::prelude::*,
             entities::{Creature, Id, Kind, Loadout, Mind, Named, Object, Objects, Pos},
             galaxy::{Galaxy, LocationId},
             level::{FovGrid, Item, Level, compute_fov},
             locations, prefabs, quest, ship},
     std::collections::{HashMap, HashSet}};

pub const FOV_RADIUS: i32 = 18;
/// Clock ticks an airlock stays open.
pub const AIRLOCK_OPEN_TICKS: u64 = 100;
pub const QUEST_LOG_COLOR: Color = Color::srgb(0.95, 0.88, 0.25);
pub const PLAYER_PRIMARY: Color = Color::srgb(0.72, 0.72, 0.72);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TimeMode {
  RealTime,
  TurnBased
}

pub struct Clock {
  /// Sim time: +1 per spent turn, and per tick in real time.
  pub time: u64,
  pub mode: TimeMode,
  /// Turn-based: world steps owed for turns the player spent.
  pub pending: u32
}

impl Clock {
  pub fn spend_turn(&mut self) {
    self.time += 1;
    if self.mode == TimeMode::TurnBased {
      self.pending += 1;
    }
  }
}

/// One run of log text; `None` colour = default.
#[derive(Clone, PartialEq, Debug)]
pub struct LogSpan {
  pub text: String,
  pub color: Option<Color>
}

impl LogSpan {
  pub fn plain(text: impl Into<String>) -> Self { Self { text: text.into(), color: None } }
  pub fn colored(text: impl Into<String>, color: Color) -> Self { Self { text: text.into(), color: Some(color) } }
}

pub type LogLine = Vec<LogSpan>;

/// World ids currently in the active zone and their merged-zone offsets.
#[derive(Clone, Copy, Debug, Default)]
pub struct ActiveWorlds {
  pub ship_w: i32,
  pub dest_w: Option<i32>
}

impl ActiveWorlds {
  pub fn offset_for(&self, w: i32, zone: &ActiveZone) -> Option<(i32, i32)> {
    if w == self.ship_w {
      Some(zone.ship_origin)
    } else if Some(w) == self.dest_w {
      zone.dest_origin
    } else {
      None
    }
  }
}

/// Visual events the rules produce for the view (particles and projectiles).
#[derive(Clone, Debug)]
pub enum Fx {
  Explosion((i32, i32)),
  /// Tile-space endpoints (cell centres at +0.5).
  Laser(Vec2, Vec2),
  Pulse(Vec2, Vec2),
  Plasma(Vec<(i32, i32)>),
  Scatter(Vec<Vec<(i32, i32)>>),
  /// A bullet's visual should head toward `to` (tile space); `done` = impact there.
  Bullet { id: u64, to: Vec2, done: bool }
}

/// A projectile advanced once per sim step.
#[derive(Clone, Debug)]
pub struct Bullet {
  pub id: u64,
  pub dir: Vec2,
  pub pos: Vec2,
  pub target: Vec2,
  pub tiles_per_turn: f32,
  pub damage: i32,
  pub is_player: bool,
  pub z: usize
}

/// Snapshot taken when sleeping in a bed; restored on death.
#[derive(Clone)]
pub struct SaveData {
  pub docked_at: Option<LocationId>,
  pub pos: (i32, i32, usize),
  pub inventory: HashMap<Item, u32>,
  pub loadout: Loadout
}

pub struct World {
  pub objects: Objects,
  pub player: Id,
  pub inventory: HashMap<Item, u32>,
  pub galaxy: Galaxy,
  pub ship: ship::Ship,
  pub zone: ActiveZone,
  pub worlds: ActiveWorlds,
  pub fov: FovGrid,
  /// Objects per tile in the active zone; rebuilt by [`World::reindex`].
  pub index: HashMap<(i32, i32, usize), Vec<Id>>,
  pub flow: FlowField,
  pub quests: quest::QuestLog,
  pub log: Vec<LogLine>,
  pub clock: Clock,
  pub bullets: Vec<Bullet>,
  next_bullet: u64,
  pub fx: Vec<Fx>,
  pub bed_save: Option<SaveData>,
  /// Render frame counter (for animation start times).
  pub frame: u64,
  /// Bumped whenever the active zone is replaced.
  pub zone_gen: u32
}

impl World {
  pub fn new(galaxy: Galaxy, ship: ship::Ship, zone: ActiveZone, worlds: ActiveWorlds) -> Self {
    let mut quests = quest::QuestLog::default();
    for q in [quest::ALIEN_HUNT, quest::CLANKER_FIELD_TEST, quest::BRUME_PREDATOR] {
      quests.register(q);
    }
    let mut w = World {
      objects: Objects::default(),
      player: Id::default(),
      inventory: HashMap::new(),
      galaxy,
      ship,
      zone,
      worlds,
      fov: FovGrid::new(),
      index: HashMap::new(),
      flow: FlowField::default(),
      quests,
      log: Vec::new(),
      clock: Clock { time: 0, mode: TimeMode::TurnBased, pending: 0 },
      bullets: Vec::new(),
      next_bullet: 0,
      fx: Vec::new(),
      bed_save: None,
      frame: 0,
      zone_gen: 0
    };
    w.materialize();
    let (dox, doy) = w.zone.dest_origin.unwrap_or(w.zone.ship_origin);
    let (sx, sy) = locations::starter_planet::surface_prefab().find_char('@').expect("starter planet needs a player spawn (@)");
    let (px, py) = (dox + sx, doy + sy);
    let player = Object::player()
      .named(Named::s("Drifter", "You. A newcomer waking on the Origin World."))
      .stats(crate::entities::Stats { hp: 20, max_hp: 20, attack: 5, move_speed: 3.0, attack_speed: 1.0 })
      .gear({
        let mut l = Loadout::default();
        l.equip_device(Item::PhaseDevice);
        l
      })
      .glyph(crate::entities::Glyph::recolor_sprite(
        "textures/space_qud/tough guy 1.png",
        '@',
        PLAYER_PRIMARY,
        Color::srgb(0.35, 0.55, 0.72)
      ))
      .anim(crate::entities::WalkAnim {
        idle: "textures/space_qud/tough guy 1.png",
        idle_frames: &["textures/space_qud/tough guy frame 2.png"],
        walk_frames: &["textures/space_qud/tough guy walk frame 1.png", "textures/space_qud/tough guy walk frame 2.png"],
        interval: 8,
        idle_interval: 30
      })
      .at_pos(px, py, 0, w.worlds.ship_w);
    w.player = w.objects.insert(player);
    w.inventory.insert(Item::PhaseDevice, 3);
    w.bed_save = Some(SaveData { docked_at: w.ship.docked_at, pos: (px, py, 0), inventory: HashMap::new(), loadout: Loadout::default() });
    w.clock.spend_turn();
    w.reindex();
    w.update_fov();
    w
  }

  // ---- player ----

  pub fn player(&self) -> &Object { self.objects.get(self.player).expect("player exists") }
  pub fn player_mut(&mut self) -> &mut Object { self.objects.get_mut(self.player).expect("player exists") }
  pub fn pc(&self) -> &Creature { self.player().creature().expect("player is a creature") }
  pub fn pc_mut(&mut self) -> &mut Creature { self.player_mut().creature_mut().expect("player is a creature") }
  pub fn player_at(&self) -> (i32, i32, usize) { self.player().at().expect("player is in the active zone") }
  pub fn level(&self, z: usize) -> &Level { self.zone.level(z) }

  pub fn add_item(&mut self, item: Item, n: u32) { *self.inventory.entry(item).or_insert(0) += n; }
  /// Remove one; returns false if there was none.
  pub fn take_item(&mut self, item: Item) -> bool {
    match self.inventory.get_mut(&item) {
      Some(n) if *n > 0 => {
        *n -= 1;
        if *n == 0 {
          self.inventory.remove(&item);
        }
        true
      }
      _ => false
    }
  }

  // ---- objects ----

  pub fn spawn(&mut self, o: Object) -> Id {
    let id = self.objects.insert(o);
    if let Some((x, y, z)) = self.objects.get(id).and_then(|o| o.at()) {
      self.index.entry((x, y, z)).or_default().push(id);
    }
    id
  }

  pub fn despawn(&mut self, id: Id) { self.objects.remove(id); }

  pub fn reindex(&mut self) {
    self.index.clear();
    for (id, o) in self.objects.iter() {
      if let Some(k) = o.at() {
        self.index.entry(k).or_default().push(id);
      }
    }
  }

  /// Objects on a tile (as of the last reindex), still alive.
  pub fn at_tile(&self, x: i32, y: i32, z: usize) -> Vec<Id> {
    self.index.get(&(x, y, z)).map_or(Vec::new(), |v| v.iter().copied().filter(|&id| self.objects.contains(id)).collect())
  }

  pub fn find_at(&self, x: i32, y: i32, z: usize, f: impl Fn(&Object) -> bool) -> Option<Id> {
    self.index.get(&(x, y, z))?.iter().copied().find(|&id| self.objects.get(id).is_some_and(&f))
  }

  /// Wall/floor or a solid object.
  pub fn blocked(&self, x: i32, y: i32, z: usize) -> bool {
    !self.level(z).walkable(x, y) || self.find_at(x, y, z, |o| o.solid).is_some()
  }

  pub fn enemy_at(&self, x: i32, y: i32, z: usize) -> Option<Id> {
    self.find_at(x, y, z, |o| o.creature().is_some_and(|c| c.is_enemy()))
  }

  pub fn items_at(&self, x: i32, y: i32, z: usize) -> Vec<(Id, Item)> {
    self
      .index
      .get(&(x, y, z))
      .into_iter()
      .flatten()
      .filter_map(|&id| match self.objects.get(id)?.kind {
        Kind::Item(item) => Some((id, item)),
        _ => None
      })
      .collect()
  }

  /// Pick up every item on a tile.
  pub fn pick_up_at(&mut self, x: i32, y: i32, z: usize) {
    for (id, item) in self.items_at(x, y, z) {
      self.despawn(id);
      self.add_item(item, 1);
      if item == Item::ResonanceLens && self.quests.stage(quest::BRUME_WIZARD.id) == Some(10) {
        self.quests.set_stage(quest::BRUME_WIZARD.id, 20);
        self.log_spans(vec![LogSpan::colored("[Resonance Lens found — return to Veradis]", QUEST_LOG_COLOR)]);
      }
    }
  }

  /// Drop items around a tile with a little arc animation.
  pub fn scatter_items(&mut self, x: i32, y: i32, z: usize, items: impl IntoIterator<Item = Item>) {
    let items: Vec<Item> = items.into_iter().collect();
    let tiles = scatter_tiles(x, y, self.level(z), items.len());
    let w = self.worlds_w_at(x, y);
    for (item, &(tx, ty)) in items.into_iter().zip(&tiles) {
      let mut o = Object::ground_item(item).at_pos(tx, ty, z, w);
      o.vis.drop = Some((Vec2::new(x as f32, y as f32), self.frame));
      self.spawn(o);
    }
  }

  /// World id of whatever owns this merged-zone tile (destination if docked and inside it).
  fn worlds_w_at(&self, x: i32, y: i32) -> i32 {
    if let (Some((dx, dy)), Some((dw, dh, _)), Some(w)) = (self.zone.dest_origin, self.zone.dest_dims, self.worlds.dest_w)
      && x >= dx
      && y >= dy
      && x < dx + dw as i32
      && y < dy + dh as i32
    {
      return w;
    }
    self.worlds.ship_w
  }

  /// Spawn a transient object (cloud, grenade) owned by whichever world holds the tile.
  pub fn spawn_at(&mut self, o: Object, x: i32, y: i32, z: usize) -> Id {
    let w = self.worlds_w_at(x, y);
    self.spawn(o.at_pos(x, y, z, w))
  }

  pub fn new_bullet_id(&mut self) -> u64 {
    self.next_bullet += 1;
    self.next_bullet
  }

  // ---- log ----

  pub fn log(&mut self, s: impl Into<String>) { self.log_spans(vec![LogSpan::plain(s)]); }

  pub fn log_spans(&mut self, line: LogLine) {
    if self.log.len() >= 100 {
      self.log.remove(0);
    }
    self.log.push(line);
  }

  pub fn quest_log(&mut self, s: impl Into<String>) { self.log_spans(vec![LogSpan::colored(s, QUEST_LOG_COLOR)]); }

  // ---- visibility ----

  pub fn update_fov(&mut self) {
    let (x, y, z) = self.player_at();
    let blockers: HashSet<(i32, i32)> = self
      .objects
      .iter()
      .filter(|(_, o)| o.opaque)
      .filter_map(|(_, o)| o.at().filter(|p| p.2 == z).map(|p| (p.0, p.1)))
      .collect();
    compute_fov(&mut self.fov, self.zone.level(z), x, y, FOV_RADIUS, |tx, ty| blockers.contains(&(tx, ty)));
  }

  pub fn visible(&self, x: i32, y: i32) -> bool { x >= 0 && y >= 0 && self.fov.is_visible(x as usize, y as usize) }

  // ---- zones ----

  /// Spawn the objects of any active location that hasn't been visited yet.
  fn materialize(&mut self) {
    let (sox, soy) = self.zone.ship_origin;
    let ship_prefab = prefabs::Prefab::starting_ship();
    let footprint = ship_prefab.occupied_positions(sox, soy);
    let none = HashSet::new();
    let mut new: Vec<Object> = Vec::new();
    if let Some(ship_loc) = self.galaxy.get_mut(self.ship.location_id)
      && !ship_loc.materialized
    {
      ship_loc.materialized = true;
      new.extend(ship_prefab.objects(sox, soy, 0, self.worlds.ship_w, &none));
    }
    if let Some(dest_id) = self.ship.docked_at
      && let Some((dox, doy)) = self.zone.dest_origin
      && let Some(w) = self.worlds.dest_w
      && let Some(dest) = self.galaxy.get_mut(dest_id)
      && !dest.materialized
    {
      dest.materialized = true;
      let spawns = std::mem::take(&mut dest.spawn_objects);
      use locations::*;
      let prefab = match dest_id {
        id if id == starter_planet::ID => Some(starter_planet::surface_prefab()),
        id if id == mushroom_planet::ID => Some(mushroom_planet::mushroom_prefab()),
        id if id == gamma_station::ID => Some(gamma_station::station_prefab()),
        id if id == meridian_station::ID => Some(meridian_station::station_prefab()),
        _ => None
      };
      if let Some(p) = prefab {
        new.extend(p.objects(dox, doy, 0, w, &footprint));
      }
      if dest_id == meridian_station::ID {
        for &(lx, ly) in meridian_station::NPC_COORDS {
          let obj = match (lx, ly) {
            (23, 3) => meridian_station::dock1(),
            (23, 10) => meridian_station::aiden3(),
            (6, 14) => meridian_station::wren9(),
            (41, 14) => meridian_station::forge(),
            _ => continue
          };
          if !footprint.contains(&(dox + lx, doy + ly)) {
            new.push(obj.at_pos(dox + lx, doy + ly, 0, w));
          }
        }
      }
      for (lx, ly, lz, mut obj) in spawns {
        let (x, y) = (dox + lx, doy + ly);
        if footprint.contains(&(x, y)) {
          continue;
        }
        if let Kind::Elevator(e) = &mut obj.kind {
          for (_, ex, ey) in e.floors.to_mut() {
            *ex += dox;
            *ey += doy;
          }
        }
        new.push(obj.at_pos(x, y, lz, w));
      }
    }
    for mut o in new {
      if let (Some((x, y, z)), Some(c)) = (o.at(), o.creature_mut())
        && let Mind::Npc { follower: Some(f), .. } = &mut c.mind
      {
        f.home = (x, y, z);
      }
      self.objects.insert(o);
    }
  }

  /// Fly the ship to `dest`, re-projecting every object for the new zone.
  /// `player_pos` overrides where the player lands (death respawn).
  pub fn navigate(&mut self, dest: LocationId, player_pos: Option<(i32, i32, usize)>) {
    if self.ship.docked_at == Some(dest) {
      self.log("Astrogation: already holding position at that chart solution.");
      return;
    }
    let Some(new_zone) = crate::docking::dock(&mut self.galaxy, &mut self.ship, dest) else {
      self.log("Astrogation: cannot plot a dock for that destination.");
      return;
    };
    let old_zone = std::mem::replace(&mut self.zone, new_zone);
    let old_active = self.worlds;
    self.worlds = ActiveWorlds { ship_w: old_active.ship_w, dest_w: self.galaxy.get(dest).map(|l| l.w) };
    let (px, py, _) = self.player_at();
    let (osx, osy) = old_zone.ship_origin;
    let rel = ((px - osx).clamp(0, ship::SHIP_WIDTH as i32 - 1), (py - osy).clamp(0, ship::SHIP_HEIGHT as i32 - 1));
    self.fov = FovGrid::new();
    self.zone_gen += 1;
    let (zone, active) = (&self.zone, self.worlds);
    for (_, o) in self.objects.iter_mut() {
      let (new_pos, shift) = match o.pos {
        Pos::At { x, y, z, w } => match (old_active.offset_for(w, &old_zone), active.offset_for(w, zone)) {
          (Some((ox, oy)), Some((nx, ny))) => (Pos::At { x: x - ox + nx, y: y - oy + ny, z, w }, Some((nx - ox, ny - oy))),
          (Some((ox, oy)), None) => (Pos::Dormant { x: x - ox, y: y - oy, z, w }, Some((-ox, -oy))),
          (None, _) => (Pos::Dormant { x, y, z, w }, None)
        },
        Pos::Dormant { x, y, z, w } => match active.offset_for(w, zone) {
          Some((nx, ny)) => (Pos::At { x: x + nx, y: y + ny, z, w }, Some((nx, ny))),
          None => (o.pos, None)
        },
        Pos::Nowhere => continue
      };
      o.pos = new_pos;
      o.vis.ready = false;
      if let Some(c) = o.creature_mut() {
        c.path = Default::default();
        if let (Some((dx, dy)), Some(f)) = (shift, c.follower_mut()) {
          f.home.0 += dx;
          f.home.1 += dy;
        }
      }
    }
    self.materialize();
    let (sox, soy) = self.zone.ship_origin;
    let (lx, ly, lz) = player_pos.unwrap_or((sox + rel.0, soy + rel.1, 0));
    let ship_w = self.worlds.ship_w;
    self.player_mut().pos = Pos::xyzw(lx, ly, lz, ship_w);
    self.clock.spend_turn();
    self.reindex();
    self.update_fov();
    let name = self.galaxy.get(dest).map_or("destination", |l| l.name);
    self.log(format!("Astrogation: docked - {name} sector."));
  }

  /// Sleep: remember where to wake up.
  pub fn save_at_bed(&mut self) {
    let (x, y, z) = self.player_at();
    self.bed_save = Some(SaveData {
      docked_at: self.ship.docked_at,
      pos: (x, y, z),
      inventory: self.inventory.clone(),
      loadout: self.pc().loadout.clone()
    });
    self.log("You rest and save your progress.");
  }

  /// Dead player wakes at the last bed.
  pub fn check_player_death(&mut self) {
    if self.pc().stats.hp > 0 {
      return;
    }
    let Some(save) = self.bed_save.clone() else { return };
    self.inventory = save.inventory.clone();
    let pc = self.pc_mut();
    pc.stats.hp = pc.stats.max_hp;
    pc.loadout = save.loadout.clone();
    if self.ship.docked_at != save.docked_at
      && let Some(dest) = save.docked_at
    {
      self.navigate(dest, Some(save.pos));
    } else {
      self.player_mut().pos.move_to(save.pos.0, save.pos.1, save.pos.2);
    }
    self.log("You wake up in bed, shaken but alive.");
  }
}

/// Up to `count` distinct walkable tiles around (and including) a point, shuffled.
pub fn scatter_tiles(ex: i32, ey: i32, level: &Level, count: usize) -> Vec<(i32, i32)> {
  use rand::seq::SliceRandom;
  let mut c = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1), (0, 0)].map(|(dx, dy)| (ex + dx, ey + dy));
  c.shuffle(&mut rand::thread_rng());
  c.into_iter().filter(|&(x, y)| level.walkable(x, y) && level.get(x, y).is_some()).take(count).collect()
}
