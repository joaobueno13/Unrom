# Update (BKTR) e DLCs Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `unromfs-cli extract` aplica o update sobre a base e extrai DLCs nos modos A e C.

**Architecture:** `bktr.rs` expõe `Patched`, um `Storage` que resolve cada leitura na seção da base ou na do update. `nca.rs` monta essa visão; `extract.rs` escolhe as fontes e os destinos. `romfs.rs` continua genérico.

**Tech Stack:** Rust 2024, crates já presentes (`aes`, `ctr`, `xts-mode`). Nenhuma dependência nova.

**Spec:** `docs/superpowers/specs/2026-12-18-update-dlc-design.md`

## Global Constraints

- Sem dependências novas; erros via `io::Result` e `io::bad`, mensagens em português.
- Entrada malformada dá erro, nunca panic nem loop infinito; sem `unwrap` em dado vindo do arquivo.
- Nada de dumps ou keys reais no repositório.
- Cada teste é visto falhando antes do código. Suíte inteira: `cargo test`.
- Commits terminam com `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

- Arquivo de update passado como DLC: erro citando o arquivo (Task 3, `dlc_without_public_data_is_error`).
- Update sem seção RomFS: usa o romfs da base (Task 3, `update_without_romfs_keeps_base`).
- XCI/NSP com base e update juntos: a base escolhida não é o patch (Task 3, `base_skips_patch_nca`).
- Tabela BKTR com offsets fora de ordem ou contagem absurda: erro (Task 2, `malformed_tables_are_errors`).
- Relocação que aponta para além da base: erro, não lixo (Task 2, `base_out_of_range_is_error`).

---

### Task 1: Recusar seção esparsa ou comprimida

**Files:** Modify + Test: `core/src/nca.rs`, testes em `core/src/extract.rs` (usa `build_nca`).

**Interfaces:**
- Produces: `struct RawSection<'a> { whole: Section, off: u64, len: u64, fsh: &'a [u8] }` e `Nca::raw_section(&self, fs_type: u8) -> io::Result<Option<RawSection<'_>>>` (privados ao crate); `Nca::section` mantém a assinatura. `whole` cobre a seção inteira; `off`/`len` são a região de dados.

- [ ] **Step 1:** testes `sparse_section_is_error` (u16 `1` em fsh+`0x170`) e `compressed_section_is_error` (u64 `1` em fsh+`0x180`): `section(FS_ROMFS)` dá erro contendo `"esparsa"` e `"comprimida"`.
- [ ] **Step 2:** `cargo test _section_is_error` → FAIL (seção aceita).
- [ ] **Step 3:** extrair `raw_section` de `section` e checar os dois campos nela. `section` passa a ser `whole.slice(off, len)`; criptografia 4 em `section` dá erro `"seção de update precisa da ROM base"`.
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** commit `Recusar seções esparsas e comprimidas`.

### Task 2: Visão mesclada base + update

**Files:** Create: `core/src/bktr.rs`. Modify: `core/src/lib.rs`, `core/src/nca.rs`.

**Interfaces:**
- Consumes: `RawSection` da Task 1.
- Produces:
  - `Section::with_ctr_low(&self, v: u32) -> Section`: troca os 32 bits baixos de `ctr_upper`.
  - `Patched::new(patch: Section, base: Option<Section>, info: &[u8]) -> io::Result<Patched>`; `info` = `fsh[0x100..0x140]`, seções inteiras. Implementa `Storage`.
  - `Nca::is_patch(&self) -> bool`: alguma seção presente com `fsh[4] == 4`.
  - `Nca::patched_romfs(&self, base: &Nca) -> io::Result<Option<Patched>>`: `None` se não há seção AesCtrEx; já fatiada em `off`/`len`.

