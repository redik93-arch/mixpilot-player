//! Вход через MChat по коду.
//!
//! Программа просит у сайта пару кодов и показывает короткий: QR и восемь цифр. Человек открывает
//! страницу подтверждения там, где он уже вошёл в MChat (обычно это его телефон), видит имя этого
//! компьютера и нажимает «Подключить». Программа всё это время спрашивает сайт длинным кодом и
//! после подтверждения получает токен на пару «человек и этот компьютер». Ни пароль, ни сессия
//! MChat на компьютер не попадают, а длинный код и токен не попадают на экран.
//!
//! Здесь только разговор с сайтом. Людей и токены хранит [`crate::account`].

use crate::account::{is_token, LinkError, Store};
use crate::api::{Api, Reply, ReplyKind, Request};
use crate::log::Log;
use crate::{files, lock, text, Event, Events, Wake, APP_NAME};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Что показывает экран входа.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Link {
    /// Входа никто не просил.
    #[default]
    Idle,
    /// Просим код у сайта.
    Starting,
    /// Код на экране, ждём решения человека.
    Waiting {
        /// Восемь цифр для показа: «1234-5678».
        code: String,
        /// Адрес для QR: страница подтверждения с этим кодом.
        url: String,
        /// Адрес, где код вводят руками.
        manual_url: String,
        /// Когда код истечёт, миллисекунды от 1970 года.
        expires_at: i64,
        /// Связь пропала: код живёт, программа пробует ещё.
        offline: bool,
    },
    /// На сайте нажали «Это не я».
    Denied,
    /// Код истёк или уже использован.
    Expired,
    /// Раздел «Обучение» в MChat этому человеку закрыт.
    Closed,
    /// Не вышло: слова для человека.
    Failed(String),
}

/// Чем кончилась проверка токена.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verify {
    /// Действует.
    Good,
    /// Сайт его не принял: компьютер отключили. Токен убран.
    Revoked,
    /// Раздел «Обучение» человеку закрыт.
    Closed,
    /// До сайта не достучались: ничего не меняем, заниматься можно и без интернета.
    Unknown,
}

/// Сроки входа: в проверках они короче.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Сколько секунд сайт держит один опрос, если решения ещё нет.
    pub poll_wait_s: u64,
    /// Пауза перед повтором, когда до сайта не достучаться.
    pub retry: Duration,
    /// Как часто один и тот же токен проверяется заново.
    pub verify_every: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            poll_wait_s: 20,
            retry: Duration::from_secs(3),
            verify_every: Duration::from_secs(600),
        }
    }
}

#[derive(Default)]
struct State {
    link: Link,
    /// Номер попытки: отмена и новый код делают прежний опрос ничьим.
    run: u64,
    verified_at: HashMap<String, i64>,
}

pub struct SignIn {
    api: Arc<Api>,
    store: Arc<Mutex<Store>>,
    log: Arc<Log>,
    /// Имя этого компьютера: его человек видит на странице подтверждения.
    device: String,
    timing: Timing,
    state: Mutex<State>,
    wake: Wake,
    events: Events,
}

/// Длинный код от сайта.
fn is_device_code(text: &str) -> bool {
    (16..=200).contains(&text.len()) && text.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// Короткий код: цифры.
fn is_user_code(text: &str) -> bool {
    (6..=12).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit())
}

/// Код для показа: «1234-5678».
fn shown_code(code: &str) -> String {
    if code.len() == 8 {
        format!("{}-{}", &code[..4], &code[4..])
    } else {
        code.to_string()
    }
}

const NO_LINK: &str = "Нет связи с MChat. Проверьте интернет на этом компьютере и попробуйте ещё раз.";
const UNCLEAR: &str = "MChat ответил непонятно. Обновите MixPilot Studio или попробуйте позже.";

