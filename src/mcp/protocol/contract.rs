//! The targeted editing contract, defined once (plan P2): every argument
//! of the context, the target, the operations and the element query, with
//! its type, unit, range, accepted values and how to clear it, and the
//! fields of the answers. `tools/list` builds its schemas from here and the
//! tools validate their arguments against the same definitions, so what is
//! advertised is what is accepted.

use serde_json::{Map, Value, json};

/// What an argument holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A number in `unit`, from `min` to `max` (text such as "1,20" is read
    /// too).
    Number {
        unit: &'static str,
        min: f64,
        max: f64,
    },
    /// A whole number from 0 up: an id or a revision.
    Count,
    /// Text of at most `max` characters.
    Text { max: usize },
    /// `true` or `false`.
    Flag,
    /// One of these names (case and accents do not matter).
    Choice(&'static [&'static str]),
    /// A list of objects with these fields.
    List(&'static [Field]),
    /// An object with these fields.
    Object(&'static [Field]),
    /// Any JSON value the description explains.
    Any,
}

/// One argument.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub name: &'static str,
    pub kind: Kind,
    pub description: &'static str,
    pub required: bool,
}

const fn field(name: &'static str, kind: Kind, description: &'static str) -> Field {
    Field {
        name,
        kind,
        description,
        required: false,
    }
}

const fn needed(name: &'static str, kind: Kind, description: &'static str) -> Field {
    Field {
        name,
        kind,
        description,
        required: true,
    }
}

const fn metres(min: f64, max: f64) -> Kind {
    Kind::Number {
        unit: "m",
        min,
        max,
    }
}

const fn text(max: usize) -> Kind {
    Kind::Text { max }
}

/// The door typologies by the names `DoorType::key` gives them.
pub const DOOR_TYPES: [&str; 14] = [
    "giro",
    "dupla",
    "desigual",
    "oposta",
    "correr",
    "correr_dupla",
    "bypass",
    "correr_embutida",
    "balcao_vidro",
    "pivotante",
    "sanfonada",
    "camarao_dupla",
    "garagem",
    "giratoria",
];

/// The window typologies by the names `WindowType::key` gives them.
pub const WINDOW_TYPES: [&str; 9] = [
    "correr",
    "basculante",
    "maxim_ar",
    "abrir",
    "oscilo_batente",
    "fixa",
    "bay_window",
    "jardim",
    "window_wall",
];

pub const SIDES: [&str; 4] = ["esquerda", "direita", "superior", "inferior"];
pub const WALL_ENDS: [&str; 2] = ["inicio_parede", "fim_parede"];

/// The context an edit is bound to. The `contexto` a query returns can be
/// passed back as it is.
pub const CONTEXT: [Field; 7] = [
    needed("projeto_id", Kind::Count, "Id do projeto ativo."),
    field(
        "projeto_guid",
        text(64),
        "Opcional: GUID do projeto, conferido também.",
    ),
    field(
        "pavimento_id",
        Kind::Count,
        "Id do pavimento ativo (obrigatório quando o projeto tem pavimentos).",
    ),
    field(
        "revisao_esperada",
        Kind::Count,
        "A revisão em que a edição se baseia (obrigatória, ou 'revisao').",
    ),
    field(
        "revisao",
        Kind::Count,
        "A revisão do contexto devolvido; vale como revisao_esperada.",
    ),
    field("pavimento", text(200), "Informativo: nome do pavimento."),
    field("aba_ativa", Kind::Count, "Informativo: aba ativa."),
];

pub const TARGET_KINDS: [&str; 7] = [
    "janela",
    "porta",
    "porta_vai_e_vem",
    "vao_livre",
    "portao",
    "abertura",
    "comodo",
];

/// The element an edit acts on.
pub const TARGET: [Field; 4] = [
    needed("tipo", Kind::Choice(&TARGET_KINDS), "Tipo do elemento."),
    field(
        "guid",
        text(64),
        "GUID (UUID ou IFC GlobalId) do elemento, de consultar_elementos.",
    ),
    field(
        "id",
        Kind::Count,
        "Id local, para compatibilidade; prefira o GUID.",
    ),
    field(
        "comodo",
        text(200),
        "Nome de um cômodo adjacente; ambíguo devolve os candidatos.",
    ),
];

