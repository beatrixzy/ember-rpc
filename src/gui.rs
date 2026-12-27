use crate::app::RpcCore;
use crate::config::{save_config, AppConfig};
use crate::players::{jellyfin_sign_in, jellyfin_verify_api_key, normalize_jellyfin_url};
use eframe::egui;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon as TrayIconImage, TrayIcon, TrayIconBuilder};

const DISCORD_DEV_PORTAL_URL: &str = "https://discord.com/developers/applications";

const BG: egui::Color32 = egui::Color32::from_rgb(17, 18, 20);
const PANEL: egui::Color32 = egui::Color32::from_rgb(30, 31, 34);
const PANEL_2: egui::Color32 = egui::Color32::from_rgb(43, 45, 49);
const BORDER: egui::Color32 = egui::Color32::from_rgb(49, 51, 56);
const TEXT: egui::Color32 = egui::Color32::from_rgb(242, 243, 245);
const MUTED: egui::Color32 = egui::Color32::from_rgb(148, 155, 164);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(88, 101, 242);
const GREEN: egui::Color32 = egui::Color32::from_rgb(35, 165, 90);
const AMBER: egui::Color32 = egui::Color32::from_rgb(240, 178, 50);

// Native OS window show/hide controller.
// Needed because eframe 0.29 overrides `with_visible(false)` after frame 1 (egui#3654)
// and stops polling `ViewportCommand::Visible(true)` while a window is hidden (egui#5229).
#[derive(Clone, Copy)]
struct WindowController {
    #[cfg(windows)]
    hwnd: isize,
}

impl WindowController {
    fn from_creation_context(_cc: &eframe::CreationContext<'_>) -> Self {
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let hwnd = _cc
                .window_handle()
                .ok()
                .and_then(|wh| match wh.as_raw() {
                    RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
                    _ => None,
                })
                .unwrap_or(0);
            Self { hwnd }
        }
        #[cfg(not(windows))]
        {
            Self {}
        }
    }

    fn hide(&self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        {
            let _ = ctx;
            macos_window::hide();
        }
        #[cfg(windows)]
        {
            if self.hwnd != 0 {
                unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                        self.hwnd as windows_sys::Win32::Foundation::HWND,
                        windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE,
                    );
                }
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            ctx.request_repaint();
        }
    }

    fn show(&self, ctx: &egui::Context) {
        #[cfg(target_os = "macos")]
        {
            macos_window::show();
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
        #[cfg(windows)]
        {
            if self.hwnd != 0 {
                unsafe {
                    let hwnd = self.hwnd as windows_sys::Win32::Foundation::HWND;
                    windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                        hwnd,
                        windows_sys::Win32::UI::WindowsAndMessaging::SW_RESTORE,
                    );
                    windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(
                        hwnd,
                        windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOW,
                    );
                    windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
                }
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }
    }
}

#[cfg(target_os = "macos")]
mod macos_window {
    use std::ffi::{c_char, c_void};

