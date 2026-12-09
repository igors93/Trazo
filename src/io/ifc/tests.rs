use std::collections::BTreeSet;

use crate::domain::classification::{AssignmentOrigin, ClassificationSystem, ClassificationTarget};
use crate::domain::element::Element;
use crate::domain::fixtures::FixtureKind;
use crate::domain::geometry::Point;
use crate::domain::georef::{Crs, GeoSite};
use crate::domain::guid::Guid;
use crate::domain::parameters::ExternalPropertySet;
use crate::domain::runs::{Justify, Run, RunKind};
use crate::domain::samples::SampleProject;
use crate::domain::wall_layers::{WallAssembly, WallLayer, WallLayerRole};
use crate::io::memory::MemoryBudget;

use super::step::{StepDocument, StepValue, parse_step};
use super::survey::survey_document;
use super::{IfcExportOptions, IfcImportOptions, IfcSchema, export_ifc_string, import_ifc_bytes};

fn walk_refs(val: &StepValue, out: &mut Vec<u64>) {
    match val {
        StepValue::Ref(id) => out.push(*id),
        StepValue::List(items) => {
            for item in items {
                walk_refs(item, out);
            }
        }
        StepValue::Typed(_, inner) => walk_refs(inner, out),
        _ => {}
    }
}

/// Pure-Rust structural EXPRESS validator for IFC2x3, IFC4 and IFC4.3 outputs.
///
/// Checks:
/// - ISO 10303-21 STEP header schema matches `expected_schema`
/// - Zero dangling `#ref` links anywhere in the entity graph
/// - Zero duplicate or malformed 22-char `IfcGloballyUniqueId` values across `IfcRoot` instances
/// - Zero IFC4/IFC4.3-only entity classes when exporting to IFC2x3
/// - Exact schema-specific attribute arities for core spatial, geometric, property,
///   classification, quantity and georeferencing entities
fn assert_valid_ifc_express(step_text: &str, expected_schema: IfcSchema) -> StepDocument {
    assert!(
        step_text.starts_with("ISO-10303-21;"),
        "STEP output must start with ISO-10303-21;"
    );
    assert!(
        step_text.trim_end().ends_with("END-ISO-10303-21;"),
        "STEP output must end with END-ISO-10303-21;"
    );

    let budget = MemoryBudget::none();
    let doc = parse_step(step_text, &budget).expect("exported STEP must parse cleanly");
    assert_eq!(
        doc.header.schemas.first().map(String::as_str),
        Some(expected_schema.file_schema()),
        "FILE_SCHEMA mismatch"
    );
    assert!(
        !doc.entities_of("IFCPROJECT").collect::<Vec<_>>().is_empty(),
        "must have IfcProject"
    );
    assert!(
        !doc.entities_of("IFCBUILDINGSTOREY")
            .collect::<Vec<_>>()
            .is_empty(),
        "must have at least one IfcBuildingStorey"
    );

    // 1. Zero dangling references & unique GlobalIds.
    let mut seen_guids = BTreeSet::new();
    let ifc2x3_forbidden = [
        "IFCPIPESEGMENT",
        "IFCDUCTSEGMENT",
        "IFCCABLECARRIERSEGMENT",
        "IFCCABLESEGMENT",
        "IFCOUTLET",
        "IFCSWITCHINGDEVICE",
        "IFCLIGHTFIXTURE",
        "IFCELECTRICDISTRIBUTIONBOARD",
        "IFCCOMMUNICATIONSAPPLIANCE",
        "IFCSANITARYTERMINAL",
        "IFCTANK",
        "IFCFURNITURE",
        "IFCPROJECTEDCRS",
        "IFCMAPCONVERSION",
    ];

    for (id, ent) in &doc.entities {
        let mut refs = Vec::new();
        for arg in &ent.args {
            walk_refs(arg, &mut refs);
        }
        for r in refs {
            assert!(
                doc.entities.contains_key(&r),
                "dangling reference #{r} inside #{id}={}",
                ent.kind
            );
        }

        if expected_schema == IfcSchema::Ifc2x3 {
            assert!(
                !ifc2x3_forbidden.contains(&ent.kind.as_str()),
                "IFC2x3 output must not emit IFC4+ class {} (#{id})",
                ent.kind
            );
        }

        // Validate GlobalId uniqueness on every IfcRoot subtype (arg 0 is 22-char GlobalId and arg 1 is OwnerHistory ref or null).
        if ent.args.len() >= 2
            && ent.arg_ref(1).is_some()
            && let Some(gid) = ent.arg_str(0)
            && !matches!(
                ent.kind.as_str(),
                "IFCPERSON"
                    | "IFCORGANIZATION"
                    | "IFCAPPLICATION"
                    | "IFCCLASSIFICATION"
                    | "IFCCLASSIFICATIONREFERENCE"
                    | "IFCGRIDAXIS"
                    | "IFCPROPERTYSINGLEVALUE"
            )
        {
            assert_eq!(
                gid.len(),
                22,
                "invalid GlobalId length '{}' on #{id}={}",
                gid,
                ent.kind
            );
            assert!(
                Guid::from_ifc_global_id(gid).is_some(),
                "invalid buildingSMART GlobalId '{}' on #{id}={}",
                gid,
                ent.kind
            );
            assert!(
                seen_guids.insert(gid.to_owned()),
                "duplicate GlobalId '{}' on #{id}={}",
                gid,
                ent.kind
            );
        }

        // Schema-specific attribute arity checks.
        let expected_arity: Option<usize> = match ent.kind.as_str() {
            "IFCPROJECT" => Some(9),
            "IFCSITE" => Some(14),
            "IFCBUILDING" => Some(12),
            "IFCBUILDINGSTOREY" => Some(10),
            "IFCSPACE" => Some(11),
            "IFCWALL" | "IFCWALLSTANDARDCASE" | "IFCCURTAINWALL" | "IFCCOLUMN" | "IFCBEAM" => {
                Some(if expected_schema == IfcSchema::Ifc2x3 {
                    8
                } else {
                    9
                })
            }
            "IFCSLAB" | "IFCROOF" | "IFCSTAIR" | "IFCRAMP" | "IFCFOOTING" => Some(9),
            "IFCDOOR" | "IFCWINDOW" => Some(if expected_schema == IfcSchema::Ifc2x3 {
                10
            } else {
                13
            }),
            "IFCQUANTITYLENGTH" | "IFCQUANTITYAREA" | "IFCQUANTITYVOLUME" => {
                Some(if expected_schema == IfcSchema::Ifc2x3 {
                    4
                } else {
                    5
                })
            }
            "IFCCLASSIFICATION" => Some(if expected_schema == IfcSchema::Ifc2x3 {
                4
            } else {
                7
            }),
            "IFCCLASSIFICATIONREFERENCE" => Some(if expected_schema == IfcSchema::Ifc2x3 {
                4
            } else {
                6
            }),
            "IFCMAPCONVERSION" => Some(8),
            "IFCPROJECTEDCRS" => Some(7),
            "IFCGRID" => Some(if expected_schema == IfcSchema::Ifc2x3 {
                10
            } else {
                11
            }),
            "IFCGRIDAXIS" => Some(3),
            "IFCDOORTYPE" | "IFCWINDOWTYPE" => Some(13),
            "IFCRELCONTAINEDINSPATIALSTRUCTURE"
            | "IFCRELAGGREGATES"
            | "IFCRELDEFINESBYPROPERTIES"
            | "IFCRELDEFINESBYTYPE"
            | "IFCRELASSOCIATESMATERIAL"
            | "IFCRELASSOCIATESCLASSIFICATION"
            | "IFCRELVOIDSELEMENT"
            | "IFCRELFILLSELEMENT" => Some(6),
            _ => None,
        };
        if let Some(ar) = expected_arity {
            assert_eq!(
                ent.args.len(),
                ar,
                "wrong attribute arity for {} in {:?} (#{id}): got {}, expected {}",
                ent.kind,
                expected_schema,
                ent.args.len(),
                ar
            );
        }
    }

    doc
}

