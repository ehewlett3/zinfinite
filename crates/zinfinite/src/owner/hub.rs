//! The owner's heart: one session, one screen, any number of live clients. Everything
//! that changes state arrives here as a message, so there are no locks to get wrong.

use crate::screen::ascii::Art;
use crate::screen::input::Input;
use crate::screen::model::{Picture, Screen};
use crate::screen::paint::Painter;
use crate::screen::theme::Depth;
use crate::screen::view::{Action, View};
use crate::web::{self, PictureSlot};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use zi_engine::ui::{Cmd, SessionHandle, Style, UiEvent};

use super::proto::{Control, MAX_COLS, MAX_ROWS};
use super::reboot;

/// Frames a client may have in flight before it is considered slow.
const CLIENT_QUEUE: usize = 4;
const MAX_CLIENTS: usize = 32;
/// At most this often, so a fast stream costs one frame per tick.
const FRAME: Duration = Duration::from_millis(30);
/// How long the engine gets to finish writing.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(30);

/// What a client is sent.
#[derive(Debug, Clone, PartialEq)]
pub enum ToClient {
    Output(Vec<u8>),
    /// The next three are only sent to browsers.
    Theme(String),
    Picture(Option<(String, String)>),
    Map(Option<String>),
    Bye(String),
}

pub struct Attach {
    pub cols: u16,
    pub rows: u16,
    pub depth: Depth,
    /// A browser: it can see pictures.
    pub web: bool,
    pub notice: Option<String>,
}

pub enum HubMsg {
    Attach(Attach, oneshot::Sender<Option<(u64, mpsc::Receiver<ToClient>)>>),
    Input(u64, Input),
    Resize(u64, u16, u16),
    Detach(u64),
    Control(Control, oneshot::Sender<(bool, String)>),
    Shutdown(String),
    /// From a browser: a command on the player's behalf, whatever is on the input line.
    Say(u64, &'static str),
    /// The config says something new about who may connect.
    Network,
    /// From a browser: stop, and start again as the program is now.
    Reboot,
}

#[derive(Clone)]
pub struct HubHandle(pub mpsc::Sender<HubMsg>);

impl HubHandle {
    pub async fn attach(&self, a: Attach) -> Option<(u64, mpsc::Receiver<ToClient>)> {
        let (tx, rx) = oneshot::channel();
        self.0.send(HubMsg::Attach(a, tx)).await.ok()?;
        rx.await.ok()?
    }
    pub async fn send(&self, m: HubMsg) {
        let _ = self.0.send(m).await;
    }
    pub async fn control(&self, c: Control) -> (bool, String) {
        let (tx, rx) = oneshot::channel();
        self.send(HubMsg::Control(c, tx)).await;
        rx.await.unwrap_or((false, "the game is shutting down".into()))
    }
}

struct Client {
    view: View,
    painter: Painter,
    tx: mpsc::Sender<ToClient>,
    web: bool,
    dirty: bool,
    /// It was too slow for a frame, so the next one repaints everything.
    missed: bool,
    theme_sent: String,
    picture_sent: Option<Option<String>>,
    map_sent: Option<String>,
}

pub struct HubOptions {
    pub theme: String,
    pub config_file: PathBuf,
    /// Exit after this long with no clients and no web listener. `None`: never.
    pub idle_exit: Option<Duration>,
}

struct Hub {
    screen: Screen,
    clients: BTreeMap<u64, Client>,
    next_client: u64,
    engine: mpsc::Sender<Cmd>,
    /// Who sent the last line, and who has asked to quit and not yet been answered.
    last_sender: u64,
    /// Who last asked for a picture.
    asked_picture: u64,
    quitters: VecDeque<u64>,
    viewers_told: usize,
    web: Option<web::Server>,
    pictures: PictureSlot,
    options: HubOptions,
    idle_since: Instant,
    handle: HubHandle,
}

/// Starts the hub. The task ends once the engine has finished writing.
pub fn start(session: SessionHandle, options: HubOptions) -> (HubHandle, tokio::task::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel(256);
    let handle = HubHandle(tx);
    let hub = Hub {
        screen: Screen::new(&options.theme),
        clients: BTreeMap::new(),
        next_client: 1,
        engine: session.tx,
        last_sender: 0,
        asked_picture: 0,
        quitters: VecDeque::new(),
        viewers_told: 0,
        web: None,
        pictures: PictureSlot::default(),
        options,
        idle_since: Instant::now(),
        handle: handle.clone(),
    };
    (handle, tokio::spawn(hub.run(session.rx, rx)))
}

impl Hub {
    async fn run(mut self, mut events: mpsc::Receiver<UiEvent>, mut msgs: mpsc::Receiver<HubMsg>) {
        let mut frame = tokio::time::interval(FRAME);
        frame.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut frames = 0u32;
        let mut again = false;
        let reason = loop {
            tokio::select! {
                biased;
                m = msgs.recv() => match m {
                    Some(HubMsg::Shutdown(why)) => break why,
                    Some(HubMsg::Reboot) if cfg!(unix) => {
                        again = true;
                        break "The game has been restarted. Run zinfinite again to rejoin it.".into();
                    }
                    Some(m) => self.message(m).await,
                    None => break "The game has closed.".into(),
                },
                // Bounded per turn of the loop, so a chatty engine cannot starve frames.
                e = events.recv() => match e {
                    Some(e) => {
                        self.event(e);
                        for _ in 0..64 {
                            let Ok(e) = events.try_recv() else { break };
                            self.event(e);
                        }
                    }
                    None => break "The game engine stopped; see owner.log.".into(),
                },
                _ = frame.tick() => {
                    frames = frames.wrapping_add(1);
                    if frames.is_multiple_of(16) && self.screen.busy.is_some() {
                        self.screen.ticks += 1;
                        self.touch();
                    }
                    self.tell_viewers();
                    self.paint();
                    if self.idle_too_long() {
                        break "Idle.".into();
                    }
                }
            }
        };
        self.stop(reason, again, events).await;
    }

