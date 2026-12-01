//! Level editor (dev build, F2). Paint tiles/objects/markers on a multi-z
//! canvas, generate WFC variations (G), save/load canvases (editor_saves/) and
//! export prefab layouts (E).

use {crate::{engine::prelude::*,
             entities::{self, Object},
             sprites,
             tiles::{Tile, TileRenderMode},
             utils},
     super::{TOOL_LAYER, TextField, storage},
     enum_assoc::Assoc,
     grid_2d::Grid,
     num_enum::TryFromPrimitive,
     std::{collections::{BTreeMap, HashMap, VecDeque},
           num::NonZeroU32},
     wfc::{RunOwn, Wave,
           overlapping::OverlappingPatterns,
           retry::{NumTimes, RetryOwn}}};

mod ui;
pub use ui::{EditorCamera, LevelEditorPlugin};

pub(super) const CELL: f32 = 20.0;
pub(super) const STEP: f32 = CELL;
pub(super) const INITIAL_CANVAS_W: usize = 40;
pub(super) const INITIAL_CANVAS_H: usize = 40;
pub(super) const CANVAS_ORIGIN_X: f32 = -(INITIAL_CANVAS_W as f32 * STEP) / 2.0;
pub(super) const CANVAS_ORIGIN_Y: f32 = (INITIAL_CANVAS_H as f32 * STEP) / 2.0;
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
  #[assoc(label = "tree", object = Object::TREE)]
  Tree,
  #[assoc(label = "tree2", object = Object::TREE2)]
  Tree2,
  #[assoc(label = "boulder", object = Object::BOULDER)]
  Boulder,
  #[assoc(label = "door", object = Object::DOOR)]
  Door,
  #[assoc(label = "airlock_door", object = Object::AIRLOCK_DOOR)]
  AirlockDoor,
  #[assoc(label = "bed", object = Object::BED)]
  Bed,
  #[assoc(label = "table", object = Object::TABLE)]
  Table,
  #[assoc(label = "chair", object = Object::CHAIR)]
  Chair,
  #[assoc(label = "crafting_table", object = Object::CRAFTING_TABLE)]
  CraftingTable,
  #[assoc(label = "locker", object = Object::LOCKER)]
  Locker,
  #[assoc(label = "crate", object = Object::CRATE_OBJ)]
  Crate,
  #[assoc(label = "loot_chest", object = Object::LOOT_CHEST)]
  LootChest,
  #[assoc(label = "flight_console", object = Object::FLIGHT_CONSOLE)]
  FlightConsole,
  #[assoc(label = "loadout_console", object = Object::LOADOUT_CONSOLE)]
  LoadoutConsole,
  #[assoc(label = "space_cat", object = Object::SPACE_CAT)]
  SpaceCat,
  #[assoc(label = "thruster", object = Object::THRUSTER)]
  Thruster,
  #[assoc(label = "rat_soldier", object = Object::RAT_SOLDIER)]
  RatSoldier,
  #[assoc(label = "armored_rat_soldier", object = Object::ARMORED_RAT_SOLDIER)]
  ArmoredRatSoldier,
  #[assoc(label = "robot", object = Object::ROBOT)]
  Robot,
  #[assoc(label = "wack_robot", object = Object::WACK_ROBOT)]
  WackRobot,
  #[assoc(label = "alien_runner", object = Object::ALIEN_RUNNER)]
  AlienRunner,
  #[assoc(label = "lava_crab", object = Object::LAVA_CRAB)]
  LavaCrab,
  #[assoc(label = "mantis_alien", object = Object::MANTIS_ALIEN)]
  MantisAlien,
  #[assoc(label = "crab_alien", object = Object::CRAB_ALIEN)]
  CrabAlien,
  #[assoc(label = "mushroom_creature", object = Object::MUSHROOM_CREATURE)]
  MushroomCreature,
  #[assoc(label = "grenade_thrower", object = Object::GRENADE_THROWER)]
  GrenadeThrower,
  #[assoc(label = "gunman", object = Object::GUNMAN)]
  Gunman,
  #[assoc(label = "laser_sword", object = Object::LASER_SWORD)]
  LaserSword,
  #[assoc(label = "robot_dog", object = Object::ROBOT_DOG)]
  RobotDog,
  #[assoc(label = "turret", object = Object::TURRET)]
  Turret
}

impl ObjectTemplate {
  pub fn all() -> impl Iterator<Item = ObjectTemplate> {
    (0u8..).map_while(|i| ObjectTemplate::try_from(i).ok())
  }

  fn from_save(s: &str) -> Option<Self> { Self::all().find(|t| format!("{t:?}") == s) }

