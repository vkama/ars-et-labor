# Ars et Labor

App de desktop em que todo projeto começa com uma fala. Você grava, o texto aparece ao vivo, e uma LLM lapida o ditado: "pinta de azul... não, melhor, amarelo claro" vira "pinte de amarelo claro".

A transcrição roda inteira no computador. Só o botão **Lapidar** envia algo para fora: o texto da transcrição, para a LLM escolhida.

## Rodar

No Windows, com [Rust](https://rustup.rs) e o Visual Studio Build Tools (C++):

```
cargo run --release
```

Na primeira vez, o app baixa o modelo de fala (cerca de 490 MB).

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
- `lapidado.md`: versão da LLM (a anterior fica em `lapidado.anterior.md`)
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

- **Fala:** Parakeet TDT 0.6B v3 (int8) via sherpa-onnx. Não é um modelo de streaming; o texto ao vivo vem de transcrever de novo, a cada meio segundo, a frase em andamento.
- **Embeddings:** não economizam tokens ao conversar com Claude ou ChatGPT, que só recebem texto. Servem para busca: com muitos projetos, dá para enviar só os trechos relevantes. Ficam para quando essa busca existir.
- **AAC:** o codificador é o FDK-AAC, da Fraunhofer. Reveja a licença e as patentes antes de distribuir o app comercialmente.
