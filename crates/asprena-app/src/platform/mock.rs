use std::path::Path;

use anyhow::Result;

pub struct Platform {
    pub width: u32,
    pub height: u32,
    pub clipboard: String,
    pub visible: bool,
}

impl Platform {
    pub fn new(_title: &str, width: u32, height: u32, _assets: &Path, _show: bool) -> Result<Self> {
        Ok(Self {
            width,
            height,
            clipboard: String::new(),
            visible: true,
        })
    }
    pub fn client_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn show(&mut self) {
        self.visible = true;
    }
    pub fn hide(&mut self) {
        self.visible = false;
    }
    pub fn is_visible(&self) -> bool {
        self.visible
    }
    pub fn refresh(&self) -> Option<(std::time::Instant, std::time::Instant)> {
        None
    }
    pub fn clipboard_set(&mut self, text: &str) {
        self.clipboard = text.to_string();
    }
    pub fn clipboard_get(&mut self) -> Option<String> {
        Some(self.clipboard.clone())
    }
    pub fn send_text(&self, _text: &str) {}
    pub fn send_key(&self, _vk: u16, _down: bool) {}
    pub fn send_combo(&self, _ctrl: bool, _vk: u16) {}
    pub fn focus_window(&self, _hwnd: isize) {}
    pub fn ghost_caption_button(&self, _x: i32, _y: i32) -> Option<(isize, u32)> {
        None
    }
    pub fn press_ghost_button(&self, _button: (isize, u32)) {}
    pub fn mouse_move(&self, _x: i32, _y: i32) {}
    pub fn mouse_button(&self, _button: u8, _mods: asprena_core::pc_keyboard::PcModifiers, _down: bool) {}
    pub fn double_click_time(&self) -> std::time::Duration {
        std::time::Duration::from_millis(500)
    }
    pub fn mouse_scroll(&self, _delta: f32) {}
    pub fn play(&self, _name: &str) {}
    pub fn play_volume(&self, _name: &str, _volume: f32) {}
    pub fn play_file(&self, _path: &Path, _volume: f32) {}
    pub fn open_url(&self, _url: &str) {}
    pub fn open_folder(&self, _path: &Path) {}
    pub fn beep(&self) {}
    pub fn set_tray_tooltip(&mut self, _text: &str) {}
    pub fn set_sign_in_check(&self, _enabled: bool) {}
    pub fn handle_tray_message(&mut self) -> Option<u32> {
        None
    }
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
    }
    pub fn run(&mut self, _app: &mut crate::app::App) -> Result<()> {
        Ok(())
    }
}

pub fn run_message_loop(_app: &mut crate::app::App) -> Result<()> {
    Ok(())
}

pub fn caps_lock() -> bool {
    false
}

pub fn windows_language() -> asprena_core::config::Language {
    asprena_core::config::Language::En
}

pub fn system_accent() -> Option<asprena_core::theme::Accent> {
    None
}

pub fn system_dark() -> Option<bool> {
    None
}
