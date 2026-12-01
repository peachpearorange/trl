//! Window, GL context and event loop: browser canvas on wasm, winit + glutin natively.

use super::{App, Cx,
            gfx::Gfx,
            gl::GlBackend,
            input::{Input, KeyCode, MouseButton},
            math::Vec2,
            ui::Ui};

#[derive(Clone, Debug)]
pub(crate) enum PlatformEvent {
  KeyDown { code: KeyCode, text: Option<String> },
  KeyUp { code: KeyCode },
  MouseMove(Vec2),
  MouseDown(MouseButton),
  MouseUp(MouseButton),
  Wheel(Vec2),
  Resize { pw: u32, ph: u32, scale: f32 },
  CursorLeft,
  Blur
}

struct Host<A: App> {
  app: A,
  cx: Cx,
  pw: u32,
  ph: u32
}

impl<A: App> Host<A> {
  fn new(app: A) -> Self {
    let cx = Cx {
      input: Input::default(),
      dt: 0.0,
      time: 0.0,
      frame: 0,
      size: Vec2::new(1200.0, 800.0),
      scale: 1.0,
      gfx: Gfx::default(),
      ui: Ui::default(),
      quit: false
    };
    Host { app, cx, pw: 1200, ph: 800 }
  }

  /// Apply events, run one app frame, render. Returns true if the app wants to quit.
  fn step(&mut self, events: Vec<PlatformEvent>, dt: f64, gl: &mut GlBackend) -> bool {
    let cx = &mut self.cx;
    for ev in events {
      match ev {
        PlatformEvent::KeyDown { code, text } => {
          cx.input.keys.press(code);
          cx.input.key_events.push(code);
          if let Some(t) = text {
            cx.input.text.push_str(&t);
          }
        }
        PlatformEvent::KeyUp { code } => cx.input.keys.release(code),
        PlatformEvent::MouseMove(p) => cx.input.cursor = Some(p),
        PlatformEvent::CursorLeft => cx.input.cursor = None,
        PlatformEvent::MouseDown(b) => cx.input.mouse.press(b),
        PlatformEvent::MouseUp(b) => cx.input.mouse.release(b),
        PlatformEvent::Wheel(d) => cx.input.scroll += d,
        PlatformEvent::Resize { pw, ph, scale } => {
          (self.pw, self.ph) = (pw.max(1), ph.max(1));
          cx.scale = scale;
          cx.size = Vec2::new(self.pw as f32 / scale, self.ph as f32 / scale);
        }
        PlatformEvent::Blur => {
          cx.input.keys.release_all();
          cx.input.mouse.release_all();
        }
      }
    }
    cx.dt = dt.clamp(0.0, 0.25) as f32;
    cx.time += dt.max(0.0);
    cx.frame += 1;
    cx.ui.begin(&cx.input);
    self.app.frame(cx);
    cx.ui.layout(cx.size);
    gl.render(&mut cx.gfx, &cx.ui.out, self.pw, self.ph, cx.scale);
    cx.input.end_frame();
    cx.quit
  }
}

/// Seconds since start (monotonic).
pub fn now_secs() -> f64 {
  #[cfg(target_arch = "wasm32")]
  {
    web_sys::window().and_then(|w| w.performance()).map_or(0.0, |p| p.now() / 1000.0)
  }
  #[cfg(not(target_arch = "wasm32"))]
  {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
  }
}

/// Milliseconds since the Unix epoch (for seeding).
pub fn unix_millis() -> u64 {
  #[cfg(target_arch = "wasm32")]
  {
    js_sys::Date::now() as u64
  }
  #[cfg(not(target_arch = "wasm32"))]
  {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
  }
}

// ---------------------------------------------------------------------------
// Web
// ---------------------------------------------------------------------------

