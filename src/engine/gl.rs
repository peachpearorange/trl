//! OpenGL ES 3 / WebGL2 backend (via `glow`) for [`super::gfx`].
//!
//! All targets (offscreen and the screen buffer) are sRGB textures stored
//! top-row-first, so `gl_FragCoord.y` counts down from the top. The screen
//! buffer is blitted (and sRGB-encoded) to the default framebuffer last.
//! Sprites, text and UI rects share one batched "uber" shader selected per
//! vertex; batches only break on texture changes and custom passes.

use {super::{gfx::{Custom, Draw, Gfx, Shade, Sprite, Target, Tex, Uniform, View},
             image::Format,
             math::{Color, Mat4, Rect, Vec2, Vec3},
             text::{self, GlyphAtlas},
             ui::{UiOutput, UiPrim}},
     glow::HasContext,
     std::collections::HashMap};

/// Inputs available to custom fragment shaders.
const FRAGMENT_PRELUDE: &str = "in vec2 v_uv;\nout vec4 frag_color;\nuniform vec2 u_target_size;\n";

const BATCH_VS: &str = r#"
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_uv;
layout(location = 2) in vec4 a_c0;
layout(location = 3) in vec4 a_c1;
layout(location = 4) in vec4 a_p;
uniform mat4 u_proj;
out vec2 v_uv; out vec4 v_c0; out vec4 v_c1; out vec4 v_p;
void main() {
  v_uv = a_uv; v_c0 = a_c0; v_c1 = a_c1; v_p = a_p;
  gl_Position = u_proj * vec4(a_pos, 0.0, 1.0);
}
"#;

/// Modes (v_p.w): 0 tint, 1 recolor, 2 shadow, 3 outline, 4 text, 5 rounded rect.
const BATCH_FS: &str = r#"
in vec2 v_uv; in vec4 v_c0; in vec4 v_c1; in vec4 v_p;
out vec4 frag_color;
uniform sampler2D u_tex;
float alpha_at(vec2 uv) {
  if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) { return 0.0; }
  return textureLod(u_tex, uv, 0.0).a;
}
float alpha_px(ivec2 px, ivec2 dims) {
  if (px.x < 0 || px.y < 0 || px.x >= dims.x || px.y >= dims.y) { return 0.0; }
  return texelFetch(u_tex, px, 0).a;
}
void main() {
  int mode = int(v_p.w + 0.5);
  if (mode == 0) {
    frag_color = texture(u_tex, v_uv) * v_c0;
  } else if (mode == 1) {
    vec4 s = texture(u_tex, v_uv);
    if (s.a < 0.01) { discard; }
    float lum = dot(s.rgb, vec3(0.299, 0.587, 0.114));
    frag_color = vec4(mix(v_c0.rgb, v_c1.rgb, lum), s.a * v_c0.a);
  } else if (mode == 2) {
    // Distance from this fragment to the nearest opaque texel, through a linear falloff.
    vec2 local = (v_uv - vec2(0.5)) * v_p.x + vec2(0.5);
    vec2 dims = vec2(textureSize(u_tex, 0));
    vec2 frag_px = local * dims;
    vec2 home = floor(frag_px) + vec2(0.5);
    float min_d = 1e6;
    for (int dy = -3; dy <= 3; dy++) {
      for (int dx = -3; dx <= 3; dx++) {
        vec2 c = home + vec2(float(dx), float(dy));
        if (alpha_at(c / dims) > 0.5) { min_d = min(min_d, length(frag_px - c)); }
      }
    }
    float cover = clamp(1.0 - max(min_d - 1.0, 0.0) / v_p.y, 0.0, 1.0);
    float a = cover * (1.0 - step(0.5, alpha_at(local))) * v_p.z * v_c0.a;
    if (a < 0.01) { discard; }
    frag_color = vec4(0.0, 0.0, 0.0, a);
  } else if (mode == 3) {
    ivec2 dims = textureSize(u_tex, 0);
    ivec2 t = ivec2(floor(v_uv * vec2(dims + ivec2(2)))) - ivec2(1);
    if (alpha_px(t, dims) > 0.1) { discard; }
    float m = max(max(alpha_px(t + ivec2(-1, 0), dims), alpha_px(t + ivec2(1, 0), dims)),
                  max(alpha_px(t + ivec2(0, -1), dims), alpha_px(t + ivec2(0, 1), dims)));
    if (m <= 0.1) { discard; }
    frag_color = v_c0;
  } else if (mode == 4) {
    frag_color = vec4(v_c0.rgb, v_c0.a * texture(u_tex, v_uv).r);
  } else {
    float r = min(v_p.z, min(v_p.x, v_p.y));
    vec2 q = abs(v_uv) - (v_p.xy - vec2(r));
    float d = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
    frag_color = vec4(v_c0.rgb, v_c0.a * clamp(0.5 - d, 0.0, 1.0));
  }
}
"#;

