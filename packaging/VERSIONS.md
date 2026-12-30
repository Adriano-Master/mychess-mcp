# Versões usadas nos pacotes atuais (0.1.0-alpha)

Máquina de compilação: Linux (Freedesktop SDK 26.08, glibc 2.44), x86-64. Pacotes de
29/12/2026.

| Ferramenta | Versão |
|---|---|
| rustc / cargo | 1.99.0 (fixado em `rust-toolchain.toml`) |
| Alvo Windows | `x86_64-pc-windows-gnu` (MinGW, ligado estaticamente; sem DLLs do MinGW) |
| Alvo Linux | `x86_64-unknown-linux-gnu.2.31` (`LINUX_GLIBC=2.31`, pelo `cargo zigbuild`) |
| cargo-zigbuild | 0.24.0 |
| Zig (pacote pip `ziglang`) | 0.17.0 |
| Perfil | `dist` (LTO completo, `codegen-units = 1`, `strip = "symbols"`) |

O binário Linux exige glibc >= 2.31 (maior símbolo `GLIBC_2.30`, conferido com
`objdump -T`): sem fixar a versão, a glibc 2.44 desta máquina deixaria o programa sem
iniciar em qualquer sistema mais antigo (veja "glibc fixada" no `README.md` desta pasta).

## Stockfish

Desde 26/12/2026 **nenhum pacote traz engine** (ADR 0019): o programa baixa o Stockfish
atual quando o usuário aperta o botão das boas-vindas, conferindo o SHA-256
(`crates/mychess-app/src/engine_download/sources.rs`). O que segue vale para os pacotes
da primeira alfa, que levavam o Stockfish 10 no Linux.

- Linux: Stockfish 10, build `stockfish_10_x64_modern_official` ("64 POPCNT"),
  SHA-256 `1bea09ef86b775862f1435d5733b726d97898b4c642dcf8bb7adb64ea21c2e6f`;
  `stockfish-10-src.zip` SHA-256
  `29bd01e7407098aa9e851b82f6ea4bf2b46d26e9075a48a269cb1e40c582a073`. Fornecidos
  pelo dono do projeto; copiados sem alteração.
- Windows: **sem engine**. Tentativa de baixar o Stockfish 10 para Windows do site
  oficial: `https://stockfishchess.org/files/stockfish-10-win.zip` devolve uma página
  HTML (o site foi refeito; não é um zip), a página `stockfishchess.org/download/`
  só oferece a versão atual (Stockfish 19) e as *releases* do repositório oficial
  `official-stockfish/Stockfish` anteriores à sf_16 não têm binários anexados. Nada
  foi baixado nem incluído.
