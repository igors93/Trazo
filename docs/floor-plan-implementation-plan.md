# Floor Plan Implementation Plan

This document is a phased roadmap for turning Trazo into a complete professional floor-plan, CAD, 3D, and BIM workspace. It audits what already exists in the codebase against professional architectural drafting requirements (creation/editing tools, object snaps, precision aids, wall/opening/structure stencils, stairs/ramps, dimensioning, documentation, 3D, BIM, and platform capabilities) and defines a concise north-star plan for item-by-item implementation.

## Status Legend & Working Rules

- **`Exists — enhance`**: Core capability is implemented; polish, UI exposure, or professional extensions remain.
- **`Partial`**: Foundation exists in the domain or UI, but key sub-features from the specification are missing.
- **`Missing`**: Not yet implemented.

Every implementation item should preserve Trazo's architecture ([architecture.md](architecture.md)):
1. Pure Rust logic in `src/domain` (no UI types, `#[serde(default)]` on new persisted fields for backward compatibility).
2. Transactional edits with undo/redo support and matching MCP tool exposure in `src/app/mcp_tools/`.
3. Verification before commit: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, and `cargo test --workspace --all-targets --all-features`.
4. Commit one completed item at a time on `main`.

---

## Professional Floor Plan Representation Baseline

| Requirement | Status | Mapped Items |
| --- | --- | --- |
| Internal & external walls | `Exists — enhance` | 2.1 |
| Doors, windows & frames | `Partial` | 2.2 |
| Columns, beams & structural elements | `Exists — enhance` | 2.9 |
| Furniture & equipment | `Exists — enhance` | 2.3 |
| Stairs, ramps & vertical circulation | `Exists — enhance` | 2.10, 4.3 |
| Room identification | `Exists — enhance` | 2.4 |
| Room areas & clear dimensions | `Exists — enhance` | 2.5 |
| Wall thicknesses & assemblies | `Exists — enhance` | 2.1 |
| Internal & external dimensions | `Partial` | 2.6 |
| Floor levels & elevation marks | `Exists — enhance` | 2.8, 3.3 |
| Section & elevation indicators | `Exists — enhance` | 2.8, 4.6 |
| Structural axes / grids | `Missing` | 2.9 |
| North orientation | `Exists — enhance` | 2.8 |
| Graphic & numeric scale | `Exists — enhance` | 1.1, 3.6 |
| Legends & technical symbology | `Partial` | 2.8, 3.5 |
| Lot limits & setbacks | `Exists — enhance` | 2.8, 4.4 |
| Title block with project metadata | `Exists — enhance` | 3.5 |
| Sheet ID, revision & technical lead | `Exists — enhance` | 3.5 |

---

## Phase 1 — Basic CAD Editor (Level 1)

- [x] **1.1 Vector Canvas with Zoom & Pan** — `Exists — enhance`
  - **Current state:** GPU-accelerated retained 2D canvas with sharp zoom, pan, fit-to-view, and floating scale bar (`src/app/canvas.rs`, `src/app/canvas/retained.rs`, `src/app/viewport.rs`, `src/app/canvas/overlay.rs`).
  - **Missing / to improve:** Marquee zoom-window tool, zoom-to-selection shortcut, and optional top/left graduated screen rulers along the canvas frame.
  - **Preliminary plan:** Add zoom-window and zoom-selection commands in `src/app/viewport.rs` and `src/app/shortcuts.rs`; render optional edge rulers with cursor ticks in `src/app/canvas/overlay.rs`.

- [x] **1.2 Grid, Coordinate System & Units** — `Partial`
  - **Current state:** Adaptive metric grid (`0.25 m` / `1 m` / `5 m`), screen-to-world coordinates, and georeferencing exist (`src/app/canvas/background.rs`, `src/domain/geometry.rs`, `src/domain/georef.rs`), but display/input is hardcoded to metres (`format_meters`).
  - **Missing / to improve:** Configurable unit system (`mm`, `cm`, `m`, `in`, `ft`), customizable grid spacing, user coordinate origin (UCS / local origin), and configurable geometric snap/join tolerances.
  - **Preliminary plan:** Introduce a `UnitSettings` struct and formatter in `src/domain/geometry.rs` (persisted on `Project` in `src/domain/model.rs`), expose unit/grid/tolerance controls in `src/app/ui/status_bar.rs` and `src/app/ui/dialogs.rs`, and wire formatting across inspector, status bar, and dimensions.

- [x] **1.3 Lines, Geometric Shapes & Creation Tools** — `Partial`
  - **Current state:** Plain 2D `Shape` supports `Line`, `Polyline`, `Rectangle`, 3-point `Arc`, `Circle`, and `Spline` (`src/domain/drawing/mod.rs`, `src/app/tools/draw.rs`, `src/app/ui/toolbar/drafting.rs`); hatches/fills currently apply to rooms (`src/domain/hatch.rs`, `src/domain/pat.rs`).
  - **Missing / to improve:** Regular **Polygon** (N-sided), **Ellipse**, **Point** (coordinate marker), **Construction / Auxiliary Line** (infinite reference line/ray), standalone **Hatch & Solid Fill** on arbitrary closed 2D shapes, and alternate arc/circle input modes (center-start-end, 2-pt/3-pt).
  - **Preliminary plan:** Extend `Shape` in `src/domain/drawing/mod.rs` with `Ellipse`, `PointMarker`, `ConstructionLine`, and optional `fill`/`hatch` on closed shapes; add creation workflows to `src/app/tools/draw.rs`, `src/app/canvas/drawings.rs`, `src/io/export/drawings.rs`, and `src/app/mcp_tools/drawings.rs`.

