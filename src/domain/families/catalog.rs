//! Built-in families (T-27), written for Trazo and released CC0: a sliding
//! window, a hinged door, a table, a toilet, a washbasin, a light fitting,
//! a distribution board, a gate valve, an SPDA air terminal and a data
//! outlet. Every one is an ordinary `.trazof` family, so it can be copied,
//! edited and saved like the person's own.

use super::{
    Connector, ConnectorFlow, ConnectorKind, CoordExpr, Detail, Family, FamilyCategory,
    FamilyParameter, FamilyType, HostCut, LoadSpec, PipeDomain, PowerSystem, SketchPlane, Solid,
    SolidShape, SymbolLine,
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

/// The built-in families.
pub fn families() -> Vec<Family> {
    vec![
        sliding_window(),
        hinged_door(),
        table(),
        toilet(),
        washbasin(),
        light(),
        panel(),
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
}
