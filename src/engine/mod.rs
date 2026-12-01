//! Small single-threaded engine: a window/input loop, an immediate-mode 2D
//! renderer (WebGL2 / GL 3.3), text, a flexbox-subset UI and CPU particles.
//!
//! An [`App`] gets one call per display frame with a [`Cx`] holding this
//! frame's input and somewhere to put draw calls; nothing is retained between
//! frames except images (see [`gfx::Images`]).

pub mod gfx;
mod gl;
pub mod image;
pub mod input;
pub mod math;
pub mod particles;
pub mod platform;
pub mod text;
pub mod ui;

pub use platform::run;

pub mod log {
  pub fn info(s: &str) {
    #[cfg(target_arch = "wasm32")]
    web_sys::console::log_1(&s.into());
    #[cfg(not(target_arch = "wasm32"))]
    println!("{s}");
  }
  pub fn error(s: &str) {
    #[cfg(target_arch = "wasm32")]
    web_sys::console::error_1(&s.into());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("error: {s}");
  }
}

#[macro_export]
macro_rules! log_error {
  ($($t:tt)*) => { $crate::engine::log::error(&format!($($t)*)) };
}
#[macro_export]
macro_rules! log_info {
  ($($t:tt)*) => { $crate::engine::log::info(&format!($($t)*)) };
}

/// Per-frame context handed to [`App::frame`].
pub struct Cx {
  pub input: input::Input,
  /// Seconds since the previous frame.
  pub dt: f32,
  /// Seconds since start.
  pub time: f64,
  /// Frames since start (the first frame is 1).
  pub frame: u64,
  /// Window size in logical pixels.
  pub size: math::Vec2,
  /// Physical pixels per logical pixel.
  pub scale: f32,
  pub gfx: gfx::Gfx,
  pub ui: ui::Ui,
  /// Set to close the app (native only).
  pub quit: bool
}

pub trait App: 'static {
  fn title(&self) -> String { "trl".into() }
  fn frame(&mut self, cx: &mut Cx);
}

pub mod prelude {
  pub use super::{App, Cx,
                  gfx::{Custom, Draw, Gfx, ImageId, Images, Pass, Shade, Sprite, Target, Tex, Uniform, View},
                  image::{Format, Image, list_assets, load_asset_bytes, try_load_asset_bytes},
                  input::{Input, KeyCode, MouseButton},
                  math::{Color, IVec2, LinearRgba, Rect, Srgba, UVec2, Vec2, Vec3, Vec4},
                  ui::{Align, Inset, Justify, Node, Ui, UiId, Val, ui_id}};
}
