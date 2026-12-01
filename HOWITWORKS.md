# Project Context for Future Agents

This file captures how this repository is organized and how the runtime works, so future tasks can skip repeated discovery.

Future agents: when you discover non-obvious behavior, ordering constraints, hidden coupling, or any tricky "gotcha" about how this codebase works, add it to this file in the relevant section (or create a short new section). Keep this document updated as a living map.

## What This Repo Is

- Rust game on a small in-crate engine (`src/engine/`, no Bevy, no ECS).
  Primary target is single-threaded wasm (WebGL2); native (winit + glutin,
  OpenGL 3.3) works too and is what dev tooling uses to write repo files.
- One binary, `trl` (`src/main.rs`). `--features dev` adds the content tools
  (`src/dev/`): F2 level editor, F3 sprite editor, F4 proc-gen parameter
  editor; F1 returns to the game.
- Game state is plain data; rules are plain functions over it.

## Engine (`src/engine/`)

- `App` trait: `frame(&mut self, cx: &mut Cx)` once per display frame.
  `platform.rs` owns the window / canvas, turns events into `Cx.input`,
  calls the app, lays out the UI and renders. Nothing else is retained by
  the engine between frames except images.
- `Cx` = `input` (keys/mouse held, pressed, released this frame; typed text;
  wheel), `dt`, `time`, `frame`, `size` (logical px), `scale`, `gfx`, `ui`,
  `quit`.
- `gfx.rs`: immediate draw API. `cx.gfx.pass(target, clear, view)` returns
  a `Pass`; push `Sprite`s (texture + `Shade`: `Tint`, `Recolor` (black →
  primary, white → secondary), `Shadow`, `Outline`), text, or a full-target
  `Custom` GLSL pass. `View { origin, zoom }` maps world (y down) to logical
  px. `Target::Off(n)` are screen-sized offscreen textures readable later as
  `Tex::Target(n)`. Passes run in the order started; draws sort by z.
- `Images`: `add`, `load(path)` (cached), `get_mut` / `set` (bumps the
  version → re-upload). Ids live until `remove`.
- `gl.rs`: all targets are sRGB and top-row-first, so `gl_FragCoord.y`
  counts down from the top; the screen buffer is blitted + encoded last.
  Sprites, text and UI rects share one batched shader (mode per vertex);
  batches break only on texture change.
- `ui.rs`: immediate-mode flexbox subset. Push `Node` trees into `cx.ui`;
  `cx.ui.clicked` / `hovered` / `over_ui` come from last frame's layout
  (`ui_id(name, idx)` ids).
- `particles.rs`: CPU emitters (`Particles::spawn(effect, pos, ttl)`).
- `image.rs`: `Image` + raw asset bytes (rust-embed on wasm, disk natively).

## Game structure

- `entities.rs`: `Object { pos: Pos, name, glyph, solid, opaque, compass,
  light, kind: Kind, vis: Visual }`. `Kind` is an enum: `Prop`, `Tree`,
  `Door`, `Chest`, `Bed`, consoles, `Elevator`, `Item`, `Cloud`, `Grenade`,
  `Creature(Box<Creature>)`, `Corpse`. `Creature` holds stats, loadout,
  statuses and a `Mind` (`Player`, `Enemy { timers, drift }`,
  `Npc { wander, dialogue, follower }`). Blueprints are constructor fns
  (`Object::rat_soldier()`, `Object::door()`, …) plus builders (`.named()`,
  `.stats()`, `.glyph()`, `.gear()`, `.solid()`, `.dialogue()`, …).
  `Objects` is a generational arena keyed by `Id`.
- `world.rs`: `World` = objects + player id + inventory + galaxy + ship +
  active zone + FOV + tile index + clock + log + quests + bed save, plus
  helpers (spawn, items, logging, `navigate` (docking + re-projecting every
  object), `materialize`, death/respawn). Rules push `Fx` events for visuals.
- `combat.rs`: `world_step(w)` – everything one sim step does: deaths/loot,
  enemy AI (flow field), enemy abilities, statuses, grenades, bullets,
  clouds, NPC wander/followers, airlocks.
- `actions.rs`: menus (`Menu` enum: creator, pause, interact, crafting,
  dialogue, quest log), interaction options per tile, `dispatch(Action)`,
  `player_turn` (move / bump / attack / wait).
- `abilities.rs`: ability bar from the loadout, cooldowns, firing.
- `view.rs`: draws a frame. Tiles: per-tile FOV fade, visible window
  composed on the CPU from the baked tileset (cached by content hash), then
  `blobs::ccl_recolor` brightness jitter → target 0. Objects (shadow,
  outline, sprite; stacking, lunge, loot arc, death shrink, flash, walk
  frames) → target 1. `DISPLAY_FS` composites both, waves liquids, dims by
  the R8 FOV lightmap, aberration + scanlines. `fx.rs` turns `Fx` into
  particles.
