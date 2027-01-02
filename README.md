# WorkBuddy Harness

Orquestrador nativo de contas e sessões para o cliente **WorkBuddy (Tencent)** instalado localmente. Não é um wrapper web nem um browser com WebViews do WorkBuddy: o backend Rust fecha, lança e alterna processos reais e gere snapshots atómicos do estado em disco, com rollback, cofre de credenciais do sistema operativo e encriptação opcional do vault.

Toda a interface está em **Português de Portugal (PT-PT)**.

> **Nota:** o WorkBuddy Harness não contém caminhos fixos, nomes de executáveis, chaves de registo, tabelas SQLite nem APIs privadas da Tencent. O executável, as pastas/ficheiros de estado, os argumentos, as variáveis de ambiente, os filtros e as credenciais são descobertos automaticamente no arranque inicial (com revisão/ajuste e assistente manual de reserva) e ficam sempre editáveis nas Definições.

---

## Capturas de ecrã

Capturas da interface em português europeu com estado de demonstração — contas (`Trabalho`, `Pessoal`, `Projetos`), credenciais e histórico fictícios, com caminhos em `C:\Users\exemplo`; nenhum dado real do utilizador ou do cliente é mostrado.

**Painel** — cabeçalho de estado em tempo real, contas com snapshots e divergências, pesquisa, tags e ações de troca:

![Painel principal](docs/screenshots/painel.png)

**Pipeline de troca** — progresso das 7 etapas do Swap Atómico com tempos e detalhe por fase:

![Pipeline de troca em curso](docs/screenshots/pipeline.png)

**Histórico** — operações com filtros, último rollback restaurável e auto-rollback em caso de erro:

![Histórico e auditoria](docs/screenshots/historico.png)

**Credenciais** — associações ao Cofre de Credenciais do Windows e lista de entradas sem expor segredos:

![Credenciais do sistema operativo](docs/screenshots/credenciais.png)

**Definições** — alvo ativo, modo de troca, pastas de estado, filtros include/exclude e estatísticas de poupança:

![Definições do alvo ativo](docs/screenshots/definicoes.png)

## Funcionalidades

- **Configuração inicial automática** (`Configurar WorkBuddy Harness`): ao abrir pela primeira vez, o Harness deteta o executável principal, os dados de sessão/credenciais (sem pastas de trabalho/logs gigantes e sem os dados do próprio Harness), os nomes de processo, o modo predefinido (Swap Atómico) e a disponibilidade de captura. Confirmar com **um clique** em `Configurar automaticamente`; `Rever e ajustar` permite rever/editar executável, caminhos e alias antes de confirmar, e o assistente manual em 3 passos continua disponível como alternativa. Tudo permanece editável nas Definições.
- **Painel principal** com cabeçalho em tempo real (conta ativa, estado do processo com PID/uptime, modo ativo, tamanho do vault, atalhos `Lançar`, `Reiniciar`, `Fechar`, `Capturar estado atual`), grelha de cartões com pesquisa instantânea, filtro por tag, favoritos, drag-and-drop para ordenar, divergência (`Alterações por guardar`), estado de cada conta e ações `Trocar agora`, `Sync / Capturar`, `Editar`, `Eliminar` (dupla confirmação com opção de manter ou apagar backup) e `+ Nova Conta` (limpa ou capturar sessão atual).
- **Pipeline visual em 7 etapas** durante cada troca: `A verificar processo → A fechar cliente → A guardar conta atual (auto-save) → A criar rollback → A aplicar snapshot → A verificar SHA-256 → A relançar cliente`, com barra de progresso, tempos por etapa e diálogo de confirmação de fecho forçado quando o fecho gracioso expira.
- **Histórico e auditoria** com pesquisa, filtro de estado, etapas detalhadas de cada operação, duração, bytes movidos e `Restaurar último rollback`.
- **Cofre de credenciais do Windows** (Credential Manager via `CredEnumerateW`/`CredReadW`/`CredWriteW`/`CredDeleteW`): listar/filtrar entradas por prefixo, associar ao alvo, incluir no snapshot/swap, remover associações. Os segredos nunca são mostrados na UI, nos logs ou em snapshots em texto simples (são protegidos com DPAPI).
- **Include / Exclude** com globs para escolher o que entra no snapshot e o que fica de fora (caches, logs, etc.), com cálculo de tamanho real e espaço poupado.
- **Encriptação opcional do vault em repouso**: AES-256-GCM em streaming por blocos de 1 MiB, chave derivada com Argon2id, bloqueio/desbloqueio por frase-passe e re-encriptação de snapshots, rollbacks e credenciais.
- **System tray**, **atalho global** (predefinição `CommandOrControl+Shift+Space`) e **Quick Switcher** (janela flutuante sem decorações para trocar de conta com o teclado: pesquisar, setas, Enter, Esc).
- **CLI headless** com o mesmo motor e pipelines da aplicação desktop.

