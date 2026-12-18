//! pianobar config file parser, ported from `settings.c` (pianobar, MIT).
//!
//! Only the keys the helper needs are kept. Unknown keys produce the same
//! "Unrecognized key" note as C, but do not stop parsing.

use crate::request::AudioQuality;

/// Default partner credentials and keys (from `settings.c`).
pub const DEFAULT_RPC_HOST: &str = "tuner.pandora.com";
pub const DEFAULT_RPC_TLS_PORT: &str = "443";
pub const DEFAULT_PARTNER_USER: &str = "android";
pub const DEFAULT_PARTNER_PASSWORD: &str = "AC7IBG09A3DTSYM4R41UJWL07VLN8JI7";
pub const DEFAULT_DEVICE: &str = "android-generic";
pub const DEFAULT_INKEY: &str = "R=U!LH$O2B#";
pub const DEFAULT_OUTKEY: &str = "6#26FRL$ZWD";

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// `user` / `password` / `password_command`.
    pub username: Option<String>,
    pub password: Option<String>,
    pub password_command: Option<String>,
    pub audio_quality: AudioQuality,
    pub volume: i32,
    pub history: u32,
    pub max_retry: u32,
    pub timeout: u32,
    pub buffer_seconds: u32,
    pub gain_mul: f32,
    pub sample_rate: u32,
    pub autoselect: bool,
    pub autostart_station: Option<String>,
    pub sort: SortOrder,
    pub rpc_host: String,
    pub rpc_tls_port: String,
    pub partner_user: String,
    pub partner_password: String,
    pub device: String,
    /// `decrypt_password` in the config file.
    pub inkey: String,
    /// `encrypt_password` in the config file.
    pub outkey: String,
    pub ca_bundle: Option<String>,
    pub proxy: Option<String>,
    pub control_proxy: Option<String>,
    pub bind_to: Option<String>,
    pub event_command: Option<String>,
    pub fifo: Option<String>,
    pub audio_pipe: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortOrder {
    #[default]
    NameAz,
    NameZa,
    QuickMix01NameAz,
    QuickMix01NameZa,
    QuickMix10NameAz,
    QuickMix10NameZa,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            username: None,
            password: None,
            password_command: None,
            audio_quality: AudioQuality::High,
            volume: 0,
            history: 5,
            max_retry: 5,
            timeout: 30,
            buffer_seconds: 5,
            gain_mul: 1.0,
            sample_rate: 0,
            autoselect: true,
            autostart_station: None,
            sort: SortOrder::NameAz,
            rpc_host: DEFAULT_RPC_HOST.to_string(),
            rpc_tls_port: DEFAULT_RPC_TLS_PORT.to_string(),
            partner_user: DEFAULT_PARTNER_USER.to_string(),
            partner_password: DEFAULT_PARTNER_PASSWORD.to_string(),
            device: DEFAULT_DEVICE.to_string(),
            inkey: DEFAULT_INKEY.to_string(),
            outkey: DEFAULT_OUTKEY.to_string(),
            ca_bundle: None,
            proxy: None,
            control_proxy: None,
            bind_to: None,
            event_command: None,
            fifo: None,
            audio_pipe: None,
        }
    }
}

fn shell_command(cmd: &str) -> std::process::Command {
    #[cfg(target_os = "windows")]
    {
        let mut command = std::process::Command::new("cmd.exe");
        command.arg("/C").arg(cmd);
        command
    }
    #[cfg(not(target_os = "windows"))]
    {
        let mut command = std::process::Command::new("sh");
        command.arg("-c").arg(cmd);
        command
    }
}

impl Config {
    /// The password to log in with: `password_command` if set, else `password`.
    ///
    /// The command runs through the system shell (`sh -c` on Unix,
    /// `cmd.exe /C` on Windows).
    pub fn resolve_password(&self) -> Result<String, String> {
        if let Some(cmd) = &self.password_command {
            let output = shell_command(cmd)
                .output()
                .map_err(|e| format!("password_command failed: {e}"))?;
            if !output.status.success() {
                return Err(format!(
                    "password_command exited with {}",
                    output.status.code().unwrap_or(-1)
                ));
            }
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            while text.ends_with('\n') || text.ends_with('\r') {
                text.pop();
            }
            return Ok(text);
        }
        Ok(self.password.clone().unwrap_or_default())
    }
}

