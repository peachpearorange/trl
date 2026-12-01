use crate::engine::prelude::*;

#[derive(Asset, Debug, Clone)]
pub struct ShadowMaterial {
  pub texture: Handle<Image>,
  /// x = inflate (quad-uv to sprite-uv scale), y = radius in sprite pixels,
  /// z = max shadow alpha, w = unused.
  pub params: Vec4
}

// Draws a soft, dark halo around the sprite's silhouette. Works by finding the
// distance from the current fragment to the nearest "on" sprite texel and
// mapping that distance through a linear falloff. Because the fragment
// position is continuous while the texel grid is integer, the distance varies
// smoothly across screen pixels — no 2-pixel banding from quantisation.
//
// The quad this renders on is inflated relative to the sprite quad (see
// ShadowMaterial), so `params.x` (inflate) maps the inflated uv back into
// sprite-space [0,1] where the sprite texture lives.
const SHADOW_FS: &str = r#"
uniform sampler2D sprite_tex;
uniform vec4 params;
float sample_a(vec2 uv) {
  if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) { return 0.0; }
  return textureLod(sprite_tex, uv, 0.0).a;
}
void main() {
  float inflate = params.x;
  float radius_px = params.y;
  float max_alpha = params.z;
  vec2 local = (v_uv - vec2(0.5)) * inflate + vec2(0.5);
  vec2 dims = vec2(textureSize(sprite_tex, 0));
  float center_a = sample_a(local);
  vec2 frag_px = local * dims;
  vec2 home_center = floor(frag_px) + vec2(0.5);
  float min_d = 1e6;
  for (int dy = -3; dy <= 3; dy++) {
    for (int dx = -3; dx <= 3; dx++) {
      vec2 cand_center = home_center + vec2(float(dx), float(dy));
      float a = sample_a(cand_center / dims);
      if (a > 0.5) {
        min_d = min(min_d, length(frag_px - cand_center));
      }
    }
  }
  // Linear ramp: 1 right against the silhouette, 0 radius_px pixels past the edge.
  float cover = clamp(1.0 - max(min_d - 1.0, 0.0) / radius_px, 0.0, 1.0);
  // Suppress shadow inside the sprite.
  float outside = 1.0 - step(0.5, center_a);
  float shadow_a = cover * outside * max_alpha;
  if (shadow_a < 0.01) { discard; }
  frag_color = vec4(0.0, 0.0, 0.0, shadow_a);
}
"#;

impl Material2d for ShadowMaterial {
  fn draw(&self) -> MaterialDraw {
    MaterialDraw {
      fragment: SHADOW_FS,
      textures: vec![("sprite_tex", self.texture.clone())],
      uniforms: vec![("params", self.params.into())],
      blend: true
    }
  }
}

/// Marker on the shadow child entity so it can be located and removed when a
/// glyph's visuals get rebuilt (e.g. doors swapping textures on open/close).
#[derive(Component)]
pub struct ShadowChild;

/// Quad inflation factor: the shadow quad is this much bigger than the sprite
/// quad, so the shader has room to draw the halo around the silhouette.
pub const SHADOW_INFLATE: f32 = 1.35;
/// Halo radius in sprite-texture pixels.
pub const SHADOW_RADIUS_PX: f32 = 1.5;
/// Peak shadow alpha at the silhouette edge.
pub const SHADOW_ALPHA: f32 = 0.75;

impl ShadowMaterial {
  pub fn new(texture: Handle<Image>) -> Self {
    Self { texture, params: Vec4::new(SHADOW_INFLATE, SHADOW_RADIUS_PX, SHADOW_ALPHA, 0.0) }
  }
}

pub struct ShadowPlugin;

impl Plugin for ShadowPlugin {
  fn build(&self, app: &mut App) { app.add_plugins(Material2dPlugin::<ShadowMaterial>::default()); }
}

/// Spawns a shadow as a child of `parent`. `parent_scale` is the world-space
/// scale already applied to the parent's transform (`TILE_SIZE` for Mesh2d
/// glyphs, or `1.0` for Sprite-based glyphs where size lives on the Sprite
/// itself). The child's local scale fills in whatever the parent doesn't, so
/// the shadow lands at `TILE_SIZE * SHADOW_INFLATE` either way. A small
/// negative local-z drops the shadow just behind the sprite.
#[allow(clippy::too_many_arguments)]
pub fn spawn_shadow_child(
  commands: &mut Commands,
  parent: Entity,
  texture: Handle<Image>,
  mesh: Handle<Mesh>,
  shadow_materials: &mut Assets<ShadowMaterial>,
  render_layer: usize,
  tile_size: f32,
  parent_scale: f32
) {
  let mat = shadow_materials.add(ShadowMaterial::new(texture));
  let local_scale = (tile_size / parent_scale) * SHADOW_INFLATE;
  let local_z = -0.5 / parent_scale;
  commands.entity(parent).with_child((
    Mesh2d(mesh),
    MeshMaterial2d(mat),
    Transform::from_xyz(0.0, 0.0, local_z).with_scale(Vec3::splat(local_scale)),
    RenderLayers::layer(render_layer),
    ShadowChild
  ));
}
