//! Keyboard and mouse state for one frame.

use {super::math::Vec2,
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

pub const DIGITS: [KeyCode; 9] = [
  KeyCode::Digit1,
  KeyCode::Digit2,
  KeyCode::Digit3,
  KeyCode::Digit4,
  KeyCode::Digit5,
  KeyCode::Digit6,
  KeyCode::Digit7,
  KeyCode::Digit8,
  KeyCode::Digit9
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MouseButton {
  Left,
  Right,
  Middle,
  Other(u16)
}

/// Held / pressed-this-frame / released-this-frame sets.
pub struct Buttons<T: Copy + Eq + Hash> {
  held: HashSet<T>,
  down: HashSet<T>,
  up: HashSet<T>
}

impl<T: Copy + Eq + Hash> Default for Buttons<T> {
  fn default() -> Self { Buttons { held: HashSet::new(), down: HashSet::new(), up: HashSet::new() } }
}

impl<T: Copy + Eq + Hash> Buttons<T> {
  pub(crate) fn press(&mut self, b: T) {
    if self.held.insert(b) {
      self.down.insert(b);
    }
  }
  pub(crate) fn release(&mut self, b: T) {
    if self.held.remove(&b) {
      self.up.insert(b);
    }
  }
  pub(crate) fn release_all(&mut self) {
    for b in std::mem::take(&mut self.held) {
      self.up.insert(b);
    }
  }
  pub(crate) fn end_frame(&mut self) {
    self.down.clear();
    self.up.clear();
  }
  pub fn held(&self, b: T) -> bool { self.held.contains(&b) }
  pub fn pressed(&self, b: T) -> bool { self.down.contains(&b) }
  pub fn released(&self, b: T) -> bool { self.up.contains(&b) }
  pub fn any_held(&self, bs: impl IntoIterator<Item = T>) -> bool { bs.into_iter().any(|b| self.held(b)) }
  pub fn any_pressed(&self, bs: impl IntoIterator<Item = T>) -> bool { bs.into_iter().any(|b| self.pressed(b)) }
  /// Forget a press so later code this frame doesn't see it.
  pub fn consume(&mut self, b: T) -> bool { self.down.remove(&b) }
}

#[derive(Default)]
pub struct Input {
  pub keys: Buttons<KeyCode>,
  pub mouse: Buttons<MouseButton>,
  /// Cursor in logical pixels (None outside the window).
  pub cursor: Option<Vec2>,
  /// Wheel lines this frame (positive y = up).
  pub scroll: Vec2,
  /// Printable text typed this frame.
  pub text: String,
  /// Keys pressed this frame including OS key repeats, in order.
  pub key_events: Vec<KeyCode>
}

impl Input {
  pub fn held(&self, k: KeyCode) -> bool { self.keys.held(k) }
  pub fn pressed(&self, k: KeyCode) -> bool { self.keys.pressed(k) }
  /// Pressed this frame, including OS auto-repeat.
  pub fn typed(&self, k: KeyCode) -> bool { self.key_events.contains(&k) }
  pub fn shift(&self) -> bool { self.held(KeyCode::ShiftLeft) || self.held(KeyCode::ShiftRight) }
  pub fn ctrl(&self) -> bool {
    self.keys.any_held([KeyCode::ControlLeft, KeyCode::ControlRight, KeyCode::SuperLeft, KeyCode::SuperRight])
  }
  /// Index of the digit key 1-9 pressed this frame.
  pub fn digit(&self) -> Option<usize> { DIGITS.iter().position(|k| self.pressed(*k)) }
  pub fn clicked(&self) -> bool { self.mouse.pressed(MouseButton::Left) }

  pub(crate) fn end_frame(&mut self) {
    self.keys.end_frame();
    self.mouse.end_frame();
    self.scroll = Vec2::ZERO;
    self.text.clear();
    self.key_events.clear();
  }
}