    async fn stop(mut self, reason: String, again: bool, mut events: mpsc::Receiver<UiEvent>) {
        for c in std::mem::take(&mut self.clients).into_values() {
            // Dropping the sender ends the client even if this does not fit.
            // A browser simply comes back by itself when there is something to come back to.
            if !(again && c.web) {
                let _ = c.tx.try_send(ToClient::Bye(reason.clone()));
            }
        }
        if again {
            reboot::ask(self.web.as_ref().map(web::Server::signed_in));
        }
        if let Some(web) = self.web.take() {
            web.stop();
        }
        let engine = self.engine.clone();
        let finish = async {
            let send = engine.send(if again { Cmd::Reboot } else { Cmd::Shutdown });
            tokio::pin!(send);
            let mut sent = false;
            // Keep draining, or an engine blocked on a full channel never sees Shutdown.
            loop {
                tokio::select! {
                    _ = &mut send, if !sent => sent = true,
                    e = events.recv() => if e.is_none() { break },
                }
            }
        };
        if tokio::time::timeout(SHUTDOWN_WAIT, finish).await.is_err() {
            eprintln!("zinfinite: the engine did not finish within {SHUTDOWN_WAIT:?}");
        }
    }

    fn idle_too_long(&mut self) -> bool {
        if !self.clients.is_empty() || self.web.is_some() {
            self.idle_since = Instant::now();
        }
        self.options.idle_exit.is_some_and(|limit| self.idle_since.elapsed() >= limit)
    }

    fn touch(&mut self) {
        for c in self.clients.values_mut() {
            c.dirty = true;
        }
    }

