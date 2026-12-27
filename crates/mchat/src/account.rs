//! Кто занимается на этом компьютере: люди, вошедшие через MChat, кто из них выбран сейчас и
//! их токены. Здесь только хранение, сам вход по коду — в [`crate::signin`].
//!
//! * `<данные>\account\account.json` — люди и кто выбран; его же читает урок, чтобы узнать имя и
//!   папку ученика;
//! * `<данные>\account\<номер>.token` — токен человека. Читает его только этот модуль.
//!
//! Пароля и сессии MChat здесь нет: токен выдан на пару «человек и этот компьютер», и человек
//! может отозвать его у себя на сайте («Настройки → Устройства»).

use crate::files;
use crate::log::Log;
use crate::text;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Человек, который входил на этом компьютере.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Номер человека в MChat.
    pub user_id: String,
    /// Как его называет MChat.
    pub display_name: String,
    pub username: Option<String>,
    /// Когда этот компьютер привязали к человеку.
    pub linked_at: String,
    /// Когда его выбирали в последний раз: порядок в списке.
    pub last_used_at: String,
    /// Номер привязки компьютера в MChat.
    pub device_id: Option<String>,
    /// Папка человека в `students`: выбирается при первом входе и больше не меняется.
    pub folder: String,
    /// Сайт открыл человеку чат с ИИ, который нарезает записи. Помнится, чтобы чат был на месте и без
    /// интернета.
    pub chat: bool,
    /// Сайт разрешил записывать в журнал, что человек пишет в этом чате.
    pub words: bool,
}

/// Человек в списке на экране входа.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub profile: Profile,
    /// Токен есть: можно выбрать без сайта, итоги уйдут в MChat. Нет — нужно войти заново.
    pub linked: bool,
}

/// Кто выбран сейчас.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current {
    pub user_id: String,
    pub display_name: String,
    pub username: Option<String>,
    pub folder: String,
    /// Подтвердил код в этом запуске, а не выбран из списка.
    pub fresh: bool,
}