/// A measurement `redimensionar_comodo` must keep.
pub const PRESERVE: [Field; 4] = [
    needed("comodo", text(200), "Nome do cômodo."),
    field(
        "minimo_m",
        metres(0.0, 1000.0),
        "Dimensão mínima no eixo que muda.",
    ),
    field(
        "area_minima_m2",
        Kind::Number {
            unit: "m²",
            min: 0.0,
            max: 100_000.0,
        },
        "Área mínima.",
    ),
    field(
        "medida",
        Kind::Choice(&["interna", "eixo"]),
        "interna (padrão, entre faces) ou eixo.",
    ),
];

/// A typed operation of `preparar_edicao` and `aplicar_edicao`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Operation {
    pub name: &'static str,
    /// The element types it acts on.
    pub applies_to: &'static [&'static str],
    pub description: &'static str,
    pub fields: &'static [Field],
}

const OPENINGS: [&str; 5] = ["janela", "porta", "porta_vai_e_vem", "vao_livre", "portao"];

pub const OPERATIONS: [Operation; 4] = [
    Operation {
        name: "ajustar_abertura",
        applies_to: &OPENINGS,
        description: "Propriedades da abertura, todas absolutas (repetir dá o mesmo estado).",
        fields: &[
            field("peitoril_m", metres(0.0, 2.5), "Peitoril da janela."),
            field("altura_m", metres(0.3, 3.5), "Altura da abertura."),
            field(
                "largura_m",
                metres(0.01, 100.0),
                "Largura da abertura, dentro da faixa do tipo.",
            ),
            field(
                "ancora_largura",
                Kind::Choice(&[
                    "centro",
                    "batente_inicio",
                    "batente_fim",
                    "esquerda",
                    "direita",
                    "superior",
                    "inferior",
                ]),
                "O que fica fixo ao mudar a largura (padrão centro); acompanha largura_m.",
            ),
            field(
                "tipo_porta",
                Kind::Choice(&DOOR_TYPES),
                "Tipologia de porta ou portão.",
            ),
            field(
                "tipo_janela",
                Kind::Choice(&WINDOW_TYPES),
                "Tipologia de janela.",
            ),
            field(
                "grafica_aberta",
                Kind::Flag,
                "Janela: folha aberta em planta.",
            ),
            field(
                "abre_para",
                text(200),
                "Porta: o cômodo para onde a folha abre, ou exterior.",
            ),
            field(
                "dobradica",
                Kind::Choice(&[
                    "inicio_parede",
                    "fim_parede",
                    "esquerda",
                    "direita",
                    "superior",
                    "inferior",
                ]),
                "Porta: o batente da dobradiça.",
            ),
        ],
    },
    Operation {
        name: "posicionar_abertura",
        applies_to: &OPENINGS,
        description: "Põe o batente_proximo ou o centro a distancia_m de uma referencia; se não couber, o erro traz a distância viável, a faixa válida e o que interfere.",
        fields: &[
            needed(
                "referencia",
                Kind::Choice(&["inicio_parede", "fim_parede", "posicao_atual", "abertura"]),
                "De onde se mede.",
            ),
            needed("distancia_m", metres(0.0, 1000.0), "A distância."),
            field(
                "ponto",
                Kind::Choice(&["batente_proximo", "centro"]),
                "O que fica à distância (padrão batente_proximo).",
            ),
            field(
                "medida",
                Kind::Choice(&["eixo", "face_interna"]),
                "Nas pontas da parede: pelo eixo, como a boneca do inspetor (padrão), ou a partir da face da parede que chega ali.",
            ),
            field(
                "sentido",
                Kind::Choice(&WALL_ENDS),
                "Com posicao_atual ou abertura: para que ponta da parede.",
            ),
            field(
                "em_direcao_a",
                text(200),
                "Com posicao_atual: o cômodo para onde mover.",
            ),
            field(
                "referencia_guid",
                text(64),
                "Com referencia abertura: o GUID da outra abertura da mesma parede.",
            ),
            field(
                "referencia_id",
                Kind::Count,
                "Id local da abertura de referência.",
            ),
            field(
                "parede_guid",
                text(64),
                "Parede de destino: a abertura muda de parede mantendo sua identidade.",
            ),
            field("parede_id", Kind::Count, "Id local da parede de destino."),
            field(
                "largura_m",
                metres(0.01, 100.0),
                "Nova largura, validada junto com a posição final.",
            ),
            field(
                "ajuste_permitido",
                Kind::Flag,
                "Aceita a posição viável mais próxima quando a pedida não cabe.",
            ),
        ],
    },
    Operation {
        name: "ajustar_acabamentos",
        applies_to: &["comodo"],
        description: "Acabamentos do cômodo; texto vazio limpa o acabamento.",
        fields: &[
            field("acabamento_piso", text(200), "Acabamento do piso."),
            field("acabamento_parede", text(200), "Acabamento das paredes."),
            field("acabamento_teto", text(200), "Acabamento do teto."),
            field("rodape", text(200), "Rodapé."),
            field(
                "rodape_cm",
                Kind::Number {
                    unit: "cm",
                    min: 0.0,
                    max: 50.0,
                },
                "Altura do rodapé.",
            ),
            field(
                "impermeabilizacao",
                Kind::Flag,
                "Impermeabilização do cômodo.",
            ),
            field("notas_acabamento", text(4000), "Notas de acabamento."),
        ],
    },
    Operation {
        name: "redimensionar_comodo",
        applies_to: &["comodo"],
        description: "Move um lado de um cômodo retangular; sem lado, devolve as alternativas viáveis.",
        fields: &[
            field("lado", Kind::Choice(&SIDES), "O lado que se move."),
            field("lado_fixo", Kind::Choice(&SIDES), "O lado que fica."),
            field(
                "vizinho",
                text(200),
                "O cômodo do outro lado do lado a mover (\"do lado do corredor\").",
            ),
            field("parede_guid", text(64), "Uma parede do lado a mover."),
            field("parede_id", Kind::Count, "Id local dessa parede."),
            field(
                "variacao_m",
                metres(-50.0, 50.0),
                "Quanto o lado se move (positivo cresce, nunca zero).",
            ),
            field(
                "dimensao_m",
                metres(0.5, 500.0),
                "A dimensão final no eixo do lado, com medida.",
            ),
            field(
                "medida",
                Kind::Choice(&["interna", "eixo"]),
                "Para dimensao_m: interna (entre faces) ou eixo.",
            ),
            field(
                "eixo",
                Kind::Choice(&["largura", "profundidade"]),
                "Sem lado: largura (X) ou profundidade (Y).",
            ),
            field(
                "preservar",
                Kind::List(&PRESERVE),
                "Medidas a manter; a edição é recusada sem alterar nada se uma não se mantiver.",
            ),
        ],
    },
];

