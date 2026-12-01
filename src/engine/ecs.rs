//! Minimal single-threaded ECS: sparse-set component storage, resources and
//! change ticks. The API mirrors the subset of `bevy_ecs` the game uses so
//! gameplay systems stay written as plain functions over `Query` / `Res`.

use std::{any::{Any, TypeId},
          collections::HashMap,
          marker::PhantomData};

pub use trl_macros::{Component, Resource};

/// Marker for types storable on entities. Derive with `#[derive(Component)]`.
pub trait Component: 'static {
  /// Called after the component is inserted; used to add "required" components.
  fn on_insert(_world: &mut World, _e: Entity) {}
}

/// Marker for singleton world data. Derive with `#[derive(Resource)]`.
pub trait Resource: 'static {}

/// Generational entity id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Entity {
  index: u32,
  generation: u32
}

impl Entity {
  pub const PLACEHOLDER: Entity = Entity { index: u32::MAX, generation: 0 };
  pub fn index(&self) -> u32 { self.index }
  pub fn generation(&self) -> u32 { self.generation }
  /// Packed 64-bit form (generation in the high bits).
  pub fn to_bits(&self) -> u64 { (u64::from(self.generation) << 32) | u64::from(self.index) }
}

impl std::fmt::Debug for Entity {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}v{}", self.index, self.generation)
  }
}

impl std::fmt::Display for Entity {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{self:?}") }
}

#[derive(Default)]
pub(crate) struct Entities {
  generations: Vec<u32>,
  alive: Vec<bool>,
  free: Vec<u32>,
  count: usize
}

impl Entities {
  pub(crate) fn alloc(&mut self) -> Entity {
    self.count += 1;
    if let Some(index) = self.free.pop() {
      self.alive[index as usize] = true;
      Entity { index, generation: self.generations[index as usize] }
    } else {
      let index = self.generations.len() as u32;
      self.generations.push(0);
      self.alive.push(true);
      Entity { index, generation: 0 }
    }
  }

  pub(crate) fn free(&mut self, e: Entity) -> bool {
    if self.contains(e) {
      let i = e.index as usize;
      self.alive[i] = false;
      self.generations[i] = self.generations[i].wrapping_add(1);
      self.free.push(e.index);
      self.count -= 1;
      true
    } else {
      false
    }
  }

  pub(crate) fn contains(&self, e: Entity) -> bool {
    let i = e.index as usize;
    i < self.alive.len() && self.alive[i] && self.generations[i] == e.generation
  }

  pub(crate) fn iter(&self) -> impl Iterator<Item = Entity> + '_ {
    self
      .alive
      .iter()
      .enumerate()
      .filter(|(_, a)| **a)
      .map(|(i, _)| Entity { index: i as u32, generation: self.generations[i] })
  }

  pub(crate) fn len(&self) -> usize { self.count }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ComponentTicks {
  pub added: u64,
  pub changed: u64
}

/// The tick window a system sees: changes newer than `last_run` are "new".
#[derive(Clone, Copy, Debug, Default)]
pub struct Ticks {
  pub last_run: u64,
  pub this_run: u64
}

impl Ticks {
  pub fn is_new(&self, tick: u64) -> bool { tick > self.last_run }
}

/// Dense storage for one component type, indexed by a sparse entity map.
pub struct Column<T> {
  pub(crate) dense: Vec<T>,
  pub(crate) ticks: Vec<ComponentTicks>,
  pub(crate) entities: Vec<Entity>,
  sparse: Vec<u32>
}

impl<T> Default for Column<T> {
  fn default() -> Self {
    Self { dense: Vec::new(), ticks: Vec::new(), entities: Vec::new(), sparse: Vec::new() }
  }
}

impl<T> Column<T> {
  #[inline]
  pub(crate) fn index_of(&self, e: Entity) -> Option<usize> {
    let i = *self.sparse.get(e.index as usize)?;
    (i != u32::MAX && self.entities[i as usize] == e).then_some(i as usize)
  }

