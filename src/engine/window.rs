//! The primary window as a component, plus window-related messages.

use super::{ecs::Component,
            math::Vec2,
            message::Message};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowResolution {
  width: f32,
  height: f32,
  scale_factor: f32
}

impl Default for WindowResolution {
  fn default() -> Self { WindowResolution { width: 1200.0, height: 800.0, scale_factor: 1.0 } }
}

impl WindowResolution {
  pub fn new(width: f32, height: f32) -> Self { WindowResolution { width, height, scale_factor: 1.0 } }
  /// Logical width.
  pub fn width(&self) -> f32 { self.width }
  pub fn height(&self) -> f32 { self.height }
  pub fn physical_width(&self) -> u32 { (self.width * self.scale_factor).round() as u32 }
  pub fn physical_height(&self) -> u32 { (self.height * self.scale_factor).round() as u32 }
  pub fn scale_factor(&self) -> f32 { self.scale_factor }
  pub(crate) fn set_physical(&mut self, pw: u32, ph: u32, scale: f32) {
    self.scale_factor = scale.max(0.1);
    self.width = pw as f32 / self.scale_factor;
    self.height = ph as f32 / self.scale_factor;
  }
}

impl From<(u32, u32)> for WindowResolution {
  fn from((w, h): (u32, u32)) -> Self { WindowResolution::new(w as f32, h as f32) }
}

impl From<(f32, f32)> for WindowResolution {
  fn from((w, h): (f32, f32)) -> Self { WindowResolution::new(w, h) }
}

#[derive(Clone, Debug, Default)]
pub struct Window {
  pub title: String,
  pub resolution: WindowResolution,
  pub(crate) cursor: Option<Vec2>,
  pub focused: bool
}

impl Component for Window {}

impl Window {
  pub fn width(&self) -> f32 { self.resolution.width() }
  pub fn height(&self) -> f32 { self.resolution.height() }
  pub fn physical_width(&self) -> u32 { self.resolution.physical_width() }
  pub fn physical_height(&self) -> u32 { self.resolution.physical_height() }
  pub fn scale_factor(&self) -> f32 { self.resolution.scale_factor() }
  /// Cursor position in logical pixels from the top-left, if inside the window.
  pub fn cursor_position(&self) -> Option<Vec2> { self.cursor }
  pub fn size(&self) -> Vec2 { Vec2::new(self.width(), self.height()) }
}

#[derive(Clone, Copy, Debug)]
pub struct WindowResized {
  pub width: f32,
  pub height: f32
}

impl Message for WindowResized {}

#[derive(Clone, Copy, Debug, Default)]
pub struct RequestRedraw;

impl Message for RequestRedraw {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AppExit {
  #[default]
  Success,
  Error
}

impl Message for AppExit {}
