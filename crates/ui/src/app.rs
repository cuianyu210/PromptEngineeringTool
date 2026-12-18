use crate::{ipc, model::*};
use forge_core::{Action, Delta, Entry, Generated, ProfileInput, Protocol, Provider, Settings};
use leptos::{prelude::*, task::spawn_local};
use serde_json::json;
use wasm_bindgen::{closure::Closure, JsCast};

#[derive(Clone, PartialEq)]
struct DraftSnapshot {
    input: String,
    output: String,
    instruction: String,
    history_id: Option<i64>,
}

#[derive(Clone, Copy)]
struct Ui {
    input: RwSignal<String>,
    output: RwSignal<String>,
    instruction: RwSignal<String>,
    scene: RwSignal<String>,
    length: RwSignal<String>,
    custom_length: RwSignal<String>,
    language: RwSignal<String>,
    providers: RwSignal<Vec<Provider>>,
    settings: RwSignal<Settings>,
    history: RwSignal<Vec<Entry>>,
    history_id: RwSignal<Option<i64>>,
    query: RwSignal<String>,
    favorites_only: RwSignal<bool>,
    panel: RwSignal<&'static str>,
    busy: RwSignal<bool>,
    cancelling: RwSignal<bool>,
    ready: RwSignal<bool>,
    request_id: RwSignal<String>,
    notice: RwSignal<String>,
    error: RwSignal<bool>,
    raw: RwSignal<bool>,
    undo: RwSignal<Vec<DraftSnapshot>>,
}

impl Ui {
    fn new() -> Self {
        Self {
            input: RwSignal::new(String::new()),
            output: RwSignal::new(String::new()),
            instruction: RwSignal::new(String::new()),
            scene: RwSignal::new("自动识别".into()),
            length: RwSignal::new("标准".into()),
            custom_length: RwSignal::new("350".into()),
            language: RwSignal::new(String::new()),
            providers: RwSignal::new(Vec::new()),
            settings: RwSignal::new(Settings::default()),
            history: RwSignal::new(Vec::new()),
            history_id: RwSignal::new(None),
            query: RwSignal::new(String::new()),
            favorites_only: RwSignal::new(false),
            panel: RwSignal::new(""),
            busy: RwSignal::new(false),
            cancelling: RwSignal::new(false),
            ready: RwSignal::new(false),
            request_id: RwSignal::new(String::new()),
            notice: RwSignal::new(String::new()),
            error: RwSignal::new(false),
            raw: RwSignal::new(false),
            undo: RwSignal::new(Vec::new()),
        }
    }
    fn notify(self, message: impl Into<String>, error: bool) {
        self.error.set(error);
        self.notice.set(message.into());
    }
    fn active_provider(self) -> Option<Provider> {
        let id = self.settings.get().active_id;
        self.providers.get().into_iter().find(|p| p.id == id)
    }
    fn current_entry(self) -> Option<Entry> {
        let id = self.history_id.get();
        self.history.get().into_iter().find(|e| Some(e.id) == id)
    }
    fn save_preferences(self) {
        let settings = self.settings.get_untracked();
        spawn_local(async move {
            if let Err(e) = ipc::call::<()>("save_settings", json!({"data": settings})).await {
                self.notify(e, true);
            }
        });
    }
    fn refresh_history(self) {
        let query = self.query.get_untracked();
        spawn_local(async move {
            match ipc::call::<Vec<Entry>>("list_history", json!({"data": query})).await {
                Ok(entries) if self.query.get_untracked() == query => self.history.set(entries),
                Ok(_) => {}
                Err(e) => self.notify(e, true),
            }
        });
    }
    fn open_history(self, favorites: bool) {
        self.favorites_only.set(favorites);
        self.query.set(String::new());
        self.refresh_history();
        self.panel.set("history");
    }
    fn load_entry(self, entry: Entry) {
        if self.busy.get_untracked() {
            return;
        }
        self.checkpoint();
        self.input.set(entry.input);
        self.output.set(entry.output);
        self.history_id.set(Some(entry.id));
        self.instruction.set(String::new());
        self.panel.set("");
    }
    fn new_draft(self) {
        if self.busy.get_untracked() {
            return;
        }
        self.checkpoint();
        self.input.set(String::new());
        self.output.set(String::new());
        self.instruction.set(String::new());
        self.history_id.set(None);
        self.panel.set("");
    }
    fn checkpoint(self) {
        let snapshot = DraftSnapshot {
            input: self.input.get_untracked(),
            output: self.output.get_untracked(),
            instruction: self.instruction.get_untracked(),
            history_id: self.history_id.get_untracked(),
        };
        if snapshot.input.is_empty() && snapshot.output.is_empty() {
            return;
        }
        self.undo.update(|stack| {
            if stack.last() != Some(&snapshot) {
                stack.push(snapshot);
            }
            if stack.len() > 40 {
                stack.remove(0);
            }
        });
    }
    fn undo_edit(self) {
        if self.busy.get_untracked() {
            return;
        }
        let previous = self.undo.try_update(|stack| stack.pop()).flatten();
        if let Some(previous) = previous {
            self.input.set(previous.input);
            self.output.set(previous.output);
            self.instruction.set(previous.instruction);
            self.history_id.set(previous.history_id);
            self.notify("已撤销到上次编辑前；已保存的版本未删除。", false);
        }
    }
    fn edit_input(self, input: String) {
        if self.input.get_untracked() != input {
            self.input.set(input);
            self.output.set(String::new());
            self.history_id.set(None);
            self.instruction.set(String::new());
        }
    }
    fn previous_version(self) {
        if self.busy.get_untracked() {
            return;
        }
        if let Some(entry) = self.current_entry().filter(|e| e.versions.len() > 1) {
            self.busy.set(true);
            spawn_local(async move {
                match ipc::call::<Entry>(
                    "restore_version",
                    json!({"data": [entry.id, entry.versions.len() - 2]}),
                )
                .await
                {
                    Ok(restored) => {
                        self.busy.set(false);
                        self.load_entry(restored);
                        self.refresh_history();
                        self.notify("已恢复上个版本，并追加到版本历史。", false);
                    }
                    Err(e) => {
                        self.busy.set(false);
                        self.notify(e, true);
                    }
                }
            });
        }
    }
    fn copy(self) {
        let text = self.output.get_untracked();
        if text.is_empty() {
            return;
        }
        spawn_local(async move {
            match ipc::call::<()>("copy_text", json!({"data": text})).await {
                Ok(()) => self.notify("已复制，带着好提示词开始创作吧。", false),
                Err(e) => self.notify(e, true),
            }
        });
    }
    fn favorite(self, id: i64) {
        spawn_local(async move {
            match ipc::call::<bool>("toggle_favorite", json!({"data": id})).await {
                Ok(value) => self.history.update(|entries| {
                    if let Some(e) = entries.iter_mut().find(|e| e.id == id) {
                        e.favorite = value;
                    }
                }),
                Err(e) => self.notify(e, true),
            }
        });
    }
    fn run(self, action: Action) {
        if self.busy.get_untracked() || !self.ready.get_untracked() {
            return;
        }
        if self.input.get_untracked().trim().is_empty() {
            self.notify("先写下你的想法，或选择下方的示例。", true);
            return;
        }
        let length = match request_length(
            &self.length.get_untracked(),
            &self.custom_length.get_untracked(),
        ) {
            Ok(length) => length,
            Err(error) => {
                self.notify(error, true);
                return;
            }
        };
        let settings = self.settings.get_untracked();
        if settings.active_id.is_empty() || self.active_provider().is_none() {
            self.notify("先连接一个模型，就能开始生成。", false);
            self.panel.set("settings");
            return;
        }
        if settings.model.trim().is_empty() {
            self.notify("请在模型设置中填写或选择模型。", true);
            self.panel.set("settings");
            return;
        }
        if action == Action::Revise && self.instruction.get_untracked().trim().is_empty() {
            self.notify("请先填写修改要求。", true);
            return;
        }
        let id = format!(
            "ui-{}-{}",
            js_sys::Date::now() as u64,
            js_sys::Math::random()
        );
        let request = forge_core::PromptRequest {
            request_id: id.clone(),
            provider_id: settings.active_id,
            model: settings.model,
            history_id: self.history_id.get_untracked(),
            action,
            input: self.input.get_untracked(),
            current: editing_material(
                action,
                &self.input.get_untracked(),
                &self.output.get_untracked(),
            ),
            instruction: if action == Action::Revise {
                self.instruction.get_untracked()
            } else {
                String::new()
            },
            scene: self.scene.get_untracked(),
            length,
            language: self.language.get_untracked(),
        };
        let previous = self.output.get_untracked();
        self.checkpoint();
        self.request_id.set(id.clone());
        self.output.set(String::new());
        self.busy.set(true);
        self.cancelling.set(false);
        self.notice.set(String::new());
        spawn_local(async move {
            let command = if action == Action::Generate {
                "generate_prompt"
            } else {
                "refine_prompt"
            };
            let result = ipc::call::<Generated>(command, json!({"data": request})).await;
            if self.request_id.get_untracked() != id {
                return;
            }
            match result {
                Ok(generated) => {
                    // The terminal response is authoritative; deltas may be delayed or omitted.
                    self.output.set(generated.text);
                    self.history_id.set(generated.history_id);
                    if let Some(warning) = generated.warning {
                        self.notify(warning, false);
                    }
                    self.refresh_history();
                }
                Err(e) => {
                    if self.output.get_untracked().is_empty() {
                        self.output.set(previous);
                    }
                    self.notify(e, true);
                }
            }
            self.busy.set(false);
            self.cancelling.set(false);
            self.request_id.set(String::new());
        });
    }
    fn cancel(self) {
        if !self.busy.get_untracked() || self.cancelling.get_untracked() {
            return;
        }
        self.cancelling.set(true);
        let id = self.request_id.get_untracked();
        spawn_local(async move {
            if let Err(e) = ipc::call::<()>("cancel_generation", json!({"data": id})).await {
                self.cancelling.set(false);
                self.notify(e, true);
            }
        });
    }
}

