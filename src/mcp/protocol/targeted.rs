//! Targeted editing, from lookup to verification: find the element a
//! person refers to, preview a typed edit bound to the project, floor and
//! revision it was based on, apply it and read back what changed, property
//! by property. Coordinates follow MCP's Y-up convention.
use super::*;

fn choices(description: &str, values: &[&str]) -> Value {
    json!({ "type": "string", "enum": values, "description": description })
}

/// The context an edit is bound to.
fn context() -> Value {
    json!({
        "type": "object",
        "description": "O contexto em que a edição se baseia: passe o 'contexto' devolvido por consultar_elementos como está (a revisao vale como revisao_esperada), ou projeto_id, pavimento_id e revisao_esperada de obter_planta. Se a planta mudou, a edição volta com um conflito recuperável antes de alterar o modelo.",
        "properties": {
            "projeto_id": integer("Id do projeto ativo."),
            "projeto_guid": string("Opcional: GUID do projeto, conferido também."),
            "pavimento_id": integer("Id do pavimento ativo (obrigatório quando o projeto tem pavimentos)."),
            "revisao_esperada": integer("A revisão em que a edição se baseia."),
            "revisao": integer("A revisão do contexto devolvido; vale como revisao_esperada."),
            "pavimento": string("Informativo: nome do pavimento."),
            "aba_ativa": integer("Informativo: aba ativa."),
        },
        "required": ["projeto_id"],
    })
}

/// The element an edit acts on.
fn target() -> Value {
    json!({
        "type": "object",
        "description": "O elemento a editar: o tipo e o GUID de consultar_elementos (ou o id local, ou o nome de um cômodo adjacente quando só um elemento desse tipo o toca no pavimento ativo).",
        "properties": {
            "tipo": choices("Tipo do elemento.", &["janela", "porta", "porta_vai_e_vem", "vao_livre", "portao", "abertura", "comodo"]),
            "guid": string("GUID (UUID ou IFC GlobalId) do elemento."),
            "id": integer("Id local, para compatibilidade; prefira o GUID."),
            "comodo": string("Nome de um cômodo adjacente; ambíguo devolve os candidatos."),
        },
        "required": ["tipo"],
    })
}

