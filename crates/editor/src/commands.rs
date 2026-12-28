//! Команды редактора: у каждой одно название и одни клавиши и в меню, и на панели, и в подсказке.

use egui::{Key, KeyboardShortcut, Modifiers};
use mixpilot_ui::os;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    New,
    Open,
    Save,
    SaveAs,
    /// Скопировать записи, что лежат вне папки проекта, в неё, и сохранить проект с копиями.
    CollectMedia,
    /// Окно «Параметры проекта»: частота проекта и то, с какой частотой его записи.
    ProjectSettings,
    Import,
    Export,
    Quit,
    Undo,
    Redo,
    Split,
    /// Разрезать элементы по обоим краям выделения времени.
    SplitAtSelection,
    /// Сдвинуть выделенные элементы так, чтобы первый из них начинался у курсора.
    MoveToCursor,
    Delete,
    RippleDelete,
    /// Назвать выделенный элемент.
    RenameItem,
    /// Нормализовать выделенные элементы: пик каждого на −1 дБFS.
    Normalize,
    /// Вырезать выделенное время со всех дорожек, подтянув всё, что правее.
    DeleteTimeSelection,
    SelectAll,
    Marker,
    /// Поставить маркер и сразу набрать его имя.
    NamedMarker,
    /// Регион на месте выделения времени.
    Region,
    /// Новая пустая дорожка под выбранной.
    NewTrack,
    /// Набрать имя выбранной дорожке.
    RenameTrack,
    /// Удалить выбранную дорожку вместе с её элементами.
    RemoveTrack,
    /// Показать или скрыть полосу огибающей громкости выбранной дорожки.
    VolumeEnvelope,
    /// Открыть или закрыть окно эффектов выбранной дорожки.
    Effects,
    /// Открыть или закрыть окно эффектов мастера.
    MasterEffects,
    /// Сдвинуть звук выбранной дорожки раньше или позже: окошко с числом у её часов.
    TrackDelay,
    PlayStop,
    StopReturn,
    /// Начать запись со входа или закончить её.
    Record,
    /// Включить или выключить повтор: звук по кругу в выделенном времени или по всему проекту.
    Repeat,
    GoStart,
    GoEnd,
    /// Набрать время, на которое встанет курсор.
    GoToTime,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    /// Сделать все дорожки выше.
    TracksTaller,
    /// Сделать все дорожки ниже.
    TracksLower,
    /// Подобрать высоту, с которой на экране все дорожки сразу.
    TracksFit,
    /// Вернуть дорожкам обычную высоту.
    TracksNormal,
    /// Показать или убрать микшер: полосу внизу окна с фейдерами и индикаторами дорожек.
    Mixer,
    /// Показать или убрать чат с ИИ справа от ленты.
    Chat,
    /// Показать или убрать окно с измерениями готового файла.
    Results,
}

const CTRL: Modifiers = Modifiers::COMMAND;
const SHIFT: Modifiers = Modifiers::SHIFT;
const CTRL_SHIFT: Modifiers = Modifiers {
    alt: false,
    ctrl: false,
    shift: true,
    mac_cmd: false,
    command: true,
};
const CTRL_ALT: Modifiers = Modifiers {
    alt: true,
    ctrl: false,
    shift: false,
    mac_cmd: false,
    command: true,
};
const ALT: Modifiers = Modifiers::ALT;
const NONE: Modifiers = Modifiers::NONE;

const fn key(modifiers: Modifiers, logical_key: Key) -> KeyboardShortcut {
    KeyboardShortcut {
        modifiers,
        logical_key,
    }
}