#[cfg(target_arch = "wasm32")]
pub fn run(app: impl App) {
  use {std::{cell::RefCell, rc::Rc},
       wasm_bindgen::{JsCast, closure::Closure}};
  std::panic::set_hook(Box::new(|info| {
    web_sys::console::error_1(&format!("panic: {info}").into());
  }));
  let window = web_sys::window().expect("no window");
  let document = window.document().expect("no document");
  let canvas: web_sys::HtmlCanvasElement = match document.get_element_by_id("trl-canvas") {
    Some(c) => c.dyn_into().unwrap(),
    None => {
      let c: web_sys::HtmlCanvasElement = document.create_element("canvas").unwrap().dyn_into().unwrap();
      c.set_id("trl-canvas");
      document.body().unwrap().append_child(&c).unwrap();
      c
    }
  };
  canvas.set_tab_index(0);
  let _ = canvas.focus();
  let opts = js_sys::Object::new();
  let _ = js_sys::Reflect::set(&opts, &"antialias".into(), &false.into());
  let _ = js_sys::Reflect::set(&opts, &"alpha".into(), &false.into());
  let _ = js_sys::Reflect::set(&opts, &"preserveDrawingBuffer".into(), &true.into());
  let ctx: web_sys::WebGl2RenderingContext =
    canvas.get_context_with_context_options("webgl2", &opts).unwrap().expect("WebGL2 unavailable").dyn_into().unwrap();
  let gl = glow::Context::from_webgl2_context(ctx);
  let renderer = Rc::new(RefCell::new(GlBackend::new(gl, true)));
  let events: Rc<RefCell<Vec<PlatformEvent>>> = Rc::new(RefCell::new(Vec::new()));
  document.set_title(&app.title());
  let host = Rc::new(RefCell::new(Host::new(app)));

  let resize = {
    let canvas = canvas.clone();
    let events = events.clone();
    move || {
      let win = web_sys::window().unwrap();
      let dpr = win.device_pixel_ratio() as f32;
      let rect = canvas.get_bounding_client_rect();
      let (cw, ch) = (rect.width().max(1.0), rect.height().max(1.0));
      let (pw, ph) = ((cw as f32 * dpr).round() as u32, (ch as f32 * dpr).round() as u32);
      if canvas.width() != pw || canvas.height() != ph {
        canvas.set_width(pw);
        canvas.set_height(ph);
      }
      events.borrow_mut().push(PlatformEvent::Resize { pw, ph, scale: dpr });
    }
  };
  resize();

  fn add<E: wasm_bindgen::convert::FromWasmAbi + 'static>(target: &web_sys::EventTarget, name: &str, f: impl FnMut(E) + 'static) {
    let c = Closure::<dyn FnMut(E)>::new(f);
    target.add_event_listener_with_callback(name, c.as_ref().unchecked_ref()).unwrap();
    c.forget();
  }

  let key_of = |e: &web_sys::KeyboardEvent| -> (KeyCode, Option<String>) {
    let k = e.key();
    let text = (k.chars().count() == 1 && !e.ctrl_key() && !e.meta_key()).then(|| k.clone());
    (KeyCode::from_code(&e.code()), text)
  };
  {
    let ev = events.clone();
    add::<web_sys::KeyboardEvent>(window.as_ref(), "keydown", move |e| {
      let (code, text) = key_of(&e);
      let passthrough = e.ctrl_key() || e.meta_key() || matches!(code, KeyCode::F5 | KeyCode::F11 | KeyCode::F12);
      if !passthrough {
        e.prevent_default();
      }
      ev.borrow_mut().push(PlatformEvent::KeyDown { code, text });
    });
  }
  {
    let ev = events.clone();
    add::<web_sys::KeyboardEvent>(window.as_ref(), "keyup", move |e| {
      let (code, _) = key_of(&e);
      ev.borrow_mut().push(PlatformEvent::KeyUp { code });
    });
  }
  let button = |b: i16| match b {
    0 => MouseButton::Left,
    1 => MouseButton::Middle,
    2 => MouseButton::Right,
    n => MouseButton::Other(n as u16)
  };
  {
    let ev = events.clone();
    let c = canvas.clone();
    add::<web_sys::MouseEvent>(canvas.as_ref(), "mousemove", move |e| {
      let r = c.get_bounding_client_rect();
      ev.borrow_mut().push(PlatformEvent::MouseMove(Vec2::new(
        (e.client_x() as f64 - r.left()) as f32,
        (e.client_y() as f64 - r.top()) as f32
      )));
    });
  }
  {
    let ev = events.clone();
    let c = canvas.clone();
    add::<web_sys::MouseEvent>(canvas.as_ref(), "mousedown", move |e| {
      let _ = c.focus();
      e.prevent_default();
      ev.borrow_mut().push(PlatformEvent::MouseDown(button(e.button())));
    });
  }
  {
    let ev = events.clone();
    add::<web_sys::MouseEvent>(window.as_ref(), "mouseup", move |e| {
      ev.borrow_mut().push(PlatformEvent::MouseUp(button(e.button())));
    });
  }
  {
    let ev = events.clone();
    add::<web_sys::MouseEvent>(canvas.as_ref(), "mouseleave", move |_e| {
      ev.borrow_mut().push(PlatformEvent::CursorLeft);
    });
  }
  add::<web_sys::MouseEvent>(canvas.as_ref(), "contextmenu", |e| e.prevent_default());
  {
    let ev = events.clone();
    add::<web_sys::WheelEvent>(canvas.as_ref(), "wheel", move |e| {
      e.prevent_default();
      let scale = match e.delta_mode() {
        0 => 1.0 / 100.0,
        _ => 1.0
      };
      ev.borrow_mut().push(PlatformEvent::Wheel(Vec2::new(-(e.delta_x() * scale) as f32, -(e.delta_y() * scale) as f32)));
    });
  }
  {
    let ev = events.clone();
    add::<web_sys::FocusEvent>(window.as_ref(), "blur", move |_e| ev.borrow_mut().push(PlatformEvent::Blur));
  }
  {
    let r = resize.clone();
    add::<web_sys::UiEvent>(window.as_ref(), "resize", move |_e| r());
  }

  // Frame loop.
  let f: Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>> = Rc::new(RefCell::new(None));
  let g = f.clone();
  let mut last: Option<f64> = None;
  *g.borrow_mut() = Some(Closure::new(move |ts: f64| {
    resize();
    let dt = last.map_or(1.0 / 60.0, |l| (ts - l) / 1000.0);
    last = Some(ts);
    let evs = std::mem::take(&mut *events.borrow_mut());
    host.borrow_mut().step(evs, dt, &mut renderer.borrow_mut());
    web_sys::window()
      .unwrap()
      .request_animation_frame(f.borrow().as_ref().unwrap().as_ref().unchecked_ref())
      .unwrap();
  }));
  window.request_animation_frame(g.borrow().as_ref().unwrap().as_ref().unchecked_ref()).unwrap();
}

