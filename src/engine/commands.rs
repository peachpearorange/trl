//! Deferred world mutation: `Commands`, `EntityCommands` and `Bundle`.

use {super::{ecs::{Component, Entity, EntityWorldMut, Resource, World, WorldPtr},
             transform::{ChildOf, Children}},
     std::any::TypeId};

/// A set of components inserted / removed together.
pub trait Bundle: 'static {
  fn insert_into(self, world: &mut World, e: Entity, tick: u64);
  fn remove_from(world: &mut World, e: Entity);
}

impl<C: Component> Bundle for C {
  fn insert_into(self, world: &mut World, e: Entity, tick: u64) {
    if world.contains_entity(e) {
      world.column_mut::<C>().insert(e, self, tick);
      C::on_insert(world, e);
    }
  }
  fn remove_from(world: &mut World, e: Entity) {
    if world.column_mut::<C>().remove(e).is_some() {
      world.log_removed(TypeId::of::<C>(), e);
    }
  }
}

macro_rules! tuple_bundle {
  ($($b:ident $i:tt),*) => {
    impl<$($b: Bundle),*> Bundle for ($($b,)*) {
      #[allow(unused_variables)]
      fn insert_into(self, world: &mut World, e: Entity, tick: u64) { $(self.$i.insert_into(world, e, tick);)* }
      #[allow(unused_variables)]
      fn remove_from(world: &mut World, e: Entity) { $($b::remove_from(world, e);)* }
    }
  };
}

tuple_bundle!();
tuple_bundle!(A 0);
tuple_bundle!(A 0, B 1);
tuple_bundle!(A 0, B 1, C 2);
tuple_bundle!(A 0, B 1, C 2, D 3);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12, N 13);
tuple_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12, N 13, O 14);

type Command = Box<dyn FnOnce(&mut World)>;

#[derive(Default)]
pub struct CommandQueue {
  queue: Vec<Command>
}

impl CommandQueue {
  pub fn push(&mut self, f: impl FnOnce(&mut World) + 'static) { self.queue.push(Box::new(f)); }

  pub fn apply(&mut self, world: &mut World) {
    // Commands may queue more commands only through the world, so a single drain suffices.
    for c in std::mem::take(&mut self.queue) {
      c(world);
    }
  }

  pub fn is_empty(&self) -> bool { self.queue.is_empty() }
}

pub struct Commands<'w, 's> {
  queue: &'s mut CommandQueue,
  world: WorldPtr<'w>
}

impl<'w, 's> Commands<'w, 's> {
  pub(crate) fn new(queue: &'s mut CommandQueue, world: WorldPtr<'w>) -> Self { Commands { queue, world } }

  fn alloc(&mut self) -> Entity { unsafe { self.world.world_mut() }.alloc_entity() }

  pub fn spawn<B: Bundle>(&mut self, bundle: B) -> EntityCommands<'_> {
    let e = self.alloc();
    self.queue.push(move |w: &mut World| {
      let tick = w.change_tick;
      bundle.insert_into(w, e, tick);
    });
    EntityCommands { entity: e, commands: self.reborrow() }
  }

  pub fn spawn_empty(&mut self) -> EntityCommands<'_> {
    let e = self.alloc();
    EntityCommands { entity: e, commands: self.reborrow() }
  }

  pub fn entity(&mut self, e: Entity) -> EntityCommands<'_> { EntityCommands { entity: e, commands: self.reborrow() } }

  pub fn get_entity(&mut self, e: Entity) -> Option<EntityCommands<'_>> {
    unsafe { self.world.world() }.contains_entity(e).then(|| EntityCommands { entity: e, commands: self.reborrow() })
  }

  pub fn insert_resource<R: Resource>(&mut self, r: R) { self.queue.push(move |w: &mut World| w.insert_resource(r)); }

  pub fn init_resource<R: Resource + super::ecs::FromWorld>(&mut self) {
    self.queue.push(|w: &mut World| w.init_resource::<R>());
  }

  pub fn remove_resource<R: Resource>(&mut self) {
    self.queue.push(|w: &mut World| {
      w.remove_resource::<R>();
    });
  }

  pub fn queue(&mut self, f: impl FnOnce(&mut World) + 'static) { self.queue.push(f); }

  pub fn reborrow(&mut self) -> Commands<'w, '_> { Commands { queue: self.queue, world: self.world } }
}

