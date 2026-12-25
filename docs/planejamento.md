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

Código pronto em 19/12/2026. Testado no celular com `.nsz` e `.xcz` reais em 25/12/2026.

- [x] **Abrir `.nsz` e `.xcz`** como ROM base, update e DLC.

**Como ficou:** o NSZ comprimido em blocos é lido direto, em qualquer ponto. O comprimido de uma vez só (*solid*) é descompactado antes, numa pasta provisória que o app apaga no fim.

Medido no PC com 264 MiB: NSP 285 MiB/s, NSZ em blocos 165 MiB/s, NSZ *solid* 105 MiB/s. No celular, fica para a 1.3.

## 1.3: controle e desempenho

Código pronto em 19/12/2026 e testado no celular em 20/12/2026. Falta só medir a velocidade.

- [ ] **Medir no celular antes de otimizar.** O app já mostra, no fim, o tempo de ler, decifrar, gravar e criar arquivos; falta anotar e comparar. A gravação em outra thread, da 1.0.0, só foi medida no PC.
- [x] **Escolher o que extrair:** só `exefs`, só `romfs` ou algumas pastas.
- [x] **Conferir os hashes do jogo**, opcional e desligado por padrão, porque deixa a extração mais lenta.
- [x] **Fila de jogos**, um depois do outro.

## 1.4: nome e inglês

Código pronto e testado no celular em 25/12/2026.

- [x] **Nome novo:** de UnromFS para Unrom.
- [x] **Inglês**, além do português, conforme o idioma do aparelho. O README também tem versão em inglês; o CLI e os outros documentos continuam em português.

## Visual, aos poucos

Entra junto com as versões acima, sem atrasar nenhuma:

- [x] Cores do próprio Android e tema escuro sem clarão ao abrir.
- [ ] Letras grandes sem quebrar a tela.

## Fora do plano

- Baixar ou indicar jogos e keys.
- Remontar NSP ou editar os arquivos extraídos.
- Muitas opções de tema.
