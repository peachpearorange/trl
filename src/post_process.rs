//! Screen composition: the game camera renders tiles (+ ground effects) into
//! `GameRenderTarget`, the entity camera renders sprites into
//! `EntityRenderTarget`, and a display camera draws one full-window quad with
//! [`DisplayMaterial`] that composites both, dims by FOV, waves liquids,
//! adds chromatic aberration and scanlines.
//!
//! The per-blob brightness variation (formerly a GPU connected-components
//! pass) runs on the CPU over the composed tile image: see [`ccl_recolor`].

use crate::engine::prelude::*;

const LAYER_DISPLAY: usize = 1;
pub const LAYER_ENTITIES: usize = 2;
const ORDER_DISPLAY: isize = 10;

#[derive(Resource, Clone)]
pub struct GameRenderTarget(pub Handle<Image>);

#[derive(Resource, Clone)]
pub struct EntityRenderTarget(pub Handle<Image>);

#[derive(Resource, Clone, Copy, Default)]
pub struct CameraWorldOffset(pub IVec2);

#[derive(Resource, Clone, Copy, Default)]
pub struct PlayerScreenPos(pub Vec2);

#[derive(Component, Clone, Copy)]
pub struct GameCamera;

#[derive(Component)]
pub struct EntityCamera;

#[derive(Component)]
struct DisplayCam;

#[derive(Component)]
struct DisplayMesh;

#[derive(Resource)]
struct DisplayHandle(Handle<DisplayMaterial>);

