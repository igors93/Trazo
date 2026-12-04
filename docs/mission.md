# Project principles

Trazo brings architectural modelling, preliminary engineering, and project documentation into one desktop workspace. The same measured project drives the plan, discipline views, checks, quantities, schedules, and exports. This document defines how those parts should work together and where the software's engineering responsibility ends.

For controls and workflows, see the [user guide](user-guide.md). For formulas, assumptions, and validation cases, see [engineering methods](engineering.md).

## Who uses Trazo

Trazo is intended for architects, engineers, building designers, contractors, and people commissioning a project. A professional can use it to develop and compare options, inspect a model, review preliminary calculations, prepare drawings and quantities, or coordinate changes across disciplines. The application also offers direct drawing tools and an optional AI workflow; neither path changes the engineering rules.

Readable findings help everyone involved in a project discuss an issue. Detailed inputs, formulas, standards, and limits remain available for technical review.

## One model, several views

1. **Define the project.** Record the site, geometry, intended use, materials, loads, future work, and known constraints.
2. **Develop the model.** Draw directly or ask an assistant connected through MCP to propose and revise alternatives.
3. **Check the design.** Trazo calculates preliminary results from the model and reports failures, contested assumptions, and methods that do not apply.
4. **Coordinate changes.** Review their effect on drawings, engineering findings, quantities, and other disciplines. Edits can be undone.
5. **Issue review material.** Export plans, schedules, quantities, sheets, and preliminary reports for the next design stage.

The desktop interface and MCP tools act on the same open project. A failed edit leaves the previous project intact. The application works without an AI assistant.

## Engineering safeguards

An apparently passing calculation can depend on an unsupported soil value, material strength, load, or other premise. Trazo therefore treats assumptions as part of the result:

- Inputs record their source and available evidence.
- Trazo computes the findings; an assistant cannot supply its own engineering verdict.
- Unsupported favourable assumptions are contested rather than silently accepted.
- Applicable minimum requirements cannot be lowered to make a check pass.
- A favourable change proposed by an assistant waits for a person to confirm it with evidence.
- Independent checks can flag an analysis that conflicts with a simpler load or capacity check.
- An assistant's action reports findings it made worse.

The [engineering guide](engineering.md) documents the implemented methods, defaults, limits, and test references. The [architecture guide](architecture.md) explains why these safeguards live in the domain model and apply to both manual and automated edits.

## Reading a finding

Trazo presents a short explanation and a traffic-light status, with the supporting values available for inspection. Green means an implemented check passed for its recorded inputs and within its stated scope. Yellow calls attention to a narrow margin or a contested premise. Red identifies a failure or refusal that needs action.

A status describes the check performed; it does not certify the whole building. When required data is missing, a method may use a declared conservative default. When the project falls outside that method's range, Trazo refuses to produce a sizing value instead of extrapolating. See the [applicability limits](engineering.md#applicability-limits).

## Engineering scope and review

Trazo's calculations are preliminary design aids. They do not replace a site investigation, detailed engineering, construction inspection, or the approvals required by the project's jurisdiction. Existing structures, ground conditions, workmanship, and local rules need independent verification by the responsible project team.

If a result fails, a calculation is refused, or a critical input cannot be verified, resolve the issue before relying on the output. The professional responsible for the work decides what further analysis, site information, and approvals are required.

The currently implemented standards, regional data, and export conventions are described in the [engineering methods](engineering.md) and [user guide](user-guide.md). Their presence does not imply compliance with a different jurisdiction's requirements.

## Principles for contributors

- Keep geometry, engineering inputs, and outputs traceable to one project model.
- State the scope, source, and limits of each calculation.
- Show failures and refusals throughout the workflow.
- Provide a concise explanation and the technical detail behind it.
- Apply the same validation to interface and MCP changes.
- Make review and correction possible without obscuring the original assumptions.

See [CONTRIBUTING.md](../CONTRIBUTING.md) for development conventions and the [roadmap](../ROADMAP.md) for planned work.
