//! OpenGL ES 3 / WebGL2 backend (via `glow`).
//!
//! Every camera renders into an sRGB offscreen texture stored top-row-first
//! (projection is y-flipped), so `gl_FragCoord.y` counts down from the top and
//! all textures share one orientation. The window camera's target is a
//! screen-sized texture that is blitted (and sRGB-encoded) to the default
//! framebuffer at the end, after the UI.

use {super::{DrawItem, DrawKind, RenderLayers, RenderTarget, Uniform,
             text::GlyphAtlas,
             tilemap::TilemapComposer},
     crate::engine::{assets::{Assets, Image, TextureFormat},
                     ecs::{Entity, World},
                     math::{Color, Mat4, Vec2, Vec3},
                     render::{Camera, ClearColor, ClearColorConfig},
                     transform::GlobalTransform,
                     ui::{UiOutput, UiPrim},
                     window::Window},
     glow::HasContext,
     std::collections::HashMap};

/// Inputs available to material fragment shaders.
pub const FRAGMENT_PRELUDE: &str = "in vec2 v_uv;\nout vec4 frag_color;\nuniform vec2 u_target_size;\n";

const BATCH_VS: &str = r#"
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_uv;
layout(location = 2) in vec4 a_color;
layout(location = 3) in vec4 a_extra;
uniform mat4 u_proj;
out vec2 v_uv;
out vec4 v_color;
out vec4 v_extra;
void main() {
  v_uv = a_uv;
  v_color = a_color;
  v_extra = a_extra;
  gl_Position = u_proj * vec4(a_pos, 0.0, 1.0);
}
"#;

const SPRITE_FS: &str = r#"
in vec2 v_uv; in vec4 v_color; in vec4 v_extra;
out vec4 frag_color;
uniform sampler2D u_tex;
void main() { frag_color = texture(u_tex, v_uv) * v_color; }
"#;

const TEXT_FS: &str = r#"
in vec2 v_uv; in vec4 v_color; in vec4 v_extra;
out vec4 frag_color;
uniform sampler2D u_tex;
void main() { frag_color = vec4(v_color.rgb, v_color.a * texture(u_tex, v_uv).r); }
"#;

/// Rounded rectangle: v_uv = pixel offset from centre, v_extra = (half_w, half_h, radius, _).
const ROUND_RECT_FS: &str = r#"
in vec2 v_uv; in vec4 v_color; in vec4 v_extra;
out vec4 frag_color;
void main() {
  float r = min(v_extra.z, min(v_extra.x, v_extra.y));
  vec2 q = abs(v_uv) - (v_extra.xy - vec2(r));
  float d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
  float a = clamp(0.5 - d, 0.0, 1.0);
  frag_color = vec4(v_color.rgb, v_color.a * a);
}
"#;

const MATERIAL_VS: &str = r#"
layout(location = 0) in vec2 a_pos;
uniform mat4 u_mvp;
out vec2 v_uv;
void main() {
  v_uv = vec2(a_pos.x + 0.5, 0.5 - a_pos.y);
  gl_Position = u_mvp * vec4(a_pos, 0.0, 1.0);
}
"#;

const BLIT_VS: &str = r#"
layout(location = 0) in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = vec2(a_pos.x + 0.5, 0.5 - a_pos.y);
  gl_Position = vec4(a_pos * 2.0, 0.0, 1.0);
}
"#;

const BLIT_FS: &str = r#"
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_tex;
vec3 encode(vec3 c) {
  c = clamp(c, 0.0, 1.0);
  return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), c));
}
void main() {
  vec4 c = texture(u_tex, v_uv);
  frag_color = vec4(encode(c.rgb), 1.0);
}
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchProg {
  Sprite,
  Text,
  RoundRect
}

struct Program {
  prog: glow::Program,
  locs: HashMap<String, Option<glow::UniformLocation>>
}

struct GpuTexture {
  tex: glow::Texture,
  fbo: Option<glow::Framebuffer>,
  version: u64,
  w: u32,
  h: u32,
  format: TextureFormat
}