    extern "C" {
        static _dispatch_main_q: c_void;
        fn dispatch_async_f(
            queue: *const c_void,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    extern "C" fn do_hide(_ctx: *mut c_void) {
        unsafe {
            let cls = objc_getClass(c"NSApplication".as_ptr());
            let shared_sel = sel_registerName(c"sharedApplication".as_ptr());
            let msg0: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let app = msg0(cls, shared_sel);
            if !app.is_null() {
                let hide_sel = sel_registerName(c"hide:".as_ptr());
                let msg1: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                    std::mem::transmute(objc_msgSend as *const ());
                msg1(app, hide_sel, std::ptr::null_mut());

                // NSApplicationActivationPolicyAccessory (1) removes Ember from the Dock
                // while keeping its menu bar icon active.
                let policy_sel = sel_registerName(c"setActivationPolicy:".as_ptr());
                let msg_policy: extern "C" fn(*mut c_void, *mut c_void, isize) -> i8 =
                    std::mem::transmute(objc_msgSend as *const ());
                let _ = msg_policy(app, policy_sel, 1);
            }
        }
    }

    extern "C" fn do_show(_ctx: *mut c_void) {
        unsafe {
            let cls = objc_getClass(c"NSApplication".as_ptr());
            let shared_sel = sel_registerName(c"sharedApplication".as_ptr());
            let msg0: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let app = msg0(cls, shared_sel);
            if !app.is_null() {
                // NSApplicationActivationPolicyRegular (0) restores the Dock icon.
                let policy_sel = sel_registerName(c"setActivationPolicy:".as_ptr());
                let msg_policy: extern "C" fn(*mut c_void, *mut c_void, isize) -> i8 =
                    std::mem::transmute(objc_msgSend as *const ());
                let _ = msg_policy(app, policy_sel, 0);

                let unhide_sel = sel_registerName(c"unhide:".as_ptr());
                let msg1: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                    std::mem::transmute(objc_msgSend as *const ());
                msg1(app, unhide_sel, std::ptr::null_mut());

                let act_sel = sel_registerName(c"activateIgnoringOtherApps:".as_ptr());
                let msg_bool: extern "C" fn(*mut c_void, *mut c_void, i8) =
                    std::mem::transmute(objc_msgSend as *const ());
                msg_bool(app, act_sel, 1);
            }
        }
    }

    pub fn hide() {
        unsafe {
            dispatch_async_f(
                std::ptr::addr_of!(_dispatch_main_q),
                std::ptr::null_mut(),
                do_hide,
            );
        }
    }

    pub fn show() {
        unsafe {
            dispatch_async_f(
                std::ptr::addr_of!(_dispatch_main_q),
                std::ptr::null_mut(),
                do_show,
            );
        }
    }
}

struct DecodedArt {
    url: String,
    size: [usize; 2],
    rgba: Vec<u8>,
}

type JellyfinAuthResult = Result<(String, String, String), String>;

pub struct PhoenixGuiApp {
    shared: Arc<Mutex<RpcCore>>,
    running: Arc<AtomicBool>,
    allow_close: Arc<AtomicBool>,
    window_ctrl: WindowController,
    pending_initial_hide: u8,
    _tray: Option<TrayIcon>,
    draft: AppConfig,
    setup_mode: bool,
    setup_error: Option<String>,
    save_banner: Option<String>,
    show_advanced: bool,
    show_jellyfin_modal: bool,
    jf_use_api_key: bool,
    jf_url: String,
    jf_username: String,
    jf_password: String,
    jf_api_key: String,
    jf_busy: bool,
    jf_error: Option<String>,
    jf_result: Arc<Mutex<Option<JellyfinAuthResult>>>,
    loaded_art_url: Option<String>,
    pending_art: Arc<Mutex<Option<DecodedArt>>>,
    art_texture: Option<egui::TextureHandle>,
}

fn load_tray_icon_image() -> Option<TrayIconImage> {
    let bytes = include_bytes!("../assets/icon_256.png");
    let img = image::load_from_memory(bytes)
        .ok()?
        .resize_exact(64, 64, image::imageops::FilterType::Lanczos3)
        .into_rgba8();
    let (width, height) = img.dimensions();
    TrayIconImage::from_rgba(img.into_raw(), width, height).ok()
}

fn init_system_tray(
    ctx: egui::Context,
    window_ctrl: WindowController,
    shared: Arc<Mutex<RpcCore>>,
    running: Arc<AtomicBool>,
    allow_close: Arc<AtomicBool>,
) -> Option<TrayIcon> {
    let show_item = MenuItem::new("Open Ember", true, None);
    let hide_item = MenuItem::new("Hide to Tray", true, None);
    let resync_item = MenuItem::new("Re-sync Discord", true, None);
    let sep = PredefinedMenuItem::separator();
    let quit_item = MenuItem::new("Quit Ember", true, None);

    let show_id = show_item.id().clone();
    let hide_id = hide_item.id().clone();
    let resync_id = resync_item.id().clone();
    let quit_id = quit_item.id().clone();

    let menu = Menu::with_items(&[&show_item, &hide_item, &resync_item, &sep, &quit_item]).ok()?;

    let mut builder = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Ember — Discord Phoenix RPC");
    if let Some(icon) = load_tray_icon_image() {
        builder = builder.with_icon(icon);
    }
    let tray = builder.build().ok()?;

    thread::spawn(move || {
        let menu_rx = MenuEvent::receiver();
        while running.load(Ordering::SeqCst) {
            if let Ok(event) = menu_rx.recv_timeout(Duration::from_millis(200)) {
                if event.id == show_id {
                    window_ctrl.show(&ctx);
                } else if event.id == hide_id {
                    window_ctrl.hide(&ctx);
                } else if event.id == resync_id {
                    shared.lock().unwrap().force_reconnect();
                    ctx.request_repaint();
                } else if event.id == quit_id {
                    allow_close.store(true, Ordering::SeqCst);
                    running.store(false, Ordering::SeqCst);
                    {
                        let mut core = shared.lock().unwrap();
                        core.ipc.clear_activity();
                        core.ipc.close();
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    ctx.request_repaint();
                    thread::sleep(Duration::from_millis(300));
                    std::process::exit(0);
                }
            }
        }
    });

    Some(tray)
}

impl PhoenixGuiApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        shared: Arc<Mutex<RpcCore>>,
        running: Arc<AtomicBool>,
        start_minimized: bool,
    ) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG;
        visuals.window_fill = BG;
        visuals.widgets.noninteractive.bg_fill = PANEL;
        visuals.widgets.inactive.bg_fill = PANEL_2;
        visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(56, 58, 64);
        visuals.selection.bg_fill = ACCENT;
        cc.egui_ctx.set_visuals(visuals);

        let draft = {
            let core = shared.lock().unwrap();
            core.config.clone()
        };
        let setup_mode = !draft.discord.has_valid_client_id();
        let allow_close = Arc::new(AtomicBool::new(false));
        let window_ctrl = WindowController::from_creation_context(cc);
        let tray = init_system_tray(
            cc.egui_ctx.clone(),
            window_ctrl,
            Arc::clone(&shared),
            Arc::clone(&running),
            Arc::clone(&allow_close),
        );

        // Wait 2 frames before hiding so eframe finishes its forced initial `set_visible(true)`.
        let pending_initial_hide = if start_minimized && tray.is_some() { 2 } else { 0 };

        let jf_url = draft.players.jellyfin.server_url.clone();
        let jf_username = draft.players.jellyfin.username.clone();
        let jf_api_key = draft.players.jellyfin.api_key.clone();

        Self {
            shared,
            running,
            allow_close,
            window_ctrl,
            pending_initial_hide,
            _tray: tray,
            draft,
            setup_mode,
            setup_error: None,
            save_banner: None,
            show_advanced: false,
            show_jellyfin_modal: false,
            jf_use_api_key: false,
            jf_url,
            jf_username,
            jf_password: String::new(),
            jf_api_key,
            jf_busy: false,
            jf_error: None,
            jf_result: Arc::new(Mutex::new(None)),
            loaded_art_url: None,
            pending_art: Arc::new(Mutex::new(None)),
            art_texture: None,
        }
    }