#[component]
pub fn Icon(#[prop(default = "spark")] name: &'static str) -> impl IntoView {
    let path = match name {
        "grid" => "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
        "clock" => "M21 12a9 9 0 1 1-2.6-6.4M21 3v6h-6M12 7v5l3 2",
        "star" => "m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-3-5.6 3 1.1-6.2L3 9.6l6.2-.9Z",
        "settings" => "M4 7h16M4 17h16M8 4v6M16 14v6",
        "plus" => "M12 5v14M5 12h14",
        "arrow" => "M5 12h14m-6-6 6 6-6 6",
        "copy" => "M9 9h11v12H9zM15 9V3H3v12h6",
        "close" => "m6 6 12 12M18 6 6 18",
        "check" => "m5 12 4 4L19 6",
        "chevron" => "m6 9 6 6 6-6",
        "search" => "M15.5 15.5 21 21M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0",
        "trash" => "M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7M14 10v7",
        "shield" => "m12 3 8 3v6c0 5-8 9-8 9s-8-4-8-9V6ZM8 12l3 3 5-6",
        "code" => "m8 6-6 6 6 6M16 6l6 6-6 6M14 3l-4 18",
        "edit" => "m4 16-1 5 5-1L20 8l-4-4ZM14 6l4 4",
        "stop" => "M6 6h12v12H6z",
        "sun" => "M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5 19 19M5 19l1.5-1.5M17.5 6.5 19 5M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0",
        "moon" => "M20 15A9 9 0 0 1 9 3a9 9 0 1 0 11 12Z",
        "monitor" => "M3 4h18v13H3zM8 21h8M12 17v4",
        "folder" => "M3 6h7l2 3h9v11H3ZM3 6V4h7l2 2h8v3",
        "book" => "M12 5v16M12 5C8 2 3 3 3 3v16s5-1 9 2c4-3 9-2 9-2V3s-5-1-9 2Z",
        "bolt" => "m13 2-9 12h7l-1 8 10-13h-7Z",
        "link" => "m10 14 4-4M8 16l-2 2a4 4 0 0 1-5-5l5-5a4 4 0 0 1 5 0M16 8l2-2a4 4 0 0 1 5 5l-5 5a4 4 0 0 1-5 0",
        _ => "m12 3 2.2 6.8L21 12l-6.8 2.2L12 21l-2.2-6.8L3 12l6.8-2.2ZM20 2v4M18 4h4",
    };
    view! { <svg class="icon" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d=path/></svg> }
}

