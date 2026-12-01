//! The game app: one [`Game::frame`] per display frame.
//!
//! The world advances in discrete sim steps. Real time: a step every
//! [`RENDER_FRAMES_PER_SIM_STEP`] frames. Turn based: a step when the player
//! acts (or owes the world turns), at most that often. Frames in between
//! only animate and take input.

use crate::{RENDER_FRAMES_PER_SIM_STEP,
            abilities::Abilities,
            actions::{self, Latch, Menu, NavRepeat, Pause},
            active_zone::ActiveZone,
            combat,
            engine::{App, Cx, input::KeyCode},
            galaxy::{Galaxy, LocationId},
            hud::{self, Hud},
            locations, ship,
            view::{self, View},
            world::{ActiveWorlds, TimeMode, World}};

pub struct Game {
  pub world: World,
  menu: Menu,
  nav: NavRepeat,
  latch: Latch,
  abilities: Abilities,
  view: Option<View>,
  hud: Hud,
  last_sim: u64,
  last_player_sim: u64
}

pub fn build_galaxy() -> Galaxy {
  let mut g = Galaxy::new();
  g.insert(SHIP_ID, ship::build_ship_interior());
  use locations::*;
  g.insert(starter_planet::ID, starter_planet::generate());
  g.insert(asteroid_field::ID, asteroid_field::generate());
  g.insert(meridian_station::ID, meridian_station::generate());
  g.insert(lava_planet::ID, lava_planet::generate());
  g.insert(island::ID, island::generate());
  g.insert(mushroom_planet::ID, mushroom_planet::generate());
  g.insert(gamma_station::ID, gamma_station::generate());
  for (id, name) in planet_gen::all_ids() {
    g.register_deferred(id, name, planet_gen::generate_by_id);
  }
  g.register_deferred((13, 0, 0), "Vera Spera", |_| {
    let params = natural_planet::NaturalParams { name: "Vera Spera", seed: natural_planet::SEED, breathable: true, tree_density: 0.6 };
    // Dev builds can swap in parameters picked in the proc-gen tool.
    #[cfg(feature = "dev")]
    let params = crate::dev::procgen::natural_params(params);
    Some(natural_planet::generate_natural_planet(&params))
  });
  g.register_deferred(icy_planet::ID, icy_planet::NAME, |_| Some(icy_planet::generate()));
  for (id, loc) in station_gen::all() {
    g.insert(id, loc);
  }
  g
}

pub const SHIP_ID: LocationId = (-1, -1, -1);

impl Game {
  pub fn new() -> Self {
    let galaxy = build_galaxy();
    let ship_loc = galaxy.get(SHIP_ID).expect("ship");
    let start = galaxy.get(locations::starter_planet::ID).expect("starter planet");
    let zone = ActiveZone::docked(ship_loc, start).expect("ship should dock at the starter planet");
    let worlds = ActiveWorlds { ship_w: ship_loc.w, dest_w: Some(start.w) };
    let ship = ship::Ship { location_id: SHIP_ID, docked_at: Some(locations::starter_planet::ID), fuel: 500, max_fuel: 500 };
    Game {
      world: World::new(galaxy, ship, zone, worlds),
      menu: Menu::Creator { cursor: 0, picks: Vec::new(), name: String::new() },
      nav: NavRepeat::default(),
      latch: Latch::default(),
      abilities: Abilities::default(),
      view: None,
      hud: Hud::default(),
      last_sim: 0,
      last_player_sim: 0
    }
  }

  fn is_sim_frame(&self, cx: &Cx) -> bool {
    let f = cx.frame;
    let n = RENDER_FRAMES_PER_SIM_STEP as u64;
    match self.world.clock.mode {
      TimeMode::RealTime => f - self.last_sim >= n,
      TimeMode::TurnBased => {
        let l = &self.latch;
        let has_input = l.any_dir() || l.wait || l.toggle_time || actions::dir_held(&cx.input) || cx.input.keys.any_held([KeyCode::Space, KeyCode::Period]);
        (has_input || self.world.clock.pending > 0) && f - self.last_player_sim >= n
      }
    }
  }

  /// Input when no menu is open.
  fn world_input(&mut self, cx: &mut Cx, hover: Option<(i32, i32)>) {
    let w = &mut self.world;
    let input = &cx.input;
    if input.pressed(KeyCode::KeyQ) {
      self.menu = Menu::QuestLog;
      return;
    }
    if input.pressed(KeyCode::Tab) {
      self.menu = Menu::Pause(Pause::Main);
      return;
    }
    if input.pressed(KeyCode::Slash) && input.shift() {
      self.menu = Menu::Pause(Pause::Controls);
      return;
    }
    if input.pressed(KeyCode::Space) {
      actions::interact_around(w, &mut self.menu);
      if !matches!(self.menu, Menu::None) {
        return;
      }
    }
    let n = self.abilities.slots(w).len();
    if let Some(i) = input.digit().filter(|&i| i < n) {
      self.abilities.press(w, i);
    }
    for i in 0..n {
      if cx.ui.is_clicked(actions::ability_slot_id(i)) {
        self.abilities.toggle(i);
      }
    }
    if n > 0 && input.scroll.y != 0.0 {
      let up = input.scroll.y > 0.0;
      self.abilities.selected = Some(match self.abilities.selected {
        Some(c) if up => (c + n - 1) % n,
        Some(c) => (c + 1) % n,
        None if up => n - 1,
        None => 0
      });
    }
    if self.abilities.selected.is_some()
      && input.clicked()
      && !cx.ui.over_ui
      && let Some(t) = hover
    {
      self.abilities.click(w, t);
    }
    self.latch.record(input);
  }
}

