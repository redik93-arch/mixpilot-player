//! Послушать в уроке курса «Звукоредактор» свой файл и эталон преподавателя, как плееры
//! `<audio>` страницы ученика: кнопка, время и полоса, по которой можно перемотать.
//!
//! Файл скачивается у программы во временную папку и играет тем же плеером, что у MixPilot
//! Studio: проект из одного элемента во всю запись. Звучит одно: второй файл останавливает
//! первый. Без звуковой карты (и в тестах) работает «карта без звука» — время идёт, слышно
//! ничего.

use crate::http::component;
use crate::ribbon::mmss;
use crate::screens::{muted, tinted};
use egui::{vec2, Rect, Sense, Stroke, Ui};
use mixpilot_editor_audio::{Player, SourceBank, WavFile};
use mixpilot_editor_core::model::{Item, ItemId, Source, SourceId, Track, TrackId};
use mixpilot_editor_core::{Project, Time};
use mixpilot_ui::theme;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Что можно послушать.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Clip {
    /// Последний рендер ученика: `at` — когда он сделан, новый рендер — новый файл.
    Result { at: String },
    /// Рендер эталона урока по адресу у программы.
    Reference { path: String },
}

impl Clip {
    /// Адрес у программы.
    pub(crate) fn path(&self) -> String {
        match self {
            Clip::Result { at } => format!("/api/editor/result?v={}", component(at)),
            Clip::Reference { path } => path.clone(),
        }
    }

    /// Куда скачать.
    pub(crate) fn file(&self) -> PathBuf {
        let name = match self {
            Clip::Result { .. } => "result.wav",
            Clip::Reference { .. } => "reference.wav",
        };
        std::env::temp_dir().join("MixPilot").join("listen").join(name)
    }
}

/// Звук в плеере.
struct Loaded {
    clip: Clip,
    length: f64,
}

/// Плеер урока: что скачивается, что звучит.
#[derive(Default)]
pub(crate) struct Listen {
    player: Option<Player>,
    loaded: Option<Loaded>,
    /// Скачивается, чтобы сразу заиграть.
    pub(crate) fetching: Option<Clip>,
    /// Что не вышло и у какого файла.
    error: Option<(Clip, String)>,
}

/// Что попросили у плеера.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Ask {
    /// Играть с начала (или с места `at`, секунды); файла ещё нет — скачать.
    Play(Clip, f64),
    Stop,
}

impl Listen {
    /// Звучит сейчас: какой файл, где и сколько всего.
    fn now(&self) -> Option<(&Clip, f64, f64, bool)> {
        let loaded = self.loaded.as_ref()?;
        let state = self.player.as_ref()?.state();
        Some((
            &loaded.clip,
            state.position.as_secs_f64(),
            loaded.length,
            state.playing,
        ))
    }

    /// Звучит ли что-нибудь: окну тогда нужны кадры, чтобы время шло.
    pub(crate) fn playing(&self) -> bool {
        self.now().is_some_and(|(_, _, _, playing)| playing)
    }

    /// В плеере что-то есть или скачивается.
    pub(crate) fn active(&self) -> bool {
        self.loaded.is_some() || self.fetching.is_some() || self.error.is_some()
    }

    /// Остановить и забыть файлы: урок закончился или сменился.
    pub(crate) fn reset(&mut self) {
        if let Some(player) = &self.player {
            player.stop();
        }
        self.loaded = None;
        self.fetching = None;
        self.error = None;
    }

    /// Доиграло до конца — стоп.
    pub(crate) fn tick(&mut self) {
        if let Some(player) = &self.player {
            if player.state().at_end {
                player.stop();
            }
        }
    }

    /// Нажали кнопку. Возвращает файл, который надо скачать у программы.
    pub(crate) fn ask(&mut self, ask: Ask) -> Option<Clip> {
        match ask {
            Ask::Stop => {
                if let Some(player) = &self.player {
                    player.stop();
                }
                None
            }
            Ask::Play(clip, at) => {
                self.error = None;
                if self.loaded.as_ref().is_some_and(|l| l.clip == clip) {
                    if let Some(player) = &self.player {
                        player.play(Time::from_secs_f64(at));
                    }
                    return None;
                }
                if let Some(player) = &self.player {
                    player.stop();
                }
                self.fetching = Some(clip.clone());
                Some(clip)
            }
        }
    }

    /// Файл скачан (или нет): заиграть.
    pub(crate) fn fetched(&mut self, path: &str, file: Result<PathBuf, String>) {
        let Some(clip) = self.fetching.take_if(|c| c.path() == path) else {
            return;
        };
        let opened = file.and_then(|file| self.load(&file));
        match opened {
            Ok(length) => {
                self.loaded = Some(Loaded { clip, length });
                if let Some(player) = &self.player {
                    player.play(Time::ZERO);
                }
            }
            Err(why) => self.error = Some((clip, why)),
        }
    }

