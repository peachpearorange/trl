//! Render-facing components and the per-frame draw list. The GL backend in
//! [`gl`] consumes the draw list; game code only touches these components.

pub mod gl;
pub mod text;
pub mod tilemap;

use {super::{app::{App, Plugin},
             assets::{Asset, Assets, Handle, Image, Mesh, register_assets},
             ecs::{Component, Entity, Resource, World},
             math::{Color, LinearRgba, Mat4, Rect, Vec2, Vec3, Vec4},
             transform::{GlobalTransform, InheritedVisibility}},
     std::marker::PhantomData};

// ---------------------------------------------------------------------------
// Cameras & targets
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
pub struct Camera2d;
impl Component for Camera2d {
  fn on_insert(w: &mut World, e: Entity) {
    w.insert_if_new(e, Camera::default);
    require_spatial(w, e);
  }
}

/// Bevy-style required components for anything drawn or positioned.
pub(crate) fn require_spatial(w: &mut World, e: Entity) {
  w.insert_if_new(e, crate::engine::transform::Transform::default);
  w.insert_if_new(e, crate::engine::transform::Visibility::default);
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ClearColorConfig {
  #[default]
  Default,
  Custom(Color),
  None
}

#[derive(Clone, Debug)]
pub struct Camera {
  pub order: isize,
  pub clear_color: ClearColorConfig,
  pub is_active: bool,
  /// Logical size of the render target (written by the renderer).
  pub(crate) target_size: Vec2
}

impl Default for Camera {
  fn default() -> Self {
    Camera { order: 0, clear_color: ClearColorConfig::Default, is_active: true, target_size: Vec2::new(1200.0, 800.0) }
  }
}

impl Component for Camera {
  fn on_insert(w: &mut World, e: Entity) { require_spatial(w, e); }
}

#[derive(Debug, Clone, Copy)]
pub struct ViewportConversionError;

impl Camera {
  /// Logical viewport position (y down from top-left) to world coordinates.
  pub fn viewport_to_world_2d(&self, cam: &GlobalTransform, p: Vec2) -> Result<Vec2, ViewportConversionError> {
    let local = Vec3::new(p.x - self.target_size.x * 0.5, self.target_size.y * 0.5 - p.y, 0.0);
    Ok(cam.transform_point(local).truncate())
  }
  /// World coordinates to logical viewport position.
  pub fn world_to_viewport(&self, cam: &GlobalTransform, w: Vec3) -> Result<Vec2, ViewportConversionError> {
    let local = cam.0.inverse().transform_point3(w);
    Ok(Vec2::new(local.x + self.target_size.x * 0.5, self.target_size.y * 0.5 - local.y))
  }
  pub fn logical_viewport_size(&self) -> Option<Vec2> { Some(self.target_size) }
}

#[derive(Clone, Debug, Default)]
pub enum RenderTarget {
  #[default]
  Window,
  Image(ImageRenderTarget)
}

impl Component for RenderTarget {}

#[derive(Clone, Debug)]
pub struct ImageRenderTarget {
  pub handle: Handle<Image>
}

impl From<Handle<Image>> for ImageRenderTarget {
  fn from(handle: Handle<Image>) -> Self { ImageRenderTarget { handle } }
}

/// Camera anti-aliasing setting (accepted for compatibility; always off).
#[derive(Clone, Copy, Debug, Default)]
pub enum Msaa {
  #[default]
  Off,
  Sample4
}
impl Component for Msaa {}

#[derive(Clone, Copy, Debug, Default)]
pub struct IsDefaultUiCamera;
impl Component for IsDefaultUiCamera {}

#[derive(Clone, Copy, Debug)]
pub struct ClearColor(pub Color);
impl Resource for ClearColor {}
impl Default for ClearColor {
  fn default() -> Self { ClearColor(Color::srgb(0.17, 0.17, 0.17)) }
}

/// Bitmask of layers; cameras draw entities sharing at least one layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderLayers(pub u32);
impl Component for RenderLayers {}

impl Default for RenderLayers {
  fn default() -> Self { RenderLayers(1) }
}

impl RenderLayers {
  pub fn layer(n: usize) -> Self { RenderLayers(1 << n) }
  pub fn with(self, n: usize) -> Self { RenderLayers(self.0 | (1 << n)) }
  pub fn intersects(&self, o: &RenderLayers) -> bool { self.0 & o.0 != 0 }
}

// ---------------------------------------------------------------------------
// Drawables
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Sprite {
  pub image: Handle<Image>,
  pub color: Color,
  pub custom_size: Option<Vec2>,
  pub flip_x: bool,
  pub flip_y: bool,
  /// Sub-rectangle of the image in pixels.
  pub rect: Option<Rect>
}

impl Default for Sprite {
  fn default() -> Self {
    Sprite { image: Handle::default(), color: Color::WHITE, custom_size: None, flip_x: false, flip_y: false, rect: None }
  }
}

impl Component for Sprite {
  fn on_insert(w: &mut World, e: Entity) { require_spatial(w, e); }
}

impl Sprite {
  pub fn from_image(image: Handle<Image>) -> Self { Sprite { image, ..Default::default() } }
  pub fn from_color(color: Color, size: Vec2) -> Self { Sprite { color, custom_size: Some(size), ..Default::default() } }
}

#[derive(Clone, Debug, Default)]
pub struct Mesh2d(pub Handle<Mesh>);
impl Component for Mesh2d {
  fn on_insert(w: &mut World, e: Entity) { require_spatial(w, e); }
}

pub struct MeshMaterial2d<M: Material2d>(pub Handle<M>);
impl<M: Material2d> Component for MeshMaterial2d<M> {}
impl<M: Material2d> Clone for MeshMaterial2d<M> {
  fn clone(&self) -> Self { MeshMaterial2d(self.0.clone()) }
}
impl<M: Material2d> MeshMaterial2d<M> {
  pub fn id(&self) -> super::assets::AssetId<M> { self.0.id() }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text2d(pub String);
impl Component for Text2d {
  fn on_insert(w: &mut World, e: Entity) {
    require_spatial(w, e);
    w.insert_if_new(e, TextFont::default);
    w.insert_if_new(e, TextColor::default);
  }
}
impl Text2d {
  pub fn new(s: impl Into<String>) -> Self { Text2d(s.into()) }
}
impl std::ops::Deref for Text2d {
  type Target = String;
  fn deref(&self) -> &String { &self.0 }
}
impl std::ops::DerefMut for Text2d {
  fn deref_mut(&mut self) -> &mut String { &mut self.0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FontWeight {
  #[default]
  Normal,
  Medium,
  SemiBold,
  Bold
}

impl FontWeight {
  pub const NORMAL: FontWeight = FontWeight::Normal;
  pub const MEDIUM: FontWeight = FontWeight::Medium;
  pub const SEMIBOLD: FontWeight = FontWeight::SemiBold;
  pub const BOLD: FontWeight = FontWeight::Bold;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextFont {
  pub font_size: f32,
  pub weight: FontWeight
}

impl Default for TextFont {
  fn default() -> Self { TextFont { font_size: 20.0, weight: FontWeight::Normal } }
}
impl Component for TextFont {}

impl TextFont {
  pub fn from_font_size(font_size: f32) -> Self { TextFont { font_size, ..Default::default() } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextColor(pub Color);
impl Component for TextColor {}
impl Default for TextColor {
  fn default() -> Self { TextColor(Color::WHITE) }
}

// ---------------------------------------------------------------------------
// Materials
// ---------------------------------------------------------------------------

/// Uniform value passed to a custom material shader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Uniform {
  F32(f32),
  Vec2(Vec2),
  Vec4(Vec4),
  IVec2(i32, i32)
}

impl From<f32> for Uniform {
  fn from(v: f32) -> Self { Uniform::F32(v) }
}
impl From<Vec2> for Uniform {
  fn from(v: Vec2) -> Self { Uniform::Vec2(v) }
}
impl From<Vec4> for Uniform {
  fn from(v: Vec4) -> Self { Uniform::Vec4(v) }
}
impl From<LinearRgba> for Uniform {
  fn from(v: LinearRgba) -> Self { Uniform::Vec4(v.to_vec4()) }
}

/// Everything the backend needs to draw one material quad.
#[derive(Clone, Debug, Default)]
pub struct MaterialDraw {
  /// GLSL ES 3.0 fragment shader body (see `gl::FRAGMENT_PRELUDE` for inputs).
  pub fragment: &'static str,
  pub textures: Vec<(&'static str, Handle<Image>)>,
  pub uniforms: Vec<(&'static str, Uniform)>,
  /// Premultiplied-free standard alpha blending (true) or opaque overwrite (false).
  pub blend: bool
}

/// A 2D material: describes its fragment shader and bindings.
pub trait Material2d: Asset + Clone {
  fn draw(&self) -> MaterialDraw;
}

/// Solid-colored mesh material.
#[derive(Clone, Debug)]
pub struct ColorMaterial {
  pub color: Color
}

impl Asset for ColorMaterial {}

impl ColorMaterial {
  pub fn from_color(color: impl Into<Color>) -> Self { ColorMaterial { color: color.into() } }
}

impl From<Color> for ColorMaterial {
  fn from(color: Color) -> Self { ColorMaterial { color } }
}

impl Material2d for ColorMaterial {
  fn draw(&self) -> MaterialDraw {
    MaterialDraw {
      fragment: "uniform vec4 color; void main() { frag_color = color; }",
      textures: vec![],
      uniforms: vec![("color", self.color.to_linear().into())],
      blend: true
    }
  }
}

/// Registers a material type: asset store + draw collection.
pub struct Material2dPlugin<M: Material2d>(PhantomData<M>);

impl<M: Material2d> Default for Material2dPlugin<M> {
  fn default() -> Self { Material2dPlugin(PhantomData) }
}

impl<M: Material2d> Plugin for Material2dPlugin<M> {
  fn build(&self, app: &mut App) {
    register_assets::<M>(&mut app.world);
    let reg = app.world.resource_mut::<RenderRegistry>();
    let id = std::any::TypeId::of::<M>();
    if !reg.collectors.iter().any(|(i, _)| *i == id) {
      reg.collectors.push((id, collect_material::<M>));
    }
  }
}

// ---------------------------------------------------------------------------
// Draw list
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum DrawKind {
  /// Textured (or white) quad tinted by `color` (linear RGBA).
  Sprite { image: Option<Handle<Image>>, uv: [f32; 4], color: [f32; 4] },
  Material(MaterialDraw),
  Text { text: String, size: f32, color: [f32; 4] },
  Tilemap(Entity),
  /// Batch of colored squares in world space: (x, y, size, rgba).
  Particles(Vec<(Vec2, f32, [f32; 4])>)
}

#[derive(Clone, Debug)]
pub struct DrawItem {
  pub layers: RenderLayers,
  pub z: f32,
  /// Maps the unit quad (-0.5..0.5) to world space.
  pub model: Mat4,
  pub kind: DrawKind
}

#[derive(Default)]
pub struct RenderRegistry {
  pub(crate) collectors: Vec<(std::any::TypeId, fn(&World, &mut Vec<DrawItem>))>
}
impl Resource for RenderRegistry {}

fn visible(world: &World, e: Entity) -> bool { world.get::<InheritedVisibility>(e).is_none_or(|v| v.0) }

/// Render layers of `e`, inherited from the nearest ancestor that has them.
pub(crate) fn layers_of(world: &World, e: Entity) -> RenderLayers {
  let mut cur = e;
  loop {
    if let Some(l) = world.get::<RenderLayers>(cur) {
      return *l;
    }
    match world.get::<crate::engine::transform::ChildOf>(cur) {
      Some(p) => cur = p.0,
      None => return RenderLayers::default()
    }
  }
}

fn collect_material<M: Material2d>(world: &World, out: &mut Vec<DrawItem>) {
  let Some(mats) = world.get_resource::<Assets<M>>() else { return };
  let meshes = world.get_resource::<Assets<Mesh>>();
  for e in world.entities_with::<MeshMaterial2d<M>>() {
    if !visible(world, e) {
      continue;
    }
    let (Some(mm), Some(gt)) = (world.get::<MeshMaterial2d<M>>(e), world.get::<GlobalTransform>(e)) else { continue };
    let Some(mat) = mats.get(&mm.0) else { continue };
    let size = world
      .get::<Mesh2d>(e)
      .and_then(|m| meshes.and_then(|ms| ms.get(&m.0)))
      .map_or(Vec2::ONE, |m| m.size);
    let model = gt.0 * Mat4::from_scale(size.extend(1.0));
    out.push(DrawItem { layers: layers_of(world, e), z: gt.translation().z, model, kind: DrawKind::Material(mat.draw()) });
  }
}

fn collect_sprites(world: &World, out: &mut Vec<DrawItem>) {
  let images = world.resource::<Assets<Image>>();
  for e in world.entities_with::<Sprite>() {
    if !visible(world, e) {
      continue;
    }
    let (Some(s), Some(gt)) = (world.get::<Sprite>(e), world.get::<GlobalTransform>(e)) else { continue };
    let img = (s.image != Handle::default()).then(|| images.get(&s.image)).flatten();
    if s.image != Handle::default() && img.is_none() {
      continue;
    }
    let img_size = img.map_or(Vec2::ONE, |i| i.size_f32());
    let (mut u0, mut v0, mut u1, mut v1) = (0.0, 0.0, 1.0, 1.0);
    let mut size = img_size;
    if let Some(r) = s.rect {
      u0 = r.min.x / img_size.x;
      v0 = r.min.y / img_size.y;
      u1 = r.max.x / img_size.x;
      v1 = r.max.y / img_size.y;
      size = r.size();
    }
    if s.flip_x {
      std::mem::swap(&mut u0, &mut u1);
    }
    if s.flip_y {
      std::mem::swap(&mut v0, &mut v1);
    }
    let size = s.custom_size.unwrap_or(size);
    let model = gt.0 * Mat4::from_scale(size.extend(1.0));
    out.push(DrawItem {
      layers: layers_of(world, e),
      z: gt.translation().z,
      model,
      kind: DrawKind::Sprite {
        image: img.map(|_| s.image.clone()),
        uv: [u0, v0, u1, v1],
        color: s.color.to_linear().to_f32_array()
      }
    });
  }
}

fn collect_text(world: &World, out: &mut Vec<DrawItem>) {
  for e in world.entities_with::<Text2d>() {
    if !visible(world, e) {
      continue;
    }
    let (Some(t), Some(gt)) = (world.get::<Text2d>(e), world.get::<GlobalTransform>(e)) else { continue };
    let font = world.get::<TextFont>(e).copied().unwrap_or_default();
    let color = world.get::<TextColor>(e).copied().unwrap_or_default();
    out.push(DrawItem {
      layers: layers_of(world, e),
      z: gt.translation().z,
      model: gt.0,
      kind: DrawKind::Text { text: t.0.clone(), size: font.font_size, color: color.0.to_linear().to_f32_array() }
    });
  }
}

/// Build the full draw list for this frame.
pub(crate) fn collect_draws(world: &World) -> Vec<DrawItem> {
  let mut out = Vec::new();
  collect_sprites(world, &mut out);
  collect_text(world, &mut out);
  tilemap::collect(world, &mut out);
  super::particles::collect(world, &mut out);
  let collectors: Vec<fn(&World, &mut Vec<DrawItem>)> = world.resource::<RenderRegistry>().collectors.iter().map(|(_, f)| *f).collect();
  for c in collectors {
    c(world, &mut out);
  }
  out
}

pub(crate) fn install(app: &mut App) {
  app.world.init_resource::<RenderRegistry>();
  app.world.init_resource::<ClearColor>();
  register_assets::<Image>(&mut app.world);
  register_assets::<Mesh>(&mut app.world);
  app.add_plugins(Material2dPlugin::<ColorMaterial>::default());
}
