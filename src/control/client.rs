use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command as ProcessCommand, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;

use super::types::{Command, Event, PROTOCOL_VERSION, Record, Reply, State};

enum StreamItem {
    Line(String),
    Error(String),
    Eof,
}

#[derive(Serialize)]
struct Request<'a> {
    v: u32,
    id: u64,
    #[serde(flatten)]
    command: &'a Command,
}

pub struct Client {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    rx: Receiver<StreamItem>,
    replies: VecDeque<Reply>,
    events: VecDeque<Event>,
    stderr: Arc<Mutex<VecDeque<String>>>,
    next_id: u64,
    trace: Option<BufWriter<File>>,
}

impl Client {
    pub fn spawn(helper: &Path, config: Option<&Path>) -> Result<Self> {
        let mut process = ProcessCommand::new(helper);
        if let Some(config) = config {
            process.arg("--config").arg(config);
        }
        process.arg("--control").arg("stdio");
        process
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            process.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = process
            .spawn()
            .with_context(|| format!("start helper {}", helper.display()))?;
        let stdin = child.stdin.take().context("helper stdin is not piped")?;
        let stdout = child.stdout.take().context("helper stdout is not piped")?;
        let stderr = child.stderr.take().context("helper stderr is not piped")?;

        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        let line = line.trim_end_matches(['\r', '\n']).to_owned();
                        if tx.send(StreamItem::Line(line)).is_err() {
                            return;
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(StreamItem::Error(error.to_string()));
                        return;
                    }
                }
            }
            let _ = tx.send(StreamItem::Eof);
        });

        let stderr_buffer = Arc::new(Mutex::new(VecDeque::new()));
        let stderr_clone = Arc::clone(&stderr_buffer);
        thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => {
                        if let Ok(mut buffer) = stderr_clone.lock() {
                            if buffer.len() >= 200 {
                                buffer.pop_front();
                            }
                            buffer.push_back(strip_ansi(line.trim_end_matches(['\r', '\n'])));
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            child,
            stdin: BufWriter::new(stdin),
            rx,
            replies: VecDeque::new(),
            events: VecDeque::new(),
            stderr: stderr_buffer,
            next_id: 0,
            trace: None,
        })
    }

    pub fn set_trace(&mut self, path: &Path) -> Result<()> {
        let file =
            File::create(path).with_context(|| format!("create trace {}", path.display()))?;
        self.trace = Some(BufWriter::new(file));
        Ok(())
    }

    pub fn send(&mut self, command: Command) -> Result<u64> {
        self.next_id += 1;
        let id = self.next_id;
        let request = Request {
            v: PROTOCOL_VERSION,
            id,
            command: &command,
        };
        let line = serde_json::to_string(&request).context("encode command")?;
        writeln!(self.stdin, "{line}").context("write to helper stdin")?;
        self.stdin.flush().context("flush helper stdin")?;
        Ok(id)
    }

    pub fn wait_reply(&mut self, id: u64, timeout: Duration) -> Result<Reply> {
        let target = i64::try_from(id).context("request id does not fit in i64")?;
        if let Some(index) = self.replies.iter().position(|reply| reply.id == target) {
            return Ok(self.replies.remove(index).expect("reply index exists"));
        }

        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                bail!("timed out waiting for reply {id}");
            }
            match self.next_record(remaining)? {
                Record::Reply(reply) => {
                    if reply.id == target {
                        return Ok(reply);
                    }
                    self.replies.push_back(reply);
                }
                Record::Event(event) => self.events.push_back(event),
            }
        }
    }

    pub fn wait_event<F>(&mut self, timeout: Duration, predicate: F) -> Result<Event>
    where
        F: Fn(&Event) -> bool,
    {
        if let Some(index) = self.events.iter().position(|event| predicate(event)) {
            return Ok(self.events.remove(index).expect("event index exists"));
        }

        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                bail!("timed out waiting for event");
            }
            match self.next_record(remaining)? {
                Record::Event(event) => {
                    if predicate(&event) {
                        return Ok(event);
                    }
                    self.events.push_back(event);
                }
                Record::Reply(reply) => self.replies.push_back(reply),
            }
        }
    }

    pub fn wait_state<F>(&mut self, timeout: Duration, predicate: F) -> Result<State>
    where
        F: Fn(&State) -> bool,
    {
        let event = self.wait_event(timeout, |event| match event {
            Event::State { state } => predicate(state),
            Event::Error { .. } => true,
            _ => false,
        })?;
        match event {
            Event::State { state } => Ok(state),
            Event::Error { message } => bail!("helper error: {message}"),
            _ => unreachable!(),
        }
    }

    pub fn next_event(&mut self, timeout: Duration) -> Result<Option<Event>> {
        if let Some(event) = self.events.pop_front() {
            return Ok(Some(event));
        }
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            match self.read_record(remaining)? {
                None => return Ok(None),
                Some(Record::Event(event)) => return Ok(Some(event)),
                Some(Record::Reply(reply)) => self.replies.push_back(reply),
            }
        }
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        self.events.drain(..).collect()
    }

    pub fn shutdown(&mut self, timeout: Duration) -> Result<()> {
        let id = self.send(Command::Shutdown)?;
        let reply = self.wait_reply(id, timeout)?;
        if !reply.ok {
            bail!(
                "shutdown failed: {}",
                reply.error.as_deref().unwrap_or("unknown error")
            );
        }
        let event = self.wait_event(timeout, |event| {
            matches!(event, Event::Exited { .. } | Event::Error { .. })
        })?;
        match event {
            Event::Error { message } => bail!("helper error during shutdown: {message}"),
            Event::Exited { .. } => {}
            _ => unreachable!(),
        }
        self.wait_for_exit(timeout)
    }

    pub fn wait_for_exit(&mut self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().context("poll helper process")? {
                if status.success() {
                    return Ok(());
                }
                let tail = self.stderr_tail();
                if tail.is_empty() {
                    bail!("helper exited with {status}");
                }
                bail!("helper exited with {status}; stderr:\n{tail}");
            }
            if Instant::now() >= deadline {
                bail!("timed out waiting for helper to exit");
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn stderr_tail(&self) -> String {
        let Ok(buffer) = self.stderr.lock() else {
            return String::new();
        };
        buffer.iter().cloned().collect::<Vec<_>>().join("\n")
    }

    fn next_record(&mut self, timeout: Duration) -> Result<Record> {
        match self.read_record(timeout)? {
            Some(record) => Ok(record),
            None => bail!(
                "timed out after {} ms waiting for helper output",
                timeout.as_millis()
            ),
        }
    }

    fn read_record(&mut self, timeout: Duration) -> Result<Option<Record>> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            match self.rx.recv_timeout(remaining) {
                Ok(StreamItem::Line(line)) => {
                    if line.trim().is_empty() {
                        continue;
                    }
                    if let Some(trace) = &mut self.trace {
                        writeln!(trace, "{line}").context("write trace")?;
                        trace.flush().context("flush trace")?;
                    }
                    let value: Value = serde_json::from_str(&line)
                        .with_context(|| format!("helper sent invalid JSON: {line}"))?;
                    let record = Record::from_value(value)
                        .with_context(|| format!("helper sent bad record: {line}"))?;
                    return Ok(Some(record));
                }
                Ok(StreamItem::Error(message)) => bail!("read helper stdout: {message}"),
                Ok(StreamItem::Eof) => {
                    let status = self
                        .child
                        .try_wait()
                        .ok()
                        .flatten()
                        .map(|status| status.to_string())
                        .unwrap_or_else(|| "still running".to_owned());
                    let tail = self.stderr_tail();
                    if tail.is_empty() {
                        bail!("helper closed stdout ({status})");
                    }
                    bail!("helper closed stdout ({status}); stderr:\n{tail}");
                }
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(RecvTimeoutError::Disconnected) => {
                    let tail = self.stderr_tail();
                    bail!("helper output reader stopped; stderr:\n{tail}");
                }
            }
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn strip_ansi(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if matches!(chars.next(), Some('[')) {
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            output.push(ch);
        }
    }
    output
}
