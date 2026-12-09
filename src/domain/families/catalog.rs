//! Built-in families (T-27), written for Trazo and released CC0: a sliding
//! window, a hinged door, a table, a toilet, a washbasin, a light fitting,
//! a distribution board, a gate valve, an SPDA air terminal and a data
//! outlet. Every one is an ordinary `.trazof` family, so it can be copied,
//! edited and saved like the person's own.

use super::{
    Axis, Connector, ConnectorFlow, ConnectorKind, CoordExpr, Detail, Family, FamilyCategory,
    FamilyParameter, FamilyType, HostCut, LoadSpec, PipeDomain, PlaneConstraint, PowerSystem,
    RefPlane, SketchPlane, Solid, SolidShape, SymbolLine,
};

fn s(text: &str) -> String {
    text.to_owned()
}

fn param(name: &str, default: f64, instance: bool) -> FamilyParameter {
    FamilyParameter {
        name: s(name),
        formula: None,
        instance,
        default,
    }
}

fn driven(name: &str, formula: &str) -> FamilyParameter {
    FamilyParameter {
        name: s(name),
        formula: Some(s(formula)),
        instance: false,
        default: 0.0,
    }
}

fn rect(x0: &str, y0: &str, x1: &str, y1: &str) -> Vec<[String; 2]> {
    vec![
        [s(x0), s(y0)],
        [s(x1), s(y0)],
        [s(x1), s(y1)],
        [s(x0), s(y1)],
    ]
}

fn solid(name: &str, material: &str, shape: SolidShape) -> Solid {
    Solid {
        name: s(name),
        shape,
        void: false,
        material: s(material),
        visible: None,
    }
}

fn front(profile: Vec<[String; 2]>, start: &str, end: &str) -> SolidShape {
    SolidShape::Extrusion {
        plane: SketchPlane::Front,
        profile,
        start: s(start),
        end: s(end),
    }
}

fn plan(profile: Vec<[String; 2]>, start: &str, end: &str) -> SolidShape {
    SolidShape::Extrusion {
        plane: SketchPlane::Plan,
        profile,
        start: s(start),
        end: s(end),
    }
}

fn line(ax: &str, ay: &str, bx: &str, by: &str, detail: Detail) -> SymbolLine {
    SymbolLine {
        a: [s(ax), s(ay)],
        b: [s(bx), s(by)],
        detail,
        visible: None,
    }
}

fn connector(
    name: &str,
    kind: ConnectorKind,
    at: [&str; 3],
    direction: [f64; 3],
    size: Option<&str>,
) -> Connector {
    Connector {
        id: 0,
        guid: None,
        name: s(name),
        kind,
        system: None,
        domain: None,
        flow: ConnectorFlow::Both,
        at: Some([
            CoordExpr::from_formula(at[0]),
            CoordExpr::from_formula(at[1]),
            CoordExpr::from_formula(at[2]),
        ]),
        direction: Some([
            CoordExpr::from_num(direction[0]),
            CoordExpr::from_num(direction[1]),
            CoordExpr::from_num(direction[2]),
        ]),
        size: size.map(CoordExpr::from_formula),
        poles: 1,
        voltage: None,
        load_va: None,
        power_factor: None,
        classification: String::new(),
    }
}

fn family(name: &str, category: FamilyCategory, description: &str) -> Family {
    Family {
        format: 1,
        name: s(name),
        category,
        description: s(description),
        parameters: Vec::new(),
        types: Vec::new(),
        planes: Vec::new(),
        constraints: Vec::new(),
        solids: Vec::new(),
        symbol: Vec::new(),
        nested: Vec::new(),
        connectors: Vec::new(),
        host_cut: None,
    }
}

/// Sliding window with two leaves: frame, leaves (frames cut by a void)
/// and glass all follow `Largura` and `Altura`.
fn sliding_window() -> Family {
    let mut f = family(
        "Janela de correr 2 folhas",
        FamilyCategory::Window,
        "Caixilho, duas folhas de correr e vidros; largura, altura e peitoril por instância.",
    );
    f.parameters = vec![
        param("Largura", 1200.0, true),
        param("Altura", 1000.0, true),
        param("Peitoril", 1100.0, true),
        param("Caixilho", 50.0, false),
        param("Profundidade", 80.0, false),
        param("Perfil da folha", 40.0, false),
        driven("Largura da folha", "(Largura - 2 * Caixilho) / 2 + 25"),
        driven("Altura da folha", "Altura - 2 * Caixilho"),
        driven(
            "Area de vidro",
            "2 * ([Largura da folha] - 2 * [Perfil da folha]) * ([Altura da folha] - 2 * [Perfil da folha]) / 1000000",
        ),
    ];
    f.types = vec![
        FamilyType {
            name: s("Alumínio branco"),
            values: vec![(s("Caixilho"), 50.0), (s("Profundidade"), 80.0)],
        },
        FamilyType {
            name: s("Alumínio reforçado"),
            values: vec![(s("Caixilho"), 70.0), (s("Profundidade"), 100.0)],
        },
    ];
    let half = "-Profundidade / 2";
    let half_up = "Profundidade / 2";
    f.solids = vec![
        solid(
            "Caixilho inferior",
            "Alumínio",
            front(rect("0", "0", "Largura", "Caixilho"), half, half_up),
        ),
        solid(
            "Caixilho superior",
            "Alumínio",
            front(
                rect("0", "Altura - Caixilho", "Largura", "Altura"),
                half,
                half_up,
            ),
        ),
        solid(
            "Caixilho esquerdo",
            "Alumínio",
            front(
                rect("0", "Caixilho", "Caixilho", "Altura - Caixilho"),
                half,
                half_up,
            ),
        ),
        solid(
            "Caixilho direito",
            "Alumínio",
            front(
                rect(
                    "Largura - Caixilho",
                    "Caixilho",
                    "Largura",
                    "Altura - Caixilho",
                ),
                half,
                half_up,
            ),
        ),
        solid(
            "Folha 1",
            "Alumínio",
            front(
                rect(
                    "Caixilho",
                    "Caixilho",
                    "Caixilho + [Largura da folha]",
                    "Altura - Caixilho",
                ),
                "-30",
                "-5",
            ),
        ),
        solid(
            "Folha 2",
            "Alumínio",
            front(
                rect(
                    "Largura - Caixilho - [Largura da folha]",
                    "Caixilho",
                    "Largura - Caixilho",
                    "Altura - Caixilho",
                ),
                "5",
                "30",
            ),
        ),
        Solid {
            name: s("Vão da folha 1"),
            shape: front(
                rect(
                    "Caixilho + [Perfil da folha]",
                    "Caixilho + [Perfil da folha]",
                    "Caixilho + [Largura da folha] - [Perfil da folha]",
                    "Altura - Caixilho - [Perfil da folha]",
                ),
                "-31",
                "-4",
            ),
            void: true,
            material: String::new(),
            visible: None,
        },
        Solid {
            name: s("Vão da folha 2"),
            shape: front(
                rect(
                    "Largura - Caixilho - [Largura da folha] + [Perfil da folha]",
                    "Caixilho + [Perfil da folha]",
                    "Largura - Caixilho - [Perfil da folha]",
                    "Altura - Caixilho - [Perfil da folha]",
                ),
                "4",
                "31",
            ),
            void: true,
            material: String::new(),
            visible: None,
        },
        solid(
            "Vidro 1",
            "Vidro",
            front(
                rect(
                    "Caixilho + [Perfil da folha]",
                    "Caixilho + [Perfil da folha]",
                    "Caixilho + [Largura da folha] - [Perfil da folha]",
                    "Altura - Caixilho - [Perfil da folha]",
                ),
                "-20",
                "-14",
            ),
        ),
        solid(
            "Vidro 2",
            "Vidro",
            front(
                rect(
                    "Largura - Caixilho - [Largura da folha] + [Perfil da folha]",
                    "Caixilho + [Perfil da folha]",
                    "Largura - Caixilho - [Perfil da folha]",
                    "Altura - Caixilho - [Perfil da folha]",
                ),
                "14",
                "20",
            ),
        ),
    ];
    f.symbol = vec![
        line("0", half, "Largura", half, Detail::Coarse),
        line("0", half_up, "Largura", half_up, Detail::Coarse),
        line("0", half, "0", half_up, Detail::Coarse),
        line("Largura", half, "Largura", half_up, Detail::Coarse),
        line(
            "Caixilho",
            "-17",
            "Caixilho + [Largura da folha]",
            "-17",
            Detail::Medium,
        ),
        line(
            "Largura - Caixilho - [Largura da folha]",
            "17",
            "Largura - Caixilho",
            "17",
            Detail::Medium,
        ),
    ];
    f.host_cut = Some(HostCut {
        width: s("Largura"),
        height: s("Altura"),
        sill: s("Peitoril"),
    });
    f
}

