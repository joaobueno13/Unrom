# ERSA

App Android que extrai as pastas `romfs` e `exefs` de arquivos `.nsp` e `.xci`, com update e DLCs. Funciona sem internet.

O ERSA não traz nem baixa jogos ou keys. Ele é para dumps feitos por você, dos jogos que você tem, com as keys do seu próprio console. Projeto independente, sem ligação com a Nintendo.

## Instalar

Precisa de Android 11 ou mais novo, em aparelho de 64 bits (`arm64-v8a`).

1. Baixe o `.apk` da página de versões do projeto e abra no celular.
2. Se o Android pedir, permita instalar apps dessa fonte.
3. Ao abrir, ative **Acesso a todos os arquivos**. O app lê os jogos e grava milhares de arquivos direto nas pastas do aparelho, e o Android exige essa permissão para isso.

## Usar

1. Escolha `prod.keys` e, se o jogo precisar, `title.keys`. Elas ficam guardadas só dentro do app.
2. Escolha a **ROM base**. **Update** e **DLCs** são opcionais.
3. Em **Saída**, crie ou escolha uma subpasta.
4. Toque em **Extrair**. Pode apagar a tela ou sair do app; o progresso fica na notificação.

| Opção "Juntar DLCs no mesmo romfs" | Resultado |
|---|---|
| Desligada | `exefs/` e `romfs/` com o update aplicado, e `dlc/<id>/romfs/` para cada DLC |
| Ligada | `exefs/` e um só `romfs/` com jogo, update e DLCs; em arquivo repetido, fica o último |

Enquanto extrai, tudo fica em `ersa-incompleto/`, e só vai para o lugar final quando termina. O app não grava por cima de `romfs`, `exefs` ou `dlc` que já existam na saída.

## Limites

- Não abre `.nsz` nem `.xcz`.
- Não extrai jogos com romfs comprimido ou esparso; nesses casos mostra um erro.
- Não confere os hashes do jogo: um dump com defeito pode gerar arquivos com defeito.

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
| `cli/` | o mesmo extrator para o PC: `cargo run --release -p ersa-cli` |
| `jni/` | ponte entre o core e o app |
| `android/` | o app, em Kotlin e Compose |

### APK de lançamento

O projeto não guarda chave nem senha. Os comandos são para o PowerShell, na raiz do projeto.

Criar a chave, uma única vez. Guarde cópias dela e da senha: sem as duas, não dá para atualizar o app de quem já instalou.

```powershell
& "$env:JAVA_HOME\bin\keytool.exe" -genkeypair -keystore "$HOME\ersa-release.jks" -alias ersa -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=ERSA"
```

Gerar e assinar; a senha é pedida no terminal:

```powershell
android\gradlew.bat -p android assembleRelease
```

```powershell
& "$env:ANDROID_HOME\build-tools\36.0.0\apksigner.bat" sign --ks "$HOME\ersa-release.jks" --out ersa-1.0.0.apk android\app\build\outputs\apk\release\app-release-unsigned.apk
```

## Licença

[MIT](LICENSE). As licenças das bibliotecas usadas estão em [licenses.txt](android/app/src/main/assets/licenses.txt). Os formatos foram implementados com base no [hactool](https://github.com/SciresM/hactool) e na documentação do [Switchbrew](https://switchbrew.org/wiki/NCA).
