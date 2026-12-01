//! World rules that run once per sim step: enemy and NPC AI, projectiles,
//! clouds, status effects, deaths. Entry point: [`world_step`].

use {crate::{engine::prelude::*,
             entities::{Follower, FollowerState, Gear, Grenade, Id, Kind, Mind, Object},
             level::{Item, Level},
             path_overlay::{dda_cells, euclidean_los_point},
             quest,
             world::{Bullet, Fx, LogSpan, QUEST_LOG_COLOR, TimeMode, World}},
     rand::{Rng, seq::SliceRandom},
     std::{cmp::Reverse,
           collections::{BinaryHeap, HashMap, HashSet, VecDeque}}};

pub const SIM_STEPS_PER_SEC: f32 = 60.0 / crate::RENDER_FRAMES_PER_SIM_STEP as f32;
pub const BULLET_TILES_PER_TURN: f32 = 8.0;

pub fn resolve_damage(attack: i32, dr: i32) -> i32 { (attack - dr).max(0) }

/// Sim steps between actions at `speed` actions per real-time second.
fn interval(speed: f32) -> u32 { (SIM_STEPS_PER_SEC / speed).round().max(1.0) as u32 }

const NEIGHBORS: [(i32, i32); 8] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)];

fn chebyshev(a: (i32, i32), b: (i32, i32)) -> i32 { (a.0 - b.0).abs().max((a.1 - b.1).abs()) }

// ---------------------------------------------------------------------------
// Pathfinding
// ---------------------------------------------------------------------------

const FLOW_RADIUS: i32 = 26;
const FLOW_SIDE: i32 = FLOW_RADIUS * 2 + 1;

fn flow_idx(origin: (i32, i32), x: i32, y: i32) -> Option<usize> {
  let (lx, ly) = (x - origin.0 + FLOW_RADIUS, y - origin.1 + FLOW_RADIUS);
  (0..FLOW_SIDE).contains(&lx).then_some(())?;
  (0..FLOW_SIDE).contains(&ly).then(|| (ly * FLOW_SIDE + lx) as usize)
}

/// BFS from the player: each reachable tile points one step closer to them.
#[derive(Default)]
pub struct FlowField {
  origin: (i32, i32),
  field: Vec<Option<(i32, i32)>>,
  computed_for: Option<(i32, i32, usize)>
}

impl FlowField {
  pub fn next_step(&self, x: i32, y: i32) -> Option<(i32, i32)> { flow_idx(self.origin, x, y).and_then(|i| self.field[i]) }

  fn update(&mut self, x: i32, y: i32, z: usize, level: &Level) {
    if self.computed_for == Some((x, y, z)) {
      return;
    }
    let origin = (x, y);
    let mut field = vec![None; (FLOW_SIDE * FLOW_SIDE) as usize];
    let mut queue = VecDeque::from([origin]);
    field[flow_idx(origin, x, y).unwrap()] = Some(origin);
    while let Some((cx, cy)) = queue.pop_front() {
      for (dx, dy) in NEIGHBORS {
        let (nx, ny) = (cx + dx, cy + dy);
        if let Some(i) = flow_idx(origin, nx, ny)
          && field[i].is_none()
          && level.walkable(nx, ny)
          && (dx == 0 || dy == 0 || level.walkable(cx + dx, cy) || level.walkable(cx, cy + dy))
        {
          field[i] = Some((cx, cy));
          queue.push_back((nx, ny));
        }
      }
    }
    *self = FlowField { origin, field, computed_for: Some((x, y, z)) };
  }
}

