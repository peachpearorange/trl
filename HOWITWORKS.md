# Project Context for Future Agents

This file captures how this repository is organized and how the runtime works, so future tasks can skip repeated discovery.

Future agents: when you discover non-obvious behavior, ordering constraints, hidden coupling, or any tricky "gotcha" about how this codebase works, add it to this file in the relevant section (or create a short new section). Keep this document updated as a living map.

## What This Repo Is

- Rust game on a small in-crate engine (`src/engine/`, no Bevy). Primary
  target is single-threaded wasm (WebGL2); native (winit + glutin, OpenGL 3.3)
  works too and is what dev tooling uses to write repo files.
- One binary, `trl` (`src/main.rs`). `--features dev` adds the content tools
  (`src/dev/`): F2 level editor (was the `editor` binary), F3 sprite editor
  (was `spryte.py`), F4 proc-gen parameter editor; F1 returns to the game.
- Core gameplay uses ECS systems in `src/main.rs` plus subsystem modules.

## Engine (`src/engine/`)

The engine mirrors the subset of the Bevy API the game was written against, so
gameplay code still reads `Query`, `Res`, `Commands`, `Single`, etc. Key
differences / gotchas:

- `ecs.rs` / `query.rs` / `system.rs`: sparse-set components, function systems
  with param injection, change ticks (`Changed`, `Added`, `is_changed`).
  `#[derive(Component | Resource | SystemSet | SystemParam | Message | Asset)]`
  come from the `macros/` proc-macro crate (generated paths are
  `crate::engine::…`, so derives only work inside this crate).
- `Commands` are applied right after **each** system (no sync points to think
  about; `ApplyDeferred` is a no-op).
- Bevy "required components" are emulated with `Component::on_insert`:
  `Camera2d`, `Camera`, `Sprite`, `Mesh2d`, `Text2d`, `TilemapChunk` and
  `ParticleEffect` add `Transform` + `Visibility` if missing. Game queries rely
  on this (e.g. `&mut Visibility` on glyph entities).
- A system whose params fail validation (missing resource, `Single` not
  matching exactly one entity) is skipped silently, like Bevy.
- Schedules: `PreStartup/Startup/PostStartup` once, then
  `First/PreUpdate/Update/PostUpdate/Last` per frame. Ordering = chains,
  `before/after`, set chains; ties keep insertion order. A tuple's `run_if`
  is evaluated once per frame, before its first system runs.
- `Last` runs engine bookkeeping: asset-server flush, particles, transform +
  visibility propagation (`GlobalTransform`, `InheritedVisibility`), UI layout.
  Rendering happens after `Last` (`platform.rs` → `render/gl.rs`).
- Assets are ref-counted (`Handle` holds an `Arc`); unreferenced assets are
  dropped once per frame. `Assets::get_mut` bumps the asset version, which
  re-uploads it to the GPU next frame — only call it when the value changes.
- `RenderLayers` are inherited from the nearest ancestor that has them.

### Rendering (`render/`)

- Every camera renders into an sRGB offscreen texture stored top-row-first
  (y-flipped projection), so `gl_FragCoord.y` counts down from the top like
  wgpu did. The window camera's target is blitted + sRGB-encoded at the end.
- Materials are `Material2d` impls that return a GLSL ES 3.0 fragment body and
  their uniforms/textures (`MaterialDraw`); see `recolor.rs`, `shadow.rs`,
  `outline.rs`, `post_process.rs` (display composite).
- Tilemaps are composed on the CPU each time the visible tile window or its
  tile data changes, then drawn as one quad. `post_process::ccl_recolor` runs
  on that composed image (connected same-colour blobs get a stable
  brightness jitter); it replaced a WebGPU compute pass.
- Particles (`particles.rs`) are CPU-simulated squares in world space.
- UI (`ui.rs`) is immediate-mode: systems push a `Node` tree into `UiTree`
  every frame; `UiInput` reports hover/clicks against last frame's layout
  (ids from `ui_id`). Text uses `assets/fonts/FiraMono-subset.ttf`; glyphs
  missing from the subset fall back to ASCII.

## Entrypoints

- `src/main.rs`
  - Builds initial galaxy/location state
  - Inserts core resources (`Galaxy`, `Ship`, `CurrentZone`, UI/resources)
  - Registers plugins (`UiPlugin`, `ParticlesPlugin`, `PostProcessPlugin`, `OutlinePlugin`)
  - Spawns world/player/cameras
  - Runs per-frame simulation + rendering systems
- `src/dev/` (only with `--features dev`)
  - `level_editor.rs` + `level_editor/ui.rs`: canvas editor, WFC preview (G),
    save/load (`editor_saves/`), prefab export (E → `editor_export.txt`)
  - `sprite_editor.rs`: 20×20 mask sprites in `assets/textures/space_qud`
  - `procgen.rs`: natural-planet parameters + minimap preview; "Use for Vera
    Spera" overrides the in-game generator for this run
  - `storage.rs`: native = repo files; web = localStorage + browser download
  - Tools pause the game: `main.rs` gates the game's Update sets and
    `ui::GameUi` with `dev::game_active`.