/// Parse config text. Returns the config plus notes for lines that C would
/// print as info messages (unknown keys, invalid lines).
///
/// C reads the config with `fgets(line, 512)`: a line too long for the buffer
/// is ignored. A line that contains `=` splits at the first `=`; the key has
/// leading and trailing spaces removed, and at most one leading space is
/// removed from the value (legacy `love_icon` behaviour). Trailing spaces in
/// the value are kept.
pub fn parse_config(text: &str) -> (Config, Vec<String>) {
    let mut cfg = Config::default();
    let mut notes = Vec::new();

    for (idx, raw_line) in text.split('\n').enumerate() {
        let line_num = idx + 1;
        // C keeps the '\n' from fgets. A line of 511+ bytes without a newline
        // is "too long".
        let mut line = raw_line.to_string();
        if raw_line.len() >= 511 {
            notes.push(format!("Line {line_num} too long, ignoring"));
            continue;
        }
        let key_start = line.len() - line.trim_start_matches(char::is_whitespace).len();
        let trimmed = &line[key_start..];
        if trimmed.starts_with('#') {
            continue;
        }
        let Some(eq) = line.find('=') else {
            if !trimmed.is_empty() {
                notes.push(format!("Invalid line at line {line_num}"));
            }
            continue;
        };
        let key = line[..eq].trim_end_matches(char::is_whitespace).to_string();
        let key = key.trim_start_matches(char::is_whitespace).to_string();
        let mut val = line[eq + 1..].to_string();
        if val.starts_with(char::is_whitespace) {
            val.remove(0);
        }
        while val.ends_with('\r') || val.ends_with('\n') {
            val.pop();
        }

        let known = apply_key(&mut cfg, &key, &val, line_num, &mut notes);
        if !known {
            notes.push(format!("Unrecognized key {key} at line {line_num}"));
        }
        line.clear();
    }

    (cfg, notes)
}

fn apply_key(cfg: &mut Config, key: &str, val: &str, _line: usize, _notes: &mut Vec<String>) -> bool {
    match key {
        "control_proxy" => cfg.control_proxy = Some(val.to_string()),
        "proxy" => cfg.proxy = Some(val.to_string()),
        "bind_to" => cfg.bind_to = Some(val.to_string()),
        "user" => cfg.username = Some(val.to_string()),
        "password" => cfg.password = Some(val.to_string()),
        "password_command" => cfg.password_command = Some(val.to_string()),
        "rpc_host" => cfg.rpc_host = val.to_string(),
        "rpc_tls_port" => cfg.rpc_tls_port = val.to_string(),
        "partner_user" => cfg.partner_user = val.to_string(),
        "partner_password" => cfg.partner_password = val.to_string(),
        "device" => cfg.device = val.to_string(),
        "encrypt_password" => cfg.outkey = val.to_string(),
        "decrypt_password" => cfg.inkey = val.to_string(),
        "ca_bundle" => cfg.ca_bundle = Some(val.to_string()),
        "audio_quality" => {
            if let Some(q) = AudioQuality::parse(val) {
                cfg.audio_quality = q;
            }
        }
        "autostart_station" => cfg.autostart_station = Some(val.to_string()),
        "event_command" => cfg.event_command = Some(val.to_string()),
        "history" => cfg.history = c_atoi(val) as u32,
        "max_retry" => cfg.max_retry = c_atoi(val) as u32,
        "timeout" => cfg.timeout = c_atoi(val) as u32,
        "buffer_seconds" => cfg.buffer_seconds = c_atoi(val) as u32,
        "sort" => {
            cfg.sort = match val {
                "name_az" => SortOrder::NameAz,
                "name_za" => SortOrder::NameZa,
                "quickmix_01_name_az" => SortOrder::QuickMix01NameAz,
                "quickmix_01_name_za" => SortOrder::QuickMix01NameZa,
                "quickmix_10_name_az" => SortOrder::QuickMix10NameAz,
                "quickmix_10_name_za" => SortOrder::QuickMix10NameZa,
                _ => cfg.sort,
            }
        }
        "volume" => cfg.volume = c_atoi(val),
        "gain_mul" => cfg.gain_mul = val.trim().parse().unwrap_or(0.0),
        "fifo" => cfg.fifo = Some(val.to_string()),
        "audio_pipe" => cfg.audio_pipe = Some(val.to_string()),
        "autoselect" => cfg.autoselect = c_atoi(val) != 0,
        "sample_rate" => cfg.sample_rate = c_atoi(val) as u32,
        k if k.starts_with("format_msg_") => {
            if let Some(rest) = k.strip_prefix("format_msg_") {
                if !matches!(
                    rest,
                    "none" | "info" | "nowplaying" | "time" | "err" | "question" | "list"
                ) {
                    return false;
                }
            }
        }
        k if k.starts_with("act_") => {}
        k if k.starts_with("format_") => {
            if !matches!(
                k,
                "format_nowplaying_song"
                    | "format_nowplaying_station"
                    | "format_list_song"
                    | "format_time"
            ) {
                return false;
            }
        }
        "love_icon" | "ban_icon" | "tired_icon" | "at_icon" => {}
        _ => return false,
    }
    true
}

