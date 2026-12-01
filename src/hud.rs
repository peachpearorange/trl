//! The HUD and menus, rebuilt as a node tree every frame from the world.
//!
//! Layout: a row of [transparent game pane (compass, dialogue, ability bar) |
//! sidebar], a status bar, and an optional dimmed overlay for menus.

use {crate::{abilities::AbilitySlot,
             actions::{CRAFT_VISIBLE_ROWS, Menu, Pause, STARTING_CHOICES, ability_slot_id, craft_entries, creator_choice_id, is_disabled,
                       is_equipped, menu_option_id},
             engine::{prelude::*, ui::Edges},
             entities::Kind,
             quest,
             view::{GAME_VIEWPORT_WIDTH_FRAC, STATUS_BAR_HEIGHT, View},
             world::{LogLine, TimeMode, World}}};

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


/// Compass wall image, redrawn when the player moves.
#[derive(Default)]
pub struct Hud {
  walls: Option<ImageId>,
  walls_at: Option<(i32, i32, usize, u32)>
}

/// What the cursor is over.
#[derive(Clone, Default)]
pub struct HoverInfo {
  pub coords: (i32, i32),
  pub tile_name: String,
  pub item_name: Option<String>,
  pub entity_name: Option<String>,
  pub entity_hp: Option<(i32, i32)>,
  pub flavor: Option<String>
}

pub fn hover_info(w: &World, tile: Option<(i32, i32)>) -> HoverInfo {
  let (_, _, z) = w.player_at();
  let Some((tx, ty)) = tile.filter(|&(x, y)| w.visible(x, y) && w.level(z).get(x, y).is_some()) else {
    return HoverInfo { tile_name: "—".into(), ..Default::default() };
  };
  let mut h = HoverInfo { coords: (tx, ty), tile_name: w.level(z).get(tx, ty).unwrap().name().to_string(), ..Default::default() };
  if let Some(o) = w.at_tile(tx, ty, z).into_iter().filter_map(|id| w.objects.get(id)).find(|o| !matches!(o.kind, Kind::Item(_)) && !o.name.name.is_empty()) {
    let corpse = matches!(o.kind, Kind::Corpse);
    h.entity_name = Some(if corpse { format!("dead {}", o.name.name) } else { o.name.name.to_string() });
    h.entity_hp = o.creature().map(|c| (c.stats.hp, c.stats.max_hp));
    h.flavor = (!corpse).then(|| o.name.flavor.to_string());
  }
  let mut items: Vec<_> = w.items_at(tx, ty, z).into_iter().map(|(_, i)| i).collect();
  if !items.is_empty() {
    items.sort_by_key(|i| i.name());
    let mut parts = Vec::new();
    for chunk in items.chunk_by(|a, b| a == b) {
      parts.push(if chunk.len() > 1 { format!("{} x{}", chunk[0].name(), chunk.len()) } else { chunk[0].name().to_string() });
    }
    h.item_name = Some(parts.join(", "));
  }
  h
}

pub struct ClockData {
  pub mode: &'static str,
  pub tick: u64
}

pub struct PlayerData {
  pub hp: i32,
  pub max_hp: i32,
  pub attack: i32,
  pub speed: f32,
  pub z: usize,
  pub equipped_weapon: Option<String>,
  pub equipped_armor: Option<String>,
  pub status_effects: Vec<String>
}

