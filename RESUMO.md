**RESUMO**

**28/12/2026**

* Versão em Rust da interface do claude-tools. A lógica fica em src/manager.rs, a ligação com a tela em src/api.rs e a janela em src/main.rs.
* O assets/index.html é igual ao ui/index.html do claude-tools.
* O código não tem comentários, a pedido do usuário.
* v1.0.1: o link do login abre inteiro, sem passar pelo cmd. O claude.cmd do npm é encontrado. Arquivo com texto inválido gera erro e não é alterado. Cancelar o login encerra também os processos filhos. Erro no settings.json do T3 Code aparece na tela. Erro interno vira mensagem. Os dados do WebView2 ficam em %LOCALAPPDATA%\Claude Manager.
* Falta testar um login real completo.
