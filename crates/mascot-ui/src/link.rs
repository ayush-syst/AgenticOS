//! Keeps the window in touch with the service. Nothing here blocks the window.
use agent_core::client::Client;
use agent_core::protocol::{Reply, Request, Snapshot};
use eframe::egui::Context;
use std::os::windows::process::CommandExt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Shared {
    pub snap: Option<Snapshot>,
    pub online: bool,
    /// A short message at the bottom, with its time.
    pub toast: Option<(String, Instant)>,
    pub last_task: Option<u64>,
    pub receipts: Option<Reply>,
}

#[derive(Clone)]
pub struct Link {
    shared: Arc<Mutex<Shared>>,
    ctx: Context,
}

impl Link {
    pub fn start(ctx: Context) -> Link {
        let link = Link { shared: Arc::default(), ctx };
        let me = link.clone();
        std::thread::spawn(move || me.follow());
        link
    }

    pub fn get(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts the service if needed, then waits for news from it for ever.
    fn follow(&self) {
        let home = agent_core::data_folder();
        loop {
            if let Ok(mut c) = Client::connect(&home) {
                let mut since = 0;
                while let Ok(Reply::Snapshot(s)) = c.call(&Request::Snapshot { since }) {
                    if s.rev > since || since == 0 {
                        since = s.rev;
                        let mut me = self.get();
                        me.snap = Some(*s);
                        me.online = true;
                        drop(me);
                        self.ctx.request_repaint();
                    }
                }
            }
            let was_online = std::mem::replace(&mut self.get().online, false);
            if was_online && agent_core::ended_on_purpose(&home) {
                self.ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
            }
            self.ctx.request_repaint();
            start_service();
            std::thread::sleep(Duration::from_millis(400));
        }
    }

    pub fn say(&self, text: impl Into<String>) {
        self.get().toast = Some((text.into(), Instant::now()));
        self.ctx.request_repaint();
    }

    pub fn send(&self, r: Request) {
        let me = self.clone();
        std::thread::spawn(move || {
            match Client::connect(&agent_core::data_folder()).and_then(|mut c| c.call(&r)) {
                Ok(Reply::Task(id)) => me.get().last_task = Some(id),
                Ok(Reply::Said(text)) | Ok(Reply::Error(text)) => me.say(text),
                Ok(list @ Reply::Receipts { .. }) => me.get().receipts = Some(list),
                Ok(_) => {}
                Err(e) => me.say(format!("My core service did not answer: {e}")),
            }
            me.ctx.request_repaint();
        });
    }
}

fn start_service() {
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = std::process::Command::new(exe).arg("serve").creation_flags(crate::setup::CREATE_NO_WINDOW).spawn();
}
