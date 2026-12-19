# App Android Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** um APK com uma tela que extrai romfs/exefs no aparelho usando o core Rust.

**Architecture:** o core ganha entrada por arquivo aberto, progresso, cancelamento e saída provisória. `jni/` expõe quatro funções. `android/` é um módulo só: um foreground service roda a extração e publica o estado num `StateFlow`; a tela Compose observa.

**Tech Stack:** Rust 2024, crate `jni` 0.22, cargo-ndk 4.1.2, NDK 30.0.16248370, AGP 9.5.3, Kotlin 2.5.0, Gradle 9.9.4, Compose BOM 2026.12.00, activity-compose 1.13.1, lifecycle 2.11.1, JDK do Android Studio.

**Spec:** `docs/superpowers/specs/2026-12-18-android-app-design.md`

## Global Constraints

- `minSdk` 30, `compileSdk`/`targetSdk` 37. `applicationId` e pacote `dev.unromfs.extractor`.
- ABIs: `arm64-v8a` no release; `arm64-v8a` e `x86_64` no debug.
- Textos da interface em `strings.xml`, em português. Mensagens do core em português.
- Keys nunca em log, mensagem, asset, backup ou git. Testes usam só keys sintéticas.
- Nada que já estava na pasta de saída é apagado ou sobrescrito, exceto a sobra `unromfs-incompleto/`.
- Entrada malformada dá erro, nunca panic nem queda do app.
- Se uma versão da Tech Stack não combinar com as outras, usar a estável mais próxima e registrar.
- Commits terminam com `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

- `title.keys` escolhida no lugar de `prod.keys`: recusada, e a cópia anterior fica (Task 3, `prod_without_header_key_is_error`; Task 6, `invalidKeysKeepPreviousCopy`).
- Um dos arquivos some entre escolher e extrair: erro com o nome dele, os outros fds fechados (Task 5, `missingInputIsNamedAndNothingLeaks`).
- Tela girada ou fechada durante a extração: ela continua e a tela volta ao mesmo ponto (Task 7).
- Permissão de arquivos revogada depois de usada uma vez: pede de novo em vez de falhar na gravação (Task 6, `needsPermissionWhenRevoked`).
- Cancelar durante "Verificando arquivos…": termina como cancelado, sem gravar (Task 2, `cancel_before_first_write`).

---

### Task 1: Entradas por arquivo aberto e avisos corretos

**Files:** Modify + Test: `core/src/extract.rs`, `cli/src/main.rs`. Modify: `core/src/{container,io,keys,pfs}.rs`.

**Interfaces — Produces:**
- `pub struct Input { pub name: String, pub file: SubFile }`, `Input::open(path: &Path) -> io::Result<Input>` (`name` = caminho; erro cita o caminho).
- `Job { rom: Input, update: Option<Input>, dlcs: Vec<Input>, out: PathBuf, merge_dlc: bool }`.
- `Stats.bundled_update: bool`.
- Na CLI, `ExtractArgs` guarda caminhos: `{ rom, update, dlcs, out, merge_dlc, prod, title }`.

- [ ] **Step 1:** testes: `bundled_update_is_reported` (ROM com base e patch do mesmo id, sem `update` → `true`; só a base → `false`; com `update` dado → `false`); `errors_use_the_input_name` (`Input { name: "Meu Jogo.nsp", .. }` com lixo → a mensagem contém esse nome). Adaptar o helper `job` e os testes da CLI.
- [ ] **Step 2:** `cargo test` → os dois novos FAIL.
- [ ] **Step 3:** implementar. A CLI avisa em stderr: `aviso: a ROM já traz um update; para aplicá-lo, passe o mesmo arquivo em --update` e `aviso: havia mais de um {arquivo}; ficou o último`.
- [ ] **Step 4:** traduzir as mensagens em inglês de `container`, `io`, `keys` e `pfs`. As de `keys` trazem só arquivo e número da linha, nunca o conteúdo.
- [ ] **Step 5:** `cargo test` e `cargo clippy --all-targets -- -D warnings` → limpos. Commit `Entradas por arquivo aberto e avisos mais claros`.

### Task 2: Progresso, cancelamento, espaço e saída provisória

**Files:** Modify + Test: `core/src/extract.rs`. Modify: `core/src/{io,romfs}.rs`, `cli/src/main.rs`.

**Interfaces — Produces:**
- `extract(job: &Job, keys: &mut Keys, progress: &mut dyn FnMut(u64, u64) -> bool) -> io::Result<Stats>`; argumentos `(gravado, total)`; devolver `false` cancela.
- `is_cancelled(e: &io::Error) -> bool` (kind `Interrupted`, mensagem `cancelado`).
- `Job.free_space: Option<u64>`; `pub const PARTIAL: &str = "unromfs-incompleto"`.

- [ ] **Step 1:** testes:
  - `progress_is_monotonic_and_reaches_total`: primeira chamada `(0, total)`, última `(total, total)`, `total == stats.bytes`.
  - `cancel_before_first_write` e `cancel_midway_leaves_nothing`: `is_cancelled`, e `out` fica sem `romfs`, `exefs`, `dlc` e `PARTIAL`; um arquivo alheio em `out` continua lá.
  - `write_error_leaves_nothing`: RomFS com um arquivo e uma pasta de mesmo nome.
  - `not_enough_space_writes_nothing`: `free_space: Some(total - 1)` → erro com os dois valores; `Some(total)` passa.
  - `leftover_partial_is_removed`: `PARTIAL/lixo.bin` de antes some, e a saída está completa.
  - `output_created_meanwhile_is_untouched`: o callback cria `out/romfs/mine.txt`; a extração dá erro, o arquivo continua, e `exefs` não aparece em `out`.
- [ ] **Step 2:** `cargo test` → FAIL.
- [ ] **Step 3:** implementar. Calcular o total antes de gravar; gravar em `out/PARTIAL`; no fim checar os três destinos e mover com `fs::rename`; se um falhar, desfazer os já movidos. Em erro, apagar `PARTIAL` e, se não der, acrescentar isso à mensagem. `Stats.overwritten` traz caminhos relativos a `out`.
- [ ] **Step 4:** `cargo test` e clippy → limpos. Commit `Progresso, cancelamento e saída provisória`.

### Task 3: Ponte JNI

**Files:** Create: `jni/Cargo.toml`, `jni/src/lib.rs`, `.cargo/config.toml`. Modify: `Cargo.toml`, `core/src/keys.rs`.

**Interfaces — Produces** (classe `dev.unromfs.extractor.Native`):
- `checkKeys(prod: String, title: String?)` → `IOException`.
- `extract(fds: IntArray, names: Array<String>, hasUpdate: Boolean, prod: String, title: String?, out: String, mergeDlc: Boolean, freeSpace: Long): Summary`; ordem de `fds`: ROM, update se houver, DLCs.
- `progress(): LongArray` (`[gravado, total]`; total 0 enquanto verifica) e `cancel()`.
- `Summary(files: Long, bytes: Long, bundledUpdate: Boolean, overwritten: Array<String>)`.
- No core: `Keys::validate(&self) -> io::Result<()>`.

- [ ] **Step 1:** teste no core `prod_without_header_key_is_error`: `Keys::parse` de um texto no formato de `title.keys` passa, `validate` dá erro citando `header_key`. Ver falhar, implementar, ver passar.
- [ ] **Step 2:** crate `unromfs-jni`, `cdylib` com nome `unromfs`, conteúdo sob `#[cfg(unix)]`. Os fds viram `File` antes de qualquer passo que possa falhar. Estado em `static` atômicos; uma guarda impede duas extrações e se libera também em panic. `cancel` vale desde o início da chamada. `catch_unwind` em toda função; a mensagem de um panic é `erro interno` e nada mais. Tirar `panic = "abort"` do perfil release.
- [ ] **Step 3:** `.cargo/config.toml`: `--cfg aes_armv8` para `aarch64-linux-android`.
- [ ] **Step 4:** `cargo ndk -t arm64-v8a -t x86_64 build --release -p unromfs-jni` → duas `libunromfs.so`. `llvm-objdump -d` na arm64 acha `aese`; `llvm-readelf -l` mostra `LOAD` alinhado em `0x4000`.
- [ ] **Step 5:** `cargo test` e clippy, no host e com `--target x86_64-linux-android` via `cargo ndk` → limpos. Commit `Ponte JNI`.