- [x] **1.4 Object Selection & Core Editing** — `Partial`
  - **Current state:** Window/crossing selection, filters, Select Similar, Move, Copy, Rotate, Mirror, Offset, Trim, Extend, Split (Break), Join, Align, Distribute, Group/Ungroup, Repeat (linear/polar Array), Pin, and Match Properties exist (`src/app/selection.rs`, `src/app/tools/modify.rs`, `src/app/tools/arrange.rs`, `src/domain/editing_aids.rs`).
  - **Missing / to improve:** Core **Scale** (proportional resize from base point/reference) and **Explode** (decompose composite objects into primitives); Fillet, Chamfer, and Stretch follow in Phase 3.1.
  - **Preliminary plan:** Implement `scale_elements` and `explode_elements` in `src/domain/model/modify.rs` and `src/domain/transform.rs`, wire them into `ModifyKind` (`src/app/tools/modify.rs`, `src/app/ui/toolbar/edit.rs`), and expose via `src/app/mcp_tools/editing.rs`.

- [x] **1.5 Exact Numeric Input & Measurement Tools** — `Exists — enhance`
  - **Current state:** Direct keyboard input supports distance, polar (`3,5<45`), angle lock (`<30`), rectangle dimensions (`3,5x4,0`), relative (`@dx;dy`), and absolute (`x;y`) coordinates (`src/app/tools/numeric_input.rs`); `Tool::Measure` measures point-to-point distance (`src/app/interaction.rs`).
  - **Missing / to improve:** Live dynamic on-canvas length/angle HUD inputs (Tab-switchable while drafting), unit suffix parsing (`cm`, `mm`, `ft`, `in`), and multi-mode measurement for **perimeter**, **angle**, **area**, and **3D volume**.
  - **Preliminary plan:** Add unit-aware parsing in `src/app/tools/numeric_input.rs`, render interactive dynamic input boxes in `src/app/canvas/drafts.rs`, and expand `Tool::Measure` in `src/app/interaction.rs` and `src/app/ui/options_bar/drafting.rs` with Distance, Perimeter, Angle, Area, and Volume modes.

- [x] **1.6 Object Snap (OSNAP), Ortho & Polar Tracking** — `Partial`
  - **Current state:** `OsnapSettings` includes Endpoint, Midpoint, Intersection, Center, Perpendicular, Tangent, Extension, plus Grid Snap, Ortho (`F8`), and magnetic angle guides (`F9`: 5°/15°/30°/45°/90°) (`src/domain/snap.rs`, `src/app/listening_dimensions.rs`, `src/app/ui/status_bar.rs`).
  - **Missing / to improve:** **Quadrant** snap (0°/90°/180°/270° on circles, arcs, ellipses), general toggleable **Nearest** snap across all 2D curves/segments (not only wall axes), customizable polar angle steps, persistent draggable **Guide Lines**, and an OSNAP toggle popover in the status bar.
  - **Preliminary plan:** Add `quadrant` and `nearest` flags plus candidate logic in `src/domain/snap.rs`, persist user guide lines in `src/domain/model.rs`, and add an OSNAP/Polar configuration popover in `src/app/ui/status_bar.rs`.

- [x] **1.7 Undo & Redo** — `Exists — enhance`
  - **Current state:** Transactional snapshot undo/redo stack with duplicate-state suppression across manual and MCP edits (`src/domain/history.rs`, `src/app/undo.rs`).
  - **Missing / to improve:** Named action descriptions shown in Undo/Redo tooltips and history dropdown, plus memory cap tuning for very large projects.
  - **Preliminary plan:** Store optional action labels alongside entries in `src/domain/history.rs` and surface an undo/redo history list in `src/app/ui/header.rs`.

- [x] **1.8 Project Persistence (Save, Open & Templates)** — `Exists — enhance`
  - **Current state:** Atomic `.trazo` ZIP save with `.trazo.bak`, schema versioning/migrations, crash recovery, and start-page templates (`src/io/project_file.rs`, `src/io/container.rs`, `src/io/recovery.rs`, `src/io/templates.rs`, `src/app/documents.rs`).
  - **Missing / to improve:** Configurable autosave interval, pinned recent projects, and saving unit/grid preferences per template.
  - **Preliminary plan:** Add autosave interval and recent-project pinning to `src/io/settings.rs` and `src/app/ui/start_page.rs`; include project `UnitSettings` in template serialization (`src/io/templates.rs`).

---

## Phase 2 — Architectural Floor-Plan Editor (Level 2)

- [x] **2.1 Smart Walls (Internal, External, Curved & Multilayer)** — `Exists — enhance`
  - **Current state:** Multilayer assemblies (`src/domain/wall_layers.rs`), masonry modulation (`src/domain/masonry.rs`), arbitrary-angle core joins (`src/domain/junctions.rs`), arc/slanted/profiled walls (`src/domain/wall_shapes.rs`), and axis/face references (`src/domain/wall_reference.rs`).
  - **Missing / to improve:** Explicit **External vs. Internal wall presets/roles** (distinct default thicknesses, graphic hierarchy, and thermal/envelope role), direct interactive **Curved Wall** canvas drafting mode, and quick draw-justification toggle (centerline / interior face / exterior face) in the options bar.
  - **Preliminary plan:** Add `WallRole` (`Exterior`, `Interior`, `Retaining`, `Partition`) and default presets in `src/domain/model.rs` and `src/domain/wall_layers.rs`; add curved-wall and justification controls in `src/app/ui/options_bar/drafting.rs` and `src/app/interaction.rs`.

