# Lançamento 1.0.0 — design

**Status:** aprovado pelo usuário em 2026-12-19, com licença MIT.

## Intenção
Deixar o UnromFS pronto para ser distribuído como APK no GitHub. Publicar fica para depois, com outro sim do usuário.

## O que muda
- **Espaço livre:** a conta arredonda cada arquivo e pasta para o bloco do sistema de arquivos. No exFAT, milhares de arquivos pequenos ocupam muito mais que a soma dos tamanhos. O total do progresso continua sendo a soma dos tamanhos.
- **Interrupção:** se o processo morrer durante a extração, a próxima abertura do app avisa e diz em que pasta pode haver sobra. O aviso aparece uma vez.
- **Assinatura:** o Gradle só gera o APK sem assinatura. O usuário cria a chave e assina com `apksigner`, que pergunta a senha no terminal. Nem a chave nem a senha entram no projeto. O certificado não leva nome pessoal.
- **Versão:** 1.0.0.
- **Textos:** `README.md`, `LICENSE` (MIT) e as licenças das bibliotecas, que também vão dentro do APK.

## Abordagens de assinatura
1. **`apksigner` à mão (escolhida):** nenhum segredo em arquivo; dois comandos por lançamento.
2. `signingConfig` do Gradle: um comando a menos, mas a senha fica num arquivo do PC.
3. Assinar no GitHub Actions: a chave sairia do PC do usuário.

## Fora do escopo
Publicar, CI, R8, tema escuro na abertura, ajuste para letra muito grande, tela de licenças.
