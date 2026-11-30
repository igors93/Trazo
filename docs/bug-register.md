# Bug Register — Análise e Implementação de Conforto e Desempenho (M8 · #130–#134)

Registro de bugs, inconsistências e pontos para análise mais profunda encontrados na base do Trazo durante a implementação da seção **G. Comfort and performance (#130–#134)**.

> Os bugs listados abaixo que pertencem a outros módulos são mantidos registrados aqui para correção controlada e análise dedicada, sem misturar alterações não relacionadas nos commits dos itens #130–#134 (exceto quando diretamente integrados ao item, caso em que o status é indicado).

---

## BUG-001 — Símbolo de Norte (`NorthArrow`) ignora `rotation_deg` e `true_north_deg()` na tela e no SVG de planta

- **Severidade:** Média
- **Localização:**
  - `src/app/canvas/notes.rs:100-118`
  - `src/io/export.rs:1181`
- **Descoberto em:** Item #130 (Estudo solar e sombras)
- **Descrição:** `AnnotationNote` armazena `pub rotation_deg: f64` e a ferramenta MCP `anotacoes` permite criar/editar `rotacao_graus` (`src/app/mcp_tools/project_docs/notes.rs:101-158`). Porém, ao pintar `NoteKind::Symbol(TechnicalSymbol::NorthArrow)` no canvas (`canvas/notes.rs`) e no exportador (`io/export.rs`), o triângulo e a letra `N` são desenhados sempre fixos apontando para cima (`(0, -9)`), ignorando completamente `note.rotation_deg` e `project.true_north_deg()`.
- **Impacto:** O usuário ou a IA rotaciona o símbolo de Norte na planta (o que alimenta o estudo solar #130), mas visualmente na planta a seta continua apontando para o topo, divergindo da prancha ABNT (`io/export/sheet.rs:1593`, que rotaciona o norte pelo georreferenciamento) e do cálculo solar.
- **Sugestão de correção:** Aplicar rotação `(sin, cos)` de `note.rotation_deg` (ou `-project.true_north_deg()` quando georreferenciado e `rotation_deg == 0`) aos vértices da seta Norte no canvas e no exportador SVG/PDF, além de expor o controle de rotação no inspector de anotações.
- **Status:** Aberto (para correção posterior).

---

## BUG-002 — Mapa offline (`location_map.rs`) não atualiza o georreferenciamento ao escolher uma segunda cidade

- **Severidade:** Média
- **Localização:** `src/app/ui/location_map.rs:102-119`
- **Descoberto em:** Item #130 (Integração latitude/longitude e norte verdadeiro)
- **Descrição:** Ao clicar numa cidade no diálogo *Local da obra (mapa offline)*, o código atualiza `self.project.codes.site` via `apply_site_preset(&id)`, mas só grava em `self.project.georeference.sites` se `sites.is_empty()` for verdadeiro. Caso o usuário escolha uma cidade (ex.: São Paulo) e em seguida clique em outra cidade (ex.: Curitiba), `codes.site` passa para Curitiba enquanto `georeference` permanece em São Paulo — mas a barra de status informa `"Clima e georreferenciamento atualizados"`.
- **Impacto:** Divergência silenciosa entre `codes.site` (usado por clima, zona bioclimática, fotovoltaico e estudo solar) e `georeference` (usado por UTM, spot coordinates e convergência meridiana / norte verdadeiro).
- **Sugestão de correção:** Quando já houver um sítio ativo em `georeference.sites`, atualizar o sítio ativo (ou perguntar / substituir quando o sítio não possuir `survey` customizado), mantendo `codes.site` e `georeference` sempre coerentes.
- **Status:** Aberto (para correção posterior).

---

## BUG-003 — Pré-dimensionamento fotovoltaico (`photovoltaic.rs`) ignora rotação do Norte e assume sempre Hemisfério Sul

- **Severidade:** Média
- **Localização:** `src/domain/electrical/photovoltaic.rs:539-578`
- **Descoberto em:** Item #130 (Análise de orientação solar) / Item #134 (Compensação fotovoltaica)
- **Descrição:** A função `plane_orientation(downhill, slope_percent, latitude)` assume fixamente que `-Y` é Norte (`let north_component = -downhill.y;`), desconsiderando tanto `project.true_north_deg()` (georreferenciamento T-30) quanto a rotação do `NorthArrow` ou o ajuste de Norte do estudo solar (#130). Além disso, assume incondicionalmente `lat <= 0` (Hemisfério Sul), classificando planos voltados ao Norte como ideais mesmo para cidades do extremo norte do Brasil com latitude positiva (ex.: Boa Vista/RR, +2,82°; Macapá/AP, +0,03°).
- **Impacto:** Em projetos com planta rotacionada em relação ao Norte verdadeiro, os módulos FV podem ser alocados na água errada (ex.: face Sul real tratada como Norte) e o fator de transposição (`f_orient`) fica superestimado.
- **Sugestão de correção:** Girar o vetor `downhill` pelo `resolve_north_plan_bearing(project)` antes de classificar o quadrante/fator de transposição e usar o sinal de `latitude` (`north_component` quando `lat < 0`, `-north_component` quando `lat > 0`, e próximo a `1.0` próximo ao equador `|lat| < 3°`).
- **Status:** Aberto (para correção posterior).

---

## BUG-004 — `checks.rs::room_window_areas` excluía janelas em paredes externas contínuas compartilhadas por dois cômodos

- **Severidade:** Alta
- **Localização:** `src/domain/codes/checks.rs:673-701` (código anterior ao item #132)
- **Descoberto em:** Item #132 (Iluminação e ventilação natural)
- **Descrição:** A detecção de parede externa usava apenas `project.rooms.iter().filter(|r| r.wall_ids.contains(&opening.wall_id)).count() > 1`. Quando dois ambientes lado a lado (ex.: Quarto 1 e Quarto 2) compartilhavam uma mesma parede externa contínua, `room_refs` resultava em `2`, descartando **todas** as janelas externas daquela parede como se fosse divisória interna; além disso, a posição `opening.position` ao longo da parede não era verificada geometricamente contra o polígono de cada cômodo.
- **Correção aplicada:** Substituído em #132 por `comfort::daylight::room_window_areas_for_code`, que testa geometricamente ambos os lados normais da abertura (`±(espessura/2 + 0,15 m)`) contra `project.room_at(...)`, atribuindo cada janela apenas ao cômodo ao qual pertence e reconhecendo também aberturas voltadas para varandas/sacadas abertas.
- **Status:** Corrigido em #132 (registrado para histórico e auditoria).

---

## BUG-005 — Cálculo luminotécnico (`lighting.rs`) ignora pé-direito do pavimento ativo em projetos multipavimentos

- **Severidade:** Baixa / Média
- **Localização:** `src/domain/electrical/lighting.rs:314`
- **Descoberto em:** Item #134 (Integração da iluminação na estimativa energética)
- **Descrição:** Em `lighting_report(project)`, a altura de montagem das luminárias é calculada como `let hm = (project.wall_height - settings.work_plane_m).max(0.5);`, usando sempre o campo raiz `project.wall_height` em vez do pé-direito do pavimento ativo (`project.active_floor().map(|f| f.ceiling_height_m)`) ou da altura média das paredes do cômodo (como já faz `codes::checks::room_ceiling_height_m`).
- **Impacto:** Em sobrados ou projetos onde o pavimento superior/térreo tem pé-direito diferente de `project.wall_height` (ex.: pé-direito duplo na sala), o índice do recinto `K`, o fator de utilização `Fu` e a iluminância mantida (lux) ficam imprecisos.
- **Sugestão de correção:** Calcular `hm` por cômodo usando a altura média das paredes do cômodo com fallback para `project.active_floor().ceiling_height_m` e então `project.wall_height`.
- **Status:** Aberto (para correção posterior).
