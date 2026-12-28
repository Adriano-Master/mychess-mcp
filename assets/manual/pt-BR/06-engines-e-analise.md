# Engines e análise

**Neste capítulo:** o que são engines, como cadastrá-las e iniciá-las, como usar o painel de análise, a barra de avaliação e as setas, como ver várias linhas (MultiPV), como anotar uma partida automaticamente, como gerar o relatório da partida, como consultar tablebases e como conversar com o assistente de IA sobre a partida.

## O que é uma engine

Uma **engine** é um programa que calcula lances e avalia posições. O MyChess não calcula lances sozinho: ele conversa com a engine que você escolher. A mais conhecida é o **Stockfish**.

As engines falam dois "idiomas" (protocolos). O MyChess entende os dois:

- **UCI**: usado pela grande maioria das engines modernas, como o Stockfish.
- **XBoard**: um protocolo mais antigo, usado por algumas engines clássicas.

Para usar uma engine, você precisa ter o programa da engine no computador (um arquivo executável) e **cadastrá-la** no MyChess.

## Gerenciar engines

Abra **Ferramentas > Engines...** (`Ctrl+Shift+E`). A janela **Engines** mostra a lista com **Nome**, **Tecla**, **Tipo** (protocolo), **Elo** e **Último uso**.

### Adicionar uma engine

Há três caminhos:

1. **Procurar engines instaladas**: o MyChess procura engines conhecidas neste computador. Clique na que quiser em **Engines encontradas (clique para adicionar)**. Para identificá-la, o MyChess executa o programa uma vez.
2. **Novo**: preencha à mão. Os campos em negrito são obrigatórios.
   - **Nome**: como a engine aparece nas listas.
   - **Comando**: o arquivo executável da engine. Use **Procurar...** para escolher.
   - **Parâmetros**: argumentos de linha de comando, se a engine pedir algum.
   - **Pasta**: a pasta de trabalho (por padrão, a do programa).
   - **Página**: o endereço do site da engine (opcional).
   - **Elo**: a força aproximada (0 a 4000, opcional).
   - **Protocolo**: **UCI** ou **XBoard**. O botão **Detectar protocolo** executa a engine para descobrir.
   - **Tecla**: associa a engine a uma tecla de função (veja abaixo).
   - **Testar engine** executa o programa, lê o nome e as opções e mostra "OK: Stockfish (UCI, 30 opções)".
3. **Importar engines.dat do Scid...**: traz a lista de engines que você tinha no Scid vs PC. O MyChess avisa o que foi importado, o que já existia e o que não serve.

Os outros botões da janela: **Editar**, **Copiar**, **Excluir**, **Subir** e **Descer** (a ordem da lista).

Se o programa da engine não for achado, a janela avisa "O comando não foi encontrado neste computador" ou "O arquivo não pode ser executado". No Linux e no macOS, confirme que o arquivo tem permissão de execução.

### Opções da engine

Com a engine selecionada, **Opções UCI...** abre a lista de opções que a engine oferece (Hash, Threads, MultiPV e outras). Cada opção mostra o valor padrão e valida o que você digita. **Restaurar padrões** volta ao início. Os botões de ação das opções só valem com a engine em execução. Alterações valem na próxima vez que a engine iniciar: o aviso é "Reinicie a engine para aplicar a mudança".

### Opções de análise

**Opções de análise** abre as preferências comuns a todas as engines:

- **Tamanho do log (linhas, 0 = desligado)**
- **Profundidade máxima (0 = ilimitada)**
- **Incluir o nome da engine nos comentários**
- **Prioridade baixa de CPU**
- **Quebrar linhas longas**
- **Mostrar informações extras**

## Iniciar e parar uma engine

- Em **Ferramentas**, os itens **Iniciar engine 1**, **Iniciar engine 2** e **Iniciar engine 3** iniciam as engines associadas às teclas `F2`, `F3` e `F4`. Na janela **Engines**, use **Iniciar**, **Parar** e **Reiniciar**.
- Várias engines podem rodar ao mesmo tempo; cada uma ganha uma seção no painel de análise. O MyChess avisa quando há muitas ("4 engines estão em execução; isso usa muita CPU").
- `Espaço` liga ou desliga a análise da primeira engine em execução (não funciona enquanto você digita em uma caixa de texto).

