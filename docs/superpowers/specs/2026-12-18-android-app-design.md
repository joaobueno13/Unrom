# Fase 4: app Android — design

**Status:** desenho aprovado pelo usuário em 2026-12-18; este documento o detalha. Itens marcados **(nosso)** são escolhas de quem escreveu, não pedidos do usuário.

## Intenção
App Android simples e rápido que extrai `romfs/` e `exefs/` dos dumps `.nsp`/`.xci` do próprio usuário, com update e DLCs. As keys são trazidas pelo usuário. Distribuído como APK no GitHub, fora da Play Store. O core Rust das Fases 1–3 faz o trabalho; o app é uma casca fina.

## Objetivos
- Uma tela: escolher ROM, update, DLCs e saída; escolher o modo; extrair; ver progresso; cancelar.
- A extração continua com a tela apagada ou o app em segundo plano.
- Nenhum resultado parcial passa por completo, e nada do usuário é apagado.

## Fora do escopo
NSZ/XCZ, romfs comprimido ou esparso, saída por SAF/nuvem, fila de jogos, histórico, outros idiomas, APK assinado e publicação, ajuste de buffer/threads (Fase 5).

## O que nunca pode acontecer
- Keys no log, em mensagem de erro, no APK, no backup do Android ou no repositório.
- Apagar ou sobrescrever arquivos que já estavam na pasta de saída.
- O app fechar sozinho por causa de um arquivo malformado.

## Restrições
- Android 11 (API 30) ou mais novo; `targetSdk`/`compileSdk` 37, o SDK instalado. Antes do 11 a permissão é outra e não dá para gravar no cartão SD por caminho.
- ABIs: `arm64-v8a` no release; `x86_64` só no debug, para o emulador.
- Textos em português, em `strings.xml`.
- Id do app **(nosso)**: `dev.unromfs.extractor`. Não pode mudar depois do primeiro lançamento.
- Versões de AGP, Kotlin, Compose e Gradle: estáveis mais novas que suportem o SDK 37, fixadas no plano.

## Abordagens
1. **JNI com a crate `jni` (escolhida):** poucas funções escritas à mão; recebe arquivos já abertos (fd).
2. Rodar a CLI como processo dentro do app: não precisa de JNI e isola falhas, mas só aceita caminhos, e um arquivo escolhido em Downloads pode não ter caminho.
3. UniFFI: gera a ponte, mas traz dependências e um passo de build para quatro funções.

Arquitetura do app **(nosso)**: um módulo Gradle, sem as camadas domain/data nem injeção de dependência. É uma tela, sem banco nem rede.

## Tela
```
UnromFS
Keys        prod.keys ok · title.keys ok   [Trocar]
[ROM base ]   jogo.nsp
[Update   ]   update.nsp                        x
[DLCs     ]   dlc1.nsp, dlc2.nsp                x
[Saída    ]   /storage/emulated/0/Download/unromfs
[ ] Juntar DLCs no mesmo romfs
[        EXTRAIR        ]
██████░░░░  58% · 3,1 de 5,4 GB · 92 MB/s  [Cancelar]
Log: avisos e erros
```
- Extrair só habilita com `prod.keys`, ROM e saída escolhidos. Durante a extração, os controles de escolha ficam desabilitados.
- Enquanto o core abre e valida os arquivos, antes do total ser conhecido: barra indeterminada e "Verificando arquivos…".
- Trocar a ROM não limpa as outras escolhas. Update e DLCs têm botão de limpar. Escolher DLCs de novo substitui a lista. O seletor do Android não garante ordem, então o app ordena as DLCs por nome de arquivo e mostra os nomes nessa ordem **(nosso)**; no modo C, a última vence.
- Fim com sucesso: quantidade de arquivos, tamanho, tempo e velocidade média, mais os avisos.
- Material 3, claro/escuro do sistema. Botões com rótulo de acessibilidade; o progresso é anunciado.
- As escolhas sobrevivem à rotação, mas não ao processo ser morto.

## Keys
- `prod.keys` obrigatória, `title.keys` opcional. O usuário escolhe cada uma num seletor; o tipo é definido pelo botão, não pelo nome do arquivo.
- O conteúdo é validado pelo core antes de ser guardado: precisa ser lido sem erro, e `prod.keys` precisa ter ou derivar `header_key`. Se for inválido, a cópia anterior continua.
- Guardadas em `filesDir`, com `allowBackup="false"` e regras de extração de dados que excluem tudo. "Trocar" permite substituir as duas e remover `title.keys`.
- Arquivo de key maior que 4 MiB é recusado sem ser lido inteiro **(nosso)**.

## Arquivos de entrada
- Seletor do sistema (`OpenDocument`, `OpenMultipleDocuments`), qualquer tipo; o core reconhece NSP/XCI pelo conteúdo.
- O app abre o `ParcelFileDescriptor` e entrega o fd ao Rust, que passa a ser o dono e o fecha em qualquer caso. Se algum arquivo falhar ao abrir, os já abertos são fechados.
- Arquivo sem tamanho conhecido (pipe de nuvem) dá erro: "baixe o arquivo para o aparelho primeiro".
- As mensagens usam o nome de exibição do arquivo.