/// Hinged door: frame (jambs and head), leaf and swing.
fn hinged_door() -> Family {
    let mut f = family(
        "Porta de giro",
        FamilyCategory::Door,
        "Batente, folha e abertura de 90°.",
    );
    f.parameters = vec![
        param("Largura", 800.0, true),
        param("Altura", 2100.0, true),
        param("Batente", 40.0, false),
        param("Profundidade", 140.0, false),
        param("Espessura da folha", 35.0, false),
        driven("Largura da folha", "Largura - 2 * Batente"),
    ];
    f.types = vec![FamilyType {
        name: s("Madeira"),
        values: Vec::new(),
    }];
    let (a, b) = ("-Profundidade / 2", "Profundidade / 2");
    f.solids = vec![
        solid(
            "Batente esquerdo",
            "Madeira",
            front(rect("0", "0", "Batente", "Altura"), a, b),
        ),
        solid(
            "Batente direito",
            "Madeira",
            front(rect("Largura - Batente", "0", "Largura", "Altura"), a, b),
        ),
        solid(
            "Travessa",
            "Madeira",
            front(
                rect("Batente", "Altura - Batente", "Largura - Batente", "Altura"),
                a,
                b,
            ),
        ),
        solid(
            "Folha",
            "Madeira",
            front(
                rect("Batente", "10", "Largura - Batente", "Altura - Batente"),
                "0",
                "[Espessura da folha]",
            ),
        ),
    ];
    f.symbol = vec![
        line("0", a, "0", b, Detail::Coarse),
        line("Largura", a, "Largura", b, Detail::Coarse),
        line(
            "Batente",
            "0",
            "Batente",
            "-[Largura da folha]",
            Detail::Coarse,
        ),
    ];
    // The swing, as eight chords.
    for k in 0..8 {
        let (t0, t1) = (k as f64 * 90.0 / 8.0, (k + 1) as f64 * 90.0 / 8.0);
        f.symbol.push(line(
            &format!("Batente + [Largura da folha] * cos({t0})"),
            &format!("-[Largura da folha] * sin({t0})"),
            &format!("Batente + [Largura da folha] * cos({t1})"),
            &format!("-[Largura da folha] * sin({t1})"),
            Detail::Medium,
        ));
    }
    f.host_cut = Some(HostCut {
        width: s("Largura"),
        height: s("Altura"),
        sill: s("0"),
    });
    f
}

/// Table whose legs go from 4 to 6 past 1,80 m.
fn table() -> Family {
    let mut f = family(
        "Mesa retangular",
        FamilyCategory::Furniture,
        "Tampo e pernas; 6 pernas acima de 1,80 m.",
    );
    f.parameters = vec![
        param("Largura", 1600.0, true),
        param("Profundidade", 900.0, true),
        param("Altura", 750.0, false),
        param("Tampo", 30.0, false),
        param("Perna", 60.0, false),
        driven("Pernas", "if(Largura > 1800; 6; 4)"),
    ];
    f.types = vec![FamilyType {
        name: s("Madeira"),
        values: Vec::new(),
    }];
    f.solids = vec![solid(
        "Tampo",
        "Madeira",
        plan(
            rect("0", "0", "Largura", "Profundidade"),
            "Altura - Tampo",
            "Altura",
        ),
    )];
    for (x, y) in [
        ("0", "0"),
        ("Largura - Perna", "0"),
        ("0", "Profundidade - Perna"),
        ("Largura - Perna", "Profundidade - Perna"),
    ] {
        f.solids.push(solid(
            "Perna",
            "Madeira",
            plan(
                rect(x, y, &format!("{x} + Perna"), &format!("{y} + Perna")),
                "0",
                "Altura - Tampo",
            ),
        ));
    }
    for y in ["0", "Profundidade - Perna"] {
        let mut leg = solid(
            "Perna central",
            "Madeira",
            plan(
                rect(
                    "(Largura - Perna) / 2",
                    y,
                    "(Largura + Perna) / 2",
                    &format!("{y} + Perna"),
                ),
                "0",
                "Altura - Tampo",
            ),
        );
        leg.visible = Some(s("Pernas > 4"));
        f.solids.push(leg);
    }
    f
}

fn toilet() -> Family {
    let mut f = family(
        "Vaso sanitário com caixa acoplada",
        FamilyCategory::Plumbing,
        "Bacia, caixa acoplada e pontos de esgoto e água fria.",
    );
    f.parameters = vec![
        param("Largura", 380.0, false),
        param("Comprimento", 650.0, false),
        param("Altura", 400.0, false),
    ];
    f.types = vec![FamilyType {
        name: s("Louça branca"),
        values: Vec::new(),
    }];
    f.solids = vec![
        solid(
            "Bacia",
            "Louça",
            SolidShape::Blend {
                bottom: rect(
                    "Largura * 0.25",
                    "200",
                    "Largura * 0.75",
                    "Comprimento - 100",
                ),
                top: rect("0", "180", "Largura", "Comprimento"),
                start: s("0"),
                end: s("Altura"),
            },
        ),
        solid(
            "Caixa acoplada",
            "Louça",
            plan(rect("0", "0", "Largura", "180"), "Altura", "Altura + 380"),
        ),
    ];
    f.connectors = vec![
        Connector {
            domain: Some(PipeDomain::Waste),
            flow: ConnectorFlow::Out,
            classification: s("Aparelho sanitário"),
            ..connector(
                "Esgoto",
                ConnectorKind::Pipe,
                ["Largura / 2", "300", "0"],
                [0.0, 0.0, -1.0],
                Some("100"),
            )
        },
        Connector {
            domain: Some(PipeDomain::Cold),
            flow: ConnectorFlow::In,
            classification: s("Ponto água fria"),
            ..connector(
                "Água fria",
                ConnectorKind::Pipe,
                ["Largura / 2 + 120", "0", "200"],
                [0.0, -1.0, 0.0],
                Some("20"),
            )
        },
    ];
    f
}

