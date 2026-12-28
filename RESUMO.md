**RESUMO**

**28/12/2026**

* Versão em Rust da interface do claude-tools. A lógica fica em src/manager.rs, as ações em src/api.rs, a tela em src/ui.rs e a abertura em src/main.rs.
* O código não tem comentários, a pedido do usuário.
* v1.0.1: o link do login abre inteiro, sem passar pelo cmd. O claude.cmd do npm é encontrado. Arquivo com texto inválido gera erro e não é alterado. Cancelar o login encerra também os processos filhos. Erro no settings.json do T3 Code aparece na tela. Erro interno vira mensagem. Os dados do WebView2 ficam em %LOCALAPPDATA%\Claude Manager.
* Falta testar um login real completo.
* v2.0.0: a tela virou WinUI 3 nativo em Rust, com a biblioteca windows-reactor da Microsoft. O WebView2 saiu. Precisa do Windows App Runtime 2.6.4 ou mais novo. Uma segunda abertura só traz a janela que já existe. A biblioteca ainda é prévia e pode mudar entre versões.
