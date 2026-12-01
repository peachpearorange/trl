//! Grid tilemaps. The renderer composes the tiles visible to a camera into one
//! texel-resolution image on the CPU (optionally post-processed by the game),
//! then draws it as a single quad.

use {super::{DrawItem, DrawKind},
     crate::engine::{assets::{Assets, Handle, Image},
                     ecs::{Component, Entity, World},
                     math::{Color, Mat4, UVec2, Vec2},
                     transform::{GlobalTransform, InheritedVisibility}},
     std::{collections::HashMap,
           hash::{Hash, Hasher}}};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AlphaMode2d {
  Opaque,
  #[default]
  Blend,
  Mask(f32)
}

/// Called on the composed RGBA8 (sRGB) image before upload. Arguments:
/// pixels, width, height, world position of the top-left corner, world units per texel.
pub type TilePostProcess = fn(&mut [u8], u32, u32, Vec2, f32);

#[derive(Clone, Debug)]
pub struct TilemapChunk {
  pub chunk_size: UVec2,
  pub tile_display_size: UVec2,
  /// Tile layers stacked vertically (`depth_or_array_layers` layers of equal size).
  pub tileset: Handle<Image>,
  pub alpha_mode: AlphaMode2d,
  pub post_process: Option<TilePostProcess>
}

impl Default for TilemapChunk {
  fn default() -> Self {
    TilemapChunk {
      chunk_size: UVec2::ONE,
      tile_display_size: UVec2::ONE,
      tileset: Handle::default(),
      alpha_mode: AlphaMode2d::Blend,
      post_process: None
    }
  }
}