pub struct GlBackend {
  gl: glow::Context,
  webgl: bool,
  quad_vao: glow::VertexArray,
  batch_vao: glow::VertexArray,
  batch_vbo: glow::Buffer,
  sprite: Program,
  text: Program,
  round: Program,
  blit: Program,
  materials: HashMap<usize, Program>,
  textures: HashMap<u32, GpuTexture>,
  white: glow::Texture,
  atlas: GlyphAtlas,
  atlas_tex: glow::Texture,
  screen: Option<GpuTexture>,
  composer: TilemapComposer,
  tilemap_tex: HashMap<Entity, GpuTexture>,
  // batch state
  verts: Vec<f32>,
  batch_prog: BatchProg,
  batch_tex: Option<glow::Texture>,
  proj: Mat4,
  scale: f32
}

fn f32_bytes(v: &[f32]) -> &[u8] { unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) } }

impl GlBackend {
  pub fn new(gl: glow::Context, webgl: bool) -> Self {
    unsafe {
      let quad: [f32; 12] = [-0.5, -0.5, 0.5, -0.5, 0.5, 0.5, -0.5, -0.5, 0.5, 0.5, -0.5, 0.5];
      let quad_vao = gl.create_vertex_array().unwrap();
      gl.bind_vertex_array(Some(quad_vao));
      let quad_vbo = gl.create_buffer().unwrap();
      gl.bind_buffer(glow::ARRAY_BUFFER, Some(quad_vbo));
      gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, f32_bytes(&quad), glow::STATIC_DRAW);
      gl.enable_vertex_attrib_array(0);
      gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);