/// The filters of `consultar_elementos`.
pub const QUERY: [Field; 15] = [
    field(
        "projeto_id",
        Kind::Count,
        "Proteção opcional: id do projeto ativo.",
    ),
    field(
        "pavimento_id",
        Kind::Count,
        "Só este pavimento; sem ele, todos (o ativo primeiro).",
    ),
    field(
        "tipo",
        Kind::Choice(&[
            "comodo",
            "parede",
            "abertura",
            "porta",
            "janela",
            "porta_vai_e_vem",
            "vao_livre",
            "portao",
            "objeto",
            "todos",
        ]),
        "Tipo de elemento (singular ou plural).",
    ),
    field("guid", text(64), "GUID (UUID ou IFC GlobalId) do elemento."),
    field("id", Kind::Count, "Id local do elemento."),
    field(
        "nome",
        text(200),
        "Parte do nome do elemento, do código da esquadria (J1, P2) ou de um cômodo adjacente; sem diferença de maiúsculas ou acentos.",
    ),
    field(
        "comodos",
        Kind::Any,
        "Lista de cômodos aos quais o elemento deve ser adjacente, todos eles, como [\"Sala\", \"Corredor\"].",
    ),
    field(
        "selecao",
        Kind::Flag,
        "Só o que está selecionado na tela; 'selecao.origem' diz se foi a pessoa (usuario) ou você (ia).",
    ),
    field(
        "limite",
        Kind::Count,
        "Máximo de resultados, de 1 a 500 (padrão 50).",
    ),
    field(
        "ponto",
        Kind::Object(&[
            needed("x", metres(-1.0e7, 1.0e7), "X."),
            needed("y", metres(-1.0e7, 1.0e7), "Y (para cima)."),
        ]),
        "Consulta por ponto (metros, Y para cima): o que está até raio_m dele, do mais perto ao mais longe.",
    ),
    field(
        "ponto_px",
        Kind::Object(&[
            needed("px", metres(-1.0e7, 1.0e7), "Coluna do pixel."),
            needed("py", metres(-1.0e7, 1.0e7), "Linha do pixel."),
        ]),
        "Consulta por um pixel de imagem_da_planta, com a 'transformacao' que ela devolveu.",
    ),
    field(
        "transformacao",
        Kind::Any,
        "A 'transformacao' de imagem_da_planta (px_por_m e origem), para ponto_px.",
    ),
    field(
        "raio_m",
        metres(0.0, 50.0),
        "Raio da consulta por ponto (padrão 0,5).",
    ),
    field(
        "marcacao",
        Kind::Any,
        "Os elementos a que marcações apontam: o id de uma marcação, uma cor (\"azul\", #RRGGBB) ou {id, cor}.",
    ),
    field(
        "compacto",
        Kind::Flag,
        "Resultados só com tipo, GUID, id, nome, pavimento e motivos.",
    ),
];

