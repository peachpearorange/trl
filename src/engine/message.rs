//! Double-buffered message queues (`MessageReader` / `MessageWriter`).

use super::ecs::Resource;

pub use trl_macros::Message;

pub trait Message: 'static {}

/// Messages live for two frames so readers that run before the writer in
/// frame order still see them.
pub struct Messages<T: Message> {
  /// (sequence id, message)
  prev: Vec<(u64, T)>,
  cur: Vec<(u64, T)>,
  next_id: u64
}

impl<T: Message> Default for Messages<T> {
  fn default() -> Self { Messages { prev: Vec::new(), cur: Vec::new(), next_id: 0 } }
}

impl<T: Message> Resource for Messages<T> {}

impl<T: Message> Messages<T> {
  pub fn write(&mut self, m: T) {
    self.cur.push((self.next_id, m));
    self.next_id += 1;
  }

  /// Swap buffers; call once per frame.
  pub fn update(&mut self) {
    self.prev = std::mem::take(&mut self.cur);
  }

  pub fn iter_since(&self, cursor: u64) -> impl Iterator<Item = &T> {
    self.prev.iter().chain(self.cur.iter()).filter(move |(id, _)| *id >= cursor).map(|(_, m)| m)
  }

  pub fn next_id(&self) -> u64 { self.next_id }

  pub fn clear(&mut self) {
    self.prev.clear();
    self.cur.clear();
  }
}

pub struct MessageReader<'w, 's, T: Message> {
  messages: &'w Messages<T>,
  cursor: &'s mut u64
}

impl<'w, 's, T: Message> MessageReader<'w, 's, T> {
  pub(crate) fn new(messages: &'w Messages<T>, cursor: &'s mut u64) -> Self { MessageReader { messages, cursor } }

  pub fn read(&mut self) -> impl Iterator<Item = &'w T> + use<'w, T> {
    let start = *self.cursor;
    *self.cursor = self.messages.next_id();
    self.messages.iter_since(start)
  }

  pub fn is_empty(&self) -> bool { self.messages.iter_since(*self.cursor).next().is_none() }

  pub fn clear(&mut self) { *self.cursor = self.messages.next_id(); }
}

pub struct MessageWriter<'w, T: Message> {
  messages: &'w mut Messages<T>
}

impl<'w, T: Message> MessageWriter<'w, T> {
  pub(crate) fn new(messages: &'w mut Messages<T>) -> Self { MessageWriter { messages } }
  pub fn write(&mut self, m: T) { self.messages.write(m); }
}
