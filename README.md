# Ars et Labor

App de desktop em que todo projeto começa com uma fala. Você grava, o texto aparece ao vivo, e uma LLM lapida o ditado: "pinta de azul... não, melhor, amarelo claro" vira "pinte de amarelo claro".

A transcrição roda inteira no computador. Do que você fala, só **Lapidar** envia algo para fora: o texto da transcrição, para a LLM escolhida.

## Princípios

1. A intenção de quem fala com o app, uma ou mais pessoas, vem antes de tudo.
2. Fidelidade às palavras, com o português do Brasil guiando as escolhas.
3. Funciona em qualquer hardware. Aceleração é bônus.
4. Na dúvida, a fala é do operador. O que parece não ser para o app vai para "Ao fundo", nunca para o lixo.

## Instalar

No Windows 10 (2004 ou mais novo) ou 11, de 64 bits, baixe o instalador na página de [versões](https://github.com/vkama/ars-et-labor/releases). Ele instala só para o seu usuário, sem pedir administrador. Como não tem assinatura digital, o Windows pode mostrar um aviso antes de abrir.

- **Atualizar:** o app procura versões novas no GitHub ao abrir e a cada 6 horas, e as baixa em segundo plano. Quando uma está pronta, aparece **Atualizar para…** no topo da janela: um clique fecha o app, instala e abre de novo, já mostrando o que mudou. Nada é instalado sem o clique, e a busca não envia dados seus. Para desligá-la, procurar na hora ou rever as novidades, vá em Configurações.
- **Quem tem a 0.1.0:** ela ainda não se atualiza sozinha. Feche o app e os clientes MCP que o estiverem usando e instale a versão nova por cima, só desta vez.
- **MCP:** se você já usava o app em outra pasta, desligue e ligue o MCP de novo, para os clientes acharem o programa instalado.
- **Desinstalar:** os projetos, as configurações, as vozes e os modelos ficam no computador.

## Rodar

No Windows, com [Rust](https://rustup.rs) e o Visual Studio Build Tools (C++):

```
cargo run --release
```

Na primeira vez, o app baixa o modelo de fala ao vivo (cerca de 490 MB) e, em segundo plano, o de revisão (cerca de 1,7 GB). Já dá para gravar enquanto o segundo baixa. Com os dois carregados, o app usa alguns GB de memória.

O código é portável, mas até agora só foi compilado e testado no Windows.

| Atalho | Ação |
| --- | --- |
| Ctrl+R | Gravar / parar |
| Ctrl+M | Gravar uma conversa online |
| Ctrl+L | Lapidar |
| Ctrl+O | Importar áudios |
| Ctrl+N | Novo projeto |
| Ctrl+B | Mostrar / esconder projetos |
| Ctrl+Espaço | Ouvir a gravação / pausar |
| Ctrl+Shift+Espaço | Voltar 5 segundos e ouvir |
| Ctrl+Shift+E | Cortar o áudio do trecho selecionado e ouvir o corte |

## Ditado ou conversa

Escolha acima do microfone. O modo fica salvo em cada projeto e vale para gravar, importar, ↻ e Lapidar.

| | Ditado | Conversa |
| --- | --- | --- |
| Para | uma ou mais pessoas falando com o app | pessoas falando entre si: reunião, entrevista, aula, bate-papo |
| Voz baixa e desconhecida | vai para "Ao fundo" | é um participante: entra no texto |
| Detector de voz | mais rigoroso | mais sensível, para ouvir quem está longe |
| Quem falou | não separa | "Pessoa 1:", "Pessoa 2:" ou o nome, ao parar |
| Prévia ao vivo | a cada 0,5 s | a cada 2 s, para sobrar processador para a revisão |
| Lapidar | texto corrido, só com a versão final das ideias | mantém cada fala com quem a disse, inclusive as discordâncias |

**Gravou uma conversa como ditado?** Dá para corrigir a qualquer momento:

- **Durante a gravação:** clique em Conversa, sem parar. O app ouve de novo o que já foi gravado, no modo certo, e continua. O caminho inverso também vale.
- **Depois de parar:** clique em Conversa e em **Refazer como conversa**. Se o app notar mais de uma voz num ditado, ele mesmo oferece. A versão anterior do texto fica na pasta do projeto.

Fora da gravação, mudar o modo de um projeto não altera sozinho o texto que já existe. Projetos antigos com falas marcadas abrem como conversa, e os outros, como ditado.

### Conversa online

O botão **Conversa online** (Ctrl+M) começa um projeto novo, em modo conversa, e grava o som do computador junto com o microfone. Serve para Zoom, Google Meet no navegador ou qualquer outro programa, com fones ou alto-falantes. Para encerrar, use o botão de parar ou Ctrl+R.

- **Tudo o que toca entra:** música, vídeos e avisos de outros programas também são gravados. Só o som do próprio app fica de fora.
- **Mudo na chamada não vale para o app:** quem se silencia no Zoom ou no Meet continua sendo gravado aqui.
- **Continuar:** o microfone grande, num projeto aberto, grava só o microfone. Para voltar a gravar a chamada, use Conversa online de novo, em outro projeto.
- **Avise os participantes:** os outros não veem que a conversa está sendo gravada.

Requer o Windows 10 2004 ou mais novo.

### Nomes

Ao parar uma conversa, cada pessoa recebe um nome se a conversa o revelar:

- **Alguém se apresenta:** "meu nome é Patrícia", "aqui é o Ricardo".
- **Alguém é chamado e responde:** depois de "João, você terminou?", quem fala em seguida deve ser o João. Um chamado basta se a voz combinar com o nome; se o tom não permitir dizer, são precisos dois.

A numeração continua a do texto que já existe no projeto, então "Pessoa 1" é sempre a mesma pessoa nele.

Falar de alguém ("o Carlos não veio") não conta. Na dúvida, fica "Pessoa 1", porque um nome errado é pior que nenhum. As regras são para o português. O tom da voz é só um indício, usado para conferir nomes, e não aparece no texto nem é salvo.

### Vozes

O app lembra de quem fala, entre um projeto e outro. Em **Vozes**, na barra lateral, dá para ouvir um trecho de cada voz, dar um nome e ver num grafo os projetos em que ela aparece e quem mais fala neles.

- **Voz nova numa conversa:** o projeto mostra uma voz sem nome por vez, começando por quem mais falou. Ouça um trecho e dê um nome, ou escolha alguém conhecido; os mais parecidos vêm primeiro. O nome vai para a base de vozes e para o texto. "Pular" deixa sem nome e não pergunta de novo naquele projeto.
- **Voz sem nome em dois ou mais projetos:** a mesma pergunta aparece, inclusive em ditados.
- **Voz conhecida numa conversa nova:** o projeto mostra "Pessoa 2 parece ser Ana". O texto só muda se você confirmar, na transcrição e na versão lapidada, e as versões anteriores ficam guardadas.
- **Ditado:** as falas não são separadas, então o app só mostra quem reconheceu.
- **Erros:** "Não é esta voz" separa uma aparição. Dar a uma voz o nome de outra junta as duas.
- **Gravações antigas:** o botão "Procurar em … gravações antigas" só aparece enquanto houver projetos sem nenhuma voz guardada. Ele reconhece quem fala nelas, sem mudar os textos. Para trocar nomes nesses textos, use ↻ antes.
- **Privacidade:** uma impressão vocal identifica uma pessoa. Ela e um trecho de até 8 segundos ficam só neste computador, fora da pasta dos projetos (no Windows, em `%LOCALAPPDATA%\ars-et-labor\vozes`). "Esquecer" apaga os dois, e a memória pode ser desligada em Configurações. Apagar a pasta de um projeto não apaga as vozes dele.

## Idioma

Ao lado do modo, escolha o idioma predominante da fala: português, inglês, espanhol, francês, alemão ou italiano. O padrão dos projetos novos, assim como o do modo, fica em Configurações. Ele fica salvo em cada projeto e vale para gravar, importar e ↻. Termos soltos de outro idioma, como "deploy", continuam no texto.

O modelo ao vivo não aceita um idioma e às vezes muda sozinho para o inglês. Quando isso acontece, o de revisão assume a prévia, que passa a atualizar mais devagar até a próxima pausa. Enquanto o modelo de revisão não carrega, essa correção não existe; depois, use ↻.

## Importar áudios

Pelos botões ao lado do microfone, com Ctrl+O ou soltando os arquivos na janela. Eles entram no projeto aberto ou, sem nenhum aberto, em um novo.

- **Formatos:** MP3, M4A, AAC (LC), ALAC, WAV, OGG, Opus (os áudios do WhatsApp), FLAC, WebM, AIFF e CAF, além do áudio de vídeos MP4, MOV e MKV. AMR e WMA ainda não.
- **YouTube:** no botão de link, cole o endereço de um vídeo. O app baixa só o áudio, sem o vídeo. No primeiro uso, baixa também o yt-dlp e o Deno (cerca de 70 MB), que ficam em `%LOCALAPPDATA%\ars-et-labor\youtube`, sem instalar nada no sistema. Só no Windows de 64 bits, por enquanto. Os termos do YouTube restringem downloads: use vídeos seus ou que você tenha permissão para baixar.
- **Vários de uma vez:** entram em ordem, como uma gravação só, para cada pessoa ter um único número.
- **Tudo ou nada:** o projeto só muda no fim. Se um arquivo falhar ou você cancelar, nada é importado.
- **Cópia:** o projeto guarda o áudio em AAC, como uma gravação, então ↻ também funciona. Os originais não mudam.

## Ouvir a gravação

Acima do texto, o player toca o áudio do projeto e marca a palavra que está sendo dita. O texto rola junto e continua editável.

- **Velocidade:** de 0,5× a 3×, sem mudar o tom da voz.
- **Ir a um ponto:** arraste a barra ou, depois do primeiro play, clique numa palavra.
- **Rolar o texto** por conta própria solta a marcação; ela volta a guiar a tela quando a palavra aparece de novo ou quando você pula para outro ponto.
- **Primeira vez em cada áudio:** o app ouve a gravação para achar o tempo das palavras, cerca de 16 vezes mais rápido que a fala nos testes. O áudio já toca enquanto isso. Vale para projetos antigos e não muda nenhum texto.
- **Texto muito diferente do áudio:** nada é marcado, mas o áudio toca. Se foi a transcrição que saiu errada, use ↻.

### Cortar um trecho

Selecione um pedaço do texto e clique em **Cortar áudio**, que aparece ao lado da seleção, ou use o botão direito. O corte toca ali mesmo; se estiver bom, clique em **Salvar**.

- **Palavras inteiras:** uma palavra selecionada pela metade entra inteira. O app ouve os dois lados de cada corte possível e escolhe um ponto em que nenhuma palavra do trecho é partida. Na fala emendada, em que não há silêncio entre as palavras, pode sobrar um resto de som da vizinha, de centésimos de segundo.
- **Rápido:** o corte fica pronto em poucos segundos, seja qual for o tamanho da gravação. Se o áudio nunca tocou, o app antes localiza as palavras dele.
- **Formato:** M4A (AAC), cerca de oito vezes menor que WAV. O que você ouve antes de salvar é o mesmo áudio do arquivo.
- **Texto editado:** se uma das pontas difere do que foi dito, o app avisa para você conferir. O que você apagou do meio do texto continua no áudio.

## Onde ficam os arquivos

Cada projeto é uma pasta comum em `Documentos/Ars et Labor`:

- `audio.aac`: gravação original ou áudio importado (`audio-2.aac` em diante, se você continuar depois)
- `audio.tempos.json`: quando cada palavra é dita, criado na primeira vez que o áudio toca; pode ser apagado
- `transcricao.md`: o que foi dito
- `lapidado.md`: versão da LLM
- `*.anterior.md`, `*.anterior-2.md`...: versões guardadas sempre que uma etapa é refeita
- `ao-fundo.md`: conversas próximas e ruídos, separados da transcrição
- `projeto.json`: título, data, duração, modo e idioma

`ARS_ET_LABOR_HOME` e `ARS_ET_LABOR_MODELS` trocam as pastas de projetos e de modelos.

## Configurações

Além das contas das LLMs, descritas a seguir:

- **Projetos novos:** idioma e modo iniciais, também para os criados pelo MCP.
- **Microfone:** um aparelho fixo ou o padrão do sistema. Se o escolhido estiver desconectado, o app grava com o padrão.
- **O MCP pode gravar:** desligado, os clientes MCP leem, importam e lapidam, mas não abrem o microfone.
- **Lapidar:** vocabulário (nomes e termos que a LLM deve escrever certo), instruções de estilo e lapidar sozinho ao parar uma gravação, desligado de fábrica porque envia o texto para fora. O vocabulário e as instruções vão junto com o texto, e não mudam a transcrição.
- **Vozes:** ligar ou desligar a memória, e o quanto o app arrisca ao reconhecer.
- **Pasta dos projetos:** trocar não move nada; os projetos de antes voltam a aparecer se você voltar para a pasta.
- **Tema:** do sistema, claro ou escuro.
- **Atualizações:** procurar e baixar versões novas sozinho, ligado de fábrica.

Tudo fica em `config.json`, na pasta de dados do app (no Windows, `%LOCALAPPDATA%\ars-et-labor`), exceto as chaves de API. Se esse arquivo ficar ilegível, o app guarda uma cópia em `config-ilegivel.json` antes de sobrescrevê-lo.

## LLMs

O app usa as suas contas do Claude, do ChatGPT e do Gemini. Em **Configurações**, escolha a LLM padrão e como acessar cada uma:

| | Assinatura | Chave de API |
| --- | --- | --- |
| LLMs | Claude e ChatGPT | Claude, ChatGPT e Gemini |
| Como | CLIs oficiais já logados, `claude` e `codex`, inclusive os do WSL | API de cada empresa, pela biblioteca `genai` |
| Custo | o do seu plano | por uso, à parte |
| Segredo | o app não vê senha nem token | a chave fica no cofre de senhas do sistema |

Não há uma biblioteca única para a assinatura: a Anthropic não permite que outros programas usem o login do Claude diretamente, e a `genai` só trabalha com chaves.

## Servidor MCP

Com ele, o Claude e o ChatGPT usam o app por você. Clique em **MCP**, no topo da janela, para ligar.

- **Ligar** já cadastra o app no Claude Code e no Codex, no Windows e no WSL. Se um deles estiver aberto, comece uma conversa nova. Se você mudar o app de pasta, desligue e ligue de novo.
- **Ao lado do botão** aparece quem está conectado e o que está fazendo: "Claude Code: gravando".
- **Ao vivo:** quando um cliente começa a gravar, importar, refazer ou lapidar, a janela abre aquele projeto e mostra o texto chegando, o volume e o progresso. Se você estiver escrevendo em outro projeto, ela não sai dele, e a lista mostra onde o cliente está trabalhando. Para interromper pela janela, desligue o MCP.
- **Desligar** vale na hora: uma gravação em andamento para e é salva, uma importação ou transcrição sendo refeita é cancelada, e as ferramentas passam a responder que o MCP está desligado. O cadastro fica, então ligar de novo não exige reconectar.
- **Fechar o app** encerra o servidor e libera a memória dos modelos, mesmo com o cliente aberto. O que foi gravado é salvo antes, uma lapidação termina, e uma importação ou transcrição sendo refeita é cancelada. Ao abrir o app de novo, a posição do botão é a última, mas o cliente precisa reconectar: `/mcp` no Claude Code, ou uma conversa nova.

Outros clientes MCP podem usar o mesmo executável, por stdio, com o argumento `mcp`.

| Ferramenta | No app |
| --- | --- |
| `listar_projetos`, `ler_projeto` | lista de projetos, abas de texto e copiar |
| `escrever_texto` | editar o texto (guarda a versão anterior) |
| `gravar`, `parar` | botão do microfone; sem `projeto`, começa um novo |
| `importar_audios` | Importar; recebe caminhos completos, inclusive do WSL, ou links do YouTube, e `parar` cancela |
| `refazer_transcricao` | botão ↻; `parar` cancela |
| `lapidar` | Lapidar, com `claude`, `chatgpt` ou `gemini`; sem `llm`, usa a padrão |
| `estado` | texto ao vivo, progresso e avisos |
| `abrir_pasta` | abrir a pasta do projeto |

- **Modo:** `gravar`, `importar_audios` e `refazer_transcricao` aceitam `modo`: `ditado` ou `conversa` (`reuniao`, o nome antigo, continua valendo). Sem ele, vale o do projeto.
- **Idioma:** as mesmas ferramentas aceitam `idioma`: `pt`, `en`, `es`, `fr`, `de` ou `it`. Num projeto novo, sem ele, vale o de Configurações; o mesmo para `modo`.
- **Tarefas longas:** cada chamada responde em até uns 45 segundos. O que não terminou continua em segundo plano, e `estado` acompanha.
- **Microfone:** `gravar` abre o microfone de verdade. Deixe essa ferramenta pedindo confirmação no seu cliente. Se o cliente fechar, a gravação para e é salva; se ele matar o processo, o áudio gravado até ali fica na pasta.
- **Privacidade:** o que uma ferramenta devolve, inclusive a transcrição, vai para a LLM do cliente que a chamou.
- **Junto com o app:** os dois usam as mesmas pastas, e o app mostra as mudanças em cerca de um segundo enquanto houver um cliente conectado, ou quando a janela volta ao foco. Cada um carrega os próprios modelos na memória. Evite gravar ou refazer o mesmo projeto nos dois ao mesmo tempo.

## Código

- `crates/core`: captura, AAC, transcrição, LLMs e projetos em disco. Não depende da interface.
- `crates/app`: interface em GPUI, com [GPUI Kit](https://gpui-kit.com).
- `crates/mcp`: servidor MCP, embutido no app, com o SDK oficial em Rust (`rmcp`).

Uma etapa nova (gráfico, diagrama, vídeo) começa por uma variante em `Stage`, em `crates/core/src/project.rs`.

Para testar a transcrição sem microfone:

```
cargo run --release -p ars-core --example transcribe -- fala.wav --live
```

Com `--meeting`, usa o modo conversa; com `--switch`, começa como ditado e muda para conversa na metade:

```
cargo run --release -p ars-core --example transcribe -- conversa.wav --meeting
```

## Publicar uma versão

No Windows, pelo WSL ou pelo Git Bash, com o [GitHub CLI](https://cli.github.com) logado e o [Inno Setup](https://jrsoftware.org/isinfo.php), na branch `main` e sem nada por commitar:

```
installer/release.sh minor
```

Use `patch` para correções, `minor` para recursos novos ou um número, como `1.0.0`. O script:

1. compara com a tag anterior e pede ao Claude Code um rascunho das novidades, a partir dos commits e do que mudou neste README; sem ele, ou com `--sem-ia`, usa os títulos dos commits;
2. mostra o rascunho para você usar, editar ou refazer;
3. grava a versão nova e o `CHANGELOG.md`, que vai dentro do app, roda os testes e gera o instalador;
4. depois da sua confirmação, faz o commit e a tag, envia os dois e publica a versão com o instalador. A partir daí, os apps instalados a encontram.

Com `--ensaio`, para antes do passo 4 e desfaz o 3. Se o envio falhar no meio, `--continuar` o retoma.

## Decisões

- **Atualização:** o instalador baixado só é usado se a soma SHA-256 bater com a que o GitHub calculou. Isso protege contra um download corrompido ou trocado no caminho, não contra alguém que controle a conta do GitHub; para isso, faltaria assinar o executável. Só a cópia instalada se atualiza: um executável compilado à mão mostra o link da página.

- **Fala, em dois passos:** o Parakeet TDT 0.6B v3 mostra o texto ao vivo, e o Cohere Transcribe 2B (03-2026) revisa cada bloco de até uns 30 segundos em segundo plano. Os dois rodam na CPU, via sherpa-onnx, em int8. Em 20 frases do FLEURS pt-BR com ruído (5 dB), o erro por palavra foi de 8,5% no Parakeet e 7,2% no Cohere.
- **Contexto:** os modelos erram muito mais em trechos curtos, por isso a unidade de transcrição é o bloco, não a frase.
- **Ruído:** o som não passa por filtro. Nos testes, isolar a voz antes de transcrever (VoxLock) subiu o erro com música de 1,8% para 6,5% no Cohere. Em vez disso, no ditado, cada trecho é atribuído a alguém: só vai para "Ao fundo" se estiver 10 dB abaixo do volume habitual **e** a voz não parecer com nenhuma já aceita.
- **Quem falou:** numa conversa, ao parar, a gravação inteira é dividida em trechos de uma voz só (pyannote segmentation 3.0). Cada trecho ganha uma impressão vocal (CAM++) e um tom, medido por FFT, e os trechos parecidos são agrupados (`people.rs`). Com uma pessoa só, não há marcação. O Cohere não informa horários, então o texto dele é alinhado ao do Parakeet, que informa. Em 48 conversas montadas com 6 vozes do MLS que não serviram para o ajuste, de 1 a 5 pessoas, a contagem acertou em 42; o agrupamento anterior, em 32. A fala atribuída à pessoa errada caiu de 15% para 8%.
- **Trocar o modo no meio:** a gravação recomeça do zero no modo novo, porque o ditado já descartou vozes baixas. Para isso, o áudio de um ditado também fica na memória até parar, cerca de 230 MB por hora.
- **Impressão vocal:** um espectro médio por FFT confundiu pessoas em 11% a 17% das comparações; o CAM++, em 0,5%, melhor que outros sete modelos testados.
- **Vozes entre projetos:** a comparação usa a média das impressões vocais de cada gravação e exige semelhança de 0,5 (0,6 no cauteloso e 0,4 no ousado), acima dos 0,35 usados dentro de uma conversa. Esses limites ainda não foram medidos com muitas vozes; por isso o app só sugere (`voices.rs`).
- **Nomes:** saem do texto, por regras locais (`names.rs`), sem LLM.
- **Repetições:** o revisor às vezes trava ("não, não, não...") e engole o resto. Quando isso acontece, o bloco é dividido na maior pausa e revisado de novo.
- **Refazer:** o botão ↻ (Ctrl+Shift+R) transcreve de novo a partir do áudio original, para aproveitar modelos e regras mais novos. O texto só é trocado no fim, e nenhuma versão guardada é sobrescrita. Lapidar também pode ser repetido quando quiser.
- **Invenções:** o revisor pode criar frases a partir de ruído, então só vale quando concorda com o modelo ao vivo, ou quando este saiu do idioma do projeto.
- **Limites conhecidos:** alguém falando perto e alto entra no texto; se o vizinho falar antes de você, a voz dele é aceita; sem uma pausa entre você e o vizinho, as falas ficam no mesmo trecho; vozes parecidas podem ser juntadas.
- **Idioma:** o Cohere exige o idioma de antemão; o Parakeet o escolhe sozinho. A saída do Parakeet é conferida pelas palavras de ligação (`language.rs`), e o bloco que saiu do idioma fecha na primeira pausa, porque um bloco novo costuma voltar ao normal.
- **Embeddings:** não economizam tokens ao conversar com Claude ou ChatGPT, que só recebem texto. Servem para busca: com muitos projetos, dá para enviar só os trechos relevantes. Ficam para quando essa busca existir.
- **Importação:** o Symphonia lê os formatos, com o `symphonia-opus` para o Opus. Tudo em Rust, sem precisar do ffmpeg.
- **Conversa online:** o app ouve o que os programas tocam (*process loopback* do Windows), não um aparelho de som, então trocar de fone no meio não interrompe a gravação. As duas fontes são somadas no ritmo do relógio (`call.rs`): se uma para, a outra continua.
- **YouTube:** só o yt-dlp acompanha as mudanças do site, então ele é um programa à parte, e não código do app. O Deno, que ele usa para o YouTube, tem versão fixa. O yt-dlp não: quando um download falha e a cópia tem mais de um dia, o app baixa a versão mais nova e tenta de novo.
- **Tempo das palavras:** só o Parakeet informa horários, e o texto da tela é o do Cohere, corrigido ou lapidado. Por isso o player guarda o que o Parakeet ouviu e alinha a ele o texto do momento (`timing.rs`), sem gravar horários no texto. Entre duas palavras reconhecidas, as que não coincidem dividem o tempo por igual.
- **Cortes:** o horário do Parakeet erra até 0,4 s, e o ponto mais quieto muitas vezes fica dentro de uma palavra. Por isso `cut.rs` testa cortes a cada 30 ms em volta do horário e ouve cada lado: o corte fica onde a palavra de antes termina limpa e a de depois começa limpa. Em 21 trechos de fala sintética com horários conhecidos, 36 das 42 pontas ficaram a até 0,06 s do ponto certo, e a pior, a 0,12 s. Em 32 trechos ao acaso de dois projetos, conferidos com o Cohere, nenhuma palavra das pontas se perdeu. O M4A é montado em `m4a.rs` com os mesmos quadros AAC da prévia, sem codificar de novo, e marca onde o som começa para o atraso do codificador não tocar.
- **AAC:** o codificador é o FDK-AAC, da Fraunhofer. Reveja a licença e as patentes antes de distribuir o app comercialmente.

## Licença

[PolyForm Noncommercial 1.0.0](LICENSE): pode usar, compartilhar e adaptar de graça para fins não comerciais, como uso pessoal e estudo. O uso comercial não é permitido. Quem repassar o app deve incluir a licença e a linha de crédito do [NOTICE](NOTICE). As bibliotecas e os modelos de fala, baixados à parte, seguem as próprias licenças.
