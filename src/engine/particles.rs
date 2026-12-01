//! CPU particle effects: an `EffectAsset` describes emission and appearance,
//! a `ParticleEffect` component instantiates it at an entity's position.
//! Particles are simulated in world space (they stay put if the emitter moves).

use {super::{assets::{Asset, Assets, Handle},
             ecs::{Component, Entity, World},
             math::{Vec2, Vec3, Vec4},
             render::{DrawItem, DrawKind},
             time::Time,
             transform::{GlobalTransform, InheritedVisibility}},
     rand::{Rng, SeedableRng, rngs::SmallRng},
     std::cell::RefCell};

#[derive(Clone, Debug, Default)]
pub struct Gradient<T> {
  keys: Vec<(f32, T)>
}

impl<T: Copy + std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>> Gradient<T> {
  pub fn new() -> Self { Gradient { keys: Vec::new() } }
  pub fn add_key(&mut self, t: f32, v: T) -> &mut Self {
    self.keys.push((t, v));
    self.keys.sort_by(|a, b| a.0.total_cmp(&b.0));
    self
  }
  pub fn sample(&self, t: f32) -> Option<T> {
    let first = self.keys.first()?;
    if t <= first.0 {
      return Some(first.1);
    }
    for w in self.keys.windows(2) {
      let (t0, v0) = w[0];
      let (t1, v1) = w[1];
      if t <= t1 {
        let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
        return Some(v0 * (1.0 - f) + v1 * f);
      }
    }
    self.keys.last().map(|k| k.1)
  }
}