const FULL_VS: &str = r#"
layout(location = 0) in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = vec2(a_pos.x + 0.5, a_pos.y + 0.5);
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
void main() { frag_color = vec4(encode(texture(u_tex, vec2(v_uv.x, 1.0 - v_uv.y)).rgb), 1.0); }
"#;

struct Program {
  prog: glow::Program,
  locs: HashMap<String, Option<glow::UniformLocation>>
}

struct GpuTexture {
  tex: glow::Texture,
  fbo: Option<glow::Framebuffer>,
  version: u64,
  w: u32,
  h: u32
}

const FLOATS_PER_VERT: usize = 16;

pub(crate) struct GlBackend {
  gl: glow::Context,
  webgl: bool,
  quad_vao: glow::VertexArray,
  batch_vao: glow::VertexArray,
  batch_vbo: glow::Buffer,
  batch: Program,
  blit: Program,
  customs: HashMap<usize, Program>,
  images: HashMap<u32, GpuTexture>,
  targets: HashMap<u8, GpuTexture>,
  white: glow::Texture,
  atlas: GlyphAtlas,
  atlas_tex: glow::Texture,
  screen: Option<GpuTexture>,
  verts: Vec<f32>,
  batch_tex: Option<glow::Texture>,
  proj: Mat4
}

fn f32_bytes(v: &[f32]) -> &[u8] { unsafe { std::slice::from_raw_parts(v.as_ptr() as *const u8, std::mem::size_of_val(v)) } }

