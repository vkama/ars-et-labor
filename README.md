# Ars et Labor

App de desktop em que todo projeto começa com uma fala. Você grava, o texto aparece ao vivo, e uma LLM lapida o ditado: "pinta de azul... não, melhor, amarelo claro" vira "pinte de amarelo claro".

A transcrição roda inteira no computador. Só o botão **Lapidar** envia algo para fora: o texto da transcrição, para a LLM escolhida.

## Princípios

1. A intenção de quem fala com o app, uma ou mais pessoas, vem antes de tudo.
2. Fidelidade às palavras, com o português do Brasil guiando as escolhas.
3. Funciona em qualquer hardware. Aceleração é bônus.
4. Na dúvida, a fala é do operador. O que parece não ser para o app vai para "Ao fundo", nunca para o lixo.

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
| Ctrl+L | Lapidar |
| Ctrl+N | Novo projeto |
| Ctrl+B | Mostrar / esconder projetos |

## Onde ficam os arquivos

Cada projeto é uma pasta comum em `Documentos/Ars et Labor`:

- `audio.aac`: gravação original (`audio-2.aac` em diante, se você continuar depois)
- `transcricao.md`: o que foi dito
- `lapidado.md`: versão da LLM
- `*.anterior.md`, `*.anterior-2.md`...: versões guardadas sempre que uma etapa é refeita
- `ao-fundo.md`: conversas próximas e ruídos, separados da transcrição
- `projeto.json`: título, data e duração

`ARS_ET_LABOR_HOME` e `ARS_ET_LABOR_MODELS` trocam as pastas de projetos e de modelos.

## LLMs

O app usa a sua conta por meio dos CLIs oficiais, já logados: `claude` (Claude) e `codex` (ChatGPT). No Windows, ele também encontra os instalados no WSL. Nenhuma chave ou senha passa pelo app.

## Código

- `crates/core`: captura, AAC, transcrição, LLMs e projetos em disco. Não depende da interface.
- `crates/app`: interface em GPUI, com [GPUI Kit](https://gpui-kit.com).

Uma etapa nova (gráfico, diagrama, vídeo) começa por uma variante em `Stage`, em `crates/core/src/project.rs`.

Para testar a transcrição sem microfone:

```
cargo run --release -p ars-core --example transcribe -- fala.wav --live
```

## Decisões

- **Fala, em dois passos:** o Parakeet TDT 0.6B v3 mostra o texto ao vivo, e o Cohere Transcribe 2B (03-2026) revisa cada bloco de até uns 30 segundos em segundo plano. Os dois rodam na CPU, via sherpa-onnx, em int8. Em 20 frases do FLEURS pt-BR com ruído (5 dB), o erro por palavra foi de 8,5% no Parakeet e 7,2% no Cohere.
- **Contexto:** os modelos erram muito mais em trechos curtos, por isso a unidade de transcrição é o bloco, não a frase.
- **Ruído:** o som não passa por filtro. Nos testes, isolar a voz antes de transcrever (VoxLock) subiu o erro com música de 1,8% para 6,5% no Cohere. Em vez disso, cada trecho é atribuído a alguém: só vai para "Ao fundo" se estiver 10 dB abaixo do volume habitual **e** a voz não parecer com nenhuma já aceita.
- **Quem falou:** ao parar, a gravação inteira é separada por voz (pyannote segmentation 3.0 e CAM++), e cada frase vai para quem a disse: "Pessoa 1:", "Pessoa 2:". Com uma pessoa só, não há marcação. O Cohere não informa horários, então o texto dele é alinhado ao do Parakeet, que informa. Em conversas montadas com o FLEURS (8 de cada tipo, voz masculina e feminina), uma pessoa nunca virou duas; com duas, a contagem acertou em 7 de 8, e em 5 de 8 com música.
- **Repetições:** o revisor às vezes trava ("não, não, não...") e engole o resto. Quando isso acontece, o bloco é dividido na maior pausa e revisado de novo.
- **Refazer:** o botão ↻ (Ctrl+Shift+R) transcreve de novo a partir do áudio original, para aproveitar modelos e regras mais novos. O texto só é trocado no fim, e nenhuma versão guardada é sobrescrita. Lapidar também pode ser repetido quando quiser.
- **Invenções:** o revisor pode criar frases a partir de ruído, então só vale quando concorda com o modelo ao vivo.
- **Limites conhecidos:** alguém falando perto e alto entra no texto; se o vizinho falar antes de você, a voz dele é aceita; sem uma pausa entre você e o vizinho, as falas ficam no mesmo trecho; vozes parecidas podem ser juntadas; a numeração das pessoas recomeça a cada gravação.
- **Idioma:** o Cohere exige o idioma de antemão, e hoje ele é fixo em português (`LANGUAGE`, em `speech.rs`).
- **Embeddings:** não economizam tokens ao conversar com Claude ou ChatGPT, que só recebem texto. Servem para busca: com muitos projetos, dá para enviar só os trechos relevantes. Ficam para quando essa busca existir.
- **AAC:** o codificador é o FDK-AAC, da Fraunhofer. Reveja a licença e as patentes antes de distribuir o app comercialmente.

## Licença

[CC BY-NC 4.0](LICENSE): pode usar, compartilhar e adaptar, com crédito e sem fins comerciais. As bibliotecas e os modelos de fala, baixados à parte, seguem as próprias licenças.
