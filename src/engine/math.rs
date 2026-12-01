//! Math re-exports plus `Rect` and the `Color` types.

pub use glam::{IVec2, Mat4, Quat, UVec2, Vec2, Vec3, Vec3Swizzles, Vec4};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
  pub min: Vec2,
  pub max: Vec2
}

impl Rect {
  pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
    Rect { min: Vec2::new(x0.min(x1), y0.min(y1)), max: Vec2::new(x0.max(x1), y0.max(y1)) }
  }
  pub fn from_corners(a: Vec2, b: Vec2) -> Self { Rect::new(a.x, a.y, b.x, b.y) }
  pub fn contains(&self, p: Vec2) -> bool {
    p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
  }
  pub fn width(&self) -> f32 { self.max.x - self.min.x }
  pub fn height(&self) -> f32 { self.max.y - self.min.y }
  pub fn size(&self) -> Vec2 { self.max - self.min }
  pub fn center(&self) -> Vec2 { (self.min + self.max) * 0.5 }
}

fn srgb_to_linear(c: f32) -> f32 {
  if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(c: f32) -> f32 {
  if c <= 0.0 {
    0.0
  } else if c <= 0.0031308 {
    c * 12.92
  } else {
    1.055 * c.powf(1.0 / 2.4) - 0.055
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Srgba {
  pub red: f32,
  pub green: f32,
  pub blue: f32,
  pub alpha: f32
}

impl Srgba {
  pub const fn new(red: f32, green: f32, blue: f32, alpha: f32) -> Self { Srgba { red, green, blue, alpha } }
  pub fn to_linear(self) -> LinearRgba {
    LinearRgba {
      red: srgb_to_linear(self.red),
      green: srgb_to_linear(self.green),
      blue: srgb_to_linear(self.blue),
      alpha: self.alpha
    }
  }
  pub fn to_u8_array(self) -> [u8; 4] {
    [self.red, self.green, self.blue, self.alpha].map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct LinearRgba {
  pub red: f32,
  pub green: f32,
  pub blue: f32,
  pub alpha: f32
}

impl LinearRgba {
  pub const WHITE: LinearRgba = LinearRgba::new(1.0, 1.0, 1.0, 1.0);
  pub const BLACK: LinearRgba = LinearRgba::new(0.0, 0.0, 0.0, 1.0);
  pub const NONE: LinearRgba = LinearRgba::new(0.0, 0.0, 0.0, 0.0);
  pub const fn new(red: f32, green: f32, blue: f32, alpha: f32) -> Self { LinearRgba { red, green, blue, alpha } }
  pub const fn rgb(red: f32, green: f32, blue: f32) -> Self { LinearRgba { red, green, blue, alpha: 1.0 } }
  pub fn to_srgba(self) -> Srgba {
    Srgba {
      red: linear_to_srgb(self.red),
      green: linear_to_srgb(self.green),
      blue: linear_to_srgb(self.blue),
      alpha: self.alpha
    }
  }
  pub fn to_f32_array(self) -> [f32; 4] { [self.red, self.green, self.blue, self.alpha] }
  pub fn to_vec4(self) -> Vec4 { Vec4::new(self.red, self.green, self.blue, self.alpha) }
}

/// Color in either sRGB or linear space (bevy-compatible subset).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Color {
  Srgba(Srgba),
  LinearRgba(LinearRgba)
}

impl Default for Color {
  fn default() -> Self { Color::WHITE }
}

impl Color {
  pub const WHITE: Color = Color::srgb(1.0, 1.0, 1.0);
  pub const BLACK: Color = Color::srgb(0.0, 0.0, 0.0);
  pub const NONE: Color = Color::srgba(0.0, 0.0, 0.0, 0.0);

  pub const fn srgb(r: f32, g: f32, b: f32) -> Color { Color::Srgba(Srgba::new(r, g, b, 1.0)) }
  pub const fn srgba(r: f32, g: f32, b: f32, a: f32) -> Color { Color::Srgba(Srgba::new(r, g, b, a)) }
  pub fn srgb_u8(r: u8, g: u8, b: u8) -> Color { Color::srgb(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0) }
  pub fn srgba_u8(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::srgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0)
  }
  pub const fn linear_rgb(r: f32, g: f32, b: f32) -> Color { Color::LinearRgba(LinearRgba::new(r, g, b, 1.0)) }

  /// HSV (hue in degrees) to sRGB.
  pub fn hsv(h: f32, s: f32, v: f32) -> Color {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as i32 {
      0 => (c, x, 0.0),
      1 => (x, c, 0.0),
      2 => (0.0, c, x),
      3 => (0.0, x, c),
      4 => (x, 0.0, c),
      _ => (c, 0.0, x)
    };
    let m = v - c;
    Color::srgb(r + m, g + m, b + m)
  }

  pub fn to_srgba(self) -> Srgba {
    match self {
      Color::Srgba(s) => s,
      Color::LinearRgba(l) => l.to_srgba()
    }
  }

  pub fn to_linear(self) -> LinearRgba {
    match self {
      Color::Srgba(s) => s.to_linear(),
      Color::LinearRgba(l) => l
    }
  }

  pub fn alpha(&self) -> f32 {
    match self {
      Color::Srgba(s) => s.alpha,
      Color::LinearRgba(l) => l.alpha
    }
  }

  pub fn with_alpha(self, a: f32) -> Color {
    match self {
      Color::Srgba(mut s) => {
        s.alpha = a;
        Color::Srgba(s)
      }
      Color::LinearRgba(mut l) => {
        l.alpha = a;
        Color::LinearRgba(l)
      }
    }
  }

  pub fn set_alpha(&mut self, a: f32) { *self = self.with_alpha(a); }
}

impl From<LinearRgba> for Color {
  fn from(l: LinearRgba) -> Self { Color::LinearRgba(l) }
}

impl From<Srgba> for Color {
  fn from(s: Srgba) -> Self { Color::Srgba(s) }
}