#[derive(Clone, Copy, Debug)]
pub enum Spawner {
  /// Emit this many particles once, when the effect starts.
  Once(f32),
  /// Emit continuously at this many particles per second.
  Rate(f32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeDimension {
  Surface,
  Volume
}

#[derive(Clone, Debug)]
pub struct EffectAsset {
  pub name: &'static str,
  pub capacity: u32,
  pub spawner: Spawner,
  pub lifetime: (f32, f32),
  /// Spawn offset sphere radius and whether particles start on its surface.
  pub position_radius: f32,
  pub position_dimension: ShapeDimension,
  /// Radial speed range (None = particles don't move).
  pub speed: Option<(f32, f32)>,
  pub color: Gradient<Vec4>,
  /// Particle edge length over normalized age.
  pub size: Gradient<f32>
}

impl Asset for EffectAsset {}

impl EffectAsset {
  pub fn new(capacity: u32, spawner: Spawner) -> Self {
    EffectAsset {
      name: "effect",
      capacity,
      spawner,
      lifetime: (1.0, 1.0),
      position_radius: 0.0,
      position_dimension: ShapeDimension::Volume,
      speed: None,
      color: Gradient::new(),
      size: Gradient::new()
    }
  }
  pub fn with_name(mut self, name: &'static str) -> Self {
    self.name = name;
    self
  }
  pub fn with_lifetime(mut self, min: f32, max: f32) -> Self {
    self.lifetime = (min, max);
    self
  }
  pub fn with_position_sphere(mut self, radius: f32, dim: ShapeDimension) -> Self {
    self.position_radius = radius;
    self.position_dimension = dim;
    self
  }
  pub fn with_radial_speed(mut self, min: f32, max: f32) -> Self {
    self.speed = Some((min, max));
    self
  }
  pub fn with_color(mut self, g: Gradient<Vec4>) -> Self {
    self.color = g;
    self
  }
  pub fn with_size(mut self, g: Gradient<f32>) -> Self {
    self.size = g;
    self
  }
}

/// Instantiates an effect at this entity's global position.
#[derive(Clone, Debug)]
pub struct ParticleEffect {
  pub handle: Handle<EffectAsset>
}

impl Component for ParticleEffect {
  fn on_insert(w: &mut World, e: Entity) { super::render::require_spatial(w, e); }
}

impl ParticleEffect {
  pub fn new(handle: Handle<EffectAsset>) -> Self { ParticleEffect { handle } }
}

#[derive(Clone, Copy)]
struct Particle {
  pos: Vec2,
  vel: Vec2,
  age: f32,
  lifetime: f32
}

#[derive(Default)]
pub(crate) struct ParticleState {
  particles: Vec<Particle>,
  acc: f32,
  started: bool
}

impl Component for ParticleState {}

thread_local! {
  static RNG: RefCell<SmallRng> = RefCell::new(SmallRng::seed_from_u64(0x5EED_1234));
}

fn random_unit_3d(rng: &mut SmallRng) -> Vec3 {
  loop {
    let v = Vec3::new(rng.gen_range(-1.0..1.0), rng.gen_range(-1.0..1.0), rng.gen_range(-1.0..1.0));
    let l = v.length_squared();
    if l > 1e-4 && l <= 1.0 {
      return v / l.sqrt();
    }
  }
}

fn spawn_one(rng: &mut SmallRng, fx: &EffectAsset, origin: Vec2) -> Particle {
  let dir = random_unit_3d(rng);
  let r = match fx.position_dimension {
    ShapeDimension::Surface => fx.position_radius,
    ShapeDimension::Volume => fx.position_radius * rng.r#gen::<f32>().cbrt()
  };
  let offset = dir * r;
  let vel = fx.speed.map_or(Vec2::ZERO, |(a, b)| {
    let s = if b > a { rng.gen_range(a..b) } else { a };
    (dir * s).truncate()
  });
  let (l0, l1) = fx.lifetime;
  let lifetime = if l1 > l0 { rng.gen_range(l0..l1) } else { l0 };
  Particle { pos: origin + offset.truncate(), vel, age: 0.0, lifetime }
}

/// Advance all effects by the frame delta.
pub(crate) fn update(world: &mut World) {
  let dt = world.resource::<Time>().delta_secs();
  let emitters = world.entities_with::<ParticleEffect>();
  for e in emitters {
    if !world.has::<ParticleState>(e) {
      world.insert(e, ParticleState::default());
    }
    let Some(handle) = world.get::<ParticleEffect>(e).map(|p| p.handle.clone()) else { continue };
    let origin = world.get::<GlobalTransform>(e).map_or(Vec2::ZERO, |g| g.translation().truncate());
    let Some(fx) = world.resource::<Assets<EffectAsset>>().get(&handle).cloned() else { continue };
    let Some(state) = world.get_mut_untracked::<ParticleState>(e) else { continue };
    for p in &mut state.particles {
      p.age += dt;
      p.pos += p.vel * dt;
    }
    state.particles.retain(|p| p.age < p.lifetime);
    let to_spawn = match fx.spawner {
      Spawner::Once(n) => {
        if state.started {
          0
        } else {
          state.started = true;
          n.round() as usize
        }
      }
      Spawner::Rate(r) => {
        state.acc += r * dt;
        let n = state.acc.floor();
        state.acc -= n;
        n as usize
      }
    };
    RNG.with(|rng| {
      let rng = &mut *rng.borrow_mut();
      for _ in 0..to_spawn {
        if state.particles.len() >= fx.capacity as usize {
          break;
        }
        state.particles.push(spawn_one(rng, &fx, origin));
      }
    });
  }
}

pub(crate) fn collect(world: &World, out: &mut Vec<DrawItem>) {
  let Some(assets) = world.get_resource::<Assets<EffectAsset>>() else { return };
  for e in world.entities_with::<ParticleState>() {
    if world.get::<InheritedVisibility>(e).is_some_and(|v| !v.0) {
      continue;
    }
    let (Some(state), Some(pe)) = (world.get::<ParticleState>(e), world.get::<ParticleEffect>(e)) else { continue };
    let Some(fx) = assets.get(&pe.handle) else { continue };
    let z = world.get::<GlobalTransform>(e).map_or(0.0, |g| g.translation().z);
    let quads: Vec<(Vec2, f32, [f32; 4])> = state
      .particles
      .iter()
      .filter_map(|p| {
        let t = (p.age / p.lifetime).clamp(0.0, 1.0);
        let c = fx.color.sample(t).unwrap_or(Vec4::ONE);
        let s = fx.size.sample(t).unwrap_or(1.0);
        (s > 0.01 && c.w > 0.002).then_some((p.pos, s, c.to_array()))
      })
      .collect();
    if !quads.is_empty() {
      out.push(DrawItem {
        layers: crate::engine::render::layers_of(world, e),
        z,
        model: super::math::Mat4::IDENTITY,
        kind: DrawKind::Particles(quads)
      });
    }
  }
}

