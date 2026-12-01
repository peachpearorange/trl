//! What the player can do: menus (pause, interact, crafting, dialogue, quest
//! log, character creator), interactions with objects, and moving / bumping.

use {crate::{combat::{attack_npc, set_door},
             crafting,
             engine::{input::Input, prelude::*},
             entities::{DialogueTree, FollowerState, Gear, Id, Kind, Loadout, Mind, Named, QuestAction},
             galaxy::LocationId,
             level::{Item, LocationType},
             loot,
             world::{LogSpan, PLAYER_PRIMARY, World}},
     std::borrow::Cow};

#[derive(Clone, Debug)]
pub enum Action {
  ToggleDoor(Id),
  Talk(Id),
  ChopTree(Id),
  PickUp(i32, i32),
  OpenChest(Id),
  Navigate(LocationId),
  OpenCrafting,
  Equip(Item),
  Unequip(Item),
  Elevator { z: usize, x: i32, y: i32 },
  Recruit(Id),
  Dismiss(Id),
  Sleep,
  AttackNpc(Id)
}

#[derive(Clone, Debug)]
pub struct Opt {
  pub label: String,
  pub action: Action
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pause {
  Main,
  Controls
}

pub enum Menu {
  None,
  Creator { cursor: usize, picks: Vec<usize>, name: String },
  Pause(Pause),
  Interact { options: Vec<Opt>, selected: usize },
  Crafting { tab: usize, selected: usize, scroll: usize },
  Dialogue { speaker: Id, tree: &'static DialogueTree, node: &'static str },
  QuestLog
}

pub struct StartingChoice {
  pub item: Item,
  /// Equip into this kind of slot when chosen.
  pub equip: Option<fn(&mut Loadout, Item)>
}

pub const MAX_STARTING_PICKS: usize = 3;
pub const STARTING_CHOICES: &[StartingChoice] = &[
  StartingChoice { item: Item::PipeRevolver, equip: Some(Loadout::equip_weapon) },
  StartingChoice { item: Item::StealthDevice, equip: Some(Loadout::equip_device) },
  StartingChoice { item: Item::FragGrenade, equip: Some(Loadout::equip_grenade) },
  StartingChoice { item: Item::CopperKnife, equip: Some(Loadout::equip_weapon) },
  StartingChoice { item: Item::PhaseDevice, equip: Some(Loadout::equip_device) },
  StartingChoice { item: Item::HealthPotion, equip: None },
  StartingChoice { item: Item::StimPack, equip: None },
  StartingChoice { item: Item::CannedGoods, equip: None },
  StartingChoice { item: Item::Torch, equip: None }
];

pub const CRAFT_VISIBLE_ROWS: usize = 12;

pub fn creator_choice_id(i: usize) -> UiId { ui_id("creator_choice", i) }
pub fn menu_option_id(i: usize) -> UiId { ui_id("menu_option", i) }
pub fn ability_slot_id(i: usize) -> UiId { ui_id("ability_slot", i) }

/// Held-key repeat for list navigation (8-frame delay, then every other frame).
#[derive(Default)]
pub struct NavRepeat {
  dir: i8,
  frames: u32
}

impl NavRepeat {
  /// -1 up, +1 down, 0 none this frame.
  pub fn step(&mut self, input: &Input, up: &[KeyCode], down: &[KeyCode]) -> i8 {
    let (up_p, down_p) = (input.keys.any_pressed(up.iter().copied()), input.keys.any_pressed(down.iter().copied()));
    let (up_h, down_h) = (input.keys.any_held(up.iter().copied()), input.keys.any_held(down.iter().copied()));
    let mut fire = |d: i8, pressed: bool, held: bool| {
      if pressed {
        self.dir = d;
        self.frames = 8;
        true
      } else if held && self.dir == d {
        if self.frames == 0 {
          self.frames = 1;
          true
        } else {
          self.frames -= 1;
          false
        }
      } else {
        false
      }
    };
    let r = if fire(-1, up_p, up_h) { -1 } else if fire(1, down_p, down_h) { 1 } else { 0 };
    if !up_h && !down_h {
      *self = NavRepeat::default();
    }
    r
  }
}

const UP: [KeyCode; 2] = [KeyCode::KeyW, KeyCode::ArrowUp];
const DOWN: [KeyCode; 2] = [KeyCode::KeyS, KeyCode::ArrowDown];

// ---------------------------------------------------------------------------
// Interaction options
// ---------------------------------------------------------------------------

fn direction_name(dx: i32, dy: i32) -> &'static str {
  match (dx, dy) {
    (0, 0) => "here",
    (0, -1) => "N",
    (0, 1) => "S",
    (-1, 0) => "W",
    (1, 0) => "E",
    (-1, -1) => "NW",
    (1, -1) => "NE",
    (-1, 1) => "SW",
    (1, 1) => "SE",
    _ => "?"
  }
}

