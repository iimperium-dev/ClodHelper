//! Правило брандмауэра Windows в той форме, что нужна защите от утечек и
//! killswitch. Чтение и запись - в wincom.rs (COM) и win.rs (хранилище в
//! реестре); здесь только данные, чтобы логику проверять тестами на любой ОС.

/// Правило, прочитанное из брандмауэра.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FwRule {
    /// InstanceID из хранилища правил; у правил из COM его нет (пусто).
    pub id: String,
    /// Отображаемое имя.
    pub name: String,
    pub group: String,
    /// Включено, исходящее, «Блокировать».
    pub active_block: bool,
    pub app: Option<String>,
}

/// Новое исходящее правило «Блокировать» (профиль «Любой», включено).
#[derive(Debug, Clone, PartialEq)]
pub struct NewRule {
    pub name: String,
    pub description: String,
    pub group: String,
    /// Удалённые адреса через запятую; None - любые.
    pub remote: Option<String>,
    /// Только UDP; иначе любой протокол.
    pub udp: bool,
    /// Путь программы; None - все программы.
    pub app: Option<String>,
}
