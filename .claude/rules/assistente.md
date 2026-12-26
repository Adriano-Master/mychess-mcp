---
paths:
  - "crates/mychess-llm/**"
  - "crates/mychess-app/src/assistant/**"
  - "crates/mychess-app/src/assistant.rs"
  - "crates/mychess-app/src/llm_tools/**"
  - "crates/mychess-app/src/llm_tools.rs"
  - "crates/mychess-gui/src/windows/assistant*"
  - "crates/mychess-gui/src/shell/assistant*"
---

# Assistente de IA (`mychess-llm`, `mychess_app::assistant`, `llm_tools`)

Especificação: `docs/specs/m10-3-assistente.md` (D4900-D4999). ADR 0021.
As ferramentas são as mesmas do servidor MCP (`.claude/rules/mcp.md`).

## Conversa
- **Só acrescentada.** Nenhum turno anterior é editado, reordenado ou
  removido. A mensagem do assistente guarda o JSON nativo do provedor
  (`native`) e é reenviada **literalmente**, com blocos desconhecidos
  (`thinking`, `fallback`, ...). Trocar provedor ou modelo começa outra
  conversa.
- Toda chamada de ferramenta recebe um resultado, inclusive quando não roda
  (limite, cancelamento, nome desconhecido): resultado de erro, nunca omitido.

## API da Anthropic
- `anthropic-version: 2026-10-21`. **Nunca** envie `temperature`, `top_p`,
  `top_k` (400 nessa versão) nem `thinking` (os modelos atuais usam raciocínio
  adaptativo por padrão). Esforço só por `output_config.effort`.
- Não use `tool_choice` `any` ou `tool` (400 nos modelos atuais); só `auto`
  (ou omita).
- IDs de modelo exatos, sem sufixo de data (`claude-opus-5-5`).
- Exemplos da internet com `anthropic-version: 2023-06-01`, `budget_tokens`
  ou `temperature` estão desatualizados para este projeto.

## Segredos e privacidade
- A chave de API só existe em tipos com `Debug`/`Display` que escondem o
  valor e apagam a memória (`zeroize`). Nunca em preferências, log, mensagem
  de erro, `Effect` com `Debug` aberto ou texto de teste de *snapshot*.
- Chave só por `https` ou para *loopback*.
- Log (`tracing`): provedor, modelo, status, duração, *tokens*. Nunca o corpo
  da requisição, o texto da conversa ou o resultado de ferramentas.
- Texto de partidas e bancos (comentários, nomes, tags) é dado não confiável:
  vai ao modelo só dentro de resultados de ferramenta, nunca no *prompt* de
  sistema.

## MVU
- `update` nunca faz rede nem I/O: chamada ao modelo, chave no chaveiro e
  ferramentas de domínio são `Effect`. Ferramentas da partida aberta rodam no
  `update` (rápidas, sem I/O).
- O cliente HTTP é criado no `perform`, guardado num *handle* `Arc` comparado
  por ponteiro; Cancelar **aborta** a tarefa (não só ignora a resposta).
- Respostas trazem o número de geração; geração antiga é descartada.
- O assistente inteiro é assistência: `Family::Assistant` bloqueia durante
  partida online.

## Testes
- Sem rede real: servidor HTTP falso do `mychess-llm` (feature `testing`).
  Tempo das novas tentativas com o relógio pausado do `tokio`.
- Confira os corpos enviados (cabeçalhos, campos proibidos ausentes, reenvio
  literal do `native`), não só as respostas.