/// What `obter_planta` always returns, whatever `secoes` asks: the context
/// an edit is bound to.
pub const PLAN_CONTEXT: [&str; 7] = [
    "projeto_id",
    "pavimento_id",
    "projeto_guid",
    "revisao",
    "aba_ativa",
    "projeto",
    "pavimento_ativo",
];

/// The other parts of `obter_planta`, which `secoes` picks from.
pub const PLAN_SECTIONS: [&str; 31] = [
    "projeto_ifc_global_id",
    "espessura_parede_m",
    "alvenaria",
    "disciplina",
    "abas_vinculadas",
    "pavimentos",
    "revisoes_pendentes",
    "ultima_sincronizacao",
    "objetos",
    "marcacoes",
    "marcacao_selecionada",
    "recursos",
    "desenhos",
    "estrutura_resumo",
    "documentacao",
    "selecao",
    "selecao_por",
    "grupos",
    "restricoes",
    "terreno",
    "comodos",
    "paredes",
    "aberturas",
    "quadro_esquadrias",
    "areas",
    "area_util_m2",
    "area_construida_m2",
    "area_projecao_m2",
    "area_terreno_m2",
    "area_descoberta_m2",
    "taxa_ocupacao_percentual",
];

/// The operation named `name`.
pub fn operation(name: &str) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|operation| operation.name == name)
}

/// The field `name` of `fields`.
pub fn find(fields: &'static [Field], name: &str) -> Option<&'static Field> {
    fields.iter().find(|field| field.name == name)
}

/// The names `fields` accepts.
pub fn names(fields: &[Field]) -> Vec<&'static str> {
    fields.iter().map(|field| field.name).collect()
}

fn decimal(value: f64) -> String {
    let text = if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    };
    text.replace('.', ",")
}