#[component]
fn Brand() -> impl IntoView {
    view! { <div class="brand"><span class="brand-mark"><svg viewBox="0 0 48 48" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true"><path d="M13 12h15l7 7v17H13zM28 12v8h7M9 17v22h19M18 26h12M18 31h9"/></svg></span><div><strong>"Prompt Forge"</strong><span>"提示词工坊"</span></div></div> }
}

#[component]
pub fn App() -> impl IntoView {
    let ui = Ui::new();
    provide_context(ui);
    let callback = Closure::<dyn FnMut(String)>::new(move |payload: String| {
        if let Ok(delta) = serde_json::from_str::<Delta>(&payload) {
            if ui.busy.get_untracked() && delta.request_id == ui.request_id.get_untracked() {
                ui.output.update(|text| text.push_str(&delta.text));
            }
        }
    });
    let function = callback
        .as_ref()
        .unchecked_ref::<js_sys::Function>()
        .clone();
    callback.forget(); // One subscription for the lifetime of this CSR root.
    spawn_local(async move {
        if let Err(e) = ipc::listen_deltas(&function).await {
            ui.notify(
                e.as_string()
                    .unwrap_or_else(|| "流式事件订阅失败，请重新打开应用".into()),
                true,
            );
            return;
        }
        match ipc::call::<Settings>("get_settings", json!({})).await {
            Ok(settings) => {
                ipc::apply_theme(&settings.theme);
                ui.settings.set(settings);
            }
            Err(e) => ui.notify(e, true),
        }
        match ipc::call::<Vec<Provider>>("list_providers", json!({})).await {
            Ok(providers) => {
                let settings = ui.settings.get_untracked();
                if !providers.iter().any(|p| p.id == settings.active_id) {
                    if let Some(first) = providers.first() {
                        ui.settings.update(|s| {
                            s.active_id = first.id.clone();
                            s.model = first.model.clone();
                        });
                    }
                }
                ui.providers.set(providers);
            }
            Err(e) => ui.notify(e, true),
        }
        ui.refresh_history();
        ui.ready.set(true);
    });
    let keyboard = Closure::<dyn FnMut(String)>::new(move |key: String| match key.as_str() {
        "generate" if ui.panel.get_untracked().is_empty() => ui.run(Action::Generate),
        "copy" if ui.panel.get_untracked().is_empty() => ui.copy(),
        "settings" if !ui.busy.get_untracked() => ui.panel.set("settings"),
        "new" if ui.panel.get_untracked().is_empty() => ui.new_draft(),
        "escape" => ui.panel.set(""),
        _ => {}
    });
    ipc::bind_shortcuts(keyboard.as_ref().unchecked_ref());
    keyboard.forget();
    view! {
        <div class="app-shell">
            <aside class="sidebar">
                <Brand/>
                <button class="new-button" disabled=move || ui.busy.get() on:click=move |_| ui.new_draft()><Icon name="plus"/>"新建提示词"<kbd>"N"</kbd></button>
                <div class="nav-label">"工作空间"</div>
                <nav aria-label="主导航">
                    <button class="nav-item active" on:click=move |_| ui.panel.set("")><Icon name="grid"/>"提示词工作台"<span class="nav-dot"/></button>
                    <button class="nav-item" on:click=move |_| ui.open_history(false)><Icon name="clock"/>"历史记录"<span class="nav-count">{move || ui.history.get().len()}</span></button>
                    <button class="nav-item" on:click=move |_| ui.open_history(true)><Icon name="star"/>"我的收藏"</button>
                </nav>
                <div class="sidebar-tip"><span class="tip-icon"><Icon name="bolt"/></span><strong>"好问题，是好答案的开始"</strong><p>"描述你的目标，其余交给工坊。让每次与 AI 的对话，都更进一步。"</p><span class="tip-rule"/></div>
                <div class="sidebar-bottom"><button class="connection-card" disabled=move || ui.busy.get() on:click=move |_| ui.panel.set("settings")><span class="connection-icon"><Icon name="link"/></span><span><strong>{move || ui.active_provider().map(|p| p.name).unwrap_or_else(|| "连接你的模型".into())}</strong><small>{move || if ui.active_provider().is_some() { "管理模型配置" } else { "支持多种 API 协议" }}</small></span><Icon name="chevron"/></button>
                <button class="nav-item" on:click=move |_| ui.panel.set("settings")><Icon name="settings"/>"设置与偏好"<kbd>","</kbd></button><div class="local-note"><span class="status-dot"/>"本地优先 · 灵感由你掌握"</div></div>
            </aside>
            <div class="main-shell">
                <header class="topbar"><div class="breadcrumb"><span class="mobile-brand"><Brand/></span><span class="desktop-crumb">"工作空间"<span class="slash">"/"</span><strong>"提示词工作台"</strong></span></div><div class="topbar-actions"><span class="connection-pill"><span class="status-dot"/>{move || if !ipc::is_native() { "浏览器预览" } else if ui.active_provider().is_some() { "模型已连接" } else { "等待连接模型" }}</span><button class="icon-button" title="主题与偏好" aria-label="主题与偏好" on:click=move |_| ui.panel.set("settings")><Icon name="sun"/></button></div></header>
                <main id="main-content">
                    <section class="intro"><div><div class="eyebrow"><span/>"MAKE EVERY PROMPT COUNT"</div><h1>"让想法，成为"<em>"好提示词。"</em></h1><p>"从模糊的灵感到清晰的指令，让 AI 更懂你想要什么。"</p></div><span class="intro-stamp"><Icon name="spark"/>"为更好的答案而造"</span></section>
                    <div class="workspace-grid">
                        <section class="editor-card input-card" aria-label="描述你的想法"><div class="card-heading"><div class="heading-title"><span class="step-number">"01"</span><h2>"描述你的想法"</h2></div><span class="subtle-label">"起点，不必完美"</span></div>
                            <div class="input-body"><label class="sr-only" for="prompt-input">"你的需求或原始提示词"</label><textarea id="prompt-input" class="idea-input" placeholder="你想让 AI 帮你做什么？\n\n可以是一句话、一个目标，或一段需要打磨的提示词。\n例如：帮我为一款新的咖啡品牌写一份社交媒体推广方案……" prop:value=move || ui.input.get() disabled=move || ui.busy.get() on:focus=move |_| ui.checkpoint() on:input=move |e| ui.edit_input(event_target_value(&e))/><div class="input-meta" title="Token 为粗略预估，非模型实际计费值"><span><Icon name="shield"/>"你的内容仅发送至所选模型"</span><span>{move || word_count(&ui.input.get())}" 字 · ≈ "{move || estimate_tokens(&ui.input.get())}" Tokens"</span></div></div>
                            <div class="preferences"><div class="preferences-heading"><Icon name="settings"/><span>"按需微调"</span><small>"可选"</small></div><div class="preference-grid">
                                <label for="prompt-scene">"使用场景"<select aria-label="使用场景" id="prompt-scene" prop:value=move || ui.scene.get() disabled=move || ui.busy.get() on:change=move |e| ui.scene.set(event_target_value(&e))>{SCENES.into_iter().map(|scene| view! { <option value=scene>{scene}</option> }).collect_view()}</select></label>
                                <label for="prompt-length">"内容长度"<select aria-label="内容长度" id="prompt-length" prop:value=move || ui.length.get() disabled=move || ui.busy.get() on:change=move |e| ui.length.set(event_target_value(&e))>{LENGTHS.into_iter().map(|(value, label)| view! { <option value=value>{label}</option> }).collect_view()}</select></label>
                                <label>"输出语言"<select prop:value=move || ui.language.get() disabled=move || ui.busy.get() on:change=move |e| ui.language.set(event_target_value(&e))><option value="">"跟随输入"</option><option>"中文"</option><option>"English"</option><option>"日本語"</option></select></label>
                            </div><Show when=move || ui.length.get() == "自定义"><div class="custom-length-row"><label for="custom-length">"自定义字数"</label><input id="custom-length" type="number" inputmode="numeric" min="50" max="5000" step="1" aria-describedby="custom-length-help" aria-invalid=move || request_length("自定义", &ui.custom_length.get()).is_err().to_string() disabled=move || ui.busy.get() prop:value=move || ui.custom_length.get() on:input=move |e| ui.custom_length.set(event_target_value(&e))/><span id="custom-length-help" class:field-error=move || request_length("自定义", &ui.custom_length.get()).is_err()>{move || request_length("自定义", &ui.custom_length.get()).err().unwrap_or_else(|| "50～5000 字".into())}</span></div></Show><label class="active-model-row"><span>"当前模型"</span><select aria-label="切换模型" disabled=move || ui.busy.get() || ui.active_provider().is_none() prop:value=move || ui.settings.get().model on:change=move |e| { ui.settings.update(|s| s.model = event_target_value(&e)); ui.save_preferences(); }><option value="" disabled>"在设置中添加模型"</option>{move || { let current = ui.settings.get().model; let mut models = ui.active_provider().map(|p| models_for(&p)).unwrap_or_default(); if !current.is_empty() && !models.contains(&current) { models.insert(0, current); } models.into_iter().map(|model| view! { <option value=model.clone()>{model.clone()}</option> }).collect_view() }}</select></label></div>
                            <div class="input-footer"><div class="model-picker"><Icon name="bolt"/><select aria-label="切换模型配置" disabled=move || ui.busy.get() prop:value=move || ui.settings.get().active_id on:change=move |e| { let id = event_target_value(&e); if let Some(p) = ui.providers.get_untracked().into_iter().find(|p| p.id == id) { ui.settings.update(|s| { s.active_id = p.id; s.model = p.model; }); ui.save_preferences(); } }><option value="" disabled>"选择模型"</option>{move || ui.providers.get().into_iter().map(|p| view! { <option value=p.id>{p.name}</option> }).collect_view()}</select><button class="icon-button small" title="配置模型" aria-label="配置模型" disabled=move || ui.busy.get() on:click=move |_| ui.panel.set("settings")><Icon name="settings"/></button></div>
                            <Show when=move || ui.busy.get() fallback=move || view! { <button class="primary-button generate-button" disabled=move || !ui.ready.get() || ui.input.get().trim().is_empty() on:click=move |_| ui.run(Action::Generate)><Icon name="spark"/>"生成提示词"<kbd>"⌘ / Ctrl ↵"</kbd></button> }><button class="primary-button cancel-button" disabled=move || ui.cancelling.get() on:click=move |_| ui.cancel()><Icon name="stop"/>{move || if ui.cancelling.get() { "正在停止…" } else { "停止生成" }}</button></Show></div>
                        </section>
                        <section class="editor-card result-card" aria-label="生成的提示词" aria-busy=move || ui.busy.get()><div class="card-heading"><div class="heading-title"><span class="step-number">"02"</span><h2>"打磨后的提示词"</h2></div><div class="result-heading-actions"><Show when=move || !ui.output.get().is_empty()><button class="icon-button small" title="查看版本" aria-label="查看版本" disabled=move || ui.busy.get() || ui.history_id.get().is_none() on:click=move |_| { ui.query.set(String::new()); ui.refresh_history(); ui.panel.set("versions"); }><Icon name="clock"/></button><button class="icon-button small" title="收藏提示词" aria-label="收藏提示词" class:selected=move || ui.current_entry().is_some_and(|e| e.favorite) disabled=move || ui.busy.get() || ui.history_id.get().is_none() on:click=move |_| { if let Some(id) = ui.history_id.get_untracked() { ui.favorite(id); } }><Icon name="star"/></button><button class="icon-button small" title="切换预览和源码" aria-label="切换预览和源码" on:click=move |_| ui.raw.update(|v| *v = !*v)><Icon name="code"/></button></Show><span class="ready-badge">{move || if ui.busy.get() { "生成中" } else if ui.output.get().is_empty() { "待生成" } else { "已就绪" }}</span></div></div>
                        <Show when=move || !ui.output.get().is_empty() || ui.busy.get() fallback=move || view! { <div class="empty-result"><div class="empty-art"><span class="art-orbit orbit-one"/><span class="art-orbit orbit-two"/><div class="paper paper-back"/><div class="paper paper-front"><Icon name="spark"/><i/><i/><i/></div><span class="art-star star-one">"✦"</span><span class="art-star star-two">"+"</span></div><h3>"好提示词，在这里发生"</h3><p>"写下你的想法，工坊会帮你理清角色、\n目标与细节，构建更有效的 AI 指令。"</p><div class="empty-steps"><span><i>"1"</i>"描述想法"</span><Icon name="arrow"/><span><i>"2"</i>"一键打磨"</span><Icon name="arrow"/><span><i>"3"</i>"复制使用"</span></div></div> }>
                            <div class="result-content" aria-live="polite"><Show when=move || ui.raw.get() fallback=move || view! { <div class="rendered-prompt">{move || render_prompt(&ui.output.get())}</div> }><textarea class="result-source" aria-label="编辑提示词正文" spellcheck="false" prop:value=move || ui.output.get() disabled=move || ui.busy.get() on:focus=move |_| ui.checkpoint() on:input=move |e| ui.output.set(event_target_value(&e))/></Show><Show when=move || ui.busy.get()><span class="stream-cursor"/></Show></div>
                        </Show>
                        <div class="result-footer" title="复制纯正文；Token 为粗略预估，实际值因模型而异"><span><Icon name="check"/>{move || if ui.output.get().is_empty() { "更清晰 · 更完整 · 更有效".into() } else { format!("{} 字 · ≈ {} Tokens", word_count(&ui.output.get()), estimate_tokens(&ui.output.get())) }}</span><button class="secondary-button" disabled=move || ui.output.get().is_empty() on:click=move |_| ui.copy()><Icon name="copy"/>"复制"</button></div></section>
                    </div>
                    <Show when=move || (!ui.input.get().trim().is_empty() || !ui.undo.get().is_empty()) && !ui.busy.get()><section class="refine-section" aria-label="继续打磨"><div class="refine-header"><Icon name="spark"/><strong>"再好一点"</strong><span>{move || if ui.output.get().is_empty() { "直接优化已有提示词，无需先生成" } else { "保留想法，继续打磨" }}</span></div><div class="undo-actions"><button class="text-button" disabled=move || ui.undo.get().is_empty() on:click=move |_| ui.undo_edit()><Icon name="clock"/>"撤销编辑"</button><button class="text-button" disabled=move || !ui.current_entry().is_some_and(|e| e.versions.len() > 1) on:click=move |_| ui.previous_version()>"上个版本"</button></div><div class="refine-actions">{[Action::Optimize, Action::Complete, Action::Shorten, Action::Enhance].into_iter().map(move |action| view! { <button class="chip-button" on:click=move |_| ui.run(action)>{action_label(action)}<Icon name="arrow"/></button> }).collect_view()}</div><div class="revision-input"><label class="sr-only" for="revision">"自定义修改要求"</label><input id="revision" placeholder="还想改哪里？例如：更专业一些，并加入具体的输出格式" prop:value=move || ui.instruction.get() on:input=move |e| ui.instruction.set(event_target_value(&e))/><button class="secondary-button" disabled=move || ui.instruction.get().trim().is_empty() on:click=move |_| ui.run(Action::Revise)>"修改"<Icon name="arrow"/></button></div></section></Show>
                    <section class="examples-section"><div class="section-caption"><div><Icon name="book"/><h2>"还没有灵感？从这里开始"</h2></div><span>"点击示例，试试一个好开头"</span></div><div class="example-grid">{EXAMPLES.into_iter().enumerate().map(move |(index, (category, title, prompt))| view! { <button class="example-card" disabled=move || ui.busy.get() on:click=move |_| { ui.new_draft(); ui.input.set(prompt.into()); if let Some(element) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("prompt-input")) { if let Ok(element) = element.dyn_into::<web_sys::HtmlElement>() { let _ = element.focus(); } } }><span class="example-top"><span class=format!("example-icon example-icon-{index}")><Icon name=match index { 0 => "folder", 1 => "edit", _ => "code" }/></span><span>{category}</span><Icon name="arrow"/></span><strong>{title}</strong><p>{preview(prompt, 42)}</p></button> }).collect_view()}</div></section>
                    <footer class="page-footer"><span>"少一点试探，多一点心意。"</span><span>"PROMPT FORGE"<i/>"用清晰，连接灵感与答案"</span></footer>
                </main>
            </div>
            <nav class="mobile-nav" aria-label="移动导航"><button on:click=move |_| ui.panel.set("")><Icon name="grid"/>"工作台"</button><button on:click=move |_| ui.open_history(false)><Icon name="clock"/>"历史"</button><button on:click=move |_| ui.open_history(true)><Icon name="star"/>"收藏"</button><button on:click=move |_| ui.panel.set("settings")><Icon name="settings"/>"设置"</button></nav>
            <Show when=move || !ui.notice.get().is_empty()><div class="toast" class:toast-error=move || ui.error.get() role="status" aria-live="polite"><Icon name= "check"/><span>{move || ui.notice.get()}</span><button class="icon-button small" aria-label="关闭通知" on:click=move |_| ui.notice.set(String::new())><Icon name="close"/></button></div></Show>
            {move || match ui.panel.get() { "settings" => view! { <SettingsPanel/> }.into_any(), "history" => view! { <HistoryPanel/> }.into_any(), "versions" => view! { <VersionsPanel/> }.into_any(), _ => ().into_any() }}
        </div>
    }
}