impl SignIn {
    pub fn new(
        api: Arc<Api>,
        store: Arc<Mutex<Store>>,
        log: Arc<Log>,
        device: &str,
        timing: Timing,
        wake: Wake,
        events: Events,
    ) -> Arc<SignIn> {
        let device = match text::one_line(device, 80) {
            name if name.is_empty() => "Компьютер с MixPilot Studio".to_string(),
            name => name,
        };
        Arc::new(SignIn {
            api,
            store,
            log,
            device,
            timing,
            state: Mutex::new(State::default()),
            wake,
            events,
        })
    }

    pub fn link(&self) -> Link {
        lock(&self.state).link.clone()
    }

    fn set(&self, link: Link) {
        lock(&self.state).link = link;
        (self.wake)();
    }

    /// Поставить состояние, если попытка `run` ещё та же.
    fn set_for(&self, run: u64, link: Link) -> bool {
        {
            let mut state = lock(&self.state);
            if state.run != run {
                return false;
            }
            state.link = link;
        }
        (self.wake)();
        true
    }

    fn is_current(&self, run: u64) -> bool {
        lock(&self.state).run == run
    }

    /// «Войти через MChat»: попросить код и ждать решения человека. Код уже на экране и ещё
    /// живёт — остаётся он.
    pub async fn start(self: Arc<Self>) {
        let run = {
            let mut state = lock(&self.state);
            match &state.link {
                Link::Starting => return,
                Link::Waiting { expires_at, .. } if files::now_ms() < expires_at - 5000 => return,
                _ => {}
            }
            state.run += 1;
            state.link = Link::Starting;
            state.run
        };
        (self.wake)();
        let Some(site) = self.api.site().map(String::from) else {
            self.set_for(
                run,
                Link::Failed("Вход выключен: в настройках не задан адрес MChat.".into()),
            );
            return;
        };
        let reply = self
            .api
            .send(
                Request::post("link/start")
                    .json(json!({
                        "installId": self.api.install_id(),
                        "deviceName": self.device,
                        "app": APP_NAME,
                        "appVersion": self.api.version(),
                    }))
                    .timeout(Duration::from_secs(15)),
            )
            .await;
        let field = |name: &str| reply.data.get(name).and_then(Value::as_str);
        let codes = (
            field("deviceCode").filter(|code| is_device_code(code)),
            field("userCode").filter(|code| is_user_code(code)),
        );
        let (true, (Some(device_code), Some(user_code))) = (reply.ok(), codes) else {
            let why = match reply.kind {
                ReplyKind::Ok => UNCLEAR.to_string(),
                ReplyKind::Offline => NO_LINK.to_string(),
                _ => format!("MChat не выдал код ({}).", reply.error),
            };
            self.log
                .say(&format!("вход: код не получен — {why} {}", reply.error));
            self.set_for(run, Link::Failed(why));
            return;
        };
        let ttl_s = reply
            .data
            .get("expiresIn")
            .and_then(Value::as_f64)
            .filter(|seconds| *seconds > 0.0)
            .map_or(600.0, |seconds| seconds.min(3600.0));
        let expires_at = files::now_ms() + (ttl_s * 1000.0) as i64;
        let shown = match text::line(reply.data.get("userCodeText"), 20) {
            code if code.is_empty() => shown_code(user_code),
            code => code,
        };
        let link = Link::Waiting {
            code: shown,
            url: text::web_address(reply.data.get("verifyUrl"))
                .unwrap_or_else(|| format!("{site}/link/{user_code}")),
            manual_url: text::web_address(reply.data.get("manualUrl"))
                .unwrap_or_else(|| format!("{site}/link")),
            expires_at,
            offline: false,
        };
        let device_code = device_code.to_string();
        // пока ждали ответа, вход могли отменить
        if self.set_for(run, link) {
            self.log.say("вход: код выдан, жду подтверждения на сайте");
            self.poll(run, device_code, expires_at).await;
        }
    }

    /// Убрать код с экрана: человек передумал.
    pub fn cancel(&self) {
        {
            let mut state = lock(&self.state);
            if state.link == Link::Idle {
                return;
            }
            state.run += 1;
            state.link = Link::Idle;
        }
        (self.wake)();
    }

