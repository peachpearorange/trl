//! Sprite editor (dev build, F3) — port of `spryte.py`: a 3-colour
//! (transparent / black / white) 20×20 mask editor for
//! `assets/textures/space_qud`. Black and white become primary / secondary
//! colours in game.
//!
//! Keys: 1/2/3 colour · Q pencil · R rect · M move · C copy · F fill ·
//! Esc cancel · U undo · Ctrl+S save. LMB paints, RMB erases (pencil).

use {super::{DevMode, TextField, button, in_mode, storage},
     crate::engine::{prelude::*,
                     ui::{Align, Inset, Node, UiId, Val, ui_id}},
     std::collections::VecDeque};

const GRID: usize = 20;
const CELL: f32 = 24.0;
const CANVAS_X: f32 = 24.0;
const CANVAS_Y: f32 = 40.0;
const SPRITE_DIR: &str = "assets/textures/space_qud";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Px {
  Clear,
  Black,
  White
}

const PALETTE: [(Px, &str); 3] = [(Px::Clear, "Trans. (1)"), (Px::Black, "Black (2)"), (Px::White, "White (3)")];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
  Pencil,
  Rect,
  Move,
  Copy,
  Fill
}

const TOOLS: [(Tool, &str); 5] =
  [(Tool::Pencil, "Pencil (Q)"), (Tool::Rect, "Rect (R)"), (Tool::Move, "Move (M)"), (Tool::Copy, "Copy (C)"), (Tool::Fill, "Fill (F)")];

type Pixels = [[Px; GRID]; GRID];

#[derive(Resource)]
struct Spryte {
  pixels: Pixels,
  history: Vec<Pixels>,
  color: Px,
  tool: Tool,
  painting: bool,
  rect: Option<((usize, usize), (usize, usize))>,
  /// Move/copy: selection being dragged out.
  sel: Option<((usize, usize), (usize, usize))>,
  /// Move/copy: lifted pixels, their source rect, current offset, grab point.
  floating: Option<Floating>,
  file: Option<String>,
  dirty: bool,
  name_field: TextField,
  list_scroll: usize,
  status: String
}

#[derive(Clone)]
struct Floating {
  rect: (usize, usize, usize, usize),
  lifted: Vec<Vec<Px>>,
  offset: (i32, i32),
  grab: Option<((usize, usize), (i32, i32))>
}

impl Default for Spryte {
  fn default() -> Self {
    Spryte {
      pixels: [[Px::Clear; GRID]; GRID],
      history: Vec::new(),
      color: Px::Black,
      tool: Tool::Pencil,
      painting: false,
      rect: None,
      sel: None,
      floating: None,
      file: None,
      dirty: false,
      name_field: TextField::default(),
      list_scroll: 0,
      status: String::new()
    }
  }
}

impl Spryte {
  fn snapshot(&mut self) {
    self.history.push(self.pixels);
    if self.history.len() > 100 {
      self.history.remove(0);
    }
  }

  fn undo(&mut self) {
    if let Some(p) = self.history.pop() {
      self.pixels = p;
      self.dirty = true;
      self.floating = None;
      self.sel = None;
    }
  }

  fn cancel_tool(&mut self) {
    if matches!(self.tool, Tool::Move | Tool::Copy) && self.floating.is_some() {
      self.undo();
    }
    self.rect = None;
    self.sel = None;
    self.floating = None;
  }

  fn select_tool(&mut self, t: Tool) {
    self.cancel_tool();
    self.tool = t;
  }

  fn flood_fill(&mut self, x: usize, y: usize, c: Px) {
    let target = self.pixels[y][x];
    if target == c {
      return;
    }
    let mut q = VecDeque::from([(x, y)]);
    while let Some((x, y)) = q.pop_front() {
      if self.pixels[y][x] != target {
        continue;
      }
      self.pixels[y][x] = c;
      if x > 0 {
        q.push_back((x - 1, y));
      }
      if x + 1 < GRID {
        q.push_back((x + 1, y));
      }
      if y > 0 {
        q.push_back((x, y - 1));
      }
      if y + 1 < GRID {
        q.push_back((x, y + 1));
      }
    }
  }

