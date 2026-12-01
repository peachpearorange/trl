use {crate::{entities::Object,
             level::{Level, LocationType, Tile},
             prefabs::Prefab},
     crate::engine::prelude::*,
     std::collections::HashMap};

/// Unique identifier for a Location in the Galaxy.
pub type LocationId = (i32, i32, i32);

/// One variable-size zone in the galaxy.
#[derive(Clone)]
pub struct Location {
  pub name: &'static str,
  pub width: usize,
  pub height: usize,
  pub depth: usize,
  pub levels: Vec<Level>,
  pub location_type: LocationType,
  /// Objects to spawn when this location is loaded.
  /// Each entry: (local_x, local_y, z, object) — world offset applied at spawn time.
  pub spawn_objects: Vec<(i32, i32, usize, Object)>,
  /// World id, assigned by `Galaxy` on insert/materialization. The fourth
  /// dimension of every entity's `Location::Coords` position. Defaulted to
  /// 0 at construction; do not rely on this value before the Location is
  /// inserted into a `Galaxy`.
  pub w: i32,
  /// Whether spawn_objects have been materialized into live ECS entities.
  /// Set the first time the player docks here; we never re-spawn afterwards
  /// (entities live on across navigation).
  pub materialized: bool
}

impl Location {
  pub fn new(
    name: &'static str,
    width: usize,
    height: usize,
    depth: usize,
    location_type: LocationType,
    fill: crate::level::Tile
  ) -> Self {
    let levels = (0..depth).map(|_| Level::new(width, height, fill)).collect();
    Location {
      name, width, height, depth, levels, location_type,
      spawn_objects: vec![], w: 0, materialized: false
    }
  }

  /// Build a `Location` sized to `prefab`'s layout and stamp level 0 with it.
  pub fn from_prefab(
    name: &'static str,
    prefab: Prefab,
    location_type: LocationType,
    fill: Tile
  ) -> Self {
    let (w, h) = prefab.dimensions();
    let mut loc = Location::new(name, w, h, 1, location_type, fill);
    prefab.stamp_level(loc.level_mut(0), 0, 0);
    loc
  }

  pub fn level(&self, z: usize) -> &Level { &self.levels[z] }

  pub fn level_mut(&mut self, z: usize) -> &mut Level { &mut self.levels[z] }
}

/// The sparse galaxy map. Locations are lazily generated when first visited.
#[derive(Clone, Resource)]
pub struct Galaxy {
  pub locations: HashMap<LocationId, Location>,
  generators: HashMap<LocationId, fn(LocationId) -> Option<Location>>,
  deferred_names: HashMap<LocationId, &'static str>,
  /// Next world id to assign. Each Location (ship, planet, station) gets a
  /// unique `w` on insert or first materialization. 0 is reserved as "unset".
  next_w: i32
}

impl Galaxy {
  pub fn new() -> Self {
    Galaxy {
      locations: HashMap::new(),
      generators: HashMap::new(),
      deferred_names: HashMap::new(),
      next_w: 1
    }
  }

  pub fn get(&self, id: LocationId) -> Option<&Location> { self.locations.get(&id) }

  /// Look up the `w` (world id) for a Location, materializing it if needed.
  pub fn w_of(&mut self, id: LocationId) -> Option<i32> {
    self.get_or_generate(id).map(|loc| loc.w)
  }

  pub fn get_or_generate(&mut self, id: LocationId) -> Option<&Location> {
    if !self.locations.contains_key(&id)
      && let Some(make) = self.generators.remove(&id)
      && let Some(mut loc) = make(id)
    {
      loc.w = self.next_w;
      self.next_w += 1;
      self.locations.insert(id, loc);
    }
    self.locations.get(&id)
  }

  pub fn get_mut(&mut self, id: LocationId) -> Option<&mut Location> {
    self.locations.get_mut(&id)
  }

  pub fn insert(&mut self, id: LocationId, mut location: Location) {
    assert!(
      !self.locations.contains_key(&id) && !self.generators.contains_key(&id),
      "Galaxy LocationId collision at {id:?}: '{}' would overwrite existing entry",
      location.name
    );
    location.w = self.next_w;
    self.next_w += 1;
    self.locations.insert(id, location);
  }

  pub fn register_deferred(
    &mut self,
    id: LocationId,
    name: &'static str,
    make: fn(LocationId) -> Option<Location>
  ) {
    assert!(
      !self.locations.contains_key(&id) && !self.generators.contains_key(&id),
      "Galaxy LocationId collision at {id:?}: deferred '{name}' would overwrite existing entry"
    );
    self.generators.insert(id, make);
    self.deferred_names.insert(id, name);
  }

  pub fn all_location_names(&self) -> impl Iterator<Item = (LocationId, &str)> {
    self
      .locations
      .iter()
      .map(|(&id, loc)| (id, loc.name))
      .chain(self.deferred_names.iter().map(|(&id, &name)| (id, name)))
  }

  /// Euclidean distance between two location coordinates.
  pub fn distance(a: LocationId, b: LocationId) -> f64 {
    let dx = (a.0 - b.0) as f64;
    let dy = (a.1 - b.1) as f64;
    let dz = (a.2 - b.2) as f64;
    (dx * dx + dy * dy + dz * dz).sqrt()
  }
}