fn render_prompt(text: &str) -> impl IntoView {
    // Render a deliberately small Markdown subset as escaped DOM text, never innerHTML.
    let mut code = false;
    text.lines()
        .map(|line| {
            if line.starts_with("```") {
                code = !code;
                return view! { <div class="code-delimiter">{line.to_owned()}</div> }.into_any();
            }
            if code {
                return view! { <pre class="code-line">{line.to_owned()}</pre> }.into_any();
            }
            if let Some(title) = line
                .strip_prefix("### ")
                .or_else(|| line.strip_prefix("## "))
                .or_else(|| line.strip_prefix("# "))
            {
                return view! { <h3>{title.to_owned()}</h3> }.into_any();
            }
            if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                return view! { <p class="markdown-list"><span>"•"</span>{item.to_owned()}</p> }
                    .into_any();
            }
            view! { <p>{if line.is_empty() { "\u{00a0}".into() } else { line.to_owned() }}</p> }
                .into_any()
        })
        .collect_view()
}

#[component]
fn ModalFrame(title: &'static str, subtitle: &'static str, children: Children) -> impl IntoView {
    let ui = expect_context::<Ui>();
    view! { <div class="modal-overlay"><button class="modal-backdrop" aria-label="关闭对话框" on:click=move |_| ui.panel.set("")/><section class="modal" role="dialog" aria-modal="true" aria-label=title tabindex="-1"><header class="modal-heading"><div><div class="eyebrow">"YOUR PERSONAL WORKSPACE"</div><h2>{title}</h2><p>{subtitle}</p></div><button class="icon-button" aria-label="关闭对话框" on:click=move |_| ui.panel.set("")><Icon name="close"/></button></header>{children()}</section></div> }
}