fn loadout_options(w: &World) -> Vec<Opt> {
  let loadout = &w.pc().loadout;
  let mut out = Vec::new();
  for pred in [Item::is_weapon, Item::is_armor, Item::is_grenade, Item::is_device] {
    let mut items: Vec<Item> = w.inventory.keys().copied().filter(|&i| pred(i)).collect();
    items.sort_by_key(|i| i.name());
    for item in items {
      let action = if is_equipped(loadout, item) { Action::Unequip(item) } else { Action::Equip(item) };
      out.push(Opt { label: item.name().to_string(), action });
    }
  }
  out
}

pub fn is_equipped(l: &Loadout, item: Item) -> bool {
  (item.is_weapon() && l.weapon() == Some(item))
    || (item.is_armor() && l.armor_item() == Some(item))
    || (item.is_grenade() && l.grenade_slots().iter().any(|(_, g)| *g == item))
    || (item.is_device() && l.device_slots().iter().any(|(_, d)| *d == item))
}

/// Equip option that would be refused.
pub fn is_disabled(l: &Loadout, a: &Action) -> bool {
  match *a {
    Action::Equip(item) if item.is_weapon() => !l.can_add(Gear::Weapon(item)),
    Action::Equip(item) if item.is_armor() => !l.can_add(Gear::Armor(item)),
    Action::Equip(item) if item.is_grenade() => !l.can_add(Gear::Grenade(item)),
    _ => false
  }
}

fn options_at(w: &World, x: i32, y: i32, z: usize, dir: &str) -> Vec<Opt> {
  let mut opts = Vec::new();
  let mut push = |label: String, action| opts.push(Opt { label, action });
  for id in w.at_tile(x, y, z) {
    let o = w.objects.get(id).unwrap();
    let name = &o.name.name;
    match &o.kind {
      Kind::Tree => push(format!("Chop tree ({dir})"), Action::ChopTree(id)),
      Kind::Chest(c) if !c.opened => push(format!("Open chest ({dir})"), Action::OpenChest(id)),
      Kind::Bed => push(format!("Sleep ({dir})"), Action::Sleep),
      Kind::Door(d) => push(format!("{} {name} ({dir})", if d.open { "Close" } else { "Open" }), Action::ToggleDoor(id)),
      Kind::Elevator(e) => {
        let cave = name.contains("Cave");
        for &(fz, fx, fy) in e.floors.iter().filter(|f| f.0 != e.current_z) {
          let label = match (cave, fz) {
            (true, 0) => "Return to surface".into(),
            (true, _) => "Enter cave".into(),
            _ => format!("Elevator - Deck {}", fz + 1)
          };
          push(label, Action::Elevator { z: fz, x: fx, y: fy });
        }
      }
      Kind::FlightConsole => {
        let mut dests: Vec<Opt> = w
          .galaxy
          .all_location_names()
          .filter(|&(id, _)| w.galaxy.get(id).is_none_or(|l| l.location_type != LocationType::ShipInterior))
          .map(|(id, n)| Opt { label: format!("Chart course - {n}"), action: Action::Navigate(id) })
          .collect();
        dests.sort_by(|a, b| a.label.cmp(&b.label));
        opts_extend(&mut push, dests);
      }
      Kind::LoadoutConsole => opts_extend(&mut push, loadout_options(w)),
      Kind::CraftingTable => push("Crafting Table".into(), Action::OpenCrafting),
      Kind::Creature(c) if !c.is_player() && !c.is_enemy() => {
        if c.dialogue().is_some() {
          push(format!("Talk to {name}"), Action::Talk(id));
        }
        if c.race.is_some() {
          push(format!("Attack {name}"), Action::AttackNpc(id));
        }
        match c.follower().map(|f| f.state) {
          Some(FollowerState::Following) => push("Go home".into(), Action::Dismiss(id)),
          Some(_) => push("Follow me".into(), Action::Recruit(id)),
          None => {}
        }
      }
      _ => {}
    }
  }
  if !w.items_at(x, y, z).is_empty() {
    opts.push(Opt { label: format!("Pick up item ({dir})"), action: Action::PickUp(x, y) });
  }
  opts
}