- [x] **2.2 Doors, Windows & Architectural Frames** — `Partial`
  - **Current state:** `OpeningKind` (`Door`, `Window`, `SaloonDoor`, `Gap`, `Gate`), 7 `DoorType`s (`Swing`, `DoubleSwing`, `Sliding`, `PocketSliding`, `Pivot`, `Bifold`, `Revolving`), 7 `WindowType`s (`Sliding`, `Basculante`, `MaximAr`, `Casement`, `TiltTurn`, `Fixed`, `BayWindow`), and procedural `CurtainWall` (`src/domain/openings.rs`, `src/domain/curtain.rs`).
  - **Missing / to improve:** Missing architectural typologies from the reference catalog: **Uneven Door**, **Opposing Door**, **Double Sliding Door**, **By-pass Door**, **Double Bi-fold Door**, **Sliding Glass Door**, **Overhead / Garage Door**, **Garden Window**, **Window Wall** preset, configurable open-window graphic variants, and a visual stencil selector in the ribbon.
  - **Preliminary plan:** Extend `DoorType` and `WindowType` in `src/domain/openings.rs`, render matching 2D plan symbols in `src/app/canvas/walls.rs` and `src/io/export/sheet.rs`, add 3D geometry in `src/domain/view3d/build.rs`, and add a categorized opening gallery in `src/app/ui/toolbar.rs`.

- [x] **2.3 Furniture, Equipment & Space Library** — `Exists — enhance`
  - **Current state:** 24 interior/furniture `FixtureKind`s with shared vector symbols plus custom user library (`src/domain/fixtures.rs`, `src/domain/fixtures/symbols.rs`, `src/domain/library.rs`, `src/app/ui/library.rs`).
  - **Missing / to improve:** Expanded categories (HVAC / **air-conditioned space** & mechanical equipment, NBR 9050 accessibility clearance templates, landscaping, office/commercial layouts), searchable visual browser, and magnetic wall-face snapping on placement.
  - **Preliminary plan:** Add new symbol presets in `src/domain/fixtures.rs` and `src/domain/fixtures/symbols.rs`; add wall-face auto-orientation in `src/app/interaction.rs` and category search/thumbnails in `src/app/ui/library.rs`.

- [x] **2.4 Room Detection & Quick Room/Space Stencils** — `Exists — enhance`
  - **Current state:** Half-edge automatic room detection (`src/domain/model/auto_rooms.rs`), rectangular and free-polygon room tools (`src/app/tools/room_polygon.rs`), room separation lines (`src/domain/room_separators.rs`), and collision-free labels (`src/domain/label_layout.rs`).
  - **Missing / to improve:** One-click **L-Room**, **T-Room**, and wall-less **Space / L-Space / T-Space** zone stencils for fast programming, plus optional automatic room update whenever closed wall loops are drawn or split.
  - **Preliminary plan:** Add `LRoom`, `TRoom`, and zone/space generators in `src/domain/model/rooms.rs` and `src/app/tools/room_polygon.rs`, and hook auto-detection toggle into wall creation in `src/app/creation.rs`.

- [x] **2.5 Area, Perimeter & Room Dimension Calculations** — `Exists — enhance`
  - **Current state:** Net/gross room areas, lot occupancy, finishes, and area schedules (`src/domain/areas.rs`, `src/domain/finishes.rs`, `src/domain/schedules/mod.rs`).
  - **Missing / to improve:** Configurable room tag templates (showing name + area + clear `W × L` + perimeter + floor finish + level), conditioned vs. unconditioned area totals, and unit-aware area formatting (`m²` / `ft²`).
  - **Preliminary plan:** Extend `Room` label formatting options in `src/domain/areas.rs`, `src/app/canvas/labels.rs`, and `src/io/export/labels.rs` to consume `UnitSettings` and per-view tag fields.

- [x] **2.6 Associative & Technical Dimensioning** — `Partial`
  - **Current state:** Persistent associative `Internal`, `External`, `Aligned`, and `Angular` dimensions, automatic wall-opening chains, and listening dimensions with `Lock` and `EQ` (`src/domain/dimensions/mod.rs`, `src/domain/dimensions/chains.rs`, `src/domain/dimensions/listening.rs`, `src/app/canvas/dimensions.rs`).
  - **Missing / to improve:** **Radial** (`R`) and **Diameter** (`Ø`) dimensions for arcs/circles, interactive **Continuous** chain drafting tool, **Baseline / Reference (ordinate)** dimensions from a datum origin, one-click **Automatic Plan Dimensioning** (outer perimeter + overall + axes + openings + rooms), and associative `DimensionAnchor`s for columns, structural axes, and CAD vertices.
  - **Preliminary plan:** Add `Radial`, `Diameter`, and `Baseline` variants to `DimensionKind` and new anchor types to `DimensionAnchor` in `src/domain/dimensions/mod.rs`; add one-click auto-dimensioning in `src/domain/dimensions/chains.rs`, interactive placement tools in `src/app/ui/dimensions.rs`, and export support in `src/io/export/sheet.rs` and `src/io/dxf/export.rs`.

- [x] **2.7 Layers & Graphic Visibility** — `Exists — enhance`
  - **Current state:** Layers with colour, pen weight, line type, visibility, and lock (`src/domain/layers.rs`, `src/app/ui/layers.rs`), plus view-specific visibility overrides, filters, and view templates (`src/domain/graphics/`).
  - **Missing / to improve:** Active-layer quick switcher in the toolbar/status bar, click-element-to-isolate/hide-layer shortcuts, and layer group filtering.
  - **Preliminary plan:** Add active-layer dropdown in `src/app/ui/toolbar.rs`, quick layer-isolate commands in `src/app/edit_commands.rs`, and group filters in `src/app/ui/layers.rs`.

- [x] **2.8 Texts, Symbols, Tables & Lot Annotations** — `Partial`
  - **Current state:** `AnnotationNote` supports `Text`, `Note`, `Callout` (leader), and `TechnicalSymbol` (`NorthArrow`, `LevelMark`, `SlopeArrow`, `EntryArrow`) (`src/domain/notes.rs`); section/elevation/detail callouts live in `src/domain/views.rs`; setbacks/lot limits in `src/domain/setbacks.rs`.
  - **Missing / to improve:** Multi-line technical text styling (alignment, boxed/bordered notes), **placeable on-plan Tables**, **associative Level Marks** auto-synced to floor/room elevation, direct canvas placement/dragging of section & elevation markers, **lot edge bearing/length annotations**, and auto-generated **Technical Symbology & Hatch Legends**.
  - **Preliminary plan:** Add `floor_id`/auto-elevation link to `TechnicalSymbol::LevelMark` and multi-line style fields in `src/domain/notes.rs`; add interactive placement for section/elevation markers in `src/app/interaction.rs`; render lot-edge dimensions and automatic legend blocks in `src/app/canvas/notes.rs` and `src/io/export/sheet/tables.rs`.