    fn set_offline(&self, run: u64, now_offline: bool) {
        {
            let mut state = lock(&self.state);
            if state.run != run {
                return;
            }
            match &mut state.link {
                Link::Waiting { offline, .. } if *offline != now_offline => *offline = now_offline,
                _ => return,
            }
        }
        (self.wake)();
    }

    /// Ждать решения: сайт держит каждый запрос и отвечает сразу, как только решение есть.
    async fn poll(&self, run: u64, device_code: String, expires_at: i64) {
        while self.is_current(run) {
            if files::now_ms() >= expires_at {
                self.set_for(run, Link::Expired);
                return;
            }
            let began = files::now_ms();
            let reply = self
                .api
                .send(
                    Request::post("link/poll")
                        .json(json!({ "deviceCode": device_code, "wait": self.timing.poll_wait_s }))
                        .timeout(Duration::from_secs(self.timing.poll_wait_s + 15)),
                )
                .await;
            let status = reply
                .data
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !self.is_current(run) {
                // вход отменили, а человек успел подтвердить: выданный токен гасим на сайте
                if status == "approved" {
                    self.unlink_quietly(&reply.data).await;
                }
                return;
            }
            match reply.kind {
                ReplyKind::Offline | ReplyKind::Later => {
                    self.set_offline(run, true);
                    tokio::time::sleep(self.timing.retry).await;
                    continue;
                }
                ReplyKind::Ok => {}
                _ => {
                    self.log.say(&format!("вход: {}", reply.error));
                    self.set_for(run, Link::Failed(format!("MChat отказал ({}).", reply.error)));
                    return;
                }
            }
            match status {
                "pending" => {
                    self.set_offline(run, false);
                    // сайт ответил сразу — спрашиваем не чаще раза в секунду
                    let rest = 1000 - (files::now_ms() - began);
                    if rest > 0 && self.timing.poll_wait_s > 0 {
                        tokio::time::sleep(Duration::from_millis(rest as u64)).await;
                    } else if self.timing.poll_wait_s == 0 {
                        tokio::time::sleep(self.timing.retry).await;
                    }
                }
                "approved" => {
                    self.approved(run, &reply).await;
                    return;
                }
                "denied" => {
                    self.log.say("вход: на сайте нажали «Это не я»");
                    self.set_for(run, Link::Denied);
                    return;
                }
                "closed" => {
                    self.log.say("вход: раздел «Обучение» этому человеку закрыт");
                    self.set_for(run, Link::Closed);
                    return;
                }
                _ => {
                    self.set_for(run, Link::Expired);
                    return;
                }
            }
        }
    }

    /// Человек подтвердил вход: запомнить его и токен.
    async fn approved(&self, run: u64, reply: &Reply) {
        let token = reply
            .data
            .get("token")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let device_id = reply
            .data
            .get("device")
            .and_then(|device| device.get("id"))
            .and_then(Value::as_str);
        let user = reply.data.get("user").cloned().unwrap_or(Value::Null);
        let linked = lock(&self.store).link(&user, device_id, token);
        match linked {
            Ok(person) => {
                self.log
                    .say(&format!("вход: на компьютере {}", person.display_name));
                self.set_for(run, Link::Idle);
                // токен только что выдан; спрашиваем ради заданий из курсов
                self.verify(&person.user_id).await;
            }
            Err(why) => {
                // вход не сохранён, выданный токен не нужен
                self.unlink_quietly(&reply.data).await;
                let words = match &why {
                    LinkError::Unclear => UNCLEAR.to_string(),
                    LinkError::Disk(disk) => format!(
                        "Вход подтверждён, но сохранить его на этом компьютере не вышло ({disk}). Попробуйте ещё раз."
                    ),
                };
                self.log.say(&format!("вход: не сохранён — {why:?}"));
                self.set_for(run, Link::Failed(words));
            }
        }
    }

    async fn unlink_quietly(&self, data: &Value) {
        let token = data.get("token").and_then(Value::as_str).unwrap_or_default();
        if is_token(token) {
            self.unlink(token.to_string()).await;
        }
    }