## Pasta de saída
- `OpenDocumentTree`, convertida em caminho real. Só o provedor `com.android.externalstorage.documents`: `primary:x` → `/storage/emulated/0/x`; `XXXX-XXXX:x` → `/storage/XXXX-XXXX/x`. Qualquer outro provedor dá erro pedindo uma pasta da memória interna ou do cartão SD.
- O Android não deixa escolher a raiz nem `Download` em si; a tela orienta a criar uma subpasta.
- Sem "acesso a todos os arquivos", tocar em Extrair explica o motivo e abre a tela de configuração certa. Ao voltar, o usuário toca em Extrair de novo.

## Mudanças no core
- `Input { name, file: SubFile }` substitui os `PathBuf` de entrada do `Job`; `Input::open(path)` atende a CLI.
- `extract` recebe um callback de progresso `(bytes gravados, total)` que pode mandar parar. É chamado pelo menos uma vez antes de gravar e a cada bloco de 4 MiB ou arquivo. Parar gera um erro distinguível, "cancelado".
- `Job.free_space: Option<u64>`: se o total é maior, erro com os dois valores antes de gravar. A CLI passa `None`.
- **Saída provisória:** tudo é gravado em `out/unromfs-incompleto/` e só no fim `exefs`, `dlc` e `romfs` são movidos para `out`, depois de checar de novo que não existem lá. Falha ou cancelamento apaga só `unromfs-incompleto`. Se o processo for morto, a pasta que sobra diz pelo nome que está incompleta, e a próxima extração na mesma saída a apaga antes de começar. Vale também para a CLI. Se a limpeza ou a mudança de nome falhar, o erro diz o que sobrou.
- `Stats` ganha `bundled_update`: a ROM contém um update que não foi pedido. App e CLI avisam.
- O aviso de arquivo repetido deixa de culpar uma DLC: "havia mais de um; ficou o último".
- Mensagens de erro que ainda estão em inglês passam para o português.
- `panic = "abort"` sai do perfil release, para a ponte poder capturar panics.

## Ponte (`jni/`, crate `unromfs-jni`, biblioteca `unromfs`)
- `checkKeys(prod, title)`: lança exceção se forem inválidas.
- `extract(...)`: bloqueia; recebe fds, nomes, textos das keys, saída, modo e espaço livre. Devolve arquivos, bytes, repetidos e `bundled_update`. Falha vira `IOException` com a mensagem do core; cancelamento vira `CancellationException`.
- `progress()`: bytes gravados e total, lidos de contadores atômicos. O app consulta algumas vezes por segundo, então o Rust nunca chama o Kotlin no meio da gravação.
- `cancel()`.
- Uma extração por vez; uma segunda chamada dá erro. Todo panic é capturado e vira `IOException` genérica.
- AES por hardware: `--cfg aes_armv8` no alvo `aarch64-linux-android`, confirmado procurando instruções `aese` na `.so`.
- Uma task do Gradle chama `cargo ndk` antes de empacotar. Faltando ferramenta, o build falha com mensagem clara.

## Serviço
- Foreground service do tipo `dataSync`, iniciado pela tela, com notificação de progresso e ação Cancelar. Segura um wake lock parcial só durante a extração.
- O estado fica em um `StateFlow` do processo: parado, verificando, extraindo, concluído, cancelado ou erro. A tela só observa; pode fechar e reabrir sem perder a extração.
- `POST_NOTIFICATIONS` (API 33+) é pedida no primeiro Extrair. Negar não impede a extração.
- O limite de tempo do sistema (API 35+) cancela com mensagem própria.
- Se o processo for morto, sobra só `unromfs-incompleto/`, apagada na próxima extração na mesma saída.

## Testes
- Core com TDD: progresso monotônico até o total, cancelamento e erro no meio não deixam nada na saída, sobra de uma execução morta é apagada, `romfs` criado por outro durante a extração não é tocado, espaço insuficiente não grava nada, `bundled_update`.
- Kotlin na JVM: conversão da pasta em caminho, formatação, regra de habilitar Extrair.
- Instrumentado nos emuladores API 37 e API 30 (imagem `system-images;android-30;default;x86_64`, 645 MiB, a instalar com o sim do usuário): modos A e C com NSPs sintéticos, conferindo conteúdo; cancelar; keys inválidas; arquivo corrompido vira erro e o app segue vivo.
- NSPs sintéticos gerados por um teste Rust ignorado e guardados como assets do teste, sem dados reais.
- Manual no emulador: fluxo completo, rotação e tela apagada durante a extração.
- Com dumps reais e em aparelho real: feito pelo usuário, Fase 5. Até lá, a biblioteca arm64 só é compilada e inspecionada, nunca executada, e o cartão SD não é testado.

## Para decidir antes do primeiro lançamento
O Google começou em 30/09/2026 a verificação de desenvolvedores no Brasil. Pelo FAQ dele, APK instalado direto ainda não é afetado; a expansão global vem "em 2027 e depois". Registrar liga o id do app à chave de assinatura: conta completa custa US$ 25 e pede documento; a limitada é grátis e vai até 50 aparelhos. Sem registro, o usuário final precisará do "fluxo avançado" do Android ou de ADB. Não muda nada nesta fase. Fonte: developer.android.com/developer-verification/guides/faq.

## Pronto quando
`./gradlew assembleDebug` gera o APK a partir do repositório com as ferramentas instaladas, os testes acima passam, e a extração no emulador produz os mesmos arquivos que a CLI no PC.
