//! The Rat Lands. A turn-based space RPG on a small in-crate engine
//! (`engine/`). Game state is plain data (`world.rs`, `entities.rs`); the
//! rules are functions over it (`combat.rs`, `actions.rs`, `abilities.rs`);
//! `view.rs` and `hud.rs` draw it each frame; `game.rs` runs the loop.

mod abilities;
mod actions;
pub mod active_zone;
pub mod atmosphere;
mod blobs;
mod combat;
mod crafting;
pub mod crew;
#[cfg(feature = "dev")]
mod dev;
pub mod docking;
pub mod engine;
pub mod entities;
pub mod faction;
mod fx;
pub mod galaxy;
mod game;
mod hud;
pub mod level;
mod locations;
mod loot;
pub mod navigation;
mod npcs;
mod path_overlay;
pub mod prefabs;
pub mod quest;
pub mod ship;
pub mod sprites;
pub mod tiles;
mod utils;
mod view;
mod world;

/// Tile art is authored at this resolution (e.g. space_qud masks).
pub const SPRITE_TEXELS: f32 = 20.0;
/// Each source pixel is drawn as this many screen pixels.
pub const SCREEN_PIXELS_PER_TEXEL: f32 = 2.0;
/// World size of one grid cell.
pub const TILE: f32 = SPRITE_TEXELS * SCREEN_PIXELS_PER_TEXEL;
pub const TILE_SIZE: f32 = TILE;
/// Display frames per sim step (60 Hz display assumed).
pub const RENDER_FRAMES_PER_SIM_STEP: u32 = 8;

fn main() {
  #[cfg(feature = "dev")]
  engine::run(dev::DevApp::new(game::Game::new()));
  #[cfg(not(feature = "dev"))]
  engine::run(game::Game::new());
}
