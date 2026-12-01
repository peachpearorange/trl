//! `Query` / `Single` and the data / filter traits behind them.

use {super::ecs::{Column, Component, Entity, Mut, Ticks, World, WorldPtr},
     std::marker::PhantomData};

/// A candidate list of entities to iterate (the smallest required column).
#[derive(Clone, Copy)]
pub struct Driver {
  len: usize,
  list: *const Vec<Entity>
}

fn pick(a: Option<Driver>, b: Option<Driver>) -> Option<Driver> {
  match (a, b) {
    (Some(x), Some(y)) => Some(if x.len <= y.len { x } else { y }),
    (x, None) => x,
    (None, y) => y
  }
}

fn col_driver<T>(col: *mut Column<T>) -> Option<Driver> {
  if col.is_null() {
    Some(Driver { len: 0, list: std::ptr::null() })
  } else {
    let c = unsafe { &*col };
    Some(Driver { len: c.entities.len(), list: &c.entities as *const Vec<Entity> })
  }
}

#[inline]
fn col_index<T>(col: *mut Column<T>, e: Entity) -> Option<usize> {
  if col.is_null() { None } else { unsafe { (*col).index_of(e) } }
}

/// What a query fetches per entity.
///
/// # Safety
/// Implementations hand out references derived from raw column pointers.
pub unsafe trait QueryData {
  type State: Copy;
  type Item<'w>;
  type ReadOnly: QueryData<State = Self::State>;
  fn init_state(world: &World) -> Self::State;
  fn driver(_state: &Self::State) -> Option<Driver> { None }
  fn matches(state: &Self::State, e: Entity) -> bool;
  /// # Safety
  /// `matches` must have returned true; caller guarantees no aliasing.
  unsafe fn fetch<'w>(state: &Self::State, e: Entity, ticks: Ticks) -> Self::Item<'w>;
}

unsafe impl<T: Component> QueryData for &T {
  type State = *mut Column<T>;
  type Item<'w> = &'w T;
  type ReadOnly = Self;
  fn init_state(world: &World) -> Self::State { world.column_ptr::<T>() }
  fn driver(state: &Self::State) -> Option<Driver> { col_driver(*state) }
  fn matches(state: &Self::State, e: Entity) -> bool { col_index(*state, e).is_some() }
  unsafe fn fetch<'w>(state: &Self::State, e: Entity, _ticks: Ticks) -> Self::Item<'w> {
    unsafe {
      let col = *state;
      let i = (*col).index_of(e).unwrap();
      &*(*col).dense.as_ptr().add(i)
    }
  }
}

unsafe impl<T: Component> QueryData for &mut T {
  type State = *mut Column<T>;
  type Item<'w> = Mut<'w, T>;
  type ReadOnly = &'static T;
  fn init_state(world: &World) -> Self::State { world.column_ptr::<T>() }
  fn driver(state: &Self::State) -> Option<Driver> { col_driver(*state) }
  fn matches(state: &Self::State, e: Entity) -> bool { col_index(*state, e).is_some() }
  unsafe fn fetch<'w>(state: &Self::State, e: Entity, ticks: Ticks) -> Self::Item<'w> {
    unsafe {
      let col = *state;
      let i = (*col).index_of(e).unwrap();
      let value = &mut *(*col).dense.as_mut_ptr().add(i);
      let t = &mut *(*col).ticks.as_mut_ptr().add(i);
      Mut { value, ticks: t, this_run: ticks.this_run, last_run: ticks.last_run }
    }
  }
}

unsafe impl QueryData for Entity {
  type State = ();
  type Item<'w> = Entity;
  type ReadOnly = Self;
  fn init_state(_world: &World) {}
  fn matches(_: &(), _: Entity) -> bool { true }
  unsafe fn fetch<'w>(_: &(), e: Entity, _: Ticks) -> Self::Item<'w> { e }
}

unsafe impl<D: QueryData> QueryData for Option<D> {
  type State = D::State;
  type Item<'w> = Option<D::Item<'w>>;
  type ReadOnly = Option<D::ReadOnly>;
  fn init_state(world: &World) -> Self::State { D::init_state(world) }
  fn matches(_: &Self::State, _: Entity) -> bool { true }
  unsafe fn fetch<'w>(state: &Self::State, e: Entity, ticks: Ticks) -> Self::Item<'w> {
    if D::matches(state, e) { Some(unsafe { D::fetch(state, e, ticks) }) } else { None }
  }
}

/// `Has<T>` yields whether the entity has `T` without borrowing it.
pub struct Has<T>(PhantomData<T>);

