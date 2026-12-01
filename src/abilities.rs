//! Player ability bar: ranged weapons, grenades and devices. Number keys or
//! clicks select a slot; left-click on the map fires it. Cooldowns count down
//! once per world step; firing while on cooldown queues the shot.

use {crate::{combat::{fire_bullet, throw_grenade},
             engine::prelude::*,
             entities::Gear,
             level::Item,
             path_overlay::{bresenham_path, dda_cells, euclidean_los_point},
             world::{Fx, World}},
     std::collections::HashMap};

const GRENADE_TILES_PER_TURN: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AbilityKind {
  FireGun,
  FireLaser,
  FirePlasma,
  FireScatter,
  FirePulse,
  ThrowGrenade(Item),
  ActivateDevice(Item)
}

impl AbilityKind {
  pub fn is_gun(self) -> bool { matches!(self, Self::FireGun | Self::FireLaser | Self::FirePlasma | Self::FireScatter | Self::FirePulse) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AbilitySlot {
  pub kind: AbilityKind,
  pub name: String,
  pub cooldown: u32,
  pub max_cooldown: u32
}

#[derive(Default)]
pub struct Abilities {
  pub selected: Option<usize>,
  pub cooldowns: HashMap<AbilityKind, u32>,
  /// Shot queued while on cooldown: fires at this tile once ready.
  pub pending: Option<(AbilityKind, (i32, i32))>
}

impl Abilities {
  /// The bar, rebuilt from the player's loadout.
  pub fn slots(&self, w: &World) -> Vec<AbilitySlot> {
    let loadout = &w.pc().loadout;
    let mut out = Vec::new();
    let mut push = |kind: AbilityKind, name: String, max_cooldown| {
      out.push(AbilitySlot { kind, name, cooldown: self.cooldowns.get(&kind).copied().unwrap_or(0), max_cooldown })
    };
    if let Some(wpn) = loadout.weapon().filter(|w| w.is_ranged()) {
      let (kind, name, cd) = if wpn.is_laser() {
        (AbilityKind::FireLaser, "Fire Laser", 4)
      } else if wpn.is_plasma() {
        (AbilityKind::FirePlasma, "Fire Plasma", 5)
      } else if wpn.is_scatter() {
        (AbilityKind::FireScatter, "Fire Scatter", 5)
      } else if wpn.is_pulse() {
        (AbilityKind::FirePulse, "Fire Pulse", 7)
      } else {
        (AbilityKind::FireGun, "Fire Gun", 3)
      };
      push(kind, name.into(), cd);
    }
    for (_, item) in loadout.grenade_slots() {
      push(AbilityKind::ThrowGrenade(item), format!("Throw {}", item.name()), 5);
    }
    for (_, item) in loadout.device_slots() {
      push(AbilityKind::ActivateDevice(item), format!("Use {}", item.name()), 0);
    }
    out
  }

  pub fn toggle(&mut self, i: usize) { self.selected = (self.selected != Some(i)).then_some(i); }

  pub fn selected_kind(&self, w: &World) -> Option<AbilityKind> { self.selected.and_then(|i| self.slots(w).get(i).map(|s| s.kind)) }

  /// Number key / bar click: devices fire at once, others toggle selection.
  pub fn press(&mut self, w: &mut World, i: usize) {
    match self.slots(w).get(i).map(|s| s.kind) {
      Some(AbilityKind::ActivateDevice(item)) => {
        use_device(w, item);
        self.selected = None;
      }
      Some(_) => self.toggle(i),
      None => {}
    }
  }

  /// Click on map tile `(tx, ty)` with a slot selected.
  pub fn click(&mut self, w: &mut World, tile: (i32, i32)) {
    let Some(slot) = self.selected.and_then(|i| self.slots(w).get(i).cloned()) else {
      self.selected = None;
      return;
    };
    if slot.cooldown > 0 {
      self.pending = Some((slot.kind, tile));
      w.clock.spend_turn();
    } else {
      self.fire(w, slot.kind, tile, slot.max_cooldown);
    }
  }

  /// Fire a queued shot whose cooldown has run out.
  pub fn fire_pending(&mut self, w: &mut World) {
    if let Some((kind, tile)) = self.pending
      && self.cooldowns.get(&kind).copied().unwrap_or(0) == 0
    {
      self.pending = None;
      let max = self.slots(w).iter().find(|s| s.kind == kind).map_or(3, |s| s.max_cooldown);
      self.fire(w, kind, tile, max);
    }
  }

  /// Once per world step.
  pub fn tick(&mut self, w: &mut World) {
    self.cooldowns.retain(|_, cd| {
      *cd = cd.saturating_sub(1);
      *cd > 0
    });
    // Turn-based: keep the world moving while a queued shot waits.
    if w.clock.mode == crate::world::TimeMode::TurnBased
      && self.pending.is_some_and(|(k, _)| self.cooldowns.get(&k).copied().unwrap_or(0) > 0)
    {
      w.clock.spend_turn();
    }
  }

  fn fire(&mut self, w: &mut World, kind: AbilityKind, (cx, cy): (i32, i32), max_cd: u32) {
    if let AbilityKind::ActivateDevice(item) = kind {
      use_device(w, item);
      self.selected = None;
      return;
    }
    let (x, y, z) = w.player_at();
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let Some((lx, ly)) = euclidean_los_point(px, py, cx, cy, w.level(z)) else {
      w.log("No LoS to target.");
      return;
    };
    let bonus = w.pc().loadout.weapon_attack_bonus();
    let enemy_on = |w: &World, (ex, ey): (i32, i32)| w.enemy_at(ex, ey, z);
    let first_hit = |w: &World, tx: f32, ty: f32| dda_cells(px, py, tx, ty).into_iter().skip(1).find(|&c| enemy_on(w, c).is_some());
    let hurt = |w: &mut World, (ex, ey): (i32, i32), dmg: i32| -> Option<String> {
      let id = w.enemy_at(ex, ey, z)?;
      let o = w.objects.get_mut(id)?;
      o.creature_mut()?.stats.hp -= dmg;
      Some(o.name.name.to_string())
    };
    let fired = match kind {
      AbilityKind::FireLaser | AbilityKind::FirePulse => {
        let laser = kind == AbilityKind::FireLaser;
        w.fx.push(if laser { Fx::Laser(Vec2::new(px, py), Vec2::new(lx, ly)) } else { Fx::Pulse(Vec2::new(px, py), Vec2::new(lx, ly)) });
        let attack = bonus + 5;
        let hits: Vec<String> = dda_cells(px, py, lx, ly).into_iter().skip(1).filter_map(|c| hurt(w, c, attack)).collect();
        w.log(match (laser, hits.len()) {
          (true, 0) => "Your laser hits nothing.".into(),
          (true, 1) => format!("Laser burns {} for {attack} damage!", hits[0]),
          (true, n) => format!("Laser burns {n} enemies for {attack} damage each!"),
          (false, 0) => "Your pulse blast hits nothing.".into(),
          (false, 1) => format!("Pulse blast devastates {} for {attack} damage!", hits[0]),
          (false, n) => format!("Pulse blast tears through {n} enemies for {attack} damage each!")
        });
        true
      }
      AbilityKind::FireGun => {
        fire_bullet(w, (x, y), Vec2::new(lx, ly), bonus + 5, true, z);
        w.log("You fire your gun!");
        true
      }
      AbilityKind::FirePlasma => {
        let hit = first_hit(w, lx, ly);
        let end = hit.unwrap_or((lx as i32, ly as i32));
        w.fx.push(Fx::Plasma(bresenham_path(x, y, end.0, end.1)));
        let per = bonus + 2;
        match hit.and_then(|h| hurt(w, h, per * 3)) {
          Some(name) => w.log(format!("Plasma burst hits {name} for {} damage! (3\u{00d7}{per})", per * 3)),
          None => w.log("Your plasma burst hits nothing.")
        }
        true
      }
      AbilityKind::FireScatter => {
        let (dx, dy) = (lx - px, ly - py);
        let (angle, range) = (dy.atan2(dx), (dx * dx + dy * dy).sqrt().max(1.0));
        let attack = bonus + 3;
        let (mut paths, mut names, mut total) = (Vec::new(), Vec::<String>::new(), 0);
        for spread in [-0.18f32, -0.09, 0.0, 0.09, 0.18] {
          let a = angle + spread;
          let ray = ((px + a.cos() * range) as i32, (py + a.sin() * range) as i32);
          let (rx, ry) = euclidean_los_point(px, py, ray.0, ray.1, w.level(z)).unwrap_or((px + a.cos() * 2.0, py + a.sin() * 2.0));
          let hit = first_hit(w, rx, ry);
          let end = hit.unwrap_or((rx as i32, ry as i32));
          paths.push(bresenham_path(x, y, end.0, end.1));
          if let Some(name) = hit.and_then(|h| hurt(w, h, attack)) {
            total += attack;
            if !names.contains(&name) {
              names.push(name);
            }
          }
        }
        w.fx.push(Fx::Scatter(paths));
        w.log(if names.is_empty() {
          "Your scatter shot hits nothing.".into()
        } else {
          format!("Scatter shot peppers {} for {total} total damage!", names.join(", "))
        });
        true
      }
      AbilityKind::ThrowGrenade(item) => {
        if w.take_item(item) {
          if !w.inventory.contains_key(&item) {
            w.pc_mut().loadout.remove_grenade_by_item(item);
          }
          throw_grenade(w, (x, y, z), (lx as i32, ly as i32), item, GRENADE_TILES_PER_TURN);
          w.log(format!("You hurl a {}!", item.name()));
          true
        } else {
          w.log(format!("No {} in inventory.", item.name()));
          false
        }
      }
      AbilityKind::ActivateDevice(_) => unreachable!()
    };
    if fired {
      self.cooldowns.insert(kind, max_cd);
      w.clock.spend_turn();
    } else {
      self.selected = None;
    }
  }
}

fn use_device(w: &mut World, item: Item) {
  if !w.take_item(item) {
    w.log(format!("No {} in inventory.", item.name()));
    return;
  }
  let gone = !w.inventory.contains_key(&item);
  let pc = w.pc_mut();
  if gone {
    pc.loadout.retain_gear(|s| s.gear != Gear::Device(item));
  }
  match item {
    Item::StealthDevice => pc.invisible = 20,
    Item::PhaseDevice => pc.phasing = 30,
    _ => {}
  }
  w.log(format!("You activate the {}!", item.name()));
  w.clock.spend_turn();
}
