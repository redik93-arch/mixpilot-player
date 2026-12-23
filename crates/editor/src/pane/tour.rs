//! Урок подсказками (`view: tour`): знакомство с окном самого редактора.
//!
//! Панели урока справа нет. Объяснения шага (картинки с подписями) всплывают по одному у того
//! места окна, о котором говорят (поле `anchor`), а остальное окно на это время притемнено.
//! Потом у места шага всплывает задание с живыми проверками: окно уже не темнеет, ученик
//! работает в нём, а подсказка следит за проверками. Первый экран урока и его итог — карточкой
//! посреди окна.
//!
//! Подсказка нажатий не перехватывает нигде, кроме себя самой: притемнение только нарисовано,
//! и всё окно под ним работает. Стоит она как окно: окна, открытые после неё (теория, эффекты,
//! параметры проекта), встают поверх, а меню и вопросы окна поверх всегда.

use super::{
    body, dim, finish_footer, primary, project_note, small, status_text, Pane, PaneAction, TourShown,
};
use crate::anchor;
use crate::ask::Place;
use crate::editor::Editor;
use crate::lesson::{LessonRun, Stage};
use crate::{markdown, theme};
use egui::{
    pos2, vec2, Align, Align2, Area, Button, Color32, Context, CornerRadius, Frame, Id, LayerId, Layout,
    Margin, Order, Painter, Rangef, Rect, RichText, Role, ScrollArea, Shadow, Shape, Stroke, StrokeKind, Ui,
    Vec2, WidgetInfo,
};
use mixpilot_editor_lesson::session::{LessonSession, QuizState, Regime};

/// Ширина подсказки при обычном размере текста урока.
const BUBBLE_WIDTH: f32 = 340.0;
/// Ширина карточки урока: первого экрана и итога.
const CARD_WIDTH: f32 = 430.0;
/// Зазор между подсказкой и местом окна: в нём стоит стрелка.
const GAP: f32 = 16.0;
/// Отступ подсказки от краёв окна.
const MARGIN: f32 = 10.0;
/// Чем притемнено окно вокруг места, о котором объяснение. Тёмное окно притемнено сильнее:
/// притемнение должно быть заметным, чтобы место выделялось.
fn veil() -> Color32 {
    if theme::is_light() {
        Color32::from_black_alpha(110)
    } else {
        Color32::from_black_alpha(165)
    }
}

/// Фон подсказки: светлее окна, чтобы она читалась поверх него.
fn fill() -> Color32 {
    theme::bar()
}

/// С какой стороны места окна стоит подсказка.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Below,
    Above,
    Right,
    Left,
    /// Место во всё окно (вся лента): подсказка в его углу.
    Inside,
    /// Места нет: подсказка посреди окна.
    Middle,
}

impl Pane {
    /// Урок подсказками: на этом кадре подсказки нет, потому что окно о чём-то спрашивает.
    pub(crate) fn tour_skipped(&mut self) {
        self.tour_shown = None;
    }

    /// Урок подсказками: подсказка шага у его места окна или карточка урока посреди окна.
    /// Возвращает, что нажали.
    pub fn tour(&mut self, ctx: &Context, run: &LessonRun, editor: &Editor) -> Vec<PaneAction> {
        let mut actions = Vec::new();
        let k = self.text.0;
        self.tour_shown = None;
        match run.stage() {
            Stage::Ready => {
                card(ctx, k, "lesson-tour-start", |ui| {
                    self.head(ui, run);
                    let height = (ctx.content_rect().height() * 0.75).round();
                    ScrollArea::vertical()
                        .max_height(height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| self.ready(ui, run, &mut actions));
                });
            }
            Stage::Running => {
                if let Some(session) = run.session() {
                    self.tour_step(ctx, run, session, editor, &mut actions);
                }
            }
            Stage::Finished => {
                let Some(session) = run.session() else {
                    return actions;
                };
                let total = session.quiz().map_or(0, QuizState::total);
                if self.quiz_answers.len() != total {
                    self.quiz_answers = vec![None; total];
                }
                card(ctx, k, "lesson-tour-finish", |ui| {
                    self.head(ui, run);
                    let height = (ctx.content_rect().height() * 0.7).round();
                    ScrollArea::vertical()
                        .max_height(height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| self.finished(ui, run, session, &mut actions));
                    ui.separator();
                    finish_footer(ui, run, self.home, &mut actions);
                });
            }
        }
        actions
    }