fn opts_extend(push: &mut impl FnMut(String, Action), v: Vec<Opt>) {
  for o in v {
    push(o.label, o.action);
  }
}

/// One option runs immediately; several open the interact menu.
fn offer(w: &mut World, menu: &mut Menu, opts: Vec<Opt>) {
  match opts.len() {
    0 => {}
    1 => dispatch(w, menu, opts.into_iter().next().unwrap().action),
    _ => *menu = Menu::Interact { options: opts, selected: 0 }
  }
}

// ---------------------------------------------------------------------------
// Doing things
// ---------------------------------------------------------------------------

pub fn dispatch(w: &mut World, menu: &mut Menu, action: Action) {
  match action {
    Action::Talk(id) => {
      let Some(tree) = w.objects.get(id).and_then(|o| o.creature()).and_then(|c| c.dialogue()) else { return };
      let node = tree.nodes[0].name;
      log_node(w, id, tree, node);
      *menu = Menu::Dialogue { speaker: id, tree, node };
    }
    Action::Navigate(dest) => w.navigate(dest, None),
    Action::OpenChest(id) => open_chest(w, id),
    Action::OpenCrafting => *menu = Menu::Crafting { tab: 0, selected: 0, scroll: 0 },
    Action::Sleep => w.save_at_bed(),
    Action::AttackNpc(id) => attack_npc(w, id),
    Action::ToggleDoor(id) => {
      let t = w.clock.time;
      if let Some(o) = w.objects.get_mut(id)
        && let Kind::Door(d) = o.kind
      {
        set_door(o, !d.open, t);
      }
      w.clock.spend_turn();
    }
    Action::Recruit(id) | Action::Dismiss(id) => {
      let recruit = matches!(action, Action::Recruit(_));
      let Some(o) = w.objects.get_mut(id) else { return };
      let name = o.name.name.to_string();
      if let Some(f) = o.creature_mut().and_then(|c| c.follower_mut()) {
        f.state = if recruit { FollowerState::Following } else { FollowerState::Dismissed };
      }
      w.log(if recruit { format!("{name} is now following you.") } else { format!("{name} heads home.") });
      w.clock.spend_turn();
    }
    Action::ChopTree(id) => {
      w.despawn(id);
      w.add_item(Item::Wood, 1);
      w.clock.spend_turn();
    }
    Action::PickUp(x, y) => {
      let (_, _, z) = w.player_at();
      w.pick_up_at(x, y, z);
      w.clock.spend_turn();
    }
    Action::Elevator { z, x, y } => {
      w.player_mut().pos.move_to(x, y, z);
      w.clock.spend_turn();
    }
    Action::Equip(item) | Action::Unequip(item) => {
      equip(w, item, matches!(action, Action::Equip(_)));
      // Keep the loadout list open with fresh labels.
      if let Menu::Interact { selected, .. } = *menu {
        let options = loadout_options(w);
        if !options.is_empty() {
          *menu = Menu::Interact { selected: selected.min(options.len() - 1), options };
        }
      }
    }
  }
}