#[component]
fn SettingsPanel() -> impl IntoView {
    let ui = expect_context::<Ui>();
    // Arc signals outlive a closing dialog while an in-flight request settles.
    let initial = ui.active_provider().unwrap_or_default();
    let draft = ArcRwSignal::new(initial.clone());
    let original = ArcRwSignal::new(initial);
    let key = ArcRwSignal::new(String::new());
    let headers = ArcRwSignal::new(String::new());
    let replace = ArcRwSignal::new(false);
    let pending = ArcRwSignal::new(false);
    let status = ArcRwSignal::new(String::new());
    let status_error = ArcRwSignal::new(false);

    let input = {
        let draft = draft.clone();
        let original = original.clone();
        let replace = replace.clone();
        let key = key.clone();
        let headers = headers.clone();
        move || -> Result<ProfileInput, String> {
            let p = draft.get_untracked();
            let before = original.get_untracked();
            edited_profile_input(
                &before,
                p,
                replace.get_untracked(),
                &key.get_untracked(),
                &headers.get_untracked(),
            )
        }
    };
    let input = std::sync::Arc::new(input);
    let operate = {
        let draft = draft.clone();
        let original = original.clone();
        let key = key.clone();
        let headers = headers.clone();
        let replace = replace.clone();
        let pending = pending.clone();
        let status = status.clone();
        let status_error = status_error.clone();
        let input = input.clone();
        move |operation: &'static str| {
            if pending.get_untracked() {
                return;
            }
            let profile = match input() {
                Ok(value) => value,
                Err(error) => {
                    status.set(error);
                    status_error.set(true);
                    return;
                }
            };
            pending.set(true);
            status_error.set(false);
            status.set(
                match operation {
                    "save_provider" => "正在保存配置…",
                    "list_models" => "正在获取模型列表…",
                    _ => "正在测试连接…",
                }
                .into(),
            );
            let draft = draft.clone();
            let original = original.clone();
            let key = key.clone();
            let headers = headers.clone();
            let replace = replace.clone();
            let pending = pending.clone();
            let status = status.clone();
            let status_error = status_error.clone();
            spawn_local(async move {
                let result: Result<String, String> = match operation {
                    "save_provider" => {
                        match ipc::call::<Provider>(operation, json!({"data": profile})).await {
                            Ok(provider) => {
                                ui.providers.update(|list| {
                                    if let Some(item) =
                                        list.iter_mut().find(|p| p.id == provider.id)
                                    {
                                        *item = provider.clone();
                                    } else {
                                        list.push(provider.clone());
                                    }
                                });
                                ui.settings.update(|s| {
                                    s.active_id = provider.id.clone();
                                    s.model = provider.model.clone();
                                });
                                ui.save_preferences();
                                draft.set(provider.clone());
                                original.set(provider);
                                key.set(String::new());
                                headers.set(String::new());
                                replace.set(false);
                                Ok("配置已保存，并设为当前模型。凭据不会回显。".into())
                            }
                            Err(e) => Err(e),
                        }
                    }
                    "list_models" => {
                        match ipc::call::<Vec<String>>(operation, json!({"data": profile})).await {
                            Ok(models) => {
                                let count = models.len();
                                draft.update(|p| {
                                    if p.model.is_empty() {
                                        p.model = models.first().cloned().unwrap_or_default();
                                    }
                                    p.models = models;
                                });
                                Ok(format!(
                                    "已获取 {count} 个模型；保存后生效，也可手动填写模型名称。"
                                ))
                            }
                            Err(e) => Err(e),
                        }
                    }
                    _ => ipc::call::<String>(operation, json!({"data": profile})).await,
                };
                match result {
                    Ok(message) => status.set(message),
                    Err(e) => {
                        status.set(e);
                        status_error.set(true);
                    }
                }
                pending.set(false);
            });
        }
    };
    let operate = std::sync::Arc::new(operate);
    let delete = {
        let draft = draft.clone();
        let original = original.clone();
        let key = key.clone();
        let headers = headers.clone();
        let pending = pending.clone();
        let status = status.clone();
        let status_error = status_error.clone();
        move |_| {
            if pending.get_untracked() || ui.busy.get_untracked() {
                return;
            }
            let id = draft.get_untracked().id;
            if id.is_empty()
                || !ipc::confirm_action("确定删除此模型配置及保存的凭据？历史记录不会删除。")
            {
                return;
            }
            pending.set(true);
            let draft = draft.clone();
            let original = original.clone();
            let key = key.clone();
            let headers = headers.clone();
            let pending = pending.clone();
            let status = status.clone();
            let status_error = status_error.clone();
            spawn_local(async move {
                match ipc::call::<()>("delete_provider", json!({"data": id})).await {
                    Ok(()) => {
                        ui.providers.update(|list| list.retain(|p| p.id != id));
                        if ui.settings.get_untracked().active_id == id {
                            let next = ui
                                .providers
                                .get_untracked()
                                .first()
                                .cloned()
                                .unwrap_or_default();
                            ui.settings.update(|s| {
                                s.active_id = next.id;
                                s.model = next.model;
                            });
                            ui.save_preferences();
                        }
                        draft.set(Provider::default());
                        original.set(Provider::default());
                        key.set(String::new());
                        headers.set(String::new());
                        status.set("配置已删除。".into());
                        status_error.set(false);
                    }
                    Err(e) => {
                        status.set(e);
                        status_error.set(true);
                    }
                }
                pending.set(false);
            });
        }
    };
    view! {
        <ModalFrame title="设置与模型" subtitle="连接你信任的模型，让工坊按你的习惯工作。">
            <div class="modal-body settings-body"><section class="settings-section"><h3>"外观与偏好"</h3><div class="appearance-row"><div><strong>"界面主题"</strong><p>"选一种舒服的创作氛围"</p></div><div class="segmented" role="group" aria-label="界面主题">{[("light", "浅色", "sun"), ("dark", "深色", "moon"), ("system", "跟随系统", "monitor")].into_iter().map(move |(theme, label, icon)| view! { <button class:selected=move || ui.settings.get().theme == theme on:click=move |_| { ui.settings.update(|s| s.theme = theme.into()); ipc::apply_theme(theme); ui.save_preferences(); }><Icon name=icon/>{label}</button> }).collect_view()}</div></div><label class="toggle-row"><span><strong>"保留生成历史"</strong><small>"在本机保存生成结果，支持收藏和版本回溯"</small></span><input type="checkbox" prop:checked=move || ui.settings.get().history on:change=move |e| { ui.settings.update(|s| s.history = event_target_checked(&e)); ui.save_preferences(); }/></label></section>
                <section class="settings-section"><div class="section-title-row"><h3>"模型配置"</h3><span class="tiny-label">"凭据仅写入，不回显"</span></div>
                <div class="profile-select-row"><label>"编辑配置"<select disabled={let pending = pending.clone(); move || pending.get() || ui.busy.get()} prop:value={let draft = draft.clone(); move || draft.get().id} on:change={let draft = draft.clone(); let original = original.clone(); let key = key.clone(); let headers = headers.clone(); let replace = replace.clone(); let status = status.clone(); move |e| { let id = event_target_value(&e); let provider = ui.providers.get_untracked().into_iter().find(|p| p.id == id).unwrap_or_default(); draft.set(provider.clone()); original.set(provider); key.set(String::new()); headers.set(String::new()); replace.set(false); status.set(String::new()); }}><option value="">"＋ 新建模型配置"</option>{move || ui.providers.get().into_iter().map(|p| view! { <option value=p.id>{p.name}</option> }).collect_view()}</select></label></div>
                <fieldset disabled={let pending = pending.clone(); move || pending.get() || ui.busy.get()} class="provider-fields">
                    <div class="form-grid"><label>"配置名称"<input placeholder="例如：日常写作" prop:value={let draft = draft.clone(); move || draft.get().name} on:input={let draft = draft.clone(); move |e| draft.update(|p| p.name = event_target_value(&e))}/></label><label>"API 协议"<select aria-label="API 协议" prop:value={let draft = draft.clone(); move || format!("{:?}", draft.get().protocol)} on:change={let draft = draft.clone(); let key = key.clone(); let headers = headers.clone(); let replace = replace.clone(); let status = status.clone(); let status_error = status_error.clone(); move |e| { let protocol = parse_protocol(&event_target_value(&e)); if draft.get_untracked().protocol != protocol { draft.update(|p| p.protocol = protocol); key.set(String::new()); headers.set(String::new()); replace.set(false); status.set("协议已更改，请重新输入 Key 和附加请求头，再保存或测试连接。".into()); status_error.set(false); } }}>{[Protocol::Chat, Protocol::Responses, Protocol::Claude, Protocol::Gemini].into_iter().map(|p| view! { <option value=format!("{p:?}")>{protocol_name(p)}</option> }).collect_view()}</select></label></div>
                    <label>"Base URL"<input type="url" placeholder="https://your-api.example/v1" autocomplete="off" spellcheck="false" prop:value={let draft = draft.clone(); move || draft.get().base_url} on:input={let draft = draft.clone(); move |e| draft.update(|p| p.base_url = event_target_value(&e))}/></label>
                    <div class="secret-label"><span>"API Key"</span><span class="secret-status">{let draft = draft.clone(); move || if draft.get().has_key { "已安全保存 · 不回显" } else { "未保存凭据" }}</span></div>
                    <input aria-label="API Key" type="password" autocomplete="new-password" placeholder="输入新 Key；不更新则保留原凭据" prop:value={let key = key.clone(); move || key.get()} on:input={let key = key.clone(); let replace = replace.clone(); move |e| { key.set(event_target_value(&e)); replace.set(true); }}/>
                    <label class="checkbox-label"><input type="checkbox" prop:checked={let replace = replace.clone(); move || replace.get()} on:change={let replace = replace.clone(); move |e| replace.set(event_target_checked(&e))}/>"更新凭据（同时替换 Key 和附加请求头；留空表示清空）"</label>
                    <div class="model-input-row"><label>"模型名称"<input list="available-models" placeholder="手动输入，或获取模型后选择" prop:value={let draft = draft.clone(); move || draft.get().model} on:input={let draft = draft.clone(); move |e| draft.update(|p| p.model = event_target_value(&e))}/><datalist id="available-models">{let draft = draft.clone(); move || models_for(&draft.get()).into_iter().map(|model| view! { <option value=model/> }).collect_view()}</datalist></label><button class="secondary-button" on:click={let operate = operate.clone(); move |_| operate("list_models")}><Icon name="clock"/>"获取模型"</button></div>
                    <details class="advanced-settings"><summary>"高级连接设置"</summary><div class="advanced-fields"><div class="form-grid"><label>"自定义请求路径"<input placeholder="留空使用协议默认路径" prop:value={let draft = draft.clone(); move || draft.get().path} on:input={let draft = draft.clone(); move |e| draft.update(|p| p.path = event_target_value(&e))}/></label><label>"认证方式 / Header 名"<input list="auth-modes" placeholder="auto" prop:value={let draft = draft.clone(); move || draft.get().auth} on:input={let draft = draft.clone(); move |e| draft.update(|p| p.auth = event_target_value(&e))}/><datalist id="auth-modes"><option value="auto"/><option value="bearer"/><option value="x-api-key"/><option value="x-goog-api-key"/></datalist></label></div><div class="form-grid"><label>"超时时间（秒）"<input type="number" min="1" max="3600" prop:value={let draft = draft.clone(); move || draft.get().timeout_secs} on:input={let draft = draft.clone(); move |e| draft.update(|p| p.timeout_secs = event_target_value(&e).parse().unwrap_or(0))}/></label><label>"最大输出 Tokens"<input type="number" min="1" prop:value={let draft = draft.clone(); move || draft.get().max_tokens} on:input={let draft = draft.clone(); move |e| draft.update(|p| p.max_tokens = event_target_value(&e).parse().unwrap_or(0))}/></label></div><label>"附加请求头（JSON）"<textarea class="headers-input" placeholder=r#"{"X-Custom-Header": "value"}"# autocomplete="off" spellcheck="false" prop:value={let headers = headers.clone(); move || headers.get()} on:input={let headers = headers.clone(); let replace = replace.clone(); move |e| { headers.set(event_target_value(&e)); replace.set(true); }}/></label><label class="checkbox-label"><input type="checkbox" prop:checked={let draft = draft.clone(); move || draft.get().stream} on:change={let draft = draft.clone(); move |e| draft.update(|p| p.stream = event_target_checked(&e))}/>"启用流式输出"</label></div></details>
                </fieldset>
                <Show when={let status = status.clone(); move || !status.get().is_empty()}><p class="form-status" class:error={let status_error = status_error.clone(); move || status_error.get()} role="status">{let status = status.clone(); move || status.get()}</p></Show>
                <div class="settings-actions"><button class="danger-button" disabled={let draft = draft.clone(); let pending = pending.clone(); move || draft.get().id.is_empty() || pending.get() || ui.busy.get()} on:click=delete><Icon name="trash"/>"删除配置"</button><div><button class="secondary-button" disabled={let pending = pending.clone(); move || pending.get() || ui.busy.get()} on:click={let operate = operate.clone(); move |_| operate("test_connection")}>"测试连接"</button><button class="primary-button" disabled={let pending = pending.clone(); move || pending.get() || ui.busy.get()} on:click={let operate = operate.clone(); move |_| operate("save_provider")}><Icon name="check"/>"保存并使用"</button></div></div>
                </section><div class="settings-footnote"><Icon name="shield"/><span>"Key 和附加请求头仅通过本机 IPC 提交。浏览器预览不会保存凭据，也不会模拟生成结果。"</span></div>
                <div class="shortcut-list"><span>"快捷键"</span><span><kbd>"⌘ / Ctrl ↵"</kbd>"生成"</span><span><kbd>"⌘ / Ctrl ⇧ C"</kbd>"复制"</span><span><kbd>"Esc"</kbd>"关闭面板"</span></div>
            </div>
        </ModalFrame>
    }
}