#[test]
fn canonical_samples_export_valid_ifc4_ifc4x3_and_ifc2x3() {
    for sample in [
        SampleProject::CasaTerrea,
        SampleProject::Sobrado,
        SampleProject::AreaGourmet,
    ] {
        let project = sample.build();
        for schema in IfcSchema::ALL {
            let opts = IfcExportOptions {
                schema,
                ..IfcExportOptions::default()
            };
            let (text, report) = export_ifc_string(&project, &opts)
                .unwrap_or_else(|e| panic!("export {:?} {:?} failed: {e}", sample, schema));
            assert!(report.product_count > 0);
            assert!(report.total_entities > 20);
            let doc = assert_valid_ifc_express(&text, schema);

            // Multi-storey Sobrado must export 2 building storeys.
            if sample == SampleProject::Sobrado {
                assert!(
                    doc.ids_of("IFCBUILDINGSTOREY").len() >= 2,
                    "Sobrado must export >= 2 storeys in {schema:?}"
                );
            }
            // IFC2x3 must explicitly disclose downgrades in `report.omissions`.
            if schema == IfcSchema::Ifc2x3 {
                assert!(
                    !report.omissions.is_empty(),
                    "IFC2x3 must disclose schema downgrades"
                );
            }
        }
    }
}

#[test]
fn full_round_trip_preserves_geometry_telecom_classifications_georef_and_external_psets() {
    let mut project = SampleProject::CasaTerrea.build();
    project.ensure_all_guids();

    // Add a multilayer wall assembly to the first wall.
    if let Some(first_wall) = project.walls.first_mut() {
        first_wall.assembly = Some(WallAssembly {
            name: "Alvenaria 14 + Reboco".to_owned(),
            layers: vec![
                WallLayer::new("Reboco externo", WallLayerRole::Plaster, 2.0),
                WallLayer::new("Bloco cerâmico 14", WallLayerRole::Structure, 14.0),
                WallLayer::new("Reboco interno", WallLayerRole::Plaster, 2.0),
            ],
        });
    }
    let first_wall_id = project.walls[0].id;
    let first_wall_guid = project.guids.element_guid(first_wall_id).unwrap();

    // Mark first wall as existing (phasing Status = EXISTING).
    let _ = project.mark_existing(&[Element::Wall(first_wall_id)]);

    // Add T-42 telecom rack, data point, Wi-Fi AP, and horizontal Cat6 cable run.
    let (rw, rd) = FixtureKind::TelecomRack.default_size();
    let rack_id = project
        .add_fixture(FixtureKind::TelecomRack, Point::new(2.0, 2.0), rw, rd, 0)
        .expect("rack");
    let (dw, dd) = FixtureKind::DataPoint.default_size();
    let _dp_id = project
        .add_fixture(FixtureKind::DataPoint, Point::new(5.0, 2.0), dw, dd, 0)
        .expect("data point");
    let (aw, ad) = FixtureKind::WifiAp.default_size();
    let _ap_id = project
        .add_fixture(FixtureKind::WifiAp, Point::new(3.5, 3.0), aw, ad, 0)
        .expect("wifi ap");
    let _cable_id = project
        .add_run(Run {
            id: 0,
            kind: RunKind::Cable,
            type_name: "UTP Cat6".to_owned(),
            start: Point::new(2.0, 2.0),
            end: Point::new(5.0, 2.0),
            offset_m: 2.50,
            end_offset_m: None,
            justify: Justify::Centre,
            join: true,
            system: "Rede Dados Cat6".to_owned(),
            layer_id: None,
            params: Default::default(),
        })
        .expect("data cable");

    // Add T-43 BIM classifications on wall and rack.
    project
        .classification
        .assign(
            ClassificationTarget::Element {
                element: Element::Wall(first_wall_id),
                element_guid: first_wall_guid.to_uuid_string(),
            },
            ClassificationSystem::Nbr15965,
            "2E 10 20",
            Some("Parede de alvenaria de vedação"),
            AssignmentOrigin::Manual,
            Some("Eng. Ana".to_owned()),
        )
        .unwrap();
    let rack_guid = project.guids.element_guid(rack_id).unwrap();
    project
        .classification
        .assign(
            ClassificationTarget::Element {
                element: Element::Fixture(rack_id),
                element_guid: rack_guid.to_uuid_string(),
            },
            ClassificationSystem::Uniclass2015,
            "Pr_75_70_52",
            Some("Telecommunications racks"),
            AssignmentOrigin::Manual,
            None,
        )
        .unwrap();

    // Add T-30 SIRGAS 2000 UTM 23S georeferencing.
    project.georeference.sites.push(GeoSite {
        name: "Lote São Paulo".to_owned(),
        crs: Crs::Utm {
            zone: 23,
            south: true,
        },
        base_internal: Point::ORIGIN,
        base_east: 333_444.50,
        base_north: 7_394_555.25,
        base_level: 760.0,
        grid_rotation_deg: 12.5,
        survey: None,
    });

    // Attach synthetic external Eberick/TQS/Revit Psets on the first wall to verify lossless round-trip!
    let mut eberick_props = std::collections::BTreeMap::new();
    eberick_props.insert("Fck_MPa".to_owned(), "30".to_owned());
    eberick_props.insert("Pilar_Ref".to_owned(), "P12".to_owned());
    project.parameters.external_psets.insert(
        first_wall_guid.to_uuid_string(),
        vec![ExternalPropertySet {
            name: "Eberick_Estrutural".to_owned(),
            properties: eberick_props,
        }],
    );

    // Round-trip across ALL three schemas: IFC4, IFC4.3 and IFC2x3!
    for schema in IfcSchema::ALL {
        let (step_text, export_report) = export_ifc_string(
            &project,
            &IfcExportOptions {
                schema,
                ..IfcExportOptions::default()
            },
        )
        .expect("export");
        assert!(export_report.georeferenced);
        assert!(export_report.classifications_exported >= 2);
        assert!(export_report.systems_exported >= 1);
        assert_valid_ifc_express(&step_text, schema);

        let budget = MemoryBudget::none();
        let (imported, import_report) =
            import_ifc_bytes(step_text.as_bytes(), &IfcImportOptions::default(), &budget)
                .expect("import");

        assert_eq!(
            import_report.walls_imported,
            project.walls.len(),
            "walls in {schema:?}"
        );
        assert!(
            import_report.openings_imported >= project.openings.len().saturating_sub(1),
            "openings in {schema:?}"
        );
        assert_eq!(
            import_report.spaces_imported,
            project.rooms.len(),
            "spaces in {schema:?}"
        );
        assert!(import_report.runs_imported >= 1, "runs in {schema:?}");
        assert!(import_report.georeference_imported, "georef in {schema:?}");
        assert!(
            import_report.classifications_imported >= 2,
            "classifications in {schema:?}: got {}",
            import_report.classifications_imported
        );
        assert!(
            import_report.external_psets_preserved >= 1,
            "external psets in {schema:?}"
        );

        // Verify georeference coordinates round-tripped accurately.
        let site = imported.geo_site().expect("geo site restored");
        assert!((site.base_east - 333_444.50).abs() < 0.01);
        assert!((site.base_north - 7_394_555.25).abs() < 0.01);
        assert_eq!(site.crs.epsg(), 31983);

        // Verify preserved Eberick Pset survived import AND survives re-export!
        let restored_ext = imported
            .parameters
            .external_psets
            .get(&first_wall_guid.to_uuid_string())
            .expect("Eberick Pset preserved by UUID");
        assert!(
            restored_ext.iter().any(|p| p.name == "Eberick_Estrutural"
                && p.properties.get("Fck_MPa").map(String::as_str) == Some("30")),
            "Eberick_Estrutural must survive round-trip in {schema:?}"
        );

        // Re-export and check Eberick_Estrutural is written right back into the STEP output!
        let (reexported, _) = export_ifc_string(
            &imported,
            &IfcExportOptions {
                schema,
                ..IfcExportOptions::default()
            },
        )
        .expect("re-export");
        assert!(
            reexported.contains("Eberick_Estrutural"),
            "preserved external Pset must survive second export in {schema:?}"
        );

        // Verify telecom rack was preserved on import.
        assert!(
            imported
                .fixtures
                .iter()
                .any(|f| f.kind == FixtureKind::TelecomRack),
            "TelecomRack must round-trip in {schema:?}"
        );
    }
}

