# Retomar o protótipo de diagramas

Estado em 27/12/2026, na branch `prototipo-diagramas`. Este arquivo é só para continuar o trabalho em outro computador; apague-o antes do merge.

Para continuar com o Claude, abra a pasta clonada no Claude Code e peça: "leia o RETOMAR.md e continue de onde parou".

## Abrir no computador novo

Precisa de Windows, [Git](https://git-scm.com), [Rust](https://rustup.rs) estável (o último usado foi o 1.101) e o Visual Studio Build Tools com C++.

Se já houver ali uma cópia antiga do projeto, não use `git pull` nela: o histórico foi reescrito. Clone de novo, em outra pasta:

```
git clone -b prototipo-diagramas https://github.com/vkama/ars-et-labor
```

```
cd ars-et-labor
```

Antes do primeiro commit, confira se aparecem o nome e o e-mail certos. Se não, ajuste com `git config user.name` e `git config user.email`:

```
git config user.name; git config user.email
```

Gere a planilha fictícia, o PDF, o DXF e as imagens das folhas, que não vão no git:

```
cargo run -p ars-diagram --target-dir target/prototipo --example gerar -- target/prototipo/exemplo
```

Abra só a tela dos diagramas. Ela não baixa nem carrega os modelos de fala:

```
cargo run --release -p ars-et-labor --target-dir target/prototipo -- diagramas target/prototipo/exemplo/quadro-ficticio.xlsx
```

A primeira compilação é a demorada. O app completo (`cargo run --release`) baixa os modelos de fala na primeira vez, como diz o README. Projetos de fala, vozes e configurações também não estão no git e ficam no computador antigo.

Testes:

```
cargo test -p ars-diagram --target-dir target/prototipo
```

`--target-dir target/prototipo` evita conflito com o `target/release/ars-et-labor.exe`, que costuma estar em uso pelos clientes MCP.

## O que está pronto

- **Entrada:** Excel (xls, xlsx) e CSV, várias fontes juntas. As tabelas são reconhecidas pelos cabeçalhos.
- **Unifilar** do quadro, com correntes, queda de tensão e conferências.
- **Partida direta e estrela-triângulo:** folhas de força e de comando de cada motor.
- **Conferência:** o circuito é simulado em todas as combinações de botões e proteções, e o desenho é relido pela geometria e comparado com a lista de ligações.
- **Memória de cálculo**, com a célula de onde veio cada dado.
- **Saída:** PDF e DXF (R12, 1 unidade = 1 mm, camadas separadas, símbolos em blocos).
- **Tela:** zoom, arraste, dados de cada componente e simulação com o mouse. Na estrela-triângulo, segure S3 e espere 6 s. A aba "3D (teste)" é só uma medição do que o gpui aguenta.

## Decisões

- A IA não faz contas. Todo número sai do cálculo em Rust, com unidades.
- O diagrama é uma visão de uma lista única de componentes e ligações, e cada valor guarda a sua origem.
- Fontes que discordam são mostradas. O app não escolhe, e dado que falta é pedido, não suposto.
- Fundo do diagrama sempre branco, inclusive na tela.
- Valores inventados aparecem marcados como fictícios.
- Não afirmar conformidade com normas sem conferir.
- Trabalhar em branch, com merge depois, se der certo.

Escolhas técnicas ainda não confirmadas pelo dono do projeto:

- O contator triângulo é ligado antes do de rede. Rede, triângulo e relé térmico ficam com Ib/√3, e a estrela com Ib/3, sem folga.
- Em triângulo: U1-W2 em L1, V1-U2 em L2, W1-V2 em L3.
- Sem a coluna "Partida", o motor é tratado como partida direta.

## Perguntas em aberto

1. As folhas 4 e 5 (estrela-triângulo) estão como você costuma desenhar?
2. O DXF abre bem no AutoCAD? Só foi testado em outro leitor.
3. O comando é em 220 V, como suposto, ou em 24 V?

## O que falta

- Conferir os símbolos com a IEC 60617 e os critérios com a NBR 5410.
- Testar a página "Diagramas" dentro da janela principal; até agora só a janela separada foi testada.
- Corrente de partida, pausa na troca de estrela para triângulo, e os seis cabos entre a chave e o motor.
- Ler Google Sheets, PDF e Word.
- Template do relatório e gráficos. Ainda não existe template nem relatório de modelo.

## Onde está o código

Em `crates/diagram/src`:

| Arquivo | O que faz |
| --- | --- |
| `source.rs`, `units.rs` | leem as planilhas e as grandezas |
| `panel.rs` | interpreta quadro, circuitos e motores |
| `calc.rs` | contas e conferências |
| `netlist.rs` | lista de ligações e simulação |
| `single_line.rs`, `starter.rs`, `star_delta.rs` | unifilar, partida direta e estrela-triângulo |
| `sheet.rs`, `symbols.rs` | folha, símbolos e releitura do desenho |
| `report.rs`, `export.rs`, `dxf.rs` | conjunto de folhas, PDF e DXF |

A tela fica em `crates/app/src/diagrams.rs` e `crates/app/src/diagrams/`. Os testes, em `crates/diagram/tests/panel.rs`.

Limites do gpui 0.3 no Windows: não há profundidade, shader próprio nem view nativa. Pintando polígonos, manteve 144 FPS até uns 20 mil triângulos numa RTX 3090, e 56 FPS com 49 mil.