fn washbasin() -> Family {
    let mut f = family(
        "Lavatório de bancada",
        FamilyCategory::Plumbing,
        "Tampo com cuba recortada por vazio e pontos hidráulicos.",
    );
    f.parameters = vec![
        param("Largura", 800.0, true),
        param("Profundidade", 500.0, false),
        param("Altura", 850.0, false),
        param("Cuba", 380.0, false),
    ];
    f.types = vec![FamilyType {
        name: s("Granito"),
        values: Vec::new(),
    }];
    f.solids = vec![
        solid(
            "Bancada",
            "Granito",
            plan(
                rect("0", "0", "Largura", "Profundidade"),
                "Altura - 150",
                "Altura",
            ),
        ),
        Solid {
            name: s("Cuba"),
            shape: plan(
                rect(
                    "(Largura - Cuba) / 2",
                    "60",
                    "(Largura + Cuba) / 2",
                    "Profundidade - 60",
                ),
                "Altura - 130",
                "Altura + 10",
            ),
            void: true,
            material: String::new(),
            visible: None,
        },
    ];
    f.connectors = vec![
        Connector {
            domain: Some(PipeDomain::Waste),
            flow: ConnectorFlow::Out,
            classification: s("Ramal de descarga"),
            ..connector(
                "Esgoto",
                ConnectorKind::Pipe,
                ["Largura / 2", "Profundidade / 2", "Altura - 150"],
                [0.0, 0.0, -1.0],
                Some("40"),
            )
        },
        Connector {
            domain: Some(PipeDomain::Cold),
            flow: ConnectorFlow::In,
            classification: s("Ponto água fria"),
            ..connector(
                "Água fria",
                ConnectorKind::Pipe,
                ["Largura / 2", "0", "Altura - 300"],
                [0.0, -1.0, 0.0],
                Some("20"),
            )
        },
    ];
    f
}

fn light() -> Family {
    let mut f = family(
        "Luminária pendente",
        FamilyCategory::Lighting,
        "Cúpula torneada pendurada; ponto elétrico no teto.",
    );
    f.parameters = vec![
        param("Diâmetro", 400.0, true),
        param("Altura da cúpula", 220.0, false),
        param("Pendente", 600.0, true),
        param("Potência VA", 18.0, true),
        param("Tensão V", 127.0, true),
    ];
    f.types = vec![FamilyType {
        name: s("LED 18 W"),
        values: Vec::new(),
    }];
    f.solids = vec![solid(
        "Cúpula",
        "Alumínio",
        SolidShape::Revolve {
            profile: vec![
                [s("0"), s("0")],
                [s("Diâmetro / 2"), s("0")],
                [s("Diâmetro / 8"), s("[Altura da cúpula]")],
                [s("0"), s("[Altura da cúpula]")],
            ],
            centre: [s("0"), s("0")],
            angle: s("360"),
        },
    )];
    f.connectors = vec![Connector {
        system: Some(PowerSystem::PowerBalanced),
        poles: 1,
        voltage: Some(CoordExpr::from_formula("[Tensão V]")),
        load_va: Some(LoadSpec::One(CoordExpr::from_formula("[Potência VA]"))),
        power_factor: Some(CoordExpr::from_num(0.92)),
        classification: s("Iluminação"),
        ..connector(
            "Alimentação",
            ConnectorKind::Power,
            ["0", "0", "[Altura da cúpula] + Pendente"],
            [0.0, 0.0, 1.0],
            None,
        )
    }];
    f
}

fn panel() -> Family {
    let mut f = family(
        "Quadro de distribuição",
        FamilyCategory::Electrical,
        "Caixa de embutir com entrada de alimentação.",
    );
    f.parameters = vec![
        param("Disjuntores", 12.0, true),
        driven(
            "Largura",
            "if(Disjuntores > 24; 520; if(Disjuntores > 12; 380; 270))",
        ),
        param("Altura", 400.0, false),
        param("Profundidade", 95.0, false),
    ];
    f.types = vec![FamilyType {
        name: s("Embutir"),
        values: Vec::new(),
    }];
    f.solids = vec![solid(
        "Caixa",
        "Aço",
        plan(
            rect("0", "0", "Largura", "Profundidade"),
            "1500",
            "1500 + Altura",
        ),
    )];
    f.connectors = vec![Connector {
        system: Some(PowerSystem::PowerBalanced),
        poles: 2,
        voltage: Some(CoordExpr::from_num(220.0)),
        power_factor: Some(CoordExpr::from_num(0.95)),
        classification: s("Quadro de distribuição"),
        ..connector(
            "Alimentação",
            ConnectorKind::Power,
            ["Largura / 2", "Profundidade / 2", "1500 + Altura"],
            [0.0, 0.0, 1.0],
            None,
        )
    }];
    f
}

fn valve() -> Family {
    let mut f = family(
        "Registro de gaveta",
        FamilyCategory::Plumbing,
        "Corpo torneado com duas conexões de tubulação.",
    );
    f.parameters = vec![param("Bitola", 25.0, true), driven("Corpo", "Bitola * 2.2")];
    f.types = vec![FamilyType {
        name: s("Bronze"),
        values: Vec::new(),
    }];
    f.solids = vec![solid(
        "Corpo",
        "Bronze",
        SolidShape::Sweep {
            path: vec![[s("-Corpo"), s("0"), s("0")], [s("Corpo"), s("0"), s("0")]],
            profile: rect(
                "-Bitola * 0.7",
                "-Bitola * 0.7",
                "Bitola * 0.7",
                "Bitola * 0.7",
            ),
        },
    )];
    f.connectors = vec![
        Connector {
            flow: ConnectorFlow::In,
            classification: s("Registro hidráulico"),
            ..connector(
                "Entrada",
                ConnectorKind::Pipe,
                ["-Corpo", "0", "0"],
                [-1.0, 0.0, 0.0],
                Some("Bitola"),
            )
        },
        Connector {
            flow: ConnectorFlow::Out,
            classification: s("Registro hidráulico"),
            ..connector(
                "Saída",
                ConnectorKind::Pipe,
                ["Corpo", "0", "0"],
                [1.0, 0.0, 0.0],
                Some("Bitola"),
            )
        },
    ];
    f
}

fn air_terminal() -> Family {
    let mut f = family(
        "Captor tipo Franklin",
        FamilyCategory::Lightning,
        "Mastro e captor; conector da descida do SPDA.",
    );
    f.parameters = vec![
        param("Altura do mastro", 3000.0, true),
        param("Diâmetro", 50.0, false),
    ];
    f.types = vec![FamilyType {
        name: s("Aço galvanizado"),
        values: Vec::new(),
    }];
    f.solids = vec![
        solid(
            "Mastro",
            "Aço",
            SolidShape::SweptBlend {
                path: vec![
                    [s("0"), s("0"), s("0")],
                    [s("0"), s("0"), s("[Altura do mastro]")],
                ],
                start_profile: rect(
                    "-Diâmetro / 2",
                    "-Diâmetro / 2",
                    "Diâmetro / 2",
                    "Diâmetro / 2",
                ),
                end_profile: rect(
                    "-Diâmetro / 4",
                    "-Diâmetro / 4",
                    "Diâmetro / 4",
                    "Diâmetro / 4",
                ),
            },
        ),
        solid(
            "Captor",
            "Latão",
            SolidShape::Revolve {
                profile: vec![
                    [s("0"), s("[Altura do mastro]")],
                    [s("30"), s("[Altura do mastro]")],
                    [s("0"), s("[Altura do mastro] + 300")],
                ],
                centre: [s("0"), s("0")],
                angle: s("360"),
            },
        ),
    ];
    f.connectors = vec![Connector {
        classification: s("Captação SPDA"),
        ..connector(
            "Descida",
            ConnectorKind::Earthing,
            ["0", "0", "0"],
            [0.0, 0.0, -1.0],
            Some("Diâmetro"),
        )
    }];
    f
}