    /// Положить файл в плеер: проект из одного элемента во всю запись. Возвращает длину, секунды.
    fn load(&mut self, file: &Path) -> Result<f64, String> {
        let wav = WavFile::open(file).map_err(|e| format!("файл не читается: {e}"))?;
        let info = wav.info();
        let source = Source {
            id: SourceId(1),
            path: file.to_string_lossy().into_owned(),
            sample_rate: info.sample_rate,
            channels: info.channels,
            frames: info.frames,
        };
        let length = source.duration();
        let mut project = Project::new(info.sample_rate);
        project.sources.push(source);
        project.tracks.push(Arc::new(Track {
            id: TrackId(2),
            name: String::new(),
            gain_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            volume_envelope: Vec::new(),
            fx: Vec::new(),
            items: vec![Item {
                id: ItemId(3),
                source: SourceId(1),
                name: String::new(),
                pos: Time::ZERO,
                len: length,
                offset: Time::ZERO,
                gain_db: 0.0,
                mute: false,
                channels: Default::default(),
                fade_in: Default::default(),
                fade_out: Default::default(),
            }],
        }));
        project.next_id = 4;
        let mut bank = SourceBank::default();
        bank.insert(SourceId(1), Arc::new(wav));
        let player = self.player.get_or_insert_with(Player::open_default);
        player.stop();
        player.set_project(Arc::new(project), bank);
        Ok(length.as_secs_f64())
    }

    /// Строка плеера: подпись, кнопка, время и полоса. Возвращает, что нажали.
    pub(crate) fn row(&self, ui: &mut Ui, title: &str, clip: &Clip) -> Option<Ask> {
        let mut ask = None;
        let now = self.now().filter(|(c, ..)| *c == clip);
        let fetching = self.fetching.as_ref() == Some(clip);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            // подпись слева в колонке одной ширины, чтобы кнопки строк стояли друг под другом
            ui.allocate_ui_with_layout(
                vec2(165.0, 20.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(165.0);
                    ui.label(egui::RichText::new(title).color(theme::text_dim()));
                },
            );
            let playing = now.is_some_and(|(_, _, _, p)| p);
            let button = if playing {
                "■ стоп"
            } else {
                "▶ слушать"
            };
            let hint = if playing {
                "остановить"
            } else {
                "послушать здесь, в окне"
            };
            if ui
                .add_enabled(!fetching, egui::Button::new(button).min_size(vec2(96.0, 0.0)))
                .on_hover_text(hint)
                .clicked()
            {
                ask = Some(if playing {
                    Ask::Stop
                } else {
                    let from = now.map_or(
                        0.0,
                        |(_, pos, length, _)| if pos >= length - 0.05 { 0.0 } else { pos },
                    );
                    Ask::Play(clip.clone(), from)
                });
            }
            if fetching {
                ui.spinner();
                muted(ui, "загружаю…");
                return;
            }
            let (pos, length) = now.map_or((0.0, 0.0), |(_, pos, length, _)| (pos.min(length), length));
            muted(
                ui,
                format!(
                    "{} / {}",
                    mmss(pos),
                    if length > 0.0 { mmss(length) } else { "—".into() }
                ),
            );
            // полоса: где звук, щелчок — перемотать
            let width = (ui.available_width() - 8.0).clamp(80.0, 320.0);
            let (rect, response) = ui.allocate_exact_size(vec2(width, 8.0), Sense::click());
            let painter = ui.painter_at(rect.expand(1.0));
            painter.rect_filled(rect, 4.0, theme::well());
            if length > 0.0 {
                let share = (pos / length).clamp(0.0, 1.0) as f32;
                let done = Rect::from_min_size(rect.min, vec2(rect.width() * share, rect.height()));
                painter.rect_filled(done, 4.0, theme::accent());
            }
            painter.rect_stroke(
                rect,
                4.0,
                Stroke::new(1.0, theme::field_edge()),
                egui::StrokeKind::Inside,
            );
            if response.clicked() && length > 0.0 {
                if let Some(p) = response.interact_pointer_pos() {
                    let share = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
                    ask = Some(Ask::Play(clip.clone(), share * length));
                }
            }
        });
        if let Some((_, why)) = self.error.as_ref().filter(|(c, _)| c == clip) {
            tinted(ui, format!("Не играет: {why}"), theme::error());
        }
        ask
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_render_is_a_new_address() {
        let first = Clip::Result {
            at: "2026-12-08T10:00:00.000Z".into(),
        };
        assert_eq!(first.path(), "/api/editor/result?v=2026-12-08T10%3A00%3A00.000Z");
        let reference = Clip::Reference {
            path: "/media/e1/reference".into(),
        };
        assert_eq!(reference.path(), "/media/e1/reference");
        assert_ne!(first.file(), reference.file());
    }
}
