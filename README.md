# Unrom

**Português** · [English](README.en.md)

App Android que extrai as pastas `romfs` e `exefs` de arquivos `.nsp`, `.xci`, `.nsz` e `.xcz` do Nintendo Switch, com update e DLCs. Funciona sem internet, em português e em inglês, conforme o idioma do aparelho.

> [!IMPORTANT]
> **Traga as suas próprias ROMs e keys.** O Unrom não inclui, não baixa e não indica onde conseguir jogos ou keys. Ele é para dumps feitos por você, dos jogos que você comprou, com as keys do seu próprio console. Pedidos de jogos, keys ou links serão fechados.

## Sobre o projeto

- **Feito quase 100% com IA.** O código, os testes e os textos foram escritos quase todos pelo Claude, da Anthropic. Eu decidi o que o app deveria fazer e testei no meu celular.
- **Nasceu da curiosidade.** Publiquei porque pode ajudar outras pessoas.
- **Ainda não está completo.** Foi testado com poucos jogos e em um só aparelho. Alguns jogos podem falhar; veja os [limites](#limites).
- **Sem promessa de continuação.** Você pode [relatar erros](#relatar-erros), mas não é certo que eles serão corrigidos nem que o app continuará sendo desenvolvido. A licença permite que você faça a sua própria versão.

## Instalar

Precisa de Android 11 ou mais novo, em aparelho de 64 bits (`arm64-v8a`).

1. Baixe o `.apk` da [versão mais nova](https://github.com/joaobueno13/Unrom/releases/latest) e abra no celular.
2. Se o Android pedir, permita instalar apps dessa fonte.
3. Ao abrir, ative **Acesso a todos os arquivos**. O app lê os jogos e grava milhares de arquivos direto nas pastas do aparelho, e o Android exige essa permissão para isso.

## Usar

1. Escolha `prod.keys` e, se o jogo precisar, `title.keys`. Elas ficam guardadas só dentro do app.
2. Toque em **Pasta do jogo** e use a pasta onde estão os arquivos. O app acha a ROM, o update mais novo e as DLCs, e mostra o nome e o ícone do jogo. Se preferir, escolha cada arquivo à mão; só a **ROM base** é obrigatória.
3. Em **Saída**, crie ou escolha uma subpasta.
4. Se quiser, abra **Mais opções** para extrair só uma parte ou conferir o dump antes.
5. Toque em **Extrair**. Pode apagar a tela ou sair do app; o progresso fica na notificação.

| Opção "Juntar DLCs no mesmo romfs" | Resultado |
|---|---|
| Desligada | `exefs/` e `romfs/` com o update aplicado, e `dlc/<id>/romfs/` para cada DLC |
| Ligada | `exefs/` e um só `romfs/` com jogo, update e DLCs; em arquivo repetido, fica o último |

**Mais opções**

- **exefs e romfs:** extraia os dois ou só um deles.
- **Pastas do romfs:** escolha quais pastas quer. Vale também para as DLCs.
- **Conferir os arquivos:** antes de extrair, lê por inteiro os arquivos internos que vai usar e compara com o hash que vem no nome de cada um. Deixa mais lento.

**Vários jogos:** se a pasta tiver mais de um, marque os que quiser. Eles são extraídos um depois do outro, cada um na sua subpasta. Se um falhar, os outros continuam.

Enquanto extrai, tudo fica em `unrom-partial/`, e só vai para o lugar final quando termina. O app não grava por cima de `romfs`, `exefs` ou `dlc` que já existam na saída.

## Limites

- Alguns `.nsz` e `.xcz` (os do tipo *solid*) precisam ser descompactados antes. O app faz isso sozinho, mas leva mais tempo e usa, durante a extração, um espaço extra do tamanho do jogo.
- Algumas ROMs (romfs esparso) vêm sem os trechos que o update substitui. Elas só extraem junto com o update; sem ele, o app avisa.
- `.nsz` e `.xcz` já funcionaram com jogos reais, mas em poucos testes. Romfs comprimido e romfs esparso foram testados só com arquivos artificiais, feitos a partir da documentação do formato.
- Procura jogos na pasta escolhida e nas que estão direto dentro dela, não mais fundo.
- Sem a opção de conferir, um dump com defeito pode gerar arquivos com defeito.
- Nos `.nsz` e `.xcz` do tipo *solid*, não dá para escolher as pastas.

## Próximas versões

O próximo passo é medir a velocidade no celular para saber o que vale acelerar, e cuidar do visual. É uma intenção, não uma promessa; os detalhes estão no [planejamento](docs/planejamento.md).

## Relatar erros

[Abra uma *issue*](https://github.com/joaobueno13/Unrom/issues/new/choose) no GitHub com:

- o texto do botão **Copiar erro**, que já traz a mensagem, a versão do app, o aparelho e a versão do Android, sem as suas pastas;
- o formato do arquivo (`.nsp`, `.xci`, `.nsz` ou `.xcz`) e se usou update ou DLCs.

**Nunca envie** keys, ROMs, arquivos extraídos dos jogos ou links para eles.

## Compilar

Ferramentas: Rust com os alvos `aarch64-linux-android` e `x86_64-linux-android`, `cargo-ndk`, Android SDK 37, build-tools 36.0.0, NDK 30.0.16248370 e um JDK (o do Android Studio serve). As variáveis `JAVA_HOME` e `ANDROID_HOME` precisam apontar para o JDK e o SDK.

```
cargo test
cd android
./gradlew assembleDebug
```

| Pasta | O que é |
|---|---|
| `core/` | leitura dos formatos, criptografia e extração, em Rust |
| `cli/` | o mesmo extrator para o PC: `cargo run --release -p unrom-cli` |
| `jni/` | ponte entre o core e o app |
| `android/` | o app, em Kotlin e Compose |

### APK de lançamento

O projeto não guarda chave nem senha. Os comandos são para o PowerShell, na raiz do projeto.

Criar a chave, uma única vez. Guarde cópias dela e da senha: sem as duas, não dá para atualizar o app de quem já instalou.

```powershell
& "$env:JAVA_HOME\bin\keytool.exe" -genkeypair -keystore "$HOME\unrom-release.jks" -alias unrom -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Unrom"
```

Gerar e assinar; a senha é pedida no terminal:

```powershell
android\gradlew.bat -p android assembleRelease
```

```powershell
& "$env:ANDROID_HOME\build-tools\36.0.0\apksigner.bat" sign --ks "$HOME\unrom-release.jks" --out unrom-1.4.0.apk android\app\build\outputs\apk\release\app-release-unsigned.apk
```

## Aviso legal

Projeto independente e sem fins lucrativos, sem ligação com a Nintendo nem aprovação dela. Nintendo Switch é marca da Nintendo, citada aqui só para dizer com quais arquivos o app funciona. As regras sobre copiar jogos e abrir arquivos protegidos mudam de país para país: confira as do seu. Não distribua os arquivos extraídos; eles continuam pertencendo aos donos do jogo.

## Licença

[MIT](LICENSE), só para o código deste projeto. O app é fornecido como está, sem garantia. As licenças das bibliotecas usadas estão em [licenses.txt](android/app/src/main/assets/licenses.txt). Os formatos foram implementados com base no [hactool](https://github.com/SciresM/hactool), no comportamento do [Atmosphère](https://github.com/Atmosphere-NX/Atmosphere) e na documentação do [Switchbrew](https://switchbrew.org/wiki/NCA); o NSZ, no [nsz](https://github.com/nicoboss/nsz).
