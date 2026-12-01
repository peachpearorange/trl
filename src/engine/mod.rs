//! Small single-threaded game engine replacing Bevy: ECS + schedules, assets,
//! input, a WebGL2/GL renderer, CPU particles and an immediate-mode UI.
//! The ECS API intentionally mirrors the subset of Bevy the game was written
//! against, so gameplay code reads the same.

pub mod app;
pub mod assets;
pub mod commands;
pub mod ecs;
pub mod input;
pub mod math;
pub mod message;
pub mod particles;
pub mod platform;
pub mod query;
pub mod render;
pub mod schedule;
pub mod system;
pub mod time;
pub mod transform;
pub mod ui;
pub mod window;

pub mod log {
  pub fn info(s: &str) {
    #[cfg(target_arch = "wasm32")]
    web_sys::console::log_1(&s.into());
    #[cfg(not(target_arch = "wasm32"))]
    println!("{s}");
  }
  pub fn warn(s: &str) {
    #[cfg(target_arch = "wasm32")]
    web_sys::console::warn_1(&s.into());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("warning: {s}");
  }
  pub fn error(s: &str) {
    #[cfg(target_arch = "wasm32")]
    web_sys::console::error_1(&s.into());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("error: {s}");
  }
}

/// `info!`-style macros.
#[macro_export]
macro_rules! log_error {
  ($($t:tt)*) => { $crate::engine::log::error(&format!($($t)*)) };
}
#[macro_export]
macro_rules! log_info {
  ($($t:tt)*) => { $crate::engine::log::info(&format!($($t)*)) };
}

pub mod prelude {
  pub use super::{app::{App, First, Last, Plugin, PostStartup, PostUpdate, PreStartup, PreUpdate, Startup, Update},
                  assets::{Asset, AssetId, AssetServer, Assets, Extent3d, Handle, Image, ImageSampler, Mesh,
                           Rectangle, RenderAssetUsages, TextureDimension, TextureFormat},
                  commands::{Bundle, ChildSpawnerCommands, Commands, EntityCommands},
                  ecs::{Component, Entity, EntityWorldMut, FromWorld, Mut, Resource, World},
                  input::{AccumulatedMouseScroll, ButtonInput, ButtonState, Key, KeyCode, KeyboardInput, MouseButton},
                  math::{Color, IVec2, LinearRgba, Mat4, Quat, Rect, Srgba, UVec2, Vec2, Vec3, Vec3Swizzles, Vec4},
                  message::{Message, MessageReader, MessageWriter, Messages},
                  particles::{EffectAsset, Gradient, ParticleEffect, ShapeDimension, Spawner},
                  query::{Added, Changed, Has, Or, Query, Single, With, Without},
                  render::{Camera, Camera2d, ClearColor, ClearColorConfig, ColorMaterial, FontWeight, ImageRenderTarget,
                           IsDefaultUiCamera, Material2d, Material2dPlugin, MaterialDraw, Mesh2d, MeshMaterial2d, Msaa,
                           RenderLayers, RenderTarget, Sprite, Text2d, TextColor, TextFont, Uniform,
                           tilemap::{AlphaMode2d, TileData, TilemapChunk, TilemapChunkTileData}},
                  schedule::{ApplyDeferred, IntoScheduleConfigs, IntoSetConfigs, SystemSet},
                  system::{Local, RemovedComponents, Res, ResMut, SystemParam},
                  time::{Time, Timer, TimerMode},
                  transform::{ChildOf, Children, GlobalTransform, Transform, Visibility},
                  ui::{UiInput, UiTree},
                  window::{AppExit, RequestRedraw, Window, WindowResized, WindowResolution}};
  pub fn default<T: Default>() -> T { T::default() }
}

/// Engine systems + resources every app gets.
pub(crate) fn install_core(app: &mut app::App) {
  use {app::{First, Last},
       schedule::IntoScheduleConfigs,
       input::{AccumulatedMouseScroll, ButtonInput, KeyCode, KeyboardInput, MouseButton},
       window::{AppExit, RequestRedraw, Window, WindowResized}};
  let w = &mut app.world;
  w.init_resource::<time::Time>();
  w.init_resource::<ButtonInput<KeyCode>>();
  w.init_resource::<ButtonInput<MouseButton>>();
  w.init_resource::<AccumulatedMouseScroll>();
  w.init_resource::<assets::AssetServer>();
  app::register_message::<KeyboardInput>(w);
  app::register_message::<WindowResized>(w);
  app::register_message::<RequestRedraw>(w);
  app::register_message::<AppExit>(w);
  assets::register_assets::<particles::EffectAsset>(w);
  ui::install(w);
  w.spawn(Window { title: "trl".into(), ..Default::default() });
  render::install(app);
  app.add_systems(First, ui::update_input);
  app.add_systems(
    Last,
    (
      assets::AssetServer::flush,
      particles::update,
      transform::propagate,
      ui::layout
    )
      .chain()
  );
}
