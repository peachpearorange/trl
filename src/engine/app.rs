//! `App`: world + schedules + plugins, driven one frame at a time by the platform loop.

use {super::{ecs::{FromWorld, Resource, World},
             message::{Message, Messages},
             schedule::{IntoScheduleConfigs, IntoSetConfigs, Schedule}},
     std::any::TypeId};

pub trait ScheduleLabel: 'static {}

macro_rules! schedule_labels {
  ($($name:ident),*) => {
    $(
      #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
      pub struct $name;
      impl ScheduleLabel for $name {}
    )*
  };
}

schedule_labels!(PreStartup, Startup, PostStartup, First, PreUpdate, Update, PostUpdate, Last);

pub trait Plugin {
  fn build(&self, app: &mut App);
}

pub trait Plugins<Marker> {
  fn add_to_app(self, app: &mut App);
}

pub struct PluginMarker;

impl<P: Plugin> Plugins<PluginMarker> for P {
  fn add_to_app(self, app: &mut App) { self.build(app); }
}

macro_rules! tuple_plugins {
  ($($p:ident $m:ident),*) => {
    impl<$($p: Plugins<$m>, $m),*> Plugins<($($m,)*)> for ($($p,)*) {
      #[allow(non_snake_case)]
      fn add_to_app(self, app: &mut App) {
        let ($($p,)*) = self;
        $($p.add_to_app(app);)*
      }
    }
  };
}

tuple_plugins!(A MA, B MB);
tuple_plugins!(A MA, B MB, C MC);
tuple_plugins!(A MA, B MB, C MC, D MD);
tuple_plugins!(A MA, B MB, C MC, D MD, E ME);
tuple_plugins!(A MA, B MB, C MC, D MD, E ME, F MF);
tuple_plugins!(A MA, B MB, C MC, D MD, E ME, F MF, G MG);
tuple_plugins!(A MA, B MB, C MC, D MD, E ME, F MF, G MG, H MH);

/// Per-frame hooks run by the engine around the user schedules (message swaps etc.).
#[derive(Default)]
pub(crate) struct FrameHooks(pub Vec<(TypeId, fn(&mut World))>);

impl Resource for FrameHooks {}

pub struct App {
  pub world: World,
  schedules: Vec<(TypeId, Schedule)>,
  started: bool
}

impl Default for App {
  fn default() -> Self { Self::new() }
}

impl App {
  pub fn new() -> Self {
    let mut app = App { world: World::new(), schedules: Vec::new(), started: false };
    for id in [
      TypeId::of::<PreStartup>(),
      TypeId::of::<Startup>(),
      TypeId::of::<PostStartup>(),
      TypeId::of::<First>(),
      TypeId::of::<PreUpdate>(),
      TypeId::of::<Update>(),
      TypeId::of::<PostUpdate>(),
      TypeId::of::<Last>()
    ] {
      app.schedules.push((id, Schedule::default()));
    }
    app.world.init_resource::<FrameHooks>();
    super::install_core(&mut app);
    app
  }

  fn schedule_mut<L: ScheduleLabel>(&mut self) -> &mut Schedule {
    let id = TypeId::of::<L>();
    &mut self.schedules.iter_mut().find(|(i, _)| *i == id).expect("unknown schedule").1
  }

  pub fn add_plugins<M>(&mut self, plugins: impl Plugins<M>) -> &mut Self {
    plugins.add_to_app(self);
    self
  }

  pub fn insert_resource<R: Resource>(&mut self, r: R) -> &mut Self {
    self.world.insert_resource(r);
    self
  }

  pub fn init_resource<R: Resource + FromWorld>(&mut self) -> &mut Self {
    self.world.init_resource::<R>();
    self
  }

  pub fn add_message<T: Message>(&mut self) -> &mut Self {
    register_message::<T>(&mut self.world);
    self
  }

  pub fn add_systems<L: ScheduleLabel, M>(&mut self, _label: L, systems: impl IntoScheduleConfigs<M>) -> &mut Self {
    self.schedule_mut::<L>().add(systems.into_configs());
    self
  }

  pub fn configure_sets<L: ScheduleLabel, M>(&mut self, _label: L, sets: impl IntoSetConfigs<M>) -> &mut Self {
    self.schedule_mut::<L>().configure_sets(sets.into_set_configs());
    self
  }

  pub fn world(&self) -> &World { &self.world }
  pub fn world_mut(&mut self) -> &mut World { &mut self.world }

  fn run_schedule(&mut self, id: TypeId) {
    let idx = self.schedules.iter().position(|(i, _)| *i == id).unwrap();
    let mut sched = std::mem::take(&mut self.schedules[idx].1);
    sched.run(&mut self.world);
    self.schedules[idx].1 = sched;
  }

  /// Advance one frame (startup schedules run on the first call).
  pub fn update(&mut self) {
    if !self.started {
      self.started = true;
      for id in [TypeId::of::<PreStartup>(), TypeId::of::<Startup>(), TypeId::of::<PostStartup>()] {
        self.run_schedule(id);
      }
    }
    for id in [
      TypeId::of::<First>(),
      TypeId::of::<PreUpdate>(),
      TypeId::of::<Update>(),
      TypeId::of::<PostUpdate>(),
      TypeId::of::<Last>()
    ] {
      self.run_schedule(id);
    }
    let hooks: Vec<fn(&mut World)> = self.world.resource::<FrameHooks>().0.iter().map(|(_, f)| *f).collect();
    for h in hooks {
      h(&mut self.world);
    }
    self.world.roll_removed_logs();
  }

  /// Hand the app to the platform event loop (never returns on web).
  pub fn run(&mut self) {
    let app = std::mem::take(self);
    super::platform::run(app);
  }
}

/// Make sure `Messages<T>` exists and is swapped every frame.
pub fn register_message<T: Message>(world: &mut World) {
  world.init_resource::<Messages<T>>();
  let hooks = world.resource_mut::<FrameHooks>();
  let id = TypeId::of::<T>();
  if !hooks.0.iter().any(|(i, _)| *i == id) {
    hooks.0.push((id, |w: &mut World| w.resource_mut::<Messages<T>>().update()));
  }
}