fn data_outlet() -> Family {
    let mut f = family(
        "Tomada de dados RJ45",
        FamilyCategory::Data,
        "Caixa 4×2 com tomada RJ45.",
    );
    f.parameters = vec![param("Altura de instalação", 300.0, true)];
    f.types = vec![FamilyType {
        name: s("Cat 6"),
        values: Vec::new(),
    }];
    f.solids = vec![solid(
        "Caixa",
        "PVC",
        plan(
            rect("0", "0", "115", "20"),
            "[Altura de instalação]",
            "[Altura de instalação] + 75",
        ),
    )];
    f.connectors = vec![Connector {
        classification: s("Cabeamento Estruturado"),
        ..connector(
            "Cabo",
            ConnectorKind::Data,
            ["57", "0", "[Altura de instalação]"],
            [0.0, -1.0, 0.0],
            None,
        )
    }];
    f
}

fn double_door() -> Family {
    let mut f = family(
        "Porta dupla de abrir",
        FamilyCategory::Door,
        "Porta de duas folhas simétricas com planos de referência EQ, batente e arco de abertura.",
    );
    f.parameters = vec![
        param("Largura", 1600.0, true),
        param("Altura", 2100.0, true),
        param("Batente", 45.0, false),
        param("Espessura", 38.0, false),
        param("Parede", 150.0, false),
        driven("Largura da folha", "(Largura - 2 * Batente) / 2"),
    ];
    f.types = vec![
        FamilyType {
            name: s("160×210 cm — Madeira"),
            values: vec![(s("Batente"), 45.0), (s("Espessura"), 38.0)],
        },
        FamilyType {
            name: s("180×210 cm — Alumínio"),
            values: vec![(s("Batente"), 55.0), (s("Espessura"), 42.0)],
        },
    ];
    f.planes = vec![
        RefPlane {
            name: s("Esq"),
            axis: Axis::X,
            at: Some(s("0")),
        },
        RefPlane {
            name: s("Centro"),
            axis: Axis::X,
            at: None,
        },
        RefPlane {
            name: s("Dir"),
            axis: Axis::X,
            at: Some(s("Largura")),
        },
    ];
    f.constraints = vec![PlaneConstraint::Eq {
        planes: vec![s("Esq"), s("Centro"), s("Dir")],
    }];
    f.solids = vec![
        solid(
            "Batente esquerdo",
            "Madeira",
            front(
                rect("0", "0", "Batente", "Altura"),
                "-Parede / 2",
                "Parede / 2",
            ),
        ),
        solid(
            "Batente direito",
            "Madeira",
            front(
                rect("Largura - Batente", "0", "Largura", "Altura"),
                "-Parede / 2",
                "Parede / 2",
            ),
        ),
        solid(
            "Verga",
            "Madeira",
            front(
                rect("Batente", "Altura - Batente", "Largura - Batente", "Altura"),
                "-Parede / 2",
                "Parede / 2",
            ),
        ),
        solid(
            "Folha esquerda",
            "Madeira",
            front(
                rect("Batente", "0", "Centro - 2", "Altura - Batente"),
                "-Espessura / 2",
                "Espessura / 2",
            ),
        ),
        solid(
            "Folha direita",
            "Madeira",
            front(
                rect("Centro + 2", "0", "Largura - Batente", "Altura - Batente"),
                "-Espessura / 2",
                "Espessura / 2",
            ),
        ),
    ];
    f.symbol = vec![
        line("0", "-Parede / 2", "0", "Parede / 2", Detail::Coarse),
        line(
            "Largura",
            "-Parede / 2",
            "Largura",
            "Parede / 2",
            Detail::Coarse,
        ),
        line(
            "Batente",
            "0",
            "Batente",
            "[Largura da folha]",
            Detail::Coarse,
        ),
        line(
            "Largura - Batente",
            "0",
            "Largura - Batente",
            "[Largura da folha]",
            Detail::Coarse,
        ),
        line(
            "Batente",
            "[Largura da folha]",
            "Centro",
            "0",
            Detail::Medium,
        ),
        line(
            "Largura - Batente",
            "[Largura da folha]",
            "Centro",
            "0",
            Detail::Medium,
        ),
        line(
            "Batente",
            "Espessura",
            "Batente + Espessura",
            "[Largura da folha]",
            Detail::Fine,
        ),
        line(
            "Largura - Batente",
            "Espessura",
            "Largura - Batente - Espessura",
            "[Largura da folha]",
            Detail::Fine,
        ),
    ];
    f.host_cut = Some(HostCut {
        width: s("Largura"),
        height: s("Altura"),
        sill: s("0"),
    });
    f
}

fn curtain_mullion_window() -> Family {
    let mut f = family(
        "Janela maxim-ar com bandeira",
        FamilyCategory::Window,
        "Caixilho de alumínio com travessa horizontal (bandeira fixa + folha maxim-ar).",
    );
    f.parameters = vec![
        param("Largura", 1200.0, true),
        param("Altura", 1200.0, true),
        param("Peitoril", 1000.0, true),
        param("Bandeira", 350.0, true),
        param("Caixilho", 45.0, false),
        param("Profundidade", 80.0, false),
        driven("Altura util", "Altura - Bandeira"),
    ];
    f.types = vec![
        FamilyType {
            name: s("Alumínio fosco"),
            values: vec![(s("Caixilho"), 45.0), (s("Profundidade"), 80.0)],
        },
        FamilyType {
            name: s("Alumínio preto"),
            values: vec![(s("Caixilho"), 55.0), (s("Profundidade"), 90.0)],
        },
    ];
    f.planes = vec![
        RefPlane {
            name: s("Base"),
            axis: Axis::Z,
            at: Some(s("0")),
        },
        RefPlane {
            name: s("Travessa"),
            axis: Axis::Z,
            at: None,
        },
        RefPlane {
            name: s("Topo"),
            axis: Axis::Z,
            at: Some(s("Altura")),
        },
    ];
    f.constraints = vec![PlaneConstraint::Lock {
        from: s("Topo"),
        to: s("Travessa"),
        distance: s("-Bandeira"),
    }];
    let h0 = "-Profundidade / 2";
    let h1 = "Profundidade / 2";
    f.solids = vec![
        solid(
            "Quadro externo",
            "Alumínio",
            front(rect("0", "0", "Largura", "Altura"), h0, h1),
        ),
        Solid {
            name: s("Vão interno"),
            shape: front(
                rect(
                    "Caixilho",
                    "Caixilho",
                    "Largura - Caixilho",
                    "Altura - Caixilho",
                ),
                "-Profundidade",
                "Profundidade",
            ),
            void: true,
            material: String::new(),
            visible: None,
        },
        solid(
            "Travessa bandeira",
            "Alumínio",
            front(
                rect(
                    "Caixilho",
                    "Travessa - Caixilho / 2",
                    "Largura - Caixilho",
                    "Travessa + Caixilho / 2",
                ),
                h0,
                h1,
            ),
        ),
        solid(
            "Vidro",
            "Vidro",
            front(
                rect(
                    "Caixilho",
                    "Caixilho",
                    "Largura - Caixilho",
                    "Altura - Caixilho",
                ),
                "-4",
                "4",
            ),
        ),
    ];
    f.symbol = vec![
        line("0", h0, "Largura", h0, Detail::Coarse),
        line("0", h1, "Largura", h1, Detail::Coarse),
        line("0", h0, "0", h1, Detail::Coarse),
        line("Largura", h0, "Largura", h1, Detail::Coarse),
        line("Caixilho", "0", "Largura - Caixilho", "0", Detail::Medium),
        line("Caixilho", "-12", "Largura - Caixilho", "-12", Detail::Fine),
        line("Caixilho", "12", "Largura - Caixilho", "12", Detail::Fine),
    ];
    f.host_cut = Some(HostCut {
        width: s("Largura"),
        height: s("Altura"),
        sill: s("Peitoril"),
    });
    f
}

