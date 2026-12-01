//! Schedules, system ordering (`chain` / `before` / `after` / sets) and run conditions.

use {super::{ecs::World,
             system::{BoxedSystem, IntoSystem}},
     std::{any::TypeId,
           collections::{BinaryHeap, HashMap},
           hash::{Hash, Hasher}}};

pub use trl_macros::SystemSet;

pub trait SystemSet: Hash + Eq + std::fmt::Debug + Clone + 'static {}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Label {
  /// A system function (by its fn-item type).
  System(TypeId),
  /// A system set value.
  Set(TypeId, u64)
}

pub fn set_label<S: SystemSet>(s: &S) -> Label {
  let mut h = std::collections::hash_map::DefaultHasher::new();
  s.hash(&mut h);
  Label::Set(TypeId::of::<S>(), h.finish())
}

/// Ordering target: something that can be named in `.before(..)` / `.after(..)`.
pub trait IntoLabel<Marker> {
  fn into_label(self) -> Label;
}

pub struct SetLabelMarker;

impl<S: SystemSet> IntoLabel<SetLabelMarker> for S {
  fn into_label(self) -> Label { set_label(&self) }
}

pub struct FnLabelMarker;

impl<F: IntoSystem<(), M>, M> IntoLabel<(FnLabelMarker, M)> for F {
  fn into_label(self) -> Label { Label::System(F::label_id()) }
}

type Condition = BoxedSystem<bool>;

pub struct NodeConfig {
  system: BoxedSystem<()>,
  fn_label: Option<TypeId>
}

#[derive(Default)]
struct Meta {
  sets: Vec<Label>,
  before: Vec<Label>,
  after: Vec<Label>,
  conditions: Vec<Condition>
}

pub struct ScheduleConfigs {
  kind: ConfigKind,
  meta: Meta
}

enum ConfigKind {
  Leaf(NodeConfig),
  Group { items: Vec<ScheduleConfigs>, chained: bool }
}

impl ScheduleConfigs {
  fn leaf(node: NodeConfig) -> Self { ScheduleConfigs { kind: ConfigKind::Leaf(node), meta: Meta::default() } }
}

/// Anything addable with `add_systems`.
pub trait IntoScheduleConfigs<Marker>: Sized {
  fn into_configs(self) -> ScheduleConfigs;

  fn chain(self) -> ScheduleConfigs {
    let mut c = self.into_configs();
    if let ConfigKind::Group { chained, .. } = &mut c.kind {
      *chained = true;
    }
    c
  }

  fn run_if<M>(self, condition: impl IntoSystem<bool, M>) -> ScheduleConfigs {
    let mut c = self.into_configs();
    c.meta.conditions.push(condition.into_system());
    c
  }

  fn in_set(self, set: impl SystemSet) -> ScheduleConfigs {
    let mut c = self.into_configs();
    c.meta.sets.push(set_label(&set));
    c
  }

  fn before<M>(self, target: impl IntoLabel<M>) -> ScheduleConfigs {
    let mut c = self.into_configs();
    c.meta.before.push(target.into_label());
    c
  }

  fn after<M>(self, target: impl IntoLabel<M>) -> ScheduleConfigs {
    let mut c = self.into_configs();
    c.meta.after.push(target.into_label());
    c
  }
}

pub struct ConfigsMarker;

impl IntoScheduleConfigs<ConfigsMarker> for ScheduleConfigs {
  fn into_configs(self) -> ScheduleConfigs { self }
}

pub struct SystemMarker;

impl<F: IntoSystem<(), M>, M> IntoScheduleConfigs<(SystemMarker, M)> for F {
  fn into_configs(self) -> ScheduleConfigs {
    ScheduleConfigs::leaf(NodeConfig { system: self.into_system(), fn_label: Some(F::label_id()) })
  }
}

/// Explicit sync point. Commands are applied after every system here, so this is a no-op.
pub struct ApplyDeferred;

pub struct ApplyDeferredMarker;

impl IntoScheduleConfigs<ApplyDeferredMarker> for ApplyDeferred {
  fn into_configs(self) -> ScheduleConfigs {
    ScheduleConfigs::leaf(NodeConfig { system: (|| {}).into_system(), fn_label: None })
  }
}

pub struct TupleMarker;

macro_rules! tuple_configs {
  ($($t:ident $m:ident),*) => {
    impl<$($t: IntoScheduleConfigs<$m>, $m),*> IntoScheduleConfigs<(TupleMarker, $($m,)*)> for ($($t,)*) {
      #[allow(non_snake_case)]
      fn into_configs(self) -> ScheduleConfigs {
        let ($($t,)*) = self;
        ScheduleConfigs {
          kind: ConfigKind::Group { items: vec![$($t.into_configs()),*], chained: false },
          meta: Meta::default()
        }
      }
    }
  };
}

