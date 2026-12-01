//! CPU particles: square sprites emitted from points in world space.

use {super::{gfx::{Pass, Sprite},
             math::{Color, LinearRgba, Vec2, Vec3, Vec4}},
     rand::{Rng, SeedableRng, rngs::SmallRng},
     std::rc::Rc};

/// Piecewise-linear keys over normalized age.
#[derive(Clone, Debug, Default)]
pub struct Gradient<T>(pub Vec<(f32, T)>);

impl<T: Copy + std::ops::Mul<f32, Output = T> + std::ops::Add<Output = T>> Gradient<T> {
  pub fn sample(&self, t: f32) -> Option<T> {
    let first = self.0.first()?;
    if t <= first.0 {
      return Some(first.1);
    }
    for w in self.0.windows(2) {
      let ((t0, v0), (t1, v1)) = (w[0], w[1]);
      if t <= t1 {
        let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
        return Some(v0 * (1.0 - f) + v1 * f);
      }
    }
    self.0.last().map(|k| k.1)
  }
}

#[derive(Clone, Copy, Debug)]
pub enum Spawner {
  /// Emit this many particles once, when the emitter starts.
  Once(f32),
  /// Emit continuously at this many particles per second.
  Rate(f32)
}

#[derive(Clone, Debug)]
pub struct Effect {
  pub capacity: usize,
  pub spawner: Spawner,
  pub lifetime: (f32, f32),
  /// Spawn offset sphere radius; `surface` puts particles on its surface.
  pub radius: f32,
  pub surface: bool,
  /// Radial speed range (None = particles don't move).
  pub speed: Option<(f32, f32)>,
  /// Linear RGBA over normalized age.
  pub color: Gradient<Vec4>,
  /// Edge length over normalized age.
  pub size: Gradient<f32>
}

#[derive(Clone, Copy)]
struct Particle {
  pos: Vec2,
  vel: Vec2,
  age: f32,
  lifetime: f32
}

pub struct Emitter {
  pub effect: Rc<Effect>,
  pub pos: Vec2,
  /// Seconds until the emitter (and its particles) disappear.
  pub ttl: f32,
  particles: Vec<Particle>,
  acc: f32,
  started: bool
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EmitterId(u64);

pub struct Particles {
  emitters: Vec<(EmitterId, Emitter)>,
  next: u64,
  rng: SmallRng
}

impl Default for Particles {
  fn default() -> Self { Particles { emitters: Vec::new(), next: 0, rng: SmallRng::seed_from_u64(0x5EED_1234) } }
}

impl Particles {
  pub fn spawn(&mut self, effect: &Rc<Effect>, pos: Vec2, ttl: f32) -> EmitterId {
    self.next += 1;
    let id = EmitterId(self.next);
    self.emitters.push((id, Emitter { effect: effect.clone(), pos, ttl, particles: Vec::new(), acc: 0.0, started: false }));
    id
  }

  pub fn get_mut(&mut self, id: EmitterId) -> Option<&mut Emitter> { self.emitters.iter_mut().find(|e| e.0 == id).map(|e| &mut e.1) }

  pub fn clear(&mut self) { self.emitters.clear(); }

  pub fn update(&mut self, dt: f32) {
    let rng = &mut self.rng;
    for (_, e) in &mut self.emitters {
      e.ttl -= dt;
      for p in &mut e.particles {
        p.age += dt;
        p.pos += p.vel * dt;
      }
      e.particles.retain(|p| p.age < p.lifetime);
      let n = match e.effect.spawner {
        Spawner::Once(n) if !e.started => n.round() as usize,
        Spawner::Once(_) => 0,
        Spawner::Rate(r) => {
          e.acc += r * dt;
          let n = e.acc.floor();
          e.acc -= n;
          n as usize
        }
      };
      e.started = true;
      for _ in 0..n.min(e.effect.capacity.saturating_sub(e.particles.len())) {
        e.particles.push(spawn_one(rng, &e.effect, e.pos));
      }
    }
    self.emitters.retain(|(_, e)| e.ttl > 0.0);
  }

  pub fn draw(&self, pass: &mut Pass, z: f32) {
    for (_, e) in &self.emitters {
      for p in &e.particles {
        let t = (p.age / p.lifetime).clamp(0.0, 1.0);
        let c = e.effect.color.sample(t).unwrap_or(Vec4::ONE);
        let s = e.effect.size.sample(t).unwrap_or(1.0);
        if s > 0.01 && c.w > 0.002 {
          pass.sprite(z, Sprite::rect(p.pos, Vec2::splat(s), Color::LinearRgba(LinearRgba::new(c.x, c.y, c.z, c.w))));
        }
      }
    }
  }
}

fn spawn_one(rng: &mut SmallRng, fx: &Effect, origin: Vec2) -> Particle {
  let dir = loop {
    let v = Vec3::new(rng.gen_range(-1.0..1.0), rng.gen_range(-1.0..1.0), rng.gen_range(-1.0..1.0));
    let l = v.length_squared();
    if l > 1e-4 && l <= 1.0 {
      break v / l.sqrt();
    }
  };
  let r = if fx.surface { fx.radius } else { fx.radius * rng.r#gen::<f32>().cbrt() };
  let range = |rng: &mut SmallRng, (a, b): (f32, f32)| if b > a { rng.gen_range(a..b) } else { a };
  let vel = fx.speed.map_or(Vec2::ZERO, |s| (dir * range(rng, s)).truncate());
  Particle { pos: origin + (dir * r).truncate(), vel, age: 0.0, lifetime: range(rng, fx.lifetime) }
}
