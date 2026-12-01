//! Particle effects for shots, explosions and splashes, driven by the
//! [`Fx`] events the rules emit.

use {crate::{TILE,
             engine::{particles::{Effect, EmitterId, Gradient, Particles, Spawner},
                      prelude::*},
             world::Fx},
     std::{collections::HashMap, rc::Rc}};

#[allow(clippy::too_many_arguments)]
fn effect(
  capacity: usize,
  spawner: Spawner,
  lifetime: (f32, f32),
  radius: f32,
  surface: bool,
  speed: Option<(f32, f32)>,
  colors: &[(f32, [f32; 4])],
  sizes: &[(f32, f32)]
) -> Rc<Effect> {
  Rc::new(Effect {
    capacity,
    spawner,
    lifetime,
    radius,
    surface,
    speed,
    color: Gradient(colors.iter().map(|&(t, c)| (t, Vec4::from_array(c))).collect()),
    size: Gradient(sizes.to_vec())
  })
}

pub struct Effects {
  gun_bullet: Rc<Effect>,
  bullet_spark: Rc<Effect>,
  explosion: Rc<Effect>,
  laser_beam: Rc<Effect>,
  plasma_bolt: Rc<Effect>,
  scatter_pellet: Rc<Effect>,
  pulse_beam: Rc<Effect>,
  pub particles: Particles,
  /// Bullet id → (emitter, destination, impact pending).
  bullets: HashMap<u64, (EmitterId, Vec2, bool)>
}

const BULLET_SPEED: f32 = 500.0;

/// Tile-space point (cell centre at +0.5) → world.
fn world(p: Vec2) -> Vec2 { p * TILE }
fn cell(x: i32, y: i32) -> Vec2 { world(Vec2::new(x as f32 + 0.5, y as f32 + 0.5)) }

impl Default for Effects {
  fn default() -> Self {
    let (o, r) = (Spawner::Once, Spawner::Rate);
    Effects {
      gun_bullet: effect(16, r(60.0), (0.08, 0.18), 0.0, false, None, &[(0.0, [1.0, 1.0, 0.9, 1.0]), (0.4, [1.0, 0.9, 0.3, 1.0]), (1.0, [1.0, 0.5, 0.0, 0.0])], &[(0.0, 40.0), (1.0, 15.0)]),
      bullet_spark: effect(64, o(28.0), (0.15, 0.30), 2.0, true, Some((120.0, 300.0)), &[(0.0, [1.0, 1.0, 0.8, 1.0]), (0.3, [1.0, 0.6, 0.0, 1.0]), (1.0, [0.5, 0.1, 0.0, 0.0])], &[(0.0, 14.0), (0.4, 8.0), (1.0, 0.0)]),
      explosion: effect(
        1024,
        o(300.0),
        (0.35, 0.80),
        TILE * 2.0,
        false,
        Some((80.0, 500.0)),
        &[(0.0, [1.0, 1.0, 0.5, 1.0]), (0.12, [1.0, 0.6, 0.0, 1.0]), (0.4, [0.9, 0.15, 0.0, 0.9]), (0.75, [0.4, 0.05, 0.0, 0.5]), (1.0, [0.1, 0.0, 0.0, 0.0])],
        &[(0.0, 22.0), (0.3, 16.0), (0.7, 8.0), (1.0, 0.0)]
      ),
      laser_beam: effect(64, o(16.0), (0.15, 0.35), 2.0, true, Some((5.0, 25.0)), &[(0.0, [0.8, 1.0, 1.0, 1.0]), (0.3, [0.0, 0.9, 1.0, 1.0]), (0.7, [0.0, 0.5, 0.8, 0.6]), (1.0, [0.0, 0.2, 0.5, 0.0])], &[(0.0, 18.0), (0.4, 12.0), (1.0, 0.0)]),
      plasma_bolt: effect(64, o(8.0), (0.1, 0.25), 3.0, true, Some((30.0, 80.0)), &[(0.0, [0.7, 1.0, 0.8, 1.0]), (0.3, [0.2, 1.0, 0.3, 1.0]), (0.7, [0.0, 0.6, 0.1, 0.6]), (1.0, [0.0, 0.3, 0.0, 0.0])], &[(0.0, 16.0), (0.3, 12.0), (1.0, 0.0)]),
      scatter_pellet: effect(32, o(3.0), (0.06, 0.12), 1.0, true, Some((15.0, 60.0)), &[(0.0, [1.0, 0.8, 0.6, 1.0]), (0.5, [1.0, 0.3, 0.1, 0.9]), (1.0, [0.5, 0.1, 0.0, 0.0])], &[(0.0, 8.0), (0.5, 5.0), (1.0, 0.0)]),
      pulse_beam: effect(64, o(16.0), (0.2, 0.5), 3.0, true, Some((5.0, 20.0)), &[(0.0, [0.9, 0.7, 1.0, 1.0]), (0.3, [0.7, 0.2, 1.0, 1.0]), (0.7, [0.4, 0.0, 0.7, 0.6]), (1.0, [0.2, 0.0, 0.4, 0.0])], &[(0.0, 22.0), (0.3, 16.0), (1.0, 0.0)]),
      particles: Particles::default(),
      bullets: HashMap::new()
    }
  }
}