      let batch_vao = gl.create_vertex_array().unwrap();
      gl.bind_vertex_array(Some(batch_vao));
      let batch_vbo = gl.create_buffer().unwrap();
      gl.bind_buffer(glow::ARRAY_BUFFER, Some(batch_vbo));
      let stride = 12 * 4;
      gl.enable_vertex_attrib_array(0);
      gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, stride, 0);
      gl.enable_vertex_attrib_array(1);
      gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, 8);
      gl.enable_vertex_attrib_array(2);
      gl.vertex_attrib_pointer_f32(2, 4, glow::FLOAT, false, stride, 16);
      gl.enable_vertex_attrib_array(3);
      gl.vertex_attrib_pointer_f32(3, 4, glow::FLOAT, false, stride, 32);
      gl.bind_vertex_array(None);

      let mk = |vs: &str, fs: &str| compile(&gl, webgl, vs, fs).unwrap_or_else(|e| panic!("shader error: {e}"));
      let sprite = mk(BATCH_VS, SPRITE_FS);
      let text = mk(BATCH_VS, TEXT_FS);
      let round = mk(BATCH_VS, ROUND_RECT_FS);
      let blit = mk(BLIT_VS, BLIT_FS);

      let white = gl.create_texture().unwrap();
      gl.bind_texture(glow::TEXTURE_2D, Some(white));
      gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        1,
        1,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        glow::PixelUnpackData::Slice(Some(&[255, 255, 255, 255]))
      );
      set_nearest(&gl);
      let atlas_tex = gl.create_texture().unwrap();
      GlBackend {
        gl,
        webgl,
        quad_vao,
        batch_vao,
        batch_vbo,
        sprite,
        text,
        round,
        blit,
        materials: HashMap::new(),
        textures: HashMap::new(),
        white,
        atlas: GlyphAtlas::default(),
        atlas_tex,
        screen: None,
        composer: TilemapComposer::default(),
        tilemap_tex: HashMap::new(),
        verts: Vec::new(),
        batch_prog: BatchProg::Sprite,
        batch_tex: None,
        proj: Mat4::IDENTITY,
        scale: 1.0
      }
    }
  }

  fn srgb_targets(&self, on: bool) {
    if !self.webgl {
      unsafe {
        if on {
          self.gl.enable(glow::FRAMEBUFFER_SRGB);
        } else {
          self.gl.disable(glow::FRAMEBUFFER_SRGB);
        }
      }
    }
  }

  // ------------------------------------------------------------------ textures

  fn sync_images(&mut self, world: &World) {
    let images = world.resource::<Assets<Image>>();
    let gl = &self.gl;
    // Drop GPU textures whose asset is gone.
    let alive: std::collections::HashSet<u32> = images.ids().collect();
    self.textures.retain(|id, t| {
      let keep = alive.contains(id);
      if !keep {
        unsafe {
          gl.delete_texture(t.tex);
          if let Some(f) = t.fbo {
            gl.delete_framebuffer(f);
          }
        }
      }
      keep
    });
    for id in alive {
      let Some(img) = images.get_raw(id) else { continue };
      let version = images.version_of(id).unwrap_or(0);
      let (w, h) = (img.width().max(1), img.height().max(1));
      let layers = img.texture_descriptor.size.depth_or_array_layers.max(1);
      let h_total = if img.data.as_ref().is_some_and(|d| d.len() as u32 >= w * h * layers * img.texture_descriptor.format.bytes_per_pixel() as u32) && layers > 1 { h * layers } else { h };
      let needs = match self.textures.get(&id) {
        Some(t) => t.version != version,
        None => true
      };
      if !needs {
        continue;
      }
      if img.is_render_target {
        if let Some(t) = self.textures.get_mut(&id)
          && t.w == w
          && t.h == h
          && t.format == img.texture_descriptor.format
        {
          t.version = version;
          continue;
        }
        if let Some(old) = self.textures.remove(&id) {
          unsafe {
            gl.delete_texture(old.tex);
            if let Some(f) = old.fbo {
              gl.delete_framebuffer(f);
            }
          }
        }
        let t = unsafe { create_target(gl, w, h, img.texture_descriptor.format) };
        self.textures.insert(id, GpuTexture { version, ..t });
      } else {
        let tex = match self.textures.get(&id) {
          Some(t) => t.tex,
          None => unsafe { gl.create_texture().unwrap() }
        };
        unsafe {
          gl.bind_texture(glow::TEXTURE_2D, Some(tex));
          upload(gl, img.texture_descriptor.format, w, h_total, img.data.as_deref());
          set_nearest(gl);
        }
        self.textures.insert(id, GpuTexture { tex, fbo: None, version, w, h: h_total, format: img.texture_descriptor.format });
      }
    }
  }

  fn ensure_screen(&mut self, pw: u32, ph: u32) {
    let ok = self.screen.as_ref().is_some_and(|s| s.w == pw && s.h == ph);
    if !ok {
      if let Some(old) = self.screen.take() {
        unsafe {
          self.gl.delete_texture(old.tex);
          if let Some(f) = old.fbo {
            self.gl.delete_framebuffer(f);
          }
        }
      }
      self.screen = Some(unsafe { create_target(&self.gl, pw, ph, TextureFormat::Rgba8UnormSrgb) });
    }
  }

  // ------------------------------------------------------------------ batching

  fn flush(&mut self) {
    if self.verts.is_empty() {
      return;
    }
    let gl = &self.gl;
    let prog = match self.batch_prog {
      BatchProg::Sprite => &mut self.sprite,
      BatchProg::Text => &mut self.text,
      BatchProg::RoundRect => &mut self.round
    };
    unsafe {
      gl.use_program(Some(prog.prog));
      let proj = self.proj.to_cols_array();
      gl.uniform_matrix_4_f32_slice(loc(gl, prog, "u_proj").as_ref(), false, &proj);
      gl.active_texture(glow::TEXTURE0);
      gl.bind_texture(glow::TEXTURE_2D, Some(self.batch_tex.unwrap_or(self.white)));
      gl.uniform_1_i32(loc(gl, prog, "u_tex").as_ref(), 0);
      gl.enable(glow::BLEND);
      gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
      gl.bind_vertex_array(Some(self.batch_vao));
      gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.batch_vbo));
      gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, f32_bytes(&self.verts), glow::STREAM_DRAW);
      gl.draw_arrays(glow::TRIANGLES, 0, (self.verts.len() / 12) as i32);
    }
    self.verts.clear();
  }

  fn set_batch(&mut self, prog: BatchProg, tex: Option<glow::Texture>) {
    if self.batch_prog != prog || self.batch_tex != tex {
      self.flush();
      self.batch_prog = prog;
      self.batch_tex = tex;
    }
  }

  /// Push a quad given 4 corners (tl, tr, br, bl) and uv rect (u0,v0,u1,v1).
  fn push_quad(&mut self, c: [Vec2; 4], uv: [f32; 4], color: [f32; 4], extra: [f32; 4], local: Option<[Vec2; 4]>) {
    let uvs = match local {
      Some(l) => [l[0], l[1], l[2], l[3]],
      None => [Vec2::new(uv[0], uv[1]), Vec2::new(uv[2], uv[1]), Vec2::new(uv[2], uv[3]), Vec2::new(uv[0], uv[3])]
    };
    for &i in &[0usize, 1, 2, 0, 2, 3] {
      self.verts.extend_from_slice(&[c[i].x, c[i].y, uvs[i].x, uvs[i].y]);
      self.verts.extend_from_slice(&color);
      self.verts.extend_from_slice(&extra);
    }
  }

  fn model_corners(model: &Mat4) -> [Vec2; 4] {
    [
      model.transform_point3(Vec3::new(-0.5, 0.5, 0.0)).truncate(),
      model.transform_point3(Vec3::new(0.5, 0.5, 0.0)).truncate(),
      model.transform_point3(Vec3::new(0.5, -0.5, 0.0)).truncate(),
      model.transform_point3(Vec3::new(-0.5, -0.5, 0.0)).truncate()
    ]
  }

  // ------------------------------------------------------------------ drawing

  fn draw_item(&mut self, world: &World, item: &DrawItem, view_min: Vec2, view_max: Vec2, target_px: Vec2) {
    match &item.kind {
      DrawKind::Sprite { image, uv, color } => {
        let tex = match image {
          Some(h) => match self.textures.get(&h.raw_id()) {
            Some(t) => Some(t.tex),
            None => return
          },
          None => None
        };
        self.set_batch(BatchProg::Sprite, tex);
        self.push_quad(Self::model_corners(&item.model), *uv, *color, [0.0; 4], None);
      }
      DrawKind::Particles(quads) => {
        self.set_batch(BatchProg::Sprite, None);
        for (p, s, c) in quads {
          let h = s * 0.5;
          let corners = [
            Vec2::new(p.x - h, p.y + h),
            Vec2::new(p.x + h, p.y + h),
            Vec2::new(p.x + h, p.y - h),
            Vec2::new(p.x - h, p.y - h)
          ];
          self.push_quad(corners, [0.0, 0.0, 1.0, 1.0], *c, [0.0; 4], None);
        }
      }
      DrawKind::Text { text, size, color } => {
        let px = size * self.scale;
        let lines: Vec<&str> = text.split('\n').collect();
        let lh = super::text::line_height(*size);
        let total_h = lh * lines.len() as f32;
        let origin = item.model.transform_point3(Vec3::ZERO).truncate();
        let asc = super::text::ascent(*size);
        for (li, line) in lines.iter().enumerate() {
          let w = super::text::measure_line(line, *size);
          let mut x = origin.x - w / 2.0;
          let baseline = origin.y + total_h / 2.0 - li as f32 * lh - asc;
          for ch in line.chars() {
            if let Some(g) = self.atlas.glyph(ch, px) {
              let gx = x + g.offset.x / self.scale;
              let gy = baseline - g.offset.y / self.scale;
              let (gw, gh) = (g.size.x / self.scale, g.size.y / self.scale);
              let corners = [Vec2::new(gx, gy), Vec2::new(gx + gw, gy), Vec2::new(gx + gw, gy - gh), Vec2::new(gx, gy - gh)];
              let (aw, ah) = (self.atlas.width as f32, self.atlas.height as f32);
              let uv = [g.uv[0] as f32 / aw, g.uv[1] as f32 / ah, g.uv[2] as f32 / aw, g.uv[3] as f32 / ah];
              self.upload_atlas_if_dirty();
              self.set_batch(BatchProg::Text, Some(self.atlas_tex));
              self.push_quad(corners, uv, *color, [0.0; 4], None);
            }
            x += super::text::advance(ch, *size);
          }
        }
      }
      DrawKind::Tilemap(e) => {
        let Some(comp) = self.composer.compose(world, *e, view_min, view_max) else { return };
        let (pixels_version, w, h, model) = (comp.version, comp.width, comp.height, comp.model);
        let needs = self.tilemap_tex.get(e).is_none_or(|t| t.version != pixels_version);
        if needs {
          let comp = self.composer.compose(world, *e, view_min, view_max).unwrap();
          let gl = &self.gl;
          let tex = match self.tilemap_tex.get(e) {
            Some(t) => t.tex,
            None => unsafe { gl.create_texture().unwrap() }
          };
          unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            upload(gl, TextureFormat::Rgba8UnormSrgb, w, h, Some(&comp.pixels));
            set_nearest(gl);
          }
          self.tilemap_tex.insert(*e, GpuTexture { tex, fbo: None, version: pixels_version, w, h, format: TextureFormat::Rgba8UnormSrgb });
        }
        let tex = self.tilemap_tex[e].tex;
        self.set_batch(BatchProg::Sprite, Some(tex));
        self.push_quad(Self::model_corners(&model), [0.0, 0.0, 1.0, 1.0], [1.0; 4], [0.0; 4], None);
      }
      DrawKind::Material(m) => {
        self.flush();
        // Resolve textures first; skip the draw if any is missing.
        let mut texs = Vec::with_capacity(m.textures.len());
        for (name, h) in &m.textures {
          match self.textures.get(&h.raw_id()) {
            Some(t) => texs.push((*name, t.tex, t.w, t.h)),
            None => return
          }
        }
        let key = m.fragment.as_ptr() as usize;
        if !self.materials.contains_key(&key) {
          let fs = format!("{FRAGMENT_PRELUDE}{}", m.fragment);
          match compile(&self.gl, self.webgl, MATERIAL_VS, &fs) {
            Ok(p) => {
              self.materials.insert(key, p);
            }
            Err(e) => {
              crate::engine::log::error(&format!("material shader error: {e}"));
              return;
            }
          }
        }
        let gl = &self.gl;
        let prog = self.materials.get_mut(&key).unwrap();
        unsafe {
          gl.use_program(Some(prog.prog));
          let mvp = (self.proj * item.model).to_cols_array();
          gl.uniform_matrix_4_f32_slice(loc(gl, prog, "u_mvp").as_ref(), false, &mvp);
          gl.uniform_2_f32(loc(gl, prog, "u_target_size").as_ref(), target_px.x, target_px.y);
          for (i, (name, tex, _, _)) in texs.iter().enumerate() {
            gl.active_texture(glow::TEXTURE0 + i as u32);
            gl.bind_texture(glow::TEXTURE_2D, Some(*tex));
            gl.uniform_1_i32(loc(gl, prog, name).as_ref(), i as i32);
          }
          for (name, u) in &m.uniforms {
            let l = loc(gl, prog, name);
            match *u {
              Uniform::F32(v) => gl.uniform_1_f32(l.as_ref(), v),
              Uniform::Vec2(v) => gl.uniform_2_f32(l.as_ref(), v.x, v.y),
              Uniform::Vec4(v) => gl.uniform_4_f32(l.as_ref(), v.x, v.y, v.z, v.w),
              Uniform::IVec2(x, y) => gl.uniform_2_i32(l.as_ref(), x, y)
            }
          }
          if m.blend {
            gl.enable(glow::BLEND);
            gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
          } else {
            gl.disable(glow::BLEND);
          }
          gl.bind_vertex_array(Some(self.quad_vao));
          gl.draw_arrays(glow::TRIANGLES, 0, 6);
          gl.active_texture(glow::TEXTURE0);
        }
      }
    }
  }

  fn upload_atlas_if_dirty(&mut self) {
    if self.atlas.dirty {
      self.flush();
      unsafe {
        self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
        upload(&self.gl, TextureFormat::R8Unorm, self.atlas.width, self.atlas.height, Some(&self.atlas.pixels));
        set_nearest(&self.gl);
      }
      self.atlas.dirty = false;
    }
  }

  fn draw_ui(&mut self, ui: &UiOutput, images: &Assets<Image>, scale: f32, screen_h: u32) {
    let _ = images;
    for prim in &ui.prims {
      match prim {
        UiPrim::Rect { rect, color, radius } => {
          let r = rect_px(*rect, scale);
          let c = color.to_linear().to_f32_array();
          let (hw, hh) = (r.width() * 0.5, r.height() * 0.5);
          let corners = [Vec2::new(r.min.x, r.min.y), Vec2::new(r.max.x, r.min.y), Vec2::new(r.max.x, r.max.y), Vec2::new(r.min.x, r.max.y)];
          let local = [Vec2::new(-hw, -hh), Vec2::new(hw, -hh), Vec2::new(hw, hh), Vec2::new(-hw, hh)];
          self.set_batch(BatchProg::RoundRect, None);
          self.push_quad(corners, [0.0; 4], c, [hw, hh, radius * scale, 0.0], Some(local));
        }
        UiPrim::Image { rect, handle, tint } => {
          let Some(t) = self.textures.get(&handle.raw_id()) else { continue };
          let tex = t.tex;
          let r = rect_px(*rect, scale);
          let corners = [Vec2::new(r.min.x, r.min.y), Vec2::new(r.max.x, r.min.y), Vec2::new(r.max.x, r.max.y), Vec2::new(r.min.x, r.max.y)];
          self.set_batch(BatchProg::Sprite, Some(tex));
          self.push_quad(corners, [0.0, 0.0, 1.0, 1.0], tint.to_linear().to_f32_array(), [0.0; 4], None);
        }
        UiPrim::Text { pos, text, size, color } => {
          let px = size * scale;
          let mut x = (pos.x * scale).round();
          let baseline = (pos.y * scale + super::text::baseline_offset(*size) * scale).round();
          let c = color.to_linear().to_f32_array();
          for ch in text.chars() {
            if let Some(g) = self.atlas.glyph(ch, px) {
              let gx = x + g.offset.x.round();
              let gy = baseline + g.offset.y.round();
              let corners = [
                Vec2::new(gx, gy),
                Vec2::new(gx + g.size.x, gy),
                Vec2::new(gx + g.size.x, gy + g.size.y),
                Vec2::new(gx, gy + g.size.y)
              ];
              let (aw, ah) = (self.atlas.width as f32, self.atlas.height as f32);
              let uv = [g.uv[0] as f32 / aw, g.uv[1] as f32 / ah, g.uv[2] as f32 / aw, g.uv[3] as f32 / ah];
              self.upload_atlas_if_dirty();
              self.set_batch(BatchProg::Text, Some(self.atlas_tex));
              self.push_quad(corners, uv, c, [0.0; 4], None);
            }
            x += super::text::advance(ch, px);
          }
        }
        UiPrim::Clip(clip) => {
          self.flush();
          unsafe {
            match clip {
              Some(r) => {
                let r = rect_px(*r, scale);
                self.gl.enable(glow::SCISSOR_TEST);
                // Targets are stored top-row-first, so scissor y counts from the top too.
                let _ = screen_h;
                self.gl.scissor(
                  r.min.x.floor() as i32,
                  r.min.y.floor() as i32,
                  r.width().ceil().max(0.0) as i32,
                  r.height().ceil().max(0.0) as i32
                );
              }
              None => self.gl.disable(glow::SCISSOR_TEST)
            }
          }
        }
      }
    }
    self.flush();
    unsafe { self.gl.disable(glow::SCISSOR_TEST) };
  }

  /// Render one frame for `world` into the default framebuffer.
  pub fn render(&mut self, world: &mut World) {
    let Some(win) = world.entities_with::<Window>().first().and_then(|e| world.get::<Window>(*e)).cloned() else { return };
    let (pw, ph) = (win.physical_width().max(1), win.physical_height().max(1));
    let scale = win.scale_factor();
    self.scale = scale;
    self.ensure_screen(pw, ph);
    self.sync_images(world);

    // Cameras sorted by order.
    let mut cams: Vec<(Entity, isize)> = world
      .entities_with::<Camera>()
      .into_iter()
      .filter_map(|e| world.get::<Camera>(e).filter(|c| c.is_active).map(|c| (e, c.order)))
      .collect();
    cams.sort_by_key(|c| c.1);
    // Update logical target sizes (used for picking) before drawing.
    let images = world.resource::<Assets<Image>>();
    let mut sizes = Vec::new();
    for &(e, _) in &cams {
      let size = match world.get::<RenderTarget>(e) {
        Some(RenderTarget::Image(t)) => images.get(&t.handle).map_or(Vec2::new(pw as f32, ph as f32), |i| i.size_f32()),
        _ => Vec2::new(pw as f32, ph as f32)
      };
      sizes.push(size);
    }
    for (&(e, _), size) in cams.iter().zip(&sizes) {
      if let Some(c) = world.get_mut_untracked::<Camera>(e) {
        c.target_size = *size / scale;
      }
    }

    let mut draws = super::collect_draws(world);
    draws.sort_by(|a, b| a.z.total_cmp(&b.z));
    self.composer.retain_alive(world);
    self.tilemap_tex.retain(|e, _| world.contains_entity(*e));
    let clear_default = world.resource::<ClearColor>().0;

    self.srgb_targets(true);
    // Clear the window target even if no camera renders to it this frame.
    unsafe {
      self.gl.bind_framebuffer(glow::FRAMEBUFFER, self.screen.as_ref().unwrap().fbo);
      self.gl.viewport(0, 0, pw as i32, ph as i32);
      let l = clear_default.to_linear();
      self.gl.clear_color(l.red, l.green, l.blue, 1.0);
      self.gl.clear(glow::COLOR_BUFFER_BIT);
    }
    for (&(e, _), size) in cams.iter().zip(&sizes) {
      let cam = world.get::<Camera>(e).unwrap().clone();
      let gt = world.get::<GlobalTransform>(e).copied().unwrap_or_default();
      let layers = world.get::<RenderLayers>(e).copied().unwrap_or_default();
      let (fbo, tw, th) = match world.get::<RenderTarget>(e) {
        Some(RenderTarget::Image(t)) => match self.textures.get(&t.handle.raw_id()) {
          Some(gt) if gt.fbo.is_some() => (gt.fbo, gt.w, gt.h),
          _ => continue
        },
        _ => {
          let s = self.screen.as_ref().unwrap();
          (s.fbo, s.w, s.h)
        }
      };
      let _ = size;
      unsafe {
        self.gl.bind_framebuffer(glow::FRAMEBUFFER, fbo);
        self.gl.viewport(0, 0, tw as i32, th as i32);
        let clear = match cam.clear_color {
          ClearColorConfig::Default => Some(clear_default),
          ClearColorConfig::Custom(c) => Some(c),
          ClearColorConfig::None => None
        };
        if let Some(c) = clear {
          let l = c.to_linear();
          self.gl.clear_color(l.red, l.green, l.blue, l.alpha);
          self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
      }
      // View: logical units, y-flipped so row 0 is the top.
      let (lw, lh) = (tw as f32 / scale, th as f32 / scale);
      let proj = Mat4::orthographic_rh_gl(-lw / 2.0, lw / 2.0, lh / 2.0, -lh / 2.0, -1.0e6, 1.0e6);
      let view = gt.0.inverse();
      self.proj = proj * view;
      let corners = [
        gt.transform_point(Vec3::new(-lw / 2.0, -lh / 2.0, 0.0)),
        gt.transform_point(Vec3::new(lw / 2.0, lh / 2.0, 0.0))
      ];
      let view_min = corners[0].truncate().min(corners[1].truncate());
      let view_max = corners[0].truncate().max(corners[1].truncate());
      for item in draws.iter().filter(|d| d.layers.intersects(&layers)) {
        self.draw_item(world, item, view_min, view_max, Vec2::new(tw as f32, th as f32));
      }
      self.flush();
    }

    // UI on the screen target, in physical pixels (y down).
    let screen_fbo = self.screen.as_ref().unwrap().fbo;
    unsafe {
      self.gl.bind_framebuffer(glow::FRAMEBUFFER, screen_fbo);
      self.gl.viewport(0, 0, pw as i32, ph as i32);
    }
    self.proj = Mat4::orthographic_rh_gl(0.0, pw as f32, 0.0, ph as f32, -1.0, 1.0);
    // orthographic with top=0,bottom=ph maps y=0 to NDC -1 = texture row 0 = top.
    if let Some(ui) = world.get_resource::<UiOutput>() {
      let images = world.resource::<Assets<Image>>();
      let prims = UiOutput { prims: ui.prims.clone(), hits: Vec::new() };
      self.draw_ui(&prims, images, scale, ph);
    }
    self.srgb_targets(false);

    // Present.
    unsafe {
      self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
      self.gl.viewport(0, 0, pw as i32, ph as i32);
      self.gl.disable(glow::BLEND);
      self.gl.use_program(Some(self.blit.prog));
      self.gl.active_texture(glow::TEXTURE0);
      self.gl.bind_texture(glow::TEXTURE_2D, Some(self.screen.as_ref().unwrap().tex));
      let l = loc(&self.gl, &mut self.blit, "u_tex");
      self.gl.uniform_1_i32(l.as_ref(), 0);
      self.gl.bind_vertex_array(Some(self.quad_vao));
      self.gl.draw_arrays(glow::TRIANGLES, 0, 6);
    }
  }

  /// Read back the presented frame (RGBA, top row first) — used by headless checks.
  pub fn read_screen(&self, w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    unsafe {
      self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
      self.gl.read_pixels(0, 0, w as i32, h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut px)));
    }
    let row = (w * 4) as usize;
    let mut flipped = vec![0u8; px.len()];
    for y in 0..h as usize {
      flipped[y * row..(y + 1) * row].copy_from_slice(&px[(h as usize - 1 - y) * row..(h as usize - y) * row]);
    }
    flipped
  }
}

