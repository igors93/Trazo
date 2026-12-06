# Engineering methods

This guide documents every engineering calculation in Trazo: the formula, the standard it follows, the assumptions and the limits, and the test that checks it. It is the reference behind the [safety contract](../ROADMAP.md#engineering-in-trazo-the-safety-contract): if a result cannot be traced to a section here, it should not be shown as engineering.

> **Preliminary engineering.** Results support option studies and technical review. They do not replace detailed design, site verification, or the professional responsibility and approvals required in the project's jurisdiction.

> **How to read these results.** Trazo serves both design professionals and other project participants (see the [project principles](mission.md)). Each method declares its assumptions and limits, refuses to extrapolate beyond them, and presents a concise finding with the technical calculation available for review.

> **Hypotheses are inputs to contest, not to trust.** With MCP at the centre of Trazo, an AI assistant may set the inputs of these methods. The methods are only as safe as their hypotheses: a soil pressure, concrete strength or live load chosen without evidence could turn a red result green. So every hypothesis records who set it and on what evidence (#168, `src/domain/protection/hypotheses.rs`); a value more favourable than the one Trazo can stand behind (soil 100 kPa without a survey, fck 20 MPa, usual finish and masonry weights, V0 45 m/s while the city is unknown) is contested without evidence, and values below NBR 6120 live loads, the city's wind or the survey's soil pressure are contested whatever the evidence (#169). Contested hypotheses are red, and every green structural check turns yellow. An assistant's favourable change waits for the person to confirm it with evidence (#171). This is rule 10 of the [safety contract](../ROADMAP.md#engineering-in-trazo-the-safety-contract).

> **Normative edition notice (2026).** The structural methods already present in Trazo were implemented and traced against ABNT NBR 6118:2023. The [ABNT catalogue](https://abntcatalogo.com.br/) now lists NBR 6118:2026. The new edition has not yet received a clause-by-clause audit in Trazo, so no output claims compliance with the 2026 edition; every structural result remains explicitly preliminary until that audit and professional review are complete.

- [Conventions](#conventions)
- [Loads and combinations](#loads-combinations-and-building-wind-105)
- [Slabs](#slabs)
- [Concentrated loads](#concentrated-loads)
- [Beams](#beams)
- [Preliminary reinforcement](#preliminary-reinforcement)
- [Columns](#columns)
- [Load path across floors](#load-path-across-floors)
- [Footings](#footings)
- [Electrical installation](#electrical-installation)
- [Construction quantities](#construction-quantities)
- [Applicability limits](#applicability-limits)
- [Validation suite](#validation-suite)
- [Known limitations](#known-limitations)

## Conventions

| Item | Convention |
| --- | --- |
| Units | Metres, kilonewtons (kN), kN·m, kN/m², kPa (= kN/m²), MPa for material strengths, volt-amperes (VA) |
| Moments | Sagging positive: hogging (support) moments are negative |
| Loads | Characteristic values unless stated; ultimate design uses γf = 1.4 (NBR 8681 normal combination, simplified) |
| Quasi-permanent load | g + ψ2·q with ψ2 = 0.3 (dwellings, NBR 6118:2023, table 11.2) |
| Code | `src/domain/structure/`, `src/domain/loads/`, `src/domain/frame2d/`, `src/domain/reinforcement/`, `src/domain/roof/`, `src/domain/soil/`, `src/domain/foundations/`, `src/domain/electrical/`, `src/domain/distribution/`, `src/domain/conduits.rs`, `src/domain/verdict/` |

## Loads, combinations and building wind (#105)

`src/domain/loads/` separates characteristic actions into fundamental load cases (`G1`, `G2`, `Q`, `W+`, `W−`), computes wind on the entire rectangular building across four orthogonal directions (`+X`, `−X`, `+Y`, `−Y`), and combines them into the full ABNT NBR 8681:2003 / NBR 6118:2023 §11.8 ultimate (ELU) and serviceability (ELS) suites.

### Fundamental load cases (ABNT NBR 6120:2019)

| Load case | Contents | Typical values | Source |
| --- | --- | --- | --- |
| `G1` — Structural self-weight | Reinforced concrete slabs (`25·h` solid; `25·h·0.55` lattice), beams (`25·b·h`), columns (`25·b·h·H`) | Concrete `25 kN/m³`, steel `78.5 kN/m³` | NBR 6120:2019, Table 1 |
| `G2` — Non-structural permanent | Floor finishes and screed (`1.0 kN/m²` default), plastered masonry walls (`t·H·γ`, `13 kN/m³` default), roof dead weight, fixed concentrated loads (water tanks / equipment) | Editable in *Estrutura* | NBR 6120:2019, Table 1 |
| `Q` — Occupancy & roof live loads | Base occupancy (`1.5` residential, `2.0` office, `3.0` garage, `4.0` retail kN/m²) or per-room NBR 6120 minimums (corridors/service `2.0`, stairs/balconies `2.5`, garages `3.0`); non-accessible roof `0.25 kN/m²` | No multi-storey reduction for `≤ 3` storeys (NBR 6120:2019 §6.3 reduces only from 4 storeys) | NBR 6120:2019, Table 10 & §6.3 |
| `W+` / `W−` — Wind on the building | Storey-by-storey horizontal drag forces in `+X`, `−X`, `+Y`, `−Y` and wall facade pressure/suction | `V0 = 45 m/s` while the city is unknown (the city's map value once set), cat. III, `S1 = S3 = 1.0` default | NBR 6123, Tables 1–4 |

### Wind on the whole building (ABNT NBR 6123)

For any building with walls, roofs or structural columns (`src/domain/loads/nbr6123.rs`):

- **Characteristic wind speed and dynamic pressure:** `Vk(z) = V0 · S1 · S2(z) · S3` and `q(z) = 0.613 · Vk(z)² / 1000` (kPa), with `S2(z) = b · Fr · (max(z, 5 m)/10)^p` (Tables 1–2, categories I–V, classes A `≤ 20 m`, B `20–50 m`, C `> 50 m`) and statistical factor `S3` presets (Table 3, Groups 1–5: `1.10, 1.00, 0.95, 0.88, 0.83`).
- **External and internal wall pressure coefficients (Table 4 & §6.2.5):** from the plan bounding rectangle (`a ≥ b`) and total building height `H`, Trazo computes `h/b` (`≤ 1/2`, `1/2..3/2`, `3/2..6`) and `a/b` (`1..3/2`, linear interpolation in `3/2..2` per Table 4 Note 1, `2..4`) for wind on the long face (`α = 0°`) and short face (`α = 90°`), yielding `Cpe,barlavento`, `Cpe,sotavento`, side-wall suction `Cpe,lateral`, and net drag `Ca = Cpe,barlavento − Cpe,sotavento`. Closed buildings use `Cpi = +0.2 / −0.3`; open-sided buildings use `+0.8 / −0.6`. Geometries outside `h/b ≤ 6` or `a/b ≤ 4` raise a yellow review check.
- **Storey-by-storey forces and global overturning (`ELU-EQU`):** each storey band `k` (real floor heights when multiple floors exist, else `floors` copies of `wall_height`) receives `F_w,k = Ca · q(z_top,k) · l1 · h_k`, summed into base shear `V_w = Σ F_w,k` and base overturning moment `M_w = Σ F_w,k · z_mid,k`. Rigid-body overturning is screened in `±X` and `±Y` against `M_estab = 0.90 · G_total · l2 / 2` vs `1.40 · M_w` (`ELU-EQU`).
- **Distribution to 2D portal frames:** the ground-floor diaphragm shear (`V_w − 0.5 · F_w,1`) is divided across parallel column-supported frames along each axis so building wind shear is conserved and enters the `W+` / `W−` frame load cases directly.

### Ultimate (ELU) and serviceability (ELS) combinations (ABNT NBR 8681:2003 / NBR 6118:2023 §11.8)

Partial factors for grouped building actions: `γg = 1.40` (unfavorable), `γg = 1.00` (favorable in strength ELU), `γg,equ = 0.90` (favorable in rigid-body `ELU-EQU`), `γq = 1.40`, `γw = 1.40` (NBR 8681 Tables 1–2 / NBR 6118 Table 11.1). Combination factors from NBR 8681 Table 6 / NBR 6118 Table 11.2:

| Action | `ψ0` | `ψ1` | `ψ2` |
| --- | --- | --- | --- |
| Live load — Residential (`OccupancyClass::Residential`) | `0.50` | `0.40` | `0.30` |
| Live load — Office / Retail (`Office`, `Retail`) | `0.70` | `0.60` | `0.40` |
| Live load — Garage (`Garage`) | `0.80` | `0.70` | `0.60` |
| Wind (`W` — general structures) | `0.60` | `0.30` | `0.00` |

Active combination suite (`build_nbr8681_combinations`, 17 combinations):

- **ELU Normal:** `ELU-1` (`1.4·G + 1.4·Q`), `ELU-2/3` (`1.4·G + 1.4·Q ± 0.84·W`), `ELU-4/5` (`1.4·G ± 1.4·W + 1.4·ψ0,q·Q`), `ELU-6/7` (`1.0·G ± 1.4·W`, favorable gravity for reversal & column uplift).
- **ELU Equilibrium:** `ELU-EQU±` (`0.9·G ± 1.4·W`, rigid-body overturning and roof uplift).
- **ELS Quasi-Permanent:** `ELS-QP` (`1.0·G + ψ2,q·Q`, long-term deflection and creep; also drives continuous-beam Branson deflection).
- **ELS Frequent:** `ELS-F1` (`1.0·G + ψ1,q·Q`), `ELS-F2/F3` (`1.0·G + ψ2,q·Q ± 0.30·W`, lateral drift vs `H/850`).
- **ELS Rare:** `ELS-R1/R2` (`1.0·G + 1.0·Q ± 0.30·W`), `ELS-R3/R4` (`1.0·G + ψ1,q·Q ± 1.0·W`).

**Validation:** checked in CI by `nbr_8681_combinations_match_worked_hand_example_across_occupancies` (worked example for Residential, Office and Garage occupancies), `nbr_6123_building_wind_matches_published_table4_worked_example` (2-storey `12 × 6 m` building, `V0 = 40 m/s`, Cat. III, Table 4 `α = 0° / 90°` & `a/b` interpolation), `frame_nbr8681_superposition_matches_direct_factored_solve_and_feeds_outputs` (linear superposition vs direct factored `Frame2D` solve to `< 1e-9`), and `multi_storey_real_floors_raise_s2_with_height_and_narrow_frame_flags_wind_uplift`. **Limitations:** static equivalent wind only (no NBR 6123 §9 dynamic gust response, no torsional eccentricity or 3D diaphragm distribution, no seismic NBR 15421); applicability limits (#102: up to 3 storeys, 4 m storey height, 5 kN/m² live load) still refuse the structure outside their domain.

## Slabs

**Minimum thickness** (`SlabKind::minimum_thickness`), from the smaller span lx:

| Kind | Rule |
| --- | --- |
| Solid | h ≥ lx / 40, at least 8 cm (NBR 6118:2023, 13.2.4.1 for floor slabs) |
| Lattice | 12 cm up to 3.5 m, 16 cm up to 4.5 m, 20 cm up to 5.5 m, 25 cm up to 6.5 m, otherwise 30 cm (typical manufacturer tables) |

**Spans.** Rectangular rooms use their sides. Irregular and L-shaped rooms are split into rectangular panels (`decompose_slab_panels`), and the governing lx is the smallest panel span.

**Load to the beams.** The slab load (self weight, finishes and live load, times the room area) goes to the beams along its edges by the 45° yield-line method (`yield_line_shares`, NBR 6118:2023, 14.7.6.1):

- a rectangle sheds triangles to its short edges and trapezoids to its long ones;
- other shapes shed each point to the nearest supported edge;
- edges without a beam carry nothing, and their share goes to the supported ones.

**Two-way moments and deflection** (`slabs::analyse_panel`). A solid slab is analysed as the rectangular panels returned by `decompose_slab_panels`; this makes an L-shaped room an explicit set of rectangles instead of using its bounding box. Each panel has four simply supported edges (case 1), `λ = ly/lx` and:

- `Mx = q·lx²/mx` and `My = q·lx²/my`, calculated from both Czerny and Marcus coefficients, linearly interpolated between the tabulated ratios; the larger result governs each direction;
- for `λ > 2`, the panel is one-way: `Mx = q·lx²/8` and `My = 0` before minimum transverse steel;
- Czerny deflection `a0 = (g + 0.3q)·lx⁴/(w·Ecs·h³)`, multiplied by the same long-term factor `2.32` used for beams, must be at most `lx/250`;
- a concentrated load's local strip moment is conservatively added in both directions.

The table ordinates are checked in tests at `λ = 1.00` and `1.50` against the published case-1 examples from [IFRN's Czerny tables](https://docente.ifrn.edu.br/edilbertoborja/construcoes-em-concreto-armado/lajes-macicas/laje-macica) and the [UTFPR Marcus appendix](https://riut.utfpr.edu.br/jspui/bitstream/1/15782/1/lajesmacicasconcretoarmado.pdf). Lattice slabs are not homogeneous plates: Trazo keeps their equivalent preliminary mesh and explicitly leaves final joist, filler and deflection verification to the manufacturer.

## Concentrated loads

Water tanks and heavy equipment are stored as structural fixtures with a footprint and a positive characteristic load. The water-tank default is 10.81 kN: 9.81 kN for 1,000 L of water plus 1.0 kN for the tank and fittings. The 15 kN equipment default is only an editable placeholder and must be replaced with manufacturer data. The load is treated as permanent in the quasi-permanent service combination.

**Load path.** If the footprint intersects a beam axis, the full load becomes a point load at that position on the beam. Otherwise Trazo finds the containing slab and sends the load to the nearest supported edge beam(s); beams at practically the same distance (within 5 cm) share it equally. The beam stiffness analysis then passes the reactions to columns and footings. A load outside every slab and beam is red and contributes nothing until it is repositioned or given its own support.

**Local slab model.** For a load on a slab, the conservative additional one-metre-strip moment is `Mk,local = P·lx/(4·beff)`, with `beff = min(ly, max(0.50 m, smaller footprint side + 2h))`. That moment is added to the slab flexural reinforcement demand. For a solid slab, punching is checked around the loaded footprint at its face (`u0 = 2(w + d)`, or `πD` for circular water tanks) against `τRd2` and at the NBR 6118:2023 §19.5.2.1 `2d` rounded critical contour (`u1 = 2(w + d) + 4πd`, or `π(D + 4d)` for circular tanks) against `τRd1`. For a lattice/ribbed slab, Trazo does not know the joist and filler geometry, so it deliberately leaves punching unverified and asks for a beam, solid strip or manufacturer check.

**Limitations:** the nearest-edge split is a transparent preliminary load path, not plate finite-element analysis; load dispersion through pedestals, vibration/impact and dynamic equipment forces are not modelled. Equipment input must already include those effects when applicable.

## Beams

**Analysis** (`continuous_beam_with_point_loads`): each run of collinear beams through consecutive supports is a continuous beam on pinned supports, solved by the slope-deflection (stiffness) method:

- unknowns: the rotation at each support;
- element stiffness: 4EI/L and 2EI/L;
- fixed-end moments: −wL²/12 and +wL²/12 for uniform loads, and −Pab²/L² and +Pa²b/L² for point loads.

From the end moments come the shears, the reactions (passed to the columns, or as point loads to a supporting beam) and the largest span moment.

**Secondary beams.** Either end may be supported at a parameter `t` along another beam. The secondary beam is solved first; its end reaction becomes a point load at that exact `t` on the primary girder, whose analysis then carries it to its own supports. Cyclic supports, a beam supported on itself and coincident ends are refused instead of producing a result.

**Sizing rules:**

| Check | Rule | Source |
| --- | --- | --- |
| Height | h ≥ L/10 in end spans and single spans, L/12 in interior spans of continuous beams; at least 25 cm | Usual pre-sizing rule |
| Width | b ≥ 12 cm | NBR 6118:2023, 13.2.2 |
| Deflection | long-term deflection ≤ L/250 | NBR 6118:2023, 13.3, table 13.3 |

**Deflection** (`effective_beam_stiffness`, `span_deflection_with_point_loads`):

1. The continuous beam is solved directly under the quasi-permanent load `(g + 0.3q)` and quasi-permanent point loads (`continuous_beam_with_point_loads`), giving exact quasi-permanent support moments without scaling errors when point loads are present.
2. The equivalent inertia is Branson's formula, NBR 6118:2023, 17.3.2.1.1: I_eq = (Mr/Ma)³·Ic + [1 − (Mr/Ma)³]·I_II ≤ Ic, with:
   - the cracking moment Mr = α·fct·Ic / yt, where α = 1.5 for rectangles and fct = 0.3·fck^(2/3) MPa;
   - I_II, the cracked transformed inertia, with Es = 210 GPa and the tension steel pre-sized for 1.4·Mk (CA-50, fyd = 500/1.15 MPa, never below ρmin from table 17.3).
3. The modulus is Ecs = 0.85 · 5600 · √fck MPa. This is the secant modulus of NBR 6118:2003; for fck = 25 MPa and granite aggregate it is within 2 % of the αi·Eci of NBR 6118:2023, 8.2.8.
4. The curvature M/EI is integrated twice numerically (100 steps). The long-term value multiplies the immediate deflection by 1 + αf = 2.32 (αf = 1.32 for loading at about one month, no compression steel, 17.3.2.1.2).

**Assumptions:** the continuous-beam pre-sizing table uses pinned supports (no torsion); coupled beam–column frame action is computed in the dedicated 2D frame analysis module (`src/domain/frame2d/`, #94) below.

## 2D plane-frame analysis (#94)

Each continuous beam line and its supporting columns are assembled and solved together as a coupled 2D Euler–Bernoulli plane frame (`src/domain/frame2d/`):

| Feature | Formulation | Reference |
| --- | --- | --- |
| Element stiffness | 6×6 local Euler–Bernoulli frame element (`EA/L`, `12EI/L³`, `6EI/L²`, `4EI/L`, `2EI/L`) transformed by `K_g = Tᵀ K_l T` with 3 DOFs/node (`u, v, θ`) | Direct Stiffness Method |
| Column & beam stiffness | Real axial area `A = b·h` and in-plane inertia `I = b·h³/12` aligned with the frame axis, concrete secant modulus `Ecs = 0.85 · 5600 · √fck` | NBR 6118 |
| Gravity loads | Every span receives its characteristic distributed dead + live load and every retained concentrated load at its actual distance from the left support; this includes tanks/equipment, secondary-beam and roof reactions, and transfer columns | Same load path as the continuous-beam analysis |
| Rigid & pinned joints | Monolithic rigid beam–column joints (`EndRelease::Rigid`) or exact static condensation for internal hinges (`PinnedStart`, `PinnedEnd`, `PinnedBoth`); column bases fixed (`Fixed`) or pinned (`Pinned`), with automatic sway bracing (`RollerX`) when both joints and bases are pinned | Direct Stiffness Method |
| Loads & combinations (#105) | Each frame is solved independently for the four fundamental load cases (`G1` structural self-weight, `G2` non-structural permanent + fixed point loads, `Q` NBR 6120 live loads + variable point loads, `W+` full characteristic NBR 6123 diaphragm wind share) and superposed linearly across all 17 NBR 8681 ELU and ELS combinations (`ELU-1..7`, `ELU-EQU±`, `ELS-QP`, `ELS-F1..3`, `ELS-R1..4`) to build governing ELU beam/column envelopes, check column uplift/tension under `ELU-6/7`, and check `ELS-F` lateral drift against `H/850` | NBR 6120, NBR 6123, NBR 8681, NBR 6118 |
| Internal forces & deformed shape | Member axial `N`, shear `V(x)`, bending moment `M(x)` for both beams and columns, support reactions (`Rx, Ry, Mz`), exact Hermite cubic + fixed-fixed particular deflected shape, and global equilibrium check (`ΣFx, ΣFy, ΣM`) | Structural mechanics |
| Lateral drift | Service lateral sway `Δh` at beam level checked against `H / 850` | NBR 6118:2023, table 13.3 |
| Solver failure contract | Every eligible line that cannot be solved keeps its frame label and the original diagnostic. It is excluded only from numerical result tables, while an explicit red failure is emitted to warnings, safety verdicts, the UI, PDF memorial, A3 diagram and MCP `falhas_porticos_2d` | Fail-safe reporting contract |

Validated in CI by `cantilever_column_matches_exact_moment_and_tip_deflection`, `frame_reduces_to_continuous_beam_when_column_stiffness_vanishes`, `symmetric_fixed_base_portal_gravity_matches_slope_deflection`, `symmetric_fixed_base_portal_lateral_sway_matches_slope_deflection`, `pinned_end_releases_zero_end_moments_and_match_simply_supported_deflection`, `simply_supported_midspan_point_load_matches_exact_solution`, `project_frame_keeps_a_water_tank_load_on_its_beam`, `solver_and_project_report_expose_an_unstable_frame`, and `project_2d_frames_satisfy_global_equilibrium_and_render_valid_svg`. **Limitations:** linear-elastic 2D planar analysis per frame line (no 3D torsion, P–Δ second-order geometric nonlinearity, or cracked-section stiffness reduction inside the global frame matrix).

## Masonry lintels, sills and panels

`masonry_structure_report` derives these elements from the live architectural model, so moving a wall or opening changes them without a second stored copy. The method is a conservative pre-sizing interpretation of ABNT NBR 16868-1:2020 for small buildings; it does not replace the masonry designer's specification of unit/prism tests, grouting, bond beams and reinforcement details.

**Open sides and pool walls.** A wall whose full-height spans (open spans without a height, or openings reaching its top) take 90 % or more of its length is an open side: what is left are short stubs, not a panel, so it gets no panel, lintel or out-of-plane wind check (and it needs no masonry foundation in the global stability screening). Pool walls are concrete in the ground and are checked as pools.

**Lintels and sills.** Every opening that leaves masonry above it receives a lintel (`VA`); full-height open spans do not. A concrete beam that runs along the wall between two columns beyond both sides of the opening and reaches down to its top is the lintel (*viga-verga*), so no masonry lintel is added under it (`a_beam_reaching_down_to_a_gate_is_its_lintel`). Every window with a sill receives a sill band (`CV`). Both extend up to the preferred 30 cm into the wall on each side and fail the check below 20 cm. The simplified lintel method stops at a 3.0 m clear span.

- width = the raw masonry width;
- depth = whole masonry courses, rounded up from `max(10 cm, L/12)`;
- effective span `Lef = L0 + min(a1/2, h/2) + min(a2/2, h/2)` (NBR 16868-1);
- when `masonry above ≥ L0/2`, the triangular masonry arch carries peak load `0.5·L0·t·γm` (`q_avg = 0.25·L0·t·γm`) with triangular bending moment `q_avg·Lef²/6`; when `masonry above < L0/2`, the full rectangular masonry strip `clear_above·t·γm` acts with `/8`. Self-weight `25·b·h` and `qfloor` (`0` for infill, or `2.5 + finish + live` kN/m for load-bearing walls) act uniformly with `Lef²/8`;
- `Md = 1.4·Mk`, and `As = Md/(0.9·d·fyd)` with CA-50. Two equal bars are selected from 6.3, 8, 10, 12.5 and 16 mm; sills receive the crack-control minimum `2Ø6.3`.

**Wall panels.** A masonry name containing *estrutural* opts that wall into the load-bearing checks; all other names are treated as infill. Height slenderness is `hef/t`, limited here to 24 for unreinforced load-bearing walls and to the conservative interface limit 35 for infill. Transverse wall returns (at least 60° to the panel) and concrete columns divide the unbraced length; collinear wall joints do not count as lateral bracing. This remains a simplified geometric check and does not verify the return's own anchorage. Infill is limited to 4.5 m; load-bearing masonry uses `min(max(30t, 2.5 m), 4.5 m)`.

For walls more than 20 cm taller than the storey, Trazo also checks out-of-plane wind. It uses the configured NBR 6123 pressure with net coefficient 1.3 and a one-way, simply supported vertical masonry strip between horizontal ties. The preliminary characteristic flexural tensile strength normal to bed joints is the lowest NBR 16868-1 Table 3 value, 0.10 MPa, divided by `γm = 2.0` (Table 2), assuming filled vertical joints and mortar in the table's lowest class. The design resistance per metre is `MRd = (0.10/2)·1000·t²/6` kN·m/m; demand is `Md = 1.4·1.3·q·s²/8` for tie spacing `s`. Trazo proposes the number and spacing of intermediate ties plus a crown beam needed to keep `Md ≤ MRd`, then sizes the most loaded tie for `M = 1.3·q·s·L²/8` and `V = 1.3·q·s·L/2`, where `L` is the largest interval between columns. The tie's vertical height is a whole masonry course; the sized section depth runs across the wall. The existing column-wind check retains the full tributary lateral load, so the tie reactions are not added a second time. This proposal requires columns near both wall ends and a continuous wall foundation. Openings trigger a red local-review check because the unbroken-strip model does not capture their load path. If the tie needs more than 40 cm across the wall or more than 12 vertical segments are insufficient, the wind check fails. This is a preliminary one-way model; actual mortar strength, filled joints, tie anchorage and panel geometry must be confirmed in the structural design. [NBR 16868-1:2020, Tables 2–3 and Annex E](https://sistema.ceteclins.com.br/Uploads/PDF/731CC73B-B7DD-4B22-861D-87A064AB5802_21012021143246.pdf).

For a load-bearing panel, the preliminary design compression is `σd = 1.4·(γm·t·H + (2.5 + finish + live))·floors/(t·net_fraction)`. Openings reduce `net_fraction`. Until the material catalogue (#135) stores tested prism results, Trazo deliberately assumes `fpk = 3 MPa` for structural ceramic block, 4 MPa for structural concrete block and 2 MPa for another custom structural name. Following NBR 16868-1 §6.2.2 and §11.2.2, the design wall resistance applies the 0.70 prism-to-wall factor and cubic slenderness reduction: `fd,red = (0.70·fpk/2.0)·max(0, 1 − (λ/40)³)`.

**Known limits:** spans over 3 m, concentrated loads directly over an opening, reinforced/grouted masonry, local out-of-plane wind around openings and global stability require a masonry engineer. Wind on tall unbroken walls has the separate preliminary check above. All assumed prism and flexural strengths must be replaced by specified unit, mortar, grout and test results before construction.

Regression checks: `every_built_opening_gets_a_lintel_and_windows_get_a_sill`, `an_opening_too_close_to_the_wall_end_fails_the_bearing_check`, and `slender_infill_and_loaded_structural_masonry_are_checked_separately`.

## Stairs, balconies and cantilevers

`Project::analyse_cantilevers` (`src/domain/cantilevers.rs`, #115) checks reinforced-concrete stairs, balconies and cantilever slabs/beams to ABNT NBR 6118:2023 and NBR 6120:2019:

| Element | Rules & standard |
| --- | --- |
| Concrete stairs | derived from every drawn `CirculationKind::Stair`; waist `h ≥ max(L/25, 12 cm)`, equivalent vertical thickness `h_eq = h/cos(α) + riser/2`, NBR 6120 Table 10 live load (`2.5 kN/m²` residential / `3.0 kN/m²` public), `Md = 1.4·q·L²/8`, bottom & continuity top CA-50 steel, long-term deflection (`2.32×`, `0.5·Ec·I`) vs `L/250`; refused above 5.5 m clear flight |
| Balconies & cantilever slabs | auto-detected on balcony rooms / 1-edge-supported slabs or declared via `CantileverSpec::Slab`; solid slab mandatory (ribbed cantilevers flagged red), `h ≥ max(L_bal/10, 10 cm)`, **NBR 6118:2023 §13.2.4.1 Table 13.2 additional factor `γ_n = max(1.0, 1.95 − 0.05·h_cm)`**, NBR 6120 ≥ 2.5 kN/m² live load + parapet tip load (`1.50 kN/m`) + guardrail horizontal thrust (`0.80 kN/m × 1.10 m`), top negative steel `As,sup`, long-term deflection vs **NBR 6118 Table 13.3 `L_bal/125`** (`2·L_bal/250`), and overturning/anchorage back-span check `L_adj ≥ 1.5·L_bal`; refused above 2.5 m projection |
| Cantilever beams | declared via `CantileverSpec::Beam`; `h ≥ max(L_bal/5, 30 cm)`, `Mk = q·L²/2 + P·L`, `Vk = q·L + P`, top negative steel `As,sup`, long-term deflection vs `L_bal/125`, and `L_adj ≥ 1.5·L_bal`; refused above 3.0 m projection |

Checked by `cantilever_balcony_matches_nbr6118_table13_2_gamma_n_and_l125_deflection` and `stair_and_cantilever_beam_match_worked_hand_calculations`.

## Coupled slab and beam grid analysis (grid analogy)

`Project::grid_analysis` (`src/domain/grid_analysis/`, #109) couples rectangular, L-shaped and arbitrary irregular slab polygons (B06) directly with their supporting concrete beams and columns using a 3-DOF/node (`w, θx, θy`) orthogonal grillage FEM (Hambly 1991; ABNT NBR 6118:2023 §14.7.5):

- **Concrete stiffness:** secant modulus `E_cs = α_i · 5600 · √fck` (NBR 6118:2023 §8.2.8) and Poisson's ratio `ν = 0.20` (§8.2.9), `G = E_cs / (2(1 + ν))`.
- **Slab strip equivalence:** for a tributary strip of width `s` and thickness `h`, flexural rigidity `E·I = D·s` with `D = E_cs·h³ / (12·(1 − ν²))` and torsional rigidity `G·J = D·s` (Hambly 1991 §3.3, so `GJ_x/s + GJ_y/s = 2·D` matches the Kirchhoff plate biharmonic operator `D(∂⁴w/∂x⁴ + 2∂⁴w/∂x²∂y² + ∂⁴w/∂y⁴) = q`). Ribbed slabs apply a conservative `0.72` stiffness factor. Only grid cells whose centroid lies inside each room's polygon receive slab members, so L-shaped cut-outs are represented exactly without bounding-box approximations.
- **Beam coupling:** beams share grid nodes along their spans with rectangular `I = b·h³/12` and St. Venant torsional constant `J = β(h/b)·h·b³` reduced to `0.15·GJ` for compatibility torsion cracking (NBR 6118:2023 §14.6.7.1).
- **Solver & checks:** banded Cholesky (`L·Lᵀ`) solves `[K]{u} = {F}` and checks global vertical equilibrium `|ΣR_z − ΣF_z| < 1e-3 kN`, recovering Kirchhoff plate moments with Poisson coupling (`m_x = m̄_x + ν·m̄_y`, `m_y = m̄_y + ν·m̄_x`), twisting moment `m_xy`, elastic and long-term (`2.5×`) deflection vs. `L/250`, plus coupled beam `M+`, `M−`, `V`, `T` and column reactions.
- **Validation:** checked against **Timoshenko & Woinowsky-Krieger (*Theory of Plates and Shells*, Table 8)** in `simply_supported_square_plate_matches_timoshenko_theory` (`w_max = 0.00406·q·a⁴/D` within 5%, `m_x = m_y = 0.0442·q·a²` at `ν = 0.20` within 3%, exact symmetry & equilibrium) and `simply_supported_rectangular_2_to_1_plate_matches_timoshenko_theory` (`w_max = 0.01013·q·a⁴/D` within 5%, `mx > 2·my`), plus `l_shaped_slab_coupled_with_beams_satisfies_equilibrium_and_renders_valid_svg`.
- **Known limits:** linear-elastic isotropic grillage without nonlinear cracking iteration, column-strip punching refinement or ribbed orthotropy; remains within Trazo's #102 limits.

## On-plan results, What-if simulation and background analysis

- **On-plan & on-paper overlays (`src/domain/plan_results.rs`, #106):** `build_plan_simulation_overlay` generates traffic-light utilisation overlays, orthogonal bending-moment (`M`) and shear (`V`) diagrams over beams, exaggerated beam deformed curves (`L/xxx`) and the gravity load path (`slab → beam → column → footing/soil`), resolving all label anchors through overlap avoidance (B05) and sharing the exact same geometry between the on-screen canvas (animated load-path pulses) and SVG/PDF exports (*screen equals paper*).
- **What-if mode (`src/domain/whatif.rs`, #107):** non-destructively clones the active model, applies span scale, beam/column/slab sections, live load, `fck`, soil allowable pressure, wind `V0` and NBR 6120 occupancy, runs Trazo's full structural, reinforcement and verdict engines in under 100 ms on the sample house, and computes colour-coded green/yellow/red safe-range bands per slider.
- **Background analysis (`src/domain/background.rs`, `src/domain/cache.rs`, #108):** a persistent lazily-spawned worker thread (`trazo-analysis-worker`) with latest-wins edit coalescing populates the content-fingerprinted `RingCache` slots (B04) alongside shared `OnceLock` font databases (B17) so large plans remain interactive.

## Independent cross-checks (#172)

`src/domain/protection/cross_checks.rs` gives a second, simpler opinion on the structure, independent of the detailed load path:

| Check | Rule |
| --- | --- |
| House weight | Simple weight `W = (Σ walls L·h·t·γm − openings + Σ slabs A·(g_slab + finish + live)) × floors`. The detailed simulation must carry to the ground (column loads at the foundation plus the walls on ground beams and strip footings) at least `0.6·W`; utilisation `0.6·W / carried`. |
| Foundations together | Only when the weight check passes: `Σ footing B·L·σadm + Σ strip footing B·L·σadm + Σ pile-cap capacity ≥ max(W, carried)`. |

A red cross-check turns every green structural check yellow, because the detailed result is contested until the model is completed (usually walls without ground beams or strip footings, or missing slabs and loads). The weighing ignores roofs and columns' self weight, so it errs low. It runs only with one real storey (with the *floors* multiplier); with real upper floors drawn, it is skipped.

## Cold water (#118)

`src/domain/plumbing/cold_water.rs` and `network.rs` follow NBR 5626, with the tables of the plumbing code pack (`data/codes/plumbing/nbr.json`: fixture weights, `c = 0.3`, 3 m/s, 10 kPa, PVC pipes and fittings' equivalent lengths).

- **Water and tank.** Daily use = residents × consumption (two per bedroom and 150 L/person·day by default); the reserve keeps one to three days (one by default) and the tank is the next commercial size (250 L to 20,000 L). Full weight = water + 1.0 kN, compared with the load the structure was checked for.
- **Network.** From the tank's base, a header (*barrilete*) runs along the slab to a riser (*coluna*) in each wet room, placed at the room's outlet nearest the tank; a branch (*ramal*) runs 10 cm above the room's highest outlet from fixture to fixture, and a drop (*sub-ramal*) reaches each outlet. Fittings: a valve at each riser and at each room, elbows at every turn, tees where a branch splits, and the shower's pressure valve.
- **Sizing.** Each pipe carries `Q = 0.3·√ΣP` of the fixtures after it and is the smallest PVC pipe (DN 25 for headers and risers, DN 20 for branches and drops) that keeps the speed under 3 m/s. Head loss by Darcy-Weisbach with the Swamee-Jain friction factor (roughness 0.0015 mm, water at 20 °C) over the real length plus the fittings' equivalent lengths.
- **Pressure.** At each outlet: tank base − outlet height − losses. Below 10 kPa (1.02 m) it fails NBR 5626; a shower below 2.0 m runs but weakly. Where a larger pipe would help, Trazo grows the pipe that loses the most on the weakest outlet's path (headers and risers up to DN 50, branches up to DN 32); where the height alone is too little, it gives the tank base that would serve every fixture, and the one for a good shower.

These are design aids: the tank's support is structural and is checked with its full weight.

## Hot water (#119)

`src/domain/plumbing/hot_water.rs`. Electric showers: each shower needs a specific-use outlet in its room of at least 4,400 W (reference 5,500 W at 127 V, 7,500 W at 220 V); the check is red when the outlet is weaker (wire and breaker undersized) and yellow when there is none. Gas: simultaneous hot use = up to two showers of 8 L/min and a tap of 4 L/min, rounded to a commercial heater (7.5 to 43 L/min); power = `Q·4.186·ΔT/η` with ΔT = 20 K and η = 0.80; LPG at 12.8 kWh/kg. The heater takes about 1 m of head; the hot network starts at it, 1.60 m high, with the tank's head less that loss. Solar: 50 L/person·day at 40 °C, the next commercial hot-water tank, 1 m² of collector per 80 L (the current code pack's reference value) and the full tank's weight (+15 %); the hot network starts at the tank, 0.30 m under the cold tank's base. The hot pipes are sized and checked like the cold ones (NBR 5626 weights, 3 m/s, Darcy-Weisbach).

## Sewage (#120)

`src/domain/plumbing/sewage.rs`, with NBR 8160's tables from the plumbing code pack (`drainage`: branches by UHC, mains by UHC and slope, branch vents). Per wet room: the washbasin, shower, bathtub and washing machine drain to a floor trap (at the shower's drain, else at their centre) whose outlet is the branch for their units (at least DN 50); the water closet drains on its own and the room's branch from it is at least DN 100; the kitchen sink drains to a grease trap outside (DN 75 outlet). Each room's branch leaves through the nearest side of the building's box to an inspection box 0.60 m outside it. Branches of DN 75 or less fall 2 %, larger pipes 1 %. The boxes join, nearest to the outfall first, by L-shaped buried runs with a box at every turn and at most 25 m apart; each main carries the units upstream and is the least DN whose capacity at 1 % takes them (at least DN 100). Depths start at 0.40 m and grow by the fall; a box deeper than 1.00 m is flagged as a manhole. The outfall is the septic tank when one is configured, otherwise the street sewer on the lot's front (the edge the front setback is measured from), with a last box a metre inside the lot. Rooms with a water closet get a branch vent sized by NBR 8160's table.

## Septic system: wells and filter (#121)

`src/domain/plumbing/septic.rs` adds to the tank and soakaway sizing the wells and springs of the lot and its neighbours (`PlumbingSettings::wells`): each is measured from the edge of the tank and of the filter (at least 15 m, NBR 7229) and of each soakaway (at least 20 m, NBR 13969); a shorter distance fails. The optional anaerobic filter (NBR 13969) has the useful volume `Vu = 1.6·N·C·T`, at least 1,000 L, with `T` from its Table 4 by the daily contribution and the coldest month (below 15 °C, 15 to 25 °C, above 25 °C, read as the tank's cold, mild and warm), a bed 1.20 m high with its false bottom and the diameter of a round one; Trazo suggests it near a well or when the soil takes less than 40 L/m²·day.

## Rainwater (#122)

`src/domain/plumbing/rainwater.rs`, with NBR 10844's numbers from the plumbing code pack (`storm`). Each gutter of the roof plan drains the area of its plane with the slope's allowance `A = a·b·(1 + s/2)`; without a roof, the slab of the building's box drains half to each of two opposite edges. Design flow `Q = I·A/60` L/min with the city's intensity, or the standard's 150 mm/h (only valid up to 100 m² of roof, which Trazo says). Gutters are semicircular at 0.5 % and sized by Manning with the pack's `n` (a 100 mm gutter carries about 130 L/min). Downpipes come from NBR 10844 Figure 3, digitised in the pack: the depth lines give `D = m·Q + b` (interpolated at the water depth in the gutter, 50 mm), each length curve gives `ln Q = c₀ + c₁ ln D + c₂ (ln D)²`, solved for `D` by bisection on the chart's axis and interpolated at the downpipe's length (the wall height); the larger, at least 70 mm, is rounded to a commercial pipe (75, 100, 150 mm). A gutter needs as many downpipes as its flow over a 100 mm downpipe's capacity on the chart. Cistern (NBR 15527, practical German method): 6 % of the lesser of the year's yield (rain × area × 0.8, 1,200 mm a year unless given) and the year's non-drinking use (50 L per person a day), with 2 L/m² of first flush thrown away. A gutter or downpipe outside the lot is red (Código Civil, art. 1.300); within 0.50 m of the boundary, or within 2 m of a pool, yellow.

## Connected 3D plumbing network (T-39)

`src/domain/plumbing/connectivity.rs`, `equipment.rs` and `topology.rs`. The pipes are the project's pipe runs (`RunKind::Pipe`); with none drawn, Trazo analyses the network it synthesises from the cold-water, hot-water, sewage, rain and hydrant designs. The synthesised sewage takes its elevations from the outfall upwards at each pipe's own fall and stops 0.15 m under the floor, the gutters fall at the rain pack's least slope, and the hydrant main is one tree from the reservoir.

- **Networks.** Pipe ends closer than 3 cm (3D) are one node, found through a spatial hash; a union-find over the pipes that share a node gives each network. An end that touches nothing is matched, within 0.25 m in plan and 1.6 m in height, against the model's terminals: each fixture's water or drain point, the reservoir, the heater, the sewage boxes and outfall, the gutters and downpipes, the hydrants and every piece of equipment.
- **Equipment.** Gate, globe, ball, check and foot valves, float valves, the water meter, supply, booster and fire pumps, upper and lower reservoirs, the fire department connection, and inspection, grease, floor-trap and rain boxes are elements of the model (`PlumbingSettings::equipment`). An upper reservoir gives the cold-water design its position and base height.
- **Findings.** An open end is red on a pressurised line (cold, hot, fire, gas) and yellow on a gravity line; vents end in the air. A pipe ending on the middle of another needs a tee (yellow); two systems on one node are a cross-connection (red, NBR 5626), except separate outlets of a reservoir (drinking water and the fire reserve) or of the heater. A pressurised network without a source and a sewage network without an outfall are red (rain: yellow). Flow runs towards the outfall (breadth-first from it): a gravity pipe that rises in that direction is red; sewage below 2 % up to DN 75 or 1 % from DN 100 is red (NBR 8160 §4.2.3.2), rain below the pack's 0.5 % yellow (NBR 10844); a sewage pipe smaller than the largest one flowing into its node is red (NBR 8160). More than four pipes on a node is red; a turn over 112.5° yellow.
- **Fittings.** Derived, never stored: two pipes in line are a coupling (a reducer when the DN changes), a turn up to 67.5° a 45° elbow, beyond it a 90° elbow; three pipes a tee (a 45° junction on gravity lines), four a cross; a pipe ending on another one adds the tee on the host. Nodes on a reservoir, pump, valve or box take the pipes directly.
- **Pumps.** Design flow: the supply pump refills the day's use in the reservoir rules' hours (NBR 5626, from the code pack); the booster takes the cold network's largest probable flow; the fire pump takes the hydrants' simultaneous jets (IT-22). Supply-pump head = top of the upper reservoir − bottom of the cistern + losses by Darcy-Weisbach with Colebrook over the network's length plus the equivalent lengths of two gate valves, a check valve and four 90° elbows (Tigre table in the pack). The booster supplies the largest pressure deficit at an outlet; the fire pump the head IT-22 computes. Least discharge DN by Forchheimer, `D = 1.3·√Q·(h/24)^¼`. Shaft power `P = ρ·g·Q·H/η` with `η = 50 %` (conservative, no maker's curve) and the commercial motor with 20 % margin. A catalogue flow and head, when given, are compared with the demand (red when short). A supply pump without a cistern is red (NBR 5626: no pumping straight from the mains); without a check valve or gate valves, or with fewer than the pack's two pumps, yellow.
- **Reservoirs.** The model's reservoirs must hold the NBR 5626 reserve (residents × consumption × days) plus the IT-22 fire reserve; less is red. A cistern without a supply pump is red; a reservoir without a gate valve on its network yellow.

Plan, sheets and 3D draw the equipment with its tag (valves as bow ties, the check valve with a bar, pumps as a circle with the impeller's triangle, reservoirs and boxes by their outline), the tees and reducers of a drawn network, and an ✕ on each finding. Checked by `a_fed_network_with_turns_gets_its_elbows_and_reports_its_open_end`, `a_pipe_ending_on_another_is_joined_by_a_tee_and_flagged`, `sewage_touching_drinking_water_is_a_cross_connection`, `sewage_never_shrinks_downstream_and_never_runs_uphill_or_flat`, `forchheimer_power_and_motor_follow_their_formulas`, `a_supply_pump_lifts_from_the_cistern_and_asks_for_its_valves`, `trazos_own_network_is_connected_from_source_to_every_point` and `the_sample_projects_networks_have_no_false_alarms`. Limits: one storey's network at a time; no water hammer, no NPSH, no pump curve beyond a single catalogue point.

## Graphic hierarchy of the sheets (T-13)

`src/domain/graphics/` holds the pens, object styles, line patterns, view range and linework of the documentation. The pen table has 16 pens by 8 scale columns (1:10 to 1:500); the 1:50 column is the ISO 128 / NBR 8403 series (0.13, 0.18, 0.20, 0.25, 0.35, 0.50, 0.70, 1.00 mm...) and each other column multiplies it (×2.0 at 1:10 down to ×0.35 at 1:500). A sheet at scale `1:n` reads the nearest column by ratio. Without a pen chosen in the object styles, the documentation style's width (its 1:50 value) follows the table's change between scales, so the ABNT preset prints exactly as before at 1:50 and thinner at 1:100; a chosen pen prints at its own width. The view range classifies an element from `z_min` to `z_max` above its floor: crossed by the cut plane → cut; above the cut and not above the top → dashed projection; below the cut down to the bottom → projection; down to the view depth → faded (45 % opacity); otherwise not drawn.

## Plumbing isometric and riser diagram (#123)

`src/io/construction/plumbing/isometric.rs` draws the cold and hot networks of `network.rs` in a 30° isometric, `x' = (x − y)·cos 30°`, `y' = (x + y)·sin 30° − z`, fitted to the sheet (not to scale), with each pipe's DN on its longest leg, each riser's label and each outlet's height and pressure in the traffic-light colours. The riser diagram places one column per wet room under the tank, with the outlets at their heights, the slab, the floor, the vents 30 cm over the roof and the sewage boxes at their depths.

## Roof plan: gutters and downpipes (#71)

`src/domain/construction/roof_plan.rs` splits each roof into its water planes (one for a mono-pitch roof, two for a gable, four for a hip) and puts a gutter on every eave. Each gutter drains the horizontal area of the plane above it and falls at least 0.5 % to its downpipes (NBR 10844). Downpipes follow the practical rule of 1 cm² of section per m² of roof, so one 100 mm downpipe serves up to 78.5 m², with at least one per gutter, placed at the gutter's ends and spaced evenly. When the city's rainfall intensity `I` is set, the sheet shows the NBR 10844 design flow `Q = I·A/60` (L/min). The roof slope is compared with the tile's usual minimum. This is a layout aid: the final rainwater design (gutter section and length, downpipe capacity for the city's rain) follows NBR 10844.

## Preliminary reinforcement

`build_reinforcement_report` turns the characteristic forces from `structure_report` into a reviewable reinforcement proposal and a theoretical bar schedule. It uses CA-50 (`fyk = 500 MPa`), steel density 7,850 kg/m³ and the same structural applicability limits. If the whole project or an element is outside those limits, it refuses to emit reinforcement for it.

**Beams.** For the span and support moments, `Md = 1.4·|Mk|`. A singly reinforced rectangular section uses the 0.85 concrete stress block, `fcd = fck/1.4`, `fyd = 500/1.15 MPa`, effective depth `d = h − 4 cm` and lever arm `z = d·(1 − 0.4ξ)`. The required area is `As = Md/(z·fyd)`, never below the minimum ratio already used by the cracked-section calculation. The selector tries 10, 12.5, 16, 20 and 25 mm bars and checks whether one layer fits with cover, stirrup and clear spacing of at least the larger of 20 mm or one diameter.

**Beams (flexure, shear, fit and anchorage).** Longitudinal steel uses `d' = 4 cm` (`d = h − 4 cm`), NBR 6118:2023 Table 17.3 minimum ratios (`ρmin` from 0.15% at C20 up to 0.208% at C50), and warns if total longitudinal steel exceeds `4%·Ac` (§17.3.5.2.4). Single-layer bar fit uses nominal cover `c_nom = 3 cm` (CAA II, Table 7.2), actual selected stirrup diameter, and minimum clear spacing `max(20 mm, Ø, 1.2·19 mm)` (§18.3.2.2). Stirrups compare `Vsd = 1.4·Vk` with `Vc = 0.60·fctd·bw·d`; the remaining shear gives `Asw/s = (Vsd − Vc)/(0.9·d·fyd)`, never below the minimum transverse ratio. Spacing is capped by `d` and shear level (`0.30·d ≤ 20 cm` when `Vsd > 0.67·VRd2`). If diagonal compression (`VRd2`) is exceeded or no stirrup table entry satisfies `Asw/s`, the check turns red and asks for a larger section. Hooked anchorage lengths follow NBR 6118:2023 §9.3–9.4: `fbd = η1·η2·fctd` (`η1 = 2.25` for ribbed CA-50, `η2 = 1.0` good bond for bottom bars and shallow beams, `η2 = 0.7` poor bond for top bars when `h ≥ 30 cm`), `lb = (Ø/4)·(fyd/fbd) ≥ 25·Ø`, and `lb,nec = α1·lb·(As,calc/As,ef) ≥ lb,min` with `α1 = 0.7` for 90° hooks only when perpendicular cover is at least `3·Ø` (§9.4.2.5), otherwise `α1 = 1.0`.

**Columns.** Longitudinal steel satisfies NBR 6118:2023 §17.3.5.3.1 `As,min = max(0.15·Nd/fyd, 0.004·Ac)` and the axial compression demand using Domain-5 steel stress `420 MPa` net of displaced concrete (`420 − 0.85·fcd`). The selector uses an even number of bars, at least four. Floor-level starter lap splices assume 100% of bars spliced in the same section (`α0t = 2.0`, Table 9.3, `l0 = α0t·lb,nec ≥ max(l0,min, 40 cm)`). Tie diameter is chosen dynamically `Øt ≥ max(5 mm, Øl/4)` (§18.4.3) and tie spacing is capped by 20 cm, `12·Øl` and the smaller section dimension. The traffic light checks the steel ratio against the 4.0% pre-detailing limit.

**Slabs.** Solid slabs use the governing Czerny/Marcus moments in X and Y, deducting the lower-layer diameter `Øx` from the upper Y-layer effective depth (`d'_y = 2.5 cm + Øx`); ribbed slabs treat a one-metre strip as simply supported in the smaller direction with `Mk = q·lx²/8`. Mesh spacing is capped by NBR 6118:2023 §20.1 `s_max = min(2h, 20 cm)`; distribution steel is at least 20% of the main requirement and 0.90 cm²/m. For lattice slabs, this is only an equivalent steel estimate and the selected joist/trellis must be confirmed with its manufacturer.

**Footings.** Each direction envelopes cantilever flexure from the column face (incorporating any boundary-footing eccentricity `ex, ey`) with the NBR 6118:2023 §22.5.3 rigid-footing strut-and-tie tension `Td = 1.1·Nd·(B − b)/(8·d)` at 7 cm nominal cover, warning if the compression zone exceeds the ductile limit (`x/d > 0.45`), with 90° upturned bar hooks inside the footing height. It produces the bottom X/Y meshes only after the soil-pressure, overturning and punching checks have been run.

**Schedule, diameter summary and detailing sheet.** The schedule lists mark, element, position, bar shape, diameter, quantity, unit length, total length and theoretical mass, followed by a CA-50 summary by diameter (`Resumo por bitola`) giving total metres, commercial 12 m bar counts and `+10%` cutting/bending waste mass. An A3 schematic detailing sheet (`reinforcement_detail_svg`, exported to SVG/PDF in UI and MCP) illustrates the governing beam cross-section/elevation (with Branson B12 `Mr`, Stage I/II and `I_eq/Ic`), column section/lap, footing plan/section, slab list and CA-50 summary. Openings, construction joints, bend deductions, detailing congestion and any NBR 6118:2026 audit remain the licensed engineer's responsibility (ART/RRT).

## Columns

**Load:**

- the sum of the beam reactions on the column (upward reactions ignored, with a warning);
- plus the column's own weight, 25 · b · h · H, with H the column's height: the top of the tallest wall it stands in (within half its section + 6 cm of the wall's axis), or the storey height when it stands free;
- plus the load of the column standing on it (see [floors](#load-path-across-floors)).

Without real upper floors, the floor's load is multiplied by the *floors* setting instead.

**Required concrete area:** Ac = 1.4 · α · N / (0.85·fcd + ρ·σs), with:

- fcd = fck / 1.4;
- ρ = 1.5 % steel at σs = 420 MPa (CA-50 at 2 ‰ strain);
- α, the usual pre-sizing factor for the bending a column takes at its position: 1.3 for an interior column, 1.5 at an edge, 1.8 at a corner or an isolated column.

The position comes from the beams reaching the column: four directions make it interior, three or two opposite ones an edge, two at an angle or one a corner.

**Minimums:** 360 cm² and 14 cm a side (NBR 6118:2023, 13.2.3).

**Slenderness:** λ = le / i = 3.46 · le / h, with le = H (the column braced at the top by the beams) and h its smallest side (`src/domain/wall_heights.rs`):

- λ ≤ 35: short column, the local second-order effects can be ignored (λ₁, NBR 6118 15.8.2, at its usual value) — green;
- 35 < λ ≤ 90: the second-order effects must be added in the final design by the simplified standard-column methods (NBR 6118 15.8.3) — yellow;
- λ > 90: outside the simplified methods, so outside this pre-sizing — red, with the smallest side (in 5 cm steps) that brings λ to 90.

A 14 cm column is fine up to 3.64 m (λ = 90); a 14 cm column in a 4.30 m boundary wall gives λ = 106 and asks for 20 cm.

**Assumptions:** axial load with the α factor standing in for bending; the slenderness is checked but no second-order moments are computed, and a column free at the top (le = 2 H, a cantilever) is not modelled; no frame moments (#94).

Checked by `a_column_in_a_tall_wall_is_as_tall_as_the_wall_and_may_be_slender`.

## Load path across floors

`structure_report` walks the real upper floors from the top down. For each upper column:

- If a column of the floor below lies within 15 cm (or under its section), the upper column's load is added to it.
- If it lands within 20 cm of a beam below, the load becomes a point load on that beam, which acts as a transfer girder and is reported as such.
- If nothing supports it, a warning says the column has no support below.

When real upper floors exist, the *floors* multiplier is not used.

## Footings

| Check | Rule | Source |
| --- | --- | --- |
| Plan area | A = 1.05 · N / σadm (5 % for the footing's own weight), the same overhang on every side of the column, at least 60 cm | Usual pre-sizing |
| Boundary walls | A column or footing on a wall along the lot line is moved flush inside the lot; the footing is then off-centre from its column and checked for eccentric pressure and overturning (a balance beam, #144, relieves it) | Lot line (Código Civil art. 1.299–1.301) |
| Height | h = 2/3 of the largest overhang, at least 25 cm (rigid footing) | NBR 6118:2023, 22.6.1 (rigidity) |
| Eccentric pressure | while `ex/Bx + ey/By ≤ 1/6`: `σmax = N/A · (1 + 6ex/Bx + 6ey/By)`; beyond the middle third: monotonic triangular peak `max((4/3)·N / ((Bx − 2ex)(By − 2ey)), 2·N / (Bx·By))` | Classic soil mechanics (middle-third rule), NBR 6122:2019 |
| Overturning | FS = 1 / (2·(ex/Bx + ey/By)) ≥ 1.5 | NBR 6122:2019 |
| Punching at the column face | τSd0 = 1.4·N / (u0·d) ≤ τRd2 = 0.27·αv2·fcd, αv2 = 1 − fck/250 | NBR 6118:2023, 19.5.3.1 & 22.6.2 |
| Punching at 2d (flexible footings) | for overhangs > 2d: rounded perimeter `u1 = 2(cw + cd) + π(rx + ry)` checked against `τRd1 = 0.13·(1 + √(20/d))·(100·ρ·fck)^(1/3)` (ρ = 0.2%); rigid footings (overhang ≤ 2d) are governed by `τRd2` per §22.6.2 | NBR 6118:2023, 19.5.2.1 & 22.6.2 |
| Elastic settlement | s = q · B · (1 − ν²) · Is / Es ≤ 25 mm (footings, Skempton–MacDonald differential `δ = max(smax − smin, 0.50·smax)` ≤ 15 mm); ≤ 40 mm (raft); ≤ 15 mm (piles), with Es correlated to SPT N̄ (Teixeira & Godoy) | NBR 6122:2019 (B11) |

Without a survey or a chosen class, the allowable pressure is the conservative 100 kPa (1 kgf/cm², #160), and concrete defaults to C20. Allowable soil pressures by class (`SoilClass`): soft clay 80 kPa, medium clay 150 kPa, medium sand 200 kPa, dense sand 300 kPa, weathered rock 500 kPa. When one or more SPT boreholes (`SP-01`, `SP-02`, …, NBR 6484) are entered in `src/domain/soil/`, Trazo builds the **conservative governing envelope** across boreholes (weakest mean `N̄` in the pressure bulb, shallowest water table, common explored depth), computes `σadm = 20·N̄ ≤ 400 kPa` for spread footings, sizes both **hand-dug bored piles** (*brocas*, Ø 20–30 cm, 3–6 m, dry soil only) and **deep mechanized piles** (*hélice contínua* / CFA, Ø 30–50 cm, 6–20 m, allowed below the water table) via Décourt-Quaresma (1978/1996), estimates elastic/differential settlements, and compares **footings, raft (*radier*), brocas and deep CFA piles** for the structure's real loads. These are preliminary review studies; the final foundation design belongs to a geotechnical/structural engineer.


### Wall foundations: ground beams and strip footings

Every ground-floor wall reaches the soil through a ground beam or a strip footing (`src/domain/wall_foundations.rs`):

| Quantity | Rule |
| --- | --- |
| Wall load | q = γ · t · (net wall area) / L, kN/m, with each wall's own (mean) height and the openings discounted; ground beams iterate self-weight against their actual sized height `h`, and strip footings solve closed-form width for `25 cm` thickness without double-counting the 5% factor |
| Choice | a ground beam (*viga baldrame*) when a column stands within 30 cm of each end of the wall, or when both ends reach columns or previously grounded beams at transverse T-junctions; a strip footing (*sapata corrida*) otherwise; walls whose openings take 90 % or more of their length are left out, and so are pool walls (they bear on the pool's floor slab) |
| Ground beam | a continuous beam over the columns on the wall's line; each loaded overhang imposes `M = −q·a²/2` at its end support, which enters the continuous-span stiffness solution and changes all support reactions. Its load `q·a` also enters the end support reaction. The maximum span/overhang moment and shear size the section from 30 to 80 cm for Md = 1.4 M and Vd = 1.4 V, with its steel; signed reactions reach the footings (and P₁ of a balance beam). A negative reaction raises a red support check and a warning to review the beam-column connection and the combined support stability |
| Strip footing | closed-form `B = 1.05·q_wall / (σadm − 25·0.25)` (at least 40 cm, in 5 cm steps); pressure `(1.05·q_wall + 25·0.25·B) / B` checked against σadm |

Ground beams form a directed support network. Column-backed beams are analysed first as receivers; each secondary beam is solved before its receiving beam and sends its signed support reaction to the receiver as a point load at the actual junction. Point loads change continuous-span end moments, moments, shears and all column/footing reactions. The analysis conserves the sum of wall and beam self-weights through a chain of beams. Cycles without two grounded supports do not become ground beams automatically; a manually requested unsupported beam falls back to a strip footing and receives a red support check.

Checked by `walls_between_columns_get_ground_beams_and_the_others_strip_footings`, `ground_beam_reactions_reach_the_footings`, `ground_beam_overhang_reactions_follow_force_and_moment_equilibrium`, `excessive_overhang_reports_uplift_instead_of_hiding_the_reaction` and `a_taller_wall_weighs_more_on_its_foundation`.

### Balance beams (*vigas alavanca*) and boundary strip alternative

A boundary footing stands off its column by `e`. A balance beam to an interior column at distance `l` turns the pair into a lever (`src/domain/foundations/`):

| Quantity | Formula |
| --- | --- |
| Reaction on the boundary footing, centred | `R₁ = P₁ · l / (l − e)` |
| Relief on the interior column | `ΔP = R₁ − P₁ = P₁ · e / (l − e)`; when multiple balance beams share the same interior anchor column, Trazo accumulates `ΣΔP` before checking anchor uplift (`N₂ − ΣΔP`), overturning (`FS = N₂ / ΣΔP ≥ 1.5`), and anchor footing pressure (`N₂ − ΣΔP/2`, usual NBR 6122 recommendation) |
| Pair overturning safety factor | `FS = N₂ / ΣΔP ≥ 1.5` (NBR 6122:2019); below `1.0` the interior column lifts |
| Pair soil pressures | `σ₁ = 1.05 · R₁ / A₁ ≤ σadm` on the boundary footing and `σ₂ = 1.05 · (N₂ − ΣΔP/2) / A₂ ≤ σadm` on the anchor footing |
| Beam moment, shear & steel | `M = P₁ · e` (hogging, top steel), `V = max(ΔP, P₁)` sized for `Md = 1.4 M` and `Vd = 1.4 V` with top bars and closed stirrups (including §18.3.3.2 `s_max = min(0.30d, 20 cm)` when `Vsd > 0.67·VRd2`) |
| Strip-footing alternative | When `FS < 1.5` or pair soil pressure exceeds `σadm`, Trazo sizes the equivalent continuous boundary strip footing (`B = 1.05 · q / σadm ≥ 40 cm`) |
| Section | the lowest height from 40 to 120 cm with μ = Md / (0.85 fcd b d²) ≤ 0.295 (x/d ≤ 0.45) and τwd ≤ τRd2, Md = 1.4 M, Vd = 1.4 V; As = Md / (z fyd), at least ρmin·b·h (NBR 6118:2023 Table 17.3) |

*Vigas alavanca* lays one from every boundary footing more than 5 cm off its column to the nearest column inward (within 30° of the offset, 1.5 to 10 m away). Checked by `the_lever_follows_the_textbook_statics` (P₁ = 100 kN, l = 4 m, e = 0.30 m: R₁ = 108.1 kN, ΔP = 8.1 kN, M = 30 kN·m), `boundary_footings_are_centred_by_balance_beams_to_interior_columns` and `shared_anchor_column_checks_cumulative_uplift_across_multiple_balance_beams`. The beam's own weight is not yet included in `M` and `V`.

### Soil from a survey and the foundation study

A standard penetration test (SPT, NBR 6484) gives the blow count N every metre and the soil there. `src/domain/soil/` reads one or more boreholes and builds the conservative governing envelope:

| Quantity | Rule | Source |
| --- | --- | --- |
| Allowable pressure for footings | σadm = 20 · N̄ kPa (N̄ / 50 MPa), with N̄ the mean blow count from the footing base D to D + 2B (B at least 0.60 m); at most 400 kPa; footings not advised below N̄ = 5 | Teixeira and Godoy reference rule, valid for 5 ≤ N̄ ≤ 20 |
| Soil pressure of the structure | *Usar na tensão do solo* (or `definir_sondagem`) takes σadm for 1 m footings, rounded down to 10 kPa (down to 10 kPa minimum so weak soils are never artificially lifted); a warning shows when the survey allows less than the pressure adopted | — |
| Pile, tip | Rp = α · C · Np · Ap, Np the mean N from L − 1 to L + 1; C = 120 (clay), 200 (clayey silt), 250 (sandy silt), 400 kPa (sand) | Décourt-Quaresma (1978) |
| Pile, shaft | Layer-by-layer integration `Rl = Σ β_i · 10 · (N_i / 3 + 1) · U · ΔL_i` (3 ≤ N_i ≤ 50), tip readings left out | Décourt-Quaresma (1978/1996) |
| Pile factors | α = 0.85 / 0.60 / 0.50 and β = 0.80 / 0.65 / 0.50 (bored) or α = 0.30 / 0.30 / 0.30 and β = 1.00 (CFA) for clay / silts / sand | Décourt (1996) |
| Allowable load | min((Rp + Rl) / 2, Rp / 4 + Rl / 1.3), the tip taking at most 20 % (≤ 1.25 · Rl / 2), and at most 5 MPa on the concrete | NBR 6122 (bored piles), Décourt-Quaresma |
| Piles sized | Hand-dug *brocas* (20, 25 or 30 cm, 3 to 6 m, dry soil only) and deep CFA (*hélice contínua*, 30 to 50 cm, 6 to 20 m, allowed below water table); selector prefers options meeting `s ≤ 15 mm` | Usual practice & NBR 6122 |

The foundation study (`foundation_study`) takes the column loads with the ground beams, and the walls on strip footings, and compares:

- **footings**: isolated footings (A = 1.05 · N / σadm, at least 60 cm, height max(25 cm, (B − 20 cm) / 3)) and strip footings, not advised on soft soil (N̄ < 5) or when they would cover more than half the footprint (the bounding rectangle of walls and columns); a water table above the base + 30 cm is flagged;
- **raft** (*radier*): a 15 cm slab with edge beams; mean pressure 1.05 · ΣN / A + 3.75 kPa against `20 · min(N̄[0.5, 3 m], N̄[0.5, 1.5·Beq])`, catching both shallow and deep soft strata, not advised below N̄ = 3;
- **bored piles & CFA piles with ground beams**: the pile that takes the least concrete while meeting the 15 mm settlement limit, with at most three per column (cap length `3d + side` for two piles), and piles at most 2.5 m apart under the strip walls.

It recommends the viable option that takes the least concrete. Checked by `the_footing_pressure_follows_the_mean_blow_count_in_the_bulb`, `decourt_quaresma_matches_a_hand_calculation`, `brocas_stay_above_the_water_table_and_within_six_metres`, `good_soil_recommends_footings_and_soft_soil_rules_them_out`, `the_study_picks_footings_on_firm_soil_brocas_on_soft_top_and_deep_piles_under_water`, `elastic_settlement_matches_hand_calculation` and `the_survey_sets_the_soil_pressure_of_the_structure`.

### Presumed soil profile (no survey yet)

At an early design stage, regional geology or an adjacent survey may suggest what ground conditions to investigate before an SPT is available. `src/domain/soil/presumed.rs` turns such a qualitative profile, layers with a likelihood (*provável*, *possível*, *possível em profundidade*), into conservative calculation values. A presumed profile is **never evidence**: it only ever makes the calculations safer, and a survey always takes precedence.

| Soil type (`solo`) | N (usual, near surface) | γ kN/m³ | φ' | TAS L/m²·dia | Collapsible |
| --- | --- | --- | --- | --- | --- |
| `argila_arenosa_vermelha` (porous red sandy clay) | 3–6 | 16 | 26° | 40 | yes |
| `areia_argilosa_vermelha` (porous red clayey sand) | 3–8 | 17 | 28° | 40 | yes |
| `argila_silto_arenosa` | 4–8 | 17 | 24° | 40 | no |
| `argila_siltosa` | 3–6 | 16.5 | 22° | 20 | no |
| `solo_concrecoes_lateriticas` | 6–15 | 18 | 30° | 40 | no |
| `alteracao_arenito_basalto` (saprolite) | 15–40 | 19 | 32° | 20 | no |
| `argila_mole` | 1–3 | 15 | 18° | 20 | no |
| `areia` (fine to medium) | 4–10 | 18 | 30° | 60 | no |

| Quantity | Rule |
| --- | --- |
| Allowable pressure | `σ = 20 · N_low` of the weakest layer near the surface (probable or possible), rounded down to 10 kPa, **never above the 100 kPa** Trazo assumes without a survey |
| Applied | `definir_solo_provavel` lowers the structure's soil pressure to it only when there is no survey and no evidence behind a higher value; it never raises it |
| Earth pressure | the heaviest γ and the weakest φ' of the shallow layers (used by pools) |
| Sewage absorption | the lowest TAS of the probable layers for design; the lowest of all shallow layers is reported as the possible worst; the percolation test decides (NBR 13969 Annex A) |
| Collapsible soil | porous red lateritic soils may collapse when soaked: a yellow *Solo colapsível* check while shallow footings or strip footings remain, plus care in the pool and septic checks |

The ranges are the conservative ends of the current regional references (Teixeira & Godoy for N, NBR 7229/13969 practice for TAS: about 40 L/m²·dia in sandy or silty clays, 20 in compact clays). A *Solo provável (sem sondagem)* verdict stays yellow until a survey replaces it. Checked by `a_red_porous_profile_is_weaker_than_the_survey_free_default_and_collapsible`, `applying_a_presumed_profile_only_lowers_a_pressure_nothing_backs` and `a_presumed_profile_never_allows_more_than_the_safe_default`.

## In-ground swimming pools

A room named *Piscina* (or with an explicit spec from `configurar_piscina`) is an in-ground reinforced-concrete pool (`src/domain/pool.rs`; defaults: 1.40 m deep, 15 cm walls and floor, 2.5 kN/m² at the edge). Its walls are concrete in the ground: they leave the masonry panel and lintel checks, the wall foundations and the global stability screening, and are checked here per metre of wall:

| Check | Rule |
| --- | --- |
| Full pool, no backfill | `M = γw·H³/6`, `V = γw·H²/2`, γw = 10 kN/m³ |
| Empty pool, earth at rest | `K0 = 1 − sin φ'` (presumed soil, or φ' = 25°, γ = 18 kN/m³); `M = K0·γ·H³/6 + K0·q·H²/2`; with groundwater the submerged weight plus water; q = edge surcharge, +10 kN/m² when a foundation or the lot boundary is inside the excavation's influence zone |
| Section | cantilever fixed in the floor, `Md = 1.4·M`, μ = Md/(0.85 fcd d²) ≤ 0.295, d = t − 3.5 cm; As = max(ULS, service σs ≤ 160 MPa for watertightness, 0.15 % per face, NBR 6118 Table 17.3); shear `V_Rd1 = τRd·k·(1.2 + 40ρ1)·d` (NBR 6118 §19.4.1); at least 12 cm; the thinnest wall that passes is reported |
| Floor | water + slab + walls spread over the outer area ≤ σadm |
| Flotation | with a survey water table, or when site information reports water emerging at the surface (level at the surface): `1.1·U ≤ 0.9·G`; unknown groundwater is yellow |
| Foundations nearby | NBR 6122, foundations at different levels: a footing (base 1.0 m), timber post (0.6 m), strip footing (0.5 m) or pile cap whose piles stop above the pool bottom + 0.5 m is inside the zone when its clearance to the outer face is less than `(excavation − base)·tan α`, α = 60° from the vertical in weak soil (N < 10), 45° otherwise. Yellow: build the pool first, backfill in compacted layers, or put those foundations on piles below the pool |
| Lot boundary | clearance less than `excavation·tan α`: yellow, shore the trench and warn the neighbour |
| Durability | fck below 25 MPa is yellow (NBR 6118 Table 7.1, CAA II) |

The result lists the required safety measures: waterproofing and the 72 h tightness test, treated construction joints, anti-entrapment suction (NBR 10339), a fence with a self-closing gate, non-slip edges, NBR 5410 §9.2 electrics, and, in collapsible soil, a compacted soil-cement base and a leak-detection drain. The filter flow for a six-hour turnover is reported as usual practice. Checked by `the_wall_matches_a_hand_calculation` (H = 1.40 m: water 4.57, soil 6.17 kN·m/m), `a_thin_deep_wall_fails_and_names_the_thickness_it_needs`, `groundwater_makes_an_empty_pool_float_and_a_footing_nearby_is_in_the_zone` and `a_collapsible_presumed_soil_adds_its_care_and_weak_soil_widens_the_zone`.

## Septic tank and soakaway

Where there is no public sewer, `projeto_hidraulico` → `configurar_fossa` sizes the septic tank and the soakaway (`src/domain/plumbing/septic.rs`):

| Quantity | Rule | Source |
| --- | --- | --- |
| People | residents (given, or two per bedroom) + frequent guests | — |
| Volume | `V = 1000 + N·(C·T + K·Lf)` L; C = 160 / 130 / 100 L/person·day (high / medium / low standard), Lf = 1 | NBR 7229:1993 Table 1 |
| Detention T | 1.00 day up to 1500 L/day, then 0.92, 0.83, 0.75, 0.67, 0.58 and 0.50 above 9000 L/day | Table 2 |
| Sludge K | 94 / 65 / 57 days for one year between cleanings (coldest month ≤ 10, 10–20, > 20 °C), +40 days per extra year | Table 3 |
| Shape | useful depth 1.20–2.20 m up to 6 m³, 1.50–2.50 m to 10 m³, 1.80–2.80 m above; prismatic with width ≥ 0.80 m and length 2–4 × width, or cylindrical 1.10 m ≤ D ≤ 2H | Table 4, §5 |
| Distances | 1.50 m from buildings, lot limits and soakaways (red below); Trazo asks 3.0 m from a soakaway to foundations in collapsible soil (yellow); 3 m from trees and the public water network and 15 m from wells are listed in the result | NBR 7229 §5.1 |
| Soakaway | `A = Q/TAS`, per soakaway `A = π·D²/4 + π·D·H` (bottom + wall below the inlet); H rounded up to 10 cm; deeper than 6 m is red (use more soakaways or infiltration trenches); bottom 1.50 m above the water table when it is known | NBR 13969:1997 |
| TAS | the percolation test when given; otherwise the presumed soil's (yellow: the test decides), or 20 L/m²·dia | NBR 13969 Annex A |

Checked by `the_tables_match_nbr_7229`, `eight_people_of_medium_standard_need_about_three_thousand_litres` (N = 8: 2560 L) and `a_tested_absorption_rate_sizes_the_soakaway_and_distances_are_measured` (26 m², D = 1.50 m → H = 5.2 m).

## Timber roofs

Timber roofs (`src/domain/roof/`, #114) support **mono-pitch (*meia-água*)**, **gable (*duas águas*)** and **hip (*quatro águas*)** geometries over a plan rectangle with configurable perimeter **overhangs (*beirais*, 0–1.50 m)**: tiles on battens (*ripas*), on rafters (*caibros*), on purlins (*terças*) along the eaves, on main beams (*vigas*), **wall plates (*frechais*)**, 4-panel **Howe pitched timber trusses (*tesouras*)** and 4 diagonal **hip rafters (*espigões*)**. Fibre-cement and metal sheets rest on the purlins directly.

| Quantity | Rule | Source |
| --- | --- | --- |
| Tiles | saturated weight 0.50 kN/m² (ceramic, concrete), 0.18 (fibre-cement 6 mm), 0.10 (metal); usual minimum slope 30 / 30 / 15 / 10 %; gauge 35 / 32 cm; sheets span at most 1.69 m (fibre-cement) and 2.0 m (metal) between purlins | Manufacturers' usual values |
| Dead load | tiles (+ 0.10 kN/m² of battens and rafters only for tile roofs, zero for sheet roofs) on the surface, divided by cos θ for the projection; + 0.15 kN/m² of ceiling unless the roof is exposed; + each piece's own weight (apparent density) | NBR 6120 |
| Live load | 0.25 kN/m² on the horizontal projection | NBR 6120 (roofs without access) |
| Timber | hardwood classes C20–C60 (Table 9: fc0,k 20–60 MPa, fv0,k 4–8 MPa, Ec0,m 9,500–24,500 MPa) and Conifer C20 for *Pinus elliottii* (Table 8: fc0,k 20 MPa, fv0,k 4 MPa, Ec0,m 3,500 MPa, ρ = 500 kg/m³) | NBR 7190:1997, tables 8 & 9 |
| Design strength | fd = kmod · fk / γw, kmod = 0.70 · 1.0 · 0.80 = 0.56 (long-term, roof service class 1–2, second grade; 0.448 for exterior posts in class 3–4 with kmod2 = 0.80), γw = 1.4 (bending, compression) and 1.8 (shear) | NBR 7190 |
| Bending and shear | simply supported under 1.4 (g + q): σ = M / W ≤ fc0,d, τ = 1.5 V / (b h) ≤ fv0,d; battens take the normal load component; purlins (*terças*) are checked in **biaxial bending** (`σx/fc0,d + kM·σy/fc0,d ≤ 1` and `kM·σx/fc0,d + σy/fc0,d ≤ 1`, `kM = 0.5`, NBR 7190 §7.3.4) with resultant deflection `√(δx² + δy²)` | NBR 7190 |
| Deflection | 5 (g + 0.2 q) L⁴ / (384 Ec0,ef I), Ec0,ef = kmod · Ec0,m, within L / 200 (L along the slope for rafters and beams) | NBR 7190 |
| Sections | the lightest that passes: battens 5 × 1.5 or 5 × 2.5; rafters 5 × 6 to 6 × 12; purlins 6 × 12 to 10 × 25; wall plates (*frechais*) 6 × 12 to 12 × 20; beams and hip rafters (*espigões*) 6 × 16 to 15 × 30 cm | Commercial sizes |
| Trusses (*tesouras*) | automatic on gable/hip roofs (optional on mono-pitch): symmetric 4-panel Howe truss solved by exact Method of Joints (`N_top = 3/8·Wd/sinθ` compression, `N_bot = 3/8·Wd/tanθ` tension, `N_diag = 1/8·Wd/sinθ` compression, `N_kp = Wd/4` tension) with NBR 7190 Perry–Robertson buckling (`λ ≤ 140`) and net-section tension (`0.85·A`, `γ_wt = 1.8`) | Statics + NBR 7190 |
| Overhangs & uplift | overhang cantilever bending `M = 1.4·(g+q)·oh²/2` checked on rafters/beams; NBR 6123 uplift (`Cpe = −1.20` open mono-pitch, `−0.80` closed gable/hip, `−1.50` overhang edge) vs. `0.9·G` yields net design uplift and anchor tension per support | NBR 7190 + NBR 6123 |
| Main beams | at the columns found on the high and low edges (within 35 cm), more added so none is farther apart than the spacing set (3 m by default); each carries its tributary width | — |
| Supports | each beam end, (g + q) · (run + 2·oh) / 2, is a point load on the column under it (within 35 cm), else on the concrete beam under it (within 25 cm); a roof load is never multiplied by the *floors* setting | — |

*Ajustar as paredes ao telhado* gives the walls under the roof its height at their ends (#145): mono-pitch walls slope linearly, gable walls peak at the central ridge, and hip roofs slope down to all four perimeter edges. Checked by `the_slope_and_heights_follow_the_high_side`, `beams_line_up_with_the_columns_and_fill_wide_gaps`, `a_beam_matches_the_hand_calculation`, `the_gourmet_roof_is_framed_and_bears_on_the_columns`, `gable_and_hip_roofs_size_howe_trusses_wall_plates_hip_rafters_overhangs_and_uplift` and `an_assistant_roofs_the_gourmet_area_and_the_columns_take_it`. Remaining limitation: the 1 kN concentrated maintenance point load and custom metal truss connector plates still require detailing by the roof designer.

### Timber posts (*mourões*) and timber beams

A roof beam end with no concrete column or beam under it bears on a timber post (`src/domain/timber_posts.rs`) within 35 cm, or on a timber beam along the roof edge that spans from post to post (simply supported; each load shared by statics, P·b/L and P·a/L). The posts take part in lining up the roof beams. Round posts when width = depth (A = πd²/4, I = πd⁴/64), square otherwise; the post height is the roof height over it.

| Check | Rule | Source |
| --- | --- | --- |
| Slenderness | λ = L0 / i, L0 = the post height (braced at the top by the roof), at most 140 | NBR 7190:1997, 7.5 |
| Short post (λ ≤ 40) | σNd = 1.4 (Ngk + Nqk) / A ≤ fc0,d | NBR 7190 |
| Medium and slender posts | σNd / fc0,d + σMd / fc0,d ≤ 1, Md = Nd · ed, ed = (h/30 + L0/300 + ec) · FE / (FE − Nd), FE = π² Ec0,ef I / L0² | NBR 7190 |
| Creep (λ > 80) | ec = (h/30 + L0/300) · (exp(φ Ngq / (FE − Ngq)) − 1), φ = 0.8, Ngq = Ngk + 0.2 Nqk | NBR 7190 |
| Lateral wind | p = 1.3q from the project wind settings acts over the exposed width of the top-braced post: Fw = p·b·L0 and propped moment Mw,k = p·b·L0²/8, amplified by the second-order P–Δ factor `FE/(FE − Nd)` (NBR 7190 §7.5.4/7.5.5) and added to the axial/buckling use; exterior posts use `kmod2 = 0.80` (moisture class 3–4) | NBR 6123 + NBR 7190 interaction |
| Timber beam | 6 × 12 to 12 × 30 cm: σ = 1.4 M / W ≤ fc0,d, τ = 1.5 · 1.4 V / (b h) ≤ fv0,d, the deflections of each load (P b (L² − b²)^1.5 / (9√3 L E I)) and of the own weight added, within L / 200 | NBR 7190 |
| Base | square concrete block, B ≥ 40 cm and D ≥ 60 cm in 5 cm steps; stabilizing gravity uses `0.9·dead_kn + block_weight` (excluding live load) and overturning includes base shear lever arm `Mbase = Mw + Fw·D`, checking `σmax ≤ σadm` and no soil tension (`6·Mbase/(Nstab·B) ≤ 1`); design anchor tension = `1.4·Mw/(0.8·d)` | Preliminary stability + NBR 7190 durability |

The post/eave-beam catalogue accepts a certified C20/C30/C40/C60 lot or *Pinus elliottii*, eucalipto-citriodora (*Corymbia citriodora*), itaúba (*Mezilaurus itauba*), cumaru (*Dipteryx odorata*) and jatobá (*Hymenaea* spp.). Named species use a deliberately conservative preliminary floor—C20 for pine and C30 for the listed hardwoods—but do not certify the delivered lot: its grading and mechanical class still have to be specified and verified. The listed species are cross-checked against the [Forest Service/LPF database](https://lpf.florestal.gov.br/pt-br/bd-madeiras-brasileiras) and the official [LPF timber housing reference](https://www.gov.br/florestal/pt-br/assuntos/laboratorio-de-produtos-florestais/publicacoes/livros/livros-editados-pelo-lpf/habitacao-popular-em-madeira.pdf/@@download/file).

All exterior posts and eave beams must be marked as preservative-treated for the intended use class, even when the species is known as naturally durable; the steel anchor keeps every post clear of soil. An untreated member fails the durability traffic light. The project stores the species/class and treatment with backward-compatible migration from the old `post_timber` class field. Checked by `timber_species_have_stable_keys_and_conservative_classes`, `treatment_defaults_true_and_old_class_projects_migrate`, `a_short_post_is_checked_in_plain_compression`, `a_slender_post_pays_for_buckling_and_creep`, `lateral_wind_adds_bending_to_the_axial_post_check`, `the_gourmet_posts_carry_the_low_edge_of_the_roof` and `timber_posts_carry_the_low_edge_of_a_roof`.

## Wind

`src/domain/wind.rs` applies NBR 6123 to what an open-sided building such as a gourmet area adds to a closed house: walls taller than the storey and a roof the wind can get under.

| Quantity | Rule | Source |
| --- | --- | --- |
| Dynamic pressure | q = 0.613 · Vk² N/m², Vk = V0 · S1 · S2 · S3; V0 from the isopleth map (45 m/s while the city is unknown, #160), S1 = S3 = 1 by default | NBR 6123, 4.2 and 5 |
| S2 | b · Fr · (max(z, 5 m) / 10)^p with b, Fr and p of the terrain category (I to V, III by default) and the building class (A ≤ 20 m, B 20–50 m, C > 50 m), z the top of the wall or roof | NBR 6123, tables 1 & 2 |
| Tall-wall columns | a column standing in a wall taller than the storey (+ 20 cm) takes w = 1.3 · q · (its share of the wall); 1.3 is the net coefficient of a wall of an open-sided building | NBR 6123 (walls, dominant openings) |
| Tall-wall masonry | one-way out-of-plane flexure between proposed reinforced-concrete intermediate ties and a crown beam, with the lowest listed flexural tensile strength; walls without end columns, a continuous base or without a local opening check fail; every opening in a tall wind-loaded wall also receives a preliminary grouted vertical concrete jamb (*montante grauteado*) sized for `w = 1.3·q·(0.5·L_open + 0.30 m)` | NBR 16868-1, Tables 2–3 and Annex E |
| Top condition | propped by the roof when its main beam bears on the column, or when the column stands between two of the roof's supports on one concrete beam line (a side-wall bond beam under a mono-pitch roof, `a_side_wall_column_tied_by_the_bond_beam_is_braced_by_a_mono_pitch_roof`), and only when at least two roof supports reach footings or pile caps over bored piles and the declared design resistance of the entire lateral bracing path exceeds the demand; then M = w H² / 8, otherwise the column is a cantilever with M = w H² / 2 | — |
| Column & footing check | bending across the wall, Md = 1.4 M, `d = h − 5 cm`, μ = Md / (0.85 fcd b d²) ≤ 0.295 (x/d ≤ 0.45), steel per face Md / (z fyd); when a footing exists under the column, Trazo also checks base eccentricity `e = M_base / (0.9·N_col) ≤ B/3` and peak wind soil pressure `σmax ≤ 1.30·σadm` | NBR 6118 + NBR 6122 |
| Roof uplift | (−Cpe + Cpi) · q with Cpe = −1.0 (conservative for one slope) and Cpi = +0.8 when a side is open (a beam end on a post or on nothing), else +0.2 for closed buildings | NBR 6123, 6.2.5 |
| Anchorage & bolts | net 1.4 · uplift − 0.9 · g; when positive, each beam end is anchored for it over its share of the roof, tiles are tied, and ASTM A307 / SAE 1020 anchor bolts (`fu = 400 MPa`, `γa2 = 1.35`) are sized under combined uplift + wind shear `(Nd/NRd)² + (Vd/VRd)² ≤ 1.0` | NBR 8681 + NBR 8800 §6.3.3 |
| Roof bracing & tie rod | 1.4 times the sum of the top reactions (3/8 of each propped column's lateral load) and the projected wind force on the roof's high-to-low vertical face, with a preliminary 45° CA-50 X-bracing diagonal tie rod sized for `N_diag = √2 · F_d`. The entered `lateral_bracing_kn` must be a verified design resistance of the complete roof-plane → connections → vertical supports → foundation path; it defaults to absent | Conservative preliminary load path `contraventamento_barra_mm` lets Trazo compute the declared resistance from the specified bar, `F_Rd = n·As·fyd/√2`. |
| Global wind screening & soil sliding | Each structurally independent block of the site (columns and posts tied by beams, roofs, timber eave beams or room walls; free-standing boundary walls, pool walls and open sides belong to none) is screened on its own, and each direction reports the governing block; walls count as founded on their ground beams and strip footings, and pile caps count as grounded supports. ±X and ±Y: F = 1.3 q H · projected facade width, M = FH/2; stabilizing moment is 0.9 times explicit permanent weights less 1.4 times roof suction about the leeward support edge, against 1.4 M; soil sliding safety factor `FS = μ·(0.9·G − 1.4·U) / W_k ≥ 1.50` using conservative concrete-to-soil friction `μ` (0.30–0.55 by soil allowable pressure); without founded supports the check fails | NBR 6123 + NBR 8681 + NBR 6122 |
| Second-order indicator | α = H√(Nk/EIeq) compared with α1 = 0.2 + 0.1n for n ≤ 3; EIeq sums cantilever-column stiffness in the wind direction at the highest level with a deliberately reduced 0.4 EcsIc. The service drift F H³/(3 EIeq) is compared with the internal H/850 limit | NBR 6118:2023 §15.5.2; conservative screening assumption |

The α check is a conservative indicator for the short, sometimes asymmetric structures in Trazo, not a complete classification of movable/fixed nodes. NBR 6118 limits γz to structures with at least four storeys, so Trazo does not apply γz to its 1–3 storey scope. All suggested tie rods, anchor bolts, grouted jambs and footing wind checks are preliminary sizing aids; final connection detailing and foundation design remain the licensed engineer's responsibility. [NBR 6118:2023 §15.5](https://ikigai.eco.br/download/nbr-6118.pdf); [NBR 6123:2023 §4.3.3](https://normadedesempenho.com.br/wp-content/uploads/2024/01/NBR-6123-2023.pdf).

Checked by `the_pressure_follows_nbr_6123`, `a_tall_wall_column_is_propped_by_the_roof_or_stands_as_a_cantilever`, `roof_bearing_alone_cannot_brace_the_wall_or_pass_global_stability`, `roof_bracing_needs_two_grounded_supports_and_enough_capacity`, `columns_on_bored_piles_are_grounded_like_columns_on_footings`, `a_tall_wall_gets_wind_and_bond_beams_with_balanced_lateral_load`, `tall_wall_wind_fails_without_base_or_when_openings_interrupt_the_panel` and `soil_sliding_bracing_tie_anchor_bolts_and_footing_wind_match_hand_calculations`. For the gourmet area (4.30 m wall, V0 = 35 m/s, category III), the 14 cm column across the wall is accepted as propped only after the roof's verified lateral path is entered.

## Electrical installation

| Calculation | Rule | Source |
| --- | --- | --- |
| Lighting load | 100 VA for the first 6 m², plus 60 VA per whole 4 m² beyond | NBR 5410:2004, 9.5.2.1.2 |
| Outlets per room | 1 per 3.5 m of perimeter in kitchens and service areas, 1 per 5 m elsewhere, at least 1 in bathrooms and balconies | NBR 5410:2004, 9.5.2.2.1 |
| Outlet power | 600 VA for the first three in wet rooms, 100 VA otherwise | NBR 5410:2004, 9.5.2.2.2 |
| Breaker | smallest standard rating ≥ circuit current | — |
| Wire | smallest section whose capacity (copper, PVC 70 °C, method B1, 30 °C) ≥ breaker — 2 loaded conductors for single-phase branch circuits, 3 loaded conductors for 2F+N / 3F+N service entrances and QDC feeders (table 46); at least 1.5 mm² for lighting and 2.5 mm² for outlets | NBR 5410:2004, tables 36, 46 & 6.2.6.1.1 |
| Voltage drop | ΔV% = 2 · ρ · Σ(L·I) / (S · V) · 100 (or √3 · ρ · L · I / (S · V_ll) · 100 for 3F+N feeders), ρ = 1/56 Ω·mm²/m; wire raised until ≤ 4 % | NBR 5410:2004, 6.2.7.1 |
| RCD | 30 mA on circuits of wet areas (including bathroom lighting), garages and outdoor areas | NBR 5410:2004, 5.1.3.2.2 |
| Conduit fill | ≤ 53 % for one conductor, 31 % for two, 40 % for three or more; standard sizes DN 20 through DN 75 | NBR 5410:2004, 6.2.11.1.6 |
| Demand | lighting and general outlets by the table of their installed kVA (0.86 up to 1 kVA … 0.24 above 10 kVA); specific-use circuits by their count (1.00 for one or two … 0.38 from 24); per-phase entrance and QDC demand currents apply general and specific demand factors separately so high-current TUEs are never diluted | Usual utility tables for dwellings |
| Supply and entrance | single/two/three-phase from the demand; main breaker from the demand current on the most loaded phase; feeder from the 2- or 3-loaded-conductor wire table; earth from NBR 5410 table 58 | Utility standard (see below) |
| Phase balancing | largest circuit first, each on the least loaded phase (two-pole circuits on the least loaded pair) | — |
| Electrical shopping list (#124) | per-conduit horizontal length + vertical drops (`|wall_height - height_m|` for ceiling runs, `height_m` for floor runs) + 25 cm slack per box / 50 cm inside boards + configurable waste (default 10 %), grouped by wire section and NBR 5410 §6.1.5.3.2 colour (phase black/red/white, neutral light blue, return yellow/grey, earth green/yellow), conduit nominal diameter & run type, 4×2″ wall / 4×4″ ceiling boxes, DIN board modules with 30 % reserve (§6.5.4.7), Curve B/C breakers, 30 mA RCDs (§5.1.3.2.2) and Class II SPDs (§6.3.5.2) | NBR 5410:2004, 5.1.3.2.2, 6.1.5.3.2, 6.3.5.2, 6.5.4.7 |

Checked for #124 by `sample_house_shopping_list_matches_manual_takeoff_within_five_percent`, `single_room_exact_hand_calculation_for_wires_boxes_and_breakers` and `mcp_returns_electrical_shopping_list_by_section_and_colour`.

| Lighting calculation (#125) | Lumen Method: room index `K = 2·S / (hm·P)` (clear interior polygon, `hm = wall_height − 0.75 m`), utilization factor `Fu` interpolated from CIE direct-LED photometric table (`70/50/20`, `50/30/10`, `30/10/10`), maintenance factor `Fd` (default 0.80), required flux `Φ_req = Em·S / (Fu·Fd)` and maintained illuminance `E_calc = Φ_inst·Fu·Fd / S` against room targets (100 lx circulation/garage, 150 lx living/bedroom, 200 lx bathroom/dining, 300 lx kitchen/service, 500 lx office) | ABNT NBR ISO/CIE 8995-1:2013 |

Checked for #125 by `worked_example_office_matches_lumen_method_hand_calculation`, `worked_example_underlit_kitchen_turns_red_and_recommends_luminaires`, `every_room_in_sample_house_shows_lighting_level_and_plan_marks` and `mcp_computes_and_configures_room_lighting_levels`.

| Photovoltaic pre-sizing (#126) | Monthly horizontal irradiation (`HSP`, kWh/m²·day) from INPE Atlas Solar / CRESESB for 27 bundled city profiles (conservative 4.20 kWh/m²·day fallback when city is unset); offsettable target subtracts ANEEL availability cost (30/50/100 kWh for mono/bi/tri); `P_kWp = E_day / (HSP·PR·f_orient)` with conservative `PR = 0.78`; roof-plane packing prioritises North planes (`f ≈ 1.03`), then East/West (`~0.92`), then South (`~0.76`) with 35 cm edge setback; inverter sized for `FDI = P_dc/P_ac ≤ 1.25`, AC breaker/cable per NBR 5410, roof load `0.15 kN/m²` (~15 kg/m²), refused above 75 kW AC (microgeneration limit) | INPE/CRESESB · ABNT NBR 16690 · Lei 14.300 |

Checked for #126 by `worked_example_sao_paulo_400kwh_matches_cresesb_hand_calculation`, `fortaleza_generates_more_than_curitiba_and_gable_roof_prefers_north_plane` and `mcp_presizes_photovoltaic_system_for_project_city`.

| Multi-board short-circuit & selectivity (#127, B09) | Simplified IEC 60909 / NBR 5410 §5.3.5 impedance summation (`Z_tr = (Z%/100)·V_ll²/S`, service drop, entrance cable, QDG→QDC feeders and hot 70 °C terminal circuits) giving `Icc3φ`, `Icc1φ` at each board (`QDG`/`QDC1…`) vs. breaker `Icn` (`3 / 4.5 / 6 / 10 / 15 kA`), adiabatic PVC copper thermal withstand (`k = 115 A·√s/mm²`, 10 ms), minimum end-of-line magnetic trip (`5·In` Curve B / `10·In` Curve C), cumulative `ΔV_feeder + ΔV_terminal ≤ 4 %` (§6.2.7.1) and upstream/downstream breaker selectivity (`In_up/In_down ≥ 1.6` thermal, magnetic limit `Is`, §5.3.6) | IEC 60909 · ABNT NBR 5410:2004, 5.3.5, 5.3.6, 6.2.7.1 · NBR NM 60898 |

Checked for #127 by `worked_example_short_circuit_matches_iec_60909_hand_calculation`, `main_board_with_sub_board_models_attenuated_icc_selectivity_and_cumulative_drop` and `mcp_evaluates_sub_boards_short_circuit_and_breaker_selectivity`.

| Earthing & simplified SPDA risk (#129) | Dwight's vertical rod equation `R1 = ρ/(2πL)·(ln(4L/d)−1)` with mutual-interference reduction factor `Kn` for Copperweld rods (Ø16 mm × 2.40 m, spacing ≥ 3 m, minimum 3 rods, target `Ra ≤ 25 Ω`, conservative `ρ = 300 Ω·m` when unmeasured), BEP & buried `#25 mm²` / conduit `#16 mm²` / bonding `#6–25 mm²` conductors (NBR 5410 Tables 51 & 58), TT mandatory 30 mA RCD check; simplified NBR 5419-2:2015 loss-of-human-life risk `R1 = RA + RB + RU + RV` vs. `RT = 10⁻⁵/year` from `Ng = 0.04·Td^1.25`, collection area `Ad = L·W + 2(3H)(L+W) + π(3H)²`, `Cd` (Table A.1), `Nd`, `Nl` and recommended SPDA level (`NP IV–I`), refused above `H = 15 m` | ABNT NBR 5410:2004 §6.4 · ABNT NBR 5419-2:2015 |

Checked for #129 by `worked_example_dwight_earthing_matches_hand_calculation_and_sizes_rods`, `worked_example_nbr5419_collection_area_and_risk_distinguish_urban_vs_hilltop` and `mcp_computes_and_configures_earthing_and_spda_risk`.

| Structured cabling & telecom (T-42) | Star-topology horizontal cabling from 19" telecommunications racks (FD/AT) to RJ45 data outlets, voice outlets and ceiling PoE Wi-Fi APs over shared 3D `RunKind::CableTray` and `RunKind::Cable` segments (`src/domain/telecom.rs`). Shortest-path 3D length over drawn runs (or 3D orthogonal Manhattan fallback with ceiling-plenum tray elevation + service slack) checked against **ABNT NBR 14565 §8.3 / Table 5** limits: copper (`Cat5e`/`Cat6`/`Cat6A`) permanent link `≤ 90.0 m`, channel `≤ 100.0 m`, combined patch + work-area cords `≤ 10.0 m`; optical fiber `≤ 300 m` (OM3), `≤ 400 m` (OM4) and `≤ 2000 m` (OS2). Sizes 19" patch panels (12/24/48p with spare reserve), horizontal cable organizers, optical DIOs, switches and commercial EIA-310 rack heights (`6U–44U`), verifies cable tray fill `≤ 50 %` and telecom conduit fill `≤ 40 %` (§10.2 / TIA-569), flags unshielded UTP parallelism `< 50 mm` from power circuits (§10.3), and enforces 0.90 m front rack access clearance (§7.3) | ABNT NBR 14565:2019 · ABNT NBR 16264 · EIA-310 · ANSI/TIA-569 |

Checked for T-42 by `worked_example_1_nbr14565_copper_permanent_link_and_channel`, `worked_example_2_nbr14565_90m_violation_alerts_red_and_fiber_resolves`, `rack_patch_panel_port_budget_and_u_sizing`, `tray_fill_above_50_percent_flags_red`, `casa_terrea_auto_generation_3d_routing_csv_and_svg_succeed`, and `mcp_telecom_generates_points_routes_3d_configures_and_validates_90m_limit`.

| Advanced electrical (T-40) | **Power trays** (`trays.rs`): a `CableTray` run whose system names the power installation, or with circuits assigned, carries those circuits or, with none assigned, every circuit whose 3D route runs along it (parallel, within the tray's width + 30 cm and 60 cm of its height, for ≥ 0.5 m). The circuits' capacity takes the grouping factor of NBR 5410 Tabela 42 (bunched: 1.00, 0.80, 0.70, 0.65, 0.60, 0.57, 0.54, 0.52, 0.50 for 1–9, 0.45 to 12, 0.41 to 16, 0.38 beyond; single layer on a perforated tray 1.00 … 0.72; on a solid tray 1.00 … 0.70), and the load schedule raises each wire until `Iz·f ≥ In` (§5.3.4.1); fill = conductors' outside area (phase, neutral, earth) over the tray's section, against an adopted 40 % (NBR 5410 sets none for trays; Trazo uses its conduit limit for three or more conductors, §6.2.11.1.6). **3D circuits** (`routes.rs`): each device's cable from its serving board along the conduit tree, climbing to the ceiling run (wall height − 5 cm) or the floor run (5 cm) and dropping to the device's height. **Editable boards** (`boards.rs`): per circuit a description, a commercial breaker (the wire follows it; under the circuit's current is red), its curve (B, C, D; a pump's motor on curve B is yellow) and pinned phases (balanced first); per board a name, DIN modules (breaker poles + reserves + DRs + main breaker + DPS), spare positions (Tabela 59: 2 up to 6 circuits, 3 to 12, 4 to 30, 15 % beyond), the DPS (§5.4.2) and shared DRs, which must cover every wet-area circuit at 30 mA (§5.1.3.2.2) and are warned when their load passes their rating. **Connections**: feeders between boards (one per board, no loops, never into the main board), supply of equipment by a circuit (a pump of the plumbing model adds its motor's apparent power `cv·735.5/(0.80·0.80)` VA, or the power given) and control links | ABNT NBR 5410:2004 · IEC 60364-5-52 Table B.52.17 |

Checked for T-40 by `nbr_5410_tabela_42_and_tabela_59`, `circuits_run_in_3d_from_the_board_through_their_conduits`, `a_power_tray_groups_its_circuits_and_the_schedule_raises_the_wires`, `trays_find_their_circuits_along_the_3d_routes_and_data_trays_stay_out`, `an_edited_board_applies_breakers_phases_and_its_checks`, `residual_current_groups_must_cover_wet_circuits_at_30_ma`, `a_pump_supplied_by_a_circuit_loads_it_with_its_motor` and `mcp_edits_boards_trays_and_connections`.

The regional utility profiles (`src/domain/utility_profiles.rs`: Generic NBR 5410, Enel SP LIG-BT 12ª ed., CPFL GED-13, CEMIG ND 5.1, COPEL NTC 901100) use explicit per-utility residential demand tables and service-entrance thresholds (no hidden scale multipliers) and carry a `UtilityStandardCitation` (standard, edition, tables and local-bulletin verification note) surfaced in the UI, single-line diagram and MCP `quadro_de_cargas` (B21). Because utilities publish periodic technical bulletins (*comunicados técnicos*), designers should still confirm the active local revision before submitting a connection request.

## Comfort and performance (NBR 15575)

| Simulation | Method and normative limits | Source |
| --- | --- | --- |
| Sun path and shadows (#130) | Spencer (1971) Fourier series for solar declination `δ` and Equation of Time `EoT` combined with local East-North-Up (ENU) solar unit vectors (`E = −cos δ·sin ω`, `N = cos φ·sin δ − sin φ·cos δ·cos ω`, `U = sin φ·sin δ + cos φ·cos δ·cos ω`), resolving site latitude/longitude (`SiteClimate` or `Georeference`) and True North (manual override → `Project::true_north_deg()` → `NorthArrow` note `rotation_deg` → default top-north). Projects 3D wall, multi-storey room, pitched/skeleton roof and mass heights onto the ground plane (`throw = z / tan α`, capped at 15 m/m for grazing angles < 0.5°), computes union shadowed area and lot shading percentage on an adaptive grid, evaluates exterior facade direct-sun incidence and solstice hours, and summarises the four reference moments (21 June and 21 December at 09:00 and 15:00) | Spencer (1971) · Duffie & Beckman · ABNT NBR 15575 |

Checked for #130 by `solar_position_hits_known_equinox_and_solstice_altitudes`, `north_arrow_and_georeference_rotate_shadow_direction`, `shadows_on_lot_cover_june21_and_december21_at_9h_and_15h` and `mcp_estudo_solar_configures_shadows_and_returns_solstice_moments`.

| Thermal performance (#131) | ABNT NBR 15220-2 layer-by-layer `R_T = R_si + ΣR_i + R_se` (`R_si = 0.13` walls, `0.17` roofs descending, `0.10` ascending; `R_se = 0.04`), `U = 1 / R_T`, `C_T = Σ(e·ρ·c)`, thermal delay `φ` (Eq. B.2) and solar factor `FS_o = 100·U·α·R_se`, using NBR 15220-2 Tables B.1/B.3/D.3 properties for hollow ceramic & concrete blocks, mortars, gypsum, mineral wools, EPS/PIR, air cavities (`0.16` vertical, `0.21`/`0.61` horizontal high/low emissivity) and roof tiles/ceilings. Checked against NBR 15575-4 Tables 11–12 (`U ≤ 2.5` in ZB 1–2; `U ≤ 3.7` for `α ≤ 0.6` or `2.5` for `α > 0.6` in ZB 3–8; `C_T ≥ 130 kJ/(m²·K)` in ZB 1–7, exempt in ZB 8) and NBR 15575-5 Table 14 (`M / I / S` tiers for roofs by ZB 1–8 and `α`, with `FV = 1.17` for ventilated attics in ZB 8) | ABNT NBR 15220-2 · NBR 15220-3 · NBR 15575-4 · NBR 15575-5 |

Checked for #131 by `ceramic_hollow_block_passes_nbr_15575_in_zb3_while_drywall_fails_thermal_capacity`, `exposed_fibercement_roof_fails_and_ceiling_with_reflective_foil_passes_intermediate`, `dark_facade_tightens_u_limit_in_zb3_to_zb8` and `mcp_desempenho_termico_evaluates_and_configures_walls_and_roof_by_zone`.

| Natural lighting & ventilation (#132) | Geometric exterior-window attribution per room (probing both wall normals at `±(t/2 + 0.15 m)` against `Project::room_at`, supporting continuous exterior walls shared across adjacent rooms and open balconies), computing `ΣA_light / A_floor` and effective ventilation `Σ(A_window·f_vent) / A_floor` using `RoomRules::window_vent_factors` (NBR 15575 Anexo D defaults: sliding 0.50, basculante/maxim-ar 0.70, casement 0.90, tilt-turn 0.85, fixed 0.00), cross-ventilation detection (≥ 2 openable exterior orientations separated by ≥ 45°), feeding `codes::checks::room_findings` (#73) directly | ABNT NBR 15575-1 · COE-BR municipal codes |

Checked for #132 by `every_room_computes_lighting_ventilation_ratios_and_cross_ventilation`, `continuous_exterior_wall_shared_by_two_rooms_attributes_each_window_correctly`, `ramps_doors_and_rooms_light_ventilation_surface_in_safety_summary` and `mcp_iluminacao_ventilacao_reports_every_room_and_toggles_plan_badges`.

| Acoustic estimate (#133) | Preliminary airborne & impact insulation estimate: wall surface mass `m'' = Σ(e·ρ)` → empirical mass law `R_w = 20·log10(m'') − 3` (calibrated to NBR 15575-4 Table G.1) + double-leaf/mineral-wool cavity bonus, composite facade `R_w,comp = −10·log10((A_wall·10^(−Rw/10) + ΣA_o·10^(−Rw,o/10))/A_total)` (ISO 12354-3) minus field flanking deduction (`K = 3–4 dB`) checked against NBR 15575-4 Noise Classes I/II/III (`20/25/30 dB` M, `25/30/35` I, `30/35/40` S) and party walls (`45/50/55 dB`); floor slabs (`Solid` 2400 kg/m³ or `Ribbed` 62% mass + screed) checked for airborne `D_nT,w` (`≥ 45/50/55 dB`, Table 2) and Cremer impact `L'_nT,w = 164 − 35·log10(m'') − ΔL_w + 2` (`≤ 80/65/55 dB`, Table 3) with resilient floating screed and acoustic ceiling reductions | ABNT NBR 15575-3 · NBR 15575-4 · ISO 12354-3 |

Checked for #133 by `facade_window_reduces_composite_insulation_and_acoustic_glazing_recovers_class_iii`, `floating_screed_and_acoustic_ceiling_improve_floor_to_superior_nbr_15575`, `thermoacoustic_double_wall_beats_standard_hollow_masonry` and `mcp_desempenho_acustico_evaluates_walls_and_floors`.

| Energy use & PV offset (#134) | Bottom-up 12-month residential model across four end uses: appliances (detected from plan `FixtureKind` & extra TUEs + PROCEL residential baseline), lighting (from #125 Lumen Method watts × room-class daily hours × Southern Hemisphere daylight seasonality), water heating (synced with #119 `Heater`: electric shower power × ZB cold-water seasonal factor; gas LPG `Q/(η·12.8 kWh/kg)` & P13 cylinders; solar thermal fraction from monthly HSP + electric backup) and inverter split HVAC modulated by NBR 15220 ZB 1–8 cooling season. Runs a 2-year steady-state ANEEL REN 1000 / Lei 14.300 credit-banking balance against #126 12-month PV generation and availability fee (`30/50/100 kWh/month`), reporting PV offset %, BRL savings, EUI (`kWh/(m²·year)`) and avoided CO₂ (`0.075 kg CO₂/kWh`, MCTI SIN) | PROCEL/EPE · INPE/CRESESB · ANEEL REN 1000 · Lei 14.300 · MCTI |

Checked for #134 by `energy_estimate_breaks_down_appliances_lighting_water_heating_and_pv_offset`, `adding_ac_increases_summer_hvac_consumption_in_hot_zones` and `mcp_estimativa_energia_returns_12_month_balance_and_pv_offset`.

## Construction quantities

`construction_takeoff` (active floor), `construction_takeoff_all_floors` and `construction_takeoff_with_options` (`src/domain/quantities.rs`) consolidate the construction takeoff for the active floor or across every floor in the project:

| Quantity | Rule |
| --- | --- |
| Net wall area | axis length × the wall's mean height (the storey height unless the wall has its own top, #145; a sloped top averages its two ends), less each opening's width × height, up to the top over it |
| Blocks per m² | 1 / ((block length + joint) × (block height + joint)), each wall with its own masonry |
| Half blocks | one every other course at each wall end (each end at its own height) and at each jamb (courses = height / (block height + joint), rounded) |
| U-blocks (*canaletas*) | broken down into top-course bond beams (`bond_beam_u_blocks`, along the slope of a sloped top, replacing its blocks) and lintels/sills (`lintel_u_blocks`); `u_blocks_with_waste` applies the waste percentage from *Quadros* (or MCP override) |
| Whole blocks | net area × blocks per m² − half blocks / 2 − top-course U-blocks; waste from *Quadros* (10 % by default) |
| Lintels and sills | a lintel over each door and window and a sill under each window, labelled with its opening schedule code (`P1`, `J1`, …), clear span and 30 cm bearing each side (`width + 2 × 0.30 m`) |
| Laying mortar | net area × (1 − blocks per m² × block length × block height) × block width, + 10 % |
| Plaster | both faces of the net area, at the masonry's plaster thickness, + 10 % on the volume |
| Grout fill (*graute*) | `0.55 × block width × block height × total U-block length × 1.10` (+ 10 % waste) for bond beams, lintels and sills |
| Finishes | per room (`room_finish_quantities`, `src/domain/finishes.rs`): floor + 10 %, skirting less door/open-span widths, net wall area using each enclosing wall's real height (`wall.mean_height`) and + 10 % waste, ceiling, NBR 9575 waterproofing allowance (floor + perimeter upturn 90 cm in bathrooms/wet areas or 30 cm otherwise when enabled) and room finish specifications |

The takeoff can be placed directly on ABNT sheets via `ScheduleConfig::show_quantities_schedule` (`build_quantities_schedule`, *Quadro de Quantitativos de Obra*), exported as an A3 landscape printable vector sheet (`takeoff_sheet_svg`, SVG/PDF) or UTF-8 BOM CSV (`takeoff_csv_for`), and queried via MCP `quantitativos`. Checked by `the_takeoff_matches_a_manual_takeoff_within_2_percent`, `each_kind_of_masonry_is_totalled_on_its_own_and_exports`, `multi_floor_takeoff_consolidates_all_floors_finishes_and_renders_sheet_svg` and `multi_floor_quantities_and_sheet_exports_work_via_mcp`. Axis lengths count each corner twice, which the waste allowance covers.

## Applicability limits

Each method holds only within a range of buildings (`src/domain/limits.rs`). Outside it Trazo refuses to size, says why and points to a professional, rather than showing numbers that look trustworthy and are not.

| Limit | Value | Scope | Why |
| --- | --- | --- | --- |
| Storeys carried | at most 3 (real floors with structure, or the *floors* setting) | whole structure | The column rule ignores slenderness and frame action, and wind becomes significant |
| Storey height | at most 4.0 m for an ordinary storey; wall top at most 6.0 m for the separate tall-wall wind model | whole structure | Above either limit the simplified checks need a separate design |
| Live load | at most 5.0 kN/m² | whole structure | Beyond it the use is not residential or office (storage, industry) |
| Beam span | at most 7.0 m | that beam span | The L/10–L/12 height rule and simple-support analysis lose accuracy on long spans |
| Smaller slab span | at most 6.5 m | that slab | The thickness tables end there |
| Soil for footings | at least 100 kPa | each footing | Soft soils need a soil survey and possibly deep foundations or a raft |
| Electrical demand | at most 75 kVA | service entrance | Above it the utility requires a dedicated transformer |

These values are conservative choices for houses and small buildings, not values from a standard. The traffic light ([#101](../ROADMAP.md#implementation-log)) shows a refused element in red as *Fora dos limites*, with no sizing numbers.

## Validation suite

The beam reference tests live in [`crates/engineering/tests/beam_validation.rs`](../crates/engineering/tests/beam_validation.rs). The desktop validation tests live in `src/domain/validation.rs`. CI runs both on Windows, Linux and macOS with `cargo test --workspace`.

| Test | Reference | Expected | Tolerance |
| --- | --- | --- | --- |
| `aisc_case_1_simple_beam_uniform_load` | AISC Manual table 3-23, case 1 | M = wL²/8; Δ = 5wL⁴/384EI | 0.1 % |
| `aisc_case_7_simple_beam_central_point_load` | AISC table 3-23, case 7 | Δ = PL³/48EI | 0.1 % |
| `aisc_case_29_two_equal_spans_uniform_load` | AISC table 3-23, case 29 | M_B = −wL²/8; R = 3/8, 10/8 wL; M+ = 9wL²/128; Δ = wL⁴/185EI | exact; Δ 0.5 % |
| `three_equal_spans_uniform_load_coefficients` | Standard coefficients for three equal spans (beam tables in the AISC Manual and in Hibbeler, *Structural Analysis*) | M_B = −0.100wL²; R = 0.400, 1.100 wL; M+ = 0.080 and 0.025 wL² | exact |
| `aisc_case_31_two_equal_spans_central_point_loads` | AISC table 3-23, case 31 | M_B = −3PL/16; R_A = 5P/16; R_B = 11P/8 | exact |
| `yield_lines_give_the_classic_tributary_areas` | 45° yield lines (NBR 6118:2023, 14.7.6.1) | square: ¼ per edge; 6 × 4 m: ⅓ per long edge, ⅙ per short edge | 1e-6 |
| `branson_inertia_follows_nbr_6118_17_3_2_1_1` | NBR 6118:2023, 17.3.2.1.1 | Mr; I_eq = Ic below Mr and Branson's interpolation above | 1e-9 |
| `eccentric_footing_pressure_follows_the_middle_third_rule` | Middle-third rule | σmax = N/A·(1 + 6e/B); FS = B/2e | 1e-9 |
| `punching_at_the_column_face_follows_nbr_6118_19_5_3_1` | NBR 6118:2023, 19.5.3.1 | τSd/τRd2 | 1e-9 |
| `bar_geometry_and_mass_match_the_physical_section` | Circular bar geometry and 7,850 kg/m³ steel density | Ø10 area and Ø10/Ø12.5 linear masses | 0.3 % |
| `flexural_steel_matches_the_existing_branson_input` | Same rectangular ULS model used for cracked-section stiffness | beam `As` agrees between both calculation paths | 1 % |
| `generated_house_has_reinforcement_and_a_balanced_schedule` | Internal equilibrium and minimum/detail selection rules | all four element families emitted; supplied steel ≥ required; schedule mass closes | exact |
| `nbr_6118_bond_anchorage_and_lap_lengths_match_hand_calculation` | NBR 6118:2023 §9.3–9.5 (C25, CA-50 Ø10) | `fbd` good/poor (`η2 = 0.7`), `lb`, hooked `lb,nec` (`α1 = 0.7`), lap `l0` | 0.002 MPa / 2 mm |
| `diameter_summary_reconciles_with_schedule_and_commercial_bars` | CA-50 diameter summary & commercial 12 m bar rounding (+10% waste) | summary mass closes with schedule; `bars_12m = ceil(1.10·L/12)` | exact |
| `reinforcement_detail_svg_is_valid_svg_with_all_sections` | A3 landscape schematic detailing sheet | valid SVG (`usvg`) with beam/column/footing/slab panels, Branson B12 note and CA-50 table | exact |
| `concentrated_load_flows_from_slab_to_beams_columns_and_footings` | Equilibrium and the declared local slab model | added column reactions equal the point load; beam moment, local moment and punching are present; unsupported case is red | 1e-6 kN |
| `a_load_directly_on_a_beam_skips_the_slab_local_check` | Direct footprint/beam intersection | point load enters the beam without a fictitious slab punching check | exact |
| `loads_are_conserved_from_the_slabs_to_the_columns` | Equilibrium | Σ column loads = slabs + beams + columns' own weight | 0.5 % |
| `loads_are_conserved_across_floors` | Equilibrium | ground column = its own floor's load + the column above | 1e-9 |
| `gourmet_area_reference_project_computes_end_to_end_in_ci` | Reference semi-open gourmet pavilion (`examples/area-gourmet.json`, #150) | SPT survey, ground beams + strip footings, boundary balance beams, 4.30 m wall + sloped gables, treated Cumaru posts + eave beams, exposed 34 % mono-pitch roof, NBR 6123 wind/sliding/bolts/ties, combinations, steel schedule, traffic lights and review PDF | end-to-end |

Further checks live next to their modules: `nbr_5410_minimums_for_lighting_and_outlets`, `circuits_are_sized_with_breaker_then_wire`, `demand_factors_follow_the_usual_tables` (which includes a voltage-drop example) and `conduits_are_sized_by_the_fill_limits`.

## Known limitations

- **Materials catalogue (#135):** standard concrete mix recipes (C20: 315 kg/m³ cement, 0.62 m³ sand, 0.84 m³ gravel; C25: 360 / 0.58 / 0.82; C30: 410 / 0.56 / 0.80) and mortar recipes (laying 1:2:8, plaster 1:2:6, grout 1:2:2) follow ABNT NBR 12655 / TCPO / SINAPI reference figures and are fully editable per project; real site batching must be validated with local aggregates and lab mix design (*traço experimental*).
- **Stage shopping list, SINAPI cost estimate, schedule and NR-18 safety (#136, #87, #137, #138, #139):** commercial conversions round up to the code pack's standard packaging (50 kg cement bags, 20 kg lime bags, 12 m CA-50 bars, 100 m wire rolls, 50 m conduit coils, 6 m PVC bars, 18 L paint cans). Reference unit prices and SINAPI crew productivities are parametric estimates for small residential works and must be replaced with local quotes or the state's official SINAPI CSV before committing funds. CPM schedules enforce ABNT NBR 14931 minimum 7-day wet curing and 21-day slab/beam shoring waits; NR-18/NR-10/NR-35 checklists and permit notes (ART/RRT, *alvará*, CNO/INSS, *habite-se*) never replace a licensed professional or site safety officer.

- Beams are analysed on pinned supports; frame action with the columns arrives with #94.
- Columns are sized for axial load with a position factor; no slenderness or biaxial bending check.
- Solid-slab tables assume four simply supported edges. Edge fixity, openings, torsion reinforcement and compatibility between adjacent panels still require the licensed engineer's model; lattice slabs require manufacturer data.
- Wind, earthquake and load combinations beyond the simplified ones are not considered (#105).
- Regional values (utility profiles, soil classes, demand tables) are typical, not site-specific (B21, #140).
- The applicability limits are conservative choices, not values from a standard; a professional may well design beyond them with other methods.
- Reinforcement is a preliminary review estimate traced to NBR 6118:2023, not an executive fabrication drawing: openings, construction joints, bend deductions, congestion in bar intersections and any NBR 6118:2026 clause-by-clause audit still require a licensed engineer (ART/RRT) (#110).
- Concentrated loads use a conservative nearest-edge slab distribution; dynamic equipment, pedestals and detailed plate behaviour still require professional analysis (#113).