/// Номер человека или компьютера в MChat.
pub fn is_account_id(text: &str) -> bool {
    (1..=64).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn is_token(text: &str) -> bool {
    (16..=512).contains(&text.len()) && text.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// Имя папки из имени человека: без знаков, которых не терпит Windows. Пусто — в имени ничего
/// годного. Правило то же, что у программы MixPilot и у урока.
fn folder_name(name: &str) -> String {
    let mut out = String::new();
    let (mut last_forbidden, mut last_space) = (false, false);
    for c in name.chars() {
        let forbidden = "\\/:*?\"<>|".contains(c) || c < ' ';
        let space = !forbidden && c.is_whitespace();
        if forbidden {
            if !last_forbidden {
                out.push('_');
            }
        } else if space {
            if !last_space {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
        (last_forbidden, last_space) = (forbidden, space);
    }
    let edge = [' ', '.'];
    let short = text::cut(out.trim_matches(edge), 60).trim_end_matches(edge);
    let lower = short.to_lowercase();
    let numbered = ["com", "lpt"].iter().any(|prefix| {
        lower
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit())
    });
    if numbered || matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") {
        format!("_{short}")
    } else {
        short.to_string()
    }
}

fn same_folder(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Свободное имя папки: имя человека, а если оно занято другим — с хвостом из его номера.
fn free_folder(display_name: &str, user_id: &str, others: &[Profile]) -> String {
    let base = match folder_name(display_name) {
        name if name.is_empty() => "ученик".to_string(),
        name => name,
    };
    let taken = |name: &str| {
        others
            .iter()
            .any(|other| other.user_id != user_id && same_folder(&other.folder, name))
    };
    if !taken(&base) {
        return base;
    }
    let tail: String = user_id.chars().filter(char::is_ascii_alphanumeric).collect();
    (6..=tail.len())
        .step_by(2)
        .map(|n| format!("{base} {}", &tail[..n]))
        .find(|name| !taken(name))
        .unwrap_or_else(|| format!("{base} {tail}"))
}

#[derive(Debug, Default)]
struct Data {
    active: Option<String>,
    /// Выбранный подтвердил код в этом запуске.
    fresh: bool,
    profiles: Vec<Profile>,
}

fn parse(text: &str) -> Result<Data, String> {
    let raw: Value = serde_json::from_str(files::without_bom(text)).map_err(|e| e.to_string())?;
    let list = raw
        .get("profiles")
        .and_then(Value::as_array)
        .ok_or("нет списка людей")?;
    let now = files::iso(files::now_ms());
    let time = |value: Option<&Value>, fallback: &str| {
        value
            .and_then(Value::as_str)
            .filter(|text| files::parse_iso(text).is_some())
            .unwrap_or(fallback)
            .to_string()
    };
    let mut profiles: Vec<Profile> = Vec::new();
    for item in list {
        let Some(user_id) = item
            .get("userId")
            .and_then(Value::as_str)
            .filter(|id| is_account_id(id))
        else {
            continue;
        };
        if profiles.iter().any(|known| known.user_id == user_id) {
            continue;
        }
        let display_name = match text::line(item.get("displayName"), 80) {
            name if name.is_empty() => "Без имени".to_string(),
            name => name,
        };
        let kept = folder_name(&text::line(item.get("folder"), 80));
        let folder = if !kept.is_empty() && !profiles.iter().any(|known| same_folder(&known.folder, &kept)) {
            kept
        } else {
            free_folder(&display_name, user_id, &profiles)
        };
        let linked_at = time(item.get("linkedAt"), &now);
        profiles.push(Profile {
            user_id: user_id.to_string(),
            display_name,
            username: Some(text::line(item.get("username"), 64)).filter(|name| !name.is_empty()),
            last_used_at: time(item.get("lastUsedAt"), &linked_at),
            linked_at,
            device_id: item
                .get("deviceId")
                .and_then(Value::as_str)
                .filter(|id| is_account_id(id))
                .map(String::from),
            folder,
            chat: item.get("chat") == Some(&Value::Bool(true)),
            words: item.get("words") == Some(&Value::Bool(true)),
        });
    }
    let active = raw
        .get("active")
        .and_then(Value::as_str)
        .filter(|id| profiles.iter().any(|profile| profile.user_id == *id))
        .map(String::from);
    let fresh = active.is_some() && raw.get("activeBy").and_then(Value::as_str) == Some("link");
    Ok(Data {
        active,
        fresh,
        profiles,
    })
}

/// Хранилище входа.
pub struct Store {
    dir: PathBuf,
    data: Data,
    log: Arc<Log>,
}

impl Store {
    /// Открыть хранилище в папке данных. Файл испорчен — откладывается в сторону.
    pub fn open(data: &Path, log: Arc<Log>) -> Store {
        let dir = data.join("account");
        let file = dir.join("account.json");
        let data = match std::fs::read(&file).map(|bytes| parse(&String::from_utf8_lossy(&bytes))) {
            Ok(Ok(data)) => data,
            Ok(Err(why)) => {
                let aside = dir.join(format!("account.json.bad-{}", files::now_ms()));
                let _ = files::rename(&file, &aside);
                log.say(&format!("вход: account.json не читается ({why}), отложен"));
                Data::default()
            }
            Err(_) => Data::default(),
        };
        Store { dir, data, log }
    }

    fn save(&self) -> std::io::Result<()> {
        let profiles: Vec<Value> = self
            .data
            .profiles
            .iter()
            .map(|profile| {
                json!({
                    "userId": profile.user_id,
                    "displayName": profile.display_name,
                    "username": profile.username,
                    "linkedAt": profile.linked_at,
                    "lastUsedAt": profile.last_used_at,
                    "deviceId": profile.device_id,
                    "folder": profile.folder,
                    "chat": profile.chat,
                    "words": profile.words,
                })
            })
            .collect();
        let by = if self.data.fresh { "link" } else { "select" };
        files::write_json(
            &self.dir.join("account.json"),
            &json!({
                "v": 1,
                "active": self.data.active,
                "activeBy": self.data.active.as_ref().map(|_| by),
                "profiles": profiles,
            }),
        )
    }

    /// Записать, а если диск не дал — оставить строку в логе: в этом запуске всё равно верно.
    fn save_quietly(&self) {
        if let Err(why) = self.save() {
            self.log.say(&format!("вход: account.json не записан ({why})"));
        }
    }

    fn find(&self, user_id: &str) -> Option<&Profile> {
        self.data
            .profiles
            .iter()
            .find(|profile| profile.user_id == user_id)
    }

    fn token_file(&self, user_id: &str) -> PathBuf {
        self.dir.join(format!("{user_id}.token"))
    }

    /// Начало запуска. На компьютере один человек — он и выбран; их несколько — выбирает экран:
    /// итог урока не должен уйти чужим.
    pub fn begin(&mut self) {
        let linked: Vec<String> = self
            .data
            .profiles
            .iter()
            .filter(|profile| self.token(&profile.user_id).is_some())
            .map(|profile| profile.user_id.clone())
            .collect();
        let alone = match linked.as_slice() {
            [only] if self.data.profiles.len() == 1 => Some(only.clone()),
            _ => None,
        };
        if alone.is_none() && self.data.active.is_none() {
            return;
        }
        self.data.active = alone;
        self.data.fresh = false;
        self.save_quietly();
    }

    /// Кто входил на этом компьютере, недавние первыми.
    pub fn known(&self) -> Vec<Known> {
        // вошедший позже стоит в файле ниже: при равном времени он всё равно первый
        let mut list: Vec<Known> = self
            .data
            .profiles
            .iter()
            .rev()
            .map(|profile| Known {
                linked: self.token(&profile.user_id).is_some(),
                profile: profile.clone(),
            })
            .collect();
        list.sort_by_key(|known| {
            std::cmp::Reverse(files::parse_iso(&known.profile.last_used_at).unwrap_or_default())
        });
        list
    }

    pub fn current(&self) -> Option<Current> {
        let profile = self.find(self.data.active.as_deref()?)?;
        Some(Current {
            user_id: profile.user_id.clone(),
            display_name: profile.display_name.clone(),
            username: profile.username.clone(),
            folder: profile.folder.clone(),
            fresh: self.data.fresh,
        })
    }

    /// Токен человека. `None` — не входил, отозван или файл удалили.
    pub fn token(&self, user_id: &str) -> Option<String> {
        if !is_account_id(user_id) {
            return None;
        }
        let text = std::fs::read_to_string(self.token_file(user_id)).ok()?;
        let token = files::without_bom(&text).trim();
        is_token(token).then(|| token.to_string())
    }

    /// Человек подтвердил код на сайте: запомнить его и токен, сделать выбранным.
    pub fn link(&mut self, user: &Value, device_id: Option<&str>, token: &str) -> Result<Current, LinkError> {
        let user_id = user
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| is_account_id(id))
            .ok_or(LinkError::Unclear)?
            .to_string();
        let token = token.trim();
        if !is_token(token) {
            return Err(LinkError::Unclear);
        }
        let username = Some(text::line(user.get("username"), 64)).filter(|name| !name.is_empty());
        let display_name = Some(text::line(user.get("displayName"), 80))
            .filter(|name| !name.is_empty())
            .or_else(|| username.clone())
            .unwrap_or_else(|| "Без имени".into());
        let now = files::iso(files::now_ms());
        let old = self.find(&user_id).cloned();
        let profile = Profile {
            user_id: user_id.clone(),
            username,
            chat: old.as_ref().is_some_and(|old| old.chat),
            words: old.as_ref().is_some_and(|old| old.words),
            linked_at: old
                .as_ref()
                .map_or_else(|| now.clone(), |old| old.linked_at.clone()),
            last_used_at: now,
            device_id: device_id
                .filter(|id| is_account_id(id))
                .map(String::from)
                .or_else(|| old.as_ref().and_then(|old| old.device_id.clone())),
            folder: old.map_or_else(
                || free_folder(&display_name, &user_id, &self.data.profiles),
                |old| old.folder,
            ),
            display_name,
        };
        // сначала токен, потом человек: человека без токена экран покажет, токена без человека нет
        files::write_whole(&self.token_file(&user_id), format!("{token}\n").as_bytes())
            .map_err(|why| LinkError::Disk(why.to_string()))?;
        self.data.profiles.retain(|known| known.user_id != user_id);
        self.data.profiles.push(profile);
        self.data.active = Some(user_id);
        self.data.fresh = true;
        self.save().map_err(|why| LinkError::Disk(why.to_string()))?;
        self.current().ok_or(LinkError::Unclear)
    }

    /// Выбрать человека из списка: работает и без интернета. `false` — его нет или нужен новый вход.
    pub fn select(&mut self, user_id: &str) -> bool {
        if self.find(user_id).is_none() || self.token(user_id).is_none() {
            return false;
        }
        if self.data.active.as_deref() == Some(user_id) {
            return true;
        }
        let now = files::iso(files::now_ms());
        for profile in &mut self.data.profiles {
            if profile.user_id == user_id {
                profile.last_used_at.clone_from(&now);
            }
        }
        self.data.active = Some(user_id.to_string());
        self.data.fresh = false;
        self.save_quietly();
        true
    }

    /// «Сменить»: никто не выбран, люди и токены остаются.
    pub fn sign_out(&mut self) {
        if self.data.active.take().is_some() {
            self.data.fresh = false;
            self.save_quietly();
        }
    }

    /// Открыт ли выбранному человеку чат с ИИ.
    pub fn chat(&self) -> bool {
        self.active().is_some_and(|profile| profile.chat)
    }

    /// Можно ли записать в журнал, что выбранный человек пишет в этом чате.
    pub fn words(&self) -> bool {
        self.active().is_some_and(|profile| profile.words)
    }

    fn active(&self) -> Option<&Profile> {
        self.find(self.data.active.as_deref()?)
    }

    /// Сайт сказал, открыт ли человеку чат с ИИ и можно ли записывать, что он в нём пишет. `true` — это
    /// новость.
    pub fn set_chat(&mut self, user_id: &str, open: bool, words: bool) -> bool {
        let profile = self
            .data
            .profiles
            .iter_mut()
            .find(|profile| profile.user_id == user_id);
        let Some(profile) = profile.filter(|profile| (profile.chat, profile.words) != (open, words)) else {
            return false;
        };
        (profile.chat, profile.words) = (open, words);
        self.save_quietly();
        true
    }

    /// MChat назвал человека по-новому: подписи меняются, папка прежняя.
    pub fn rename(&mut self, user_id: &str, user: &Value) {
        let name = text::line(user.get("displayName"), 80);
        let username = Some(text::line(user.get("username"), 64)).filter(|name| !name.is_empty());
        let mut changed = false;
        for profile in &mut self.data.profiles {
            if profile.user_id != user_id {
                continue;
            }
            if !name.is_empty() && profile.display_name != name {
                profile.display_name.clone_from(&name);
                changed = true;
            }
            if user.get("username").is_some() && profile.username != username {
                profile.username.clone_from(&username);
                changed = true;
            }
        }
        if changed {
            self.save_quietly();
        }
    }

    /// Токен больше не действует: он убирается, человек остаётся в списке — ему нужно войти заново.
    pub fn drop_token(&mut self, user_id: &str) {
        if self.find(user_id).is_none() {
            return;
        }
        let _ = std::fs::remove_file(self.token_file(user_id));
        self.leave(user_id);
        self.save_quietly();
    }

    /// Убрать человека с этого компьютера. Его папка с отчётами остаётся.
    pub fn forget(&mut self, user_id: &str) {
        if self.find(user_id).is_none() {
            return;
        }
        let _ = std::fs::remove_file(self.token_file(user_id));
        self.data.profiles.retain(|profile| profile.user_id != user_id);
        self.leave(user_id);
        self.save_quietly();
    }

    fn leave(&mut self, user_id: &str) {
        if self.data.active.as_deref() == Some(user_id) {
            self.data.active = None;
            self.data.fresh = false;
        }
    }
}

/// Почему подтверждённый вход не запомнился.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// Сайт назвал человека или токен непонятно.
    Unclear,
    /// Диск не дал записать.
    Disk(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(letter: char) -> String {
        format!("mxp_{}", letter.to_string().repeat(43))
    }

    fn open(dir: &Path) -> Store {
        Store::open(dir, Arc::new(Log::nowhere()))
    }

    #[test]
    fn folders_are_fit_for_windows() {
        assert_eq!(folder_name("  Иван  Петров. "), "Иван Петров");
        assert_eq!(folder_name("a/b:c"), "a_b_c");
        assert_eq!(folder_name("con"), "_con");
        assert_eq!(folder_name("Com5"), "_Com5");
        assert_eq!(folder_name(" .. "), "");
        assert_eq!(folder_name(&format!("{} .", "я".repeat(59))), "я".repeat(59));
    }

    #[test]
    fn a_person_is_linked_chosen_and_forgotten() {
        let dir = files::scratch("account");
        let mut store = open(&dir);
        store.begin();
        assert_eq!(store.current(), None);
        let person = json!({ "id": "u-1", "displayName": "Анна Петрова", "username": "anna" });
        let current = store.link(&person, Some("d-1"), &token('a')).unwrap();
        assert!(current.fresh);
        assert_eq!(current.folder, "Анна Петрова");
        // второй человек с тем же именем получает свою папку
        let twin = json!({ "id": "abcdef12", "displayName": "анна петрова" });
        assert_eq!(
            store.link(&twin, None, &token('b')).unwrap().folder,
            "анна петрова abcdef"
        );

        // новый запуск: людей двое, выбирает экран
        let mut store = open(&dir);
        store.begin();
        assert_eq!(store.current(), None);
        let known = store.known();
        assert_eq!(known.len(), 2);
        assert_eq!(known[0].profile.user_id, "abcdef12", "недавний первым");
        assert!(store.select("u-1"));
        let current = store.current().unwrap();
        assert_eq!(
            (current.display_name.as_str(), current.fresh),
            ("Анна Петрова", false)
        );
        assert!(!store.select("нет такого"));

        // токен отозван на сайте: человек остаётся в списке, но выбрать его нельзя
        store.drop_token("u-1");
        assert_eq!(store.current(), None);
        assert!(!store.select("u-1"));
        assert_eq!(store.known().iter().filter(|known| known.linked).count(), 1);
        store.forget("abcdef12");
        assert_eq!(store.known().len(), 1);
        assert_eq!(store.token("abcdef12"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_only_person_is_chosen_at_the_start() {
        let dir = files::scratch("account-alone");
        let mut store = open(&dir);
        store
            .link(&json!({ "id": "u-1", "displayName": "Анна" }), None, &token('a'))
            .unwrap();
        let mut store = open(&dir);
        store.begin();
        let current = store.current().unwrap();
        assert_eq!((current.user_id.as_str(), current.fresh), ("u-1", false));
        // «Сменить» действует до следующего запуска
        store.sign_out();
        assert_eq!(store.current(), None);
        // без токена выбирать некого
        store.drop_token("u-1");
        let mut store = open(&dir);
        store.begin();
        assert_eq!(store.current(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_name_keeps_the_folder() {
        let dir = files::scratch("account-name");
        let mut store = open(&dir);
        store
            .link(
                &json!({ "id": "u-1", "displayName": "Анна", "username": "anna" }),
                None,
                &token('a'),
            )
            .unwrap();
        store.rename("u-1", &json!({ "displayName": "Анна П.", "username": null }));
        let current = open(&dir);
        let profile = &current.data.profiles[0];
        assert_eq!(
            (
                profile.display_name.as_str(),
                profile.username.as_deref(),
                profile.folder.as_str()
            ),
            ("Анна П.", None, "Анна")
        );
        // сайт прислал непонятное — человек не запоминается
        let mut store = open(&dir);
        assert_eq!(
            store.link(&json!({ "id": "../x" }), None, &token('b')),
            Err(LinkError::Unclear)
        );
        assert_eq!(
            store.link(&json!({ "id": "u-2" }), None, "коротко"),
            Err(LinkError::Unclear)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Чат открыт человеку, а не компьютеру, и помнится до следующего слова сайта.
    #[test]
    fn the_chat_belongs_to_a_person() {
        let dir = files::scratch("account-chat");
        let mut store = open(&dir);
        let anna = json!({ "id": "u-1", "displayName": "Анна" });
        store.link(&anna, None, &token('a')).unwrap();
        assert!(!store.chat());
        assert!(store.set_chat("u-1", true, false));
        assert!(!store.set_chat("u-1", true, false), "не новость");
        assert!(!store.set_chat("u-9", true, true), "такого человека нет");
        assert!(store.chat() && !store.words());
        assert!(store.set_chat("u-1", true, true) && store.words());

        let mut store = open(&dir);
        store.begin();
        assert!(store.chat() && store.words(), "новый запуск помнит");
        store.link(&anna, None, &token('a')).unwrap();
        assert!(store.chat() && store.words(), "новый вход того же человека тоже");
        store
            .link(&json!({ "id": "u-2", "displayName": "Пётр" }), None, &token('b'))
            .unwrap();
        assert!(!store.chat() && !store.words(), "у другого человека своё");
        store.sign_out();
        assert!(!store.chat() && !store.words());
        assert!(store.select("u-1") && store.chat());
        assert!(store.set_chat("u-1", false, false) && !store.chat() && !store.words());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_broken_file_is_put_aside() {
        let dir = files::scratch("account-broken");
        std::fs::create_dir_all(dir.join("account")).unwrap();
        std::fs::write(dir.join("account").join("account.json"), "{ не json").unwrap();
        let store = open(&dir);
        assert!(store.known().is_empty());
        let names = files::names(&dir.join("account"));
        assert_eq!(names.len(), 1);
        assert!(names[0].starts_with("account.json.bad-"), "{names:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
