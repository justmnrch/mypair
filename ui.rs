
//! A small page on 127.0.0.1, behind a random path, shown in Minis's browser.
use std::{io::{Read, Write}, sync::Mutex};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}, sync::oneshot};

struct State {
    log: Vec<String>,
    steps: Vec<(String, &'static str)>,
    error: String,
    progress: Option<u64>,
    question: Option<(String, &'static str, Vec<String>)>,
    export_path: Option<String>,
    id: u32,
    reply: Option<oneshot::Sender<String>>,
}
static STATE: Mutex<State> = Mutex::new(State {
    log: Vec::new(), steps: Vec::new(), error: String::new(), progress: None,
    question: None, export_path: None, id: 0, reply: None,
});

pub fn log(line: impl Into<String>) {
    let line = line.into();
    println!("{line}");
    STATE.lock().unwrap().log.push(line);
}

fn close(s: &mut State, status: &'static str) {
    if let Some(step) = s.steps.last_mut().filter(|x| x.1 == "active") {
        step.1 = status;
    }
    s.progress = None;
}
/// Starts a new step, completing the one before it.
pub fn step(text: impl Into<String>) {
    let text = text.into();
    log(text.clone());
    let mut s = STATE.lock().unwrap();
    close(&mut s, "done");
    s.steps.push((text, "active"));
}
pub fn done() { close(&mut STATE.lock().unwrap(), "done"); }
pub fn fail(error: String) {
    log(format!("Failed: {error}"));
    let mut s = STATE.lock().unwrap();
    close(&mut s, "failed");
    s.error = error;
}
pub fn clear() {
    let mut s = STATE.lock().unwrap();
    s.steps.clear();
    s.error.clear();
}
pub fn progress(percent: u64) { STATE.lock().unwrap().progress = Some(percent); }

const UPLOAD: &str = "picked.ipa";

async fn prompt(text: &str, kind: &'static str, options: &[String]) -> String {
    let (tx, rx) = oneshot::channel();
    {
        let mut s = STATE.lock().unwrap();
        s.id += 1;
        s.question = Some((text.into(), kind, options.to_vec()));
        s.reply = Some(tx);
    }
    rx.await.unwrap_or_default()
}
pub async fn ask(text: &str) -> String { prompt(text, "text", &[]).await }
pub async fn secret(text: &str) -> String { prompt(text, "secret", &[]).await }
/// Returns the copied IPA's path, or an empty string if cancelled.
pub async fn file(text: &str) -> String { prompt(text, "file", &[]).await }
pub async fn choose(text: &str, options: &[&str]) -> String {
    let options: Vec<String> = options.iter().map(|o| o.to_string()).collect();
    prompt(text, "choice", &options).await
}
pub async fn button(text: &str) { choose(text, &["Continue"]).await; }

pub async fn export(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    if !std::path::Path::new(path).exists() {
        return Err("Pairing file does not exist".into());
    }
    {
        let mut s = STATE.lock().unwrap();
        s.export_path = Some(path.to_string());
    }
    let choice = prompt(
        "Download rp_pairing_file.plist to your device.",
        "export",
        &["Done".into(), "Cancel".into()],
    )
    .await;
    STATE.lock().unwrap().export_path = None;
    if choice == "Cancel" {
        return Err("Export cancelled".into());
    }
    log(format!("Exported {path}"));
    Ok(())
}

pub async fn start() -> std::io::Result<String> {
    let mut r = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut r)?;
    let key: String = r.iter().map(|b| format!("{b:02x}")).collect();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://127.0.0.1:{}/{key}/", listener.local_addr()?.port());
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(stream, key.clone()));
        }
    });
    Ok(url)
}

async fn serve(mut s: TcpStream, key: String) -> std::io::Result<()> {
    let mut data = Vec::new();
    let mut buf = [0u8; 2048];
    let (head, first, length) = loop {
        let n = s.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        data.extend_from_slice(&buf[..n]);
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..end]).into_owned();
            let length = head
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (head, data[end + 4..].to_vec(), length);
        }
        if data.len() > 16384 {
            return Ok(());
        }
    };
    let mut parts = head.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let route = path.strip_prefix(&format!("/{key}/"));
    if let ("POST", Some(id)) = (method, route.and_then(|r| r.strip_prefix("upload/"))) {
        let id = id.parse().unwrap_or(0);
        // Only accept a file while that file question is still open.
        let ok = wants_file(&STATE.lock().unwrap(), id)
            && receive(&mut s, &first, length).await.unwrap_or(false);
        let status = {
            let mut st = STATE.lock().unwrap();
            if ok && wants_file(&st, id) {
                st.question = None;
                if let Some(tx) = st.reply.take() {
                    let _ = tx.send(UPLOAD.into());
                }
                "200 OK"
            } else {
                let _ = std::fs::remove_file(UPLOAD);
                "400 Bad Request"
            }
        };
        let reply = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return s.write_all(reply.as_bytes()).await;
    }
    if let ("GET", Some("pairing")) = (method, route) {
        let bytes = {
            let path = STATE.lock().unwrap().export_path.clone();
            match path {
                Some(p) => std::fs::read(p).ok(),
                None => None,
            }
        };
        let reply = match bytes {
            Some(b) => {
                let mut hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-plist\r\nContent-Disposition: attachment; filename=\"rp_pairing_file.plist\"\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                    b.len()
                )
                .into_bytes();
                hdr.extend_from_slice(&b);
                hdr
            }
            None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        };
        return s.write_all(&reply).await;
    }
    // Other requests are small: read the rest of the body.
    if length > 16384 {
        return Ok(());
    }
    let mut rest = first;
    while rest.len() < length {
        let n = s.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        rest.extend_from_slice(&buf[..n]);
    }
    let body = String::from_utf8_lossy(&rest).into_owned();
    let (status, kind, out) = match (method, route) {
        ("GET", Some("")) => ("200 OK", "text/html", include_str!("page.html").to_string()),
        ("GET", Some("state")) => {
            let st = STATE.lock().unwrap();
            let json = serde_json::json!({
                "log": st.log, "id": st.id, "steps": st.steps,
                "error": st.error, "progress": st.progress,
                "question": st.question.as_ref().map(|q| serde_json::json!({
                    "text": q.0, "kind": q.1, "options": q.2
                })),
            });
            ("200 OK", "application/json", json.to_string())
        }
        ("POST", Some("answer")) => {
            let mut st = STATE.lock().unwrap();
            st.question = None;
            if let Some(tx) = st.reply.take() {
                let _ = tx.send(body);
            }
            ("200 OK", "text/plain", String::new())
        }
        _ => ("404 Not Found", "text/plain", String::new()),
    };
    let reply = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{out}", out.len());
    s.write_all(reply.as_bytes()).await
}

fn wants_file(s: &State, id: u32) -> bool {
    s.id == id && s.question.as_ref().is_some_and(|q| q.1 == "file")
}

/// Streams the upload to disk, so a large IPA is never held in memory.
async fn receive(s: &mut TcpStream, first: &[u8], length: usize) -> std::io::Result<bool> {
    let mut file = std::fs::File::create(UPLOAD)?;
    file.write_all(first)?;
    let mut got = first.len();
    let mut buf = vec![0u8; 65536];
    while got < length {
        let n = s.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        got += n;
    }
    // An IPA is a zip archive.
    let mut magic = [0u8; 2];
    std::fs::File::open(UPLOAD)?.read_exact(&mut magic)?;
    Ok(got == length && &magic == b"PK")
}