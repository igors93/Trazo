# Code review register

This register records defects found by reviewing the code after the 0.4.0 release. Each finding was checked against the code before it was recorded; the entry says what was confirmed and, where the reported cause differed from the code, what the real defect is. File and line references describe the code at the time of review (commit `6ad4f2f`) and may have moved.

Findings keep their number for life. When one is fixed, its row in the summary changes from ⬜ to ✅ and its **Status** line records the fix: `✅ Fixed: <what changed>; regression test <name>`, as in the [roadmap's bug assessment](../ROADMAP.md#bug-assessment). The fixing commit names the finding in its subject, for example `(review 1.1)`. Findings already in the [comfort and performance bug register](bug-register.md) keep their `BUG-` number; close them in both places.

**Severity:** **Critical** crashes Trazo or loses work through normal use · **High** gives a wrong engineering or coordination result, or weakens security · **Medium** gives a misleading or incomplete result with a workaround · **Low** cosmetic or rare.

## Summary

| # | Severity | Area | Finding | Status |
| --- | --- | --- | --- | --- |
| 1.1 | Critical | Generative design | `clamp(2.6, 2.5)` panics when the maximum span is 2.5 m | ✅ |
| 1.2 | Critical | Generative design | `clamp(2.8, max_span)` panics in the linear layout below 2.8 m | ✅ |
| 1.3 | High | Generative design | The buildable envelope is widened to 4 × 5 m beyond the lot | ✅ |
| 1.4 | Medium | Generative design | Rooms that fail to be created are still scored | ✅ |
| 1.5 | High | Generative design | Requested rooms can silently disappear from an option | ✅ |
| 2.1 | Medium | Built-in assistant | Remote providers receive only the last message | ✅ |
| 2.2 | Medium | Built-in assistant | Remote replies cannot call tools | ✅ |
| 2.3 | Medium | Built-in assistant | Chunked HTTP responses are not decoded | ✅ |
| 2.4 | High | Built-in assistant | API keys are passed on the `curl` command line | ✅ |
| 2.5 | Medium | Built-in assistant | The HTTPS request body is passed on the command line | ✅ |
| 3.1 | Medium | Point clouds | E57 import draws a 50-point envelope, read without page CRCs | ✅ |
| 3.2 | Medium | Point clouds | PLY integer properties are accepted but never read | ✅ |
| 3.3 | Low | Point clouds | Unparsable tokens shift the columns of ASCII PLY, XYZ and PTS | ✅ |
| 3.4 | High | Point clouds | Coordinates are cut to `f32` before any local origin | ✅ |
| 4.1 | Medium | 3D clash detection | Only the active floor is analysed (reported cause corrected) | ✅ |
| 4.2 | High | 3D clash detection | Room slabs are tested as their bounding boxes | ✅ |
| 4.3 | High | 3D clash detection | Walls are not part of the clash model | ✅ |
| 4.4 | Medium | 3D clash detection | Beams not supported by two columns are skipped | 🟡 |
| 4.5 | Medium | 3D clash detection | Fixed heights that differ from the 3D view | 🟡 |
| 5.1 | Critical | LAN collaboration | Every edit sends and replaces the whole project | ✅ |
| 5.2 | High | LAN collaboration | Stale revisions are not refused | ✅ |
| 5.3 | High | LAN collaboration | Simultaneous lock requests leave both peers as owners | ✅ |
| 5.4 | High | LAN collaboration | Sessions listen on all interfaces without authentication | ✅ |
| 5.5 | Medium | LAN collaboration | Incoming messages and queues have no size limit | ✅ |
| 5.6 | Medium | LAN collaboration | Sending blocks under a shared lock with no write timeout | ✅ |
| 5.7 | High | LAN collaboration | A message that pauses for 120 ms is truncated and dropped | ✅ |
| 6.1 | Medium | MCP dry-run | A simulation changes the undo and redo history | ✅ |
| 6.2 | High | MCP dry-run | A simulation runs file, tab and history side effects for real | ✅ |
| 6.3 | High | MCP files | File paths are not confined to Trazo's folder | ✅ |
| 7.1 | High | 3D space frame | Fixed 18 kN nodal and 12 kN/m beam loads | ✅ |
| 7.2 | High | 3D space frame | Every storey uses the active floor's height | ✅ |
| 7.3 | High | 3D space frame | Beams the project does not have are added silently | ✅ |
| 7.4 | High | 3D space frame | The active floor's columns and beams are repeated on every storey | ✅ |
| 7.5 | High | 3D space frame | Every member gets the concrete modulus | ✅ |
| 7.6 | Medium | 3D space frame | The analysis is solved again on every frame of the window | ✅ |
| 8.1 | High | Python plugins | No timeout; the plugin runs on the interface thread | ✅ |
| 8.2 | High | Python plugins | Cutting the error preview at byte 200 can panic | ✅ |
| 8.3 | High | Python plugins | `python -I` is not a security sandbox | 🟡 |
| 9.1 | Medium | Georeference and sun | The north arrow ignores its rotation (BUG-001) | ✅ |
| 9.2 | Medium | Georeference and sun | A second city leaves the georeference behind (BUG-002) | ✅ |
| 9.3 | Medium | Georeference and sun | Photovoltaic orientation ignores true north (BUG-003) | ✅ |
| 9.4 | Medium | Georeference and sun | Photovoltaic orientation assumes the southern hemisphere (BUG-003) | ✅ |
| 9.5 | Low | Georeference and sun | Lighting uses the project ceiling height (BUG-005) | ✅ |
| 10.1 | Medium | Fire hydrants | The report states two jets whatever was calculated | ✅ |
| 10.2 | High | Fire hydrants | The pressure check never compares the available pressure | ✅ |
| 11.1 | Low | 3D export | Each fragment is exported with its first vertex's material | ✅ |
| 12.1 | Medium | 7D assets | A 24-month warranty is invented for every asset | ✅ |
| 12.2 | Low | 7D assets | At most 24 assets per run, from every fixture kind | ✅ |
| 13.1 | High | Model protection | The independent cross-check vanishes with real upper floors | ✅ |
| 13.2 | Medium | Model protection | Any non-empty text is accepted as evidence | ✅ |

## 1. Generative design

### 1.1 — A 2.5 m maximum span panics

- **Severity:** Critical
- **Location:** `src/domain/generative/mod.rs:284`, `:322`
- **Confirmed:** `max_span = brief.max_span_m.clamp(2.5, 6.5)` allows 2.5 m, and the band packer then calls `raw_depth.clamp(2.6, max_d.min(max_span))`. `f64::clamp` panics when the minimum exceeds the maximum. Both the *Vão máx.* field of the explorer (`src/app/ui/whatif.rs:476`, range 2.5–6.5 m) and MCP `design_generativo` (`src/app/mcp_tools/protection.rs:276`) accept 2.5 m, and the first strategy always runs, so any span below 2.6 m closes Trazo.
- **Proposed fix:** Validate the brief before generating (span, lot, setbacks and room minimums compatible), refuse with an explanation, and never call `clamp` with bounds that can cross.
- **Status:** ✅ Fixed: `generate_options` checks the brief first and refuses a span below the 2.60 m narrowest band, or a value that is not a number, with the reason, which the explorer and MCP `design_generativo` show; the band depth's upper bound can no longer drop below its lower bound, and the explorer's span field starts at 2.60 m; regression test `a_span_below_the_narrowest_band_is_refused_instead_of_panicking`.

### 1.2 — The linear layout panics below a 2.8 m span

- **Severity:** Critical
- **Location:** `src/domain/generative/mod.rs:383-384`
- **Confirmed:** `LinearSplitWing` computes both wing widths with `.clamp(2.8, max_span)`; a span from 2.6 m to 2.8 m passes 1.1 and panics here.
- **Proposed fix:** Skip the strategy, with a reason, when its minimum wing width cannot fit the span.
- **Status:** ✅ Fixed: the linear layout is left out when the span is below its 2.80 m wing, and `generate_options` returns a `GenerativeRun` whose `left_out` names each strategy left out and why; MCP `design_generativo` reports them as `deixadas_de_fora` and the explorer lists them; regression test `the_linear_layout_is_left_out_when_its_wings_do_not_fit_the_span`.

### 1.3 — The buildable envelope is widened beyond the lot

- **Severity:** High
- **Location:** `src/domain/generative/mod.rs:277-283`
- **Confirmed:** `bx1 = (lot_width - side_setback).max(bx0 + 4.0)`, `by1 = (lot_depth - rear_setback).max(by0 + 5.0)` and `env_w`/`env_d` force at least 4 × 5 m, and the setbacks themselves are cut to 30 % and 40 % of the lot. A lot or setbacks that leave less room still receive options. Scoring later sets `setbacks_ok = false` (`:526-528`), but the option is ranked, shown and can be applied.
- **Proposed fix:** Use the real envelope, and report that the brief does not fit instead of generating options outside it.
- **Status:** ✅ Fixed: the explorer lays rooms out in the real lot less its setbacks (no 4 × 5 m minimum, no cut setbacks) on a terrain of the lot's own size; a brief whose setbacks are negative or leave no buildable area is refused, and a strategy with any room outside the area is left out naming the room and the area's size; regression test `options_stay_inside_the_lot_less_its_setbacks`.

### 1.4 — Rooms that fail to be created are still scored

- **Severity:** Medium
- **Location:** `src/domain/generative/mod.rs:439-448`
- **Confirmed:** `let _ = project.add_room(...)` discards the error, while the room's centre goes into `room_centers` (used by the adjacency score) and its edges into the structural axes and span measurement.
- **Proposed fix:** Handle the result; drop or repair the option when a room cannot be created, and score only rooms that exist.
- **Status:** ✅ Fixed: each room is created through `add_polygon_room` with its result checked (a side under 0.50 m included); an option with a room that cannot be created is discarded and listed in `left_out` with the room and the reason, so no score counts a missing room; regression test `an_option_whose_room_cannot_be_created_is_discarded_not_scored`.

### 1.5 — Requested rooms can disappear from an option

- **Severity:** High
- **Location:** `src/domain/generative/mod.rs:385-414`
- **Confirmed:** In the linear layout a room that does not fit the remaining depth is skipped (`if y_left + d <= by1 + 0.05`). Nothing checks afterwards that every requested room is present, so a three-bedroom brief can yield a two-bedroom option with a good score.
- **Proposed fix:** Check the option against the brief and mark it ineligible, with the missing rooms named, when any is absent.
- **Status:** ✅ Fixed: every layout is checked against the brief, counting repeated names, and a layout that lacks a requested room is left out with the missing rooms named, so no option is offered without them; regression test `a_layout_that_drops_a_requested_room_is_left_out`.

## 2. Built-in assistant

### 2.1 — Remote providers receive only the last message

- **Severity:** Medium
- **Location:** `src/app/assistant.rs:159-185`, `:366-384`
- **Confirmed:** `call_remote_llm` sends the system context and the latest prompt only; `assistant.messages` is kept for display. "Now make that bedroom larger" loses its referent.
- **Proposed fix:** Send the recent conversation (bounded by size) with each request.
- **Status:** ✅ Fixed: the assistant keeps a transcript of what the remote model was told and answered, and each request sends its latest turns up to 24,000 characters (the newest always), opening with a person's turn; a question that failed is not sent twice, and *Limpar conversa* clears the transcript; regression test `remote_requests_carry_the_recent_conversation`.

### 2.2 — Remote replies cannot call tools

- **Severity:** Medium
- **Location:** `src/app/assistant.rs:196-217`
- **Confirmed:** The reply parser reads only text (`/choices/0/message/content`, `/content/0/text`); no tools are offered and `tool_calls`/`tool_use` are ignored. Only the local mode and explicit `/tool` commands run MCP tools, so a remote model can describe an edit but not make it.
- **Proposed fix:** Offer the tool catalogue, run returned tool calls through `run_mcp_tool` (with the access mode), and send the results back until the model answers.
- **Status:** ✅ Fixed: each request carries the MCP server guidance, the current project summary and the tools `tools/list` offers (the essential set in essential mode, only reading tools in read-only mode), in each provider's format; OpenAI `tool_calls` and Anthropic `tool_use` replies are run on the interface thread through `run_mcp_tool` (access mode, validation, undo and AI highlight included), shown in the chat, and their results sent back until the model answers in text, at most 8 rounds per message; arguments that are not a JSON object are refused; regression tests `remote_tool_calls_and_results_use_each_providers_format`, `remote_replies_are_read_with_their_tool_calls`, `the_built_in_assistant_runs_the_tools_a_remote_model_calls` and `a_local_model_calls_a_tool_and_answers_over_http` (a local server asks for `criar_comodo` over chunked HTTP, the room is created and the result goes back).

### 2.3 — Chunked HTTP responses are not decoded

- **Severity:** Medium
- **Location:** `src/app/assistant.rs:220-271`
- **Confirmed:** The plain-HTTP client sends `HTTP/1.1`, reads to EOF and splits headers at the first blank line without decoding `Transfer-Encoding: chunked` or checking the status line. A local server that answers chunked returns chunk sizes inside the JSON, and parsing fails.
- **Proposed fix:** Use a complete HTTP client, or at least request `HTTP/1.0` and decode chunked bodies.
- **Status:** ✅ Fixed: the plain-HTTP client reads the response as bytes and parses the status line and headers, decodes `Transfer-Encoding: chunked` (with chunk extensions) or cuts the body at `Content-Length`, refuses truncated bodies, and reports a non-2xx status with the provider's error message (`{"error": {"message"}}` or Ollama's `{"error": "…"}`); regression test `http_responses_are_read_by_status_length_and_chunks`.