fn rect_px(r: crate::engine::math::Rect, s: f32) -> crate::engine::math::Rect {
  crate::engine::math::Rect::new(r.min.x * s, r.min.y * s, r.max.x * s, r.max.y * s)
}

fn loc(gl: &glow::Context, p: &mut Program, name: &str) -> Option<glow::UniformLocation> {
  if let Some(l) = p.locs.get(name) {
    return l.clone();
  }
  let l = unsafe { gl.get_uniform_location(p.prog, name) };
  p.locs.insert(name.to_string(), l.clone());
  l
}

unsafe fn set_nearest(gl: &glow::Context) {
  unsafe {
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
  }
}

unsafe fn upload(gl: &glow::Context, format: TextureFormat, w: u32, h: u32, data: Option<&[u8]>) {
  let (internal, fmt) = match format {
    TextureFormat::Rgba8UnormSrgb => (glow::SRGB8_ALPHA8, glow::RGBA),
    TextureFormat::Rgba8Unorm => (glow::RGBA8, glow::RGBA),
    TextureFormat::R8Unorm => (glow::R8, glow::RED)
  };
  let bpp = format.bytes_per_pixel();
  let needed = (w * h) as usize * bpp;
  let data = data.filter(|d| d.len() >= needed).map(|d| &d[..needed]);
  unsafe {
    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
    gl.tex_image_2d(
      glow::TEXTURE_2D,
      0,
      internal as i32,
      w as i32,
      h as i32,
      0,
      fmt,
      glow::UNSIGNED_BYTE,
      glow::PixelUnpackData::Slice(data)
    );
  }
}