// ---------------------------------------------------------------------------
// Native
// ---------------------------------------------------------------------------

#[cfg(not(target_arch = "wasm32"))]
pub fn run(app: impl App) {
  use {glutin::{config::ConfigTemplateBuilder,
                context::{ContextApi, ContextAttributesBuilder, NotCurrentGlContext, Version},
                display::{GetGlDisplay, GlDisplay},
                surface::{GlSurface, SwapInterval}},
       glutin_winit::{DisplayBuilder, GlWindow},
       raw_window_handle::HasWindowHandle,
       std::num::NonZeroU32,
       winit::{dpi::LogicalSize,
               event::{ElementState, Event, MouseScrollDelta, WindowEvent},
               event_loop::{ControlFlow, EventLoop},
               keyboard::PhysicalKey}};

  let (title, w, h) = (app.title(), 1200.0, 800.0);
  let mut host = Host::new(app);
  let event_loop = EventLoop::new().expect("event loop");
  let attrs = winit::window::Window::default_attributes().with_title(title).with_inner_size(LogicalSize::new(w, h));
  let template = ConfigTemplateBuilder::new().with_alpha_size(8);
  let (window, gl_config) = DisplayBuilder::new()
    .with_window_attributes(Some(attrs))
    .build(&event_loop, template, |mut configs| configs.next().expect("no GL config"))
    .expect("failed to create window");
  let window = window.expect("no window");
  let raw = window.window_handle().ok().map(|h| h.as_raw());
  let display = gl_config.display();
  let ctx_attrs = ContextAttributesBuilder::new().with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3)))).build(raw);
  let not_current = unsafe { display.create_context(&gl_config, &ctx_attrs) }.expect("GL context");
  let surf_attrs = window.build_surface_attributes(Default::default()).expect("surface attrs");
  let surface = unsafe { display.create_window_surface(&gl_config, &surf_attrs) }.expect("surface");
  let context = not_current.make_current(&surface).expect("make current");
  let _ = surface.set_swap_interval(&context, SwapInterval::Wait(NonZeroU32::new(1).unwrap()));
  let gl = unsafe { glow::Context::from_loader_function_cstr(|s| display.get_proc_address(s)) };
  let mut renderer = GlBackend::new(gl, false);

  let mut events: Vec<PlatformEvent> = Vec::new();
  let size = window.inner_size();
  events.push(PlatformEvent::Resize { pw: size.width, ph: size.height, scale: window.scale_factor() as f32 });
  let mut last = std::time::Instant::now();
  let mut modifiers_ctrl = false;

  #[allow(deprecated)]
  let _ = event_loop.run(move |event, elwt| {
    elwt.set_control_flow(ControlFlow::Poll);
    match event {
      Event::WindowEvent { event, .. } => match event {
        WindowEvent::CloseRequested => elwt.exit(),
        WindowEvent::Resized(s) => {
          if s.width > 0 && s.height > 0 {
            surface.resize(&context, NonZeroU32::new(s.width).unwrap(), NonZeroU32::new(s.height).unwrap());
          }
          events.push(PlatformEvent::Resize { pw: s.width, ph: s.height, scale: window.scale_factor() as f32 });
        }
        WindowEvent::ModifiersChanged(m) => modifiers_ctrl = m.state().control_key(),
        WindowEvent::KeyboardInput { event, .. } => {
          let code = match event.physical_key {
            PhysicalKey::Code(c) => {
              let name = format!("{c:?}");
              match name.as_str() {
                "SuperLeft" => KeyCode::SuperLeft,
                "SuperRight" => KeyCode::SuperRight,
                n => KeyCode::from_code(n)
              }
            }
            _ => KeyCode::Unidentified
          };
          match event.state {
            ElementState::Pressed => {
              let text = event.text.as_ref().map(|t| t.to_string()).filter(|t| !t.chars().any(char::is_control) && !modifiers_ctrl);
              events.push(PlatformEvent::KeyDown { code, text });
            }
            ElementState::Released => events.push(PlatformEvent::KeyUp { code })
          }
        }
        WindowEvent::CursorMoved { position, .. } => {
          let s = window.scale_factor();
          events.push(PlatformEvent::MouseMove(Vec2::new((position.x / s) as f32, (position.y / s) as f32)));
        }
        WindowEvent::CursorLeft { .. } => events.push(PlatformEvent::CursorLeft),
        WindowEvent::MouseInput { state, button, .. } => {
          let b = match button {
            winit::event::MouseButton::Left => MouseButton::Left,
            winit::event::MouseButton::Right => MouseButton::Right,
            winit::event::MouseButton::Middle => MouseButton::Middle,
            winit::event::MouseButton::Back => MouseButton::Other(3),
            winit::event::MouseButton::Forward => MouseButton::Other(4),
            winit::event::MouseButton::Other(n) => MouseButton::Other(n)
          };
          events.push(match state {
            ElementState::Pressed => PlatformEvent::MouseDown(b),
            ElementState::Released => PlatformEvent::MouseUp(b)
          });
        }
        WindowEvent::MouseWheel { delta, .. } => {
          let d = match delta {
            MouseScrollDelta::LineDelta(x, y) => Vec2::new(x, y),
            MouseScrollDelta::PixelDelta(p) => Vec2::new(p.x as f32 / 100.0, p.y as f32 / 100.0)
          };
          events.push(PlatformEvent::Wheel(d));
        }
        WindowEvent::Focused(false) => events.push(PlatformEvent::Blur),
        WindowEvent::RedrawRequested => {
          let now = std::time::Instant::now();
          let dt = (now - last).as_secs_f64();
          last = now;
          let evs = std::mem::take(&mut events);
          if host.step(evs, dt, &mut renderer) {
            elwt.exit();
          }
          let _ = surface.swap_buffers(&context);
        }
        _ => {}
      },
      Event::AboutToWait => window.request_redraw(),
      _ => {}
    }
  });
}