#[component]
fn HistoryPanel() -> impl IntoView {
    let ui = expect_context::<Ui>();
    let clear = move |_| {
        if ui.busy.get_untracked()
            || !ipc::confirm_action("清空所有未收藏的历史记录？收藏内容会保留，此操作无法撤销。")
        {
            return;
        }
        spawn_local(async move {
            match ipc::call::<()>("clear_history", json!({})).await {
                Ok(()) => {
                    if !ui.current_entry().is_some_and(|e| e.favorite) {
                        ui.history_id.set(None);
                    }
                    ui.refresh_history();
                    ui.notify("已清空未收藏的历史记录。", false);
                }
                Err(e) => ui.notify(e, true),
            }
        });
    };
    view! { <ModalFrame title="灵感档案" subtitle="每一次打磨，都值得留下。历史与收藏仅保存在本机。"><div class="history-toolbar"><div class="segmented"><button class:selected=move || !ui.favorites_only.get() on:click=move |_| ui.favorites_only.set(false)>"全部历史"</button><button class:selected=move || ui.favorites_only.get() on:click=move |_| ui.favorites_only.set(true)><Icon name="star"/>"我的收藏"</button></div><button class="danger-button" disabled=move || ui.busy.get() on:click=clear><Icon name="trash"/>"清空历史"</button></div><div class="history-search"><Icon name="search"/><input aria-label="搜索历史记录" type="search" placeholder="搜索想法、提示词内容…" prop:value=move || ui.query.get() on:input=move |e| { ui.query.set(event_target_value(&e)); ui.refresh_history(); }/></div><div class="modal-body history-list">
        <Show when=move || ui.history.get().iter().any(|e| !ui.favorites_only.get() || e.favorite) fallback=move || view! { <div class="empty-history"><Icon name="folder"/><h3>{move || if ui.favorites_only.get() { "把喜欢的灵感，留在这里" } else if !ui.query.get().is_empty() { "没有找到匹配的记录" } else { "你的灵感档案，正待开启" }}</h3><p>"生成提示词后，记录会出现在这里。点亮星标，即可加入收藏。"</p><button class="secondary-button" on:click=move |_| ui.panel.set("")>"回到工作台"<Icon name="arrow"/></button></div> }>
            {move || ui.history.get().into_iter().filter(|e| !ui.favorites_only.get() || e.favorite).map(|entry| view! { <HistoryRow entry/> }).collect_view()}
        </Show>
    </div></ModalFrame> }
}