/// A* on one level over static walkability; steps exclude start, include goal.
fn astar(start: (i32, i32), goal: (i32, i32), level: &Level) -> VecDeque<(i32, i32)> {
  if start == goal {
    return VecDeque::new();
  }
  let mut open = BinaryHeap::from([Reverse((chebyshev(start, goal), 0, start.0, start.1))]);
  let mut came_from: HashMap<(i32, i32), (i32, i32)> = HashMap::new();
  let mut g_score = HashMap::from([(start, 0)]);
  while let Some(Reverse((_, g, x, y))) = open.pop() {
    if (x, y) == goal {
      let mut path = VecDeque::new();
      let mut cur = goal;
      while cur != start {
        path.push_front(cur);
        cur = came_from[&cur];
      }
      return path;
    }
    if g_score.get(&(x, y)).copied().unwrap_or(i32::MAX) < g {
      continue;
    }
    for (dx, dy) in NEIGHBORS {
      let (nx, ny) = (x + dx, y + dy);
      if (!level.walkable(nx, ny) && (nx, ny) != goal) || (dx != 0 && dy != 0 && !level.walkable(x + dx, y) && !level.walkable(x, y + dy)) {
        continue;
      }
      if g + 1 < g_score.get(&(nx, ny)).copied().unwrap_or(i32::MAX) {
        g_score.insert((nx, ny), g + 1);
        came_from.insert((nx, ny), (x, y));
        open.push(Reverse((g + 1 + chebyshev((nx, ny), goal), g + 1, nx, ny)));
      }
    }
  }
  VecDeque::new()
}

// ---------------------------------------------------------------------------
// World step
// ---------------------------------------------------------------------------

/// Everything that happens when the world advances one step.
pub fn world_step(w: &mut World) {
  w.reindex();
  kill_dead_creatures(w);
  let (px, py, pz) = w.player_at();
  w.flow.update(px, py, pz, w.zone.level(pz));
  enemy_ai(w);
  enemy_abilities(w);
  tick_statuses(w);
  advance_grenades(w);
  advance_bullets(w);
  tick_clouds(w);
  w.check_player_death();
  w.reindex();
  npc_ai(w);
  tick_polychromatic(w);
  close_airlocks(w);
  w.reindex();
}

/// Enemies at 0 hp drop their loot, advance quests and start shrinking away.
fn kill_dead_creatures(w: &mut World) {
  let dead: Vec<Id> = w
    .objects
    .iter()
    .filter(|(_, o)| o.creature().is_some_and(|c| c.is_enemy() && c.stats.hp <= 0))
    .map(|(id, _)| id)
    .collect();
  for id in dead {
    let o = w.objects.get(id).unwrap();
    let c = o.creature().unwrap();
    let (race, name, loot, at) = (c.race, o.name.name.to_string(), c.loadout.lootable_items(), o.at());
    use crate::entities::CreatureKind::*;
    if race == Some(Alien) && w.quests.is_active(quest::ALIEN_HUNT.id) {
      let kills = w.quests.flag(quest::ALIEN_HUNT.id, quest::ALIEN_HUNT_KILL_FLAG) + 1;
      w.quests.set_flag(quest::ALIEN_HUNT.id, quest::ALIEN_HUNT_KILL_FLAG, kills);
      if kills >= 10 {
        w.quests.set_stage(quest::ALIEN_HUNT.id, 100);
        w.quest_log("[Quest completed: Alien Extermination]");
      } else {
        w.quest_log(format!("Alien killed ({kills}/10)"));
      }
    }
    if name == crate::locations::icy_planet::FROSTMAW_MATRIARCH_NAME && w.quests.stage(quest::BRUME_PREDATOR.id) == Some(10) {
      w.quests.set_stage(quest::BRUME_PREDATOR.id, 20);
      w.quest_log("[Frostmaw Matriarch slain — return to Brume]");
    }
    if race == Some(Human) && w.quests.stage(quest::CLANKER_FIELD_TEST.id) == Some(10) {
      let kills = w.quests.flag(quest::CLANKER_FIELD_TEST.id, quest::CLANKER_FIELD_TEST_KILL_FLAG) + 1;
      w.quests.set_flag(quest::CLANKER_FIELD_TEST.id, quest::CLANKER_FIELD_TEST_KILL_FLAG, kills);
      if kills >= 5 {
        w.quests.set_stage(quest::CLANKER_FIELD_TEST.id, 20);
        w.quest_log("[Field data collected — report to Gasket]");
      } else {
        w.quest_log(format!("Field data collected ({kills}/5)"));
      }
    }
    let Some((x, y, z)) = at else {
      w.despawn(id);
      continue;
    };
    w.scatter_items(x, y, z, loot.into_iter().map(|(item, _)| item));
    let frame = w.frame;
    let o = w.objects.get_mut(id).unwrap();
    o.kind = Kind::Corpse;
    o.solid = false;
    o.vis.shrink_start = Some(frame);
  }
}

