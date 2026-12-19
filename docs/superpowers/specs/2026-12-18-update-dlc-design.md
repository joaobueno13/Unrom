# Fase 3: update (BKTR) e DLCs — design

**Status:** aprovado pelo usuário em 2026-12-18.

## Intenção
Extrair `romfs/` e `exefs/` de um jogo já com o update aplicado, mais as DLCs, via CLI de desktop. O mesmo core será usado pelo app Android na Fase 4.

## Comando
```
unromfs-cli extract <rom> <saida> --keys prod.keys [--title-keys title.keys]
         [--update up.nsp] [--dlc a.nsp --dlc b.nsp] [--merge-dlc]
```
Substitui a forma posicional da Fase 2.

## Comportamento
- **Modo A** (padrão): `out/romfs`, `out/exefs` (base+update) e `out/dlc/<titleid>/romfs`. `<titleid>` tem 16 dígitos hex minúsculos.
- **Modo C** (`--merge-dlc`): os romfs das DLCs vão para `out/romfs`, na ordem dada. Arquivo repetido: o último vence, com aviso.
- `exefs` e `romfs` vêm do update; o que ele não tiver vem da base.
- Update de outro jogo (program id diferente) é erro.
- Um NSP de DLC pode conter várias DLCs. Sem nenhum NCA PublicData, é erro.
- Se `romfs`, `exefs` ou `dlc` já existem em `out`, é erro, antes de gravar qualquer coisa.
- Seção esparsa ou comprimida é erro claro, nunca saída corrompida.
- Todas as entradas são abertas e validadas antes da primeira gravação.

## Fora do escopo
Descompressão, seção esparsa, NSZ/XCZ, update de DLC, conferência de hashes, barra de progresso (Fase 4).

## Abordagens
1. **Visão virtual (escolhida):** um `Storage` que resolve cada leitura na base ou no update. Nada temporário; `romfs.rs` é reusado sem mudança de formato.
2. Extrair a base e sobrepor o update: não serve, o update troca trechos da seção, não arquivos.
3. Gravar a seção mesclada em temporário: gasta GBs e dobra a escrita no armazenamento do celular.

## Formato (fonte: hactool `bktr.h`/`nca.c`, switchbrew NCA)
- FS header: `0x4` = 4 → AesCtrEx. PatchInfo em `0x100`: indirect offset/size (u64/u64) + header de 0x10 com magic `BKTR` em `0x110`; AesCtrEx offset/size em `0x120`, magic em `0x130`. Offsets relativos ao início da seção.
- Tabela: nó de 0x4000 (`u32`, `num_buckets` u32, `total_size` u64, offsets) seguido de buckets de 0x4000 (`u32`, `num_entries` u32, `end` u64, entradas a partir de `0x10`).
- Entrada indirect (0x14): `virt` u64, `phys` u64, `is_patch` u32. Offsets da base são relativos ao início da **seção** RomFS da base, não ao nível IVFC.
- Entrada AesCtrEx (0x10): `offset` u64, u32, `ctr_val` u32. A última termina no offset da tabela indirect.
- CTR: 32 bits altos = SecureValue (`0x144`), 32 seguintes = `ctr_val`, 64 baixos = offset absoluto no NCA / 16. As tabelas em si usam o Generation (`0x140`) do header.
- Esparsa: generation u16 em `0x170` ≠ 0. Comprimida: table size u64 em `0x180` ≠ 0.

## Validação
Testes sintéticos provam coerência interna. A prova do formato real é comparar hashes com `hactoolnet` em dumps do usuário; continua pendente.
