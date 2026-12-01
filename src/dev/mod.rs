//! Dev build content tools (`--features dev`), inside the game binary:
//!
//! - **F1** play the game
//! - **F2** level editor
//! - **F3** sprite editor
//! - **F4** proc-gen parameter editor (natural planet generator preview)
//!
//! The game is paused while a tool is open; each tool draws its own frame.

pub mod level_editor;
pub mod procgen;
pub mod sprite_editor;
pub mod storage;

use crate::{engine::{App, Cx, input::Input, prelude::*},
            game::Game};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
  Game,
  LevelEditor,
  SpriteEditor,
  ProcGen
}

const MODES: [(Mode, &str, KeyCode); 4] = [
  (Mode::Game, "F1 Game", KeyCode::F1),
  (Mode::LevelEditor, "F2 Level editor", KeyCode::F2),
  (Mode::SpriteEditor, "F3 Sprite editor", KeyCode::F3),
  (Mode::ProcGen, "F4 Proc-gen", KeyCode::F4)
];

pub struct DevApp {
  game: Game,
  mode: Mode,
  level: Option<level_editor::LevelEditor>,
  sprite: Option<sprite_editor::SpriteEditor>,
  procgen: procgen::ProcGen
}

impl DevApp {
  pub fn new(game: Game) -> Self { DevApp { game, mode: Mode::Game, level: None, sprite: None, procgen: procgen::ProcGen::default() } }
}

impl App for DevApp {
  fn title(&self) -> String { self.game.title() }

  fn frame(&mut self, cx: &mut Cx) {
    for (m, _, k) in MODES {
      if cx.input.pressed(k) {
        self.mode = m;
      }
    }
    for (i, (m, ..)) in MODES.iter().enumerate() {
      if cx.ui.is_clicked(ui_id("dev_mode", i)) {
        self.mode = *m;
      }
    }
    match self.mode {
      Mode::Game => self.game.frame(cx),
      Mode::LevelEditor => self.level.get_or_insert_with(|| level_editor::LevelEditor::new(&mut cx.gfx.images)).frame(cx),
      Mode::SpriteEditor => self.sprite.get_or_insert_with(sprite_editor::SpriteEditor::new).frame(cx),
      Mode::ProcGen => self.procgen.frame(cx)
    }
    mode_bar(cx, self.mode);
  }
}

/// Tool switcher along the top (just a hint in game mode).
fn mode_bar(cx: &mut Cx, mode: Mode) {
  if mode == Mode::Game {
    cx.ui.push(
      Node::row()
        .absolute(Inset { left: Some(6.0), top: Some(6.0), ..Default::default() })
        .pad_xy(6.0, 2.0)
        .bg(Color::srgba(0.0, 0.0, 0.0, 0.5))
        .child(Node::text("dev: F2 level · F3 sprite · F4 proc-gen", 12.0, Color::srgb(0.6, 0.6, 0.6)))
    );
    return;
  }
  let mut row = Node::row()
    .absolute(Inset { top: Some(0.0), left: Some(0.0), right: Some(0.0), ..Default::default() })
    .align(Align::Center)
    .justify(Justify::Center)
    .gap(4.0)
    .pad(3.0);
  for (i, (m, label, _)) in MODES.iter().enumerate() {
    row = row.child(button(&cx.ui, ui_id("dev_mode", i), label, *m == mode));
  }
  cx.ui.push(row);
}

/// A flat clickable button.
pub fn button(ui: &Ui, id: UiId, label: &str, selected: bool) -> Node {
  let bg = if selected {
    Color::srgb(0.31, 0.62, 0.92)
  } else if ui.is_hovered(id) {
    Color::srgb(0.36, 0.39, 0.40)
  } else {
    Color::srgb(0.30, 0.31, 0.32)
  };
  Node::row().id(id).pad_xy(8.0, 3.0).bg(bg).radius(2.0).child(Node::text(label, 13.0, Color::srgb(0.87, 0.87, 0.87)))
}

/// Single-line text input.
#[derive(Default, Clone)]
pub struct TextField {
  pub text: String,
  pub focused: bool
}

impl TextField {
  /// Feed this frame's typing; returns true if Enter was pressed.
  pub fn handle(&mut self, input: &Input, allow: impl Fn(char) -> bool) -> bool {
    if !self.focused {
      return false;
    }
    if input.typed(KeyCode::Backspace) {
      self.text.pop();
    }
    self.text.extend(input.text.chars().filter(|c| !c.is_control() && allow(*c)));
    if input.pressed(KeyCode::Escape) {
      self.focused = false;
    }
    if input.pressed(KeyCode::Enter) {
      self.focused = false;
      return true;
    }
    false
  }

  pub fn node(&self, id: UiId, placeholder: &str, width: f32) -> Node {
    let (label, color) = if self.focused {
      (format!("{}|", self.text), Color::srgb(0.95, 0.95, 0.85))
    } else if self.text.is_empty() {
      (placeholder.to_string(), Color::srgb(0.5, 0.5, 0.5))
    } else {
      (self.text.clone(), Color::srgb(0.9, 0.9, 0.8))
    };
    Node::row()
      .id(id)
      .w(Val::Px(width))
      .pad_xy(4.0, 2.0)
      .border(1.0, if self.focused { Color::srgb(0.31, 0.62, 0.92) } else { Color::srgb(0.3, 0.3, 0.3) })
      .bg(Color::srgba(0.1, 0.1, 0.12, 0.95))
      .child(Node::text(label, 12.0, color))
  }
}

/// Encode RGBA8 pixels as PNG.
pub fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
  use image::ImageEncoder;
  let mut out = Vec::new();
  let _ = image::codecs::png::PngEncoder::new(&mut out).write_image(rgba, w, h, image::ExtendedColorType::Rgba8);
  out
}