impl Command {
    /// Все команды в том порядке, в каком проверяются клавиши: сочетание с Shift или Alt раньше
    /// того же сочетания без них, иначе «Ctrl+Shift+Z» сработало бы как «Ctrl+Z».
    pub const ALL: [Command; 47] = [
        Command::SaveAs,
        Command::Save,
        Command::New,
        Command::Open,
        Command::CollectMedia,
        Command::ProjectSettings,
        Command::Import,
        Command::Export,
        Command::Quit,
        Command::Redo,
        Command::Undo,
        Command::RippleDelete,
        Command::Delete,
        Command::DeleteTimeSelection,
        Command::SelectAll,
        Command::SplitAtSelection,
        Command::Split,
        Command::MoveToCursor,
        Command::RenameItem,
        Command::Normalize,
        Command::NamedMarker,
        Command::Marker,
        Command::Record,
        Command::Region,
        Command::NewTrack,
        Command::RenameTrack,
        Command::RemoveTrack,
        Command::VolumeEnvelope,
        Command::MasterEffects,
        Command::Effects,
        Command::TrackDelay,
        Command::Repeat,
        Command::StopReturn,
        Command::PlayStop,
        Command::GoStart,
        Command::GoEnd,
        Command::GoToTime,
        Command::ZoomIn,
        Command::ZoomOut,
        Command::ZoomFit,
        Command::TracksTaller,
        Command::TracksLower,
        Command::TracksFit,
        Command::TracksNormal,
        Command::Mixer,
        Command::Chat,
        Command::Results,
    ];

