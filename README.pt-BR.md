# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — Um dock para Windows, como o do macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar na área de trabalho" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="O dock flutuante" width="100%" />

</div>

O OpenTaskbar substitui a barra de tarefas do Windows por uma fileira flutuante de ícones de apps. Passe o mouse sobre um ícone e ele cresce; clique e o app abre. Funciona no Windows 10 e 11. Use o instalador MSI para colocá-lo na pasta que quiser, ou simplesmente execute o EXE portátil — nenhuma das opções precisa de direitos de administrador.

## O que você pode fazer com ele

- **Veja o que está aberto.** Passe o mouse sobre o ícone de um app para ver suas janelas abertas. Clique em uma janela para alternar para ela, ou use o × na pré-visualização para fechá-la.
- **Mantenha seus apps à mão.** Arraste um app para o dock para fixá-lo. Mova ícones, coloque apps relacionados em um grupo ou crie uma pilha de pastas. Arraste um ícone para fora do dock para desafixá-lo.
- **Acesse os controles do Windows.** Iniciar, Pesquisar, Visão de Tarefas e a Lixeira têm botões próprios. Dê cores próprias aos ícones de Iniciar, Pesquisar e Visão de Tarefas, ou deixe-os combinando com seu tema. A Lixeira tem o mesmo tamanho dos ícones dos seus apps e amplia e anima como eles. Clique com o botão direito em um app para ver sua Jump List do Windows (tarefas fixadas e arquivos recentes).
- **Oculte quando quiser.** Escolha mantê-lo sempre visível, ocultá-lo quando uma janela o cobrir, ou ocultá-lo até você mover o mouse até sua borda. Ele também sai do caminho de jogos e vídeos em tela cheia.
- **Faça dele a sua cara.** Mova-o para a parte inferior, esquerda ou direita da tela; mude tamanho, cantos e transparência; escolha um de seis temas de cores ou adicione o seu. Faça o dock muito menor ou maior, dimensione seus ícones separadamente e aproxime-os — veja [Personalize seu dock](#personalize-seu-dock). Você pode até mudar os ícones dos apps — veja [Temas](docs/guides/themes.md).
- **Anime seus ícones.** Ajuste quanto os ícones ampliam e escolha o que acontece quando você aponta, abre, restaura ou fecha um app, ou quando um app precisa de atenção.
- **Veja coisas úteis num relance.** 25 widgets integrados aparecem no catálogo, incluindo relógio e data, clima, progresso do dia, cronômetro, contagem regressiva, estatísticas do sistema, velocidade da rede, bateria, bateria Bluetooth, armazenamento, nove provedores de cotas de IA, mídia, áudio, configurações rápidas, layout do teclado, foco e captura de tela. Folder Stacks e App Groups são ajudantes exclusivos do dock; Mostrar Área de Trabalho é uma ação do shell. Você também pode [adicionar widgets personalizados](docs/guides/custom-widgets.md), carregados dinamicamente. Ative **Uso compacto de IA** para reduzir cada cota de IA ao seu logo e ao que resta do limite de 5 horas; aponte para um para expandi-lo. **Mídia compacta** faz o mesmo com o widget de mídia: ele encolhe para a arte do álbum e uma onda sonora que se move com a música, e se abre para título, artista e tempo restante.
- **Use a tela inteira.** Com o dock na parte inferior, janelas maximizadas terminam bem no seu topo, mesmo quando o dock é mais curto que a barra de tarefas do Windows, e o seguem quando você o redimensiona.
- **Use cada tela.** Tenha um dock em cada monitor, ou use a faixa opcional na parte superior da tela.
- **Toque e caneta também funcionam.** Toque para abrir, pressione e segure para o menu de contexto, arraste para reordenar, panorâmica com dois dedos e deslize para rolar no dock, Dynamic Island e flyouts. Canetas agem como contatos precisos, incluindo hover. A janela de Configurações mantém o comportamento clássico de toque como mouse.
- **Nunca perca sua barra de tarefas.** Se o OpenTaskbar fechar ou travar, a barra de tarefas normal do Windows volta sozinha. Você também pode restaurá-la a qualquer momento com `OpenTaskbar.exe --restore`.

<div align="center">

| Configurações do dock | Temas |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Configurações do dock" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Galeria de temas" width="460" /> |

</div>

## Personalize seu dock

As alterações são aplicadas enquanto o dock está em execução.

| Configuração | Onde | O que você pode escolher |
| :--- | :--- | :--- |
| **Tamanho do dock** | Configurações → Dock | Extra pequeno, Pequeno, Compacto, Médio, Grande ou Extra grande |
| **Escala da barra de tarefas** | Configurações → Dock | De 50% a 150% do tamanho escolhido, em passos de 1%. Docks mais finos que o padrão encolhem widgets, espaçamentos e indicadores junto |
| **Tamanho dos ícones** | Configurações → Dock | De 70% a 120%, sem mudar o tamanho do dock |
| **Espaçamento de ícones** | Configurações → Dock | Até −16 px, o que aproxima os ícones sem deixá-los tocar |
| **Uso compacto de IA** | Configurações → Dock | Recolhe os widgets de cotas de IA até você apontar para eles. Desativado por padrão |
| **Mídia compacta** | Configurações → Dock | Recolhe o widget de mídia para sua arte de álbum e uma onda sonora que segue o que está tocando. Aponte para ver título, artista, tempo restante e botões de reprodução. Desativado por padrão |
| **Cores de Iniciar, Pesquisar e Visão de Tarefas** | Configurações → Dock, em **Botão Iniciar e mouse** | Qualquer cor. **×** ou **Redefinir** volta para **Automático**, que segue seu tema |
| **Ampliação ao passar o mouse** | Configurações → Animations | Tamanho ampliado (até 200%), propagação para ícones próximos, velocidade e elevação |
| **Pressão ao clicar** | Configurações → Animations | Quanto um ícone afunda ao ser pressionado, ou nada |
| **Efeitos de passar o mouse, iniciar, restaurar janela e atenção** | Configurações → Animations | Nenhum, salto, quique, pulso, balanço, giro, geleia, tremida ou piscada, cada um com intensidade, duração e repetição. Um efeito de passar o mouse pode se repetir enquanto você paira sobre ele |
| **Efeitos de ícones novos e que fecham** | Configurações → Animations | Ícones novos podem crescer e subir, desvanecer, estourar ou girar; os que fecham podem encolher e desvanecer, desvanecer, cair ou girar. Ambos podem ser desativados |
| **Transição de janela Genie** | Configurações → Animations | Animação de janela opcional ao minimizar a partir do dock. Uma minimização recente do Genie também pode animar a mesma janela de volta. O Windows realiza a ação normalmente quando não há um quadro utilizável |

A própria janela de Configurações tem uma aparência plana e neutra: cantos pequenos, cores cinza de foco e seleção, e temas listados com amostras de suas cores.

## Atalhos do mouse

| Faça isto | O que acontece |
| :--- | :--- |
| `Shift + roda do mouse` sobre o dock | Role lateralmente entre ícones |
| `Ctrl + roda do mouse` sobre o dock | Role lateralmente, com mais precisão |
| `Botão do meio do mouse + arrastar` | Avance entre ícones que não cabem |
| `Alt + F4` | Feche uma pré-visualização de janela |
| `Esc` | Feche um menu ou pop-up aberto |

## Colocando para funcionar

1. Vá para [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) e baixe o instalador MSI: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (a maioria dos PCs) ou [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (Windows 32 bits).
2. Clique duas vezes e escolha qualquer pasta na página **Destination Folder**. Ele instala só para seu usuário, adiciona um atalho no menu Iniciar e pode ser removido em Configurações → Apps. Nenhum direito de administrador ou software extra é necessário.

Prefere não instalar nada? Baixe [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (ou a versão x86) e clique duas vezes — ele roda de onde você o colocar. A versão portátil verifica novas versões por conta própria. As releases também incluem um ZIP portátil, um pacote MSIX pronto para a Store e `checksums.txt` (SHA-256) para verificação.

Você precisa do Windows 10 (versão 2004 ou mais recente) ou Windows 11. Veja [Instalação](docs/guides/installing.md) para transformações de idioma, implantação silenciosa e notas de gerenciadores de pacotes.

Para mudar o idioma ou a aparência, abra **Configurações → Aparência**. Há 25 idiomas, incluindo Chinês Tradicional (Taiwan); veja [Idiomas](docs/guides/localization.md).

## Privacidade e licença

O OpenTaskbar não coleta nada sobre você. A versão portátil verifica atualizações por padrão; desligue isso nas Configurações se não quiser a verificação. Caso contrário, ele só vai online quando você ativa um recurso que precisa disso, como o clima, e suas credenciais ficam no seu computador. Veja [PRIVACY.md](PRIVACY.md). É gratuito sob a licença MIT — veja [LICENSE](LICENSE).

<details>
<summary><strong>Detalhes técnicos (para desenvolvedores)</strong></summary>

Versão **v0.3.6-stable** (canal de desenvolvimento; releases estáveis são publicadas como `vX.Y.Z-stable`). A raiz do repositório é um workspace Cargo; execute todos os comandos abaixo a partir dela.

### Compilar e verificar

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # iniciar o dock
cargo run --bin OpenTaskBar -- --settings   # abrir apenas Configurações

# Builds dev e de teste mantêm apenas tabelas de linhas para crates do
# workspace e nenhuma informação de depuração para dependências (veja
# `[profile.dev]`). Para uma sessão completa de depuração, use:
cargo build --profile debugging              # saída: artifacts/cargo/debugging/

# Mesmos gates do CI
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

Compilar exige Rust 1.100+ (edição 2024, MSVC no Windows) e WiX 5.0.2 / Windows SDK para instaladores. Arquivos gerados de build e pacote ficam em `artifacts/`: intermediários do Cargo em `artifacts/cargo/`, arquivos portáteis e de release versionados em `artifacts/release/`, pacotes MSI em `artifacts/msi-rust/`, e trabalho e pacotes MSIX em `artifacts/msix-rust/`.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# Operações individuais (compile a carga portátil antes de MSI/MSIX).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # remove saídas de release, não o cache do Cargo

# Tamanho do alvo do Cargo e limpeza de perfis obsoletos (dry-run por padrão; --yes sem ele).
cargo xtask target status
cargo xtask target clean --dry-run
```

Releases de desenvolvimento usam automaticamente `vX.Y.Z-<SHA do Git HEAD com 8 caracteres>` (por exemplo `v0.3.5-0123abcd`); releases estáveis mantêm `vX.Y.Z-stable`. O workspace usa `X.Y.Z-dev` ou `X.Y.Z-stable`; tags antigas `dev.N` continuam aceitas por compatibilidade. O workflow Release aceita uma entrada de tag vazia. Tags explícitas devem corresponder à versão numérica do workspace, ao canal, à identidade MSIX e, para tags de commit, ao Git HEAD. Nenhuma versão de origem é incrementada automaticamente. O app embarca a tag de release e compara atualizações de desenvolvimento com a mesma base pelo horário de publicação no GitHub, não pela ordem do SHA. Caminhos do Windows são normalizados para ferramentas externas de empacotamento; o UPX opera em um nome de arquivo de staging relativo e verifica o EXE empacotado antes da promoção. A CLI de release nativa falha rápido e escreve saídas em `artifacts/`. `all` compila ambas as arquiteturas. O MSI inclui 24 transformações de idioma por arquitetura; o MSIX permanece sem assinatura para envio à Microsoft Store. EXEs portáteis e instaladores MSI não são assinados. O gerador de manifestos deriva hashes de gerenciadores de pacotes dos checksums de release verificados; o manifesto de release e os descritores WinGet/Scoop ficam em um artefato técnico de CI de 90 dias em vez de serem publicados como assets (os descritores são regeneráveis a partir de `checksums.txt` e da tag). A publicação continua sendo uma operação do GitHub Actions autorizada pelo proprietário; a CLI não publica. O Git é localizado automaticamente a partir do PATH, do registro do Git for Windows, de diretórios de instalação padrão e de locais portáteis/comuns de gerenciadores (incluindo GitHub Desktop). Para uma instalação incomum, defina `OPENTASKBAR_GIT` como o caminho absoluto do executável. `cargo xtask release doctor` reporta o caminho resolvido e a versão. Um checkout limpo do Git é obrigatório: o manifesto de release registra o commit de origem, a tag e o SHA-256 de cada artefato. O empacotamento verifica cada artefato e promove um diretório de staging verificado; em caso de falha, o pacote da release anterior com tag é mantido. Não execute comandos de release concorrentes. Se uma execução interrompida deixar `artifacts/release.backup` ou `artifacts/release.lock`, verifique que nenhum processo de release esteja ativo antes de recuperar o backup ou remover o bloqueio obsoleto. Teste o pipeline completo sem publicar via Actions → Manual Packaging → full_release no branch em revisão. A validação do WinGet usa o cliente winget instalado; se indisponível no CI, execute validate-manifests localmente. Os antigos scripts de empacotamento PowerShell foram aposentados.

Os testes cobrem a lógica determinística de configurações/i18n/recuperação do shell; o comportamento real no Windows precisa das verificações manuais em [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). Notas de design: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Área de trabalho

Um dock inferior reserva apenas sua barra visível e o espaço inferior, em cada monitor em que está. O Windows não reservará menos que a altura da barra de tarefas nativa enquanto essa barra está apenas oculta, então o OpenTaskbar também muda a barra de tarefas oculta para ocultamento automático enquanto o dock está rodando, inclusive quando o próprio dock permanece visível. O estado original é registrado primeiro no diário de recuperação e é restaurado pelo watchdog ou por `--restore`.

### Linha de comando

| Argumento | Efeito |
| :--- | :--- |
| *(nenhum)* | Adquirir o bloqueio de instância única, reparar um diário pendente, carregar configurações, executar o dock |
| `--settings` | Abrir apenas a janela de Configurações; sair quando ela fechar |
| `--restore` | Reproduzir o diário de recuperação da barra de tarefas/flyouts e sair |
| `--extract-icons` | Worker de extração de ícones dirigido via stdin/stdout |
| `--software-render` | Forçar renderização por software para este lançamento |
| `--update*` / `action=update*` | Argumentos de ativação do toast de atualização tratados pelo atualizador interno |

Não há modos de lançamento de gerenciador de arquivos nem de painel.

### Onde os dados são armazenados

Tudo vive em `%LOCALAPPDATA%\OpenTaskbar\`:

| Caminho | Conteúdo |
| :--- | :--- |
| `settings.json` | Preferências, geometria do dock, fixados, IDs de widgets, perfis |
| `widget-data.json` | Quick Notes, rascunhos de notas recuperáveis, tarefas Todo e referências de caminhos do File Drop |
| `log.txt` | Diagnósticos; rotacionado para `log.old.txt` |
| `Themes\` | Pacotes de temas instalados |
| `secrets\` | Credenciais de provedores protegidas por DPAPI |
| `rust-cache\icon-cache\` | Ícones extraídos |
| `taskbar-state.txt`, `flyout-positions.txt` | Diários de recuperação |
| `OpenTaskbarWatchdog.exe` | Watchdog em tempo de execução extraído do EXE do app para recuperação de falhas |

Chaves desconhecidas de configurações são preservadas ao salvar, JSON inválido é feito backup antes que os padrões sejam restaurados, e nenhum segredo é escrito no log ou em arquivos `.otbackup`. O antigo layout de pastas separadas foi aposentado; importe um backup completo para migrar dele.

### Catálogo de widgets

O catálogo integrado é gerado a partir de `crates/opentaskbar-app/src/widgets/registry.rs` e contém 43 cartões: Hora e Clima (Relógio e Data, Prayer, Clima, Progresso do Dia, Cronômetro, Contagem Regressiva), Sistema e Hardware (Estatísticas do Sistema, Velocidade da Rede, Bateria, Bateria Bluetooth, Armazenamento), Cotas de IA (Claude, Codex, OpenCode, Copilot, DeepSeek, Ollama, Kimi, OpenRouter, Cursor), Mídia e Controles (Mídia, Áudio, Configurações Rápidas, Layout do Teclado), Produtividade (Foco, Captura de Tela, Quick Notes, Todo, File Drop, Histórico da Área de Transferência, Email), Finanças (Moedas, Cripto, Bolsa) e Desenvolvedor (Git Status, GitHub Activity, Resend, Linear, Supabase, GitHub Notifications, GitHub Activity, GitHub Overview, LeetCode). Folder Stacks e App Groups são ajudantes exclusivos do dock, não cartões do catálogo; Mostrar Área de Trabalho é uma ação do shell sem chip no dock. Widgets personalizados rodam como processos locais separados e são adicionados ao catálogo dinamicamente.

### Estrutura do código

| Crate | Responsabilidade |
| :--- | :--- |
| `opentaskbar-core` | Esquema de configurações, i18n (15 catálogos), caminhos, logging, lógica determinística |
| `opentaskbar-shell` | Diário da barra de tarefas, reserva AppBar, reposicionamento de flyouts, watchdog |
| `opentaskbar-app` | Dock DirectComposition e UI de Configurações GPUI, catálogo de widgets, camada de plataforma Win32 |

Recursos incluídos vivem em `resources/fonts/`, `resources/assets/` e `resources/themes/`; a raiz também contém `packaging/msix/`, e `tools/watchdog/`. Guias do usuário ficam em `docs/guides/`, notas de engenharia em `docs/development/`. O CI vive em `.github/workflows/`: `ci.yml` (fmt, clippy, testes, build de debug, verificação x86, MSRV, política de dependências, gates de código e locale) e `release.yml` (empacotamento com atestação SLSA e varredura opcional do VirusTotal).

### Flags de recursos

Flags são lidas de `DockSettings.extra`; os padrões correspondem ao código.

| Flag | Padrão | Efeito |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | Descoberta por registro e faixa da bandeja deixam a bandeja nativa intocada |
| `native_flyout_reposition` | `true` | Posicionamento de Iniciar/Pesquisar/Central de Controle cancelável por geração; `false` usa o posicionamento legado apenas com diário |
| `enable_vertical_dock` | `true` | Bordas esquerda/direita habilitadas; `false` força Inferior |

O editor de temas, a leitura de bateria do fabricante e os fluxos de login de IA estão sempre disponíveis; não são bloqueados por flags de configurações.

</details>