### 2.4 — API keys are passed on the `curl` command line

- **Severity:** High
- **Location:** `src/app/assistant.rs:273-294`
- **Confirmed:** `Authorization: Bearer <key>` and `x-api-key: <key>` are `curl` arguments. Process command lines can be read by other processes of the same user on Windows and by every user on Linux (`/proc/<pid>/cmdline`).
- **Proposed fix:** Use an in-process HTTPS client, or give `curl` its headers through standard input (`-K -` / `-H @-`).
- **Status:** ✅ Fixed: the headers that carry the key (and Anthropic's version header) go to `curl` in a configuration read from standard input (`-K -`), quoted for curl's syntax and written from a separate thread; the command line no longer holds the key; regression test `the_api_key_never_reaches_the_curl_command_line`.

### 2.5 — The HTTPS request body is passed on the command line

- **Severity:** Medium
- **Location:** `src/app/assistant.rs:293`, `:366-371`
- **Confirmed (found during this review):** The whole request, including the JSON plan summary sent as system context, goes to `curl` as `--data-raw`. Windows limits a command line to 32,767 characters, so HTTPS requests fail once the plan summary grows past that size, and the project data is exposed like the key in 2.4.
- **Proposed fix:** Send the body through standard input (`--data-binary @-`) or an in-process client.
- **Status:** ✅ Fixed: the body goes to `curl` as `data-raw` in the configuration read from standard input, with the headers; the command line holds only fixed options and the URL whatever the project's size (checked with a 100 KB body carrying accents, quotes and backslashes, received byte for byte); regression test `the_request_body_never_reaches_the_curl_command_line`.

## 3. Point clouds

### 3.1 — E57 import draws a 50-point envelope

- **Severity:** Medium
- **Location:** `src/io/pointcloud.rs:554-611`
- **Confirmed:** The importer reads only `cartesianBounds` from the XML section and draws a 5 × 5 × 2 lattice inside them; no scan points are read. The import message does say an envelope was loaded and suggests converting to LAS/PLY/XYZ, but the 0.4.0 changelog lists E57 among the imported formats. In addition, the XML is read from its physical offset for its logical length without removing the 4-byte CRC that ends each 1,024-byte E57 page, so the bounds themselves can be corrupted.
- **Proposed fix:** Read E57 binary sections and point records (with page CRCs), or name the feature an envelope preview everywhere it is offered.
- **Status:** ✅ Fixed: `src/io/pointcloud/e57.rs` reads the paged file checking each page's big-endian CRC-32C, parses the XML section (CDATA, entities, empty elements, namespaced fields), and decodes every scan's compressed-vector packets as a stream: `Float`, `Integer` and bit-packed `ScaledInteger` fields, Cartesian or spherical coordinates, invalid-state points skipped, colours scaled from their range, and each scan's pose applied; unsupported codecs are refused. Checked against libE57Format's reference files (`bunnyDouble`, `bunnyInt32`, `ColouredCubeFloat`, `ColourRepresentation`, `bad-crc`, `ZeroPoints`), which give their declared counts and bounds; regression tests `e57_points_are_read_from_their_compressed_vectors` and the opt-in `reads_the_libe57format_reference_files` (`TRAZO_E57_SAMPLES`).

### 3.2 — PLY integer properties are accepted but never read

- **Severity:** Medium
- **Location:** `src/io/pointcloud.rs:408-456`
- **Confirmed:** `prop_size` accepts `char`, `short`, `int`, `uint`, `int8`, `int16`, `int32` and `uint32`, but `read_val` decodes only `float`, `double`, `uchar` and `ushort`; a binary PLY with integer coordinates imports with every point skipped.
- **Proposed fix:** Decode every type the header accepts (signed and unsigned, 8 to 32 bits).
- **Status:** ✅ Fixed: the binary reader decodes every type `prop_size` accepts: `char`/`int8`, `uchar`/`uint8`, `short`/`int16`, `ushort`/`uint16`, `int`/`int32`, `uint`/`uint32`, `float` and `double`; regression test `binary_ply_reads_every_integer_type_its_header_accepts`.

### 3.3 — Unparsable tokens shift the columns of ASCII files

- **Severity:** Low
- **Location:** `src/io/pointcloud.rs:388-403` (ASCII PLY), `:277-281` (XYZ/PTS)
- **Confirmed:** `filter_map(|s| s.parse::<f64>().ok())` drops a token that does not parse, so the following values move to the wrong property and colours or coordinates are swapped. The XYZ/PTS reader also splits on commas, so a file written with decimal commas (`812,45`) has every number split in two.
- **Proposed fix:** Parse by position and reject the line when a required field does not parse; detect decimal commas before splitting.
- **Status:** ✅ Fixed: ASCII PLY reads each property by position, dropping a vertex whose coordinate does not parse and only the colour when a colour does not; XYZ/PTS lines are read by position and rejected when any field does not parse, and the decimal comma is recognised (`;` separators, or space-separated fields without a decimal point); regression test `ascii_columns_keep_their_position_and_decimal_commas`.

### 3.4 — Coordinates are cut to `f32` before any local origin

- **Severity:** High
- **Location:** `src/io/pointcloud.rs:166-177`
- **Confirmed:** `VoxelAccumulator::push` converts `x`, `y`, `z` to `f32` as they arrive. At UTM northings near 7,000,000 m an `f32` resolves only 0.5 m, so a georeferenced survey loses its centimetre precision.
- **Proposed fix:** Keep `f64` until a local origin (the project base point or the cloud's first point) is subtracted, then convert for rendering.
- **Status:** ✅ Fixed: points are placed in double precision before becoming `f32`, by a placement chosen from the first point: survey coordinates within 20 km of the project's base point go through its georeference (`to_internal`), so the cloud meets the model; coordinates within 10 km of the origin stay as they are; any others are shifted by a whole-metre origin, with a note asking to georeference the project. The cloud records its `CloudPlacement`, and a point without colours of its own takes the height tint of its placed level; regression test `survey_coordinates_keep_their_precision_and_meet_the_georeferenced_model`.

## 4. 3D clash detection

### 4.1 — Only the active floor is analysed

- **Severity:** Medium
- **Location:** `src/domain/clash3d.rs:405`, `:531`
- **Reported cause not confirmed; real defect recorded:** Floors keep their elements apart and only the active floor's are in `project.fixtures`, `runs`, `rooms`, etc. (`src/domain/floors.rs:160-200`). `collect_clash_solids` therefore sees one floor, all in local coordinates, so the `0.0` base of `RunGeom::of` matches columns, slabs and openings and runs of different floors are never compared at the same height. The real defect is that elements of other floors, risers crossing between storeys and the slab between them are never checked, and columns use `project.wall_height` instead of the active floor's height.
- **Proposed fix:** Collect every floor at its absolute elevation (as the 3D view does), report clash coordinates in absolute height, and use each floor's own height.
- **Status:** ✅ Fixed: clash solids are collected from every floor snapshot and translated to its absolute elevation, with the floor's own ceiling height; regression test `clashes_include_inactive_storeys_at_absolute_elevation`.

### 4.2 — Room slabs are tested as their bounding boxes

- **Severity:** High
- **Location:** `src/domain/clash3d.rs:504-525`, `:653-656`
- **Confirmed:** Every room becomes an axis-aligned box around its polygon, and the pair test is OBB against OBB only. A pipe outside an L-shaped slab but inside its bounding box is reported as a clash; open-air rooms get a slab too.
- **Proposed fix:** Use the box only as a broad phase and confirm against the slab polygon extruded by its thickness, for rooms that have a slab.
- **Status:** ✅ Fixed: the room box is only a broad phase; exact SAT checks the pipe or other solid against the polygon's extruded triangles at slab thickness, omits shaft triangles like the 3D view and skips uncovered rooms; regression test `l_shaped_slab_uses_its_polygon_and_uncovered_rooms_have_no_slab`.

### 4.3 — Walls are not part of the clash model

- **Severity:** High
- **Location:** `src/domain/clash3d.rs:552-630`
- **Confirmed:** Architecture contributes opening volumes and stair headroom only; wall bodies are not solids. A pipe running through a wall is not reported, while one crossing a door opening is.
- **Proposed fix:** Add walls with their openings as voids, and tell an allowed crossing (sleeve, shaft) from an interference.
- **Status:** ✅ Fixed: each wall (curtain walls aside) becomes solid pieces between its openings, with sill and head pieces under and over windows and arc walls by segments, at the wall's own height. A run is a wall clash only when its axis passes through the wall from face to face, a penetration that needs a sleeve; conduits and pipes embedded in the masonry or ending in it, fixtures and boards on walls, and the structure walls bear on are not; regression tests `wall_body_clashes_with_pipe_but_explicit_gap_is_void`, `only_runs_that_pass_through_both_wall_faces_need_penetration` and `runs_embedded_in_a_wall_or_ending_in_it_are_not_wall_clashes`.

### 4.4 — Beams not supported by two columns are skipped

- **Severity:** Medium
- **Location:** `src/domain/clash3d.rs:487-490`
- **Confirmed:** Beam ends are looked up in `col_centers` only (columns and timber posts). A beam resting on another beam (`BeamSupport::Beam`) is left out.
- **Proposed fix:** Resolve beam ends from the structural model, including beam-on-beam supports.
- **Status:** 🟡 Implemented, awaiting focused tests: clash solids use the structural `beam_endpoints` resolver for column and beam supports; the 3D view now resolves beam supports on each storey's own data, including inactive storeys. Regression tests `secondary_beams_supported_by_beams_enter_the_clash_model` and `beam_on_beam_supports_are_visible_on_inactive_storeys` are prepared.

### 4.5 — Fixed heights that differ from the 3D view

- **Severity:** Medium
- **Location:** `src/domain/clash3d.rs:405-482`
- **Confirmed:** Plumbing equipment is centred at 0.45 m, boards and racks at 1.45 m (±0.35 m), footings at −0.35 m and columns span `project.wall_height`; the 3D view draws plumbing at 0.38 m, racks 1.80 m tall from the floor and columns at the floor's own height (`src/domain/view3d/build.rs:810-875`). The clash model is not the model shown.
- **Proposed fix:** Build clash solids from the same 3D geometry the view uses.
- **Status:** 🟡 Implemented, awaiting focused tests: fixture height and centre come from `Fixture::vertical_extent_3d` in both the clash model and 3D view; storey height, footing position, electrical and plumbing equipment and ground-floor column pads are aligned. Regression test `clash_fixture_heights_match_the_3d_view` compares clash solids with the scene's actual fixture instance bounds.

## 5. LAN collaboration

### 5.1 — Every edit sends and replaces the whole project

- **Severity:** Critical
- **Location:** `src/collab/mod.rs:384-405`; `src/app/lifecycle.rs:473-482`
- **Confirmed:** `broadcast_project_sync` serialises the whole project; the receiver replaces its project with it (`self.project = *project`). The only guard is the single element GUID named in the operation. Two people editing different elements overwrite each other's work.
- **Proposed fix:** Send incremental operations by element GUID and merge them transactionally.
- **Status:** ✅ Fixed: `src/collab/merge.rs` sees a project, with every floor stored alike whichever is open, as its plan elements keyed by collection and GUID plus its other fields; an edit (also an undo or redo) travels as a `Delta` of element puts, removals and field puts, and the receiver applies it to its own project, keeping its other changes, the floor it has open and its id counter; a delta that would put elements outside their collections is refused. The host applies a client's delta, gives it the next revision and passes it on; a joining peer gets the host's project once, in its `Welcome`, with an id range of its own (2^40 ids per peer) so elements made at the same time never share an id; *Ressincronizar projeto* resends the whole project. Regression tests `concurrent_edits_of_different_elements_both_survive`, `removals_and_fields_travel_and_the_open_floor_does_not_matter`, `a_delta_cannot_slip_elements_in_through_a_field` and `host_and_client_share_cursors_locks_and_element_edits_over_loopback_tcp`.

### 5.2 — Stale revisions are not refused

- **Severity:** High
- **Location:** `src/collab/mod.rs:553-556`
- **Confirmed:** `self.revision = self.revision.max(op.base_revision).saturating_add(1)` advances the counter, but a snapshot based on an older revision is still applied.
- **Proposed fix:** Refuse, or rebase, an operation whose base revision is older than the elements it changes.
- **Status:** ✅ Fixed: the host keeps, for every element key and field path, the revision and author of its last change; a delta whose base revision is older than a change someone else made to what it touches is refused, and the sender gets the reason and the whole project to start again from, while a peer's own consecutive edits and edits to untouched elements still go through, and a base revision the host never gave is refused. Peers ignore any edit numbered no later than the revision they hold; regression test `an_edit_on_an_older_revision_cannot_undo_a_later_change`.

### 5.3 — Simultaneous lock requests leave both peers as owners

- **Severity:** High
- **Location:** `src/collab/mod.rs:470-508`
- **Confirmed:** On a remote `AcquireLock`, a peer that already holds the element locally keeps its own lock and sends a conflict notice. When two peers ask at the same time, each keeps its own lock and both believe they own the element.
- **Proposed fix:** Let the host grant locks and have peers wait for its answer.
- **Status:** ✅ Fixed: the host decides every lock. It takes a free one at once; a client's `AcquireLock` only asks, leaves the lock pending and is not passed on, and the host answers in arrival order with a `LockGranted` to everyone or a `LockDenied` to the asker alone. A client's lock table changes only by what the host announces, so two peers asking together end with the same single owner; regression test `two_peers_asking_for_one_element_together_never_both_own_it`.

### 5.4 — Sessions listen on all interfaces without authentication

- **Severity:** High
- **Location:** `src/collab/mod.rs:172-227`
- **Confirmed:** The host binds `0.0.0.0` and accepts any connection; any computer that reaches the port can join, read the whole project and send a replacement.
- **Proposed fix:** A session secret or pairing code, authorisation of participants and validation of every operation received.
- **Status:** ✅ Fixed: hosting draws an 8-character pairing code (uniform over an alphabet without look-alikes) that the window shows; a peer joins only with a `Hello` carrying it, compared in constant time, and is refused (`Denied`) for a wrong code or an identifier already in use. Nothing a connection sends counts or is passed on before its code, a connection that gives none within 15 s is closed, and afterwards the host stamps the connection's own identity on everything it sends, so no peer can speak for another; a peer whose connection drops leaves and its locks are freed. The traffic is not encrypted, which the window says; regression test `peers_join_only_with_the_pairing_code_and_cannot_pose_as_others`.

### 5.5 — Incoming messages and queues have no size limit

- **Severity:** Medium
- **Location:** `src/collab/mod.rs:627-660`
- **Confirmed:** `read_line` grows the line until a newline arrives and the operation channel is unbounded.
- **Proposed fix:** A maximum message size (with room for project snapshots while they exist) and a bounded queue.
- **Status:** ✅ Fixed: a connection whose unfinished message passes 64 MB (room for a whole-project snapshot) is shut down, and the operations waiting for the interface thread form a bounded queue of 1,024 where a full queue makes the reader wait and TCP hold the sender back; regression test `a_message_past_the_size_limit_closes_its_connection`.

### 5.6 — Sending blocks under a shared lock with no write timeout

- **Severity:** Medium
- **Location:** `src/collab/mod.rs:667-680`
- **Confirmed:** `broadcast_to_writers` writes to every peer with `write_all` while holding the writers' mutex, on the interface thread for local edits; the sockets have no write timeout. One slow peer stalls the others and the window.
- **Proposed fix:** One sending queue and thread per peer, with a timeout that drops a stuck peer.
- **Status:** ✅ Fixed: every connection is a `Link` with a bounded queue of 256 lines and a writer thread of its own whose socket has a 10 s write timeout; sending only queues the line, and a link that is gone or that many lines behind is dropped. The links belong to the interface thread (the accept thread hands each new one over the same channel as the messages), so no lock is shared, and the host passes messages on from there; regression test `a_peer_that_stops_reading_never_holds_the_others_back`.

### 5.7 — A message that pauses for 120 ms is truncated and dropped

- **Severity:** High
- **Location:** `src/collab/mod.rs:633-660`
- **Confirmed (found during this review):** The reader sets a 120 ms read timeout and clears `line` at the start of each loop. When a long message, such as a whole-project snapshot, arrives in parts with a gap of 120 ms or more, `read_line` returns the timeout with the first part already in `line`; the loop clears it, the rest arrives as an invalid line, and the update is lost without notice.
- **Proposed fix:** Keep partial data across timeouts (clear the buffer only after a complete line) or use a length-prefixed framing.
- **Status:** ✅ Fixed: the reader reads raw chunks into a `LineBuffer` that keeps an unfinished message across read timeouts and hands out a message only at its newline, searching just the bytes received since its last look; regression test `a_message_split_by_a_long_pause_arrives_whole` (a message split by a pause four times the read timeout, over a real socket).

## 6. MCP dry-run and files

### 6.1 — A simulation changes the undo and redo history

- **Severity:** Medium
- **Location:** `src/app/mcp_tools.rs:124-150`
- **Confirmed:** `before_history_len` holds `can_undo()`, a boolean. With history present, the simulated edit's undo step stays (an undo that changes nothing) and the redo stack it cleared is lost. With nothing to undo, `history.clear()` also empties the redo stack.
- **Proposed fix:** Run the simulation on an isolated copy of the project and history and restore both exactly.
- **Status:** ✅ Fixed: a dry run now has its own path (`simulate_tool`, in `src/app/mcp_tools/dry_run.rs`). The simulated tool records its undo step in an empty history, and the person's history is put back afterwards, so every undo and redo step returns exactly. The plan, selection and batch depth are also restored when the simulated tool fails or panics, which they were not before; regression test `a_dry_run_leaves_undo_and_redo_exactly_as_they_were`.

### 6.2 — A simulation runs file, tab and history side effects for real

- **Severity:** High
- **Location:** `src/app/mcp_tools.rs:144-185`
- **Confirmed:** Every tool not marked read-only runs normally and only the project and selection are restored afterwards. `salvar_projeto`, `exportar_planta`, `publicar`, `ifc`, `abrir_projeto`, `novo_projeto`, `abas`, `desfazer` and `refazer` are all mutations, so a dry run writes files, opens projects, switches tabs or moves through the history. The simulated edit is also recorded in the plan log and announced to subscribers, and the rollback is not, so `mudancas_desde` reports elements that do not exist.
- **Proposed fix:** Separate preparing an operation from applying it; in dry-run refuse tools with external effects and keep the plan log untouched.
- **Status:** ✅ Fixed: a dry run refuses `novo_projeto`, `abrir_projeto`, `salvar_projeto`, `desfazer`, `refazer` and every `abas` action except `listar`, because a simulation cannot take back what they do. File writes now go through one gate, `prepare_output`, which replaced the 44 `ensure_parent` calls and also covers the rebar sheet export; it refuses while a tool is being simulated. The personal library, the favourite families and publishing to a folder check the same flag. Afterwards the plan log (so `mudancas_desde` and the subscribers never hear of the simulated edit), the unsaved mark, the recovery draft, the dependency report, the edit notice and the tab's floor are restored, and LAN peers are not sent the simulated edit; regression test `a_dry_run_writes_nothing_and_leaves_projects_tabs_and_the_log_alone`.

### 6.3 — File paths are not confined to Trazo's folder

- **Severity:** High
- **Location:** `src/app/mcp_tools/paths.rs:69-79`
- **Confirmed:** `resolve_path` accepts absolute paths and relative paths with `..`; only paths without a folder land in `Documents\Trazo`. An assistant, including one connected through the tunnel, can read and write anywhere the user can.
- **Proposed fix:** Canonicalise the final path and require it to stay inside the documents folder, or ask the person before reaching any other folder.
- **Status:** ✅ Fixed: `resolve_path` and the new `resolve_exact_path` (for names used as given, without an added extension) return an error unless the path leads into Trazo's folder. A relative path is taken from that folder; an absolute one must name it; `..` and empty paths are refused. The final path is compared first as written, case-insensitively on Windows, so a network share or another drive is refused without being reached. It is then compared with links followed, so a link inside the folder cannot lead out. Every assistant path now goes through them, including the reads and the rebar sheet export that used the raw text (`importar_tabela`, `importar_dicionario`, `importar_valores_csv`, `importar_pat`, `importar_cores`, `preencher_modelo`, `importar_presets`) and the `publicar` folder. In tests, Trazo's folder is the system's temporary one, so tests no longer write into the person's Documents. Regression tests `assistant_paths_stay_inside_trazos_folder` (relative, nested, absolute and differently cased paths inside; `..`, a sibling folder, other drives, a network share and, on Unix, a symbolic link outside) and `files_outside_trazos_folder_are_neither_read_nor_written` (eight tools given paths outside the folder).

## 7. 3D space frame

The 3D frame is shown in the *Simulações avançadas* tab of the comfort window; it does not feed the safety verdicts.

### 7.1 — Fixed loads, whatever the project

- **Severity:** High
- **Location:** `src/domain/frame2d/frame3d.rs:369-389`, `:444`, `:483`
- **Confirmed:** Every upper node gets −18 kN, every beam 12 kN/m (10 kN/m for the fallback beams) and every column top the same wind force; wall, slab and equipment loads do not reach the analysis.
- **Proposed fix:** Feed the frame from Trazo's load cases and combinations.
- **Status:** ✅ Fixed: the frame takes the pre-sizing's own load cases, floor by floor. Each length of beam carries its span's `G1`, `G2` and `Q`, which include slabs, walls and the beam's weight. The concentrated loads of the spans and the roof reactions on columns fall on nodes, split into permanent and variable parts as the plane frames split them. Columns carry their own weight. Each storey's NBR 6123 wind along X and along Y is shared among the tops of its columns. The five cases are solved with one elimination and combined by NBR 8681: forces are enveloped over the ultimate combinations (the result names the one giving the largest moment), and displacements come from the frequent ones, as the plane frames take drift. Member forces now include the fixed-end forces of their loads; the old `0,65 · qL²/8` bonus is gone; regression test `the_frame_carries_the_projects_own_loads`.

### 7.2 — Every storey uses the active floor's height

- **Severity:** High
- **Location:** `src/domain/frame2d/frame3d.rs:332-336`, `:376`
- **Confirmed:** `z = level × storey_h`, where `storey_h` is the active floor's ceiling height.
- **Proposed fix:** Use each floor's own elevation.
- **Status:** ✅ Fixed with 7.4: each floor is a storey from its own elevation to the next floor's, or up its own ceiling height at the top; a project without floors is one storey as tall as its tallest column; regression test `each_floor_stands_at_its_own_height_with_its_own_elements`.

### 7.3 — Beams the project does not have are added silently

- **Severity:** High
- **Location:** `src/domain/frame2d/frame3d.rs:451-490`
- **Confirmed:** With no beam joining two columns, every pair of aligned columns up to 8 m apart is joined by a 15 × 40 cm beam, which can also jump over a column between them.
- **Proposed fix:** Offer such beams as modelling suggestions; analyse only what was modelled.
- **Status:** ✅ Fixed: the frame analyses only the beams that were modelled. When no beam joins the columns, they are analysed standing alone and the result carries a note, shown in the tab, that lists the beams that could join them: aligned pairs 0,5 to 8 m apart, now skipping a pair with another column between them; regression test `only_modelled_beams_are_analysed_and_the_missing_ones_suggested`.

### 7.4 — The active floor's columns and beams are repeated on every storey

- **Severity:** High
- **Location:** `src/domain/frame2d/frame3d.rs:369-449`
- **Confirmed:** The columns of the active floor are stacked over all `floors.levels` and each beam is repeated at every level; the other floors' own structures are not read.
- **Proposed fix:** Build each level from the elements of that floor and connect them where they line up.
- **Status:** ✅ Fixed: `Project::storey_structures` gives every floor on its own, lowest first, and the frame builds each storey from that floor's columns and beams. A column stands on the column under it or on the beam under it, within the pre-sizing's limits (0,15 m and 0,20 m), and that beam is cut there. A beam resting on another cuts it too; before, beams were joined only column to column. A column with nothing under it hangs from its beams, with a note. Members that nothing holds up are left out with a note, since they would make the analysis singular. Floors given only by the *pavimentos* count and not drawn are not invented; a note says so; regression test `each_floor_stands_at_its_own_height_with_its_own_elements`.

### 7.5 — Every member gets the concrete modulus

- **Severity:** High
- **Location:** `src/domain/frame2d/frame3d.rs:327-330`
- **Confirmed:** `E` and `G` come from `fck` and are used for all columns and beams, including steel profiles, timber posts and LSF members.
- **Proposed fix:** Resolve material, section and stiffness per member.
- **Status:** ✅ Fixed: each column and beam takes its own section and material. A member with a steel profile gets the steel modulus (200 GPa, `G` with ν = 0,3) and the profile's area, inertias and torsion constant; a concrete member gets the project's `Ecs` and its rectangle. Column inertias follow the fixture's turn, as in the plane frames. The review also found that beams were bent by gravity about their weak axis (`h·b³/12` was given to the vertical plane); the vertical inertia is now `b·h³/12`, or the profile's strong axis. Timber posts and light steel framing never entered the 3D frame (only *pilar* fixtures do), so none of them received the concrete modulus; regression test `each_member_gets_its_own_material_and_section`.

### 7.6 — The analysis is solved again on every frame of the window

- **Severity:** Medium
- **Location:** `src/app/ui/comfort.rs:1531-1535`
- **Confirmed (found during this review):** The tab calls `analyze_spda`, the insolation heatmap, the airflow builder and `analyze_project_frame_3d` each time it is drawn. The frame solver builds a dense `nf × nf` matrix and eliminates it in O(n³), so the window repeats that work at every repaint.
- **Proposed fix:** Cache the results by project revision and compute them off the interface thread.
- **Status:** ✅ Fixed: the background analysis worker has a 3D frame job, scheduled only when the tab asks for the frame. The result is kept in a cache under the structure's fingerprint, which already covers every input of the frame (all floors, settings and wind), so each structure is solved once. The tab shows the ready frame. While a changed structure is being solved, it shows the last frame marked as being recalculated, and on the first visit it shows a short note; the interface thread never solves it. The SPDA, insolation and ventilation analyses still run when the tab is drawn: they are linear in walls, surfaces and openings, not the cubic solve the finding is about; regression test `the_3d_frame_is_worked_out_once_off_the_interface_thread`.

## 8. Python plugins

### 8.1 — No timeout; the plugin runs on the interface thread

- **Severity:** High
- **Location:** `crates/plugins/src/python_bridge.rs:56-65`; `src/app/lifecycle.rs:514-522`
- **Confirmed:** The bridge writes the request and waits with `wait_with_output()` with no time limit, and `execute_approved_plugin` calls it on the interface thread. A plugin in an endless loop freezes Trazo; a plugin that writes a large output before reading its input can deadlock on the pipes.
- **Proposed fix:** Run plugins off the interface thread with a deadline, cancellation and process termination, writing input and reading output concurrently.
- **Status:** ✅ Fixed: a plugin command runs on a thread of its own. While it runs, a small window shows it with a *Cancelar* button; a second command waits for the first. The answer is taken when it comes, and the changes it asks for are applied only to the project it was started on. The Python bridge writes the request and reads both output streams on threads of their own (keeping at most 16 MB of each), so neither side can block the other on a full pipe. It checks the process every 20 ms and ends it when the run is cancelled or passes 60 s. A program the plugin starts itself is not ended with it; regression tests `a_plugin_that_never_ends_is_stopped_at_its_deadline_or_when_cancelled`, `a_plugin_that_writes_before_reading_cannot_deadlock_the_pipes` and `a_plugin_runs_off_the_interface_thread_and_its_changes_land_when_it_answers` (they need Python, and return early without it).

### 8.2 — Cutting the error preview at byte 200 can panic

- **Severity:** High
- **Location:** `crates/plugins/src/python_bridge.rs:78-84`
- **Confirmed:** `&trimmed[..trimmed.len().min(200)]` slices bytes; when byte 200 falls inside an accented character the slice panics, and because the bridge runs on the interface thread (8.1) Trazo closes.
- **Proposed fix:** `trimmed.chars().take(200).collect::<String>()`.
- **Status:** ✅ Fixed: the unreadable reply is quoted by its first 200 characters, never cut inside one, and the plugin's error output shown when it fails is capped at 2000 characters, where it had no limit; regression test `an_unreadable_reply_is_quoted_without_cutting_a_character`.

### 8.3 — `python -I` is not a security sandbox

- **Severity:** High
- **Location:** `crates/plugins/src/python_bridge.rs:43-54`
- **Confirmed:** `-I` only ignores the user's Python environment and site packages; the script can still use files, the network and processes. The read/write permission prompt governs only the tool calls the plugin returns.
- **Proposed fix:** Say so in the permission prompt and documentation, and run untrusted plugins with real OS isolation (or only as WASM).
- **Status:** 🟡 Partly fixed: Trazo no longer presents Python plugins as isolated. The runtime is labelled *Python (sem sandbox)*, and before a Python plugin is approved the permission prompt warns that it runs like any program, with access to files, the internet and other programs. The prompt also says that the listed permissions cover only what the plugin asks Trazo. `SECURITY.md`, the crate's description and its code comments say the same; regression test `python_plugins_are_not_presented_as_isolated`. Still open: real OS isolation for Python plugins. The workspace forbids `unsafe` code, and there is no portable process sandbox without it; WASM remains the sandboxed way to run untrusted plugins.

## 9. Georeference and sun

These were recorded during #130–#134 in the [bug register](bug-register.md) and are still present.

### 9.1 — The north arrow ignores its rotation (BUG-001)

- **Severity:** Medium
- **Location:** `src/app/canvas/notes.rs:268-285`; `src/io/export.rs:1488-1499`
- **Confirmed:** The canvas and the SVG export draw a fixed upward triangle.
- **Proposed fix:** Rotate by the note's rotation or the project's true north.
- **Status:** ✅ Fixed: the arrow on the plan and in the SVG (and so the PDF) points where the sun takes north (`north_arrow_bearing`). When north is set in the solar study or by the georeference, every arrow points there; otherwise each arrow follows its own rotation, which the sun follows too. The letter N stays upright beyond the tip. The annotations dialog shows the arrow's bearing and lets the person change it, except when the georeference or the solar study sets it; regression test `the_north_arrow_points_where_the_sun_takes_north`.

### 9.2 — A second city leaves the georeference behind (BUG-002)

- **Severity:** Medium
- **Location:** `src/app/ui/location_map.rs:102-120`
- **Confirmed:** The georeference site is written only when the list is empty, yet the status bar says climate and georeference were both updated.
- **Proposed fix:** Update the active site, keeping a custom survey only when the person chooses to.
- **Status:** ✅ Fixed: `Project::georeference_city` points the active site at the picked city. Its base point stays where it is on the plan, and so does the plan's grid rotation. A site made from an earlier city follows the new one. A site with the person's own coordinates or survey is kept: the map then asks whether to replace it with the city, and the status line says it was kept instead of claiming both were updated. The map, the city list of the climate panel and MCP `aplicar_cidade` all use it; the two others only moved the climate before. Only the map makes a georeference when there is none, as before; regression test `a_second_city_moves_the_georeference_made_from_the_first`.

### 9.3 — Photovoltaic orientation ignores true north (BUG-003)

- **Severity:** Medium
- **Location:** `src/domain/electrical/photovoltaic.rs:539-578`
- **Confirmed:** `north_component = -downhill.y` treats the plan's −Y as north.
- **Proposed fix:** Rotate the plane's downhill direction by the project's true north first.
- **Status:** ✅ Fixed with 9.4: each roof plane's facing is its plan bearing taken from the north the sun study uses: an explicit north, the georeference, or the north arrow. The plan's top is used only when none is set; regression tests `roof_planes_face_true_north_and_the_equator_of_their_hemisphere` and `the_modules_go_on_the_plane_that_truly_faces_north`.

### 9.4 — Photovoltaic orientation assumes the southern hemisphere (BUG-003)

- **Severity:** Medium
- **Location:** `src/domain/electrical/photovoltaic.rs:568-576`
- **Confirmed:** North-facing planes get the best factor whatever the latitude's sign (Boa Vista, Macapá).
- **Proposed fix:** Favour the equator-facing orientation from the latitude, flattening the difference near the equator.
- **Status:** ✅ Fixed: the factor favours the face toward the equator, north of a southern site and south of a northern one. Below 10° of latitude the gap between faces shrinks in proportion, to nothing on the equator (Macapá). The warning about a plane that gets the least sun names the right face for the hemisphere, and it is not given near the equator. South of 10° S with north at the plan's top the factors are unchanged; regression test `roof_planes_face_true_north_and_the_equator_of_their_hemisphere`.

### 9.5 — Lighting uses the project ceiling height (BUG-005)

- **Severity:** Low
- **Location:** `src/domain/electrical/lighting.rs:314`
- **Confirmed:** `hm = project.wall_height - work_plane` for every room.
- **Proposed fix:** Resolve the mounting height per room and floor.
- **Status:** ✅ Fixed: each room's mounting height is its own ceiling height less the work plane. `Project::room_ceiling_height_m` gives the mean height of the room's walls, which a double-height or sloping wall raises, or the open floor's ceiling height. It was private to the code checks and is now shared with the lighting. The report's assumptions give the range of `hm` when rooms differ; regression test `each_room_is_lit_from_its_own_ceiling_height`.

## 10. Fire hydrants

### 10.1 — The report states two jets whatever was calculated

- **Severity:** Medium
- **Location:** `src/domain/plumbing/hydrant.rs:251-252`, `:322`; `src/domain/verdict/plumbing.rs:551`
- **Confirmed:** `jets = hydrant_count.clamp(1, rules.jets)`, so one hydrant gives a one-jet flow, while the notes and the verdict always say "2 jatos".
- **Proposed fix:** Print the jets used, and check separately that the system provides the jets the rule requires.
- **Status:** ✅ Fixed: the design notes, the plumbing panel, the fire sheet, the report, the MCP summary, the network analysis and the verdict now state the jets the flow was worked out for (`jets_text`: "1 jato", "2 jatos"). A separate verdict check, *Jatos simultâneos exigidos*, is red when the system has fewer hydrants than the simultaneous jets the rule requires, and the design warns about it; regression test `the_hydrant_report_states_the_jets_it_counted_and_checks_those_required`.

### 10.2 — The pressure check never compares the available pressure

- **Severity:** High
- **Location:** `src/domain/verdict/plumbing.rs:531-563`
- **Confirmed:** The check divides the specified nozzle pressure by the maximum allowed, which is green for every table value. The case where an elevated reserve cannot supply the required head is only a warning in the design (`hydrant.rs:311-316`) and does not reach the verdict.
- **Proposed fix:** Compare the residual pressure available at the worst hydrant (gravity head or modelled pump) with the minimum and maximum.
- **Status:** ✅ Fixed: each hydrant gets the pressure left at its nozzle. That is the reserve's height over its valve, plus the head of a fire pump modelled with the plumbing equipment when the pump's rated flow covers the design flow, less the losses on the way; a pump without a head, or too small for the flow, is named in a warning and not counted. The verdict's *Pressão disponível no esguicho* compares the worst hydrant with the minimum and the best one with the maximum, and turns red when either fails. The design's warning says how much pump is missing, or calls for a pressure-reducing valve. The old gravity warning compared the head with the reserve's height above the floor instead of above the valve; it is replaced; regression test `the_hydrant_pressure_check_weighs_what_reaches_the_nozzles`.

## 11. 3D export

### 11.1 — Each fragment is exported with its first vertex's material

- **Severity:** Low
- **Location:** `src/io/mesh_export.rs:124-155`
- **Confirmed:** `material_id` and `base_rgba` come from `verts[0]` for the whole chunk although vertices carry their own.
- **Proposed fix:** Split each fragment's triangles by material into separate primitives or groups.
- **Status:** ✅ Fixed: each fragment's triangles are grouped by their own vertices' material and colour, and each group becomes a chunk with only the vertices it uses, numbered after the fragment's name when there are several. The glTF/GLB nodes and materials, the OBJ groups and their MTL entries and the STL all come from those chunks; regression test `each_material_of_a_fragment_is_exported_as_its_own`.

## 12. 7D assets

### 12.1 — A 24-month warranty is invented for every asset

- **Severity:** Medium
- **Location:** `src/domain/lifecycle.rs:481-514`
- **Confirmed:** Every generated asset gets `warranty_months = 24`; the field is a plain `u32`, so "unknown" cannot be stored.
- **Proposed fix:** Make the warranty optional and leave it empty until the person enters it.
- **Status:** ✅ Fixed: `warranty_months` is optional. Generated assets, and assets added by hand without one, have none, and the register and the O&M CSV say *não informada*. The asset form and each row of the register have a field for the warranty in months. Files with a number still read it; regression test `no_warranty_is_made_up_for_a_generated_asset`.

### 12.2 — At most 24 assets per run, from every fixture kind

- **Severity:** Low
- **Location:** `src/domain/lifecycle.rs:494`
- **Confirmed:** `.take(24)` stops after 24 records, silently. The candidates are every fixture of the active floor, furniture, columns and footings included, not only equipment.
- **Proposed fix:** Register every eligible equipment item on every floor, or report how many remain.
- **Status:** ✅ Fixed: the register takes every piece of equipment not yet in it, with no cap. That means the equipment fixtures of every floor (air conditioners and condensers, distribution boards, telecom racks, Wi-Fi access points, water tanks and heavy equipment), linked to their GUIDs and located on their floor, and the plumbing pumps and reservoirs. Furniture, household appliances, outlets, lights and structure are left out, and nothing is registered twice; regression test `every_piece_of_equipment_on_every_floor_is_registered_and_nothing_else`.

## 13. Model protection

### 13.1 — The independent cross-check vanishes with real upper floors

- **Severity:** High
- **Location:** `src/domain/protection/cross_checks.rs:32-38`; `src/domain/verdict/cross_checks.rs:22-28`
- **Confirmed:** `simple_weight_kn` returns `None` when any floor has its own beams or slabs, and the verdict is then omitted without a word. Multi-storey projects, where the check matters most, lose rule #172 silently.
- **Proposed fix:** Check per floor, or show the cross-check as not verified (yellow) with the reason.
- **Status:** ✅ Fixed, per floor: with real upper floors, the simple weight adds each floor's own walls and slabs to the open floor's, as the simulation carries them down its columns. It used to give up and leave the verdict out without a word. The floors weighed are the ones the pre-sizing carries, those above the open floor with beams, slabs or columns of their own, now chosen by one shared function. Without them, the open floor still counts as many times as `pavimentos`; regression test `a_house_with_a_real_upper_floor_is_still_cross_checked`.

### 13.2 — Any non-empty text is accepted as evidence

- **Severity:** Medium
- **Location:** `src/domain/protection/hypotheses.rs:622-686`
- **Confirmed:** `confirm_proposal` and `give_evidence` accept any non-empty text and record it as `HypothesisSource::Person` evidence. Only the window calls them (MCP cannot), but "ok" and a soil survey report count the same.
- **Proposed fix:** Distinguish declared evidence, attached documents and professional review, and show which one backs each value.
- **Status:** ✅ Fixed: the person's evidence has a kind (`EvidenceKind`): a declaration, a document or a professional review, each with what it requires. A declaration must say where the value comes from in at least two words and eight letters, so "ok" or "sim" are refused. A document must be named, by file (an *Anexar…* button picks it) or by number. A review must name the professional and a numbered CREA or CAU registration, as sheet release already requires. The window asks for the kind and its fields, and every value shows which kind backs it ("declaração: …", "documento …", "revisão profissional de … (CREA …): …", or "citada pela IA: …"); records from before the kinds read as they were; regression test `evidence_has_to_say_something_and_shows_its_kind`.