unsafe impl<T: Component> QueryData for Has<T> {
  type State = *mut Column<T>;
  type Item<'w> = bool;
  type ReadOnly = Self;
  fn init_state(world: &World) -> Self::State { world.column_ptr::<T>() }
  fn matches(_: &Self::State, _: Entity) -> bool { true }
  unsafe fn fetch<'w>(state: &Self::State, e: Entity, _: Ticks) -> Self::Item<'w> { col_index(*state, e).is_some() }
}

macro_rules! tuple_data {
  ($($name:ident $idx:tt),*) => {
    unsafe impl<$($name: QueryData),*> QueryData for ($($name,)*) {
      type State = ($($name::State,)*);
      type Item<'w> = ($($name::Item<'w>,)*);
      type ReadOnly = ($($name::ReadOnly,)*);
      fn init_state(world: &World) -> Self::State { ($($name::init_state(world),)*) }
      fn driver(state: &Self::State) -> Option<Driver> {
        let d = None;
        $(let d = pick(d, $name::driver(&state.$idx));)*
        d
      }
      fn matches(state: &Self::State, e: Entity) -> bool { true $(&& $name::matches(&state.$idx, e))* }
      unsafe fn fetch<'w>(state: &Self::State, e: Entity, ticks: Ticks) -> Self::Item<'w> {
        unsafe { ($($name::fetch(&state.$idx, e, ticks),)*) }
      }
    }
  };
}

tuple_data!(A 0);
tuple_data!(A 0, B 1);
tuple_data!(A 0, B 1, C 2);
tuple_data!(A 0, B 1, C 2, D 3);
tuple_data!(A 0, B 1, C 2, D 3, E 4);
tuple_data!(A 0, B 1, C 2, D 3, E 4, F 5);
tuple_data!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
tuple_data!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);
tuple_data!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8);
tuple_data!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9);
tuple_data!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10);
tuple_data!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11);
tuple_data!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12);
tuple_data!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12, N 13);
tuple_data!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12, N 13, O 14);

// ---------------------------------------------------------------------------
// Filters
// ---------------------------------------------------------------------------

/// # Safety
/// Only inspects storage; never hands out references.
pub unsafe trait QueryFilter {
  type State: Copy;
  fn init_state(world: &World) -> Self::State;
  fn driver(_state: &Self::State) -> Option<Driver> { None }
  fn matches(state: &Self::State, e: Entity, ticks: Ticks) -> bool;
}

pub struct With<T>(PhantomData<T>);
pub struct Without<T>(PhantomData<T>);
pub struct Changed<T>(PhantomData<T>);
pub struct Added<T>(PhantomData<T>);
pub struct Or<T>(PhantomData<T>);

unsafe impl QueryFilter for () {
  type State = ();
  fn init_state(_: &World) {}
  fn matches(_: &(), _: Entity, _: Ticks) -> bool { true }
}

unsafe impl<T: Component> QueryFilter for With<T> {
  type State = *mut Column<T>;
  fn init_state(world: &World) -> Self::State { world.column_ptr::<T>() }
  fn driver(state: &Self::State) -> Option<Driver> { col_driver(*state) }
  fn matches(state: &Self::State, e: Entity, _: Ticks) -> bool { col_index(*state, e).is_some() }
}

unsafe impl<T: Component> QueryFilter for Without<T> {
  type State = *mut Column<T>;
  fn init_state(world: &World) -> Self::State { world.column_ptr::<T>() }
  fn matches(state: &Self::State, e: Entity, _: Ticks) -> bool { col_index(*state, e).is_none() }
}

unsafe impl<T: Component> QueryFilter for Changed<T> {
  type State = *mut Column<T>;
  fn init_state(world: &World) -> Self::State { world.column_ptr::<T>() }
  fn driver(state: &Self::State) -> Option<Driver> { col_driver(*state) }
  fn matches(state: &Self::State, e: Entity, ticks: Ticks) -> bool {
    col_index(*state, e).is_some_and(|i| ticks.is_new(unsafe { (&(**state).ticks)[i].changed }))
  }
}

unsafe impl<T: Component> QueryFilter for Added<T> {
  type State = *mut Column<T>;
  fn init_state(world: &World) -> Self::State { world.column_ptr::<T>() }
  fn driver(state: &Self::State) -> Option<Driver> { col_driver(*state) }
  fn matches(state: &Self::State, e: Entity, ticks: Ticks) -> bool {
    col_index(*state, e).is_some_and(|i| ticks.is_new(unsafe { (&(**state).ticks)[i].added }))
  }
}