## Runtime Model (High Level)

- Authoritative world content is stored in `Galaxy` (`src/galaxy.rs`).
- Play happens in a merged active zone (`CurrentZone(ActiveZone)`) from `src/active_zone.rs`.
- Entity tile occupancy is indexed each frame in `TileEntityIndex` (`src/combat.rs`) and reused by AI + interactions.
- Visibility is maintained through `Fov` (`src/level.rs` + update systems in `src/main.rs`).
- UI is resource-driven:
  - gameplay systems update state/resources/log
  - `src/ui.rs` sync systems mirror that into display resources; `build_ui`
    rebuilds the immediate-mode tree from them every frame

## Main Gameplay Loop

Most orchestration lives in `src/main.rs`:

- Input and movement (`accumulate_dir`, `player_input`)
- Interaction resolution (`resolve_bump_interact`, `apply_bump_auto_interact`)
- Menus/dialogue/crafting handlers
- Deferred actions application:
  - navigation
  - chest/loot flushing
  - bed save application
- Simulation scheduling via frame/tick resources (`RenderFrame`, `Clock`, `TurnBasedWorldState`) and sim-step sets

## Major Subsystems and Where They Live

- Entity/component model + object constructors: `src/entities.rs`
- Combat, AI, pathing, status ticking: `src/combat.rs`
- Abilities/loadout targeting/cooldowns: `src/abilities.rs`
- Path/trajectory overlay: `src/path_overlay.rs`
- UI plugin and display sync: `src/ui.rs`
- Tile/sprite/palette/render metadata:
  - `src/tiles.rs`
  - `src/sprites.rs`
- Prefabs and stamping helpers: `src/prefabs.rs`
- Loot + crafting:
  - `src/loot.rs`
  - `src/crafting.rs`
- Docking and ship:
  - `src/docking.rs`
  - `src/ship.rs`
- Visual effects/render layers:
  - particles: `src/particles.rs`
  - outlines: `src/outline.rs`
  - post-process pipeline: `src/post_process.rs`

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

- `Location` components are the authoritative tile positions for entities.
- `TileEntityIndex` is rebuilt from those positions and should be consulted when adding AI/interaction logic.
- Deferred generation is used for some locations; `Galaxy` can materialize those on demand when docking/navigation occurs.
- Ability UI and targeting are resource-driven (`TargetingState`, ability slot resources) rather than direct UI mutation.
- Zone navigation (`apply_pending_navigation`) **despawns every tilemap chunk + entity and respawns fresh ones**, and resets `Fov`. Any cached per-tile *visual* state that persists across frames (e.g. the FOV fade `brightness` grid in `update_fov_visuals`) must key off the live chunk `Entity` and reset when it changes — otherwise stale state plus a "skip if unchanged" optimization leaves the new empty chunk unwritten.
- `update_fov` rebuilds `Fov` from scratch *every* frame (in the ungated `EveryFrame` set) from the level's opaque tiles plus all `BlocksSight` entities (closed doors). It mutates the resource unconditionally, so `Fov.is_changed()` is effectively always true — don't gate visuals on it.
- `Assets::get_mut` bumps the asset's version **whether or not you write a different value**; for images that means a GPU re-upload. Only `get_mut` when the value actually changes, and gate per-entity visual systems on `Visibility::Hidden` so off-FOV entities don't churn (`update_fov_visuals` sets each `GlyphVisual` entity's `Visibility` from `fov.is_visible`).

## Practical "Where To Edit" Guide

- Add a new player action or interact behavior: `src/main.rs`, `src/entities.rs`, maybe `src/ui.rs`
- Add a new enemy behavior: `src/combat.rs` (+ object definition in `src/entities.rs`)
- Add a new item/loot/craft chain: `src/level.rs`, `src/loot.rs`, `src/crafting.rs`, `src/entities.rs`
- Add a new location type:
  - handcrafted: `src/locations/*.rs` + registration in startup path
  - procedural: `src/locations/planet_gen.rs` or `src/locations/station_gen.rs`
- Add visual effects/presentation:
  - particles/outlines/post: corresponding module above
  - tile art/palette behavior: `src/sprites.rs` and `src/tiles.rs`

## Files Worth Treating Carefully

- `src/main.rs`: central orchestration and system ordering; small ordering changes can have large side effects.
- `src/entities.rs`: many constructors and shared gameplay definitions.
- `src/combat.rs`: dense AI/combat logic with multiple systems depending on shared resources.
- `src/locations/planet_gen.rs`: large procedural pipeline, easy to introduce regressions if touched broadly.