  pub fn sprite_spec(self) -> (&'static str, [f32; 3], [f32; 3]) {
    let obj = self.object();
    let glyph =
      entities::Has::<entities::Glyph>::get(&obj).expect("ObjectTemplate missing Glyph");
    let path = glyph.texture.expect("ObjectTemplate missing texture");
    let (pri, sec) = glyph.sprite_palette.expect("ObjectTemplate missing palette");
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

impl ToolMode {
  fn name(self) -> &'static str {
    match self {
      ToolMode::Draw => "Draw",
      ToolMode::Bucket => "Bucket",
      ToolMode::RectOutline => "Rect",
      ToolMode::RectFill => "Fill",
      ToolMode::Copy => "Copy",
      ToolMode::Move => "Move",
      ToolMode::Paste => "Paste"
    }
  }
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
// Resources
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

#[derive(Resource)]
pub(super) struct EditorCanvas {
  levels: BTreeMap<i32, CanvasLevel>
}

#[derive(Resource, Clone, Copy)]
pub(super) struct CurrentZ(i32);

#[derive(Resource)]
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

#[derive(Resource)]
pub(super) struct CameraZoom(f32);

#[derive(Resource)]
pub(super) struct PanState {
  active: bool,
  cursor_origin: Vec2,
  camera_origin: Vec3
}

#[derive(Resource, Clone)]
pub(super) struct TileImageCache(Vec<(Handle<Image>, Color)>);

#[derive(Clone)]
pub(super) struct ObjectVisualInfo {
  image: Option<Handle<Image>>,
  text: String,
  text_color: Color
}

#[derive(Resource)]
pub(super) struct ObjectVisualCache(Vec<ObjectVisualInfo>);

#[derive(Resource)]
pub(super) struct EditorTileset(sprites::TilesetInfo);

#[derive(Resource)]
pub(super) struct UndoStack(Vec<(BTreeMap<i32, CanvasLevel>, CanvasGridOrigin)>);

#[derive(Resource, Clone, Copy, PartialEq, Eq)]
pub(super) struct CanvasGridOrigin {
  x: i32,
  y: i32
}

#[derive(Resource)]
pub(super) struct SpawnedCanvasSize {
  width: usize,
  height: usize,
  origin_x: i32,
  origin_y: i32,
  z: i32
}

// ---------------------------------------------------------------------------
// Components
// ---------------------------------------------------------------------------

#[derive(Component)]
pub(super) struct CanvasCell(usize, usize);

#[derive(Component)]
pub(super) struct CanvasObjectSprite(usize, usize);

#[derive(Component)]
pub(super) struct CanvasObjectText(usize, usize);

#[derive(Component)]
pub(super) struct OutputChunk;

#[derive(Component)]
pub(super) struct DragPreview;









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






#[derive(Resource)]
pub(super) struct ResizeHoldState {
  active: Option<EdgeResizeButton>,
  held_for: f32,
  repeat_accum: f32
}

#[derive(Resource)]
pub(super) struct LoadPickerState {
  open: bool,
  refresh_requested: bool
}

#[derive(Resource, Default)]
pub(super) struct SaveNameInput(TextField);


#[derive(Resource, Default)]
pub(super) struct MarkerInput(TextField);





#[derive(Component)]
pub(super) struct CanvasMarkerText(usize, usize);

#[derive(Resource)]
pub(super) struct MarkerListState {
  open: bool,
  needs_refresh: bool
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

pub(super) fn canvas_origin() -> (f32, f32) { (CANVAS_ORIGIN_X, CANVAS_ORIGIN_Y) }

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

  fn ensure_size(&mut self, min_width: usize, min_height: usize) {
    let width = self.width();
    let height = self.height();
    let target_width = width.max(min_width).max(1);
    let target_height = height.max(min_height).max(1);
    for lvl in self.levels.values_mut() {
      let fill = lvl.default_tile;
      if target_width > width {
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
      if target_height > height {
        lvl.tiles.resize_with(target_height, || vec![fill; target_width]);
        lvl.objects.resize_with(target_height, || vec![None; target_width]);
        lvl.markers.resize_with(target_height, || vec![None; target_width]);
      }
    }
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

pub(super) fn world_to_grid_unbounded(cursor: Vec2) -> (i32, i32) {
  let (ox, oy) = canvas_origin();
  let gx = ((cursor.x - ox + CELL / 2.0) / STEP).floor() as i32;
  let gy = ((oy - cursor.y + CELL / 2.0) / STEP).floor() as i32;
  (gx, gy)
}

pub(super) fn world_to_grid(
  cursor: Vec2,
  canvas: &EditorCanvas,
  origin: CanvasGridOrigin
) -> Option<(usize, usize)> {
  let (gx, gy) = world_to_grid_unbounded(cursor);
  let width = canvas.width();
  let height = canvas.height();
  if gx >= origin.x
    && gy >= origin.y
    && gx < origin.x + width as i32
    && gy < origin.y + height as i32
  {
    Some(((gx - origin.x) as usize, (gy - origin.y) as usize))
  } else {
    None
  }
}

pub(super) fn grid_to_world(gx: usize, gy: usize, origin: CanvasGridOrigin) -> Vec2 {
  let (ox, oy) = canvas_origin();
  let grid_x = origin.x + gx as i32;
  let grid_y = origin.y + gy as i32;
  Vec2::new(ox + grid_x as f32 * STEP, oy - grid_y as f32 * STEP)
}

pub(super) fn grid_coord_to_world(gx: i32, gy: i32) -> Vec2 {
  let (ox, oy) = canvas_origin();
  Vec2::new(ox + gx as f32 * STEP, oy - gy as f32 * STEP)
}

pub(super) fn grid_to_index(gx: i32, gy: i32, origin: CanvasGridOrigin) -> (usize, usize) {
  ((gx - origin.x) as usize, (gy - origin.y) as usize)
}

pub(super) fn grid_coord_to_canvas_index(
  gx: i32,
  gy: i32,
  origin: CanvasGridOrigin,
  width: usize,
  height: usize
) -> Option<(usize, usize)> {
  let ix = gx - origin.x;
  let iy = gy - origin.y;
  if ix >= 0 && iy >= 0 && (ix as usize) < width && (iy as usize) < height {
    Some((ix as usize, iy as usize))
  } else {
    None
  }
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

pub(super) fn cursor_world(
  windows: &Query<&Window>,
  camera_q: &Query<(&Camera, &GlobalTransform), With<EditorCamera>>
) -> Option<Vec2> {
  let window = windows.single().ok()?;
  let (camera, cam_tf) = camera_q.single().ok()?;
  window.cursor_position().and_then(|p| camera.viewport_to_world_2d(cam_tf, p).ok())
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

pub(super) fn build_tile_cache(
  palette_cache: &mut sprites::PaletteImageCache,
  images: &mut Assets<Image>
) -> TileImageCache {
  let entries = utils::mapv(
    |tile| {
      let extract = |rm: TileRenderMode| -> Option<(&'static str, [f32; 3], [f32; 3])> {
        match rm {
          TileRenderMode::CharWithBackgroundColor(_, _) => None,
          TileRenderMode::Sprite(p, a, b) => Some((p, a, b)),
          TileRenderMode::SpritePackRandom(ps, a, b) => Some((ps[0], a, b)),
          TileRenderMode::ConnectedSprite(ps, a, b) => Some((ps[0], a, b)),
          TileRenderMode::ConnectedBorder(p, a, b) => Some((p, a, b))
        }
      };
      let entry = extract(tile.render_mode())
        .map(|(path, pri, sec)| {
          let h = sprites::palette_sprite_handle(
            path,
            to_color(pri),
            to_color(sec),
            palette_cache,
            images
          );
          (h, Color::WHITE)
        })
        .unwrap_or_else(|| (Handle::default(), tile_color(tile)));
      entry
    },
    Tile::all()
  );
  TileImageCache(entries)
}

pub(super) fn build_object_visual_cache(
  palette_cache: &mut sprites::PaletteImageCache,
  images: &mut Assets<Image>
) -> ObjectVisualCache {
  let entries = utils::mapv(
    |tmpl| {
      let (path, primary, secondary) = tmpl.sprite_spec();
      let image = Some(sprites::palette_sprite_handle(
        path,
        to_color(primary),
        to_color(secondary),
        palette_cache,
        images
      ));
      ObjectVisualInfo {
        image,
        text: tmpl.label().chars().take(3).collect(),
        text_color: Color::srgb(1.0, 0.8, 0.2)
      }
    },
    ObjectTemplate::all()
  );
  ObjectVisualCache(entries)
}

// ---------------------------------------------------------------------------
// Setup
// ---------------------------------------------------------------------------

pub(super) fn spawn_canvas_cells(
  commands: &mut Commands,
  canvas: &EditorCanvas,
  z: i32,
  tile_cache: &TileImageCache,
  object_visuals: &ObjectVisualCache,
  origin: CanvasGridOrigin,
  x_start: usize,
  x_end: usize,
  y_start: usize,
  y_end: usize
) {
  let default_object_image =
    object_visuals.0.iter().find_map(|visual| visual.image.clone()).unwrap_or_default();
  let default_text_color = object_visuals
    .0
    .first()
    .map(|visual| visual.text_color)
    .unwrap_or(Color::srgb(1.0, 0.8, 0.2));
  let lvl = canvas.levels.get(&z);
  let default_tile = lvl.map(|l| l.default_tile).unwrap_or(Tile::Air);
  for y in y_start..y_end {
    for x in x_start..x_end {
      let w = grid_to_world(x, y, origin);
      let tile = lvl
        .and_then(|l| l.tiles.get(y).and_then(|row| row.get(x)).copied())
        .unwrap_or(default_tile);
      let object_visual = lvl
        .and_then(|l| l.objects.get(y).and_then(|row| row.get(x)).copied().flatten())
        .and_then(|tmpl| object_visuals.0.get(tmpl as u8 as usize));
      let (ref img, color) = tile_cache.0[tile as u16 as usize];
      let object_image = object_visual
        .and_then(|visual| visual.image.clone())
        .unwrap_or_else(|| default_object_image.clone());
      let object_sprite_visible =
        object_visual.and_then(|visual| visual.image.as_ref()).is_some();
      let object_text = object_visual
        .filter(|visual| visual.image.is_none())
        .map(|visual| visual.text.clone())
        .unwrap_or_default();
      let object_text_color = object_visual
        .filter(|visual| visual.image.is_none())
        .map(|visual| visual.text_color)
        .unwrap_or(default_text_color);
      let object_text_visible = !object_text.is_empty();
      let marker_name = lvl.and_then(|l| {
        l.markers.get(y).and_then(|row| row.get(x)).and_then(|m| m.as_deref())
      });
      let marker_abbrev = marker_name.map(abbreviate_marker).unwrap_or_default();
      let marker_col =
        marker_name.map(marker_color).unwrap_or(Color::srgb(0.3, 0.9, 1.0));
      let has_marker = marker_name.is_some();
      commands
        .spawn((
          Sprite {
            image: img.clone(),
            color,
            custom_size: Some(Vec2::splat(CELL)),
            ..default()
          },
          Transform::from_xyz(w.x, w.y, 0.0),
          RenderLayers::layer(TOOL_LAYER),
          CanvasCell(x, y)
        ))
        .with_children(|parent| {
          parent.spawn((
            Sprite {
              image: object_image,
              color: Color::WHITE,
              custom_size: Some(Vec2::splat(CELL)),
              ..default()
            },
            Transform::from_xyz(0.0, 0.0, 0.5),
            if object_sprite_visible { Visibility::Visible } else { Visibility::Hidden },
            CanvasObjectSprite(x, y)
          ));
          parent.spawn((
            Text2d::new(object_text),
            TextFont { font_size: 10.0, ..default() },
            TextColor(object_text_color),
            Transform::from_xyz(0.0, 0.0, 0.5),
            if object_text_visible { Visibility::Visible } else { Visibility::Hidden },
            CanvasObjectText(x, y)
          ));
          parent.spawn((
            Text2d::new(marker_abbrev),
            TextFont { font_size: 8.0, ..default() },
            TextColor(marker_col),
            Transform::from_xyz(0.0, -4.0, 1.0),
            if has_marker { Visibility::Visible } else { Visibility::Hidden },
            CanvasMarkerText(x, y)
          ));
        });
    }
  }
}

pub(super) fn setup(
  mut commands: Commands,
  canvas: Res<EditorCanvas>,
  mut palette_cache: ResMut<sprites::PaletteImageCache>,
  mut images: ResMut<Assets<Image>>
) {
  commands.spawn((
    Camera2d,
    EditorCamera,
    Camera { is_active: false, clear_color: ClearColorConfig::Custom(Color::srgb(0.08, 0.08, 0.1)), ..default() },
    RenderLayers::layer(TOOL_LAYER)
  ));

  let tile_cache = build_tile_cache(&mut palette_cache, &mut images);
  let object_visuals = build_object_visual_cache(&mut palette_cache, &mut images);

  spawn_canvas_cells(
    &mut commands,
    &canvas,
    0,
    &tile_cache,
    &object_visuals,
    CanvasGridOrigin { x: 0, y: 0 },
    0,
    INITIAL_CANVAS_W,
    0,
    INITIAL_CANVAS_H
  );

  let tileset_info = sprites::build_tileset(&mut images);
  commands.insert_resource(EditorTileset(tileset_info));
  commands.insert_resource(tile_cache);
  commands.insert_resource(object_visuals);
}

// ---------------------------------------------------------------------------
// Camera: RMB pan
// ---------------------------------------------------------------------------

pub(super) fn camera_pan(
  mouse: Res<ButtonInput<MouseButton>>,
  window: Single<&Window>,
  mut camera_tf: Single<&mut Transform, With<EditorCamera>>,
  mut pan: ResMut<PanState>
) {
  if let Some(cursor_pos) = window.cursor_position() {
    if mouse.just_pressed(MouseButton::Right) {
      pan.active = true;
      pan.cursor_origin = cursor_pos;
      pan.camera_origin = camera_tf.translation;
    }
    if mouse.just_released(MouseButton::Right) {
      pan.active = false;
    }
    if pan.active {
      let delta = cursor_pos - pan.cursor_origin;
      camera_tf.translation.x = pan.camera_origin.x - delta.x * camera_tf.scale.x;
      camera_tf.translation.y = pan.camera_origin.y + delta.y * camera_tf.scale.y;
    }
  }
}

// ---------------------------------------------------------------------------
// Camera: scroll wheel zoom
// ---------------------------------------------------------------------------

pub(super) fn camera_zoom(
  scroll: Res<AccumulatedMouseScroll>,
  mouse: Res<ButtonInput<MouseButton>>,
  window: Single<&Window>,
  mut camera_q: Single<(&Camera, &GlobalTransform, &mut Transform), With<EditorCamera>>,
  mut zoom: ResMut<CameraZoom>,
  mut canvas: ResMut<EditorCanvas>,
  mut current_z: ResMut<CurrentZ>
) {
  if scroll.delta.y != 0.0 {
    if mouse.pressed(MouseButton::Right) {
      let dz = scroll.delta.y.signum() as i32;
      let new_z = current_z.0 + dz;
      canvas.ensure_z(new_z);
      current_z.0 = new_z;
    } else {
      let (cam, cam_gt, ref mut tf) = *camera_q;
      let cursor_world =
        window.cursor_position().and_then(|p| cam.viewport_to_world_2d(cam_gt, p).ok());

      let old_zoom = zoom.0;
      let delta = scroll.delta.y * 0.1;
      zoom.0 = (zoom.0 * (1.0 - delta)).clamp(0.15, 8.0);

      if let Some(world_pt) = cursor_world {
        let factor = zoom.0 / old_zoom;
        tf.translation.x = world_pt.x + (tf.translation.x - world_pt.x) * factor;
        tf.translation.y = world_pt.y + (tf.translation.y - world_pt.y) * factor;
      }
      tf.scale = Vec3::splat(zoom.0);
    }
  }
}

// ---------------------------------------------------------------------------
// UI palette interaction
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Tool switching & object cycling
// ---------------------------------------------------------------------------

pub(super) fn tool_keys(
  keys: Res<ButtonInput<KeyCode>>,
  mut state: ResMut<EditorState>,
  save_name: Res<SaveNameInput>,
  marker_input: Res<MarkerInput>
) {
  if !save_name.0.focused && !marker_input.0.focused {
    if keys.just_pressed(KeyCode::KeyD) {
      state.tool = ToolMode::Draw;
      state.drag_start = None;
      state.paste_drag_offset = None;
    }
    if keys.just_pressed(KeyCode::KeyB) {
      state.tool = ToolMode::Bucket;
      state.drag_start = None;
      state.paste_drag_offset = None;
    }
    if keys.just_pressed(KeyCode::KeyR) {
      state.tool = ToolMode::RectOutline;
      state.drag_start = None;
      state.paste_drag_offset = None;
    }
    if keys.just_pressed(KeyCode::KeyF) {
      state.tool = ToolMode::RectFill;
      state.drag_start = None;
      state.paste_drag_offset = None;
    }
    if keys.just_pressed(KeyCode::KeyC)
      && !keys.pressed(KeyCode::ControlLeft)
      && !keys.pressed(KeyCode::ControlRight)
    {
      state.tool = ToolMode::Copy;
      state.drag_start = None;
      state.paste_drag_offset = None;
    }
    if keys.just_pressed(KeyCode::KeyM) {
      state.tool = ToolMode::Move;
      state.drag_start = None;
      state.paste_drag_offset = None;
    }
    if keys.just_pressed(KeyCode::Escape) {
      state.tool = ToolMode::Draw;
      state.drag_start = None;
      state.paste_drag_offset = None;
    }
    if keys.just_pressed(KeyCode::Comma) {
      state.pattern_size = (state.pattern_size - 1).max(2);
    }
    if keys.just_pressed(KeyCode::Period) || keys.just_pressed(KeyCode::Slash) {
      state.pattern_size = state.pattern_size.saturating_add(1);
    }
  }
}

// ---------------------------------------------------------------------------
// Canvas interaction
// ---------------------------------------------------------------------------

pub(super) fn canvas_interact(
  mouse: Res<ButtonInput<MouseButton>>,
  windows: Query<&Window>,
  camera_q: Query<(&Camera, &GlobalTransform), With<EditorCamera>>,
  mut state: ResMut<EditorState>,
  mut canvas: ResMut<EditorCanvas>,
  origin: Res<CanvasGridOrigin>,
  current_z: Res<CurrentZ>,
  mut undo: ResMut<UndoStack>,
  pan: Res<PanState>,
  ui_input: Res<UiInput>,
  marker_input: Res<MarkerInput>
) {
  if !pan.active
    && !ui_input.over_ui
    && let Some(cursor) = cursor_world(&windows, &camera_q)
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
        if mouse.pressed(MouseButton::Left)
          && let Some((gx, gy)) = grid_pos
        {
          if mouse.just_pressed(MouseButton::Left) {
            push_undo(&canvas, *origin, &mut undo);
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
        if mouse.just_pressed(MouseButton::Left)
          && let Some((gx, gy)) = grid_pos
        {
          let target =
            canvas.levels.get(&z).map(|l| l.tiles[gy][gx]).unwrap_or(Tile::Air);
          if target != state.selected_tile {
            push_undo(&canvas, *origin, &mut undo);
            flood_fill_same_tile_type(
              &mut canvas,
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
        if mouse.just_pressed(MouseButton::Left) {
          state.drag_start = grid_coord;
        }
        if mouse.just_released(MouseButton::Left)
          && let (Some(start), Some(end)) = (state.drag_start, grid_coord)
        {
          push_undo(&canvas, *origin, &mut undo);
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
        if mouse.just_pressed(MouseButton::Left)
          && let Some((gx, gy)) = grid_pos
        {
          state.drag_start = Some((origin.x + gx as i32, origin.y + gy as i32, z));
          state.paste_drag_offset = None;
        }
        if mouse.just_released(MouseButton::Left)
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
        if mouse.just_pressed(MouseButton::Left)
          && let (Some(point), Some(clip)) = (grid_coord, state.clipboard.clone())
        {
          state.paste_drag_offset =
            Some(clip.source.offset_from((point.0, point.1)).unwrap_or((0, 0)));
        }
        if mouse.just_released(MouseButton::Left)
          && let (Some(point), Some(offset), Some(clip)) =
            (grid_coord, state.paste_drag_offset, state.clipboard.clone())
        {
          let top_left = (point.0 - offset.0, point.1 - offset.1);
          let dest_z1 = point.2;
          push_undo(&canvas, *origin, &mut undo);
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
        if mouse.just_released(MouseButton::Left) {
          state.paste_drag_offset = None;
        }
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Eyedropper (Alt+click)
// ---------------------------------------------------------------------------

pub(super) fn eyedropper(
  mouse: Res<ButtonInput<MouseButton>>,
  keys: Res<ButtonInput<KeyCode>>,
  windows: Query<&Window>,
  camera_q: Query<(&Camera, &GlobalTransform), With<EditorCamera>>,
  canvas: Res<EditorCanvas>,
  origin: Res<CanvasGridOrigin>,
  current_z: Res<CurrentZ>,
  mut state: ResMut<EditorState>,
  mut marker_input: ResMut<MarkerInput>
) {
  let pick = (keys.pressed(KeyCode::AltLeft) && mouse.just_pressed(MouseButton::Left))
    || mouse.just_pressed(MouseButton::Middle);
  if pick {
    if let Some((gx, gy)) = cursor_world(&windows, &camera_q)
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

// ---------------------------------------------------------------------------
// Copy / Cut / Paste / Undo
// ---------------------------------------------------------------------------

pub(super) fn undo_key(
  keys: Res<ButtonInput<KeyCode>>,
  mut canvas: ResMut<EditorCanvas>,
  mut origin: ResMut<CanvasGridOrigin>,
  mut undo: ResMut<UndoStack>,
  spawned: Res<SpawnedCanvasSize>,
  save_name: Res<SaveNameInput>,
  marker_input: Res<MarkerInput>
) {
  let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
  if !save_name.0.focused
    && !marker_input.0.focused
    && (keys.just_pressed(KeyCode::KeyU) || (ctrl && keys.just_pressed(KeyCode::KeyZ)))
  {
    if let Some((levels, undo_origin)) = undo.0.pop() {
      canvas.levels = levels;
      canvas.ensure_size(spawned.width, spawned.height);
      *origin = undo_origin;
    }
  }
}

// ---------------------------------------------------------------------------
// Sync canvas tile sprites
// ---------------------------------------------------------------------------

pub(super) fn ensure_canvas_entities(
  mut commands: Commands,
  canvas: Res<EditorCanvas>,
  origin: Res<CanvasGridOrigin>,
  current_z: Res<CurrentZ>,
  tile_cache: Res<TileImageCache>,
  object_visuals: Res<ObjectVisualCache>,
  mut spawned: ResMut<SpawnedCanvasSize>,
  existing_cells: Query<(Entity, Option<&Children>), With<CanvasCell>>
) {
  if canvas.is_changed() || origin.is_changed() || current_z.is_changed() {
    let width = canvas.width();
    let height = canvas.height();
    let z = current_z.0;

    let shifted = origin.x != spawned.origin_x || origin.y != spawned.origin_y;
    let z_changed = z != spawned.z;
    let shrunk = width < spawned.width || height < spawned.height;
    if shifted || shrunk || z_changed {
      for (entity, children) in &existing_cells {
        if let Some(children) = children {
          for child in children.iter() {
            commands.entity(*child).despawn();
          }
        }
        commands.entity(entity).despawn();
      }
      spawn_canvas_cells(
        &mut commands,
        &canvas,
        z,
        &tile_cache,
        &object_visuals,
        *origin,
        0,
        width,
        0,
        height
      );
    } else {
      if width > spawned.width {
        spawn_canvas_cells(
          &mut commands,
          &canvas,
          z,
          &tile_cache,
          &object_visuals,
          *origin,
          spawned.width,
          width,
          0,
          height
        );
      }
      if height > spawned.height {
        spawn_canvas_cells(
          &mut commands,
          &canvas,
          z,
          &tile_cache,
          &object_visuals,
          *origin,
          0,
          spawned.width.min(width),
          spawned.height,
          height
        );
      }
    }

    spawned.width = width;
    spawned.height = height;
    spawned.origin_x = origin.x;
    spawned.origin_y = origin.y;
    spawned.z = z;
  }
}

pub(super) fn clear_wfc_preview(
  commands: &mut Commands,
  existing: &Query<Entity, Or<(With<OutputChunk>, With<OutputLabel>)>>
) {
  for entity in existing {
    commands.entity(entity).despawn();
  }
}

// ---------------------------------------------------------------------------
// Sync canvas tile sprites
// ---------------------------------------------------------------------------

pub(super) fn sync_canvas_positions(
  origin: Res<CanvasGridOrigin>,
  mut query: Query<(&CanvasCell, &mut Transform)>
) {
  if origin.is_changed() {
    for (cell, mut transform) in &mut query {
      let world = grid_to_world(cell.0, cell.1, *origin);
      transform.translation.x = world.x;
      transform.translation.y = world.y;
    }
  }
}

pub(super) fn sync_canvas_sprites(
  canvas: Res<EditorCanvas>,
  current_z: Res<CurrentZ>,
  tile_cache: Res<TileImageCache>,
  mut query: Query<(&CanvasCell, &mut Sprite)>
) {
  if canvas.is_changed() || current_z.is_changed() {
    let lvl = canvas.levels.get(&current_z.0);
    for (cell, mut sprite) in &mut query {
      if let Some(tile) =
        lvl.and_then(|l| l.tiles.get(cell.1).and_then(|row| row.get(cell.0)).copied())
      {
        let (ref img, color) = tile_cache.0[tile as u16 as usize];
        sprite.image = img.clone();
        sprite.color = color;
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Sync object visuals
// ---------------------------------------------------------------------------

pub(super) fn sync_object_visuals(
  canvas: Res<EditorCanvas>,
  current_z: Res<CurrentZ>,
  object_visuals: Res<ObjectVisualCache>,
  mut sprites_q: Query<(&CanvasObjectSprite, &mut Sprite, &mut Visibility), Without<CanvasObjectText>>
) {
  if canvas.is_changed() || current_z.is_changed() {
    let lvl = canvas.levels.get(&current_z.0);
    for (label, mut sprite, mut visibility) in &mut sprites_q {
      if let Some(obj_idx) = lvl
        .and_then(|l| l.objects.get(label.1).and_then(|row| row.get(label.0)).copied().flatten())
        .map(|idx| idx as usize)
        && let Some(image) = object_visuals.0.get(obj_idx).and_then(|visual| visual.image.as_ref())
      {
        sprite.image = image.clone();
        *visibility = Visibility::Visible;
      } else {
        *visibility = Visibility::Hidden;
      }
    }
  }
}

pub(super) fn sync_object_texts(
  canvas: Res<EditorCanvas>,
  current_z: Res<CurrentZ>,
  object_visuals: Res<ObjectVisualCache>,
  mut texts_q: Query<(&CanvasObjectText, &mut Text2d, &mut TextColor, &mut Visibility), Without<CanvasObjectSprite>>
) {
  if canvas.is_changed() || current_z.is_changed() {
    let lvl = canvas.levels.get(&current_z.0);
    for (label, mut text, mut text_color, mut visibility) in &mut texts_q {
      if let Some(obj_idx) = lvl
        .and_then(|l| l.objects.get(label.1).and_then(|row| row.get(label.0)).copied().flatten())
        .map(|idx| idx as usize)
        && let Some(visual) = object_visuals.0.get(obj_idx)
        && visual.image.is_none()
      {
        text.0 = visual.text.clone();
        text_color.0 = visual.text_color;
        *visibility = Visibility::Visible;
      } else {
        text.0.clear();
        *visibility = Visibility::Hidden;
      }
    }
  }
}

pub(super) fn sync_marker_visuals(
  canvas: Res<EditorCanvas>,
  current_z: Res<CurrentZ>,
  mut query: Query<(&CanvasMarkerText, &mut Text2d, &mut TextColor, &mut Visibility)>
) {
  if canvas.is_changed() || current_z.is_changed() {
    let lvl = canvas.levels.get(&current_z.0);
    for (label, mut text, mut color, mut visibility) in &mut query {
      if let Some(name) = lvl.and_then(|l| {
        l.markers.get(label.1).and_then(|row| row.get(label.0)).and_then(|m| m.as_deref())
      }) {
        text.0 = abbreviate_marker(name);
        color.0 = marker_color(name);
        *visibility = Visibility::Visible;
      } else {
        text.0.clear();
        *visibility = Visibility::Hidden;
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Selection & drag preview overlays
// ---------------------------------------------------------------------------

pub(super) fn spawn_drag_preview(
  commands: &mut Commands,
  top_left: (i32, i32),
  width: usize,
  height: usize,
  color: Color
) {
  if width > 0 && height > 0 {
    let x2 = top_left.0 + width as i32 - 1;
    let y2 = top_left.1 + height as i32 - 1;
    let tl = grid_coord_to_world(top_left.0, top_left.1);
    let br = grid_coord_to_world(x2, y2);
    let center = (tl + br) / 2.0;
    let size = Vec2::new(width as f32 * STEP, height as f32 * STEP);
    commands.spawn((
      Sprite { color, custom_size: Some(size), ..default() },
      Transform::from_xyz(center.x, center.y, 2.0),
      RenderLayers::layer(TOOL_LAYER),
      DragPreview
    ));
  }
}

pub(super) fn update_overlays(
  mut commands: Commands,
  state: Res<EditorState>,
  canvas: Res<EditorCanvas>,
  origin: Res<CanvasGridOrigin>,
  windows: Query<&Window>,
  camera_q: Query<(&Camera, &GlobalTransform), With<EditorCamera>>,
  existing_drag: Query<Entity, With<DragPreview>>
) {
  for e in &existing_drag {
    commands.entity(e).despawn();
  }

  if state.tool == ToolMode::Paste {
    if let Some(clip) = state.clipboard.as_ref() {
      let cursor_point = cursor_world(&windows, &camera_q)
        .and_then(|cursor| world_to_grid(cursor, &canvas, *origin))
        .map(|(x, y)| (origin.x + x as i32, origin.y + y as i32));
      let top_left =
        if let (Some(point), Some(offset)) = (cursor_point, state.paste_drag_offset) {
          (point.0 - offset.0, point.1 - offset.1)
        } else {
          clip.source.top_left()
        };
      let color = if clip.mode == ClipboardMode::Move {
        Color::srgba(1.0, 0.5, 0.1, 0.3)
      } else {
        Color::srgba(0.2, 0.6, 1.0, 0.3)
      };
      spawn_drag_preview(&mut commands, top_left, clip.width(), clip.height(), color);
    }
  } else if state.drag_start.is_some() {
    if let Some(cursor) = cursor_world(&windows, &camera_q) {
      let end = world_to_grid(cursor, &canvas, *origin)
        .map(|(x, y)| (origin.x + x as i32, origin.y + y as i32));
      if let (Some(start), Some(end)) = (state.drag_start, end) {
        let (x1, y1, x2, y2) = selection_rect((start.0, start.1), end);
        let color = match state.tool {
          ToolMode::RectOutline | ToolMode::RectFill => Color::srgba(1.0, 1.0, 0.0, 0.3),
          _ => Color::srgba(0.2, 0.6, 1.0, 0.3)
        };
        spawn_drag_preview(
          &mut commands,
          (x1, y1),
          (x2 - x1 + 1) as usize,
          (y2 - y1 + 1) as usize,
          color
        );
      }
    }
  }
}

// ---------------------------------------------------------------------------
// WFC generation
// ---------------------------------------------------------------------------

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

#[derive(Component)]
pub(super) struct OutputLabel;

pub(super) fn generate_wfc(
  keys: Res<ButtonInput<KeyCode>>,
  canvas: Res<EditorCanvas>,
  origin: Res<CanvasGridOrigin>,
  current_z: Res<CurrentZ>,
  state: Res<EditorState>,
  tileset: Res<EditorTileset>,
  object_visuals: Res<ObjectVisualCache>,
  mut commands: Commands,
  (existing, save_name, marker_input): (
    Query<Entity, Or<(With<OutputChunk>, With<OutputLabel>)>>,
    Res<SaveNameInput>,
    Res<MarkerInput>
  )
) {
  if keys.just_pressed(KeyCode::KeyG)
    && !save_name.0.focused
    && !marker_input.0.focused
    && let Some(lvl) = canvas.levels.get(&current_z.0)
  {
    clear_wfc_preview(&mut commands, &existing);

    let canvas_width = canvas.width();
    let canvas_height = canvas.height();
    let ow = INITIAL_CANVAS_W as u32 * state.output_mult;
    let oh = INITIAL_CANVAS_H as u32 * state.output_mult;

    let input_grid = Grid::new_fn(
      coord_2d::Size::new(canvas_width as u32, canvas_height as u32),
      |coord| {
        encode_cell(
          lvl.tiles[coord.y as usize][coord.x as usize],
          lvl.objects[coord.y as usize][coord.x as usize]
        )
      }
    );

    let pattern_size = NonZeroU32::new(state.pattern_size).unwrap();
    let patterns = OverlappingPatterns::new(input_grid, pattern_size, &[
      wfc::orientation::Orientation::Original,
      wfc::orientation::Orientation::Clockwise90,
      wfc::orientation::Orientation::Clockwise180,
      wfc::orientation::Orientation::Clockwise270,
      wfc::orientation::Orientation::DiagonallyFlipped,
      wfc::orientation::Orientation::DiagonallyFlippedClockwise90,
      wfc::orientation::Orientation::DiagonallyFlippedClockwise180,
      wfc::orientation::Orientation::DiagonallyFlippedClockwise270
    ]);

    let global_stats = patterns.global_stats();
    let mut rng = rand::thread_rng();
    let output_size = coord_2d::Size::new(ow, oh);

    let run = RunOwn::new(output_size, &global_stats, &mut rng);
    let result: Result<Wave, _> = NumTimes(20).retry(run, &mut rng);

    match result {
      Ok(wave) => {
        let right_cell_grid_x = origin.x + canvas_width as i32 - 1;
        let top_cell_grid_y = origin.y;
        let bottom_cell_grid_y = origin.y + canvas_height as i32 - 1;
        let canvas_right_edge = grid_coord_to_world(right_cell_grid_x, top_cell_grid_y).x;
        let output_gap = 40.0;
        let output_half_w = ow as f32 * CELL / 2.0;
        let output_half_h = oh as f32 * CELL / 2.0;
        // `TilemapChunk` mesh is centered on the entity transform (see bevy `calculate_tile_transform`).
        let output_center_x = canvas_right_edge + output_gap + output_half_w;
        let top_y = grid_coord_to_world(origin.x, top_cell_grid_y).y;
        let bottom_y = grid_coord_to_world(origin.x, bottom_cell_grid_y).y;
        let canvas_center_y = (top_y + bottom_y) / 2.0;
        let output_center_y = canvas_center_y;

        let mut tile_data: Vec<Option<TileData>> = vec![None; (ow * oh) as usize];
        for coord_y in 0..oh {
          for coord_x in 0..ow {
            let cell = wave
              .grid()
              .get(coord_2d::Coord::new(coord_x as i32, coord_y as i32))
              .unwrap();
            let val = cell
              .chosen_pattern_id()
              .ok()
              .map(|id| *patterns.pattern_top_left_value(id));
            let (tile, obj) = val.map(decode_cell).unwrap_or((None, None));
            if let Some(tile) = tile {
              let info = tileset.0.layer_range[tile as usize];
              let tileset_index = match info.select {
                sprites::TileSelect::Single => info.base,
                sprites::TileSelect::RandomHash => {
                  let h: u64 = (coord_x as u64) | ((coord_y as u64) << 32);
                  let h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                  let h = (h ^ (h >> 27)).wrapping_mul(0x94d049bb133111eb);
                  let h = h ^ (h >> 31);
                  info.base + (h as u16) % info.count
                }
                sprites::TileSelect::Connected => info.base
              };
              let chunk_idx = ((oh - 1 - coord_y) * ow + coord_x) as usize;
              tile_data[chunk_idx] =
                Some(TileData { tileset_index, color: Color::WHITE, visible: true });
            }
            if let Some(tmpl) = obj
              && let Some(visual) = object_visuals.0.get(tmpl as u8 as usize)
            {
              let ux = coord_x as f32;
              let uy = (oh - 1 - coord_y) as f32;
              let lx = ux * CELL + CELL / 2.0 - output_half_w;
              let ly = uy * CELL + CELL / 2.0 - output_half_h;
              let tx = output_center_x + lx;
              let ty = output_center_y + ly;
              if let Some(image) = &visual.image {
                commands.spawn((
                  Sprite {
                    image: image.clone(),
                    color: Color::WHITE,
                    custom_size: Some(Vec2::splat(CELL)),
                    ..default()
                  },
                  Transform::from_xyz(tx, ty, 1.0),
                  RenderLayers::layer(TOOL_LAYER),
                  OutputLabel
                ));
              } else {
                commands.spawn((
                  Text2d::new(visual.text.clone()),
                  TextFont { font_size: 8.0, ..default() },
                  TextColor(visual.text_color),
                  Transform::from_xyz(tx, ty, 1.0),
                  RenderLayers::layer(TOOL_LAYER),
                  OutputLabel
                ));
              }
            }
          }
        }

        commands.spawn((
          TilemapChunk {
            chunk_size: UVec2::new(ow, oh),
            tile_display_size: UVec2::splat(CELL as u32),
            tileset: tileset.0.handle.clone(),
            alpha_mode: AlphaMode2d::Blend,
            post_process: None
          },
          TilemapChunkTileData(tile_data),
          Transform::from_xyz(output_center_x, output_center_y, 0.01),
          RenderLayers::layer(TOOL_LAYER),
          OutputChunk
        ));
        crate::log_info!("WFC generated {ow}x{oh} output (pattern_size={})", state.pattern_size);
      }
      Err(_) => {
        crate::log_info!("WFC generation failed after retries");
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Save / Load
// ---------------------------------------------------------------------------

pub(super) fn save_timestamp() -> u128 { crate::engine::time::unix_millis() }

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

pub(super) fn save_load_hotkeys(
  keys: Res<ButtonInput<KeyCode>>,
  canvas: Res<EditorCanvas>,
  origin: Res<CanvasGridOrigin>,
  mut picker: ResMut<LoadPickerState>,
  save_name: Res<SaveNameInput>
) {
  let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
  if ctrl && keys.just_pressed(KeyCode::KeyS) {
    if let Some(path) = save_canvas(&canvas, *origin, &save_name.0.text) {
      crate::log_info!("Saved to {path}");
      picker.refresh_requested = picker.open;
    }
  }
  if ctrl && keys.just_pressed(KeyCode::KeyO) {
    picker.open = !picker.open;
    picker.refresh_requested = picker.open;
  }
}

// ---------------------------------------------------------------------------
// Export prefab
// ---------------------------------------------------------------------------

pub(super) fn export_prefab(
  keys: Res<ButtonInput<KeyCode>>,
  canvas: Res<EditorCanvas>,
  current_z: Res<CurrentZ>,
  save_name: Res<SaveNameInput>,
  marker_input: Res<MarkerInput>
) {
  let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
  if !save_name.0.focused
    && !marker_input.0.focused
    && keys.just_pressed(KeyCode::KeyE)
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

// ---------------------------------------------------------------------------
// Marker input
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Marker list panel
// ---------------------------------------------------------------------------

pub(super) fn marker_list_toggle(
  keys: Res<ButtonInput<KeyCode>>,
  save_name: Res<SaveNameInput>,
  marker_input: Res<MarkerInput>,
  mut state: ResMut<MarkerListState>
) {
  if !save_name.0.focused && !marker_input.0.focused && keys.just_pressed(KeyCode::KeyK) {
    state.open = !state.open;
    state.needs_refresh = state.open;
  }
}

// ---------------------------------------------------------------------------
// Window title (shows mode/tool/tile/object info)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

