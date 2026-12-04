<div align="center">

# Trazo

**Plan a home with a clearer view of the risks.**

Trazo is a free, offline desktop application for people planning to build, extend, or renovate a home in Brazil. It brings the plan, preliminary engineering checks, quantities, and review documents into one project. An AI assistant can work on that project through MCP; Trazo evaluates its changes with the same rules used for manual edits.

[![CI](https://github.com/igors93/Trazo/actions/workflows/ci.yml/badge.svg)](https://github.com/igors93/Trazo/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Rust 2024](https://img.shields.io/badge/rust-2024%20edition-orange.svg)](https://www.rust-lang.org)

[Get started](#get-started) · [Engineering approach](#engineering-approach) · [Software architecture](#software-architecture) · [Documentation](#documentation)

</div>

![Trazo's plan workspace, with a dimensioned house, project browser, and area schedule](docs/images/workspace.png)

*The desktop workspace. The application interface is currently in Brazilian Portuguese; this documentation is in English.*

## Why Trazo exists

A family may need to build before it can afford a complete design service. A floor plan alone cannot show whether a future second storey was considered in the foundations, whether a water tank overloads a slab, or whether a circuit is suitable for an electric shower. Trazo makes those questions visible early and gives the person and a reviewing professional a shared record to work from.

Trazo is built first for families, builders, and community groups with limited access to technical assistance. Engineers and architects can inspect the calculations and documents behind the plain-language findings. Read the [project mission](docs/mission.md) for the people, decisions, and limits that shape the work.

## From a description to a reviewable plan

```mermaid
flowchart LR
    A["Describe the home and site"] --> B["Draw or use an AI assistant"]
    B --> C["One measured project model"]
    C --> D["Trazo checks loads, geometry, services, and limits"]
    D --> E["Findings, quantities, and drawings"]
    E --> F["Review with a qualified professional"]
    D -.->|revise the plan| B
```

The same project drives the plan, engineering checks, material quantities, sheets, and exports. You can draw directly or ask a connected assistant to create and revise the model. Its edits appear in the open window and can be undone. Trazo computes the results; an assistant cannot submit its own passing calculation.

### What is in the application

| Work | What Trazo provides |
| --- | --- |
| **Plan and model** | Measured lots, rooms, walls, openings, floors, stairs, fixtures, drawing tools, and linked discipline views. |
| **Preliminary engineering** | Structural, foundation, roof, electrical, plumbing, and comfort checks, with stated assumptions and applicability limits. |
| **Construction information** | Quantity takeoffs, schedules, dimensioned sheets, and a preliminary calculation report for professional review. |
| **Exchange and automation** | Project files, PDF/SVG/PNG/DXF/CSV output, and MCP tools that act on the open project. |

The [user guide](docs/user-guide.md) explains the workflows and the [engineering methods](docs/engineering.md) document the calculations and their limits.

## Engineering approach

Trazo treats a reassuring result as something to justify, not a colour to produce. Each check is calculated from the project model and its recorded assumptions. The result includes a plain explanation, supporting values, and a status. A method that does not apply to the building refuses to size it rather than extending a rule beyond its range.

An assistant may propose a soil value, material strength, or load, but it cannot write a result. Trazo records where the assumption came from. Favourable assumptions without evidence are contested; changes proposed by an assistant require the person's confirmation with evidence. Independent checks can flag a detailed analysis that conflicts with simpler load-path or capacity checks. The [engineering methods](docs/engineering.md) trace formulas, standards, defaults, tests, and known limitations; the [architecture guide](docs/architecture.md) shows where these protections live in the code.

**These are preliminary checks, not a final engineering design.** Trazo cannot inspect the ground, an existing foundation, or the quality of work on site. A green result is limited to what the model and method can verify. A red or refused result calls for a change or professional assessment. Trazo does not issue professional responsibility documents or municipal permits. See [when to stop and seek help](docs/mission.md#when-to-stop-and-seek-help).

![A dimensioned house plan exported from Trazo](docs/images/plan-export.png)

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
4. Export the plan and preliminary report for a qualified professional to review.

The [sample projects](examples/README.md) provide files to explore before starting your own.

### Build from source

Install [Rust](https://rustup.rs) 1.85 or newer. Windows is the primary development platform. On Debian or Ubuntu, install `libxkbcommon-dev libgl1-mesa-dev libgtk-3-dev` before building.

```sh
git clone https://github.com/igors93/Trazo.git
cd Trazo
cargo run --release
```

## Work with an AI assistant

While Trazo is open, its local MCP server normally starts at `http://127.0.0.1:7799/mcp` (additional windows use subsequent ports). A connected assistant can work on the visible project from a request such as:

> Plan a two-bedroom home on a 5 × 25 m lot. Leave room for a future upper floor and show what needs professional review.

Every tool call reports its effect, including findings that became worse, and can be undone in the application. The assistant's guidance does not replace Trazo's calculations or a professional's review. The [MCP guide](docs/mcp.md) covers client setup, tools, project synchronization, and security. Trazo's drawing and checks also work without an assistant.

![An assistant's change highlighted on the live plan](docs/images/ai-live-edit.png)

## Documentation

| Start here | Use it for |
| --- | --- |
| [Project mission](docs/mission.md) | Audience, safety commitments, limits, and routes to help. |
| [User guide](docs/user-guide.md) | The interface, common workflows, and shortcuts. |
| [Engineering methods](docs/engineering.md) | Calculations, standards, assumptions, test references, and limitations. |
| [Architecture](docs/architecture.md) | The Rust modules, data flow, transactions, and quality gates. |
| [MCP guide](docs/mcp.md) | Assistant connections, tools, and security. |
| [Documentation index](docs/README.md) | All guides, technical records, and historical plans. |

For ongoing work, see the [roadmap](ROADMAP.md) and [changelog](CHANGELOG.md). To contribute, read [CONTRIBUTING.md](CONTRIBUTING.md); report security issues through [SECURITY.md](SECURITY.md).

## License

Trazo is available under the [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE) license, at your option.
