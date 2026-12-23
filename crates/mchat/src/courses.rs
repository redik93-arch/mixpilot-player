//! Задания из курсов MChat.
//!
//! В уроке курса на сайте может стоять практика: урок этой программы. Урок курса закрывается,
//! когда человек прошёл её до конца без жёстких ошибок. Зачёт считает сайт, а программа только
//! показывает, что ещё сделать: курсы приходят в ответе сайта о человеке.
//!
//! Автору курсов сайт предлагает выбрать уроки программы из списка; для этого программа раз за
//! запуск присылает каталог своих уроков.

use crate::{files, text};
use serde_json::{json, Value};

const COURSES_MAX: usize = 20;
const TASKS_MAX: usize = 200;

/// Что с заданием у человека.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    /// Сделано.
    Passed,
    /// Можно делать.
    Open,
    /// Сначала нужны другие уроки курса.
    Locked,
}

/// Практика в уроке курса.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// Урок этой программы.
    pub lesson: String,
    /// Урок курса, который закроется.
    pub course_lesson: String,
    pub url: Option<String>,
    pub state: TaskState,
    pub passed_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Course {
    pub id: String,
    pub title: String,
    pub url: Option<String>,
    pub completed: bool,
    pub done: u32,
    pub total: u32,
    pub percent: u32,
    pub tasks: Vec<Task>,
}

fn count(value: Option<&Value>) -> u32 {
    value
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite() && *number > 0.0)
        .map_or(0, |number| number.min(100_000.0) as u32)
}

/// Курсы из ответа сайта. `None` — сайт их не прислал: на экране остаётся то, что было известно.
/// Непонятные записи пропускаются, а не ломают весь список.
pub fn parse(value: Option<&Value>) -> Option<Vec<Course>> {
    let list = value?.as_array()?;
    Some(list.iter().take(COURSES_MAX).filter_map(course).collect())
}

fn course(value: &Value) -> Option<Course> {
    let id = text::line(value.get("id"), 64);
    let title = text::line(value.get("title"), 200);
    if id.is_empty() || title.is_empty() {
        return None;
    }
    let progress = value.get("progress");
    let part = |name: &str| progress.and_then(|progress| progress.get(name));
    let total = count(part("total"));
    let done = count(part("done")).min(total);
    let percent = match part("percent").and_then(Value::as_f64) {
        Some(percent) if percent.is_finite() => percent.round().clamp(0.0, 100.0) as u32,
        _ => (done * 100 + total / 2).checked_div(total).unwrap_or(0),
    };
    let tasks = value
        .get("practice")
        .and_then(Value::as_array)
        .map(|tasks| tasks.iter().take(TASKS_MAX).filter_map(task).collect())
        .unwrap_or_default();
    Some(Course {
        id,
        title,
        url: text::web_address(value.get("url")),
        completed: value.get("completed") == Some(&Value::Bool(true)),
        done,
        total,
        percent,
        tasks,
    })
}

fn task(value: &Value) -> Option<Task> {
    let lesson = text::line(value.get("lesson"), 120);
    let course_lesson = value.get("courseLesson")?;
    let state = match value.get("state").and_then(Value::as_str)? {
        "passed" => TaskState::Passed,
        "open" => TaskState::Open,
        "locked" => TaskState::Locked,
        _ => return None,
    };
    if lesson.is_empty() || text::line(course_lesson.get("id"), 64).is_empty() {
        return None;
    }
    Some(Task {
        lesson,
        course_lesson: match text::line(course_lesson.get("title"), 200) {
            title if title.is_empty() => "урок курса".into(),
            title => title,
        },
        url: text::web_address(course_lesson.get("url")),
        state,
        passed_at: value
            .get("passedAt")
            .and_then(Value::as_str)
            .filter(|_| state == TaskState::Passed)
            .and_then(files::parse_iso),
    })
}

/// Урок программы для каталога на сайте.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogLesson {
    pub id: String,
    pub title: String,
    pub module: Option<String>,
}

/// Каталог уроков этой программы. `course: "editor"` отличает их от уроков MixPilot.
pub fn catalog(lessons: &[CatalogLesson], version: &str) -> Value {
    let lessons: Vec<Value> = lessons
        .iter()
        .map(|lesson| {
            json!({ "id": lesson.id, "title": lesson.title, "course": "editor", "module": lesson.module })
        })
        .collect();
    json!({
        "schema": "mixpilot.catalog",
        "v": 1,
        "app": { "name": crate::APP_NAME, "version": version },
        "lessons": lessons,
    })
}