fn equip(w: &mut World, item: Item, on: bool) {
  let l = &mut w.pc_mut().loadout;
  let msg = if on {
    let gear = if item.is_weapon() {
      Gear::Weapon(item)
    } else if item.is_armor() {
      Gear::Armor(item)
    } else if item.is_grenade() {
      Gear::Grenade(item)
    } else {
      Gear::Device(item)
    };
    match l.rejection_reason(gear) {
      Some(reason) => {
        w.log(format!("Can't equip {} - {reason}.", item.name()));
        return;
      }
      None => {
        match gear {
          Gear::Weapon(i) => l.equip_weapon(i),
          Gear::Armor(i) => l.equip_armor(i),
          Gear::Grenade(i) => l.equip_grenade(i),
          _ => l.equip_device(item)
        }
        match gear {
          Gear::Weapon(_) => format!("Equipped {} as weapon.", item.name()),
          Gear::Armor(_) => format!("Equipped {} as armor.", item.name()),
          _ => format!("Equipped {}.", item.name())
        }
      }
    }
  } else {
    if item.is_weapon() {
      l.unequip_weapon();
    } else if item.is_armor() {
      l.unequip_armor();
    } else if item.is_grenade() {
      l.remove_grenade_by_item(item);
    } else {
      l.remove_device_by_item(item);
    }
    format!("Unequipped {}.", item.name())
  };
  w.log(msg);
  w.clock.spend_turn();
}

fn open_chest(w: &mut World, id: Id) {
  let Some(o) = w.objects.get_mut(id) else { return };
  let (Kind::Chest(c), Some((x, y, z))) = (&mut o.kind, o.pos.at()) else { return };
  if c.opened {
    return;
  }
  c.opened = true;
  let contents = c.fixed.map(|f| f.to_vec()).unwrap_or_else(|| loot::roll_chest_loot(42, x, y, z));
  o.glyph = crate::entities::Glyph::from_char('□', Color::srgb(0.45, 0.38, 0.32));
  let n = contents.len();
  for (item, q) in contents {
    w.add_item(item, q);
  }
  w.log(format!("You empty the chest ({n} stack{}).", if n == 1 { "" } else { "s" }));
  w.clock.spend_turn();
}

fn log_node(w: &mut World, speaker: Id, tree: &DialogueTree, node: &str) {
  let text = tree.find(node).text;
  crate::combat::log_name(w, speaker, text);
}

// ---------------------------------------------------------------------------
// Crafting
// ---------------------------------------------------------------------------

pub struct CraftEntry {
  pub label: String,
  pub detail: String,
  pub craftable: bool,
  pub salvage: Option<Item>,
  pub recipe: Option<usize>
}

pub fn craft_entries(w: &World, tab: usize) -> Vec<CraftEntry> {
  let inv = &w.inventory;
  let have = |i: Item| inv.get(&i).copied().unwrap_or(0);
  if tab == 0 {
    let mut items: Vec<Item> = inv.iter().filter(|(k, n)| **n > 0 && k.can_salvage()).map(|(k, _)| *k).collect();
    items.sort_by_key(|i| i.name());
    items
      .into_iter()
      .map(|item| {
        let detail = item.scrap_yield().iter().map(|&(i, q)| format!("{q}x {}", i.name())).collect::<Vec<_>>().join(", ");
        CraftEntry { label: format!("{} (have {})", item.name(), have(item)), detail: format!("→ {detail}"), craftable: true, salvage: Some(item), recipe: None }
      })
      .collect()
  } else {
    crafting::RECIPES
      .iter()
      .enumerate()
      .map(|(i, r)| {
        let detail = r
          .ingredients
          .iter()
          .map(|&(item, need)| {
            let h = have(item);
            if h >= need { format!("{need}x {}", item.name()) } else { format!("{need}x {} ({h}/{need})", item.name()) }
          })
          .collect::<Vec<_>>()
          .join(", ");
        CraftEntry {
          label: format!("{}x {}", r.output_qty, r.output.name()),
          detail,
          craftable: crafting::can_craft(inv, r),
          salvage: None,
          recipe: Some(i)
        }
      })
      .collect()
  }
}

fn craft(w: &mut World, e: &CraftEntry) {
  if let Some(item) = e.salvage
    && w.take_item(item)
  {
    for &(comp, q) in item.scrap_yield() {
      w.add_item(comp, q);
    }
    w.log(format!("Salvaged {}.", item.name()));
    w.clock.spend_turn();
  } else if let Some(r) = e.recipe.and_then(|i| crafting::RECIPES.get(i))
    && crafting::can_craft(&w.inventory, r)
  {
    crafting::apply_craft(&mut w.inventory, r);
    w.log(format!("Crafted {}.", r.output.name()));
    w.clock.spend_turn();
  }
}

