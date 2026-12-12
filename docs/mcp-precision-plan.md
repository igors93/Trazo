# Plan for improving AI editing accuracy through MCP

Trazo should give AI assistants the tools to find the element a person refers to, express the requested change using the project's dimensions and references, and verify the result in the model. A request such as “change only the kitchen window sill height to 1.20 m” should produce a verifiable change to one property on the correct window. A larger request, such as reorganizing the entire kitchen, should use the same tools to coordinate several actions and show their effects.

The priority is to expand what the tools can read, edit, and explain. Assistants can continue to create models, explore alternatives, and make broad changes with the existing tools. An assistant can preview an edit itself or apply an authorized edit directly when it has enough information. Trazo's access modes and domain validation still apply.

## Findings from the current code

The findings come from a code review of commit `73eadc9`. The evaluation below includes establishing a baseline with AI clients.

| Where accuracy breaks down | Current Trazo behavior |
| --- | --- |
| Finding the target | `obter_planta` returns a large summary of the active floor plan without element filters. The selection is a list of IDs, and walls identify their associated rooms by name. `selecionar` accepts a GUID and changes the current selection and tool in the interface. Editing tools such as `editar_abertura` take a numeric ID and look for it in the active collections. [Summary](../src/app/mcp_tools/summary.rs#L74) · [Selection](../src/app/mcp_tools/editing.rs#L77) · [ID lookup](../src/app/mcp_tools.rs#L618) |
| Editing in the right context | The summary returns the project ID as `projeto.id`. The server instructions tell clients to store `projeto_id`. The dispatcher checks the project when that argument is supplied. `mudancas_desde` reports intervening changes. A standard edit has no dispatch-time check for the expected revision or floor, so it can arrive after another edit or a floor switch. [Summary](../src/app/mcp_tools/summary.rs#L273) · [Instructions](../src/mcp/protocol.rs#L83) · [Dispatch](../src/app/mcp_tools.rs#L168) |
| Expressing the requested change | `editar_abertura` takes a position as a fraction from 0 to 1 along the wall, plus commands that flip the opening direction or hinge side. The domain can adjust the position when an opening near a corner gets wider. `editar_comodo` resizes the bounding box of a rectangular room and can move walls connected to adjoining rooms. The tools return short messages with little detail about those effects. [Openings](../src/app/mcp_tools/openings_fixtures.rs#L199) · [Positioning rules](../src/domain/model.rs#L3081) · [Shared walls](../src/domain/model/shared_walls.rs#L180) |
| Verifying an edit | `dry_run` uses counts from the visual comparison. The opening comparison omits sill height, opening height, and door or window typology, so changing only one of those properties can show zero modifications in the preview. The history records element IDs and types and omits the before and after values of individual properties. [Preview](../src/app/mcp_tools/dry_run.rs#L79) · [Comparison](../src/domain/compare.rs#L163) · [History](../src/app/plan_sync.rs#L44) |
| Correcting a call and identifying elements in an image | The protocol advertises a basic input schema and checks the tool name and overall argument format before dispatch. Some argument readers interpret invalid types as missing values or `false`. The floor plan image is a PNG with no element references or mapping from pixels to meters. [Catalog](../src/mcp/protocol.rs#L237) · [Protocol validation](../crates/mcp/src/tools.rs#L10) · [Arguments](../src/app/mcp_tools/args.rs#L100) · [Image](../src/app/mcp_tools.rs#L188) |

Trazo already has GUIDs, per-project revision history, domain operations, dependency propagation, undo, simulation, and batch execution. Reuse those components and derive the preview and the applied result from the same operation. [GUIDs](../src/domain/guid.rs#L330) · [Recording edits](../src/app/undo.rs#L96) · [Dependencies](../src/domain/dependencies.rs#L109) · [Batch execution](../src/app/mcp_tools/batch.rs#L61)

## P0 — Deliver a targeted edit end to end

1. **Add an element query.** Add `consultar_elementos` with filters for project, floor, type, GUID, name, and captured selection. Each result should include its type, GUID, local ID, floor, and the relationships that explain why it matched. This lets the assistant locate “the kitchen window” or “the door between the living room and the hallway.” An ambiguous query should return candidates with their floor, adjoining rooms, and position. Record who made the selection so the assistant can resolve a reference such as “this door” to what the person pointed at. Read committed model state without interrupting an ongoing interaction in the interface. Reuse the cross-floor query approach already used for markups. [Reading and editing in the interface](../src/app/mcp_tools.rs#L110) · [Markup query](../src/app/mcp_tools/markups.rs#L68)
2. **Bind edits to the context they were based on.** Standardize the return of `projeto_id`, `projeto_guid`, `pavimento_id`, and `revisao`. Keep `projeto.id` and the local IDs current clients use for compatibility. Identify the target by its GUID and type. Check the context, target, and revision as part of the operation that commits the edit. If the revision is stale, return the current context and show how to retrieve the intervening changes. The first release can apply edits to the validated active floor and support queries across floors.
3. **Use one contract for preview and apply.** Use `preparar_edicao` to simulate a typed operation and return a reference bound to the context, the normalized operation, and the base revision. `aplicar_edicao` should accept either that reference or a direct operation with explicit context. Use the editor's existing execution path for validation, constraints, and dependencies. Verify the applied result against the preview when one was prepared. After a conflict, the assistant can query the current state and prepare a revised edit. A committed edit records one revision and one undo step.
4. **Return a receipt with property-level changes.** Compare edits by element identity. Include each property's before and after values and unit, together with the operation, target, and revision. Report the requested changes, any effects on linked elements with the relationship that caused them, and the requested and effective values when Trazo adjusts a measurement. Use the same comparison in the preview, the receipt, and revision queries. `Project::changes_since` can help find affected elements. Read individual properties from the model to establish what changed. Initially cover sill height, opening height, door and window typologies, and room finishes. State the coverage in responses as more operations are added. [Element change detection](../src/domain/model/changes.rs#L28)
5. **Return errors the assistant can act on.** Include a readable message and structured fields such as `codigo`, `campo`, and `detalhes`. For an ambiguous target, return candidates. For an invalid value, give the expected unit and applicable range. For an unknown field or incompatible combination, identify the argument and the accepted values. Report whether the operation was applied, simulated, or encountered a conflict. If the requested state is already in effect, return `sem_efeito` and the effective value.

**P0 deliverable.** In a two-story test project with two kitchens of the same name, the assistant can tell the windows apart by floor, prepare a sill height change for one of them, and verify the change from `1.10 m` to `1.20 m`. The query, preview, receipt, and history all show the same window GUID. A context switch or intervening edit between preview and apply returns a recoverable conflict before changing the model.

### Example of the proposed contract

After locating “the ground-floor kitchen window,” the assistant sends an edit like the one below. The references and values come from a test scenario. The identifiers follow Trazo's MCP naming convention.

```json
{
  "contexto": {
    "projeto_id": 3,
    "pavimento_id": 1,
    "revisao_esperada": 42
  },
  "alvo": {
    "tipo": "janela",
    "guid": "6e940945-ca97-4cd9-a09c-0f2740caba35"
  },
  "operacao": {
    "tipo": "ajustar_abertura",
    "peitoril_m": 1.2
  }
}
```

The receipt shows `peitoril_m` changing from `1.1` to `1.2`, the window reference, and the resulting revision. For a request to change only the sill height, the test compares the model before and after and requires exactly the requested property change.

## P1 — Add operations that express the requested edit

| Request | Capability to add | Verifiable result |
| --- | --- | --- |
| “Move the door 20 cm toward the hallway” or “leave 30 cm between the corner and the jamb” | Position an opening using a distance in meters, an explicit origin and direction, and a reference such as a wall endpoint or a jamb. Reuse the jamb offset operation that the inspector already uses. Return the valid range and allow a geometric adjustment when the call requests one. [Positioning rules](../src/domain/model.rs#L3140) · [Inspector](../src/app/properties.rs#L392) | Show the reference used and the final measurement. If there is a conflict, return a feasible distance and identify the interfering element. |
| “Have the door swing into the living room” or “widen the window while keeping the left jamb fixed” | Accept absolute values for swing direction and hinge side, plus width anchors such as the center, start jamb, or end jamb. When the call supplies both width and position, validate the final combination. Support moving an opening to another wall through a domain operation that preserves its identity and validates its links. [Opening editor](../src/app/mcp_tools/openings_fixtures.rs#L249) | Report which room the door swings into and the final jamb positions. Repeating an absolute setting yields the same state. |
| “Make the kitchen 40 cm wider on the hallway side” | Return reference faces and clear internal width, as well as centerline measurements. Let the caller name the wall or face to move, the fixed side, and any measurements the request requires preserving. Use Trazo's geometry and dependency operations to show effects on adjoining rooms, openings, and linked elements. If the room can expand in more than one direction, return feasible alternatives with dimensions and effects. [Resizing](../src/domain/model/shared_walls.rs#L180) · [Edit validation](../src/app/undo.rs#L138) | Verify the measurement at the chosen face, identify the affected rooms, and explain each additional effect. |
| “Change the window marked in blue” or “adjust this wall here” | Connect selections and markups to element queries and let `imagem_da_planta` crop by region or target. Return the project, floor, revision, image bounds, and pixel-to-meter transform. Offer optional reference overlays and a point query that returns the visible candidates. Reuse the existing rendering and region cropping. [Current image tool](../src/app/mcp_tools.rs#L188) · [Region cropping](../src/app/mcp_tools/publishing.rs#L124) | The assistant can match selections, markups, and image locations to the same GUIDs. Clients that work with text receive enough relationships and measurements to locate the target. |

After architectural edits, extend the same contract to electrical and plumbing points, structural elements, and project documentation. Prioritize operations based on evaluation failures and what the domain already supports. For requests to improve a layout, let the assistant compare alternatives against measures relevant to the goal, such as usable area, passage width, and clashes. Compare baseline and proposed warnings using the same checks that run after an edit, so the preview shows the consequences of the intervention. [Dependencies across disciplines](../src/app/mcp_tools/tabs.rs#L399) · [Post-edit report](../src/app/mcp_tools/protection.rs#L18)

## P2 — Support batches and make the tools easy to discover

- **Compose operations.** Extend `executar_lote` with named references to earlier results, such as `parede_nova` for the wall created by the first action. Simulate a batch and return each step's result and the net change. Publish the complete transaction after every step succeeds. Identify actions that write files or produce external effects and route them through the appropriate execution path. The current edit recorder can broadcast a step to LAN collaborators before the full batch completes. Add an optional idempotency key so a retry after a lost response can retrieve the original receipt. [Batch execution](../src/app/mcp_tools/batch.rs#L33) · [Recording and broadcasting](../src/app/undo.rs#L163) · [Collaboration](../src/collab/mod.rs#L555)
- **Describe inputs and outputs consistently.** Use shared definitions to document and validate the new contracts, including action-specific arguments, units, optional fields, how to clear values, and response data. Test the schemas advertised by `tools/list` against what the tools accept. Add structured fields compatibly with the tool names, arguments, and responses that clients already use. [Catalog definitions](../src/mcp/protocol.rs#L227) · [Tool results](../crates/mcp/src/tools.rs#L29)
- **Make targeted editing easy to find.** Expose the query, preview, and apply tools in Essential Mode as well. Add targeted requests to the tool descriptions and offer an optional `editar_projeto_existente` prompt for finding, editing, and verifying elements. The existing `projetar_casa` prompt continues to guide projects started from scratch. Use compact responses and filters so each step can retrieve the data it needs. In the built-in assistant, favor compact structured data and provide a way to fetch the rest of a result when it exceeds the context limit. [Essential Mode](../src/mcp/protocol.rs#L2259) · [Current prompt](../src/mcp/protocol/prompts.rs#L7) · [Built-in assistant responses](../src/app/assistant.rs#L362)

## How to verify the improvement

Establish a baseline before implementation. For each case, capture the request, starting project and revision, selection state, expected target, required property changes, and acceptable effects. Compare the final model with the receipt. Use the sample projects and add small fixtures that reproduce ambiguity and concurrent edits. [Sample projects](../examples/README.md)

| Acceptance case | Required evidence |
| --- | --- |
| Kitchen windows on two floors | The query distinguishes the two windows. The edit targets the expected GUID and floor. The preview and receipt report the same sill height values. |
| Kitchen window next to the laundry area in the apartment | The room relationship identifies kitchen window `40`. The test catches any unintended change to neighboring laundry area window `41`. |
| Project switch or concurrent edit after a query | The server detects the context or revision conflict before changing the model and returns enough information to recover the operation. |
| Widening a window near a corner | With a fixed jamb, the operation achieves the requested width or reports a feasible position and what interferes. The effective measurements reflect any accepted adjustment. |
| Shared wall in the single-story house | The preview lists the affected wall and rooms. The receipt explains the propagation. The test verifies any passage width specified in the request against the final model. |
| Targeted finish change in the apartment | The edit preserves the room GUID and produces exactly the expected finish changes. The comparison covers properties beyond geometry. |
| Batch that fails on its last action | The project, history, and collaborators retain the initial state. A successful batch returns a consistent receipt and can be undone in one step. |
| Broad layout reorganization | The assistant can compare alternatives, make several coordinated changes in one batch, and verify the dimensions and effects specified in the request. |

1. **Deterministic tests.** Exercise the tools through `FloorPlanApp` and test the same sequence over HTTP and stdio. Cover the current access modes, contract compatibility, projects from older versions, and Essential Mode. Build on existing tests for rollback, simulation, linked tabs, and dependencies. [Batch execution](../src/app/mcp_tools/batch.rs#L164) · [Simulation](../src/app/mcp_tools/dry_run.rs#L156) · [Linked tabs](../src/app/tabs/synced_tabs_tests.rs#L86) · [CI](../.github/workflows/ci.yml#L40)
2. **Evaluation with AI clients.** Run the same requests and projects with the current and proposed tools, using the same client and model. Measure target accuracy, requested property changes achieved, out-of-scope changes, agreement between preview and application, and attempts needed to complete a request or identify missing information. Track completion rates and performance on broad requests as well as accuracy on targeted edits.
3. **Acceptance criteria.** Require zero unexpected mutations in deterministic tests of context, rollback, and targeted edits. In AI evaluations, require fewer wrong-target edits and out-of-scope changes than the baseline, with a completion rate at least as high. Publish remaining failures and use them to prioritize the next phase.

The first implementation should cover the window edit from lookup through verification. It tests the two main problems observed in the code, identifying the right target and establishing what changed, and provides a path that wall, room, and cross-discipline edits can reuse.