  fn commit_rect(&mut self) {
    if let Some(((c0, r0), (c1, r1))) = self.rect.take() {
      self.snapshot();
      let (lc, rc, tr, br) = (c0.min(c1), c0.max(c1), r0.min(r1), r0.max(r1));
      for c in lc..=rc {
        self.pixels[tr][c] = self.color;
        self.pixels[br][c] = self.color;
      }
      for r in tr..=br {
        self.pixels[r][lc] = self.color;
        self.pixels[r][rc] = self.color;
      }
      self.dirty = true;
    }
  }

  fn lift(&mut self) {
    let Some(((c0, r0), (c1, r1))) = self.sel.take() else { return };
    let rect = (c0.min(c1), r0.min(r1), c0.max(c1), r0.max(r1));
    self.snapshot();
    let lifted: Vec<Vec<Px>> = (rect.1..=rect.3).map(|r| (rect.0..=rect.2).map(|c| self.pixels[r][c]).collect()).collect();
    if self.tool == Tool::Move {
      for r in rect.1..=rect.3 {
        for c in rect.0..=rect.2 {
          self.pixels[r][c] = Px::Clear;
        }
      }
    }
    self.floating = Some(Floating { rect, lifted, offset: (0, 0), grab: None });
  }

  fn commit_move(&mut self) {
    let Some(f) = self.floating.take() else { return };
    let is_copy = self.tool == Tool::Copy;
    for (dr, row) in f.lifted.iter().enumerate() {
      for (dc, &p) in row.iter().enumerate() {
        let nc = (f.rect.0 + dc) as i32 + f.offset.0;
        let nr = (f.rect.1 + dr) as i32 + f.offset.1;
        if (0..GRID as i32).contains(&nc) && (0..GRID as i32).contains(&nr) && (!is_copy || p != Px::Clear) {
          self.pixels[nr as usize][nc as usize] = p;
        }
      }
    }
    self.dirty = true;
  }

  fn rgba(&self) -> Vec<u8> {
    let mut out = Vec::with_capacity(GRID * GRID * 4);
    for row in &self.pixels {
      for p in row {
        out.extend_from_slice(match p {
          Px::Clear => &[0, 0, 0, 0],
          Px::Black => &[0, 0, 0, 255],
          Px::White => &[255, 255, 255, 255]
        });
      }
    }
    out
  }

  fn load(&mut self, name: &str) {
    let Some(bytes) = storage::read_bytes(SPRITE_DIR, name) else {
      self.status = format!("not found: {name}");
      return;
    };
    let Ok(img) = image::load_from_memory(&bytes) else {
      self.status = format!("bad image: {name}");
      return;
    };
    let img = image::imageops::resize(&img.to_rgba8(), GRID as u32, GRID as u32, image::imageops::FilterType::Nearest);
    self.cancel_tool();
    for y in 0..GRID {
      for x in 0..GRID {
        let [r, g, b, a] = img.get_pixel(x as u32, y as u32).0;
        self.pixels[y][x] = if a < 128 {
          Px::Clear
        } else if 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32 >= 128.0 {
          Px::White
        } else {
          Px::Black
        };
      }
    }
    self.history.clear();
    self.file = Some(name.to_string());
    self.name_field.text = name.trim_end_matches(".png").to_string();
    self.dirty = false;
    self.status = format!("opened {name}");
  }

  fn save(&mut self, name: &str) {
    let name = if name.ends_with(".png") { name.to_string() } else { format!("{name}.png") };
    let png = super::encode_png(GRID as u32, GRID as u32, &self.rgba());
    match storage::write(SPRITE_DIR, &name, &png) {
      Ok(loc) => {
        self.file = Some(name);
        self.dirty = false;
        self.status = format!("saved {loc}");
      }
      Err(e) => self.status = format!("save failed: {e}")
    }
  }
}

