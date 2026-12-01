//! Transforms, visibility and the parent/child hierarchy.

use {super::{ecs::{Component, Entity, World},
             math::{Mat4, Quat, Vec2, Vec3}},
     std::collections::HashMap};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
  pub translation: Vec3,
  pub rotation: Quat,
  pub scale: Vec3
}

impl Component for Transform {}

impl Default for Transform {
  fn default() -> Self { Transform::IDENTITY }
}

impl Transform {
  pub const IDENTITY: Transform = Transform { translation: Vec3::ZERO, rotation: Quat::IDENTITY, scale: Vec3::ONE };
  pub fn from_translation(t: Vec3) -> Self { Transform { translation: t, ..Self::IDENTITY } }
  pub fn from_xyz(x: f32, y: f32, z: f32) -> Self { Self::from_translation(Vec3::new(x, y, z)) }
  pub fn from_scale(s: Vec3) -> Self { Transform { scale: s, ..Self::IDENTITY } }
  pub fn from_rotation(r: Quat) -> Self { Transform { rotation: r, ..Self::IDENTITY } }
  pub fn with_translation(mut self, t: Vec3) -> Self {
    self.translation = t;
    self
  }
  pub fn with_scale(mut self, s: Vec3) -> Self {
    self.scale = s;
    self
  }
  pub fn with_rotation(mut self, r: Quat) -> Self {
    self.rotation = r;
    self
  }
  pub fn compute_matrix(&self) -> Mat4 { Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation) }
}

/// World-space transform, recomputed each frame from `Transform` + parents.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlobalTransform(pub Mat4);

impl Component for GlobalTransform {}

impl Default for GlobalTransform {
  fn default() -> Self { GlobalTransform(Mat4::IDENTITY) }
}

impl GlobalTransform {
  pub fn translation(&self) -> Vec3 { self.0.w_axis.truncate() }
  pub fn matrix(&self) -> Mat4 { self.0 }
  pub fn compute_transform(&self) -> Transform {
    let (scale, rotation, translation) = self.0.to_scale_rotation_translation();
    Transform { translation, rotation, scale }
  }
  pub fn transform_point(&self, p: Vec3) -> Vec3 { self.0.transform_point3(p) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Visibility {
  #[default]
  Inherited,
  Hidden,
  Visible
}

impl Component for Visibility {}

/// Resolved visibility after inheritance (written by the engine before render).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InheritedVisibility(pub bool);

impl Component for InheritedVisibility {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChildOf(pub Entity);

impl Component for ChildOf {}

impl ChildOf {
  pub fn parent(&self) -> Entity { self.0 }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Children(pub Vec<Entity>);

impl Component for Children {}

impl std::ops::Deref for Children {
  type Target = [Entity];
  fn deref(&self) -> &[Entity] { &self.0 }
}

/// Compute global transforms and inherited visibility for every entity with a `Transform`.
pub fn propagate(world: &mut World) {
  let ents = world.entities_with::<Transform>();
  let mut globals: HashMap<Entity, (GlobalTransform, bool)> = HashMap::with_capacity(ents.len());
  fn resolve(world: &World, e: Entity, memo: &mut HashMap<Entity, (GlobalTransform, bool)>) -> (GlobalTransform, bool) {
    if let Some(v) = memo.get(&e) {
      return *v;
    }
    let local = world.get::<Transform>(e).copied().unwrap_or_default();
    let vis = world.get::<Visibility>(e).copied().unwrap_or_default();
    let (parent_g, parent_vis) = match world.get::<ChildOf>(e) {
      Some(p) if world.contains_entity(p.0) => resolve(world, p.0, memo),
      _ => (GlobalTransform::default(), true)
    };
    let g = GlobalTransform(parent_g.0 * local.compute_matrix());
    let visible = match vis {
      Visibility::Visible => true,
      Visibility::Hidden => false,
      Visibility::Inherited => parent_vis
    };
    memo.insert(e, (g, visible));
    (g, visible)
  }
  for &e in &ents {
    resolve(world, e, &mut globals);
  }
  let tick = world.change_tick;
  for (e, (g, v)) in globals {
    let gcol = world.column_mut::<GlobalTransform>();
    match gcol.index_of(e) {
      Some(i) => {
        if gcol.dense[i] != g {
          gcol.dense[i] = g;
          gcol.ticks[i].changed = tick;
        }
      }
      None => gcol.insert(e, g, tick)
    }
    let vcol = world.column_mut::<InheritedVisibility>();
    match vcol.index_of(e) {
      Some(i) => vcol.dense[i] = InheritedVisibility(v),
      None => vcol.insert(e, InheritedVisibility(v), tick)
    }
  }
}

pub fn vec2_rotate(v: Vec2, angle: f32) -> Vec2 {
  let (s, c) = angle.sin_cos();
  Vec2::new(v.x * c - v.y * s, v.x * s + v.y * c)
}
