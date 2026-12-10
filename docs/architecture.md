# Architecture

Trazo is a Rust 2024 workspace. The root package builds the native desktop executable and links the local libraries in `crates/`. The desktop application runs its MCP server and owns the open project.

Trazo connects architectural modelling, preliminary engineering, and project documentation (see the [project principles](mission.md)). Its architecture keeps the model and validation rules consistent across desktop interaction, exports, and assistant-driven changes.

## Design principles

1. **MCP is the operational centre.** Every capability is reachable as an MCP tool that runs against the open project (`app/mcp_tools`). The interface is where the person sees, confirms and adjusts what the assistant did; a feature that only exists behind a button is unfinished.
2. **The domain contests the AI.** The assistant supplies inputs. The deterministic rules in `src/domain` (`verdict`, `limits`, `structure`, …) and its libraries compute the results. The domain records the origin of hypotheses (soil, concrete, loads, wind) and refuses green for favourable hypotheses without evidence (rule 10 of the [safety contract](../ROADMAP.md#engineering-in-trazo-the-safety-contract), #168–#172).
3. **Protection before features.** Results show a traffic light and a plain sentence before the formula; outside a method's limits the domain refuses instead of extrapolating.
4. **Architecture, not just lines.** The model knows what a wall, a room and a door are and how they relate. Moving a wall between two rooms updates both rooms, their openings and the dimensions.
5. **One project model, one file.** Simple and advanced workflows edit the same project, with the same real measurements.
6. **The domain has no UI.** Everything in `src/domain` is plain Rust with no egui types, so the canvas, the exporters and the AI tools share the same rules. The room-label placement in `domain/label_layout.rs` is an example: one rule serves both the screen and the PDF.
7. **Every edit is transactional.** Changes run on a copy of the project; if a rule rejects the result (an overlap, a broken constraint, the buildable limit), the copy is dropped and the project is untouched.
8. **English documentation, localized interface.** Identifiers, comments and documentation are in English. Interface text is written in Portuguese in the source and translated through `src/i18n` (English by default, catalogues in `data/i18n`); MCP tool names and messages stay in Portuguese, and English guides quote them where needed.

## Layers

```mermaid
flowchart LR
    UI["app/ui<br/>ribbon, panels, dialogs"] --> APP
    Canvas["app/canvas<br/>plan rendering"] --> APP
    MCP["mcp<br/>tool catalogue, server, stdio bridge, tunnel"] -- "tool calls (channel)" --> APP
    APP["app<br/>FloorPlanApp: state, tools, history,<br/>selection, MCP tool runner"] --> Domain
    IO["io<br/>project files, recovery, settings, export"] --> Domain
    APP --> IO
    Domain["domain<br/>Project model, geometry, rules"]
    Domain --> Geometry["trazo-geometry"]
    Domain --> Engineering["trazo-engineering"]
    IO --> Documentation["trazo-documentation"]
    MCP --> Protocol["trazo-mcp"]
    APP --> Plugins["trazo-plugins"]
```

- **`domain`** owns the `Project` and every architectural rule. It never touches files, windows or the network.
- **`app`** is the egui application (`FloorPlanApp`): tools, interaction, selection, undo history and the canvas.
- **`io`** reads and writes project files, the recovery draft, settings, and exports (SVG, then PDF and PNG).
- **`mcp`** runs the MCP server on background threads. Tool calls reach the UI thread through a channel and run in `app/mcp_tools.rs`, so the AI edits exactly the project the person sees. The access mode is enforced there: read-only refuses editing tools, and dry-run reports an edit's changes and then restores the project and its undo history.
- **`collab`** shares edits with peers on the local network: a TCP JSON-lines transport, GUID element locks, presence cursors and conflict resolution.
- **`headless`** runs checks, clash detection, IDS audits, cost and exports from the command line (`trazo --headless`) without opening a window.
- **`i18n`** holds the language registry and looks up interface text in the per-language catalogues.

## Workspace libraries

| Package | Responsibility | Desktop integration |
| --- | --- | --- |
| [`trazo-geometry`](../crates/geometry/src/lib.rs) | Points, line and segment queries, polygon measurements and triangulation | `src/domain/geometry.rs` exposes the shared geometry and supplies editor defaults. |
| [`trazo-engineering`](../crates/engineering/src/lib.rs) | Continuous beam calculations and effective stiffness | `src/domain/structure` derives inputs from the project and applies engineering checks to the results. |
| [`trazo-documentation`](../crates/documentation/src/lib.rs) | Vector PDF conversion and multi-page PDF assembly from SVG | `src/io` builds drawings and reports from the project, configures fonts and writes the files. |
| [`trazo-mcp`](../crates/mcp/src/lib.rs) | JSON-RPC messages, tool-call validation and MCP results | `src/mcp` supplies the Trazo tool catalogue, sessions and transport. `src/app/mcp_tools` executes commands against the open project. |
| [`trazo-plugins`](../crates/plugins/src/lib.rs) | Versioned plugin capability ABI, fuel-metered WASM sandbox and a Python bridge (`python -I`, which isolates the interpreter's environment but is not an OS sandbox; [review 8.3](review-register.md#83--python--i-is-not-a-security-sandbox)) | `src/app/lifecycle.rs` asks for read or write permission before a plugin runs; plugin commands appear in the command palette. |

Each library can be tested with `cargo test -p <package>` without building the desktop app. Project edits, undo and validation are coordinated through the shared `Project` model.

## Source map

### `src/domain`

| Module | Responsibility |
| --- | --- |
| `geometry.rs` | Access to `trazo-geometry`, editor defaults and formatting in metres |
| `model.rs` | `Project`, lot, walls, rooms, openings and fixtures, with validation and core operations |
| `model/` | Element picks and bulk edits (`elements`), copy/paste fragments (`fragment`), offset/trim/extend (`modify`), divide/join/align/distribute/repeat (`arrange`), groups, constraints and their solver, shared walls, room detection (`auto_rooms`), vertices, lot subdivision (`site`), drawings, and change sets for MCP revisions (`changes`) |
| `element.rs` | References to elements, element kinds and the selection filter |
| `junctions.rs`, `wall_reference.rs`, `wall_layers.rs`, `masonry.rs` | Wall junctions at any angle, axis/face references, multilayer walls, bricks and blocks, modulation and block estimates |
| `openings.rs`, `annotations.rs`, `dimensions.rs` | Door and window types, schedules and tags, dimension chains, associative dimensions |
| `fixtures.rs`, `library.rs` | Fixture kinds, sizes and plan symbols; the customisable furniture and symbol library |
| `label_layout.rs` | Where room labels go, clear of furniture, door swings and electrical tags (shared by canvas and export) |
| `electrical.rs` | Electrical devices, NBR 5410 load forecast, point generation, circuit distribution and sizing, device tags |
| `areas.rs`, `finishes.rs`, `schedules.rs`, `setbacks.rs` | Area summary, per-room finishes, configurable schedules, setbacks and buildable limit |
| `circulation.rs`, `ergonomics.rs`, `floors.rs` | Stairs, ramps and level changes; circulation and clearance checks; floors and levels |
| `layers.rs`, `hatch.rs`, `notes.rs`, `doc_style.rs` | Layers, hatch patterns, texts and symbols, ABNT documentation styles |
| `sheet.rs`, `sheet_set.rs`, `views.rs`, `templates.rs` | Sheets and scales, sheet sets and revisions, sections and elevations, project templates |
| `transform.rs`, `curves.rs`, `offset.rs`, `drawing/`, `snap.rs` | Transforms, curve intersections, offsets, 2D drafting entities and splines, object snaps |
| `history.rs` | Undo/redo stack of project snapshots, with duplicate-state suppression |

### `src/app`

| Module | Responsibility |
| --- | --- |
| `mod.rs` | `FloorPlanApp` state and the frame loop; its methods live in `lifecycle.rs` (startup, MCP, settings), `documents.rs` (new, open, save, close), `exports.rs`, `creation.rs`, `properties.rs`, `selection_rules.rs`, `undo.rs`, `edit_commands.rs`, `terrain.rs`, `viewport.rs` and `shortcuts.rs` |
| `interaction.rs` | Canvas mouse input: drawing state machine, picking, dragging, snapping, context menu |
| `selection.rs` | Multiple selection, window and crossing boxes, select similar and inverse |
| `tools/` | Drawing tools, free-shape rooms, typed numeric input, modify, arrange and constraint tools |
| `canvas.rs`, `canvas/` | Rendering of the plan, labels, overlays (scale bar, north arrow, crosshair, snap markers) and drafts |
| `ui/` | Menu bar, ribbon, options bar, project browser, properties, status bar, dialogs, icons and shared widgets |
| `theme.rs` | Colours, spacing, system fonts with symbol fallbacks |
| `mcp_tools.rs`, `mcp_tools/` | Trazo's operational centre: the MCP tools, run against the open project through the same transactional edits as the interface; argument parsing, one file per tool family, batches and CAD editing tools |
| `ai_activity.rs`, `plan_sync.rs` | Live highlight and log of AI actions; plan revisions and change notifications |

### `src/io` and `src/mcp`

| Module | Responsibility |
| --- | --- |
| `io/project_file.rs` | Atomic save with `.trazo.bak`, versioned schema and migrations |
| `io/recovery.rs`, `io/settings.rs` | Crash-recovery draft; interface preferences |
| `io/instance.rs` | Window slots (an OS file lock each): per-window recovery draft and MCP port |
| `io/export.rs`, `io/export/` | SVG generation (plan, labels, drawings, sheets), PDF via `svg2pdf`, PNG via `resvg`, CSV schedules |
| `mcp/protocol.rs` | JSON-RPC handling, the tool catalogue and the server instructions that define assistant behaviour and engineering boundaries |
| `mcp/server.rs` | Streamable HTTP endpoint (`tiny_http`) and the event stream |
| `mcp/bridge.rs` | `--mcp-stdio`: relays stdio clients to the window's server |
| `mcp/events.rs` | Broadcasts plan-change notifications to open streams |
| `mcp/clients.rs`, `mcp/tunnel.rs` | Claude Desktop setup; Cloudflare quick tunnel with a per-session token |

## Frame forces and beam reinforcement

`domain/frame2d/builder.rs` retains an ELU envelope for each physical beam ID,
including the governing positive moment, negative moment and shear combinations.
`domain/reinforcement/design.rs` consumes these already factored forces directly;
it does not apply a second load factor or substitute the traditional beam moments.
The steel assumed by the existing Branson service deflection check remains an
explicit lower bound, exposed separately from the ultimate demand.
Frame-designed beams use continuous top bars for the full negative envelope, and
the schedule counts that run once. The UI, MCP and reinforcement sheet expose the
force source and governing combinations. Beams outside a column-supported frame
retain the characteristic continuous-beam sizing path. Other reinforcement types
retain their existing preliminary methods.

An unresolved frame prevents reinforcement issuance. An eligible beam missing its
frame envelope cannot silently fall back to the traditional analysis. Pinned joints
with pinned bases are rejected as a lateral mechanism: roof or masonry checks alone
do not add a physical bracing restraint to the frame model.

## Coordinates and units

- The model stores metres in `f64`, with **Y growing downwards** (screen orientation).
- People and AI assistants see **Y pointing up**; the MCP layer converts with `to_model(x, y) = (x, -y)`.
- Screen transforms live in `canvas::ViewTransform` (`scale` in pixels per metre, `pan` in pixels).

## Project files

Projects use a `.trazo` ZIP container with JSON model data produced by `serde`. `io/project_file.rs` writes to a temporary file and renames it over the old one, keeping a `.trazo.bak`. Older schemas are migrated on load, and migrations are covered by tests. New fields must use `#[serde(default)]` so older files keep opening.

## Quality gates

CI ([.github/workflows/ci.yml](../.github/workflows/ci.yml)) runs on every push and pull request:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets --all-features
```

Unit tests live next to the code they test (`#[cfg(test)] mod tests`). Geometry uses `proptest` property tests. UI behaviour is tested by driving `FloorPlanApp` directly, for example running MCP tools and checking the project and the undo history.