    fn open_jellyfin_modal(&mut self) {
        self.jf_url = self.draft.players.jellyfin.server_url.clone();
        self.jf_username = self.draft.players.jellyfin.username.clone();
        self.jf_api_key = self.draft.players.jellyfin.api_key.clone();
        self.jf_password.clear();
        self.jf_error = None;
        self.jf_busy = false;
        self.show_jellyfin_modal = true;
    }

    fn start_jellyfin_connect(&mut self, ctx: &egui::Context) {
        if self.jf_busy {
            return;
        }
        self.jf_error = None;
        self.jf_busy = true;

        let url = normalize_jellyfin_url(&self.jf_url);
        let use_api_key = self.jf_use_api_key;
        let username = self.jf_username.trim().to_string();
        let password = self.jf_password.clone();
        let api_key = self.jf_api_key.trim().to_string();
        let slot = Arc::clone(&self.jf_result);
        let ctx_clone = ctx.clone();

        thread::spawn(move || {
            let outcome = if use_api_key {
                jellyfin_verify_api_key(&url, &api_key).map(|_| (url, api_key, username))
            } else {
                jellyfin_sign_in(&url, &username, &password)
                    .map(|(token, resolved_user)| (url, token, resolved_user))
            };
            *slot.lock().unwrap() = Some(outcome);
            ctx_clone.request_repaint();
        });
    }

