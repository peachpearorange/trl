//! Proc-gen parameter editor (dev build, F4): tweak the layered-noise
//! natural-planet generator, regenerate, and inspect each z-level as a
//! minimap. "Use for Vera Spera" makes the in-game deferred generator use
//! these parameters (if Vera Spera hasn't been generated yet this run).

use {super::{DevMode, button, in_mode},
     crate::{engine::{prelude::*,
                      ui::{Align, Inset, Node, Val, ui_id}},
             galaxy::Location,
             locations::natural_planet::{self, NaturalParams},
             tiles::Tile},
     std::{collections::BTreeMap, sync::Mutex}};

/// Parameters picked in the tool for the in-game "Vera Spera" generator.
pub static NATURAL_OVERRIDE: Mutex<Option<NaturalParams>> = Mutex::new(None);

/// Params the game should use for Vera Spera (tool override or defaults).
pub fn natural_params(default: NaturalParams) -> NaturalParams {
  NATURAL_OVERRIDE.lock().ok().and_then(|g| g.clone()).unwrap_or(default)
}

#[derive(Resource)]
struct ProcGen {
  params: NaturalParams,
  z: usize,
  loc: Option<Location>,
  preview: Handle<Image>,
  preview_dirty: bool,
  stats: Vec<(String, usize)>,
  gen_ms: f64,
  pending: bool
}

impl Default for ProcGen {
  fn default() -> Self {
    ProcGen {
      params: NaturalParams { name: "Vera Spera", seed: natural_planet::SEED, breathable: true, tree_density: 0.6 },
      z: 0,
      loc: None,
      preview: Handle::default(),
      preview_dirty: false,
      stats: Vec::new(),
      gen_ms: 0.0,
      pending: true
    }
  }
}

pub struct ProcGenPlugin;

impl Plugin for ProcGenPlugin {
  fn build(&self, app: &mut App) {
    app.init_resource::<ProcGen>().add_systems(Update, (procgen_input, procgen_generate, procgen_ui).chain().run_if(in_mode(DevMode::ProcGen)));
  }
}

const IDS: [&str; 10] = ["pg_seed_dec", "pg_seed_inc", "pg_seed_rand", "pg_tree_dec", "pg_tree_inc", "pg_breath", "pg_gen", "pg_z_up", "pg_z_down", "pg_apply"];

fn procgen_input(mut pg: ResMut<ProcGen>, ui: Res<UiInput>, keys: Res<ButtonInput<KeyCode>>) {
  let id = |s: &str| ui_id(s, 0);
  let mut regen = keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::KeyG);
  if let Some(c) = ui.clicked {
    if c == id(IDS[0]) {
      pg.params.seed = pg.params.seed.wrapping_sub(1);
      regen = true;
    } else if c == id(IDS[1]) {
      pg.params.seed = pg.params.seed.wrapping_add(1);
      regen = true;
    } else if c == id(IDS[2]) {
      pg.params.seed = (crate::engine::time::unix_millis() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
      regen = true;
    } else if c == id(IDS[3]) {
      pg.params.tree_density = ((pg.params.tree_density - 0.05) * 100.0).round() / 100.0;
      pg.params.tree_density = pg.params.tree_density.max(0.0);
      regen = true;
    } else if c == id(IDS[4]) {
      pg.params.tree_density = (((pg.params.tree_density + 0.05) * 100.0).round() / 100.0).min(1.0);
      regen = true;
    } else if c == id(IDS[5]) {
      pg.params.breathable = !pg.params.breathable;
      regen = true;
    } else if c == id(IDS[6]) {
      regen = true;
    } else if c == id(IDS[7]) {
      pg.z = pg.z.saturating_sub(1);
      pg.preview_dirty = true;
    } else if c == id(IDS[8]) {
      let max = pg.loc.as_ref().map_or(0, |l| l.levels.len().saturating_sub(1));
      pg.z = (pg.z + 1).min(max);
      pg.preview_dirty = true;
    } else if c == id(IDS[9])
      && let Ok(mut g) = NATURAL_OVERRIDE.lock()
    {
      *g = Some(pg.params.clone());
    }
  }
  if keys.just_pressed(KeyCode::PageUp) {
    pg.z = pg.z.saturating_sub(1);
    pg.preview_dirty = true;
  }
  if keys.just_pressed(KeyCode::PageDown) {
    let max = pg.loc.as_ref().map_or(0, |l| l.levels.len().saturating_sub(1));
    pg.z = (pg.z + 1).min(max);
    pg.preview_dirty = true;
  }
  if regen {
    pg.pending = true;
  }
}