    /// Шаг урока: объяснения по одному, потом задание. Каждое — подсказкой у своего места окна.
    fn tour_step(
        &mut self,
        ctx: &Context,
        run: &LessonRun,
        session: &LessonSession,
        editor: &Editor,
        actions: &mut Vec<PaneAction>,
    ) {
        // ответы ИИ, пришедшие с прошлого кадра, — и у подсказок, которых сейчас не видно
        self.chats.poll();
        if self.step != Some(session.active()) {
            // новый шаг: с первого объяснения, подсказка снова на виду, мини-тест закрыт
            self.step = Some(session.active());
            self.tour_at = 0;
            self.tour_hidden = false;
            self.quiz_open = false;
            self.quiz_fresh = false;
            self.hints_seen = session.step().hints_shown.len();
            self.step_answers = vec![None; session.step().quiz.as_ref().map_or(0, QuizState::total)];
        }
        let step = session.step();
        self.tour_at = self.tour_at.min(step.slides.len());
        let explaining = self.tour_at < step.slides.len();
        if !explaining && !session.task_open() {
            // объяснения кончились, появилось задание: шагу засчитывается то, что сделано с этой
            // минуты, а не то, что ученик пробовал, пока читал объяснения
            actions.push(PaneAction::OpenTask);
        }
        let place = if explaining {
            step.slides[self.tour_at].anchor
        } else {
            step.anchor
        };
        let target = place.and_then(|place| anchor::find(ctx, place));
        if self.tour_hidden {
            self.tour_pill(ctx, session);
            return;
        }
        let screen = ctx.content_rect();
        if explaining {
            spotlight(ctx, screen, target);
        }
        let k = self.text.0;
        let width = (BUBBLE_WIDTH * k)
            .round()
            .clamp(200.0, screen.width() - 2.0 * MARGIN - 30.0);
        let id = Id::unique("lesson-tour-bubble");
        // размер подсказки с прошлого кадра: по нему она встаёт, не заходя на место окна
        let size = ctx
            .memory(|memory| memory.area_rect(id))
            .map_or(vec2(width + 30.0, 240.0), |rect| rect.size());
        let (rect, side) = bubble_rect(target, size, screen);
        // подсказка над местом растёт вверх, остальные вниз: новая подсказка или мини-тест не
        // наезжают на место, о котором речь
        let (pivot, at) = match side {
            Side::Above => (Align2::LEFT_BOTTOM, rect.left_bottom()),
            _ => (Align2::LEFT_TOP, rect.left_top()),
        };
        // «Задать вопрос ИИ» внизу подсказки: на экзамене ИИ не подсказывает
        let asks = self.chats.on() && session.regime() != Regime::Exam;
        // окошку вопроса нужно место: текст подсказки тогда ниже
        let body_height = (screen.height() * if asks { 0.4 } else { 0.55 }).round();
        let talk_height = (screen.height() * 0.32).round();
        if let Some(target) = target {
            // рамка места — на слое подсказки, но раньше неё: над окном, а под самой подсказкой.
            // Когда рядом с местом подсказке не уместиться и она ложится на него, рамка не
            // перечёркивает её текст
            ring(&ctx.layer_painter(LayerId::new(Order::Middle, id)), target);
        }
        let shown = Area::new(id)
            .order(Order::Middle)
            .pivot(pivot)
            .fixed_pos(at)
            .constrain(false)
            .show(ctx, |ui| {
                frame().show(ui, |ui| {
                    ui.set_width(width);
                    grow_up_to(ui, screen);
                    theme::enlarge(ui.style_mut(), k);
                    self.bubble_head(ui, session);
                    ScrollArea::vertical()
                        .id_salt("lesson-tour-body")
                        .max_height(body_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            if explaining {
                                self.slide_body(ui, run, session);
                            } else {
                                self.task_body(ui, run, session, actions);
                            }
                        });
                    ui.add_space(4.0);
                    if explaining {
                        self.slide_footer(ui, session, actions);
                    } else {
                        self.task_footer(ui, run, session, editor, actions);
                    }
                    if asks {
                        ui.add_space(6.0);
                        ui.separator();
                        self.ask_box(ui, run, session, talk_height);
                    }
                });
            });
        if let Some(target) = target {
            let painter = ctx.layer_painter(shown.response.layer_id);
            arrow(&painter, shown.response.rect, target, side);
        }
        self.tour_shown = Some(TourShown {
            bubble: shown.response.rect,
            place: target,
            dimmed: explaining,
        });
    }

    /// Верх подсказки: номер шага, размер текста, «Скрыть» и название шага.
    fn bubble_head(&mut self, ui: &mut Ui, session: &LessonSession) {
        ui.horizontal(|ui| {
            let mut where_ = format!("Шаг {} из {}", session.active() + 1, session.steps().len());
            if session.regime() != Regime::Learn {
                where_ = format!("{where_} · {}", session.regime().title());
            }
            ui.label(dim(where_));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let hide = ui
                    .add(Button::new(RichText::new("Скрыть").small()))
                    .on_hover_text("Убрать подсказку, чтобы не мешала. Вернуть её — кнопкой внизу окна");
                hide.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Скрыть подсказку"));
                if hide.clicked() {
                    self.tour_hidden = true;
                }
                self.text_buttons(ui);
            });
        });
        ui.add_space(2.0);
        ui.label(RichText::new(&session.step().title).font(theme::strong((body(ui) * 1.2).round())));
        ui.add_space(2.0);
    }

    /// Объяснение: схема, если она есть, и подпись.
    fn slide_body(&mut self, ui: &mut Ui, run: &LessonRun, session: &LessonSession) {
        let slide = &session.step().slides[self.tour_at];
        if let Some(image) = &slide.image {
            let tallest = (ui.ctx().content_rect().height() * 0.3).round();
            self.slide_picture(ui, run.lesson(), image, tallest);
        }
        markdown::show(ui, &slide.text);
    }

    /// Низ объяснения: «Назад», номер и «Дальше». После последнего объяснения «Дальше» ведёт к
    /// заданию, а если задания у шага нет, — к следующему шагу.
    fn slide_footer(&mut self, ui: &mut Ui, session: &LessonSession, actions: &mut Vec<PaneAction>) {
        let step = session.step();
        let total = step.slides.len();
        let last_slide = self.tour_at + 1 >= total;
        let task = has_task(session);
        let last_step = session.active() + 1 == session.steps().len();
        ui.horizontal(|ui| {
            if self.tour_at > 0 && ui.button("Назад").clicked() {
                self.tour_at -= 1;
            }
            if total > 1 {
                // «Подсказка», а не просто номер: рядом с «Шаг 1 из 14» вверху голые «3 из 8» читались
                // как второй, несогласный номер шага
                ui.label(dim(format!("Подсказка {} из {}", self.tour_at + 1, total)));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let finishes = last_slide && !task;
                let label = if finishes && last_step {
                    "Закончить урок"
                } else {
                    "Дальше"
                };
                // шаг без задания закрывается здесь: в «Обучении» — когда нечего проверять
                let enabled = !finishes || session.can_advance();
                let next = ui
                    .add_enabled(enabled, primary(label))
                    .on_disabled_hover_text("Сначала выполни обязательные проверки шага.");
                if next.clicked() {
                    if finishes {
                        actions.push(PaneAction::Next);
                    } else {
                        self.tour_at += 1;
                    }
                }
            });
        });
    }

    /// Задание шага: текст, проверки, подсказки, мини-тест.
    fn task_body(
        &mut self,
        ui: &mut Ui,
        run: &LessonRun,
        session: &LessonSession,
        actions: &mut Vec<PaneAction>,
    ) {
        let step = session.step();
        project_note(ui, session, actions);
        if !step.text.trim().is_empty() {
            markdown::show(ui, &step.text);
        }
        self.task_blocks(ui, run, session, actions);
    }

    /// Низ задания: кнопки шага, а под ними объяснение заново, теория и «Закончить раньше…».
    fn task_footer(
        &mut self,
        ui: &mut Ui,
        run: &LessonRun,
        session: &LessonSession,
        editor: &Editor,
        actions: &mut Vec<PaneAction>,
    ) {
        let step = session.step();
        let exam = session.regime() == Regime::Exam;
        let checks = session.checks_of(&step.id).next().is_some();
        self.step_buttons(ui, run, session, editor, actions, checks);
        let last = session.active() + 1 == session.steps().len();
        let theory = step.theory.clone().filter(|_| !exam);
        if step.slides.is_empty() && theory.is_none() && last {
            return;
        }
        ui.horizontal(|ui| {
            if !step.slides.is_empty() && ui.link(small("Объяснение ещё раз")).clicked() {
                self.tour_at = 0;
            }
            if let Some(file) = &theory {
                if ui.link(small("Теория шага")).clicked() {
                    self.open_theory(run, file);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if !last && ui.link(small("Закончить раньше…")).clicked() {
                    actions.push(PaneAction::Finish);
                }
            });
        });
    }

    /// «Задать вопрос ИИ» у подсказки, что сейчас на виду: у объяснения или у задания. Кнопки
    /// внизу подсказки могли её только что перелистнуть: подсказка берётся заново.
    fn ask_box(&mut self, ui: &mut Ui, run: &LessonRun, session: &LessonSession, talk_height: f32) {
        let step = session.step();
        let slide = (self.tour_at < step.slides.len()).then_some(self.tour_at);
        let text = match slide {
            Some(at) => step.slides[at].text.clone(),
            None => task_text(session),
        };
        let lesson = run.lesson();
        let place = Place {
            lesson_id: &lesson.id,
            lesson_title: &lesson.title,
            hint_title: &step.title,
            hint_text: &text,
        };
        self.chats.show(ui, (session.active(), slide), place, talk_height);
    }

    /// Убранная подсказка: строка с номером шага и кнопкой, которая её возвращает. Стоит в
    /// правом нижнем углу ленты.
    fn tour_pill(&mut self, ctx: &Context, session: &LessonSession) {
        let screen = ctx.content_rect();
        let corner = anchor::find(ctx, mixpilot_editor_lesson::Anchor::Tracks)
            .unwrap_or(screen)
            .right_bottom()
            - vec2(14.0, 14.0);
        let k = self.text.0;
        Area::new(Id::unique("lesson-tour-pill"))
            .order(Order::Middle)
            .pivot(Align2::RIGHT_BOTTOM)
            .fixed_pos(corner)
            .show(ctx, |ui| {
                frame().show(ui, |ui| {
                    theme::enlarge(ui.style_mut(), k);
                    ui.horizontal(|ui| {
                        ui.label(dim(format!(
                            "Шаг {} из {} · {}",
                            session.active() + 1,
                            session.steps().len(),
                            session.step().title
                        )));
                        if ui.add(primary("Показать подсказку")).clicked() {
                            self.tour_hidden = false;
                        }
                    });
                });
            });
    }
}

