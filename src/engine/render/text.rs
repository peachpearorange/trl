//! Font loading, text measurement / wrapping and a glyph atlas.

use {crate::engine::{assets::load_asset_bytes,
                     math::Vec2},
     ab_glyph::{Font, FontVec, PxScale, ScaleFont},
     std::{collections::HashMap, sync::OnceLock}};

pub const FONT_PATH: &str = "fonts/FiraMono-subset.ttf";

pub fn font() -> &'static FontVec {
  static FONT: OnceLock<FontVec> = OnceLock::new();
  FONT.get_or_init(|| FontVec::try_from_vec(load_asset_bytes(FONT_PATH)).expect("failed to parse UI font"))
}

/// Map characters missing from the (subset) font to an ASCII stand-in.
pub fn resolve_char(c: char) -> char {
  if c == ' ' || font().glyph_id(c).0 != 0 {
    return c;
  }
  match c {
    '—' | '–' => '-',
    '↑' | '▲' => '^',
    '↓' | '▼' => 'v',
    '←' => '<',
    '→' => '>',
    '·' | '•' => '.',
    '●' => '*',
    '█' => '#',
    '░' | '▒' | '▓' => ':',
    '…' => '.',
    '‘' | '’' => '\'',
    '“' | '”' => '"',
    _ => '?'
  }
}

/// Vertical metrics at `size` px.
pub fn line_height(size: f32) -> f32 { (size * 1.2).round() }

pub fn ascent(size: f32) -> f32 { font().as_scaled(PxScale::from(size)).ascent() }

pub fn descent(size: f32) -> f32 { font().as_scaled(PxScale::from(size)).descent() }

/// Baseline offset from the top of a line box (glyph box centred in the line).
pub fn baseline_offset(size: f32) -> f32 {
  let (a, d) = (ascent(size), descent(size));
  (line_height(size) - (a - d)) / 2.0 + a
}

pub fn advance(c: char, size: f32) -> f32 {
  let f = font().as_scaled(PxScale::from(size));
  f.h_advance(f.glyph_id(resolve_char(c)))
}

pub fn measure_line(s: &str, size: f32) -> f32 { s.chars().map(|c| advance(c, size)).sum() }

/// Split text into lines: explicit newlines, then greedy word wrap at `max_width`.
pub fn wrap(text: &str, size: f32, max_width: Option<f32>) -> Vec<String> {
  let mut out = Vec::new();
  for para in text.split('\n') {
    let Some(maxw) = max_width else {
      out.push(para.to_string());
      continue;
    };
    let mut line = String::new();
    let mut line_w = 0.0;
    for word in split_keep_spaces(para) {
      let w = measure_line(word, size);
      if line_w + w > maxw && !line.trim().is_empty() {
        out.push(std::mem::take(&mut line).trim_end().to_string());
        line_w = 0.0;
        let trimmed = word.trim_start();
        line.push_str(trimmed);
        line_w += measure_line(trimmed, size);
      } else {
        line.push_str(word);
        line_w += w;
      }
      // Hard-break words longer than the line.
      while line_w > maxw && line.chars().count() > 1 {
        let mut acc = 0.0;
        let mut cut = 0;
        for (i, c) in line.char_indices() {
          let a = advance(c, size);
          if acc + a > maxw && i > 0 {
            cut = i;
            break;
          }
          acc += a;
        }
        if cut == 0 {
          break;
        }
        let rest = line.split_off(cut);
        out.push(std::mem::take(&mut line));
        line = rest;
        line_w = measure_line(&line, size);
      }
    }
    out.push(line);
  }
  out
}

fn split_keep_spaces(s: &str) -> Vec<&str> {
  let mut parts = Vec::new();
  let mut start = 0;
  let mut in_space = false;
  for (i, c) in s.char_indices() {
    let sp = c == ' ';
    if i > start && sp != in_space && !sp {
      parts.push(&s[start..i]);
      start = i;
    }
    in_space = sp;
  }
  if start < s.len() {
    parts.push(&s[start..]);
  }
  parts
}

pub fn measure(text: &str, size: f32, max_width: Option<f32>) -> Vec2 {
  let lines = wrap(text, size, max_width);
  let w = lines.iter().map(|l| measure_line(l, size)).fold(0.0f32, f32::max);
  Vec2::new(w, lines.len() as f32 * line_height(size))
}

#[derive(Clone, Copy, Debug)]
pub struct AtlasGlyph {
  /// Offset of the glyph bitmap from the pen position (x right, y down from baseline).
  pub offset: Vec2,
  pub size: Vec2,
  /// Pixel rect in the atlas.
  pub uv: [u32; 4]
}

/// CPU-side glyph atlas (single-channel coverage). The renderer uploads it when dirty.
pub struct GlyphAtlas {
  pub width: u32,
  pub height: u32,
  pub pixels: Vec<u8>,
  pub dirty: bool,
  glyphs: HashMap<(char, u32), Option<AtlasGlyph>>,
  cursor_x: u32,
  cursor_y: u32,
  row_h: u32
}

impl Default for GlyphAtlas {
  fn default() -> Self {
    let (w, h) = (1024, 1024);
    GlyphAtlas {
      width: w,
      height: h,
      pixels: vec![0; (w * h) as usize],
      dirty: true,
      glyphs: HashMap::new(),
      cursor_x: 1,
      cursor_y: 1,
      row_h: 0
    }
  }
}

impl GlyphAtlas {
  /// Glyph for `c` rasterized at `px` pixels (quantized to 1/4 px).
  pub fn glyph(&mut self, c: char, px: f32) -> Option<AtlasGlyph> {
    let key = (c, (px * 4.0).round() as u32);
    if let Some(g) = self.glyphs.get(&key) {
      return *g;
    }
    let g = self.rasterize(c, key.1 as f32 / 4.0);
    self.glyphs.insert(key, g);
    g
  }

  fn rasterize(&mut self, c: char, px: f32) -> Option<AtlasGlyph> {
    let c = resolve_char(c);
    let f = font();
    let glyph = f.glyph_id(c).with_scale(PxScale::from(px));
    let outlined = f.outline_glyph(glyph)?;
    let b = outlined.px_bounds();
    let (gw, gh) = (b.width().ceil() as u32 + 1, b.height().ceil() as u32 + 1);
    if self.cursor_x + gw + 1 >= self.width {
      self.cursor_x = 1;
      self.cursor_y += self.row_h + 1;
      self.row_h = 0;
    }
    if self.cursor_y + gh + 1 >= self.height {
      // Atlas full: start over (callers re-request glyphs next frame).
      self.pixels.iter_mut().for_each(|p| *p = 0);
      self.glyphs.clear();
      self.cursor_x = 1;
      self.cursor_y = 1;
      self.row_h = 0;
    }
    let (ox, oy) = (self.cursor_x, self.cursor_y);
    let w = self.width;
    outlined.draw(|x, y, cov| {
      if x < gw && y < gh {
        let i = ((oy + y) * w + ox + x) as usize;
        self.pixels[i] = (cov.clamp(0.0, 1.0) * 255.0) as u8;
      }
    });
    self.cursor_x += gw + 1;
    self.row_h = self.row_h.max(gh);
    self.dirty = true;
    Some(AtlasGlyph { offset: Vec2::new(b.min.x, b.min.y), size: Vec2::new(gw as f32, gh as f32), uv: [ox, oy, ox + gw, oy + gh] })
  }
}