impl Hud {
  #[allow(clippy::too_many_arguments)]
  pub fn build(&mut self, cx: &mut Cx, w: &World, view: &mut View, menu: &Menu, slots: &[AbilitySlot], selected: Option<usize>, hover: &HoverInfo) {
    let clock = ClockData { mode: if w.clock.mode == TimeMode::RealTime { "RT" } else { "TB" }, tick: w.clock.time };
    let pc = w.pc();
    let (_, _, pz) = w.player_at();
    let mut effects = Vec::new();
    if let Some((_, t)) = pc.grabbed {
      effects.push(format!("GRABBED ({t})"));
    }
    if pc.invisible > 0 {
      effects.push(format!("INVISIBLE ({})", pc.invisible));
    }
    let player = PlayerData {
      hp: pc.stats.hp,
      max_hp: pc.stats.max_hp,
      attack: pc.stats.attack + pc.loadout.weapon_attack_bonus(),
      speed: pc.stats.move_speed,
      z: pz,
      equipped_weapon: pc.loadout.weapon().map(|i| i.name().to_string()),
      equipped_armor: pc.loadout.armor_item().map(|i| i.name().to_string()),
      status_effects: effects
    };
    let mut inv: Vec<String> = w.inventory.iter().map(|(i, n)| format!("{n}x {}", i.name())).collect();
    inv.sort();
    let inv = if inv.is_empty() { "(empty)".to_string() } else { inv.join("\n") };
    let compass = self.compass(cx, w, view);
    let game_pane = Node::col()
      .grow()
      .justify(Justify::End)
      .align(Align::Stretch)
      .child(compass)
      .children(dialogue_panel(w, menu))
      .child(ability_bar(slots, selected));
    let sidebar = Node::col()
      .w(Val::Percent(SIDEBAR_WIDTH_PERCENT))
      .border_left(1.0, BORDER)
      .pad(PANEL_PAD)
      .bg(PANEL_BG)
      .align(Align::Stretch)
      .child(stats_panel(&player, &clock))
      .child(text("Q: Quest log", FONT_SIZE_SMALL, DIM_TEXT))
      .child(panel(vec![panel_label("Inventory"), text(inv, FONT_SIZE_BODY, Color::srgb(0.92, 0.86, 0.58))]))
      .child(hover_panel(hover))
      .child(message_log(&w.log));
    let mut root = Node::col()
      .w(Val::Percent(100.0))
      .h(Val::Percent(100.0))
      .align(Align::Stretch)
      .child(Node::row().grow().align(Align::Stretch).child(game_pane).child(sidebar))
      .child(status_bar(hover, &clock));
    if let Some(o) = overlay(w, menu) {
      root = root.child(Node::fill_overlay(OVERLAY_DIM).child(o));
    }
    cx.ui.push(root);
  }

  fn compass(&mut self, cx: &mut Cx, w: &World, view: &mut View) -> Node {
    let images = &mut cx.gfx.images;
    let (px, py, pz) = w.player_at();
    let walls = *self.walls.get_or_insert_with(|| images.add(Image::filled(COMPASS_DIAMETER as u32, COMPASS_DIAMETER as u32, [0; 4])));
    if self.walls_at != Some((px, py, pz, w.zone_gen)) {
      self.walls_at = Some((px, py, pz, w.zone_gen));
      draw_compass_walls(images.get_mut(walls).unwrap(), w.level(pz), px, py);
    }
    let mut icons: Vec<(f32, f32, ImageId)> = Vec::new();
    for (_, o) in w.objects.iter() {
      if let (true, Some((x, y, z)), Some(path)) = (o.compass, o.at(), o.glyph.texture)
        && z == pz
      {
        let (dx, dy) = ((x - px) as f32, (y - py) as f32);
        let d = dx.hypot(dy);
        let k = if d > 0.0 { COMPASS_RADIUS * d / (d + COMPASS_HALF_DIST) / d } else { 0.0 };
        icons.push((dx * k, dy * k, view.silhouette(images, path)));
      }
    }
    icons.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let c = COMPASS_DIAMETER / 2.0;
    let at = |l: f32, t: f32| Inset { left: Some(l), top: Some(t), ..Default::default() };
    Node::row()
      .absolute(Inset { top: Some(10.0), right: Some(10.0), ..Default::default() })
      .w(Val::Px(COMPASS_DIAMETER))
      .h(Val::Px(COMPASS_DIAMETER))
      .border(1.0, BORDER)
      .radius(c)
      .bg(PANEL_BG.with_alpha(0.55))
      .child(Node::image(walls, COMPASS_DIAMETER, COMPASS_DIAMETER).absolute(at(-1.0, -1.0)))
      .child(Node::col().absolute(at(c - 3.0, c - 3.0)).w(Val::Px(4.0)).h(Val::Px(4.0)).radius(2.0).bg(DIM_TEXT))
      .children(icons.into_iter().take(COMPASS_MAX_ICONS).map(|(x, y, img)| {
        Node::image(img, COMPASS_ICON_PX, COMPASS_ICON_PX).absolute(at(c + x - COMPASS_ICON_PX / 2.0 - 1.0, c + y - COMPASS_ICON_PX / 2.0 - 1.0))
      }))
  }
}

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

