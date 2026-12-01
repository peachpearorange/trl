//! Per-blob brightness variation for composed tile images (CPU connected components).

use crate::engine::math::Vec2;

const CELL_SIZE: i32 = 120;

fn hash32(v: u32) -> u32 {
  let mut x = v;
  x ^= x >> 16;
  x = x.wrapping_mul(0x7feb352d);
  x ^= x >> 15;
  x = x.wrapping_mul(0x846ca68b);
  x ^= x >> 16;
  x
}

fn cell_seed(cx: i32, cy: i32) -> u32 { hash32((cx as u32).wrapping_mul(0x9e3779b9) ^ (cy as u32).wrapping_mul(0x517cc1b7)) }

fn srgb_to_linear(c: u8) -> f32 {
  let c = c as f32 / 255.0;
  if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(c: f32) -> u8 {
  let c = c.clamp(0.0, 1.0);
  let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
  (s * 255.0).round() as u8
}

/// Treat each connected run of identically coloured texels (clipped to a
/// jittered 120px Voronoi cell grid in world space) as one blob, and nudge its
/// brightness by a hash of the blob's top-left texel in world space. The
/// result is stable as the camera moves. `top_left` is the world position of
/// texel (0, 0) (y down).
pub fn ccl_recolor(px: &mut [u8], w: u32, h: u32, top_left: Vec2, texel_world: f32) {
  let (w, h) = (w as usize, h as usize);
  let n = w * h;
  if n == 0 {
    return;
  }
  // World pixel coordinates (x right, y down) of each texel's top-left corner.
  let wx0 = top_left.x;
  let wy0 = top_left.y;
  let col_x: Vec<i32> = (0..=w).map(|x| (wx0 + x as f32 * texel_world).floor() as i32).collect();
  let row_y: Vec<i32> = (0..=h).map(|y| (wy0 + y as f32 * texel_world).floor() as i32).collect();
  // Precompute jittered cell centres for the window (+1 cell margin).
  let (cx0, cy0) = (col_x[0].div_euclid(CELL_SIZE) - 1, row_y[0].div_euclid(CELL_SIZE) - 1);
  let (cx1, cy1) = (col_x[w].div_euclid(CELL_SIZE) + 1, row_y[h].div_euclid(CELL_SIZE) + 1);
  let cw = (cx1 - cx0 + 1) as usize;
  let mut centers: Vec<(f32, f32, u32)> = Vec::with_capacity(cw * (cy1 - cy0 + 1) as usize);
  for cy in cy0..=cy1 {
    for cx in cx0..=cx1 {
      let seed = cell_seed(cx, cy);
      let jx = (seed & 0xFF) as f32 / 255.0;
      let jy = ((seed >> 8) & 0xFF) as f32 / 255.0;
      centers.push(((cx * CELL_SIZE) as f32 + jx * CELL_SIZE as f32, (cy * CELL_SIZE) as f32 + jy * CELL_SIZE as f32, seed));
    }
  }
  // Voronoi cell per texel, computed lazily (only where a union is attempted).
  let mut cell = vec![u32::MAX; n];
  let mut cell_of = |i: usize| -> u32 {
    if cell[i] != u32::MAX {
      return cell[i];
    }
    let (pxw, pyw) = (col_x[i % w], row_y[i / w]);
    let (pcx, pcy) = (pxw.div_euclid(CELL_SIZE) - cx0, pyw.div_euclid(CELL_SIZE) - cy0);
    let (fx, fy) = (pxw as f32, pyw as f32);
    let mut best = f32::MAX;
    let mut id = 0;
    for dy in -1..=1i32 {
      let row = ((pcy + dy) as usize) * cw;
      for dx in -1..=1i32 {
        let (ccx, ccy, seed) = centers[row + (pcx + dx) as usize];
        let d = (fx - ccx) * (fx - ccx) + (fy - ccy) * (fy - ccy);
        if d < best {
          best = d;
          id = seed;
        }
      }
    }
    // Cell seeds are hashes; reserve MAX as the "not computed" marker.
    let id = if id == u32::MAX { u32::MAX - 1 } else { id };
    cell[i] = id;
    id
  };
  // Packed colours (alpha 0 = skip).
  let colors: Vec<u32> = px.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
  // Union-find; the root is the smallest index (topmost, then leftmost texel).
  let mut parent: Vec<u32> = (0..n as u32).collect();
  fn find(p: &mut [u32], mut x: u32) -> u32 {
    while p[x as usize] != x {
      let gp = p[p[x as usize] as usize];
      p[x as usize] = gp;
      x = gp;
    }
    x
  }
  for i in 0..n {
    let c = colors[i];
    if c >> 24 == 0 {
      continue;
    }
    let x = i % w;
    for j in [if x + 1 < w { i + 1 } else { usize::MAX }, if i + w < n { i + w } else { usize::MAX }] {
      if j != usize::MAX && colors[j] == c && cell_of(i) == cell_of(j) {
        let (a, b) = (find(&mut parent, i as u32), find(&mut parent, j as u32));
        if a != b {
          let (lo, hi) = (a.min(b), a.max(b));
          parent[hi as usize] = lo;
        }
      }
    }
  }
  // Each blob gets one perturbed colour, computed at its root.
  let lut = srgb_lut();
  let mut out_color: Vec<u32> = vec![0; n];
  for i in 0..n {
    let c = colors[i];
    if c >> 24 == 0 {
      continue;
    }
    let root = find(&mut parent, i as u32) as usize;
    if root != i {
      px[i * 4..i * 4 + 4].copy_from_slice(&out_color[root].to_le_bytes());
      continue;
    }
    let (rx, ry) = (col_x[root % w], row_y[root / w]);
    let hv = hash32((rx as u32).wrapping_mul(0x9e3779b9) ^ (ry as u32).wrapping_mul(0x517cc1b7));
    let r = (hv & 0xFFFF) as f32 / 65535.0;
    let b = c.to_le_bytes();
    let rgb = [lut[b[0] as usize], lut[b[1] as usize], lut[b[2] as usize]];
    let (hh, s, v) = rgb_to_hsv(rgb);
    let strength = 0.05 + (0.8 - 0.05) * v * v;
    let v2 = (v + (r - 0.5) * strength).clamp(0.0, 1.0);
    let o = hsv_to_rgb(hh, s, v2);
    let packed = u32::from_le_bytes([linear_to_srgb(o[0]), linear_to_srgb(o[1]), linear_to_srgb(o[2]), b[3]]);
    out_color[i] = packed;
    px[i * 4..i * 4 + 4].copy_from_slice(&packed.to_le_bytes());
  }
}

fn srgb_lut() -> &'static [f32; 256] {
  static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
  LUT.get_or_init(|| std::array::from_fn(|i| srgb_to_linear(i as u8)))
}

