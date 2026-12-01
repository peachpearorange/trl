//! Derive macros for the in-crate engine (`crate::engine`). Hand-rolled token
//! parsing keeps this crate dependency-free; it only understands the struct /
//! enum shapes the game actually uses (plain generics, named fields).

use proc_macro::{Delimiter, TokenStream, TokenTree};

struct Header {
  name: String,
  /// Raw generics text without angle brackets, e.g. `'w, 's` or `T: Clone`.
  generics: Vec<Vec<TokenTree>>,
  body: Option<proc_macro::Group>
}

fn parse_header(input: TokenStream) -> Header {
  let tokens: Vec<TokenTree> = input.into_iter().collect();
  let mut i = 0;
  // Skip attributes / visibility until `struct` or `enum`.
  while i < tokens.len() {
    if let TokenTree::Ident(id) = &tokens[i] {
      let s = id.to_string();
      if s == "struct" || s == "enum" || s == "union" {
        break;
      }
    }
    i += 1;
  }
  i += 1;
  let name = tokens[i].to_string();
  i += 1;
  let mut generics: Vec<Vec<TokenTree>> = Vec::new();
  if i < tokens.len()
    && let TokenTree::Punct(p) = &tokens[i]
    && p.as_char() == '<'
  {
    i += 1;
    let mut depth = 1;
    let mut cur: Vec<TokenTree> = Vec::new();
    while i < tokens.len() {
      let t = tokens[i].clone();
      i += 1;
      if let TokenTree::Punct(p) = &t {
        match p.as_char() {
          '<' => depth += 1,
          '>' => {
            depth -= 1;
            if depth == 0 {
              break;
            }
          }
          ',' if depth == 1 => {
            generics.push(std::mem::take(&mut cur));
            continue;
          }
          _ => {}
        }
      }
      cur.push(t);
    }
    if !cur.is_empty() {
      generics.push(cur);
    }
  }
  let body = tokens[i..].iter().find_map(|t| match t {
    TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => Some(g.clone()),
    _ => None
  });
  Header { name, generics, body }
}

fn tokens_to_string(ts: &[TokenTree]) -> String {
  ts.iter().cloned().collect::<TokenStream>().to_string()
}

/// Name-only generic argument (`'a` or `T`) for each generic parameter.
fn generic_arg(param: &[TokenTree]) -> String {
  match &param[0] {
    TokenTree::Punct(p) if p.as_char() == '\'' => format!("'{}", param[1]),
    other => other.to_string()
  }
}

fn impl_marker(input: TokenStream, trait_path: &str) -> TokenStream {
  let h = parse_header(input);
  let impl_generics = h.generics.iter().map(|g| tokens_to_string(g)).collect::<Vec<_>>().join(", ");
  let args = h.generics.iter().map(|g| generic_arg(g)).collect::<Vec<_>>().join(", ");
  let code = if h.generics.is_empty() {
    format!("impl {trait_path} for {} {{}}", h.name)
  } else {
    format!("impl<{impl_generics}> {trait_path} for {}<{args}> {{}}", h.name)
  };
  code.parse().unwrap()
}

#[proc_macro_derive(Component)]
pub fn derive_component(input: TokenStream) -> TokenStream {
  impl_marker(input, "crate::engine::ecs::Component")
}

#[proc_macro_derive(Resource)]
pub fn derive_resource(input: TokenStream) -> TokenStream {
  impl_marker(input, "crate::engine::ecs::Resource")
}

#[proc_macro_derive(Message)]
pub fn derive_message(input: TokenStream) -> TokenStream {
  impl_marker(input, "crate::engine::message::Message")
}

#[proc_macro_derive(SystemSet)]
pub fn derive_system_set(input: TokenStream) -> TokenStream {
  impl_marker(input, "crate::engine::schedule::SystemSet")
}

#[proc_macro_derive(Asset)]
pub fn derive_asset(input: TokenStream) -> TokenStream {
  impl_marker(input, "crate::engine::assets::Asset")
}

/// Replace every lifetime in `lifetimes` with `replacement` inside a token stream.
fn replace_lifetimes(ts: TokenStream, lifetimes: &[String], replacement: &[String]) -> TokenStream {
  let mut out: Vec<TokenTree> = Vec::new();
  let mut iter = ts.into_iter().peekable();
  while let Some(t) = iter.next() {
    match t {
      TokenTree::Punct(p) if p.as_char() == '\'' => {
        if let Some(TokenTree::Ident(id)) = iter.peek().cloned() {
          let name = id.to_string();
          if let Some(pos) = lifetimes.iter().position(|l| *l == name) {
            iter.next();
            let rep: TokenStream = replacement[pos].parse().unwrap();
            out.extend(rep);
            continue;
          }
        }
        out.push(TokenTree::Punct(p));
      }
      TokenTree::Group(g) => {
        let inner = replace_lifetimes(g.stream(), lifetimes, replacement);
        let mut ng = proc_macro::Group::new(g.delimiter(), inner);
        ng.set_span(g.span());
        out.push(TokenTree::Group(ng));
      }
      other => out.push(other)
    }
  }
  out.into_iter().collect()
}