fn enemy_ai(w: &mut World) {
  let (px, py, pz) = w.player_at();
  let pc = w.pc();
  let (invisible, dr) = (pc.invisible > 0, pc.loadout.armor_dr());
  let mut claimed: HashSet<(i32, i32)> = HashSet::new();
  let mut rng = rand::thread_rng();
  for id in w.objects.ids() {
    let at = w.objects.get(id).and_then(|o| o.at());
    let seen = at.is_some_and(|(x, y, _)| w.visible(x, y));
    let Some(o) = w.objects.get_mut(id) else { continue };
    let Some(c) = o.creature_mut() else { continue };
    let Mind::Enemy { since_attack, since_move, drift } = &mut c.mind else { continue };
    *since_attack = since_attack.saturating_add(1);
    *since_move = since_move.saturating_add(1);
    let (sa, sm, drift) = (*since_attack, *since_move, *drift);
    if let Some(g) = c.loadout.grab_mut() {
      g.timer = g.timer.saturating_add(1);
    }
    let Some((ex, ey, ez)) = at else { continue };
    let dist = chebyshev((px, py), (ex, ey));
    if ez != pz || (invisible && dist > 1) || dist > 24 || !seen {
      continue;
    }
    let stats = c.stats;
    if dist == 1 && sa >= interval(stats.attack_speed) {
      let dmg = resolve_damage(stats.attack, dr);
      let grab = c.loadout.grab_mut().filter(|g| g.timer >= g.cooldown).map(|g| g.timer = 0).is_some();
      if let Mind::Enemy { since_attack, .. } = &mut c.mind {
        *since_attack = 0;
      }
      o.vis.lunge = Some((Vec2::new((px - ex) as f32, (py - ey) as f32), w.frame));
      let name = o.name.name.to_string();
      let pc = w.pc_mut();
      pc.stats.hp = (pc.stats.hp - dmg).max(0);
      let dead = pc.stats.hp == 0;
      if grab {
        pc.grabbed = Some((id, 3));
      }
      w.log(if dmg > 0 { format!("{name} hits you for {dmg}.") } else { format!("{name} hits you but deals no damage.") });
      if grab {
        w.log(format!("{name} grabs you!"));
      }
      if dead {
        w.log("You died.");
      }
    }
    if dist > 1 && sm >= interval(stats.move_speed) {
      let free = |w: &World, (x, y): (i32, i32)| (x, y) != (px, py) && (x, y) != (ex, ey) && !w.blocked(x, y, ez) && !claimed.contains(&(x, y));
      let next = if rng.r#gen::<f32>() < drift {
        let mut dirs = NEIGHBORS;
        dirs.shuffle(&mut rng);
        dirs.iter().map(|&(dx, dy)| (ex + dx, ey + dy)).find(|&p| free(w, p))
      } else {
        w.flow.next_step(ex, ey).filter(|&p| free(w, p))
      };
      if let Some((nx, ny)) = next {
        let falls = |z: usize| w.zone.level(z).get(nx, ny).is_some_and(|t| t.causes_falling());
        let nz = if ez > 0 && (falls(ez) || falls(ez - 1)) { ez - 1 } else { ez };
        claimed.insert((nx, ny));
        let o = w.objects.get_mut(id).unwrap();
        o.pos.move_to(nx, ny, nz);
        if let Some(Mind::Enemy { since_move, .. }) = o.creature_mut().map(|c| &mut c.mind) {
          *since_move = 0;
        }
      }
    }
  }
  if w.clock.mode == TimeMode::TurnBased {
    w.clock.pending = w.clock.pending.saturating_sub(1);
  }
}

// Manhattan radius 2 (diamond).
const EXPLOSION_OFFSETS: [(i32, i32); 13] =
  [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1), (-2, 0), (2, 0), (0, -2), (0, 2), (-1, -1), (1, -1), (-1, 1), (1, 1)];

