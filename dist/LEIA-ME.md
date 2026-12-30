# Pasta `dist/`

Os pacotes de instalação do MyChess, versionados aqui e oferecidos na tabela do
[`README.md`](../README.md). São de **29/12/2026** (versão 0.1.0-alpha, já com o modo ao
vivo do servidor MCP) e substituem os de 24 e 26/12/2026.

| Arquivo | Serve para |
|---|---|
| `mychess_0.1.0~alpha_amd64.deb` | Debian, Ubuntu, Mint… (`sudo apt install ./mychess_0.1.0~alpha_amd64.deb`) |
| `MyChess-0.1.0-alpha-x86_64.AppImage` | Qualquer distribuição, sem instalar nada |
| `MyChess-0.1.0-alpha-linux-x86_64.tar.gz` | Pasta avulsa, com `desktop-integration.sh` |
| `MyChess-0.1.0-alpha-windows-x86_64.zip` | Windows, modo portátil (gerado por cross-compilação e **nunca executado num Windows real**) |
| `SHA256SUMS.txt` | Hashes dos quatro |

Os três do Linux têm os símbolos da glibc fixados em **2.31** (Ubuntu 20.04, Debian 11 ou
mais novos); veja "glibc fixada" em [`packaging/README.md`](../packaging/README.md).

O `.github/workflows/release.yml` extrai do pacote do Windows a base de exemplo usada
nos *seeds*: as bases não são versionadas soltas, só dentro dos pacotes (o pacote do
Windows traz `MyChess/Databases/`, enquanto o do Linux leva os *seeds* prontos em
`share/mychess/seeds/`).

Como os pacotes são gerados: [`packaging/README.md`](../packaging/README.md).

A pasta `MyChess-0.1.0-alpha-linux-x86_64/` que às vezes aparece aqui é resto de um
pacote extraído para teste; não é versionada.
