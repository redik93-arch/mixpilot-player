//! Соединение с сайтом: молчит — открывается заново, а запрос, который ушёл, второй раз не уходит.

#[path = "common/site.rs"]
mod site;

use mixpilot_mchat::api::{client_with, Api, ReplyKind, Request};
use site::{Answer, Asked, Site};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Сколько здесь ждать, пока соединение откроется.
const CONNECT: Duration = Duration::from_millis(300);

fn api(site: &str) -> Api {
    Api::new(client_with(CONNECT), Some(site.into()), "install-1", "0.4.0")
}

#[tokio::test]
async fn a_silent_connection_is_opened_again() {
    // соединение принимают, а на шифрование не отвечают: оно так и не открылось
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    let knocks = Arc::new(AtomicUsize::new(0));
    let heard = knocks.clone();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        for stream in listener.incoming() {
            kept.push(stream);
            heard.fetch_add(1, Ordering::SeqCst);
        }
    });
    let started = Instant::now();
    let reply = api(&url).send(Request::post("agent")).await;
    let took = started.elapsed();
    assert_eq!((reply.kind, reply.status), (ReplyKind::Offline, None));
    assert_eq!(reply.error, "нет связи с MChat (нет ответа)");
    assert_eq!(knocks.load(Ordering::SeqCst), 5);
    assert!(took >= CONNECT * 5 && took < CONNECT * 10, "{took:?}");
    // сколько бы попыток ни осталось, ждать дольше срока запроса незачем
    let started = Instant::now();
    let reply = api(&url).send(Request::post("agent").timeout(CONNECT * 2)).await;
    assert_eq!(reply.kind, ReplyKind::Offline);
    assert!(started.elapsed() < CONNECT * 4, "{:?}", started.elapsed());
}

/// Сайт на `host`, у которого очередь соединений полна: новые просьбы открыть его остаются без ответа,
/// как в сети, которая их теряет. Место освобождается через `after`. Возвращает, сколько ждали ответа. На
/// Windows система в таком случае сама отказывает.
#[cfg(target_os = "linux")]
async fn through_a_full_queue(host: &str, connect: Duration, after: Duration) -> Duration {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(0).unwrap();
    let address = listener.local_addr().unwrap();
    let _first = tokio::net::TcpStream::connect(address).await.unwrap();
    let site = async {
        tokio::time::sleep(after).await;
        let _first = listener.accept().await.unwrap();
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut asked = [0; 4096];
        let got = stream.read(&mut asked).await.unwrap();
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
            .await
            .unwrap();
        String::from_utf8_lossy(&asked[..got]).into_owned()
    };
    let url = format!("http://{host}:{}", address.port());
    let api = Api::new(client_with(connect), Some(url), "install-1", "0.4.0");
    let started = Instant::now();
    let asked = async {
        let reply = api.send(Request::get("me")).await;
        (reply, started.elapsed())
    };
    let both = async { tokio::join!(asked, site) };
    let ((reply, took), asked) = tokio::time::timeout(connect * 20, both)
        .await
        .expect("второй попытки не было");
    assert!(reply.ok(), "{}", reply.error);
    assert!(asked.starts_with("GET /api/mixpilot/v1/me "), "{asked}");
    took
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_next_connection_gets_through() {
    through_a_full_queue("127.0.0.1", CONNECT, CONNECT + CONNECT / 2).await;
}

/// Сайт по имени: молчащее соединение меняется новым, не дожидаясь конца всего ожидания.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_silent_connection_gives_way_to_the_next_one() {
    // раньше секунды система сама просьбу не повторяет
    let connect = Duration::from_millis(900);
    let took = through_a_full_queue("localhost", connect, connect / 3).await;
    assert!(took < connect, "{took:?}");
}

#[tokio::test]
async fn a_request_that_went_out_is_not_repeated() {
    // сайт принял запрос и думает дольше, чем ему дали
    let site = Site::new(|_: &Asked| {
        std::thread::sleep(CONNECT * 5);
        Answer::status(200)
    });
    let request = Request::post("agent").timeout(CONNECT * 3);
    let reply = api(&site.url).send(request).await;
    assert_eq!((reply.kind, reply.status), (ReplyKind::Offline, None));
    assert_eq!(site.count(), 1);
}