fn ability_bar(slots: &[AbilitySlot], selected: Option<usize>) -> Node {
  let mut row = Node::row()
    .w(Val::Percent(100.0))
    .h(Val::Px(36.0))
    .align(Align::Center)
    .pad_xy(10.0, 0.0)
    .border_top(1.0, BORDER)
    .bg(PANEL_BG)
    .child(text("Abilities: ", FONT_SIZE_SMALL, LIGHT_TEXT))
    .child(text(if slots.is_empty() { "—" } else { "" }, FONT_SIZE_SMALL, DIM_TEXT));
  for (i, slot) in slots.iter().enumerate() {
    let label = match slot.cooldown {
      0 => format!(" {} {} ", i + 1, slot.name),
      cd => format!(" {} {} ({cd}) ", i + 1, slot.name)
    };
    let sel = selected == Some(i);
    let mut n = Node::row().pad(2.0).id(ability_slot_id(i)).child(text(label, FONT_SIZE_SMALL, if sel { PANEL_BG } else { LIGHT_TEXT }));
    if sel {
      n = n.bg(ABILITY_SELECTED_BG);
    }
    row = row.child(n);
  }
  row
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

fn message_log(log: &[LogLine]) -> Node {
  let start = log.len().saturating_sub(50);
  let lines = Node::col()
    .absolute(Inset { left: Some(0.0), right: Some(0.0), bottom: Some(0.0), ..Default::default() })
    .gap(1.0)
    .children(log[start..].iter().map(|line| Node::spans(line.iter().map(|s| (s.text.clone(), s.color.unwrap_or(DIM_TEXT))).collect(), FONT_SIZE_SMALL)));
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

/// Dialogue choices sit at the bottom of the game pane, with no dimming.
fn dialogue_panel(w: &World, menu: &Menu) -> Option<Node> {
  let Menu::Dialogue { speaker, tree, node } = menu else { return None };
  let name = w.objects.get(*speaker).map_or("?".into(), |o| o.name.name.to_string());
  let mut lines: Vec<String> = tree.visible_choices(node, &w.quests).iter().enumerate().map(|(i, c)| format!("{}) {}", i + 1, c.text)).collect();
  lines.push(String::new());
  lines.push("Space to cancel".into());
  Some(
    Node::col().w(Val::Percent(100.0)).border_top(1.0, BORDER).bg(DIALOGUE_PANEL_BG).child(
      Node::col()
        .w(Val::Percent(100.0))
        .pad(16.0)
        .gap(6.0)
        .child(text(format!("What do you say? ({name})"), FONT_SIZE_TITLE, LIGHT_TEXT))
        .children(lines.into_iter().map(|l| text(l, FONT_SIZE_BODY, LIGHT_TEXT)))
    )
  )
}

fn overlay_box(min_width: f32, gap: f32) -> Node { Node::col().radius(6.0).pad(16.0).gap(gap).min_w(min_width).bg(DARK_BG) }

fn overlay(w: &World, menu: &Menu) -> Option<Node> {
  Some(match menu {
    Menu::None | Menu::Dialogue { .. } => return None,
    Menu::Interact { options, selected } => {
      let l = &w.pc().loadout;
      overlay_box(300.0, 2.0)
        .child(text("Use what?", FONT_SIZE_TITLE, LIGHT_TEXT))
        .children(options.iter().enumerate().map(|(i, opt)| {
          let equipped = match opt.action {
            crate::actions::Action::Equip(it) | crate::actions::Action::Unequip(it) => is_equipped(l, it),
            _ => false
          };
          let color = if is_disabled(l, &opt.action) {
            DISABLED_TEXT
          } else if equipped {
            EQUIP_HIGHLIGHT
          } else if *selected == i {
            LIGHT_TEXT
          } else {
            DIM_TEXT
          };
          let prefix = if *selected == i { ">" } else { " " };
          Node::row().w(Val::Percent(100.0)).pad_xy(0.0, 1.0).id(menu_option_id(i)).child(text(format!("{prefix} {}", opt.label), FONT_SIZE_BODY, color))
        }))
        .child(text("", FONT_SIZE_BODY, DIM_TEXT))
        .child(text("W/S navigate  A/D/Enter confirm  Space cancel", FONT_SIZE_SMALL, DIM_TEXT))
    }
    Menu::Crafting { tab, selected, scroll } => {
      let tabs = Node::row().gap(16.0).pad_xy(0.0, 4.0).children(["Salvage", "Craft"].into_iter().enumerate().map(|(ti, name)| {
        let marker = if *tab == ti { "> " } else { "  " };
        text(format!("{marker}{name}"), FONT_SIZE_BODY, if *tab == ti { ACCENT } else { DIM_TEXT })
      }));
      let entries = craft_entries(w, *tab);
      let mut list = Node::col().w(Val::Percent(100.0));
      if entries.is_empty() {
        list = list.child(text("  (nothing available)", FONT_SIZE_BODY, DIM_TEXT));
      }
      for (i, e) in entries.iter().enumerate().skip(*scroll).take(CRAFT_VISIBLE_ROWS) {
        let base = if e.craftable { CRAFT_AVAILABLE } else { CRAFT_UNAVAILABLE };
        let prefix = if *selected == i { "> " } else { "  " };
        list = list.child(
          Node::col()
            .w(Val::Percent(100.0))
            .style(|s| s.padding = Edges { left: 4.0, right: 4.0, top: 1.0, bottom: 1.0 })
            .child(text(format!("{prefix}{}", e.label), FONT_SIZE_BODY, if *selected == i { LIGHT_TEXT } else { base }))
            .child(text(format!("    {}", e.detail), FONT_SIZE_SMALL, CRAFT_DETAIL))
        );
      }
      overlay_box(420.0, 2.0)
        .child(text("Crafting Table", FONT_SIZE_TITLE, LIGHT_TEXT))
        .child(tabs)
        .child(Node::col().w(Val::Percent(100.0)).pad_xy(0.0, 4.0).child(Node::col().w(Val::Percent(100.0)).h(Val::Px(1.0)).bg(BORDER)))
        .child(list)
        .child(text(if *scroll > 0 { "  ▲ more above" } else { "" }, FONT_SIZE_SMALL, DIM_TEXT))
        .child(text("", FONT_SIZE_SMALL, DIM_TEXT))
        .child(text("A/D tab  W/S navigate  Enter confirm  Space close", FONT_SIZE_SMALL, DIM_TEXT))
    }
    Menu::QuestLog => {
      let q = &w.quests;
      let mut lines: Vec<String> = Vec::new();
      let all = q.all_quests();
      if all.is_empty() {
        lines.push("No quests.".into());
      }
      for (id, name, completed, failed) in all {
        let status = if completed { " [DONE]" } else if failed { " [FAILED]" } else { "" };
        lines.push(format!("● {name}{status}"));
        lines.push(format!("  {}", q.journal(id).unwrap_or("")));
        for obj in q.objectives(id) {
          lines.push(if id == quest::ALIEN_HUNT.id && obj.contains("/10") {
            format!("  - Kill aliens ({}/10)", q.flag(id, quest::ALIEN_HUNT_KILL_FLAG))
          } else {
            format!("  - {obj}")
          });
        }
        lines.push(String::new());
      }
      lines.push("Q / Space to close".into());
      overlay_box(400.0, 0.0)
        .child(text("Quest Log", FONT_SIZE_TITLE, LIGHT_TEXT))
        .children(lines.into_iter().map(|l| text(l, FONT_SIZE_BODY, LIGHT_TEXT)))
    }
    Menu::Creator { cursor, picks, name } => {
      let name_line = format!("Name: {name}_");
      overlay_box(300.0, 2.0)
        .child(text("Create Character", FONT_SIZE_TITLE, LIGHT_TEXT))
        .child(text(name_line, FONT_SIZE_BODY, DIM_TEXT))
        .child(text("", FONT_SIZE_BODY, DIM_TEXT))
        .children(STARTING_CHOICES.iter().enumerate().map(|(i, choice)| {
          let picked = picks.contains(&i);
          let color = if picked { EQUIP_HIGHLIGHT } else if *cursor == i { LIGHT_TEXT } else { DIM_TEXT };
          let label = format!("{}{} {}", if *cursor == i { ">" } else { " " }, if picked { "+" } else { " " }, choice.item.name());
          Node::row().w(Val::Percent(100.0)).pad_xy(0.0, 1.0).id(creator_choice_id(i)).child(text(label, FONT_SIZE_BODY, color))
        }))
        .child(text("", FONT_SIZE_BODY, DIM_TEXT))
        .child(text("↑/↓ navigate  ·  Space/Enter toggle  ·  Tab begin", FONT_SIZE_SMALL, DIM_TEXT))
    }
    Menu::Pause(p) => {
      let (label, lines): (&str, &[&str]) = match p {
        Pause::Main => ("Paused", &["1) Resume", "2) Controls", "3) Quit Game", "", "Space to resume"]),
        Pause::Controls => ("Controls", &[
          "WASD / Arrows   move",
          "Space           use / interact",
          ".               wait",
          "T               real-time / turn-based",
          "1-9, click      abilities",
          "Q               quest log",
          "Tab             pause menu",
          "",
          "Space to go back"
        ])
      };
      overlay_box(0.0, 0.0).child(text(label, FONT_SIZE_TITLE, LIGHT_TEXT)).children(lines.iter().map(|l| text(*l, FONT_SIZE_BODY, LIGHT_TEXT)))
    }
  })
}

/// Repaint the [`CompassWalls`] image: for each dial pixel, invert the horizon
/// projection back to tile space and paint gray scaled by wall coverage.
/// A pixel's footprint in tile space grows toward the rim (many tiles per
/// pixel), so each pixel takes a 3×3 sub-sample grid and uses the fraction of
/// wall hits as alpha — distant walls fade instead of aliasing away.
fn draw_compass_walls(image: &mut Image, level: &crate::level::Level, px: i32, py: i32) {
  let side = COMPASS_DIAMETER as usize;
  let data = &mut image.data;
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