#[proc_macro_derive(SystemParam)]
pub fn derive_system_param(input: TokenStream) -> TokenStream {
  let h = parse_header(input);
  let lifetimes: Vec<String> = h
    .generics
    .iter()
    .filter_map(|g| match &g[0] {
      TokenTree::Punct(p) if p.as_char() == '\'' => Some(g[1].to_string()),
      _ => None
    })
    .collect();
  let body = h.body.expect("SystemParam derive needs named fields");
  // Split fields: [attrs] [vis] name : Type ,
  let toks: Vec<TokenTree> = body.stream().into_iter().collect();
  let mut fields: Vec<(String, TokenStream)> = Vec::new();
  let mut i = 0;
  while i < toks.len() {
    // skip attributes
    if let TokenTree::Punct(p) = &toks[i]
      && p.as_char() == '#'
    {
      i += 2;
      continue;
    }
    if let TokenTree::Ident(id) = &toks[i]
      && id.to_string() == "pub"
    {
      i += 1;
      if let Some(TokenTree::Group(g)) = toks.get(i)
        && g.delimiter() == Delimiter::Parenthesis
      {
        i += 1;
      }
      continue;
    }
    let name = toks[i].to_string();
    i += 2; // name + ':'
    let mut depth = 0i32;
    let mut ty: Vec<TokenTree> = Vec::new();
    while i < toks.len() {
      if let TokenTree::Punct(p) = &toks[i] {
        match p.as_char() {
          '<' => depth += 1,
          '>' => depth -= 1,
          ',' if depth == 0 => {
            i += 1;
            break;
          }
          _ => {}
        }
      }
      ty.push(toks[i].clone());
      i += 1;
    }
    fields.push((name, ty.into_iter().collect()));
  }
  let statics: Vec<String> = lifetimes.iter().map(|_| "'static".to_string()).collect();
  let new_lts: Vec<String> = (0..lifetimes.len()).map(|k| format!("'__l{k}")).collect();
  let static_tys: Vec<String> = fields
    .iter()
    .map(|(_, ty)| replace_lifetimes(ty.clone(), &lifetimes, &statics).to_string())
    .collect();
  let name = &h.name;
  let lt_params = lifetimes.iter().map(|l| format!("'{l}")).collect::<Vec<_>>().join(", ");
  let self_ty = if lifetimes.is_empty() { name.clone() } else { format!("{name}<{lt_params}>") };
  // Item<'__w, '__s> = Name<first->'__w, second->'__s>
  let item_args: Vec<String> = (0..lifetimes.len())
    .map(|k| if k == 0 { "'__w".to_string() } else { "'__s".to_string() })
    .collect();
  let _ = new_lts;
  let item_ty = if lifetimes.is_empty() { name.clone() } else { format!("{name}<{}>", item_args.join(", ")) };
  let state_ty = format!(
    "({})",
    static_tys.iter().map(|t| format!("<{t} as crate::engine::system::SystemParam>::State,")).collect::<String>()
  );
  let inits = static_tys
    .iter()
    .map(|t| format!("<{t} as crate::engine::system::SystemParam>::init_state(world),"))
    .collect::<String>();
  let validates = static_tys
    .iter()
    .enumerate()
    .map(|(k, t)| format!("&& <{t} as crate::engine::system::SystemParam>::validate(&state.{k}, world)"))
    .collect::<String>();
  let applies = static_tys
    .iter()
    .enumerate()
    .map(|(k, t)| format!("<{t} as crate::engine::system::SystemParam>::apply(&mut state.{k}, world);"))
    .collect::<String>();
  let gets = fields
    .iter()
    .zip(static_tys.iter())
    .enumerate()
    .map(|(k, ((fname, _), t))| {
      format!("{fname}: <{t} as crate::engine::system::SystemParam>::get_param(&mut state.{k}, world, ticks),")
    })
    .collect::<String>();
  let impl_lts = if lifetimes.is_empty() { String::new() } else { format!("<{lt_params}>") };
  let code = format!(
    "unsafe impl{impl_lts} crate::engine::system::SystemParam for {self_ty} {{
       type State = {state_ty};
       type Item<'__w, '__s> = {item_ty};
       fn init_state(world: &mut crate::engine::ecs::World) -> Self::State {{ ({inits}) }}
       fn validate(state: &Self::State, world: &crate::engine::ecs::World) -> bool {{ true {validates} }}
       unsafe fn get_param<'__w, '__s>(state: &'__s mut Self::State, world: crate::engine::ecs::WorldPtr<'__w>, ticks: crate::engine::ecs::Ticks) -> Self::Item<'__w, '__s> {{
         unsafe {{ {name} {{ {gets} }} }}
       }}
       fn apply(state: &mut Self::State, world: &mut crate::engine::ecs::World) {{ {applies} }}
     }}"
  );
  code.parse().unwrap()
}