fn wardrobe() -> Family {
    let mut f = family(
        "Guarda-roupa paramétrico",
        FamilyCategory::Furniture,
        "Armário modulado com divisória central EQ, rodapé e portas.",
    );
    f.parameters = vec![
        param("Largura", 1800.0, true),
        param("Profundidade", 600.0, true),
        param("Altura", 2400.0, true),
        param("Espessura chapa", 20.0, false),
        param("Rodapé", 80.0, false),
    ];
    f.types = vec![
        FamilyType {
            name: s("2 portas — MDF branco"),
            values: vec![(s("Espessura chapa"), 20.0), (s("Rodapé"), 80.0)],
        },
        FamilyType {
            name: s("Sob medida — Madeira"),
            values: vec![(s("Espessura chapa"), 25.0), (s("Rodapé"), 100.0)],
        },
    ];
    f.planes = vec![
        RefPlane {
            name: s("Esq"),
            axis: Axis::X,
            at: Some(s("0")),
        },
        RefPlane {
            name: s("Divisoria"),
            axis: Axis::X,
            at: None,
        },
        RefPlane {
            name: s("Dir"),
            axis: Axis::X,
            at: Some(s("Largura")),
        },
    ];
    f.constraints = vec![PlaneConstraint::Eq {
        planes: vec![s("Esq"), s("Divisoria"), s("Dir")],
    }];
    f.solids = vec![
        solid(
            "Corpo",
            "MDF",
            plan(
                rect("0", "0", "Largura", "Profundidade"),
                "Rodapé",
                "Altura",
            ),
        ),
        solid(
            "Rodapé",
            "MDF",
            plan(rect("0", "30", "Largura", "Profundidade"), "0", "Rodapé"),
        ),
        solid(
            "Puxador esq",
            "Metal",
            plan(
                rect("Divisoria - 60", "-18", "Divisoria - 30", "0"),
                "900",
                "1400",
            ),
        ),
        solid(
            "Puxador dir",
            "Metal",
            plan(
                rect("Divisoria + 30", "-18", "Divisoria + 60", "0"),
                "900",
                "1400",
            ),
        ),
    ];
    f.symbol = vec![
        line("0", "0", "Largura", "0", Detail::Coarse),
        line("Largura", "0", "Largura", "Profundidade", Detail::Coarse),
        line(
            "Largura",
            "Profundidade",
            "0",
            "Profundidade",
            Detail::Coarse,
        ),
        line("0", "Profundidade", "0", "0", Detail::Coarse),
        line("0", "0", "Largura", "Profundidade", Detail::Medium),
        line("Largura", "0", "0", "Profundidade", Detail::Medium),
        line("Divisoria", "0", "Divisoria", "Profundidade", Detail::Fine),
    ];
    f
}

fn l_sofa() -> Family {
    let mut f = family(
        "Sofá em L paramétrico",
        FamilyCategory::Furniture,
        "Sofá modular em L com chaise, braços e encosto configuráveis.",
    );
    f.parameters = vec![
        param("Largura", 2600.0, true),
        param("Profundidade", 950.0, true),
        param("Chaise", 1650.0, true),
        param("Largura chaise", 900.0, true),
        param("Altura assento", 430.0, false),
        param("Altura encosto", 820.0, false),
        param("Braço", 180.0, false),
    ];
    f.types = vec![
        FamilyType {
            name: s("3 lugares + chaise"),
            values: vec![(s("Altura assento"), 430.0), (s("Altura encosto"), 820.0)],
        },
        FamilyType {
            name: s("Living amplo"),
            values: vec![(s("Altura assento"), 420.0), (s("Altura encosto"), 860.0)],
        },
    ];
    f.solids = vec![
        solid(
            "Assento principal",
            "Tecido",
            plan(
                rect("0", "0", "Largura", "Profundidade"),
                "80",
                "[Altura assento]",
            ),
        ),
        solid(
            "Chaise",
            "Tecido",
            plan(
                rect(
                    "Largura - [Largura chaise]",
                    "Profundidade",
                    "Largura",
                    "Chaise",
                ),
                "80",
                "[Altura assento]",
            ),
        ),
        solid(
            "Encosto",
            "Tecido",
            plan(
                rect("0", "0", "Largura", "220"),
                "[Altura assento]",
                "[Altura encosto]",
            ),
        ),
        solid(
            "Braço esquerdo",
            "Tecido",
            plan(
                rect("0", "0", "Braço", "Profundidade"),
                "[Altura assento]",
                "[Altura assento] + 220",
            ),
        ),
        solid(
            "Braço direito",
            "Tecido",
            plan(
                rect("Largura - Braço", "0", "Largura", "Profundidade"),
                "[Altura assento]",
                "[Altura assento] + 220",
            ),
        ),
    ];
    f.symbol = vec![
        line("0", "0", "Largura", "0", Detail::Coarse),
        line("Largura", "0", "Largura", "Chaise", Detail::Coarse),
        line(
            "Largura",
            "Chaise",
            "Largura - [Largura chaise]",
            "Chaise",
            Detail::Coarse,
        ),
        line(
            "Largura - [Largura chaise]",
            "Chaise",
            "Largura - [Largura chaise]",
            "Profundidade",
            Detail::Coarse,
        ),
        line(
            "Largura - [Largura chaise]",
            "Profundidade",
            "0",
            "Profundidade",
            Detail::Coarse,
        ),
        line("0", "Profundidade", "0", "0", Detail::Coarse),
        line("Braço", "220", "Largura - Braço", "220", Detail::Medium),
        line("Braço", "220", "Braço", "Profundidade", Detail::Medium),
        line(
            "Largura - Braço",
            "220",
            "Largura - Braço",
            "Profundidade",
            Detail::Medium,
        ),
        line(
            "(Largura - [Largura chaise]) / 2",
            "220",
            "(Largura - [Largura chaise]) / 2",
            "Profundidade",
            Detail::Fine,
        ),
    ];
    f
}