    /// Название в меню.
    pub fn label(self) -> &'static str {
        match self {
            Command::New => "Новый проект",
            Command::Open => "Открыть…",
            Command::Save => "Сохранить",
            Command::SaveAs => "Сохранить как…",
            Command::CollectMedia => "Собрать записи в папку проекта",
            Command::ProjectSettings => "Параметры проекта…",
            Command::Import => "Импорт записи…",
            Command::Export => "Экспорт в WAV…",
            Command::Quit => "Выход",
            Command::Undo => "Отменить",
            Command::Redo => "Вернуть",
            Command::Split => "Разрезать по курсору",
            Command::SplitAtSelection => "Разрезать по выделению",
            Command::MoveToCursor => "Переместить элементы к курсору",
            Command::Delete => "Удалить",
            Command::RippleDelete => "Удалить с подтягиванием",
            Command::RenameItem => "Переименовать элемент…",
            Command::Normalize => "Нормализовать",
            Command::DeleteTimeSelection => "Удалить выделенную область",
            Command::SelectAll => "Выделить всё",
            Command::Marker => "Поставить маркер",
            Command::NamedMarker => "Маркер с именем…",
            Command::Region => "Создать регион из выделения",
            Command::NewTrack => "Новая дорожка",
            Command::RenameTrack => "Переименовать дорожку…",
            Command::RemoveTrack => "Удалить дорожку",
            Command::VolumeEnvelope => "Огибающая громкости",
            Command::Effects => "Эффекты дорожки (FX)…",
            Command::MasterEffects => "Эффекты мастера (FX)…",
            Command::TrackDelay => "Задержка дорожки…",
            Command::PlayStop => "Пуск / стоп",
            Command::StopReturn => "Стоп с возвратом",
            Command::Record => "Запись",
            Command::Repeat => "Повтор",
            Command::GoStart => "В начало",
            Command::GoEnd => "В конец",
            Command::GoToTime => "Перейти ко времени…",
            Command::ZoomIn => "Крупнее",
            Command::ZoomOut => "Мельче",
            Command::ZoomFit => "Весь проект",
            Command::TracksTaller => "Дорожки выше",
            Command::TracksLower => "Дорожки ниже",
            Command::TracksFit => "Все дорожки на экране",
            Command::TracksNormal => "Обычная высота дорожек",
            Command::Mixer => "Микшер",
            Command::Chat => "Чат с ИИ",
            Command::Results => "Измерения готового файла",
        }
    }

    /// Клавиши команды. Первое сочетание показывается в меню, остальные работают наравне.
    pub fn shortcuts(self) -> &'static [KeyboardShortcut] {
        const NEW: [KeyboardShortcut; 1] = [key(CTRL, Key::N)];
        const OPEN: [KeyboardShortcut; 1] = [key(CTRL, Key::O)];
        const SAVE: [KeyboardShortcut; 1] = [key(CTRL, Key::S)];
        // Ctrl+Alt+S — вторая привычная клавиша «сохранить как» у звуковых редакторов
        const SAVE_AS: [KeyboardShortcut; 2] = [key(CTRL_SHIFT, Key::S), key(CTRL_ALT, Key::S)];
        const PROJECT_SETTINGS: [KeyboardShortcut; 1] = [key(ALT, Key::Enter)];
        const IMPORT: [KeyboardShortcut; 1] = [key(CTRL, Key::I)];
        const EXPORT: [KeyboardShortcut; 1] = [key(CTRL, Key::E)];
        const UNDO: [KeyboardShortcut; 1] = [key(CTRL, Key::Z)];
        const REDO: [KeyboardShortcut; 2] = [key(CTRL_SHIFT, Key::Z), key(CTRL, Key::Y)];
        const SPLIT: [KeyboardShortcut; 1] = [key(NONE, Key::S)];
        const SPLIT_SELECTION: [KeyboardShortcut; 1] = [key(SHIFT, Key::S)];
        const DELETE: [KeyboardShortcut; 2] = [key(NONE, Key::Delete), key(NONE, Key::Backspace)];
        const RIPPLE: [KeyboardShortcut; 2] = [key(SHIFT, Key::Delete), key(SHIFT, Key::Backspace)];
        const DELETE_TIME: [KeyboardShortcut; 2] = [key(CTRL, Key::Delete), key(CTRL, Key::Backspace)];
        const SELECT_ALL: [KeyboardShortcut; 1] = [key(CTRL, Key::A)];
        const RENAME_ITEM: [KeyboardShortcut; 1] = [key(NONE, Key::F2)];
        const MARKER: [KeyboardShortcut; 1] = [key(NONE, Key::M)];
        const NAMED_MARKER: [KeyboardShortcut; 1] = [key(SHIFT, Key::M)];
        const REGION: [KeyboardShortcut; 1] = [key(SHIFT, Key::R)];
        const NEW_TRACK: [KeyboardShortcut; 1] = [key(CTRL, Key::T)];
        const ENVELOPE: [KeyboardShortcut; 1] = [key(NONE, Key::V)];
        const EFFECTS: [KeyboardShortcut; 1] = [key(NONE, Key::F)];
        const MASTER_EFFECTS: [KeyboardShortcut; 1] = [key(SHIFT, Key::F)];
        const PLAY: [KeyboardShortcut; 1] = [key(NONE, Key::Space)];
        const STOP_RETURN: [KeyboardShortcut; 1] = [key(SHIFT, Key::Space)];
        const RECORD: [KeyboardShortcut; 1] = [key(CTRL, Key::R)];
        const REPEAT: [KeyboardShortcut; 1] = [key(NONE, Key::R)];
        const START: [KeyboardShortcut; 1] = [key(NONE, Key::Home)];
        const END: [KeyboardShortcut; 1] = [key(NONE, Key::End)];
        const GO_TO_TIME: [KeyboardShortcut; 1] = [key(CTRL, Key::J)];
        const ZOOM_IN: [KeyboardShortcut; 2] = [key(NONE, Key::Plus), key(NONE, Key::Equals)];
        const ZOOM_OUT: [KeyboardShortcut; 1] = [key(NONE, Key::Minus)];
        // Ctrl+PgDn — этой клавише учат уроки курса
        const ZOOM_FIT: [KeyboardShortcut; 2] = [key(CTRL, Key::Num0), key(CTRL, Key::PageDown)];
        const TRACKS_TALLER: [KeyboardShortcut; 1] = [key(CTRL, Key::ArrowUp)];
        const TRACKS_LOWER: [KeyboardShortcut; 1] = [key(CTRL, Key::ArrowDown)];
        const MIXER: [KeyboardShortcut; 1] = [key(CTRL, Key::M)];
        const CHAT: [KeyboardShortcut; 1] = [key(CTRL, Key::L)];
        match self {
            Command::New => &NEW,
            Command::Open => &OPEN,
            Command::Save => &SAVE,
            Command::SaveAs => &SAVE_AS,
            Command::CollectMedia => &[],
            Command::ProjectSettings => &PROJECT_SETTINGS,
            Command::Import => &IMPORT,
            Command::Export => &EXPORT,
            Command::Quit => &[],
            Command::Undo => &UNDO,
            Command::Redo => &REDO,
            Command::Split => &SPLIT,
            Command::SplitAtSelection => &SPLIT_SELECTION,
            Command::MoveToCursor => &[],
            Command::Delete => &DELETE,
            Command::RippleDelete => &RIPPLE,
            Command::RenameItem => &RENAME_ITEM,
            Command::Normalize => &[],
            Command::DeleteTimeSelection => &DELETE_TIME,
            Command::SelectAll => &SELECT_ALL,
            Command::Marker => &MARKER,
            Command::NamedMarker => &NAMED_MARKER,
            Command::Region => &REGION,
            Command::NewTrack => &NEW_TRACK,
            Command::RenameTrack | Command::RemoveTrack => &[],
            Command::VolumeEnvelope => &ENVELOPE,
            Command::Effects => &EFFECTS,
            Command::MasterEffects => &MASTER_EFFECTS,
            Command::TrackDelay => &[],
            Command::PlayStop => &PLAY,
            Command::StopReturn => &STOP_RETURN,
            Command::Record => &RECORD,
            Command::Repeat => &REPEAT,
            Command::GoStart => &START,
            Command::GoEnd => &END,
            Command::GoToTime => &GO_TO_TIME,
            Command::ZoomIn => &ZOOM_IN,
            Command::ZoomOut => &ZOOM_OUT,
            Command::ZoomFit => &ZOOM_FIT,
            Command::TracksTaller => &TRACKS_TALLER,
            Command::TracksLower => &TRACKS_LOWER,
            Command::TracksFit | Command::TracksNormal => &[],
            Command::Mixer => &MIXER,
            Command::Chat => &CHAT,
            Command::Results => &[],
        }
    }

    /// Клавиши словами, как они пишутся в меню: «Ctrl+Shift+Z», «Пробел», а на Mac — «⌘+Shift+Z».
    pub fn shortcut_text(self) -> Option<String> {
        let shortcut = self.shortcuts().first()?;
        let mut text = String::new();
        if shortcut.modifiers.command || shortcut.modifiers.ctrl {
            text.push_str("Ctrl+");
        }
        if shortcut.modifiers.shift {
            text.push_str("Shift+");
        }
        if shortcut.modifiers.alt {
            text.push_str("Alt+");
        }
        text.push_str(match shortcut.logical_key {
            Key::Space => "Пробел",
            Key::Plus => "+",
            Key::Minus => "−",
            Key::Num0 => "0",
            Key::ArrowUp => "↑",
            Key::ArrowDown => "↓",
            other => other.name(),
        });
        Some(os::keys(&text).into_owned())
    }

    /// Команда повторяется, пока её клавишу держат: так листают масштаб, высоту дорожек и отмену.
    /// Остальные срабатывают один раз на нажатие, иначе зажатый пробел то пускал бы звук, то
    /// останавливал.
    pub fn repeats(self) -> bool {
        matches!(
            self,
            Command::ZoomIn
                | Command::ZoomOut
                | Command::TracksTaller
                | Command::TracksLower
                | Command::Undo
                | Command::Redo
        )
    }

    /// Команда срабатывает от одной клавиши без Ctrl: пока человек печатает имя или число,
    /// такие клавиши — просто буквы.
    pub fn is_plain_key(self) -> bool {
        self.shortcuts()
            .iter()
            .any(|s| !s.modifiers.command && !s.modifiers.ctrl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_listed_once() {
        for (i, a) in Command::ALL.iter().enumerate() {
            assert!(!a.label().is_empty());
            for b in &Command::ALL[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn no_two_commands_share_a_shortcut() {
        let mut seen: Vec<(KeyboardShortcut, Command)> = Vec::new();
        for command in Command::ALL {
            for shortcut in command.shortcuts() {
                if let Some((_, other)) = seen.iter().find(|(s, _)| s == shortcut) {
                    panic!("{command:?} и {other:?} на одной клавише");
                }
                seen.push((*shortcut, command));
            }
        }
    }

    #[test]
    fn a_shortcut_with_shift_is_checked_before_the_same_without() {
        // egui считает, что «Ctrl+Z» подходит и к нажатому «Ctrl+Shift+Z»
        let position = |wanted: Command| Command::ALL.iter().position(|c| *c == wanted).unwrap();
        for (with_shift, without) in [
            (Command::SaveAs, Command::Save),
            (Command::Redo, Command::Undo),
            (Command::RippleDelete, Command::Delete),
            (Command::NamedMarker, Command::Marker),
            (Command::StopReturn, Command::PlayStop),
            (Command::Region, Command::Repeat),
            (Command::Record, Command::Repeat),
            (Command::MasterEffects, Command::Effects),
        ] {
            assert!(
                position(with_shift) < position(without),
                "{with_shift:?} и {without:?}"
            );
        }
    }

    #[test]
    fn every_shortcut_reaches_its_own_command() {
        // клавиши проверяются по порядку, и лишние Shift и Alt им не мешают: команда, которая
        // стоит раньше, не должна забирать чужое сочетание, например «Ctrl+Alt+S» у «Сохранить как»
        for command in Command::ALL {
            for pressed in command.shortcuts() {
                let first = Command::ALL.iter().find(|other| {
                    other.shortcuts().iter().any(|s| {
                        s.logical_key == pressed.logical_key
                            && pressed.modifiers.matches_logically(s.modifiers)
                    })
                });
                assert_eq!(first, Some(&command), "{pressed:?}");
            }
        }
    }

    #[test]
    fn shortcuts_are_written_for_people() {
        assert_eq!(Command::Redo.shortcut_text().as_deref(), Some("Ctrl+Shift+Z"));
        assert_eq!(Command::PlayStop.shortcut_text().as_deref(), Some("Пробел"));
        assert_eq!(
            Command::StopReturn.shortcut_text().as_deref(),
            Some("Shift+Пробел")
        );
        assert_eq!(Command::Split.shortcut_text().as_deref(), Some("S"));
        assert_eq!(
            Command::SplitAtSelection.shortcut_text().as_deref(),
            Some("Shift+S")
        );
        assert_eq!(
            Command::DeleteTimeSelection.shortcut_text().as_deref(),
            Some("Ctrl+Delete")
        );
        assert_eq!(Command::Region.shortcut_text().as_deref(), Some("Shift+R"));
        assert_eq!(Command::RenameItem.shortcut_text().as_deref(), Some("F2"));
        assert_eq!(Command::ZoomFit.shortcut_text().as_deref(), Some("Ctrl+0"));
        assert_eq!(Command::TracksTaller.shortcut_text().as_deref(), Some("Ctrl+↑"));
        assert_eq!(Command::TracksLower.shortcut_text().as_deref(), Some("Ctrl+↓"));
        assert_eq!(Command::Repeat.shortcut_text().as_deref(), Some("R"));
        assert_eq!(Command::Record.shortcut_text().as_deref(), Some("Ctrl+R"));
        assert_eq!(Command::GoToTime.shortcut_text().as_deref(), Some("Ctrl+J"));
        assert_eq!(Command::NewTrack.shortcut_text().as_deref(), Some("Ctrl+T"));
        assert_eq!(Command::VolumeEnvelope.shortcut_text().as_deref(), Some("V"));
        assert_eq!(Command::Effects.shortcut_text().as_deref(), Some("F"));
        assert_eq!(Command::MasterEffects.shortcut_text().as_deref(), Some("Shift+F"));
        assert_eq!(Command::Mixer.shortcut_text().as_deref(), Some("Ctrl+M"));
        assert_eq!(Command::Chat.shortcut_text().as_deref(), Some("Ctrl+L"));
        assert_eq!(
            Command::ProjectSettings.shortcut_text().as_deref(),
            Some("Alt+Enter")
        );
        assert_eq!(Command::Quit.shortcut_text(), None);
        assert!(Command::Split.is_plain_key() && !Command::Save.is_plain_key());
    }
}