- [x] **2.9 Structural Elements & Structural Axes (Grids)** — `Partial`
  - **Current state:** Beams, slabs, columns, footings, pile caps, timber posts, steel profiles, and structural pre-sizing exist (`src/domain/structure/`, `src/domain/foundations/`, `src/domain/slabs.rs`, `src/domain/fixtures.rs`); `src/domain/construction/setting_out.rs` only derives temporary string lines during export.
  - **Missing / to improve:** First-class persistent **Structural Axes / Grid Lines** (`1, 2, 3…` / `A, B, C…` with numbered/lettered head bubbles, OSNAP intersections, column locking, automatic inter-axis dimensions, and projection into sections/elevations), plus dedicated interactive column/beam/slab/footing placement with explicit section/material properties.
  - **Preliminary plan:** Create `src/domain/structural_grid.rs` (`StructuralAxis`, auto-generation from columns/walls, intersection queries, bubble layout), store on `Project` in `src/domain/model.rs`, render in `src/app/canvas/discipline.rs` and `src/io/export/sheet.rs`, and add UI/MCP tools in `src/app/ui/toolbar/structure.rs` and `src/app/mcp_tools/structure.rs`.

- [x] **2.10 Stairs & Ramps (2D Technical Representation)** — `Exists — enhance`
  - **Current state:** Straight, L, U, winder, spiral, and sketched stairs plus NBR 9050 ramps, landings, railings, and automatic Blondel/slope calculations (`src/domain/circulation.rs`, `src/domain/stairs_advanced.rs`, `src/app/canvas/circulation.rs`).
  - **Missing / to improve:** Direct interactive canvas placement and resize handles, standard architectural **step numbering (`01, 02, …`)**, **diagonal cut/break line** showing upper flights dashed above cut plane, automatic riser/tread formula label, and ramp slope percentage callout.
  - **Preliminary plan:** Add step-number anchors and cut-plane split geometry to `CirculationElement::plan_geometry` in `src/domain/circulation.rs` and `src/domain/stairs_advanced.rs`; paint in `src/app/canvas/circulation.rs` and `src/io/export/sheet.rs`; add interactive placement tool in `src/app/interaction.rs`.

---

## Phase 3 — Professional CAD (Level 3)

- [x] **3.1 Advanced Editing Tools (Fillet, Chamfer, Stretch)** — `Missing`
  - **Current state:** Offset, Trim, Extend, Split, Join, Mirror, Rotate, and Repeat exist (`src/domain/model/modify.rs`, `src/app/tools/modify.rs`), while Fillet, Chamfer, and Stretch are absent.
  - **Missing / to improve:** **Fillet** (connect two lines/walls with arc radius `R`, or sharp corner at `R = 0`), **Chamfer** (bevel corner by two distances or distance + angle), and **Stretch** (crossing-window vertex move keeping connected edges/walls attached).
  - **Preliminary plan:** Implement `fillet_entities`, `chamfer_entities`, and `stretch_window` in `src/domain/model/modify.rs` (reusing `src/domain/curves.rs`); add `ModifyKind::{Fillet, Chamfer, Stretch}` in `src/app/tools/modify.rs`, `src/app/ui/options_bar/modify.rs`, `src/app/ui/toolbar/edit.rs`, and `src/app/mcp_tools/editing.rs`.

- [x] **3.2 Geometric Constraints Solver** — `Partial`
  - **Current state:** Iterative solver supports `Parallel`, `Perpendicular`, `Coincident`, `PointDistance`, and `LineDistance` (`src/domain/model/constraints.rs`), plus dimension `Lock` and `EQ` (`src/domain/dimensions/listening.rs`).
  - **Missing / to improve:** Explicit **Horizontal**, **Vertical**, **Equal Length / Equal Radius**, **Tangent**, and **Concentric** constraints, clickable on-canvas constraint glyphs, and clear over-constrained conflict highlighting.
  - **Preliminary plan:** Add new `ConstraintKind` variants and solver passes in `src/domain/model/constraints.rs`, render interactive glyphs in `src/app/canvas/overlay.rs`, and extend `src/app/tools/constrain.rs` and `src/app/ui/constraints.rs`.

- [x] **3.3 Multi-Storey Coordination** — `Exists — enhance`
  - **Current state:** Multiple floor levels with elevations, floor-to-floor heights, translucent underlay reference, and paste-to-floors (`src/domain/floors.rs`, `src/app/ui/floors.rs`, `src/app/canvas/background.rs`).
  - **Missing / to improve:** Vertical continuity diagnostics across storeys (columns, shafts, plumbing risers, stairs), shared structural grids visible across every floor, and quick multi-floor view synchronization.
  - **Preliminary plan:** Add cross-storey alignment checks in `src/domain/floors.rs` and `src/domain/verdict/structure.rs`, and keep `StructuralAxis` shared project-wide across floors.

- [x] **3.4 Parametric & Dynamic Blocks** — `Partial`
  - **Current state:** Static reusable `BlockDefinition` / `BlockInstance` with structured attributes (`src/domain/blocks.rs`) exist alongside 3D parametric `.trazof` families (`src/domain/families/`).
  - **Missing / to improve:** In-place **Block Editor** mode (edit definition once, propagate to all instances), 2D dynamic block parameters (stretch, flip, rotation, visibility states) with canvas grips, and attribute extraction to schedules.
  - **Preliminary plan:** Add parametric stretch/flip actions and live definition propagation in `src/domain/blocks.rs`, add an in-place edit state in `src/app/mod.rs` and `src/app/ui/library.rs`, and bind block attributes into `src/domain/schedules/custom.rs`.