- [ ] **Step 1:** em `bktr.rs`, um builder de teste cifra uma seção de patch com dois `ctr_val` diferentes e tabelas com **dois buckets** cada. Testes:
  - `reads_across_base_and_patch`: imagem esperada montada em memória; ler tudo, e ler cada janela `[i, i+37)`, é igual ao esperado.
  - `slice_matches_full_view`.
  - `malformed_tables_are_errors`: magic errado; `num_buckets` 0 e `u32::MAX`; `num_entries` 0 e `u32::MAX`; offsets fora de ordem.
  - `base_out_of_range_is_error` e `missing_base_is_error`.
- [ ] **Step 2:** `cargo test bktr` → FAIL (`Patched` é um stub que devolve erro).
- [ ] **Step 3:** implementar. Cada tabela vira um `Arc<[Entry]>` achatado; busca com `partition_point`. `read_at` anda por trechos: até a próxima entrada indirect e, dentro do patch, até a próxima entrada AesCtrEx. Validar: primeira entrada em 0, offsets estritamente crescentes, último < fim, `num_buckets <= 0x7FE`, entradas dentro do bucket.
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** commit `Visão mesclada de base e update (BKTR)`.

### Task 3: Update, DLC e modos A/C

**Files:** Modify: `core/src/extract.rs`, `core/src/romfs.rs`, `core/src/nca.rs` (`pub const PUBLIC_DATA: u8 = 5`).

**Interfaces:**
- Consumes: `Nca::is_patch`, `Nca::patched_romfs`.
- Produces (substitui `extract_base`):
  - `struct Job { rom: PathBuf, update: Option<PathBuf>, dlcs: Vec<PathBuf>, out: PathBuf, merge_dlc: bool }`
  - `Stats { files: u64, bytes: u64, overwritten: Vec<PathBuf> }`
  - `extract(job: &Job, keys: &mut Keys) -> io::Result<Stats>`

- [ ] **Step 1:** testes ponta a ponta com NSPs sintéticos:
  - `update_is_applied`: `romfs` mesclado e `exefs/main` do update.
  - `update_for_other_game_is_error`, `update_without_romfs_keeps_base`, `base_skips_patch_nca`.
  - `dlc_goes_to_own_folder`: NSP com duas DLCs → `dlc/0100000000002001/romfs/…` e `…2002/…`.
  - `merged_dlc_last_wins_and_reports`: `overwritten` contém só o arquivo repetido.
  - `dlc_without_public_data_is_error`: a mensagem contém o nome do arquivo e nada é gravado.
  - `existing_output_is_error`: arquivo sentinela em `out/romfs` continua intacto.
- [ ] **Step 2:** `cargo test extract` → FAIL.
- [ ] **Step 3:** implementar. Ordem: checar saída, abrir tudo, gravar. Base = Program não-patch de menor id; update = Program de mesmo id, preferindo `is_patch`. Sobrescrita é detectada com `path.exists()` antes de gravar, o que também pega nomes que só diferem em maiúsculas no armazenamento do Android.
- [ ] **Step 4:** `cargo test` → PASS.
- [ ] **Step 5:** commit `Aplicar update e extrair DLCs nos modos A e C`.

### Task 4: CLI

**Files:** Modify + Test: `cli/src/main.rs`.

**Interfaces:**
- Consumes: `Job`, `extract`.
- Produces: `parse_extract(args: &[String]) -> Result<ExtractArgs, String>`, com `ExtractArgs { job: Job, prod: PathBuf, title: Option<PathBuf> }`.

- [ ] **Step 1:** testes `parses_all_flags` (duas `--dlc` na ordem, `--merge-dlc`), `keys_flag_is_required`, `unknown_flag_and_missing_value_are_errors`.
- [ ] **Step 2:** `cargo test -p unromfs-cli` → FAIL.
- [ ] **Step 3:** implementar com `std`; avisar cada sobrescrita em stderr; atualizar `USAGE`.
- [ ] **Step 4:** `cargo test`, depois `cargo clippy --all-targets -- -D warnings` → limpo.
- [ ] **Step 5:** commit `CLI: flags de update, DLC e mesclagem`.
