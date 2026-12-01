//! Line geometry for ranged attacks (DDA cells, Bresenham, line of sight) and
//! the line sprites the aim overlay draws along a path.

use std::f32::consts::{FRAC_PI_2, PI};

const LINE_NS: &str = "textures/space_qud/lines N S.png";
const LINE_N_NE: &str = "textures/space_qud/lines N NE.png";
const LINE_N_SE: &str = "textures/space_qud/lines N SE.png";
const LINE_CORNER: &str = "textures/space_qud/lines N E.png";
const LINE_DIAG_NW: &str = "textures/space_qud/lines NW SE.png";
const LINE_DIAG_NE: &str = "textures/space_qud/lines NE SW.png";
const LINE_HALF_N: &str = "textures/space_qud/lines N.png";
const LINE_HALF_NE: &str = "textures/space_qud/lines NE.png";

// ---------------------------------------------------------------------------
// Path math
// ---------------------------------------------------------------------------

/// Enumerate every grid cell a line from (x0,y0) to (x1,y1) passes through,
/// using the Amanatides & Woo DDA algorithm. Both endpoint cells are included.
/// Coordinates are in continuous tile-space: center of cell (i,j) is (i+0.5, j+0.5).
pub fn dda_cells(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<(i32, i32)> {
  let mut cells = Vec::new();
  let mut cx = x0.floor() as i32;
  let mut cy = y0.floor() as i32;
  let end_cx = x1.floor() as i32;
  let end_cy = y1.floor() as i32;
  cells.push((cx, cy));
  if cx != end_cx || cy != end_cy {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let step_x = dx.signum() as i32;
    let step_y = dy.signum() as i32;
    let t_delta_x = if dx.abs() < 1e-9 { f32::INFINITY } else { 1.0 / dx.abs() };
    let t_delta_y = if dy.abs() < 1e-9 { f32::INFINITY } else { 1.0 / dy.abs() };
    let mut t_max_x = if dx > 1e-9 {
      ((cx + 1) as f32 - x0) / dx
    } else if dx < -1e-9 {
      (cx as f32 - x0) / dx
    } else {
      f32::INFINITY
    };
    let mut t_max_y = if dy > 1e-9 {
      ((cy + 1) as f32 - y0) / dy
    } else if dy < -1e-9 {
      (cy as f32 - y0) / dy
    } else {
      f32::INFINITY
    };

    loop {
      if t_max_x < t_max_y {
        cx += step_x;
        t_max_x += t_delta_x;
      } else {
        cy += step_y;
        t_max_y += t_delta_y;
      }
      cells.push((cx, cy));
      if cx == end_cx && cy == end_cy {
        break;
      }
    }
  }
  cells
}

/// Find a point on tile (tx, ty) that has a clear Euclidean line-of-sight from (px, py)
/// (continuous tile-space coordinates). Tries center, corners, and edge midpoints in that order.
/// All cells between start and end (exclusive of the player cell, the target tile is allowed)
/// must be walkable. Returns `None` if no point on the tile is visible.
pub fn euclidean_los_point(
  px: f32,
  py: f32,
  tx: i32,
  ty: i32,
  level: &crate::level::Level
) -> Option<(f32, f32)> {
  let candidates = [
    (tx as f32 + 0.5, ty as f32 + 0.5), // center first
    (tx as f32 + 0.1, ty as f32 + 0.1),
    (tx as f32 + 0.9, ty as f32 + 0.1),
    (tx as f32 + 0.1, ty as f32 + 0.9),
    (tx as f32 + 0.9, ty as f32 + 0.9),
    (tx as f32 + 0.5, ty as f32 + 0.1),
    (tx as f32 + 0.5, ty as f32 + 0.9),
    (tx as f32 + 0.1, ty as f32 + 0.5),
    (tx as f32 + 0.9, ty as f32 + 0.5)
  ];
  candidates.into_iter().find(|&(cx, cy)| {
    dda_cells(px, py, cx, cy)
      .into_iter()
      .skip(1) // skip player's cell
      .all(|(gx, gy)| (gx, gy) == (tx, ty) || level.walkable(gx, gy))
  })
}

/// All grid tiles on the Bresenham line from (x0,y0) to (x1,y1), inclusive of both ends.
pub fn bresenham_path(x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<(i32, i32)> {
  let mut tiles = vec![(x0, y0)];
  if x0 != x1 || y0 != y1 {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let mut x = x0;
    let mut y = y0;
    loop {
      if x == x1 && y == y1 {
        break;
      }
      let e2 = 2 * err;
      if e2 >= dy {
        err += dy;
        x += sx;
      }
      if e2 <= dx {
        err += dx;
        y += sy;
      }
      tiles.push((x, y));
    }
  }
  tiles
}

/// Trace from (from_x, from_y) toward (to_x, to_y) and return the last walkable tile
/// before any wall. Returns `(from_x, from_y)` if the first step is already blocked.
pub fn ray_cast_target(
  from_x: i32,
  from_y: i32,
  to_x: i32,
  to_y: i32,
  level: &crate::level::Level
) -> (i32, i32) {
  bresenham_path(from_x, from_y, to_x, to_y)
    .into_iter()
    .skip(1)
    .take_while(|&(x, y)| level.walkable(x, y))
    .last()
    .unwrap_or((from_x, from_y))
}

// ---------------------------------------------------------------------------
// Sprite selection
// ---------------------------------------------------------------------------
//
// Grid directions (y increases downward):
//   N=(0,-1)  NE=(1,-1)  E=(1,0)  SE=(1,1)
//   S=(0,1)   SW=(-1,1)  W=(-1,0) NW=(-1,-1)
//
// Each path tile has two "arms" pointing toward its neighbors:
//   back_arm  = prev - current  (toward previous tile)
//   fwd_arm   = next - current  (toward next tile)
//
// Sprite images (20×20 black-on-transparent, palette-baked to yellow):
//   LINE_NS      |   arms N + S
//   LINE_CORNER  └   arms N + E
//   LINE_N_NE    ╲   arms N + NE  (45° bend, cardinal → adjacent diagonal)
//   LINE_N_SE    ⟋   arms N + SE  (135° bend, cardinal → far diagonal)
//   LINE_DIAG_NW ╲   pure NW–SE diagonal
//   LINE_DIAG_NE ╱   pure NE–SW diagonal
//
// Sprite rotation (radians) is counter-clockwise on screen.
//   90° CCW maps: E→N, N→W, W→S, S→E, NE→NW, NW→SW, SW→SE, SE→NE
// Sprite flip_x mirrors the texture horizontally before the transform rotation.

/// Returns (sprite_path, rotation_radians, flip_x) for a path segment
/// connecting two arm directions.
///
/// `arm_a` and `arm_b` are grid-space direction vectors pointing from this
/// tile toward each neighbor (previous and next).
pub fn connection_sprite(arm_a: (i32, i32), arm_b: (i32, i32)) -> (&'static str, f32, bool) {
  // Normalize to canonical order so (arm_a, arm_b) and (arm_b, arm_a) hit same branch.
  let (a, b) = if arm_a <= arm_b { (arm_a, arm_b) } else { (arm_b, arm_a) };
  // Tuple order: (-1,-1)<(-1,0)<(-1,1)<(0,-1)<(0,1)<(1,-1)<(1,0)<(1,1)
  //              NW      W      SW     N      S     NE     E     SE
  match (a, b) {
    // --- Straight cardinal ---
    ((0, -1), (0, 1)) => (LINE_NS, 0.0, false), // {N,S}
    ((-1, 0), (1, 0)) => (LINE_NS, FRAC_PI_2, false), // {W,E}

    // --- Straight diagonal ---
    ((-1, -1), (1, 1)) => (LINE_DIAG_NW, 0.0, false), // {NW,SE}
    ((-1, 1), (1, -1)) => (LINE_DIAG_NE, 0.0, false), // {NE,SW}

    // --- 45° bends (N-NE family) ---
    ((0, -1), (1, -1)) => (LINE_N_NE, 0.0, false), // {N,NE}
    ((-1, -1), (0, -1)) => (LINE_N_NE, 0.0, true), // {NW,N} flip
    ((-1, -1), (-1, 0)) => (LINE_N_NE, FRAC_PI_2, false), // {NW,W}
    ((-1, 0), (-1, 1)) => (LINE_N_NE, FRAC_PI_2, true), // {W,SW} flip
    ((-1, 1), (0, 1)) => (LINE_N_NE, PI, false),   // {SW,S}
    ((0, 1), (1, 1)) => (LINE_N_NE, PI, true),     // {S,SE} flip
    ((1, 0), (1, 1)) => (LINE_N_NE, -FRAC_PI_2, false), // {E,SE}
    ((1, -1), (1, 0)) => (LINE_N_NE, -FRAC_PI_2, true), // {NE,E} flip

    // --- 135° bends (N-SE family) ---
    ((0, -1), (1, 1)) => (LINE_N_SE, 0.0, false), // {N,SE}
    ((-1, 1), (0, -1)) => (LINE_N_SE, 0.0, true), // {N,SW} flip
    ((-1, 0), (1, -1)) => (LINE_N_SE, FRAC_PI_2, false), // {W,NE}
    ((-1, 0), (1, 1)) => (LINE_N_SE, FRAC_PI_2, true), // {W,SE} flip
    ((-1, -1), (0, 1)) => (LINE_N_SE, PI, false), // {NW,S}
    ((0, 1), (1, -1)) => (LINE_N_SE, PI, true),   // {S,NE} flip
    ((-1, 1), (1, 0)) => (LINE_N_SE, -FRAC_PI_2, false), // {SW,E}
    ((-1, -1), (1, 0)) => (LINE_N_SE, -FRAC_PI_2, true), // {NW,E} flip

    // Fallback (shouldn't happen in Bresenham paths)
    _ => (LINE_NS, 0.0, false)
  }
}

/// Returns (sprite_path, rotation, flip_x) for a single-arm endpoint or start tile.
/// Cardinal arms use `lines N` rotated; diagonal arms use `lines NE` rotated/flipped.
pub fn half_sprite(arm_dir: (i32, i32)) -> (&'static str, f32, bool) {
  match arm_dir {
    (0, -1) => (LINE_HALF_N, 0.0, false),       // N
    (1, 0) => (LINE_HALF_N, -FRAC_PI_2, false), // E
    (0, 1) => (LINE_HALF_N, PI, false),         // S
    (-1, 0) => (LINE_HALF_N, FRAC_PI_2, false), // W
    (1, -1) => (LINE_HALF_NE, 0.0, false),      // NE
    (-1, -1) => (LINE_HALF_NE, 0.0, true),      // NW (flip)
    (1, 1) => (LINE_HALF_NE, PI, true),         // SE (flip + 180°)
    (-1, 1) => (LINE_HALF_NE, PI, false),       // SW (180°)
    _ => (LINE_HALF_N, 0.0, false)
  }
}