### Task 4: Projeto Android e testes da ponte

**Files:** Create: `android/` (`settings.gradle.kts`, `build.gradle.kts`, `gradle.properties`, wrapper, `app/build.gradle.kts`), `app/src/main/AndroidManifest.xml`, `.../Native.kt`, `app/src/androidTest/.../NativeTest.kt`, `app/src/androidTest/assets/*.bin`. Modify: `core/src/extract.rs` (gerador), `.gitignore`.

**Interfaces — Produces:** `object Native` e `class Summary` com as assinaturas da Task 3; task Gradle `buildRust`.

- [ ] **Step 1:** teste Rust `#[ignore] write_android_fixtures`: grava `base.bin`, `update.bin`, `dlc.bin` e `keys.txt` sintéticos nos assets de teste.
- [ ] **Step 2:** projeto mínimo. `buildRust` chama `cargo ndk` com as ABIs da variante e falha com `instale Rust, cargo-ndk e o NDK 30.0.16248370` se algo faltar. Manifest com `allowBackup="false"` e `dataExtractionRules` excluindo tudo.
- [ ] **Step 3:** instalar a imagem API 30 e criar o AVD `unromfs_api30`.
- [ ] **Step 4:** `NativeTest`, gravando em `filesDir`: `extractsModeA`, `extractsModeC` (mesmo conteúdo que os testes do core esperam), `cancelThrowsCancellation`, `corruptFileIsIOException`, `invalidKeysAreIOException`, `fdsAreClosedAfterFailure` (`/proc/self/fd` volta ao tamanho anterior).
- [ ] **Step 5:** `gradlew connectedDebugAndroidTest` nos dois emuladores → PASS. Commit `Projeto Android com a ponte testada`.