#[component]
fn HistoryRow(entry: Entry) -> impl IntoView {
    let ui = expect_context::<Ui>();
    let id = entry.id;
    let load = entry.clone();
    let versions = entry.versions.len();
    let remove = move |_| {
        if ui.busy.get_untracked() || !ipc::confirm_action("确定删除这条历史及其所有版本？")
        {
            return;
        }
        spawn_local(async move {
            match ipc::call::<()>("delete_history", json!({"data": id})).await {
                Ok(()) => {
                    ui.history.update(|list| list.retain(|e| e.id != id));
                    if ui.history_id.get_untracked() == Some(id) {
                        ui.history_id.set(None);
                    }
                }
                Err(e) => ui.notify(e, true),
            }
        });
    };
    view! { <article class="history-card"><div class="history-card-top"><span><Icon name="clock"/>{ipc::format_date(entry.updated_at as f64)}</span><span>{versions}" 个版本"</span></div><button class="history-open" disabled=move || ui.busy.get() on:click=move |_| ui.load_entry(load.clone())><h3>{preview(&entry.input, 48)}</h3><p>{preview(&entry.output, 100)}</p></button><div class="history-card-bottom"><span>"点击打开并继续打磨"</span><div><button class="icon-button small" class:selected=move || ui.history.get().iter().find(|e| e.id == id).is_some_and(|e| e.favorite) aria-label="切换收藏" on:click=move |_| ui.favorite(id)><Icon name="star"/></button><button class="icon-button small" aria-label="删除历史记录" disabled=move || ui.busy.get() on:click=remove><Icon name="trash"/></button></div></div></article> }
}