fn concrete_column_footing() -> Family {
    let mut f = family(
        "Pilar com sapata isolada",
        FamilyCategory::Structural,
        "Pilar de concreto armado com sapata tronco-piramidal e conectores estruturais.",
    );
    f.parameters = vec![
        param("Largura pilar", 250.0, true),
        param("Profundidade pilar", 350.0, true),
        param("Altura pilar", 3000.0, true),
        param("Largura sapata", 1200.0, true),
        param("Profundidade sapata", 1300.0, true),
        param("Altura base sapata", 250.0, false),
        param("Altura cone sapata", 300.0, false),
        driven(
            "Volume concreto",
            "([Largura sapata] * [Profundidade sapata] * [Altura base sapata] + [Largura pilar] * [Profundidade pilar] * [Altura pilar]) / 1000000000",
        ),
    ];
    f.types = vec![
        FamilyType {
            name: s("C25 — 25×35 / Sapata 120×130"),
            values: vec![
                (s("Altura base sapata"), 250.0),
                (s("Altura cone sapata"), 300.0),
            ],
        },
        FamilyType {
            name: s("C30 — 30×40 / Sapata 140×150"),
            values: vec![
                (s("Altura base sapata"), 300.0),
                (s("Altura cone sapata"), 350.0),
            ],
        },
    ];
    f.planes = vec![
        RefPlane {
            name: s("Eixo X"),
            axis: Axis::X,
            at: Some(s("0")),
        },
        RefPlane {
            name: s("Eixo Y"),
            axis: Axis::Y,
            at: Some(s("0")),
        },
    ];
    f.solids = vec![
        solid(
            "Base sapata",
            "Concreto",
            plan(
                rect(
                    "-[Largura sapata] / 2",
                    "-[Profundidade sapata] / 2",
                    "[Largura sapata] / 2",
                    "[Profundidade sapata] / 2",
                ),
                "-([Altura base sapata] + [Altura cone sapata])",
                "-[Altura cone sapata]",
            ),
        ),
        solid(
            "Tronco sapata",
            "Concreto",
            SolidShape::Blend {
                bottom: rect(
                    "-[Largura sapata] / 2",
                    "-[Profundidade sapata] / 2",
                    "[Largura sapata] / 2",
                    "[Profundidade sapata] / 2",
                ),
                top: rect(
                    "-[Largura pilar] / 2 - 25",
                    "-[Profundidade pilar] / 2 - 25",
                    "[Largura pilar] / 2 + 25",
                    "[Profundidade pilar] / 2 + 25",
                ),
                start: s("-[Altura cone sapata]"),
                end: s("0"),
            },
        ),
        solid(
            "Pilar",
            "Concreto",
            plan(
                rect(
                    "-[Largura pilar] / 2",
                    "-[Profundidade pilar] / 2",
                    "[Largura pilar] / 2",
                    "[Profundidade pilar] / 2",
                ),
                "0",
                "[Altura pilar]",
            ),
        ),
    ];
    f.symbol = vec![
        line(
            "-[Largura pilar] / 2",
            "-[Profundidade pilar] / 2",
            "[Largura pilar] / 2",
            "-[Profundidade pilar] / 2",
            Detail::Coarse,
        ),
        line(
            "[Largura pilar] / 2",
            "-[Profundidade pilar] / 2",
            "[Largura pilar] / 2",
            "[Profundidade pilar] / 2",
            Detail::Coarse,
        ),
        line(
            "[Largura pilar] / 2",
            "[Profundidade pilar] / 2",
            "-[Largura pilar] / 2",
            "[Profundidade pilar] / 2",
            Detail::Coarse,
        ),
        line(
            "-[Largura pilar] / 2",
            "[Profundidade pilar] / 2",
            "-[Largura pilar] / 2",
            "-[Profundidade pilar] / 2",
            Detail::Coarse,
        ),
        line(
            "-[Largura sapata] / 2",
            "-[Profundidade sapata] / 2",
            "[Largura sapata] / 2",
            "-[Profundidade sapata] / 2",
            Detail::Medium,
        ),
        line(
            "[Largura sapata] / 2",
            "-[Profundidade sapata] / 2",
            "[Largura sapata] / 2",
            "[Profundidade sapata] / 2",
            Detail::Medium,
        ),
        line(
            "[Largura sapata] / 2",
            "[Profundidade sapata] / 2",
            "-[Largura sapata] / 2",
            "[Profundidade sapata] / 2",
            Detail::Medium,
        ),
        line(
            "-[Largura sapata] / 2",
            "[Profundidade sapata] / 2",
            "-[Largura sapata] / 2",
            "-[Profundidade sapata] / 2",
            Detail::Medium,
        ),
        line(
            "-[Largura sapata] / 2",
            "-[Profundidade sapata] / 2",
            "-[Largura pilar] / 2",
            "-[Profundidade pilar] / 2",
            Detail::Fine,
        ),
        line(
            "[Largura sapata] / 2",
            "-[Profundidade sapata] / 2",
            "[Largura pilar] / 2",
            "-[Profundidade pilar] / 2",
            Detail::Fine,
        ),
        line(
            "[Largura sapata] / 2",
            "[Profundidade sapata] / 2",
            "[Largura pilar] / 2",
            "[Profundidade pilar] / 2",
            Detail::Fine,
        ),
        line(
            "-[Largura sapata] / 2",
            "[Profundidade sapata] / 2",
            "-[Largura pilar] / 2",
            "[Profundidade pilar] / 2",
            Detail::Fine,
        ),
    ];
    f.connectors = vec![
        Connector {
            classification: s("Nó estrutural base"),
            ..connector(
                "Base",
                ConnectorKind::Structural,
                ["0", "0", "0"],
                [0.0, 0.0, -1.0],
                None,
            )
        },
        Connector {
            classification: s("Nó estrutural topo"),
            ..connector(
                "Topo",
                ConnectorKind::Structural,
                ["0", "0", "[Altura pilar]"],
                [0.0, 0.0, 1.0],
                None,
            )
        },
    ];
    f
}

fn steel_i_column() -> Family {
    let mut f = family(
        "Pilar metálico perfil I",
        FamilyCategory::Structural,
        "Coluna de aço laminado perfil W/I com placa de base e conectores estruturais.",
    );
    f.parameters = vec![
        param("Altura perfil", 200.0, false),
        param("Largura mesa", 150.0, false),
        param("Espessura mesa", 12.0, false),
        param("Espessura alma", 8.0, false),
        param("Comprimento", 3000.0, true),
        param("Placa base", 280.0, false),
    ];
    f.types = vec![
        FamilyType {
            name: s("W 200×35.9"),
            values: vec![
                (s("Altura perfil"), 201.0),
                (s("Largura mesa"), 165.0),
                (s("Espessura mesa"), 10.2),
                (s("Espessura alma"), 6.2),
            ],
        },
        FamilyType {
            name: s("W 250×49.1"),
            values: vec![
                (s("Altura perfil"), 247.0),
                (s("Largura mesa"), 202.0),
                (s("Espessura mesa"), 11.0),
                (s("Espessura alma"), 7.4),
            ],
        },
    ];
    f.solids = vec![
        solid(
            "Placa de base",
            "Aço",
            plan(
                rect(
                    "-[Placa base] / 2",
                    "-[Placa base] / 2",
                    "[Placa base] / 2",
                    "[Placa base] / 2",
                ),
                "0",
                "16",
            ),
        ),
        solid(
            "Mesa inferior",
            "Aço",
            plan(
                rect(
                    "-[Largura mesa] / 2",
                    "-[Altura perfil] / 2",
                    "[Largura mesa] / 2",
                    "-[Altura perfil] / 2 + [Espessura mesa]",
                ),
                "16",
                "Comprimento",
            ),
        ),
        solid(
            "Mesa superior",
            "Aço",
            plan(
                rect(
                    "-[Largura mesa] / 2",
                    "[Altura perfil] / 2 - [Espessura mesa]",
                    "[Largura mesa] / 2",
                    "[Altura perfil] / 2",
                ),
                "16",
                "Comprimento",
            ),
        ),
        solid(
            "Alma",
            "Aço",
            plan(
                rect(
                    "-[Espessura alma] / 2",
                    "-[Altura perfil] / 2 + [Espessura mesa]",
                    "[Espessura alma] / 2",
                    "[Altura perfil] / 2 - [Espessura mesa]",
                ),
                "16",
                "Comprimento",
            ),
        ),
    ];
    f.symbol = vec![
        line(
            "-[Largura mesa] / 2",
            "-[Altura perfil] / 2",
            "[Largura mesa] / 2",
            "-[Altura perfil] / 2",
            Detail::Coarse,
        ),
        line(
            "-[Largura mesa] / 2",
            "[Altura perfil] / 2",
            "[Largura mesa] / 2",
            "[Altura perfil] / 2",
            Detail::Coarse,
        ),
        line(
            "0",
            "-[Altura perfil] / 2",
            "0",
            "[Altura perfil] / 2",
            Detail::Coarse,
        ),
        line(
            "-[Placa base] / 2",
            "-[Placa base] / 2",
            "[Placa base] / 2",
            "-[Placa base] / 2",
            Detail::Medium,
        ),
        line(
            "[Placa base] / 2",
            "-[Placa base] / 2",
            "[Placa base] / 2",
            "[Placa base] / 2",
            Detail::Medium,
        ),
        line(
            "[Placa base] / 2",
            "[Placa base] / 2",
            "-[Placa base] / 2",
            "[Placa base] / 2",
            Detail::Medium,
        ),
        line(
            "-[Placa base] / 2",
            "[Placa base] / 2",
            "-[Placa base] / 2",
            "-[Placa base] / 2",
            Detail::Medium,
        ),
        line(
            "-[Espessura alma] / 2",
            "-[Altura perfil] / 2",
            "-[Espessura alma] / 2",
            "[Altura perfil] / 2",
            Detail::Fine,
        ),
        line(
            "[Espessura alma] / 2",
            "-[Altura perfil] / 2",
            "[Espessura alma] / 2",
            "[Altura perfil] / 2",
            Detail::Fine,
        ),
    ];
    f.connectors = vec![
        Connector {
            classification: s("Pilar metálico base"),
            ..connector(
                "Base",
                ConnectorKind::Structural,
                ["0", "0", "0"],
                [0.0, 0.0, -1.0],
                None,
            )
        },
        Connector {
            classification: s("Pilar metálico topo"),
            ..connector(
                "Topo",
                ConnectorKind::Structural,
                ["0", "0", "Comprimento"],
                [0.0, 0.0, 1.0],
                None,
            )
        },
    ];
    f
}

