//! Standard plugin: shows the notifications that other tools on this PC send over UDP, one JSON
//! object in each datagram, in the format XSOverlay takes. Files and pictures they name are not
//! opened, and the sound is always the user's usual one.

use std::net::UdpSocket;

use asprena_plugin::abi::{ASP_NOTIFY_ERROR, ASP_NOTIFY_INFO, ASP_NOTIFY_WARNING};
use asprena_plugin::{Host, Plugin};
use serde::Deserialize;

const PORT: u16 = 42069;
/// Seconds between two looks. What comes meanwhile waits in the socket.
const LOOK: f64 = 0.1;
/// Taken in one look, so that a flood cannot hold up a frame.
const AT_ONCE: usize = 10;

struct Udp {
    host: Host,
    socket: UdpSocket,
    buffer: Vec<u8>,
    next_look: f64,
}

impl Plugin for Udp {
    fn start(host: Host) -> Result<Self, String> {
        let port = host.setting("port").and_then(|p| p.parse().ok()).unwrap_or(PORT);
        // Only from this PC.
        let socket = UdpSocket::bind(("127.0.0.1", port)).map_err(|e| format!("port {port} cannot be used (another tool such as XSOverlay may have it): {e}"))?;
        socket.set_nonblocking(true).map_err(|e| e.to_string())?;
        host.info(&format!("listening on 127.0.0.1:{port}"));
        Ok(Self { host, socket, buffer: vec![0; 65536], next_look: 0.0 })
    }

    fn frame(&mut self, _dt: f64) {
        let now = self.host.time();
        if now < self.next_look {
            return;
        }
        self.next_look = now + LOOK;
        for _ in 0..AT_ONCE {
            let Ok(n) = self.socket.recv(&mut self.buffer) else { return };
            let Some(m) = Message::read(&self.buffer[..n]) else { continue };
            // More than Asprena takes in a second are dropped.
            let _ = self.host.notify(m.kind(), &m.title, &m.content, &m.source_app, "", "", m.seconds(), 1.0, None);
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Message {
    message_type: i64,
    title: String,
    content: String,
    source_app: String,
    icon: String,
    timeout: f32,
}

impl Default for Message {
    fn default() -> Self {
        Self { message_type: 1, title: String::new(), content: String::new(), source_app: String::new(), icon: String::new(), timeout: 0.0 }
    }
}

impl Message {
    /// None: not a notification.
    fn read(bytes: &[u8]) -> Option<Self> {
        let m: Self = serde_json::from_slice(bytes).ok()?;
        (m.message_type == 1 && !(m.title.trim().is_empty() && m.content.trim().is_empty())).then_some(m)
    }
    fn kind(&self) -> i32 {
        match self.icon.as_str() {
            "error" => ASP_NOTIFY_ERROR,
            "warning" => ASP_NOTIFY_WARNING,
            _ => ASP_NOTIFY_INFO,
        }
    }
    /// 0: as long as usual.
    fn seconds(&self) -> f32 {
        if self.timeout > 0.0 { self.timeout.clamp(1.0, 30.0) } else { 0.0 }
    }
}

asprena_plugin::export_plugin!(Udp);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_format_of_xsoverlay() {
        let m = Message::read(
            r#"{"messageType":1,"index":0,"timeout":3.5,"height":175,"opacity":1,"volume":0.7,"audioPath":"default","title":"題","content":"there","useBase64Icon":false,"icon":"error","sourceApp":"Tool"}"#.as_bytes(),
        )
        .unwrap();
        assert_eq!((m.title.as_str(), m.content.as_str(), m.source_app.as_str()), ("題", "there", "Tool"));
        assert_eq!((m.kind(), m.seconds()), (ASP_NOTIFY_ERROR, 3.5));
        let m = Message::read(br#"{"title":"x"}"#).unwrap();
        assert_eq!((m.kind(), m.seconds()), (ASP_NOTIFY_INFO, 0.0));
        for not_one in [r#"{"messageType":2,"title":"x"}"#, r#"{"title":" "}"#, "[]", "no"] {
            assert!(Message::read(not_one.as_bytes()).is_none(), "{not_one}");
        }
    }
}
