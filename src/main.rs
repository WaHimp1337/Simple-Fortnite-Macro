#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("This application is intended for Windows.");
}

#[cfg(windows)]
mod app {
    use std::fmt;
    use std::io;
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use eframe::egui;
    use serde::{Deserialize, Serialize};
    use winapi::shared::minwindef::{DWORD, LPARAM, LRESULT, UINT, WPARAM};
    use winapi::shared::windef::HHOOK;
    use winapi::um::processthreadsapi::GetCurrentThreadId;
    use winapi::um::winuser::{
        CallNextHookEx, GetMessageW, INPUT, INPUT_KEYBOARD, INPUT_MOUSE, KBDLLHOOKSTRUCT,
        KEYBDINPUT, LLKHF_INJECTED, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
        MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW,
        PostThreadMessageW, SendInput, SetWindowsHookExW, UnhookWindowsHookEx, VK_BACK, VK_CAPITAL,
        VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_F4, VK_F5,
        VK_F6, VK_F7, VK_F8, VK_F9, VK_F10, VK_F11, VK_F12, VK_HOME, VK_INSERT, VK_LCONTROL,
        VK_LEFT, VK_LMENU, VK_LSHIFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT,
        VK_RMENU, VK_RSHIFT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP, WH_KEYBOARD_LL, WH_MOUSE_LL,
        WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_QUIT,
        WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN, WM_XBUTTONUP,
        XBUTTON1, XBUTTON2,
    };

    const HC_ACTION: i32 = 0;
    const KEYEVENTF_KEYUP: DWORD = 0x0002;
    const LLMHF_INJECTED: DWORD = 0x00000001;

    const COMMON_KEY_VALUES: &[u16] = &[
        0x30,
        0x31,
        0x32,
        0x33,
        0x34,
        0x35,
        0x36,
        0x37,
        0x38,
        0x39, // 0-9
        0x41,
        0x42,
        0x43,
        0x44,
        0x45,
        0x46,
        0x47,
        0x48,
        0x49,
        0x4A,
        0x4B,
        0x4C,
        0x4D,
        0x4E,
        0x4F,
        0x50,
        0x51,
        0x52,
        0x53,
        0x54,
        0x55,
        0x56,
        0x57,
        0x58,
        0x59,
        0x5A, // A-Z
        VK_BACK as u16,
        VK_CAPITAL as u16,
        VK_CONTROL as u16,
        VK_DELETE as u16,
        VK_DOWN as u16,
        VK_END as u16,
        VK_ESCAPE as u16,
        VK_HOME as u16,
        VK_INSERT as u16,
        VK_LEFT as u16,
        VK_MENU as u16,
        VK_NEXT as u16,
        VK_PRIOR as u16,
        VK_RETURN as u16,
        VK_RIGHT as u16,
        VK_SHIFT as u16,
        VK_SPACE as u16,
        VK_TAB as u16,
        VK_UP as u16,
        VK_F1 as u16,
        VK_F2 as u16,
        VK_F3 as u16,
        VK_F4 as u16,
        VK_F5 as u16,
        VK_F6 as u16,
        VK_F7 as u16,
        VK_F8 as u16,
        VK_F9 as u16,
        VK_F10 as u16,
        VK_F11 as u16,
        VK_F12 as u16,
    ];

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    enum MouseButton {
        Left,
        Right,
        Middle,
        X1,
        X2,
    }

    impl MouseButton {
        fn label(self) -> &'static str {
            match self {
                Self::Left => "Left mouse button",
                Self::Right => "Right mouse button",
                Self::Middle => "Middle mouse button",
                Self::X1 => "Mouse button X1",
                Self::X2 => "Mouse button X2",
            }
        }

        fn mouse_data(self) -> DWORD {
            match self {
                Self::X1 => XBUTTON1 as DWORD,
                Self::X2 => XBUTTON2 as DWORD,
                _ => 0,
            }
        }

