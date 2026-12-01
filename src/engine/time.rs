//! Frame time and simple timers.

use {super::ecs::Resource,
     std::time::Duration};

#[derive(Default)]
pub struct Time {
  delta: Duration,
  elapsed: Duration
}

impl Resource for Time {}

impl Time {
  pub fn delta(&self) -> Duration { self.delta }
  pub fn delta_secs(&self) -> f32 { self.delta.as_secs_f32() }
  pub fn elapsed(&self) -> Duration { self.elapsed }
  pub fn elapsed_secs(&self) -> f32 { self.elapsed.as_secs_f32() }
  pub(crate) fn advance(&mut self, dt: Duration) {
    // Clamp huge gaps (tab switching) so animations don't jump.
    let dt = dt.min(Duration::from_millis(250));
    self.delta = dt;
    self.elapsed += dt;
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerMode {
  Once,
  Repeating
}

#[derive(Clone, Debug)]
pub struct Timer {
  duration: Duration,
  elapsed: Duration,
  mode: TimerMode,
  finished: bool,
  just_finished: bool
}

impl Timer {
  pub fn new(duration: Duration, mode: TimerMode) -> Self {
    Timer { duration, elapsed: Duration::ZERO, mode, finished: false, just_finished: false }
  }
  pub fn from_seconds(secs: f32, mode: TimerMode) -> Self { Self::new(Duration::from_secs_f32(secs), mode) }
  pub fn tick(&mut self, dt: Duration) -> &Self {
    self.just_finished = false;
    if self.finished && self.mode == TimerMode::Once {
      return self;
    }
    self.elapsed += dt;
    if self.elapsed >= self.duration {
      self.just_finished = true;
      match self.mode {
        TimerMode::Once => {
          self.finished = true;
          self.elapsed = self.duration;
        }
        TimerMode::Repeating => {
          if self.duration.is_zero() {
            self.elapsed = Duration::ZERO;
          } else {
            while self.elapsed >= self.duration {
              self.elapsed -= self.duration;
            }
          }
        }
      }
    }
    self
  }
  pub fn just_finished(&self) -> bool { self.just_finished }
  pub fn is_finished(&self) -> bool { self.finished }
  pub fn finished(&self) -> bool { self.finished }
  pub fn reset(&mut self) {
    self.elapsed = Duration::ZERO;
    self.finished = false;
    self.just_finished = false;
  }
  pub fn fraction(&self) -> f32 {
    if self.duration.is_zero() { 1.0 } else { self.elapsed.as_secs_f32() / self.duration.as_secs_f32() }
  }
  pub fn elapsed_secs(&self) -> f32 { self.elapsed.as_secs_f32() }
}

/// Monotonic clock usable on both web and native.
pub fn now_secs() -> f64 {
  #[cfg(target_arch = "wasm32")]
  {
    web_sys::window().and_then(|w| w.performance()).map_or(0.0, |p| p.now() / 1000.0)
  }
  #[cfg(not(target_arch = "wasm32"))]
  {
    use std::sync::OnceLock;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
  }
}

/// Wall-clock milliseconds since the Unix epoch.
pub fn unix_millis() -> u128 {
  #[cfg(target_arch = "wasm32")]
  {
    js_sys::Date::now() as u128
  }
  #[cfg(not(target_arch = "wasm32"))]
  {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
  }
}