tuple_configs!(A0 M0);
tuple_configs!(A0 M0, A1 M1);
tuple_configs!(A0 M0, A1 M1, A2 M2);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9, A10 M10);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9, A10 M10, A11 M11);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9, A10 M10, A11 M11, A12 M12);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9, A10 M10, A11 M11, A12 M12, A13 M13);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9, A10 M10, A11 M11, A12 M12, A13 M13, A14 M14);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9, A10 M10, A11 M11, A12 M12, A13 M13, A14 M14, A15 M15);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9, A10 M10, A11 M11, A12 M12, A13 M13, A14 M14, A15 M15, A16 M16);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9, A10 M10, A11 M11, A12 M12, A13 M13, A14 M14, A15 M15, A16 M16, A17 M17);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9, A10 M10, A11 M11, A12 M12, A13 M13, A14 M14, A15 M15, A16 M16, A17 M17, A18 M18);
tuple_configs!(A0 M0, A1 M1, A2 M2, A3 M3, A4 M4, A5 M5, A6 M6, A7 M7, A8 M8, A9 M9, A10 M10, A11 M11, A12 M12, A13 M13, A14 M14, A15 M15, A16 M16, A17 M17, A18 M18, A19 M19);

// ---------------------------------------------------------------------------
// Set configuration (`configure_sets`)
// ---------------------------------------------------------------------------

pub struct SetConfigs {
  sets: Vec<Label>,
  chained: bool,
  before: Vec<Label>,
  after: Vec<Label>,
  conditions: Vec<Condition>
}

pub trait IntoSetConfigs<Marker>: Sized {
  fn into_set_configs(self) -> SetConfigs;
  fn chain(self) -> SetConfigs {
    let mut c = self.into_set_configs();
    c.chained = true;
    c
  }
  fn run_if<M>(self, condition: impl IntoSystem<bool, M>) -> SetConfigs {
    let mut c = self.into_set_configs();
    c.conditions.push(condition.into_system());
    c
  }
  fn before<M>(self, target: impl IntoLabel<M>) -> SetConfigs {
    let mut c = self.into_set_configs();
    c.before.push(target.into_label());
    c
  }
  fn after<M>(self, target: impl IntoLabel<M>) -> SetConfigs {
    let mut c = self.into_set_configs();
    c.after.push(target.into_label());
    c
  }
}

impl IntoSetConfigs<()> for SetConfigs {
  fn into_set_configs(self) -> SetConfigs { self }
}

impl<S: SystemSet> IntoSetConfigs<SetLabelMarker> for S {
  fn into_set_configs(self) -> SetConfigs {
    SetConfigs { sets: vec![set_label(&self)], chained: false, before: vec![], after: vec![], conditions: vec![] }
  }
}

macro_rules! tuple_sets {
  ($($t:ident),*) => {
    impl<$($t: SystemSet),*> IntoSetConfigs<TupleMarker> for ($($t,)*) {
      #[allow(non_snake_case)]
      fn into_set_configs(self) -> SetConfigs {
        let ($($t,)*) = self;
        SetConfigs { sets: vec![$(set_label(&$t)),*], chained: false, before: vec![], after: vec![], conditions: vec![] }
      }
    }
  };
}

tuple_sets!(A, B);
tuple_sets!(A, B, C);
tuple_sets!(A, B, C, D);
tuple_sets!(A, B, C, D, E);
tuple_sets!(A, B, C, D, E, F);
tuple_sets!(A, B, C, D, E, F, G);
tuple_sets!(A, B, C, D, E, F, G, H);

// ---------------------------------------------------------------------------
// Schedule
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Target {
  Node(usize),
  Label(Label)
}

struct SystemNode {
  system: BoxedSystem<()>,
  fn_label: Option<TypeId>,
  sets: Vec<Label>,
  conditions: Vec<usize>
}

struct ConditionNode {
  system: Condition,
  cached: Option<bool>
}

#[derive(Default)]
pub struct Schedule {
  nodes: Vec<SystemNode>,
  conditions: Vec<ConditionNode>,
  edges: Vec<(Target, Target)>,
  set_conditions: HashMap<Label, Vec<usize>>,
  order: Option<Vec<usize>>
}

impl Schedule {
  pub fn add(&mut self, configs: ScheduleConfigs) {
    self.add_rec(configs, &[], &[], &[], &[]);
    self.order = None;
  }

