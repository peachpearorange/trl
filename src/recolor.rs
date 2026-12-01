use crate::{engine::prelude::*,
            shadow::ShadowMaterial,
            sprites::{CharGlyphCache, PaletteImageCache}};

/// Two-tone sprite: black→`primary`, white→`secondary` by luminance.
#[derive(Asset, Debug, Clone)]
pub struct RecolorMaterial {
  pub texture: Handle<Image>,
  pub primary: LinearRgba,
  pub secondary: LinearRgba
}

// FOV dimming is applied once over the whole composited scene in the display shader,
// so sprites just recolor black->primary / white->secondary by luminance here.
const RECOLOR_FS: &str = r#"
uniform sampler2D sprite_tex;
uniform vec4 primary;
uniform vec4 secondary;
void main() {
  vec4 s = texture(sprite_tex, v_uv);
  if (s.a < 0.01) { discard; }
  float lum = dot(s.rgb, vec3(0.299, 0.587, 0.114));
  frag_color = vec4(mix(primary.rgb, secondary.rgb, lum), s.a);
}
"#;

impl Material2d for RecolorMaterial {
  fn draw(&self) -> MaterialDraw {
    MaterialDraw {
      fragment: RECOLOR_FS,
      textures: vec![("sprite_tex", self.texture.clone())],
      uniforms: vec![("primary", self.primary.into()), ("secondary", self.secondary.into())],
      blend: false
    }
  }
}

#[derive(Resource)]
pub struct RecolorQuad(pub Handle<Mesh>);

/// Shared FOV brightness texture (R8Unorm, one texel per tile of the active level).
/// `update_fov_visuals` rewrites its pixels each frame; the display composite shader
/// samples it once to dim the whole scene by FOV, so neither sprites nor
/// tiles need to bake brightness into themselves.
#[derive(Resource)]
pub struct FovLightmap(pub Handle<Image>);

impl FromWorld for FovLightmap {
  fn from_world(world: &mut World) -> Self {
    let images = world.resource_mut::<Assets<Image>>();
    FovLightmap(images.add(fov_image(1, 1)))
  }
}

/// A zeroed `width`x`height` R8Unorm brightness image with nearest sampling.
pub fn fov_image(width: usize, height: usize) -> Image {
  let mut img = Image::new(
    Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 },
    TextureDimension::D2,
    vec![0u8; width * height],
    TextureFormat::R8Unorm,
    RenderAssetUsages::default()
  );
  img.sampler = ImageSampler::nearest();
  img
}

#[derive(SystemParam)]
pub struct SpriteRes<'w> {
  pub palette_cache: ResMut<'w, PaletteImageCache>,
  pub char_cache: ResMut<'w, CharGlyphCache>,
  pub images: ResMut<'w, Assets<Image>>,
  pub recolor_materials: ResMut<'w, Assets<RecolorMaterial>>,
  pub shadow_materials: ResMut<'w, Assets<ShadowMaterial>>,
  pub recolor_quad: Res<'w, RecolorQuad>
}

impl SpriteRes<'_> {
  pub fn add_recolor(
    &mut self,
    texture: Handle<Image>,
    primary: LinearRgba,
    secondary: LinearRgba
  ) -> Handle<RecolorMaterial> {
    self.recolor_materials.add(RecolorMaterial { texture, primary, secondary })
  }
}

impl RecolorMaterial {
  pub fn set_colors(&mut self, primary: LinearRgba, secondary: LinearRgba) {
    self.primary = primary;
    self.secondary = secondary;
  }
}

pub struct RecolorPlugin;

impl Plugin for RecolorPlugin {
  fn build(&self, app: &mut App) {
    app.add_plugins(Material2dPlugin::<RecolorMaterial>::default());
    app.init_resource::<FovLightmap>().init_resource::<CharGlyphCache>();
    let quad = app.world.resource_mut::<Assets<Mesh>>().add(Rectangle::new(1.0, 1.0));
    app.insert_resource(RecolorQuad(quad));
  }
}
