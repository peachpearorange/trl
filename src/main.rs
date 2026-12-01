mod engine;
struct A;
impl engine::App for A { fn frame(&mut self, _cx: &mut engine::Cx) {} }
fn main() { engine::run(A); }
