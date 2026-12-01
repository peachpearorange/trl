//! Ref-counted asset handles, typed asset stores, images and the asset loader.

use {super::{app::FrameHooks,
             ecs::{Resource, World},
             math::{UVec2, Vec2}},
     std::{cell::RefCell,
           collections::HashMap,
           marker::PhantomData,
           sync::{Arc, Weak, atomic::{AtomicU32, Ordering}}}};

pub use trl_macros::Asset;

pub trait Asset: 'static {}

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

fn next_id() -> u32 { NEXT_ID.fetch_add(1, Ordering::Relaxed) }

/// Typed id of an asset (no ownership).
pub struct AssetId<T> {
  pub(crate) id: u32,
  _p: PhantomData<fn() -> T>
}

impl<T> AssetId<T> {
  pub(crate) fn new(id: u32) -> Self { AssetId { id, _p: PhantomData } }
  pub fn raw(&self) -> u32 { self.id }
}

impl<T> Clone for AssetId<T> {
  fn clone(&self) -> Self { *self }
}
impl<T> Copy for AssetId<T> {}
impl<T> PartialEq for AssetId<T> {
  fn eq(&self, o: &Self) -> bool { self.id == o.id }
}
impl<T> Eq for AssetId<T> {}
impl<T> std::hash::Hash for AssetId<T> {
  fn hash<H: std::hash::Hasher>(&self, h: &mut H) { self.id.hash(h) }
}
impl<T> std::fmt::Debug for AssetId<T> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "AssetId({})", self.id) }
}

/// Strong handle: the asset stays alive while any clone exists.
pub struct Handle<T> {
  pub(crate) id: u32,
  rc: Option<Arc<()>>,
  _p: PhantomData<fn() -> T>
}

impl<T> Handle<T> {
  pub fn id(&self) -> AssetId<T> { AssetId::new(self.id) }
  pub fn raw_id(&self) -> u32 { self.id }
}

impl<T> Default for Handle<T> {
  fn default() -> Self { Handle { id: 0, rc: None, _p: PhantomData } }
}
impl<T> Clone for Handle<T> {
  fn clone(&self) -> Self { Handle { id: self.id, rc: self.rc.clone(), _p: PhantomData } }
}
impl<T> PartialEq for Handle<T> {
  fn eq(&self, o: &Self) -> bool { self.id == o.id }
}
impl<T> Eq for Handle<T> {}
impl<T> std::hash::Hash for Handle<T> {
  fn hash<H: std::hash::Hasher>(&self, h: &mut H) { self.id.hash(h) }
}
impl<T> std::fmt::Debug for Handle<T> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "Handle({})", self.id) }
}

impl<T> From<&Handle<T>> for AssetId<T> {
  fn from(h: &Handle<T>) -> Self { h.id() }
}
impl<T> From<Handle<T>> for AssetId<T> {
  fn from(h: Handle<T>) -> Self { h.id() }
}

struct Slot<T> {
  value: T,
  weak: Weak<()>,
  version: u64
}

/// Store of one asset type. Unreferenced assets are dropped once per frame.
pub struct Assets<T: Asset> {
  slots: HashMap<u32, Slot<T>>,
  version: u64
}

impl<T: Asset> Default for Assets<T> {
  fn default() -> Self { Assets { slots: HashMap::new(), version: 1 } }
}

impl<T: Asset> Resource for Assets<T> {}

impl<T: Asset> Assets<T> {
  pub fn add(&mut self, value: impl Into<T>) -> Handle<T> {
    let id = next_id();
    self.insert_with_id(id, value.into())
  }

  pub(crate) fn insert_with_id(&mut self, id: u32, value: T) -> Handle<T> {
    let rc = Arc::new(());
    self.version += 1;
    self.slots.insert(id, Slot { value, weak: Arc::downgrade(&rc), version: self.version });
    Handle { id, rc: Some(rc), _p: PhantomData }
  }

  pub(crate) fn insert_with_handle(&mut self, h: &Handle<T>, value: T) {
    let weak = h.rc.as_ref().map_or_else(Weak::new, Arc::downgrade);
    self.version += 1;
    self.slots.insert(h.id, Slot { value, weak, version: self.version });
  }

  pub fn get(&self, id: impl Into<AssetId<T>>) -> Option<&T> { self.slots.get(&id.into().id).map(|s| &s.value) }

  /// Mutable access; bumps the asset's version so GPU copies re-upload.
  pub fn get_mut(&mut self, id: impl Into<AssetId<T>>) -> Option<&mut T> {
    self.version += 1;
    let v = self.version;
    self.slots.get_mut(&id.into().id).map(|s| {
      s.version = v;
      &mut s.value
    })
  }

