//! Автосохранение: копия проекта, пока в нём есть несохранённые правки, и возвращение этой копии
//! после сбоя — без окна и в окне.

mod common;

use common::window::{click, key, settle, window, Window};
use common::{editor, scratch, tone, RATE};
use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use mixpilot_editor::autosave::{copy_of, Autosave, Leftover};
use mixpilot_editor::editor::{Editor, NoticeKind};
use mixpilot_editor_core::{file, Action, Project, Time};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const MINUTE: Duration = Duration::from_secs(60);

fn mark(editor: &mut Editor, seconds: f64) {
    editor.apply(Action::AddMarker {
        pos: Time::from_secs_f64(seconds),
        name: format!("метка {seconds}"),
    });
}

fn notice(editor: &Editor) -> (NoticeKind, String) {
    let notice = editor.notice().expect("редактор что-то сообщил");
    (notice.kind, notice.text.clone())
}

fn loaded(path: &Path) -> Project {
    file::load(path).expect("копия читается как проект")
}

/// Поставить файлу время последней записи.
fn set_modified(path: &Path, time: SystemTime) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

/// Тот же путь от папки, где запущены тесты, как его пишут в командной строке.
fn relative(path: &Path) -> PathBuf {
    let here = std::env::current_dir().unwrap();
    let common = here
        .components()
        .zip(path.components())
        .take_while(|(a, b)| a == b)
        .count();
    assert!(common > 0, "{} и {}", here.display(), path.display());
    let mut relative: PathBuf = here.components().skip(common).map(|_| "..").collect();
    relative.extend(path.components().skip(common));
    assert!(relative.is_relative(), "{}", relative.display());
    relative
}

/// Файлы в папке, по именам.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Редактор с записью в сохранённом проекте `песня.mixproj` и автосохранением раз в минуту.
fn saved_project(dir: &Path) -> (Editor, PathBuf) {
    let wav = dir.join("голос.wav");
    tone(&wav, RATE, 1, 1.0);
    let (mut editor, _card) = editor();
    editor.import_files(&[wav]);
    let project = dir.join("песня.mixproj");
    assert!(editor.save_as(&project));
    editor.set_autosave(Autosave::new(Some(dir.join("копии")), MINUTE));
    (editor, project)
}

/// Редактор с записью в проекте без файла; копии таких проектов — в `copies`.
fn unsaved_project(dir: &Path, copies: &Path) -> Editor {
    let wav = dir.join("голос.wav");
    tone(&wav, RATE, 1, 1.0);
    let (mut editor, _card) = editor();
    editor.set_autosave(Autosave::new(Some(copies.to_path_buf()), MINUTE));
    editor.import_files(&[wav]);
    assert!(editor.session().is_dirty());
    editor
}

/// Довести дело до копии: правка уже есть, прошла минута.
fn write_copy(editor: &mut Editor) -> PathBuf {
    let now = Instant::now();
    editor.autosave_tick(now);
    editor.autosave_tick(now + MINUTE);
    editor.autosave().copy().expect("копия заведена").to_path_buf()
}

