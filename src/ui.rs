//! Game UI. Sync systems copy game state into small display resources; then
//! [`build_ui`] rebuilds an immediate-mode node tree from them every frame.
//!
//! # Layout (bottom → top)
//!
//! - **Main layout**: column filling the window.
//!   - Row: transparent game pane (compass, dialogue panel, ability bar) | sidebar (~30%).
//!   - Status bar (fixed height).
//! - **Overlay**: fullscreen dim + centred box for pause / interact / crafting / quest log / creator.

use {crate::{Clock, GAME_VIEWPORT_WIDTH_FRAC, STATUS_BAR_HEIGHT,
             abilities::AbilityBarData,
             engine::{prelude::*,
                      ui::{Align, Inset, Justify, Node, UiId, Val, ui_id}},
             entities::{Glyph, Loadout, Location, Named, ShowOnCompass, Stats},
             game_pane_rect,
             sprites::{PaletteImageCache, palette_sprite_handle},
             utils::mapv,
             world_to_level_cell,
             {CharacterCreatorData, CreatorOption, STARTING_CHOICES}}};

// ---------------------------------------------------------------------------
// Data shapes — written by the sync systems, read by `build_ui`
// ---------------------------------------------------------------------------

#[derive(Resource, Clone)]
pub struct ClockData {
  pub mode: &'static str,
  pub tick: u64
}

impl Default for ClockData {
  fn default() -> Self { Self { mode: "RT", tick: 0 } }
}

#[derive(Resource, Clone, Default)]
pub struct PlayerData {
  pub hp: i32,
  pub max_hp: i32,
  pub attack: i32,
  pub speed: f32,
  pub x: i32,
  pub y: i32,
  pub z: usize,
  pub equipped_weapon: Option<String>,
  pub equipped_armor: Option<String>,
  pub status_effects: Vec<String>
}

#[derive(Resource, Clone, Default)]
pub struct HoverInfo {
  pub coords: (i32, i32),
  pub tile_name: String,
  pub item_name: Option<String>,
  pub entity_name: Option<String>,
  pub entity_hp: Option<(i32, i32)>,
  pub flavor: Option<String>
}

/// One inline run of text with an optional color override (None = default log color).
#[derive(Clone, PartialEq, Debug)]
pub struct LogSpan {
  pub text: String,
  pub color: Option<Color>
}

impl LogSpan {
  pub fn plain(text: impl Into<String>) -> Self {
    Self { text: text.into(), color: None }
  }
  pub fn colored(text: impl Into<String>, color: Color) -> Self {
    Self { text: text.into(), color: Some(color) }
  }
}

pub type LogLine = Vec<LogSpan>;

/// Accumulated messages; capped at 100 entries. Updated by game systems in `Update`.
#[derive(Resource, Clone, Default)]
pub struct LogEntries(pub Vec<LogLine>);

/// Log body for the sidebar — last 50 lines, written by `sync_ui`.
#[derive(Resource, Clone, Default, PartialEq)]
pub struct LogDisplayData(pub Vec<LogLine>);

/// Push a plain-text line; oldest entries are dropped to keep at most 100.
pub fn log_message(log: &mut LogEntries, line: String) {
  log_spans(log, vec![LogSpan::plain(line)]);
}

/// Push a multi-span line with per-span color control.
pub fn log_spans(log: &mut LogEntries, line: LogLine) {
  const MAX: usize = 100;
  while log.0.len() >= MAX {
    log.0.remove(0);
  }
  log.0.push(line);
}

/// One marker on the navigation compass; `x`/`y` are pixel offsets from the dial centre.
#[derive(Clone, Debug, PartialEq)]
pub struct CompassIcon {
  /// White-baked sprite of the thing being pointed at.
  pub image: Handle<Image>,
  pub x: f32,
  pub y: f32
}

/// Markers for the compass dial — written by `sync_compass`, read by per-slot signals.
#[derive(Resource, Clone, Default, PartialEq)]
pub struct CompassData(pub Vec<CompassIcon>);

/// Wall layer under the compass markers: one dial-sized image whose pixels are
/// redrawn in place by `sync_compass` when the player moves.
#[derive(Resource, Clone, Default, PartialEq)]
pub struct CompassWalls(pub Handle<Image>);

/// Per-row display state for the Interact overlay — written by sync_interact_display, read by
/// per-row signals. Split out of OverlayKind::Interact so navigation/equip never rebuilds overlay
/// nodes; only the signals for text and color re-fire.
#[derive(Resource, Clone, Default, PartialEq)]
pub struct InteractDisplayState {
  pub selected: usize,
  pub highlighted: Vec<bool>,
  pub disabled: Vec<bool>
}

/// Drives per-row selection highlight in the crafting overlay without rebuilding nodes.
#[derive(Resource, Clone, Default, PartialEq)]
pub struct CraftingDisplayState {
  pub tab: usize,
  pub selected: usize,
  pub scroll: usize
}

#[derive(Clone, Debug, PartialEq)]
pub struct CraftingEntry {
  pub label: String,
  pub detail: String,
  pub craftable: bool
}