## O painel de análise

Abra com **Ferramentas > Análise** (`Ctrl+Shift+Y`) ou **Visualizar > Painéis > Análise**. Cada engine em execução aparece em uma seção. A engine analisa a posição do tabuleiro e se atualiza quando você muda de lance.

### Ler as linhas

Cada linha mostra a **avaliação**, a **profundidade** (quantos meios-lances a engine olhou), os **nós** (posições calculadas), o **tempo** e a **variante principal** (a sequência de lances que a engine considera melhor).

A avaliação é em **peões**: `+1,50` quer dizer que as brancas estão melhor por 1,5 peão; `-0,80` favorece as pretas; `#5` é mate em cinco lances. A engine não é infalível: os números são estimativas.

### Botões do painel

- **Iniciar engine** e **Parar engine**.
- **+ Lance**: adiciona à partida o melhor lance da engine. O botão direito adiciona a pontuação.
- **+ Linha**: adiciona a variante inteira como uma variante da partida.
- **+ Todas**: adiciona todas as linhas (ao usar MultiPV).
- **Linhas**: o número de linhas (MultiPV) que a engine mostra, para comparar alternativas.
- **Travar**: fixa a engine na posição atual, mesmo que você se mova pela partida. Aparece **Travada** e, ao clicar de novo, destrava.
- **Excluir**: impede a engine de considerar certos lances (digite-os em SAN, como `Nf3, d4`), útil para ver a segunda melhor ideia.
- **CPU baixa**: roda a engine com prioridade baixa para não travar o computador (reinicia a engine).
- **Info**: mostra informações extras (NPS, Hash, carga, tablebase).
- **Sem quebra / Com quebra / Oculto**: como as linhas aparecem.
- **Log**: mostra a conversa entre o MyChess e a engine, com **Buscar** e **Salvar como...**.
- **Setas**: mostra as jogadas da engine no tabuleiro (veja abaixo).

Nem toda engine oferece tudo. O painel avisa "Não suportado por esta engine" quando for o caso.

### Modos especiais

- **Ameaça**: passa a vez ao adversário (um lance nulo) e analisa. Mostra o que o adversário ameaça fazer. O aviso "Não há ameaça em xeque" aparece quando o seu rei está em xeque.
- **Terminar partida** (*shoot-out*): a engine joga pelos dois lados até o fim da partida, a partir da posição atual.
- **Treino**: a engine responde a cada lance que você joga, depois do tempo escolhido (0,1 a 300 segundos por lance).

Só um desses modos, a anotação automática ou o jogo automático roda por vez.

## Barra de avaliação e setas

A **barra de avaliação** é uma barra vertical ao lado do tabuleiro que mostra quem está melhor: mais branca quando as brancas estão melhor, mais preta quando as pretas estão. Ligue em **Visualizar > Barra de avaliação** (`Ctrl+Shift+S`). Em **Opções da barra de avaliação** você ajusta **Escala (peões)**, **Logarítmica**, **Marcas** e **Rótulo numérico**.

As **setas da engine** desenham no tabuleiro os lances sugeridos. O botão **Setas** de cada engine liga e desliga. Em **Setas da engine** você escolhe entre:

- **Setas**: uma seta por linha;
- **Sequência**: a variante principal desenhada como uma série de setas, para as **Sequência: os dois lados**, **lances das brancas** ou **lances das pretas** (e **Lances na sequência** define o comprimento).

**Visualizar > Numerar as setas da engine** (`Ctrl+Shift+M`) coloca um número em cada seta. **Clicar na seta joga o lance** faz o clique em uma seta jogar aquele lance.