---

## Os 3 modos de troca

| Modo | Como funciona | Quando usar |
| --- | --- | --- |
| **Isolado** | Cada conta tem a sua própria pasta `<vault>/profiles/<id>/data`; o cliente é lançado com argumentos e/ou variáveis de ambiente definidos pelo utilizador (ex.: `--user-data-dir={profile_dir}`). Suporta várias instâncias em paralelo (`Lançar em paralelo`) se o cliente o permitir. | Cliente aceita diretório de dados configurável. |
| **Swap Atómico** | Fluxo seguro em 7 etapas para clientes de caminho fixo: deteta/fecha processos, faz auto-save obrigatório da conta atual, cria rollback, substitui os ficheiros geridos pelo snapshot da conta de destino (por ficheiro, atómico), valida SHA-256 e relança. Em erro, faz rollback automático. | Cliente só usa caminhos fixos e não aceita isolamento. |
| **Junction / Symlink** (opt-in) | Faz cópia de segurança das pastas originais, move os dados para o vault e substitui os caminhos originais por NTFS Junctions (Windows) ou symlinks (macOS/Linux) para a pasta do perfil ativo. Trocar de conta reposiciona apenas as ligações. Inclui verificação prévia e `Desfazer Junction` para restaurar as pastas originais. | Otimização avançada para evitar cópias repetidas de dados grandes. |

O modo é proposto automaticamente por alvo (Swap Atómico) e pode ser alterado no assistente/revisão ou nas Definições (com validações: o modo Isolado exige exatamente uma pasta de estado; não é possível mudar de modo enquanto uma Junction estiver ativa).

### Como funciona o pipeline

- **Swap Atómico**: `verify_process` → `close_client` (fecho gracioso e espera por libertação de locks; só força se confirmar ou se `autoKill` estiver ativo) → `autosave` → `rollback` → `apply` → `verify_hash` → `relaunch`. Falhas em `apply`, `verify_hash` ou `relaunch` disparam rollback automático (ficheiros, credenciais e conta ativa anterior).
- **Isolado**: verifica pré-condições, fecha processos do cliente, guarda a conta ativa, prepara a pasta isolada do perfil de destino, aplica credenciais (se configuradas), verifica SHA-256 e lança o cliente com os templates de argumentos/ambiente. As instâncias em paralelo não alteram a conta ativa.
- **Junction**: ao ativar, valida pré-condições, faz cópia de segurança para `<vault>/junction-backups/...`, materializa os dados no vault e substitui as pastas originais pelas ligações. Trocar de conta guarda a conta ativa, reposiciona as ligações (com rollback em memória se algo falhar) e relança. `Desfazer Junction` copia os dados de volta para as pastas originais e desativa o modo até ser reativado.

### Contas limpas e captura

- **Nova conta limpa**: guarda a conta ativa, limpa os dados geridos e as credenciais associadas (ou prepara uma pasta isolada vazia / reposiciona ligações), marca o perfil como `Por autenticar` e lança o cliente oficial para o utilizador iniciar sessão normalmente.
- **Capturar sessão atual**: cria um novo perfil a partir do estado real em disco do cliente (no modo Isolado o cliente não pode estar em execução; no modo Swap só a conta ativa pode ser capturada; no modo Junction a Junction tem de estar ativa).
- **Sync / Capturar**: atualiza o snapshot de uma conta existente a partir do estado atual.

---

