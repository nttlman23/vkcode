//! Буфер обмена: системный, а при его недоступности внутренний.

use crate::buffer::Eol;

pub trait Clipboard {
    /// Ошибка: в системный буфер не попало, текст есть только внутри программы.
    fn set(&mut self, text: &str) -> Result<(), String>;
    fn get(&mut self) -> Option<String>;
}

/// Внутренний буфер.
#[derive(Default)]
pub struct Local(Option<String>);

impl Clipboard for Local {
    fn set(&mut self, text: &str) -> Result<(), String> {
        self.0 = Some(text.to_owned());
        Ok(())
    }

    fn get(&mut self) -> Option<String> {
        self.0.clone()
    }
}

/// Подключается при первом обращении: без графического сеанса это может не выйти.
#[derive(Default)]
pub struct System {
    system: Option<arboard::Clipboard>,
    local: Local,
    tried: bool,
    /// Последнее копирование не дошло до системного буфера.
    local_is_newer: bool,
}

impl System {
    fn system(&mut self) -> Option<&mut arboard::Clipboard> {
        if !self.tried {
            self.tried = true;
            self.system = arboard::Clipboard::new().ok();
        }
        self.system.as_mut()
    }
}

impl Clipboard for System {
    fn set(&mut self, text: &str) -> Result<(), String> {
        let unix = text.replace("\r\n", "\n");
        let native = match Eol::PLATFORM {
            Eol::Lf => unix.clone(),
            Eol::Crlf => unix.replace('\n', "\r\n"),
        };
        let stored = match self.system() {
            Some(system) => system.set_text(native).map_err(|e| e.to_string()),
            None => Err("no system clipboard".to_owned()),
        };
        self.local_is_newer = stored.is_err();
        let _ = self.local.set(&unix);
        stored
    }

    fn get(&mut self) -> Option<String> {
        if self.local_is_newer {
            return self.local.get();
        }
        match self.system()?.get_text() {
            Ok(text) => Some(text),
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(_) => self.local.get(),
        }
    }
}