fn split_hvac_unit() -> Family {
    let mut f = family(
        "Evaporadora Split Hi-Wall",
        FamilyCategory::Electrical,
        "Unidade interna de ar-condicionado Split com ponto elétrico 220V e dreno hidráulico.",
    );
    f.parameters = vec![
        param("Largura", 900.0, true),
        param("Altura", 300.0, false),
        param("Profundidade", 220.0, false),
        param("Altura de instalação", 2300.0, true),
        param("Potencia VA", 1400.0, false),
    ];
    f.types = vec![
        FamilyType {
            name: s("12.000 BTU/h — 220V"),
            values: vec![(s("Potencia VA"), 1400.0), (s("Altura"), 300.0)],
        },
        FamilyType {
            name: s("18.000 BTU/h — 220V"),
            values: vec![(s("Potencia VA"), 2100.0), (s("Altura"), 320.0)],
        },
    ];
    f.solids = vec![
        solid(
            "Gabinete",
            "PVC",
            plan(
                rect("0", "0", "Largura", "Profundidade"),
                "[Altura de instalação]",
                "[Altura de instalação] + Altura",
            ),
        ),
        solid(
            "Aleta",
            "Metal",
            plan(
                rect(
                    "40",
                    "Profundidade - 25",
                    "Largura - 40",
                    "Profundidade + 8",
                ),
                "[Altura de instalação] + 25",
                "[Altura de instalação] + 75",
            ),
        ),
    ];
    f.symbol = vec![
        line("0", "0", "Largura", "0", Detail::Coarse),
        line("Largura", "0", "Largura", "Profundidade", Detail::Coarse),
        line(
            "Largura",
            "Profundidade",
            "0",
            "Profundidade",
            Detail::Coarse,
        ),
        line("0", "Profundidade", "0", "0", Detail::Coarse),
        line(
            "40",
            "Profundidade",
            "Largura - 40",
            "Profundidade + 80",
            Detail::Medium,
        ),
        line(
            "Largura - 40",
            "Profundidade",
            "40",
            "Profundidade + 80",
            Detail::Medium,
        ),
        line(
            "40",
            "Profundidade - 30",
            "Largura - 40",
            "Profundidade - 30",
            Detail::Fine,
        ),
    ];
    f.connectors = vec![
        Connector {
            system: Some(PowerSystem::PowerBalanced),
            poles: 2,
            voltage: Some(CoordExpr::from_num(220.0)),
            load_va: Some(LoadSpec::One(CoordExpr::from_formula("[Potencia VA]"))),
            power_factor: Some(CoordExpr::from_num(0.92)),
            classification: s("Climatização HVAC"),
            ..connector(
                "Alimentação",
                ConnectorKind::Power,
                ["Largura - 80", "0", "[Altura de instalação] + 60"],
                [0.0, -1.0, 0.0],
                None,
            )
        },
        Connector {
            domain: Some(PipeDomain::Waste),
            flow: ConnectorFlow::Out,
            classification: s("Dreno de condensado"),
            ..connector(
                "Dreno",
                ConnectorKind::Pipe,
                ["80", "0", "[Altura de instalação] + 20"],
                [0.0, -1.0, 0.0],
                Some("25"),
            )
        },
    ];
    f
}

