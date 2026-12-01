//! Level editor plugin wiring and immediate-mode UI (palettes, mode bar,
//! save/load panel, edge resize buttons, load picker, marker list).

use {super::*,
     crate::{dev::{DevMode, button, in_mode},
             engine::ui::{Align, Inset, Justify, Node, UiId, Val, ui_id}}};

/// The level editor's world camera.
#[derive(Component)]
pub struct EditorCamera;

#[derive(Resource, Default)]
struct SidebarScroll(f32);

pub struct LevelEditorPlugin;

impl Plugin for LevelEditorPlugin {
  fn build(&self, app: &mut App) {
    app
      .insert_resource(EditorCanvas {
        levels: BTreeMap::from([(0, CanvasLevel::new(INITIAL_CANVAS_W, INITIAL_CANVAS_H, Tile::Grass))])
      })
      .insert_resource(SpawnedCanvasSize {
        width: INITIAL_CANVAS_W,
        height: INITIAL_CANVAS_H,
        origin_x: 0,
        origin_y: 0,
        z: 0
      })
      .insert_resource(CanvasGridOrigin { x: 0, y: 0 })
      .insert_resource(CurrentZ(0))
      .insert_resource(EditorState {
        tool: ToolMode::Draw,
        selected_tile: Tile::Wall,
        selected_object: None,
        drag_start: None,
        paste_drag_offset: None,
        clipboard: None,
        pattern_size: DEFAULT_PATTERN_SIZE,
        output_mult: 1
      })
      .insert_resource(CameraZoom(1.0))
      .insert_resource(PanState { active: false, cursor_origin: Vec2::ZERO, camera_origin: Vec3::ZERO })
      .insert_resource(ResizeHoldState { active: None, held_for: 0.0, repeat_accum: 0.0 })
      .insert_resource(LoadPickerState { open: false, refresh_requested: false })
      .init_resource::<SaveNameInput>()
      .init_resource::<MarkerInput>()
      .insert_resource(MarkerListState { open: false, needs_refresh: false })
      .insert_resource(UndoStack(Vec::new()))
      .init_resource::<SidebarScroll>()
      .init_resource::<sprites::PaletteImageCache>()
      .add_systems(
        Update,
        (
          setup_once,
          editor_ui_actions,
          text_inputs,
          camera_pan,
          camera_zoom,
          tool_keys,
          save_load_hotkeys,
          eyedropper,
          canvas_interact,
          undo_key,
          ensure_canvas_entities,
          sync_canvas_positions,
          sync_canvas_sprites,
          sync_object_visuals,
          sync_object_texts,
          sync_marker_visuals,
          update_overlays,
          generate_wfc,
          marker_list_toggle,
          export_prefab
        )
          .chain()
          .run_if(in_mode(DevMode::LevelEditor))
      )
      .add_systems(PostUpdate, build_editor_ui.run_if(in_mode(DevMode::LevelEditor)));
  }
}

/// Build the canvas the first time the editor is opened (keeps game frames lean).
fn setup_once(
  mut done: Local<bool>,
  commands: Commands,
  canvas: Res<EditorCanvas>,
  palette_cache: ResMut<sprites::PaletteImageCache>,
  images: ResMut<Assets<Image>>
) {
  if !*done {
    *done = true;
    setup(commands, canvas, palette_cache, images);
  }
}