#[test]
fn a_copy_is_written_a_minute_after_an_unsaved_change() {
    let dir = scratch("autosave-minute");
    let (mut editor, project) = saved_project(&dir);
    let copy = copy_of(&project);
    let t0 = Instant::now();

    // правок нет: и копии нет
    editor.autosave_tick(t0 + 10 * MINUTE);
    assert!(!copy.exists());

    assert_eq!(editor.autosave().due(), None);

    // первая правка запускает отсчёт: копия появляется через минуту, не раньше
    mark(&mut editor, 0.25);
    editor.autosave_tick(t0);
    assert_eq!(
        editor.autosave().due(),
        Some(t0 + MINUTE),
        "окно проснётся к сроку"
    );
    editor.autosave_tick(t0 + MINUTE - Duration::from_millis(1));
    assert!(!copy.exists());
    assert_eq!(editor.autosave().due(), Some(t0 + MINUTE));
    editor.autosave_tick(t0 + MINUTE);
    assert_eq!(loaded(&copy), *editor.project());
    assert_eq!(editor.autosave().due(), None, "всё записано, будить незачем");
    assert_eq!(editor.autosave().copy(), Some(copy.as_path()));
    assert!(loaded(&project).markers.is_empty(), "файл проекта не тронут");
    assert!(
        !dir.join("песня.mixproj.autosave.bak").exists(),
        "прежние копии не копятся"
    );
    assert_eq!(names(&dir.join("копии")), Vec::<String>::new());

    // проект не менялся: копия не переписывается
    fs::remove_file(&copy).unwrap();
    editor.autosave_tick(t0 + 3 * MINUTE);
    assert!(!copy.exists());

    // правка спустя долгое время ложится в копию сразу
    let later = t0 + 3 * MINUTE;
    mark(&mut editor, 0.5);
    editor.autosave_tick(later);
    assert_eq!(loaded(&copy).markers.len(), 2);
    // а следующая — не раньше, чем через минуту после прошлой копии
    mark(&mut editor, 0.75);
    editor.autosave_tick(later + MINUTE - Duration::from_millis(1));
    assert_eq!(loaded(&copy).markers.len(), 2);
    assert_eq!(editor.autosave().due(), Some(later + MINUTE));
    editor.autosave_tick(later + MINUTE);
    assert_eq!(loaded(&copy), *editor.project());
}

#[test]
fn saving_closing_or_undoing_to_the_file_removes_the_copy() {
    let dir = scratch("autosave-removed");
    let (mut editor, project) = saved_project(&dir);
    let copy = copy_of(&project);

    mark(&mut editor, 0.25);
    write_copy(&mut editor);
    assert!(copy.exists());
    editor.save();
    assert!(!copy.exists(), "после сохранения копия не нужна");
    assert_eq!(editor.autosave().copy(), None);

    // отменили до сохранённого: правок, которых нет в файле, не осталось
    mark(&mut editor, 0.5);
    write_copy(&mut editor);
    editor.undo();
    assert!(!editor.session().is_dirty());
    editor.autosave_tick(Instant::now());
    assert!(!copy.exists());
    assert_eq!(editor.autosave().due(), None);
    // вернули правку: её снова нет в файле, и копия пишется опять
    editor.redo();
    write_copy(&mut editor);
    assert_eq!(loaded(&copy), *editor.project());

    // другой проект: о прежнем уже спросили, копия не нужна
    editor.new_project();
    assert!(!copy.exists());
    mark(&mut editor, 0.5);
    let unsaved = write_copy(&mut editor);
    assert!(editor.open_project(&project));
    assert!(!unsaved.exists());
    assert_eq!(names(&dir.join("копии")), Vec::<String>::new());

    // копия, оставшаяся от прошлого раза, тоже уходит, когда проект сохраняют
    fs::write(&copy, "старое").unwrap();
    mark(&mut editor, 0.5);
    assert!(editor.save_as(&project));
    assert!(!copy.exists());

    // окно закрылось как обычно
    mark(&mut editor, 0.75);
    write_copy(&mut editor);
    editor.discard_copy();
    assert!(!copy.exists());
}