/// Spores, grenades, guns and stealth devices.
fn enemy_abilities(w: &mut World) {
  let (px, py, pz) = w.player_at();
  let player_hidden = w.pc().invisible > 0;
  let player_dr = w.pc().loadout.armor_dr();
  for id in w.objects.ids() {
    let Some(o) = w.objects.get_mut(id) else { continue };
    let Some((ex, ey, ez)) = o.at() else { continue };
    let name = o.name.name.to_string();
    let Some(c) = o.creature_mut().filter(|c| c.is_enemy()) else { continue };
    let dist = chebyshev((px, py), (ex, ey));
    let near = ez == pz;
    let mut spores = false;
    let mut grenade = false;
    let mut gun = None;
    let mut stealth = false;
    if !player_hidden {
      if let Some(s) = c.loadout.spore_mut() {
        s.timer = s.timer.saturating_add(1);
        if near && dist <= 3 && s.timer >= s.cooldown {
          s.timer = 0;
          spores = true;
        }
      }
      if let Some(s) = c.loadout.grenade_throw_mut()
        && let Gear::InnateGrenadeThrow { min_range } = s.gear
      {
        s.timer = s.timer.saturating_add(1);
        if near && dist >= min_range && s.timer >= s.cooldown {
          s.timer = 0;
          grenade = true;
        }
      }
      if let Some(s) = c.loadout.gun_mut()
        && let Gear::InnateGun { damage } = s.gear
      {
        s.timer = s.timer.saturating_add(1);
        if near && s.timer >= s.cooldown {
          gun = Some(damage);
        }
      }
    }
    let stealth_slot = c.loadout.gear.iter().position(|s| s.gear == Gear::Device(Item::StealthDevice));
    if c.invisible == 0 && near && dist <= 12 && let Some(i) = stealth_slot && w.fov.is_visible(ex as usize, ey as usize) {
      let gear = c.loadout.gear.to_mut();
      gear[i].count -= 1;
      if gear[i].count == 0 {
        gear.remove(i);
      }
      c.invisible = 20;
      stealth = true;
    }
    if let Some(damage) = gun {
      let level = w.zone.level(ez);
      if let Some((ax, ay)) = euclidean_los_point(ex as f32 + 0.5, ey as f32 + 0.5, px, py, level) {
        if let Some(s) = w.objects.get_mut(id).and_then(|o| o.creature_mut()).and_then(|c| c.loadout.gun_mut()) {
          s.timer = 0;
        }
        w.log(format!("{name} fires at you!"));
        fire_bullet(w, (ex, ey), Vec2::new(ax, ay), (damage - player_dr).max(0), false, ez);
      }
    }
    if spores {
      w.log(format!("{name} releases a cloud of spores!"));
      for (dx, dy) in NEIGHBORS.into_iter().chain([(0, 0)]) {
        w.spawn_at(Object::spore_cloud(), ex + dx, ey + dy, ez);
      }
    }
    if grenade {
      w.log(format!("{name} hurls a grenade!"));
      throw_grenade(w, (ex, ey, ez), (px, py), Item::FragGrenade, 4.0);
    }
    if stealth {
      w.log(format!("{name} activates a stealth device!"));
    }
  }
}

pub fn grenade_glyph(item: Item) -> crate::entities::Glyph {
  if item.is_scroll() {
    let [r, g, b] = item.color();
    crate::entities::Glyph::recolor_sprite("textures/space_qud/grenade.png", '?', Color::srgb(r, g, b), Color::srgb(r * 0.5, g * 0.5, b * 0.5))
  } else {
    crate::entities::Glyph::recolor_sprite("textures/space_qud/grenade.png", 'o', Color::srgb(0.85, 0.50, 0.10), Color::srgb(0.30, 0.20, 0.10))
  }
}

pub fn throw_grenade(w: &mut World, (x, y, z): (i32, i32, usize), (tx, ty): (i32, i32), item: Item, tiles_per_turn: f32) {
  let from = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
  let target = Vec2::new(tx as f32 + 0.5, ty as f32 + 0.5);
  if (target - from).length() < 0.01 {
    return;
  }
  let g = Grenade { dir: (target - from).normalize(), pos: from, target, tiles_per_turn, item };
  w.spawn_at(Object::new(item.name().into(), grenade_glyph(item), Kind::Grenade(g)), x, y, z);
}

pub fn fire_bullet(w: &mut World, (x, y): (i32, i32), aim: Vec2, damage: i32, is_player: bool, z: usize) {
  let pos = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
  if (aim - pos).length() < 0.1 {
    return;
  }
  let id = w.new_bullet_id();
  w.bullets.push(Bullet { id, dir: (aim - pos).normalize(), pos, target: aim, tiles_per_turn: BULLET_TILES_PER_TURN, damage, is_player, z });
  w.fx.push(Fx::Bullet { id, to: pos, done: false });
}

