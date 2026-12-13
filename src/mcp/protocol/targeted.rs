//! Targeted editing, from lookup to verification: find the element a
//! person refers to, preview a typed edit bound to the project, floor and
//! revision it was based on, apply it and read back what changed, property
//! by property. The arguments come from the shared contract
//! ([`super::contract`]), which the tools validate against too.
use super::contract::{self, CONTEXT, QUERY, TARGET};
use super::*;

/// The context an edit is bound to.
fn context() -> Value {
    contract::object_schema(
        &CONTEXT,
        "O contexto em que a edição se baseia: passe o 'contexto' devolvido por consultar_elementos como está (a revisao vale como revisao_esperada), ou projeto_id, pavimento_id e revisao_esperada de obter_planta. Se a planta mudou, a edição volta com um conflito recuperável antes de alterar o modelo.",
    )
}

/// The element an edit acts on.
fn target() -> Value {
    contract::object_schema(
        &TARGET,
        "O elemento a editar: o tipo e o GUID de consultar_elementos (ou o id local, ou o nome de um cômodo adjacente quando só um elemento desse tipo o toca no pavimento ativo).",
    )
}

/// Arguments every targeted edit takes besides its own.
fn controls() -> Value {
    json!({
        "compacto": boolean("Resposta enxuta: sem campos nulos nem a cobertura da comparação."),
        "chave_idempotencia": string("Opcional, até 128 caracteres: repetir a chamada com a mesma chave devolve a resposta original em vez de aplicar de novo (para quando a resposta se perdeu)."),
    })
}

pub(super) fn catalogue() -> Vec<Tool> {
    vec![
        Tool {
            name: "consultar_elementos",
            title: "Consultar elementos",
            description: "Localiza o elemento a que a pessoa se refere (\"a janela da cozinha\", \"a porta entre a sala e o corredor\", \"esta porta\") em todos os pavimentos, sem alterar nada nem interromper o que ela faz na tela. Filtre por tipo, guid, id, nome (do elemento, código como J1 ou cômodo adjacente), comodos (todos devem ser adjacentes), selecao (o que está selecionado, com quem selecionou) e pavimento_id. Cada resultado traz tipo, GUID, id local, pavimento, posição, relações (parede, cômodos, aberturas, vizinhos), propriedades atuais e os motivos do casamento. Mais de um resultado é uma referência ambígua: escolha pelo pavimento, cômodos ou GUID. Também consulta por ponto (ponto em metros ou ponto_px de uma imagem) e pelos elementos que marcações apontam (marcacao: id ou cor, como \"a janela marcada em azul\"). Cômodos trazem as faces de cada lado (paredes, eixo, face interna, vizinhos) e larguras internas e de eixo; aberturas trazem os batentes medidos das pontas da parede e das faces, a faixa livre e, em portas, para onde abrem. Devolve também o contexto (projeto_id, projeto_guid, pavimento_id, revisao) para preparar_edicao.",
            properties: contract::object_schema(&QUERY, "")["properties"].clone(),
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
                "operacao": contract::operation_schema(),
                "compacto": boolean("Resposta enxuta: sem campos nulos nem a cobertura da comparação."),
            }),
            required: &["contexto", "alvo", "operacao"],
            read_only: true,
            destructive: false,
        },
        Tool {
            name: "aplicar_edicao",
            title: "Aplicar edição",
            description: "Aplica uma edição preparada (referencia) ou uma operação direta com contexto, alvo e operacao explícitos, como uma revisão e um passo de desfazer, com as restrições e dependências do editor. Antes de alterar o modelo confere projeto, pavimento, revisão e alvo; se algo mudou desde a prévia, devolve um conflito recuperável (estado 'conflito', com o contexto atual e como ver as mudanças) e nada é alterado. Uma edição preparada é simulada de novo e só segue se fizer exatamente o que a prévia mostrou. Devolve o recibo com as propriedades alteradas, a revisão resultante e 'confere_com_previa'.",
            properties: merge(
                json!({
                    "referencia": string("A 'referencia' devolvida por preparar_edicao."),
                    "contexto": context(),
                    "alvo": target(),
                    "operacao": contract::operation_schema(),
                }),
                controls(),
            ),
            required: &[],
            read_only: false,
            destructive: false,
        },
    ]
}
