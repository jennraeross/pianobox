use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use eframe::egui;
use pianobox::control::{Client, Command, Event};
use pianobox::media::MediaCommand;
#[cfg(not(target_os = "windows"))]
use pianobox::media::MediaKeys;

const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

pub enum WorkerCommand {
    Helper(Command),
    Media(MediaCommand),
    Quit,
}

pub enum WorkerEvent {
    Event(Event),
    Notice(String),
    Error(String),
}

pub fn spawn(
    helper: PathBuf,
    config: Option<PathBuf>,
    ctx: egui::Context,
) -> (Sender<WorkerCommand>, Receiver<WorkerEvent>, JoinHandle<()>) {
    let (command_tx, command_rx) = mpsc::channel();
    let (event_tx, event_rx) = mpsc::channel();
    let media_tx = command_tx.clone();
    let handle = thread::spawn(move || run(helper, config, ctx, media_tx, command_rx, event_tx));
    (command_tx, event_rx, handle)
}

fn run(
    helper: PathBuf,
    config: Option<PathBuf>,
    ctx: egui::Context,
    media_tx: Sender<WorkerCommand>,
    command_rx: Receiver<WorkerCommand>,
    event_tx: Sender<WorkerEvent>,
) {
    let mut worker = Worker {
        event_tx,
        ctx,
        #[cfg(not(target_os = "windows"))]
        media: None,
    };

    #[cfg(not(target_os = "windows"))]
    match MediaKeys::start(move |command| {
        let _ = media_tx.send(WorkerCommand::Media(command));
    }) {
        Ok(keys) => worker.media = Some(keys),
        Err(error) => eprintln!("pianobox: media keys unavailable: {error:#}"),
    }
    #[cfg(target_os = "windows")]
    let _ = media_tx;

    let mut client = match Client::spawn(&helper, config.as_deref()) {
        Ok(client) => client,
        Err(error) => {
            worker.emit(WorkerEvent::Error(format!("Start helper: {error:#}")));
            return;
        }
    };

    loop {
        match command_rx.try_recv() {
            Ok(WorkerCommand::Quit) | Err(TryRecvError::Disconnected) => {
                let _ = client.shutdown(Duration::from_secs(2));
                return;
            }
            Ok(WorkerCommand::Helper(command)) => {
                if !worker.handle_command(&mut client, command) {
                    return;
                }
            }
            Ok(WorkerCommand::Media(command)) => {
                if !worker.handle_media(&mut client, command) {
                    return;
                }
            }
            Err(TryRecvError::Empty) => {}
        }

        match client.next_event(POLL_INTERVAL) {
            Ok(Some(event)) => {
                let exited = matches!(event, Event::Exited { .. });
                if !worker.emit_helper(event) {
                    return;
                }
                if exited {
                    return;
                }
            }
            Ok(None) => {}
            Err(error) => {
                worker.emit(WorkerEvent::Error(format!("Helper: {error:#}")));
                return;
            }
        }
    }
}

struct Worker {
    event_tx: Sender<WorkerEvent>,
    ctx: egui::Context,
    #[cfg(not(target_os = "windows"))]
    media: Option<MediaKeys>,
}

impl Worker {
    fn emit(&self, event: WorkerEvent) -> bool {
        if self.event_tx.send(event).is_err() {
            return false;
        }
        self.ctx.request_repaint();
        true
    }

    fn emit_helper(&mut self, event: Event) -> bool {
        #[cfg(not(target_os = "windows"))]
        if let Some(media) = self.media.as_mut() {
            match &event {
                Event::TrackStarted { track } => media.set_track(track),
                Event::PlaybackChanged { playback } | Event::Progress { playback } => {
                    media.set_playback(playback);
                }
                Event::State { state } => media.set_playback(&state.playback),
                _ => {}
            }
        }
        self.emit(WorkerEvent::Event(event))
    }

    fn handle_command(&mut self, client: &mut Client, command: Command) -> bool {
        let id = match client.send(command) {
            Ok(id) => id,
            Err(error) => {
                self.emit(WorkerEvent::Error(format!("Send command: {error:#}")));
                return false;
            }
        };

        let reply = match client.wait_reply(id, REPLY_TIMEOUT) {
            Ok(reply) => reply,
            Err(error) => {
                self.emit(WorkerEvent::Error(format!("Wait for reply: {error:#}")));
                return false;
            }
        };

        if let Some(state) = reply.state {
            if !self.emit_helper(Event::State { state }) {
                return false;
            }
        }
        if let Some(message) = reply.message {
            if !self.emit(WorkerEvent::Notice(message)) {
                return false;
            }
        }
        for event in client.take_events() {
            if !self.emit_helper(event) {
                return false;
            }
        }
        if !reply.ok {
            let message = reply.error.unwrap_or_else(|| "unknown error".to_owned());
            let _ = self.emit(WorkerEvent::Error(message));
        }
        true
    }

    fn handle_media(&mut self, client: &mut Client, command: MediaCommand) -> bool {
        match command {
            MediaCommand::Play => self.handle_command(client, Command::Play),
            MediaCommand::Pause => self.handle_command(client, Command::Pause),
            MediaCommand::Next => self.handle_command(client, Command::Next),
            MediaCommand::Toggle => self.toggle(client),
        }
    }

    /// Toggle needs to know the current state first: pianobar has no toggle command.
    fn toggle(&mut self, client: &mut Client) -> bool {
        let id = match client.send(Command::GetState) {
            Ok(id) => id,
            Err(error) => {
                self.emit(WorkerEvent::Error(format!("Send command: {error:#}")));
                return false;
            }
        };
        let reply = match client.wait_reply(id, REPLY_TIMEOUT) {
            Ok(reply) => reply,
            Err(error) => {
                self.emit(WorkerEvent::Error(format!("Wait for reply: {error:#}")));
                return false;
            }
        };

        let next = reply.state.as_ref().and_then(|state| {
            if state.track.is_none() {
                None
            } else if state.playback.paused {
                Some(Command::Play)
            } else {
                Some(Command::Pause)
            }
        });
        let ok = reply.ok;
        let error = reply.error;
        if let Some(state) = reply.state {
            if !self.emit_helper(Event::State { state }) {
                return false;
            }
        }
        for event in client.take_events() {
            if !self.emit_helper(event) {
                return false;
            }
        }
        if !ok {
            let message = error.unwrap_or_else(|| "unknown error".to_owned());
            let _ = self.emit(WorkerEvent::Error(message));
            return true;
        }
        match next {
            Some(command) => self.handle_command(client, command),
            None => true,
        }
    }
}
