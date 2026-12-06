//! Значение реестра Windows в той форме, что нужна проверкам политик
//! (Claude, браузеры). Чтение - в win.rs; сама логика проверок - чистые
//! функции над этими значениями и тестируется на любой ОС.

#[derive(Debug, Clone, PartialEq)]
pub enum RegValue {
    Absent,
    /// REG_SZ.
    Str(String),
    /// Любой другой тип (DWORD, REG_EXPAND_SZ…) - для политик это «чужое».
    Other(String),
}

impl RegValue {
    pub fn exists(&self) -> bool {
        !matches!(self, RegValue::Absent)
    }

    pub fn is_str(&self, s: &str) -> bool {
        matches!(self, RegValue::Str(v) if v == s)
    }

    /// Значение из записи владения: `{"exists":…,"kind":…,"data":…}`.
    /// None - запись не той формы.
    pub fn from_backup(v: &serde_json::Value) -> Option<RegValue> {
        match v.get("exists")?.as_bool()? {
            false => Some(RegValue::Absent),
            true => match v.get("kind")?.as_str()? {
                "String" => Some(RegValue::Str(v.get("data")?.as_str()?.to_string())),
                kind => Some(RegValue::Other(kind.to_string())),
            },
        }
    }

    /// Запись для резервной копии: `{"exists":…,"kind":…,"data":…}` - в
    /// той же форме, что писали скрипты PowerShell. Other сюда не попадает:
    /// исходным значением бывает только «нет» или строка.
    pub fn backup_json(&self) -> serde_json::Value {
        match self {
            RegValue::Str(s) => serde_json::json!({"exists": true, "kind": "String", "data": s}),
            RegValue::Absent | RegValue::Other(_) => serde_json::json!({"exists": false, "kind": null, "data": null}),
        }
    }
}

/// Ветка реестра для записи политик: HKLM в программе, временная ветка
/// HKCU в тестах. Ключи - пути вида `SOFTWARE\Policies\Claude`.
pub trait RegStore {
    fn read(&self, key: &str, name: &str) -> RegValue;
    fn write_str(&self, key: &str, name: &str, data: &str) -> Result<(), String>;
    /// Удалить значение; нет ключа или значения - не ошибка.
    fn remove(&self, key: &str, name: &str) -> Result<(), String>;
    /// Удалить ключ, если в нём нет ни значений, ни подключей.
    fn remove_key_if_empty(&self, key: &str) -> Result<(), String>;

    /// Вернуть исходное значение: строку записать, «нет» - удалить.
    fn restore(&self, key: &str, name: &str, value: &RegValue) -> Result<(), String> {
        match value {
            RegValue::Str(s) => self.write_str(key, name, s),
            _ => self.remove(key, name),
        }
    }
}

/// Реестр в памяти для тестов логики политик: сбои записи подставляются.
#[cfg(test)]
pub mod mem {
    use super::{RegStore, RegValue};
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    #[derive(Default)]
    pub struct MemReg {
        pub values: RefCell<BTreeMap<(String, String), RegValue>>,
        /// Журнал записей: "key|name" и "remove:key|name".
        pub writes: RefCell<Vec<String>>,
        /// Запись в "key|name" отказывает с ошибкой.
        pub fail_write: RefCell<String>,
        /// Запись в "key|name" молча не происходит.
        pub drop_write: RefCell<String>,
        pub fail_remove: RefCell<String>,
    }

    impl MemReg {
        pub fn set(&self, key: &str, name: &str, value: RegValue) {
            self.values.borrow_mut().insert((key.into(), name.into()), value);
        }
    }

    impl RegStore for MemReg {
        fn read(&self, key: &str, name: &str) -> RegValue {
            self.values.borrow().get(&(key.into(), name.into())).cloned().unwrap_or(RegValue::Absent)
        }
        fn write_str(&self, key: &str, name: &str, data: &str) -> Result<(), String> {
            let id = format!("{key}|{name}");
            self.writes.borrow_mut().push(id.clone());
            if *self.fail_write.borrow() == id {
                return Err("Mock write denied".into());
            }
            if *self.drop_write.borrow() == id {
                return Ok(());
            }
            self.set(key, name, RegValue::Str(data.into()));
            Ok(())
        }
        fn remove(&self, key: &str, name: &str) -> Result<(), String> {
            let id = format!("{key}|{name}");
            self.writes.borrow_mut().push(format!("remove:{id}"));
            if *self.fail_remove.borrow() == id {
                return Err("Mock removal denied".into());
            }
            self.values.borrow_mut().remove(&(key.into(), name.into()));
            Ok(())
        }
        fn remove_key_if_empty(&self, key: &str) -> Result<(), String> {
            self.writes.borrow_mut().push(format!("prune:{key}"));
            Ok(())
        }
    }
}
