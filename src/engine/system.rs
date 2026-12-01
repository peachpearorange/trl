//! System parameters and function systems.

use {super::{commands::{CommandQueue, Commands},
             ecs::{Component, Entity, Resource, Ticks, World, WorldPtr},
             message::{Message, MessageReader, MessageWriter, Messages},
             query::{Query, QueryData, QueryFilter, Single, find_single}},
     std::{any::TypeId,
           marker::PhantomData,
           ops::{Deref, DerefMut}}};

pub use trl_macros::SystemParam;

/// Something a system function can take as an argument.
///
/// # Safety
/// `get_param` hands out references derived from a shared world pointer.
pub unsafe trait SystemParam: Sized {
  type State: 'static;
  type Item<'w, 's>: SystemParam<State = Self::State>;
  fn init_state(world: &mut World) -> Self::State;
  /// Return false to skip the system this frame (e.g. `Single` not matching).
  fn validate(_state: &Self::State, _world: &World) -> bool { true }
  /// # Safety
  /// No other live access may alias what this param borrows.
  unsafe fn get_param<'w, 's>(state: &'s mut Self::State, world: WorldPtr<'w>, ticks: Ticks) -> Self::Item<'w, 's>;
  /// Apply deferred work (commands) after the system ran.
  fn apply(_state: &mut Self::State, _world: &mut World) {}
}

pub type SystemParamItem<'w, 's, P> = <P as SystemParam>::Item<'w, 's>;

// ---------------------------------------------------------------------------
// Res / ResMut
// ---------------------------------------------------------------------------

pub struct Res<'w, T: Resource> {
  value: &'w T,
  changed: u64,
  added: u64,
  last_run: u64
}

impl<'w, T: Resource> Res<'w, T> {
  pub fn is_changed(&self) -> bool { self.changed > self.last_run }
  pub fn is_added(&self) -> bool { self.added > self.last_run }
  pub fn into_inner(self) -> &'w T { self.value }
}

impl<T: Resource> Deref for Res<'_, T> {
  type Target = T;
  fn deref(&self) -> &T { self.value }
}

impl<T: Resource> AsRef<T> for Res<'_, T> {
  fn as_ref(&self) -> &T { self.value }
}

pub struct ResMut<'w, T: Resource> {
  value: &'w mut T,
  changed: &'w mut u64,
  added: u64,
  this_run: u64,
  last_run: u64
}

impl<'w, T: Resource> ResMut<'w, T> {
  pub fn is_changed(&self) -> bool { *self.changed > self.last_run }
  pub fn is_added(&self) -> bool { self.added > self.last_run }
  pub fn set_changed(&mut self) { *self.changed = self.this_run; }
  pub fn bypass_change_detection(&mut self) -> &mut T { self.value }
  pub fn into_inner(self) -> &'w mut T {
    *self.changed = self.this_run;
    self.value
  }
  pub fn reborrow(&mut self) -> ResMut<'_, T> {
    ResMut { value: self.value, changed: self.changed, added: self.added, this_run: self.this_run, last_run: self.last_run }
  }
}

impl<T: Resource + PartialEq> ResMut<'_, T> {
  pub fn set_if_neq(&mut self, v: T) -> bool {
    if *self.value != v {
      *self.value = v;
      self.set_changed();
      true
    } else {
      false
    }
  }
}

impl<T: Resource> Deref for ResMut<'_, T> {
  type Target = T;
  fn deref(&self) -> &T { self.value }
}

impl<T: Resource> DerefMut for ResMut<'_, T> {
  fn deref_mut(&mut self) -> &mut T {
    *self.changed = self.this_run;
    self.value
  }
}

impl<T: Resource> AsRef<T> for ResMut<'_, T> {
  fn as_ref(&self) -> &T { self.value }
}

impl<T: Resource> AsMut<T> for ResMut<'_, T> {
  fn as_mut(&mut self) -> &mut T {
    *self.changed = self.this_run;
    self.value
  }
}

fn missing<T>() -> ! { panic!("system requested missing resource {}", std::any::type_name::<T>()) }

unsafe fn fetch_res<'w, T: Resource>(world: WorldPtr<'w>) -> Option<(&'w mut T, &'w mut u64, u64)> {
  let w = unsafe { world.world_mut() };
  let entry = w.resources.get_mut(&TypeId::of::<T>())?;
  let added = entry.added;
  let changed = &mut entry.changed as *mut u64;
  let value = entry.value.downcast_mut::<T>()? as *mut T;
  Some(unsafe { (&mut *value, &mut *changed, added) })
}