fn advance_bullets(w: &mut World) {
  for mut b in std::mem::take(&mut w.bullets) {
    let level = w.zone.level(b.z);
    let remaining = (b.target - b.pos).length();
    let step = b.tiles_per_turn.min(remaining);
    let end = b.pos + b.dir * step;
    let mut pos = end;
    let (mut hit_wall, mut hit) = (false, None);
    for (cx, cy) in dda_cells(b.pos.x, b.pos.y, end.x, end.y).into_iter().skip(1) {
      if !level.walkable(cx, cy) {
        hit_wall = true;
        pos = Vec2::new(cx as f32 + 0.5, cy as f32 + 0.5) - b.dir;
        break;
      }
      if w.find_at(cx, cy, b.z, |o| o.creature().is_some()).is_some() {
        hit = Some((cx, cy));
        pos = Vec2::new(cx as f32 + 0.5, cy as f32 + 0.5);
        break;
      }
    }
    b.pos = pos;
    let done = hit.is_some() || hit_wall || step >= remaining;
    w.fx.push(Fx::Bullet { id: b.id, to: pos, done });
    if let Some((cx, cy)) = hit {
      for id in w.at_tile(cx, cy, b.z) {
        let Some(o) = w.objects.get_mut(id) else { continue };
        let name = o.name.name.to_string();
        let Some(c) = o.creature_mut() else { continue };
        c.stats.hp = (c.stats.hp - b.damage).max(0);
        let (is_player, dead) = (c.is_player(), c.stats.hp == 0);
        if b.is_player {
          w.log(format!("You shoot {name} for {}!", b.damage));
        } else if is_player {
          w.log(format!("The bullet hits you for {}!", b.damage));
          if dead {
            w.log("You died.");
          }
        }
      }
    } else if done && b.is_player {
      w.log("Your shot hits nothing.");
    }
    if !done {
      w.bullets.push(b);
    }
  }
}

fn advance_grenades(w: &mut World) {
  for id in w.objects.ids() {
    let Some(o) = w.objects.get_mut(id) else { continue };
    let (Kind::Grenade(g), Some((_, _, z))) = (&mut o.kind, o.pos.at()) else { continue };
    let level = w.zone.level(z);
    let remaining = (g.target - g.pos).length();
    let step = g.tiles_per_turn.min(remaining);
    let end = g.pos + g.dir * step;
    let mut tile = (g.pos.x.floor() as i32, g.pos.y.floor() as i32);
    let mut hit_wall = false;
    for (cx, cy) in dda_cells(g.pos.x, g.pos.y, end.x, end.y).into_iter().skip(1) {
      if !level.walkable(cx, cy) {
        hit_wall = true;
        break;
      }
      tile = (cx, cy);
    }
    g.pos = Vec2::new(tile.0 as f32 + 0.5, tile.1 as f32 + 0.5);
    let item = g.item;
    o.pos.move_to(tile.0, tile.1, z);
    if hit_wall || step >= remaining {
      w.despawn(id);
      let cloud = match item {
        Item::FrostScroll => Object::frost_cloud,
        Item::LightningScroll => Object::lightning_cloud,
        Item::VoidScroll => Object::void_cloud,
        _ => Object::explosion_cloud
      };
      for (dx, dy) in EXPLOSION_OFFSETS {
        let (x, y) = (tile.0 + dx, tile.1 + dy);
        if w.zone.level(z).walkable(x, y) {
          w.spawn_at(cloud(), x, y, z);
        }
      }
      w.fx.push(Fx::Explosion(tile));
    }
  }
}