### Task 5: Serviço de extração

**Files:** Create: `.../Extraction.kt`, `.../ExtractionService.kt`, `.../OutputFolder.kt`; testes `OutputFolderTest.kt`, `ProgressTest.kt` (JVM) e `ExtractionServiceTest.kt` (instrumentado). Modify: manifest, `strings.xml`.

**Interfaces — Produces:**
- `sealed interface State { Idle; Checking; Running(done: Long, total: Long, bytesPerSecond: Long); Done(summary, millis); Cancelled; Failed(message) }` e `object Extraction { val state: StateFlow<State> }`.
- `data class Request(rom: Uri, update: Uri?, dlcs: List<Uri>, out: String, mergeDlc: Boolean)`; `ExtractionService.start(context, request)` e `cancel(context)`.
- `outputPath(authority: String?, documentId: String): String?` (`null` = não suportada).

- [ ] **Step 1:** testes JVM. `outputPath`: `primary:Download/x` → `/storage/emulated/0/Download/x`; `1A2B-3C4D:x` → `/storage/1A2B-3C4D/x`; outra autoridade, `home:x`, `..` no caminho → `null`. Velocidade: média dos últimos segundos, sem divisão por zero.
- [ ] **Step 2:** testes instrumentados: `runsToDone`, `cancelEndsCancelled`, `missingInputIsNamedAndNothingLeaks`, `secondStartIsIgnored`.
- [ ] **Step 3:** ver falhar; implementar: tipo `dataSync`, notificação com Cancelar, wake lock parcial solto em `finally`, consulta a `Native.progress()` a cada 500 ms, `statSize < 0` → `baixe o arquivo para o aparelho primeiro`, `onTimeout` cancela com mensagem própria.
- [ ] **Step 4:** testes nos dois emuladores → PASS. Commit `Serviço de extração`.

### Task 6: Tela, keys e permissões

**Files:** Create: `.../MainActivity.kt`, `.../ExtractorScreen.kt`, `.../ExtractorViewModel.kt`, `.../KeyStore.kt`; testes `KeyStoreTest.kt`, `ExtractorScreenTest.kt` (instrumentados). Modify: `strings.xml`.

**Interfaces — Produces:** `class KeyStore(dir: File) { val prod: String?; val title: String?; fun importProd(InputStream); fun importTitle(InputStream); fun removeTitle() }`; `data class Selection(rom, update, dlcs, out, mergeDlc)`; `canExtract(hasProd: Boolean, s: Selection, state: State): Boolean`.

- [ ] **Step 1:** testes: `invalidKeysKeepPreviousCopy`, `keyFileOverLimitIsRejected` (4 MiB + 1), `titleIsOptional`; `canExtract` em cada falta; DLCs ordenadas por nome; na tela: botão desabilitado sem ROM, controles travados em `Running`, avisos em `Done`, `needsPermissionWhenRevoked`.
- [ ] **Step 2:** ver falhar; implementar conforme a seção Tela do design. Gravação de key: arquivo temporário e rename. Permissões: `Environment.isExternalStorageManager()` a cada Extrair; `POST_NOTIFICATIONS` só pergunta, não bloqueia.
- [ ] **Step 3:** testes nos dois emuladores e `gradlew lintDebug` sem erros → PASS. Commit `Tela do extrator`.

### Task 7: Verificação no emulador

- [ ] **Step 1:** `gradlew assembleDebug assembleRelease` → APKs; o release só tem `arm64-v8a`.
- [ ] **Step 2:** com `adb push` das entradas sintéticas, percorrer o fluxo nos dois emuladores: keys, escolhas, permissão, modos A e C. `adb pull` e comparar com a saída da CLI → iguais.
- [ ] **Step 3:** com uma ROM sintética grande (≥ 2 GB, gerada fora do repositório): girar, sair e voltar, apagar a tela, cancelar pela notificação, e matar o processo, conferindo `unromfs-incompleto/`.
- [ ] **Step 4:** `adb logcat` sem conteúdo de keys. Corrigir o que aparecer, com teste antes. Commit `Ajustes da verificação no emulador`.