    fn render_jellyfin_modal(&mut self, ctx: &egui::Context) {
        // Consume background auth result if finished
        let jf_res = self.jf_result.lock().unwrap().take();
        if let Some(res) = jf_res {
            self.jf_busy = false;
            match res {
                Ok((url, token, user)) => {
                    self.draft.players.jellyfin.server_url = url;
                    self.draft.players.jellyfin.api_key = token;
                    self.draft.players.jellyfin.username = user.clone();
                    self.draft.players.jellyfin.enabled = true;
                    self.jf_password.clear();
                    self.jf_error = None;
                    self.show_jellyfin_modal = false;
                    self.apply_draft();
                    self.save_banner = Some(if user.is_empty() {
                        "Jellyfin connected!".to_string()
                    } else {
                        format!("Jellyfin connected as {user}!")
                    });
                }
                Err(err) => {
                    self.jf_error = Some(err);
                }
            }
        }

        if !self.show_jellyfin_modal {
            return;
        }

        egui::Window::new("Connect to Jellyfin")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .fixed_size(egui::vec2(420.0, 260.0))
            .show(ctx, |ui| {
                // Mode tabs: Sign In vs API Key
                ui.horizontal(|ui| {
                    let sign_in_btn = egui::Button::new(
                        egui::RichText::new("Sign In")
                            .strong()
                            .color(if !self.jf_use_api_key { TEXT } else { MUTED }),
                    )
                    .fill(if !self.jf_use_api_key { ACCENT } else { PANEL_2 });
                    if ui.add(sign_in_btn).clicked() && !self.jf_busy {
                        self.jf_use_api_key = false;
                        self.jf_error = None;
                    }

                    let api_key_btn = egui::Button::new(
                        egui::RichText::new("API Key")
                            .strong()
                            .color(if self.jf_use_api_key { TEXT } else { MUTED }),
                    )
                    .fill(if self.jf_use_api_key { ACCENT } else { PANEL_2 });
                    if ui.add(api_key_btn).clicked() && !self.jf_busy {
                        self.jf_use_api_key = true;
                        self.jf_error = None;
                    }
                });

                ui.add_space(10.0);

                ui.label(egui::RichText::new("Server URL").size(12.0).color(MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut self.jf_url)
                        .hint_text("http://192.168.1.100:8096 or https://jellyfin.example.com")
                        .desired_width(f32::INFINITY),
                );

                ui.add_space(8.0);

                if !self.jf_use_api_key {
                    ui.label(egui::RichText::new("Username").size(12.0).color(MUTED));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.jf_username)
                            .hint_text("Your Jellyfin username")
                            .desired_width(f32::INFINITY),
                    );
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new("Password").size(12.0).color(MUTED));
                    let pw_resp = ui.add(
                        egui::TextEdit::singleline(&mut self.jf_password)
                            .password(true)
                            .hint_text("Password (never saved on disk)")
                            .desired_width(f32::INFINITY),
                    );
                    if pw_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !self.jf_busy
                    {
                        self.start_jellyfin_connect(ctx);
                    }
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(
                            "Ember exchanges your login for a Jellyfin access token — your password is never saved.",
                        )
                        .size(11.0)
                        .color(MUTED),
                    );
                } else {
                    ui.label(egui::RichText::new("API Key").size(12.0).color(MUTED));
                    let key_resp = ui.add(
                        egui::TextEdit::singleline(&mut self.jf_api_key)
                            .hint_text("Paste your Jellyfin API key")
                            .desired_width(f32::INFINITY),
                    );
                    if key_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !self.jf_busy
                    {
                        self.start_jellyfin_connect(ctx);
                    }
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("Username filter (optional)")
                            .size(12.0)
                            .color(MUTED),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut self.jf_username)
                            .hint_text("Leave blank to track any active audio session")
                            .desired_width(f32::INFINITY),
                    );
                }

                if let Some(ref err) = self.jf_error {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new(err).size(12.0).color(AMBER));
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let action_label = if self.jf_busy {
                        "Connecting…"
                    } else if self.jf_use_api_key {
                        "Connect & Verify"
                    } else {
                        "Sign In & Connect"
                    };
                    let connect_btn = ui.add_enabled(
                        !self.jf_busy,
                        egui::Button::new(egui::RichText::new(action_label).strong().color(TEXT))
                            .fill(ACCENT),
                    );
                    if connect_btn.clicked() {
                        self.start_jellyfin_connect(ctx);
                    }

                    if self.jf_use_api_key {
                        let base = normalize_jellyfin_url(&self.jf_url);
                        if ui
                            .add_enabled(!base.is_empty(), egui::Button::new("Open API Keys Page"))
                            .clicked()
                        {
                            let _ = open::that(format!("{base}/web/#/dashboard/keys"));
                        }
                    }

                    if ui.button("Cancel").clicked() {
                        self.show_jellyfin_modal = false;
                        self.jf_password.clear();
                        self.jf_busy = false;
                        if self.draft.players.jellyfin.api_key.trim().is_empty() {
                            self.draft.players.jellyfin.enabled = false;
                        }
                    }
                });
            });
    }

    fn apply_draft(&mut self) {
        let mut core = self.shared.lock().unwrap();
        core.config = self.draft.clone();
        if let Some(ref path) = core.config_path {
            let _ = save_config(path, &core.config);
        }
        core.ipc.close();
        core.ipc = crate::discord_ipc::DiscordIPCClient::new(
            core.config.discord.client_id.clone(),
            core.config.discord.pipe_index,
        );
        core.presence_active = false;
        core.force_resync = true;
        core.log("[Settings] Saved and applied.");
        self.save_banner = Some("Saved!".to_string());
    }

    fn quit_app(&mut self, ctx: &egui::Context) {
        self.allow_close.store(true, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
        {
            let mut core = self.shared.lock().unwrap();
            core.ipc.clear_activity();
            core.ipc.close();
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn maybe_fetch_artwork_texture(&mut self, ctx: &egui::Context, url: Option<&str>) {
        if let Some(decoded) = self.pending_art.lock().unwrap().take() {
            let img = egui::ColorImage::from_rgba_unmultiplied(decoded.size, &decoded.rgba);
            self.art_texture = Some(ctx.load_texture(
                "album_art",
                img,
                egui::TextureOptions::LINEAR,
            ));
            self.loaded_art_url = Some(decoded.url);
        }

        let Some(target_url) = url else {
            self.art_texture = None;
            self.loaded_art_url = None;
            return;
        };

        if self.loaded_art_url.as_deref() == Some(target_url) {
            return;
        }
        self.loaded_art_url = Some(target_url.to_string());

        let url_owned = target_url.to_string();
        let slot = Arc::clone(&self.pending_art);
        let ctx_clone = ctx.clone();
        thread::spawn(move || {
            if let Ok(resp) = ureq::get(&url_owned)
                .set("User-Agent", "ember-rpc/1.0")
                .timeout(Duration::from_secs(4))
                .call()
            {
                let mut bytes = Vec::new();
                if resp.into_reader().take(4 * 1024 * 1024).read_to_end(&mut bytes).is_ok() {
                    if let Ok(dyn_img) = image::load_from_memory(&bytes) {
                        let thumb = dyn_img.thumbnail(192, 192).to_rgba8();
                        let size = [thumb.width() as usize, thumb.height() as usize];
                        *slot.lock().unwrap() = Some(DecodedArt {
                            url: url_owned,
                            size,
                            rgba: thumb.into_raw(),
                        });
                        ctx_clone.request_repaint();
                    }
                }
            }
        });
    }

    fn render_setup_screen(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        egui::Frame::none()
            .fill(PANEL)
            .rounding(12.0)
            .inner_margin(20.0)
            .stroke(egui::Stroke::new(1.0_f32, BORDER))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new("Welcome to Ember")
                        .size(20.0)
                        .strong()
                        .color(TEXT),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(
                        "To show your local music on Discord Phoenix, paste a free Discord Application ID below. \
                         No Last.fm Pro account or API keys are needed.",
                    )
                    .size(13.0)
                    .color(MUTED),
                );

                ui.add_space(14.0);
                ui.label(
                    egui::RichText::new("Discord Application ID")
                        .size(13.0)
                        .strong()
                        .color(TEXT),
                );
                ui.add_space(4.0);
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.draft.discord.client_id)
                        .hint_text("e.g. 1234567890123456789")
                        .desired_width(f32::INFINITY),
                );

                if let Some(ref err) = self.setup_error {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(err).size(12.0).color(AMBER));
                }

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let save_clicked = ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("Save & Start").strong().color(TEXT),
                            )
                            .fill(ACCENT)
                            .min_size(egui::vec2(120.0, 34.0)),
                        )
                        .clicked();

                    let enter_pressed =
                        resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

                    if save_clicked || enter_pressed {
                        self.draft.discord.client_id = self.draft.discord.client_id.trim().to_string();
                        if self.draft.discord.has_valid_client_id() {
                            self.setup_error = None;
                            self.setup_mode = false;
                            self.apply_draft();
                        } else {
                            self.setup_error = Some(
                                "Please enter a numeric Discord Application ID (copy it from General Information)."
                                    .to_string(),
                            );
                        }
                    }

                    if ui
                        .add(
                            egui::Button::new("Don't have one? Open Discord Developer Portal")
                                .fill(PANEL_2)
                                .min_size(egui::vec2(260.0, 34.0)),
                        )
                        .clicked()
                    {
                        let _ = open::that(DISCORD_DEV_PORTAL_URL);
                    }
                });

                ui.add_space(16.0);
                egui::Frame::none()
                    .fill(PANEL_2)
                    .rounding(8.0)
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new("Quick 20-second setup:").strong().color(TEXT));
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("1. Click 'Open Discord Developer Portal' above and click 'New Application'.").size(12.0).color(MUTED));
                        ui.label(egui::RichText::new("2. Name it what you want Discord to show (e.g. 'Music' or 'Apple Music').").size(12.0).color(MUTED));
                        ui.label(egui::RichText::new("3. Copy the numeric Application ID from General Information and paste it here.").size(12.0).color(MUTED));
                    });
            });
    }

    fn render_main_dashboard(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        let (connected, user, track, logs) = {
            let mut core = self.shared.lock().unwrap();
            let c = core.ipc.is_connected();
            (
                c,
                core.ipc.connected_user.clone(),
                core.current_track.clone(),
                core.logs.iter().cloned().collect::<Vec<_>>(),
            )
        };

        self.maybe_fetch_artwork_texture(ctx, track.as_ref().and_then(|t| t.artwork_url.as_deref()));

        // Header bar
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Ember")
                    .size(18.0)
                    .strong()
                    .color(TEXT),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Quit").clicked() {
                    self.quit_app(ctx);
                }
                if self._tray.is_some() && ui.button("Hide").clicked() {
                    self.window_ctrl.hide(ctx);
                }
                if ui.button("Re-sync").clicked() {
                    self.shared.lock().unwrap().force_reconnect();
                }
                let (dot_color, status_text) = if connected {
                    let label = match user {
                        Some(u) => format!("Phoenix Connected ({u})"),
                        None => "Phoenix Connected".to_string(),
                    };
                    (GREEN, label)
                } else {
                    (AMBER, "Waiting for Discord Phoenix…".to_string())
                };
                egui::Frame::none()
                    .fill(PANEL_2)
                    .rounding(99.0)
                    .inner_margin(egui::Margin::symmetric(10.0, 4.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                            ui.painter().circle_filled(rect.center(), 4.0, dot_color);
                            ui.label(egui::RichText::new(status_text).size(12.0).color(TEXT));
                        });
                    });
            });
        });

        ui.add_space(10.0);

        // Now Playing card
        egui::Frame::none()
            .fill(PANEL)
            .rounding(12.0)
            .inner_margin(14.0)
            .stroke(egui::Stroke::new(1.0_f32, BORDER))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(ref tex) = self.art_texture {
                        ui.add(
                            egui::Image::new(tex)
                                .fit_to_exact_size(egui::vec2(88.0, 88.0))
                                .rounding(8.0),
                        );
                    } else {
                        egui::Frame::none()
                            .fill(PANEL_2)
                            .rounding(8.0)
                            .show(ui, |ui| {
                                ui.allocate_ui_with_layout(
                                    egui::vec2(88.0, 88.0),
                                    egui::Layout::centered_and_justified(egui::Direction::TopDown),
                                    |ui| {
                                        ui.label(egui::RichText::new("♪").size(30.0).color(MUTED));
                                    },
                                );
                            });
                    }

                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        if let Some(ref t) = track {
                            ui.label(egui::RichText::new(&t.title).size(16.0).strong().color(TEXT));
                            ui.label(egui::RichText::new(&t.artist).size(13.5).color(MUTED));
                            let sub = if t.album.is_empty() {
                                format!("via {}", t.source)
                            } else {
                                format!("{} • via {}", t.album, t.source)
                            };
                            ui.label(egui::RichText::new(sub).size(12.0).color(MUTED));
                            ui.add_space(8.0);
                            let frac = match (t.position_sec, t.duration_sec) {
                                (Some(p), Some(d)) if d > 0.0 => (p / d).clamp(0.0, 1.0) as f32,
                                _ => 0.0,
                            };
                            ui.add(
                                egui::ProgressBar::new(frac)
                                    .desired_height(6.0)
                                    .fill(ACCENT),
                            );
                        } else {
                            ui.label(
                                egui::RichText::new("Nothing playing")
                                    .size(16.0)
                                    .strong()
                                    .color(TEXT),
                            );
                            ui.label(
                                egui::RichText::new(
                                    "Play a song in Apple Music, VLC, Jellyfin, or any local player",
                                )
                                .size(13.0)
                                .color(MUTED),
                            );
                        }
                    });
                });
            });

        ui.add_space(10.0);

        // Settings card
        egui::Frame::none()
            .fill(PANEL)
            .rounding(12.0)
            .inner_margin(14.0)
            .stroke(egui::Stroke::new(1.0_f32, BORDER))
            .show(ui, |ui| {
                ui.label(egui::RichText::new("SETTINGS").size(11.0).strong().color(MUTED));
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.label("App ID:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.draft.discord.client_id)
                            .desired_width(190.0),
                    );
                    if ui.button("Dev Portal").clicked() {
                        let _ = open::that(DISCORD_DEV_PORTAL_URL);
                    }
                    let current_label = match self.draft.discord.status_display_type {
                        0 => "Sidebar: App",
                        2 => "Sidebar: Track",
                        _ => "Sidebar: Artist",
                    };
                    egui::ComboBox::from_id_salt("display_type")
                        .selected_text(current_label)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.draft.discord.status_display_type,
                                0,
                                "Sidebar: App Name",
                            );
                            ui.selectable_value(
                                &mut self.draft.discord.status_display_type,
                                1,
                                "Sidebar: Artist",
                            );
                            ui.selectable_value(
                                &mut self.draft.discord.status_display_type,
                                2,
                                "Sidebar: Track",
                            );
                        });
                });

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut self.draft.players.apple_music.enabled, "Apple Music");
                    ui.checkbox(&mut self.draft.players.vlc.enabled, "VLC");
                    let prev_jf = self.draft.players.jellyfin.enabled;
                    ui.checkbox(&mut self.draft.players.jellyfin.enabled, "Jellyfin");
                    if !prev_jf
                        && self.draft.players.jellyfin.enabled
                        && self.draft.players.jellyfin.api_key.trim().is_empty()
                    {
                        self.open_jellyfin_modal();
                    }
                    ui.checkbox(&mut self.draft.players.windows_smtc.enabled, "Windows SMTC");
                    ui.checkbox(&mut self.draft.players.linux_mpris.enabled, "Linux MPRIS");
                    ui.checkbox(&mut self.draft.players.listenbrainz.enabled, "ListenBrainz");
                });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.draft.headless, "Minimize to Tray");
                    let jf_connected = !self.draft.players.jellyfin.api_key.trim().is_empty();
                    let jf_btn_label = if jf_connected {
                        "Jellyfin: Connected (Edit)"
                    } else {
                        "Connect Jellyfin…"
                    };
                    if ui.button(jf_btn_label).clicked() {
                        self.open_jellyfin_modal();
                    }
                    ui.checkbox(&mut self.show_advanced, "VLC / ListenBrainz");
                });

                if self.show_advanced {
                    ui.add_space(6.0);
                    egui::Frame::none()
                        .fill(PANEL_2)
                        .rounding(8.0)
                        .inner_margin(10.0)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label("VLC HTTP Password:");
                                ui.text_edit_singleline(&mut self.draft.players.vlc.password);
                            });
                            ui.horizontal(|ui| {
                                ui.label("ListenBrainz User:");
                                ui.text_edit_singleline(&mut self.draft.players.listenbrainz.username);
                            });
                        });
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("Save & Apply").strong().color(TEXT),
                            )
                            .fill(ACCENT),
                        )
                        .clicked()
                    {
                        self.apply_draft();
                    }
                    if let Some(ref msg) = self.save_banner {
                        ui.label(egui::RichText::new(msg).size(12.0).color(GREEN));
                    }
                });
            });

        ui.add_space(10.0);

        // Activity log card
        egui::Frame::none()
            .fill(PANEL)
            .rounding(12.0)
            .inner_margin(12.0)
            .stroke(egui::Stroke::new(1.0_f32, BORDER))
            .show(ui, |ui| {
                ui.label(egui::RichText::new("ACTIVITY LOG").size(11.0).strong().color(MUTED));
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .max_height(130.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if logs.is_empty() {
                            ui.label(egui::RichText::new("Waiting for events…").monospace().size(11.5).color(MUTED));
                        } else {
                            for line in &logs {
                                ui.label(egui::RichText::new(line).monospace().size(11.5).color(MUTED));
                            }
                        }
                    });
            });
    }
}