#[test]
fn an_unsaved_project_is_copied_under_a_lock() {
    let dir = scratch("autosave-unsaved");
    let copies = dir.join("копии");
    let mut editor = unsaved_project(&dir, &copies);

    let copy = write_copy(&mut editor);
    assert_eq!(copy.parent(), Some(copies.as_path()));
    assert_eq!(copy.extension().and_then(|e| e.to_str()), Some(file::EXTENSION));
    assert_eq!(loaded(&copy), *editor.project());
    let lock = PathBuf::from(format!("{}.lock", copy.display()));
    assert!(lock.exists());

    // другой редактор, открытый в то же время, чужую копию не трогает
    let (mut other, _card) = common::editor();
    other.set_autosave(Autosave::new(Some(copies.clone()), MINUTE));
    assert_eq!(other.leftovers(), Vec::new());

    // следующие копии того же проекта ложатся туда же
    mark(&mut editor, 0.25);
    editor.autosave_tick(Instant::now() + 5 * MINUTE);
    assert_eq!(editor.autosave().copy(), Some(copy.as_path()));
    assert_eq!(loaded(&copy).markers.len(), 1);
    assert_eq!(names(&copies).len(), 2, "копия и замок");

    // проект сохранили в файл: копия и замок уходят, дальше копия лежит рядом с файлом
    let project = dir.join("сохранили.mixproj");
    assert!(editor.save_as(&project));
    assert_eq!(names(&copies), Vec::<String>::new());
    mark(&mut editor, 0.5);
    let next = write_copy(&mut editor);
    assert_eq!(next, copy_of(&project));

    // без папки копий проект без файла не копируется, и это не ошибка
    let (mut bare, _card) = common::editor();
    bare.set_autosave(Autosave::new(None, MINUTE));
    mark(&mut bare, 0.25);
    let now = Instant::now();
    bare.autosave_tick(now);
    bare.autosave_tick(now + MINUTE);
    assert_eq!(bare.autosave().copy(), None);
    assert_ne!(bare.notice().map(|notice| notice.kind), Some(NoticeKind::Warning));
}

#[test]
fn the_editor_writes_copies_on_its_own() {
    let dir = scratch("autosave-tick");
    let (mut editor, project) = saved_project(&dir);
    editor.set_autosave(Autosave::new(None, Duration::ZERO));
    mark(&mut editor, 0.25);
    editor.tick();
    assert_eq!(loaded(&copy_of(&project)), *editor.project());
}

#[test]
fn without_autosave_nothing_is_written() {
    let dir = scratch("autosave-off");
    let (mut editor, project) = saved_project(&dir);
    // выключили автосохранение: копия прежнего не остаётся
    mark(&mut editor, 0.1);
    write_copy(&mut editor);
    editor.set_autosave(Autosave::off());
    assert!(!copy_of(&project).exists());
    assert!(!editor.autosave().is_on());
    mark(&mut editor, 0.25);
    let now = Instant::now();
    editor.autosave_tick(now);
    editor.autosave_tick(now + 10 * MINUTE);
    assert!(!copy_of(&project).exists());
    assert_eq!(editor.leftovers(), Vec::new());
    assert_eq!(editor.autosave().due(), None);
}

#[test]
fn a_failed_copy_is_reported_once() {
    let dir = scratch("autosave-fails");
    let (mut editor, project) = saved_project(&dir);
    let copy = copy_of(&project);
    // на месте копии папка: файл туда не встанет
    fs::create_dir_all(&copy).unwrap();
    let t0 = Instant::now();
    mark(&mut editor, 0.25);
    editor.autosave_tick(t0);
    editor.autosave_tick(t0 + MINUTE);
    let (kind, text) = notice(&editor);
    assert_eq!(kind, NoticeKind::Warning);
    assert!(
        text.starts_with("Автосохранение не записалось: ") && text.ends_with(". Сохраните проект сами"),
        "{text}"
    );

    // через минуту снова не вышло: об этом уже сказано
    editor.set_auto_crossfade(false);
    let said = notice(&editor);
    mark(&mut editor, 0.5);
    editor.autosave_tick(t0 + 2 * MINUTE);
    assert_eq!(notice(&editor), said);

    // вышло — и о новой неудаче скажут снова
    fs::remove_dir(&copy).unwrap();
    mark(&mut editor, 0.75);
    editor.autosave_tick(t0 + 3 * MINUTE);
    assert_eq!(loaded(&copy).markers.len(), 3);
    fs::remove_file(&copy).unwrap();
    fs::create_dir_all(&copy).unwrap();
    mark(&mut editor, 1.0);
    editor.autosave_tick(t0 + 4 * MINUTE);
    assert_eq!(notice(&editor).0, NoticeKind::Warning);

    // папку для копий проекта без файла не завести: на её месте файл
    let blocked = dir.join("не папка");
    fs::write(&blocked, "").unwrap();
    let mut unsaved = unsaved_project(&dir, &blocked);
    unsaved.autosave_tick(t0);
    unsaved.autosave_tick(t0 + MINUTE);
    let (kind, text) = notice(&unsaved);
    assert_eq!(kind, NoticeKind::Warning);
    assert!(text.contains("не папка"), "{text}");
    assert_eq!(unsaved.autosave().copy(), None);
}

