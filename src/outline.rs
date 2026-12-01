use crate::engine::prelude::*;

#[derive(Component)]
pub struct InteractOutline;

#[derive(Asset, Debug, Clone)]
pub struct OutlineMaterial {
  pub texture: Handle<Image>,
  pub color: LinearRgba
}

const OUTLINE_FS: &str = r#"
uniform sampler2D sprite_tex;
uniform vec4 outline_color;
float safe_alpha(ivec2 px, ivec2 dims) {
  if (px.x < 0 || px.y < 0 || px.x >= dims.x || px.y >= dims.y) { return 0.0; }
  return texelFetch(sprite_tex, px, 0).a;
}
void main() {
  ivec2 dims = textureSize(sprite_tex, 0);
  int pad = 1;
  vec2 padded = vec2(dims + ivec2(pad * 2));
  ivec2 texel = ivec2(floor(v_uv * padded)) - ivec2(pad);
  if (safe_alpha(texel, dims) > 0.1) { discard; }
  float max_a = 0.0;
  max_a = max(max_a, safe_alpha(texel + ivec2(-1, 0), dims));
  max_a = max(max_a, safe_alpha(texel + ivec2(1, 0), dims));
  max_a = max(max_a, safe_alpha(texel + ivec2(0, -1), dims));
  max_a = max(max_a, safe_alpha(texel + ivec2(0, 1), dims));
  if (max_a > 0.1) { frag_color = outline_color; return; }
  discard;
}
"#;

impl Material2d for OutlineMaterial {
  fn draw(&self) -> MaterialDraw {
    MaterialDraw {
      fragment: OUTLINE_FS,
      textures: vec![("sprite_tex", self.texture.clone())],
      uniforms: vec![("outline_color", self.color.into())],
      blend: false
    }
  }
}

const MAX_OUTLINES: usize = 16;

#[derive(Resource)]
pub struct OutlinePool {
  pub quad: Handle<Mesh>,
  pub entities: Vec<Entity>
}

pub struct OutlinePlugin;

impl Plugin for OutlinePlugin {
  fn build(&self, app: &mut App) {
    app.add_plugins(Material2dPlugin::<OutlineMaterial>::default()).add_systems(Startup, spawn_outline_pool);
  }
}

fn spawn_outline_pool(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>) {
  let quad = meshes.add(Rectangle::new(1.0, 1.0));
  let pad_texels = 1.0;
  let padded = crate::TILE_SIZE + pad_texels * crate::SCREEN_PIXELS_PER_TEXEL * 2.0;
  let entities: Vec<Entity> = (0..MAX_OUTLINES)
    .map(|_| {
      commands
        .spawn((
          InteractOutline,
          Mesh2d(quad.clone()),
          Transform::from_translation(Vec3::ZERO).with_scale(Vec3::new(padded, padded, 1.0)),
          Visibility::Hidden,
          RenderLayers::layer(crate::post_process::LAYER_ENTITIES)
        ))
        .id()
    })
    .collect();
  commands.insert_resource(OutlinePool { quad, entities });
}
