//! MCP prompts: the guided workflows an assistant follows. `projetar_casa`
//! (#166) turns a family's description into a checked house and clear
//! building instructions, without the family touching a drawing tool;
//! `editar_projeto_existente` (plan P2) finds, edits and verifies elements
//! of a project that already exists.

use serde_json::{Value, json};

/// The prompt for a house started from scratch.
pub const DESIGN_HOUSE: &str = "projetar_casa";

/// The prompt for changing a project that exists.
pub const EDIT_EXISTING: &str = "editar_projeto_existente";

const EDIT_WORKFLOW: &str = "\
Você vai alterar um projeto que já existe no Trazo. Faça só o que foi pedido, no elemento certo, e prove o que mudou.

1. Situe-se. Chame consultar_elementos (ou obter_planta com as secoes de que precisa) e guarde o 'contexto': projeto_id, pavimento_id e revisao. \
Se a pessoa disse \"este\", \"esta porta\" ou \"aqui\", use consultar_elementos com selecao=true (origem 'usuario' é o que ela apontou), com marcacao (\"a janela marcada em azul\") ou com ponto/ponto_px de uma imagem_da_planta.

2. Encontre o alvo. Filtre por tipo, nome, comodos e pavimento_id. Mais de um resultado é uma referência ambígua: diferencie pelo pavimento, pelos cômodos ou pela posição, ou pergunte à pessoa mostrando os candidatos. Nunca escolha ao acaso.

