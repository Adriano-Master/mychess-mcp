---
name: mychess-llm-m10-3b-test-notes
description: Notas dos testes do mychess-llm (M10-3b): helpers, o que o crate ja cobria, bugs achados
metadata:
  type: project
---

- `cargo test` para no primeiro binario de teste que falha: use `--no-fail-fast`, senao os demais nem rodam.
- Sem `proptest` nos dev-deps do crate (nao alterei Cargo.toml): robustness.rs usa truncar em todo prefixo + trocar cada no do JSON por valores estranhos + xorshift com semente.
- Em `tests/common` ha `fake()`; nao sombreie com `let fake = fake()` numa funcao que chama `fake()` de novo.
- Clippy em helpers de tests/ nao herda o allow de unwrap do clippy.toml (so vale dentro de `#[test]`): `#![allow(clippy::unwrap_used)]`.
- Bugs achados (M10-3b): chave com espaco nas pontas nao e redigida (client.rs http_error usa key.expose() sem trim); id gerado `call_n` pode colidir com id do servidor; `message.role: null` do OpenAI fica no native e trava o reenvio.

**Why:** evitar refazer a investigacao. **How to apply:** conferir se os 3 bugs ja foram corrigidos antes de repetir.