- [x] **3.5 Sheets, Title Blocks & Revision Control** — `Exists — enhance`
  - **Current state:** ISO A4–A0/custom sheets, ABNT NBR 16752 margins, multi-sheet sets, `RevisionEntry`, `ReleaseReview`, CREA/CAU metadata, and sheet release gate (`src/domain/sheet.rs`, `src/domain/sheet_set.rs`, `src/domain/parameters.rs`, `src/io/export/sheet.rs`).
  - **Missing / to improve:** Interactive **paper-space sheet composer** (drag/arrange multiple viewports, schedules, legends, and detail callouts on one sheet), **customizable Title Block templates** with office logo embedding, and revision clouds auto-linked to title-block revision rows.
  - **Preliminary plan:** Introduce multi-viewport `SheetViewport` entries and `TitleBlockTemplate` in `src/domain/sheet.rs`, render in `src/io/export/sheet.rs` and `src/io/export/sheet_layout.rs`, and build a visual composer preview in `src/app/ui/sheet.rs`.

- [x] **3.6 Scales & Printing / Plotting** — `Exists — enhance`
  - **Current state:** Exact physical-scale SVG/PDF output, tiled A4 printing (`src/io/print_tiling.rs`), print sets (`src/io/publish.rs`), and scale-dependent pen weights (`src/domain/graphics/pens.rs`).
  - **Missing / to improve:** Live **WYSIWYG plot preview** showing exact line weights and margins, direct OS print spooler invocation, and imperial architectural scales (`1/4" = 1'-0"`, `1/8" = 1'-0"`) alongside metric scales.
  - **Preliminary plan:** Extend `DrawingScale` in `src/domain/sheet.rs`, add rasterized plot-preview rendering in `src/app/ui/print.rs`, and integrate native print handoff in `src/io/print.rs`.

- [x] **3.7 DXF & DWG Import / Export** — `Partial`
  - **Current state:** Pure-Rust ASCII DXF R12+ importer/exporter (`src/io/dxf/`) and DWG bridge via external ODA File Converter / GNU LibreDWG (`src/io/dwg.rs`).
  - **Missing / to improve:** Full DXF round-trip for `INSERT`/blocks, ellipses, hatches, leaders, structural axes, and paper-space layouts; **native isolated DWG read/write** (ROADMAP T-45) without external installs.
  - **Preliminary plan:** Expand entity handlers in `src/io/dxf/import_entities.rs`, `src/io/dxf/export.rs`, and `src/io/dxf/writer.rs`; build an isolated subprocess DWG adapter in `src/io/dwg.rs` with memory-budget guards (`src/io/memory.rs`).

- [x] **3.8 Vector PDF Export & Vector Underlays** — `Exists — enhance`
  - **Current state:** Vector PDF and PDF/A export via `svg2pdf` + `pdf-writer` (`crates/documentation/src/pdf.rs`, `src/io/pdfa.rs`) and raster PDF underlays (`src/io/underlay.rs`).
  - **Missing / to improve:** **Layered PDF (OCG / Optional Content Groups)** matching Trazo layers, embedded font subset verification, and **vector PDF underlay geometry extraction** so users can snap directly to imported PDF lines (ROADMAP T-48).
  - **Preliminary plan:** Emit PDF Optional Content Groups per layer in `crates/documentation/src/pdf.rs` and `src/io/export/sheet.rs`, and add vector path extraction + OSNAP hooks in `src/io/underlay.rs` and `src/domain/snap.rs`.

---

## Phase 4 — 3D Modeling (Level 4)

- [x] **4.1 Native 3D Model & Interactive Editing** — `Exists — enhance`
  - **Current state:** Headless 3D scene builder, wgpu GPU + CPU software rasterizer, BVH picking, orbit/fly/SpaceMouse navigation, section box, and visual styles (`src/domain/view3d/`, `src/app/view3d/`).
  - **Missing / to improve:** Direct **3D transform gizmos** (edit wall heights, opening sills/headers, roof pitch, and fixture positions directly in 3D) and 3D geometry parity for all expanded doors, windows, and furniture.
  - **Preliminary plan:** Add 3D drag handles using `Bvh3D` ray-plane intersection in `src/app/view3d/mod.rs` and update mesh generators in `src/domain/view3d/build.rs`.

- [x] **4.2 Live 2D ↔ 3D Synchronization** — `Exists — enhance`
  - **Current state:** Synchronized multi-view tabs share one `Project` model and live selection (`src/app/tabs/`, `src/app/plan_sync.rs`).
  - **Missing / to improve:** **Split-screen docked viewport** (simultaneous 2D plan + 3D view) and incremental dirty-element 3D mesh rebuilds so editing one wall does not retessellate the entire building.
  - **Preliminary plan:** Add split-pane layout support in `src/app/tabs/workspace.rs` and `src/app/mod.rs`, and key `Scene3D` mesh chunks by element revision (`src/domain/storage.rs`) in `src/domain/view3d/build.rs`.

- [ ] **4.3 Advanced Roofs, Ceilings & Stairs in 3D** — `Exists — enhance`
  - **Current state:** Straight-skeleton free-form roofs, trusses, drainage falls, reflected ceiling plans, and winder/spiral/multi-storey stairs (`src/domain/roof/`, `src/domain/falls.rs`, `src/domain/stairs_advanced.rs`, `src/domain/graphics/ceiling.rs`).
  - **Missing / to improve:** Interactive canvas editing for roof ridges/eaves/dormers, 3D ceiling soffits/plenums, and detailed 3D stair stringers, balustrades, and handrails.
  - **Preliminary plan:** Add roof vertex/ridge drag tools in `src/app/ui/roof.rs` and `src/app/interaction.rs`, and expand 3D ceiling and stair-railing meshes in `src/domain/view3d/build.rs`.