  /// Insert or replace. Replacement keeps the `added` tick (bevy semantics).
  pub(crate) fn insert(&mut self, e: Entity, value: T, tick: u64) {
    if let Some(i) = self.index_of(e) {
      self.dense[i] = value;
      self.ticks[i].changed = tick;
    } else {
      let idx = e.index as usize;
      if self.sparse.len() <= idx {
        self.sparse.resize(idx + 1, u32::MAX);
      }
      self.sparse[idx] = self.dense.len() as u32;
      self.dense.push(value);
      self.ticks.push(ComponentTicks { added: tick, changed: tick });
      self.entities.push(e);
    }
  }

  pub(crate) fn remove(&mut self, e: Entity) -> Option<T> {
    let i = self.index_of(e)?;
    let last = self.dense.len() - 1;
    self.sparse[e.index as usize] = u32::MAX;
    if i != last {
      let moved = self.entities[last];
      self.sparse[moved.index as usize] = i as u32;
    }
    self.entities.swap_remove(i);
    self.ticks.swap_remove(i);
    Some(self.dense.swap_remove(i))
  }
}

pub(crate) trait AnyColumn: Any {
  fn remove_dyn(&mut self, e: Entity) -> bool;
  fn as_any(&self) -> &dyn Any;
  fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: 'static> AnyColumn for Column<T> {
  fn remove_dyn(&mut self, e: Entity) -> bool { self.remove(e).is_some() }
  fn as_any(&self) -> &dyn Any { self }
  fn as_any_mut(&mut self) -> &mut dyn Any { self }
}

pub(crate) struct ResourceEntry {
  pub(crate) value: Box<dyn Any>,
  pub(crate) added: u64,
  pub(crate) changed: u64
}

/// Removal log per component type, read by `RemovedComponents<T>`.
#[derive(Default)]
pub(crate) struct RemovedLog {
  /// (sequence number, entity)
  pub(crate) entries: Vec<(u64, Entity)>,
  pub(crate) next_seq: u64,
  /// Sequence at the start of the previous frame; older entries are dropped.
  pub(crate) prev_frame_start: u64,
  pub(crate) frame_start: u64
}

pub struct World {
  pub(crate) entities: Entities,
  pub(crate) columns: HashMap<TypeId, Box<dyn AnyColumn>>,
  pub(crate) resources: HashMap<TypeId, ResourceEntry>,
  pub(crate) removed: HashMap<TypeId, RemovedLog>,
  pub(crate) change_tick: u64
}

impl Default for World {
  fn default() -> Self { Self::new() }
}

impl World {
  pub fn new() -> Self {
    World {
      entities: Entities::default(),
      columns: HashMap::new(),
      resources: HashMap::new(),
      removed: HashMap::new(),
      change_tick: 1
    }
  }

  pub fn change_tick(&self) -> u64 { self.change_tick }

  pub(crate) fn increment_change_tick(&mut self) -> u64 {
    self.change_tick += 1;
    self.change_tick
  }

  // ---------------------------------------------------------------- entities