unsafe impl<T: Resource> SystemParam for Res<'_, T> {
  type State = ();
  type Item<'w, 's> = Res<'w, T>;
  fn init_state(_world: &mut World) {}
  fn validate(_: &(), world: &World) -> bool { world.contains_resource::<T>() }
  unsafe fn get_param<'w, 's>(_: &'s mut (), world: WorldPtr<'w>, ticks: Ticks) -> Res<'w, T> {
    let (value, changed, added) = unsafe { fetch_res::<T>(world) }.unwrap_or_else(|| missing::<T>());
    Res { value, changed: *changed, added, last_run: ticks.last_run }
  }
}

unsafe impl<T: Resource> SystemParam for ResMut<'_, T> {
  type State = ();
  type Item<'w, 's> = ResMut<'w, T>;
  fn init_state(_world: &mut World) {}
  fn validate(_: &(), world: &World) -> bool { world.contains_resource::<T>() }
  unsafe fn get_param<'w, 's>(_: &'s mut (), world: WorldPtr<'w>, ticks: Ticks) -> ResMut<'w, T> {
    let (value, changed, added) = unsafe { fetch_res::<T>(world) }.unwrap_or_else(|| missing::<T>());
    ResMut { value, changed, added, this_run: ticks.this_run, last_run: ticks.last_run }
  }
}

unsafe impl<T: Resource> SystemParam for Option<Res<'_, T>> {
  type State = ();
  type Item<'w, 's> = Option<Res<'w, T>>;
  fn init_state(_world: &mut World) {}
  unsafe fn get_param<'w, 's>(_: &'s mut (), world: WorldPtr<'w>, ticks: Ticks) -> Option<Res<'w, T>> {
    unsafe { fetch_res::<T>(world) }.map(|(value, changed, added)| Res { value, changed: *changed, added, last_run: ticks.last_run })
  }
}

unsafe impl<T: Resource> SystemParam for Option<ResMut<'_, T>> {
  type State = ();
  type Item<'w, 's> = Option<ResMut<'w, T>>;
  fn init_state(_world: &mut World) {}
  unsafe fn get_param<'w, 's>(_: &'s mut (), world: WorldPtr<'w>, ticks: Ticks) -> Option<ResMut<'w, T>> {
    unsafe { fetch_res::<T>(world) }
      .map(|(value, changed, added)| ResMut { value, changed, added, this_run: ticks.this_run, last_run: ticks.last_run })
  }
}

// ---------------------------------------------------------------------------
// Local
// ---------------------------------------------------------------------------

pub struct Local<'s, T: 'static>(&'s mut T);

impl<T> Deref for Local<'_, T> {
  type Target = T;
  fn deref(&self) -> &T { self.0 }
}

impl<T> DerefMut for Local<'_, T> {
  fn deref_mut(&mut self) -> &mut T { self.0 }
}

unsafe impl<T: Default + 'static> SystemParam for Local<'_, T> {
  type State = T;
  type Item<'w, 's> = Local<'s, T>;
  fn init_state(_world: &mut World) -> T { T::default() }
  unsafe fn get_param<'w, 's>(state: &'s mut T, _world: WorldPtr<'w>, _ticks: Ticks) -> Local<'s, T> { Local(state) }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

unsafe impl SystemParam for Commands<'_, '_> {
  type State = CommandQueue;
  type Item<'w, 's> = Commands<'w, 's>;
  fn init_state(_world: &mut World) -> CommandQueue { CommandQueue::default() }
  unsafe fn get_param<'w, 's>(state: &'s mut CommandQueue, world: WorldPtr<'w>, _ticks: Ticks) -> Commands<'w, 's> {
    Commands::new(state, world)
  }
  fn apply(state: &mut CommandQueue, world: &mut World) { state.apply(world); }
}

// ---------------------------------------------------------------------------
// Query / Single
// ---------------------------------------------------------------------------

unsafe impl<D: QueryData + 'static, F: QueryFilter + 'static> SystemParam for Query<'_, '_, D, F> {
  type State = ();
  type Item<'w, 's> = Query<'w, 's, D, F>;
  fn init_state(_world: &mut World) {}
  unsafe fn get_param<'w, 's>(_: &'s mut (), world: WorldPtr<'w>, ticks: Ticks) -> Query<'w, 's, D, F> {
    Query::new(world, ticks)
  }
}

unsafe impl<D: QueryData + 'static, F: QueryFilter + 'static> SystemParam for Single<'_, D, F> {
  type State = ();
  type Item<'w, 's> = Single<'w, D, F>;
  fn init_state(_world: &mut World) {}
  fn validate(_: &(), world: &World) -> bool {
    find_single::<D, F>(world, Ticks { last_run: 0, this_run: world.change_tick }).is_some()
  }
  unsafe fn get_param<'w, 's>(_: &'s mut (), world: WorldPtr<'w>, ticks: Ticks) -> Single<'w, D, F> {
    let e = find_single::<D, F>(unsafe { world.world() }, ticks).expect("Single validated");
    let state = D::init_state(unsafe { world.world() });
    Single::new(unsafe { D::fetch(&state, e, ticks) })
  }
}