/// Задание шага словами для ИИ: его текст и проверки с тем, выполнены ли они.
fn task_text(session: &LessonSession) -> String {
    let step = session.step();
    let mut text = step.text.trim().to_string();
    let checks: Vec<String> = session
        .checks_of(&step.id)
        .filter(|check| !check.message.trim().is_empty())
        .map(|check| format!("- {} ({})", check.message.trim(), status_text(check.status)))
        .collect();
    if !checks.is_empty() {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str("Проверки задания:\n");
        text.push_str(&checks.join("\n"));
    }
    text
}

/// Есть ли у шага задание после объяснений: текст, проверки или мини-тест.
fn has_task(session: &LessonSession) -> bool {
    let step = session.step();
    !step.text.trim().is_empty() || session.checks_of(&step.id).next().is_some() || step.quiz.is_some()
}

/// Рамка подсказки и карточки урока.
fn frame() -> Frame {
    Frame::new()
        .fill(fill())
        .stroke(Stroke::new(1.5, theme::accent()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 12))
        .shadow(Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(120),
        })
}

/// Карточка урока посреди притемнённого окна: первый экран и итог.
fn card(ctx: &Context, k: f32, id: &str, add: impl FnOnce(&mut Ui)) {
    let screen = ctx.content_rect();
    spotlight(ctx, screen, None);
    let width = (CARD_WIDTH * k)
        .round()
        .clamp(260.0, screen.width() - 2.0 * MARGIN - 30.0);
    Area::new(Id::unique(id))
        .order(Order::Middle)
        .pivot(Align2::CENTER_CENTER)
        .fixed_pos(screen.center())
        .constrain_to(screen.shrink(MARGIN))
        .show(ctx, |ui| {
            frame().show(ui, |ui| {
                ui.set_width(width);
                grow_up_to(ui, screen);
                theme::enlarge(ui.style_mut(), k);
                add(ui);
            });
        });
}