fn text_inputs(
  mut save_events: MessageReader<KeyboardInput>,
  mut marker_events: MessageReader<KeyboardInput>,
  mut save_name: ResMut<SaveNameInput>,
  mut marker_input: ResMut<MarkerInput>
) {
  save_name.0.handle(&mut save_events, |c| c.is_alphanumeric() || c == '_' || c == '-');
  marker_input.0.handle(&mut marker_events, |c| !c.is_whitespace());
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

/// Resolve clicks on last frame's UI.
#[allow(clippy::too_many_arguments)]
fn editor_ui_actions(
  ui: Res<UiInput>,
  mouse: Res<ButtonInput<MouseButton>>,
  time: Res<Time>,
  mut commands: Commands,
  existing_preview: Query<Entity, Or<(With<OutputChunk>, With<OutputLabel>)>>,
  mut state: ResMut<EditorState>,
  mut canvas: ResMut<EditorCanvas>,
  mut origin: ResMut<CanvasGridOrigin>,
  mut current_z: ResMut<CurrentZ>,
  mut undo: ResMut<UndoStack>,
  mut hold: ResMut<ResizeHoldState>,
  (mut picker, mut save_name, mut marker_input, mut camera_tf, scroll, mut sidebar_scroll): (
    ResMut<LoadPickerState>,
    ResMut<SaveNameInput>,
    ResMut<MarkerInput>,
    Single<&mut Transform, With<EditorCamera>>,
    Res<AccumulatedMouseScroll>,
    ResMut<SidebarScroll>
  )
) {
  // Sidebar scrolling (wheel over the palette column).
  if let Some(c) = ui.cursor
    && c.x < PAL_CELL * PALETTE_COLS as f32 + 16.0
  {
    sidebar_scroll.0 = (sidebar_scroll.0 - scroll.delta.y * 40.0).max(0.0);
  }
  if mouse.just_pressed(MouseButton::Left) {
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
      push_undo(&canvas, *origin, &mut undo);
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
          && load_canvas_from_file(&name, &mut canvas, &mut origin, &mut current_z, &mut undo)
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
        camera_tf.translation.x = world.x;
        camera_tf.translation.y = world.y;
        current_z.0 = z;
      }
    }
  }
  // Edge resize buttons repeat while held.
  let pressed = if mouse.pressed(MouseButton::Left) {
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
      push_undo(&canvas, *origin, &mut undo);
      if button.action == EdgeAction::Expand {
        clear_wfc_preview(&mut commands, &existing_preview);
      }
      canvas.resize_edge(button.side, button.action, &mut origin);
    } else {
      let dt = time.delta_secs();
      hold.held_for += dt;
      if hold.held_for >= RESIZE_HOLD_INITIAL_DELAY {
        hold.repeat_accum += dt;
        while hold.repeat_accum >= RESIZE_HOLD_REPEAT {
          push_undo(&canvas, *origin, &mut undo);
          if button.action == EdgeAction::Expand {
            clear_wfc_preview(&mut commands, &existing_preview);
          }
          canvas.resize_edge(button.side, button.action, &mut origin);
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

fn label(t: impl Into<String>, size: f32, color: Color) -> Node { Node::text(t, size, color) }

#[allow(clippy::too_many_arguments)]
fn build_editor_ui(
  mut tree: ResMut<UiTree>,
  ui: Res<UiInput>,
  state: Res<EditorState>,
  canvas: Res<EditorCanvas>,
  current_z: Res<CurrentZ>,
  origin: Res<CanvasGridOrigin>,
  tile_cache: Option<Res<TileImageCache>>,
  (picker, save_name, marker_input, marker_list, sidebar_scroll, mut window): (
    Res<LoadPickerState>,
    Res<SaveNameInput>,
    Res<MarkerInput>,
    Res<MarkerListState>,
    Res<SidebarScroll>,
    Single<&mut Window>
  )
) {
  let Some(tile_cache) = tile_cache else { return };
  let border_off = Color::srgba(0.3, 0.3, 0.3, 1.0);
  // ---- left palette ----
  let mut palette = Node::col().pad(4.0).gap(0.0).w(Val::Px(PAL_CELL * PALETTE_COLS as f32 + 8.0));
  palette = palette.child(label("Tiles", 12.0, Color::srgb(0.9, 0.9, 0.5)));
  let tiles: Vec<Tile> = Tile::all().collect();
  for chunk in tiles.chunks(PALETTE_COLS) {
    let mut row = Node::row();
    for &t in chunk {
      let (ref img, color) = tile_cache.0[t as u16 as usize];
      let selected = t == state.selected_tile;
      let mut cell = Node::col()
        .id(id_tile(t))
        .w(Val::Px(PAL_CELL))
        .h(Val::Px(PAL_CELL))
        .border(1.0, if selected { Color::srgb(1.0, 1.0, 0.0) } else { border_off })
        .bg(if *img != Handle::default() { Color::BLACK } else { color });
      if *img != Handle::default() {
        cell = cell.child(Node::image(img.clone(), PAL_CELL - 2.0, PAL_CELL - 2.0));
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
    .child(palette.absolute(Inset { left: Some(0.0), top: Some(-sidebar_scroll.0), ..Default::default() }));

  // ---- tile preview popup ----
  let hovered_tile = Tile::all().find(|t| ui.is_hovered(id_tile(*t)));
  let preview = hovered_tile.map(|t| {
    let (ref img, color) = tile_cache.0[t as u16 as usize];
    let mut pic = Node::col().w(Val::Px(160.0)).h(Val::Px(160.0)).bg(if *img != Handle::default() { Color::BLACK } else { color });
    if *img != Handle::default() {
      pic = pic.child(Node::image(img.clone(), 160.0, 160.0));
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
        .child(button(id_save_action(SaveUiAction::SaveNow), "Save", false, &ui))
        .child(button(id_save_action(SaveUiAction::ToggleLoadPicker), "Load", picker.open, &ui))
        .child(button(id_save_action(SaveUiAction::New), "New", false, &ui))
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
  tree.push(root);

  let title = format!("Level Editor | {} | z={}", state.tool.name(), current_z.0);
  if window.title != title {
    window.title = title;
  }
}