fn water_tank() -> Family {
    let mut f = family(
        "Caixa d'água polietileno",
        FamilyCategory::Plumbing,
        "Reservatório superior cilíndrico com conexões de entrada (alimentação) e saída (barrilete).",
    );
    f.parameters = vec![
        param("Diâmetro base", 1180.0, true),
        param("Diâmetro topo", 1480.0, true),
        param("Altura", 950.0, true),
        param("DN entrada", 25.0, false),
        param("DN saída", 50.0, false),
        driven(
            "Capacidade L",
            "3.14159 * (([Diâmetro base] + [Diâmetro topo]) / 4) * (([Diâmetro base] + [Diâmetro topo]) / 4) * Altura / 1000000",
        ),
    ];
    f.types = vec![
        FamilyType {
            name: s("1.000 L"),
            values: vec![(s("DN entrada"), 25.0), (s("DN saída"), 50.0)],
        },
        FamilyType {
            name: s("2.000 L"),
            values: vec![(s("DN entrada"), 32.0), (s("DN saída"), 50.0)],
        },
    ];
    f.solids = vec![
        solid(
            "Corpo",
            "Polietileno",
            SolidShape::Revolve {
                profile: vec![
                    [s("0"), s("0")],
                    [s("[Diâmetro base] / 2"), s("0")],
                    [s("[Diâmetro topo] / 2"), s("Altura")],
                    [s("0"), s("Altura")],
                ],
                centre: [s("0"), s("0")],
                angle: s("360"),
            },
        ),
        solid(
            "Tampa",
            "Polietileno",
            SolidShape::Revolve {
                profile: vec![
                    [s("0"), s("Altura")],
                    [s("[Diâmetro topo] / 2 + 25"), s("Altura")],
                    [s("[Diâmetro topo] / 2"), s("Altura + 70")],
                    [s("0"), s("Altura + 90")],
                ],
                centre: [s("0"), s("0")],
                angle: s("360"),
            },
        ),
    ];
    f.symbol = vec![
        line(
            "-[Diâmetro topo] / 2",
            "0",
            "[Diâmetro topo] / 2",
            "0",
            Detail::Coarse,
        ),
        line(
            "0",
            "-[Diâmetro topo] / 2",
            "0",
            "[Diâmetro topo] / 2",
            Detail::Coarse,
        ),
        line(
            "-[Diâmetro base] / 2",
            "-[Diâmetro base] / 2",
            "[Diâmetro base] / 2",
            "-[Diâmetro base] / 2",
            Detail::Medium,
        ),
        line(
            "[Diâmetro base] / 2",
            "-[Diâmetro base] / 2",
            "[Diâmetro base] / 2",
            "[Diâmetro base] / 2",
            Detail::Medium,
        ),
        line(
            "[Diâmetro base] / 2",
            "[Diâmetro base] / 2",
            "-[Diâmetro base] / 2",
            "[Diâmetro base] / 2",
            Detail::Medium,
        ),
        line(
            "-[Diâmetro base] / 2",
            "[Diâmetro base] / 2",
            "-[Diâmetro base] / 2",
            "-[Diâmetro base] / 2",
            Detail::Medium,
        ),
        line(
            "-[Diâmetro topo] / 2",
            "-[Diâmetro topo] / 2",
            "[Diâmetro topo] / 2",
            "[Diâmetro topo] / 2",
            Detail::Fine,
        ),
        line(
            "[Diâmetro topo] / 2",
            "-[Diâmetro topo] / 2",
            "-[Diâmetro topo] / 2",
            "[Diâmetro topo] / 2",
            Detail::Fine,
        ),
    ];
    f.connectors = vec![
        Connector {
            domain: Some(PipeDomain::Cold),
            flow: ConnectorFlow::In,
            classification: s("Alimentação reservatório"),
            ..connector(
                "Entrada",
                ConnectorKind::Pipe,
                ["-[Diâmetro topo] / 2", "0", "Altura - 100"],
                [-1.0, 0.0, 0.0],
                Some("[DN entrada]"),
            )
        },
        Connector {
            domain: Some(PipeDomain::Cold),
            flow: ConnectorFlow::Out,
            classification: s("Barrilete água fria"),
            ..connector(
                "Saída",
                ConnectorKind::Pipe,
                ["[Diâmetro base] / 2", "0", "100"],
                [1.0, 0.0, 0.0],
                Some("[DN saída]"),
            )
        },
    ];
    f
}

/// The built-in families.
pub fn families() -> Vec<Family> {
    vec![
        sliding_window(),
        curtain_mullion_window(),
        hinged_door(),
        double_door(),
        table(),
        wardrobe(),
        l_sofa(),
        concrete_column_footing(),
        steel_i_column(),
        toilet(),
        washbasin(),
        water_tank(),
        light(),
        panel(),
        split_hvac_unit(),
        valve(),
        air_terminal(),
        data_outlet(),
    ]
}

/// A built-in family by name.
pub fn family_named(name: &str) -> Option<Family> {
    families()
        .into_iter()
        .find(|f| f.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_family_evaluates() {
        for family in families() {
            let ev = family
                .evaluate("", &[], Detail::Fine, &family_named)
                .unwrap_or_else(|e| panic!("{}: {e}", family.name));
            assert!(ev.triangles().count() > 0, "{}", family.name);
            assert!(!ev.symbol.is_empty(), "{}", family.name);
        }
    }

    #[test]
    fn a_wider_window_widens_leaves_glass_and_hole() {
        let window = sliding_window();
        let narrow = window
            .evaluate("", &[], Detail::Fine, &family_named)
            .unwrap();
        let wide = window
            .evaluate("", &[(s("Largura"), 1600.0)], Detail::Fine, &family_named)
            .unwrap();
        assert_eq!(narrow.cut, Some((1200.0, 1000.0, 1100.0)));
        assert_eq!(wide.cut, Some((1600.0, 1000.0, 1100.0)));
        let leaf = |e: &super::super::Evaluated| e.values["Largura da folha"];
        assert!((leaf(&wide) - leaf(&narrow) - 200.0).abs() < 1e-9);
        assert!(wide.values["Area de vidro"] > narrow.values["Area de vidro"]);
        let span = |e: &super::super::Evaluated| {
            e.symbol
                .iter()
                .flat_map(|(a, b)| [a[0], b[0]])
                .fold(f64::MIN, f64::max)
        };
        assert_eq!(span(&wide), 1600.0);
        // The leaves are frames: the void took their middle out.
        let volume = |e: &super::super::Evaluated, name: &str| {
            let tris: Vec<_> = e
                .solids
                .iter()
                .filter(|s| s.0 == name)
                .flat_map(|s| s.2.clone())
                .collect();
            super::super::csg::volume(&tris)
        };
        let full = leaf(&narrow) * (1000.0 - 100.0) * 25.0;
        assert!(volume(&narrow, "Folha 1") < full * 0.5);
        // Type parameters cannot be overridden per instance.
        assert!(
            window
                .evaluate("", &[(s("Caixilho"), 10.0)], Detail::Fine, &family_named)
                .is_err()
        );
    }

    #[test]
    fn the_table_grows_a_pair_of_legs() {
        let t = table();
        let short = t.evaluate("", &[], Detail::Fine, &family_named).unwrap();
        let long = t
            .evaluate("", &[(s("Largura"), 2200.0)], Detail::Fine, &family_named)
            .unwrap();
        let legs = |e: &super::super::Evaluated| {
            e.solids.iter().filter(|s| s.0.starts_with("Perna")).count()
        };
        assert_eq!(legs(&short), 4);
        assert_eq!(legs(&long), 6);
    }

    #[test]
    fn expanded_catalog_covers_all_disciplines_and_lods() {
        let all = families();
        assert!(all.len() >= 18);
        assert!(all.iter().any(|f| f.category == FamilyCategory::Structural));
        assert!(all.iter().any(|f| f.category == FamilyCategory::Door));
        assert!(all.iter().any(|f| f.category == FamilyCategory::Window));
        assert!(all.iter().any(|f| f.category == FamilyCategory::Furniture));
        assert!(all.iter().any(|f| f.category == FamilyCategory::Plumbing));
        assert!(all.iter().any(|f| f.category == FamilyCategory::Electrical));

        for fam in &all {
            let c = fam
                .evaluate("", &[], Detail::Coarse, &family_named)
                .unwrap_or_else(|e| panic!("{} (Coarse): {e}", fam.name));
            let m = fam
                .evaluate("", &[], Detail::Medium, &family_named)
                .unwrap_or_else(|e| panic!("{} (Medium): {e}", fam.name));
            let f = fam
                .evaluate("", &[], Detail::Fine, &family_named)
                .unwrap_or_else(|e| panic!("{} (Fine): {e}", fam.name));
            assert!(c.symbol.len() <= m.symbol.len(), "{}", fam.name);
            assert!(m.symbol.len() <= f.symbol.len(), "{}", fam.name);
        }

        // Verify EQ reference plane constraint on double door
        let dd = double_door();
        let ev_dd = dd
            .evaluate("", &[(s("Largura"), 2000.0)], Detail::Fine, &family_named)
            .unwrap();
        assert!((ev_dd.values["Centro"] - 1000.0).abs() < 1e-6);

        // Verify Lock reference plane constraint on maxim-ar transom window
        let win = curtain_mullion_window();
        let ev_win = win
            .evaluate(
                "",
                &[(s("Altura"), 1500.0), (s("Bandeira"), 400.0)],
                Detail::Fine,
                &family_named,
            )
            .unwrap();
        assert!((ev_win.values["Travessa"] - 1100.0).abs() < 1e-6);
    }
}
