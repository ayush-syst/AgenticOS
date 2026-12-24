//! Keeps the window in touch with the service. Nothing here blocks the window.
use agent_core::client::Client;
use agent_core::protocol::{Reply, Request, Snapshot};
use egui::Context;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Shared {
    pub snap: Option<Snapshot>,
    pub online: bool,
    /// Why the service does not start.
    pub trouble: Option<String>,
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

    /// Talks to nobody.
    #[cfg(test)]
    pub fn alone(ctx: Context) -> Link {
        Link { shared: Arc::default(), ctx }
    }

    pub fn get(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts the service if needed, then waits for news from it for ever. On the appliance the
    /// first process starts it, because the service is another user there.
    fn follow(&self) {
        let home = agent_core::data_folder();
        let others = agent_core::session::others_start_it();
        let mut service: Option<Child> = None;
        loop {
            if let Ok(mut c) = Client::connect(&home) {
                let mut since = 0;
                while let Ok(Reply::Snapshot(s)) = c.call(&Request::Snapshot { since }) {
                    if s.rev > since || since == 0 {
                        since = s.rev;
                        let mut me = self.get();
                        me.snap = Some(*s);
                        me.online = true;
                        me.trouble = None;
                        drop(me);
                        self.ctx.request_repaint();
                    }
                }
            }
            let was_online = std::mem::replace(&mut self.get().online, false);
            // The service may end before this window ever reached it, for example in an update.
            if (was_online || service.is_some() || others) && agent_core::ended_on_purpose(&home) {
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                self.ctx.request_repaint();
                return; // starting the service again would undo the quit
            }
            self.ctx.request_repaint();
            if others {
                self.get().trouble = agent_core::session::trouble();
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
            // Start it once, then again only when it ended.
            match service.as_mut().map(Child::try_wait) {
                Some(Ok(None)) => {}
                ended => {
                    if let (Some(Ok(Some(_))), Some(mut err)) = (ended, service.take().and_then(|c| c.stderr)) {
                        let mut why = String::new();
                        let _ = err.read_to_string(&mut why);
                        self.get().trouble = Some(why.trim().to_string()).filter(|w| !w.is_empty());
                        std::thread::sleep(Duration::from_secs(2)); // do not hammer
                    }
                    agent_core::forget_session(&home); // an old "ended on purpose" is not about this one
                    service = start_service();
                }
            }
            std::thread::sleep(Duration::from_millis(250));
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

fn start_service() -> Option<Child> {
    let mut c = Command::new(std::env::current_exe().ok()?);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, crate::CREATE_NO_WINDOW);
    c.arg("serve").stderr(Stdio::piped()).spawn().ok()
}