  pub fn spawn_empty(&mut self) -> EntityWorldMut<'_> {
    let e = self.entities.alloc();
    EntityWorldMut { world: self, entity: e }
  }

  pub fn spawn<B: crate::engine::commands::Bundle>(&mut self, bundle: B) -> EntityWorldMut<'_> {
    let e = self.entities.alloc();
    let tick = self.change_tick;
    bundle.insert_into(self, e, tick);
    EntityWorldMut { world: self, entity: e }
  }

  pub(crate) fn alloc_entity(&mut self) -> Entity { self.entities.alloc() }

  pub fn contains_entity(&self, e: Entity) -> bool { self.entities.contains(e) }

  pub fn entity_mut(&mut self, e: Entity) -> EntityWorldMut<'_> {
    EntityWorldMut { world: self, entity: e }
  }

  pub fn get_entity_mut(&mut self, e: Entity) -> Option<EntityWorldMut<'_>> {
    self.entities.contains(e).then(|| EntityWorldMut { world: self, entity: e })
  }

  pub fn iter_entities(&self) -> Vec<Entity> { self.entities.iter().collect() }

  pub fn entity_count(&self) -> usize { self.entities.len() }

  /// Despawn an entity and (recursively) its children.
  pub fn despawn(&mut self, e: Entity) -> bool {
    if !self.entities.contains(e) {
      return false;
    }
    if let Some(children) = self.get::<crate::engine::transform::Children>(e).map(|c| c.0.clone()) {
      for c in children {
        self.despawn(c);
      }
    }
    if let Some(parent) = self.get::<crate::engine::transform::ChildOf>(e).map(|c| c.0)
      && let Some(ch) = self.get_mut_untracked::<crate::engine::transform::Children>(parent)
    {
      ch.0.retain(|c| *c != e);
    }
    let types: Vec<TypeId> = self.columns.keys().copied().collect();
    for t in types {
      let removed = self.columns.get_mut(&t).is_some_and(|c| c.remove_dyn(e));
      if removed {
        self.log_removed(t, e);
      }
    }
    self.entities.free(e)
  }

  pub(crate) fn log_removed(&mut self, t: TypeId, e: Entity) {
    let log = self.removed.entry(t).or_default();
    let seq = log.next_seq;
    log.next_seq += 1;
    log.entries.push((seq, e));
  }

  /// Called once per frame: drop removal records older than one frame.
  pub(crate) fn roll_removed_logs(&mut self) {
    for log in self.removed.values_mut() {
      log.prev_frame_start = log.frame_start;
      log.frame_start = log.next_seq;
      let keep_from = log.prev_frame_start;
      log.entries.retain(|(s, _)| *s >= keep_from);
    }
  }

  // ---------------------------------------------------------------- columns

  pub(crate) fn column<T: 'static>(&self) -> Option<&Column<T>> {
    self.columns.get(&TypeId::of::<T>()).and_then(|c| c.as_any().downcast_ref::<Column<T>>())
  }

  pub(crate) fn column_mut<T: 'static>(&mut self) -> &mut Column<T> {
    self
      .columns
      .entry(TypeId::of::<T>())
      .or_insert_with(|| Box::new(Column::<T>::default()))
      .as_any_mut()
      .downcast_mut::<Column<T>>()
      .unwrap()
  }

  /// Raw pointer to the column for `T`, or null if no entity ever had `T`.
  pub(crate) fn column_ptr<T: 'static>(&self) -> *mut Column<T> {
    match self.columns.get(&TypeId::of::<T>()) {
      Some(c) => {
        let any: &dyn Any = c.as_any();
        any.downcast_ref::<Column<T>>().map_or(std::ptr::null_mut(), |c| c as *const Column<T> as *mut Column<T>)
      }
      None => std::ptr::null_mut()
    }
  }


  pub fn insert<C: Component>(&mut self, e: Entity, c: C) {
    if self.entities.contains(e) {
      let tick = self.change_tick;
      self.column_mut::<C>().insert(e, c, tick);
      C::on_insert(self, e);
    }
  }

  /// Insert `C` only if the entity doesn't have one yet.
  pub fn insert_if_new<C: Component>(&mut self, e: Entity, c: impl FnOnce() -> C) {
    if self.entities.contains(e) && !self.has::<C>(e) {
      self.insert(e, c());
    }
  }

  pub fn remove<C: Component>(&mut self, e: Entity) -> Option<C> {
    let r = self.column_mut::<C>().remove(e);
    if r.is_some() {
      self.log_removed(TypeId::of::<C>(), e);
    }
    r
  }

  pub fn get<C: Component>(&self, e: Entity) -> Option<&C> {
    let col = self.column::<C>()?;
    col.index_of(e).map(|i| &col.dense[i])
  }

  pub fn get_mut<C: Component>(&mut self, e: Entity) -> Option<Mut<'_, C>> {
    let tick = self.change_tick;
    let col = self.column_mut::<C>();
    let i = col.index_of(e)?;
    let ticks = &mut col.ticks[i] as *mut ComponentTicks;
    Some(Mut { value: &mut col.dense[i], ticks: unsafe { &mut *ticks }, this_run: tick, last_run: 0 })
  }

  pub(crate) fn get_mut_untracked<C: Component>(&mut self, e: Entity) -> Option<&mut C> {
    let col = self.column_mut::<C>();
    let i = col.index_of(e)?;
    Some(&mut col.dense[i])
  }

  pub fn has<C: Component>(&self, e: Entity) -> bool { self.get::<C>(e).is_some() }

  // ---------------------------------------------------------------- resources

  pub fn insert_resource<R: Resource>(&mut self, r: R) {
    let tick = self.change_tick;
    match self.resources.get_mut(&TypeId::of::<R>()) {
      Some(entry) => {
        entry.value = Box::new(r);
        entry.changed = tick;
      }
      None => {
        self.resources.insert(TypeId::of::<R>(), ResourceEntry { value: Box::new(r), added: tick, changed: tick });
      }
    }
  }

  pub fn init_resource<R: Resource + FromWorld>(&mut self) {
    if !self.contains_resource::<R>() {
      let r = R::from_world(self);
      self.insert_resource(r);
    }
  }

  pub fn remove_resource<R: Resource>(&mut self) -> Option<R> {
    self.resources.remove(&TypeId::of::<R>()).and_then(|e| e.value.downcast::<R>().ok()).map(|b| *b)
  }

  pub fn contains_resource<R: Resource>(&self) -> bool { self.resources.contains_key(&TypeId::of::<R>()) }

  pub fn get_resource<R: Resource>(&self) -> Option<&R> {
    self.resources.get(&TypeId::of::<R>()).and_then(|e| e.value.downcast_ref::<R>())
  }

  pub fn get_resource_mut<R: Resource>(&mut self) -> Option<&mut R> {
    let tick = self.change_tick;
    self.resources.get_mut(&TypeId::of::<R>()).and_then(|e| {
      e.changed = tick;
      e.value.downcast_mut::<R>()
    })
  }

  pub fn resource<R: Resource>(&self) -> &R {
    self.get_resource::<R>().unwrap_or_else(|| panic!("missing resource {}", std::any::type_name::<R>()))
  }

  pub fn resource_mut<R: Resource>(&mut self) -> &mut R {
    self.get_resource_mut::<R>().unwrap_or_else(|| panic!("missing resource {}", std::any::type_name::<R>()))
  }

  /// Temporarily remove a resource to get `&mut World` and `&mut R` at once.
  pub fn resource_scope<R: Resource, U>(&mut self, f: impl FnOnce(&mut World, &mut R) -> U) -> U {
    let mut entry = self
      .resources
      .remove(&TypeId::of::<R>())
      .unwrap_or_else(|| panic!("missing resource {}", std::any::type_name::<R>()));
    let r = entry.value.downcast_mut::<R>().unwrap();
    let out = f(self, r);
    entry.changed = self.change_tick;
    self.resources.insert(TypeId::of::<R>(), entry);
    out
  }

  /// Iterate entities that have component `C` (by value snapshot of ids).
  pub fn entities_with<C: Component>(&self) -> Vec<Entity> {
    self.column::<C>().map(|c| c.entities.clone()).unwrap_or_default()
  }
}

