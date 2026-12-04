# Why Trazo exists

Trazo helps people see the risks in a home they intend to build, extend, or renovate. It was made for families who may have little money, little technical training, and no professional beside them when the first decisions are made. Builders, community groups, and professionals who offer technical assistance are part of that work.

This document explains the project's purpose and the boundaries of its advice. For the current features, use the [user guide](user-guide.md); for the calculations, use [engineering methods](engineering.md).

## The problem

Many homes are built in stages. A family may finish one room now and add a slab or another floor years later. The decision to add weight can arrive long after the foundations were made. Other risks are easy to miss on a drawing: a tank placed on an unsuitable slab, a tall wall without adequate restraint, wiring that is too small for a shower, or weak soil under a footing.

Professional design and site inspection matter. Access to them is uneven. Trazo gives people a way to make a measured plan, expose assumptions, and take a more useful set of questions and documents to a qualified professional. Its goal is to make a dangerous decision harder to miss, not to certify a building.

## Who it serves

- **Families** planning a new home, an extension, or a renovation.
- **Builders and site foremen** who want to review a proposed change before carrying it out.
- **Community groups** coordinating several homes or shared building work.
- **Engineers, architects, and students** offering technical assistance, who need a plan and a traceable preliminary report to review.

The first explanation is written for someone without engineering training. The calculation, standard reference, inputs, and limit remain available for a professional to examine.

## How the work flows

1. **Describe the home and the site.** Record the lot, rooms, intended use, future storeys, and what is known about the ground and neighbouring buildings.
2. **Build one measured model.** Draw in the application or ask an assistant connected through MCP to propose a plan and alternatives.
3. **Check the proposal.** Trazo calculates the findings from the model. It shows failures, contested assumptions, and methods that do not apply.
4. **Revise with the findings visible.** Changes can be undone. An assistant's action also reports checks that became worse.
5. **Prepare for review.** Export the plan, quantities, sheets, and preliminary calculation report for a qualified professional.

The application works without an AI assistant. MCP gives an assistant access to the open project; it does not give the assistant authority to supply its own engineering result.

## How Trazo challenges an assistant

An assistant can produce a plausible plan from a weak premise. It might assume firm soil without a survey, stronger concrete than the material on site, or a lower load than the room requires. A calculation built on that premise can look reassuring.

Trazo therefore applies these rules in its domain model:

1. **Inputs have a source.** Assumptions record whether they came from Trazo's default, a person with supporting information, or an assistant.
2. **Results are calculated by Trazo.** An assistant submits project changes and inputs, never a passing result.
3. **Unsupported favourable assumptions are contested.** They cannot silently make a structural result green.
4. **Minimum requirements cannot be reduced to make a check pass.** Applicable load and wind values remain subject to the project's rules.
5. **A person confirms favourable changes proposed by an assistant.** Evidence is recorded with the confirmation.
6. **Independent checks provide a second view.** A detailed analysis can be contested when it disagrees with a simpler load or capacity check.
7. **Consequences are visible.** An assistant's action reports any finding it worsened.

The [engineering guide](engineering.md) gives the defaults, applicability limits, formulas, and test references. The [architecture guide](architecture.md) explains why these rules live in the domain rather than in a particular interface or MCP client.

## What a finding means

Trazo uses plain language and a traffic-light status to make a result readable. Green means the implemented check passed with its recorded inputs and within the method's scope. Yellow calls attention to a small margin or a contested premise. Red identifies a failure or a refusal that needs action. The full explanation remains available beside the short one.

No colour can account for an unseen slope, fill, groundwater, a damaged existing foundation, a misplaced reinforcement bar, or poor construction. Trazo's structural calculations are **preliminary sizing**, not a final design or site inspection. It does not issue an ART, RRT, or building permit.

When information is missing, the model uses declared conservative defaults where a method permits them. When a building lies outside a method's range, Trazo refuses to produce sizing numbers for that case. The [applicability limits](engineering.md#applicability-limits) explain those boundaries.

## When to stop and seek help

Seek a qualified professional before building when a result remains red, Trazo refuses a calculation, or important information about the site is missing. A site on a slope, beside a stream, on fill, or with emerging water needs direct assessment. So does work above an existing house whose foundations are unknown, excavation near a neighbour, or a building that develops cracks, sticking doors, exposed reinforcement, or a visibly sagging slab.

For an immediate risk of collapse, landslide, or flooding in Brazil, contact **Defesa Civil on 199** ([Brazilian government emergency guidance](https://www.gov.br/mcom/pt-br/noticias/2026/setembro/emergencia-voce-sabe-para-quem-ligar-quando-precisa-de-ajuda/)).

## Where to find assistance

Brazil's [Law 11.888/2008](https://www.planalto.gov.br/ccivil_03/_ato2007-2010/2008/lei/l11888.htm) provides for free public technical assistance for eligible families with monthly income of up to three minimum wages who are building or improving their own housing. Ask the municipal housing or public-works office how the service is provided locally. State architecture and engineering councils, universities, and community technical-assistance groups may also help connect families with professionals.

Bring the plan and Trazo's preliminary report. They make the intended work, the assumptions, and the unresolved findings easier to discuss.

## Principles for contributors

- Put a clear explanation before a formula, while keeping the formula available.
- Keep a red or refused finding visible throughout the workflow.
- Name every assumption that matters to a result.
- Refuse a calculation outside the method's limits.
- Make the professional's review easier, never imply that it has already happened.
- Respect the person building with the resources available to them.

See [CONTRIBUTING.md](../CONTRIBUTING.md) for development guidelines and the [roadmap](../ROADMAP.md) for work that has not shipped.