#[test]
fn after_a_crash_the_copy_of_an_unsaved_project_comes_back() {
    let dir = scratch("autosave-crash-unsaved");
    let copies = dir.join("копии");
    let mut crashed = unsaved_project(&dir, &copies);
    mark(&mut crashed, 0.25);
    let copy = write_copy(&mut crashed);
    let was = crashed.project().clone();
    // сбой: редактор пропал, ничего не убрав
    drop(crashed);

    let (mut editor, _card) = editor();
    editor.set_autosave(Autosave::new(Some(copies.clone()), MINUTE));
    let found = editor.leftovers();
    assert_eq!(found.len(), 1);
    let leftover = found[0].clone();
    assert_eq!(
        (leftover.copy.as_path(), leftover.project.as_ref()),
        (copy.as_path(), None)
    );
    let written = fs::metadata(&copy).unwrap().modified().unwrap();
    let written_ms = written
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    assert_eq!(leftover.saved_ms, written_ms);

    editor.fit_pending = false;
    assert!(editor.restore(&leftover));
    assert_eq!(*editor.project(), was);
    assert!(editor.fit_pending, "проект покажется целиком");
    assert!(
        editor.session().is_dirty(),
        "правок из копии нет ни в каком файле"
    );
    assert_eq!(editor.session().file(), None);
    assert_eq!(editor.title(), "Новый проект* — Редактор MixPilot");
    let (kind, text) = notice(&editor);
    assert_eq!(kind, NoticeKind::Info);
    assert!(
        text.starts_with("Восстановлен проект из автосохранения от ")
            && text.ends_with(": сохраните его, чтобы он остался"),
        "{text}"
    );
    // копия теперь этого редактора: третий её не предложит, а следующая копия ляжет в неё же
    assert_eq!(editor.autosave().copy(), Some(copy.as_path()));
    let (mut third, _card) = common::editor();
    third.set_autosave(Autosave::new(Some(copies.clone()), MINUTE));
    assert_eq!(third.leftovers(), Vec::new());
    // а если третий успел увидеть её раньше: проект он откроет, а копию заведёт себе свою
    assert!(third.restore(&leftover));
    assert_eq!(third.autosave().copy(), None);
    let own = write_copy(&mut third);
    assert_ne!(own, copy);
    third.discard_copy();
    mark(&mut editor, 0.5);
    let now = Instant::now();
    editor.autosave_tick(now);
    editor.autosave_tick(now + MINUTE);
    assert_eq!(loaded(&copy).markers.len(), 2);

    // сохранили — копия ушла
    assert!(editor.save_as(&dir.join("вернули.mixproj")));
    assert_eq!(names(&copies), Vec::<String>::new());
}

