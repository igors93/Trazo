# Comfort and performance bug register

This record was created during work on roadmap items #130–#134. It preserves the observed behaviour, its impact, and the status of each finding. File and line references describe the code at the time of discovery and may have moved.

## BUG-001 — North arrow rotation is ignored in the plan and SVG

- **Severity:** Medium
- **Found during:** #130, solar study and shadows
- **Original locations:** `src/app/canvas/notes.rs:100-118`; `src/io/export.rs:1181`
- **Observed:** `AnnotationNote` stores `rotation_deg`, and the MCP annotations tool can edit it. The plan canvas and SVG exporter nevertheless draw `NorthArrow` pointing upward, without applying the note rotation or `project.true_north_deg()`.
- **Impact:** The visible arrow can disagree with the solar calculation and with the georeferenced arrow on an ABNT sheet.
- **Proposed fix:** Rotate the arrow vertices from the note or the project's true north, and expose rotation in the annotation inspector.
- **Fix recorded in [review 9.1](review-register.md#91--the-north-arrow-ignores-its-rotation-bug-001):** the plan and the SVG turn the arrow to the north the solar study uses (an explicit north or the georeference, otherwise the arrow's own rotation), and the annotations dialog edits the arrow's bearing.
- **Recorded status:** Fixed in review 9.1; retained for audit history.

## BUG-002 — Choosing a second city leaves the georeference behind

- **Severity:** Medium
- **Found during:** #130, latitude, longitude, and true north
- **Original location:** `src/app/ui/location_map.rs:102-119`
- **Observed:** Selecting a city updates `project.codes.site`, but `project.georeference.sites` is written only when the list is empty. Selecting another city changes the climate site while leaving the original georeference in place.
- **Impact:** Climate, photovoltaic, and solar calculations can use one city while UTM coordinates and true-north convergence use another.
- **Proposed fix:** Update the active georeference when a new city is selected, with a clear policy for sites containing a custom survey.
- **Fix recorded in [review 9.2](review-register.md#92--a-second-city-leaves-the-georeference-behind-bug-002):** a georeference made from a city follows the next city picked (map, climate panel or MCP); one with the person's own coordinates or survey is kept, and the map asks whether to replace it.
- **Recorded status:** Fixed in review 9.2; retained for audit history.

## BUG-003 — Photovoltaic orientation assumes an unrotated southern-hemisphere plan

- **Severity:** Medium
- **Found during:** #130 and #134
- **Original location:** `src/domain/electrical/photovoltaic.rs:539-578`
- **Observed:** `plane_orientation` treats model `-Y` as north and assumes the site is in the southern hemisphere. It does not account for project true north or positive latitudes such as Boa Vista and Macapá.
- **Impact:** Panels may be assigned to the wrong roof plane, and the orientation factor may be overstated.
- **Proposed fix:** Resolve the plan's true-north bearing before classifying each plane and account for the sign and near-equatorial magnitude of latitude.
- **Fix recorded in [review 9.3 and 9.4](review-register.md#93--photovoltaic-orientation-ignores-true-north-bug-003):** each plane is classified from the north the sun study uses, and its factor favours the equator-facing side of the site's hemisphere, fading near the equator.
- **Recorded status:** Fixed in review 9.3 and 9.4; retained for audit history.

## BUG-004 — External windows on a continuous shared wall were omitted

- **Severity:** High
- **Found during:** #132, natural lighting and ventilation
- **Original location:** `src/domain/codes/checks.rs:673-701`, before #132
- **Observed:** The earlier check treated a wall referenced by two rooms as internal, even when it formed a continuous external facade. It omitted all windows on that wall without testing which room each opening served.
- **Fix recorded in #132:** `comfort::daylight::room_window_areas_for_code` probes both sides of each opening and assigns it geometrically to the appropriate room, including openings toward an open balcony.
- **Recorded status:** Fixed in #132; retained for audit history.

## BUG-005 — Lighting calculation uses the project height on every floor

- **Severity:** Low to medium
- **Found during:** #134, lighting in the energy estimate
- **Original location:** `src/domain/electrical/lighting.rs:314`
- **Observed:** `lighting_report(project)` derives the luminaire mounting height from `project.wall_height`, even when the active floor or room has a different ceiling height.
- **Impact:** The room index, utilisation factor, and maintained illuminance can be inaccurate in multi-storey projects or double-height rooms.
- **Proposed fix:** Resolve mounting height for each room, using its enclosing walls or the active floor before the project default.
- **Fix recorded in [review 9.5](review-register.md#95--lighting-uses-the-project-ceiling-height-bug-005):** the mounting height of each room comes from the mean height of its walls, or the active floor's ceiling height, before the project default.
- **Recorded status:** Fixed in review 9.5; retained for audit history.