    fn event(&mut self, event: UiEvent) {
        match &event {
            UiEvent::Quit => {
                let who = self.quitters.pop_front().unwrap_or(self.last_sender);
                if let Some(c) = self.clients.remove(&who) {
                    let _ = c.tx.try_send(ToClient::Bye("Your game is saved.".into()));
                }
            }
            UiEvent::Network => {
                let handle = self.handle.clone();
                tokio::spawn(async move { handle.send(HubMsg::Network).await });
            }
            UiEvent::Block { style: Style::Echo, .. } => {
                for c in self.clients.values_mut() {
                    c.view.before_echo(&self.screen);
                }
            }
            _ => {}
        }
        let asked = matches!(event, UiEvent::Picture { asked: true, .. });
        let cleared = event == UiEvent::Clear;
        let finished = event == UiEvent::Busy { what: None };
        self.screen.apply(event);
        if asked {
            self.show_picture();
        }
        if cleared {
            for c in self.clients.values_mut() {
                c.view.cleared(&self.screen);
            }
        }
        if finished && let Some((who, line)) = self.screen.queued.take() {
            self.send_line(who, line);
        }
        *self.pictures.write().unwrap_or_else(|e| e.into_inner()) = self.screen.picture.clone();
        self.touch();
    }

    /// A terminal has no pane for pictures, so whoever asked for one there gets it in characters, all over the screen.
    fn show_picture(&mut self) {
        let Some(p) = &self.screen.picture else { return };
        let Some(c) = self.clients.get_mut(&self.asked_picture).filter(|c| !c.web) else { return };
        match Art::load(&p.path) {
            Ok(art) => c.view.show(&self.screen, art, p.caption.clone()),
            Err(e) => c.view.notice = Some(format!("[The picture can't be shown: {e:#}]")),
        }
    }

    fn send_line(&mut self, who: u64, line: String) {
        let word = line.trim().to_ascii_lowercase();
        if matches!(word.as_str(), "/quit" | "quit" | "q") {
            self.quitters.push_back(who);
            self.quitters.truncate(MAX_CLIENTS);
        }
        self.last_sender = who;
        if word.trim_start_matches('/').starts_with("illustrate") {
            self.asked_picture = who;
        }
        // Never block the hub on the engine; a full queue gives the line back.
        if let Err(e) = self.engine.try_send(Cmd::Line(line))
            && let Cmd::Line(line) = e.into_inner()
        {
            self.screen.editor.set(&line);
        }
    }

    async fn message(&mut self, m: HubMsg) {
        match m {
            HubMsg::Attach(a, reply) => {
                let _ = reply.send(self.attach(a));
            }
            HubMsg::Input(id, input) => {
                let Some(c) = self.clients.get_mut(&id) else { return };
                let action = c.view.input(&mut self.screen, input);
                match action {
                    Action::Submit(line) if self.screen.busy.is_some() => self.screen.queued = Some((id, line)),
                    Action::Submit(line) => self.send_line(id, line),
                    Action::Leave => {
                        if let Some(c) = self.clients.remove(&id) {
                            let _ = c.tx.try_send(ToClient::Bye("The game is still running.".into()));
                        }
                    }
                    Action::None => {}
                }
                self.touch();
            }
            HubMsg::Resize(id, cols, rows) => {
                if let Some(c) = self.clients.get_mut(&id) {
                    c.view.resize(&self.screen, cols.clamp(1, MAX_COLS), rows.clamp(1, MAX_ROWS));
                    (c.dirty, c.missed) = (true, true);
                }
            }
            HubMsg::Detach(id) => {
                self.clients.remove(&id);
            }
            HubMsg::Control(action, reply) => {
                let _ = reply.send(self.control(action).await);
            }
            HubMsg::Network => self.network().await,
            HubMsg::Say(id, line) => {
                if self.screen.busy.is_some() {
                    self.screen.queued = Some((id, line.into()));
                } else {
                    self.send_line(id, line.into());
                }
                self.touch();
            }
            HubMsg::Reboot => {}
            HubMsg::Shutdown(_) => unreachable!("handled by the loop"),
        }
    }

    fn attach(&mut self, a: Attach) -> Option<(u64, mpsc::Receiver<ToClient>)> {
        if self.clients.len() >= MAX_CLIENTS {
            return None;
        }
        let (tx, rx) = mpsc::channel(CLIENT_QUEUE);
        let (cols, rows) = (a.cols.clamp(1, MAX_COLS), a.rows.clamp(1, MAX_ROWS));
        let mut view = View::new(&self.screen, cols, rows, a.depth);
        view.notice = a.notice;
        let id = self.next_client;
        self.next_client += 1;
        let client = Client {
            view,
            painter: Painter::default(),
            tx,
            web: a.web,
            dirty: true,
            missed: true,
            theme_sent: String::new(),
            picture_sent: None,
            map_sent: None,
        };
        self.clients.insert(id, client);
        Some((id, rx))
    }

