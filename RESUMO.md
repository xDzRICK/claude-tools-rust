**RESUMO**

**28/12/2026**

* Versão em Rust da interface do claude-tools. A lógica fica em src/manager.rs, as ações em src/api.rs, a tela em src/ui.rs e a abertura em src/main.rs.
* O código não tem comentários, a pedido do usuário.
* v1.0.1: o link do login abre inteiro, sem passar pelo cmd. O claude.cmd do npm é encontrado. Arquivo com texto inválido gera erro e não é alterado. Cancelar o login encerra também os processos filhos. Erro no settings.json do T3 Code aparece na tela. Erro interno vira mensagem. Os dados do WebView2 ficam em %LOCALAPPDATA%\Claude Manager.
* Falta testar um login real completo.
* v2.0.0: a tela virou WinUI 3 nativo em Rust, com a biblioteca windows-reactor da Microsoft. O WebView2 saiu. Precisa do Windows App Runtime 2.6.4 ou mais novo. Uma segunda abertura só traz a janela que já existe. A biblioteca ainda é prévia e pode mudar entre versões.
* v2.1.0: senha opcional por conta, em src/vault.rs. Trancar transforma a pasta em um arquivo criptografado em %USERPROFILE%\.cofre-claude (Argon2id, X25519 e XChaCha20-Poly1305). O original só é apagado depois que o cofre é lido de volta e conferido. Se o programa for interrompido, a próxima abertura conserta. Não apague a pasta .cofre-claude: ela contém as contas trancadas. Sem a senha não há recuperação. A conta padrão .claude não pode ser trancada.
* v2.2.0: em src/extra.rs. Limpeza profunda, conversas uma por uma, cópias com restauração em %USERPROFILE%\.copias-claude e limpeza do Claude Desktop. As cópias de conta com senha são criptografadas, e as antigas também ao trancar. A troca do Machine ID do Windows e da identidade do Claude Desktop ficou de fora de propósito.