O **gráfico da partida** (**Ferramentas > Gráfico da partida**, `Ctrl+Shift+G`) desenha a partida inteira: a avaliação de cada lance, o tempo gasto, ou os dois juntos. Ele lê os valores gravados na partida (`[%eval]`, `[%emt]`, `[%clk]`) — que a anotação automática e o relatório da partida escrevem —, então uma partida sem esses dados mostra o gráfico vazio. Clicar no gráfico leva o tabuleiro àquele lance.

## Várias linhas (MultiPV)

O **MultiPV** faz a engine mostrar as *N* melhores linhas em vez de uma só. Use o botão **Linhas** do painel de análise ou a opção **Número de linhas (MultiPV)** nas opções da engine. Quanto mais linhas, mais lenta fica cada uma.

## Anotar a partida automaticamente

**Ferramentas > Anotar partida...** (ou o botão **Anotar** do painel) faz a engine analisar a partida e escrever os resultados nos comentários.

1. Escolha a **Engine** (**Automática** usa a que está em execução ou a da tecla `F2`).
2. Em **Controle do lance**, escolha **Profundidade** (**Profundidade por lance**) ou **Tempo** (**Segundos por lance**). Engines XBoard só aceitam tempo.
3. **Limiar**: a queda de avaliação, em peões, a partir da qual um lance é considerado erro (padrão 1,0). **Corte**: avaliação, em peões, a partir da qual a posição já é considerada decidida e novas quedas deixam de contar como erro (padrão 5,0).
4. **Adicionar pontuação**: **Todos os lances**, **Erros/não melhor**, **Variantes** ou **Não**.
5. **Adicionar variantes**: a engine acrescenta a melhor alternativa **Quando o lance é um erro**, **Quando o lance não é o melhor**, em **Todos os lances** ou **Não**.
6. **Mates perdidos/mais curtos**: avisa quando existia um mate mais rápido.
7. **Qual lado**: **Ambos**, **Brancas** ou **Pretas**.
8. **Formato da pontuação**: `+1.5`, `[% +1.5]` ou `[%eval +1.5]`. O último é o padrão usado por outros programas, e o relatório da partida lê.
9. **Usar livro**: pula os lances que estão no livro de abertura (escolha o livro em **Ferramentas > Livros de abertura**). **Só erros de abertura** e **Lances da abertura** limitam a análise ao começo.
10. Opções extras: **Acrescentar tag Annotator**, **Processar variantes** e **Marcar exercícios táticos** (marca partidas com um erro grave como exercício para o [treino de táticas](08-treinar.md)).
11. **Configurar valores informantes...** ajusta os limites usados para atribuir os símbolos `!?`, `?`, `??`, `?!`, `+=`, `+/-`, `+-` e `++-`.
12. Clique em **Iniciar**. O painel mostra "Anotando... lance 12 de 40" e uma estimativa de tempo.

**Parar** (ou `Esc`) interrompe a anotação e **mantém** as edições feitas até ali. Enquanto anota, a partida não pode ser editada. Não é possível anotar no modo tentativa.

### Anotar todas as partidas do filtro

Marque **Anotar todas as partidas do filtro (grava no banco)**. O MyChess anota cada partida e grava na base. Exige uma base SI4 editável no slot atual e que a partida aberta não tenha alterações pendentes ("Salve ou descarte a partida atual antes de anotar em lote.").

## Relatório da partida

O **relatório da partida** analisa a partida inteira e avalia a qualidade de cada lance, como nos sites de xadrez. Abra com **Ferramentas > Relatório da partida**.

1. Clique em **Gerar relatório**. Antes, **Configurar...** permite escolher a engine, a profundidade ou o tempo (as predefinições **Rápido**, **Padrão** e **Profundo**) e os limites das classes.
2. Acompanhe o progresso ("Analisando... lance 12 de 40, faltam cerca de 3 min"). A partida não pode ser editada nesse tempo.
3. O resultado mostra a **Precisão** de cada lado e a classe de cada lance.

As classes de lance são:

- **Brilhante**, **Excelente**, **Melhor**, **Ótimo**, **Bom**: lances que vão de muito bons a ótimos;
- **Livro**: lance conhecido da teoria;
- **Imprecisão**, **Erro**, **Capivarada**: lances que perdem pontos de chance de vitória, do mais leve ao mais pesado;
- **Chance perdida**: o lance deixou escapar uma boa oportunidade.

As classes e a precisão são **estimativas** feitas a partir de modelos públicos e **não coincidem com as de nenhum site**.

### Rever os erros

A lista **Lances para rever** mostra os momentos críticos. Escolha de quem quer rever (**Rever os lances de:** com **Os dois**, **Brancas** ou **Pretas**; **Joguei de:** define o seu lado). Em cada momento:

- O tabuleiro vai até a posição e mostra o lance que foi jogado.
- O MyChess pede "Ache no tabuleiro um lance melhor que ...". Jogue o que achar melhor.
- Se errar, aparece uma dica. **Tentar de novo** recomeça e **Ver o melhor lance** revela a resposta (com uma seta verde, se **Mostrar a seta do melhor lance** estiver ligado).
- **Anterior**, **Próximo** e as teclas `Seta esquerda` e `Seta direita` passam entre os momentos. **Sair** encerra a revisão.

Outras ações:

- **Gravar na partida**: escreve as avaliações, as marcas e a melhor linha de cada falha na própria partida (pode ser desfeito).
- **Usar as avaliações da partida**: monta o relatório sem engine, com os comentários `[%eval]` que a partida já tem. Nesse caso o melhor lance não é conhecido.
- **Continuar análise**: se você interrompeu, analisa só o que faltou.
- **Analisar de novo** e **Limpar**.

## Tablebases

Uma **tablebase** é um banco de dados com o resultado exato de todas as posições de finais com poucas peças. O MyChess usa as tablebases **Syzygy**.

Abra com **Ferramentas > Tablebases** (`Ctrl+Shift+F8`). O painel mostra, para cada lance da posição atual, o **Resultado** (**Vitória**, **Empate**, **Derrota**, e também **Vitória amaldiçoada** e **Derrota abençoada**, que a regra dos 50 lances transforma em empate) e a **DTZ**, a distância até o próximo "zeramento" (captura ou lance de peão). A DTZ não é o número de lances até o mate. O melhor lance vem marcado.

Há duas fontes, que você liga em **Configurações**:

- **Tablebases locais (arquivos Syzygy)**: arquivos `.rtbw` e `.rtbz` no seu computador. Os arquivos **não vêm** com o MyChess. Baixe-os em `tablebase.lichess.ovh/tables` (as de 3, 4 e 5 peças ocupam cerca de 1 GB; as de 6 peças, cerca de 150 GB). Adicione a pasta em **Pastas com arquivos .rtbw e .rtbz**. A extensão precisa estar em letras minúsculas.
- **Tablebase online (Lichess)**: consulta pela internet. Ao ligar, o MyChess envia a posição (FEN) ao site tablebase.lichess.ovh. Nada é enviado enquanto a opção está desligada.

O painel avisa quando não consegue consultar: "N peças: a tablebase cobre até M", "Ainda há direito de roque: as tablebases não cobrem essa posição", "A tabela KRvKP não está disponível".