fn tick_clouds(w: &mut World) {
  for id in w.objects.ids() {
    let Some(o) = w.objects.get_mut(id) else { continue };
    let (Kind::Cloud(c), Some((x, y, z))) = (&mut o.kind, o.pos.at()) else { continue };
    c.tick_timer += 1;
    if c.tick_timer < c.tick_interval {
      continue;
    }
    c.tick_timer = 0;
    let dmg = c.damage_per_tick;
    let expired = c.ticks_remaining <= 1;
    c.ticks_remaining = c.ticks_remaining.saturating_sub(1);
    let source = o.name.name.to_string();
    for target in w.at_tile(x, y, z) {
      if let Some(c) = w.objects.get_mut(target).and_then(|o| o.creature_mut()) {
        c.stats.hp = (c.stats.hp - dmg).max(0);
        if c.is_player() {
          w.log(format!("{source} damages you for {dmg}."));
        }
      }
    }
    if expired {
      w.despawn(id);
    }
  }
}

/// Grab, invisibility and phasing countdowns.
fn tick_statuses(w: &mut World) {
  for id in w.objects.ids() {
    let alive_grabber = |w: &World, g: Id| w.objects.get(g).and_then(|o| o.creature()).is_some_and(|c| c.is_enemy());
    let grab = w.objects.get(id).and_then(|o| o.creature()).and_then(|c| c.grabbed);
    let grabber_ok = grab.is_some_and(|(g, _)| alive_grabber(w, g));
    let Some(o) = w.objects.get_mut(id) else { continue };
    let name = o.name.name.to_string();
    let Some(c) = o.creature_mut() else { continue };
    let is_player = c.is_player();
    let mut msgs: Vec<String> = Vec::new();
    if let Some((g, turns)) = c.grabbed {
      if !grabber_ok {
        c.grabbed = None;
        msgs.push("You break free!".into());
      } else if turns <= 1 {
        c.grabbed = None;
        msgs.push("You break free from the grab!".into());
      } else {
        c.grabbed = Some((g, turns - 1));
      }
    }
    if c.invisible > 0 {
      c.invisible -= 1;
      if c.invisible == 0 {
        msgs.push(format!("{} shimmer back into visibility.", if is_player { "You".into() } else { name }));
      }
    }
    if c.phasing > 0 {
      c.phasing -= 1;
      if c.phasing == 0 {
        msgs.push("You resolidify.".into());
      }
    }
    for m in msgs {
      w.log(m);
    }
  }
}

/// Wandering NPCs and followers.
fn npc_ai(w: &mut World) {
  let (px, py, pz) = w.player_at();
  let player_speed = w.pc().stats.move_speed;
  let mut rng = rand::thread_rng();
  for id in w.objects.ids() {
    let Some(o) = w.objects.get(id) else { continue };
    let (Some((x, y, z)), Some(c)) = (o.at(), o.creature()) else { continue };
    let Mind::Npc { wander, follower, .. } = c.mind.clone() else { continue };
    let speed = c.stats.move_speed;
    let level = w.zone.level(z);
    let mut target: Option<(i32, i32)> = None;
    let mut new_wander = wander;
    let mut new_follower = follower;
    match follower {
      Some(Follower { state: FollowerState::Following, mut move_timer, home }) => {
        if z == pz && chebyshev((px, py), (x, y)) > 2 {
          move_timer += 1;
          if move_timer >= interval(speed.max(player_speed)) {
            move_timer = 0;
            target = Some((px, py));
          }
        }
        new_follower = Some(Follower { state: FollowerState::Following, move_timer, home });
      }
      Some(Follower { state: FollowerState::Dismissed, mut move_timer, home }) => {
        let state = if (x, y, z) == home { FollowerState::Available } else { FollowerState::Dismissed };
        if state == FollowerState::Dismissed && z == home.2 {
          move_timer += 1;
          if move_timer >= interval(speed) {
            move_timer = 0;
            target = Some((home.0, home.1));
          }
        }
        new_follower = Some(Follower { state, move_timer, home });
      }
      _ => {
        if let Some((timer, every)) = wander {
          let t = timer + 1;
          new_wander = Some((if t >= every { 0 } else { t }, every));
          if t >= every {
            let mut dirs = NEIGHBORS;
            dirs.shuffle(&mut rng);
            if let Some(&(dx, dy)) = dirs.iter().find(|&&(dx, dy)| !w.blocked(x + dx, y + dy, z)) {
              let o = w.objects.get_mut(id).unwrap();
              o.pos.move_to(x + dx, y + dy, z);
            }
          }
        }
      }
    }
    let mut step = None;
    if let Some(goal) = target {
      let c = w.objects.get(id).unwrap().creature().unwrap();
      let mut path = c.path.clone();
      if path.steps.is_empty() || path.cached_goal.is_none_or(|g| chebyshev(g, goal) > 1) {
        path.steps = astar((x, y), goal, level);
        path.cached_goal = Some(goal);
      }
      if let Some(&(nx, ny)) = path.steps.front() {
        if !w.blocked(nx, ny, z) {
          path.steps.pop_front();
          step = Some((nx, ny));
        } else {
          path.steps.clear();
        }
      }
      w.objects.get_mut(id).unwrap().creature_mut().unwrap().path = path;
    }
    let o = w.objects.get_mut(id).unwrap();
    if let Some((nx, ny)) = step {
      o.pos.move_to(nx, ny, z);
    }
    let c = o.creature_mut().unwrap();
    if new_follower.is_some_and(|f| f.state == FollowerState::Available) && follower.is_some_and(|f| f.state == FollowerState::Dismissed) {
      c.path = Default::default();
    }
    if let Mind::Npc { wander, follower, .. } = &mut c.mind {
      *wander = new_wander;
      *follower = new_follower;
    }
  }
}