pub struct SpriteEditorPlugin;

impl Plugin for SpriteEditorPlugin {
  fn build(&self, app: &mut App) {
    app
      .init_resource::<Spryte>()
      .add_systems(Update, (spryte_input, spryte_ui).chain().run_if(in_mode(DevMode::SpriteEditor)));
  }
}

fn cursor_cell(ui: &UiInput) -> Option<(usize, usize)> {
  let c = ui.cursor?;
  let (x, y) = ((c.x - CANVAS_X) / CELL, (c.y - CANVAS_Y) / CELL);
  (x >= 0.0 && y >= 0.0 && x < GRID as f32 && y < GRID as f32).then_some((x as usize, y as usize))
}

fn id_color(i: usize) -> UiId { ui_id("sp_color", i) }
fn id_tool(i: usize) -> UiId { ui_id("sp_tool", i) }
fn id_file(i: usize) -> UiId { ui_id("sp_file", i) }
const ID_NEW: &str = "sp_new";
const ID_SAVE: &str = "sp_save";
const ID_NAME: &str = "sp_name";
const ID_UP: &str = "sp_up";
const ID_DOWN: &str = "sp_down";
const LIST_ROWS: usize = 24;

fn spryte_input(
  mut sp: ResMut<Spryte>,
  ui: Res<UiInput>,
  keys: Res<ButtonInput<KeyCode>>,
  mouse: Res<ButtonInput<MouseButton>>,
  scroll: Res<AccumulatedMouseScroll>,
  mut kb: MessageReader<KeyboardInput>
) {
  let sp = &mut *sp;
  if mouse.just_pressed(MouseButton::Left) {
    sp.name_field.focused = ui.clicked == Some(ui_id(ID_NAME, 0));
  }
  if sp.name_field.handle(&mut kb, |c| c.is_alphanumeric() || " _-()".contains(c)) {
    let name = sp.name_field.text.clone();
    if !name.is_empty() {
      sp.save(&name);
    }
  }
  let typing = sp.name_field.focused;
  let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
  if !typing {
    for (i, k) in [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3].into_iter().enumerate() {
      if keys.just_pressed(k) {
        sp.color = PALETTE[i].0;
      }
    }
    let tool_keys = [(KeyCode::KeyQ, Tool::Pencil), (KeyCode::KeyR, Tool::Rect), (KeyCode::KeyM, Tool::Move), (KeyCode::KeyC, Tool::Copy), (KeyCode::KeyF, Tool::Fill)];
    for (k, t) in tool_keys {
      if keys.just_pressed(k) && !ctrl {
        sp.select_tool(t);
      }
    }
    if keys.just_pressed(KeyCode::Escape) {
      sp.cancel_tool();
    }
    if keys.just_pressed(KeyCode::KeyU) || (ctrl && keys.just_pressed(KeyCode::KeyZ)) {
      sp.undo();
    }
    if ctrl && keys.just_pressed(KeyCode::KeyS) {
      let name = sp.file.clone().unwrap_or_else(|| sp.name_field.text.clone());
      if name.is_empty() {
        sp.status = "type a file name first".into();
      } else {
        sp.save(&name);
      }
    }
  }
  // Buttons.
  if let Some(id) = ui.clicked {
    for (i, (c, _)) in PALETTE.iter().enumerate() {
      if id == id_color(i) {
        sp.color = *c;
      }
    }
    for (i, (t, _)) in TOOLS.iter().enumerate() {
      if id == id_tool(i) {
        sp.select_tool(*t);
      }
    }
    if id == ui_id(ID_NEW, 0) {
      sp.cancel_tool();
      sp.snapshot();
      sp.pixels = [[Px::Clear; GRID]; GRID];
      sp.file = None;
      sp.name_field.text.clear();
      sp.dirty = false;
    }
    if id == ui_id(ID_SAVE, 0) {
      let name = sp.name_field.text.clone();
      if name.is_empty() {
        sp.status = "type a file name first".into();
      } else {
        sp.save(&name);
      }
    }
    if id == ui_id(ID_UP, 0) {
      sp.list_scroll = sp.list_scroll.saturating_sub(LIST_ROWS / 2);
    }
    if id == ui_id(ID_DOWN, 0) {
      sp.list_scroll += LIST_ROWS / 2;
    }
    let files = storage::list(SPRITE_DIR, "png");
    for (i, name) in files.iter().enumerate().skip(sp.list_scroll).take(LIST_ROWS) {
      if id == id_file(i) {
        let name = name.clone();
        sp.load(&name);
      }
    }
  }
  if let Some(c) = ui.cursor
    && c.x > 760.0
    && scroll.delta.y != 0.0
  {
    sp.list_scroll = if scroll.delta.y > 0.0 { sp.list_scroll.saturating_sub(3) } else { sp.list_scroll + 3 };
  }
  // Canvas.
  let cell = cursor_cell(&ui);
  if mouse.just_pressed(MouseButton::Left) && ui.hovered.is_none() && cell.is_some() {
    sp.painting = true;
    let (x, y) = cell.unwrap();
    match sp.tool {
      Tool::Pencil => {
        sp.snapshot();
        if sp.pixels[y][x] != sp.color {
          sp.pixels[y][x] = sp.color;
          sp.dirty = true;
        }
      }
      Tool::Rect => sp.rect = Some(((x, y), (x, y))),
      Tool::Fill => {
        sp.snapshot();
        let c = sp.color;
        sp.flood_fill(x, y, c);
        sp.dirty = true;
      }
      Tool::Move | Tool::Copy => match &mut sp.floating {
        Some(f) => f.grab = Some(((x, y), f.offset)),
        None => sp.sel = Some(((x, y), (x, y)))
      }
    }
  } else if sp.painting && mouse.pressed(MouseButton::Left) {
    if let Some((x, y)) = cell {
      match sp.tool {
        Tool::Pencil => {
          if sp.pixels[y][x] != sp.color {
            sp.pixels[y][x] = sp.color;
            sp.dirty = true;
          }
        }
        Tool::Rect => {
          if let Some((a, _)) = sp.rect {
            sp.rect = Some((a, (x, y)));
          }
        }
        Tool::Move | Tool::Copy => {
          if let Some(f) = &mut sp.floating {
            if let Some(((gx, gy), (ox, oy))) = f.grab {
              f.offset = (ox + x as i32 - gx as i32, oy + y as i32 - gy as i32);
            }
          } else if let Some((a, _)) = sp.sel {
            sp.sel = Some((a, (x, y)));
          }
        }
        Tool::Fill => {}
      }
    }
  }
  if mouse.just_released(MouseButton::Left) && sp.painting {
    sp.painting = false;
    match sp.tool {
      Tool::Rect => sp.commit_rect(),
      Tool::Move | Tool::Copy => {
        if sp.floating.as_ref().is_some_and(|f| f.grab.is_some()) {
          sp.commit_move();
        } else if sp.sel.is_some() {
          sp.lift();
        }
      }
      _ => {}
    }
  }
  if sp.tool == Tool::Pencil
    && mouse.pressed(MouseButton::Right)
    && let Some((x, y)) = cell
    && sp.pixels[y][x] != Px::Clear
  {
    if mouse.just_pressed(MouseButton::Right) {
      sp.snapshot();
    }
    sp.pixels[y][x] = Px::Clear;
    sp.dirty = true;
  }
}