fn scroll_for(selected: usize, scroll: usize) -> usize {
  if selected < scroll {
    selected
  } else if selected >= scroll + CRAFT_VISIBLE_ROWS {
    selected + 1 - CRAFT_VISIBLE_ROWS
  } else {
    scroll
  }
}

// ---------------------------------------------------------------------------
// Menu input
// ---------------------------------------------------------------------------

/// Handle input for an open menu. Returns true if a menu was open (the
/// world gets no input this frame).
pub fn menu_input(w: &mut World, menu: &mut Menu, nav: &mut NavRepeat, input: &Input, ui: &Ui, quit: &mut bool) -> bool {
  let space = input.pressed(KeyCode::Space);
  match menu {
    Menu::None => return false,
    Menu::Creator { cursor, picks, name } => {
      let n = STARTING_CHOICES.len();
      let toggle = |i: usize, picks: &mut Vec<usize>| {
        if let Some(p) = picks.iter().position(|&x| x == i) {
          picks.remove(p);
        } else if picks.len() < MAX_STARTING_PICKS {
          picks.push(i);
        }
      };
      for i in 0..n {
        if ui.is_clicked(creator_choice_id(i)) {
          *cursor = i;
          toggle(i, picks);
        }
      }
      match nav.step(input, &[KeyCode::ArrowUp], &[KeyCode::ArrowDown]) {
        -1 => *cursor = (*cursor + n - 1) % n,
        1 => *cursor = (*cursor + 1) % n,
        _ => {
          if space || input.pressed(KeyCode::Enter) {
            toggle(*cursor, picks);
          }
        }
      }
      if input.typed(KeyCode::Backspace) {
        name.pop();
      }
      for ch in input.text.chars().filter(|c| !c.is_control() && *c != ' ') {
        if name.len() < 20 {
          name.push(ch);
        }
      }
      if input.pressed(KeyCode::Tab) || ui.is_clicked(ui_id("creator_confirm", 0)) {
        let chosen = if name.trim().is_empty() { "Drifter".to_string() } else { name.trim().to_string() };
        for &i in picks.iter() {
          let c = &STARTING_CHOICES[i];
          w.add_item(c.item, 1);
          if let Some(eq) = c.equip {
            eq(&mut w.pc_mut().loadout, c.item);
          }
        }
        w.player_mut().name = Named { name: Cow::Owned(chosen.clone()), flavor: Cow::Borrowed("You. A newcomer waking on the Origin World.") };
        w.log_spans(vec![
          LogSpan::colored(format!("{chosen} wakes on the Origin World."), Color::srgb(0.72, 0.78, 0.95)),
          LogSpan::plain(" A robot hums nearby.")
        ]);
        *menu = Menu::None;
      }
    }
    Menu::Pause(p) => match *p {
      Pause::Main if space || input.pressed(KeyCode::Digit1) => *menu = Menu::None,
      Pause::Main if input.pressed(KeyCode::Digit2) => *p = Pause::Controls,
      Pause::Main if input.pressed(KeyCode::Digit3) => *quit = true,
      Pause::Controls if space => *p = Pause::Main,
      _ => {}
    },
    Menu::QuestLog => {
      if space || input.pressed(KeyCode::KeyQ) {
        *menu = Menu::None;
      }
    }
    Menu::Dialogue { speaker, tree, node } => {
      let (speaker, tree) = (*speaker, *tree);
      let choices = tree.visible_choices(node, &w.quests);
      if space {
        *menu = Menu::None;
      } else if let Some(i) = input.digit().filter(|&i| i < choices.len()) {
        let choice = choices[i];
        for a in choice.on_select {
          quest_action(w, speaker, *a);
        }
        w.log_spans(vec![LogSpan::colored("You:", PLAYER_PRIMARY), LogSpan::plain(format!(" {}", choice.text))]);
        match choice.next {
          Some(next) => {
            log_node(w, speaker, tree, next);
            *node = next;
          }
          None => *menu = Menu::None
        }
      }
    }
    Menu::Interact { options, selected } => {
      for i in 0..options.len() {
        if ui.hovered_changed && ui.is_hovered(menu_option_id(i)) {
          *selected = i;
        }
      }
      let clicked = (0..options.len()).find(|&i| ui.is_clicked(menu_option_id(i)));
      let step = nav.step(input, &UP, &DOWN);
      let pick = if space {
        *menu = Menu::None;
        return true;
      } else if step != 0 {
        *selected = (*selected as i32 + step as i32).clamp(0, options.len() as i32 - 1) as usize;
        None
      } else if input.keys.any_pressed([KeyCode::KeyA, KeyCode::KeyD, KeyCode::Enter]) {
        Some(*selected)
      } else {
        input.digit().filter(|&i| i < options.len()).or(clicked)
      };
      if let Some(i) = pick
        && !is_disabled(&w.pc().loadout, &options[i].action)
      {
        let action = options[i].action.clone();
        let keep = matches!(action, Action::Equip(_) | Action::Unequip(_));
        if !keep {
          *menu = Menu::None;
        }
        dispatch(w, menu, action);
      }
    }
    Menu::Crafting { tab, selected, scroll } => {
      if space {
        *menu = Menu::None;
        return true;
      }
      let entries = craft_entries(w, *tab);
      let step = nav.step(input, &UP, &DOWN);
      if input.keys.any_pressed([KeyCode::KeyA, KeyCode::KeyD, KeyCode::ArrowLeft, KeyCode::ArrowRight]) {
        (*tab, *selected, *scroll) = (1 - *tab, 0, 0);
      } else if step != 0 {
        *selected = (*selected as i32 + step as i32).clamp(0, entries.len().max(1) as i32 - 1) as usize;
        *scroll = scroll_for(*selected, *scroll);
      } else if input.pressed(KeyCode::Enter)
        && let Some(e) = entries.get(*selected).filter(|e| e.craftable)
      {
        craft(w, e);
        let n = craft_entries(w, *tab).len();
        *selected = (*selected).min(n.saturating_sub(1));
        *scroll = scroll_for(*selected, *scroll);
      }
    }
  }
  true
}