#[test]
fn several_leftovers_come_newest_first_and_can_be_dropped() {
    let dir = scratch("autosave-leftovers");
    let copies = dir.join("копии");
    let mut paths = Vec::new();
    for marks in 1..=2 {
        let mut crashed = unsaved_project(&dir, &copies);
        for n in 0..marks {
            mark(&mut crashed, 0.1 * f64::from(n + 1));
        }
        paths.push(write_copy(&mut crashed));
        drop(crashed);
    }
    // первая копия старше второй
    let old = SystemTime::now() - Duration::from_secs(3600);
    set_modified(&paths[0], old);
    // посторонние файлы в папке копий — не копии
    fs::write(copies.join("заметка.txt"), "не проект").unwrap();

    let (mut editor, _card) = editor();
    editor.set_autosave(Autosave::new(Some(copies.clone()), MINUTE));
    let found =
        |editor: &Editor| -> Vec<PathBuf> { editor.leftovers().into_iter().map(|l| l.copy).collect() };
    assert_eq!(found(&editor), vec![paths[1].clone(), paths[0].clone()]);
    // записаны в одно время: по именам, чтобы порядок не зависел от того, как их отдаёт папка
    set_modified(&paths[0], fs::metadata(&paths[1]).unwrap().modified().unwrap());
    let mut by_name = paths.clone();
    by_name.sort();
    assert_eq!(found(&editor), by_name);
    set_modified(&paths[0], old);

    let newest = editor.leftovers()[0].clone();
    editor.forget_leftover(&newest);
    assert_eq!(
        notice(&editor),
        (NoticeKind::Info, "Автосохранение удалено".into())
    );
    assert!(!paths[1].exists());
    assert!(!PathBuf::from(format!("{}.lock", paths[1].display())).exists());
    assert_eq!(found(&editor), vec![paths[0].clone()]);
    // замок пропал: копия всё равно брошенная
    fs::remove_file(format!("{}.lock", paths[0].display())).unwrap();
    assert_eq!(editor.leftovers().len(), 1);
}

#[test]
fn a_copy_newer_than_its_project_is_offered_instead_of_the_file() {
    let dir = scratch("autosave-crash-saved");
    let (mut crashed, project) = saved_project(&dir);
    mark(&mut crashed, 0.25);
    let copy = write_copy(&mut crashed);
    let was = crashed.project().clone();
    drop(crashed);

    let (mut editor, _card) = editor();
    let offered = editor.newer_copy(&project).expect("копия новее файла");
    assert_eq!(
        (offered.copy.as_path(), offered.project.as_deref()),
        (copy.as_path(), Some(project.as_path()))
    );
    // путь из командной строки бывает относительным, а файл проекта запоминается полным путём
    let named = editor
        .newer_copy(&relative(&project))
        .and_then(|copy| copy.project)
        .expect("копия новее файла");
    assert!(named.is_absolute(), "{}", named.display());
    assert_eq!(
        fs::canonicalize(named).unwrap(),
        fs::canonicalize(&project).unwrap()
    );
    assert!(editor.restore(&offered));
    assert_eq!(
        names(&dir),
        ["голос.wav", "песня.mixproj", "песня.mixproj.autosave"],
        "у копии проекта с файлом замка нет"
    );
    assert_eq!(
        editor.autosave().copy(),
        Some(copy.as_path()),
        "копия теперь этого редактора"
    );
    assert_eq!(*editor.project(), was);
    assert!(editor.session().is_dirty());
    assert_eq!(editor.session().file(), Some(project.as_path()));
    assert_eq!(editor.title(), "песня* — Редактор MixPilot");
    let text = notice(&editor).1;
    assert!(
        text.starts_with("Открыто автосохранение от ")
            && text.ends_with(": сохраните проект, чтобы правки остались в его файле"),
        "{text}"
    );
    // «Сохранить» пишет правки из копии в файл проекта, и копия уходит
    editor.save();
    assert_eq!(loaded(&project), was);
    assert!(!copy.exists());

    // копия старше файла: проект сохраняли после неё, предлагать нечего
    fs::write(&copy, file::to_text(&was, &dir)).unwrap();
    let old = SystemTime::now() - Duration::from_secs(3600);
    set_modified(&copy, old);
    assert_eq!(editor.newer_copy(&project), None);
    // записана в ту же секунду, что и проект: всё равно новее, ведь сохранение убирает копию
    let saved = fs::metadata(&project).unwrap().modified().unwrap();
    set_modified(&copy, saved);
    assert!(editor.newer_copy(&project).is_some());
    // файла проекта нет: открывать нечего
    let moved = dir.join("унесли.mixproj");
    fs::rename(&project, &moved).unwrap();
    assert_eq!(editor.newer_copy(&project), None);
    fs::rename(&moved, &project).unwrap();
    // копии нет — тем более
    fs::remove_file(&copy).unwrap();
    assert_eq!(editor.newer_copy(&project), None);
    // испорченная копия не открывается и ничего не меняет
    fs::write(&copy, "не проект").unwrap();
    let broken = editor.newer_copy(&project).expect("копия есть и новее");
    let steps = editor.session().serial();
    assert!(!editor.restore(&broken));
    assert_eq!(notice(&editor).0, NoticeKind::Error);
    assert!(notice(&editor).1.starts_with("Автосохранение не открылось. "));
    assert_eq!(editor.session().serial(), steps);
}