fn px_color(p: Px, x: usize, y: usize) -> Color {
  match p {
    Px::Black => Color::BLACK,
    Px::White => Color::WHITE,
    Px::Clear => {
      if (x + y) % 2 == 0 {
        Color::srgb_u8(0x88, 0x88, 0x88)
      } else {
        Color::srgb_u8(0xaa, 0xaa, 0xaa)
      }
    }
  }
}

fn spryte_ui(sp: Res<Spryte>, ui: Res<UiInput>, mut tree: ResMut<UiTree>, mut window: Single<&mut Window>) {
  // Compose what's displayed: pixels + floating selection + rect preview.
  let mut shown = sp.pixels;
  let mut float_border: Option<(i32, i32, i32, i32)> = None;
  if let Some(f) = &sp.floating {
    for (dr, row) in f.lifted.iter().enumerate() {
      for (dc, &p) in row.iter().enumerate() {
        let nc = (f.rect.0 + dc) as i32 + f.offset.0;
        let nr = (f.rect.1 + dr) as i32 + f.offset.1;
        if (0..GRID as i32).contains(&nc) && (0..GRID as i32).contains(&nr) && (sp.tool == Tool::Move || p != Px::Clear) {
          shown[nr as usize][nc as usize] = p;
        }
      }
    }
    float_border = Some((
      f.rect.0 as i32 + f.offset.0,
      f.rect.1 as i32 + f.offset.1,
      f.rect.2 as i32 + f.offset.0,
      f.rect.3 as i32 + f.offset.1
    ));
  }
  if let Some(((c0, r0), (c1, r1))) = sp.rect {
    let (lc, rc, tr, br) = (c0.min(c1), c0.max(c1), r0.min(r1), r0.max(r1));
    for c in lc..=rc {
      shown[tr][c] = sp.color;
      shown[br][c] = sp.color;
    }
    for r in tr..=br {
      shown[r][lc] = sp.color;
      shown[r][rc] = sp.color;
    }
  }
  let sel_border = sp.sel.map(|((c0, r0), (c1, r1))| (c0.min(c1) as i32, r0.min(r1) as i32, c0.max(c1) as i32, r0.max(r1) as i32));

  let mut root = Node::col().w(Val::Percent(100.0)).h(Val::Percent(100.0)).bg(Color::srgb_u8(0x2b, 0x2b, 0x2b));
  // Canvas cells.
  let mut canvas = Node::col().absolute(Inset { left: Some(CANVAS_X), top: Some(CANVAS_Y), ..Default::default() });
  for (y, row) in shown.iter().enumerate() {
    let mut r = Node::row();
    for (x, &p) in row.iter().enumerate() {
      r = r.child(Node::col().w(Val::Px(CELL)).h(Val::Px(CELL)).bg(px_color(p, x, y)));
    }
    canvas = canvas.child(r);
  }
  root = root.child(canvas);
  for b in [sel_border, float_border].into_iter().flatten() {
    let (x0, y0, x1, y1) = b;
    root = root.child(
      Node::col()
        .absolute(Inset { left: Some(CANVAS_X + x0 as f32 * CELL), top: Some(CANVAS_Y + y0 as f32 * CELL), ..Default::default() })
        .w(Val::Px((x1 - x0 + 1) as f32 * CELL))
        .h(Val::Px((y1 - y0 + 1) as f32 * CELL))
        .border(1.0, Color::srgb(0.31, 0.62, 0.92))
    );
  }
  // Actual-size previews (1x, 2x) on dark and light backgrounds.
  let preview = |scale: f32, bg: Color| {
    let mut n = Node::col().bg(bg).pad(4.0);
    for row in shown.iter() {
      let mut r = Node::row();
      for &p in row.iter() {
        let c = match p {
          Px::Clear => Color::NONE,
          Px::Black => Color::srgb(0.35, 0.55, 0.72),
          Px::White => Color::srgb(0.85, 0.85, 0.85)
        };
        r = r.child(Node::col().w(Val::Px(scale)).h(Val::Px(scale)).bg(c));
      }
      n = n.child(r);
    }
    n
  };
  let side_x = CANVAS_X + GRID as f32 * CELL + 24.0;
  root = root.child(
    Node::col()
      .absolute(Inset { left: Some(side_x), top: Some(CANVAS_Y), ..Default::default() })
      .gap(8.0)
      .child(Node::text("Colours", 13.0, Color::srgb(0.73, 0.73, 0.73)))
      .children(PALETTE.iter().enumerate().map(|(i, (c, l))| button(id_color(i), l, *c == sp.color, &ui)))
      .child(Node::text("Tools", 13.0, Color::srgb(0.73, 0.73, 0.73)))
      .children(TOOLS.iter().enumerate().map(|(i, (t, l))| button(id_tool(i), l, *t == sp.tool, &ui)))
      .child(Node::text("Preview (in-game colours)", 13.0, Color::srgb(0.73, 0.73, 0.73)))
      .child(Node::row().gap(8.0).child(preview(2.0, Color::srgb(0.05, 0.05, 0.08))).child(preview(2.0, Color::srgb(0.3, 0.45, 0.3))))
      .child(Node::text("File name", 13.0, Color::srgb(0.73, 0.73, 0.73)))
      .child(sp.name_field.node(ui_id(ID_NAME, 0), "(name)", 200.0))
      .child(Node::row().gap(4.0).child(button(ui_id(ID_NEW, 0), "New", false, &ui)).child(button(ui_id(ID_SAVE, 0), "Save", false, &ui)))
      .child(Node::text(
        format!("{}{}", sp.file.as_deref().unwrap_or("untitled"), if sp.dirty { " *" } else { "" }),
        13.0,
        Color::srgb(0.9, 0.9, 0.7)
      ))
      .child(Node::text(sp.status.clone(), 11.0, Color::srgb(0.6, 0.6, 0.6)).w(Val::Px(230.0)))
  );
  // Sprite list.
  let files = storage::list(SPRITE_DIR, "png");
  let mut list = Node::col()
    .absolute(Inset { right: Some(12.0), top: Some(CANVAS_Y), ..Default::default() })
    .w(Val::Px(300.0))
    .gap(1.0)
    .pad(6.0)
    .bg(Color::srgb_u8(0x3c, 0x3f, 0x41))
    .child(
      Node::row()
        .gap(6.0)
        .align(Align::Center)
        .child(Node::text(format!("Sprites ({})", files.len()), 13.0, Color::srgb(0.73, 0.73, 0.73)))
        .child(button(ui_id(ID_UP, 0), "^", false, &ui))
        .child(button(ui_id(ID_DOWN, 0), "v", false, &ui))
    );
  for (i, name) in files.iter().enumerate().skip(sp.list_scroll).take(LIST_ROWS) {
    let id = id_file(i);
    let current = sp.file.as_deref() == Some(name.as_str());
    list = list.child(
      Node::row()
        .id(id)
        .w(Val::Percent(100.0))
        .pad_xy(4.0, 1.0)
        .bg(if current {
          Color::srgb(0.31, 0.62, 0.92)
        } else if ui.is_hovered(id) {
          Color::srgb(0.3, 0.32, 0.34)
        } else {
          Color::srgb_u8(0x2b, 0x2b, 0x2b)
        })
        .child(Node::text(name.clone(), 11.0, Color::srgb(0.85, 0.85, 0.85)))
    );
  }
  root = root.child(list);
  root = root.child(
    Node::row()
      .absolute(Inset { left: Some(CANVAS_X), bottom: Some(8.0), ..Default::default() })
      .child(Node::text(
        "LMB paint · RMB erase · 1/2/3 colour · Q/R/M/C/F tools · Esc cancel · U undo · Ctrl+S save · click a sprite to open",
        12.0,
        Color::srgb(0.6, 0.6, 0.6)
      ))
  );
  tree.push(root);
  let title = format!("Spryte — {}", sp.file.as_deref().unwrap_or("untitled"));
  if window.title != title {
    window.title = title;
  }
}