macro_rules! tuple_filter {
  ($($name:ident $idx:tt),*) => {
    unsafe impl<$($name: QueryFilter),*> QueryFilter for ($($name,)*) {
      type State = ($($name::State,)*);
      fn init_state(world: &World) -> Self::State { ($($name::init_state(world),)*) }
      fn driver(state: &Self::State) -> Option<Driver> {
        let d = None;
        $(let d = pick(d, $name::driver(&state.$idx));)*
        d
      }
      fn matches(state: &Self::State, e: Entity, ticks: Ticks) -> bool {
        true $(&& $name::matches(&state.$idx, e, ticks))*
      }
    }
    unsafe impl<$($name: QueryFilter),*> QueryFilter for Or<($($name,)*)> {
      type State = ($($name::State,)*);
      fn init_state(world: &World) -> Self::State { ($($name::init_state(world),)*) }
      fn matches(state: &Self::State, e: Entity, ticks: Ticks) -> bool {
        false $(|| $name::matches(&state.$idx, e, ticks))*
      }
    }
  };
}

tuple_filter!(A 0);
tuple_filter!(A 0, B 1);
tuple_filter!(A 0, B 1, C 2);
tuple_filter!(A 0, B 1, C 2, D 3);
tuple_filter!(A 0, B 1, C 2, D 3, E 4);
tuple_filter!(A 0, B 1, C 2, D 3, E 4, F 5);
tuple_filter!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
tuple_filter!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);

// ---------------------------------------------------------------------------
// Query
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryEntityError {
  NoSuchEntity(Entity),
  QueryDoesNotMatch(Entity)
}

impl std::fmt::Display for QueryEntityError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{self:?}") }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuerySingleError {
  NoEntities,
  MultipleEntities
}

impl std::fmt::Display for QuerySingleError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{self:?}") }
}

pub struct Query<'w, 's, D: QueryData, F: QueryFilter = ()> {
  world: WorldPtr<'w>,
  dstate: D::State,
  fstate: F::State,
  ticks: Ticks,
  _p: PhantomData<&'s ()>
}

impl<'w, 's, D: QueryData, F: QueryFilter> Query<'w, 's, D, F> {
  pub(crate) fn new(world: WorldPtr<'w>, ticks: Ticks) -> Self {
    let w = unsafe { world.world() };
    Query { world, dstate: D::init_state(w), fstate: F::init_state(w), ticks, _p: PhantomData }
  }

  fn candidates(&self) -> Candidates {
    match pick(D::driver(&self.dstate), F::driver(&self.fstate)) {
      Some(d) if d.list.is_null() => Candidates::Empty,
      Some(d) => Candidates::List(d.list),
      None => Candidates::Owned(unsafe { self.world.world() }.entities.iter().collect())
    }
  }

  fn matches(&self, e: Entity) -> bool {
    D::matches(&self.dstate, e) && F::matches(&self.fstate, e, self.ticks)
  }

  pub fn iter(&self) -> QueryIter<'_, D::ReadOnly, F> {
    QueryIter {
      cands: self.candidates(),
      pos: 0,
      dstate: self.dstate,
      fstate: self.fstate,
      ticks: self.ticks,
      _p: PhantomData
    }
  }

  pub fn iter_mut(&mut self) -> QueryIter<'_, D, F> {
    QueryIter {
      cands: self.candidates(),
      pos: 0,
      dstate: self.dstate,
      fstate: self.fstate,
      ticks: self.ticks,
      _p: PhantomData
    }
  }

  fn check(&self, e: Entity) -> Result<(), QueryEntityError> {
    if !unsafe { self.world.world() }.contains_entity(e) {
      Err(QueryEntityError::NoSuchEntity(e))
    } else if !self.matches(e) {
      Err(QueryEntityError::QueryDoesNotMatch(e))
    } else {
      Ok(())
    }
  }

  pub fn get(&self, e: Entity) -> Result<<D::ReadOnly as QueryData>::Item<'_>, QueryEntityError> {
    self.check(e)?;
    Ok(unsafe { <D::ReadOnly as QueryData>::fetch(&self.dstate, e, self.ticks) })
  }

  pub fn get_mut(&mut self, e: Entity) -> Result<D::Item<'_>, QueryEntityError> {
    self.check(e)?;
    Ok(unsafe { D::fetch(&self.dstate, e, self.ticks) })
  }

  pub fn contains(&self, e: Entity) -> bool { self.check(e).is_ok() }

  pub fn is_empty(&self) -> bool { self.iter().next().is_none() }

  pub fn single(&self) -> Result<<D::ReadOnly as QueryData>::Item<'_>, QuerySingleError> {
    let mut it = self.iter();
    let first = it.next().ok_or(QuerySingleError::NoEntities)?;
    if it.next().is_some() { Err(QuerySingleError::MultipleEntities) } else { Ok(first) }
  }

  pub fn single_mut(&mut self) -> Result<D::Item<'_>, QuerySingleError> {
    let e = {
      let mut it = QueryIter::<Entity, F> {
        cands: self.candidates(),
        pos: 0,
        dstate: (),
        fstate: self.fstate,
        ticks: self.ticks,
        _p: PhantomData
      };
      let dstate = self.dstate;
      let mut found = None;
      for e in it.by_ref() {
        if D::matches(&dstate, e) {
          if found.is_some() {
            return Err(QuerySingleError::MultipleEntities);
          }
          found = Some(e);
        }
      }
      found.ok_or(QuerySingleError::NoEntities)?
    };
    Ok(unsafe { D::fetch(&self.dstate, e, self.ticks) })
  }

  /// Consume the query, yielding items that live as long as the world borrow.
  pub fn into_iter_inner(self) -> QueryIter<'w, D, F> {
    QueryIter { cands: self.candidates(), pos: 0, dstate: self.dstate, fstate: self.fstate, ticks: self.ticks, _p: PhantomData }
  }
}