impl Effects {
  fn line(&mut self, fx: &Rc<Effect>, a: Vec2, b: Vec2, ttl: f32) {
    let (a, b) = (world(a), world(b));
    let steps = (((b - a).length() / (TILE * 0.5)).ceil() as usize).max(1);
    for i in 0..=steps {
      self.particles.spawn(fx, a.lerp(b, i as f32 / steps as f32), ttl);
    }
  }

  fn path(&mut self, fx: &Rc<Effect>, path: &[(i32, i32)], ttl: f32) {
    for &(x, y) in path.iter().skip(1) {
      self.particles.spawn(fx, cell(x, y), ttl);
    }
  }

  pub fn liquid_splash(&mut self, x: i32, y: i32, p: [f32; 3], s: [f32; 3]) {
    let fx = effect(
      64,
      Spawner::Once(16.0),
      (0.2, 0.5),
      TILE * 0.4,
      true,
      Some((40.0, 120.0)),
      &[(0.0, [s[0], s[1], s[2], 0.9]), (0.4, [p[0], p[1], p[2], 0.7]), (1.0, [p[0] * 0.5, p[1] * 0.5, p[2] * 0.5, 0.0])],
      &[(0.0, 10.0), (0.5, 6.0), (1.0, 0.0)]
    );
    self.particles.spawn(&fx, cell(x, y), 0.8);
  }

  pub fn handle(&mut self, fx: Fx) {
    match fx {
      Fx::Explosion((x, y)) => {
        let e = self.explosion.clone();
        self.particles.spawn(&e, cell(x, y), 2.0);
      }
      Fx::Laser(a, b) => self.line(&self.laser_beam.clone(), a, b, 0.5),
      Fx::Pulse(a, b) => self.line(&self.pulse_beam.clone(), a, b, 0.7),
      Fx::Plasma(path) => {
        let e = self.plasma_bolt.clone();
        self.path(&e, &path, 0.2);
        if let Some(&(x, y)) = path.last() {
          for _ in 0..3 {
            self.particles.spawn(&e, cell(x, y), 0.5);
          }
        }
      }
      Fx::Scatter(paths) => {
        let (pellet, spark) = (self.scatter_pellet.clone(), self.bullet_spark.clone());
        for path in paths {
          self.path(&pellet, &path, 0.25);
          if let Some(&(x, y)) = path.last() {
            self.particles.spawn(&spark, cell(x, y), 0.4);
          }
        }
      }
      Fx::Bullet { id, to, done } => match self.bullets.get_mut(&id) {
        Some(b) => {
          b.1 = world(to);
          b.2 = done;
        }
        None => {
          let e = self.particles.spawn(&self.gun_bullet.clone(), world(to), 60.0);
          self.bullets.insert(id, (e, world(to), done));
        }
      }
    }
  }

  /// Move bullet emitters toward their destinations; spark on impact.
  pub fn update(&mut self, dt: f32) {
    let mut sparks = Vec::new();
    self.bullets.retain(|_, (e, dest, done)| {
      let Some(em) = self.particles.get_mut(*e) else { return false };
      let to = *dest - em.pos;
      let step = BULLET_SPEED * dt;
      if to.length() <= step {
        em.pos = *dest;
        if *done {
          em.ttl = 0.2;
          sparks.push(*dest);
          return false;
        }
      } else {
        em.pos += to.normalize() * step;
      }
      true
    });
    for p in sparks {
      self.particles.spawn(&self.bullet_spark.clone(), p, 0.5);
    }
    self.particles.update(dt);
  }
}