impl App for Game {
  fn title(&self) -> String { format!("{} - space", ship::SHIP_NAME) }

  fn frame(&mut self, cx: &mut Cx) {
    let view = self.view.get_or_insert_with(|| View::new(&mut cx.gfx.images));
    let w = &mut self.world;
    w.frame = cx.frame;
    if w.clock.mode == TimeMode::RealTime && cx.frame - self.last_sim >= RENDER_FRAMES_PER_SIM_STEP as u64 {
      w.clock.time += 1;
    }
    let hover = view.pick(cx.size, cx.input.cursor);

    let menu_was_open = !matches!(self.menu, Menu::None);
    if !actions::menu_input(w, &mut self.menu, &mut self.nav, &cx.input, &cx.ui, &mut cx.quit) {
      self.world_input(cx, hover);
    }
    let w = &mut self.world;
    self.abilities.fire_pending(w);

    if self.is_sim_frame(cx) {
      if !menu_was_open && matches!(self.menu, Menu::None) {
        actions::player_turn(&mut self.world, &mut self.menu, &mut self.latch, &cx.input);
      }
      if self.is_sim_frame(cx) {
        let w = &mut self.world;
        combat::world_step(w);
        self.abilities.tick(w);
        self.last_sim = cx.frame;
        if w.clock.mode == TimeMode::TurnBased || w.clock.pending > 0 {
          self.last_player_sim = cx.frame;
        }
      }
    }

    let w = &mut self.world;
    w.update_fov();
    let view = self.view.as_mut().unwrap();
    let kind = self.abilities.selected_kind(w);
    let aim = view::aim(w, kind, hover);
    view.draw(w, cx, &aim, matches!(self.menu, Menu::None), hover);
    let slots = self.abilities.slots(w);
    let info = hud::hover_info(w, hover);
    self.hud.build(cx, w, view, &self.menu, &slots, self.abilities.selected, &info);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Dock everywhere and let the world run: no panics, player stays placed.
  #[test]
  fn visit_every_location() {
    let mut g = Game::new();
    let w = &mut g.world;
    let mut ids: Vec<LocationId> = w.galaxy.all_location_names().map(|(id, _)| id).filter(|&id| id != SHIP_ID).collect();
    ids.sort();
    w.clock.mode = TimeMode::RealTime;
    for id in ids {
      w.navigate(id, None);
      for _ in 0..30 {
        combat::world_step(w);
        w.update_fov();
      }
      let (x, y, z) = w.player_at();
      assert!(w.level(z).get(x, y).is_some(), "player off the map at {id:?}");
      // Restore health so a hostile landing doesn't end the tour early.
      let pc = w.pc_mut();
      pc.stats.hp = pc.stats.max_hp;
    }
    assert!(w.objects.iter().count() > 100);
  }

  #[test]
  fn melee_and_loot() {
    let mut g = Game::new();
    g.menu = Menu::None;
    let w = &mut g.world;
    w.clock.mode = TimeMode::RealTime;
    let (x, y, z) = w.player_at();
    let rat = w.spawn_at(crate::entities::Object::rat_soldier(), x + 1, y, z);
    w.reindex();
    w.update_fov();
    for _ in 0..20 {
      combat::world_step(w);
    }
    assert!(w.pc().stats.hp < 20, "rat should have hit the player");
    // Kill it by bumping.
    for _ in 0..5 {
      if let Some(c) = w.objects.get_mut(rat).and_then(|o| o.creature_mut()) {
        c.stats.hp -= 5;
      }
    }
    combat::world_step(w);
    assert!(matches!(w.objects.get(rat).map(|o| &o.kind), Some(crate::entities::Kind::Corpse)));
    assert!(w.objects.iter().any(|(_, o)| matches!(o.kind, crate::entities::Kind::Item(crate::level::Item::GoldCoin))));
  }

  /// CPU cost of whole frames (sim + view + HUD), walking around, without a GPU.
  #[test]
  fn frame_cpu_time() {
    use crate::engine::{Cx, gfx::Gfx, input::Input, math::Vec2, ui::Ui};
    let mut g = Game::new();
    g.menu = Menu::None;
    let mut cx = Cx { input: Input::default(), dt: 1.0 / 60.0, time: 0.0, frame: 0, size: Vec2::new(1200.0, 800.0), scale: 1.0, gfx: Gfx::default(), ui: Ui::default(), quit: false };
    let mut run = |g: &mut Game, cx: &mut Cx, frames: u32, key: Option<KeyCode>| {
      let t = std::time::Instant::now();
      for i in 0..frames {
        cx.frame += 1;
        if let Some(k) = key && i % 40 == 0 {
          cx.input.keys.release_all();
          cx.input.keys.press(k);
        }
        g.frame(cx);
        cx.ui.layout(cx.size);
        cx.gfx.passes.clear();
        cx.input.end_frame();
      }
      t.elapsed().as_secs_f64() * 1000.0 / frames as f64
    };
    run(&mut g, &mut cx, 30, None);
    let idle = run(&mut g, &mut cx, 200, None);
    let walk = run(&mut g, &mut cx, 400, Some(KeyCode::KeyD));
    g.world.navigate((13, 0, 0), None);
    let planet = run(&mut g, &mut cx, 400, Some(KeyCode::KeyS));
    println!("ms/frame: idle {idle:.2}, walking {walk:.2}, walking on Vera Spera {planet:.2}");
  }
}
