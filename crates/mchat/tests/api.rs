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

/// Очередь соединений полна, и новые просьбы открыть его остаются без ответа — как в сети, которая их
/// теряет. На Windows система в таком случае сама отказывает.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_next_connection_gets_through() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(0).unwrap();
    let address = listener.local_addr().unwrap();
    let _first = tokio::net::TcpStream::connect(address).await.unwrap();
    let site = async {
        tokio::time::sleep(CONNECT + CONNECT / 2).await;
        // место в очереди освободилось: следующая попытка пройдёт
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
    let api = api(&format!("http://{address}"));
    let both = async { tokio::join!(api.send(Request::get("me")), site) };
    let (reply, asked) = tokio::time::timeout(CONNECT * 20, both)
        .await
        .expect("второй попытки не было");
    assert!(reply.ok(), "{}", reply.error);
    assert!(asked.starts_with("GET /api/mixpilot/v1/me "), "{asked}");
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