// ---------------------------------------------------------------------------
// Messages
// ---------------------------------------------------------------------------

unsafe impl<T: Message> SystemParam for MessageReader<'_, '_, T> {
  type State = u64;
  type Item<'w, 's> = MessageReader<'w, 's, T>;
  fn init_state(world: &mut World) -> u64 {
    super::app::register_message::<T>(world);
    0
  }
  unsafe fn get_param<'w, 's>(state: &'s mut u64, world: WorldPtr<'w>, _ticks: Ticks) -> MessageReader<'w, 's, T> {
    let w = unsafe { world.world() };
    MessageReader::new(w.resource::<Messages<T>>(), state)
  }
}

unsafe impl<T: Message> SystemParam for MessageWriter<'_, T> {
  type State = ();
  type Item<'w, 's> = MessageWriter<'w, T>;
  fn init_state(world: &mut World) { super::app::register_message::<T>(world); }
  unsafe fn get_param<'w, 's>(_: &'s mut (), world: WorldPtr<'w>, _ticks: Ticks) -> MessageWriter<'w, T> {
    let w = unsafe { world.world_mut() };
    MessageWriter::new(w.resource_mut::<Messages<T>>())
  }
}

/// Entities that lost component `T` since this system last read.
pub struct RemovedComponents<'w, 's, T: Component> {
  world: &'w World,
  cursor: &'s mut u64,
  _p: PhantomData<T>
}

impl<T: Component> RemovedComponents<'_, '_, T> {
  pub fn read(&mut self) -> impl Iterator<Item = Entity> + '_ {
    let log = self.world.removed.get(&TypeId::of::<T>());
    let start = *self.cursor;
    let items: Vec<Entity> = log
      .map(|l| l.entries.iter().filter(|(s, _)| *s >= start).map(|(_, e)| *e).collect())
      .unwrap_or_default();
    *self.cursor = log.map_or(start, |l| l.next_seq);
    items.into_iter()
  }
}

unsafe impl<T: Component> SystemParam for RemovedComponents<'_, '_, T> {
  type State = u64;
  type Item<'w, 's> = RemovedComponents<'w, 's, T>;
  fn init_state(_world: &mut World) -> u64 { 0 }
  unsafe fn get_param<'w, 's>(state: &'s mut u64, world: WorldPtr<'w>, _ticks: Ticks) -> RemovedComponents<'w, 's, T> {
    RemovedComponents { world: unsafe { world.world() }, cursor: state, _p: PhantomData }
  }
}

// ---------------------------------------------------------------------------
// Tuples of params
// ---------------------------------------------------------------------------

macro_rules! tuple_param {
  ($($p:ident $i:tt),*) => {
    unsafe impl<$($p: SystemParam),*> SystemParam for ($($p,)*) {
      type State = ($($p::State,)*);
      type Item<'w, 's> = ($($p::Item<'w, 's>,)*);
      #[allow(unused_variables)]
      fn init_state(world: &mut World) -> Self::State { ($($p::init_state(world),)*) }
      #[allow(unused_variables)]
      fn validate(state: &Self::State, world: &World) -> bool { true $(&& $p::validate(&state.$i, world))* }
      #[allow(unused_variables, clippy::unused_unit)]
      unsafe fn get_param<'w, 's>(state: &'s mut Self::State, world: WorldPtr<'w>, ticks: Ticks) -> Self::Item<'w, 's> {
        #[allow(unused_unsafe)]
        unsafe { ($($p::get_param(&mut state.$i, world, ticks),)*) }
      }
      #[allow(unused_variables)]
      fn apply(state: &mut Self::State, world: &mut World) { $($p::apply(&mut state.$i, world);)* }
    }
  };
}

tuple_param!();
tuple_param!(A 0);
tuple_param!(A 0, B 1);
tuple_param!(A 0, B 1, C 2);
tuple_param!(A 0, B 1, C 2, D 3);
tuple_param!(A 0, B 1, C 2, D 3, E 4);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12, N 13);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12, N 13, O 14);
tuple_param!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12, N 13, O 14, P 15);

// ---------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------

pub trait System<Out>: 'static {
  fn initialize(&mut self, world: &mut World);
  /// Returns `None` when parameter validation skipped the system.
  fn run(&mut self, world: &mut World) -> Option<Out>;
  fn name(&self) -> &'static str;
}

pub type BoxedSystem<Out = ()> = Box<dyn System<Out>>;

pub trait IntoSystem<Out, Marker>: Sized + 'static {
  fn into_system(self) -> BoxedSystem<Out>;
  /// Identity used as an ordering label (`.after(some_fn)`).
  fn label_id() -> TypeId { TypeId::of::<Self>() }
}