#[test]
fn external_millimetre_ifc_with_brep_mapped_item_and_steel_i_beam_imports_real_geometry() {
    // Simulates an external Revit / Eberick IFC4 file authored in MILLIMETRES containing:
    // - A 4000 mm x 200 mm x 3000 mm extruded wall
    // - A steel W200x19.3 beam (`IFCISHAPEPROFILEDEF`) spanning 5000 mm
    // - A column via `IFCMAPPEDITEM` + `IFCFACETEDBREP`
    // - A custom `TQS_Viga` property set
    let ifc = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('ViewDefinition [CoordinationView_V2.0]'),'2;1');
FILE_NAME('obra_secreta_cliente_joao.ifc','2026-12-06T12:00:00',('Eng. Joao Silva'),('Escritorio XYZ'),'Revit 2025','Autodesk Revit 2025','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCPERSON($,'Joao Silva',$,$,$,$,$,$);
#2=IFCORGANIZATION($,'Escritorio XYZ',$,$,$);
#3=IFCPERSONANDORGANIZATION(#1,#2,$);
#4=IFCAPPLICATION(#2,'2025','Autodesk Revit','Revit');
#5=IFCOWNERHISTORY(#3,#4,$,.ADDED.,$,$,$,1765000000);
#6=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);
#7=IFCUNITASSIGNMENT((#6));
#8=IFCCARTESIANPOINT((0.,0.,0.));
#9=IFCDIRECTION((0.,0.,1.));
#10=IFCDIRECTION((1.,0.,0.));
#11=IFCAXIS2PLACEMENT3D(#8,#9,#10);
#12=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-5,#11,$);
#13=IFCPROJECT('0123456789ABCDEFGHIJKL',#5,'Edificio Confidencial Alpha',$,$,$,$,(#12),#7);
#14=IFCLOCALPLACEMENT($,#11);
#15=IFCBUILDINGSTOREY('1123456789ABCDEFGHIJKL',#5,'Terreo Secreto',$,$,#14,$,$,.ELEMENT.,0.);
#16=IFCRELAGGREGATES('2123456789ABCDEFGHIJKL',#5,$,$,#13,(#15));

/* Wall 4000mm x 200mm x 3000mm */
#20=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,4000.,200.);
#21=IFCCARTESIANPOINT((2000.,0.,0.));
#22=IFCAXIS2PLACEMENT3D(#21,#9,#10);
#23=IFCEXTRUDEDAREASOLID(#20,#22,#9,3000.);
#24=IFCSHAPEREPRESENTATION(#12,'Body','SweptSolid',(#23));
#25=IFCPRODUCTDEFINITIONSHAPE($,$,(#24));
#26=IFCWALL('3123456789ABCDEFGHIJKL',#5,'Parede Externa',$,$,#14,#25,$,.STANDARD.);

/* Steel I-beam extruded along +X for 5000mm at Z=2800mm */
#30=IFCISHAPEPROFILEDEF(.AREA.,'W200x19.3',$,102.,203.,5.8,6.5,$,$,$);
#31=IFCCARTESIANPOINT((0.,3000.,2800.));
#32=IFCDIRECTION((1.,0.,0.));
#33=IFCDIRECTION((0.,0.,1.));
#34=IFCAXIS2PLACEMENT3D(#31,#32,#33);
#35=IFCEXTRUDEDAREASOLID(#30,#34,#9,5000.);
#36=IFCSHAPEREPRESENTATION(#12,'Body','SweptSolid',(#35));
#37=IFCPRODUCTDEFINITIONSHAPE($,$,(#36));
#38=IFCBEAM('4123456789ABCDEFGHIJKL',#5,'Viga Metalica V1',$,'W200x19.3',#14,#37,$,.BEAM.);

/* TQS external property set on beam */
#40=IFCPROPERTYSINGLEVALUE('ArmaduraPositiva',$,IFCTEXT('3 phi 16.0'),$);
#41=IFCPROPERTYSET('5123456789ABCDEFGHIJKL',#5,'TQS_Viga',$,(#40));
#42=IFCRELDEFINESBYPROPERTIES('6123456789ABCDEFGHIJKL',#5,$,$,(#38),#41);

/* Column via IfcMappedItem with 300x300x3000 extrusion */
#50=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,300.,300.);
#51=IFCEXTRUDEDAREASOLID(#50,#11,#9,3000.);
#52=IFCSHAPEREPRESENTATION(#12,'Body','SweptSolid',(#51));
#53=IFCREPRESENTATIONMAP(#11,#52);
#54=IFCCARTESIANPOINT((4000.,3000.,0.));
#55=IFCAXIS2PLACEMENT3D(#54,#9,#10);
#56=IFCLOCALPLACEMENT(#14,#55);
#57=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#8,1.,$);
#58=IFCMAPPEDITEM(#53,#57);
#59=IFCSHAPEREPRESENTATION(#12,'Body','MappedRepresentation',(#58));
#60=IFCPRODUCTDEFINITIONSHAPE($,$,(#59));
#61=IFCCOLUMN('7123456789ABCDEFGHIJKL',#5,'Pilar P1',$,$,#56,#60,$,.COLUMN.);

#70=IFCRELCONTAINEDINSPATIALSTRUCTURE('8123456789ABCDEFGHIJKL',#5,$,$,(#26,#38,#61),#15);
ENDSEC;
END-ISO-10303-21;
"#;

    let budget = MemoryBudget::none();
    let (project, report) =
        import_ifc_bytes(ifc.as_bytes(), &IfcImportOptions::default(), &budget).expect("import mm");

    assert_eq!(report.length_unit_label, "mm");
    assert!((report.length_scale_to_m - 0.001).abs() < 1e-9);
    assert_eq!(report.walls_imported, 1);
    assert_eq!(report.beams_imported, 1);
    assert_eq!(report.columns_imported, 1);
    assert_eq!(report.external_psets_preserved, 1);

    // Wall scaled cleanly to 4.00 m length, 0.20 m thickness, 3.00 m height!
    let w = &project.walls[0];
    assert!(
        (w.length() - 4.0).abs() < 0.02,
        "wall length={}",
        w.length()
    );
    assert!(
        (w.thickness() - 0.20).abs() < 0.02,
        "wall thick={}",
        w.thickness()
    );
    assert!((w.height_m.unwrap_or(0.0) - 3.0).abs() < 0.02);

    // Steel I-beam preserved with RunProfile + 5.0 m span + TQS_Viga Pset!
    let beam = &project.runs[0];
    assert_eq!(beam.kind, RunKind::Beam);
    assert!((beam.start.distance(beam.end) - 5.0).abs() < 0.05);
    let rt = project.resolve_run_type(beam);
    assert!(
        rt.profile.is_some(),
        "IFCISHAPEPROFILEDEF must populate RunProfile"
    );
    let beam_guid = project.guids.element_guid(beam.id).unwrap();
    assert!(
        project
            .parameters
            .external_psets
            .get(&beam_guid.to_uuid_string())
            .is_some_and(|list| list.iter().any(|p| p.name == "TQS_Viga"))
    );

    // Column via IfcMappedItem scaled to 0.30 x 0.30 m at (4.0, -3.0).
    let col = &project.fixtures[0];
    assert_eq!(col.kind, FixtureKind::Column);
    assert!((col.width - 0.30).abs() < 0.02);
    assert!((col.depth - 0.30).abs() < 0.02);
    assert!((col.center.x - 4.0).abs() < 0.02);
    assert!((col.center.y - (-3.0)).abs() < 0.02);

    // Anonymous `ifc_survey` MUST NOT leak any confidential name, author, file name or GlobalId!
    let doc = parse_step(ifc, &budget).unwrap();
    let survey = survey_document(&doc, ifc.len());
    let json = serde_json::to_string(&survey).unwrap();
    for forbidden in [
        "Edificio Confidencial",
        "Terreo Secreto",
        "Joao Silva",
        "Escritorio XYZ",
        "obra_secreta",
        "0123456789ABCDEFGHIJKL",
        "TQS_Viga",
        "ArmaduraPositiva",
        "Viga Metalica",
    ] {
        assert!(
            !json.contains(forbidden),
            "ifc_survey leaked confidential token '{forbidden}' in JSON: {json}"
        );
    }
    assert_eq!(survey.authoring_family, "Revit");
    assert_eq!(survey.length_unit, "MILLIMETRE");
    assert_eq!(survey.custom_pset_count, 1);
    assert!(survey.compatibility_pct >= 95.0);
}