impl eframe::App for PhoenixGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.pending_initial_hide > 0 {
            self.pending_initial_hide -= 1;
            if self.pending_initial_hide == 0 {
                self.window_ctrl.hide(ctx);
            } else {
                ctx.request_repaint();
            }
        }

        // Closing the window hides it to the menu bar / system tray instead of killing RPC,
        // unless the user explicitly clicked "Quit" or no tray icon is available.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close.load(Ordering::SeqCst)
            && self.draft.headless
            && self._tray.is_some()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.window_ctrl.hide(ctx);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                if self.setup_mode {
                    self.render_setup_screen(ui);
                } else {
                    self.render_main_dashboard(ctx, ui);
                }
            });
        });
        self.render_jellyfin_modal(ctx);
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.running.store(false, Ordering::SeqCst);
        let mut core = self.shared.lock().unwrap();
        core.ipc.clear_activity();
        core.ipc.close();
    }
}

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../assets/icon_256.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

pub fn run_native_gui(
    shared: Arc<Mutex<RpcCore>>,
    running: Arc<AtomicBool>,
    start_minimized: bool,
) -> Result<(), String> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([560.0, 620.0])
        .with_min_inner_size([460.0, 480.0])
        .with_visible(!start_minimized)
        .with_title("Ember");
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Ember",
        options,
        Box::new(move |cc| Ok(Box::new(PhoenixGuiApp::new(cc, shared, running, start_minimized)))),
    )
    .map_err(|e| format!("Failed to launch native GUI: {e}"))
}
