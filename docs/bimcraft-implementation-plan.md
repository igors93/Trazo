# BIMCraft research and implementation record

This is a historical planning record built from a comparison with BIMCraft v0.12.0 in November 2026. It groups work by dependency and preserves the original T-01–T-56 identifiers. A checked item means it was marked complete in that plan; it is not a fresh verification of the current release. The [roadmap](../ROADMAP.md), [changelog](../CHANGELOG.md), user guide, and code are the sources for current behaviour.

The comparison identified four areas for investment: a more robust model and runtime, data-driven rules, deeper 3D and engineering workflows, and wider interoperability. Trazo's preliminary engineering checks, declared assumptions, refusals outside method limits, and professional review boundary remain the constraints on every proposed addition. The [project principles](mission.md) explain that priority.

## Phase 1 — Model, runtime, and scale

| Item | Recorded status | Scope |
| --- | --- | --- |
| T-01 | Complete | Forbid unsafe code and common panic paths; optimise heavy dependencies in development builds. |
| T-02 | Complete | Stable GUIDs beside local IDs, including migration, copying, and lookup. |
| T-03 | Complete | Memory budgets for large or hostile files. |
| T-04 | Complete | Shared, chunked model storage and element revisions. |
| T-05 | Complete | Incremental validation, XY spatial indexes, and cooperative cancellation. |
| T-06 | Complete | Compact `.trazo` container, project templates, and start page. |
| T-07 | Complete | Headless UI regression tests, hostile MCP input tests, and a CLI benchmark. |

These foundations precede large binary importers and a retained 3D scene. See the [performance baseline](performance.md) for the recorded benchmark.

## Phase 2 — Rules and site context

| Item | Recorded status | Scope |
| --- | --- | --- |
| T-08 | Complete | Versioned, layered rules: base standard, local amendments, and project settings. |
| T-09 | Complete | Shared city, climate, location, and true-north inputs. |
| T-10 | Complete | Live checks for stairs, ramps, doors, daylight, and habitability. |
| T-11 | Complete | Regional electric-utility profiles and demand for multi-unit buildings. |

Rules need traceable source metadata and a pinned edition in saved projects. A rule update must not silently change the result of an older project.

## Phase 3 — Drawing, views, and documents

| Item | Recorded status | Scope |
| --- | --- | --- |
| T-12 | Complete | Editable dimensions, locks, equal constraints, and drawing guides. |
| T-13 | Complete | View range, object styles, line weights, and linework. |
| T-14 | Complete | Visibility overrides, filters, templates, and temporary hide or isolate. |
| T-15 | Complete | Reflected ceiling plans, dependent views, callouts, and trace references. |
| T-16 | Complete | Existing, demolition, and new-construction phases; design options. |
| T-17 | Complete | GUID-backed custom parameters and project information. |
| T-18 | Complete | Configurable schedules, formulas, filters, and office-file export. |
| T-19 | Complete | PAT patterns, colour catalogues, double hatches, and copy/paste modes. |
| T-20 | Complete | Unified export, PDF/A, print sets, and batch publishing. |
| T-21 | Complete | Command palette, two-letter shortcuts, themes, docking, and desktop navigation. |

The model is the source of a view, schedule, or sheet. Presentation rules must not create a second, conflicting source of engineering data.

## Phase 4 — Architectural and site model

| Item | Recorded status | Scope |
| --- | --- | --- |
| T-22 | Complete | Curved and slanted walls, edited profiles, and core joins. |
| T-23 | Complete | Procedural curtain walls. |
| T-24 | Complete | Free-form roofs, courtyards, dormers, and roof drainage falls. |
| T-25 | Complete | Floor shape editing, shafts, room separators, and automatic finishes. |
| T-26 | Complete | Advanced and multi-storey stairs and ramps. |
| T-27 | Complete | Parametric 2D/3D families with constraints and voids. |
| T-28 | Complete | Adaptive components with parametric dependency graphs. |
| T-29 | Complete | Conceptual masses, 3D terrain, and surveyed property boundaries. |
| T-30 | Complete | Georeferencing, true north, spot coordinates, and offline location map. |