## Stack e arquitetura

- **Tauri v2** (Rust) com plugins `dialog`, `global-shortcut` e `single-instance`; tray e janelas geridas em `src-tauri/src/desktop.rs`.
- **React 19 + TypeScript estrito + Tailwind CSS + lucide-react + zustand**.
- **Backend Rust** (`src-tauri/src/`):
  - `engine.rs` — estado da aplicação, configuração, histórico, cofre, locks de operação e snapshots de vista.
  - `models.rs`, `error.rs`, `progress.rs` — DTOs, erros tipados e progresso por etapa.
  - `filter.rs` — regras include/exclude e cálculo de tamanhos.
  - `snapshot.rs`, `transaction.rs`, `crypto.rs` — manifestos, aplicação atómica por ficheiro, verificação SHA-256, rollbacks e encriptação do vault.
  - `process.rs` — deteção de processos (incluindo filhos), fecho gracioso e forçado, espera por locks, templates isolados.
  - `junction.rs`, `wincred.rs` — ligações NTFS/symlink e Credential Manager do Windows.
  - `ops_*.rs` — pipelines de troca, isolado, junction, captura, contas limpas, controlo do cliente e assistente.
  - `cli.rs`, `desktop.rs`, `main.rs` — CLI headless e camada de comandos Tauri.
- **Frontend** (`src/`): `App.tsx`, `store.ts`, `api.ts`, `types.ts`, `lib/format.ts`, componentes em `src/components/` (destaque: `AutoOnboarding.tsx` para a configuração automática e `Wizard.tsx` para revisão manual/novos alvos).
- **Testes de integração**: `src-tauri/tests/core.rs` (filtros, criptografia e deteção de adulteração, roundtrip/reposição de junction, ciclo captura/troca/rollback em Swap Atómico, ciclo de vida da encriptação do vault, seleção automática de marcadores de sessão com exclusão de pastas grandes/cofre, construção de configuração completa a partir da seleção automática e heurísticas de executável/processos).

### Estrutura de dados

- **Dados da aplicação**: `%APPDATA%\pt.workbuddy.harness` no Windows (`~/Library/Application Support/pt.workbuddy.harness` no macOS, `~/.local/share/pt.workbuddy.harness` no Linux):
  - `config.json` — alvos, perfis, definições.
  - `history.json` — registo de operações.
- **Vault** (predefinição `<dados>/vault`, alterável nas Definições):
  - `profiles/<id>/` — `manifest.json`, `snapshot/roots/<root_id>/...`, `data/` (Isolado) e `credentials.snapshot.json`.
  - `rollbacks/<op_id>/` — `meta.json`, `backup/roots/...`, `backup/credentials.snapshot.json`.
  - `deleted_backups/` — backups mantidos ao eliminar contas com essa opção.
  - `junction-backups/<target_id>/<data-hora>/<root_id>/` — cópia de segurança das pastas originais antes da Junction.
  - `.wbh/vault-key.json` — metadados do sal e parâmetros de derivação (não contém a chave nem a frase-passe).

### Variáveis de ambiente

- `WBH_DATA_DIR` — substitui o diretório de dados da aplicação (útil para testes isolados e portabilidade). O CLI também aceita `--data-dir <DIR>` como opção global.
- `WBH_PASSPHRASE` — frase-passe do vault para operações CLI sem pedido interativo.

---

## Compilar e executar

Pré-requisitos: **Node.js 20+**, **Rust 1.77+**, **Tauri CLI** (incluído em `devDependencies`), e **WebView2** (Windows 10/11).

```powershell
npm install
npm run tauri dev      # desenvolvimento (Vite + app Tauri)
npm run build          # verificação TypeScript (tsc --noEmit) + build do frontend
npm run tauri build    # binário + instaladores (requer espaço em disco e ferramentas de bundle)
```

Verificações úteis:

```powershell
npm run build
npm run check:rust     # cargo check
npm run test:rust      # cargo test
```

Binário de desenvolvimento:

```powershell
npm run tauri build -- --no-bundle
# ou: cargo build --manifest-path src-tauri/Cargo.toml
# executável: src-tauri/target/debug/workbuddy-harness.exe
```