impl Component for TilemapChunk {
  fn on_insert(w: &mut World, e: Entity) { super::require_spatial(w, e); }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileData {
  pub tileset_index: u16,
  pub color: Color,
  pub visible: bool
}

impl TileData {
  pub fn from_tileset_index(i: u16) -> Self { TileData { tileset_index: i, color: Color::WHITE, visible: true } }
}

/// Row-major tiles, row 0 at the bottom of the chunk.
#[derive(Clone, Debug, Default)]
pub struct TilemapChunkTileData(pub Vec<Option<TileData>>);
impl Component for TilemapChunkTileData {}

pub(crate) fn collect(world: &World, out: &mut Vec<DrawItem>) {
  for e in world.entities_with::<TilemapChunk>() {
    if world.get::<InheritedVisibility>(e).is_some_and(|v| !v.0) {
      continue;
    }
    let Some(gt) = world.get::<GlobalTransform>(e) else { continue };
    out.push(DrawItem {
      layers: crate::engine::render::layers_of(world, e),
      z: gt.translation().z,
      model: gt.0,
      kind: DrawKind::Tilemap(e)
    });
  }
}

/// Result of composing a tilemap for one view.
pub struct Composed {
  pub pixels: Vec<u8>,
  pub width: u32,
  pub height: u32,
  /// Quad placement in world space.
  pub model: Mat4,
  /// Changes whenever `pixels` change.
  pub version: u64
}

#[derive(Default)]
pub struct TilemapComposer {
  cache: HashMap<Entity, (u64, Composed)>,
  next_version: u64
}

impl TilemapComposer {
  /// Compose the part of tilemap `e` that intersects the world rect `[view_min, view_max]`.
  pub fn compose(&mut self, world: &World, e: Entity, view_min: Vec2, view_max: Vec2) -> Option<&Composed> {
    let chunk = world.get::<TilemapChunk>(e)?;
    let data = world.get::<TilemapChunkTileData>(e)?;
    let gt = world.get::<GlobalTransform>(e)?;
    let images = world.resource::<Assets<Image>>();
    let tileset = images.get(&chunk.tileset)?;
    let tex_w = tileset.width();
    let layers = tileset.texture_descriptor.size.depth_or_array_layers.max(1);
    let tex_h = tileset.height() / if tileset.height() == tex_w * layers { layers } else { 1 };
    let tex_h = tex_h.max(1);
    let src = tileset.data.as_ref()?;
    let ts = chunk.tile_display_size.as_vec2();
    let n = chunk.chunk_size;
    let center = gt.translation().truncate();
    let bl = center - Vec2::new(n.x as f32 * ts.x, n.y as f32 * ts.y) * 0.5;
    let c0 = (((view_min.x - bl.x) / ts.x).floor() as i64).clamp(0, n.x as i64) as u32;
    let c1 = (((view_max.x - bl.x) / ts.x).ceil() as i64).clamp(0, n.x as i64) as u32;
    let r0 = (((view_min.y - bl.y) / ts.y).floor() as i64).clamp(0, n.y as i64) as u32;
    let r1 = (((view_max.y - bl.y) / ts.y).ceil() as i64).clamp(0, n.y as i64) as u32;
    if c1 <= c0 || r1 <= r0 {
      self.cache.remove(&e);
      return None;
    }
    // Hash the window + its tile contents to skip recomposition when nothing changed.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (c0, c1, r0, r1, chunk.tileset.raw_id(), images.version_of(chunk.tileset.raw_id())).hash(&mut h);
    for r in r0..r1 {
      for c in c0..c1 {
        match data.0.get((r * n.x + c) as usize).copied().flatten() {
          Some(t) if t.visible => {
            t.tileset_index.hash(&mut h);
            t.color.to_srgba().to_u8_array().hash(&mut h);
          }
          _ => 0xFFFFu16.hash(&mut h)
        }
      }
    }
    let key = h.finish();
    let z = gt.translation().z;
    let model = Mat4::from_translation(
      (bl + Vec2::new((c0 + c1) as f32 * 0.5 * ts.x, (r0 + r1) as f32 * 0.5 * ts.y)).extend(z)
    ) * Mat4::from_scale(Vec2::new((c1 - c0) as f32 * ts.x, (r1 - r0) as f32 * ts.y).extend(1.0));
    if let Some((k, comp)) = self.cache.get_mut(&e)
      && *k == key
    {
      comp.model = model;
      return self.cache.get(&e).map(|(_, c)| c);
    }
    let (w, hgt) = ((c1 - c0) * tex_w, (r1 - r0) * tex_h);
    let mut pixels = vec![0u8; (w * hgt * 4) as usize];
    let layer_bytes = (tex_w * tex_h * 4) as usize;
    for r in r0..r1 {
      // Image row 0 is the top of the window = highest chunk row.
      let img_row_tile = r1 - 1 - r;
      for c in c0..c1 {
        let Some(t) = data.0.get((r * n.x + c) as usize).copied().flatten() else { continue };
        if !t.visible {
          continue;
        }
        let off = t.tileset_index as usize * layer_bytes;
        if off + layer_bytes > src.len() {
          continue;
        }
        let tint = t.color.to_srgba();
        let tint = [tint.red, tint.green, tint.blue, tint.alpha];
        let white = tint == [1.0, 1.0, 1.0, 1.0];
        for ty in 0..tex_h {
          let dst_row = img_row_tile * tex_h + ty;
          let dst = ((dst_row * w + (c - c0) * tex_w) * 4) as usize;
          let s = off + (ty * tex_w * 4) as usize;
          let row = &src[s..s + (tex_w * 4) as usize];
          let out = &mut pixels[dst..dst + (tex_w * 4) as usize];
          if white {
            out.copy_from_slice(row);
          } else {
            for (o, i) in out.chunks_exact_mut(4).zip(row.chunks_exact(4)) {
              for k in 0..4 {
                o[k] = (i[k] as f32 * tint[k]).round() as u8;
              }
            }
          }
        }
      }
    }
    if let Some(post) = chunk.post_process {
      let top_left = Vec2::new(bl.x + c0 as f32 * ts.x, bl.y + r1 as f32 * ts.y);
      post(&mut pixels, w, hgt, top_left, ts.x / tex_w as f32);
    }
    self.next_version += 1;
    let version = self.next_version;
    self.cache.insert(e, (key, Composed { pixels, width: w, height: hgt, model, version }));
    self.cache.get(&e).map(|(_, c)| c)
  }

  pub fn retain_alive(&mut self, world: &World) { self.cache.retain(|e, _| world.contains_entity(*e)); }
}