fn tick_polychromatic(w: &mut World) {
  let mut rng = rand::thread_rng();
  let t = w.clock.time;
  for (_, o) in w.objects.iter_mut() {
    if let Some(every) = o.creature().and_then(|c| c.polychromatic)
      && t % every as u64 == 0
      && let Some((_, s)) = &mut o.glyph.palette
    {
      *s = Color::hsv(rng.gen_range(0.0..360.0), 1.0, 1.0);
    }
  }
}

pub fn set_door(o: &mut Object, open: bool, time: u64) {
  if let Kind::Door(d) = &mut o.kind {
    d.open = open;
    d.opened_at = (open && d.airlock).then_some(time);
    o.solid = !open;
    o.opaque = !open;
    o.glyph = crate::entities::door_glyph(open, d.airlock);
  }
}

fn close_airlocks(w: &mut World) {
  let time = w.clock.time;
  for (_, o) in w.objects.iter_mut() {
    if let Kind::Door(d) = &o.kind
      && d.open
      && d.opened_at.is_some_and(|t| time.saturating_sub(t) >= crate::world::AIRLOCK_OPEN_TICKS)
    {
      set_door(o, false, time);
    }
  }
}

/// Melee a creature that isn't (yet) hostile: it and its kin turn on you.
pub fn attack_npc(w: &mut World, target: Id) {
  let pc = w.pc();
  let dmg = pc.stats.attack + pc.loadout.weapon_attack_bonus();
  let Some(o) = w.objects.get_mut(target) else { return };
  let name = o.name.name.to_string();
  let Some(c) = o.creature_mut() else { return };
  c.stats.hp -= dmg;
  let race = c.race;
  w.log(format!("You strike {name} for {dmg} damage."));
  let mut allies = 0;
  for (id, o) in w.objects.iter_mut() {
    let Some(c) = o.creature_mut() else { continue };
    if c.is_enemy() || c.is_player() || !(id == target || (race.is_some() && c.race == race)) {
      continue;
    }
    c.mind = Mind::Enemy { since_attack: 0, since_move: 0, drift: 0.0 };
    c.faction = crate::faction::Faction::Hostile;
    o.solid = true;
    if id != target {
      allies += 1;
    }
  }
  if allies > 0 {
    w.log(format!("The rest of them turn on you. ({allies} more)"));
  }
  w.clock.spend_turn();
}

pub fn log_name(w: &mut World, id: Id, text: &str) {
  let (name, ink) = w.objects.get(id).map_or(("?".into(), Color::WHITE), |o| (o.name.name.to_string(), o.glyph.ink()));
  w.log_spans(vec![LogSpan::colored(format!("{name}:"), ink), LogSpan::plain(format!(" {text}"))]);
  let _ = QUEST_LOG_COLOR;
}

#[cfg(test)]
mod tests {
  use super::resolve_damage;
  #[test]
  fn damage() {
    assert_eq!(resolve_damage(5, 0), 5);
    assert_eq!(resolve_damage(5, 1), 4);
    assert_eq!(resolve_damage(2, 3), 0);
    assert_eq!(resolve_damage(0, 1), 0);
  }
}