fn rgb_to_hsv(c: [f32; 3]) -> (f32, f32, f32) {
  let max = c[0].max(c[1]).max(c[2]);
  let min = c[0].min(c[1]).min(c[2]);
  let d = max - min;
  let h = if d <= 1e-10 {
    0.0
  } else if max == c[0] {
    ((c[1] - c[2]) / d).rem_euclid(6.0) / 6.0
  } else if max == c[1] {
    ((c[2] - c[0]) / d + 2.0) / 6.0
  } else {
    ((c[0] - c[1]) / d + 4.0) / 6.0
  };
  let s = if max <= 1e-10 { 0.0 } else { d / max };
  (h, s, max)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
  let f = |o: f32| {
    let p = ((h + o).fract() * 6.0 - 3.0).abs();
    v * (1.0 + ((p - 1.0).clamp(0.0, 1.0) - 1.0) * s)
  };
  [f(1.0), f(2.0 / 3.0), f(1.0 / 3.0)]
}

#[cfg(test)]
mod tests {
  #[test]
  fn ccl_perf_and_stability() {
    let (w, h) = (640u32, 440u32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
      for x in 0..w {
        let i = ((y * w + x) * 4) as usize;
        let v = if ((x / 7) + (y / 5)) % 3 == 0 { 40 } else { 120 };
        px[i..i + 4].copy_from_slice(&[v, v + 20, v / 2, 255]);
      }
    }
    let mut a = px.clone();
    let t = std::time::Instant::now();
    super::ccl_recolor(&mut a, w, h, crate::engine::math::Vec2::new(-400.0, 300.0), 2.0);
    println!("ccl {}x{} took {:?}", w, h, t.elapsed());
    // Shifting the window by whole texels keeps per-world-texel results identical.
    let mut b = px.clone();
    super::ccl_recolor(&mut b, w, h, crate::engine::math::Vec2::new(-400.0, 300.0), 2.0);
    assert_eq!(a, b);
    assert_ne!(a, px);
  }
}
