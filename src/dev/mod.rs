//! Dev build content tools (`--features dev`), all inside the game binary:
//!
//! - **F1** play the game
//! - **F2** level editor (formerly the separate `editor` binary)
//! - **F3** sprite editor (port of `spryte.py`)
//! - **F4** proc-gen parameter editor (natural planet generator preview)
//!
//! While a tool is open the game's systems are paused and its cameras are
//! turned off; each tool draws with its own camera / UI.

pub mod level_editor;
pub mod procgen;
pub mod sprite_editor;
pub mod storage;

use crate::engine::{prelude::*,
                    ui::{Align, Inset, Node, UiId, Val, ui_id}};

#[derive(Resource, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DevMode {
  #[default]
  Game,
  LevelEditor,
  SpriteEditor,
  ProcGen
}

impl DevMode {
  const ALL: [(DevMode, &'static str, KeyCode); 4] = [
    (DevMode::Game, "F1 Game", KeyCode::F1),
    (DevMode::LevelEditor, "F2 Level editor", KeyCode::F2),
    (DevMode::SpriteEditor, "F3 Sprite editor", KeyCode::F3),
    (DevMode::ProcGen, "F4 Proc-gen", KeyCode::F4)
  ];
}

/// Run condition for game systems.
pub fn game_active(mode: Option<Res<DevMode>>) -> bool { mode.is_none_or(|m| *m == DevMode::Game) }

pub fn in_mode(m: DevMode) -> impl Fn(Res<DevMode>) -> bool + 'static { move |mode: Res<DevMode>| *mode == m }

/// Shared render layer for tool-world entities (never drawn by game cameras).
pub const TOOL_LAYER: usize = 20;

pub struct DevToolsPlugin;

impl Plugin for DevToolsPlugin {
  fn build(&self, app: &mut App) {
    app
      .init_resource::<DevMode>()
      .init_resource::<DevModeRequest>()
      .add_systems(First, apply_mode_request)
      .add_plugins((level_editor::LevelEditorPlugin, sprite_editor::SpriteEditorPlugin, procgen::ProcGenPlugin))
      .add_systems(First, switch_mode)
      .add_systems(PostUpdate, (sync_cameras, mode_bar).chain());
  }
}

fn switch_mode(keys: Res<ButtonInput<KeyCode>>, mut mode: ResMut<DevMode>) {
  for (m, _, k) in DevMode::ALL {
    if keys.just_pressed(k) && *mode != m {
      *mode = m;
    }
  }
}

/// Turn game cameras on only in game mode; tools own `TOOL_LAYER` cameras.
fn sync_cameras(
  mode: Res<DevMode>,
  mut game_cams: Query<&mut Camera, (Without<level_editor::EditorCamera>, Without<ToolCamera>)>,
  mut editor_cams: Query<&mut Camera, With<level_editor::EditorCamera>>
) {
  let game = *mode == DevMode::Game;
  for mut c in &mut game_cams {
    if c.is_active != game {
      c.is_active = game;
    }
  }
  for mut c in &mut editor_cams {
    let on = *mode == DevMode::LevelEditor;
    if c.is_active != on {
      c.is_active = on;
    }
  }
}

/// Marker for non-game cameras other than the level editor's.
#[derive(Component)]
pub struct ToolCamera;

/// Tool switcher strip along the top edge (hidden in game mode except a hint).
fn mode_bar(mode: Res<DevMode>, mut tree: ResMut<UiTree>, ui: Res<UiInput>, mut next: ResMut<DevModeRequest>) {
  if *mode == DevMode::Game {
    tree.push(
      Node::row()
        .absolute(Inset { left: Some(6.0), top: Some(6.0), ..Default::default() })
        .pad_xy(6.0, 2.0)
        .bg(Color::srgba(0.0, 0.0, 0.0, 0.5))
        .child(Node::text("dev: F2 level · F3 sprite · F4 proc-gen", 12.0, Color::srgb(0.6, 0.6, 0.6)))
        .w(Val::Auto)
        .h(Val::Auto)
    );
    return;
  }
  let mut row = Node::row().absolute(Inset { top: Some(0.0), left: Some(0.0), right: Some(0.0), ..Default::default() }).align(Align::Center).gap(4.0).pad(3.0);
  row.style.justify = crate::engine::ui::Justify::Center;
  for (i, (m, label, _)) in DevMode::ALL.iter().enumerate() {
    let id = ui_id("dev_mode", i);
    if ui.is_clicked(id) {
      next.0 = Some(*m);
    }
    row = row.child(button(id, label, *m == *mode, &ui));
  }
  tree.push(row.w(Val::Percent(100.0)));
}

/// Mode change requested by a UI click (applied next frame by `apply_mode_request`).
#[derive(Resource, Default)]
pub struct DevModeRequest(pub Option<DevMode>);

fn apply_mode_request(mut req: ResMut<DevModeRequest>, mut mode: ResMut<DevMode>) {
  if let Some(m) = req.0.take() {
    *mode = m;
  }
}

/// A flat clickable button.
pub fn button(id: UiId, label: &str, selected: bool, ui: &UiInput) -> Node {
  let bg = if selected {
    Color::srgb(0.31, 0.62, 0.92)
  } else if ui.is_hovered(id) {
    Color::srgb(0.36, 0.39, 0.40)
  } else {
    Color::srgb(0.30, 0.31, 0.32)
  };
  Node::row().id(id).pad_xy(8.0, 3.0).bg(bg).radius(2.0).child(Node::text(label, 13.0, Color::srgb(0.87, 0.87, 0.87)))
}

/// Text field state shared by tools.
#[derive(Default, Clone)]
pub struct TextField {
  pub text: String,
  pub focused: bool
}

impl TextField {
  /// Feed keyboard messages; returns true if Enter was pressed.
  pub fn handle(&mut self, events: &mut MessageReader<KeyboardInput>, allow: impl Fn(char) -> bool) -> bool {
    let mut enter = false;
    if !self.focused {
      events.clear();
      return false;
    }
    for ev in events.read() {
      if !ev.state.is_pressed() {
        continue;
      }
      match &ev.logical_key {
        Key::Backspace => {
          self.text.pop();
        }
        Key::Enter => {
          enter = true;
          self.focused = false;
        }
        Key::Escape => self.focused = false,
        _ => {
          if let Some(t) = &ev.text {
            self.text.extend(t.chars().filter(|c| allow(*c)));
          }
        }
      }
    }
    enter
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