// ---- окно

fn open(harness: &mut Window, path: &Path) {
    let ctx = harness.ctx.clone();
    harness.state_mut().open_paths(&[path.to_path_buf()], &ctx);
    harness.run_steps(2);
}

/// Проект, после которого остался сбой: в файле одна запись, в копии ещё маркер.
fn crashed_project(dir: &Path) -> (PathBuf, Project) {
    let (mut crashed, project) = saved_project(dir);
    mark(&mut crashed, 0.25);
    write_copy(&mut crashed);
    let was = crashed.project().clone();
    drop(crashed);
    (project, was)
}

#[test]
fn opening_a_project_with_a_newer_copy_asks_which_to_open() {
    let dir = scratch("autosave-window-project");
    let (project, was) = crashed_project(&dir);
    let (mut harness, _) = window(vec![]);

    // вопрос: клавиши в это время не работают, проект ещё не открыт
    open(&mut harness, &project);
    assert!(harness.state().recovery().is_some());
    assert!(harness
        .query_by_label_contains("У проекта «песня» есть автосохранение от ")
        .is_some());
    key(&mut harness, Modifiers::NONE, Key::M);
    assert!(harness.state().editor.project().markers.is_empty());
    assert!(harness.state().editor.project().is_empty());

    // «Отмена» и Escape не открывают ничего
    click(&mut harness, "Отмена");
    assert_eq!(harness.state().recovery(), None);
    assert!(harness.state().editor.project().is_empty());
    open(&mut harness, &project);
    key(&mut harness, Modifiers::NONE, Key::Escape);
    assert_eq!(harness.state().recovery(), None);
    assert!(harness.state().editor.project().is_empty());

    // «Открыть файл проекта»: открыт файл, копия осталась и предлагается снова
    open(&mut harness, &project);
    click(&mut harness, "Открыть файл проекта");
    settle(&mut harness);
    assert_eq!(harness.state().editor.session().file(), Some(project.as_path()));
    assert!(harness.state().editor.project().markers.is_empty());
    assert!(!harness.state().editor.session().is_dirty());
    assert!(copy_of(&project).exists());

    // «Открыть автосохранение»: открыта копия, несохранённой
    harness.state_mut().editor.new_project();
    open(&mut harness, &project);
    click(&mut harness, "Открыть автосохранение");
    settle(&mut harness);
    assert_eq!(*harness.state().editor.project(), was);
    assert!(harness.state().editor.session().is_dirty());
    assert_eq!(harness.state().editor.title(), "песня* — Редактор MixPilot");
}