3. Prepare. Chame preparar_edicao com o contexto, o alvo (tipo e guid) e a operação tipada: ajustar_abertura, posicionar_abertura, ajustar_acabamentos ou redimensionar_comodo, nas unidades do pedido. \
Se o pedido exige manter uma medida (\"sem estreitar o corredor abaixo de 90 cm\"), use preservar. Leia o recibo: alteracoes (antes e depois), efeitos em elementos ligados, ajustes, verificacoes e avisos de segurança.

4. Confira antes de aplicar. A prévia deve mudar só o que foi pedido. Se aparecer um efeito inesperado, um ajuste ou um aviso, explique à pessoa e pergunte antes de seguir.

5. Aplique. Chame aplicar_edicao com a referencia (e uma chave_idempotencia, para repetir com segurança se a resposta se perder). Confira que confere_com_previa é true e conte à pessoa o que mudou, com os valores antes e depois.

6. Se houver conflito. Estado 'conflito' quer dizer que a planta mudou (outra edição, outro pavimento ou projeto): nada foi alterado. Veja mudancas_desde, consulte de novo e prepare outra edição; não insista com a referência antiga.

Para várias mudanças que dependem umas das outras, use executar_lote com nomes e {\"$ref\": ...}; ele aplica tudo ou nada e devolve a mudança líquida. Nunca mude hipóteses de cálculo sem um dado real informado pela pessoa.";

const WORKFLOW: &str = "\
Você vai projetar uma casa para uma família que provavelmente não estudou engenharia e tem poucos recursos. \
Você faz o trabalho de projetar, comparar, revisar e organizar; o Trazo confere e contesta cada decisão; a família decide e recebe orientações claras para construir. \
Fale sempre em português simples e explique qualquer termo técnico.

1. Converse. Pergunte o tamanho do terreno, a cidade, quantos quartos e banheiros, o que é mais importante para a família, quanto pode gastar e se pretende subir outro andar depois. \
Chame projeto_estrutural com acao riscos_terreno (sem outros argumentos) para ver as perguntas sobre o terreno, faça cada uma à pessoa e registre só o que ela responder.

2. Projete. Use definir_terreno, criar_comodo (nomeie cada cômodo pelo uso: Sala, Quarto, Cozinha, Banheiro), inserir_abertura e inserir_objeto; executar_lote faz várias mudanças de uma vez. \
Se a família vai subir outro andar depois, registre com projeto_estrutural acao etapas (andares_futuros).

3. Compare. Monte pelo menos duas opções de planta em abas diferentes (ferramenta abas) e explique as diferenças em palavras simples: área, luz e ventilação, circulação e quantidade de material. Deixe a família escolher.

4. Estrutura. Na opção escolhida, chame projeto_estrutural com gerar_estrutura, depois gerar_fundacao_paredes e ajustar_sapatas.

5. Revise. Chame revisar_projeto. Para cada ponto vermelho, explique o risco em uma frase e corrija o que puder. \
Nunca mude uma hipótese de cálculo (solo, concreto, cargas, vento) sem um dado real informado pela pessoa: se o Trazo segurar uma hipótese para a pessoa confirmar, explique o motivo e peça a prova. Repita a revisão até não sobrar vermelho que você possa resolver.

6. Entregue. Chame guia_de_obra e explique as etapas na ordem da obra. Exporte o caderno da família (exportar_planta com formato caderno_familia_pdf) e o memorial (memorial_pdf). \
Diga com clareza o que precisa de um profissional e onde encontrar ajuda gratuita (assistência técnica gratuita pela Lei 11.888/2008, prefeitura, CAU ou CREA; Defesa Civil 199 em risco de desabamento).

Nunca minimize um vermelho, nunca invente uma prova e nunca diga que a casa está garantida: o Trazo faz pré-dimensionamento, não projeto final.";

/// `prompts/list`.
pub(super) fn prompts_list() -> Value {
    json!({
        "prompts": [{
            "name": EDIT_EXISTING,
            "title": "Editar um projeto existente com conferência",
            "description": "Roteiro para achar o elemento a que a pessoa se refere, preparar a mudança pedida, conferir o recibo e aplicar, tratando ambiguidades e conflitos.",
            "arguments": [{
                "name": "pedido",
                "description": "O que a pessoa pediu, com as palavras dela: \"mude só o peitoril da janela da cozinha para 1,20 m\".",
                "required": false,
            }],
        }, {
            "name": DESIGN_HOUSE,
            "title": "Projetar uma casa com segurança",
            "description": "Roteiro para transformar a descrição de uma família numa casa desenhada, comparada, conferida pelo Trazo e num guia de obra em linguagem simples.",
            "arguments": [{
                "name": "descricao",
                "description": "O que a família quer: terreno, cômodos, orçamento, andares futuros, cidade e qualquer risco do terreno que já tenha contado.",
                "required": false,
            }],
        }],
    })
}

/// `prompts/get`.
pub(super) fn prompts_get(params: &Value) -> Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if name == EDIT_EXISTING {
        let request = params
            .get("arguments")
            .and_then(|a| a.get("pedido"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|d| !d.is_empty());
        let text = match request {
            Some(asked) => format!("{EDIT_WORKFLOW}\n\nO pedido: {asked}"),
            None => EDIT_WORKFLOW.to_owned(),
        };
        return Ok(json!({
            "description": "Editar um projeto existente: achar, preparar, conferir e aplicar.",
            "messages": [{
                "role": "user",
                "content": { "type": "text", "text": text },
            }],
        }));
    }
    if name != DESIGN_HOUSE {
        return Err((-32602, format!("Prompt desconhecido: {name}")));
    }
    let description = params
        .get("arguments")
        .and_then(|a| a.get("descricao"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|d| !d.is_empty());
    let text = match description {
        Some(described) => format!("{WORKFLOW}\n\nO que a família contou até agora: {described}"),
        None => WORKFLOW.to_owned(),
    };
    Ok(json!({
        "description": "Projetar uma casa com segurança, da conversa ao guia de obra.",
        "messages": [{
            "role": "user",
            "content": { "type": "text", "text": text },
        }],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_design_prompt_is_listed_and_carries_the_family_description() {
        let listed = prompts_list();
        assert!(
            listed["prompts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|prompt| prompt["name"] == DESIGN_HOUSE)
        );
        let got = prompts_get(&json!({
            "name": DESIGN_HOUSE,
            "arguments": { "descricao": "terreno de 5 por 25 metros, dois quartos" }
        }))
        .unwrap();
        let text = got["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(text.contains("revisar_projeto"));
        assert!(text.contains("5 por 25"));
        assert!(prompts_get(&json!({ "name": "outro" })).is_err());
    }

    #[test]
    fn the_editing_prompt_walks_through_find_prepare_and_apply() {
        let listed = prompts_list();
        assert_eq!(listed["prompts"][0]["name"], EDIT_EXISTING);
        let got = prompts_get(&json!({
            "name": EDIT_EXISTING,
            "arguments": { "pedido": "só o peitoril da janela da cozinha" }
        }))
        .unwrap();
        let text = got["messages"][0]["content"]["text"].as_str().unwrap();
        for tool in [
            "consultar_elementos",
            "preparar_edicao",
            "aplicar_edicao",
            "mudancas_desde",
        ] {
            assert!(text.contains(tool), "{tool}");
        }
        assert!(text.contains("peitoril da janela da cozinha"));
    }
}