/// Дать подсказке или карточке расти по высоте до высоты окна. Иначе egui даёт ей столько
/// места, сколько она занимала на прошлом кадре, и прокрутка в ней не растёт, когда добавились
/// подсказки шага или мини-тест.
fn grow_up_to(ui: &mut Ui, screen: Rect) {
    let margins = frame().total_margin().sum().y;
    ui.set_max_height((screen.height() - 2.0 * MARGIN - margins).max(100.0));
}

/// Притемнить окно вокруг места `target`, а без места — целиком. Только рисунок: нажатия идут в
/// окно как обычно. Рисуется на слое панелей окна, поверх них, но под окнами вроде эффектов и
/// под меню.
fn spotlight(ctx: &Context, screen: Rect, target: Option<Rect>) {
    let painter = ctx.layer_painter(LayerId::background());
    let Some(target) = target else {
        painter.rect_filled(screen, 0.0, veil());
        return;
    };
    let hole = target.expand(4.0).intersect(screen);
    let bands = [
        Rect::from_min_max(screen.min, pos2(screen.max.x, hole.min.y)),
        Rect::from_min_max(pos2(screen.min.x, hole.max.y), screen.max),
        Rect::from_min_max(pos2(screen.min.x, hole.min.y), pos2(hole.min.x, hole.max.y)),
        Rect::from_min_max(pos2(hole.max.x, hole.min.y), pos2(screen.max.x, hole.max.y)),
    ];
    for band in bands {
        if band.is_positive() {
            painter.rect_filled(band, 0.0, veil());
        }
    }
}