pub struct EntityCommands<'a> {
  entity: Entity,
  commands: Commands<'a, 'a>
}

impl<'a> EntityCommands<'a> {
  pub fn id(&self) -> Entity { self.entity }

  pub fn insert<B: Bundle>(&mut self, bundle: B) -> &mut Self {
    let e = self.entity;
    self.commands.queue.push(move |w: &mut World| {
      let tick = w.change_tick;
      bundle.insert_into(w, e, tick);
    });
    self
  }

  pub fn try_insert<B: Bundle>(&mut self, bundle: B) -> &mut Self { self.insert(bundle) }

  pub fn remove<B: Bundle>(&mut self) -> &mut Self {
    let e = self.entity;
    self.commands.queue.push(move |w: &mut World| B::remove_from(w, e));
    self
  }

  pub fn despawn(&mut self) {
    let e = self.entity;
    self.commands.queue.push(move |w: &mut World| {
      w.despawn(e);
    });
  }

  /// Spawn one child entity with `bundle`.
  pub fn with_child<B: Bundle>(&mut self, bundle: B) -> &mut Self {
    let parent = self.entity;
    let child = self.commands.alloc();
    self.commands.queue.push(move |w: &mut World| {
      let tick = w.change_tick;
      bundle.insert_into(w, child, tick);
      attach_child(w, parent, child);
    });
    self
  }

  pub fn with_children(&mut self, f: impl FnOnce(&mut ChildSpawnerCommands<'_>)) -> &mut Self {
    let parent = self.entity;
    let mut spawner = ChildSpawnerCommands { parent, commands: self.commands.reborrow() };
    f(&mut spawner);
    self
  }

  pub fn add_child(&mut self, child: Entity) -> &mut Self {
    let parent = self.entity;
    self.commands.queue.push(move |w: &mut World| attach_child(w, parent, child));
    self
  }

  /// Despawn all children (keeps the entity itself).
  pub fn despawn_related_children(&mut self) -> &mut Self {
    let parent = self.entity;
    self.commands.queue.push(move |w: &mut World| {
      let kids = w.get::<Children>(parent).map(|c| c.0.clone()).unwrap_or_default();
      for k in kids {
        w.despawn(k);
      }
    });
    self
  }

  pub fn queue(&mut self, f: impl FnOnce(EntityWorldMut<'_>) + 'static) -> &mut Self {
    let e = self.entity;
    self.commands.queue.push(move |w: &mut World| {
      if w.contains_entity(e) {
        f(w.entity_mut(e));
      }
    });
    self
  }

  pub fn commands(&mut self) -> Commands<'_, '_> { self.commands.reborrow() }
}

pub(crate) fn attach_child(w: &mut World, parent: Entity, child: Entity) {
  if !w.contains_entity(parent) || !w.contains_entity(child) {
    return;
  }
  let tick = w.change_tick;
  w.column_mut::<ChildOf>().insert(child, ChildOf(parent), tick);
  if let Some(ch) = w.get_mut_untracked::<Children>(parent) {
    if !ch.0.contains(&child) {
      ch.0.push(child);
    }
  } else {
    w.column_mut::<Children>().insert(parent, Children(vec![child]), tick);
  }
}

pub struct ChildSpawnerCommands<'a> {
  parent: Entity,
  commands: Commands<'a, 'a>
}

impl<'a> ChildSpawnerCommands<'a> {
  pub fn spawn<B: Bundle>(&mut self, bundle: B) -> EntityCommands<'_> {
    let parent = self.parent;
    let child = self.commands.alloc();
    self.commands.queue.push(move |w: &mut World| {
      let tick = w.change_tick;
      bundle.insert_into(w, child, tick);
      attach_child(w, parent, child);
    });
    EntityCommands { entity: child, commands: self.commands.reborrow() }
  }

  pub fn target_entity(&self) -> Entity { self.parent }
}
