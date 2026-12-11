# Working with AI assistants (MCP)

Trazo includes a [Model Context Protocol](https://modelcontextprotocol.io) server. Claude, ChatGPT and any other MCP client can read and edit the plan that is open on screen from plain instructions, such as *"Plan a two-bedroom home on a 5 × 25 m lot, with a slab for a future upper floor."*

Everything the assistant does appears live in the window. Each tool call is one undo step, so `Ctrl+Z` takes it back.

![An assistant adding a porch: the new room flashes purple and a badge names the tool at work](images/ai-live-edit.png)

- [MCP in the project workflow](#mcp-in-the-project-workflow)
- [How Trazo contests the assistant](#how-trazo-contests-the-assistant)
- [Optional and local assistants](#optional-and-local-assistants)
- [Access modes, the built-in assistant and the command line](#access-modes-the-built-in-assistant-and-the-command-line)
- [How it works](#how-it-works)
- [Connecting a client](#connecting-a-client)
- [Tools](#tools)
- [Working together in real time](#working-together-in-real-time)
- [Conventions](#conventions)
- [Security](#security)
- [Troubleshooting](#troubleshooting)

## MCP in the project workflow

MCP connects an assistant to the open project model. It can turn a brief into editable options, coordinate tool calls and explain results while Trazo performs the calculations and records changes. The project team reviews the inputs, outputs and decisions (see [Project principles](mission.md)).

| The assistant does | Trazo does | The project team does |
| --- | --- | --- |
| Turns a brief into a model; compares layouts; coordinates preliminary discipline checks; organises sheets, reports and quantities; explains open issues | Computes results with deterministic rules; applies validation and scope limits; records changes and their origin; exposes undo | Supplies site and material evidence, verifies assumptions, reviews proposals and obtains the required professional approvals |

The MCP server sends guidance through `INSTRUCTIONS` in `src/mcp/protocol.rs`. A sound project workflow follows these rules:

- explain technical results clearly and keep the terms returned by Trazo visible;
- develop and compare proposals, then deliver the model, review findings and ordered project outputs;
- never play down, hide or work around a red result or a refusal; explain the risk in one sentence and propose the change that fixes it;
- never change a hypothesis (soil pressure, concrete strength, loads, room use, wind) to make a result pass; change one only with real data from the person, and say so;
- ask the person about the site with `projeto_estrutural` → `riscos_terreno` (slope, water, landfill, groundwater, neighbours' cracks, digging next to a neighbour, building on top of an existing house and whether its base is known) and record only their answers: a "yes" stops the foundations, and an assistant's "no" counts only after the person confirms it in *Segurança*;
- ask whether future floors are planned and record them with `projeto_estrutural` → `etapas` (`andares_futuros`, `fundacao_executada`), so the first stage accounts for them;
- identify where qualified review is required; `pre_dimensionamento` returns configured contacts and regional references in `onde_buscar_ajuda`;
- never present Trazo's pre-sizing as a final design, or green as a guarantee;
- use the explanations Trazo returns: every check carries `termos` (technical terms with definitions), and `pre_dimensionamento` has `resumo_para_a_familia`, a short overall summary.

### The design prompt

Trazo offers one MCP prompt, `projetar_casa` (`prompts/list`, `prompts/get`, optional argument `descricao`). It walks the assistant from a project brief to a checked model: capture the site, rooms, budget, future floors and site risks; compare at least two layouts in separate tabs; develop the preliminary structure; review with `revisar_projeto`; and deliver `guia_de_obra`, the project booklet and the report with unresolved items clearly identified.

## How Trazo contests the assistant

Instructions are not enough: an assistant can be wrong, and an assistant that designs alone can call a simulation with **wrong hypotheses** and receive a result that **looks safe**. So the essential condition is that Trazo's own rules can contest the assistant's decisions (rule 10 of the [safety contract](../ROADMAP.md#engineering-in-trazo-the-safety-contract)):

| Rule | Status |
| --- | --- |
| The assistant supplies inputs, never results: every check is computed by Trazo | ✅ Today: tools return Trazo's own results; there is no way to write one |
| Every assistant edit goes through the same validation as a person's, and is logged with its origin (`ia` and the tool) | ✅ Today: transactional edits, constraints, applicability limits, and `mudancas_desde` |
| Every hypothesis records its origin and evidence (#168) | ✅ `hipoteses` in `pre_dimensionamento` and `configurar`; *Segurança* and the report list them |
| A favourable hypothesis without evidence makes the result *contested*, never green; NBR minimums cannot be lowered (#169) | ✅ A red *Hipóteses de cálculo* verdict, green structural checks turn yellow, and `configurar` refuses a live load below NBR 6120 or a V0 below the city's |
| A hypothesis change by the assistant is proposed, and applied only when the person confirms it with its evidence (#171) | ✅ The answer lists `hipoteses_aguardando_pessoa`; pass `evidencia` so the person sees what backs the value |
| Each tool answer reports what the edit made worse: checks that changed colour, structural elements removed, hypotheses changed (#170) | ✅ `seguranca_piorou` in the answer, a sentence for the assistant to explain, and a notice in the status bar |
| Simple independent cross-checks contest a detailed simulation that disagrees (#172) | ✅ A *Conferência independente* verdict in `semaforo`; when it is red, no structural result stays green |

> [!NOTE]
> When an assistant makes a hypothesis more favourable than Trazo's safe value without evidence the project holds (a soil survey, the city's wind), `projeto_estrutural` does not apply it: the change waits in *Segurança* › *Hipóteses de cálculo* until the person confirms it with evidence. Tell the person what is waiting and why, and ask for the soil survey report, the concrete invoice or the source of the value.

## Optional and local assistants

AI is optional (#167). Checks, refusals, review findings, the building guide and the project booklet work without an assistant connected. When an assistant is used, any MCP client can connect, including clients that run models locally.

Small, free or local models get lost in a long tool list. **Modo essencial**, in *Conectar uma IA* (or `TRAZO_MCP_ESSENCIAL=1` before starting Trazo), makes `tools/list` offer only the 16 tools needed to design, have Trazo check and hand over the guide: `obter_planta`, `imagem_da_planta`, `definir_terreno`, `criar_comodo`, `editar_comodo`, `inserir_abertura`, `inserir_objeto`, `executar_lote`, `projeto_estrutural`, `projeto_eletrico`, `pre_dimensionamento`, `revisar_projeto`, `guia_de_obra`, `exportar_planta`, `desfazer` and `salvar_projeto`. The other tools still run when called. Reconnect the assistant after changing the mode.

## Access modes, the built-in assistant and the command line

*Conectar uma IA* sets the **Modo de acesso MCP** (MCP access mode) for every assistant connected to the window:

| Mode | Effect |
| --- | --- |
| *Leitura e edição* (read-write, default) | Tools read and edit the project as described below. |
| *Somente leitura* (read-only) | Read-only tools run; any tool that edits is refused with an explanation, so an assistant can only analyse. |
| *Simulação (Dry-Run)* | An editing tool runs on a copy of the project, reports what it would add, remove and change (`dry_run`, `alteracoes_simuladas`) and is rolled back. The plan, the undo history and the revision log stay as they were, and nothing is written to disk. A tool that would write a file, open, save or switch projects and tabs, or undo and redo is refused. |

A client can also restrict its own requests with the `X-Trazo-Mode` HTTP header (`read-only` or `dry-run`), and a single editing call can pass `dry_run: true` to preview its effect. Neither can lift the mode chosen in the window.

**Assistente Integrado** (the built-in chat dock, opened from *Conectar uma IA*) works without an external MCP client. With no key it runs Trazo's own checks and explicit `/tool <name> <json>` commands offline. It can also talk to an OpenAI-compatible endpoint (OpenAI, Ollama, LM Studio, OpenRouter) or to Anthropic with the person's own key, sending the recent conversation, this guide's server instructions, the live project summary and the tools `tools/list` offers (the essential set in essential mode, only reading tools in read-only mode). The tools the model calls run in the open project through the same runner as an MCP client, with the access mode, validation, undo and the AI highlight; each call is listed in the chat and its result goes back to the model, for at most 8 rounds per message. The key stays in session memory and is never written to the project file; HTTPS requests reach `curl` through its standard input, never its command line.

`trazo --headless <file|sample:casa>` runs without a window: `--check` (safety summary), `--clashes` (3D clash detection), `--ids` (information audit) and `--cost` print their results, and `--export-ifc`, `--export-cobie`, `--export-bcf` and `--export-json` write the files given after them. For example: `trazo --headless sample:casa --check --clashes --export-ifc casa.ifc`.

## How it works

The server starts together with the window at `http://127.0.0.1:7799/mcp`, using the streamable HTTP transport. The **IA** switch in the status bar shows whether it is running; clicking it, or **Conectar IA** on the *Saída* tab, opens the *Conectar uma IA* (connect an AI) panel, which has everything below ready to copy.

![The Connect an AI panel (Conectar uma IA) with the server address and the assistant's recent actions](images/ai-connect.png)

- Keep Trazo open while the assistant works. Only one Trazo window serves MCP at a time.
- Each Trazo window serves its own project: the first on 7799, the next ones on 7800, 7801 and so on. An assistant can connect to several windows to work on more than one project.
- Set the `TRAZO_MCP_PORT` environment variable to change the first port.
- Every change runs on a copy of the project and is applied only if it succeeds. A failing tool explains why, so the assistant can correct itself.

## Connecting a client

| Client | How to connect |
| --- | --- |
| **Claude Desktop** | Click **Configurar Claude Desktop** in *Conectar uma IA*. Trazo is added to `claude_desktop_config.json`, keeping your other settings and a `.bak` copy. Restart Claude Desktop. |
| **Claude Code** | `claude mcp add --transport http trazo http://127.0.0.1:7799/mcp` |
| **ChatGPT, Claude on the web** | These run in the cloud and need a public HTTPS address; see [Cloud assistants](#cloud-assistants). |
| **Any stdio client** | Run `trazo --mcp-stdio` (see below). |

### Claude Desktop by hand

```json
{
  "mcpServers": {
    "trazo": {
      "command": "C:\\path\\to\\trazo.exe",
      "args": ["--mcp-stdio"]
    }
  }
}
```

In stdio mode Trazo has no window of its own. It relays to the window's server, and opens the window by itself on the first tool call.

### Cloud assistants

**Abrir túnel** (open tunnel) in *Conectar uma IA* starts a free Cloudflare quick tunnel with `cloudflared`, which the same panel can install with winget. Copy the connector address it shows: `https://….trycloudflare.com/mcp/<token>`. The secret token in the path is created anew each time the tunnel opens.

Create a connector with that address and no authentication; in ChatGPT this is done in developer mode. The tunnel closes when you close it or quit Trazo.

## Tools

Trazo's tool catalogue is defined in `src/mcp/protocol.rs`. Tool names and messages currently use Portuguese, like the application interface.

| Group | Tools |
| --- | --- |
| **Reading** | `obter_planta` (the plan: ids, coordinates, sizes, areas, setbacks, wall thickness/material/heights, opening codes/typologies, finishes, structural & documentation summary, groups, constraints, selection and revision), `imagem_da_planta` (a PNG preview), `mudancas_desde` (what changed since a revision) |
| **Lot and walls** | `definir_terreno` (size, origin and building setbacks `recuo_frente`/`recuo_fundos`/`recuo_lateral`), `criar_parede`, `editar_parede` (length, and the wall's own height: `altura_m`, `altura_fim_m` for a sloped top, `altura_padrao`), `definir_alvenaria` (brick or block, joint, plaster, ceiling height) |
| **Rooms** | `criar_comodo` (rectangle or any polygon), `editar_comodo` (rename, resize, finish presets and per-room floor/wall/ceiling/baseboard/waterproofing specifications) |
| **Openings** | `inserir_abertura` (door, window, saloon door, open span or gate), `editar_abertura` (width, position, height, sill, door/window typology `tipo_porta`/`tipo_janela`, side and hinge) |
| **Electrical (NBR 5410 & NBR 14565)** | `inserir_ponto_eletrico` (outlets, switches, lights, panel, data RJ45 `ponto_dados`, voice `ponto_voz`, Wi-Fi AP `ponto_wifi`, 19" telecom rack `rack_telecom`), `editar_ponto_eletrico` (circuit, power, height, lumens), `projeto_eletrico` (generate the minimum points, distribute circuits, set the voltage, lay conduits with `gerar_eletrodutos`, join two points with `ligar_pontos`, move a run to the floor with `definir_trecho`, delete one with `remover_eletroduto`, choose the supply with `definir_alimentacao`, utility profile with `definir_concessionaria`, collective demand with `demanda_coletiva`, shopping list with `lista_materiais`, Lumen Method room lighting with `luminotecnico`/`configurar_iluminacao`, photovoltaic pre-sizing with `fotovoltaico`/`configurar_fotovoltaico`, multi-board short-circuit & selectivity with `seletividade`/`configurar_curto_circuito`, and earthing layout & simplified NBR 5419-2 SPDA risk with `aterramento_spda`/`configurar_aterramento`), `cabeamento_estruturado` (ABNT NBR 14565 structured cabling: `resumo`, `gerar_pontos`, `gerar_rede_3d` over `CableTray` + `Cable` runs, `configurar`, `configurar_ponto`, `exportar_csv`, `exportar_diagrama` with 90 m permanent link / 100 m channel checks, 19" rack U & patch-panel sizing, tray/conduit fill and shopping list), `quadro_de_cargas` (forecast, circuits with phases, voltage drop, wire and breaker, demand, service entrance, room illuminance in lux, the wires of each conduit, warnings), `eletrica_avancada` (T-40: edited boards with descriptions, breakers, curves, pinned phases, Table 59 reserves, DIN modules, DPS and shared DRs; power trays with the circuits their 3D routes carry, the Table 42 grouping factor and fill; 3D circuit routes; feeders, equipment supply and control connections) |
| **Water, sewage and rain** | `instalacoes_hidraulicas` (the plumbing points of every fixture: cold water, hot water, drain with its DN and gas, with position and height; the count of each kind; the fixture schedule with weights and UHC; the cold-water design; the hot water; the sewage `esgoto` (floor traps, grease trap, inspection boxes with depths, vents, branches and main with DN and fall); the rainwater `aguas_pluviais` (each gutter's flow, size and downpipes, the cistern, water onto the neighbour or into a pool); the septic system `fossa_septica`; the notes), `projeto_hidraulico` (residents, consumption, reserve, tank position and height, heating and heater position, the sewer connection `saida_esgoto_x`/`saida_esgoto_y`, the wells and springs `pocos`, the city's yearly rain `chuva_anual_mm`; `configurar_fossa` also takes the anaerobic filter `filtro`, `filtro_x`/`filtro_y`; `configurar_fossa` / `remover_fossa`: septic tank NBR 7229 and soakaway NBR 13969 where there is no sewer, with the norm's distances), `rede_hidraulica` (T-39: the connected 3D network by system, its open ends, mid-pipe joints, cross-connections, sewage reductions and falls, the derived elbows, tees and reducers, each pump's flow, head, power and motor, the reservoirs against the reserve; `inserir_equipamento` / `editar_equipamento` / `remover_equipamento` for valves, the meter, pumps, reservoirs and boxes; `conexoes`; `gerar_tubos`), `exportar_planta` → `hidrossanitario_pdf` (the plumbing sheets) |
| **Structure (pre-sizing)** | `projeto_estrutural` (lay out the structure with `gerar_estrutura`, place columns/footings, add/edit/remove water-tank or equipment point loads with `inserir_carga`/`editar_carga`/`remover_carga`, join columns or support secondary beams, edit beams/slabs, configure materials/masonry weight/per-room loads and 2D frame joint/base fixity `portico_nos_rigidos`/`portico_bases_engastadas`, toggle plan/paper overlays with `configurar_sobreposicao`, run What-if scenarios with `simular_whatif`, resize footings, generate/edit balance beams and wall ground beams/strip footings, define SPT `definir_sondagem`/`remover_sondagem` and `simular_fundacoes`, a presumed soil profile without a survey `definir_solo_provavel`/`remover_solo_provavel` (only ever safer, flags collapsible soil), in-ground pools `configurar_piscina`, timber roofs `definir_telhado` (`estilo`: `meia_agua`/`duas_aguas`/`quatro_aguas`, `beiral_m`, `tesouras`) / `ajustar_paredes_telhado` / `remover_telhado`, timber posts `inserir_mourao` with species/class and treatment, NBR 6123 wind `configurar_vento`, and select a discipline), `pre_dimensionamento` (slabs with rectangular panels, Czerny/Marcus moments and deflection, continuous beams with Branson B12 cracked-section `Mr`/Stage I-II/`I_eq/Ic`, 2D plane frames `porticos_2d` coupling beams and columns with column moments, reactions and lateral drift, explicit solver failures in `falhas_porticos_2d` with frame label and reason, columns with slenderness, footings, wall foundations, lintels/sills and infill/load-bearing masonry panels, balance beams, roofs with wall plates/Howe trusses/hip rafters/overhangs/uplift, timber posts with compression/buckling/wind interaction and durability, NBR 6123 wind checks, soil survey, presumed soil `solo_provavel`, in-ground pools `piscinas` (wall under water and earth pressure, floor, flotation, nearby foundations, boundary, durability and safety care), comparative foundation study, preliminary reinforcement with NBR 6118 anchorage/laps, bar schedule and CA-50 summary by diameter with 12 m bars and +10% waste, safety lights and warnings) |
| **Quantities & construction planning** | `quantitativos` (consolidated takeoff for active floor or `todos_pavimentos: true` with optional `perda_blocos_pct`: masonry blocks/half-blocks, bond-beam & lintel U-blocks with waste, laying mortar, plaster, grout fill, lintels/sills with opening codes `P1`/`J1`, per-room finishes +10% waste/waterproofing/specs, per-floor summary, roof timber/tiles and preliminary steel mass), `planejamento_obra` (Section H construction planning: editable materials catalogue `catalogo_materiais`/`editar_material`/`restaurar_material` #135, stage shopping list `lista_compras` #136, cost estimate & SINAPI import `orcamento`/`editar_preco`/`configurar_orcamento`/`importar_sinapi` #87, CPM schedule & physical-financial S-curve `cronograma`/`configurar_cronograma` #137, NR-18 safety checklists & permits `seguranca_licencas`/`marcar_checklist` #138, one-click 5-sheet A3 bundle `pacote_obra`, and site progress diary `diario_obra`/`registrar_avanco`/`remover_registro` #139), `ergonomia` (NBR 9050 & residential collision, door-swing, clearance and narrow-passage checks) |
| **Comfort & performance (M8)** | `estudo_solar` (sun path and lot shadows for any date/hour from site latitude and north arrow/true north, solstice 21 Jun & 21 Dec at 09:00/15:00 summary, lot shaded area/% and facade direct-sun hours, toggle shadows on plan/sheet #130), `desempenho_termico` (NBR 15575-4/5 simplified thermal transmittance `U`, thermal capacity `C_T`, delay `φ` and solar factor `FS_o` of exterior walls and roofs from their layers by NBR 15220 bioclimatic zone ZB 1–8, configure absorptance/ceiling/foil/insulation, CSV export #131), `iluminacao_ventilacao` (per-room natural lighting and effective ventilation ratios against floor area, cross-ventilation check, feeding `#73` code checks, toggle ratio badges on plan/sheet, CSV export #132), `desempenho_acustico` (NBR 15575-3/4 preliminary airborne `D_2m,nT,w` / `D_nT,w` for walls & composite facades by Noise Class I/II/III and glazing, plus airborne `D_nT,w` & impact `L'_nT,w` for floors/slabs with floating screed and ceiling, CSV export #133), `estimativa_energia` (bottom-up 12-month residential energy breakdown — appliances, lighting, electric/gas/solar water heating, seasonal HVAC — with #126 PV offset, ANEEL credit banking, BRL bill savings, EUI and avoided CO₂, CSV export #134) |
| **Documentation & circulation** | `camadas` (CAD layers: list, create, edit, delete, assign), `anotacoes` (texts, notes, leader callouts, north/level/slope/entry symbols), `georreferenciamento` (SIRGAS 2000 / UTM sites, grid rotation, true north from meridian convergence, survey point check, plan ↔ UTM ↔ latitude/longitude, spot coordinates), `massa` (mass studies with mass floors, floor area ratio, site coverage, walls/floor/roof by face and update to face), `relevo_terreno` (toposolid from typed, CSV or 3D DXF survey points, contours, levels, profiles, ground in sections), `limite_propriedade` (property lines by corners or by bearings and distances, closure error, azimuth/bearing table, area and perimeter), `componente_adaptativo` (adaptive components on placed points: façade panel, planar truss, brise, curved pergola beam; DAG of nodes, Horn frame, Newell normal, schedule, OBJ), `familias` (parametric `.trazof` families: CC0 catalogue, formulas, types, reference planes, voids, nested families, connectors, wall-hosted windows and doors, face hosting, schedule, OBJ, favourites), `escada_avancada` (winders simple or balanced, spirals, sketch stairs, multistorey flights, construction modes and sizing, slab opening, curved and layered ramps, tread-by-tread NBR 9050/9077 check), `shaft` (vertical shafts cut through every storey's slabs, floors, ceilings, roofs and falls, ABNT cross), `separador_ambientes` (room separation lines, room bounding, frozen rooms), `forma_piso` (shape editing with spot elevations, break lines, variable layer and spot slopes), `acabamentos_automaticos` (finishes from room names, generated floors and ceilings), `cobertura_livre` (free-form roofs by straight skeleton: per-edge pitch or gable, courtyards, extruded profiles, roof plan, NBR 7190 framing), `caimentos` (slab falls to drains with ridges, valleys, drain depths, mortar volume and reported problems), `fachada_cortina` (procedural curtain walls: grid rules, mullions, glass/opaque/door panels, merged panels, corner mullions, takeoff and front elevation), `forma_parede` (arc walls, slanted walls, edited elevation profiles with cut-outs, ends that refuse to join, and the core/finish corner of layered walls), `edicao_avancada` (pin and unpin, match properties, take a member out of a group, repeating details along a line, and the two-letter shortcuts), `publicar` (print sets with formats, colour mode and token file names; one call writes the work's package — PDF/A-2b, DXF, XLSX quantities and memorial — atomically; XML presets; export of a plan region), `hachuras` (`.pat` import/export, Pattern Maker from drawn lines, two-layer room hatches and RAL/CSS/custom colours), `colar_elementos` (copy and paste in the same place, offset, on chosen floors or plan views' floors, re-hosting lone doors and windows), `tabelas` (configurable schedules with formulas, the 14 filter operators, multi-key sorting, groups with subtotals and totals, on the sheet, exported to `.xlsx`/`.ods`/`.odt`/CSV, and `.odt` templates filled with `{{keys}}`), `parametros` (custom parameters by GUID per element or type, `.trazoparams` dictionaries and Revit shared parameter files, values in CSV, and the project information written into every title block), `classificacao_bim` (BIM classification under ABNT NBR 15965 all 13 tables `0M..5I`, Uniclass 2015, OmniClass, UniFormat, MasterFormat, COBie 2.4 and user-imported CSV/TSV/XLSX SINAPI/TCPO/custom tables: `verificar`, `listar_sistemas`, `buscar_codigos`, `definir_sistema`, `classificar`, `remover`, human-reviewed proposals `propor`/`sugerir`/`revisar_proposta`, `importar_tabela`, `cruzamento_orcamento`, `exportar_csv`, `exportar_cobie`), `fases` (reform phases: existing, demolish (`DW`) and new work per element, phase filters, demolition vs new-work quantities, the reform sheets, and design options to compare and accept), `graficos_vista` (pens by scale, object styles, line patterns with text, the plan's view range and linework; plan views with `VV` per category and element, view filters with 14 operators and view templates that propagate to every linked view and sheet; reflected ceiling plans, duplicate and dependent cropped views, the background grid and trace & reference of another floor), `exportar_planta` → `forro_svg`/`forro_pdf` (reflected ceiling plan), `cotas` (associative internal room dimensions, automatic opening dimension chains `gerar_aberturas`/`gerar_completas`, wall-aligned and external dimensions; listening dimensions: `ligadas`, `definir_valor` moves the measured wall or opening, `travar` locks a value, `igualar`/`desigualar` make an EQ chain in equal parts), `circulacao` (stairs with Blondel check, NBR 9050 ramps, landings, railings, level changes), `vistas_tecnicas` (sections, facade elevations, detail callouts and SVG/PDF export), `prancha` (ABNT sheet size, orientation, scale, title block and sheet-set release) |
| **Fixtures and drawing** | `inserir_objeto` and `editar_objeto` (position, 90° or free `angulo_graus`, size, optionally against the nearest wall), `desenhar` (lines, polylines, rectangles, arcs, circles, splines) |
| **CAD editing** | `selecionar` (shows the person which elements the assistant means), `mover_elemento`, `transformar` (move, rotate, mirror or copy several elements), `alinhar`, `distribuir`, `agrupar`, `desagrupar`, `repetir` (grid or polar), `editar_geometria` (trim, extend, offset, divide), `unir`, `restringir`, `remover_restricao`, `excluir_elemento` |
| **Project review and safeguards** | `revisar_projeto` (the project reviewed in clear language: the headline, what must not be built as it is, what is at the limit, contested hypotheses and proposals waiting for the person, unanswered site questions, where to get help), `exportar_planta` → `caderno_familia_pdf` (the project booklet), `guia_de_obra` (the checked house as ordered building instructions: site and setting out, foundation, columns and beams, walls, slab, roof, electrical, each with materials, the before-the-pour checklist and where a professional should look); `projeto_estrutural` → `riscos_terreno` and `etapas` |
| **3D runs, coordination and generative design** | `trechos` (T-36: the unified 3D run for pipes, ducts, conduits, cable trays, conductors, SPDA and data cables, beams sloped up to 75° and strip footings glued to their walls; vertical MEP risers; creation by category or by IFC class `classe_ifc`/`tipo_predefinido_ifc`), `detectar_colisoes` (3D clashes between structure, plumbing, electrical and architecture: hard collisions and minimum-clearance violations with exact 3D coordinates), `design_generativo` (ranked floor-plan and structural-grid options from the lot, setbacks, adjacencies, daylight and maximum spans, scored by Trazo's own checks; `aplicar_opcao` applies one) |
| **Batch** | `executar_lote`: up to 200 tool calls in one request, all or nothing, as a single undo step |
| **History and view** | `desfazer`, `refazer`, `centralizar_planta` |
| **Synced views, floors & dependencies** | `abas` (list projects and linked tabs, switch, open linked discipline views `nova_visao`, configure view, split side-by-side, close, duplicate), `pavimentos` (list, add or switch floors), `dependencias` (cross-discipline dependency graph, last auto-sync report and manual-review items) |
| **Files & exports** | `novo_projeto`, `abrir_projeto`, `salvar_projeto`, `exportar_planta` (`pdf`, `pdf_abas`, `png`, `dxf`, `svg`, `prancha_pdf`/`prancha_pdf_abas`/`prancha_svg`, `memorial_pdf`, `unifilar_svg`/`unifilar_pdf`, `esforcos_svg`/`esforcos_pdf`, `porticos_svg`/`porticos_pdf`, `grelha_svg`/`grelha_pdf`, `armaduras_svg`/`armaduras_pdf`, `quantitativos_csv`/`quantitativos_svg`/`quantitativos_pdf` with optional `todos_pavimentos`, `conjunto_obra_pdf` (the one-click A3 construction set), `primeira_fiada_svg`, `paginacao_pdf` (first course and wall elevations with block paging), `locacao_svg`/`locacao_pdf` (setting-out plan), `cobertura_svg`/`cobertura_pdf` (roof plan), `hidrossanitario_pdf` (the plumbing sheets: points, water, sewage and septic, rainwater, isometric and riser diagram), `isometrico_svg` (the isometric and riser diagram), `tabela_aco_csv`, `csv`), `importar_dxf`, `ifc` (`exportar` in `ifc4`/`ifc4x3`/`ifc2x3` with explicit omission report, `importar` real-geometry IFC2x3/IFC4/IFC4.3 preserving external Eberick/TQS/Revit Psets and classifications, and strictly anonymous `survey` diagnostics without leaking names, coordinates or GlobalIds) |

Tools that only read are marked read-only. Tools that mix reads and edits are marked as mutations. `executar_lote` cannot contain file/history tools, `biblioteca`, `blocos`, `referencias`, `documentacao` or `modelos`, because these groups can also change files or the shared personal library. Project mark edits, `acabamentos` and `terreno` can participate in atomic batches.

### Review marks and project resources

| Tool | Coverage |
| --- | --- |
| `obter_marcacoes` | Read-only mark query, including hidden/resolved marks; filter by numeric id, exact colour, resolved state and floor, or use `todos_pavimentos`. Returns `referencia` (`M12`), colour, comment, geometry in metres with Y up, bounds, floor, explicit references and geometrically related elements. |
| `marcacoes` | `criar`, `editar`, `mover`, `excluir`, `resolver`, `reabrir`, `selecionar`, `configurar`, or `listar`. A rectangle uses two corners, a circle uses centre/radius point, an arrow uses its ends and freehand uses 2–2048 points. Comments allow 4000 characters. Mutations apply to the active floor; optional `pavimento_id` protects against editing another floor. |
| `biblioteca` | Search/list built-in, project and personal models; create/edit/delete custom models, insert with their real dimensions/rotation, or share to the personal library. Always pair `origem` with `id`. |
| `blocos` | List project/personal definitions and placed instances; define a block from selected ids, insert with attribute overrides, edit instance attributes, share or delete a definition. |
| `referencias` | Images/PDF/SVG underlays with import, geometry, opacity, visibility, locking and two-point calibration; external Trazo/DXF references with reload; compare against a file or tab, show/clear the visual overlay and export the comparison SVG. |
| `documentacao` | Read actual schedule tables/style settings; configure pens, font, units, dimension ticks, schedule visibility and waste; add revisions, update/remove/reorder sheets and export the CSV transmittal. Updating a released sheet invalidates its previous release review. |
| `modelos` | List built-in templates, examples and personal `.trazot` templates; apply with an unsaved-changes guard or save a new template without rebinding the current project file. |
| `acabamentos` | List/apply room hatches, spacing, angle and colour; list/apply/clear wall assembly presets or define explicit layers with roles, thicknesses and colours. |
| `terreno` | Read polygon boundaries/lots, define a polygonal site, subdivide by a line, rename/remove lots. Rectangular sites and setbacks remain available through `definir_terreno`. |

The existing `pavimentos` tool also edits/removes floor metadata and controls the floor-below reference. `circulacao` and `vistas_tecnicas` accept `acao: "editar"` to update placed elements without deleting/recreating their ids. All tools are listed by `tools/list` with their arguments.

Example mark creation:

```json
{
  "acao": "criar",
  "tipo": "retangulo",
  "cor": "vermelho",
  "comentario": "Rever a disposição dos armários",
  "pontos": [{"x": 1, "y": 2}, {"x": 4, "y": 5}]
}
```

`obter_planta` includes the active floor's marks, `marcacao_selecionada` and a resource summary. `mudancas_desde` includes `marcacoes_adicionadas`, `marcacoes_removidas` and `marcacoes_alteradas`. `imagem_da_planta` includes visible marks by default; use `incluir_marcacoes: false` for a clean preview. File exports follow the saved mark export setting instead.

Project changes use undo/recovery and linked views. Personal-library and file writes are persistent external operations and do not belong to project undo. Comments are project data; creating a mark does not execute its text or authorize an assistant to change the referenced elements.

`pre_dimensionamento` now includes `alvenaria.paineis[].vento_fora_plano` with wind demand/capacity, proposed intermediate/crown ties and `jambas_aberturas[]` (grouted vertical concrete jambs beside openings in tall walls), and `fundacao_paredes[]` with signed reactions to columns and receiving ground beams. `projeto_estrutural` with `configurar_vento` also returns the tall masonry-panel effects under `paineis_alvenaria`. A missing support path is exposed as `apoios_insuficientes` and a red verdict.

`projeto_estrutural` with `definir_telhado` accepts `contraventamento_kn` as the verified design resistance of the full lateral path (or `null` to remove it). `configurar_vento` and `pre_dimensionamento` return `vento.pilares[]` (including footing wind eccentricity/pressure `sapata_excentricidade_m`, `sapata_pressao_max_kpa`, `sapata_vento_uso`), `vento.telhados[]` (with NBR 8800 anchor bolts `chumbador_mm`, `chumbadores_qtd`, `chumbador_interacao`, `chumbadores_sugeridos`), `vento.contraventamento` (with CA-50 X-bracing tie rod `tirante_mm`, `tirante_as_cm2`, `tirante_sugerido`) and `vento.estabilidade_global` with four directional checks including NBR 6122 soil sliding (`atrito_mu`, `resistencia_deslizamento_kn`, `deslizamento_fs`). Roof bearing alone never counts as top lateral restraint.

`pre_dimensionamento` also returns `cargas_e_combinacoes` (`nbr_6120` with `G1`/`G2`/`Q` totals, per-room Table 10 live loads and occupancy `ψ0/ψ1/ψ2`; `vento_edificacao_nbr_6123` with four orthogonal directions, Table 4 `Cpe`/`Ca`, storey-by-storey forces and `ELU-EQU` overturning; `combinacoes_nbr_8681` with all 17 ELU/ELS combinations and resultants), `sobreposicao_planta` (active on-plan/paper simulation overlays), `grelha_lajes_vigas` (coupled 3-DOF slab + beam grillage analysis including L-shaped/irregular slabs, `mx/my/mxy`, deflections, beam torsion and equilibrium residual), `escadas_e_balancos` (concrete stairs, balconies and cantilever slabs/beams with NBR 6118 `γ_n`, `L/125` deflection, top negative steel and `1.5·L_bal` back-span checks; add/remove explicit cantilevers via `projeto_estrutural` → `definir_balanco`/`remover_balanco`), and enriches every `porticos_2d[]` entry with `vento_caracteristico_kn`, `casos_de_carga`, `combinacoes`, `envoltoria_elu` (including `arrancamento_pilar`) and `envoltoria_els`. Use `projeto_estrutural` → `configurar_sobreposicao` to toggle utilisation colours, beam diagrams, deformed shape and load path on screen and exported sheets, and `projeto_estrutural` → `simular_whatif` to test span/section/load/material variations with safe-range bands (optionally setting `aplicar: true`). Setting `ocupacao` via `projeto_estrutural` → `configurar` updates both the base live load and the NBR 8681 combination factors.

## Working together in real time

You and the assistant can edit the same plan at the same time without overwriting each other.

- **Live highlight.** Every element the assistant adds or changes flashes with a purple outline, and a badge names the tool at work. With *Acompanhar a IA* (follow the AI) on, the view slides to edits that happen off screen, keeping your zoom. *Conectar uma IA* lists the assistant's recent actions.
- **Revisions.** Every change to the plan gets a revision number: yours or the assistant's, including undo and redo. `obter_planta` returns the current `revisao`. `mudancas_desde` tells the assistant what changed after the revision it knows: who did it (`usuario` or `ia`, with the tool) and which element ids were added, removed or altered.
- **Notifications.** The open plan is the MCP resource `trazo://planta` (`resources/read`). A client that subscribes and opens the event stream (`GET /mcp` with `Accept: text/event-stream`, also relayed by `--mcp-stdio`) receives `notifications/resources/updated` the moment the plan changes. *Conectar uma IA* shows how many assistants are following the plan live.

## Conventions

- Coordinates are in metres with **Y pointing up**, as in the status bar.
- The assistant reads and writes files only inside `Documents\Trazo`. A relative path is taken from that folder, and an absolute path must lead into it. A path with `..`, or one that leaves the folder through a link, is refused. Files saved or exported without a path go there too. To use a file from elsewhere, copy it into that folder or open it from the window.
- `prancha` supports `listar_conjunto`, `adicionar_ao_conjunto`, `definir_situacao` and `exportar_conjunto`. To set `situacao: "liberado_obra"` while there are red checks, provide `id`, `revisor`, `registro_revisor` (numbered CREA/CAU) and `data_revisao`. A changed red result or sheet revision invalidates that release in exports.
- Opening or creating a project refuses to drop unsaved changes unless the assistant explicitly asks to discard them.

## Security

For ease of use, the local server has no authentication. It only listens on this computer (`127.0.0.1`). To let an assistant analyse without changing anything, choose the read-only access mode in *Conectar uma IA*.

While a tunnel is open, anyone who knows its full address, including the secret token, can read and edit the open plan and save or export files inside `Documents\Trazo`. Close the tunnel when you are done. See [SECURITY.md](../SECURITY.md) for how to report a vulnerability.

## Troubleshooting

| Problem | Fix |
| --- | --- |
| The **IA** switch is off | Another program is using this window's port (7799 for the first window, 7800 for the second…). Close it, or start Trazo with a different `TRAZO_MCP_PORT`. |
| Claude Desktop does not list Trazo | Restart Claude Desktop after configuring it, and check that the path in `claude_desktop_config.json` points to the current `trazo.exe`. |
| `cargo build` fails with "access denied" on Windows | Claude Desktop is running `trazo.exe --mcp-stdio`, and Windows locks the running executable. Close Claude Desktop, then rebuild. |
| The cloud assistant cannot connect | Check that the tunnel is still open and that you copied the full address, including `/mcp/<token>`. |