O binário sem argumentos abre a aplicação desktop. Com um subcomando funciona em modo CLI.

---

## CLI

```powershell
workbuddy-harness --help
workbuddy-harness gui
workbuddy-harness list
workbuddy-harness status
workbuddy-harness swap "Conta A" [--force] [--no-relaunch]
workbuddy-harness launch "Conta A"
workbuddy-harness parallel "Conta B"
workbuddy-harness capture "Conta A" [--force]
workbuddy-harness new-clean "Conta B" [--tag ...] [--identifier ...] [--color ...] [--notes ...] [--force]
workbuddy-harness new-capture "Conta A" [--tag ...] [--force]
workbuddy-harness close [--force]
workbuddy-harness restart [--force]
workbuddy-harness rollback [--id <op_id>] [--force] [--no-relaunch]
workbuddy-harness junction-preflight
workbuddy-harness enable-junction [--force]
workbuddy-harness undo-junction [--force]
workbuddy-harness detect [--terms workbuddy,tencent]
workbuddy-harness auto-setup [--terms workbuddy,tencent]
workbuddy-harness history [--limit 30]
workbuddy-harness doctor
workbuddy-harness test-isolated --executable <caminho> [--arg "--user-data-dir={profile_dir}"] [--env "CHAVE=valor"]
workbuddy-harness encrypt
workbuddy-harness decrypt
workbuddy-harness unlock
```

- `--data-dir <DIR>` pode ser usado em qualquer subcomando antes ou depois deste.
- A frase-passe é lida de `WBH_PASSPHRASE` ou pedida interativamente.
- `doctor` apresenta `[OK]`, `[AVISO]` e `[ERRO]`; códigos de saída: `0` sucesso, `1` erro de operação, `2` falha de teste/isolado.
- O `launch` direto de um perfil só está disponível no modo Isolado (fora disso use `swap`/`restart` para lançar a conta ativa).

---

## Segurança e limites (honestos)

- **Sem bypass**: o harness não contorna CAPTCHA, MFA, rate limits, anti-tamper nem proteções do cliente. A autenticação é sempre feita no cliente oficial; o harness apenas guarda e restaura estado já autenticado e credenciais do SO que o cliente use.
- **Sem passwords em texto simples**: o harness não pede nem armazena passwords do WorkBuddy.
- **Credential Manager**: disponível apenas no Windows. Em macOS/Linux a listagem/associação devolve `credential_store_unsupported` e é mostrado um aviso claro. Credenciais guardadas com DPAPI estão ligadas ao utilizador/máquina e podem não ser portáveis; tokens podem ser rodados/invalidados pelo servidor.
- **Encriptação do vault**: opcional e desligada por omissão. A frase-passe não é guardada; se for esquecida, os dados encriptados não podem ser recuperados. O `config.json` e o `history.json` continuam a ser metadados JSON locais.
- **Fecho forçado**: o fecho gracioso é sempre tentado primeiro; o kill forçado só acontece com confirmação explícita na UI/CLI (`--force`) ou com `autoKill` ativado nas Definições do alvo.
- **Junction**: apenas NTFS no Windows (symlinks em macOS/Linux); é opt-in, exige verificação prévia e cria cópia de segurança antes de alterar as pastas originais. Alterações manuais feitas fora do harness a pastas originais/Junctions podem tornar o estado inconsistente; o harness deteta e recusa operações até ser regularizado.
- **Zero telemetria**: toda a informação fica na máquina; o harness não faz pedidos de rede para servidores próprios.
- **Windows primeiro**: o código compila e abstrai macOS/Linux (fecho por `SIGTERM`, symlinks, diretórios de dados do SO), mas a integração completa com o Credential Manager do Windows e as NTFS Junctions são específicas de Windows.
- **Testes E2E**: os fluxos foram validados com um alvo fictício (executável de teste e pastas temporárias) sem tocar em dados reais do WorkBuddy. A deteção de instalação e a proposta de configuração automática foram testadas apenas em modo de leitura; a seleção automática ignora pastas candidatas volumosas sem marcadores de sessão, pastas de atualizadores/partilha e os dados/cofre do próprio Harness.