#[test]
fn hostile_step_nesting_bomb_and_memory_budget_abort_cleanly() {
    let deep = format!(
        "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1=IFCTEST({}1{});\nENDSEC;\nEND-ISO-10303-21;",
        "(".repeat(80),
        ")".repeat(80)
    );
    let err = import_ifc_bytes(
        deep.as_bytes(),
        &IfcImportOptions::default(),
        &MemoryBudget::none(),
    )
    .expect_err("deeply nested STEP must be rejected");
    assert!(
        err.to_lowercase().contains("profund") || err.to_lowercase().contains("aninh"),
        "unexpected error: {err}"
    );
}

#[test]
fn ifc_grid_expanded_typologies_and_rich_qto_round_trip() {
    use crate::domain::openings::{DoorType, WindowType};

    let mut project = SampleProject::CasaTerrea.build();
    project
        .add_structural_axis("1", Point::new(0.0, 0.0), Point::new(0.0, 8.0))
        .unwrap();
    project
        .add_structural_axis("2", Point::new(4.0, 0.0), Point::new(4.0, 8.0))
        .unwrap();
    project
        .add_structural_axis("A", Point::new(-1.0, 0.0), Point::new(5.0, 0.0))
        .unwrap();
    project
        .add_structural_axis("B", Point::new(-1.0, 4.0), Point::new(5.0, 4.0))
        .unwrap();

    // Assign expanded DoorType and WindowType variants.
    let mut door_set = false;
    let mut win_set = false;
    for op in &mut project.openings {
        if op.kind.is_door() && !door_set {
            op.door_type = Some(DoorType::DoubleSliding);
            door_set = true;
        } else if !op.kind.is_door() && !win_set {
            op.window_type = Some(WindowType::MaximAr);
            win_set = true;
        }
    }
    assert!(door_set && win_set);

    // Add a structural column and a structural beam run to exercise Qto_ColumnBaseQuantities & Qto_BeamBaseQuantities.
    let col_id = project.id();
    project.fixtures.push(crate::domain::fixtures::Fixture {
        id: col_id,
        kind: FixtureKind::Column,
        center: Point::new(4.0, 4.0),
        width: 0.30,
        depth: 0.30,
        quarter_turns: 0,
        angle_rad: 0.0,
        electrical: None,
        structural_load_kn: Some(120.0),
        pile: None,
    });
    let beam_id = project.id();
    project.runs.push(Run {
        id: beam_id,
        kind: RunKind::Beam,
        start: Point::new(0.0, 4.0),
        end: Point::new(4.0, 4.0),
        type_name: "Viga 20x40".to_owned(),
        offset_m: 2.6,
        end_offset_m: None,
        justify: Justify::Centre,
        join: true,
        system: "Estrutura".to_owned(),
        layer_id: None,
        params: Default::default(),
    });

    for schema in IfcSchema::ALL {
        let opts = IfcExportOptions {
            schema,
            ..IfcExportOptions::default()
        };
        let (step, _rep) = export_ifc_string(&project, &opts).unwrap();
        let doc = assert_valid_ifc_express(&step, schema);

        // Must emit IfcGrid + 4 IfcGridAxis across all schemas.
        assert_eq!(doc.ids_of("IFCGRID").len(), 1);
        assert_eq!(doc.ids_of("IFCGRIDAXIS").len(), 4);

        // Must emit richer Qto_* quantities.
        assert!(step.contains("Qto_WallBaseQuantities"));
        assert!(step.contains("GrossVolume"));
        assert!(step.contains("Qto_SlabBaseQuantities"));
        assert!(step.contains("GrossArea"));
        assert!(step.contains("Qto_ColumnBaseQuantities"));
        assert!(step.contains("Qto_BeamBaseQuantities"));

        if schema != IfcSchema::Ifc2x3 {
            assert!(!doc.ids_of("IFCDOORTYPE").is_empty());
            assert!(!doc.ids_of("IFCWINDOWTYPE").is_empty());
            assert!(!doc.ids_of("IFCRELDEFINESBYTYPE").is_empty());
        }

        // Round-trip import verifies axes and expanded door/window typologies survive!
        let (imported, _imp_rep) = import_ifc_bytes(
            step.as_bytes(),
            &IfcImportOptions::default(),
            &MemoryBudget::none(),
        )
        .unwrap();
        assert_eq!(imported.structural_axes.len(), 4, "schema={schema:?}");
        let labels: BTreeSet<&str> = imported
            .structural_axes
            .iter()
            .map(|a| a.label.as_str())
            .collect();
        assert!(
            labels.contains("1")
                && labels.contains("2")
                && labels.contains("A")
                && labels.contains("B")
        );
        assert!(
            imported
                .openings
                .iter()
                .any(|o| o.door_type == Some(DoorType::DoubleSliding)),
            "DoubleSliding door type must round-trip in {schema:?}"
        );
        assert!(
            imported
                .openings
                .iter()
                .any(|o| o.window_type == Some(WindowType::MaximAr)),
            "MaximAr window type must round-trip in {schema:?}"
        );
    }
}

