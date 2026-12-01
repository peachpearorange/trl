//! CPU images and raw asset bytes (embedded in the wasm binary, read from
//! `assets/` natively).

use super::math::Vec2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
  /// 8-bit sRGB-encoded RGBA (sampled as linear).
  Srgba8,
  /// 8-bit linear RGBA.
  Rgba8,
  /// One 8-bit linear channel.
  R8
}

impl Format {
  pub fn bytes_per_pixel(self) -> usize {
    match self {
      Format::R8 => 1,
      _ => 4
    }
  }
}

#[derive(Clone, Debug)]
pub struct Image {
  pub w: u32,
  pub h: u32,
  pub format: Format,
  pub data: Vec<u8>
}

impl Image {
  pub fn new(w: u32, h: u32, format: Format, data: Vec<u8>) -> Self { Image { w, h, format, data } }

  /// sRGB RGBA pixels, top row first.
  pub fn rgba(w: u32, h: u32, data: Vec<u8>) -> Self { Image::new(w, h, Format::Srgba8, data) }

  pub fn filled(w: u32, h: u32, px: [u8; 4]) -> Self { Image::rgba(w, h, px.repeat((w * h) as usize)) }

  pub fn size(&self) -> Vec2 { Vec2::new(self.w as f32, self.h as f32) }

  pub fn decode(bytes: &[u8]) -> Result<Image, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_rgba8();
    let (w, h) = img.dimensions();
    Ok(Image::rgba(w, h, img.into_raw()))
  }

  /// Decode `assets/<path>`; a magenta pixel (and a logged error) if missing.
  pub fn load(path: &str) -> Image {
    match try_load_asset_bytes(path).map(|b| Image::decode(&b)) {
      Some(Ok(img)) => img,
      other => {
        super::log::error(&format!("failed to load {path}: {:?}", other.map(|r| r.err())));
        Image::filled(1, 1, [255, 0, 255, 255])
      }
    }
  }
}

#[cfg(target_arch = "wasm32")]
#[derive(rust_embed::RustEmbed)]
#[folder = "assets/"]
struct EmbeddedAssets;

pub fn try_load_asset_bytes(relative_path: &str) -> Option<Vec<u8>> {
  #[cfg(not(target_arch = "wasm32"))]
  {
    std::fs::read(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets").join(relative_path)).ok()
  }
  #[cfg(target_arch = "wasm32")]
  {
    EmbeddedAssets::get(relative_path).map(|f| f.data.into_owned())
  }
}

pub fn load_asset_bytes(relative_path: &str) -> Vec<u8> {
  try_load_asset_bytes(relative_path).unwrap_or_else(|| panic!("asset not found: {relative_path}"))
}

/// Asset files under a directory (paths relative to `assets/`), sorted.
pub fn list_assets(prefix: &str) -> Vec<String> {
  #[cfg(not(target_arch = "wasm32"))]
  {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    let mut out: Vec<String> = std::fs::read_dir(root.join(prefix))
      .into_iter()
      .flatten()
      .flatten()
      .filter_map(|e| e.path().strip_prefix(&root).ok().map(|p| p.to_string_lossy().replace('\\', "/")))
      .collect();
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
