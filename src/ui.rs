use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use windows_reactor::*;

use crate::api::{respond, ApiState};

const BG: Color = Color::rgb(0x14, 0x13, 0x12);
const SIDE: Color = Color::rgb(0x19, 0x17, 0x16);
const RAISE: Color = Color::rgb(0x21, 0x1f, 0x1d);
const HOVER: Color = Color::rgb(0x33, 0x2e, 0x2a);
const LINE: Color = Color::rgb(0x31, 0x2d, 0x2a);
const TEXT: Color = Color::rgb(0xf1, 0xec, 0xe6);
const MUTED: Color = Color::rgb(0xaa, 0xa1, 0x98);
const ACCENT: Color = Color::rgb(0xec, 0x8a, 0x61);
const ACCENT_HOVER: Color = Color::rgb(0xf5, 0x9b, 0x74);
const ACCENT_INK: Color = Color::rgb(0x26, 0x12, 0x0a);
const GOOD: Color = Color::rgb(0x93, 0xc4, 0x8c);
const WARN: Color = Color::rgb(0xe6, 0xbd, 0x6a);
const BAD: Color = Color::rgb(0xff, 0xb3, 0xaa);
const BAD_BG: Color = Color::rgb(0x3a, 0x1e, 0x1b);
const BAD_HOVER: Color = Color::rgb(0x4c, 0x25, 0x20);
const WARN_BG: Color = Color::rgb(0x37, 0x2b, 0x17);
const GOOD_BG: Color = Color::rgb(0x1f, 0x30, 0x20);
const MONO: &str = "Cascadia Mono, Consolas";

const PARTS: [(&str, &str, Color); 4] = [
    ("projects", "Conversas", ACCENT),
    ("plugins", "Plugins", Color::rgb(0xd9, 0xc3, 0xa0)),
    ("cleanable", "Pode limpar", Color::rgb(0x6f, 0xa8, 0xa0)),
    ("other", "Outros", Color::rgb(0x5b, 0x54, 0x4e)),
];
const FOLDERS: [(&str, &str); 7] = [
    ("sessions", "Sessões"),
    ("cache", "Cache"),
    ("telemetry", "Telemetria"),
    ("backups", "Backups"),
    ("file-history", "Histórico de arquivos"),
    ("downloads", "Downloads do perfil"),
    ("projects", "Conversas"),
];
const IDS: [(&str, &str); 4] = [
    ("email", "E-mail"),
    ("accountUuid", "ID da conta"),
    ("userID", "userID"),
    ("machineID", "machineID"),
];

type Reply = Result<Value, String>;

pub fn api_state() -> &'static Arc<Mutex<ApiState>> {
    static STATE: OnceLock<Arc<Mutex<ApiState>>> = OnceLock::new();
    STATE.get_or_init(|| Arc::new(Mutex::new(ApiState::new())))
}