/// Рамка вокруг места окна, о котором подсказка. У места во всю ширину окна она заходит внутрь,
/// чтобы были видны все четыре её стороны.
fn ring(painter: &Painter, target: Rect) {
    let rect = target.expand(3.0).intersect(painter.clip_rect().shrink(4.0));
    painter.rect_stroke(
        rect.expand(2.0),
        CornerRadius::same(8),
        Stroke::new(5.0, theme::accent().gamma_multiply(0.3)),
        StrokeKind::Outside,
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(2.0, theme::accent()),
        StrokeKind::Outside,
    );
}

/// Стрелка от подсказки к месту окна.
fn arrow(painter: &Painter, bubble: Rect, target: Rect, side: Side) {
    const HALF: f32 = 9.0;
    const INSET: f32 = 20.0;
    let along_x = |x: f32| x.clamp(bubble.left() + INSET, bubble.right() - INSET);
    let along_y = |y: f32| y.clamp(bubble.top() + INSET, bubble.bottom() - INSET);
    // основание стрелки чуть внутри подсказки: заливка закрывает рамку под ним
    let (a, b, tip) = match side {
        Side::Below => {
            let x = along_x(target.center().x);
            let y = bubble.top() + 1.0;
            (
                pos2(x - HALF, y),
                pos2(x + HALF, y),
                pos2(x.clamp(target.left(), target.right()), target.bottom() + 4.0),
            )
        }
        Side::Above => {
            let x = along_x(target.center().x);
            let y = bubble.bottom() - 1.0;
            (
                pos2(x - HALF, y),
                pos2(x + HALF, y),
                pos2(x.clamp(target.left(), target.right()), target.top() - 4.0),
            )
        }
        Side::Right => {
            let y = along_y(target.center().y);
            let x = bubble.left() + 1.0;
            (
                pos2(x, y - HALF),
                pos2(x, y + HALF),
                pos2(target.right() + 4.0, y.clamp(target.top(), target.bottom())),
            )
        }
        Side::Left => {
            let y = along_y(target.center().y);
            let x = bubble.right() - 1.0;
            (
                pos2(x, y - HALF),
                pos2(x, y + HALF),
                pos2(target.left() - 4.0, y.clamp(target.top(), target.bottom())),
            )
        }
        Side::Inside | Side::Middle => return,
    };
    painter.add(Shape::convex_polygon(vec![a, tip, b], fill(), Stroke::NONE));
    let edge = Stroke::new(1.5, theme::accent());
    painter.line_segment([a, tip], edge);
    painter.line_segment([tip, b], edge);
}