- [ ] **4.4 Terrain, Topography & Site Earthworks** — `Exists — enhance`
  - **Current state:** Surveyed 3D `Toposolid`, deed `PropertyLine`s, and conceptual masses (`src/domain/toposolid.rs`, `src/domain/massing.rs`, `src/app/terrain.rs`).
  - **Missing / to improve:** Interactive contour-line and elevation-point editing, building pad **cut & fill earthwork volume calculation**, retaining walls, and CSV/DXF topographic survey import.
  - **Preliminary plan:** Add pad grading and cut/fill volume computation in `src/domain/toposolid.rs`, contour import in `src/io/dxf/import_entities.rs`, and interactive elevation-point grips in `src/app/terrain.rs`.

- [ ] **4.5 Materials, PBR Surfaces & Lighting** — `Partial`
  - **Current state:** Basic procedural textures, face paint, and SSAO ambient shading exist (`src/domain/view3d/textures.rs`, `src/app/view3d/gpu.wgsl`, `src/domain/finishes.rs`).
  - **Missing / to improve:** Physically based **PBR material library** (albedo, roughness, metallic, normal, glass refraction/opacity), physical **sun/sky lighting** driven by `comfort/solar.rs` latitude/date/time, and **artificial interior lighting** linked to `electrical/lighting.rs`.
  - **Preliminary plan:** Extend material descriptors in `src/domain/view3d/textures.rs`, upgrade WGSL shaders in `src/app/view3d/gpu.wgsl` and `src/app/view3d/gpu.rs` with directional sun + point lights, and sync sun vectors from `src/domain/comfort/solar.rs`.

- [ ] **4.6 Automatic Sections & Elevations** — `Exists — enhance`
  - **Current state:** Background worker generates occluded 2D sections and elevations with hidden lines, far-clip, crop boxes, and section annotations (`src/domain/section_engine.rs`, `src/app/section_worker.rs`, `src/app/ui/section_view.rs`).
  - **Missing / to improve:** Automatic **cut-material hatches** (concrete, masonry, insulation, earth), automatic **storey level datum lines & vertical dimension chains**, cast shadows on elevations, and two-way height editing inside section views.
  - **Preliminary plan:** Add cut-polygon hatch emission and storey datum annotations in `src/domain/section_engine.rs`, elevation shadow projection using `comfort/solar.rs`, and interactive height drag handlers in `src/app/ui/section_view.rs`.

- [ ] **4.7 Architectural Rendering** — `Partial`
  - **Current state:** Shaded, hidden-line, and wireframe CPU/GPU rasterization with saved `Camera3DView` presets (`src/domain/view3d/raster.rs`, `src/app/view3d/gpu.rs`, `src/domain/views.rs`).
  - **Missing / to improve:** Real-time **shadow maps**, progressive **BVH ray-traced still renderer** for crisp sunlight/reflections/AO, exposure/tone-mapping controls, and batch high-res PNG render export for presentation sheets.
  - **Preliminary plan:** Add GPU shadow-map pass in `src/app/view3d/gpu.rs` and an optional progressive CPU ray-tracer over `Bvh3D` in a new `src/domain/view3d/raytrace.rs`, wired to `src/app/exports.rs`.

- [ ] **4.8 3D Model Export & Point Clouds** — `Missing`
  - **Current state:** Triangulated `Scene3D` exists internally (`src/domain/view3d/build.rs`) and IFC exports 3D BIM, but standard 3D mesh interchange formats and point clouds are missing (ROADMAP T-47, T-48).
  - **Missing / to improve:** Export to **glTF 2.0 / GLB** (with PBR materials and element hierarchy), **Wavefront OBJ + MTL**, and watertight **STL** (3D printing), plus read-only **point-cloud underlay import** (`PTS`, `XYZ`, `PLY`, `LAS`, `E57`).
  - **Preliminary plan:** Create `src/io/mesh_export.rs` consuming `Scene3D` for glTF/GLB/OBJ/STL, add `src/io/pointcloud.rs` with memory-budgeted streaming and octree decimation for 2D/3D display, and expose in `src/app/exports.rs` and `src/app/mcp_tools/exporting.rs`.

---

## Phase 5 — Professional BIM (Level 5)

- [ ] **5.1 Complete Parametric Objects** — `Exists — enhance`
  - **Current state:** GUID-backed custom parameters (`.trazoparams` + Revit shared parameter import), adaptive components with dependency graphs, and parametric openings/walls (`src/domain/parameters.rs`, `src/domain/adaptive.rs`).
  - **Missing / to improve:** Centralized **Type Catalog UI** (edit type parameters once to update all instances across floors) and formula-driven parameters natively bound to wall assemblies, openings, and structural sections.
  - **Preliminary plan:** Add type-level parameter registry and formula evaluation hooks in `src/domain/parameters.rs` and build a Type Properties editor in `src/app/ui/parameters.rs`.

- [ ] **5.2 Element Families & Visual Family Editor** — `Partial`
  - **Current state:** Pure-Rust parametric `.trazof` family engine with CSG solids/voids, formulas, ref planes, EQ/Lock constraints, LOD symbols, and MEP/structural connectors (`src/domain/families/`, `src/app/ui/families.rs`).
  - **Missing / to improve:** Interactive **visual 2D/3D Family Editor workspace** (sketch profiles, attach ref planes/constraints visually, preview coarse/medium/fine LOD) and an expanded built-in library of architectural, furniture, structural, and MEP families.
  - **Preliminary plan:** Add a dedicated family-editing workspace mode in `src/app/ui/families.rs` reusing 2D drafting + 3D preview (`src/app/view3d/`), and expand starter definitions in `src/domain/families/catalog.rs`.