        fn event_flags(self, down: bool) -> DWORD {
            match (self, down) {
                (Self::Left, true) => MOUSEEVENTF_LEFTDOWN,
                (Self::Left, false) => MOUSEEVENTF_LEFTUP,
                (Self::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                (Self::Right, false) => MOUSEEVENTF_RIGHTUP,
                (Self::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
                (Self::Middle, false) => MOUSEEVENTF_MIDDLEUP,
                (Self::X1, true) | (Self::X2, true) => MOUSEEVENTF_XDOWN,
                (Self::X1, false) | (Self::X2, false) => MOUSEEVENTF_XUP,
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    enum Control {
        Key(u16),
        Mouse(MouseButton),
    }

    impl fmt::Display for Control {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::Key(vk) => write!(f, "key {} (VK 0x{vk:02X})", key_name(*vk)),
                Self::Mouse(button) => write!(f, "mouse: {}", button.label()),
            }
        }
    }

    #[derive(Clone, Copy, Debug)]
    struct Config {
        trigger: Control,
        output: Control,
        press_delay_ms: u64,
        release_delay_ms: u64,
    }

    #[derive(Clone, Copy, Debug)]
    struct SpamConfig {
        trigger: Control,
        output: Control,
        cps: u32,
    }

    #[derive(Clone, Copy)]
    enum RuntimeConfig {
        Hold(Config),
        Spam(SpamConfig),
    }

    #[derive(Debug)]
    struct RuntimeState {
        trigger_down: bool,
        output_down: bool,
        generation: u64,
    }

    struct Runtime {
        config: RuntimeConfig,
        state: Mutex<RuntimeState>,
        stop: AtomicBool,
        finished: AtomicBool,
        hook_thread_id: AtomicU32,
    }

    struct MacroSession {
        runtime: Arc<Runtime>,
        thread: Option<JoinHandle<Result<(), String>>>,
    }

    impl MacroSession {
        fn stop(&mut self) {
            request_stop(&self.runtime);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    impl Drop for MacroSession {
        fn drop(&mut self) {
            self.stop();
        }
    }

    static RUNTIME: OnceLock<Mutex<Vec<Arc<Runtime>>>> = OnceLock::new();

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    enum ControlKind {
        Keyboard,
        Mouse,
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct ControlEditor {
        kind: ControlKind,
        key: u16,
        key_input: String,
        mouse: MouseButton,
    }

    impl ControlEditor {
        fn keyboard(key: u16) -> Self {
            Self {
                kind: ControlKind::Keyboard,
                key,
                key_input: format!("0x{key:02X}"),
                mouse: MouseButton::Left,
            }
        }

        fn control(&self, title: &str) -> Result<Control, String> {
            match self.kind {
                ControlKind::Keyboard => parse_key(&self.key_input)
                    .map(Control::Key)
                    .ok_or_else(|| format!("Could not recognize the key: {title}.")),
                ControlKind::Mouse => Ok(Control::Mouse(self.mouse)),
            }
        }

        fn ui(&mut self, ui: &mut egui::Ui, title: &str, id: &str, disabled: bool) {
            ui.group(|ui| {
                ui.label(egui::RichText::new(title).strong());

                ui.add_enabled_ui(!disabled, |ui| {
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.kind, ControlKind::Keyboard, "Keyboard");
                        ui.radio_value(&mut self.kind, ControlKind::Mouse, "Mouse");
                    });

                    match self.kind {
                        ControlKind::Keyboard => {
                            let previous_key = self.key;
                            egui::ComboBox::from_id_salt(format!("{id}_common_key"))
                                .selected_text(format!(
                                    "{} (VK 0x{:02X})",
                                    key_name(self.key),
                                    self.key
                                ))
                                .show_ui(ui, |ui| {
                                    for &key in COMMON_KEY_VALUES {
                                        ui.selectable_value(
                                            &mut self.key,
                                            key,
                                            format!("{} (VK 0x{key:02X})", key_name(key)),
                                        );
                                    }
                                });
                            if self.key != previous_key {
                                self.key_input = format!("0x{:02X}", self.key);
                            }

                            ui.horizontal(|ui| {
                                ui.label("Key name or VK code:");
                                let response = ui.add(
                                    egui::TextEdit::singleline(&mut self.key_input)
                                        .desired_width(110.0)
                                        .hint_text("F6 or 0x75"),
                                );
                                if response.changed() {
                                    if let Some(key) = parse_key(&self.key_input) {
                                        self.key = key;
                                    }
                                }
                            });
                        }
                        ControlKind::Mouse => {
                            egui::ComboBox::from_id_salt(format!("{id}_mouse"))
                                .selected_text(self.mouse.label())
                                .show_ui(ui, |ui| {
                                    for button in [
                                        MouseButton::Left,
                                        MouseButton::Right,
                                        MouseButton::Middle,
                                        MouseButton::X1,
                                        MouseButton::X2,
                                    ] {
                                        ui.selectable_value(
                                            &mut self.mouse,
                                            button,
                                            button.label(),
                                        );
                                    }
                                });
                        }
                    }
                });
            });
        }
    }

    #[derive(Clone, PartialEq, Serialize, Deserialize)]
    struct SavedSettings {
        trigger: ControlEditor,
        output: ControlEditor,
        press_delay_ms: u64,
        release_delay_ms: u64,
        spam_trigger: ControlEditor,
        spam_output: ControlEditor,
        spam_cps: u32,
    }

    struct MacroApp {
        trigger: ControlEditor,
        output: ControlEditor,
        press_delay_ms: u64,
        release_delay_ms: u64,
        session: Option<MacroSession>,
        spam_trigger: ControlEditor,
        spam_output: ControlEditor,
        spam_cps: u32,
        spam_session: Option<MacroSession>,
        saved_settings: SavedSettings,
        status: String,
        error: String,
    }

    impl Default for MacroApp {
        fn default() -> Self {
            let defaults = SavedSettings {
                trigger: ControlEditor::keyboard(VK_F6 as u16),
                output: ControlEditor::keyboard(VK_SPACE as u16),
                press_delay_ms: 50,
                release_delay_ms: 50,
                spam_trigger: ControlEditor::keyboard(VK_F7 as u16),
                spam_output: ControlEditor::keyboard(VK_SPACE as u16),
                spam_cps: 10,
            };
            let settings = load_settings().unwrap_or_else(|| defaults.clone());
            Self {
                trigger: settings.trigger.clone(),
                output: settings.output.clone(),
                press_delay_ms: settings.press_delay_ms,
                release_delay_ms: settings.release_delay_ms,
                session: None,
                spam_trigger: settings.spam_trigger.clone(),
                spam_output: settings.spam_output.clone(),
                spam_cps: settings.spam_cps,
                spam_session: None,
                saved_settings: settings,
                status: "Ready to start".to_owned(),
                error: String::new(),
            }
        }
    }

    impl MacroApp {
        fn start_macro(&mut self) {
            let trigger = match self.trigger.control("the first button") {
                Ok(value) => value,
                Err(error) => {
                    self.error = error;
                    return;
                }
            };
            let output = match self.output.control("the second button") {
                Ok(value) => value,
                Err(error) => {
                    self.error = error;
                    return;
                }
            };

            self.error.clear();
            match start_runtime(RuntimeConfig::Hold(Config {
                trigger,
                output,
                press_delay_ms: self.press_delay_ms,
                release_delay_ms: self.release_delay_ms,
            })) {
                Ok(session) => {
                    self.session = Some(session);
                    self.status = "Macro started. Press F12 to stop.".to_owned();
                }
                Err(error) => self.error = error,
            }
        }

        fn start_spam(&mut self) {
            let trigger = match self.spam_trigger.control("the spam trigger") {
                Ok(value) => value,
                Err(error) => {
                    self.error = error;
                    return;
                }
            };
            let output = match self.spam_output.control("the spam output") {
                Ok(value) => value,
                Err(error) => {
                    self.error = error;
                    return;
                }
            };

            self.error.clear();
            match start_runtime(RuntimeConfig::Spam(SpamConfig {
                trigger,
                output,
                cps: self.spam_cps.clamp(1, 1000),
            })) {
                Ok(session) => {
                    self.spam_session = Some(session);
                    self.status = "Spam macro started. Press F12 to stop.".to_owned();
                }
                Err(error) => self.error = error,
            }
        }

        fn stop_macro(&mut self) {
            if let Some(mut session) = self.session.take() {
                session.stop();
            }
            self.status = "Macro stopped".to_owned();
            self.error.clear();
        }

        fn stop_spam(&mut self) {
            if let Some(mut session) = self.spam_session.take() {
                session.stop();
            }
            self.status = "Spam macro stopped".to_owned();
            self.error.clear();
        }

        fn current_settings(&self) -> SavedSettings {
            SavedSettings {
                trigger: self.trigger.clone(),
                output: self.output.clone(),
                press_delay_ms: self.press_delay_ms,
                release_delay_ms: self.release_delay_ms,
                spam_trigger: self.spam_trigger.clone(),
                spam_output: self.spam_output.clone(),
                spam_cps: self.spam_cps,
            }
        }

        fn save_if_changed(&mut self) {
            let settings = self.current_settings();
            if settings != self.saved_settings {
                save_settings(&settings);
                self.saved_settings = settings;
            }
        }
    }

    impl Drop for MacroApp {
        fn drop(&mut self) {
            self.save_if_changed();
        }
    }

    fn settings_path() -> Option<std::path::PathBuf> {
        if let Some(app_data) = std::env::var_os("APPDATA") {
            let directory = std::path::PathBuf::from(app_data).join("Moonrock Fortnite Macros");
            let _ = std::fs::create_dir_all(&directory);
            return Some(directory.join("settings.json"));
        }
        std::env::current_exe().ok().and_then(|path| {
            path.parent()
                .map(|parent| parent.join("moonrock_settings.json"))
        })
    }

    fn load_settings() -> Option<SavedSettings> {
        let path = settings_path()?;
        if let Ok(data) = std::fs::read_to_string(&path) {
            if let Ok(settings) = serde_json::from_str(&data) {
                return Some(settings);
            }
        }

        let app_data = std::env::var_os("APPDATA")?;
        let legacy_path = std::path::PathBuf::from(app_data)
            .join("Moonrock RustLng Macro")
            .join("settings.json");
        let data = std::fs::read_to_string(legacy_path).ok()?;
        serde_json::from_str(&data).ok()
    }

    fn save_settings(settings: &SavedSettings) {
        let Some(path) = settings_path() else {
            return;
        };
        if let Ok(data) = serde_json::to_string_pretty(settings) {
            let _ = std::fs::write(path, data);
        }
    }

    impl eframe::App for MacroApp {
        fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
            if self
                .session
                .as_ref()
                .is_some_and(|session| session.runtime.finished.load(Ordering::Acquire))
            {
                self.stop_macro();
            }
            if self
                .spam_session
                .as_ref()
                .is_some_and(|session| session.runtime.finished.load(Ordering::Acquire))
            {
                self.stop_spam();
            }

            let running = self.session.is_some();
            let spam_running = self.spam_session.is_some();

            egui::CentralPanel::default().show(ctx, |ui| {
                ui.heading("Moonrock Fortnite Macros");
                ui.label("Global delayed key or mouse button macro");
                ui.add_space(8.0);

                self.trigger.ui(ui, "Trigger button", "trigger", running);
                ui.add_space(8.0);
                self.output.ui(ui, "Output button", "output", running);
                ui.add_space(8.0);

                ui.group(|ui| {
                    ui.label(egui::RichText::new("Delays").strong());
                    ui.horizontal(|ui| {
                        ui.label("Before pressing:");
                        ui.add_enabled(
                            !running,
                            egui::DragValue::new(&mut self.press_delay_ms)
                                .range(0..=60_000)
                                .suffix(" ms"),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label("Before releasing:");
                        ui.add_enabled(
                            !running,
                            egui::DragValue::new(&mut self.release_delay_ms)
                                .range(0..=60_000)
                                .suffix(" ms"),
                        );
                    });
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!running, egui::Button::new("Start"))
                        .clicked()
                    {
                        self.start_macro();
                    }
                    if ui.add_enabled(running, egui::Button::new("Stop")).clicked() {
                        self.stop_macro();
                    }
                });

                ui.add_space(12.0);
                ui.separator();
                ui.heading("Spam macro");
                ui.label("Presses the selected button a specified number of times per second");
                ui.add_space(6.0);
                self.spam_trigger
                    .ui(ui, "Spam trigger", "spam_trigger", spam_running);
                ui.add_space(6.0);
                self.spam_output
                    .ui(ui, "Spam output", "spam_output", spam_running);
                ui.horizontal(|ui| {
                    ui.label("CPS:");
                    ui.add_enabled(
                        !spam_running,
                        egui::DragValue::new(&mut self.spam_cps)
                            .range(1..=1000)
                            .suffix(" presses/s"),
                    );
                });
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!spam_running, egui::Button::new("Start spam"))
                        .clicked()
                    {
                        self.start_spam();
                    }
                    if ui
                        .add_enabled(spam_running, egui::Button::new("Stop spam"))
                        .clicked()
                    {
                        self.stop_spam();
                    }
                });

                ui.add_space(6.0);
                if running {
                    ui.colored_label(egui::Color32::from_rgb(40, 150, 70), &self.status);
                } else {
                    ui.label(&self.status);
                }
                if !self.error.is_empty() {
                    ui.colored_label(egui::Color32::from_rgb(190, 45, 45), &self.error);
                }

                ui.add_space(8.0);
                ui.small(
                    "F12 stops the active macro. Closing the window safely releases held buttons.",
                );
            });