  pub fn contains(&self, id: impl Into<AssetId<T>>) -> bool { self.slots.contains_key(&id.into().id) }

  pub fn remove(&mut self, id: impl Into<AssetId<T>>) -> Option<T> { self.slots.remove(&id.into().id).map(|s| s.value) }

  pub fn len(&self) -> usize { self.slots.len() }

  pub fn is_empty(&self) -> bool { self.slots.is_empty() }

  pub(crate) fn version_of(&self, id: u32) -> Option<u64> { self.slots.get(&id).map(|s| s.version) }

  pub(crate) fn get_raw(&self, id: u32) -> Option<&T> { self.slots.get(&id).map(|s| &s.value) }

  pub fn iter(&self) -> impl Iterator<Item = (AssetId<T>, &T)> { self.slots.iter().map(|(id, s)| (AssetId::new(*id), &s.value)) }

  pub(crate) fn ids(&self) -> impl Iterator<Item = u32> + '_ { self.slots.keys().copied() }

  fn gc(&mut self) { self.slots.retain(|_, s| s.weak.strong_count() > 0); }
}

/// Register a store + its per-frame garbage collection.
pub fn register_assets<T: Asset>(world: &mut World) {
  world.init_resource::<Assets<T>>();
  let id = std::any::TypeId::of::<Assets<T>>();
  let hooks = world.resource_mut::<FrameHooks>();
  if !hooks.0.iter().any(|(i, _)| *i == id) {
    hooks.0.push((id, |w: &mut World| w.resource_mut::<Assets<T>>().gc()));
  }
}

// ---------------------------------------------------------------------------
// Images
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureFormat {
  Rgba8UnormSrgb,
  Rgba8Unorm,
  R8Unorm
}