#[test]
fn the_window_wakes_up_by_itself_when_a_copy_is_due() {
    let dir = scratch("autosave-window-wake");
    let (mut harness, _) = window(vec![]);
    // какие сроки окно просило у egui: сам он к окну не притронется
    let asked: Arc<Mutex<Vec<Duration>>> = Arc::default();
    let seen = asked.clone();
    harness
        .ctx
        .set_repaint_observer(move |info| seen.lock().unwrap().push(info.delay));
    let long_waits = || -> Vec<Duration> {
        let asked = asked.lock().unwrap();
        asked
            .iter()
            .copied()
            .filter(|delay| *delay > MINUTE / 2)
            .collect()
    };
    let editor = &mut harness.state_mut().editor;
    editor.set_autosave(Autosave::new(Some(dir.join("копии")), MINUTE));

    // правок нет: будить окно незачем
    harness.run_steps(2);
    assert_eq!(long_waits(), Vec::<Duration>::new());

    // правка: окно просит разбудить его через минуту
    key(&mut harness, Modifiers::NONE, Key::M);
    assert!(harness.state().editor.session().is_dirty());
    let waits = long_waits();
    assert!(
        !waits.is_empty() && waits.iter().all(|delay| *delay <= MINUTE),
        "{waits:?}"
    );
}

#[test]
fn a_leftover_unsaved_project_is_offered_at_start() {
    let dir = scratch("autosave-window-start");
    let copies = dir.join("копии");
    let leftover = |dir: &Path| -> (PathBuf, Project) {
        let mut crashed = unsaved_project(dir, &copies);
        let copy = write_copy(&mut crashed);
        let was = crashed.project().clone();
        drop(crashed);
        (copy, was)
    };
    let started = |copies: &Path| -> Window {
        let (mut harness, _) = window(vec![]);
        let editor = &mut harness.state_mut().editor;
        editor.set_autosave(Autosave::new(Some(copies.to_path_buf()), MINUTE));
        harness.state_mut().offer_leftovers();
        harness.run_steps(2);
        harness
    };

    // копий нет — и вопроса нет
    let mut harness = started(&copies);
    assert_eq!(harness.state().recovery(), None);

    // «Не сейчас»: копии остаются до следующего запуска; предлагается самая новая
    let (older, _) = leftover(&dir);
    set_modified(&older, SystemTime::now() - Duration::from_secs(3600));
    let (newest, _) = leftover(&dir);
    harness.state_mut().offer_leftovers();
    harness.run_steps(2);
    assert_eq!(
        harness.state().recovery().map(|l| l.copy.clone()),
        Some(newest.clone())
    );
    assert!(harness
        .query_by_label_contains("Осталось автосохранение от ")
        .is_some());
    click(&mut harness, "Не сейчас");
    assert_eq!(harness.state().recovery(), None);
    assert!(newest.exists() && older.exists());
    assert!(harness.state().editor.project().is_empty());

    // «Удалить его»: удалена самая новая, при следующем запуске предлагается другая
    let mut harness = started(&copies);
    click(&mut harness, "Удалить его");
    assert!(!newest.exists() && older.exists());
    assert!(harness.state().editor.project().is_empty());
    let mut harness = started(&copies);
    assert_eq!(
        harness.state().recovery().map(|l| l.copy.clone()),
        Some(older.clone())
    );

    // «Восстановить»
    click(&mut harness, "Восстановить");
    settle(&mut harness);
    assert_eq!(harness.state().editor.project().item_count(), 1);
    assert!(harness.state().editor.session().is_dirty());
    assert_eq!(harness.state().editor.autosave().copy(), Some(older.as_path()));

    // окно закрыли как обычно (на вопрос о несохранённом ответили): копия ушла
    drop(harness);
    assert_eq!(names(&copies), Vec::<String>::new());
}

#[test]
fn an_old_copy_is_named_with_its_year() {
    let day = 24 * 3_600_000;
    let leftover = Leftover {
        copy: PathBuf::from("/копии/1-2.mixproj"),
        project: None,
        saved_ms: (365 + 15) * day,
    };
    // время копии называется по часам этого компьютера, поэтому число — 15 или 16 января
    let when = leftover.when();
    assert!(when.contains(".01.1971, "), "{when}");
}