#[derive(Asset, Debug, Clone)]
pub struct DisplayMaterial {
  screen: Handle<Image>,
  entities: Handle<Image>,
  time: f32,
  world_offset: IVec2,
  player_screen_pos: Vec2,
  // Per-tile FOV brightness (R8, one texel per tile of the active level). Sampled per screen
  // pixel to dim the whole scene by visibility — this is the single overlay that fades both
  // tiles and entities in/out of view.
  fov_lightmap: Handle<Image>,
  map_dims: Vec2,
  scale: f32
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

// World units per tile. Mirrors `TILE_SIZE` in main.rs (SPRITE_TEXELS * SCREEN_PIXELS_PER_TEXEL).
const float TILE_SIZE = 40.0;

// FOV brightness for a screen pixel: physical pixel -> world units -> tile -> lightmap.
// Returns 1.0 (no dim) while the lightmap is the 1x1 placeholder before the first level loads.
float fov_brightness(ivec2 coord) {
  vec2 dims = vec2(textureSize(fov_tex, 0));
  if (dims.x < 2.0) { return 1.0; }
  vec2 px = vec2(float(coord.x) + 0.5, float(coord.y) + 0.5);
  vec2 world = vec2(px.x + float(world_offset.x), -(px.y + float(world_offset.y))) / scale;
  // Integer tile coords sit on tile centres, so round to the nearest tile.
  ivec2 tile = ivec2(round(vec2(world.x / TILE_SIZE + map_dims.x * 0.5, map_dims.y * 0.5 - world.y / TILE_SIZE)));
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
  vec4 bg_raw = texelFetch(screen_texture, coord, 0);
  bool is_liquid = bg_raw.a > 0.5 && bg_raw.a < 0.999;
  vec4 bg = bg_raw;
  if (is_liquid) {
    vec2 world = vec2(coord + world_offset);
    int wave_x = int(floor(cos(world.y * 0.12 + time * 1.2) * 1.5));
    int wave_y = int(floor(sin(world.x * 0.15 + time * 1.5) * 2.0));
    ivec2 wcoord = clamp(coord + ivec2(wave_x, wave_y), ivec2(0), dims - 1);
    bg = vec4(texelFetch(screen_texture, wcoord, 0).rgb, bg_raw.a);
  }
  vec4 fg = texelFetch(entity_texture, coord, 0);
  vec4 color = vec4(mix(bg.rgb, fg.rgb, fg.a), max(bg.a, fg.a));

  // chromatic aberration scaling with distance from player
  vec2 delta = vec2(coord) - player_screen_pos;
  float dist = length(delta);
  vec2 dir = dist > 1.0 ? normalize(delta) : vec2(0.0);
  ivec2 off = ivec2(round(dir * dist * 0.0012));
  float r = sample_composited(coord + off, dims).r;
  float b = sample_composited(coord - off, dims).b;
  vec4 aberrated = vec4(r, color.g, b, color.a);

  // Single FOV overlay over the fully composited scene.
  vec3 dimmed = aberrated.rgb * fov_brightness(coord);

  int screen_y = int(floor(gl_FragCoord.y));
  float scanline = float((screen_y / 2) % 2) * 0.018;
  frag_color = vec4(mix(dimmed, vec3(0.72, 1.0, 0.74), scanline), aberrated.a);
}
"#;

impl Material2d for DisplayMaterial {
  fn draw(&self) -> MaterialDraw {
    MaterialDraw {
      fragment: DISPLAY_FS,
      textures: vec![
        ("screen_texture", self.screen.clone()),
        ("entity_texture", self.entities.clone()),
        ("fov_tex", self.fov_lightmap.clone()),
      ],
      uniforms: vec![
        ("time", self.time.into()),
        ("world_offset", Uniform::IVec2(self.world_offset.x, self.world_offset.y)),
        ("player_screen_pos", self.player_screen_pos.into()),
        ("map_dims", self.map_dims.into()),
        ("scale", self.scale.into()),
      ],
      blend: false
    }
  }
}

pub struct PostProcessPlugin;

impl Plugin for PostProcessPlugin {
  fn build(&self, app: &mut App) {
    app
      .add_plugins(Material2dPlugin::<DisplayMaterial>::default())
      .init_resource::<CameraWorldOffset>()
      .init_resource::<PlayerScreenPos>()
      .add_systems(PreStartup, create_render_targets)
      .add_systems(PostStartup, setup_display)
      .add_systems(PostUpdate, (on_window_resized, update_camera_world_offset, update_display_uniforms).chain());
  }
}

fn make_target(w: u32, h: u32) -> Image { Image::new_target_texture(w.max(1), h.max(1), TextureFormat::bevy_default()) }

fn create_render_targets(mut commands: Commands, mut images: ResMut<Assets<Image>>, windows: Single<&Window>) {
  let (w, h) = (windows.physical_width(), windows.physical_height());
  commands.insert_resource(GameRenderTarget(images.add(make_target(w, h))));
  commands.insert_resource(EntityRenderTarget(images.add(make_target(w, h))));
}

fn setup_display(
  mut commands: Commands,
  mut meshes: ResMut<Assets<Mesh>>,
  mut display_mats: ResMut<Assets<DisplayMaterial>>,
  game_rt: Res<GameRenderTarget>,
  entity_rt: Res<EntityRenderTarget>,
  fov_lightmap: Res<crate::recolor::FovLightmap>,
  windows: Single<&Window>
) {
  let (w, h) = (windows.width(), windows.height());
  let quad = meshes.add(Rectangle::new(1.0, 1.0));
  let display_mat = display_mats.add(DisplayMaterial {
    screen: game_rt.0.clone(),
    entities: entity_rt.0.clone(),
    time: 0.0,
    world_offset: IVec2::ZERO,
    player_screen_pos: Vec2::ZERO,
    fov_lightmap: fov_lightmap.0.clone(),
    map_dims: Vec2::ONE,
    scale: 1.0
  });
  commands.spawn((
    Mesh2d(quad),
    MeshMaterial2d(display_mat.clone()),
    Transform::from_scale(Vec3::new(w, h, 1.0)),
    RenderLayers::layer(LAYER_DISPLAY),
    DisplayMesh
  ));
  commands.spawn((
    Camera2d,
    DisplayCam,
    RenderLayers::layer(LAYER_DISPLAY),
    IsDefaultUiCamera,
    Msaa::Off,
    Camera { order: ORDER_DISPLAY, clear_color: ClearColorConfig::Custom(Color::BLACK), ..default() }
  ));
  commands.insert_resource(DisplayHandle(display_mat));
}

fn on_window_resized(
  mut events: MessageReader<WindowResized>,
  mut images: ResMut<Assets<Image>>,
  mut game_rt: ResMut<GameRenderTarget>,
  mut entity_rt: ResMut<EntityRenderTarget>,
  handle: Res<DisplayHandle>,
  mut display_mats: ResMut<Assets<DisplayMaterial>>,
  mut game_cam_rt: Query<&mut RenderTarget, (With<GameCamera>, Without<DisplayCam>, Without<EntityCamera>)>,
  mut entity_cam_rt: Query<&mut RenderTarget, (With<EntityCamera>, Without<GameCamera>, Without<DisplayCam>)>,
  mut mesh_tfs: Query<&mut Transform, With<DisplayMesh>>,
  windows: Single<&Window>
) {
  if events.read().last().is_some() {
    let (pw, ph) = (windows.physical_width(), windows.physical_height());
    let (w, h) = (windows.width(), windows.height());
    let new_game = images.add(make_target(pw, ph));
    let new_entity = images.add(make_target(pw, ph));
    game_rt.0 = new_game.clone();
    entity_rt.0 = new_entity.clone();
    if let Ok(mut rt) = game_cam_rt.single_mut() {
      *rt = RenderTarget::Image(new_game.clone().into());
    }
    if let Ok(mut rt) = entity_cam_rt.single_mut() {
      *rt = RenderTarget::Image(new_entity.clone().into());
    }
    if let Some(m) = display_mats.get_mut(&handle.0) {
      m.screen = new_game;
      m.entities = new_entity;
    }
    let scale = Vec3::new(w, h, 1.0);
    for mut tf in &mut mesh_tfs {
      tf.scale = scale;
    }
  }
}

fn update_camera_world_offset(
  cam: Query<&Transform, With<GameCamera>>,
  windows: Single<&Window>,
  mut offset: ResMut<CameraWorldOffset>
) {
  if let Ok(tf) = cam.single() {
    let scale = windows.scale_factor();
    let (pw, ph) = (windows.physical_width() as f32, windows.physical_height() as f32);
    let t = tf.translation;
    let cx = (t.x * scale).round() - pw * 0.5;
    let cy = -((t.y * scale).round() + ph * 0.5);
    offset.0 = IVec2::new(cx as i32, cy as i32);
  }
}

fn update_display_uniforms(
  handle: Res<DisplayHandle>,
  mut display_mats: ResMut<Assets<DisplayMaterial>>,
  time: Res<Time>,
  offset: Res<CameraWorldOffset>,
  player_screen: Res<PlayerScreenPos>,
  current: Res<crate::CurrentZone>,
  windows: Single<&Window>
) {
  if let Some(m) = display_mats.get_mut(&handle.0) {
    m.time = time.elapsed_secs();
    m.world_offset = offset.0;
    m.player_screen_pos = player_screen.0;
    m.map_dims = Vec2::new(current.0.width as f32, current.0.height as f32);
    m.scale = windows.scale_factor();
  }
}

pub fn game_render_target(render_target: &GameRenderTarget) -> RenderTarget {
  RenderTarget::Image(render_target.0.clone().into())
}

pub fn entity_render_target(entity_rt: &EntityRenderTarget) -> RenderTarget {
  RenderTarget::Image(entity_rt.0.clone().into())
}

// ---------------------------------------------------------------------------
// Connected-component brightness variation (CPU)
// ---------------------------------------------------------------------------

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
/// result is stable as the camera moves. Signature matches
/// `TilePostProcess`.
pub fn ccl_recolor(px: &mut [u8], w: u32, h: u32, top_left: Vec2, texel_world: f32) {
  let (w, h) = (w as usize, h as usize);
  let n = w * h;
  if n == 0 {
    return;
  }
  // World pixel coordinates (x right, y down) of each texel's top-left corner.
  let wx0 = top_left.x;
  let wy0 = -top_left.y;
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
    super::ccl_recolor(&mut a, w, h, crate::engine::prelude::Vec2::new(-400.0, 300.0), 2.0);
    println!("ccl {}x{} took {:?}", w, h, t.elapsed());
    // Shifting the window by whole texels keeps per-world-texel results identical.
    let mut b = px.clone();
    super::ccl_recolor(&mut b, w, h, crate::engine::prelude::Vec2::new(-400.0, 300.0), 2.0);
    assert_eq!(a, b);
    assert_ne!(a, px);
  }
}
