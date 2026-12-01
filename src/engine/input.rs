//! Keyboard / mouse state, keyboard text messages and wheel accumulation.

use {super::{ecs::Resource,
             math::Vec2,
             message::Message},
     std::{collections::HashSet, hash::Hash}};

macro_rules! key_codes {
  ($($name:ident = $code:literal),* $(,)?) => {
    /// Physical key, named after the W3C `KeyboardEvent.code` values.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum KeyCode { $($name,)* Unidentified }
    impl KeyCode {
      pub fn from_code(code: &str) -> KeyCode {
        match code { $($code => KeyCode::$name,)* _ => KeyCode::Unidentified }
      }
      pub fn name(self) -> &'static str {
        match self { $(KeyCode::$name => $code,)* KeyCode::Unidentified => "Unidentified" }
      }
    }
  };
}

key_codes! {
  KeyA = "KeyA", KeyB = "KeyB", KeyC = "KeyC", KeyD = "KeyD", KeyE = "KeyE", KeyF = "KeyF", KeyG = "KeyG",
  KeyH = "KeyH", KeyI = "KeyI", KeyJ = "KeyJ", KeyK = "KeyK", KeyL = "KeyL", KeyM = "KeyM", KeyN = "KeyN",
  KeyO = "KeyO", KeyP = "KeyP", KeyQ = "KeyQ", KeyR = "KeyR", KeyS = "KeyS", KeyT = "KeyT", KeyU = "KeyU",
  KeyV = "KeyV", KeyW = "KeyW", KeyX = "KeyX", KeyY = "KeyY", KeyZ = "KeyZ",
  Digit0 = "Digit0", Digit1 = "Digit1", Digit2 = "Digit2", Digit3 = "Digit3", Digit4 = "Digit4",
  Digit5 = "Digit5", Digit6 = "Digit6", Digit7 = "Digit7", Digit8 = "Digit8", Digit9 = "Digit9",
  ArrowUp = "ArrowUp", ArrowDown = "ArrowDown", ArrowLeft = "ArrowLeft", ArrowRight = "ArrowRight",
  Space = "Space", Enter = "Enter", Escape = "Escape", Tab = "Tab", Backspace = "Backspace", Delete = "Delete",
  Period = "Period", Comma = "Comma", Slash = "Slash", Backslash = "Backslash", Semicolon = "Semicolon",
  Quote = "Quote", Minus = "Minus", Equal = "Equal", BracketLeft = "BracketLeft", BracketRight = "BracketRight",
  Backquote = "Backquote",
  ShiftLeft = "ShiftLeft", ShiftRight = "ShiftRight", ControlLeft = "ControlLeft", ControlRight = "ControlRight",
  AltLeft = "AltLeft", AltRight = "AltRight", SuperLeft = "MetaLeft", SuperRight = "MetaRight",
  Home = "Home", End = "End", PageUp = "PageUp", PageDown = "PageDown", Insert = "Insert",
  F1 = "F1", F2 = "F2", F3 = "F3", F4 = "F4", F5 = "F5", F6 = "F6", F7 = "F7", F8 = "F8", F9 = "F9",
  F10 = "F10", F11 = "F11", F12 = "F12",
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
  Left,
  Right,
  Middle,
  Other(u16)
}

/// Pressed / just-pressed / just-released tracking for any button type.
pub struct ButtonInput<T: Copy + Eq + Hash> {
  pressed: HashSet<T>,
  just_pressed: HashSet<T>,
  just_released: HashSet<T>
}

impl<T: Copy + Eq + Hash> Default for ButtonInput<T> {
  fn default() -> Self {
    ButtonInput { pressed: HashSet::new(), just_pressed: HashSet::new(), just_released: HashSet::new() }
  }
}

impl<T: Copy + Eq + Hash + 'static> Resource for ButtonInput<T> {}

impl<T: Copy + Eq + Hash> ButtonInput<T> {
  pub fn press(&mut self, b: T) {
    if self.pressed.insert(b) {
      self.just_pressed.insert(b);
    }
  }
  pub fn release(&mut self, b: T) {
    if self.pressed.remove(&b) {
      self.just_released.insert(b);
    }
  }
  pub fn release_all(&mut self) {
    let all: Vec<T> = self.pressed.iter().copied().collect();
    for b in all {
      self.release(b);
    }
  }
  pub fn pressed(&self, b: T) -> bool { self.pressed.contains(&b) }
  pub fn just_pressed(&self, b: T) -> bool { self.just_pressed.contains(&b) }
  pub fn just_released(&self, b: T) -> bool { self.just_released.contains(&b) }
  pub fn any_pressed(&self, bs: impl IntoIterator<Item = T>) -> bool { bs.into_iter().any(|b| self.pressed(b)) }
  pub fn any_just_pressed(&self, bs: impl IntoIterator<Item = T>) -> bool { bs.into_iter().any(|b| self.just_pressed(b)) }
  pub fn all_pressed(&self, bs: impl IntoIterator<Item = T>) -> bool { bs.into_iter().all(|b| self.pressed(b)) }
  pub fn get_pressed(&self) -> impl Iterator<Item = &T> { self.pressed.iter() }
  pub fn get_just_pressed(&self) -> impl Iterator<Item = &T> { self.just_pressed.iter() }
  /// Forget a just-pressed edge so later systems don't react to it.
  pub fn clear_just_pressed(&mut self, b: T) -> bool { self.just_pressed.remove(&b) }
  /// End-of-frame: drop the edge sets.
  pub fn clear(&mut self) {
    self.just_pressed.clear();
    self.just_released.clear();
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonState {
  Pressed,
  Released
}

impl ButtonState {
  pub fn is_pressed(&self) -> bool { *self == ButtonState::Pressed }
}

/// Logical key (what the key produces), as far as the game cares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
  Character(String),
  Enter,
  Escape,
  Backspace,
  Tab,
  Space,
  Other(String)
}

/// One keyboard event, delivered as a message.
#[derive(Clone, Debug)]
pub struct KeyboardInput {
  pub key_code: KeyCode,
  pub logical_key: Key,
  pub state: ButtonState,
  /// Text produced by the key press (None for non-printing keys).
  pub text: Option<String>,
  pub repeat: bool
}

impl Message for KeyboardInput {}

/// Mouse wheel delta accumulated over the frame (lines; positive y = scroll up).
#[derive(Clone, Copy, Debug, Default)]
pub struct AccumulatedMouseScroll {
  pub delta: Vec2
}

impl Resource for AccumulatedMouseScroll {}