- [ ] **5.3 Constructive & Classification Information** — `Exists — enhance`
  - **Current state:** NBR 15965, Uniclass, OmniClass, COBie, SINAPI/TCPO classification with completeness checks, construction phases, and finish specs (`src/domain/classification.rs`, `src/domain/phasing.rs`, `src/domain/finishes.rs`).
  - **Missing / to improve:** Fire-rating/thermal/acoustic assembly tags on all elements, **COBie spreadsheet export**, and customizable **IDS (Information Delivery Specification)** audit checks before issue.
  - **Preliminary plan:** Add COBie tabular exporter in `src/io/office.rs` and IDS rule validation in `src/domain/classification.rs` and `src/app/ui/classification.rs`.

- [ ] **5.4 IFC Import & Export (OpenBIM)** — `Exists — enhance`
  - **Current state:** Pure-Rust STEP parser and IFC2x3 / IFC4 / IFC4.3 importer/exporter with real geometry, `Qto_SpaceBaseQuantities`, reinforcement, MEP systems, and external Pset preservation (`src/io/ifc/`, `scripts/validate_ifc.py`).
  - **Missing / to improve:** Export/import of new **Structural Axes (`IfcGrid`)**, full expanded door/window typologies (`IfcDoorType`/`IfcWindowType`), richer `Qto_*` base quantities on walls/slabs/beams/columns, and automated external-tool round-trip fixtures (Revit, ArchiCAD, Eberick, TQS).
  - **Preliminary plan:** Add `IfcGrid` and expanded opening/Qto writers/readers in `src/io/ifc/export.rs` and `src/io/ifc/import.rs`, verified by `src/io/ifc/tests.rs` and `scripts/validate_ifc.py`.

- [ ] **5.5 Automatic Quantity Takeoffs & Interactive Schedules** — `Exists — enhance`
  - **Current state:** Automatic quantities, configurable formula schedules, stage shopping lists, and CSV/office export (`src/domain/quantities.rs`, `src/domain/schedules/`, `src/io/quantities.rs`, `src/io/office.rs`).
  - **Missing / to improve:** **Bidirectional schedule editing** (edit a cell to update the underlying model element), per-layer material volumes/areas for composite walls/slabs/roofs, and live schedule placement directly on paper sheets.
  - **Preliminary plan:** Add cell-edit mutation dispatch in `src/domain/schedules/custom.rs` and `src/app/ui/schedules.rs`, and extend `src/domain/schedules/materials.rs` for layer-level rollups.

- [ ] **5.6 Integrated Budgeting & Cost Estimation** — `Exists — enhance`
  - **Current state:** SINAPI-referenced cost engine with editable unit prices, labour/material split, BDI, CUB comparison, ABC curve, and SINAPI CSV/TSV import (`src/domain/construction/cost.rs`, `src/app/ui/construction_plan.rs`).
  - **Missing / to improve:** Direct **element/assembly-to-cost-composition binding** (custom families, finishes, and wall layers priced automatically), multi-currency / non-Brazil regional price tables, and live cost-delta comparison across design options (`src/domain/whatif.rs`).
  - **Preliminary plan:** Bind `WallAssembly`, `RoomFinishes`, and `Family` types to cost items in `src/domain/construction/cost.rs`, add currency/region config in `CostSettings`, and surface option cost diffs in `src/app/ui/compare.rs`.

- [ ] **5.7 Multi-Discipline Project Coordination** — `Partial`
  - **Current state:** Linked discipline views, `.trazo`/`.dxf` XRefs, revision compare, and review markups (`src/domain/discipline.rs`, `src/domain/xref.rs`, `src/domain/compare.rs`, `src/domain/markups.rs`).
  - **Missing / to improve:** **BCF (BIM Collaboration Format) import/export** with 3D camera viewpoints and markup sync (ROADMAP T-48), read-only **federated IFC model links** (overlay external structural/MEP IFC files without merging), and discipline approval workflows.
  - **Preliminary plan:** Add `src/io/bcf.rs` mapping `Markup` + `Camera3DView` to BCF 2.1/3.0 ZIP packages, extend `src/domain/xref.rs` to host linked IFC scenes, and expose in `src/app/ui/xref.rs` and `src/app/ui/markups.rs`.

- [ ] **5.8 3D Clash & Interference Detection** — `Partial`
  - **Current state:** Exact 2D OBB/SAT placement collision checks for walls/fixtures/openings (`src/domain/collision.rs`), ergonomic clearances (`src/domain/ergonomics.rs`), and 3D BVH acceleration (`src/domain/view3d/bvh.rs`).
  - **Missing / to improve:** Full **3D cross-discipline clash engine** (hard collisions and minimum-clearance tolerances across Structure beams/columns/slabs × Plumbing pipes × Electrical conduits/trays × Architectural walls/openings/stairs), interactive clash navigator zooming directly to conflicts in 2D/3D, and BCF/CSV clash reports (ROADMAP T-48).
  - **Preliminary plan:** Create `src/domain/clash3d.rs` running pairwise AABB/triangle queries over `Scene3D` + `Bvh3D` grouped by discipline/tolerance rules; add a Clash Inspector panel in `src/app/ui/safety.rs` and MCP tool in `src/app/mcp_tools/protection.rs`.

---

## Phase 6 — Advanced Platform (Level 6)

- [ ] **6.1 Artificial Intelligence (MCP & Embedded Assistant)** — `Partial`
  - **Current state:** Local Streamable HTTP/stdio MCP server with transactional edits, live AI activity highlights, and domain validation (`src/mcp/`, `src/app/mcp_tools/`, `src/app/ai_activity.rs`).
  - **Missing / to improve:** **Embedded in-app assistant chat panel** with user-provided API credentials (ROADMAP T-49), **MCP read-only and dry-run preview modes** (T-50), and headless CLI execution (`trazo --headless`).
  - **Preliminary plan:** Add dry-run/read-only guards in `src/mcp/server.rs` and `src/app/mcp_tools.rs`, build an optional assistant dock in `src/app/ui/connect.rs`, and add headless CLI dispatch in `src/main.rs`.

