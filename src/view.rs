//! Drawing the world. Each frame: tiles (composed on the CPU for the visible
//! window) go to offscreen target 0, objects to target 1, and a display
//! shader composites both onto the screen, dimming by FOV.
//!
//! World units: tile (x, y) covers [x·TILE, (x+1)·TILE) with y down.

use {crate::{TILE,
             abilities::AbilityKind,
             entities::{Glyph, Id, Kind, Object},
             fx::Effects,
             level::Level,
             path_overlay::{bresenham_path, connection_sprite, euclidean_los_point, half_sprite},
             sprites::{self, TileSelect, TilesetInfo},
             tiles::Tile,
             world::World,
             engine::prelude::*},
     std::collections::{HashMap, hash_map::DefaultHasher},
     std::hash::{Hash, Hasher}};

pub const RENDER_FRAMES_PER_SIM_STEP: u64 = crate::RENDER_FRAMES_PER_SIM_STEP as u64;
pub const GAME_VIEWPORT_WIDTH_FRAC: f32 = 0.70;
pub const STATUS_BAR_HEIGHT: f32 = 32.0;
const FOV_FADE_RATE: f32 = 0.08;
const DAMAGE_FLASH_FRAMES: u32 = 12;
const LOOT_DROP_FRAMES: u64 = 12;
const DEATH_SHRINK_FRAMES: u64 = 120;
const SHADOW_INFLATE: f32 = 1.35;
const PATH_COLOR: Color = Color::srgb(1.0, 0.88, 0.0);
const TILES: u8 = 0;
const ENTITIES: u8 = 1;

/// Ranged-targeting overlay for this frame.
pub enum Aim {
  None,
  /// Straight line (tile space).
  Line(Vec2, Vec2),
  /// Tiles after the player, up to a wall.
  Path(Vec<(i32, i32)>)
}

pub struct View {
  pub camera: gfx::View,
  tileset: TilesetInfo,
  tile_fade: Vec<f32>,
  fade_key: (usize, usize, usize, usize),
  lightmap: ImageId,
  tiles: ImageId,
  tiles_key: u64,
  tiles_origin: Vec2,
  textures: HashMap<&'static str, ImageId>,
  chars: HashMap<char, ImageId>,
  palettes: HashMap<(&'static str, [u8; 4]), ImageId>,
  pub effects: Effects,
  player_screen: Vec2,
  pending_lightmap: Option<(u32, u32, Vec<u8>)>
}

use crate::engine::gfx;

impl View {
  pub fn new(images: &mut Images) -> Self {
    View {
      camera: gfx::View::SCREEN,
      tileset: sprites::build_tileset(),
      tile_fade: Vec::new(),
      fade_key: (0, 0, 0, usize::MAX),
      lightmap: images.add(Image::new(1, 1, Format::R8, vec![0])),
      tiles: images.add(Image::filled(1, 1, [0; 4])),
      tiles_key: 0,
      tiles_origin: Vec2::ZERO,
      textures: HashMap::new(),
      chars: HashMap::new(),
      palettes: HashMap::new(),
      effects: Effects::default(),
      player_screen: Vec2::ZERO,
      pending_lightmap: None
    }
  }

  /// Game pane rect in logical pixels.
  pub fn pane(size: Vec2) -> Rect { Rect::new(0.0, 0.0, size.x * GAME_VIEWPORT_WIDTH_FRAC, size.y - STATUS_BAR_HEIGHT) }

  /// Tile under a logical screen point, if it's in the game pane.
  pub fn pick(&self, size: Vec2, cursor: Option<Vec2>) -> Option<(i32, i32)> {
    let c = cursor.filter(|c| Self::pane(size).contains(*c))?;
    let w = self.camera.to_world(c) / TILE;
    Some((w.x.floor() as i32, w.y.floor() as i32))
  }

