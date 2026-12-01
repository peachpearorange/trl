//! Level editor (dev build, F2). Paint tiles/objects/markers on a multi-z
//! canvas, generate WFC variations (G), save/load canvases (editor_saves/) and
//! export prefab layouts (E).

use {crate::{engine::{Cx, prelude::*},
             entities::Object,
             sprites,
             tiles::{Tile, TileRenderMode}},
     super::{TextField, button, storage},
     enum_assoc::Assoc,
     grid_2d::Grid,
     num_enum::TryFromPrimitive,
     std::{collections::{BTreeMap, HashMap, VecDeque},
           num::NonZeroU32},
     wfc::{RunOwn, Wave,
           overlapping::OverlappingPatterns,
           retry::{NumTimes, RetryOwn}}};


pub(super) const CELL: f32 = 20.0;
pub(super) const STEP: f32 = CELL;
pub(super) const INITIAL_CANVAS_W: usize = 40;
pub(super) const INITIAL_CANVAS_H: usize = 40;
pub(super) const PALETTE_COLS: usize = 4;
pub(super) const PAL_CELL: f32 = 24.0;
pub(super) const SAVE_DIR: &str = "editor_saves";
pub(super) const EDGE_BUTTON_SIZE: f32 = 18.0;
pub(super) const RESIZE_HOLD_INITIAL_DELAY: f32 = 0.25;
pub(super) const RESIZE_HOLD_REPEAT: f32 = 0.05;
pub(super) const DEFAULT_PATTERN_SIZE: u32 = 5;

#[derive(Assoc, Clone, Copy, PartialEq, Eq, Debug, TryFromPrimitive)]
#[repr(u8)]
#[func(pub fn label(&self) -> &'static str)]
#[func(pub fn object(&self) -> Object)]
pub enum ObjectTemplate {
  #[assoc(label = "tree", object = Object::tree())]
  Tree,
  #[assoc(label = "tree2", object = Object::tree2())]
  Tree2,
  #[assoc(label = "boulder", object = Object::boulder())]
  Boulder,
  #[assoc(label = "door", object = Object::door())]
  Door,
  #[assoc(label = "airlock_door", object = Object::airlock_door())]
  AirlockDoor,
  #[assoc(label = "bed", object = Object::bed())]
  Bed,
  #[assoc(label = "table", object = Object::table())]
  Table,
  #[assoc(label = "chair", object = Object::chair())]
  Chair,
  #[assoc(label = "crafting_table", object = Object::crafting_table())]
  CraftingTable,
  #[assoc(label = "locker", object = Object::locker())]
  Locker,
  #[assoc(label = "crate", object = Object::crate_obj())]
  Crate,
  #[assoc(label = "loot_chest", object = Object::loot_chest())]
  LootChest,
  #[assoc(label = "flight_console", object = Object::flight_console())]
  FlightConsole,
  #[assoc(label = "loadout_console", object = Object::loadout_console())]
  LoadoutConsole,
  #[assoc(label = "space_cat", object = Object::space_cat())]
  SpaceCat,
  #[assoc(label = "thruster", object = Object::thruster())]
  Thruster,
  #[assoc(label = "rat_soldier", object = Object::rat_soldier())]
  RatSoldier,
  #[assoc(label = "armored_rat_soldier", object = Object::armored_rat_soldier())]
  ArmoredRatSoldier,
  #[assoc(label = "robot", object = Object::robot())]
  Robot,
  #[assoc(label = "wack_robot", object = Object::wack_robot())]
  WackRobot,
  #[assoc(label = "alien_runner", object = Object::alien_runner())]
  AlienRunner,
  #[assoc(label = "lava_crab", object = Object::lava_crab())]
  LavaCrab,
  #[assoc(label = "mantis_alien", object = Object::mantis_alien())]
  MantisAlien,
  #[assoc(label = "crab_alien", object = Object::crab_alien())]
  CrabAlien,
  #[assoc(label = "mushroom_creature", object = Object::mushroom_creature())]
  MushroomCreature,
  #[assoc(label = "grenade_thrower", object = Object::grenade_thrower())]
  GrenadeThrower,
  #[assoc(label = "gunman", object = Object::gunman())]
  Gunman,
  #[assoc(label = "laser_sword", object = Object::laser_sword())]
  LaserSword,
  #[assoc(label = "robot_dog", object = Object::robot_dog())]
  RobotDog,
  #[assoc(label = "turret", object = Object::turret())]
  Turret
}

impl ObjectTemplate {
  pub fn all() -> impl Iterator<Item = ObjectTemplate> {
    (0u8..).map_while(|i| ObjectTemplate::try_from(i).ok())
  }

  fn from_save(s: &str) -> Option<Self> { Self::all().find(|t| format!("{t:?}") == s) }

  pub fn sprite_spec(self) -> (&'static str, [f32; 3], [f32; 3]) {
    let obj = self.object();
    let path = obj.glyph.texture.expect("ObjectTemplate missing texture");
    let (pri, sec) = obj.glyph.palette.expect("ObjectTemplate missing palette");
    let to_arr = |c: Color| {
      let s = c.to_srgba();
      [s.red, s.green, s.blue]
    };
    (path, to_arr(pri), to_arr(sec))
  }
}

pub(super) fn to_color(c: [f32; 3]) -> Color { Color::srgb(c[0], c[1], c[2]) }