/// Construct a resource from the world (blanket for `Default`).
pub trait FromWorld {
  fn from_world(world: &mut World) -> Self;
}

impl<T: Default> FromWorld for T {
  fn from_world(_world: &mut World) -> Self { T::default() }
}

/// Direct world access to one entity (used by `Commands::queue` closures).
pub struct EntityWorldMut<'w> {
  pub(crate) world: &'w mut World,
  pub(crate) entity: Entity
}

impl<'w> EntityWorldMut<'w> {
  pub fn id(&self) -> Entity { self.entity }
  pub fn get<C: Component>(&self) -> Option<&C> { self.world.get::<C>(self.entity) }
  pub fn get_mut<C: Component>(&mut self) -> Option<Mut<'_, C>> { self.world.get_mut::<C>(self.entity) }
  pub fn insert<B: crate::engine::commands::Bundle>(&mut self, b: B) -> &mut Self {
    if self.world.contains_entity(self.entity) {
      let tick = self.world.change_tick;
      b.insert_into(self.world, self.entity, tick);
    }
    self
  }
  pub fn remove<B: crate::engine::commands::Bundle>(&mut self) -> &mut Self {
    B::remove_from(self.world, self.entity);
    self
  }
  pub fn contains<C: Component>(&self) -> bool { self.world.has::<C>(self.entity) }
  pub fn world(&self) -> &World { self.world }
  pub fn world_mut(&mut self) -> &mut World { self.world }
  pub fn despawn(self) { self.world.despawn(self.entity); }
}