/// The JSON Schema of one argument.
pub fn schema(field: &Field) -> Value {
    match field.kind {
        Kind::Number { unit, min, max } => json!({
            "type": "number",
            "minimum": min,
            "maximum": max,
            "description": format!("{} Em {unit}, de {} a {}.", field.description, decimal(min), decimal(max)),
        }),
        Kind::Count => json!({ "type": "integer", "minimum": 0, "description": field.description }),
        Kind::Text { max } => {
            json!({ "type": "string", "maxLength": max, "description": field.description })
        }
        Kind::Flag => json!({ "type": "boolean", "description": field.description }),
        Kind::Choice(values) => {
            json!({ "type": "string", "enum": values, "description": field.description })
        }
        Kind::List(fields) => json!({
            "type": "array",
            "items": object_schema(fields, ""),
            "description": field.description,
        }),
        Kind::Object(fields) => object_schema(fields, field.description),
        Kind::Any => json!({ "description": field.description }),
    }
}

/// The JSON Schema of an object with `fields`.
pub fn object_schema(fields: &[Field], description: &str) -> Value {
    let properties: Map<String, Value> = fields
        .iter()
        .map(|field| (field.name.to_owned(), schema(field)))
        .collect();
    let required: Vec<&str> = fields
        .iter()
        .filter(|field| field.required)
        .map(|field| field.name)
        .collect();
    let mut value = json!({ "type": "object", "properties": properties, "required": required });
    if !description.is_empty() {
        value["description"] = json!(description);
    }
    value
}

/// The schema of `operacao`: every operation's fields, each saying which
/// operations take it; a field two operations share with different values
/// accepts the values of both.
pub fn operation_schema() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "tipo".to_owned(),
        json!({
            "type": "string",
            "enum": OPERATIONS.iter().map(|operation| operation.name).collect::<Vec<_>>(),
            "description": "A operação.",
        }),
    );
    for operation in &OPERATIONS {
        for field in operation.fields {
            let mut described = schema(field);
            let text = format!(
                "{}: {}",
                operation.name,
                described["description"].as_str().unwrap_or_default()
            );
            match properties.get_mut(field.name) {
                None => {
                    described["description"] = json!(text);
                    properties.insert(field.name.to_owned(), described);
                }
                Some(existing) => {
                    let joined = format!(
                        "{} {}",
                        existing["description"].as_str().unwrap_or_default(),
                        text
                    );
                    existing["description"] = json!(joined);
                    if let (Some(known), Some(more)) = (
                        existing["enum"].as_array().cloned(),
                        described["enum"].as_array(),
                    ) {
                        let mut all = known;
                        for value in more {
                            if !all.contains(value) {
                                all.push(value.clone());
                            }
                        }
                        existing["enum"] = Value::Array(all);
                    }
                }
            }
        }
    }
    let summary: Vec<String> = OPERATIONS
        .iter()
        .map(|operation| {
            format!(
                "{} ({}): {}",
                operation.name,
                operation.applies_to.join(", "),
                operation.description
            )
        })
        .collect();
    json!({
        "type": "object",
        "description": format!(
            "A operação tipada; informe só o que deve mudar, campos desconhecidos são recusados com a lista dos aceitos. {}",
            summary.join(" ")
        ),
        "properties": properties,
        "required": ["tipo"],
    })
}