/// A typed operation; its fields name the properties the receipt reports.
fn operation() -> Value {
    let base = json!({
        "type": "object",
        "description": "A operação tipada; informe só o que deve mudar, campos desconhecidos são recusados com a lista dos aceitos. ajustar_abertura (portas e janelas): peitoril_m, altura_m, largura_m (com ancora_largura: centro, batente_inicio, batente_fim ou esquerda/direita/superior/inferior para manter um batente fixo), tipo_porta, tipo_janela, grafica_aberta, abre_para (cômodo para onde a folha abre, ou exterior) e dobradica (inicio_parede, fim_parede ou esquerda/direita/superior/inferior), todos valores absolutos: repetir dá o mesmo estado. posicionar_abertura: põe o batente_proximo ou o centro (ponto) a distancia_m de uma referencia: inicio_parede ou fim_parede (medida eixo, como a boneca do inspetor, ou face_interna, a partir da face da parede que chega ali), posicao_atual (com sentido inicio_parede/fim_parede ou em_direcao_a um cômodo) ou abertura (referencia_guid, outra abertura da mesma parede); parede_guid leva a abertura para outra parede mantendo sua identidade; largura_m junto é validada com a posição final; ajuste_permitido aceita a posição viável mais próxima. Se não couber, o erro traz a distância viável, a faixa válida e o que interfere. ajustar_acabamentos (cômodos): acabamento_piso, acabamento_parede, acabamento_teto, rodape, rodape_cm, impermeabilizacao, notas_acabamento; texto vazio limpa. redimensionar_comodo (cômodo retangular): move um lado (lado esquerda/direita/superior/inferior, lado_fixo, vizinho = o cômodo do outro lado, ou parede_guid) por variacao_m (positivo cresce) ou até dimensao_m com medida interna (entre faces) ou eixo; preservar lista medidas a manter, como [{\"comodo\": \"Corredor\", \"minimo_m\": 0.9}]; sem lado, devolve as alternativas viáveis com dimensões e efeitos.",
        "properties": {
            "tipo": choices("A operação.", &["ajustar_abertura", "posicionar_abertura", "ajustar_acabamentos", "redimensionar_comodo"]),
            "peitoril_m": number("Peitoril da janela, de 0 a 2,50 m."),
            "altura_m": number("Altura da abertura, de 0,30 a 3,50 m."),
            "largura_m": number("Largura da abertura em metros, dentro da faixa do tipo."),
            "ancora_largura": choices("O que fica fixo ao mudar a largura.", &["centro", "batente_inicio", "batente_fim", "esquerda", "direita", "superior", "inferior"]),
            "tipo_porta": choices("Tipologia de porta ou portão.", &DoorType::ALL.map(DoorType::key)),
            "tipo_janela": choices("Tipologia de janela.", &WindowType::ALL.map(WindowType::key)),
            "grafica_aberta": boolean("Janela: folha aberta em planta."),
            "abre_para": string("Porta: o cômodo para onde a folha abre, ou exterior."),
            "dobradica": choices("Porta: o batente da dobradiça.", &["inicio_parede", "fim_parede", "esquerda", "direita", "superior", "inferior"]),
            "referencia": choices("posicionar_abertura: de onde se mede.", &["inicio_parede", "fim_parede", "posicao_atual", "abertura"]),
            "distancia_m": number("posicionar_abertura: a distância em metros (0 ou mais)."),
            "ponto": choices("posicionar_abertura: o que fica à distância (padrão batente_proximo).", &["batente_proximo", "centro"]),
            "medida": choices("posicionar_abertura: eixo ou face_interna; redimensionar_comodo: interna ou eixo.", &["eixo", "face_interna", "interna"]),
            "sentido": choices("posicionar_abertura: para que ponta da parede.", &["inicio_parede", "fim_parede"]),
            "em_direcao_a": string("posicionar_abertura com posicao_atual: o cômodo para onde mover."),
            "referencia_guid": string("posicionar_abertura com referencia abertura: o GUID dela."),
            "referencia_id": integer("Id local da abertura de referência."),
            "parede_guid": string("posicionar_abertura: parede de destino; redimensionar_comodo: a parede do lado a mover."),
            "parede_id": integer("Id local da parede (compatibilidade)."),
            "ajuste_permitido": boolean("posicionar_abertura: aceita a posição viável mais próxima."),
            "acabamento_piso": string("Acabamento do piso."),
            "acabamento_parede": string("Acabamento das paredes."),
            "acabamento_teto": string("Acabamento do teto."),
            "rodape": string("Rodapé."),
            "rodape_cm": number("Altura do rodapé, de 0 a 50 cm."),
            "impermeabilizacao": boolean("Impermeabilização do cômodo."),
            "notas_acabamento": string("Notas de acabamento."),
        },
        "required": ["tipo"],
    });
    let mut value = base;
    let room = json!({
        "lado": choices("redimensionar_comodo: o lado que se move.", &["esquerda", "direita", "superior", "inferior"]),
        "lado_fixo": choices("redimensionar_comodo: o lado que fica.", &["esquerda", "direita", "superior", "inferior"]),
        "vizinho": string("redimensionar_comodo: o cômodo do outro lado do lado a mover (\"do lado do corredor\")."),
        "variacao_m": number("redimensionar_comodo: quanto o lado se move, em metros (positivo cresce)."),
        "dimensao_m": number("redimensionar_comodo: a dimensão final, com medida interna ou eixo."),
        "eixo": choices("redimensionar_comodo sem lado: largura (X) ou profundidade (Y).", &["largura", "profundidade"]),
        "preservar": {
            "type": "array",
            "description": "redimensionar_comodo: medidas a manter; a edição é recusada sem alterar nada se uma não se mantiver.",
            "items": {
                "type": "object",
                "properties": {
                    "comodo": string("Nome do cômodo."),
                    "minimo_m": number("Dimensão mínima no eixo que muda, em metros."),
                    "area_minima_m2": number("Área mínima, em m²."),
                    "medida": choices("interna (padrão) ou eixo.", &["interna", "eixo"]),
                },
                "required": ["comodo"],
            },
        },
    });
    if let (Some(properties), Value::Object(extra)) = (value["properties"].as_object_mut(), room) {
        properties.extend(extra);
    }
    value
}

use crate::domain::openings::{DoorType, WindowType};

