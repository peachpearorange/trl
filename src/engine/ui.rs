//! Immediate-mode UI: game systems rebuild a `Node` tree every frame into
//! [`UiTree`]; the engine lays it out (a small flexbox subset), draws it on
//! top of everything and resolves clicks against the previous frame's layout.

use {super::{assets::{Assets, Handle, Image},
             ecs::{Resource, World},
             input::{ButtonInput, MouseButton},
             math::{Color, Rect, Vec2},
             render::text,
             window::Window},
     std::hash::{Hash, Hasher}};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Val {
  #[default]
  Auto,
  Px(f32),
  Percent(f32)
}

impl Val {
  fn resolve(self, base: Option<f32>) -> Option<f32> {
    match self {
      Val::Auto => None,
      Val::Px(p) => Some(p),
      Val::Percent(p) => base.map(|b| b * p / 100.0)
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Dir {
  Row,
  #[default]
  Column
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
  #[default]
  Start,
  Center,
  End,
  Stretch
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Justify {
  #[default]
  Start,
  Center,
  End,
  SpaceBetween
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Edges {
  pub left: f32,
  pub right: f32,
  pub top: f32,
  pub bottom: f32
}

impl Edges {
  pub fn all(v: f32) -> Self { Edges { left: v, right: v, top: v, bottom: v } }
  pub fn xy(x: f32, y: f32) -> Self { Edges { left: x, right: x, top: y, bottom: y } }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Inset {
  pub left: Option<f32>,
  pub top: Option<f32>,
  pub right: Option<f32>,
  pub bottom: Option<f32>
}

#[derive(Clone, Debug, Default)]
pub struct Style {
  pub dir: Dir,
  pub width: Val,
  pub height: Val,
  pub min_width: Val,
  pub min_height: Val,
  pub max_width: Val,
  pub max_height: Val,
  pub padding: Edges,
  pub gap: f32,
  pub grow: f32,
  pub align_items: Align,
  pub justify: Justify,
  pub absolute: Option<Inset>,
  pub bg: Option<Color>,
  /// Border widths (left, right, top, bottom).
  pub border: Edges,
  pub border_color: Color,
  pub radius: f32,
  pub clip: bool,
  pub wrap: bool,
  pub hidden: bool
}

pub type UiId = u64;

pub fn ui_id(name: &str, index: usize) -> UiId {
  let mut h = std::collections::hash_map::DefaultHasher::new();
  (name, index).hash(&mut h);
  h.finish()
}

#[derive(Clone, Debug, Default)]
pub enum Content {
  #[default]
  None,
  Text { spans: Vec<(String, Color)>, size: f32 },
  Image { handle: Handle<Image>, tint: Color }
}

#[derive(Clone, Debug, Default)]
pub struct Node {
  pub style: Style,
  pub children: Vec<Node>,
  pub content: Content,
  pub id: Option<UiId>
}

impl Node {
  pub fn col() -> Self { Node { style: Style { dir: Dir::Column, ..Default::default() }, ..Default::default() } }
  pub fn row() -> Self { Node { style: Style { dir: Dir::Row, ..Default::default() }, ..Default::default() } }
  pub fn text(s: impl Into<String>, size: f32, color: Color) -> Self {
    Node { content: Content::Text { spans: vec![(s.into(), color)], size }, ..Default::default() }
  }
  pub fn spans(spans: Vec<(String, Color)>, size: f32) -> Self {
    Node { content: Content::Text { spans, size }, ..Default::default() }
  }
  pub fn image(handle: Handle<Image>, w: f32, h: f32) -> Self {
    let mut n = Node { content: Content::Image { handle, tint: Color::WHITE }, ..Default::default() };
    n.style.width = Val::Px(w);
    n.style.height = Val::Px(h);
    n
  }
  pub fn style(mut self, f: impl FnOnce(&mut Style)) -> Self {
    f(&mut self.style);
    self
  }
  pub fn w(mut self, v: Val) -> Self {
    self.style.width = v;
    self
  }
  pub fn h(mut self, v: Val) -> Self {
    self.style.height = v;
    self
  }
  pub fn min_w(mut self, v: f32) -> Self {
    self.style.min_width = Val::Px(v);
    self
  }
  pub fn pad(mut self, v: f32) -> Self {
    self.style.padding = Edges::all(v);
    self
  }
  pub fn pad_xy(mut self, x: f32, y: f32) -> Self {
    self.style.padding = Edges::xy(x, y);
    self
  }
  pub fn gap(mut self, g: f32) -> Self {
    self.style.gap = g;
    self
  }
  pub fn grow(mut self) -> Self {
    self.style.grow = 1.0;
    self
  }
  pub fn bg(mut self, c: Color) -> Self {
    self.style.bg = Some(c);
    self
  }
  pub fn border(mut self, w: f32, c: Color) -> Self {
    self.style.border = Edges::all(w);
    self.style.border_color = c;
    self
  }
  pub fn border_top(mut self, w: f32, c: Color) -> Self {
    self.style.border = Edges { top: w, ..Default::default() };
    self.style.border_color = c;
    self
  }
  pub fn border_left(mut self, w: f32, c: Color) -> Self {
    self.style.border = Edges { left: w, ..Default::default() };
    self.style.border_color = c;
    self
  }
  pub fn radius(mut self, r: f32) -> Self {
    self.style.radius = r;
    self
  }
  pub fn align(mut self, a: Align) -> Self {
    self.style.align_items = a;
    self
  }
  pub fn justify(mut self, j: Justify) -> Self {
    self.style.justify = j;
    self
  }
  pub fn absolute(mut self, inset: Inset) -> Self {
    self.style.absolute = Some(inset);
    self
  }
  pub fn clip(mut self) -> Self {
    self.style.clip = true;
    self
  }
  pub fn hidden(mut self, h: bool) -> Self {
    self.style.hidden = h;
    self
  }
  pub fn id(mut self, id: UiId) -> Self {
    self.id = Some(id);
    self
  }
  pub fn child(mut self, c: Node) -> Self {
    self.children.push(c);
    self
  }
  pub fn children(mut self, cs: impl IntoIterator<Item = Node>) -> Self {
    self.children.extend(cs);
    self
  }
  /// Centered overlay that fills its parent.
  pub fn fill_overlay(dim: Color) -> Self {
    Node::col()
      .absolute(Inset { left: Some(0.0), top: Some(0.0), right: Some(0.0), bottom: Some(0.0) })
      .bg(dim)
      .align(Align::Center)
      .justify(Justify::Center)
  }
}

// ---------------------------------------------------------------------------
// Resources
// ---------------------------------------------------------------------------

/// The tree to draw this frame (replaced by game systems every frame).
#[derive(Default)]
pub struct UiTree {
  pub layers: Vec<Node>
}
impl Resource for UiTree {}

impl UiTree {
  pub fn push(&mut self, n: Node) { self.layers.push(n); }
}

#[derive(Clone, Debug)]
pub enum UiPrim {
  Rect { rect: Rect, color: Color, radius: f32 },
  Text { pos: Vec2, text: String, size: f32, color: Color },
  Image { rect: Rect, handle: Handle<Image>, tint: Color },
  Clip(Option<Rect>)
}

/// Laid-out primitives (logical px) and hit rects from the last layout.
#[derive(Default)]
pub struct UiOutput {
  pub prims: Vec<UiPrim>,
  pub hits: Vec<(UiId, Rect)>
}
impl Resource for UiOutput {}

/// Pointer state against the UI (from the previous frame's layout).
#[derive(Default)]
pub struct UiInput {
  /// Cursor position in logical pixels (None when outside the window).
  pub cursor: Option<Vec2>,
  pub hovered: Option<UiId>,
  /// Hover target differs from last frame (mouse moved onto a new element).
  pub hovered_changed: bool,
  pub clicked: Option<UiId>,
  pub right_clicked: Option<UiId>,
  /// Cursor is over any interactive or opaque UI element.
  pub over_ui: bool,
  pub(crate) opaque: Vec<Rect>
}
impl Resource for UiInput {}

impl UiInput {
  pub fn is_hovered(&self, id: UiId) -> bool { self.hovered == Some(id) }
  pub fn is_clicked(&self, id: UiId) -> bool { self.clicked == Some(id) }
}

pub(crate) fn update_input(world: &mut World) {
  let cursor = world.entities_with::<Window>().first().and_then(|e| world.get::<Window>(*e)).and_then(|w| w.cursor_position());
  let mouse = world.resource::<ButtonInput<MouseButton>>();
  let (left, right) = (mouse.just_pressed(MouseButton::Left), mouse.just_pressed(MouseButton::Right));
  let out = world.resource::<UiOutput>();
  let hovered = cursor.and_then(|c| out.hits.iter().rev().find(|(_, r)| r.contains(c)).map(|(id, _)| *id));
  let over = cursor.is_some_and(|c| world.resource::<UiInput>().opaque.iter().any(|r| r.contains(c)));
  let input = world.resource_mut::<UiInput>();
  input.cursor = cursor;
  input.hovered_changed = input.hovered != hovered;
  input.hovered = hovered;
  input.clicked = if left { hovered } else { None };
  input.right_clicked = if right { hovered } else { None };
  input.over_ui = over || hovered.is_some();
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

fn pad_w(n: &Node) -> f32 { n.style.padding.left + n.style.padding.right + n.style.border.left + n.style.border.right }
fn pad_h(n: &Node) -> f32 { n.style.padding.top + n.style.padding.bottom + n.style.border.top + n.style.border.bottom }

/// Lay out text spans into lines of colored runs.
pub fn layout_spans(spans: &[(String, Color)], size: f32, max_w: Option<f32>) -> Vec<Vec<(String, Color)>> {
  let mut lines: Vec<Vec<(String, Color)>> = vec![Vec::new()];
  let mut line_w = 0.0f32;
  for (s, c) in spans {
    for (pi, para) in s.split('\n').enumerate() {
      if pi > 0 {
        lines.push(Vec::new());
        line_w = 0.0;
      }
      // tokens: words with trailing spaces kept
      let mut token = String::new();
      let flush = |token: &mut String, lines: &mut Vec<Vec<(String, Color)>>, line_w: &mut f32| {
        if token.is_empty() {
          return;
        }
        let tw = text::measure_line(token, size);
        if let Some(mw) = max_w
          && *line_w + tw > mw
          && *line_w > 0.0
        {
          lines.push(Vec::new());
          *line_w = 0.0;
          let t = token.trim_start().to_string();
          *token = t;
        }
        let tw = text::measure_line(token, size);
        lines.last_mut().unwrap().push((std::mem::take(token), *c));
        *line_w += tw;
      };
      let mut prev_space = false;
      for ch in para.chars() {
        let sp = ch == ' ';
        if !sp && prev_space {
          flush(&mut token, &mut lines, &mut line_w);
        }
        token.push(ch);
        prev_space = sp;
      }
      flush(&mut token, &mut lines, &mut line_w);
    }
  }
  lines
}

fn measure_content(n: &Node, avail_inner_w: Option<f32>) -> Vec2 {
  match &n.content {
    Content::Text { spans, size } => {
      let lines = layout_spans(spans, *size, avail_inner_w);
      let w = lines
        .iter()
        .map(|l| l.iter().map(|(s, _)| text::measure_line(s, *size)).sum::<f32>())
        .fold(0.0f32, f32::max);
      Vec2::new(w.ceil(), lines.len() as f32 * text::line_height(*size))
    }
    Content::Image { .. } | Content::None => Vec2::ZERO
  }
}

fn clamp_size(n: &Node, v: f32, horizontal: bool, base: Option<f32>) -> f32 {
  let (mn, mx) = if horizontal { (n.style.min_width, n.style.max_width) } else { (n.style.min_height, n.style.max_height) };
  let mut v = v;
  if let Some(m) = mn.resolve(base) {
    v = v.max(m);
  }
  if let Some(m) = mx.resolve(base) {
    v = v.min(m);
  }
  v
}

/// Measure the outer size of `n` given the parent's inner size (for % resolution)
/// and an optional width constraint for wrapping.
fn measure(n: &Node, parent_w: Option<f32>, parent_h: Option<f32>, avail_w: Option<f32>) -> Vec2 {
  if n.style.hidden {
    return Vec2::ZERO;
  }
  let fixed_w = n.style.width.resolve(parent_w);
  let fixed_h = n.style.height.resolve(parent_h);
  let outer_w_constraint = fixed_w.or(avail_w);
  let inner_avail = outer_w_constraint.map(|w| (w - pad_w(n)).max(0.0));
  let content = measure_content(n, inner_avail);
  let mut cw = content.x;
  let mut ch = content.y;
  let flow: Vec<&Node> = n.children.iter().filter(|c| c.style.absolute.is_none() && !c.style.hidden).collect();
  if !flow.is_empty() {
    let inner_h = fixed_h.map(|h| (h - pad_h(n)).max(0.0));
    let gaps = n.style.gap * (flow.len().saturating_sub(1)) as f32;
    match n.style.dir {
      Dir::Column => {
        let mut w = 0.0f32;
        let mut h = gaps;
        // Percentages are cyclic while shrink-wrapping: measure children as auto.
        let _ = inner_h;
        for c in &flow {
          let s = measure(c, None, None, inner_avail);
          w = w.max(s.x);
          h += s.y;
        }
        cw = cw.max(w);
        ch = ch.max(h);
      }
      Dir::Row => {
        let mut w = gaps;
        let mut h = 0.0f32;
        for c in &flow {
          let s = measure(c, None, None, None);
          w += s.x;
          h = h.max(s.y);
        }
        cw = cw.max(w);
        ch = ch.max(h);
      }
    }
  }
  let w = fixed_w.unwrap_or(cw + pad_w(n));
  let h = fixed_h.unwrap_or(ch + pad_h(n));
  Vec2::new(clamp_size(n, w, true, parent_w), clamp_size(n, h, false, parent_h))
}

struct Ctx<'a> {
  out: &'a mut UiOutput,
  opaque: Vec<Rect>,
  clip: Option<Rect>
}

fn arrange(n: &Node, rect: Rect, ctx: &mut Ctx) {
  if n.style.hidden {
    return;
  }
  let s = &n.style;
  // Background / border
  if s.border.left + s.border.right + s.border.top + s.border.bottom > 0.0 && s.border_color.alpha() > 0.0 {
    let uniform = s.border.left == s.border.right && s.border.left == s.border.top && s.border.left == s.border.bottom;
    if uniform {
      ctx.out.prims.push(UiPrim::Rect { rect, color: s.border_color, radius: s.radius });
      let b = s.border.left;
      let inner = Rect::new(rect.min.x + b, rect.min.y + b, rect.max.x - b, rect.max.y - b);
      let fill = s.bg.unwrap_or(Color::NONE);
      // Punch the interior: draw bg (or nothing if transparent) over the border rect.
      if fill.alpha() > 0.0 {
        ctx.out.prims.push(UiPrim::Rect { rect: inner, color: fill, radius: (s.radius - b).max(0.0) });
      } else {
        // Transparent interior: draw the four edges instead.
        ctx.out.prims.pop();
        edges(ctx, rect, s.border, s.border_color);
      }
    } else {
      if let Some(bg) = s.bg {
        ctx.out.prims.push(UiPrim::Rect { rect, color: bg, radius: s.radius });
      }
      edges(ctx, rect, s.border, s.border_color);
    }
  } else if let Some(bg) = s.bg
    && bg.alpha() > 0.0
  {
    ctx.out.prims.push(UiPrim::Rect { rect, color: bg, radius: s.radius });
  }
  if s.bg.is_some_and(|c| c.alpha() > 0.3) {
    ctx.opaque.push(rect);
  }
  if let Some(id) = n.id {
    let r = match ctx.clip {
      Some(c) => Rect::new(rect.min.x.max(c.min.x), rect.min.y.max(c.min.y), rect.max.x.min(c.max.x), rect.max.y.min(c.max.y)),
      None => rect
    };
    if r.width() > 0.0 && r.height() > 0.0 {
      ctx.out.hits.push((id, r));
    }
  }
  let inner = Rect::new(
    rect.min.x + s.padding.left + s.border.left,
    rect.min.y + s.padding.top + s.border.top,
    rect.max.x - s.padding.right - s.border.right,
    rect.max.y - s.padding.bottom - s.border.bottom
  );
  match &n.content {
    Content::Text { spans, size } => {
      let lines = layout_spans(spans, *size, Some(inner.width().max(1.0) + 0.5));
      let lh = text::line_height(*size);
      let mut y = inner.min.y;
      for line in lines {
        let mut x = inner.min.x;
        for (t, c) in line {
          let w = text::measure_line(&t, *size);
          if !t.trim().is_empty() {
            ctx.out.prims.push(UiPrim::Text { pos: Vec2::new(x, y), text: t, size: *size, color: c });
          }
          x += w;
        }
        y += lh;
      }
    }
    Content::Image { handle, tint } => {
      ctx.out.prims.push(UiPrim::Image { rect: inner, handle: handle.clone(), tint: *tint });
    }
    Content::None => {}
  }
  let prev_clip = ctx.clip;
  if s.clip {
    let c = match prev_clip {
      Some(p) => Rect::new(inner.min.x.max(p.min.x), inner.min.y.max(p.min.y), inner.max.x.min(p.max.x), inner.max.y.min(p.max.y)),
      None => inner
    };
    ctx.clip = Some(c);
    ctx.out.prims.push(UiPrim::Clip(Some(c)));
  }
  layout_children(n, inner, ctx);
  if s.clip {
    ctx.clip = prev_clip;
    ctx.out.prims.push(UiPrim::Clip(prev_clip));
  }
}

fn edges(ctx: &mut Ctx, r: Rect, b: Edges, c: Color) {
  if b.top > 0.0 {
    ctx.out.prims.push(UiPrim::Rect { rect: Rect::new(r.min.x, r.min.y, r.max.x, r.min.y + b.top), color: c, radius: 0.0 });
  }
  if b.bottom > 0.0 {
    ctx.out.prims.push(UiPrim::Rect { rect: Rect::new(r.min.x, r.max.y - b.bottom, r.max.x, r.max.y), color: c, radius: 0.0 });
  }
  if b.left > 0.0 {
    ctx.out.prims.push(UiPrim::Rect { rect: Rect::new(r.min.x, r.min.y, r.min.x + b.left, r.max.y), color: c, radius: 0.0 });
  }
  if b.right > 0.0 {
    ctx.out.prims.push(UiPrim::Rect { rect: Rect::new(r.max.x - b.right, r.min.y, r.max.x, r.max.y), color: c, radius: 0.0 });
  }
}

fn layout_children(n: &Node, inner: Rect, ctx: &mut Ctx) {
  let s = &n.style;
  let (iw, ih) = (inner.width(), inner.height());
  let flow: Vec<&Node> = n.children.iter().filter(|c| c.style.absolute.is_none() && !c.style.hidden).collect();
  let row = s.dir == Dir::Row;
  let main_total = if row { iw } else { ih };
  // Cross sizes first (columns need the width to measure wrapped text heights).
  let mut sizes: Vec<Vec2> = Vec::with_capacity(flow.len());
  for c in &flow {
    let stretch = s.align_items == Align::Stretch;
    if row {
      let m = measure(c, Some(iw), Some(ih), None);
      let w = c.style.width.resolve(Some(iw)).unwrap_or(m.x);
      let h = c.style.height.resolve(Some(ih)).unwrap_or(if stretch { ih } else { measure(c, Some(iw), Some(ih), Some(w)).y });
      sizes.push(Vec2::new(w, clamp_size(c, h, false, Some(ih))));
    } else {
      let w = c.style.width.resolve(Some(iw)).unwrap_or(if stretch { iw } else { measure(c, Some(iw), Some(ih), Some(iw)).x.min(iw) });
      let w = clamp_size(c, w, true, Some(iw));
      let m = measure(c, Some(iw), Some(ih), Some(w));
      let h = c.style.height.resolve(Some(ih)).unwrap_or(m.y);
      sizes.push(Vec2::new(w, clamp_size(c, h, false, Some(ih))));
    }
  }
  let gaps = s.gap * flow.len().saturating_sub(1) as f32;
  let used: f32 = sizes.iter().map(|v| if row { v.x } else { v.y }).sum::<f32>() + gaps;
  let leftover = main_total - used;
  let grow_total: f32 = flow.iter().map(|c| c.style.grow).sum();
  if grow_total > 0.0 {
    for (c, sz) in flow.iter().zip(sizes.iter_mut()) {
      if c.style.grow > 0.0 {
        let extra = leftover * c.style.grow / grow_total;
        if row {
          sz.x = (sz.x + extra).max(0.0);
        } else {
          sz.y = (sz.y + extra).max(0.0);
        }
      }
    }
  } else if leftover < 0.0 && row {
    // Shrink text items in rows so they wrap instead of overflowing.
    let shrinkable: f32 = flow.iter().zip(sizes.iter()).filter(|(c, _)| matches!(c.content, Content::Text { .. })).map(|(_, s)| s.x).sum();
    if shrinkable > 0.0 {
      for (c, sz) in flow.iter().zip(sizes.iter_mut()) {
        if matches!(c.content, Content::Text { .. }) {
          sz.x = (sz.x + leftover * sz.x / shrinkable).max(8.0);
          sz.y = measure(c, Some(iw), Some(ih), Some(sz.x)).y;
        }
      }
    }
  }
  let used: f32 = sizes.iter().map(|v| if row { v.x } else { v.y }).sum::<f32>() + gaps;
  let free = (main_total - used).max(0.0);
  let (mut pos, between) = match s.justify {
    Justify::Start => (0.0, 0.0),
    Justify::Center => (free / 2.0, 0.0),
    Justify::End => (free, 0.0),
    Justify::SpaceBetween => (0.0, if flow.len() > 1 { free / (flow.len() - 1) as f32 } else { 0.0 })
  };
  for (c, sz) in flow.iter().zip(sizes.iter()) {
    let cross_total = if row { ih } else { iw };
    let cross = if row { sz.y } else { sz.x };
    let cross_off = match s.align_items {
      Align::Start | Align::Stretch => 0.0,
      Align::Center => (cross_total - cross) / 2.0,
      Align::End => cross_total - cross
    };
    let (x, y) = if row { (inner.min.x + pos, inner.min.y + cross_off) } else { (inner.min.x + cross_off, inner.min.y + pos) };
    arrange(c, Rect::new(x.round(), y.round(), (x + sz.x).round(), (y + sz.y).round()), ctx);
    pos += (if row { sz.x } else { sz.y }) + s.gap + between;
  }
  // Absolute children relative to the padding box.
  for c in n.children.iter().filter(|c| c.style.absolute.is_some() && !c.style.hidden) {
    let inset = c.style.absolute.unwrap();
    let m = measure(c, Some(iw), Some(ih), c.style.width.resolve(Some(iw)).or(Some(iw)));
    let w = match (inset.left, inset.right, c.style.width.resolve(Some(iw))) {
      (_, _, Some(w)) => w,
      (Some(l), Some(r), None) => iw - l - r,
      _ => m.x
    };
    let m = measure(c, Some(iw), Some(ih), Some(w));
    let h = match (inset.top, inset.bottom, c.style.height.resolve(Some(ih))) {
      (_, _, Some(h)) => h,
      (Some(t), Some(b), None) => ih - t - b,
      _ => m.y
    };
    let x = match (inset.left, inset.right) {
      (Some(l), _) => inner.min.x + l,
      (None, Some(r)) => inner.max.x - r - w,
      _ => inner.min.x
    };
    let y = match (inset.top, inset.bottom) {
      (Some(t), _) => inner.min.y + t,
      (None, Some(b)) => inner.max.y - b - h,
      _ => inner.min.y
    };
    arrange(c, Rect::new(x.round(), y.round(), (x + w).round(), (y + h).round()), ctx);
  }
}

/// Lay out `UiTree` into `UiOutput` (run once per frame before rendering).
pub(crate) fn layout(world: &mut World) {
  let size = world
    .entities_with::<Window>()
    .first()
    .and_then(|e| world.get::<Window>(*e))
    .map_or(Vec2::new(1200.0, 800.0), |w| w.size());
  let layers = std::mem::take(&mut world.resource_mut::<UiTree>().layers);
  let mut out = UiOutput::default();
  let mut ctx = Ctx { out: &mut out, opaque: Vec::new(), clip: None };
  // Layers without insets fill the window; layers with insets are positioned
  // like absolutely-positioned children of the window.
  let screen = Node { children: layers, ..Node::col().w(Val::Px(size.x)).h(Val::Px(size.y)) };
  let mut screen = screen;
  for l in &mut screen.children {
    if l.style.absolute.is_none() {
      l.style.absolute = Some(Inset { left: Some(0.0), top: Some(0.0), right: Some(0.0), bottom: Some(0.0) });
    }
  }
  layout_children(&screen, Rect::new(0.0, 0.0, size.x, size.y), &mut ctx);
  let opaque = std::mem::take(&mut ctx.opaque);
  world.resource_mut::<UiInput>().opaque = opaque;
  *world.resource_mut::<UiOutput>() = out;
}

pub(crate) fn install(world: &mut World) {
  world.init_resource::<UiTree>();
  world.init_resource::<UiOutput>();
  world.init_resource::<UiInput>();
}

/// Size of an image asset in pixels (for UI image nodes).
pub fn image_size(world: &World, h: &Handle<Image>) -> Option<Vec2> {
  world.get_resource::<Assets<Image>>().and_then(|a| a.get(h)).map(|i| i.size_f32())
}


#[cfg(test)]
mod tests {
  use super::*;
  #[test]
  fn overlay_layout() {
    let mut world = World::new();
    install(&mut world);
    world.spawn(Window::default());
    let boxed = Node::col().pad(16.0).min_w(300.0).bg(Color::BLACK).child(Node::text("Paused", 18.0, Color::WHITE)).child(
      Node::row().w(Val::Percent(100.0)).child(Node::text("row", 17.0, Color::WHITE))
    );
    let root = Node::col()
      .w(Val::Percent(100.0))
      .h(Val::Percent(100.0))
      .child(Node::row().grow().child(Node::col().grow()).child(Node::col().w(Val::Percent(30.0)).bg(Color::WHITE)))
      .child(Node::fill_overlay(Color::srgba(0.0, 0.0, 0.0, 0.5)).child(boxed));
    world.resource_mut::<UiTree>().push(root);
    layout(&mut world);
    for p in &world.resource::<UiOutput>().prims {
      println!("{p:?}");
    }
  }
}