    async fn unlink(&self, token: String) -> Reply {
        self.api
            .send(
                Request::post("unlink")
                    .token(Some(token))
                    .timeout(Duration::from_secs(10)),
            )
            .await
    }

    /// Спросить у сайта, действует ли токен человека. Заодно обновляются имя и задания из курсов.
    pub async fn verify(&self, user_id: &str) -> Verify {
        let Some(token) = lock(&self.store).token(user_id) else {
            return Verify::Revoked;
        };
        if self.api.site().is_none() {
            return Verify::Unknown;
        }
        lock(&self.state)
            .verified_at
            .insert(user_id.to_string(), files::now_ms());
        // с заданиями из курсов ответ длиннее обычного
        let reply = self
            .api
            .send(
                Request::get("me")
                    .token(Some(token.clone()))
                    .timeout(Duration::from_secs(15))
                    .reply_max(512 * 1024),
            )
            .await;
        let outcome = match reply.kind {
            ReplyKind::Ok => {
                if let Some(user) = reply.data.get("user").filter(|user| user.is_object()) {
                    lock(&self.store).rename(user_id, user);
                }
                let _ = self.events.send(Event::Me {
                    user_id: user_id.to_string(),
                    data: reply.data.clone(),
                });
                Verify::Good
            }
            ReplyKind::Auth => {
                // пока шёл запрос, человек мог войти заново: убираем только проверенный токен
                let mut store = lock(&self.store);
                if store.token(user_id).as_deref() == Some(token.as_str()) {
                    self.log
                        .say("вход: сайт больше не принимает токен этого компьютера");
                    store.drop_token(user_id);
                }
                Verify::Revoked
            }
            ReplyKind::Reject if reply.status == Some(403) => Verify::Closed,
            _ => Verify::Unknown,
        };
        (self.wake)();
        outcome
    }

    /// То же, но не чаще, чем раз в несколько минут на человека. `None` — проверяли недавно.
    pub async fn verify_if_stale(&self, user_id: &str) -> Option<Verify> {
        let last = lock(&self.state)
            .verified_at
            .get(user_id)
            .copied()
            .unwrap_or_default();
        if files::now_ms() - last < self.timing.verify_every.as_millis() as i64 {
            return None;
        }
        Some(self.verify(user_id).await)
    }

    /// Убрать человека с этого компьютера: отключить компьютер на сайте и забыть токен здесь.
    /// `false` — до сайта не достучались: токена здесь уже нет, но в MChat компьютер остался в
    /// списке устройств.
    pub async fn forget(&self, user_id: &str) -> bool {
        let token = lock(&self.store).token(user_id);
        let mut unlinked = true;
        if let Some(token) = token {
            let reply = self.unlink(token).await;
            // 401 — сайт этот токен уже не знает: компьютер отключён и так
            unlinked = matches!(reply.kind, ReplyKind::Ok | ReplyKind::Auth);
            if !unlinked {
                self.log.say(&format!(
                    "вход: компьютер не отключён на сайте ({}), токен отсюда убран",
                    reply.error
                ));
            }
        }
        lock(&self.store).forget(user_id);
        lock(&self.state).verified_at.remove(user_id);
        (self.wake)();
        unlinked
    }

    /// Вход не начат и не идёт: сбросить сообщение прошлой попытки.
    pub fn clear(&self) {
        let waiting = matches!(self.link(), Link::Starting | Link::Waiting { .. });
        if !waiting {
            self.set(Link::Idle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_from_the_site_are_checked() {
        assert!(is_user_code("10000001"));
        assert!(!is_user_code("1234a678"));
        assert!(!is_user_code("12345"));
        assert!(is_device_code(&"x".repeat(16)));
        assert!(!is_device_code("коротко"));
        assert!(!is_device_code(&"я".repeat(20)));
        assert_eq!(shown_code("12345678"), "1234-5678");
        assert_eq!(shown_code("123456"), "123456");
    }
}