/// Mutable component/resource access that records a change tick on write.
pub struct Mut<'a, T: ?Sized> {
  pub(crate) value: &'a mut T,
  pub(crate) ticks: &'a mut ComponentTicks,
  pub(crate) this_run: u64,
  pub(crate) last_run: u64
}

impl<'a, T: ?Sized> Mut<'a, T> {
  pub fn into_inner(self) -> &'a mut T {
    self.ticks.changed = self.this_run;
    self.value
  }
  pub fn bypass_change_detection(&mut self) -> &mut T { self.value }
  pub fn set_changed(&mut self) { self.ticks.changed = self.this_run; }
  pub fn is_changed(&self) -> bool { self.ticks.changed > self.last_run }
  pub fn is_added(&self) -> bool { self.ticks.added > self.last_run }
  pub fn reborrow(&mut self) -> Mut<'_, T> {
    Mut { value: self.value, ticks: self.ticks, this_run: self.this_run, last_run: self.last_run }
  }
}

impl<T: PartialEq> Mut<'_, T> {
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

impl<T: ?Sized> std::ops::Deref for Mut<'_, T> {
  type Target = T;
  fn deref(&self) -> &T { self.value }
}

impl<T: ?Sized> std::ops::DerefMut for Mut<'_, T> {
  fn deref_mut(&mut self) -> &mut T {
    self.ticks.changed = self.this_run;
    self.value
  }
}

impl<T: ?Sized> AsRef<T> for Mut<'_, T> {
  fn as_ref(&self) -> &T { self.value }
}

impl<T: ?Sized> AsMut<T> for Mut<'_, T> {
  fn as_mut(&mut self) -> &mut T {
    self.ticks.changed = self.this_run;
    self.value
  }
}

impl<T: std::fmt::Debug + ?Sized> std::fmt::Debug for Mut<'_, T> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { self.value.fmt(f) }
}

/// Copyable raw world handle handed to system params. Systems never request
/// conflicting access (same rules bevy enforced), so aliasing is sound in practice.
#[derive(Clone, Copy)]
pub struct WorldPtr<'w> {
  ptr: *mut World,
  _p: PhantomData<&'w World>
}

impl<'w> WorldPtr<'w> {
  pub(crate) fn new(world: &'w mut World) -> Self { WorldPtr { ptr: world, _p: PhantomData } }
  /// Read-only view; only shared access may be derived from it.
  pub(crate) fn from_ref(world: &'w World) -> Self { WorldPtr { ptr: world as *const World as *mut World, _p: PhantomData } }
  /// # Safety
  /// Caller must not create aliasing mutable access.
  pub unsafe fn world(self) -> &'w World { unsafe { &*self.ptr } }
  /// # Safety
  /// Caller must not create aliasing mutable access.
  #[allow(clippy::mut_from_ref)]
  pub unsafe fn world_mut(self) -> &'w mut World { unsafe { &mut *self.ptr } }
}