- [ ] **6.2 Generative Design & Layout Exploration** — `Missing`
  - **Current state:** Manual design options and what-if evaluation exist (`src/domain/phasing.rs`, `src/domain/whatif.rs`), but no automated candidate generation.
  - **Missing / to improve:** Constraint-driven **generative floor-plan & structural grid explorer** producing multiple ranked options from lot boundaries, setbacks, room adjacency briefs, daylight/ventilation targets, and span limits — validated exclusively by Trazo's deterministic domain checks.
  - **Preliminary plan:** Create `src/domain/generative/mod.rs` (program spec, seeded layout/grid solver, multi-objective scoring via `verdict`, `areas`, `comfort`, and `cost`), with a gallery preview dialog in `src/app/ui/whatif.rs` and MCP entry point.

- [ ] **6.3 Technical Rules & Code Compliance Engine** — `Exists — enhance`
  - **Current state:** Versioned layered building-code engine with Brazilian standards (`NBR 6118`, `5410`, `9050`, `9077`, `14565`, `15575`, municipal presets), assumption provenance, and traffic-light verdicts (`src/domain/codes/`, `src/domain/verdict/`, `data/codes/`).
  - **Missing / to improve:** Visual **custom rule-pack editor** for local municipal codes, international base rule packs (IBC, Eurocode, ISO), inline canvas violation badges with fix suggestions, and permit-ready compliance checklists.
  - **Preliminary plan:** Add international JSON packs under `data/codes/`, build a rule-override editor in `src/app/ui/codes.rs`, and paint interactive violation markers in `src/app/canvas/overlay.rs`.

- [ ] **6.4 Real-Time Collaboration** — `Missing`
  - **Current state:** Stable element GUIDs (`src/domain/guid.rs`), chunked storage (`src/domain/storage.rs`), and revision `ChangeSet`s (`src/domain/model/changes.rs`) provide the data-model prerequisites.
  - **Missing / to improve:** **Peer-to-peer / LAN real-time multi-user editing** without a central cloud dependency (ROADMAP T-53): GUID-based operation sync, element checkout/locking, collaborator presence cursors, and conflict resolution.
  - **Preliminary plan:** Create `src/collab/` (session transport, operation log, element lock table, transactional merge into `Project`), display live cursors/locks in `src/app/canvas/overlay.rs`, and add session controls in `src/app/ui/connect.rs`.

- [ ] **6.5 4D Schedule Simulation & 5D Cost Control** — `Partial`
  - **Current state:** CPM construction schedule with Gantt SVG and physical-financial S-curve (`src/domain/construction/schedule.rs`), SINAPI cost engine (`cost.rs`), and site progress log (`progress.rs`).
  - **Missing / to improve:** **Interactive 4D timeline playback in the 3D viewport** (scrubbing week-by-week to visualize foundations, structure, masonry, roofing, and finishes), explicit element-to-task links, and **5D earned-value (EVM) cash-flow variance** charts.
  - **Preliminary plan:** Map `Element` IDs to `ConstructionStage` / `ScheduleTask` in `src/domain/construction/schedule.rs`, add a time-filter parameter to `Scene3D` in `src/domain/view3d/build.rs`, and add timeline scrub + EVM charts in `src/app/ui/construction_plan.rs`.

- [ ] **6.6 Specialized Engineering & Comfort Simulations** — `Exists — enhance`
  - **Current state:** Sun path/shadows, thermal (NBR 15575/15220), daylight/ventilation, acoustic, energy/PV (`src/domain/comfort/`), 2D frames (`frame2d/`), slab-beam grillage (`grid_analysis/`), plumbing hydraulics, and electrical sizing.
  - **Missing / to improve:** **Lightning protection (SPDA — NBR 5419, ROADMAP T-41)**, 3D facade/roof solar insolation heatmaps, natural cross-ventilation airflow indicators, and full 3D structural frame analysis.
  - **Preliminary plan:** Implement `src/domain/lightning/` for NBR 5419 risk & rolling-sphere protection, extend `src/domain/comfort/solar.rs` and `src/app/canvas/sim_overlay.rs` for 3D insolation heatmaps, and grow `src/domain/frame2d/` toward 3D frame stiffness assembly.

- [ ] **6.7 API, Plugins & Automation Ecosystem** — `Partial`
  - **Current state:** Local MCP JSON-RPC protocol exposes project operations (`crates/mcp/`, `src/mcp/`), but no in-process or scripted plugin runtime exists.
  - **Missing / to improve:** **Sandboxed WASM plugin host** (ROADMAP T-51) for third-party generators/exporters/checkers and an **isolated Python add-in bridge** (T-52) running over the same transactional domain API.
  - **Preliminary plan:** Define a versioned plugin capability ABI in a new `crates/plugins/` crate (WASM sandbox + JSON-RPC Python worker), register plugin commands in `src/app/ui/command_palette.rs`, and enforce read/write permission prompts in `src/app/lifecycle.rs`.

- [ ] **6.8 Building Lifecycle & Facility Management (6D / 7D)** — `Partial`
  - **Current state:** Construction-phase diary/progress tracking (`src/domain/construction/progress.rs`), phasing (`src/domain/phasing.rs`), and `AsBuilt` sheet status (`src/domain/sheet_set.rs`).
  - **Missing / to improve:** Post-handover **As-Built asset register** (warranties, O&M manuals, serial numbers linked to element GUIDs), **preventive maintenance schedules** (NBR 5674), embodied/operational **carbon & lifecycle assessment (LCA)**, and renovation history tracking.
  - **Preliminary plan:** Add `src/domain/lifecycle.rs` (`AssetRecord`, `MaintenanceTask`, `EmbodiedCarbonFactor`) persisted on `Project`, link maintenance reminders to `BuildingCodes` / schedules, and expose an Operation & Maintenance tab in `src/app/ui/construction_plan.rs`.