            ctx.request_repaint_after(Duration::from_millis(100));
            self.save_if_changed();
        }
    }

    pub fn run() -> eframe::Result<()> {
        let icon =
            eframe::icon_data::from_png_bytes(include_bytes!("../assets/moonrock_smoke.png"))
                .expect("failed to load application icon");
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([560.0, 760.0])
                .with_min_inner_size([500.0, 650.0])
                .with_icon(icon)
                .with_resizable(false),
            ..Default::default()
        };

        eframe::run_native(
            "Moonrock Fortnite Macros",
            options,
            Box::new(|_creation_context| Ok(Box::new(MacroApp::default()))),
        )
    }

    fn start_runtime(config: RuntimeConfig) -> Result<MacroSession, String> {
        let runtime = Arc::new(Runtime {
            config,
            state: Mutex::new(RuntimeState {
                trigger_down: false,
                output_down: false,
                generation: 0,
            }),
            stop: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            hook_thread_id: AtomicU32::new(0),
        });

        install_runtime(Arc::clone(&runtime))?;

        let (ready_sender, ready_receiver) = channel();
        let thread_runtime = Arc::clone(&runtime);
        let hook_thread = thread::Builder::new()
            .name("rust-macro-hooks".to_owned())
            .spawn(move || run_hooks(thread_runtime, ready_sender))
            .map_err(|error| {
                clear_runtime(&runtime);
                format!("could not start the hook thread: {error}")
            })?;

        match ready_receiver.recv() {
            Ok(Ok(())) => Ok(MacroSession {
                runtime,
                thread: Some(hook_thread),
            }),
            Ok(Err(error)) => {
                let _ = hook_thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = hook_thread.join();
                clear_runtime(&runtime);
                Err("the hook thread exited before starting".to_owned())
            }
        }
    }

    fn run_hooks(
        runtime: Arc<Runtime>,
        ready_sender: Sender<Result<(), String>>,
    ) -> Result<(), String> {
        runtime
            .hook_thread_id
            .store(unsafe { GetCurrentThreadId() }, Ordering::Release);

        // Создаем очередь сообщений до установки хуков и до возврата в GUI.
        let mut message: winapi::um::winuser::MSG = unsafe { zeroed() };
        unsafe {
            PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
        }

        let keyboard_hook: Option<HHOOK> = if matches!(runtime_trigger(&runtime), Control::Key(_)) {
            let hook =
                unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), null_mut(), 0) };
            if hook.is_null() {
                let error = format!(
                    "could not install the keyboard hook: {}",
                    io::Error::last_os_error()
                );
                clear_runtime(&runtime);
                let _ = ready_sender.send(Err(error.clone()));
                return Err(error);
            }
            Some(hook)
        } else {
            None
        };

        let mouse_hook: Option<HHOOK> = if matches!(runtime_trigger(&runtime), Control::Mouse(_)) {
            let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), null_mut(), 0) };
            if hook.is_null() {
                if let Some(keyboard_hook) = keyboard_hook {
                    unsafe {
                        UnhookWindowsHookEx(keyboard_hook);
                    }
                }
                let error = format!(
                    "could not install the mouse hook: {}",
                    io::Error::last_os_error()
                );
                clear_runtime(&runtime);
                let _ = ready_sender.send(Err(error.clone()));
                return Err(error);
            }
            Some(hook)
        } else {
            None
        };

        let _ = ready_sender.send(Ok(()));
        let result = message_loop(&runtime);
        runtime.stop.store(true, Ordering::Release);
        release_output(&runtime);

        unsafe {
            if let Some(keyboard_hook) = keyboard_hook {
                UnhookWindowsHookEx(keyboard_hook);
            }
            if let Some(mouse_hook) = mouse_hook {
                UnhookWindowsHookEx(mouse_hook);
            }
        }
        runtime.finished.store(true, Ordering::Release);
        clear_runtime(&runtime);
        result
    }

    fn message_loop(runtime: &Arc<Runtime>) -> Result<(), String> {
        let mut message: winapi::um::winuser::MSG = unsafe { zeroed() };
        loop {
            let result = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
            if result == -1 {
                return Err(format!(
                    "message loop error: {}",
                    io::Error::last_os_error()
                ));
            }
            if result == 0 || runtime.stop.load(Ordering::Acquire) {
                break;
            }
        }
        Ok(())
    }

    fn install_runtime(runtime: Arc<Runtime>) -> Result<(), String> {
        let slot = RUNTIME.get_or_init(|| Mutex::new(Vec::new()));
        let mut current = slot
            .lock()
            .map_err(|_| "global runtime state is unavailable".to_owned())?;
        current.push(runtime);
        Ok(())
    }

    fn current_runtimes() -> Vec<Arc<Runtime>> {
        RUNTIME
            .get()
            .and_then(|slot| slot.lock().ok().map(|current| current.clone()))
            .unwrap_or_default()
    }

    fn clear_runtime(runtime: &Arc<Runtime>) {
        if let Some(slot) = RUNTIME.get() {
            if let Ok(mut current) = slot.lock() {
                current.retain(|item| !Arc::ptr_eq(item, runtime));
            }
        }
    }

    fn runtime_trigger(runtime: &Runtime) -> Control {
        match runtime.config {
            RuntimeConfig::Hold(config) => config.trigger,
            RuntimeConfig::Spam(config) => config.trigger,
        }
    }

    fn runtime_output(runtime: &Runtime) -> Control {
        match runtime.config {
            RuntimeConfig::Hold(config) => config.output,
            RuntimeConfig::Spam(config) => config.output,
        }
    }

    fn request_stop(runtime: &Runtime) {
        runtime.stop.store(true, Ordering::Release);
        let thread_id = runtime.hook_thread_id.load(Ordering::Acquire);
        if thread_id != 0 {
            unsafe {
                PostThreadMessageW(thread_id, WM_QUIT, 0, 0);
            }
        }
    }

    unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION {
            let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            let message = wparam as UINT;
            let is_down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
            let is_up = message == WM_KEYUP || message == WM_SYSKEYUP;

            if (is_down || is_up) && info.flags & LLKHF_INJECTED == 0 {
                let runtimes = current_runtimes();
                let mut stop_all = false;
                for runtime in runtimes {
                    let key = info.vkCode as u16;
                    let trigger_matches = match runtime_trigger(&runtime) {
                        Control::Key(trigger) => key_matches(trigger, key),
                        Control::Mouse(_) => false,
                    };

                    if is_down && key == VK_F12 as u16 && !trigger_matches {
                        request_stop(&runtime);
                        stop_all = true;
                        continue;
                    }

                    if trigger_matches {
                        handle_trigger(runtime, is_down);
                    }
                }
                if stop_all {
                    return 1;
                }
            }
        }

        unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
    }

    unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION {
            let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            if info.flags & LLMHF_INJECTED == 0 {
                if let Some((button, is_down)) = mouse_event(wparam as UINT, info.mouseData) {
                    for runtime in current_runtimes() {
                        if runtime_trigger(&runtime) == Control::Mouse(button) {
                            handle_trigger(runtime, is_down);
                        }
                    }
                }
            }
        }

        unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
    }

    fn mouse_event(message: UINT, mouse_data: DWORD) -> Option<(MouseButton, bool)> {
        match message {
            WM_LBUTTONDOWN => Some((MouseButton::Left, true)),
            WM_LBUTTONUP => Some((MouseButton::Left, false)),
            WM_RBUTTONDOWN => Some((MouseButton::Right, true)),
            WM_RBUTTONUP => Some((MouseButton::Right, false)),
            WM_MBUTTONDOWN => Some((MouseButton::Middle, true)),
            WM_MBUTTONUP => Some((MouseButton::Middle, false)),
            WM_XBUTTONDOWN => match (mouse_data >> 16) as u16 {
                XBUTTON1 => Some((MouseButton::X1, true)),
                XBUTTON2 => Some((MouseButton::X2, true)),
                _ => None,
            },
            WM_XBUTTONUP => match (mouse_data >> 16) as u16 {
                XBUTTON1 => Some((MouseButton::X1, false)),
                XBUTTON2 => Some((MouseButton::X2, false)),
                _ => None,
            },
            _ => None,
        }
    }

    fn key_matches(configured: u16, actual: u16) -> bool {
        match configured as i32 {
            VK_CONTROL => matches!(actual as i32, VK_CONTROL | VK_LCONTROL | VK_RCONTROL),
            VK_SHIFT => matches!(actual as i32, VK_SHIFT | VK_LSHIFT | VK_RSHIFT),
            VK_MENU => matches!(actual as i32, VK_MENU | VK_LMENU | VK_RMENU),
            _ => configured == actual,
        }
    }

    fn handle_trigger(runtime: Arc<Runtime>, is_down: bool) {
        if runtime.stop.load(Ordering::Acquire) {
            return;
        }

        let (generation, delay) = {
            let mut state = runtime.state.lock().expect("state mutex poisoned");
            if is_down {
                if state.trigger_down {
                    return;
                }
                state.trigger_down = true;
                state.generation = state.generation.wrapping_add(1);
                let delay = match runtime.config {
                    RuntimeConfig::Hold(config) => config.press_delay_ms,
                    RuntimeConfig::Spam(_) => 0,
                };
                (state.generation, delay)
            } else {
                if !state.trigger_down {
                    return;
                }
                state.trigger_down = false;
                let delay = match runtime.config {
                    RuntimeConfig::Hold(config) => config.release_delay_ms,
                    RuntimeConfig::Spam(_) => 0,
                };
                (state.generation, delay)
            }
        };

        if matches!(runtime.config, RuntimeConfig::Spam(_)) {
            if is_down {
                thread::spawn(move || spam_loop(runtime, generation));
            }
        } else if is_down {
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(delay));
                let mut state = runtime.state.lock().expect("state mutex poisoned");
                if runtime.stop.load(Ordering::Acquire)
                    || !state.trigger_down
                    || state.generation != generation
                    || state.output_down
                {
                    return;
                }
                send_control(runtime_output(&runtime), true);
                state.output_down = true;
            });
        } else {
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(delay));
                let mut state = runtime.state.lock().expect("state mutex poisoned");
                if runtime.stop.load(Ordering::Acquire)
                    || state.trigger_down
                    || state.generation != generation
                    || !state.output_down
                {
                    return;
                }
                send_control(runtime_output(&runtime), false);
                state.output_down = false;
            });
        }
    }

    fn release_output(runtime: &Arc<Runtime>) {
        let mut state = runtime.state.lock().expect("state mutex poisoned");
        if state.output_down {
            send_control(runtime_output(runtime), false);
            state.output_down = false;
        }
        state.trigger_down = false;
    }

    fn spam_loop(runtime: Arc<Runtime>, generation: u64) {
        let (output, cps) = match runtime.config {
            RuntimeConfig::Spam(config) => (config.output, config.cps.max(1)),
            RuntimeConfig::Hold(_) => return,
        };
        let interval = Duration::from_micros(1_000_000 / u64::from(cps));
        loop {
            {
                let state = runtime.state.lock().expect("state mutex poisoned");
                if runtime.stop.load(Ordering::Acquire)
                    || !state.trigger_down
                    || state.generation != generation
                {
                    return;
                }
            }
            send_control(output, true);
            send_control(output, false);
            thread::sleep(interval);
        }
    }

    fn send_control(control: Control, down: bool) {
        let mut input: INPUT = unsafe { zeroed() };
        match control {
            Control::Key(vk) => {
                input.type_ = INPUT_KEYBOARD;
                unsafe {
                    *input.u.ki_mut() = KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: if down { 0 } else { KEYEVENTF_KEYUP },
                        time: 0,
                        dwExtraInfo: 0,
                    };
                }
            }
            Control::Mouse(button) => {
                input.type_ = INPUT_MOUSE;
                unsafe {
                    *input.u.mi_mut() = MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: button.mouse_data(),
                        dwFlags: button.event_flags(down),
                        time: 0,
                        dwExtraInfo: 0,
                    };
                }
            }
        }

        let sent = unsafe { SendInput(1, &mut input, size_of::<INPUT>() as i32) };
        if sent != 1 {
            eprintln!(
                "Windows rejected the input event: {}",
                io::Error::last_os_error()
            );
        }
    }

    fn parse_key(input: &str) -> Option<u16> {
        let normalized = input.trim().to_ascii_uppercase();
        if normalized.is_empty() {
            return None;
        }

        if let Some(value) = normalized.strip_prefix("0X") {
            return u16::from_str_radix(value, 16)
                .ok()
                .filter(|value| *value <= 0xFF);
        }

        if let Ok(value) = normalized.parse::<u16>() {
            return (value <= 0xFF).then_some(value);
        }

        if normalized.len() == 1 {
            let byte = normalized.as_bytes()[0];
            if byte.is_ascii_alphanumeric() {
                return Some(byte as u16);
            }
        }

        match normalized.as_str() {
            "BACKSPACE" | "BACK" => Some(VK_BACK as u16),
            "CAPSLOCK" | "CAPS" => Some(VK_CAPITAL as u16),
            "CTRL" | "CONTROL" => Some(VK_CONTROL as u16),
            "DELETE" | "DEL" => Some(VK_DELETE as u16),
            "DOWN" | "ARROWDOWN" => Some(VK_DOWN as u16),
            "END" => Some(VK_END as u16),
            "ESC" | "ESCAPE" => Some(VK_ESCAPE as u16),
            "HOME" => Some(VK_HOME as u16),
            "INSERT" | "INS" => Some(VK_INSERT as u16),
            "LEFT" | "ARROWLEFT" => Some(VK_LEFT as u16),
            "ALT" => Some(VK_MENU as u16),
            "PAGEDOWN" | "PGDN" => Some(VK_NEXT as u16),
            "PAGEUP" | "PGUP" => Some(VK_PRIOR as u16),
            "ENTER" | "RETURN" => Some(VK_RETURN as u16),
            "RIGHT" | "ARROWRIGHT" => Some(VK_RIGHT as u16),
            "SHIFT" => Some(VK_SHIFT as u16),
            "SPACE" | "SPACEBAR" => Some(VK_SPACE as u16),
            "TAB" => Some(VK_TAB as u16),
            "UP" | "ARROWUP" => Some(VK_UP as u16),
            value if value.starts_with('F') => {
                let number = value[1..].parse::<u16>().ok()?;
                match number {
                    1 => Some(VK_F1 as u16),
                    2 => Some(VK_F2 as u16),
                    3 => Some(VK_F3 as u16),
                    4 => Some(VK_F4 as u16),
                    5 => Some(VK_F5 as u16),
                    6 => Some(VK_F6 as u16),
                    7 => Some(VK_F7 as u16),
                    8 => Some(VK_F8 as u16),
                    9 => Some(VK_F9 as u16),
                    10 => Some(VK_F10 as u16),
                    11 => Some(VK_F11 as u16),
                    12 => Some(VK_F12 as u16),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn key_name(vk: u16) -> String {
        match vk as i32 {
            VK_BACK => "Backspace".to_owned(),
            VK_CAPITAL => "CapsLock".to_owned(),
            VK_CONTROL => "Ctrl".to_owned(),
            VK_DELETE => "Delete".to_owned(),
            VK_DOWN => "Down".to_owned(),
            VK_END => "End".to_owned(),
            VK_ESCAPE => "Escape".to_owned(),
            VK_HOME => "Home".to_owned(),
            VK_INSERT => "Insert".to_owned(),
            VK_LEFT => "Left".to_owned(),
            VK_MENU => "Alt".to_owned(),
            VK_NEXT => "PageDown".to_owned(),
            VK_PRIOR => "PageUp".to_owned(),
            VK_RETURN => "Enter".to_owned(),
            VK_RIGHT => "Right".to_owned(),
            VK_SHIFT => "Shift".to_owned(),
            VK_SPACE => "Space".to_owned(),
            VK_TAB => "Tab".to_owned(),
            VK_UP => "Up".to_owned(),
            VK_F1..=VK_F12 => format!("F{}", vk as i32 - VK_F1 + 1),
            value if (b'A' as i32..=b'Z' as i32).contains(&value) => {
                (value as u8 as char).to_string()
            }
            value if (b'0' as i32..=b'9' as i32).contains(&value) => {
                (value as u8 as char).to_string()
            }
            _ => "Unknown".to_owned(),
        }
    }
}

#[cfg(windows)]
fn main() {
    if let Err(error) = app::run() {
        eprintln!("GUI error: {error}");
    }
}