fn tile_rgba(t: Tile) -> [u8; 4] {
  if t == Tile::Air || t == Tile::Blank {
    return [0, 0, 0, 255];
  }
  let c = t.color();
  [(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8, 255]
}

fn procgen_generate(mut pg: ResMut<ProcGen>, mut images: ResMut<Assets<Image>>) {
  if pg.pending {
    pg.pending = false;
    let t0 = crate::engine::time::now_secs();
    let loc = natural_planet::generate_natural_planet(&pg.params);
    pg.gen_ms = (crate::engine::time::now_secs() - t0) * 1000.0;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, _, _, obj) in &loc.spawn_objects {
      let name = crate::entities::Has::<crate::entities::Named>::get(obj).map_or_else(|| "(unnamed)".to_string(), |n| n.name.to_string());
      *counts.entry(name).or_default() += 1;
    }
    let mut stats: Vec<(String, usize)> = counts.into_iter().collect();
    stats.sort_by(|a, b| b.1.cmp(&a.1));
    pg.stats = stats;
    pg.z = pg.z.min(loc.levels.len().saturating_sub(1));
    pg.loc = Some(loc);
    pg.preview_dirty = true;
  }
  if pg.preview_dirty
    && let Some(loc) = &pg.loc
    && let Some(level) = loc.levels.get(pg.z)
  {
    let (w, h) = (level.width as u32, level.height as u32);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for row in &level.tiles {
      for &t in row {
        px.extend_from_slice(&tile_rgba(t));
      }
    }
    for (x, y, z, obj) in &loc.spawn_objects {
      if *z == pg.z && *x >= 0 && *y >= 0 && (*x as u32) < w && (*y as u32) < h {
        let i = ((*y as u32 * w + *x as u32) * 4) as usize;
        let tree = crate::entities::Has::<crate::entities::Tree>::get(obj).is_some();
        px[i..i + 4].copy_from_slice(if tree { &[20, 90, 30, 255] } else { &[255, 60, 60, 255] });
      }
    }
    pg.preview = images.add(Image::from_rgba8(w, h, px));
    pg.preview_dirty = false;
  }
}

fn procgen_ui(pg: Res<ProcGen>, ui: Res<UiInput>, mut tree: ResMut<UiTree>, mut window: Single<&mut Window>) {
  let id = |s: &str| ui_id(s, 0);
  let text = |s: String| Node::text(s, 13.0, Color::srgb(0.85, 0.85, 0.85));
  let row = |label: &str, value: String, dec: &str, inc: &str| {
    Node::row()
      .gap(6.0)
      .align(Align::Center)
      .child(Node::col().w(Val::Px(110.0)).child(text(label.to_string())))
      .child(button(id(dec), "-", false, &ui))
      .child(Node::col().w(Val::Px(150.0)).child(text(value)))
      .child(button(id(inc), "+", false, &ui))
  };
  let p = &pg.params;
  let applied = NATURAL_OVERRIDE.lock().ok().and_then(|g| g.clone()).is_some_and(|o| o == *p);
  let mut panel = Node::col()
    .absolute(Inset { left: Some(16.0), top: Some(40.0), ..Default::default() })
    .gap(8.0)
    .pad(10.0)
    .w(Val::Px(400.0))
    .bg(Color::srgba(0.1, 0.1, 0.13, 0.95))
    .child(Node::text("Natural planet generator", 16.0, Color::srgb(0.55, 0.88, 0.65)))
    .child(row("seed", format!("{:#x}", p.seed), IDS[0], IDS[1]))
    .child(Node::row().gap(6.0).child(button(id(IDS[2]), "random seed", false, &ui)))
    .child(row("tree density", format!("{:.2}", p.tree_density), IDS[3], IDS[4]))
    .child(
      Node::row()
        .gap(6.0)
        .align(Align::Center)
        .child(Node::col().w(Val::Px(110.0)).child(text("breathable".into())))
        .child(button(id(IDS[5]), if p.breathable { "yes" } else { "no" }, p.breathable, &ui))
    )
    .child(Node::row().gap(6.0).child(button(id(IDS[6]), "Regenerate (G)", false, &ui)).child(button(id(IDS[9]), "Use for Vera Spera", applied, &ui)))
    .child(text(format!("generated in {:.0} ms", pg.gen_ms)));
  if let Some(loc) = &pg.loc {
    panel = panel
      .child(row("z-level (PgUp/Dn)", format!("{} / {}", pg.z, loc.levels.len().saturating_sub(1)), IDS[7], IDS[8]))
      .child(text(format!("{}x{} tiles, {} spawns (red dots, trees dark green)", loc.width, loc.height, loc.spawn_objects.len())));
    for (name, n) in pg.stats.iter().take(16) {
      panel = panel.child(Node::text(format!("{n:>4}  {name}"), 12.0, Color::srgb(0.7, 0.7, 0.6)));
    }
  }
  let mut root = Node::col().w(Val::Percent(100.0)).h(Val::Percent(100.0)).bg(Color::srgb(0.06, 0.06, 0.08)).child(panel);
  if pg.preview != Handle::default()
    && let Some(loc) = &pg.loc
  {
    let scale = 2.0;
    root = root.child(
      Node::image(pg.preview.clone(), loc.width as f32 * scale, loc.height as f32 * scale)
        .absolute(Inset { left: Some(440.0), top: Some(40.0), ..Default::default() })
    );
  }
  tree.push(root);
  if window.title != "Proc-gen" {
    window.title = "Proc-gen".into();
  }
}