pub(super) fn catalogue() -> Vec<Tool> {
    vec![
        Tool {
            name: "consultar_elementos",
            title: "Consultar elementos",
            description: "Localiza o elemento a que a pessoa se refere (\"a janela da cozinha\", \"a porta entre a sala e o corredor\", \"esta porta\") em todos os pavimentos, sem alterar nada nem interromper o que ela faz na tela. Filtre por tipo, guid, id, nome (do elemento, código como J1 ou cômodo adjacente), comodos (todos devem ser adjacentes), selecao (o que está selecionado, com quem selecionou) e pavimento_id. Cada resultado traz tipo, GUID, id local, pavimento, posição, relações (parede, cômodos, aberturas, vizinhos), propriedades atuais e os motivos do casamento. Mais de um resultado é uma referência ambígua: escolha pelo pavimento, cômodos ou GUID. Também consulta por ponto (ponto em metros ou ponto_px de uma imagem) e pelos elementos que marcações apontam (marcacao: id ou cor, como \"a janela marcada em azul\"). Cômodos trazem as faces de cada lado (paredes, eixo, face interna, vizinhos) e larguras internas e de eixo; aberturas trazem os batentes medidos das pontas da parede e das faces, a faixa livre e, em portas, para onde abrem. Devolve também o contexto (projeto_id, projeto_guid, pavimento_id, revisao) para preparar_edicao.",
            properties: json!({
                "projeto_id": integer("Proteção opcional: id do projeto ativo."),
                "pavimento_id": integer("Só este pavimento; sem ele, todos (o ativo primeiro)."),
                "tipo": choices("Tipo de elemento (singular ou plural).", &["comodo", "parede", "abertura", "porta", "janela", "porta_vai_e_vem", "vao_livre", "portao", "objeto", "todos"]),
                "guid": string("GUID (UUID ou IFC GlobalId) do elemento."),
                "id": integer("Id local do elemento."),
                "nome": string("Parte do nome do elemento, do código da esquadria (J1, P2) ou de um cômodo adjacente; sem diferença de maiúsculas ou acentos."),
                "comodos": { "type": "array", "items": { "type": "string" }, "description": "Cômodos aos quais o elemento deve ser adjacente, todos eles, como [\"Sala\", \"Corredor\"] para a porta entre os dois." },
                "selecao": boolean("Só o que está selecionado na tela; 'selecao.origem' diz se foi a pessoa (usuario) ou você (ia)."),
                "limite": integer("Máximo de resultados, de 1 a 500 (padrão 50)."),
                "ponto": { "type": "object", "properties": { "x": { "type": "number" }, "y": { "type": "number" } }, "required": ["x", "y"], "description": "Consulta por ponto (metros, Y para cima): o que está até raio_m dele, do mais perto ao mais longe." },
                "ponto_px": { "type": "object", "properties": { "px": { "type": "number" }, "py": { "type": "number" } }, "required": ["px", "py"], "description": "Consulta por um pixel de imagem_da_planta, com a 'transformacao' que ela devolveu." },
                "transformacao": { "type": "object", "description": "A 'transformacao' de imagem_da_planta (px_por_m e origem), para ponto_px." },
                "raio_m": number("Raio da consulta por ponto, de 0 a 50 m (padrão 0,5)."),
                "marcacao": { "description": "Os elementos a que marcações apontam: o id de uma marcação, uma cor (\"azul\", #RRGGBB) ou {id, cor}." },
            }),
            required: &[],
            read_only: true,
            destructive: false,
        },
        Tool {
            name: "preparar_edicao",
            title: "Preparar edição",
            description: "Simula uma operação tipada num elemento identificado por tipo e GUID, sem alterar a planta, e devolve a prévia: o recibo com cada propriedade alterada (antes, depois, unidade), efeitos em elementos ligados com a relação que os causou, ajustes entre o valor pedido e o efetivo, a cobertura da comparação e uma 'referencia' ligada ao projeto, pavimento e revisão. Aplique com aplicar_edicao(referencia). Erros trazem 'erro.codigo', 'erro.campo' e 'erro.detalhes' (faixa e unidade, valores aceitos, candidatos, mudanças desde a revisão); 'estado' diz recusado, conflito ou sem_efeito (o valor pedido já vale).",
            properties: json!({
                "contexto": context(),
                "alvo": target(),
                "operacao": operation(),
            }),
            required: &["contexto", "alvo", "operacao"],
            read_only: true,
            destructive: false,
        },
        Tool {
            name: "aplicar_edicao",
            title: "Aplicar edição",
            description: "Aplica uma edição preparada (referencia) ou uma operação direta com contexto, alvo e operacao explícitos, como uma revisão e um passo de desfazer, com as restrições e dependências do editor. Antes de alterar o modelo confere projeto, pavimento, revisão e alvo; se algo mudou desde a prévia, devolve um conflito recuperável (estado 'conflito', com o contexto atual e como ver as mudanças) e nada é alterado. Uma edição preparada é simulada de novo e só segue se fizer exatamente o que a prévia mostrou. Devolve o recibo com as propriedades alteradas, a revisão resultante e 'confere_com_previa'.",
            properties: json!({
                "referencia": string("A 'referencia' devolvida por preparar_edicao."),
                "contexto": context(),
                "alvo": target(),
                "operacao": operation(),
            }),
            required: &[],
            read_only: false,
            destructive: false,
        },
    ]
}
