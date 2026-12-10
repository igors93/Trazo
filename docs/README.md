# Documentation

Trazo's documentation follows a project from model creation through engineering review and output. All explanatory documentation is in English. Screenshots show the English interface; the guides quote on-screen labels in Portuguese, the language the interface is written in, and MCP tool names are Portuguese.

## Project workflows

| Document | Purpose |
| --- | --- |
| [Project principles](mission.md) | Scope, shared-model workflow, engineering safeguards, and review responsibilities. |
| [User guide](user-guide.md) | The workspace, drawing, engineering workflows, sheets, files, and shortcuts. |
| [Sample projects](../examples/README.md) | Example files to open and explore. |

## For reviewers and contributors

| Document | Purpose |
| --- | --- |
| [Engineering methods](engineering.md) | Calculations, referenced standards, assumptions, applicability limits, validation cases, and known limitations. |
| [Architecture](architecture.md) | Source map, boundaries between modules, project data flow, and quality gates. |
| [MCP guide](mcp.md) | Assistant connections, available operations, live synchronization, and security. |
| [Performance baseline](performance.md) | Reproducible benchmark commands, machine context, and measured timings. |
| [Bug register](bug-register.md) | Recorded comfort and performance defects, their status, and proposed fixes. |
| [Code review register](review-register.md) | Defects confirmed in the post-0.4.0 code review, their severity, proposed fixes, and status. |

## Project history and plans

The [roadmap](../ROADMAP.md) tracks priorities and remaining work; the [changelog](../CHANGELOG.md) records shipped changes. The [BIMCraft implementation plan](bimcraft-implementation-plan.md) and the [floor-plan implementation plan](floor-plan-implementation-plan.md), whose six phases shipped in 0.4.0, are historical research and implementation records, not descriptions of the current release. Before relying on a planned capability, check the code or the user guide.

See [CONTRIBUTING.md](../CONTRIBUTING.md) for development conventions and [SECURITY.md](../SECURITY.md) for private vulnerability reporting.