/// C `atoi`: leading spaces, optional sign, decimal digits, stop at first
/// non-digit. Anything else gives 0.
fn c_atoi(s: &str) -> i32 {
    let t = s.trim_start();
    let bytes = t.as_bytes();
    let mut i = 0;
    let neg = match bytes.first() {
        Some(b'-') => {
            i = 1;
            true
        }
        Some(b'+') => {
            i = 1;
            false
        }
        _ => false,
    };
    let start = i;
    let mut value: i64 = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value.saturating_mul(10).saturating_add((bytes[i] - b'0') as i64);
        i += 1;
    }
    if i == start {
        return 0;
    }
    let value = if neg { -value } else { value };
    value.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_c() {
        let cfg = Config::default();
        assert_eq!(cfg.audio_quality, AudioQuality::High);
        assert_eq!(cfg.volume, 0);
        assert_eq!(cfg.history, 5);
        assert_eq!(cfg.max_retry, 5);
        assert_eq!(cfg.timeout, 30);
        assert_eq!(cfg.buffer_seconds, 5);
        assert_eq!(cfg.gain_mul, 1.0);
        assert_eq!(cfg.autoselect, true);
        assert_eq!(cfg.rpc_host, "tuner.pandora.com");
        assert_eq!(cfg.rpc_tls_port, "443");
        assert_eq!(cfg.partner_user, "android");
        assert_eq!(cfg.partner_password, "AC7IBG09A3DTSYM4R41UJWL07VLN8JI7");
        assert_eq!(cfg.device, "android-generic");
        assert_eq!(cfg.inkey, "R=U!LH$O2B#");
        assert_eq!(cfg.outkey, "6#26FRL$ZWD");
    }

    #[test]
    fn parses_app_keys() {
        let text = "# comment\n\
                    user = me@example.test\n\
                    password = secret=with=equals\n\
                    audio_quality = medium\n\
                    volume = -6\n";
        let (cfg, notes) = parse_config(text);
        assert_eq!(cfg.username.as_deref(), Some("me@example.test"));
        assert_eq!(cfg.password.as_deref(), Some("secret=with=equals"));
        assert_eq!(cfg.audio_quality, AudioQuality::Medium);
        assert_eq!(cfg.volume, -6);
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn parse_rules_match_c() {
        // One leading space is stripped from the value, the rest is kept.
        let (cfg, _) = parse_config("volume =   -3 \nhistory\t= 9\r\n");
        assert_eq!(cfg.volume, -3);
        assert_eq!(cfg.history, 9);

        // No '=' and non-empty: invalid line. Empty and comment lines: fine.
        let (cfg, notes) = parse_config("\n   \n# c\nnonsense\nno = \n");
        assert_eq!(cfg, Config::default());
        let _ = &cfg;
        assert!(notes.iter().any(|n| n.contains("Invalid line at line 4")));

        // Unknown key is ignored with a note; later keys override earlier ones.
        let (cfg, notes) = parse_config("bogus = 1\nvolume = 1\nvolume = 2\n");
        assert_eq!(cfg.volume, 2);
        assert!(notes.iter().any(|n| n.contains("Unrecognized key bogus at line 1")));

        // Unknown audio quality keeps the current value.
        let (cfg, _) = parse_config("audio_quality = ultra\n");
        assert_eq!(cfg.audio_quality, AudioQuality::High);
        let (cfg, _) = parse_config("audio_quality = low\naudio_quality = bad\n");
        assert_eq!(cfg.audio_quality, AudioQuality::Low);

        // atoi semantics for volume.
        let (cfg, _) = parse_config("volume = 12abc\n");
        assert_eq!(cfg.volume, 12);
        let (cfg, _) = parse_config("volume = nope\n");
        assert_eq!(cfg.volume, 0);
    }

    #[test]
    fn parses_fixture_keys() {
        let text = "user = u\npassword = p\naudio_quality = medium\nvolume = 0\n\
                    rpc_host = 127.0.0.1\nrpc_tls_port = 12345\nca_bundle = /tmp/cert.pem\n\
                    audio_pipe = /tmp/fifo\n";
        let (cfg, notes) = parse_config(text);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(cfg.rpc_host, "127.0.0.1");
        assert_eq!(cfg.rpc_tls_port, "12345");
        assert_eq!(cfg.ca_bundle.as_deref(), Some("/tmp/cert.pem"));
        assert_eq!(cfg.audio_pipe.as_deref(), Some("/tmp/fifo"));
    }

    #[test]
    fn password_command_runs_and_trims() {
        let mut cfg = Config::default();
        cfg.password = Some("fallback".into());
        #[cfg(target_os = "windows")]
        let command = "echo from-cmd";
        #[cfg(not(target_os = "windows"))]
        let command = "printf 'from-cmd\\n'";
        cfg.password_command = Some(command.into());
        assert_eq!(cfg.resolve_password().unwrap(), "from-cmd");

        cfg.password_command = None;
        assert_eq!(cfg.resolve_password().unwrap(), "fallback");

        cfg.password_command = Some("exit 3".into());
        assert!(cfg.resolve_password().is_err());
    }

}