pub struct FunctionSystem<P: SystemParam, F> {
  func: F,
  state: Option<P::State>,
  last_run: u64,
  name: &'static str
}

/// Functions callable with system params. Implemented for `Fn(P0..Pn) -> Out`.
pub trait SystemParamFunction<Marker>: 'static {
  type Param: SystemParam;
  type Out;
  fn call(&mut self, p: SystemParamItem<'_, '_, Self::Param>) -> Self::Out;
}

macro_rules! impl_fn {
  ($($p:ident),*) => {
    #[allow(non_snake_case)]
    impl<Out: 'static, Func: 'static, $($p: SystemParam),*> SystemParamFunction<fn($($p,)*) -> Out> for Func
    where
      Func: FnMut($($p),*) -> Out + FnMut($(SystemParamItem<$p>),*) -> Out
    {
      type Param = ($($p,)*);
      type Out = Out;
      #[allow(clippy::unused_unit)]
      fn call(&mut self, p: SystemParamItem<'_, '_, ($($p,)*)>) -> Out {
        fn call_inner<Out, $($p),*>(mut f: impl FnMut($($p),*) -> Out, $($p: $p),*) -> Out { f($($p),*) }
        let ($($p,)*) = p;
        call_inner(self, $($p),*)
      }
    }
  };
}

impl_fn!();
impl_fn!(P0);
impl_fn!(P0, P1);
impl_fn!(P0, P1, P2);
impl_fn!(P0, P1, P2, P3);
impl_fn!(P0, P1, P2, P3, P4);
impl_fn!(P0, P1, P2, P3, P4, P5);
impl_fn!(P0, P1, P2, P3, P4, P5, P6);
impl_fn!(P0, P1, P2, P3, P4, P5, P6, P7);
impl_fn!(P0, P1, P2, P3, P4, P5, P6, P7, P8);
impl_fn!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9);
impl_fn!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10);
impl_fn!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11);
impl_fn!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11, P12);
impl_fn!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11, P12, P13);
impl_fn!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11, P12, P13, P14);
impl_fn!(P0, P1, P2, P3, P4, P5, P6, P7, P8, P9, P10, P11, P12, P13, P14, P15);

pub struct IsFunctionSystem;

impl<Marker: 'static, F> IntoSystem<F::Out, (IsFunctionSystem, Marker)> for F
where
  F: SystemParamFunction<Marker>
{
  fn into_system(self) -> BoxedSystem<F::Out> {
    Box::new(FunctionSystem::<F::Param, (F, PhantomData<fn() -> Marker>)> {
      func: (self, PhantomData),
      state: None,
      last_run: 0,
      name: std::any::type_name::<F>()
    })
  }
}

impl<Marker: 'static, F> System<F::Out> for FunctionSystem<F::Param, (F, PhantomData<fn() -> Marker>)>
where
  F: SystemParamFunction<Marker>
{
  fn initialize(&mut self, world: &mut World) {
    if self.state.is_none() {
      self.state = Some(<F::Param as SystemParam>::init_state(world));
    }
  }

  fn run(&mut self, world: &mut World) -> Option<F::Out> {
    self.initialize(world);
    let state = self.state.as_mut().unwrap();
    if !<F::Param as SystemParam>::validate(state, world) {
      return None;
    }
    let this_run = world.increment_change_tick();
    let ticks = Ticks { last_run: self.last_run, this_run };
    let out = {
      let ptr = WorldPtr::new(world);
      let params = unsafe { <F::Param as SystemParam>::get_param(state, ptr, ticks) };
      self.func.0.call(params)
    };
    self.last_run = this_run;
    <F::Param as SystemParam>::apply(state, world);
    Some(out)
  }

  fn name(&self) -> &'static str { self.name }
}

/// Exclusive systems: `fn(&mut World)`.
pub struct IsExclusiveSystem;

pub struct ExclusiveSystem<F> {
  func: F,
  name: &'static str
}

impl<Out: 'static, F: FnMut(&mut World) -> Out + 'static> IntoSystem<Out, IsExclusiveSystem> for F {
  fn into_system(self) -> BoxedSystem<Out> {
    Box::new(ExclusiveSystem { func: self, name: std::any::type_name::<F>() })
  }
}

impl<Out: 'static, F: FnMut(&mut World) -> Out + 'static> System<Out> for ExclusiveSystem<F> {
  fn initialize(&mut self, _world: &mut World) {}
  fn run(&mut self, world: &mut World) -> Option<Out> {
    world.increment_change_tick();
    Some((self.func)(world))
  }
  fn name(&self) -> &'static str { self.name }
}

/// Run a one-off system against the world (used by tooling / tests).
pub fn run_system_once<Out: 'static, M>(world: &mut World, s: impl IntoSystem<Out, M>) -> Option<Out> {
  let mut sys = s.into_system();
  sys.initialize(world);
  sys.run(world)
}

