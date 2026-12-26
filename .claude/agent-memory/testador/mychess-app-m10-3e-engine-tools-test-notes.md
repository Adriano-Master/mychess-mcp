---
name: mychess-app-m10-3e-engine-tools-test-notes
description: Notas dos testes m10_3e (engine_analyze/engine_list, pool) - ManualEngine no launcher, engine "surda", cancelamento MCP
metadata:
  type: project
---

- Para scores/PV/WDL arbitrarios, o `ScriptedEngine` nao basta (material-guloso): use `ManualEngine::launch` dentro do launcher do `EnginePool`, rode o handshake numa tarefa e so devolva `(engine, events)` depois de um oneshot + `sleep(5ms)` (relogio pausado) para a sessao ler o identity.
- Engine "surda" ao `stop`: tem que ignorar tambem o `isready` durante a busca; senao a sessao do `mychess-engine` se recupera (stop_recovery) e a engine continua viva no pool.
- Pontuacao UCI chega do ponto de vista de quem joga; o crate de engine ja converte para as brancas (`uci/convert.rs`).
- Cancelamento MCP em processo: `client.peer().send_cancellable_request(CallToolRequest::new(params).into(), PeerRequestOptions::no_options())` + `handle.cancel(..)`.
- Bloqueio online no app: `m8_3_common::Rig::start_game` executa o `StopEngines`; sem bugs achados na fatia e.