- `hud.rs`: builds the HUD / menus from the world every frame.
- `game.rs`: `Game` (the `App`): input → menus or world input → sim step
  timing → view → HUD. Tests here dock at every location and time frames.

## Main Loop and Timing

- Real time: a world step every `RENDER_FRAMES_PER_SIM_STEP` (8) frames.
- Turn based: a step when the player has input or owes turns
  (`clock.pending`), at most every 8 frames. `clock.spend_turn()` is how an
  action costs time; `enemy_ai` pays one pending turn per step.
- Menus own input while open (`actions::menu_input` returns true).
- World coordinates: tile (x, y) covers `[x·TILE, (x+1)·TILE)`, y down.

## Content Generation and Locations

- Procedural:
  - planets: `src/locations/planet_gen.rs` (WFC in `build.rs` + editor-exported grids)
  - stations: `src/locations/station_gen.rs`
  - caves: `src/locations/cave_gen.rs` — shared multi-level cave generator used
    by every planet (`planet_gen.rs` and `natural_planet.rs` both call
    `cave_gen::generate_caves`). Cavern-graph carving (dart-thrown cavern
    blobs + MST-with-loops wobbly tunnels, floor-only roughening, so
    connectivity is guaranteed by construction), 2–4 stacked underground
    levels per planet (it *grows* `loc.levels`/`loc.depth` beyond the depth
    the Location was created with), per-level themes (Rocky/Fungal/Flooded/
    Crystal/Molten — each picks creatures, pools, decor), surface entrances
    via `Object::cave_entrance/cave_exit` and deeper stairs via
    `Object::passage_down/passage_up` (entities.rs). Placement is driven by
    a BFS distance map from each level's entry stairs: creatures spawn ≥14
    steps in, loot chests/supply caches go to the farthest caverns.
  - experimental layered-noise planet: `src/locations/natural_planet.rs`
    (elevation + moisture + detail noise fields, water-fragmentation pass,
    smoothstep tree density, long rock-wall ridges that limit movement,
    Tile::Ground dirt patches and rock skirts, starting-zone seed,
    biome-scoped creature scatter with alien-weighted fauna, registered as
    LocationId `(13, 0, 0)` = "Vera Spera" in `main.rs`)
  - icy planet with a settlement: `src/locations/icy_planet.rs` ("Brume",
    LocationId `(14, 0, 0)`, registered deferred in `main.rs`). Same
    layered-noise approach as `natural_planet` (reuses its now-pub
    `NoiseField`, `smoothstep`, and `place_ship_dock(level, fill_tile)`):
    frozen seas (DeepWater cores ringed by walkable IceFloor), snowdrift
    fragmentation, gravel shorelines, alternating glacier/rock ridges, a
    mid-elevation taiga tree belt, crystal ice spires. After
    `cave_gen::generate_caves`, a six-house village (prefab houses with
    residents and furniture, lamp posts, sheep pen, trampled paths) is
    stamped on the buildable patch nearest the dock — site selection avoids
    cave entrances because entrance/exit pairs can't be moved after the
    fact. The village cellar is a *separate level appended after the cave
    levels* (index `levels.len()`), reached by Elevator pairs that jump z
    directly — level index doesn't have to match physical depth, and
    appending avoids colliding with cave-level geometry and spawns.
- Hand-authored locations:
  - `src/locations/starter_planet.rs`
  - `src/locations/meridian_station.rs`
  - `src/locations/gamma_station.rs`
  - `src/locations/mushroom_planet.rs`
  - `src/locations/lava_planet.rs`
  - `src/locations/asteroid_field.rs`
- Reusable NPC definitions/dialogue:
  - `src/npcs/*.rs`

## Data Flow Notes That Save Time

- `World.index` (objects per tile) is rebuilt by `reindex()` in
  `world_step` and `navigate`; `spawn` adds to it. Moves via `pos.move_to`
  don't update it until the next rebuild, and `at_tile` filters dead ids.
- `navigate` swaps the zone, re-projects every object (`Pos::At` ↔
  `Pos::Dormant` per active world), bumps `zone_gen` (the view resets its
  FOV fade on that) and materializes unvisited locations once.
- Visual state lives in `Object.vis`, owned by `view.rs`; `vis.ready =
  false` snaps an object to its tile next frame.

## Practical "Where To Edit" Guide

- New player action / interaction: `actions.rs` (+ `Kind` in `entities.rs`)
- New enemy behaviour: `combat.rs` (+ blueprint in `entities.rs`)
- New item / loot / recipe: `level.rs`, `loot.rs`, `crafting.rs`
- New location: `locations/*.rs`, registered in `game::build_galaxy`
- Visuals: `view.rs`, `fx.rs`, `sprites.rs`, `tiles.rs`; UI: `hud.rs`

## Files Worth Treating Carefully

- `game.rs`: frame order (menus → input → player turn → world step → view).
- `combat.rs`: step order inside `world_step` matters (deaths before AI,
  reindex before NPCs).
- `locations/planet_gen.rs`: large procedural pipeline.