    /// Pictures are only worth drawing while a browser is there to see them.
    fn tell_viewers(&mut self) {
        let viewers = self.clients.values().filter(|c| c.web).count();
        if viewers != self.viewers_told && self.engine.try_send(Cmd::PictureViewers(viewers)).is_ok() {
            self.viewers_told = viewers;
        }
    }

    fn paint(&mut self) {
        let picture: Option<&Picture> = self.screen.picture.as_ref();
        let mut gone = Vec::new();
        for (id, c) in &mut self.clients {
            if c.tx.is_closed() {
                gone.push(*id);
                continue;
            }
            if c.web
                && c.theme_sent != self.screen.theme
                && c.tx.try_send(ToClient::Theme(self.screen.theme.clone())).is_ok()
            {
                c.theme_sent = self.screen.theme.clone();
            }
            let now = picture.map(|p| p.id.clone());
            if c.web && c.picture_sent.as_ref() != Some(&now) {
                let message = ToClient::Picture(picture.map(|p| (p.id.clone(), p.caption.clone())));
                if c.tx.try_send(message).is_ok() {
                    c.picture_sent = Some(now);
                }
            }
            if c.web && c.map_sent != self.screen.map && c.tx.try_send(ToClient::Map(self.screen.map.clone())).is_ok() {
                c.map_sent = self.screen.map.clone();
            }
            if !c.dirty {
                continue;
            }
            // A full queue means a slow link: skip this frame and repaint later.
            let Ok(slot) = c.tx.try_reserve() else {
                c.missed = true;
                continue;
            };
            if let Some(bytes) = c.painter.paint(&mut c.view, &self.screen, c.missed) {
                slot.send(ToClient::Output(bytes));
            }
            (c.dirty, c.missed) = (false, false);
        }
        for id in gone {
            self.clients.remove(&id);
        }
    }

    /// Starts the web interface afresh. Browsers stay signed in and come back by themselves if they still may.
    async fn network(&mut self) {
        if let Some(web) = self.web.take() {
            reboot::keep(Some(web.signed_in()));
            web.stop();
            self.clients.retain(|_, c| !c.web);
        }
        let (ok, message) = self.control(Control::WebStart).await;
        if !ok {
            for c in self.clients.values_mut() {
                c.view.notice = Some(format!("[The browser interface did not start: {message}]"));
            }
        }
        self.touch();
    }

    async fn control(&mut self, action: Control) -> (bool, String) {
        match action {
            Control::WebStart => {
                if let Some(web) = &self.web {
                    return (true, format!("The web interface is already listening on http://{}", web.addr));
                }
                match web::start(&self.options.config_file, self.handle.clone(), self.pictures.clone()).await {
                    Ok(server) => {
                        let message = format!("The web interface is listening on http://{}", server.addr);
                        let message =
                            server.others.iter().fold(message, |m, a| format!("{m}\nOthers find it at http://{a}"));
                        self.web = Some(server);
                        (true, message)
                    }
                    Err(e) => (false, format!("{e:#}")),
                }
            }
            Control::WebStop => match self.web.take() {
                Some(web) => {
                    web.stop();
                    self.clients.retain(|_, c| !c.web);
                    (true, "The web interface has stopped.".into())
                }
                None => (true, "The web interface is not running.".into()),
            },
            Control::WebStatus => {
                let viewers = self.clients.values().filter(|c| c.web).count();
                match &self.web {
                    Some(web) => {
                        (true, format!("Listening on http://{} with {viewers} browser(s) connected.", web.addr))
                    }
                    None => (true, "The web interface is not running.".into()),
                }
            }
            Control::Stop => {
                // Queued behind this reply, so the caller hears the answer first.
                let handle = self.handle.clone();
                tokio::spawn(async move { handle.send(HubMsg::Shutdown("The game was stopped.".into())).await });
                (true, "Stopping the game.".into())
            }
        }
    }
}