fn lin(c: Color, alpha: f32) -> [f32; 4] {
  let l = c.to_linear();
  [l.red, l.green, l.blue, l.alpha * alpha]
}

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
      let stride = (FLOATS_PER_VERT * 4) as i32;
      for (i, (n, off)) in [(2, 0), (2, 8), (4, 16), (4, 32), (4, 48)].into_iter().enumerate() {
        gl.enable_vertex_attrib_array(i as u32);
        gl.vertex_attrib_pointer_f32(i as u32, n, glow::FLOAT, false, stride, off);
      }
      gl.bind_vertex_array(None);

      let mk = |vs: &str, fs: &str| compile(&gl, webgl, vs, fs).unwrap_or_else(|e| panic!("shader error: {e}"));
      let batch = mk(BATCH_VS, BATCH_FS);
      let blit = mk(FULL_VS, BLIT_FS);
      let white = gl.create_texture().unwrap();
      gl.bind_texture(glow::TEXTURE_2D, Some(white));
      upload(&gl, Format::Rgba8, 1, 1, Some(&[255, 255, 255, 255]));
      let atlas_tex = gl.create_texture().unwrap();
      GlBackend {
        gl,
        webgl,
        quad_vao,
        batch_vao,
        batch_vbo,
        batch,
        blit,
        customs: HashMap::new(),
        images: HashMap::new(),
        targets: HashMap::new(),
        white,
        atlas: GlyphAtlas::default(),
        atlas_tex,
        screen: None,
        verts: Vec::new(),
        batch_tex: None,
        proj: Mat4::IDENTITY
      }
    }
  }

  fn srgb_writes(&self, on: bool) {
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

  fn sync_images(&mut self, gfx: &Gfx) {
    let gl = &self.gl;
    let mut alive = std::collections::HashSet::new();
    for (id, img, version) in gfx.images.iter() {
      alive.insert(id.0);
      if self.images.get(&id.0).is_some_and(|t| t.version == version) {
        continue;
      }
      let tex = match self.images.get(&id.0) {
        Some(t) => t.tex,
        None => unsafe { gl.create_texture().unwrap() }
      };
      unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        upload(gl, img.format, img.w.max(1), img.h.max(1), Some(&img.data));
      }
      self.images.insert(id.0, GpuTexture { tex, fbo: None, version, w: img.w, h: img.h });
    }
    self.images.retain(|id, t| {
      let keep = alive.contains(id);
      if !keep {
        unsafe { gl.delete_texture(t.tex) };
      }
      keep
    });
  }

  fn ensure_target(slot: &mut Option<GpuTexture>, gl: &glow::Context, w: u32, h: u32) {
    if slot.as_ref().is_some_and(|t| t.w == w && t.h == h) {
      return;
    }
    if let Some(old) = slot.take() {
      unsafe {
        gl.delete_texture(old.tex);
        if let Some(f) = old.fbo {
          gl.delete_framebuffer(f);
        }
      }
    }
    *slot = Some(unsafe { create_target(gl, w, h) });
  }

  fn tex(&self, t: Tex) -> Option<glow::Texture> {
    match t {
      Tex::White => Some(self.white),
      Tex::Image(id) => self.images.get(&id.0).map(|t| t.tex),
      Tex::Target(n) => self.targets.get(&n).map(|t| t.tex)
    }
  }

  fn tex_size(&self, t: Tex) -> Vec2 {
    let g = match t {
      Tex::White => return Vec2::ONE,
      Tex::Image(id) => self.images.get(&id.0),
      Tex::Target(n) => self.targets.get(&n)
    };
    g.map_or(Vec2::ONE, |g| Vec2::new(g.w as f32, g.h as f32))
  }

  fn flush(&mut self) {
    if self.verts.is_empty() {
      return;
    }
    let gl = &self.gl;
    let prog = &mut self.batch;
    unsafe {
      gl.use_program(Some(prog.prog));
      gl.uniform_matrix_4_f32_slice(loc(gl, prog, "u_proj").as_ref(), false, &self.proj.to_cols_array());
      gl.active_texture(glow::TEXTURE0);
      gl.bind_texture(glow::TEXTURE_2D, Some(self.batch_tex.unwrap_or(self.white)));
      gl.uniform_1_i32(loc(gl, prog, "u_tex").as_ref(), 0);
      gl.enable(glow::BLEND);
      gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
      gl.bind_vertex_array(Some(self.batch_vao));
      gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.batch_vbo));
      gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, f32_bytes(&self.verts), glow::STREAM_DRAW);
      gl.draw_arrays(glow::TRIANGLES, 0, (self.verts.len() / FLOATS_PER_VERT) as i32);
    }
    self.verts.clear();
  }

  fn use_tex(&mut self, tex: glow::Texture) {
    if self.batch_tex != Some(tex) {
      self.flush();
      self.batch_tex = Some(tex);
    }
  }

  /// Corners tl, tr, br, bl with matching uvs.
  fn quad(&mut self, c: [Vec2; 4], uv: [Vec2; 4], c0: [f32; 4], c1: [f32; 4], p: [f32; 4]) {
    for i in [0usize, 1, 2, 0, 2, 3] {
      self.verts.extend_from_slice(&[c[i].x, c[i].y, uv[i].x, uv[i].y]);
      self.verts.extend_from_slice(&c0);
      self.verts.extend_from_slice(&c1);
      self.verts.extend_from_slice(&p);
    }
  }

  fn rect_uv(u0: f32, v0: f32, u1: f32, v1: f32) -> [Vec2; 4] {
    [Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)]
  }

  fn sprite(&mut self, s: &Sprite) {
    let Some(tex) = self.tex(s.tex) else { return };
    self.use_tex(tex);
    let h = s.size / 2.0;
    let (sin, cos) = s.rot.sin_cos();
    // y grows downward, so a counter-clockwise (on screen) rotation is (x, y) -> (x cos + y sin, -x sin + y cos).
    let rot = |v: Vec2| s.pos + Vec2::new(v.x * cos + v.y * sin, -v.x * sin + v.y * cos);
    let c = [rot(Vec2::new(-h.x, -h.y)), rot(Vec2::new(h.x, -h.y)), rot(Vec2::new(h.x, h.y)), rot(Vec2::new(-h.x, h.y))];
    let uv = if s.flip_x { Self::rect_uv(1.0, 0.0, 0.0, 1.0) } else { Self::rect_uv(0.0, 0.0, 1.0, 1.0) };
    let (c0, c1, p) = match s.shade {
      Shade::Tint(col) => (lin(col, s.alpha), [0.0; 4], [0.0, 0.0, 0.0, 0.0]),
      Shade::Recolor(a, b) => (lin(a, s.alpha), lin(b, 1.0), [0.0, 0.0, 0.0, 1.0]),
      Shade::Shadow { inflate, radius, strength } => ([0.0, 0.0, 0.0, s.alpha], [0.0; 4], [inflate, radius, strength, 2.0]),
      Shade::Outline(col) => (lin(col, s.alpha), [0.0; 4], [0.0, 0.0, 0.0, 3.0])
    };
    self.quad(c, uv, c0, c1, p);
  }

  fn upload_atlas_if_dirty(&mut self) {
    if self.atlas.dirty {
      self.flush();
      unsafe {
        self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
        upload(&self.gl, Format::R8, self.atlas.width, self.atlas.height, Some(&self.atlas.pixels));
      }
      self.atlas.dirty = false;
    }
  }

  /// One line of text: `pos` is the top-left of the line box, in the current
  /// projection's units; `px_per_unit` converts to raster pixels.
  fn text_line(&mut self, pos: Vec2, s: &str, size: f32, px_per_unit: f32, color: [f32; 4]) {
    let px = size * px_per_unit;
    let mut x = (pos.x * px_per_unit).round();
    let baseline = ((pos.y + text::baseline_offset(size)) * px_per_unit).round();
    for ch in s.chars() {
      if let Some(g) = self.atlas.glyph(ch, px) {
        let (gx, gy) = (x + g.offset.x.round(), baseline + g.offset.y.round());
        let c = [Vec2::new(gx, gy), Vec2::new(gx + g.size.x, gy), Vec2::new(gx + g.size.x, gy + g.size.y), Vec2::new(gx, gy + g.size.y)]
          .map(|v| v / px_per_unit);
        let (aw, ah) = (self.atlas.width as f32, self.atlas.height as f32);
        let uv = Self::rect_uv(g.uv[0] as f32 / aw, g.uv[1] as f32 / ah, g.uv[2] as f32 / aw, g.uv[3] as f32 / ah);
        self.upload_atlas_if_dirty();
        self.use_tex(self.atlas_tex);
        self.quad(c, uv, color, [0.0; 4], [0.0, 0.0, 0.0, 4.0]);
      }
      x += text::advance(ch, px);
    }
  }

  fn custom(&mut self, m: &Custom, target_px: Vec2) {
    self.flush();
    let mut texs = Vec::with_capacity(m.textures.len());
    for (name, t) in &m.textures {
      match self.tex(*t) {
        Some(tex) => texs.push((*name, tex)),
        None => return
      }
    }
    let key = m.fs.as_ptr() as usize;
    if !self.customs.contains_key(&key) {
      match compile(&self.gl, self.webgl, FULL_VS, &format!("{FRAGMENT_PRELUDE}{}", m.fs)) {
        Ok(p) => {
          self.customs.insert(key, p);
        }
        Err(e) => {
          super::log::error(&format!("custom shader error: {e}"));
          return;
        }
      }
    }
    let gl = &self.gl;
    let prog = self.customs.get_mut(&key).unwrap();
    unsafe {
      gl.use_program(Some(prog.prog));
      gl.uniform_2_f32(loc(gl, prog, "u_target_size").as_ref(), target_px.x, target_px.y);
      for (i, (name, tex)) in texs.iter().enumerate() {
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
      gl.disable(glow::BLEND);
      gl.bind_vertex_array(Some(self.quad_vao));
      gl.draw_arrays(glow::TRIANGLES, 0, 6);
      gl.active_texture(glow::TEXTURE0);
    }
  }

  fn draw_ui(&mut self, ui: &UiOutput, scale: f32) {
    let s = |r: Rect| Rect::new(r.min.x * scale, r.min.y * scale, r.max.x * scale, r.max.y * scale);
    let corners = |r: Rect| [Vec2::new(r.min.x, r.min.y), Vec2::new(r.max.x, r.min.y), Vec2::new(r.max.x, r.max.y), Vec2::new(r.min.x, r.max.y)];
    for prim in &ui.prims {
      match prim {
        UiPrim::Rect { rect, color, radius } => {
          let r = s(*rect);
          let (hw, hh) = (r.width() * 0.5, r.height() * 0.5);
          let local = [Vec2::new(-hw, -hh), Vec2::new(hw, -hh), Vec2::new(hw, hh), Vec2::new(-hw, hh)];
          self.use_tex(self.white);
          self.quad(corners(r), local, lin(*color, 1.0), [0.0; 4], [hw, hh, radius * scale, 5.0]);
        }
        UiPrim::Image { rect, image, tint } => {
          let Some(tex) = self.tex(Tex::Image(*image)) else { continue };
          self.use_tex(tex);
          self.quad(corners(s(*rect)), Self::rect_uv(0.0, 0.0, 1.0, 1.0), lin(*tint, 1.0), [0.0; 4], [0.0; 4]);
        }
        UiPrim::Text { pos, text, size, color } => self.text_line(*pos * scale, text, size * scale, 1.0, lin(*color, 1.0)),
        UiPrim::Clip(clip) => {
          self.flush();
          unsafe {
            match clip {
              Some(r) => {
                let r = s(*r);
                self.gl.enable(glow::SCISSOR_TEST);
                // Targets are top-row-first, so scissor y counts from the top too.
                self.gl.scissor(r.min.x.floor() as i32, r.min.y.floor() as i32, r.width().ceil().max(0.0) as i32, r.height().ceil().max(0.0) as i32);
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

  fn view_proj(view: View, pw: u32, ph: u32, scale: f32) -> Mat4 {
    // y = 0 maps to NDC -1 = texture row 0 = the top of every (top-row-first) target.
    Mat4::orthographic_rh_gl(0.0, pw as f32, 0.0, ph as f32, -1.0, 1.0)
      * Mat4::from_scale(Vec3::new(view.zoom * scale, view.zoom * scale, 1.0))
      * Mat4::from_translation(Vec3::new(-view.origin.x, -view.origin.y, 0.0))
  }

  /// Execute this frame's passes, then the UI, and present.
  pub fn render(&mut self, gfx: &mut Gfx, ui: &UiOutput, pw: u32, ph: u32, scale: f32) {
    let (pw, ph) = (pw.max(1), ph.max(1));
    self.sync_images(gfx);
    Self::ensure_target(&mut self.screen, &self.gl, pw, ph);
    let passes = std::mem::take(&mut gfx.passes);
    for p in &passes {
      if let Target::Off(n) = p.target {
        let mut slot = self.targets.remove(&n);
        Self::ensure_target(&mut slot, &self.gl, pw, ph);
        self.targets.insert(n, slot.unwrap());
      }
    }
    self.srgb_writes(true);
    let bind = |me: &Self, t: Target| unsafe {
      let fbo = match t {
        Target::Screen => me.screen.as_ref().unwrap().fbo,
        Target::Off(n) => me.targets[&n].fbo
      };
      me.gl.bind_framebuffer(glow::FRAMEBUFFER, fbo);
      me.gl.viewport(0, 0, pw as i32, ph as i32);
    };
    let clear = |me: &Self, c: Color| unsafe {
      let l = c.to_linear();
      me.gl.clear_color(l.red, l.green, l.blue, l.alpha);
      me.gl.clear(glow::COLOR_BUFFER_BIT);
    };
    bind(self, Target::Screen);
    clear(self, gfx.clear.with_alpha(1.0));
    for pass in &passes {
      bind(self, pass.target);
      if let Some(c) = pass.clear {
        clear(self, c);
      }
      self.proj = Self::view_proj(pass.view, pw, ph, scale);
      let mut order: Vec<usize> = (0..pass.draws.len()).collect();
      order.sort_by(|&a, &b| pass.draws[a].0.total_cmp(&pass.draws[b].0));
      for i in order {
        match &pass.draws[i].1 {
          Draw::Sprite(s) => {
            // Outlines are drawn on a quad padded by one texel each side.
            if let Shade::Outline(_) = s.shade {
              let ts = self.tex_size(s.tex);
              let pad = s.size / ts * 2.0;
              self.sprite(&Sprite { size: s.size + pad, ..*s });
            } else {
              self.sprite(s);
            }
          }
          Draw::Text { pos, text, size, color } => {
            let lh = text::line_height(*size);
            for (li, line) in text.split('\n').enumerate() {
              self.text_line(*pos + Vec2::new(0.0, li as f32 * lh), line, *size, pass.view.zoom * scale, lin(*color, 1.0));
            }
          }
          Draw::Fullscreen(c) => self.custom(c, Vec2::new(pw as f32, ph as f32))
        }
      }
      self.flush();
    }
    bind(self, Target::Screen);
    self.proj = Mat4::orthographic_rh_gl(0.0, pw as f32, 0.0, ph as f32, -1.0, 1.0);
    self.draw_ui(ui, scale);
    self.srgb_writes(false);
    unsafe {
      let gl = &self.gl;
      gl.bind_framebuffer(glow::FRAMEBUFFER, None);
      gl.viewport(0, 0, pw as i32, ph as i32);
      gl.disable(glow::BLEND);
      gl.use_program(Some(self.blit.prog));
      gl.active_texture(glow::TEXTURE0);
      gl.bind_texture(glow::TEXTURE_2D, Some(self.screen.as_ref().unwrap().tex));
      let l = loc(gl, &mut self.blit, "u_tex");
      gl.uniform_1_i32(l.as_ref(), 0);
      gl.bind_vertex_array(Some(self.quad_vao));
      gl.draw_arrays(glow::TRIANGLES, 0, 6);
    }
  }
}

fn loc(gl: &glow::Context, p: &mut Program, name: &str) -> Option<glow::UniformLocation> {
  if let Some(l) = p.locs.get(name) {
    return l.clone();
  }
  let l = unsafe { gl.get_uniform_location(p.prog, name) };
  p.locs.insert(name.to_string(), l.clone());
  l
}

unsafe fn upload(gl: &glow::Context, format: Format, w: u32, h: u32, data: Option<&[u8]>) {
  let (internal, fmt) = match format {
    Format::Srgba8 => (glow::SRGB8_ALPHA8, glow::RGBA),
    Format::Rgba8 => (glow::RGBA8, glow::RGBA),
    Format::R8 => (glow::R8, glow::RED)
  };
  let needed = (w * h) as usize * format.bytes_per_pixel();
  let data = data.filter(|d| d.len() >= needed).map(|d| &d[..needed]);
  unsafe {
    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
    gl.tex_image_2d(glow::TEXTURE_2D, 0, internal as i32, w as i32, h as i32, 0, fmt, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(data));
    for (k, v) in [
      (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
      (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
      (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
      (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE)
    ] {
      gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
    }
  }
}

unsafe fn create_target(gl: &glow::Context, w: u32, h: u32) -> GpuTexture {
  unsafe {
    let tex = gl.create_texture().unwrap();
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    upload(gl, Format::Srgba8, w, h, None);
    let fbo = gl.create_framebuffer().unwrap();
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(tex), 0);
    gl.clear_color(0.0, 0.0, 0.0, 0.0);
    gl.clear(glow::COLOR_BUFFER_BIT);
    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    GpuTexture { tex, fbo: Some(fbo), version: 0, w, h }
  }
}

fn compile(gl: &glow::Context, webgl: bool, vs: &str, fs: &str) -> Result<Program, String> {
  let header =
    if webgl { "#version 300 es\nprecision highp float;\nprecision highp int;\nprecision highp sampler2D;\n" } else { "#version 330 core\n" };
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