enum Candidates {
  Empty,
  List(*const Vec<Entity>),
  Owned(Vec<Entity>)
}

pub struct QueryIter<'a, D: QueryData, F: QueryFilter> {
  cands: Candidates,
  pos: usize,
  dstate: D::State,
  fstate: F::State,
  ticks: Ticks,
  _p: PhantomData<&'a ()>
}

impl<'a, D: QueryData, F: QueryFilter> Iterator for QueryIter<'a, D, F> {
  type Item = D::Item<'a>;
  fn next(&mut self) -> Option<Self::Item> {
    loop {
      let e = match &self.cands {
        Candidates::Empty => return None,
        Candidates::List(l) => *unsafe { &**l }.get(self.pos)?,
        Candidates::Owned(v) => *v.get(self.pos)?
      };
      self.pos += 1;
      if D::matches(&self.dstate, e) && F::matches(&self.fstate, e, self.ticks) {
        return Some(unsafe { D::fetch(&self.dstate, e, self.ticks) });
      }
    }
  }
}

impl<'a, 'w, 's, D: QueryData, F: QueryFilter> IntoIterator for &'a Query<'w, 's, D, F> {
  type Item = <D::ReadOnly as QueryData>::Item<'a>;
  type IntoIter = QueryIter<'a, D::ReadOnly, F>;
  fn into_iter(self) -> Self::IntoIter { self.iter() }
}

impl<'a, 'w, 's, D: QueryData, F: QueryFilter> IntoIterator for &'a mut Query<'w, 's, D, F> {
  type Item = D::Item<'a>;
  type IntoIter = QueryIter<'a, D, F>;
  fn into_iter(self) -> Self::IntoIter { self.iter_mut() }
}

// ---------------------------------------------------------------------------
// Single
// ---------------------------------------------------------------------------

/// Exactly one matching entity; the system is skipped otherwise.
pub struct Single<'w, D: QueryData, F: QueryFilter = ()> {
  item: D::Item<'w>,
  _p: PhantomData<F>
}

impl<'w, D: QueryData, F: QueryFilter> Single<'w, D, F> {
  pub(crate) fn new(item: D::Item<'w>) -> Self { Single { item, _p: PhantomData } }
  pub fn into_inner(self) -> D::Item<'w> { self.item }
}

impl<'w, D: QueryData, F: QueryFilter> std::ops::Deref for Single<'w, D, F> {
  type Target = D::Item<'w>;
  fn deref(&self) -> &Self::Target { &self.item }
}

impl<'w, D: QueryData, F: QueryFilter> std::ops::DerefMut for Single<'w, D, F> {
  fn deref_mut(&mut self) -> &mut Self::Target { &mut self.item }
}

/// Find the unique matching entity, if any (used by `Single` validation/fetch).
pub(crate) fn find_single<D: QueryData, F: QueryFilter>(world: &World, ticks: Ticks) -> Option<Entity> {
  let w = WorldPtr::from_ref(world);
  let q = Query::<Entity, F>::new(w, ticks);
  let dstate = D::init_state(world);
  let mut found = None;
  for e in q.iter() {
    if D::matches(&dstate, e) {
      if found.is_some() {
        return None;
      }
      found = Some(e);
    }
  }
  found
}