unsafe fn create_target(gl: &glow::Context, w: u32, h: u32, format: TextureFormat) -> GpuTexture {
  unsafe {
    let tex = gl.create_texture().unwrap();
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    upload(gl, format, w, h, None);
    set_nearest(gl);
    let fbo = gl.create_framebuffer().unwrap();
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
    gl.clear_color(0.0, 0.0, 0.0, 0.0);
    gl.clear(glow::COLOR_BUFFER_BIT);
    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    GpuTexture { tex, fbo: Some(fbo), version: 0, w, h, format }
  }
}

fn compile(gl: &glow::Context, webgl: bool, vs: &str, fs: &str) -> Result<Program, String> {
  let header = if webgl {
    "#version 300 es\nprecision highp float;\nprecision highp int;\nprecision highp sampler2D;\n"
  } else {
    "#version 330 core\n"
  };
  unsafe {
    let prog = gl.create_program()?;
    for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
      let sh = gl.create_shader(kind)?;
      gl.shader_source(sh, &format!("{header}{src}"));
      gl.compile_shader(sh);
      if !gl.get_shader_compile_status(sh) {
        return Err(format!("{}\n--- source ---\n{src}", gl.get_shader_info_log(sh)));
      }
      gl.attach_shader(prog, sh);
    }
    gl.link_program(prog);
    if !gl.get_program_link_status(prog) {
      return Err(gl.get_program_info_log(prog));
    }
    Ok(Program { prog, locs: HashMap::new() })
  }
}

pub fn color_px(c: Color) -> [f32; 4] { c.to_linear().to_f32_array() }