/// Где встаёт подсказка размером `size` у места `target` в окне `screen` и с какой его стороны.
/// Подсказка не заходит на место и не выходит за окно. Сначала пробуется сторона, где места
/// обычно больше: у панелей дорожек слева — справа от них, у нижних частей окна — сверху,
/// у остальных — снизу. Место, рядом с которым подсказке не уместиться, она закрывает своим
/// правым нижним углом.
fn bubble_rect(target: Option<Rect>, size: Vec2, screen: Rect) -> (Rect, Side) {
    let room = screen.shrink(MARGIN);
    let Some(target) = target else {
        return (
            fit(Rect::from_center_size(room.center(), size), room),
            Side::Middle,
        );
    };
    let below = Rect::from_min_size(
        pos2(target.center().x - size.x / 2.0, target.bottom() + GAP),
        size,
    );
    let above = Rect::from_min_size(
        pos2(target.center().x - size.x / 2.0, target.top() - GAP - size.y),
        size,
    );
    let right = Rect::from_min_size(pos2(target.right() + GAP, target.center().y - size.y / 2.0), size);
    let left = Rect::from_min_size(
        pos2(target.left() - GAP - size.x, target.center().y - size.y / 2.0),
        size,
    );
    let narrow_left = target.width() < 320.0 && target.center().x < screen.left() + screen.width() / 3.0;
    let low = target.center().y > screen.top() + screen.height() * 0.6;
    let order = if narrow_left && !low {
        [
            (Side::Right, right),
            (Side::Below, below),
            (Side::Above, above),
            (Side::Left, left),
        ]
    } else if low {
        [
            (Side::Above, above),
            (Side::Right, right),
            (Side::Left, left),
            (Side::Below, below),
        ]
    } else {
        [
            (Side::Below, below),
            (Side::Above, above),
            (Side::Right, right),
            (Side::Left, left),
        ]
    };
    for (side, rect) in order {
        let rect = slide_along(rect, room, side);
        if room.contains_rect(rect) {
            return (rect, side);
        }
    }
    let inside = Rect::from_min_size(target.right_bottom() - size - vec2(16.0, 16.0), size);
    (fit(inside, room), Side::Inside)
}