impl TextureFormat {
  pub fn bytes_per_pixel(self) -> usize {
    match self {
      TextureFormat::R8Unorm => 1,
      _ => 4
    }
  }
  pub fn bevy_default() -> Self { TextureFormat::Rgba8UnormSrgb }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Extent3d {
  pub width: u32,
  pub height: u32,
  pub depth_or_array_layers: u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureDimension {
  D2
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ImageSampler {
  #[default]
  Nearest,
  Linear
}

impl ImageSampler {
  pub fn nearest() -> Self { ImageSampler::Nearest }
  pub fn linear() -> Self { ImageSampler::Linear }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct RenderAssetUsages;

impl RenderAssetUsages {
  pub const RENDER_WORLD: RenderAssetUsages = RenderAssetUsages;
  pub const MAIN_WORLD: RenderAssetUsages = RenderAssetUsages;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureDescriptor {
  pub size: Extent3d,
  pub format: TextureFormat
}

/// CPU-side image. GPU upload happens in the renderer when `version` changes.
#[derive(Clone, Debug)]
pub struct Image {
  pub data: Option<Vec<u8>>,
  pub texture_descriptor: TextureDescriptor,
  pub sampler: ImageSampler,
  /// Render target images have no CPU data and are drawn into by cameras.
  pub is_render_target: bool
}

impl Asset for Image {}

impl Image {
  pub fn new(size: Extent3d, _dim: TextureDimension, data: Vec<u8>, format: TextureFormat, _usage: RenderAssetUsages) -> Self {
    Image {
      data: Some(data),
      texture_descriptor: TextureDescriptor { size, format },
      sampler: ImageSampler::Nearest,
      is_render_target: false
    }
  }

  pub fn new_fill(size: Extent3d, dim: TextureDimension, pixel: &[u8], format: TextureFormat, usage: RenderAssetUsages) -> Self {
    let n = (size.width * size.height * size.depth_or_array_layers.max(1)) as usize;
    let mut data = Vec::with_capacity(n * pixel.len());
    for _ in 0..n {
      data.extend_from_slice(pixel);
    }
    Image::new(size, dim, data, format, usage)
  }

  pub fn new_target_texture(width: u32, height: u32, format: TextureFormat) -> Self {
    Image {
      data: None,
      texture_descriptor: TextureDescriptor { size: Extent3d { width, height, depth_or_array_layers: 1 }, format },
      sampler: ImageSampler::Nearest,
      is_render_target: true
    }
  }

  pub fn from_rgba8(width: u32, height: u32, data: Vec<u8>) -> Self {
    Image::new(
      Extent3d { width, height, depth_or_array_layers: 1 },
      TextureDimension::D2,
      data,
      TextureFormat::Rgba8UnormSrgb,
      RenderAssetUsages
    )
  }

  pub fn width(&self) -> u32 { self.texture_descriptor.size.width }
  pub fn height(&self) -> u32 { self.texture_descriptor.size.height }
  pub fn size(&self) -> UVec2 { UVec2::new(self.width(), self.height()) }
  pub fn size_f32(&self) -> Vec2 { Vec2::new(self.width() as f32, self.height() as f32) }

  pub fn decode(bytes: &[u8]) -> Result<Image, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_rgba8();
    let (w, h) = img.dimensions();
    Ok(Image::from_rgba8(w, h, img.into_raw()))
  }
}

/// A quad mesh (the only mesh shape the game needs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mesh {
  pub size: Vec2
}

impl Asset for Mesh {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rectangle {
  pub half_size: Vec2
}

impl Rectangle {
  pub fn new(w: f32, h: f32) -> Self { Rectangle { half_size: Vec2::new(w * 0.5, h * 0.5) } }
}

impl From<Rectangle> for Mesh {
  fn from(r: Rectangle) -> Self { Mesh { size: r.half_size * 2.0 } }
}

// ---------------------------------------------------------------------------
// Raw asset bytes (embedded on web, read from disk natively)
// ---------------------------------------------------------------------------

#[cfg(target_arch = "wasm32")]
#[derive(rust_embed::RustEmbed)]
#[folder = "assets/"]
struct EmbeddedAssets;

pub fn try_load_asset_bytes(relative_path: &str) -> Option<Vec<u8>> {
  #[cfg(not(target_arch = "wasm32"))]
  {
    let fs_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets").join(relative_path);
    std::fs::read(&fs_path).ok()
  }
  #[cfg(target_arch = "wasm32")]
  {
    EmbeddedAssets::get(relative_path).map(|f| f.data.into_owned())
  }
}

pub fn load_asset_bytes(relative_path: &str) -> Vec<u8> {
  try_load_asset_bytes(relative_path).unwrap_or_else(|| panic!("load_asset_bytes: asset not found: {relative_path}"))
}

/// List asset files under a directory (relative to `assets/`).
pub fn list_assets(prefix: &str) -> Vec<String> {
  #[cfg(not(target_arch = "wasm32"))]
  {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    let dir = root.join(prefix);
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
      for e in rd.flatten() {
        if let Ok(rel) = e.path().strip_prefix(&root) {
          out.push(rel.to_string_lossy().replace('\\', "/"));
        }
      }
    }
    out.sort();
    out
  }
  #[cfg(target_arch = "wasm32")]
  {
    let mut out: Vec<String> = EmbeddedAssets::iter().filter(|p| p.starts_with(prefix)).map(|p| p.into_owned()).collect();
    out.sort();
    out
  }
}

/// Synchronous image loader with a path cache. Loaded images are queued and
/// moved into `Assets<Image>` before the next render.
#[derive(Default)]
pub struct AssetServer {
  cache: RefCell<HashMap<String, Handle<Image>>>,
  pending: RefCell<Vec<(Handle<Image>, Image)>>
}

impl Resource for AssetServer {}

impl AssetServer {
  pub fn load(&self, path: impl AsRef<str>) -> Handle<Image> {
    let path = path.as_ref();
    if let Some(h) = self.cache.borrow().get(path) {
      return h.clone();
    }
    let img = match try_load_asset_bytes(path).map(|b| Image::decode(&b)) {
      Some(Ok(img)) => img,
      Some(Err(e)) => {
        crate::engine::log::error(&format!("failed to decode {path}: {e}"));
        Image::from_rgba8(1, 1, vec![255, 0, 255, 255])
      }
      None => {
        crate::engine::log::error(&format!("missing asset {path}"));
        Image::from_rgba8(1, 1, vec![255, 0, 255, 255])
      }
    };
    let rc = Arc::new(());
    let h = Handle { id: next_id(), rc: Some(rc), _p: PhantomData };
    self.pending.borrow_mut().push((h.clone(), img));
    self.cache.borrow_mut().insert(path.to_string(), h.clone());
    h
  }

  /// Move freshly loaded images into the store.
  pub(crate) fn flush(world: &mut World) {
    let pending: Vec<(Handle<Image>, Image)> = std::mem::take(&mut *world.resource::<AssetServer>().pending.borrow_mut());
    if !pending.is_empty() {
      let images = world.resource_mut::<Assets<Image>>();
      for (h, img) in pending {
        images.insert_with_handle(&h, img);
      }
    }
  }
}
