# Lançamento 1.0.0 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** um APK 1.0.0 pronto para o usuário assinar, com README e licenças.

**Architecture:** o core recebe do chamador o espaço livre e o tamanho do bloco. O serviço grava um marcador em `filesDir` enquanto extrai; o ViewModel o consome ao abrir.

**Tech Stack:** a da Fase 4, sem dependências novas.

**Spec:** `docs/superpowers/specs/2026-12-19-lancamento-design.md`

## Global Constraints
- Chave de assinatura, senha e keys de jogos nunca entram no repositório nem em mensagens.
- Textos em português. Commits terminam com `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus
- Bloco 0 informado pelo sistema: sem divisão por zero (Task 1).
- App aberto de novo com a extração viva: sem aviso falso (Task 2).
- Extração que termina, falha ou é cancelada: o marcador some (Task 2).

### Task 1: Espaço por bloco
**Files:** `core/src/extract.rs`, `core/src/romfs.rs`, `jni/src/lib.rs`.
**Interfaces:** `pub struct Space { pub free: u64, pub block: u64 }`; `Job.free_space: Option<fn(&Path) -> io::Result<Space>>`; `RomFs::size(&self, block: u64) -> u64` e `RomFs::dirs(&self) -> u64`.
- [ ] Teste `small_files_count_whole_blocks`: 4 arquivos e 3 pastas com bloco 16 precisam de 112 bytes; 111 falha, 112 passa; bloco 0 vale 1. Ver falhar, implementar, `cargo test`, commit.

### Task 2: Aviso de interrupção
**Files:** Create `RunMarker.kt` e `RunMarkerTest.kt` (JVM). Modify `ExtractionService.kt`, `ExtractorViewModel.kt`, `strings.xml`.
**Interfaces:** `class RunMarker(dir: File) { fun set(out: String); fun clear(); fun take(): String? }`.
- [ ] Testes `takeReturnsTheFolderOnce`, `clearedMarkerIsNotReported`. Ver falhar, implementar; o marcador some antes de publicar o fim; o ViewModel só o consome sem extração ativa. `gradlew testDebugUnitTest lintDebug`, commit.

### Task 3: Lançamento
**Files:** `android/app/build.gradle.kts`, `.gitignore`, `LICENSE`, `README.md`, `android/app/src/main/assets/licenses.txt`, `Cargo.toml` dos crates.
- [ ] Versão 1.0.0; ignorar `*.jks` e `*.keystore`; textos; `gradlew assembleRelease`.
- [ ] Assinar uma cópia com chave descartável fora do repositório, seguindo à risca os comandos do README; `apksigner verify` passa; a `.so` continua alinhada (`zipalign -c -P 16 4`). Commit.