fn quest_action(w: &mut World, speaker: Id, a: QuestAction) {
  match a {
    QuestAction::Start(id) => {
      w.quests.start(id);
      let name = w.quests.quest_name(id).unwrap_or(id);
      w.quest_log(format!("[Quest started: {name}]"));
    }
    QuestAction::SetStage(id, stage) => w.quests.set_stage(id, stage),
    QuestAction::GiveItems(items) => {
      if let Some((x, y, z)) = w.objects.get(speaker).and_then(|o| o.at()) {
        let all: Vec<Item> = items.iter().flat_map(|&(i, q)| std::iter::repeat_n(i, q as usize)).collect();
        w.scatter_items(x, y, z, all);
      }
    }
    QuestAction::TakeItem(item) => {
      w.take_item(item);
    }
  }
}

// ---------------------------------------------------------------------------
// Player turn
// ---------------------------------------------------------------------------

/// Direction / wait / mode-toggle presses latched between sim steps so taps aren't lost.
#[derive(Default)]
pub struct Latch {
  pub up: bool,
  pub down: bool,
  pub left: bool,
  pub right: bool,
  pub wait: bool,
  pub toggle_time: bool
}

impl Latch {
  pub fn record(&mut self, input: &Input) {
    use KeyCode::*;
    self.toggle_time |= input.pressed(KeyT);
    self.wait |= input.pressed(Period);
    self.up |= input.keys.any_pressed(UP);
    self.down |= input.keys.any_pressed(DOWN);
    self.left |= input.keys.any_pressed([KeyA, ArrowLeft]);
    self.right |= input.keys.any_pressed([KeyD, ArrowRight]);
  }
  pub fn any_dir(&self) -> bool { self.up || self.down || self.left || self.right }
}

pub fn dir_held(input: &Input) -> bool {
  use KeyCode::*;
  input.keys.any_held([KeyW, KeyA, KeyS, KeyD, ArrowUp, ArrowDown, ArrowLeft, ArrowRight])
}