Geometry, relationships, and units must survive save/load, copying, view generation, and exchange. Site orientation must be shared by solar, photovoltaic, and georeferenced output.

## Phase 5 — Rendering and navigation

| Item | Recorded status | Scope |
| --- | --- | --- |
| T-31 | Complete | Retained GPU acceleration for the 2D canvas and sharp zoom. |
| T-32 | Complete | Scalable section and elevation generation with occlusion and workers. |
| T-33 | Complete | Native 3D scene, CPU/GPU rendering, instancing, and BVH picking. |
| T-34 | Complete | Perspective cameras, section boxes, visual styles, textures, and paint. |
| T-35 | Complete | Orbit, fly navigation, linked 3D views, and SpaceMouse input. |

Rendering is a view of the project model. It must not become an independent store of element state.

## Phase 6 — Engineering disciplines

| Item | Recorded status | Scope |
| --- | --- | --- |
| T-36 | Complete | Shared run geometry for conduits, pipes, sloping beams, cable trays, and family connectors. |
| T-37 | Complete | Steel profiles, timber and light-gauge framing, and cut lists. |
| T-38 | Complete | 3D reinforcement, steel cutting, accurate concrete/formwork deductions, and detailing sheets. |
| T-39 | Complete | Connected 3D plumbing and fire systems with hydraulic and drainage calculations. |
| T-40 | Complete | Deeper NBR 5410 workflows, 3D cable trays, and editable distribution boards. |
| T-41 | Planned | Lightning-protection discipline under NBR 5419. |
| T-42 | Complete | Data, voice, and structured cabling under NBR 14565. |
| T-43 | Complete | BIM classification systems, completeness checks, and reviewed AI suggestions. |

Each engineering result needs inputs, method, standard or declared assumption, applicability range, validation case, and a clear route to professional review. The [engineering guide](engineering.md) documents implemented methods.

## Phase 7 — Interoperability

| Item | Recorded status | Scope |
| --- | --- | --- |
| T-44 | Complete | IFC4, IFC4.3, and IFC2x3 import/export with independent validation. |
| T-45 | Planned | Native DWG read/write in an isolated subprocess. |
| T-46 | Planned | Optional, read-only Revit file import. |
| T-47 | Planned | PTS, XYZ, PLY, LAS, and E57 point clouds. |
| T-48 | Planned | Mesh formats, BCF coordination, clash checks, vector PDF underlays, and managed links. |

Importers must validate identity, units, geometry, references, and memory cost before changing the open project. Exporters must state what cannot be represented in the destination format.

## Phase 8 — Assistance and collaboration

| Item | Recorded status | Scope |
| --- | --- | --- |
| T-49 | Planned | Embedded assistant with user-provided provider credentials. |
| T-50 | Planned | MCP read-only and dry-run controls, headless CLI, and cross-validation. |
| T-51 | Planned | Sandboxed WASM plugins. |
| T-52 | Planned | Python add-ins through an isolated, structured protocol. |
| T-53 | Planned | Live local-network collaboration without a central service. |

An assistant or extension must use the same transactional project operations and domain checks as the desktop interface. It may propose an assumption; it may not supply an engineering verdict.

## Phase 9 — Distribution

| Item | Recorded status | Scope |
| --- | --- | --- |
| T-54 | Planned | Static translations for interface and project content in separate domains. |
| T-55 | Planned | Cryptographically verified updates across platforms. |
| T-56 | Planned | Complete platform packaging and stronger CI coverage. |

This plan is preserved for traceability. New implementation decisions belong in the [roadmap](../ROADMAP.md) and should be checked against the [project principles](mission.md), current architecture, and actual code before work begins.