/// Ждёт ли сайт каталог этой программы. Старый сайт считал каталог полным списком всех уроков и
/// помечал остальные ушедшими: ему Studio свой каталог не шлёт. Новый говорит, что каталог теперь
/// у каждого курса программы свой (`catalogScope: "course"`).
pub fn catalog_wanted(me: &Value) -> bool {
    me.get("catalogWanted") == Some(&Value::Bool(true))
        && me.get("catalogScope").and_then(Value::as_str) == Some("course")
}

/// Что закрыл на сайте итог урока.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Credited {
    /// Уроков в курсах.
    pub lessons: u32,
    /// Курсов целиком.
    pub courses: u32,
}

/// Закрыл ли итог урока что-нибудь в курсах: сайт говорит об этом в ответе.
pub fn credited(response: &Value) -> Option<Credited> {
    let credited = response.get("credited")?;
    let lessons = count(credited.get("lessons"));
    (lessons > 0).then(|| Credited {
        lessons,
        courses: count(credited.get("courses")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn courses_are_read_with_care() {
        let list = json!([
            { "id": "c1", "title": " Курс\n1 ", "url": "https://mchat-ai.com/courses/c1", "completed": true,
              "progress": { "done": 9, "total": 4, "percent": 101.5 },
              "practice": [
                { "lesson": "edit-trim-01", "courseLesson": { "id": "l1", "url": "ftp://x" }, "state": "passed",
                  "passedAt": "2026-12-08T19:03:00+07:00" },
                { "lesson": "x", "courseLesson": { "id": "l2" }, "state": "weird" },
                { "lesson": "y", "courseLesson": { "id": "l3", "title": "Третий" }, "state": "locked",
                  "passedAt": "2026-12-08T19:03:00Z" },
              ] },
            { "id": "", "title": "без номера" },
            { "id": "c2", "title": "Второй", "progress": { "done": 1, "total": 3 } },
            "строка",
        ]);
        let courses = parse(Some(&list)).unwrap();
        assert_eq!(courses.len(), 2);
        let first = &courses[0];
        assert_eq!(first.title, "Курс 1");
        assert_eq!((first.done, first.total, first.percent), (4, 4, 100));
        assert_eq!(first.tasks.len(), 2);
        assert_eq!(first.tasks[0].course_lesson, "урок курса");
        assert_eq!(first.tasks[0].url, None);
        assert_eq!(first.tasks[0].passed_at, files::parse_iso("2026-12-08T12:03:00Z"));
        assert_eq!(
            (first.tasks[1].state, first.tasks[1].passed_at),
            (TaskState::Locked, None)
        );
        assert_eq!(courses[1].percent, 33);
        assert_eq!(parse(Some(&Value::Null)), None);
        assert_eq!(parse(None), None);
    }

    #[test]
    fn the_catalog_goes_only_to_a_site_that_keeps_courses_apart() {
        assert!(!catalog_wanted(&json!({ "catalogWanted": true })));
        assert!(!catalog_wanted(&json!({ "catalogScope": "course" })));
        assert!(catalog_wanted(
            &json!({ "catalogWanted": true, "catalogScope": "course" })
        ));
        let record = catalog(
            &[CatalogLesson {
                id: "edit-trim-01".into(),
                title: "Обрезка".into(),
                module: None,
            }],
            "0.2.0",
        );
        assert_eq!(record["app"]["name"], "mixpilot-editor");
        assert_eq!(record["lessons"][0]["course"], "editor");
        assert_eq!(record["lessons"][0]["module"], Value::Null);
    }

    #[test]
    fn the_site_says_what_the_result_has_closed() {
        let said = |value: Value| credited(&value);
        assert_eq!(
            said(json!({ "credited": { "lessons": 1, "courses": 0 } })),
            Some(Credited {
                lessons: 1,
                courses: 0
            })
        );
        assert_eq!(said(json!({ "credited": { "lessons": 0 } })), None);
        assert_eq!(said(json!({ "result": {} })), None);
    }
}