/// The fields of the answers, by tool: documented in `outputSchema` with
/// descriptions only, so every answer (errors included) conforms.
pub fn output_schema(tool: &str) -> Option<Value> {
    let context = (
        "contexto",
        "Projeto, GUID do projeto, pavimento e revisão atuais: passe-o de volta em preparar_edicao.",
    );
    let error = (
        "erro",
        "Nos erros: codigo, mensagem, campo (o argumento) e detalhes (unidade e faixa, valores aceitos, candidatos, mudanças desde a revisão).",
    );
    let fields: Vec<(&str, &str)> = match tool {
        "consultar_elementos" => vec![
            context,
            ("total", "Quantos elementos correspondem."),
            ("mostrados", "Quantos vieram em resultados (limite)."),
            ("ambiguo", "Mais de um resultado: a referência é ambígua."),
            (
                "resultados",
                "Cada elemento: tipo, guid, id, nome, pavimento, posicao, relacoes, propriedades, motivos e distancia_m.",
            ),
            (
                "selecao",
                "O que está selecionado e quem selecionou (origem).",
            ),
            ("pavimentos", "Os pavimentos do projeto."),
            ("estado", "Nos erros: recusado."),
            error,
        ],
        "preparar_edicao" | "aplicar_edicao" => vec![
            (
                "estado",
                "previa, aplicado, simulado, sem_efeito, conflito ou recusado.",
            ),
            ("aplicado", "Se o modelo mudou."),
            ("referencia", "A prévia a aplicar com aplicar_edicao."),
            ("operacao", "A operação como o Trazo a entendeu."),
            ("alvo", "tipo, guid, id e pavimento do elemento."),
            ("revisao_base", "A revisão em que a edição se baseou."),
            (
                "revisao_resultante",
                "A revisão depois de aplicar (null na prévia).",
            ),
            (
                "alteracoes",
                "Cada propriedade alterada: guid, id, tipo, propriedade, antes, depois, unidade, origem (solicitada ou efeito) e relacao.",
            ),
            (
                "ajustes",
                "Valores pedidos que o Trazo ajustou: solicitado e efetivo.",
            ),
            (
                "verificacoes",
                "Medidas conferidas no resultado: posição, dimensão, medidas preservadas.",
            ),
            (
                "resolucao",
                "Como o pedido foi lido: referência, sentido, lado.",
            ),
            ("comodos_afetados", "Cômodos cuja área mudou e por quê."),
            (
                "alterados_sem_detalhe",
                "Elementos alterados fora da cobertura por propriedade.",
            ),
            ("adicionados", "Elementos criados."),
            ("removidos", "Elementos removidos."),
            ("avisos", "Verificações de segurança que pioraram."),
            ("cobertura", "As propriedades comparadas uma a uma."),
            ("efetivo", "Em sem_efeito: os valores em vigor."),
            (
                "confere_com_previa",
                "Se a aplicação fez o que a prévia mostrou.",
            ),
            (
                "repetido",
                "A resposta guardada de uma chave_idempotencia já usada.",
            ),
            context,
            error,
        ],
        "executar_lote" => vec![
            (
                "estado",
                "aplicado, simulado, aplicado_com_falhas ou recusado.",
            ),
            (
                "resultados",
                "Cada ação: indice, nome, ferramenta, estado, mensagem e dados.",
            ),
            (
                "alteracoes",
                "A mudança líquida do lote, propriedade por propriedade.",
            ),
            ("adicionados", "Elementos criados pelo lote."),
            ("removidos", "Elementos removidos pelo lote."),
            ("revisao_base", "A revisão antes do lote."),
            ("revisao_resultante", "A revisão única do lote aplicado."),
            (
                "repetido",
                "A resposta guardada de uma chave_idempotencia já usada.",
            ),
            (
                "acao_que_falhou",
                "Nos erros: o índice e o nome da ação que falhou.",
            ),
            error,
        ],
        _ => return None,
    };
    let properties: Map<String, Value> = fields
        .into_iter()
        .map(|(name, description)| (name.to_owned(), json!({ "description": description })))
        .collect();
    Some(json!({ "type": "object", "properties": properties }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::openings::{DoorType, WindowType};

    #[test]
    fn the_typologies_are_the_domains() {
        assert_eq!(
            DOOR_TYPES.to_vec(),
            DoorType::ALL.map(DoorType::key).to_vec()
        );
        assert_eq!(
            WINDOW_TYPES.to_vec(),
            WindowType::ALL.map(WindowType::key).to_vec()
        );
    }

    #[test]
    fn shared_fields_take_the_values_of_every_operation() {
        let schema = operation_schema();
        let medida: Vec<&str> = schema["properties"]["medida"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for value in ["eixo", "face_interna", "interna"] {
            assert!(medida.contains(&value), "{value}");
        }
        let sill = &schema["properties"]["peitoril_m"];
        assert_eq!(sill["maximum"], 2.5);
        assert!(sill["description"].as_str().unwrap().contains("Em m"));
    }
}