  /// Flatten a config tree; returns the node indices it created.
  fn add_rec(
    &mut self,
    c: ScheduleConfigs,
    sets: &[Label],
    before: &[Label],
    after: &[Label],
    conds: &[usize]
  ) -> Vec<usize> {
    let mut sets = sets.to_vec();
    sets.extend(c.meta.sets.iter().copied());
    let mut before = before.to_vec();
    before.extend(c.meta.before.iter().copied());
    let mut after = after.to_vec();
    after.extend(c.meta.after.iter().copied());
    let mut conds = conds.to_vec();
    for cond in c.meta.conditions {
      self.conditions.push(ConditionNode { system: cond, cached: None });
      conds.push(self.conditions.len() - 1);
    }
    match c.kind {
      ConfigKind::Leaf(node) => {
        let idx = self.nodes.len();
        self.nodes.push(SystemNode { system: node.system, fn_label: node.fn_label, sets, conditions: conds });
        for b in before {
          self.edges.push((Target::Node(idx), Target::Label(b)));
        }
        for a in after {
          self.edges.push((Target::Label(a), Target::Node(idx)));
        }
        vec![idx]
      }
      ConfigKind::Group { items, chained } => {
        let mut all = Vec::new();
        let mut prev: Vec<usize> = Vec::new();
        for item in items {
          let created = self.add_rec(item, &sets, &before, &after, &conds);
          if chained {
            for &p in &prev {
              for &n in &created {
                self.edges.push((Target::Node(p), Target::Node(n)));
              }
            }
          }
          prev = created.clone();
          all.extend(created);
        }
        all
      }
    }
  }

  pub fn configure_sets(&mut self, c: SetConfigs) {
    if c.chained {
      for w in c.sets.windows(2) {
        self.edges.push((Target::Label(w[0]), Target::Label(w[1])));
      }
    }
    for s in &c.sets {
      for b in &c.before {
        self.edges.push((Target::Label(*s), Target::Label(*b)));
      }
      for a in &c.after {
        self.edges.push((Target::Label(*a), Target::Label(*s)));
      }
    }
    for cond in c.conditions {
      self.conditions.push(ConditionNode { system: cond, cached: None });
      let ci = self.conditions.len() - 1;
      for s in &c.sets {
        self.set_conditions.entry(*s).or_default().push(ci);
      }
    }
    self.order = None;
  }

  fn resolve(&self, t: Target) -> Vec<usize> {
    match t {
      Target::Node(i) => vec![i],
      Target::Label(l) => self
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| match l {
          Label::System(id) => n.fn_label == Some(id),
          Label::Set(..) => n.sets.contains(&l)
        })
        .map(|(i, _)| i)
        .collect()
    }
  }

  fn build_order(&self) -> Vec<usize> {
    let n = self.nodes.len();
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indeg = vec![0usize; n];
    for &(a, b) in &self.edges {
      let froms = self.resolve(a);
      let tos = self.resolve(b);
      for &f in &froms {
        for &t in &tos {
          if f != t && !succ[f].contains(&t) {
            succ[f].push(t);
            indeg[t] += 1;
          }
        }
      }
    }
    let mut heap: BinaryHeap<std::cmp::Reverse<usize>> =
      (0..n).filter(|&i| indeg[i] == 0).map(std::cmp::Reverse).collect();
    let mut order = Vec::with_capacity(n);
    while let Some(std::cmp::Reverse(i)) = heap.pop() {
      order.push(i);
      for &s in &succ[i] {
        indeg[s] -= 1;
        if indeg[s] == 0 {
          heap.push(std::cmp::Reverse(s));
        }
      }
    }
    if order.len() != n {
      let stuck: Vec<&str> = (0..n).filter(|i| !order.contains(i)).map(|i| self.nodes[i].system.name()).collect();
      panic!("system ordering cycle among: {stuck:?}");
    }
    order
  }

  pub fn run(&mut self, world: &mut World) {
    if self.order.is_none() {
      for n in &mut self.nodes {
        n.system.initialize(world);
      }
      self.order = Some(self.build_order());
    }
    for c in &mut self.conditions {
      c.cached = None;
    }
    let order = self.order.clone().unwrap();
    for idx in order {
      let mut ok = true;
      let mut conds: Vec<usize> = self.nodes[idx].conditions.clone();
      for s in &self.nodes[idx].sets {
        if let Some(cs) = self.set_conditions.get(s) {
          conds.extend(cs.iter().copied());
        }
      }
      for ci in conds {
        let c = &mut self.conditions[ci];
        let v = match c.cached {
          Some(v) => v,
          None => {
            let v = c.system.run(world).unwrap_or(false);
            c.cached = Some(v);
            v
          }
        };
        if !v {
          ok = false;
          break;
        }
      }
      if ok {
        self.nodes[idx].system.run(world);
      }
    }
  }

  pub fn is_empty(&self) -> bool { self.nodes.is_empty() }
}

// ---------------------------------------------------------------------------
// Run conditions helpers
// ---------------------------------------------------------------------------

pub fn resource_exists<R: super::ecs::Resource>(world: &mut World) -> bool { world.contains_resource::<R>() }