fn call(method: &str, args: Value) -> Reply {
    let mut reply = respond(api_state(), method, &args);
    if reply["ok"] == json!(true) {
        Ok(reply["data"].take())
    } else {
        Err(reply["error"].as_str().unwrap_or("Erro interno do programa.").to_string())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Overview,
    Clean,
    Compare,
    Vault,
    Chats,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Ask {
    Clean,
    Setup,
    DeleteChat,
    RestoreCopy,
    DeleteCopy,
    Desktop,
}

#[derive(Clone)]
pub enum Msg {
    Started(Reply, Reply),
    Loaded(Reply),
    Refresh,
    Select(String),
    ShowOverview,
    ShowClean,
    ShowCompare,
    ShowVault,
    ShowChats,
    Chats(Reply),
    Deep(bool),
    KeepCopy(bool),
    Ask(Ask, Value),
    MoreChats,
    Done(&'static str, Reply, Reply),
    DesktopDone(Reply),
    PasswordNew,
    PasswordMade(Reply),
    Field(usize, String),
    CopySecret(String),
    Protect,
    Lock,
    LockAll,
    LockedAll(Reply, Reply),
    Unlock,
    ChangePassword,
    RemovePassword,
    LockOnClose(bool),
    VaultDone(&'static str, Reply, Reply),
    Simulated(Reply, Reply),
    Projects(bool),
    Rotate(bool),
    AskClean,
    AskSetup,
    Confirm,
    Dismiss,
    Cleaned(Reply, Reply),
    SetupDone(Reply, Reply),
    CloseSetup,
    AutoClean(bool),
    AutoCleanSet(bool, Reply),
    Cleaner(bool),
    CleanerOpened(Reply),
    Harden,
    Hardened(Reply, Reply),
    Mark,
    Marked(Reply),
    Compare,
    Compared(Reply),
    OpenFolder,
    Copy(String),
    Copied(Reply),
    Quiet(Reply),
    ToggleMask,
    HideToast,
    LoginStart,
    LoginStarted(Reply),
    LoginPoll,
    LoginState(Reply),
    LoginOpen,
    LoginCode(String),
    LoginSend,
    LoginSent(Reply),
    LoginClose,
}

pub struct Ui {
    profiles: Vec<Value>,
    machine_id: String,
    selected: Option<String>,
    tab: Tab,
    projects: bool,
    rotate: bool,
    items: Option<Vec<Value>>,
    result: Option<Value>,
    marked: HashMap<String, String>,
    busy: bool,
    loaded: bool,
    masked: bool,
    toast: Option<(String, bool)>,
    toast_timer: Option<ComponentTimer>,
    ask: Ask,
    asking: bool,
    setup: Option<Value>,
    login: Option<Value>,
    code: String,
    poll: Option<ComponentTimer>,
    fields: [String; 3],
    generated: Option<String>,
    waiting: Option<&'static str>,
    deep: bool,
    keep_copy: bool,
    copies: Vec<Value>,
    chats: Option<Vec<Value>>,
    chats_shown: usize,
    target: Value,
    desktop: bool,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}

fn mb(value: f64) -> String {
    let text = format!("{:.1}", value);
    let (whole, decimal) = text.split_once('.').unwrap_or((&text, "0"));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    format!("{},{}", out, decimal)
}

fn small(value: f64) -> String {
    if value < 0.1 {
        "menos de 0,1 MB".to_string()
    } else {
        format!("{} MB", mb(value))
    }
}

fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn shown(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

fn count(value: &Value) -> usize {
    value.as_u64().unwrap_or(0) as usize
}

fn label(text: impl AsRef<str>) -> TextBlock {
    TextBlock::new().text(text).font_size(14.0).foreground(TEXT).text_wrapping(TextWrapping::Wrap)
}

fn muted(text: impl AsRef<str>) -> TextBlock {
    label(text).foreground(MUTED)
}

fn mono(text: impl AsRef<str>) -> TextBlock {
    label(text).font_size(12.5).font_family(MONO)
}

fn heading(text: impl AsRef<str>) -> TextBlock {
    label(text).font_size(18.0).font_weight(FontWeight::SEMI_BOLD).margin(Thickness::new(0.0, 0.0, 0.0, 6.0))
}

fn alert(text: impl AsRef<str>, background: Color, foreground: Color) -> View {
    Border::new()
        .background(background)
        .corner_radius(8.0)
        .padding(Thickness::xy(16.0, 11.0))
        .margin(Thickness::xy(0.0, 8.0))
        .content(label(text).foreground(foreground))
        .into()
}

fn stack(children: Vec<View>) -> StackPanel {
    StackPanel::new().spacing(8.0).children(children)
}

fn row(children: Vec<View>) -> StackPanel {
    StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children(children)
}

fn palette(prefix: &str, normal: Color, hover: Color, ink: Color) -> ResourceOverrides {
    ResourceOverrides::new()
        .set(format!("{}Background", prefix), normal)
        .set(format!("{}BackgroundPointerOver", prefix), hover)
        .set(format!("{}BackgroundPressed", prefix), hover)
        .set(format!("{}Foreground", prefix), ink)
        .set(format!("{}ForegroundPointerOver", prefix), ink)
        .set(format!("{}ForegroundPressed", prefix), ink)
}

fn button(text: &str, enabled: bool, click: Callback<()>) -> Button {
    Button::new().is_enabled(enabled).on_click(click).automation_name(text).content(text)
}

fn line_item(texts: Vec<View>, buttons: Vec<View>) -> View {
    Border::new()
        .border_brush(LINE)
        .border_thickness(Thickness::new(0.0, 1.0, 0.0, 0.0))
        .padding(Thickness::xy(0.0, 7.0))
        .content(Grid::new().columns([GridLength::STAR, GridLength::Auto]).column_spacing(14.0).children((
            StackPanel::new().vertical_alignment(VerticalAlignment::Center).children(texts),
            row(buttons).grid_column(1).vertical_alignment(VerticalAlignment::Center),
        )))
        .into()
}

fn primary(text: &str, enabled: bool, click: Callback<()>) -> Button {
    button(text, enabled, click)
        .style(ButtonStyle::Accent)
        .resource_overrides(palette("AccentButton", ACCENT, ACCENT_HOVER, ACCENT_INK))
}

fn danger(text: &str, enabled: bool, click: Callback<()>) -> Button {
    button(text, enabled, click).resource_overrides(palette("Button", BAD_BG, BAD_HOVER, BAD))
}

impl Ui {
    fn current(&self) -> Option<&Value> {
        let selected = self.selected.as_deref()?;
        self.profiles.iter().find(|p| p["path"].as_str() == Some(selected))
    }

    fn secret(&self, text: String) -> String {
        if self.masked {
            "••••••••".to_string()
        } else {
            text
        }
    }

    fn notify(&mut self, text: impl Into<String>, bad: bool, context: &ComponentContext<Self>) {
        self.toast = Some((text.into(), bad));
        let seconds = if bad { 7 } else { 3 };
        self.toast_timer = Some(context.set_timeout(Duration::from_secs(seconds), Msg::HideToast));
    }

    fn apply(&mut self, reply: Reply, context: &ComponentContext<Self>) {
        self.busy = false;
        self.waiting = None;
        self.loaded = true;
        match reply {
            Ok(data) => {
                self.profiles = data["profiles"].as_array().cloned().unwrap_or_default();
                self.machine_id = string(&data["machineId"]);
                self.desktop = data["desktop"] == json!(true);
                if self.current().is_none() {
                    self.selected = self.profiles.first().map(|p| string(&p["path"]));
                }
            }
            Err(e) => self.notify(e, true, context),
        }
    }

    fn work(&mut self, context: &ComponentContext<Self>, job: impl FnOnce() -> Msg + Send + 'static) {
        self.busy = true;
        context.spawn_background(move |_| job());
    }

    fn simulate(&mut self, context: &ComponentContext<Self>) {
        self.items = None;
        self.result = None;
        let (Some(path), projects, deep) = (self.selected.clone(), self.projects, self.deep) else {
            return;
        };
        self.work(context, move || {
            let items = call("simulate", json!([path, projects, deep]));
            Msg::Simulated(items, call("copies", json!([path])))
        });
    }

    fn open_tab(&mut self, tab: Tab, context: &ComponentContext<Self>) {
        self.tab = tab;
        self.clear_secrets();
        if self.is_locked() {
            return;
        }
        self.result = None;
        self.items = None;
        if tab == Tab::Clean {
            self.simulate(context);
        }
        if tab == Tab::Chats {
            self.chats = None;
            self.chats_shown = 40;
            if let Some(path) = self.selected.clone() {
                self.work(context, move || Msg::Chats(call("conversations", json!([path]))));
            }
        }
    }

    fn copies_section(&self, profile: &Value, idle: bool, context: &ViewContext<Self>) -> Vec<View> {
        if self.copies.is_empty() {
            return Vec::new();
        }
        let mut body: Vec<View> = vec![
            heading("Cópias guardadas").margin(Thickness::new(0.0, 26.0, 0.0, 0.0)).into(),
            muted("Restaurar devolve os arquivos apagados e o .claude.json daquele momento. Enquanto a cópia existir, os dados continuam no PC.").into(),
        ];
        if self.copies.iter().any(|c| c["encrypted"] == json!(true)) {
            body.push(muted("As cópias criptografadas pedem a senha da conta para restaurar.").into());
            if profile["protected"] == json!(true) {
                body.push(self.password_field(0, "Senha da conta", idle, context));
            }
        }
        for copy in &self.copies {
            let when = string(&copy["when"]);
            let kind = if copy["encrypted"] == json!(true) { "criptografada" } else { "sem senha" };
            body.push(line_item(
                vec![label(&when).into(), muted(format!("{}, {}", small(copy["size"].as_f64().unwrap_or(0.0)), kind)).font_size(12.5).into()],
                vec![
                    button("Restaurar", idle, context.message(Msg::Ask(Ask::RestoreCopy, copy.clone()))).automation_name(format!("Restaurar {}", when)).into(),
                    danger("Apagar", idle, context.message(Msg::Ask(Ask::DeleteCopy, copy.clone()))).automation_name(format!("Apagar cópia {}", when)).into(),
                ],
            ));
        }
        body
    }

    fn chats_page(&self, idle: bool, context: &ViewContext<Self>) -> View {
        let Some(chats) = &self.chats else {
            return muted("Lendo as conversas").into();
        };
        if chats.is_empty() {
            return alert("Nenhuma conversa guardada nesta conta.", GOOD_BG, GOOD);
        }
        let mut body: Vec<View> = vec![
            heading(plural(chats.len(), "conversa", "conversas")).into(),
            muted("Apague só as que quiser. Junto vão o histórico de arquivos e as tarefas daquela conversa. As conversas guardadas pelo T3 Code não mudam.").into(),
        ];
        for chat in chats.iter().take(self.chats_shown) {
            let title = string(&chat["title"]);
            let detail = format!("{}, {}, {}", string(&chat["when"]), small(chat["size"].as_f64().unwrap_or(0.0)), self.secret(string(&chat["folder"])));
            body.push(line_item(
                vec![
                    label(self.secret(title.clone())).into(),
                    muted(detail).font_size(12.0).text_wrapping(TextWrapping::NoWrap).text_trimming(TextTrimming::CharacterEllipsis).into(),
                ],
                vec![danger("Apagar", idle, context.message(Msg::Ask(Ask::DeleteChat, chat.clone())))
                    .automation_name(if self.masked { "Apagar conversa".to_string() } else { format!("Apagar conversa {}", title) })
                    .into()],
            ));
        }
        if chats.len() > self.chats_shown {
            body.push(button("Mostrar mais", idle, context.message(Msg::MoreChats)).into());
        }
        stack(body).into()
    }

    fn is_locked(&self) -> bool {
        self.current().is_some_and(|p| p["locked"] == json!(true))
    }

    fn clear_secrets(&mut self) {
        self.fields = Default::default();
        self.generated = None;
    }

    fn vault_work(&mut self, waiting: &'static str, done: &'static str, method: &'static str, by_path: bool, secrets: &[usize], context: &ComponentContext<Self>) {
        let Some(profile) = self.current() else {
            return;
        };
        let mut args = vec![profile[if by_path { "path" } else { "name" }].clone()];
        args.extend(secrets.iter().map(|i| json!(self.fields[*i])));
        self.waiting = Some(waiting);
        self.work(context, move || {
            let reply = call(method, Value::Array(args));
            Msg::VaultDone(done, reply, call("load", json!([])))
        });
    }

    fn password_field(&self, index: usize, name: &str, idle: bool, context: &ViewContext<Self>) -> View {
        PasswordBox::new()
            .password(&self.fields[index])
            .placeholder_text(name)
            .automation_name(name)
            .is_enabled(idle)
            .max_width(420.0)
            .horizontal_alignment(HorizontalAlignment::Left)
            .width(420.0)
            .on_password_changed(context.callback(move |text: std::rc::Rc<str>| Msg::Field(index, text.to_string())))
            .into()
    }

    fn new_password(&self, idle: bool, context: &ViewContext<Self>) -> Vec<View> {
        let mut body: Vec<View> = vec![button("Gerar senha forte", idle, context.message(Msg::PasswordNew)).into()];
        if let Some(password) = &self.generated {
            body.push(mono(password).font_size(18.0).is_text_selection_enabled(true).into());
            body.push(alert("Guarde esta senha agora, fora deste PC. Ela não fica salva. Sem ela, a conta trancada não abre nunca mais.", WARN_BG, WARN));
            body.push(button("Copiar senha", idle, context.message(Msg::CopySecret(password.clone()))).into());
        }
        body.push(self.password_field(1, "Senha nova", idle, context));
        body.push(self.password_field(2, "Repita a senha nova", idle, context));
        body
    }

    fn vault_page(&self, profile: &Value, idle: bool, context: &ViewContext<Self>) -> View {
        let mut body: Vec<View> = Vec::new();
        if profile["protected"] != json!(true) {
            body.push(heading("Proteger esta conta com senha").into());
            body.push(muted("A senha é opcional. Sem ela, a conta funciona normalmente. Ao trancar, a pasta inteira vira um arquivo criptografado: login, conversas e configurações. Sem a senha, ninguém abre, nem copiando o arquivo.").into());
            body.extend(self.new_password(idle, context));
            body.push(primary("Criar senha", idle, context.message(Msg::Protect)).into());
        } else {
            body.push(heading("Conta com senha").into());
            body.push(muted("A conta está aberta agora. Enquanto estiver aberta, quem usa este usuário do Windows consegue ver os arquivos dela.").into());
            body.push(primary("Trancar agora", idle, context.message(Msg::Lock)).into());
            body.push(
                CheckBox::new()
                    .is_checked(profile["lockOnClose"] == json!(true))
                    .is_enabled(idle)
                    .automation_name("Trancar ao fechar o programa")
                    .on_is_checked_changed(context.callback(|on: Option<bool>| Msg::LockOnClose(on.unwrap_or(false))))
                    .content(label("Trancar ao fechar o programa"))
                    .into(),
            );
            body.push(heading("Trocar ou tirar a senha").margin(Thickness::new(0.0, 26.0, 0.0, 0.0)).into());
            body.push(self.password_field(0, "Senha atual", idle, context));
            body.extend(self.new_password(idle, context));
            body.push(
                row(vec![
                    button("Trocar senha", idle, context.message(Msg::ChangePassword)).into(),
                    danger("Tirar a senha", idle, context.message(Msg::RemovePassword)).into(),
                ])
                .into(),
            );
        }
        body.push(alert("O que a senha não esconde: o T3 Code guarda as conversas dele em outro lugar, comum a todos que usam este usuário do Windows.", WARN_BG, WARN));
        stack(body).into()
    }

    fn locked_page(&self, profile: &Value, idle: bool, context: &ViewContext<Self>) -> View {
        stack(vec![
            label(string(&profile["name"])).font_size(30.0).font_weight(FontWeight::SEMI_BOLD).into(),
            muted("Conta trancada. Digite a senha para abrir.").into(),
            self.password_field(0, "Senha", idle, context),
            primary("Abrir conta", idle, context.message(Msg::Unlock)).into(),
        ])
        .into()
    }

    fn login_stage(&self) -> &str {
        self.login.as_ref().and_then(|l| l["stage"].as_str()).unwrap_or("")
    }

    fn sidebar(&self, idle: bool, context: &ViewContext<Self>) -> View {
        let mut list: Vec<View> = Vec::new();
        for profile in &self.profiles {
            let path = string(&profile["path"]);
            let name = string(&profile["name"]);
            let email = shown(&profile["ids"]["email"]);
            let healthy = email.is_some() && profile["privacy"] == json!(true);
            let active = self.selected.as_deref() == Some(path.as_str());
            let detail = match email {
                Some(email) => self.secret(email),
                None if profile["locked"] == json!(true) => "Trancada".to_string(),
                None => "Sem login".to_string(),
            };
            let healthy = healthy || profile["locked"] == json!(true);
            list.push(
                Border::new()
                    .background(if active { HOVER } else { SIDE })
                    .corner_radius(8.0)
                    .content(
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .is_enabled(idle)
                            .automation_name(&name)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .horizontal_content_alignment(HorizontalAlignment::Stretch)
                            .on_click(context.message(Msg::Select(path)))
                            .content(
                                Grid::new().columns([GridLength::STAR, GridLength::Auto]).children((
                                    StackPanel::new().children((
                                        label(&name).font_weight(FontWeight::SEMI_BOLD).text_wrapping(TextWrapping::NoWrap).text_trimming(TextTrimming::CharacterEllipsis),
                                        muted(detail).font_size(12.5).text_wrapping(TextWrapping::NoWrap).text_trimming(TextTrimming::CharacterEllipsis),
                                    )),
                                    Ellipse::new()
                                        .grid_column(1)
                                        .width(8.0)
                                        .height(8.0)
                                        .vertical_alignment(VerticalAlignment::Center)
                                        .fill(if healthy { GOOD } else { WARN }),
                                )),
                            ),
                    )
                    .into(),
            );
        }
        let wide = HorizontalAlignment::Stretch;
        let mut bottom: Vec<View> = Vec::new();
        if self.desktop {
            bottom.push(button("Limpar Claude Desktop", idle, context.message(Msg::Ask(Ask::Desktop, Value::Null))).horizontal_alignment(wide).into());
        }
        Border::new()
            .background(SIDE)
            .border_brush(LINE)
            .border_thickness(Thickness::new(0.0, 0.0, 1.0, 0.0))
            .padding(Thickness::uniform(14.0))
            .content(
                Grid::new().rows([GridLength::Auto, GridLength::STAR, GridLength::Auto]).row_spacing(14.0).children((
                    stack(vec![
                        primary("Adicionar conta", idle, context.message(Msg::LoginStart)).horizontal_alignment(wide).into(),
                        button("Proteger todos os perfis", idle, context.message(Msg::Harden)).horizontal_alignment(wide).into(),
                        button("Trancar todas", idle, context.message(Msg::LockAll)).horizontal_alignment(wide).into(),
                    ]),
                    ScrollViewer::new().grid_row(1).content(StackPanel::new().spacing(4.0).margin(Thickness::new(0.0, 0.0, 14.0, 0.0)).children(list)),
                    stack({
                        bottom.push(button("Criar perfil sem login", idle, context.message(Msg::AskSetup)).horizontal_alignment(wide).into());
                        bottom.push(muted("Machine ID do PC").font_size(12.5).into());
                        bottom.push(mono(self.secret(self.machine_id.clone())).font_size(11.0).into());
                        bottom
                    })
                    .grid_row(2),
                )),
            )
            .into()
    }

    fn id_row(&self, name: &str, value: Option<String>, empty: &str, note: Option<&str>, context: &ViewContext<Self>) -> View {
        let mut body: Vec<View> = vec![match &value {
            Some(value) => mono(self.secret(value.clone())).into(),
            None => muted(empty).font_size(12.5).into(),
        }];
        if let Some(note) = note {
            body.push(muted(note).font_size(12.0).into());
        }
        let mut cells: Vec<View> = vec![
            muted(name).vertical_alignment(VerticalAlignment::Center).into(),
            StackPanel::new().grid_column(1).vertical_alignment(VerticalAlignment::Center).children(body).into(),
        ];
        if let Some(value) = value {
            cells.push(
                button("Copiar", true, context.message(Msg::Copy(value)))
                    .style(ButtonStyle::Subtle)
                    .automation_name(format!("Copiar {}", name))
                    .grid_column(2)
                    .into(),
            );
        }
        Border::new()
            .border_brush(LINE)
            .border_thickness(Thickness::new(0.0, 1.0, 0.0, 0.0))
            .padding(Thickness::xy(0.0, 7.0))
            .content(
                Grid::new()
                    .columns([GridLength::Pixel(160.0), GridLength::STAR, GridLength::Auto])
                    .column_spacing(14.0)
                    .children(cells),
            )
            .into()
    }

    fn overview(&self, profile: &Value, context: &ViewContext<Self>) -> View {
        let mut body: Vec<View> = vec![
            heading("Identificadores").into(),
            self.id_row("Account ID", shown(&profile["accountId"]), "", Some("Rótulo aleatório deste programa, muda a cada leitura"), context),
        ];
        for (key, name) in IDS {
            let empty = if key == "userID" || key == "machineID" { "Ainda não criado" } else { "Sem login" };
            body.push(self.id_row(name, shown(&profile["ids"][key]), empty, None, context));
        }
        body.push(self.id_row("Machine ID do PC", Some(self.machine_id.clone()), "", None, context));
        body.push(
            label(format!("{} MB", mb(profile["size"].as_f64().unwrap_or(0.0))))
                .font_size(44.0)
                .font_weight(FontWeight::SEMI_BOLD)
                .margin(Thickness::new(0.0, 22.0, 0.0, 0.0))
                .into(),
        );
        let sizes: Vec<(f64, Color)> = PARTS
            .iter()
            .map(|(key, _, color)| (profile["parts"][*key].as_f64().unwrap_or(0.0), *color))
            .filter(|(size, _)| *size > 0.0)
            .collect();
        if !sizes.is_empty() {
            let bars: Vec<View> = sizes
                .iter()
                .enumerate()
                .map(|(i, (_, color))| Border::new().grid_column(i as i32).background(*color).corner_radius(4.0).into())
                .collect();
            body.push(
                Grid::new()
                    .height(24.0)
                    .column_spacing(3.0)
                    .columns(sizes.iter().map(|(size, _)| GridLength::Star(*size).min(4.0)).collect::<Vec<_>>())
                    .children(bars)
                    .into(),
            );
        }
        let legend: Vec<View> = PARTS
            .iter()
            .enumerate()
            .map(|(i, (key, name, color))| {
                let size = profile["parts"][*key].as_f64().unwrap_or(0.0);
                StackPanel::new()
                    .grid_column(i as i32)
                    .children((
                        row(vec![
                            Ellipse::new().width(9.0).height(9.0).fill(*color).vertical_alignment(VerticalAlignment::Center).into(),
                            muted(name).into(),
                        ]),
                        label(if size > 0.0 { small(size) } else { "vazio".to_string() }).font_weight(FontWeight::SEMI_BOLD),
                    ))
                    .into()
            })
            .collect();
        body.push(Grid::new().columns([GridLength::STAR; 4]).children(legend).into());
        let counts = &profile["counts"];
        body.push(
            muted(format!(
                "Itens nas pastas: {} em projetos, {} em sessões e {} em telemetria",
                count(&counts["projects"]),
                count(&counts["sessions"]),
                count(&counts["telemetry"])
            ))
            .font_size(12.5)
            .into(),
        );
        stack(body).into()
    }

    fn comparison(&self, result: &Value) -> View {
        let (before, after) = (&result["before"], &result["after"]);
        let mut lines: Vec<(String, String, String, bool)> = vec![(
            "Tamanho".to_string(),
            format!("{} MB", mb(before["size"].as_f64().unwrap_or(0.0))),
            format!("{} MB", mb(after["size"].as_f64().unwrap_or(0.0))),
            false,
        )];
        for (key, name) in FOLDERS {
            let items = |side: &Value| plural(count(&side["items"][key]), "item", "itens");
            lines.push((name.to_string(), items(before), items(after), false));
        }
        for (key, name) in [("cache", "Conteúdo do cache"), ("projects", "Conteúdo das conversas")] {
            lines.push((name.to_string(), string(&before["hashes"][key]), string(&after["hashes"][key]), false));
        }
        for (key, name) in IDS {
            let id = |side: &Value| shown(&side["ids"][key]).unwrap_or_else(|| "vazio".to_string());
            lines.push((name.to_string(), id(before), id(after), true));
        }
        let columns = [GridLength::Pixel(170.0), GridLength::STAR, GridLength::STAR, GridLength::Pixel(64.0)];
        let mut rows: Vec<View> = vec![Grid::new()
            .columns(columns)
            .column_spacing(12.0)
            .children((muted("Dado"), muted("Antes").grid_column(1), muted("Depois").grid_column(2)))
            .into()];
        for (name, a, b, secret) in lines {
            let same = a == b;
            let show = |text: String| if secret { mono(self.secret(text)) } else { label(text) };
            rows.push(
                Border::new()
                    .border_brush(LINE)
                    .border_thickness(Thickness::new(0.0, 1.0, 0.0, 0.0))
                    .padding(Thickness::xy(0.0, 7.0))
                    .content(Grid::new().columns(columns).column_spacing(12.0).children((
                        label(name),
                        show(a).grid_column(1),
                        show(b).grid_column(2),
                        label(if same { "Igual" } else { "Mudou" }).foreground(if same { MUTED } else { ACCENT }).grid_column(3),
                    )))
                    .into(),
            );
        }
        StackPanel::new().margin(Thickness::new(0.0, 12.0, 0.0, 0.0)).children(rows).into()
    }

    fn cleaning(&self, profile: &Value, idle: bool, context: &ViewContext<Self>) -> View {
        if let Some(result) = &self.result {
            let errors: Vec<String> = result["errors"].as_array().map(|a| a.iter().map(string).collect()).unwrap_or_default();
            let mut body: Vec<View> = vec![heading(plural(count(&result["removed"]), "item apagado", "itens apagados")).into()];
            if !errors.is_empty() {
                let title = plural(errors.len(), "item não pôde ser apagado", "itens não puderam ser apagados");
                body.push(alert(format!("{}\n{}", title, errors.join("\n")), BAD_BG, BAD));
            }
            body.push(self.comparison(result));
            body.push(button("Voltar", idle, context.message(Msg::ShowClean)).into());
            return stack(body).into();
        }
        let mut body: Vec<View> = vec![muted(
            "Esta lista é a simulação. Nada é apagado até você confirmar. A limpeza remove dados locais. Os IDs só mudam se você marcar a opção abaixo.",
        )
        .into()];
        if profile["inUse"] == json!(true) {
            body.push(alert("O Claude está aberto neste perfil. Feche-o antes de limpar.", WARN_BG, WARN));
        }
        body.push(
            CheckBox::new()
                .is_checked(self.projects)
                .is_enabled(idle)
                .automation_name("Incluir as conversas (projects)")
                .on_is_checked_changed(context.callback(|on: Option<bool>| Msg::Projects(on.unwrap_or(false))))
                .content(label("Incluir as conversas (projects)"))
                .into(),
        );
        body.push(
            CheckBox::new()
                .is_checked(self.rotate)
                .is_enabled(idle)
                .automation_name("Também trocar os IDs locais (pode exigir novo login)")
                .on_is_checked_changed(context.callback(|on: Option<bool>| Msg::Rotate(on.unwrap_or(false))))
                .content(label("Também trocar os IDs locais (pode exigir novo login)"))
                .into(),
        );
        for (name, on, message) in [
            ("Limpeza profunda (logs, histórico, estatísticas, cópias antigas e nomes de projetos)", self.deep, Msg::Deep as fn(bool) -> Msg),
            ("Guardar uma cópia antes de apagar", self.keep_copy, Msg::KeepCopy as fn(bool) -> Msg),
        ] {
            body.push(
                CheckBox::new()
                    .is_checked(on)
                    .is_enabled(idle)
                    .automation_name(name)
                    .on_is_checked_changed(context.callback(move |on: Option<bool>| message(on.unwrap_or(false))))
                    .content(label(name))
                    .into(),
            );
        }
        if self.deep {
            body.push(muted("O login, as skills e os plugins instalados ficam. Projetos com servidores MCP próprios também ficam na lista, para não perder a configuração.").font_size(12.5).into());
        }
        match &self.items {
            None => body.push(muted("Calculando").into()),
            Some(items) if items.is_empty() => body.push(alert("Este perfil já está limpo.", GOOD_BG, GOOD)),
            Some(items) => {
                let size = |item: &Value| item["size"].as_f64().unwrap_or(0.0);
                let names: Vec<String> = items.iter().map(|i| string(&i["path"])).collect();
                let sizes: Vec<String> = items.iter().map(|i| small(size(i))).collect();
                let total: f64 = items.iter().map(size).sum();
                body.push(
                    Border::new()
                        .background(SIDE)
                        .border_brush(LINE)
                        .border_thickness(1.0)
                        .corner_radius(8.0)
                        .content(
                            ScrollViewer::new().max_height(280.0).content(
                                Grid::new().columns([GridLength::STAR, GridLength::Auto]).column_spacing(16.0).margin(Thickness::xy(16.0, 10.0)).children((
                                    mono(names.join("\n")).line_height(22.0).foreground(MUTED).text_wrapping(TextWrapping::NoWrap).text_trimming(TextTrimming::CharacterEllipsis),
                                    mono(sizes.join("\n")).line_height(22.0).foreground(MUTED).text_wrapping(TextWrapping::NoWrap).text_alignment(TextAlignment::Right).grid_column(1),
                                )),
                            ),
                        )
                        .into(),
                );
                let text = format!("Apagar {}, {}", plural(items.len(), "item", "itens"), small(total));
                body.push(danger(&text, idle, context.message(Msg::AskClean)).into());
            }
        }
        body.extend(self.copies_section(profile, idle, context));
        body.push(heading("Limpeza automática").margin(Thickness::new(0.0, 26.0, 0.0, 0.0)).into());
        body.push(muted("Apaga os dados locais deste perfil sempre que o Claude Manager abrir, sem perguntar e sem cópia. Não apaga conversas, não troca IDs e pula o perfil se o Claude estiver aberto nele.").into());
        body.push(
            CheckBox::new()
                .is_checked(profile["autoClean"] == json!(true))
                .is_enabled(idle)
                .automation_name("Limpar sozinho ao abrir o programa")
                .on_is_checked_changed(context.callback(|on: Option<bool>| Msg::AutoClean(on.unwrap_or(false))))
                .content(label("Limpar sozinho ao abrir o programa"))
                .into(),
        );
        body.push(heading("claude-cleaner").margin(Thickness::new(0.0, 26.0, 0.0, 0.0)).into());
        body.push(muted("Abre a ferramenta completa em outra janela, para escolher conversa por conversa.").into());
        body.push(
            row(vec![
                button("Abrir em simulação", idle, context.message(Msg::Cleaner(false))).into(),
                button("Abrir em modo real", idle, context.message(Msg::Cleaner(true))).into(),
            ])
            .into(),
        );
        stack(body).into()
    }

    fn comparing(&self, profile: &Value, idle: bool, context: &ViewContext<Self>) -> View {
        let marked = profile["path"].as_str().and_then(|p| self.marked.get(p));
        let mark = context.message(Msg::Mark);
        let mut buttons: Vec<View> = Vec::new();
        match marked {
            Some(time) => {
                buttons.push(button("Marcar de novo", idle, mark).into());
                buttons.push(primary("Comparar agora", idle, context.message(Msg::Compare)).into());
                buttons.push(muted(format!("Marcado às {}", time)).vertical_alignment(VerticalAlignment::Center).into());
            }
            None => buttons.push(primary("Marcar estado atual", idle, mark).into()),
        }
        let mut body: Vec<View> = vec![
            muted("Marque como o perfil está agora, use o Claude ou faça uma limpeza, depois compare para ver o que mudou, inclusive os IDs.").into(),
            row(buttons).into(),
        ];
        if let Some(result) = &self.result {
            body.push(self.comparison(result));
        }
        stack(body).into()
    }

    fn setup_page(&self, data: &Value, context: &ViewContext<Self>) -> View {
        let env = data["env"]
            .as_object()
            .map(|o| o.iter().map(|(k, v)| format!("{}={}", k, string(v))).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default();
        let path = string(&data["path"]);
        stack(vec![
            heading(format!("{} foi criado", string(&data["name"]))).into(),
            muted("No T3 Code, abra Settings, Providers, Add provider e escolha Claude.").into(),
            label("Config folder").font_weight(FontWeight::SEMI_BOLD).into(),
            mono(&path).into(),
            label("Environment variables").font_weight(FontWeight::SEMI_BOLD).into(),
            mono(&env).into(),
            row(vec![
                button("Copiar pasta", true, context.message(Msg::Copy(path))).into(),
                button("Copiar variáveis", true, context.message(Msg::Copy(env))).into(),
                primary("Concluir", true, context.message(Msg::CloseSetup)).into(),
            ])
            .into(),
        ])
        .into()
    }

    fn login_page(&self, login: &Value, context: &ViewContext<Self>) -> View {
        let close = |text: &str| -> View { primary(text, true, context.message(Msg::LoginClose)).into() };
        let error = string(&login["error"]);
        let body = match self.login_stage() {
            "done" => {
                let result = &login["result"];
                let name = string(&result["name"]);
                vec![
                    heading("Conta adicionada").into(),
                    label(self.secret(shown(&result["email"]).unwrap_or_else(|| name.clone()))).into(),
                    alert(format!("{} está pronta e cadastrada. Se ela não aparecer no T3 Code, feche e abra o programa.", name), GOOD_BG, GOOD),
                    close("Concluir"),
                ]
            }
            "partial" => vec![
                heading("Falta o T3 Code").into(),
                alert(error, WARN_BG, WARN),
                muted("Pasta para cadastrar à mão:").into(),
                mono(string(&login["profile"])).into(),
                close("Fechar"),
            ],
            "failed" | "cancelled" => vec![heading("Conta não adicionada").into(), alert(error, BAD_BG, BAD), close("Fechar")],
            "finishing" => vec![heading("Adicionar conta").into(), muted("Conferindo o login e cadastrando no T3 Code").into()],
            _ => match shown(&login["url"]) {
                None => vec![
                    heading("Adicionar conta").into(),
                    muted("Preparando o login").into(),
                    button("Cancelar", !self.busy, context.message(Msg::LoginClose)).into(),
                ],
                Some(url) => {
                    let message = string(&login["message"]);
                    let lower = message.to_lowercase();
                    let mut body: Vec<View> = vec![
                        heading("Entre na conta").into(),
                        muted("O navegador deve abrir sozinho. Confira se está na conta certa antes de autorizar.").into(),
                        label("1. Autorize no navegador").font_weight(FontWeight::SEMI_BOLD).into(),
                        row(vec![
                            button("Abrir página", !self.busy, context.message(Msg::LoginOpen)).into(),
                            button("Copiar link", !self.busy, context.message(Msg::Copy(url))).into(),
                        ])
                        .into(),
                        label("2. Se aparecer um código, cole aqui").font_weight(FontWeight::SEMI_BOLD).into(),
                        TextBox::new()
                            .text(&self.code)
                            .placeholder_text("Cole o código aqui")
                            .automation_name("Código")
                            .on_text_changed(context.callback(|text: std::rc::Rc<str>| Msg::LoginCode(text.to_string())))
                            .into(),
                    ];
                    if ["invalid", "error", "fail", "expired"].iter().any(|word| lower.contains(word)) {
                        body.push(alert(message, BAD_BG, BAD));
                    }
                    body.push(
                        row(vec![
                            primary("Enviar código", !self.busy, context.message(Msg::LoginSend)).into(),
                            button("Cancelar", !self.busy, context.message(Msg::LoginClose)).into(),
                        ])
                        .into(),
                    );
                    body
                }
            },
        };
        stack(body).into()
    }

    fn page(&self, idle: bool, context: &ViewContext<Self>) -> View {
        if let Some(waiting) = self.waiting {
            return stack(vec![heading(waiting).into(), ProgressBar::new().is_indeterminate(true).into(), muted("Contas grandes podem levar um tempo. Não feche o programa.").into()]).into();
        }
        if let Some(login) = &self.login {
            return self.login_page(login, context);
        }
        if let Some(setup) = &self.setup {
            return self.setup_page(setup, context);
        }
        let Some(profile) = self.current() else {
            let text = if self.loaded { "Nenhum perfil encontrado. Adicione a primeira conta." } else { "Lendo os perfis" };
            return muted(text).into();
        };
        if profile["locked"] == json!(true) {
            return self.locked_page(profile, idle, context);
        }
        let email = shown(&profile["ids"]["email"]);
        let fact = |good: bool, text: &str| -> View {
            row(vec![
                Ellipse::new().width(8.0).height(8.0).fill(if good { GOOD } else { WARN }).vertical_alignment(VerticalAlignment::Center).into(),
                label(text).into(),
            ])
            .into()
        };
        let private = profile["privacy"] == json!(true);
        let registered = profile["t3"].as_array().is_some_and(|a| !a.is_empty());
        let mut facts = vec![
            fact(email.is_some(), if email.is_some() { "Conectado" } else { "Sem login" }),
            fact(private, if private { "Telemetria desligada" } else { "Privacidade pendente" }),
            fact(registered, if registered { "No T3 Code" } else { "Fora do T3 Code" }),
        ];
        if profile["inUse"] == json!(true) {
            facts.push(fact(false, "Em uso agora"));
        }
        let tab = |target: Tab, text: &str, message: Msg| -> View {
            let active = self.tab == target;
            Border::new()
                .border_brush(if active { ACCENT } else { BG })
                .border_thickness(Thickness::new(0.0, 0.0, 0.0, 2.0))
                .content(button(text, idle, context.message(message)).style(ButtonStyle::Subtle))
                .into()
        };
        let mut body: Vec<View> = vec![
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    StackPanel::new().children((
                        label(string(&profile["name"])).font_size(30.0).font_weight(FontWeight::SEMI_BOLD),
                        muted(match email {
                            Some(email) => self.secret(email),
                            None => "Este perfil está sem login".to_string(),
                        }),
                    )),
                    row(vec![
                        button(if self.masked { "Mostrar dados" } else { "Ocultar dados" }, true, context.message(Msg::ToggleMask)).into(),
                        button("Abrir pasta", true, context.message(Msg::OpenFolder)).into(),
                        button("Atualizar", idle, context.message(Msg::Refresh)).into(),
                    ])
                    .vertical_alignment(VerticalAlignment::Top)
                    .grid_column(1),
                ))
                .into(),
            row(facts).spacing(22.0).margin(Thickness::xy(0.0, 6.0)).into(),
        ];
        if let Some(error) = shown(&profile["error"]) {
            body.push(alert(format!("Não consegui ler este perfil: {}", error), BAD_BG, BAD));
        }
        body.push(
            row(vec![
                tab(Tab::Overview, "Visão geral", Msg::ShowOverview),
                tab(Tab::Clean, "Limpeza", Msg::ShowClean),
                tab(Tab::Compare, "Comparar", Msg::ShowCompare),
                tab(Tab::Chats, "Conversas", Msg::ShowChats),
                tab(Tab::Vault, "Senha", Msg::ShowVault),
            ])
            .margin(Thickness::new(0.0, 6.0, 0.0, 10.0))
            .into(),
        );
        body.push(match self.tab {
            Tab::Overview => self.overview(profile, context),
            Tab::Clean => self.cleaning(profile, idle, context),
            Tab::Compare => self.comparing(profile, idle, context),
            Tab::Vault => self.vault_page(profile, idle, context),
            Tab::Chats => self.chats_page(idle, context),
        });
        stack(body).into()
    }

    fn dialog(&self, context: &ViewContext<Self>) -> ContentDialog {
        let (title, text, action) = match self.ask {
            Ask::Setup => (
                "Criar perfil sem login?".to_string(),
                "Cria uma pasta nova já protegida e mostra os dados para cadastrar à mão no T3 Code.".to_string(),
                "Criar perfil",
            ),
            Ask::DeleteChat => (
                "Apagar esta conversa?".to_string(),
                format!("{}\n\nNão há cópia e não dá para desfazer.", self.secret(string(&self.target["title"]))),
                "Apagar conversa",
            ),
            Ask::RestoreCopy => (
                "Restaurar esta cópia?".to_string(),
                format!("Cópia de {}. Os arquivos atuais com o mesmo nome serão trocados pelos da cópia.", string(&self.target["when"])),
                "Restaurar cópia",
            ),
            Ask::DeleteCopy => (
                "Apagar esta cópia?".to_string(),
                format!("Cópia de {}. Depois disso não dá mais para restaurar.", string(&self.target["when"])),
                "Apagar cópia",
            ),
            Ask::Desktop => (
                "Limpar o Claude Desktop?".to_string(),
                "Apaga o login salvo no config.json, a última conta, o histórico de uso, os logs e os relatórios de erro. Pode ser preciso entrar de novo. Não há cópia. Feche o Claude Desktop antes.".to_string(),
                "Limpar agora",
            ),
            Ask::Clean => {
                let total = self.items.as_ref().map_or(0, |i| i.len());
                let name = self.current().map(|p| string(&p["name"])).unwrap_or_default();
                let mut text = if self.projects { "As conversas deste perfil também serão apagadas." } else { "As conversas continuam." }.to_string();
                text.push_str(if self.keep_copy {
                    " Uma cópia fica guardada neste PC e dá para restaurar."
                } else {
                    " Não há cópia e não dá para desfazer."
                });
                if self.rotate {
                    text.push_str("\n\nOs IDs locais também serão trocados e os dados da conta apagados do .claude.json. Pode ser preciso entrar de novo. O .claude.json ganha uma cópia antes.");
                }
                (format!("Apagar {} de {}?", plural(total, "item", "itens"), name), text, "Apagar de verdade")
            }
        };
        ContentDialog::new()
            .is_open(self.asking)
            .title(title)
            .primary_button_text(action)
            .close_button_text("Cancelar")
            .default_button(ContentDialogButton::Close)
            .on_closed(context.callback(|result: ContentDialogResult| {
                if result == ContentDialogResult::Primary {
                    Msg::Confirm
                } else {
                    Msg::Dismiss
                }
            }))
            .content(label(text))
    }
}

impl Component for Ui {
    type Input = ();
    type Message = Msg;

    fn create(_input: &(), context: &ComponentContext<Self>) -> Self {
        context.spawn_background(|_| {
            let auto = call("auto_clean", json!([]));
            Msg::Started(auto, call("load", json!([])))
        });
        Self {
            profiles: Vec::new(),
            machine_id: String::new(),
            selected: None,
            tab: Tab::Overview,
            projects: false,
            rotate: false,
            items: None,
            result: None,
            marked: HashMap::new(),
            busy: true,
            loaded: false,
            masked: false,
            toast: None,
            toast_timer: None,
            ask: Ask::Setup,
            asking: false,
            setup: None,
            login: None,
            code: String::new(),
            poll: None,
            fields: Default::default(),
            generated: None,
            waiting: None,
            deep: false,
            keep_copy: false,
            copies: Vec::new(),
            chats: None,
            chats_shown: 40,
            target: Value::Null,
            desktop: false,
        }
    }

    fn update(&mut self, message: Msg, context: &ComponentContext<Self>) {
        match message {
            Msg::Started(auto, loaded) => {
                let _ = context.run_window(|window| {
                    crate::set_window_icon(window.as_raw());
                    Msg::Quiet(Ok(Value::Null))
                });
                let readable = loaded.is_ok();
                self.apply(loaded, context);
                match auto {
                    Err(e) => self.notify(format!("A limpeza automática falhou: {}", e), true, context),
                    Ok(auto) if readable => {
                        let (removed, errors) = (count(&auto["removed"]), count(&auto["errors"]));
                        let skipped: Vec<String> = auto["skipped"].as_array().map(|a| a.iter().map(string).collect()).unwrap_or_default();
                        let mut parts = Vec::new();
                        if removed > 0 {
                            parts.push(plural(removed, "item apagado", "itens apagados"));
                        }
                        if errors > 0 {
                            parts.push(plural(errors, "erro", "erros"));
                        }
                        if !skipped.is_empty() {
                            parts.push(format!("em uso, não limpos: {}", skipped.join(", ")));
                        }
                        if !parts.is_empty() {
                            self.notify(format!("Limpeza automática: {}", parts.join(", ")), errors > 0, context);
                        }
                    }
                    Ok(_) => {}
                }
            }
            Msg::Loaded(reply) => self.apply(reply, context),
            Msg::Refresh => self.work(context, || Msg::Loaded(call("load", json!([])))),
            Msg::Select(path) => {
                self.selected = Some(path);
                self.rotate = false;
                self.setup = None;
                self.open_tab(self.tab, context);
            }
            Msg::ShowOverview => self.open_tab(Tab::Overview, context),
            Msg::ShowClean => self.open_tab(Tab::Clean, context),
            Msg::ShowCompare => self.open_tab(Tab::Compare, context),
            Msg::ShowVault => self.open_tab(Tab::Vault, context),
            Msg::PasswordNew => {
                context.spawn_background(|_| Msg::PasswordMade(call("password_new", json!([]))));
            }
            Msg::PasswordMade(reply) => match reply {
                Ok(password) => {
                    self.generated = Some(string(&password));
                    self.fields[1] = string(&password);
                    self.fields[2].clear();
                }
                Err(e) => self.notify(e, true, context),
            },
            Msg::Field(index, text) => self.fields[index] = text,
            Msg::CopySecret(text) => {
                context.spawn_background(move |_| Msg::Copied(call("copy_secret", json!([text]))));
            }
            Msg::Protect => self.vault_work("Criando a senha", "Senha criada. Agora você pode trancar a conta.", "protect", true, &[1, 2], context),
            Msg::Lock => self.vault_work("Trancando a conta", "Conta trancada", "lock", true, &[], context),
            Msg::Unlock => self.vault_work("Abrindo a conta", "Conta aberta", "unlock", false, &[0], context),
            Msg::ChangePassword => self.vault_work("Trocando a senha", "Senha trocada", "change_password", false, &[0, 1, 2], context),
            Msg::RemovePassword => self.vault_work("Tirando a senha", "A conta ficou sem senha", "remove_password", false, &[0], context),
            Msg::VaultDone(done, reply, loaded) => {
                self.apply(loaded, context);
                match reply {
                    Ok(warning) => {
                        self.clear_secrets();
                        self.items = None;
                        self.result = None;
                        if let Some(path) = self.selected.clone().filter(|_| self.is_locked()) {
                            self.marked.remove(&path);
                        }
                        if matches!(self.tab, Tab::Clean | Tab::Chats) {
                            self.tab = Tab::Overview;
                        }
                        match shown(&warning) {
                            Some(text) => self.notify(text, true, context),
                            None => self.notify(done, false, context),
                        }
                    }
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::LockAll => {
                self.clear_secrets();
                self.waiting = Some("Trancando as contas com senha");
                self.work(context, || {
                    let reply = call("lock_all", json!([]));
                    Msg::LockedAll(reply, call("load", json!([])))
                });
            }
            Msg::LockedAll(reply, loaded) => {
                self.apply(loaded, context);
                self.items = None;
                self.result = None;
                self.marked.clear();
                if matches!(self.tab, Tab::Clean | Tab::Chats) {
                    self.tab = Tab::Overview;
                }
                match reply {
                    Ok(data) => {
                        let problems: Vec<String> = data["problems"].as_array().map(|a| a.iter().map(string).collect()).unwrap_or_default();
                        let locked = count(&data["locked"]);
                        if !problems.is_empty() {
                            self.notify(problems.join("\n"), true, context);
                        } else if locked == 0 {
                            self.notify("Nenhuma conta aberta com senha", false, context);
                        } else {
                            self.notify(plural(locked, "conta trancada", "contas trancadas"), false, context);
                        }
                    }
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::LockOnClose(on) => {
                let current = self.current().is_some_and(|p| p["lockOnClose"] == json!(true));
                if let (true, Some(name)) = (on != current, self.current().map(|p| p["name"].clone())) {
                    self.work(context, move || {
                        let reply = call("set_lock_on_close", json!([name, on]));
                        let done = if on { "Vai trancar ao fechar" } else { "Não tranca mais ao fechar" };
                        Msg::VaultDone(done, reply, call("load", json!([])))
                    });
                }
            }
            Msg::ShowChats => self.open_tab(Tab::Chats, context),
            Msg::Chats(reply) => {
                self.busy = false;
                match reply {
                    Ok(chats) => self.chats = Some(chats.as_array().cloned().unwrap_or_default()),
                    Err(e) => {
                        self.chats = Some(Vec::new());
                        self.notify(e, true, context);
                    }
                }
            }
            Msg::MoreChats => self.chats_shown += 100,
            Msg::Deep(on) => {
                if on != self.deep {
                    self.deep = on;
                    self.simulate(context);
                }
            }
            Msg::KeepCopy(on) => self.keep_copy = on,
            Msg::Ask(ask, target) => {
                self.ask = ask;
                self.target = target;
                self.asking = true;
            }
            Msg::Done(done, reply, loaded) => {
                self.apply(loaded, context);
                match reply {
                    Ok(_) => {
                        self.notify(done, false, context);
                        self.open_tab(self.tab, context);
                    }
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::DesktopDone(reply) => {
                self.busy = false;
                match reply {
                    Ok(data) => {
                        let errors = count(&data["errors"]);
                        let mut text = format!("Claude Desktop: {}", plural(count(&data["removed"]), "item apagado", "itens apagados"));
                        if data["signedOut"] == json!(true) {
                            text.push_str(", login salvo removido");
                        }
                        if errors > 0 {
                            text.push_str(&format!(", {}", plural(errors, "erro", "erros")));
                        }
                        self.notify(text, errors > 0, context);
                    }
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::Simulated(reply, copies) => {
                self.busy = false;
                self.copies = copies.ok().and_then(|c| c.as_array().cloned()).unwrap_or_default();
                match reply {
                    Ok(items) => self.items = Some(items.as_array().cloned().unwrap_or_default()),
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::Projects(on) => {
                if on != self.projects {
                    self.projects = on;
                    self.simulate(context);
                }
            }
            Msg::Rotate(on) => self.rotate = on,
            Msg::AskClean => {
                self.ask = Ask::Clean;
                self.asking = true;
            }
            Msg::AskSetup => {
                self.ask = Ask::Setup;
                self.asking = true;
            }
            Msg::Dismiss => self.asking = false,
            Msg::Confirm => {
                self.asking = false;
                if self.busy {
                    return;
                }
                match self.ask {
                    Ask::Clean => {
                        let Some(path) = self.selected.clone() else {
                            return;
                        };
                        let (projects, rotate, deep, copy) = (self.projects, self.rotate, self.deep, self.keep_copy);
                        self.work(context, move || {
                            let cleaned = call("clean", json!([path, projects, rotate, deep, copy]));
                            Msg::Cleaned(cleaned, call("load", json!([])))
                        });
                    }
                    Ask::DeleteChat | Ask::RestoreCopy | Ask::DeleteCopy => {
                        let (done, method, args) = match self.ask {
                            Ask::DeleteChat => ("Conversa apagada", "delete_conversation", json!([self.selected, self.target["folder"], self.target["id"]])),
                            Ask::RestoreCopy => ("Cópia restaurada", "restore_copy", json!([self.selected, self.target["id"], self.fields[0]])),
                            _ => ("Cópia apagada", "delete_copy", json!([self.selected, self.target["id"]])),
                        };
                        self.work(context, move || {
                            let reply = call(method, args);
                            Msg::Done(done, reply, call("load", json!([])))
                        });
                    }
                    Ask::Desktop => self.work(context, || Msg::DesktopDone(call("clean_desktop", json!([])))),
                    Ask::Setup => self.work(context, || {
                        let created = call("setup", json!([]));
                        Msg::SetupDone(created, call("load", json!([])))
                    }),
                }
            }
            Msg::Cleaned(cleaned, loaded) => {
                self.rotate = false;
                self.apply(loaded, context);
                match cleaned {
                    Ok(result) => self.result = Some(result),
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::SetupDone(created, loaded) => {
                self.apply(loaded, context);
                match created {
                    Ok(data) => {
                        self.selected = Some(string(&data["path"]));
                        self.open_tab(Tab::Overview, context);
                        self.setup = Some(data);
                    }
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::CloseSetup => self.setup = None,
            Msg::AutoClean(on) => {
                let current = self.current().is_some_and(|p| p["autoClean"] == json!(true));
                if let (true, Some(path)) = (on != current, self.selected.clone()) {
                    self.work(context, move || Msg::AutoCleanSet(on, call("set_auto_clean", json!([path, on]))));
                }
            }
            Msg::AutoCleanSet(on, reply) => {
                self.busy = false;
                match reply {
                    Ok(_) => {
                        let selected = self.selected.clone();
                        if let Some(profile) = self.profiles.iter_mut().find(|p| p["path"].as_str() == selected.as_deref()) {
                            profile["autoClean"] = json!(on);
                        }
                        self.notify(if on { "Limpeza automática ligada" } else { "Limpeza automática desligada" }, false, context);
                    }
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::Cleaner(real) => {
                if let Some(path) = self.selected.clone() {
                    self.work(context, move || Msg::CleanerOpened(call("open_cleaner", json!([path, real]))));
                }
            }
            Msg::CleanerOpened(reply) => {
                self.busy = false;
                match reply {
                    Ok(_) => self.notify("Abrindo em outra janela", false, context),
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::Harden => self.work(context, || {
                let hardened = call("harden_all", json!([]));
                Msg::Hardened(hardened, call("load", json!([])))
            }),
            Msg::Hardened(hardened, loaded) => {
                self.apply(loaded, context);
                match hardened {
                    Ok(results) => {
                        let results = results.as_array().cloned().unwrap_or_default();
                        let errors: Vec<String> = results
                            .iter()
                            .filter_map(|r| shown(&r["error"]).map(|e| format!("{}: {}", string(&r["name"]), e)))
                            .collect();
                        let changed = results.iter().filter(|r| r["changed"] == json!(true)).count();
                        if !errors.is_empty() {
                            self.notify(errors.join(", "), true, context);
                        } else if changed > 0 {
                            self.notify(plural(changed, "perfil atualizado, com cópia", "perfis atualizados, com cópia"), false, context);
                        } else {
                            self.notify("Todos já estavam protegidos", false, context);
                        }
                    }
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::Mark => {
                if let Some(path) = self.selected.clone() {
                    self.work(context, move || Msg::Marked(call("mark", json!([path]))));
                }
            }
            Msg::Marked(reply) => {
                self.busy = false;
                match (reply, self.selected.clone()) {
                    (Ok(_), Some(path)) => {
                        self.marked.insert(path, chrono::Local::now().format("%H:%M").to_string());
                        self.result = None;
                        self.notify("Estado marcado", false, context);
                    }
                    (Err(e), _) => self.notify(e, true, context),
                    _ => {}
                }
            }
            Msg::Compare => {
                if let Some(path) = self.selected.clone() {
                    self.work(context, move || Msg::Compared(call("compare", json!([path]))));
                }
            }
            Msg::Compared(reply) => {
                self.busy = false;
                match reply {
                    Ok(result) => self.result = Some(result),
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::OpenFolder => {
                if let Some(path) = self.selected.clone() {
                    context.spawn_background(move |_| Msg::Quiet(call("open_folder", json!([path]))));
                }
            }
            Msg::Copy(text) => {
                context.spawn_background(move |_| Msg::Copied(call("copy", json!([text]))));
            }
            Msg::Copied(reply) => match reply {
                Ok(_) => self.notify("Copiado", false, context),
                Err(e) => self.notify(e, true, context),
            },
            Msg::Quiet(reply) => {
                if let Err(e) = reply {
                    self.notify(e, true, context);
                }
            }
            Msg::ToggleMask => self.masked = !self.masked,
            Msg::HideToast => self.toast = None,
            Msg::LoginStart => {
                self.setup = None;
                self.code.clear();
                self.login = Some(json!({"stage": "waiting"}));
                self.work(context, || Msg::LoginStarted(call("login_start", json!([]))));
            }
            Msg::LoginStarted(reply) => {
                self.busy = false;
                match reply {
                    Ok(_) => {
                        context.spawn_background(|_| Msg::LoginState(call("login_state", json!([]))));
                    }
                    Err(e) => {
                        self.login = None;
                        self.notify(e, true, context);
                    }
                }
            }
            Msg::LoginPoll => {
                if self.login.is_some() {
                    context.spawn_background(|_| Msg::LoginState(call("login_state", json!([]))));
                }
            }
            Msg::LoginState(reply) => {
                if self.login.is_none() {
                    return;
                }
                match reply {
                    Ok(state) => {
                        self.login = Some(state);
                        if matches!(self.login_stage(), "waiting" | "finishing") {
                            self.poll = Some(context.set_timeout(Duration::from_millis(400), Msg::LoginPoll));
                        }
                    }
                    Err(e) => {
                        self.login = None;
                        self.notify(e, true, context);
                    }
                }
            }
            Msg::LoginOpen => {
                context.spawn_background(|_| Msg::Quiet(call("login_open", json!([]))));
            }
            Msg::LoginCode(text) => self.code = text,
            Msg::LoginSend => {
                let code = self.code.clone();
                self.work(context, move || Msg::LoginSent(call("login_code", json!([code]))));
            }
            Msg::LoginSent(reply) => {
                self.busy = false;
                match reply {
                    Ok(_) => self.notify("Código enviado", false, context),
                    Err(e) => self.notify(e, true, context),
                }
            }
            Msg::LoginClose => {
                if matches!(self.login_stage(), "done" | "partial") {
                    self.selected = self.login.as_ref().map(|l| string(&l["profile"]));
                    self.tab = Tab::Overview;
                }
                self.login = None;
                self.poll = None;
                self.code.clear();
                self.work(context, || {
                    let _ = call("login_cancel", json!([]));
                    Msg::Loaded(call("load", json!([])))
                });
            }
        }
    }

    fn view(&self, _input: &(), context: &mut ViewContext<Self>) -> View {
        context.window_visuals(
            WindowVisuals::new()
                .theme(WindowTheme::Dark)
                .client_size(1180.0, 780.0)
                .constraints(WindowConstraints { min_width: Some(900.0), min_height: Some(620.0), ..Default::default() }),
        );
        let idle = !self.busy && self.login.is_none();
        let mut layers: Vec<View> = vec![
            self.sidebar(idle, context),
            ScrollViewer::new()
                .grid_column(1)
                .content(
                    Border::new()
                        .max_width(900.0)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .padding(Thickness::xy(40.0, 28.0))
                        .content(self.page(idle, context)),
                )
                .into(),
        ];
        if let Some((text, bad)) = &self.toast {
            layers.push(
                Border::new()
                    .grid_column(1)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .margin(Thickness::uniform(24.0))
                    .padding(Thickness::xy(18.0, 12.0))
                    .max_width(440.0)
                    .corner_radius(10.0)
                    .background(if *bad { BAD } else { TEXT })
                    .content(label(text).foreground(RAISE).font_weight(FontWeight::SEMI_BOLD))
                    .into(),
            );
        }
        let content = Grid::new()
            .background(BG)
            .columns([GridLength::Pixel(290.0), GridLength::STAR])
            .children(layers)
            .content_dialog(self.dialog(context));
        context.window_frame("Claude Manager", content)
    }
}