/// Space with no menu: interact with everything around the player.
pub fn interact_around(w: &mut World, menu: &mut Menu) {
  let (px, py, pz) = w.player_at();
  let mut opts = Vec::new();
  for dy in -1..=1 {
    for dx in -1..=1 {
      opts.extend(options_at(w, px + dx, py + dy, pz, direction_name(dx, dy)));
    }
  }
  offer(w, menu, opts);
}

/// Toggle time mode, wait, or move/attack/bump. Runs on sim frames.
pub fn player_turn(w: &mut World, menu: &mut Menu, latch: &mut Latch, input: &Input) {
  use crate::world::TimeMode;
  if latch.toggle_time {
    latch.toggle_time = false;
    w.clock.mode = match w.clock.mode {
      TimeMode::RealTime => TimeMode::TurnBased,
      TimeMode::TurnBased => {
        *latch = Latch::default();
        w.clock.pending = 0;
        TimeMode::RealTime
      }
    };
  }
  let tb_blocked = w.clock.mode == TimeMode::TurnBased && w.clock.pending > 0;
  if tb_blocked {
    return;
  }
  let wait = std::mem::take(&mut latch.wait) || (w.clock.mode == TimeMode::TurnBased && input.held(KeyCode::Space));
  let wants_move = dir_held(input) || latch.any_dir();
  if w.pc().grabbed.is_some() && (wait || wants_move) {
    *latch = Latch::default();
    w.log("You are grabbed and can't move!");
    w.clock.spend_turn();
    return;
  }
  if wait {
    w.clock.spend_turn();
    return;
  }
  if !wants_move {
    return;
  }
  use KeyCode::*;
  let up = input.keys.any_held(UP) || latch.up;
  let down = input.keys.any_held(DOWN) || latch.down;
  let left = input.keys.any_held([KeyA, ArrowLeft]) || latch.left;
  let right = input.keys.any_held([KeyD, ArrowRight]) || latch.right;
  *latch = Latch::default();
  let raw = ((right as i32) - (left as i32), (down as i32) - (up as i32));
  if raw == (0, 0) {
    return;
  }
  let (px, py, pz) = w.player_at();
  let phasing = w.pc().phasing > 0;
  // Solid non-enemies block; enemies are attacked instead.
  let entity_blocked = |x, y| w.find_at(x, y, pz, |o| o.solid && !o.creature().is_some_and(|c| c.is_enemy() || c.is_player())).is_some();
  let passable = |x, y| (phasing || w.level(pz).walkable(x, y)) && !entity_blocked(x, y);
  let (dx, dy) = if raw.0 != 0 && raw.1 != 0 {
    if passable(px + raw.0, py + raw.1) && (passable(px + raw.0, py) || passable(px, py + raw.1)) {
      raw
    } else if passable(px + raw.0, py) {
      (raw.0, 0)
    } else if passable(px, py + raw.1) {
      (0, raw.1)
    } else {
      (0, 0)
    }
  } else if passable(px + raw.0, py + raw.1) {
    raw
  } else {
    (0, 0)
  };
  let diagonal_bump = raw.0 != 0 && raw.1 != 0 && (dx, dy) != raw && entity_blocked(px + raw.0, py + raw.1);
  let frame = w.frame;
  if (dx, dy) == (0, 0) || diagonal_bump {
    // Bumped something: lunge and use it.
    w.player_mut().vis.lunge = Some((Vec2::new(raw.0 as f32, raw.1 as f32), frame));
    let opts = options_at(w, px + raw.0, py + raw.1, pz, "ahead");
    offer(w, menu, opts);
    return;
  }
  let (tx, ty) = (px + dx, py + dy);
  if let Some(enemy) = w.enemy_at(tx, ty, pz) {
    let pc = w.pc();
    let dmg = pc.stats.attack + pc.loadout.weapon_attack_bonus();
    if let Some(c) = w.objects.get_mut(enemy).and_then(|o| o.creature_mut()) {
      c.stats.hp -= dmg;
    }
    w.player_mut().vis.lunge = Some((Vec2::new(dx as f32, dy as f32), frame));
  } else {
    w.player_mut().pos.move_to(tx, ty, pz);
    w.pick_up_at(tx, ty, pz);
  }
  w.clock.spend_turn();
  if dx != 0 && dy != 0 {
    w.clock.spend_turn();
  }
  let _ = Mind::Player;
}
