//! Immediate-mode drawing. Each frame the app records [`Pass`]es (a target,
//! a camera and a list of draws); the GL backend executes them after
//! [`super::App::frame`] returns, then draws the UI on top. Images live in
//! [`Images`] across frames and are uploaded when their version changes.

use {super::{image::Image,
             math::{Color, Vec2, Vec4}},
     std::collections::HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct ImageId(pub(crate) u32);

/// Image store. `get_mut` bumps the version, which re-uploads the texture.
#[derive(Default)]
pub struct Images {
  slots: Vec<Option<(Image, u64)>>,
  by_path: HashMap<String, ImageId>
}

impl Images {
  pub fn add(&mut self, img: Image) -> ImageId {
    self.slots.push(Some((img, 1)));
    ImageId(self.slots.len() as u32 - 1)
  }
  pub fn get(&self, id: ImageId) -> Option<&Image> { self.slots.get(id.0 as usize)?.as_ref().map(|s| &s.0) }
  pub fn get_mut(&mut self, id: ImageId) -> Option<&mut Image> {
    let s = self.slots.get_mut(id.0 as usize)?.as_mut()?;
    s.1 += 1;
    Some(&mut s.0)
  }
  /// Replace an image's contents.
  pub fn set(&mut self, id: ImageId, img: Image) {
    if let Some(s) = self.get_mut(id) {
      *s = img;
    }
  }
  pub fn remove(&mut self, id: ImageId) {
    if let Some(s) = self.slots.get_mut(id.0 as usize) {
      *s = None;
    }
  }
  /// `assets/<path>`, decoded once and cached by path.
  pub fn load(&mut self, path: &str) -> ImageId {
    if let Some(&id) = self.by_path.get(path) {
      return id;
    }
    let id = self.add(Image::load(path));
    self.by_path.insert(path.to_string(), id);
    id
  }
  /// Drop a cached path so the next `load` re-reads it from disk.
  pub fn forget_path(&mut self, path: &str) {
    if let Some(id) = self.by_path.remove(path) {
      self.remove(id);
    }
  }
  /// (id, image, version) for every live image.
  pub(crate) fn iter(&self) -> impl Iterator<Item = (ImageId, &Image, u64)> {
    self.slots.iter().enumerate().filter_map(|(i, s)| s.as_ref().map(|(img, v)| (ImageId(i as u32), img, *v)))
  }
}

/// A texture source for a draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tex {
  White,
  Image(ImageId),
  /// An offscreen target (screen-sized) drawn earlier this frame.
  Target(u8)
}

/// How a sprite's texels become colours. All colours are multiplied by the
/// sprite's `alpha`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shade {
  /// texture × colour.
  Tint(Color),
  /// Two-tone mask: black → `primary`, white → `secondary` by luminance.
  Recolor(Color, Color),
  /// Soft dark halo around the silhouette. `inflate` is quad size / sprite
  /// size, `radius` in sprite texels, `strength` the peak alpha.
  Shadow { inflate: f32, radius: f32, strength: f32 },
  /// One-texel outline outside the silhouette (quad is padded by one texel).
  Outline(Color)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sprite {
  pub tex: Tex,
  /// Centre, in world units.
  pub pos: Vec2,
  pub size: Vec2,
  /// Radians, counter-clockwise on screen.
  pub rot: f32,
  pub flip_x: bool,
  pub shade: Shade,
  pub alpha: f32
}

impl Sprite {
  pub fn new(tex: Tex, pos: Vec2, size: Vec2, shade: Shade) -> Self {
    Sprite { tex, pos, size, rot: 0.0, flip_x: false, shade, alpha: 1.0 }
  }
  pub fn rect(pos: Vec2, size: Vec2, color: Color) -> Self { Sprite::new(Tex::White, pos, size, Shade::Tint(color)) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Uniform {
  F32(f32),
  Vec2(Vec2),
  Vec4(Vec4),
  IVec2(i32, i32)
}

/// A full-target quad drawn with a custom fragment shader. The body gets
/// `in vec2 v_uv; out vec4 frag_color; uniform vec2 u_target_size;` (uv 0,0 =
/// top-left) plus the declared samplers/uniforms.
#[derive(Clone, Debug)]
pub struct Custom {
  pub fs: &'static str,
  pub textures: Vec<(&'static str, Tex)>,
  pub uniforms: Vec<(&'static str, Uniform)>
}

#[derive(Clone, Debug)]
pub enum Draw {
  Sprite(Sprite),
  /// Text in world units: top-left at `pos`.
  Text { pos: Vec2, text: String, size: f32, color: Color },
  Fullscreen(Custom)
}

/// World → target mapping: target px = (world - origin) * zoom (logical px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
  pub origin: Vec2,
  pub zoom: f32
}

impl View {
  pub const SCREEN: View = View { origin: Vec2::ZERO, zoom: 1.0 };
  /// A view with `center` (world) at logical screen point `at`.
  pub fn centered(center: Vec2, at: Vec2, zoom: f32) -> View { View { origin: center - at / zoom, zoom } }
  pub fn to_world(&self, screen: Vec2) -> Vec2 { self.origin + screen / self.zoom }
  pub fn to_screen(&self, world: Vec2) -> Vec2 { (world - self.origin) * self.zoom }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
  Screen,
  /// Screen-sized offscreen texture, readable later as [`Tex::Target`].
  Off(u8)
}

pub struct Pass {
  pub target: Target,
  pub clear: Option<Color>,
  pub view: View,
  /// Drawn in order of `z` (stable).
  pub draws: Vec<(f32, Draw)>
}

impl Pass {
  pub fn sprite(&mut self, z: f32, s: Sprite) { self.draws.push((z, Draw::Sprite(s))); }
  pub fn rect(&mut self, z: f32, min: Vec2, size: Vec2, color: Color) { self.sprite(z, Sprite::rect(min + size / 2.0, size, color)); }
  pub fn text(&mut self, z: f32, pos: Vec2, text: impl Into<String>, size: f32, color: Color) {
    self.draws.push((z, Draw::Text { pos, text: text.into(), size, color }));
  }
  pub fn fullscreen(&mut self, z: f32, c: Custom) { self.draws.push((z, Draw::Fullscreen(c))); }
}

pub struct Gfx {
  pub images: Images,
  /// Colour behind everything on the screen target.
  pub clear: Color,
  pub(crate) passes: Vec<Pass>
}

impl Default for Gfx {
  fn default() -> Self { Gfx { images: Images::default(), clear: Color::srgb(0.02, 0.02, 0.05), passes: Vec::new() } }
}

impl Gfx {
  /// Start a pass; passes run in the order they are started.
  pub fn pass(&mut self, target: Target, clear: Option<Color>, view: View) -> &mut Pass {
    self.passes.push(Pass { target, clear, view, draws: Vec::new() });
    self.passes.last_mut().unwrap()
  }
}