pub(super) fn tile_color(t: Tile) -> Color { to_color(t.color()) }

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolMode {
  Draw,
  Bucket,
  RectOutline,
  RectFill,
  Copy,
  Move,
  Paste
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ClipboardMode {
  Copy,
  Move
}

#[derive(Clone, Copy)]
pub(super) struct ClipboardSource {
  x1: i32,
  y1: i32,
  x2: i32,
  y2: i32
}

impl ClipboardSource {
  fn from_points(a: (i32, i32), b: (i32, i32)) -> Self {
    Self { x1: a.0.min(b.0), y1: a.1.min(b.1), x2: a.0.max(b.0), y2: a.1.max(b.1) }
  }

  fn offset_from(self, point: (i32, i32)) -> Option<(i32, i32)> {
    (self.x1 <= point.0 && point.0 <= self.x2 && self.y1 <= point.1 && point.1 <= self.y2)
      .then_some((point.0 - self.x1, point.1 - self.y1))
  }

  fn top_left(self) -> (i32, i32) { (self.x1, self.y1) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EdgeSide {
  Left,
  Right,
  Top,
  Bottom
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EdgeAction {
  Expand,
  Contract
}


#[derive(Clone)]
pub(super) struct ClipboardLayer {
  tiles: Vec<Vec<Tile>>,
  objects: Vec<Vec<Option<ObjectTemplate>>>,
  markers: Vec<Vec<Option<String>>>
}

#[derive(Clone)]
pub(super) struct Clipboard {
  layers: Vec<ClipboardLayer>,
  source: ClipboardSource,
  source_z1: i32,
  source_z2: i32,
  mode: ClipboardMode
}

impl Clipboard {
  fn width(&self) -> usize {
    self.layers.first().and_then(|l| l.tiles.first().map(Vec::len)).unwrap_or(0)
  }

  fn height(&self) -> usize { self.layers.first().map(|l| l.tiles.len()).unwrap_or(0) }

  fn depth(&self) -> i32 { self.layers.len() as i32 }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub(super) struct CanvasLevel {
  tiles: Vec<Vec<Tile>>,
  objects: Vec<Vec<Option<ObjectTemplate>>>,
  markers: Vec<Vec<Option<String>>>,
  default_tile: Tile
}

impl CanvasLevel {
  fn new(width: usize, height: usize, default_tile: Tile) -> Self {
    Self {
      tiles: vec![vec![default_tile; width]; height],
      objects: vec![vec![None; width]; height],
      markers: vec![vec![None; width]; height],
      default_tile
    }
  }
}

pub(super) struct EditorCanvas {
  levels: BTreeMap<i32, CanvasLevel>
}

#[derive(Clone, Copy)]
pub(super) struct CurrentZ(i32);

pub(super) struct EditorState {
  tool: ToolMode,
  selected_tile: Tile,
  selected_object: Option<ObjectTemplate>,
  drag_start: Option<(i32, i32, i32)>,
  paste_drag_offset: Option<(i32, i32)>,
  clipboard: Option<Clipboard>,
  pattern_size: u32,
  output_mult: u32
}

pub(super) struct PanState {
  active: bool,
  cursor_origin: Vec2,
  camera_origin: Vec2
}

pub(super) struct UndoStack(Vec<(BTreeMap<i32, CanvasLevel>, CanvasGridOrigin)>);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct CanvasGridOrigin {
  x: i32,
  y: i32
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct EdgeResizeButton {
  side: EdgeSide,
  action: EdgeAction
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveUiAction {
  SaveNow,
  ToggleLoadPicker,
  New
}

pub(super) struct ResizeHoldState {
  active: Option<EdgeResizeButton>,
  held_for: f32,
  repeat_accum: f32
}

pub(super) struct LoadPickerState {
  open: bool,
  refresh_requested: bool
}

#[derive(Default)]
pub(super) struct SaveNameInput(TextField);

#[derive(Default)]
pub(super) struct MarkerInput(TextField);

pub(super) struct MarkerListState {
  open: bool,
  needs_refresh: bool
}

/// WFC output preview: size and per-cell content, drawn right of the canvas.
pub(super) struct WfcPreview {
  w: u32,
  h: u32,
  cells: Vec<(Option<Tile>, Option<ObjectTemplate>)>
}

/// Image (or flat colour) per tile type, and per object template.
pub(super) struct Visuals {
  tiles: Vec<(Option<ImageId>, Color)>,
  objects: Vec<ImageId>
}

impl Visuals {
  fn new(images: &mut Images) -> Self {
    let tiles = Tile::all()
      .map(|tile| {
        let spec = match tile.render_mode() {
          TileRenderMode::CharWithBackgroundColor(_, _) => None,
          TileRenderMode::Sprite(p, a, b) | TileRenderMode::ConnectedBorder(p, a, b) => Some((p, a, b)),
          TileRenderMode::SpritePackRandom(ps, a, b) => Some((ps[0], a, b)),
          TileRenderMode::ConnectedSprite(ps, a, b) => Some((ps[0], a, b))
        };
        match spec {
          Some((p, a, b)) => (Some(images.add(sprites::palette_image(p, to_color(a), to_color(b)))), Color::WHITE),
          None => (None, tile_color(tile))
        }
      })
      .collect();
    let objects = ObjectTemplate::all()
      .map(|t| {
        let (p, a, b) = t.sprite_spec();
        images.add(sprites::palette_image(p, to_color(a), to_color(b)))
      })
      .collect();
    Visuals { tiles, objects }
  }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

pub(super) fn abbreviate_marker(name: &str) -> String {
  name
    .chars()
    .filter(|c| !matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'A' | 'E' | 'I' | 'O' | 'U'))
    .collect()
}

pub(super) fn marker_color(name: &str) -> Color {
  let h = name.bytes().fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
  let hue = (h % 360) as f32;
  let (s, l): (f32, f32) = (0.75, 0.65);
  let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
  let x = c * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
  let m = l - c / 2.0;
  let (r, g, b) = match hue as u32 / 60 {
    0 => (c, x, 0.0),
    1 => (x, c, 0.0),
    2 => (0.0, c, x),
    3 => (0.0, x, c),
    4 => (x, 0.0, c),
    _ => (c, 0.0, x)
  };
  Color::srgb(r + m, g + m, b + m)
}

impl EditorCanvas {
  fn width(&self) -> usize {
    self.levels.values().next().and_then(|l| l.tiles.first().map(Vec::len)).unwrap_or(0)
  }

  fn height(&self) -> usize {
    self.levels.values().next().map(|l| l.tiles.len()).unwrap_or(0)
  }

  fn z_range(&self) -> Option<(i32, i32)> {
    self
      .levels
      .first_key_value()
      .and_then(|(min, _)| self.levels.last_key_value().map(|(max, _)| (*min, *max)))
  }

  fn ensure_z(&mut self, z: i32) {
    let width = self.width();
    let height = self.height();
    self.levels.entry(z).or_insert_with(|| CanvasLevel::new(width, height, Tile::Air));
  }

  fn resize_exact(&mut self, width: usize, height: usize) {
    let target_width = width.max(1);
    let target_height = height.max(1);
    if self.levels.is_empty() {
      self.levels.insert(0, CanvasLevel::new(target_width, target_height, Tile::Grass));
    }
    for lvl in self.levels.values_mut() {
      let fill = lvl.default_tile;
      lvl.tiles.resize_with(target_height, Vec::new);
      lvl.objects.resize_with(target_height, Vec::new);
      lvl.markers.resize_with(target_height, Vec::new);
      for row in &mut lvl.tiles {
        row.resize(target_width, fill);
      }
      for row in &mut lvl.objects {
        row.resize(target_width, None);
      }
      for row in &mut lvl.markers {
        row.resize(target_width, None);
      }
    }
  }

  fn resize_edge(
    &mut self,
    side: EdgeSide,
    action: EdgeAction,
    origin: &mut CanvasGridOrigin
  ) {
    let width = self.width();
    let height = self.height();
    let can_contract_x = width > 1;
    let can_contract_y = height > 1;
    for lvl in self.levels.values_mut() {
      let fill = lvl.default_tile;
      match (side, action) {
        (EdgeSide::Left, EdgeAction::Expand) => {
          for row in &mut lvl.tiles {
            row.insert(0, fill);
          }
          for row in &mut lvl.objects {
            row.insert(0, None);
          }
          for row in &mut lvl.markers {
            row.insert(0, None);
          }
        }
        (EdgeSide::Right, EdgeAction::Expand) => {
          for row in &mut lvl.tiles {
            row.push(fill);
          }
          for row in &mut lvl.objects {
            row.push(None);
          }
          for row in &mut lvl.markers {
            row.push(None);
          }
        }
        (EdgeSide::Top, EdgeAction::Expand) => {
          lvl.tiles.insert(0, vec![fill; width]);
          lvl.objects.insert(0, vec![None; width]);
          lvl.markers.insert(0, vec![None; width]);
        }
        (EdgeSide::Bottom, EdgeAction::Expand) => {
          lvl.tiles.push(vec![fill; width]);
          lvl.objects.push(vec![None; width]);
          lvl.markers.push(vec![None; width]);
        }
        (EdgeSide::Left, EdgeAction::Contract) if can_contract_x => {
          for row in &mut lvl.tiles {
            row.remove(0);
          }
          for row in &mut lvl.objects {
            row.remove(0);
          }
          for row in &mut lvl.markers {
            row.remove(0);
          }
        }
        (EdgeSide::Right, EdgeAction::Contract) if can_contract_x => {
          for row in &mut lvl.tiles {
            row.pop();
          }
          for row in &mut lvl.objects {
            row.pop();
          }
          for row in &mut lvl.markers {
            row.pop();
          }
        }
        (EdgeSide::Top, EdgeAction::Contract) if can_contract_y => {
          lvl.tiles.remove(0);
          lvl.objects.remove(0);
          lvl.markers.remove(0);
        }
        (EdgeSide::Bottom, EdgeAction::Contract) if can_contract_y => {
          lvl.tiles.pop();
          lvl.objects.pop();
          lvl.markers.pop();
        }
        _ => {}
      }
    }
    match (side, action) {
      (EdgeSide::Left, EdgeAction::Expand) => origin.x -= 1,
      (EdgeSide::Top, EdgeAction::Expand) => origin.y -= 1,
      (EdgeSide::Left, EdgeAction::Contract) if can_contract_x => origin.x += 1,
      (EdgeSide::Top, EdgeAction::Contract) if can_contract_y => origin.y += 1,
      _ => {}
    }
  }

  fn place_tile(
    &mut self,
    x: usize,
    y: usize,
    z: i32,
    tile: Tile,
    obj: Option<ObjectTemplate>,
    marker: Option<String>
  ) {
    self.ensure_z(z);
    let width = self.width();
    let height = self.height();
    if x < width && y < height {
      let lvl = self.levels.get_mut(&z).unwrap();
      lvl.tiles[y][x] = tile;
      lvl.objects[y][x] = obj;
      lvl.markers[y][x] = marker;
      match tile {
        Tile::StairsDown => {
          self.ensure_z(z - 1);
          self.levels.get_mut(&(z - 1)).unwrap().tiles[y][x] = Tile::StairsUp;
        }
        Tile::StairsUp => {
          self.ensure_z(z + 1);
          self.levels.get_mut(&(z + 1)).unwrap().tiles[y][x] = Tile::StairsDown;
        }
        _ => {}
      }
    }
  }
}

pub(super) fn world_to_grid_unbounded(cursor: Vec2) -> (i32, i32) { ((cursor.x / STEP).floor() as i32, (cursor.y / STEP).floor() as i32) }

pub(super) fn world_to_grid(cursor: Vec2, canvas: &EditorCanvas, origin: CanvasGridOrigin) -> Option<(usize, usize)> {
  let (gx, gy) = world_to_grid_unbounded(cursor);
  grid_coord_to_canvas_index(gx, gy, origin, canvas.width(), canvas.height())
}

/// Centre of a canvas cell in world units (y down).
pub(super) fn grid_to_world(gx: usize, gy: usize, origin: CanvasGridOrigin) -> Vec2 { grid_coord_to_world(origin.x + gx as i32, origin.y + gy as i32) }

pub(super) fn grid_coord_to_world(gx: i32, gy: i32) -> Vec2 { Vec2::new((gx as f32 + 0.5) * STEP, (gy as f32 + 0.5) * STEP) }

pub(super) fn grid_to_index(gx: i32, gy: i32, origin: CanvasGridOrigin) -> (usize, usize) { ((gx - origin.x) as usize, (gy - origin.y) as usize) }

pub(super) fn grid_coord_to_canvas_index(gx: i32, gy: i32, origin: CanvasGridOrigin, width: usize, height: usize) -> Option<(usize, usize)> {
  let (ix, iy) = (gx - origin.x, gy - origin.y);
  (ix >= 0 && iy >= 0 && (ix as usize) < width && (iy as usize) < height).then_some((ix as usize, iy as usize))
}

pub(super) fn edge_button_label(side: EdgeSide, action: EdgeAction) -> &'static str {
  match (side, action) {
    (EdgeSide::Left, EdgeAction::Expand) => "<",
    (EdgeSide::Left, EdgeAction::Contract) => ">",
    (EdgeSide::Right, EdgeAction::Expand) => ">",
    (EdgeSide::Right, EdgeAction::Contract) => "<",
    (EdgeSide::Top, EdgeAction::Expand) => "^",
    (EdgeSide::Top, EdgeAction::Contract) => "v",
    (EdgeSide::Bottom, EdgeAction::Expand) => "v",
    (EdgeSide::Bottom, EdgeAction::Contract) => "^"
  }
}

pub(super) fn selection_rect(a: (i32, i32), b: (i32, i32)) -> (i32, i32, i32, i32) {
  (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
}

pub(super) fn push_undo(canvas: &EditorCanvas, origin: CanvasGridOrigin, undo: &mut UndoStack) {
  undo.0.push((canvas.levels.clone(), origin));
  if undo.0.len() > 50 {
    undo.0.remove(0);
  }
}

pub(super) fn flood_fill_same_tile_type(
  canvas: &mut EditorCanvas,
  sx: usize,
  sy: usize,
  z: i32,
  target: Tile,
  paint_tile: Tile,
  paint_obj: Option<ObjectTemplate>,
  paint_marker: Option<String>
) {
  if target != paint_tile {
    canvas.ensure_z(z);
    let width = canvas.width();
    let height = canvas.height();
    let lvl = canvas.levels.get_mut(&z).unwrap();
    let mut q = VecDeque::new();
    let mut seen = vec![vec![false; width]; height];
    seen[sy][sx] = true;
    q.push_back((sx, sy));
    let mut painted = Vec::new();
    while let Some((x, y)) = q.pop_front() {
      if lvl.tiles[y][x] == target {
        painted.push((x, y));
        lvl.tiles[y][x] = paint_tile;
        lvl.objects[y][x] = paint_obj;
        lvl.markers[y][x] = paint_marker.clone();
        let mut consider = |nx: usize, ny: usize| {
          if lvl.tiles[ny][nx] == target && !seen[ny][nx] {
            seen[ny][nx] = true;
            q.push_back((nx, ny));
          }
        };
        if x > 0 {
          consider(x - 1, y);
        }
        if x + 1 < width {
          consider(x + 1, y);
        }
        if y > 0 {
          consider(x, y - 1);
        }
        if y + 1 < height {
          consider(x, y + 1);
        }
      }
    }
  }
}

pub(super) fn encode_cell(tile: Tile, obj: Option<ObjectTemplate>) -> u16 {
  (tile as u16) | ((obj.map(|o| o as u16 + 1).unwrap_or(0)) << 8)
}

pub(super) fn decode_cell(val: u16) -> (Option<Tile>, Option<ObjectTemplate>) {
  let tile = Tile::try_from(val & 0xFF).ok();
  let obj = match val >> 8 {
    0 => None,
    n => ObjectTemplate::try_from((n - 1) as u8).ok()
  };
  (tile, obj)
}

pub(super) fn save_timestamp() -> u64 { crate::engine::platform::unix_millis() }

pub(super) fn save_canvas(
  canvas: &EditorCanvas,
  origin: CanvasGridOrigin,
  name: &str
) -> Option<String> {
  let width = canvas.width();
  let height = canvas.height();
  let (z_min, z_max) = canvas.z_range().unwrap_or((0, 0));
  let filename = if name.is_empty() {
    format!("editor_save_{}.txt", save_timestamp())
  } else {
    format!("{name}.txt")
  };
  let mut out =
    format!("{width} {height} {} {} ZRANGE {z_min} {z_max}\n", origin.x, origin.y);
  for (&z, lvl) in canvas.levels.iter() {
    out.push_str(&format!("LEVEL {z}\n"));
    for y in 0..height {
      for x in 0..width {
        let t = lvl.tiles[y][x];
        let o = lvl.objects[y][x].map(|v| format!("{v:?}")).unwrap_or_else(|| "-".into());
        out.push_str(&format!("{t:?} {o} "));
      }
      out.push('\n');
    }
  }
  out.push_str("MARKERS\n");
  for (&z, lvl) in canvas.levels.iter() {
    for y in 0..height {
      for x in 0..width {
        if let Some(name) = &lvl.markers[y][x] {
          out.push_str(&format!("{x} {y} {z} {name}\n"));
        }
      }
    }
  }
  storage::write(SAVE_DIR, &filename, out.as_bytes()).map_err(|e| crate::log_error!("save failed: {e}")).ok()
}

pub(super) fn load_canvas_from_file(
  name: &str,
  canvas: &mut EditorCanvas,
  origin: &mut CanvasGridOrigin,
  current_z: &mut CurrentZ,
  undo: &mut UndoStack
) -> bool {
  storage::read_string(SAVE_DIR, name)
    .map(|text| {
      let (grid_section, marker_section) =
        text.split_once("MARKERS\n").map(|(a, b)| (a, Some(b))).unwrap_or((&text, None));
      let mut lines = grid_section.lines();
      let header = lines.next().unwrap_or("");
      let mut header_iter = header.split_whitespace();
      let w: usize =
        header_iter.next().and_then(|s| s.parse().ok()).unwrap_or(INITIAL_CANVAS_W);
      let h: usize =
        header_iter.next().and_then(|s| s.parse().ok()).unwrap_or(INITIAL_CANVAS_H);
      let saved_origin_x: i32 =
        header_iter.next().and_then(|s| s.parse().ok()).unwrap_or(0);
      let saved_origin_y: i32 =
        header_iter.next().and_then(|s| s.parse().ok()).unwrap_or(0);
      let tag = header_iter.next();
      let (z_min, z_max): (i32, i32) = match tag {
        Some("ZRANGE") => {
          let lo = header_iter.next().and_then(|s| s.parse().ok()).unwrap_or(0);
          let hi = header_iter.next().and_then(|s| s.parse().ok()).unwrap_or(0);
          (lo, hi)
        }
        Some("DEPTH") => {
          let d: i32 = header_iter.next().and_then(|s| s.parse().ok()).unwrap_or(1);
          (0, (d - 1).max(0))
        }
        _ => (0, 0)
      };

      push_undo(canvas, *origin, undo);
      canvas.levels.clear();
      for z in z_min..=z_max {
        let default_tile = if z == 0 { Tile::Grass } else { Tile::Air };
        canvas.levels.insert(z, CanvasLevel::new(w, h, default_tile));
      }
      canvas.resize_exact(w, h);
      origin.x = saved_origin_x;
      origin.y = saved_origin_y;
      current_z.0 = 0;
      let width = canvas.width();
      let height = canvas.height();

      let remaining_lines: Vec<&str> = lines.collect();
      let multi_level = remaining_lines.first().is_some_and(|l| l.starts_with("LEVEL "));

      if multi_level {
        let mut cur_z: Option<i32> = None;
        let mut cur_y = 0usize;
        for line in &remaining_lines {
          if let Some(rest) = line.strip_prefix("LEVEL ") {
            cur_z = rest.trim().parse().ok();
            cur_y = 0;
          } else if let Some(z) = cur_z
            && let Some(lvl) = canvas.levels.get_mut(&z)
            && cur_y < height
          {
            let mut toks = line.split_whitespace();
            for x in 0..width {
              let tile_tok = toks.next().unwrap_or("Grass");
              let obj_tok = toks.next().unwrap_or("-");
              lvl.tiles[cur_y][x] = Tile::from_save(tile_tok).unwrap_or(lvl.default_tile);
              lvl.objects[cur_y][x] = ObjectTemplate::from_save(obj_tok);
            }
            cur_y += 1;
          }
        }
      } else if let Some(lvl) = canvas.levels.get_mut(&0) {
        let all_toks: Vec<&str> =
          remaining_lines.iter().flat_map(|l| l.split_whitespace()).collect();
        let mut data_idx = 0;
        for y in 0..h.min(height) {
          for x in 0..w.min(width) {
            let tile_tok = all_toks.get(data_idx).copied().unwrap_or("Grass");
            data_idx += 1;
            let obj_tok = all_toks.get(data_idx).copied().unwrap_or("-");
            data_idx += 1;
            lvl.tiles[y][x] = Tile::from_save(tile_tok).unwrap_or(Tile::Grass);
            lvl.objects[y][x] = ObjectTemplate::from_save(obj_tok);
          }
        }
      }

      if let Some(markers_text) = marker_section {
        for line in markers_text.lines() {
          let mut parts = line.split_whitespace();
          let x = parts.next().and_then(|s| s.parse::<usize>().ok());
          let y = parts.next().and_then(|s| s.parse::<usize>().ok());
          let third = parts.next();
          let (z, name) = match third.and_then(|s| s.parse::<i32>().ok()) {
            Some(z_val) => (z_val, parts.next()),
            None => (0i32, third)
          };
          if let (Some(x), Some(y), Some(name)) = (x, y, name)
            && x < width
            && y < height
            && let Some(lvl) = canvas.levels.get_mut(&z)
          {
            lvl.markers[y][x] = Some(name.to_string());
          }
        }
      }
    })
    .is_some()
}

fn id_tile(t: Tile) -> UiId { ui_id("le_tile", t as u16 as usize) }
fn id_obj(o: Option<ObjectTemplate>) -> UiId { ui_id("le_obj", o.map_or(0, |o| o as u8 as usize + 1)) }
fn id_mode(i: usize) -> UiId { ui_id("le_mode", i) }
fn id_edge(b: EdgeResizeButton) -> UiId {
  let side = match b.side {
    EdgeSide::Left => 0,
    EdgeSide::Right => 1,
    EdgeSide::Top => 2,
    EdgeSide::Bottom => 3
  };
  ui_id("le_edge", side * 2 + (b.action == EdgeAction::Expand) as usize)
}
fn id_save_action(a: SaveUiAction) -> UiId {
  ui_id("le_save", match a {
    SaveUiAction::SaveNow => 0,
    SaveUiAction::ToggleLoadPicker => 1,
    SaveUiAction::New => 2
  })
}
const ID_SAVE_NAME: &str = "le_save_name";
const ID_MARKER: &str = "le_marker";

const MODES: [(ToolMode, &str); 7] = [
  (ToolMode::Draw, "[D]raw"),
  (ToolMode::Bucket, "[B]ucket"),
  (ToolMode::RectOutline, "[R]ect"),
  (ToolMode::RectFill, "[F]ill"),
  (ToolMode::Copy, "[C]opy"),
  (ToolMode::Move, "[M]ove"),
  (ToolMode::Paste, "[Paste]")
];

const EDGES: [EdgeSide; 4] = [EdgeSide::Left, EdgeSide::Right, EdgeSide::Top, EdgeSide::Bottom];

fn marker_entries(canvas: &EditorCanvas) -> Vec<(usize, usize, i32, String)> {
  let mut entries: Vec<(usize, usize, i32, String)> = Vec::new();
  for (&z, lvl) in canvas.levels.iter() {
    for (y, row) in lvl.markers.iter().enumerate() {
      for (x, marker) in row.iter().enumerate() {
        if let Some(name) = marker {
          entries.push((x, y, z, name.clone()));
        }
      }
    }
  }
  entries.sort_by(|a, b| a.3.cmp(&b.3).then(a.2.cmp(&b.2)).then(a.1.cmp(&b.1)).then(a.0.cmp(&b.0)));
  entries
}

fn label(t: impl Into<String>, size: f32, color: Color) -> Node { Node::text(t, size, color) }

// ---------------------------------------------------------------------------
// The editor
// ---------------------------------------------------------------------------

pub struct LevelEditor {
  state: EditorState,
  canvas: EditorCanvas,
  origin: CanvasGridOrigin,
  current_z: CurrentZ,
  undo: UndoStack,
  pan: PanState,
  save_name: SaveNameInput,
  marker_input: MarkerInput,
  picker: LoadPickerState,
  marker_list: MarkerListState,
  hold: ResizeHoldState,
  wfc: Option<WfcPreview>,
  camera: View,
  zoom: f32,
  sidebar_scroll: f32,
  visuals: Visuals
}

impl LevelEditor {
  pub fn new(images: &mut Images) -> Self {
    LevelEditor {
      state: EditorState {
        tool: ToolMode::Draw,
        selected_tile: Tile::Wall,
        selected_object: None,
        drag_start: None,
        paste_drag_offset: None,
        clipboard: None,
        pattern_size: DEFAULT_PATTERN_SIZE,
        output_mult: 1
      },
      canvas: EditorCanvas { levels: BTreeMap::from([(0, CanvasLevel::new(INITIAL_CANVAS_W, INITIAL_CANVAS_H, Tile::Grass))]) },
      origin: CanvasGridOrigin { x: 0, y: 0 },
      current_z: CurrentZ(0),
      undo: UndoStack(Vec::new()),
      pan: PanState { active: false, cursor_origin: Vec2::ZERO, camera_origin: Vec2::ZERO },
      save_name: SaveNameInput::default(),
      marker_input: MarkerInput::default(),
      picker: LoadPickerState { open: false, refresh_requested: false },
      marker_list: MarkerListState { open: false, needs_refresh: false },
      hold: ResizeHoldState { active: None, held_for: 0.0, repeat_accum: 0.0 },
      wfc: None,
      camera: View { origin: Vec2::new(-260.0, -60.0), zoom: 1.0 },
      zoom: 1.0,
      sidebar_scroll: 0.0,
      visuals: Visuals::new(images)
    }
  }

  pub fn frame(&mut self, cx: &mut Cx) {
    let input = &cx.input;
    self.ui_actions(input, &cx.ui, cx.dt);
    self.save_name.0.handle(input, |c| c.is_alphanumeric() || c == '_' || c == '-');
    self.marker_input.0.handle(input, |c| !c.is_whitespace());
    self.camera_input(input, cx.size);
    let typing = self.save_name.0.focused || self.marker_input.0.focused;
    if !typing {
      self.tool_keys(input);
      self.undo_key(input);
      self.export_prefab(input);
      self.marker_list_toggle(input);
      if input.pressed(KeyCode::KeyG) {
        self.generate_wfc();
      }
    }
    self.save_load_hotkeys(input);
    self.eyedropper(input);
    self.canvas_interact(input, cx.ui.over_ui);
    self.draw(cx);
    self.build_ui(cx);
  }

  /// RMB drag pans; wheel zooms around the cursor; RMB + wheel changes z.
  fn camera_input(&mut self, input: &Input, size: Vec2) {
    let _ = size;
    let Some(c) = input.cursor else { return };
    if c.x < PAL_CELL * PALETTE_COLS as f32 + 16.0 {
      return;
    }
    if input.mouse.pressed(MouseButton::Right) {
      self.pan = PanState { active: true, cursor_origin: c, camera_origin: self.camera.origin };
    }
    if input.mouse.released(MouseButton::Right) {
      self.pan.active = false;
    }
    if self.pan.active {
      self.camera.origin = self.pan.camera_origin - (c - self.pan.cursor_origin) / self.camera.zoom;
    }
    if input.scroll.y != 0.0 {
      if input.mouse.held(MouseButton::Right) {
        let z = self.current_z.0 + input.scroll.y.signum() as i32;
        self.canvas.ensure_z(z);
        self.current_z.0 = z;
      } else {
        let world = self.camera.to_world(c);
        self.zoom = (self.zoom * (1.0 - input.scroll.y * 0.1)).clamp(0.15, 8.0);
        self.camera.zoom = 1.0 / self.zoom;
        self.camera.origin = world - c / self.camera.zoom;
      }
    }
  }

  fn generate_wfc(&mut self) {
    let Some(lvl) = self.canvas.levels.get(&self.current_z.0) else { return };
    let (cw, ch) = (self.canvas.width(), self.canvas.height());
    let (ow, oh) = (INITIAL_CANVAS_W as u32 * self.state.output_mult, INITIAL_CANVAS_H as u32 * self.state.output_mult);
    let input_grid = Grid::new_fn(coord_2d::Size::new(cw as u32, ch as u32), |c| encode_cell(lvl.tiles[c.y as usize][c.x as usize], lvl.objects[c.y as usize][c.x as usize]));
    use wfc::orientation::Orientation::*;
    let patterns = OverlappingPatterns::new(input_grid, NonZeroU32::new(self.state.pattern_size).unwrap(), &[
      Original,
      Clockwise90,
      Clockwise180,
      Clockwise270,
      DiagonallyFlipped,
      DiagonallyFlippedClockwise90,
      DiagonallyFlippedClockwise180,
      DiagonallyFlippedClockwise270
    ]);
    let stats = patterns.global_stats();
    let mut rng = rand::thread_rng();
    let run = RunOwn::new(coord_2d::Size::new(ow, oh), &stats, &mut rng);
    match NumTimes(20).retry(run, &mut rng) {
      Ok(wave) => {
        let wave: Wave = wave;
        let cells = (0..oh)
          .flat_map(|y| (0..ow).map(move |x| (x, y)))
          .map(|(x, y)| {
            let cell = wave.grid().get(coord_2d::Coord::new(x as i32, y as i32)).unwrap();
            cell.chosen_pattern_id().ok().map(|id| decode_cell(*patterns.pattern_top_left_value(id))).unwrap_or((None, None))
          })
          .collect();
        self.wfc = Some(WfcPreview { w: ow, h: oh, cells });
        crate::log_info!("WFC generated {ow}x{oh} output (pattern_size={})", self.state.pattern_size);
      }
      Err(_) => crate::log_info!("WFC generation failed after retries")
    }
  }

  fn cell_sprites(&self, pass: &mut Pass, pos: Vec2, tile: Tile, obj: Option<ObjectTemplate>, alpha: f32) {
    let (img, color) = self.visuals.tiles[tile as u16 as usize];
    let s = match img {
      Some(i) => Sprite::new(Tex::Image(i), pos, Vec2::splat(CELL), Shade::Tint(Color::WHITE)),
      None => Sprite::rect(pos, Vec2::splat(CELL), color)
    };
    pass.sprite(0.0, Sprite { alpha, ..s });
    if let Some(o) = obj {
      pass.sprite(0.5, Sprite { alpha, ..Sprite::new(Tex::Image(self.visuals.objects[o as u8 as usize]), pos, Vec2::splat(CELL), Shade::Tint(Color::WHITE)) });
    }
  }

  fn draw(&self, cx: &mut Cx) {
    cx.gfx.clear = Color::srgb(0.08, 0.08, 0.1);
    let pass = cx.gfx.pass(Target::Screen, None, self.camera);
    let (w, h) = (self.canvas.width(), self.canvas.height());
    let z = self.current_z.0;
    // Only cells on screen.
    let vmin = self.camera.origin;
    let vmax = self.camera.to_world(cx.size);
    let (gx0, gy0) = world_to_grid_unbounded(vmin);
    let (gx1, gy1) = world_to_grid_unbounded(vmax);
    if let Some(lvl) = self.canvas.levels.get(&z) {
      for y in (gy0 - self.origin.y).max(0)..(gy1 - self.origin.y + 1).min(h as i32) {
        for x in (gx0 - self.origin.x).max(0)..(gx1 - self.origin.x + 1).min(w as i32) {
          let (x, y) = (x as usize, y as usize);
          let pos = grid_to_world(x, y, self.origin);
          self.cell_sprites(pass, pos, lvl.tiles[y][x], lvl.objects[y][x], 1.0);
          if let Some(m) = &lvl.markers[y][x] {
            pass.text(1.0, pos + Vec2::new(-CELL / 2.0, 0.0), abbreviate_marker(m), 8.0, marker_color(m));
          }
        }
      }
    }
    // Drag / paste previews.
    let cursor = cx.input.cursor.map(|c| self.camera.to_world(c));
    let cell_at = |c: Vec2| world_to_grid(c, &self.canvas, self.origin).map(|(x, y)| (self.origin.x + x as i32, self.origin.y + y as i32));
    let mut preview = |tl: (i32, i32), pw: usize, ph: usize, color: Color| {
      let a = grid_coord_to_world(tl.0, tl.1) - Vec2::splat(CELL / 2.0);
      pass.rect(2.0, a, Vec2::new(pw as f32, ph as f32) * STEP, color);
    };
    if self.state.tool == ToolMode::Paste
      && let Some(clip) = &self.state.clipboard
    {
      let tl = match (cursor.and_then(cell_at), self.state.paste_drag_offset) {
        (Some(p), Some(o)) => (p.0 - o.0, p.1 - o.1),
        _ => clip.source.top_left()
      };
      let color = if clip.mode == ClipboardMode::Move { Color::srgba(1.0, 0.5, 0.1, 0.3) } else { Color::srgba(0.2, 0.6, 1.0, 0.3) };
      preview(tl, clip.width(), clip.height(), color);
    } else if let (Some(start), Some(end)) = (self.state.drag_start, cursor.and_then(cell_at)) {
      let (x1, y1, x2, y2) = selection_rect((start.0, start.1), end);
      let color = match self.state.tool {
        ToolMode::RectOutline | ToolMode::RectFill => Color::srgba(1.0, 1.0, 0.0, 0.3),
        _ => Color::srgba(0.2, 0.6, 1.0, 0.3)
      };
      preview((x1, y1), (x2 - x1 + 1) as usize, (y2 - y1 + 1) as usize, color);
    }
    // WFC output to the right of the canvas.
    if let Some(p) = &self.wfc {
      let left = grid_coord_to_world(self.origin.x + w as i32, self.origin.y) - Vec2::splat(CELL / 2.0) + Vec2::new(40.0, 0.0);
      for (i, (tile, obj)) in p.cells.iter().enumerate() {
        let (x, y) = ((i as u32 % p.w) as f32, (i as u32 / p.w) as f32);
        let pos = left + (Vec2::new(x, y) + 0.5) * CELL;
        match tile {
          Some(t) => self.cell_sprites(pass, pos, *t, *obj, 1.0),
          None => pass.sprite(0.0, Sprite::rect(pos, Vec2::splat(CELL), Color::BLACK))
        }
      }
      let _ = p.h;
    }
  }

  fn tool_keys(&mut self, input: &Input) {
    let keys = &input.keys;
    let LevelEditor { state, save_name, marker_input, .. } = self;
    if !save_name.0.focused && !marker_input.0.focused {
      if keys.pressed(KeyCode::KeyD) {
        state.tool = ToolMode::Draw;
        state.drag_start = None;
        state.paste_drag_offset = None;
      }
      if keys.pressed(KeyCode::KeyB) {
        state.tool = ToolMode::Bucket;
        state.drag_start = None;
        state.paste_drag_offset = None;
      }
      if keys.pressed(KeyCode::KeyR) {
        state.tool = ToolMode::RectOutline;
        state.drag_start = None;
        state.paste_drag_offset = None;
      }
      if keys.pressed(KeyCode::KeyF) {
        state.tool = ToolMode::RectFill;
        state.drag_start = None;
        state.paste_drag_offset = None;
      }
      if keys.pressed(KeyCode::KeyC)
        && !keys.held(KeyCode::ControlLeft)
        && !keys.held(KeyCode::ControlRight)
      {
        state.tool = ToolMode::Copy;
        state.drag_start = None;
        state.paste_drag_offset = None;
      }
      if keys.pressed(KeyCode::KeyM) {
        state.tool = ToolMode::Move;
        state.drag_start = None;
        state.paste_drag_offset = None;
      }
      if keys.pressed(KeyCode::Escape) {
        state.tool = ToolMode::Draw;
        state.drag_start = None;
        state.paste_drag_offset = None;
      }
      if keys.pressed(KeyCode::Comma) {
        state.pattern_size = (state.pattern_size - 1).max(2);
      }
      if keys.pressed(KeyCode::Period) || keys.pressed(KeyCode::Slash) {
        state.pattern_size = state.pattern_size.saturating_add(1);
      }
    }
  }

  fn undo_key(&mut self, input: &Input) {
    let keys = &input.keys;
    let LevelEditor { canvas, origin, undo, save_name, marker_input, .. } = self;
    let ctrl = keys.held(KeyCode::ControlLeft) || keys.held(KeyCode::ControlRight);
    if !save_name.0.focused
      && !marker_input.0.focused
      && (keys.pressed(KeyCode::KeyU) || (ctrl && keys.pressed(KeyCode::KeyZ)))
    {
      if let Some((levels, undo_origin)) = undo.0.pop() {
        canvas.levels = levels;
        
        *origin = undo_origin;
      }
    }
  }

  fn save_load_hotkeys(&mut self, input: &Input) {
    let keys = &input.keys;
    let LevelEditor { canvas, origin, save_name, picker, .. } = self;
    let ctrl = keys.held(KeyCode::ControlLeft) || keys.held(KeyCode::ControlRight);
    if ctrl && keys.pressed(KeyCode::KeyS) {
      if let Some(path) = save_canvas(&canvas, *origin, &save_name.0.text) {
        crate::log_info!("Saved to {path}");
        picker.refresh_requested = picker.open;
      }
    }
    if ctrl && keys.pressed(KeyCode::KeyO) {
      picker.open = !picker.open;
      picker.refresh_requested = picker.open;
    }
  }

  fn eyedropper(&mut self, input: &Input) {
    let (keys, mouse) = (&input.keys, &input.mouse);
    let cursor_w = input.cursor.map(|c| self.camera.to_world(c));
    let LevelEditor { state, canvas, origin, current_z, marker_input, .. } = self;
    let pick = (keys.held(KeyCode::AltLeft) && mouse.pressed(MouseButton::Left))
      || mouse.pressed(MouseButton::Middle);
    if pick {
      if let Some((gx, gy)) = cursor_w
        .and_then(|cursor| world_to_grid(cursor, &canvas, *origin))
      {
        if let Some(lvl) = canvas.levels.get(&current_z.0) {
          state.selected_tile = lvl.tiles[gy][gx];
          state.selected_object = lvl.objects[gy][gx];
          marker_input.0.text = lvl.markers[gy][gx].clone().unwrap_or_default();
        }
      }
    }
  }

  fn export_prefab(&mut self, input: &Input) {
    let keys = &input.keys;
    let LevelEditor { canvas, current_z, save_name, marker_input, .. } = self;
    let ctrl = keys.held(KeyCode::ControlLeft) || keys.held(KeyCode::ControlRight);
    if !save_name.0.focused
      && !marker_input.0.focused
      && keys.pressed(KeyCode::KeyE)
      && !ctrl
      && let Some(lvl) = canvas.levels.get(&current_z.0)
    {
      let mut chars_used = HashMap::<u16, char>::new();
      let mut next_char = b'a';

      for row in &lvl.tiles {
        for &tile in row {
          chars_used.entry(tile as u16).or_insert_with(|| {
            let c = next_char as char;
            next_char += 1;
            if next_char == b'{' {
              next_char = b'A';
            }
            c
          });
        }
      }

      let mut layout = String::new();
      for row in &lvl.tiles {
        for &tile in row {
          layout.push(chars_used[&(tile as u16)]);
        }
        layout.push('\n');
      }

      let mut assocs = String::from("// Associations:\n");
      let mut sorted: Vec<_> = chars_used.iter().collect();
      sorted.sort_by_key(|(_, c)| **c);
      for (disc, ch) in &sorted {
        if let Ok(t) = Tile::try_from(**disc) {
          assocs.push_str(&format!("// '{}' => Tile::{:?}\n", ch, t));
        }
      }

      let mut markers_out = String::new();
      let height = canvas.height();
      let width = canvas.width();
      for y in 0..height {
        for x in 0..width {
          if let Some(name) = &lvl.markers[y][x] {
            markers_out.push_str(&format!("// marker({x}, {y}) = \"{name}\"\n"));
          }
        }
      }

      let out = format!("{}\n{}{}", layout, assocs, markers_out);
      match storage::write(".", "editor_export.txt", out.as_bytes()) {
        Ok(p) => crate::log_info!("Exported to {p}"),
        Err(e) => crate::log_error!("export failed: {e}")
      }
    }
  }

  fn marker_list_toggle(&mut self, input: &Input) {
    let keys = &input.keys;
    let LevelEditor { save_name, marker_input, marker_list, .. } = self;
    if !save_name.0.focused && !marker_input.0.focused && keys.pressed(KeyCode::KeyK) {
      marker_list.open = !marker_list.open;
      marker_list.needs_refresh = marker_list.open;
    }
  }

  fn canvas_interact(&mut self, input: &Input, over_ui: bool) {
    let mouse = &input.mouse;
    let cursor_w = input.cursor.map(|c| self.camera.to_world(c));
    let LevelEditor { state, canvas, origin, current_z, undo, pan, marker_input, .. } = self;
    if !pan.active
      && !over_ui
      && let Some(cursor) = cursor_w
    {
      let grid_pos = world_to_grid(cursor, &canvas, *origin);
      let grid_coord =
        grid_pos.map(|(x, y)| (origin.x + x as i32, origin.y + y as i32, current_z.0));
      let width = canvas.width();
      let height = canvas.height();
      let z = current_z.0;
      let paint_marker = (!marker_input.0.text.is_empty()).then(|| marker_input.0.text.clone());

      match state.tool {
        ToolMode::Draw => {
          if (mouse.held(MouseButton::Left) || mouse.pressed(MouseButton::Left))
            && let Some((gx, gy)) = grid_pos
          {
            if mouse.pressed(MouseButton::Left) {
              push_undo(&canvas, *origin, undo);
            }
            canvas.place_tile(
              gx,
              gy,
              z,
              state.selected_tile,
              state.selected_object,
              paint_marker.clone()
            );
          }
        }
        ToolMode::Bucket => {
          if mouse.pressed(MouseButton::Left)
            && let Some((gx, gy)) = grid_pos
          {
            let target =
              canvas.levels.get(&z).map(|l| l.tiles[gy][gx]).unwrap_or(Tile::Air);
            if target != state.selected_tile {
              push_undo(&canvas, *origin, undo);
              flood_fill_same_tile_type(
                canvas,
                gx,
                gy,
                z,
                target,
                state.selected_tile,
                state.selected_object,
                paint_marker
              );
            }
          }
        }
        ToolMode::RectOutline | ToolMode::RectFill => {
          if mouse.pressed(MouseButton::Left) {
            state.drag_start = grid_coord;
          }
          if mouse.released(MouseButton::Left)
            && let (Some(start), Some(end)) = (state.drag_start, grid_coord)
          {
            push_undo(&canvas, *origin, undo);
            let (x1, y1, x2, y2) = selection_rect((start.0, start.1), (end.0, end.1));
            let (z1, z2) = (start.2.min(end.2), start.2.max(end.2));
            let filled = state.tool == ToolMode::RectFill;
            for gz in z1..=z2 {
              canvas.ensure_z(gz);
            }
            for gz in z1..=z2 {
              for gy in y1..=y2 {
                for gx in x1..=x2 {
                  let x_edge = gx == x1 || gx == x2;
                  let y_edge = gy == y1 || gy == y2;
                  let z_edge = gz == z1 || gz == z2;
                  let on_wire = (x_edge as u8 + y_edge as u8 + z_edge as u8) >= 2;
                  if filled || on_wire {
                    let (ix, iy) = grid_to_index(gx, gy, *origin);
                    canvas.place_tile(
                      ix,
                      iy,
                      gz,
                      state.selected_tile,
                      state.selected_object,
                      paint_marker.clone()
                    );
                  }
                }
              }
            }
            state.drag_start = None;
          }
        }
        ToolMode::Copy | ToolMode::Move => {
          if mouse.pressed(MouseButton::Left)
            && let Some((gx, gy)) = grid_pos
          {
            state.drag_start = Some((origin.x + gx as i32, origin.y + gy as i32, z));
            state.paste_drag_offset = None;
          }
          if mouse.released(MouseButton::Left)
            && let (Some(start), Some((end_x, end_y))) = (
              state.drag_start,
              grid_pos.map(|(gx, gy)| (origin.x + gx as i32, origin.y + gy as i32))
            )
          {
            let source = ClipboardSource::from_points((start.0, start.1), (end_x, end_y));
            let (z1, z2) = (start.2.min(z), start.2.max(z));
            let mode = if state.tool == ToolMode::Move {
              ClipboardMode::Move
            } else {
              ClipboardMode::Copy
            };
            let mut layers = Vec::new();
            for gz in z1..=z2 {
              let mut clip_tiles = Vec::new();
              let mut clip_objects = Vec::new();
              let mut clip_markers = Vec::new();
              for gy in source.y1..=source.y2 {
                let mut row_t = Vec::new();
                let mut row_o = Vec::new();
                let mut row_m = Vec::new();
                for gx in source.x1..=source.x2 {
                  let (ix, iy) = grid_to_index(gx, gy, *origin);
                  let (tile, obj, marker) = canvas
                    .levels
                    .get(&gz)
                    .map(|lvl| {
                      (lvl.tiles[iy][ix], lvl.objects[iy][ix], lvl.markers[iy][ix].clone())
                    })
                    .unwrap_or((Tile::Air, None, None));
                  row_t.push(tile);
                  row_o.push(obj);
                  row_m.push(marker);
                }
                clip_tiles.push(row_t);
                clip_objects.push(row_o);
                clip_markers.push(row_m);
              }
              layers.push(ClipboardLayer {
                tiles: clip_tiles,
                objects: clip_objects,
                markers: clip_markers
              });
            }
            state.clipboard =
              Some(Clipboard { layers, source, source_z1: z1, source_z2: z2, mode });
            state.tool = ToolMode::Paste;
            state.drag_start = None;
            state.paste_drag_offset = None;
          }
        }
        ToolMode::Paste => {
          if mouse.pressed(MouseButton::Left)
            && let (Some(point), Some(clip)) = (grid_coord, state.clipboard.clone())
          {
            state.paste_drag_offset =
              Some(clip.source.offset_from((point.0, point.1)).unwrap_or((0, 0)));
          }
          if mouse.released(MouseButton::Left)
            && let (Some(point), Some(offset), Some(clip)) =
              (grid_coord, state.paste_drag_offset, state.clipboard.clone())
          {
            let top_left = (point.0 - offset.0, point.1 - offset.1);
            let dest_z1 = point.2;
            push_undo(&canvas, *origin, undo);
            if clip.mode == ClipboardMode::Move {
              for gz in clip.source_z1..=clip.source_z2 {
                for gy in clip.source.y1..=clip.source.y2 {
                  for gx in clip.source.x1..=clip.source.x2 {
                    if let Some((ix, iy)) =
                      grid_coord_to_canvas_index(gx, gy, *origin, width, height)
                      && let Some(lvl) = canvas.levels.get_mut(&gz)
                    {
                      let fill = lvl.default_tile;
                      lvl.tiles[iy][ix] = fill;
                      lvl.objects[iy][ix] = None;
                      lvl.markers[iy][ix] = None;
                    }
                  }
                }
              }
            }
            for dz in 0..clip.depth() {
              canvas.ensure_z(dest_z1 + dz);
            }
            for (dz, layer) in clip.layers.iter().enumerate() {
              let gz = dest_z1 + dz as i32;
              for (dy, row) in layer.tiles.iter().enumerate() {
                for (dx, &tile) in row.iter().enumerate() {
                  let gx = top_left.0 + dx as i32;
                  let gy = top_left.1 + dy as i32;
                  if let Some((ix, iy)) =
                    grid_coord_to_canvas_index(gx, gy, *origin, width, height)
                    && let Some(lvl) = canvas.levels.get_mut(&gz)
                  {
                    lvl.tiles[iy][ix] = tile;
                    lvl.objects[iy][ix] = layer.objects[dy][dx];
                    lvl.markers[iy][ix] = layer.markers[dy][dx].clone();
                  }
                }
              }
            }
            state.tool = ToolMode::Draw;
            state.drag_start = None;
            state.paste_drag_offset = None;
          }
          if mouse.released(MouseButton::Left) {
            state.paste_drag_offset = None;
          }
        }
      }
    }
  }

  fn ui_actions(&mut self, input: &Input, ui: &Ui, dt: f32) {
    let (mouse, scroll) = (&input.mouse, input.scroll);
    let LevelEditor { state, canvas, origin, current_z, undo, save_name, marker_input, picker, hold, wfc, camera, sidebar_scroll, .. } = self;
    // Sidebar scrolling (wheel over the palette column).
    if let Some(c) = input.cursor
      && c.x < PAL_CELL * PALETTE_COLS as f32 + 16.0
    {
      *sidebar_scroll = (*sidebar_scroll - scroll.y * 40.0).max(0.0);
    }
    if mouse.pressed(MouseButton::Left) {
      let clicked = ui.clicked;
      save_name.0.focused = clicked == Some(ui_id(ID_SAVE_NAME, 0));
      marker_input.0.focused = clicked == Some(ui_id(ID_MARKER, 0));
    }
    if let Some(id) = ui.clicked {
      for t in Tile::all() {
        if id == id_tile(t) {
          state.selected_tile = t;
        }
      }
      for o in std::iter::once(None).chain(ObjectTemplate::all().map(Some)) {
        if id == id_obj(o) {
          state.selected_object = o;
        }
      }
      for (i, (m, _)) in MODES.iter().enumerate() {
        if id == id_mode(i) && (*m != ToolMode::Paste || state.clipboard.is_some()) {
          state.tool = *m;
          state.drag_start = None;
          state.paste_drag_offset = None;
        }
      }
      if id == id_save_action(SaveUiAction::SaveNow) {
        if let Some(path) = save_canvas(&canvas, *origin, &save_name.0.text) {
          crate::log_info!("Saved to {path}");
        }
      } else if id == id_save_action(SaveUiAction::ToggleLoadPicker) {
        picker.open = !picker.open;
      } else if id == id_save_action(SaveUiAction::New) {
        push_undo(&canvas, *origin, undo);
        canvas.levels.clear();
        canvas.levels.insert(0, CanvasLevel::new(INITIAL_CANVAS_W, INITIAL_CANVAS_H, Tile::Grass));
        origin.x = 0;
        origin.y = 0;
        current_z.0 = 0;
        save_name.0.text.clear();
        save_name.0.focused = false;
      }
      if picker.open {
        for name in storage::list(SAVE_DIR, "txt") {
          if id == ui_id("le_load", name.len() * 7919 + name.bytes().map(usize::from).sum::<usize>())
            && load_canvas_from_file(&name, canvas, origin, current_z, undo)
          {
            save_name.0.text = name.trim_end_matches(".txt").to_string();
            crate::log_info!("Loaded {name}");
            picker.open = false;
          }
        }
      }
      for (i, (x, y, z, _)) in marker_entries(&canvas).into_iter().enumerate() {
        if id == ui_id("le_marker_item", i) {
          let world = grid_to_world(x, y, *origin);
          camera.origin = world - Vec2::new(600.0, 400.0) / camera.zoom;
          current_z.0 = z;
        }
      }
    }
    // Edge resize buttons repeat while held.
    let pressed = if mouse.held(MouseButton::Left) {
      EDGES.iter().flat_map(|&side| {
        [EdgeAction::Expand, EdgeAction::Contract].map(|action| EdgeResizeButton { side, action })
      })
      .find(|b| ui.is_hovered(id_edge(*b)))
    } else {
      None
    };
    if let Some(button) = pressed {
      if hold.active != Some(button) {
        hold.active = Some(button);
        hold.held_for = 0.0;
        hold.repeat_accum = 0.0;
        push_undo(&canvas, *origin, undo);
        if button.action == EdgeAction::Expand {
          *wfc = None;
        }
        canvas.resize_edge(button.side, button.action, origin);
      } else {
        let dt = dt;
        hold.held_for += dt;
        if hold.held_for >= RESIZE_HOLD_INITIAL_DELAY {
          hold.repeat_accum += dt;
          while hold.repeat_accum >= RESIZE_HOLD_REPEAT {
            push_undo(&canvas, *origin, undo);
            if button.action == EdgeAction::Expand {
              *wfc = None;
            }
            canvas.resize_edge(button.side, button.action, origin);
            hold.repeat_accum -= RESIZE_HOLD_REPEAT;
          }
        }
      }
    } else {
      hold.active = None;
      hold.held_for = 0.0;
      hold.repeat_accum = 0.0;
    }
  }

  fn build_ui(&mut self, cx: &mut Cx) {
    let ui = &cx.ui;
    let LevelEditor { state, canvas, origin, current_z, save_name, marker_input, picker, marker_list, sidebar_scroll, visuals, .. } = self;
    let border_off = Color::srgba(0.3, 0.3, 0.3, 1.0);
    // ---- left palette ----
    let mut palette = Node::col().pad(4.0).gap(0.0).w(Val::Px(PAL_CELL * PALETTE_COLS as f32 + 8.0));
    palette = palette.child(label("Tiles", 12.0, Color::srgb(0.9, 0.9, 0.5)));
    let tiles: Vec<Tile> = Tile::all().collect();
    for chunk in tiles.chunks(PALETTE_COLS) {
      let mut row = Node::row();
      for &t in chunk {
        let (img, color) = visuals.tiles[t as u16 as usize];
        let selected = t == state.selected_tile;
        let mut cell = Node::col()
          .id(id_tile(t))
          .w(Val::Px(PAL_CELL))
          .h(Val::Px(PAL_CELL))
          .border(1.0, if selected { Color::srgb(1.0, 1.0, 0.0) } else { border_off })
          .bg(if img.is_some() { Color::BLACK } else { color });
        if let Some(img) = img {
          cell = cell.child(Node::image(img, PAL_CELL - 2.0, PAL_CELL - 2.0));
        }
        row = row.child(cell);
      }
      palette = palette.child(row);
    }
    palette = palette.child(Node::col().pad_xy(0.0, 6.0).child(label("Objects", 12.0, Color::srgb(0.5, 0.9, 0.5))));
    for o in std::iter::once(None).chain(ObjectTemplate::all().map(Some)) {
      let selected = o == state.selected_object;
      palette = palette.child(
        Node::row()
          .id(id_obj(o))
          .pad_xy(4.0, 1.0)
          .border(1.0, if selected { Color::srgb(0.0, 1.0, 0.5) } else { border_off })
          .bg(if ui.is_hovered(id_obj(o)) { Color::srgba(0.22, 0.22, 0.3, 1.0) } else { Color::srgba(0.15, 0.15, 0.2, 1.0) })
          .child(label(o.map_or("none", |t| t.label()), 11.0, Color::srgb(0.8, 0.8, 0.8)))
      );
    }
    palette = palette
      .child(Node::col().pad_xy(0.0, 6.0).child(label("Markers", 12.0, Color::srgb(0.3, 0.9, 1.0))))
      .child(marker_input.0.node(ui_id(ID_MARKER, 0), "(type name)", PAL_CELL * PALETTE_COLS as f32 - 4.0));
    let sidebar = Node::col()
      .absolute(Inset { left: Some(0.0), top: Some(0.0), bottom: Some(0.0), ..Default::default() })
      .w(Val::Px(PAL_CELL * PALETTE_COLS as f32 + 16.0))
      .bg(Color::srgba(0.06, 0.06, 0.08, 0.85))
      .clip()
      .child(palette.absolute(Inset { left: Some(0.0), top: Some(-*sidebar_scroll), ..Default::default() }));

    // ---- tile preview popup ----
    let hovered_tile = Tile::all().find(|t| ui.is_hovered(id_tile(*t)));
    let preview = hovered_tile.map(|t| {
      let (img, color) = visuals.tiles[t as u16 as usize];
      let mut pic = Node::col().w(Val::Px(160.0)).h(Val::Px(160.0)).bg(if img.is_some() { Color::BLACK } else { color });
      if let Some(img) = img {
        pic = pic.child(Node::image(img, 160.0, 160.0));
      }
      Node::col()
        .absolute(Inset { left: Some(PAL_CELL * PALETTE_COLS as f32 + 24.0), top: Some(32.0), ..Default::default() })
        .align(Align::Center)
        .pad(6.0)
        .gap(6.0)
        .bg(Color::srgba(0.1, 0.1, 0.12, 0.95))
        .child(pic)
        .child(label(t.name(), 18.0, Color::srgb(0.9, 0.9, 0.9)))
    });

    // ---- mode bar ----
    let obj_name = state.selected_object.map(|t| t.label()).unwrap_or("none");
    let marker_str = if marker_input.0.text.is_empty() { "none" } else { &marker_input.0.text };
    let range_str = canvas.z_range().map(|(lo, hi)| format!("{lo}..{hi}")).unwrap_or_else(|| "-".into());
    let status = format!(
      "z:{} ({})  tile:{}  obj:{}  marker:{}  pat:{}  |  RMB drag:pan  wheel:zoom  RMB+wheel:z  U:undo G:gen K:markers E:export [,./]:pat Ctrl+S/O:save/load",
      current_z.0,
      range_str,
      state.selected_tile.name(),
      obj_name,
      marker_str,
      state.pattern_size
    );
    let mut mode_bar = Node::row()
      .absolute(Inset { left: Some(0.0), right: Some(0.0), bottom: Some(0.0), ..Default::default() })
      .justify(Justify::Center)
      .align(Align::Center)
      .pad(6.0)
      .gap(4.0)
      .bg(Color::srgba(0.05, 0.05, 0.07, 0.8));
    for (i, (m, l)) in MODES.iter().enumerate() {
      mode_bar = mode_bar.child(
        Node::row()
          .id(id_mode(i))
          .pad_xy(10.0, 4.0)
          .bg(Color::srgba(0.15, 0.15, 0.2, 0.9))
          .child(label(*l, 14.0, if *m == state.tool { Color::srgb(1.0, 1.0, 0.3) } else { Color::srgb(0.5, 0.5, 0.5) }))
      );
    }
    let mode_bar = Node::col()
      .absolute(Inset { left: Some(PAL_CELL * PALETTE_COLS as f32 + 16.0), right: Some(0.0), bottom: Some(0.0), ..Default::default() })
      .align(Align::Stretch)
      .child(mode_bar.absolute(Inset::default()).style(|s| s.absolute = None))
      .child(Node::row().pad_xy(8.0, 3.0).bg(Color::srgba(0.05, 0.05, 0.07, 0.8)).child(label(status, 12.0, Color::srgb(0.6, 0.6, 0.5))));

    // ---- right panel: save/load + edge resize ----
    let mut right = Node::col()
      .absolute(Inset { right: Some(12.0), top: Some(34.0), ..Default::default() })
      .gap(4.0)
      .pad(6.0)
      .bg(Color::srgba(0.08, 0.08, 0.1, 0.92))
      .child(save_name.0.node(ui_id(ID_SAVE_NAME, 0), "(unnamed)", 140.0))
      .child(
        Node::row()
          .gap(4.0)
          .child(button(ui, id_save_action(SaveUiAction::SaveNow), "Save", false))
          .child(button(ui, id_save_action(SaveUiAction::ToggleLoadPicker), "Load", picker.open))
          .child(button(ui, id_save_action(SaveUiAction::New), "New", false))
      );
    for (side, name) in EDGES.iter().zip(["L", "R", "T", "B"]) {
      let mut row = Node::row().gap(4.0).align(Align::Center).child(Node::col().w(Val::Px(12.0)).child(label(name, 11.0, Color::srgb(0.8, 0.8, 0.8))));
      for action in [EdgeAction::Expand, EdgeAction::Contract] {
        let b = EdgeResizeButton { side: *side, action };
        let bg = if action == EdgeAction::Expand { Color::srgba(0.15, 0.22, 0.16, 0.95) } else { Color::srgba(0.22, 0.15, 0.15, 0.95) };
        row = row.child(
          Node::col()
            .id(id_edge(b))
            .w(Val::Px(EDGE_BUTTON_SIZE))
            .h(Val::Px(EDGE_BUTTON_SIZE))
            .align(Align::Center)
            .justify(Justify::Center)
            .bg(bg)
            .child(label(edge_button_label(*side, action), 12.0, Color::srgb(0.95, 0.95, 0.95)))
        );
      }
      right = right.child(row);
    }
    let size = format!("{}x{} origin ({},{})", canvas.width(), canvas.height(), origin.x, origin.y);
    right = right.child(label(size, 11.0, Color::srgb(0.6, 0.6, 0.6)));

    let mut root = Node::col().w(Val::Percent(100.0)).h(Val::Percent(100.0)).child(sidebar).children(preview).child(mode_bar).child(right);

    if picker.open {
      let mut list = Node::col()
        .absolute(Inset { right: Some(12.0), top: Some(230.0), ..Default::default() })
        .w(Val::Px(260.0))
        .gap(2.0)
        .pad(6.0)
        .bg(Color::srgba(0.06, 0.06, 0.08, 0.95))
        .child(label(SAVE_DIR, 11.0, Color::srgb(0.85, 0.85, 0.7)));
      for name in storage::list(SAVE_DIR, "txt").into_iter().take(30) {
        let id = ui_id("le_load", name.len() * 7919 + name.bytes().map(usize::from).sum::<usize>());
        list = list.child(
          Node::row()
            .id(id)
            .w(Val::Percent(100.0))
            .pad_xy(4.0, 2.0)
            .bg(if ui.is_hovered(id) { Color::srgba(0.2, 0.2, 0.26, 0.95) } else { Color::srgba(0.14, 0.14, 0.18, 0.95) })
            .child(label(name, 10.0, Color::srgb(0.9, 0.9, 0.9)))
        );
      }
      root = root.child(list);
    }
    if marker_list.open {
      let mut list = Node::col()
        .absolute(Inset { right: Some(12.0), bottom: Some(70.0), ..Default::default() })
        .w(Val::Px(220.0))
        .gap(2.0)
        .pad(6.0)
        .bg(Color::srgba(0.06, 0.08, 0.12, 0.95))
        .child(label("Markers [K]", 11.0, Color::srgb(0.3, 0.9, 1.0)));
      for (i, (x, y, z, name)) in marker_entries(&canvas).into_iter().enumerate().take(40) {
        let (gx, gy) = (origin.x + x as i32, origin.y + y as i32);
        list = list.child(
          Node::row()
            .id(ui_id("le_marker_item", i))
            .pad_xy(4.0, 1.0)
            .bg(Color::srgba(0.1, 0.14, 0.18, 0.95))
            .child(label(format!("{name} ({gx},{gy},z{z})"), 10.0, Color::srgb(0.3, 0.9, 1.0)))
        );
      }
      root = root.child(list);
    }
    cx.ui.push(root);
  }
}