/// Сдвинуть подсказку вдоль её стороны места, чтобы она не выходила за окно.
fn slide_along(rect: Rect, room: Rect, side: Side) -> Rect {
    match side {
        Side::Below | Side::Above => rect.translate(vec2(overflow(rect.x_range(), room.x_range()), 0.0)),
        Side::Right | Side::Left => rect.translate(vec2(0.0, overflow(rect.y_range(), room.y_range()))),
        Side::Inside | Side::Middle => rect,
    }
}

/// Сдвинуть подсказку внутрь окна, насколько выйдет.
fn fit(rect: Rect, room: Rect) -> Rect {
    rect.translate(vec2(
        overflow(rect.x_range(), room.x_range()),
        overflow(rect.y_range(), room.y_range()),
    ))
}

/// На сколько сдвинуть отрезок `span`, чтобы он лёг в `room`. Длиннее `room` — к его началу.
fn overflow(span: Rangef, room: Rangef) -> f32 {
    if span.span() > room.span() || span.min < room.min {
        room.min - span.min
    } else if span.max > room.max {
        room.max - span.max
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        min: egui::Pos2::new(0.0, 0.0),
        max: egui::Pos2::new(1280.0, 760.0),
    };

    #[test]
    fn a_bubble_never_covers_its_place_and_stays_on_screen() {
        let size = vec2(470.0, 260.0);
        let places = [
            // транспорт внизу, панель первой дорожки слева, линейка сверху, кнопка в углу
            Rect::from_min_size(pos2(8.0, 700.0), vec2(240.0, 30.0)),
            Rect::from_min_size(pos2(0.0, 150.0), vec2(260.0, 104.0)),
            Rect::from_min_size(pos2(260.0, 30.0), vec2(1020.0, 28.0)),
            Rect::from_min_size(pos2(4.0, 32.0), vec2(26.0, 26.0)),
            Rect::from_min_size(pos2(1200.0, 700.0), vec2(72.0, 30.0)),
        ];
        for place in places {
            let (rect, side) = bubble_rect(Some(place), size, SCREEN);
            assert!(SCREEN.shrink(MARGIN).contains_rect(rect), "{place:?}: {rect:?}");
            assert!(!rect.intersects(place), "{place:?} закрыто: {rect:?} ({side:?})");
            assert!(
                !matches!(side, Side::Inside | Side::Middle),
                "{place:?}: {side:?}"
            );
        }
    }

    #[test]
    fn the_bubble_picks_the_side_with_room() {
        let size = vec2(470.0, 260.0);
        let transport = Rect::from_min_size(pos2(8.0, 700.0), vec2(240.0, 30.0));
        assert_eq!(bubble_rect(Some(transport), size, SCREEN).1, Side::Above);
        let header = Rect::from_min_size(pos2(0.0, 150.0), vec2(260.0, 104.0));
        assert_eq!(bubble_rect(Some(header), size, SCREEN).1, Side::Right);
        let ruler = Rect::from_min_size(pos2(260.0, 30.0), vec2(1020.0, 28.0));
        assert_eq!(bubble_rect(Some(ruler), size, SCREEN).1, Side::Below);
    }

    #[test]
    fn a_place_as_big_as_the_window_gets_the_bubble_in_its_corner() {
        let size = vec2(470.0, 260.0);
        let tracks = Rect::from_min_max(pos2(0.0, 120.0), pos2(1280.0, 690.0));
        let (rect, side) = bubble_rect(Some(tracks), size, SCREEN);
        assert_eq!(side, Side::Inside);
        assert!(tracks.contains_rect(rect));
        assert!((rect.right() - (tracks.right() - 16.0)).abs() < 0.5);
        let (rect, side) = bubble_rect(None, size, SCREEN);
        assert_eq!(side, Side::Middle);
        assert!((rect.center() - SCREEN.center()).length() < 0.5);
    }
}