  fn texture(&mut self, images: &mut Images, path: &'static str) -> ImageId { *self.textures.entry(path).or_insert_with(|| images.load(path)) }

  /// White silhouette of a texture (compass markers).
  pub fn silhouette(&mut self, images: &mut Images, path: &'static str) -> ImageId {
    *self.palettes.entry((path, [255; 4])).or_insert_with(|| images.add(sprites::palette_image(path, Color::WHITE, Color::WHITE)))
  }

  fn glyph_tex(&mut self, images: &mut Images, g: &Glyph, path: Option<&'static str>) -> (Tex, Shade) {
    match path.or(g.texture) {
      Some(p) => {
        let t = Tex::Image(self.texture(images, p));
        (t, g.palette.map_or(Shade::Tint(Color::WHITE), |(a, b)| Shade::Recolor(a, b)))
      }
      None => {
        let id = *self.chars.entry(g.ch).or_insert_with(|| images.add(sprites::char_image(g.ch)));
        (Tex::Image(id), Shade::Recolor(g.color, g.color))
      }
    }
  }

  /// Advance per-object animation state; called once per frame before drawing.
  fn animate(&mut self, w: &mut World) {
    let f = w.frame;
    let mut gone = Vec::new();
    let mut splashes = Vec::new();
    for (id, o) in w.objects.iter_mut() {
      let Some((x, y, z)) = o.at() else { continue };
      let p = Vec2::new(x as f32, y as f32);
      let hp = o.creature().map(|c| c.stats.hp);
      let v = &mut o.vis;
      if !v.ready {
        v.ready = true;
        (v.display, v.prev, v.last_pos, v.move_start) = (p, p, p, None);
        v.prev_hp = hp.unwrap_or(0);
      }
      if (p - v.last_pos).length_squared() > 0.5 {
        v.prev = v.display;
        v.move_start = Some(f);
        v.last_pos = p;
        if let Some(t) = w.zone.level(z).get(x, y).filter(|t| t.is_liquid()) {
          let (a, b) = t.render_mode().colors();
          splashes.push((x, y, a, b));
        }
      }
      // Slide over one sim step (two for diagonals).
      if let Some(start) = v.move_start {
        let d = p - v.prev;
        let n = RENDER_FRAMES_PER_SIM_STEP * if d.x.abs() > 0.01 && d.y.abs() > 0.01 { 2 } else { 1 };
        let t = ((f.saturating_sub(start) + 1) as f32 / n as f32).min(1.0);
        v.display = v.prev.lerp(p, t);
        if t >= 1.0 {
          v.move_start = None;
          v.prev = p;
        }
      } else {
        v.display = p;
      }
      if let Some(hp) = hp {
        if hp < v.prev_hp {
          v.flash = DAMAGE_FLASH_FRAMES;
        }
        v.prev_hp = hp;
      }
      v.flash = v.flash.saturating_sub(1);
      if v.lunge.is_some_and(|(_, s)| f.saturating_sub(s) >= RENDER_FRAMES_PER_SIM_STEP) {
        v.lunge = None;
      }
      if v.drop.is_some_and(|(_, s)| f.saturating_sub(s) >= LOOT_DROP_FRAMES) {
        v.drop = None;
      }
      if v.shrink_start.is_some_and(|s| f.saturating_sub(s) >= DEATH_SHRINK_FRAMES) {
        gone.push(id);
      }
    }
    for id in gone {
      w.despawn(id);
    }
    for (x, y, a, b) in splashes {
      self.effects.liquid_splash(x, y, a, b);
    }
  }

  /// Draw the world for this frame.
  pub fn draw(&mut self, w: &mut World, cx: &mut Cx, aim: &Aim, show_outlines: bool, hover: Option<(i32, i32)>) {
    self.animate(w);
    for fx in std::mem::take(&mut w.fx) {
      self.effects.handle(fx);
    }
    self.effects.update(cx.dt);
    let images = &mut cx.gfx.images;
    let (px, py, pz) = w.player_at();

    // Camera: player's display position at the centre of the game pane.
    let pv = &w.player().vis;
    let lunge = Self::lunge_offset(pv.lunge, w.frame);
    let player_world = (pv.display + lunge + Vec2::splat(0.5)) * TILE;
    let pane = Self::pane(cx.size);
    let origin = (player_world - pane.center()) * cx.scale;
    self.camera = gfx::View { origin: origin.round() / cx.scale, zoom: 1.0 };
    self.player_screen = (player_world - self.camera.origin) * cx.scale;

    // ---- tiles ----
    let level = w.zone.level(pz);
    self.update_tile_fade(w, pz);
    let (vmin, vmax) = (self.camera.origin / TILE, (self.camera.origin + cx.size) / TILE);
    self.compose_tiles(images, level, vmin, vmax);
    let tsize = images.get(self.tiles).map_or(Vec2::ONE, |i| i.size()) * (TILE / crate::SPRITE_TEXELS);
    let mut tile_draws = vec![(0.0, Sprite::new(Tex::Image(self.tiles), self.tiles_origin + tsize / 2.0, tsize, Shade::Tint(Color::WHITE)))];
    if let Some((hx, hy)) = hover
      && w.visible(hx, hy)
    {
      tile_draws.push((0.25, Sprite::rect((Vec2::new(hx as f32, hy as f32) + 0.5) * TILE, Vec2::splat(TILE), Color::srgba(0.95, 0.92, 0.45, 0.28))));
    }
    self.draw_aim(images, aim, (px, py), &mut tile_draws);
    let pass = cx.gfx.pass(Target::Off(TILES), Some(Color::srgba(0.0, 0.0, 0.0, 0.0)), self.camera);
    for (z, s) in tile_draws {
      pass.sprite(z, s);
    }
    self.effects.particles.draw(pass, 5.0);
    let images = &mut cx.gfx.images;

    // ---- objects ----
    let t = w.frame as f32 * 0.052;
    let move_held = crate::actions::dir_held(&cx.input);
    let mut stacks: HashMap<(i32, i32), Vec<Id>> = HashMap::new();
    let mut draws: Vec<(f32, Sprite)> = Vec::new();
    for (id, o) in w.objects.iter_mut() {
      let Some((x, y, z)) = o.at() else { continue };
      if z != pz {
        continue;
      }
      let target = if w.fov.is_visible(x.max(0) as usize, y.max(0) as usize) && x >= 0 && y >= 0 { 1.0 } else { 0.0 };
      let v = &mut o.vis;
      v.fade = if v.fade < target { (v.fade + FOV_FADE_RATE).min(target) } else { (v.fade - FOV_FADE_RATE).max(target) };
      if v.fade > 0.0 && !matches!(o.kind, Kind::Prop if o.glyph.texture.is_none() && o.glyph.ch == ' ') {
        stacks.entry((x, y)).or_default().push(id);
      }
    }
    for ids in stacks.values_mut() {
      ids.sort();
    }
    let ids: Vec<Id> = stacks.values().flatten().copied().collect();
    for id in ids {
      let o = w.objects.get(id).unwrap();
      let (x, y, _) = o.at().unwrap();
      let list = &stacks[&(x, y)];
      if list.len() > 1 {
        let n = list.len() as f32;
        let winner = (0..list.len()).max_by(|&a, &b| (t + a as f32 * std::f32::consts::TAU / n).sin().total_cmp(&(t + b as f32 * std::f32::consts::TAU / n).sin()));
        if winner.map(|i| list[i]) != Some(id) {
          continue;
        }
      }
      let interactive = show_outlines && o.interactive() && (x - px).abs() <= 1 && (y - py).abs() <= 1;
      self.object_sprites(images, o, w.frame, move_held, interactive, &mut draws);
    }
    let pass = cx.gfx.pass(Target::Off(ENTITIES), Some(Color::srgba(0.0, 0.0, 0.0, 0.0)), self.camera);
    for (z, s) in draws {
      pass.sprite(z, s);
    }

    // ---- composite ----
    let (zw, zh) = (w.zone.width as f32, w.zone.height as f32);
    let o = self.camera.origin * cx.scale;
    cx.gfx.pass(Target::Screen, None, gfx::View::SCREEN).fullscreen(
      0.0,
      Custom {
        fs: DISPLAY_FS,
        textures: vec![("screen_texture", Tex::Target(TILES)), ("entity_texture", Tex::Target(ENTITIES)), ("fov_tex", Tex::Image(self.lightmap))],
        uniforms: vec![
          ("time", Uniform::F32(cx.time as f32)),
          ("world_offset", Uniform::IVec2(o.x.round() as i32, o.y.round() as i32)),
          ("player_screen_pos", Uniform::Vec2(self.player_screen)),
          ("map_dims", Uniform::Vec2(Vec2::new(zw, zh))),
          ("scale", Uniform::F32(cx.scale))
        ]
      }
    );
  }

  fn lunge_offset(lunge: Option<(Vec2, u64)>, frame: u64) -> Vec2 {
    let Some((dir, start)) = lunge else { return Vec2::ZERO };
    let (e, n) = (frame.saturating_sub(start), RENDER_FRAMES_PER_SIM_STEP);
    let half = n as f32 / 2.0;
    let k = if (e as f32) < half { (e + 1) as f32 / half } else { n.saturating_sub(e) as f32 / half };
    dir * 0.5 * k
  }

  fn object_sprites(&mut self, images: &mut Images, o: &Object, frame: u64, move_held: bool, outline: bool, out: &mut Vec<(f32, Sprite)>) {
    let v = &o.vis;
    let mut pos = (v.display + Self::lunge_offset(v.lunge, frame) + Vec2::splat(0.5)) * TILE;
    let mut size = TILE;
    let mut alpha = 1.0;
    let mut z = 2.0;
    if let Some((from, start)) = v.drop {
      let t = ((frame.saturating_sub(start) + 1) as f32 / LOOT_DROP_FRAMES as f32).min(1.0);
      pos = ((from.lerp(v.display, t) + Vec2::splat(0.5)) - Vec2::new(0.0, 1.5 * (t * std::f32::consts::PI).sin())) * TILE;
      alpha = (t * 2.0).min(1.0);
      z = 5.0;
    }
    if let Some(start) = v.shrink_start {
      size *= 1.0 - frame.saturating_sub(start) as f32 / DEATH_SHRINK_FRAMES as f32;
    }
    if matches!(o.kind, Kind::Item(_)) {
      z = 1.5;
    }
    // Walk animation frame.
    let anim_path = o.creature().and_then(|c| c.anim).map(|a| {
      let (frames, interval) = if move_held { (a.walk_frames, a.interval) } else { (a.idle_frames, a.idle_interval) };
      if frames.is_empty() {
        a.idle
      } else {
        let phase = (frame / interval.max(1)) as usize % (frames.len() * 2);
        if phase % 2 == 0 { a.idle } else { frames[phase / 2] }
      }
    });
    let (tex, mut shade) = self.glyph_tex(images, &o.glyph, anim_path);
    let dim = |c: Color, k: f32| {
      let l = c.to_linear();
      Color::LinearRgba(LinearRgba::new(l.red * k, l.green * k, l.blue * k, l.alpha))
    };
    if o.creature().is_some_and(|c| c.invisible > 0)
      && let Shade::Recolor(a, b) = shade
    {
      shade = Shade::Recolor(dim(a, 0.25), dim(b, 0.25));
    }
    if v.flash > 0 {
      shade = Shade::Recolor(Color::WHITE, Color::WHITE);
    }
    let base = Sprite { alpha, ..Sprite::new(tex, pos, Vec2::splat(size), shade) };
    if o.glyph.texture.is_some() && v.drop.is_none() {
      out.push((z - 0.5 / TILE, Sprite { size: Vec2::splat(size * SHADOW_INFLATE), shade: Shade::Shadow { inflate: SHADOW_INFLATE, radius: 1.5, strength: 0.75 }, ..base }));
    }
    if outline {
      let pulse = ((frame as f32 * 0.08).sin() * 0.5 + 0.5) * 0.55 + 0.45;
      out.push((z - 0.1, Sprite { shade: Shade::Outline(Color::LinearRgba(LinearRgba::new(0.95, 0.85, 0.2, pulse))), ..base }));
    }
    out.push((z, base));
  }

  fn draw_aim(&mut self, images: &mut Images, aim: &Aim, (px, py): (i32, i32), out: &mut Vec<(f32, Sprite)>) {
    match aim {
      Aim::None => {}
      Aim::Line(a, b) => {
        let (a, b) = (*a * TILE, *b * TILE);
        let d = b - a;
        if d.length() > 0.1 {
          let mut s = Sprite::rect((a + b) / 2.0, Vec2::new(d.length(), TILE * 0.12), Color::srgba(0.0, 0.88, 1.0, 0.25));
          s.rot = -d.y.atan2(d.x);
          out.push((0.35, s));
        }
      }
      Aim::Path(tiles) if !tiles.is_empty() => {
        let mut put = |me: &mut Self, (path, rot, flip): (&'static str, f32, bool), (x, y): (i32, i32)| {
          let id = *me.palettes.entry((path, [255, 224, 0, 255])).or_insert_with(|| images.add(sprites::palette_image(path, PATH_COLOR, PATH_COLOR)));
          let mut s = Sprite::new(Tex::Image(id), (Vec2::new(x as f32, y as f32) + 0.5) * TILE, Vec2::splat(TILE), Shade::Tint(Color::WHITE));
          (s.rot, s.flip_x, s.alpha) = (rot, flip, 0.25);
          out.push((0.35, s));
        };
        put(self, half_sprite((tiles[0].0 - px, tiles[0].1 - py)), (px, py));
        for (i, &(tx, ty)) in tiles.iter().enumerate() {
          let prev = if i == 0 { (px, py) } else { tiles[i - 1] };
          let back = (prev.0 - tx, prev.1 - ty);
          let spr = match tiles.get(i + 1) {
            None => half_sprite(back),
            Some(&(nx, ny)) => connection_sprite(back, (nx - tx, ny - ty))
          };
          put(self, spr, (tx, ty));
        }
      }
      Aim::Path(_) => {}
    }
  }

  /// Per-tile FOV fade for the active level, mirrored into the R8 lightmap.
  fn update_tile_fade(&mut self, w: &World, z: usize) {
    let (width, height) = (w.zone.width, w.zone.height);
    let key = (width, height, z, w.zone_gen as usize);
    let reset = self.fade_key != key || self.tile_fade.len() != width * height;
    if reset {
      self.fade_key = key;
      self.tile_fade = vec![0.0; width * height];
      self.tiles_key = 0;
    }
    let (px, py, _) = w.player_at();
    let r = crate::world::FOV_RADIUS;
    let mut dirty = reset;
    for y in (py - r).max(0)..(py + r + 1).min(height as i32) {
      for x in (px - r).max(0)..(px + r + 1).min(width as i32) {
        let i = y as usize * width + x as usize;
        let target = if w.fov.is_visible(x as usize, y as usize) { 1.0 } else { 0.0 };
        let b = self.tile_fade[i];
        let nb = if b < target { (b + FOV_FADE_RATE).min(target) } else { (b - FOV_FADE_RATE).max(target) };
        if nb != b {
          self.tile_fade[i] = nb;
          dirty = true;
        }
      }
    }
    if dirty {
      self.pending_lightmap = Some((width as u32, height as u32, self.tile_fade.iter().map(|b| (b.clamp(0.0, 1.0) * 255.0) as u8).collect()));
    }
  }

  /// Compose the visible window of tiles into one image (cached by content).
  fn compose_tiles(&mut self, images: &mut Images, level: &Level, vmin: Vec2, vmax: Vec2) {
    if let Some((lw, lh, data)) = self.pending_lightmap.take() {
      images.set(self.lightmap, Image::new(lw, lh, Format::R8, data));
    }
    let (w, h) = (level.width as i32, level.height as i32);
    let (c0, r0) = ((vmin.x.floor() as i32).clamp(0, w), (vmin.y.floor() as i32).clamp(0, h));
    let (c1, r1) = ((vmax.x.ceil() as i32).clamp(0, w), (vmax.y.ceil() as i32).clamp(0, h));
    let mut idx = Vec::with_capacity(((c1 - c0).max(0) * (r1 - r0).max(0)) as usize);
    let mut hsh = DefaultHasher::new();
    (c0, c1, r0, r1).hash(&mut hsh);
    for y in r0..r1 {
      for x in c0..c1 {
        let i = self.tile_index(level, x, y);
        i.hash(&mut hsh);
        idx.push(i);
      }
    }
    let key = hsh.finish() | 1;
    if key == self.tiles_key {
      return;
    }
    self.tiles_key = key;
    let s = crate::SPRITE_TEXELS as usize;
    let (tw, th) = ((c1 - c0).max(1) as usize, (r1 - r0).max(1) as usize);
    let (iw, ih) = (tw * s, th * s);
    let mut px = vec![0u8; iw * ih * 4];
    let src = &self.tileset.image.data;
    let layer = s * s * 4;
    for (k, i) in idx.iter().enumerate() {
      let Some((layer_i, liquid)) = *i else { continue };
      let (tx, ty) = (k % tw, k / tw);
      for row in 0..s {
        let from = layer_i as usize * layer + row * s * 4;
        let to = ((ty * s + row) * iw + tx * s) * 4;
        px[to..to + s * 4].copy_from_slice(&src[from..from + s * 4]);
        if liquid {
          // Alpha 254 marks liquids for the display shader's wave.
          px[to..to + s * 4].chunks_exact_mut(4).for_each(|p| p[3] = p[3].min(254));
        }
      }
    }
    self.tiles_origin = Vec2::new(c0 as f32, r0 as f32) * TILE;
    crate::blobs::ccl_recolor(&mut px, iw as u32, ih as u32, self.tiles_origin, TILE / s as f32);
    images.set(self.tiles, Image::rgba(iw as u32, ih as u32, px));
  }

  /// Tileset layer for a tile (None = not drawn: blank or unseen).
  fn tile_index(&self, level: &Level, x: i32, y: i32) -> Option<(u16, bool)> {
    let tile = level.get(x, y)?;
    let b = self.tile_fade.get(y as usize * level.width + x as usize).copied().unwrap_or(0.0);
    if b <= 0.0 || tile == Tile::Air || tile == Tile::Blank {
      return None;
    }
    let info = self.tileset.layer_range[tile as usize];
    let i = match info.select {
      TileSelect::Single => info.base,
      TileSelect::RandomHash => {
        let h: u64 = (x as u64) | ((y as u64) << 32);
        let h = (h ^ (h >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        let h = (h ^ (h >> 27)).wrapping_mul(0x94d049bb133111eb);
        info.base + ((h ^ (h >> 31)) as u16) % info.count
      }
      TileSelect::Connected => {
        let same = |dx: i32, dy: i32| level.get(x + dx, y + dy) == Some(tile);
        info.base + ((same(0, -1) as u16) | ((same(1, 0) as u16) << 1) | ((same(0, 1) as u16) << 2) | ((same(-1, 0) as u16) << 3))
      }
    };
    Some((i, tile.is_liquid()))
  }
}

/// Aim overlay for the selected ability at the hovered tile.
pub fn aim(w: &World, kind: Option<AbilityKind>, hover: Option<(i32, i32)>) -> Aim {
  let (Some(kind), Some((tx, ty))) = (kind, hover) else { return Aim::None };
  let (x, y, z) = w.player_at();
  let level = w.level(z);
  if kind.is_gun() {
    let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
    match euclidean_los_point(p.x, p.y, tx, ty, level) {
      Some((lx, ly)) => Aim::Line(p, Vec2::new(lx, ly)),
      None => Aim::None
    }
  } else {
    let tiles: Vec<(i32, i32)> = bresenham_path(x, y, tx, ty).into_iter().skip(1).take_while(|&(x, y)| level.walkable(x, y)).collect();
    Aim::Path(tiles)
  }
}

const DISPLAY_FS: &str = r#"
uniform sampler2D screen_texture;
uniform sampler2D entity_texture;
uniform sampler2D fov_tex;
uniform float time;
uniform ivec2 world_offset;
uniform vec2 player_screen_pos;
uniform vec2 map_dims;
uniform float scale;
const float TILE_SIZE = 40.0;

// FOV brightness for a physical pixel: -> world -> tile -> lightmap.
float fov_brightness(ivec2 coord) {
  vec2 world = (vec2(coord) + 0.5 + vec2(world_offset)) / scale;
  ivec2 tile = ivec2(floor(world / TILE_SIZE));
  if (tile.x < 0 || tile.y < 0 || tile.x >= int(map_dims.x) || tile.y >= int(map_dims.y)) { return 0.0; }
  return texelFetch(fov_tex, tile, 0).r;
}

vec4 sample_composited(ivec2 coord, ivec2 dims) {
  ivec2 c = clamp(coord, ivec2(0), dims - 1);
  vec4 bg = texelFetch(screen_texture, c, 0);
  vec4 fg = texelFetch(entity_texture, c, 0);
  return vec4(mix(bg.rgb, fg.rgb, fg.a), max(bg.a, fg.a));
}

void main() {
  ivec2 dims = textureSize(screen_texture, 0);
  ivec2 coord = ivec2(floor(v_uv * vec2(dims)));
  vec4 bg = texelFetch(screen_texture, coord, 0);
  if (bg.a > 0.5 && bg.a < 0.999) {
    vec2 world = vec2(coord + world_offset);
    int wx = int(floor(cos(world.y * 0.12 + time * 1.2) * 1.5));
    int wy = int(floor(sin(world.x * 0.15 + time * 1.5) * 2.0));
    bg = vec4(texelFetch(screen_texture, clamp(coord + ivec2(wx, wy), ivec2(0), dims - 1), 0).rgb, bg.a);
  }
  vec4 fg = texelFetch(entity_texture, coord, 0);
  vec4 color = vec4(mix(bg.rgb, fg.rgb, fg.a), max(bg.a, fg.a));
  // Chromatic aberration growing with distance from the player.
  vec2 delta = vec2(coord) - player_screen_pos;
  float dist = length(delta);
  ivec2 off = ivec2(round((dist > 1.0 ? delta / dist : vec2(0.0)) * dist * 0.0012));
  vec3 ab = vec3(sample_composited(coord + off, dims).r, color.g, sample_composited(coord - off, dims).b);
  vec3 dimmed = ab * fov_brightness(coord);
  float scanline = float((int(floor(gl_FragCoord.y)) / 2) % 2) * 0.018;
  frag_color = vec4(mix(dimmed, vec3(0.72, 1.0, 0.74), scanline), 1.0);
}
"#;
