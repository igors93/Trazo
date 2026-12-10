<div align="center">

<h1><img src="docs/images/trazo-mark.svg" width="36" height="36" alt="Trazo mark"> Trazo</h1>

**A connected workspace for building design.**

Trazo is a free, offline desktop application for architectural planning and preliminary engineering of homes and small buildings. Architects, engineers, designers, builders, and project owners can work from one measured model, with linked drawings, checks, quantities, and exports. An AI assistant can edit the open project through MCP; Trazo applies the same validation used for manual edits.

[![CI](https://github.com/igors93/Trazo/actions/workflows/ci.yml/badge.svg)](https://github.com/igors93/Trazo/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Rust 2024](https://img.shields.io/badge/rust-2024%20edition-orange.svg)](https://www.rust-lang.org)

[Get started](#get-started) · [Engineering approach](#engineering-approach) · [Software architecture](#software-architecture) · [Documentation](#documentation)

</div>

![Trazo's workspace: a dimensioned two-bedroom apartment between the project browser and the area schedule](docs/images/workspace.png)

*The desktop workspace. The interface is in English by default; Brazilian Portuguese is available under View › Language.*

## The project

A building project is easier to coordinate when its geometry, technical assumptions, calculations, and drawings come from the same model. Trazo connects these parts so that a change to a room, wall, load, or system can be examined across disciplines before documents are issued.

Trazo supports early design, option studies, technical review, and communication between project participants. It exposes the inputs and limits behind its findings so professionals can assess them. The [project principles](docs/mission.md) explain the scope and decisions that guide development.

## From a description to a reviewable plan

```mermaid
flowchart LR
    A["Define the brief and site"] --> B["Model directly or with an AI assistant"]
    B --> C["One measured project model"]
    C --> D["Trazo checks loads, geometry, services, and limits"]
    D --> E["Findings, quantities, and drawings"]
    E --> F["Coordinate and review the design"]
    D -.->|revise the plan| B
```

The same project drives the plan, engineering checks, material quantities, sheets, and exports. You can draw directly or ask a connected assistant to create and revise the model. Its edits appear in the open window and can be undone. Trazo computes the results; an assistant cannot submit its own passing calculation.

### What is in the application

| Work | What Trazo provides |
| --- | --- |
| **Plan and model** | Measured lots, rooms, walls, openings, floors, stairs, fixtures, CAD drawing and editing tools, structural axes, and linked discipline views. |
| **3D and BIM** | A native 3D view with rendering, sections and elevations, parametric families, type catalogues, BIM classification, 3D clash detection, BCF coordination, and 4D/5D planning. |
| **Preliminary engineering** | Structural (concrete, steel, and timber), foundation, roof, electrical, plumbing and fire, telecom, lightning protection, and comfort checks, with stated assumptions and applicability limits. |
| **Construction information** | Quantity takeoffs, schedules, dimensioned sheets, and a preliminary calculation report for professional review. |
| **Exchange and automation** | Project files, PDF/SVG/PNG/DXF/CSV output, IFC2x3/IFC4/IFC4.3, glTF/OBJ/STL, COBie and BCF, MCP tools that act on the open project, a built-in assistant, a headless command line, and plugins. |

The [user guide](docs/user-guide.md) explains the workflows and the [engineering methods](docs/engineering.md) document the calculations and their limits.

## Engineering approach

Trazo treats a reassuring result as something to justify, not a colour to produce. Each check is calculated from the project model and its recorded assumptions. The result includes a plain explanation, supporting values, and a status. A method that does not apply to the building refuses to size it rather than extending a rule beyond its range.

An assistant may propose a soil value, material strength, or load, but it cannot write a result. Trazo records where the assumption came from. Favourable assumptions without evidence are contested; changes proposed by an assistant require the person's confirmation with evidence. Independent checks can flag a detailed analysis that conflicts with simpler load-path or capacity checks. The [engineering methods](docs/engineering.md) trace formulas, standards, defaults, tests, and known limitations; the [architecture guide](docs/architecture.md) shows where these protections live in the code.

**Engineering results are preliminary.** Trazo cannot inspect ground conditions, existing foundations, or construction quality. A passing result applies only to the recorded inputs and the method's stated range. A failed or refused result requires design review. Project teams remain responsible for detailed design, local code compliance, approvals, and site verification. See [engineering scope and review](docs/mission.md#engineering-scope-and-review).

![A dimensioned apartment plan exported from Trazo, with door and window tags](docs/images/plan-export.png)

*The plan and its annotations come from the same measured model used by the checks and reports.*

## Software architecture

Trazo is a Rust 2024 desktop application with one project model at its centre. The `domain` module owns geometry, relationships, engineering rules, and verdicts without depending on the UI. The `app` module handles interaction and history; `io` manages versioned project files and exports; `mcp` passes assistant requests to the open application. An edit is validated as a whole before it reaches the visible project, so a failed operation leaves the prior state intact.

The same domain rules serve the canvas, exported documents, and MCP tools. CI checks formatting, Clippy warnings, and the test suite; engineering validation cases are documented alongside the formulas. The [architecture guide](docs/architecture.md) maps these boundaries to source files, and [CONTRIBUTING.md](CONTRIBUTING.md) lists the development checks.

## Get started

### Run a prebuilt archive

Check [GitHub Releases](https://github.com/igors93/Trazo/releases) for a published archive. If none is available, [build from source](#build-from-source). When an archive is published, extract it and run `trazo` (`trazo.exe` on Windows).

| System | Release archive |
| --- | --- |
| Windows 10/11, x64 | `trazo-<version>-x86_64-pc-windows-msvc.zip` |
| Linux, x64 | `trazo-<version>-x86_64-unknown-linux-gnu.tar.gz` |
| macOS, Apple Silicon | `trazo-<version>-aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `trazo-<version>-x86_64-apple-darwin.tar.gz` |

The release workflow produces unsigned community builds and a `SHA256SUMS.txt` file for integrity checks. Platform setup and interface controls are covered in the [user guide](docs/user-guide.md).

### Make a first plan

1. Create the lot at its measured size, then add rooms, walls, doors, and windows.
2. Enter what you know about the site and any future storeys. Leave unknown values identified as unknown.
3. Generate or edit the structure, inspect the safety findings, and resolve or refer any red and refused result.
4. Export the plan and preliminary report for coordination, review, and further design.

The [sample projects](examples/README.md) provide files to explore before starting your own.

### Build from source

Install the current stable [Rust](https://rustup.rs) toolchain; CI builds with the latest stable release. Windows is the primary development platform. On Debian or Ubuntu, install `libxkbcommon-dev libgl1-mesa-dev libgtk-3-dev` before building.

```sh
git clone https://github.com/igors93/Trazo.git
cd Trazo
cargo run --release
```

## Work with an AI assistant

While Trazo is open, its local MCP server normally starts at `http://127.0.0.1:7799/mcp` (additional windows use subsequent ports). A connected assistant can work on the visible project from a request such as:

> Develop two layout options for a two-bedroom home on a 5 × 25 m lot. Account for a future upper floor and identify assumptions that need verification.

Every tool call reports its effect, including findings that became worse, and can be undone in the application. A read-only mode limits an assistant to analysis, and a dry-run mode previews an edit without applying it. The assistant's guidance does not replace Trazo's calculations or a professional's review. The [MCP guide](docs/mcp.md) covers client setup, tools, project synchronization, and security. Trazo's drawing and checks also work without an assistant.

![An assistant adds a back porch: the new room is outlined in purple, selected in the browser and properties, and announced in the status bar](docs/images/ai-live-edit.png)

## Documentation

| Start here | Use it for |
| --- | --- |
| [Project principles](docs/mission.md) | Scope, design workflow, engineering safeguards, and review responsibilities. |
| [User guide](docs/user-guide.md) | The interface, common workflows, and shortcuts. |
| [Engineering methods](docs/engineering.md) | Calculations, standards, assumptions, test references, and limitations. |
| [Architecture](docs/architecture.md) | The Rust modules, data flow, transactions, and quality gates. |
| [MCP guide](docs/mcp.md) | Assistant connections, tools, and security. |
| [Documentation index](docs/README.md) | All guides, technical records, and historical plans. |

For ongoing work, see the [roadmap](ROADMAP.md) and [changelog](CHANGELOG.md). To contribute, read [CONTRIBUTING.md](CONTRIBUTING.md); report security issues through [SECURITY.md](SECURITY.md).

## License

Trazo is available under the [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) license, at your option.