#[test]
fn external_tool_fixtures_archicad_eberick_and_revit_grid_round_trip() {
    use crate::domain::openings::{DoorType, WindowType};

    // Fixture combining ArchiCAD revolving/folding openings, Revit IfcGrid + IfcWindowType,
    // and Eberick structural Pset in centimetre units.
    let ifc = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('ViewDefinition [CoordinationView_V2.0]'),'2;1');
FILE_NAME('eberick_archicad_fixture.ifc','2026-04-01T10:00:00',('Eng.'),('AltoQi / ArchiCAD'),'IFC4','AltoQi Eberick / ArchiCAD','');
FILE_SCHEMA(('IFC4'));
ENDSEC;
DATA;
#1=IFCSIUNIT(*,.LENGTHUNIT.,.CENTI.,.METRE.);
#2=IFCUNITASSIGNMENT((#1));
#3=IFCCARTESIANPOINT((0.,0.,0.));
#4=IFCDIRECTION((0.,0.,1.));
#5=IFCDIRECTION((1.,0.,0.));
#6=IFCAXIS2PLACEMENT3D(#3,#4,#5);
#7=IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.E-5,#6,$);
#8=IFCPROJECT('0A1B2C3D4E5F6G7H8I9J0K',$,'Projeto Integrado',$,$,$,$,(#7),#2);
#9=IFCLOCALPLACEMENT($,#6);
#10=IFCBUILDINGSTOREY('1A1B2C3D4E5F6G7H8I9J0K',$,'Terreo',$,$,#9,$,$,.ELEMENT.,0.);
#11=IFCRELAGGREGATES('2A1B2C3D4E5F6G7H8I9J0K',$,$,$,#8,(#10));
#20=IFCCARTESIANPOINT((0.,0.));
#21=IFCCARTESIANPOINT((0.,600.));
#22=IFCPOLYLINE((#20,#21));
#23=IFCGRIDAXIS('E1',#22,.T.);
#24=IFCCARTESIANPOINT((0.,0.));
#25=IFCCARTESIANPOINT((800.,0.));
#26=IFCPOLYLINE((#24,#25));
#27=IFCGRIDAXIS('EA',#26,.T.);
#28=IFCGRID('3A1B2C3D4E5F6G7H8I9J0K',$,'Eixos Eberick',$,$,#9,$,(#23),(#27),$,.RECTANGULAR.);
#30=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,600.,15.);
#31=IFCEXTRUDEDAREASOLID(#30,#6,#4,300.);
#32=IFCSHAPEREPRESENTATION(#7,'Body','SweptSolid',(#31));
#33=IFCPRODUCTDEFINITIONSHAPE($,$,(#32));
#34=IFCCARTESIANPOINT((300.,0.,0.));
#35=IFCAXIS2PLACEMENT3D(#34,#4,#5);
#36=IFCLOCALPLACEMENT(#9,#35);
#37=IFCWALLSTANDARDCASE('4A1B2C3D4E5F6G7H8I9J0K',$,'Parede ArchiCAD',$,$,#36,#33,'W1',.SOLIDWALL.);
#40=IFCCARTESIANPOINT((150.,0.,0.));
#41=IFCAXIS2PLACEMENT3D(#40,#4,#5);
#42=IFCLOCALPLACEMENT(#9,#41);
#43=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,180.,20.);
#44=IFCEXTRUDEDAREASOLID(#43,#6,#4,210.);
#45=IFCSHAPEREPRESENTATION(#7,'Body','SweptSolid',(#44));
#46=IFCPRODUCTDEFINITIONSHAPE($,$,(#45));
#47=IFCDOOR('5A1B2C3D4E5F6G7H8I9J0K',$,'Porta Giratoria',$,$,#42,#46,'P1',210.,180.,.DOOR.,.REVOLVING.,$);
#48=IFCDOORTYPE('5B1B2C3D4E5F6G7H8I9J0K',$,'Revolving Entrance',$,$,$,$,$,$,.DOOR.,.REVOLVING.,.F.,$);
#49=IFCRELDEFINESBYTYPE('5C1B2C3D4E5F6G7H8I9J0K',$,$,$,(#47),#48);
#50=IFCCARTESIANPOINT((450.,0.,110.));
#51=IFCAXIS2PLACEMENT3D(#50,#4,#5);
#52=IFCLOCALPLACEMENT(#9,#51);
#53=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,120.,15.);
#54=IFCEXTRUDEDAREASOLID(#53,#6,#4,100.);
#55=IFCSHAPEREPRESENTATION(#7,'Body','SweptSolid',(#54));
#56=IFCPRODUCTDEFINITIONSHAPE($,$,(#55));
#57=IFCWINDOW('6A1B2C3D4E5F6G7H8I9J0K',$,'Janela Casement',$,$,#52,#56,'J1',100.,120.,.WINDOW.,.DOUBLE_PANEL_VERTICAL.,$);
#58=IFCWINDOWTYPE('6B1B2C3D4E5F6G7H8I9J0K',$,'Casement 2F',$,$,$,$,$,$,.WINDOW.,.DOUBLE_PANEL_VERTICAL.,.F.,$);
#59=IFCRELDEFINESBYTYPE('6C1B2C3D4E5F6G7H8I9J0K',$,$,$,(#57),#58);
#60=IFCRECTANGLEPROFILEDEF(.AREA.,$,$,25.,40.);
#61=IFCEXTRUDEDAREASOLID(#60,#6,#4,300.);
#62=IFCSHAPEREPRESENTATION(#7,'Body','SweptSolid',(#61));
#63=IFCPRODUCTDEFINITIONSHAPE($,$,(#62));
#64=IFCCOLUMN('7A1B2C3D4E5F6G7H8I9J0K',$,'P1 Eberick',$,$,#9,#63,'P1',.COLUMN.);
#65=IFCPROPERTYSINGLEVALUE('fck_MPa',$,IFCLABEL('30'),$);
#66=IFCPROPERTYSET('8A1B2C3D4E5F6G7H8I9J0K',$,'Pset_Eberick_Pilar',$,(#65));
#67=IFCRELDEFINESBYPROPERTIES('9A1B2C3D4E5F6G7H8I9J0K',$,$,$,(#64),#66);
#70=IFCRELCONTAINEDINSPATIALSTRUCTURE('AA1B2C3D4E5F6G7H8I9J0K',$,$,$,(#28,#37,#47,#57,#64),#10);
ENDSEC;
END-ISO-10303-21;"#;

    let (proj, rep) = import_ifc_bytes(
        ifc.as_bytes(),
        &IfcImportOptions::default(),
        &MemoryBudget::none(),
    )
    .unwrap();
    assert_eq!(rep.length_unit_label, "cm");
    assert_eq!(proj.structural_axes.len(), 2);
    assert!(
        proj.openings
            .iter()
            .any(|o| o.door_type == Some(DoorType::Revolving))
    );
    assert!(
        proj.openings
            .iter()
            .any(|o| o.window_type == Some(WindowType::Casement))
    );
    assert!(proj.fixtures.iter().any(|f| f.kind == FixtureKind::Column));

    // Re-export through Trazo and verify Pset_Eberick_Pilar, IfcGrid, and Qto_ColumnBaseQuantities survive!
    let (reexported, _) = export_ifc_string(&proj, &IfcExportOptions::default()).unwrap();
    let _doc = assert_valid_ifc_express(&reexported, IfcSchema::Ifc4);
    assert!(reexported.contains("Pset_Eberick_Pilar"));
    assert!(reexported.contains("IFCGRID("));
    assert!(reexported.contains("Qto_ColumnBaseQuantities"));
}
