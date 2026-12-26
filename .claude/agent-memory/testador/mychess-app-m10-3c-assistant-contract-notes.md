---
name: mychess-app-m10-3c-assistant-contract-notes
description: Armadilhas dos testes do assistente (m10_3c_assistant_contract) - MemoryStore de um slot, "zz" e NAG, formato [%draw], Rig.prefs descarta efeitos, teste rustls preexistente
metadata:
  type: project
---

- `mychess_online::MemoryStore` guarda **uma** entrada so (login + token); testes com duas chaves por preset precisam de um cofre proprio (HashMap) que implemente `TokenStore` (exige `Debug`).
- Marcas de seta/casa saem no comentario como `[%draw arrow,e2,e4,green]` / `full,d4,...`, nao como `Ge2e4`.
- `Nag::parse("zz")` e valido (zugzwang no Scid); use texto como "hello" para NAG invalido.
- Helper que faz `update` e descarta os efeitos (como `Rig::prefs`) deixa `key_busy` preso quando o painel esta aberto e o preset muda (LoadKey nao roda): use `run(SetPrefs)` nesse caso.
- Caminho real do bloqueio online: `mod m8_3_common;` no proprio arquivo de teste (`Rig::new(1)` + `start_game()` + `finished("", "aborted", None)` para liberar); o `perform` do chat vai em `tokio::spawn`.
- `login_denied_in_the_browser_fails_without_asking_for_a_token` (mychess-online/tests/m8_3d_watch_oauth.rs) falha SOZINHO, sempre: `browser_visit` usa `reqwest::Client::new()` sem provedor rustls instalado; so passa quando outro teste do mesmo processo ja criou um `mychess_online::Client`. Preexistente, nao ligado ao mychess-llm.
- Prefs fora da faixa: o app faz clamp + issue (padrao das demais secoes), a spec diz "invalido = padrao".
