---
name: mychess-mcp-m10-1a-test-notes
description: Notas dos testes do servidor MCP (mychess-mcp, fatia a) - ordem das checagens no sandbox, tolerancias da FEN, snapshots insta sem cargo-insta
metadata:
  type: project
---

- Sandbox (corrigido na D4749): fora das raizes e sempre `outside_sandbox`, exista ou nao. Nomes reservados inexistentes na leitura dentro da raiz dao `io`: assertar so `is_err()` na leitura, estrito na escrita. Nenhuma ferramenta da fatia a recebe caminho.
- FEN tolerante: (`fen: ""` agora e invalid_position, D4749) fullmove 0 vira 1, direitos de roque inexistentes sao limpos. Nao use como caso de FEN invalida.
- Marcador online: bloqueio pela existencia do arquivo (D4749), malformado, vazio ou ilegivel tambem trava.
- Snapshots insta sem `cargo-insta`: `INSTA_UPDATE=always cargo test -p mychess-mcp`; usar `assert_snapshot!` com `serde_json::to_string_pretty` (sem feature `json`). Testes de integracao com `tests/common/mod.rs` precisam de `pub(crate)` (lint unreachable_pub).
- Em tests/ o `json!({"moves": ["e4", null]})` com variavel Rust chamada `null` vira JSON null: nomear diferente.
