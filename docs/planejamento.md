# Planejamento das próximas versões

Escrito em 19/12/2026, depois da versão 1.0.0. É uma intenção, não uma promessa: a ordem pode mudar e o desenvolvimento pode parar.

**Ordem:** primeiro fazer mais jogos funcionarem, depois aceitar mais formatos, depois dar mais controle.

**Em todas as versões:** o foco é desempenho e facilidade de uso. O caminho mais comum continua sendo escolher, tocar em Extrair e esperar.

Cada item ganha o próprio desenho em `docs/superpowers/specs/` e o próprio plano em `docs/superpowers/plans/` antes do código.

## 1.1: mais jogos e menos toques

Código pronto em 19/12/2026. Romfs esparso e comprimido ainda esperam prova com jogo real.

- [x] **Reconhecer os arquivos sozinho.** A pessoa escolhe uma pasta e o app separa ROM base, update e DLCs pelo conteúdo, não pelo nome do arquivo. Com mais de um jogo na pasta, ela escolhe qual. A escolha manual continua existindo.
- [x] **Mostrar nome e ícone do jogo** antes de extrair, lidos do próprio arquivo. O app já recusa update e DLC de outro jogo; isto deixa ver o engano antes de começar.
- [x] **Romfs comprimido e esparso.** O esparso precisa do update junto: os trechos que faltam na base só vêm nele.
- [x] **Botão "Copiar erro"**, com a mensagem, a versão do app, o modelo do aparelho e a versão do Android. Nunca inclui keys, nem as pastas dos caminhos.

Falta de jogo real para testar:

- Update com criptografia do tipo 6 (`AesCtrExSkipLayerHash`), hoje recusado.
- Tabela de relocação lida pela camada AES-CTR-EX, quando não há camada de hash dos metadados.

Esses dois só entram quando aparecer um jogo que precise deles.

## 1.2: NSZ e XCZ

- [ ] **Abrir `.nsz` e `.xcz`** como ROM base, update e DLC.

**Cuidado principal:** aplicar o update exige pular de um ponto a outro do arquivo. NSZ comprimido em blocos permite isso. O comprimido de uma vez só pode ser lido do começo ao fim; nesse caso o app teria de descompactar antes, com mais tempo e espaço. A decisão fica para o desenho da 1.2, com medidas no celular.

## 1.3: controle e desempenho

- [ ] **Medir no celular antes de otimizar:** leitura, criptografia e gravação em separado. A gravação em outra thread, da 1.0.0, só foi medida no PC.
- [ ] **Escolher o que extrair:** só `exefs`, só `romfs` ou algumas pastas.
- [ ] **Conferir os hashes do jogo**, opcional e desligado por padrão, porque deixa a extração mais lenta.
- [ ] **Fila de jogos**, um depois do outro.

## Visual, aos poucos

Entra junto com as versões acima, sem atrasar nenhuma:

- [ ] Cores do próprio Android e tema escuro revisado.
- [ ] Inglês, além do português.
- [ ] Letras grandes sem quebrar a tela.

## Fora do plano

- Baixar ou indicar jogos e keys.
- Remontar NSP ou editar os arquivos extraídos.
- Muitas opções de tema.