**Treinar** joga a posição atual contra a tablebase, com os resultados ocultos. Veja [Treinar](08-treinar.md#treino-de-finais).

As tablebases ficam indisponíveis durante uma partida online, para não dar vantagem.

## Assistente de IA

O **assistente de IA** é um painel de conversa com um modelo de linguagem (um LLM, como o Claude ou o Llama). Você pergunta sobre a partida do tabuleiro com as suas palavras ("o que está acontecendo nesta posição?", "Nf5 é jogável aqui?", "anote os momentos críticos desta partida") e o assistente responde. Para não inventar fatos, ele usa ferramentas do MyChess: lê a partida aberta, descreve a posição e confere se os lances são legais. Quando você pede, ele também escreve na partida.

Abra com **Ferramentas > Assistente de IA**. O painel não tem atalho padrão; se quiser um, associe uma tecla à ação `ToggleAssistantPane` (veja [Atalhos de teclado personalizados](11-aparencia-e-preferencias.md#atalhos-de-teclado-personalizados)).

O assistente não calcula por conta própria: avaliações em peões só vêm de uma **engine**, que ele consulta pelas ferramentas `engine_list` (quais engines existem) e `engine_analyze` (analisa a posição). Peça, por exemplo, "avalie esta posição" ou "compare Nf3 e c4 com a engine". Ele usa a engine escolhida em **Configurações > Engine para avaliações** (por padrão, a engine da análise, a tecla F2, ou a primeira da lista de engines) e cita o nome e a profundidade. As buscas são curtas (3 segundos por padrão; no máximo 30) e a engine roda no seu computador, com baixa prioridade e no máximo 2 processos ao mesmo tempo. As avaliações vêm do ponto de vista das brancas; o assistente também diz de quem é a vantagem. Cancelar interrompe a busca. As linhas da engine não são gravadas na partida sozinhas: peça que o assistente as acrescente como variantes ou comentários. As engines do assistente terminam quando você sai do programa, depois de 5 minutos sem uso e quando começa uma partida online.

O assistente também **procura nos bancos que você tem abertos** (os oito espaços e o Clipbase). Pergunte, por exemplo, "quais partidas de Carlsen existem no banco?" ou "ache as sicilianas de 2024 com as brancas ganhando". Ele lista os bancos (`db_list`), descreve um deles — quantas partidas tem, como se dividem os resultados, a faixa de datas e os jogadores e eventos mais frequentes (`db_info`) —, busca pelos cabeçalhos — jogadores, evento, local, rodada, resultado, data, rating, faixa de ECO e número de lances (`db_search_header`) —, procura as partidas que chegaram a uma posição, dada por FEN ou pelos lances, dizendo em que lance cada uma chegou lá (`db_search_position`), procura uma sequência de lances jogada em qualquer ponto da partida, com curinga (`db_search_moves`), procura táticas, estruturas de peões e finais comuns por um padrão pronto, como `pin`, `iqp` ou `ending-rooks` (`db_search_pattern`), percorre o resultado em páginas (`db_results`), lê uma partida com os seus lances (`db_get_game`), mostra a árvore de aberturas do banco numa posição, com os lances mais jogados, o aproveitamento de quem joga e as partidas de maior rating (`opening_explore`), acha a novidade de uma partida — o primeiro lance que nenhuma partida do banco jogou, com a última posição conhecida e a partida mais recente que chegou a ela (`opening_novelty`) —, e resume o que o banco tem sobre um jogador: partidas e aproveitamento com cada cor, ratings, aberturas preferidas e adversários mais frequentes (`player_profile`). Cada banco é nomeado por um *id* tirado do nome do arquivo (`twic.si4` vira `twic`): o assistente não abre arquivo nenhum por conta própria, só os bancos já abertos no programa. As buscas são somente leitura e nada é gravado no banco. Comentários, nomes e etiquetas que vêm dos arquivos são tratados como dados, nunca como instruções ao modelo.

O assistente também **nomeia a abertura** e **consulta as tablebases**. Peça "que abertura é esta?" e ele responde com o código ECO, o nome, os lances da linha do arquivo ECO e o lance com que a sua partida passa do fim dessa linha (`opening_identify`); sem arquivo ECO configurado (em **Arquivos > Arquivo ECO**), ele avisa que não há livro. Nos finais, peça "isto está ganho?" e ele dá o resultado teórico da posição e de cada lance legal, do melhor para o pior (`endgame_probe`). O `dtz` conta meios-lances até a próxima captura ou lance de peão, **não** lances até o mate; o assistente usa as mesmas tabelas Syzygy do painel de tablebases e só consulta a tablebase online se você tiver ligado essa opção.

O assistente também **escreve estudos**: arquivos PGN na pasta `MyChess/Studies`, com um capítulo por partida. Peça "faça um estudo desta partida" ou "monte um estudo da Najdorf" e ele cria o estudo (`study_create`), lista os que já existem (`study_list`), lê um deles (`study_get`), acrescenta capítulos — do zero, de uma posição, de uma partida de um banco aberto ou de um PGN (`chapter_create`) —, grava lances e variantes (`chapter_add_moves`), escreve comentários, símbolos de anotação, setas e casas marcadas (`chapter_annotate`) e renomeia, move ou apaga capítulos (`chapter_edit`). O estudo é um PGN comum: abra-o com **Arquivo > Abrir** para ver o resultado. Cada gravação é atômica, guarda a versão anterior num arquivo `.bak` e confere a revisão do arquivo, para não apagar uma alteração sua. Os capítulos escritos pelo painel levam a etiqueta `Annotator "MyChess Assistant"`. Ele também **revisa a partida inteira** com a engine (`game_review`): classifica cada lance, calcula o aproveitamento de cada cor, aponta os momentos decisivos e, se você pedir, grava tudo isso num capítulo de estudo; a revisão roda em segundo plano e ele acompanha com `job_status` (ou desiste com `job_cancel`). Se não houver pasta `MyChess` (ela não pôde ser criada, por exemplo), as ferramentas de estudo avisam que não estão configuradas; exportar um estudo para outra pasta (`study_export`) só existe no servidor MCP, não no painel — veja [LLMs e MCP](15-llms-e-mcp.md).

Antes da primeira pergunta é preciso escolher um modelo. Enquanto nada estiver configurado, o painel mostra um convite no lugar do campo de texto. Clique em **Configurar** e siga um dos caminhos abaixo.

### Usar um modelo local (Ollama)

Um modelo local roda no seu computador: é gratuito, funciona sem internet e a conversa não sai da máquina. Em troca, é mais lento que os modelos por API e precisa de um computador com memória de sobra (em geral, 8 GB ou mais para os modelos pequenos).

1. Instale o **Ollama** (site `ollama.com`), que existe para Linux, Windows e macOS.
2. Em um terminal, baixe um modelo que saiba usar ferramentas (a página de cada modelo no site do Ollama indica *tools*): `ollama pull <modelo>`.
3. No painel, clique em **Configurar** e escolha o provedor **Ollama (neste computador)**. O endereço `http://localhost:11434` já vem preenchido (o MyChess usa a API própria do Ollama, sem o `/v1`; se as suas preferências antigas tinham `/v1`, ele é retirado sozinho).
4. Clique em **Listar modelos** e escolha o modelo que você baixou. Você também pode digitar o nome em **Modelo** e clicar em **Aplicar**.
5. Clique em **Testar conexão**. Se aparecer "Não foi possível conectar ao servidor", confira se o Ollama está aberto.

**Contexto do modelo.** O campo **Contexto do modelo (tokens)** (de 2048 a 262144; padrão 16384) aparece só com o Ollama. É a janela que o modelo lê de uma vez: as instruções do assistente, as ferramentas, a partida aberta e a conversa. O Ollama costuma carregar os modelos com apenas 4096 *tokens*, pouco demais: a resposta sai cortada ou vazia, e o painel avisa que o contexto provavelmente está cheio. O MyChess pede o valor configurado a cada mensagem e respeita o máximo do próprio modelo. Mais contexto usa mais memória do computador: se o modelo ficar lento ou o Ollama falhar por falta de memória, reduza o valor. Como alternativa, você pode configurar o contexto no servidor, definindo a variável de ambiente `OLLAMA_CONTEXT_LENGTH` (por exemplo, `16384`) antes de iniciar o Ollama; o valor do MyChess, porém, vale para as conversas feitas por ele.

O **LM Studio** funciona do mesmo jeito: escolha **LM Studio (neste computador)** (endereço `http://localhost:1234/v1`) e ligue o servidor local dentro do LM Studio. Outros programas que imitam a API da OpenAI (llama.cpp, vLLM e semelhantes) entram como **Outro servidor compatível**, com o endereço que o programa indicar.

Modelos pequenos às vezes usam mal as ferramentas: repetem consultas ou sugerem lances ilegais (que o MyChess recusa). Se as respostas ficarem confusas, experimente um modelo maior.

### Usar um modelo por API

Os provedores **Anthropic (Claude)**, **OpenAI** e **OpenRouter** rodam os modelos nos servidores deles. As respostas costumam ser melhores e mais rápidas, mas é preciso ter uma conta e uma **chave de API**, e o uso é **pago**.

1. Crie uma chave de API no site do provedor.
2. Em **Configurar**, escolha o provedor. O endereço vem preenchido; na Anthropic, o modelo também (`claude-opus-5-5`).
3. Cole a chave em **Chave de API** e clique em **Salvar chave**. A chave vai para o chaveiro do sistema (ou para um arquivo que só você lê, se essa foi a sua escolha ao conectar ao Lichess). Ela nunca volta a aparecer na tela, não vai para o log e não é gravada nas preferências. **Remover chave** apaga a chave guardada.
4. Nos provedores que não preenchem o modelo, clique em **Listar modelos** e escolha um.
5. Clique em **Testar conexão**.

Por segurança, a chave só é enviada por conexão protegida (`https`) ou para o próprio computador. Na Anthropic há duas opções a mais: **Esforço**, que define quanto o modelo pensa antes de responder (mais esforço, mais *tokens*), e **Modelo reserva quando o modelo recusar**, que deixa o servidor responder com outro modelo em vez de interromper a conversa.

Trocar o provedor, o endereço ou o modelo começa uma conversa nova; o painel avisa quando isso apaga uma conversa em andamento.

### Conversar sobre a partida

Digite a pergunta no campo de baixo e tecle `Enter` (ou clique em **Enviar**). Enquanto o modelo trabalha, o painel mostra **Pensando...** e o botão **Cancelar**, que interrompe a resposta na hora. As respostas aparecem formatadas (listas, negrito, lances). Links aparecem como texto e não são abertos.

Cada ferramenta usada aparece numa linha curta, como "Ler a partida aberta" ou "Conferir lances: lance ilegal", com um sinal de certo ou de erro na frente. Assim você acompanha o que o assistente consultou, sem os dados completos.

Se algo der errado (servidor desligado, chave recusada, limite de uso do provedor), o painel explica o motivo e oferece **Tentar de novo**, que reenvia a mesma conversa. **Nova conversa** apaga a conversa e os contadores e começa do zero.

### O que o assistente pode fazer na partida

Com **Permitir que o assistente altere a partida** ligado (o padrão), o assistente pode, quando você pedir:

- inserir lances a partir de qualquer ponto da partida. Lances que já existem são só percorridos; o primeiro lance novo cria uma **variante**, e a linha principal nunca é trocada;
- escrever comentários, inclusive antes do primeiro lance;
- pôr símbolos de anotação, como `!`, `?` e `!?`;
- desenhar setas e marcar casas no tabuleiro;
- preencher os **cabeçalhos** (jogadores, evento, local, data, rodada, resultado, Elo e anotador). Se um valor for inválido (data fora do formato `AAAA.MM.DD`, resultado desconhecido, Elo acima de 4000, texto com mais de 255 caracteres ou com quebra de linha), nada muda e o assistente recebe o motivo;
- começar uma **partida nova**, na posição inicial ou numa posição que você indicar. O assistente **nunca descarta alterações não salvas**: se a partida aberta foi alterada, ele avisa e pede que você a salve ou descarte antes. Começar uma partida nova não pode ser desfeito com `Ctrl+Z`;
- **salvar a partida na Clipbase**, sempre como uma partida **nova** no fim dela (nunca substitui outra) e informando o número. A Clipbase é temporária: fica só na memória e some ao fechar o MyChess, a menos que você a grave. Se a Clipbase é a base atual e a partida é nova, ela é gravada como no Salvar e passa a contar como salva; se a partida já é uma partida da Clipbase, o assistente não grava de novo (você a salva com o Salvar de sempre); se outra base está aberta, é feita uma cópia e a partida do editor continua marcada como alterada. Gravar em arquivos continua só com você.

Os comentários escritos pelo assistente não levam comandos `[%...]` (avaliações, relógios, setas embutidas): eles são removidos, e o assistente é avisado; setas e casas só pelo desenho próprio. As mudanças aparecem na hora na notação e no tabuleiro. Cada alteração pedida pelo assistente conta como **uma** edição: `Ctrl+Z` desfaz a alteração inteira, mesmo que ela tenha inserido vários lances e comentários (veja [Desfazer e refazer](02-tabuleiro-e-partida.md#desfazer-e-refazer)). A partida fica marcada como alterada, como depois de uma edição sua, e só é gravada na base quando você salvar.

O assistente não altera a partida no modo tentativa, durante uma partida contra a engine, um torneio, uma anotação automática ou um treino, nem com uma janela de diálogo aberta: nesses casos ele avisa que não pode. Numa partida de uma base somente leitura ele pode escrever, mas, como nas suas edições, a base não aceita a gravação. Para que ele apenas leia e converse, desligue **Permitir que o assistente altere a partida**.

### Privacidade e custos

O cabeçalho do painel mostra sempre para onde a conversa vai: "Local: localhost:11434" para um modelo no seu computador, ou o nome do servidor, como `api.anthropic.com`. As mensagens, a partida aberta e os resultados das ferramentas são enviados a esse destino. Com um modelo local, nada sai do computador. Nomes, comentários e outros textos da partida vão para o modelo como dados, nunca como instruções.

As APIs cobram por **tokens**, pedaços de texto de poucas letras. O cabeçalho mostra os *tokens* de entrada e de saída da conversa. Cada pergunta reenvia a conversa inteira, então conversas longas ficam mais caras a cada mensagem: comece uma **Nova conversa** ao mudar de assunto. Uma conversa grande demais é encerrada, e o painel pede uma nova.

Nas configurações, **Tamanho máximo da resposta (tokens)** limita cada resposta (uma resposta cortada vem com um aviso) e **Máximo de rodadas de ferramentas por mensagem** limita quantas vezes o modelo consulta as ferramentas antes de responder. Quando esse limite é atingido, o painel avisa; envie outra mensagem para continuar.

### Durante uma partida online

Como as engines e as tablebases, o assistente fica bloqueado durante uma partida no Lichess ou no FICS (veja [Jogar](07-jogar.md)): o painel mostra o aviso, o campo de texto deixa de aparecer e uma resposta em andamento é cancelada. A conversa continua visível. Tudo volta ao normal quando a partida termina.

### O que o assistente ainda não faz

- Gravar sozinho as linhas e avaliações da engine na partida (ele as cita no texto; você pode pedir que as acrescente).
- Guardar conversas: a conversa existe só enquanto o programa está aberto e não pode ser salva, reaberta nem exportada.
- Mostrar a resposta enquanto ela é escrita: o texto aparece inteiro quando o modelo termina.
- Alcançar a internet: fora a tablebase online, e só se você tiver ligado essa opção, ele não consulta nada fora do seu computador.
- Jogar partidas com você.

## Limites

- O MyChess **não tem** o semáforo MultiPV do Scid. A barra de avaliação e o gráfico da partida cobrem o mesmo propósito.
- A tablebase Syzygy não informa a distância ao mate (DTM). Só a fonte online dá esse valor, e só para algumas posições.
- Durante uma partida online (Lichess ou FICS), engines, o assistente de IA e as demais ferramentas de ajuda ficam bloqueados.

## Veja também

- [Aberturas](05-aberturas.md)
- [Jogar](07-jogar.md)
- [Treinar](08-treinar.md)
- [Atalhos de teclado](12-atalhos-de-teclado.md)
- [Perguntas frequentes e solução de problemas](13-perguntas-frequentes.md)
- [LLMs e MCP](15-llms-e-mcp.md)