#[component]
fn VersionsPanel() -> impl IntoView {
    let ui = expect_context::<Ui>();
    let pending = ArcRwSignal::new(false);
    view! { <ModalFrame title="版本回溯" subtitle="找到最合适的表达。恢复旧版本会追加一个新版本，不会覆盖原记录。"><div class="modal-body version-list">{move || ui.current_entry().map(|entry| {
        let count = entry.versions.len(); let id = entry.id;
        entry.versions.into_iter().enumerate().rev().map(|(index, text)| {
            let pending = pending.clone(); let disabled = pending.clone();
            view! { <article class="version-card"><header><span class="version-badge">{format!("V{}", index + 1)}</span><strong>{if index + 1 == count { "当前版本" } else { "历史版本" }}</strong><button class="secondary-button" disabled=move || disabled.get() || ui.busy.get() on:click=move |_| {
                if pending.get_untracked() || ui.busy.get_untracked() { return; }
                let pending = pending.clone(); pending.set(true);
                spawn_local(async move {
                    match ipc::call::<Entry>("restore_version", json!({"data": [id, index]})).await {
                        Ok(entry) => { let restored = entry.clone(); ui.history.update(|list| { if let Some(e) = list.iter_mut().find(|e| e.id == id) { *e = entry; } }); ui.load_entry(restored); ui.notify("版本已恢复，并追加至版本历史。", false); },
                        Err(e) => ui.notify(e, true),
                    }
                    pending.set(false);
                });
            }>"恢复此版本"</button></header><pre>{text}</pre></article> }
        }).collect_view()
    })}</div></ModalFrame> }
}