#[derive(Resource, Clone, Debug, PartialEq)]
pub enum OverlayKind {
  PauseMain,
  PauseControls,
  /// Clickable option list; row appearance driven by [`InteractDisplayState`] signals.
  Interact {
    options: Vec<String>
  },
  /// While talking: show numbered replies (1) text …) over the playfield.
  Dialogue {
    title: String,
    options: Vec<String>
  },
  /// Dedicated crafting table UI with two tabs.
  CraftingTable {
    salvage: Vec<CraftingEntry>,
    craft: Vec<CraftingEntry>
  },
  QuestLog {
    entries: Vec<QuestLogEntry>
  },
  /// Startup character creator: name field, starting item, special ability, confirm.
  CharacterCreator
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuestLogEntry {
  pub name: String,
  pub journal: String,
  pub objectives: Vec<String>,
  pub completed: bool,
  pub failed: bool,
}

/// Written by the menu click handler; read + cleared by `handle_menus` each frame.
#[derive(Resource, Default)]
pub struct MenuClickPending(pub Option<usize>);

/// Click ids for interactive rows (resolved through `UiInput`).
pub fn ability_slot_id(i: usize) -> UiId { ui_id("ability_slot", i) }
pub fn menu_option_id(i: usize) -> UiId { ui_id("menu_option", i) }
pub fn creator_option_id(o: CreatorOption) -> UiId {
  match o {
    CreatorOption::Choice(i) => ui_id("creator_choice", i),
    CreatorOption::Confirm => ui_id("creator_confirm", 0)
  }
}

/// Formatted inventory string, updated by sync_ui.
#[derive(Resource, Clone, Default)]
pub struct InvDisplayData {
  pub formatted: String
}

// ---------------------------------------------------------------------------
// Colours & constants
// ---------------------------------------------------------------------------

const DARK_BG: Color = Color::srgba(0.0, 0.0, 0.0, 0.75);
const PANEL_BG: Color = Color::srgb(0.12, 0.12, 0.20);
const DIALOGUE_PANEL_BG: Color = Color::srgba(0.0, 0.0, 0.0, 0.75);
const BORDER: Color = Color::srgb(0.62, 0.55, 0.12);
const LIGHT_TEXT: Color = Color::srgb(0.94, 0.94, 0.97);
const DIM_TEXT: Color = Color::srgb(0.78, 0.80, 0.86);
const ACCENT: Color = Color::srgb(0.55, 0.88, 0.65);
/// Real-time / turn line in sidebar (mode name + tick).
const MODE_LINE: Color = Color::srgb(0.65, 0.95, 0.78);
/// “TURN-BASED MODE” banner in the status bar (high contrast).
const TURN_BASED_BADGE: Color = Color::srgb(1.0, 0.88, 0.35);
const HP_GREEN: Color = Color::srgb(0.35, 0.75, 0.35);
const HP_YELLOW: Color = Color::srgb(0.85, 0.75, 0.25);
const HP_RED: Color = Color::srgb(0.85, 0.30, 0.30);
const OVERLAY_DIM: Color = Color::srgba(0.0, 0.0, 0.0, 0.50);
const EQUIP_HIGHLIGHT: Color = Color::srgb(1.0, 0.85, 0.15);
const DISABLED_TEXT: Color = Color::srgb(0.45, 0.45, 0.50);
const ABILITY_SELECTED_BG: Color = Color::srgb(1.0, 0.88, 0.35);
const CRAFT_AVAILABLE: Color = Color::srgb(0.55, 0.88, 0.65);
const CRAFT_UNAVAILABLE: Color = Color::srgb(0.60, 0.55, 0.50);
const CRAFT_DETAIL: Color = Color::srgb(0.68, 0.65, 0.58);

const FONT_SIZE_LABEL: f32 = 15.0;
const FONT_SIZE_BODY: f32 = 17.0;
const FONT_SIZE_TITLE: f32 = 18.0;
const FONT_SIZE_SMALL: f32 = 14.0;
/// Sidebar clock mode + TB banner (slightly larger than body elsewhere).
const FONT_SIZE_MODE: f32 = 15.5;

const PANEL_PAD: f32 = 8.0;

/// Sidebar width as a percent of the window width.
const SIDEBAR_WIDTH_PERCENT: f32 = (1.0 - GAME_VIEWPORT_WIDTH_FRAC) * 100.0;

const COMPASS_DIAMETER: f32 = 144.0;
/// Markers stay inside this radius; the rim itself is "infinitely far".
const COMPASS_RADIUS: f32 = COMPASS_DIAMETER / 2.0 - 10.0;
/// Tile distance at which a marker sits halfway to the rim.
const COMPASS_HALF_DIST: f32 = 20.0;
const COMPASS_MAX_ICONS: usize = 64;
const COMPASS_ICON_PX: f32 = 16.0;

// ---------------------------------------------------------------------------
// Plugin
// ---------------------------------------------------------------------------

pub struct UiPlugin;

/// All game-UI systems (PostUpdate); dev tools disable this set.
#[derive(SystemSet, Debug, Hash, PartialEq, Eq, Clone)]
pub struct GameUi;

impl Plugin for UiPlugin {
  fn build(&self, app: &mut App) {
    app
      .init_resource::<ClockData>()
      .init_resource::<PlayerData>()
      .init_resource::<HoverInfo>()
      .init_resource::<LogEntries>()
      .init_resource::<LogDisplayData>()
      .init_resource::<InvDisplayData>()
      .init_resource::<OverlayData>()
      .init_resource::<InteractDisplayState>()
      .init_resource::<CraftingDisplayState>()
      .init_resource::<MenuClickPending>()
      .init_resource::<CompassData>()
      .init_resource::<CompassWalls>()
      .add_systems(
        PostUpdate,
        (sync_interact_display, sync_crafting_display, sync_compass, sync_ui, build_ui).chain().in_set(GameUi)
      );
  }
}

// ---------------------------------------------------------------------------
// Tree construction
// ---------------------------------------------------------------------------

fn text(s: impl Into<String>, size: f32, color: Color) -> Node { Node::text(s, size, color) }

fn panel_label(s: &str) -> Node { text(s, FONT_SIZE_LABEL, ACCENT) }

fn panel(children: Vec<Node>) -> Node {
  Node::col()
    .w(Val::Percent(100.0))
    .border(1.0, BORDER)
    .radius(4.0)
    .pad(PANEL_PAD)
    .bg(PANEL_BG)
    .children(children)
}

/// Rebuild the whole UI tree from the display resources.
#[allow(clippy::too_many_arguments)]
fn build_ui(
  mut tree: ResMut<UiTree>,
  clock: Res<ClockData>,
  player: Res<PlayerData>,
  hover: Res<HoverInfo>,
  inv: Res<InvDisplayData>,
  overlay: Res<OverlayData>,
  log: Res<LogDisplayData>,
  (abilities, compass, walls, interact, crafting, creator, creator_name): (
    Res<AbilityBarData>,
    Res<CompassData>,
    Res<CompassWalls>,
    Res<InteractDisplayState>,
    Res<CraftingDisplayState>,
    Res<CharacterCreatorData>,
    Res<crate::CreatorName>
  )
) {
  let game_pane = Node::col()
    .grow()
    .justify(Justify::End)
    .align(Align::Stretch)
    .child(compass_node(&compass, &walls))
    .children(dialogue_panel(&overlay))
    .child(ability_bar(&abilities));
  let sidebar = Node::col()
    .w(Val::Percent(SIDEBAR_WIDTH_PERCENT))
    .border_left(1.0, BORDER)
    .pad(PANEL_PAD)
    .bg(PANEL_BG)
    .align(Align::Stretch)
    .child(stats_panel(&player, &clock))
    .child(text("Q: Quest log", FONT_SIZE_SMALL, DIM_TEXT))
    .child(panel(vec![panel_label("Inventory"), text(inv.formatted.clone(), FONT_SIZE_BODY, Color::srgb(0.92, 0.86, 0.58))]))
    .child(hover_panel(&hover))
    .child(message_log(&log));
  let main = Node::col()
    .w(Val::Percent(100.0))
    .h(Val::Percent(100.0))
    .align(Align::Stretch)
    .child(Node::row().grow().align(Align::Stretch).child(game_pane).child(sidebar))
    .child(status_bar(&hover, &clock));
  let mut root = main;
  if let Some(kind) = &overlay.kind
    && let Some(o) = overlay_node(kind, &interact, &crafting, &creator, &creator_name)
  {
    root = root.child(o);
  }
  tree.push(root);
}

fn ability_bar(data: &AbilityBarData) -> Node {
  let mut row = Node::row()
    .w(Val::Percent(100.0))
    .h(Val::Px(36.0))
    .align(Align::Center)
    .pad_xy(10.0, 0.0)
    .border_top(1.0, BORDER)
    .bg(PANEL_BG)
    .child(text("Abilities: ", FONT_SIZE_SMALL, LIGHT_TEXT))
    .child(text(if data.slots.is_empty() { "—" } else { "" }, FONT_SIZE_SMALL, DIM_TEXT));
  for (i, slot) in data.slots.iter().enumerate() {
    let label = match slot.cooldown {
      0 => format!(" {} {} ", i + 1, slot.name),
      cd => format!(" {} {} ({}) ", i + 1, slot.name, cd)
    };
    let selected = data.selected == Some(i);
    let mut n = Node::row().pad(2.0).id(ability_slot_id(i)).child(text(label, FONT_SIZE_SMALL, if selected { PANEL_BG } else { LIGHT_TEXT }));
    if selected {
      n = n.bg(ABILITY_SELECTED_BG);
    }
    row = row.child(n);
  }
  row
}

fn compass_node(data: &CompassData, walls: &CompassWalls) -> Node {
  let mut n = Node::row()
    .absolute(Inset { top: Some(10.0), right: Some(10.0), ..Default::default() })
    .w(Val::Px(COMPASS_DIAMETER))
    .h(Val::Px(COMPASS_DIAMETER))
    .border(1.0, BORDER)
    .radius(COMPASS_DIAMETER / 2.0)
    .bg(PANEL_BG.with_alpha(0.55));
  if walls.0 != Handle::default() {
    n = n.child(
      Node::image(walls.0.clone(), COMPASS_DIAMETER, COMPASS_DIAMETER)
        .absolute(Inset { left: Some(-1.0), top: Some(-1.0), ..Default::default() })
    );
  }
  n = n.child(
    Node::col()
      .absolute(Inset { left: Some(COMPASS_DIAMETER / 2.0 - 3.0), top: Some(COMPASS_DIAMETER / 2.0 - 3.0), ..Default::default() })
      .w(Val::Px(4.0))
      .h(Val::Px(4.0))
      .radius(2.0)
      .bg(DIM_TEXT)
  );
  for icon in data.0.iter().take(COMPASS_MAX_ICONS) {
    n = n.child(Node::image(icon.image.clone(), COMPASS_ICON_PX, COMPASS_ICON_PX).absolute(Inset {
      left: Some(COMPASS_DIAMETER / 2.0 + icon.x - COMPASS_ICON_PX / 2.0 - 1.0),
      top: Some(COMPASS_DIAMETER / 2.0 + icon.y - COMPASS_ICON_PX / 2.0 - 1.0),
      ..Default::default()
    }));
  }
  n
}

fn stats_panel(d: &PlayerData, clock: &ClockData) -> Node {
  let ratio = if d.max_hp > 0 { d.hp as f32 / d.max_hp as f32 } else { 0.0 };
  let pct = (ratio * 100.0).clamp(0.0, 100.0);
  let hp_color = if ratio > 0.66 {
    HP_GREEN
  } else if ratio > 0.33 {
    HP_YELLOW
  } else {
    HP_RED
  };
  let hp_row = Node::row()
    .w(Val::Percent(100.0))
    .align(Align::Center)
    .gap(6.0)
    .child(text("HP:", FONT_SIZE_SMALL, LIGHT_TEXT))
    .child(
      Node::row()
        .grow()
        .h(Val::Px(20.0))
        .radius(3.0)
        .bg(Color::srgb(0.15, 0.15, 0.20))
        .clip()
        .child(Node::col().w(Val::Percent(pct)).h(Val::Percent(100.0)).radius(3.0).bg(hp_color))
    )
    .child(text(format!("{}/{}", d.hp, d.max_hp), FONT_SIZE_SMALL, LIGHT_TEXT));
  let stat = |label: &str, value: String| {
    Node::row()
      .w(Val::Percent(100.0))
      .align(Align::Center)
      .justify(Justify::SpaceBetween)
      .child(text(label, FONT_SIZE_SMALL, DIM_TEXT))
      .child(text(value, FONT_SIZE_SMALL, LIGHT_TEXT))
  };
  let z_name = match d.z {
    0 => "Deep Cave".to_string(),
    1 => "Shallow Cave".to_string(),
    2 => "Surface".to_string(),
    3 => "Building Upper".to_string(),
    z => format!("Level {z}")
  };
  let icon = match clock.mode {
    "RT" => "[Real Time]",
    "TB" => "[Turn Based]",
    m => m
  };
  panel(vec![
    panel_label("Character"),
    hp_row,
    stat("ATK", d.attack.to_string()),
    stat("SPD", format!("{:.1}", d.speed)),
    stat("WPN", d.equipped_weapon.clone().unwrap_or_else(|| "—".into())),
    stat("ARM", d.equipped_armor.clone().unwrap_or_else(|| "—".into())),
    text(format!("{} (z={})", z_name, d.z), FONT_SIZE_SMALL, DIM_TEXT),
    text(format!("{} T:{:.0}", icon, clock.tick), FONT_SIZE_MODE, MODE_LINE),
    text(if d.status_effects.is_empty() { String::new() } else { d.status_effects.join("  ") }, FONT_SIZE_SMALL, HP_RED),
  ])
}

fn hover_panel(h: &HoverInfo) -> Node {
  panel(vec![
    panel_label("Target"),
    text(format!("({}, {})", h.coords.0, h.coords.1), FONT_SIZE_SMALL, DIM_TEXT),
    text(h.tile_name.clone(), FONT_SIZE_BODY, LIGHT_TEXT),
    text(format_entity_hover_block(h), FONT_SIZE_BODY, Color::srgb(0.96, 0.84, 0.55)),
  ])
}

fn format_entity_hover_block(h: &HoverInfo) -> String {
  let mut s = String::new();
  if let Some(ref item) = h.item_name {
    s.push_str(item);
  }
  if let Some(ref name) = h.entity_name {
    if !s.is_empty() {
      s.push('\n');
    }
    s.push_str(name);
    if let Some((hp, max)) = h.entity_hp {
      s.push('\n');
      s.push_str(&format_hp_line(hp, max));
    }
    if let Some(ref f) = h.flavor {
      s.push('\n');
      s.push_str(f);
    }
  }
  s
}

fn format_hp_line(hp: i32, max_hp: i32) -> String {
  let ratio = if max_hp > 0 { hp as f32 / max_hp as f32 } else { 0.0 };
  let filled = (ratio * 10.0).round() as usize;
  format!(
    "[{}{}] {}/{}",
    "█".repeat(filled.min(10)),
    "░".repeat(10usize.saturating_sub(filled.min(10))),
    hp,
    max_hp
  )
}

fn message_log(d: &LogDisplayData) -> Node {
  let lines = Node::col()
    .absolute(Inset { left: Some(0.0), right: Some(0.0), bottom: Some(0.0), ..Default::default() })
    .gap(1.0)
    .children(d.0.iter().map(|line| {
      Node::spans(line.iter().map(|span| (span.text.clone(), span.color.unwrap_or(DIM_TEXT))).collect(), FONT_SIZE_SMALL)
    }));
  Node::col()
    .w(Val::Percent(100.0))
    .grow()
    .radius(4.0)
    .pad(PANEL_PAD)
    .gap(4.0)
    .child(panel_label("Log"))
    .child(Node::col().w(Val::Percent(100.0)).grow().clip().child(lines))
}

fn status_bar(h: &HoverInfo, clock: &ClockData) -> Node {
  Node::row()
    .w(Val::Percent(100.0))
    .h(Val::Px(STATUS_BAR_HEIGHT))
    .border_top(1.0, BORDER)
    .pad_xy(10.0, 0.0)
    .bg(DARK_BG)
    .align(Align::Center)
    .child(
      Node::row()
        .align(Align::Center)
        .gap(16.0)
        .child(text(h.tile_name.clone(), FONT_SIZE_SMALL, DIM_TEXT))
        .child(text(format!("({},{})", h.coords.0, h.coords.1), FONT_SIZE_SMALL, DIM_TEXT))
        .child(
          Node::row()
            .gap(10.0)
            .align(Align::Center)
            .child(text(if clock.mode == "TB" { "TURN-BASED MODE" } else { "" }, FONT_SIZE_MODE, TURN_BASED_BADGE))
            .child(text(format!("{} T:{}", clock.mode, clock.tick), FONT_SIZE_SMALL, MODE_LINE))
        )
    )
}

/// Dialogue choices live inside the game pane at the bottom, with no fullscreen dim.
fn dialogue_panel(data: &OverlayData) -> Option<Node> {
  let Some(OverlayKind::Dialogue { title, options }) = &data.kind else { return None };
  let mut lines: Vec<String> = options.iter().enumerate().map(|(i, t)| format!("{}) {}", i + 1, t)).collect();
  lines.push(String::new());
  lines.push("Space to cancel".into());
  Some(
    Node::col().w(Val::Percent(100.0)).border_top(1.0, BORDER).bg(DIALOGUE_PANEL_BG).child(
      Node::col()
        .w(Val::Percent(100.0))
        .pad(16.0)
        .gap(6.0)
        .child(text(title.clone(), FONT_SIZE_TITLE, LIGHT_TEXT))
        .children(lines.into_iter().map(|l| text(l, FONT_SIZE_BODY, LIGHT_TEXT)))
    )
  )
}

fn overlay_box(min_width: f32, gap: f32) -> Node { Node::col().radius(6.0).pad(16.0).gap(gap).min_w(min_width).bg(DARK_BG) }

fn overlay_node(
  kind: &OverlayKind,
  interact: &InteractDisplayState,
  crafting: &CraftingDisplayState,
  creator: &CharacterCreatorData,
  creator_name: &crate::CreatorName
) -> Option<Node> {
  let boxed = match kind {
    OverlayKind::Dialogue { .. } => return None,
    OverlayKind::Interact { options } => overlay_box(300.0, 2.0)
      .child(text("Use what?", FONT_SIZE_TITLE, LIGHT_TEXT))
      .children(options.iter().enumerate().map(|(i, opt)| {
        let prefix = if interact.selected == i { ">" } else { " " };
        let disabled = interact.disabled.get(i).copied().unwrap_or(false);
        let hi = interact.highlighted.get(i).copied().unwrap_or(false);
        let color = if disabled {
          DISABLED_TEXT
        } else if hi {
          EQUIP_HIGHLIGHT
        } else if interact.selected == i {
          LIGHT_TEXT
        } else {
          DIM_TEXT
        };
        Node::row().w(Val::Percent(100.0)).pad_xy(0.0, 1.0).id(menu_option_id(i)).child(text(format!("{prefix} {opt}"), FONT_SIZE_BODY, color))
      }))
      .child(text("", FONT_SIZE_BODY, DIM_TEXT))
      .child(text("W/S navigate  A/D/Enter confirm  Space cancel", FONT_SIZE_SMALL, DIM_TEXT)),
    OverlayKind::CraftingTable { salvage, craft } => {
      let tabs = Node::row().gap(16.0).pad_xy(0.0, 4.0).children(["Salvage", "Craft"].into_iter().enumerate().map(|(ti, name)| {
        let marker = if crafting.tab == ti { "> " } else { "  " };
        text(format!("{marker}{name}"), FONT_SIZE_BODY, if crafting.tab == ti { ACCENT } else { DIM_TEXT })
      }));
      let entries = if crafting.tab == 0 { salvage } else { craft };
      let mut list = Node::col().w(Val::Percent(100.0));
      if entries.is_empty() {
        list = list.child(text("  (nothing available)", FONT_SIZE_BODY, DIM_TEXT));
      } else {
        for (i, e) in entries.iter().enumerate() {
          if i < crafting.scroll || i >= crafting.scroll + crate::CRAFT_VISIBLE_ROWS {
            continue;
          }
          let base = if e.craftable { CRAFT_AVAILABLE } else { CRAFT_UNAVAILABLE };
          let prefix = if crafting.selected == i { "> " } else { "  " };
          list = list.child(
            Node::col()
              .w(Val::Percent(100.0))
              .style(|s| s.padding = crate::engine::ui::Edges { left: 4.0, right: 4.0, top: 1.0, bottom: 1.0 })
              .child(text(format!("{prefix}{}", e.label), FONT_SIZE_BODY, if crafting.selected == i { LIGHT_TEXT } else { base }))
              .child(text(format!("    {}", e.detail), FONT_SIZE_SMALL, CRAFT_DETAIL))
          );
        }
      }
      overlay_box(420.0, 2.0)
        .child(text("Crafting Table", FONT_SIZE_TITLE, LIGHT_TEXT))
        .child(tabs)
        .child(Node::col().w(Val::Percent(100.0)).pad_xy(0.0, 4.0).child(Node::col().w(Val::Percent(100.0)).h(Val::Px(1.0)).bg(BORDER)))
        .child(list)
        .child(text(if crafting.scroll > 0 { "  ▲ more above" } else { "" }, FONT_SIZE_SMALL, DIM_TEXT))
        .child(text("", FONT_SIZE_SMALL, DIM_TEXT))
        .child(text("A/D tab  W/S navigate  Enter confirm  Space close", FONT_SIZE_SMALL, DIM_TEXT))
    }
    OverlayKind::QuestLog { entries } => {
      let mut lines: Vec<String> = Vec::new();
      if entries.is_empty() {
        lines.push("No quests.".into());
      }
      for e in entries {
        let status = if e.completed {
          " [DONE]"
        } else if e.failed {
          " [FAILED]"
        } else {
          ""
        };
        lines.push(format!("● {}{status}", e.name));
        lines.push(format!("  {}", e.journal));
        for obj in &e.objectives {
          lines.push(format!("  - {obj}"));
        }
        lines.push(String::new());
      }
      lines.push("Q / Space to close".into());
      overlay_box(400.0, 0.0)
        .child(text("Quest Log", FONT_SIZE_TITLE, LIGHT_TEXT))
        .children(lines.into_iter().map(|l| text(l, FONT_SIZE_BODY, LIGHT_TEXT)))
    }
    OverlayKind::CharacterCreator => {
      let name_line = if creator_name.0.is_empty() { "Name: _".to_string() } else { format!("Name: {}_", creator_name.0) };
      overlay_box(300.0, 2.0)
        .child(text("Create Character", FONT_SIZE_TITLE, LIGHT_TEXT))
        .child(text(name_line, FONT_SIZE_BODY, DIM_TEXT))
        .child(text("", FONT_SIZE_BODY, DIM_TEXT))
        .children(STARTING_CHOICES.iter().enumerate().map(|(i, choice)| {
          let cursor = if creator.cursor == i { ">" } else { " " };
          let mark = if creator.selected.contains(&i) { "+" } else { " " };
          let color = if creator.selected.contains(&i) {
            EQUIP_HIGHLIGHT
          } else if creator.cursor == i {
            LIGHT_TEXT
          } else {
            DIM_TEXT
          };
          Node::row()
            .w(Val::Percent(100.0))
            .pad_xy(0.0, 1.0)
            .id(creator_option_id(CreatorOption::Choice(i)))
            .child(text(format!("{cursor}{mark} {}", choice.item.name()), FONT_SIZE_BODY, color))
        }))
        .child(text("", FONT_SIZE_BODY, DIM_TEXT))
        .child(text("↑/↓ navigate  ·  Space/Enter toggle  ·  Tab begin", FONT_SIZE_SMALL, DIM_TEXT))
    }
    OverlayKind::PauseMain | OverlayKind::PauseControls => {
      let (label, lines): (&str, Vec<&str>) = match kind {
        OverlayKind::PauseMain => ("Paused", vec!["1) Resume", "2) Controls", "3) Quit Game", "", "Space to resume"]),
        _ => ("Controls", vec![
          "WASD / Arrows   move",
          "Space           use / interact",
          ".               wait",
          "?               controls",
          "Q               quest log",
          "Tab             pause menu",
        ])
      };
      overlay_box(0.0, 0.0)
        .child(text(label, FONT_SIZE_TITLE, LIGHT_TEXT))
        .children(lines.into_iter().map(|l| text(l, FONT_SIZE_BODY, LIGHT_TEXT)))
    }
  };
  Some(Node::fill_overlay(OVERLAY_DIM).child(boxed))
}

/// Repaint the [`CompassWalls`] image: for each dial pixel, invert the horizon
/// projection back to tile space and paint gray scaled by wall coverage.
/// A pixel's footprint in tile space grows toward the rim (many tiles per
/// pixel), so each pixel takes a 3×3 sub-sample grid and uses the fraction of
/// wall hits as alpha — distant walls fade instead of aliasing away.
fn draw_compass_walls(image: &mut Image, level: &crate::level::Level, px: i32, py: i32) {
  let side = COMPASS_DIAMETER as usize;
  let data = image.data.as_mut().expect("compass wall image has CPU data");
  let centre = COMPASS_DIAMETER / 2.0;
  const SUB: usize = 3;
  for iy in 0..side {
    for ix in 0..side {
      let hits = (0..SUB * SUB).fold(0, |hits, s| {
        let (sx, sy) = ((s % SUB) as f32, (s / SUB) as f32);
        let (fx, fy) = (ix as f32 + (sx + 0.5) / SUB as f32 - centre,
                        iy as f32 + (sy + 0.5) / SUB as f32 - centre);
        let r = fx.hypot(fy);
        // Invert r = R·d/(d+K): d = K·r/(R−r). Past ~8× the half-distance the
        // projection crams everything into a couple of rim pixels — cut it off.
        let d = COMPASS_HALF_DIST * r / (COMPASS_RADIUS - r);
        let wall = r < COMPASS_RADIUS - 1.0
          && d < COMPASS_HALF_DIST * 8.0
          && level
            .get(px + (fx * d / r.max(0.001)).round() as i32,
                 py + (fy * d / r.max(0.001)).round() as i32)
            .is_some_and(|t| !t.walkable());
        hits + wall as u32
      });
      let alpha = (160 * hits / (SUB * SUB) as u32) as u8;
      let pixel: [u8; 4] = [150, 150, 150, alpha];
      data[(iy * side + ix) * 4..][..4].copy_from_slice(&pixel);
    }
  }
}

/// Project every [`ShowOnCompass`] entity on the player's z-level onto the compass dial.
fn sync_compass(
  player_q: Query<&Location, With<crate::Player>>,
  marked_q: Query<(&Location, &Glyph), With<ShowOnCompass>>,
  current: Res<crate::CurrentZone>,
  mut cache: ResMut<PaletteImageCache>,
  mut images: ResMut<Assets<Image>>,
  mut data: ResMut<CompassData>,
  mut walls: ResMut<CompassWalls>,
  mut walls_drawn_at: Local<Option<(i32, i32, usize)>>
) {
  let mut icons = Vec::new();
  if let Ok(&Location::Coords { x: px, y: py, z: pz, .. }) = player_q.single() {
    if walls.0 == Handle::default() {
      let side = COMPASS_DIAMETER as u32;
      walls.0 = images.add(Image::new_fill(
        Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default()
      ));
    }
    if *walls_drawn_at != Some((px, py, pz)) {
      *walls_drawn_at = Some((px, py, pz));
      // get_mut bumps the asset version → one GPU re-upload, only on player movement.
      draw_compass_walls(
        images.get_mut(&walls.0).expect("compass wall image exists"),
        current.0.level(pz),
        px,
        py
      );
    }
    for (loc, glyph) in &marked_q {
      if let &Location::Coords { x, y, z, .. } = loc
        && z == pz
        && let Some(path) = glyph.texture
      {
        // Tile y grows downward on screen, same as UI y — bearings map directly.
        let (dx, dy) = ((x - px) as f32, (y - py) as f32);
        let d = dx.hypot(dy);
        let r = COMPASS_RADIUS * d / (d + COMPASS_HALF_DIST);
        let scale = if d > 0.0 { r / d } else { 0.0 };
        // White-on-white bake: solid white silhouette, Skyrim-marker style. Cached by key.
        let image =
          palette_sprite_handle(path, Color::WHITE, Color::WHITE, &mut cache, &mut images);
        icons.push(CompassIcon { image, x: dx * scale, y: dy * scale });
      }
    }
    // Stable order so markers keep their slots and signals only fire on real movement.
    icons.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    icons.truncate(COMPASS_MAX_ICONS);
  }
  if data.0 != icons {
    data.0 = icons
  }
}

#[derive(Resource, Clone, Default, PartialEq)]
pub struct OverlayData {
  pub kind: Option<OverlayKind>
}

// ---------------------------------------------------------------------------
// sync_ui — reads the world, writes display resources
// ---------------------------------------------------------------------------

fn sync_crafting_display(
  ui: Res<crate::UiState>,
  mut state: ResMut<CraftingDisplayState>
) {
  let new = if let &crate::CraftingMenu::Open { tab, selected, scroll, .. } = &ui.crafting
  {
    CraftingDisplayState { tab, selected, scroll }
  } else {
    CraftingDisplayState::default()
  };
  if *state != new {
    *state = new;
  }
}

fn sync_interact_display(
  ui: Res<crate::UiState>,
  mut state: ResMut<InteractDisplayState>
) {
  let new = if let crate::InteractMenu::Open { selected, highlighted, disabled, .. } =
    &ui.interact
  {
    InteractDisplayState {
      selected: *selected,
      highlighted: highlighted.clone(),
      disabled: disabled.clone()
    }
  } else {
    InteractDisplayState::default()
  };
  if *state != new {
    *state = new;
  }
}

fn sync_ui(
  clock: Res<Clock>,
  player_q: Query<
    (
      &Location,
      &Stats,
      &crate::Inventory,
      &Loadout,
      Option<&crate::entities::Grabbed>,
      Option<&crate::entities::Invisible>
    ),
    With<crate::Player>
  >,
  ui: Res<crate::UiState>,
  current: Res<crate::CurrentZone>,
  fov: Res<crate::Fov>,
  index: Res<crate::combat::TileEntityIndex>,
  named_q: Query<(&Named, Option<&Stats>, Option<&crate::entities::Corpse>)>,
  item_glyph_q: Query<&crate::ItemGlyph>,
  windows: Query<&Window>,
  camera_q: Query<(&Camera, &GlobalTransform), With<crate::post_process::GameCamera>>,
  (mut clock_data, mut player_data, mut hover_info, mut inv_display, mut overlay): (
    ResMut<ClockData>,
    ResMut<PlayerData>,
    ResMut<HoverInfo>,
    ResMut<InvDisplayData>,
    ResMut<OverlayData>
  ),
  res_log: Res<LogEntries>,
  mut log_display: ResMut<LogDisplayData>,
  quest_log: Res<crate::quest::QuestLog>
) {
  // ── Clock ──
  *clock_data = ClockData {
    mode: match clock.mode {
      crate::TimeMode::RealTime => "RT",
      crate::TimeMode::TurnBased => "TB"
    },
    tick: clock.time
  };

  // ── Player stats ──
  if let Ok((pos, stats, inv, loadout, grabbed, invisible)) = player_q.single()
    && let &Location::Coords { x: px, y: py, z: pz, .. } = pos
  {
    let mut effects = Vec::new();
    if let Some(g) = grabbed {
      effects.push(format!("GRABBED ({})", g.turns_remaining));
    }
    if let Some(i) = invisible {
      effects.push(format!("INVISIBLE ({})", i.0));
    }
    *player_data = PlayerData {
      hp: stats.hp,
      max_hp: stats.max_hp,
      attack: stats.attack + loadout.weapon_attack_bonus(),
      speed: stats.move_speed,
      x: px,
      y: py,
      z: pz,
      equipped_weapon: loadout.weapon().map(|w| w.name().to_string()),
      equipped_armor: loadout.armor_item().map(|a| a.name().to_string()),
      status_effects: effects
    };

    inv_display.formatted = if inv.0.is_empty() {
      "(empty)".into()
    } else {
      mapv(
        |(item, count): (&crate::level::Item, &u32)| {
          format!("{}x {}", count, item.name())
        },
        &inv.0
      )
      .join("\n")
    };
  }

  // ── Hover info ──
  *hover_info = compute_hover_info(
    &windows,
    &camera_q,
    &current,
    player_q,
    &fov,
    &index,
    &named_q,
    &item_glyph_q
  );

  // ── Overlay state — only write when the value actually changes ──
  let new_overlay_kind = match ui.pause {
    crate::PauseMenu::Closed => None,
    crate::PauseMenu::Main => Some(OverlayKind::PauseMain),
    crate::PauseMenu::Controls => Some(OverlayKind::PauseControls)
  }
  .or_else(|| match &ui.interact {
    crate::InteractMenu::Open { options, .. } => {
      Some(OverlayKind::Interact { options: mapv(|o| o.label.clone(), options) })
    }
    crate::InteractMenu::Closed => None
  })
  .or_else(|| match &ui.crafting {
    crate::CraftingMenu::Open { salvage_entries, craft_entries, .. } => {
      Some(OverlayKind::CraftingTable {
        salvage: salvage_entries.clone(),
        craft: craft_entries.clone()
      })
    }
    crate::CraftingMenu::Closed => None
  })
  .or_else(|| match &ui.dialogue {
    crate::DialogueState::Open { speaker, tree, node_name, .. } => {
      let visible = tree.visible_choices(node_name, &quest_log);
      let options: Vec<String> = visible.iter().map(|c| c.text.to_string()).collect();
      Some(OverlayKind::Dialogue {
        title: format!("What do you say? ({speaker})"),
        options
      })
    }
    crate::DialogueState::Closed => None
  })
  .or_else(|| if ui.quest_log_open {
    let entries = quest_log.all_quests().iter().map(|&(id, name, completed, failed)| {
      QuestLogEntry {
        name: name.to_string(),
        journal: quest_log.journal(id).unwrap_or("").to_string(),
        objectives: quest_log.objectives(id).iter().map(|s| {
          if id == crate::quest::ALIEN_HUNT.id && s.contains("/10") {
            let kills = quest_log.flag(id, crate::quest::ALIEN_HUNT_KILL_FLAG);
            format!("Kill aliens ({kills}/10)")
          } else {
            s.to_string()
          }
        }).collect(),
        completed,
        failed,
      }
    }).collect();
    Some(OverlayKind::QuestLog { entries })
  } else {
    None
  })
  .or_else(|| if ui.creator_open {
    Some(OverlayKind::CharacterCreator)
  } else {
    None
  });
  if overlay.kind != new_overlay_kind {
    overlay.kind = new_overlay_kind;
  }

  // ── Log: oldest at top, newest at bottom; keep last 50 lines ──
  {
    let n = res_log.0.len();
    let start = n.saturating_sub(50);
    let new_lines: Vec<LogLine> = if n == 0 {
      vec![vec![LogSpan::plain("\u{2014}")]]
    } else {
      res_log.0[start..].to_vec()
    };
    if log_display.0 != new_lines {
      log_display.0 = new_lines;
    }
  }
}

fn compute_hover_info(
  windows: &Query<&Window>,
  camera_q: &Query<(&Camera, &GlobalTransform), With<crate::post_process::GameCamera>>,
  current: &crate::CurrentZone,
  player_q: Query<
    (
      &Location,
      &Stats,
      &crate::Inventory,
      &Loadout,
      Option<&crate::entities::Grabbed>,
      Option<&crate::entities::Invisible>
    ),
    With<crate::Player>
  >,
  fov: &crate::Fov,
  index: &crate::combat::TileEntityIndex,
  named_q: &Query<(&Named, Option<&Stats>, Option<&crate::entities::Corpse>)>,
  item_glyph_q: &Query<&crate::ItemGlyph>
) -> HoverInfo {
  let empty = HoverInfo {
    coords: (0, 0),
    tile_name: "—".into(),
    item_name: None,
    entity_name: None,
    entity_hp: None,
    flavor: None
  };

  if let Ok(window) = windows.single()
    && let Ok((camera, cam_tf)) = camera_q.single()
    && let Ok((ploc, _, _, _, _, _)) = player_q.single()
    && let Location::Coords { z: pz, .. } = *ploc
  {
    let level = current.0.level(pz);
    let pick = |w: &Window,
                c: &Camera,
                ct: &GlobalTransform,
                lw: usize,
                lh: usize|
     -> Option<(i32, i32)> {
      let cursor = w.cursor_position()?;
      game_pane_rect(w)
        .contains(cursor)
        .then(|| c.viewport_to_world_2d(ct, cursor).ok())
        .flatten()
        .map(|world| world_to_level_cell(world, lw, lh))
        .filter(|&(tx, ty)| {
          tx >= 0 && ty >= 0 && (tx as usize) < lw && (ty as usize) < lh
        })
    };
    if let Some((tx, ty)) = pick(window, camera, cam_tf, level.width, level.height) {
      let visible = fov.0.is_visible(tx as usize, ty as usize);
      if visible {
        let tile = level.tiles[ty as usize][tx as usize];
        let tile_name = tile.name().to_string();

        // Look for entity on this tile
        let (entity_name, entity_hp, flavor) = if visible {
          index
            .0
            .get(&(tx, ty, pz))
            .and_then(|entities| {
              entities.iter().find_map(|&e| {
                named_q.get(e).ok().map(|(named, stats, corpse)| {
                  let is_corpse = corpse.is_some();
                  (
                    Some(if is_corpse {
                      format!("dead {}", named.name)
                    } else {
                      named.name.to_string()
                    }),
                    stats.map(|s| (s.hp, s.max_hp)),
                    if is_corpse { None } else { Some(named.flavor.to_string()) }
                  )
                })
              })
            })
            .unwrap_or((None, None, None))
        } else {
          (None, None, None)
        };

        let item_name = {
          let mut items: Vec<_> = item_glyph_q
            .iter()
            .filter(|ig| ig.x == tx as usize && ig.y == ty as usize && ig.z == pz)
            .map(|ig| ig.item)
            .collect();
          if items.is_empty() {
            None
          } else {
            items.sort_by_key(|i| i.name());
            let mut parts = Vec::new();
            let mut i = 0;
            while i < items.len() {
              let item = items[i];
              let count = items[i..].iter().take_while(|&&it| it == item).count();
              parts.push(if count > 1 {
                format!("{} x{}", item.name(), count)
              } else {
                item.name().to_string()
              });
              i += count;
            }
            Some(parts.join(", "))
          }
        };
        HoverInfo {
          coords: (tx, ty),
          tile_name,
          item_name,
          entity_name,
          entity_hp,
          flavor
        }
      } else {
        empty
      }
    } else {
      empty
    }
  } else {
    empty
  }
}

