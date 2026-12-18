use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// Login data read from a pianobar config file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoginConfig {
    pub user: Option<String>,
    pub password: Option<String>,
    pub password_command: Option<String>,
}

impl LoginConfig {
    /// True when pianobar can log in without asking for input.
    pub fn has_login(&self) -> bool {
        self.user.as_deref().is_some_and(|user| !user.is_empty())
            && (self
                .password
                .as_deref()
                .is_some_and(|value| !value.is_empty())
                || self
                    .password_command
                    .as_deref()
                    .is_some_and(|value| !value.is_empty()))
    }
}

fn non_empty_env(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

/// pianobar's default config path.
///
/// On macOS and Linux this is `$XDG_CONFIG_HOME/pianobar/config`, with
/// `$HOME/.config` when `XDG_CONFIG_HOME` is unset. On Windows this is
/// `%APPDATA%\pianobar\config`, with `%USERPROFILE%\.config` when `APPDATA`
/// is unset.
pub fn default_config_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        windows_config_path(non_empty_env("APPDATA"), non_empty_env("USERPROFILE"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        unix_config_path(non_empty_env("XDG_CONFIG_HOME"), non_empty_env("HOME"))
    }
}

#[cfg(target_os = "windows")]
fn windows_config_path(
    appdata: Option<std::ffi::OsString>,
    userprofile: Option<std::ffi::OsString>,
) -> PathBuf {
    appdata
        .map(PathBuf::from)
        .or_else(|| userprofile.map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join("pianobar")
        .join("config")
}

#[cfg(not(target_os = "windows"))]
fn unix_config_path(
    xdg_config_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
) -> PathBuf {
    xdg_config_home
        .map(PathBuf::from)
        .or_else(|| home.map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join("pianobar")
        .join("config")
}

/// Read the login keys from a pianobar config file.
/// A missing file gives an empty login config.
pub fn load_login(path: &Path) -> Result<LoginConfig> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LoginConfig::default());
        }
        Err(error) => {
            return Err(error).with_context(|| format!("read config {}", path.display()));
        }
    };
    Ok(parse_login(&text))
}

/// Parse `user`, `password` and `password_command` like pianobar does.
pub fn parse_login(text: &str) -> LoginConfig {
    let mut login = LoginConfig::default();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim_end();
        // pianobar strips at most one leading space from the value.
        let value = value.strip_prefix(' ').unwrap_or(value);
        match key {
            "user" => login.user = Some(value.to_owned()),
            "password" => login.password = Some(value.to_owned()),
            "password_command" => login.password_command = Some(value.to_owned()),
            _ => {}
        }
    }
    login
}

/// Write `user` and `password` to a pianobar config file.
/// Other lines and keys stay as they are. When `password` is `None`,
/// the existing password or password_command line is kept.
/// The file is private: mode 0600 on Unix.
pub fn save_login(path: &Path, user: &str, password: Option<&str>) -> Result<()> {
    if user.trim().is_empty() {
        bail!("enter your Pandora email");
    }
    if let Some(password) = password {
        if password.is_empty() {
            bail!("enter your Pandora password");
        }
        if password.contains('\n') || password.contains('\r') {
            bail!("password must not contain a line break");
        }
    }
    if user.contains('\n') || user.contains('\r') {
        bail!("email must not contain a line break");
    }

    let existing = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(error).with_context(|| format!("read config {}", path.display()));
        }
    };

    let mut lines: Vec<String> = existing.lines().map(str::to_owned).collect();
    let mut saw_user = false;
    let mut saw_password = false;
    let mut updated = Vec::with_capacity(lines.len() + 2);
    for line in lines.drain(..) {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            updated.push(line);
            continue;
        }
        let key = trimmed
            .split_once('=')
            .map(|(key, _)| key.trim_end())
            .unwrap_or("");
        match key {
            "user" => {
                if !saw_user {
                    updated.push(format!("user = {}", user.trim()));
                    saw_user = true;
                }
            }
            "password" => {
                if let Some(password) = password {
                    if !saw_password {
                        updated.push(format!("password = {password}"));
                        saw_password = true;
                    }
                } else {
                    updated.push(line);
                }
            }
            _ => updated.push(line),
        }
    }
    if !saw_user {
        updated.push(format!("user = {}", user.trim()));
    }
    if let Some(password) = password {
        if !saw_password {
            updated.push(format!("password = {password}"));
        }
    }

    let mut content = updated.join("\n");
    content.push('\n');

    if let Some(parent) = path.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent)
                .with_context(|| format!("create config folder {}", parent.display()))?;
            set_private_dir(parent)?;
        }
    }

    let temp_path = path.with_extension("tmp");
    write_private_file(&temp_path, content.as_bytes())
        .with_context(|| format!("write config {}", temp_path.display()))?;
    if let Err(error) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(error).with_context(|| format!("replace config {}", path.display()));
    }
    Ok(())
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = fs::File::create(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn set_private_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_login_keys_and_ignores_other_keys() {
        let login = parse_login(
            "# comment\nuser = me@example.com\naudio_quality = high\npassword = s3cret\n",
        );
        assert_eq!(login.user.as_deref(), Some("me@example.com"));
        assert_eq!(login.password.as_deref(), Some("s3cret"));
        assert!(login.has_login());
    }

    #[test]
    fn user_without_password_is_not_enough() {
        let login = parse_login("user = me@example.com\n");
        assert!(!login.has_login());
    }

    #[test]
    fn password_command_is_enough() {
        let login = parse_login("user = me@example.com\npassword_command = pass show pandora\n");
        assert!(login.has_login());
    }

    #[test]
    fn writes_and_updates_login_and_keeps_other_keys() {
        let dir = std::env::temp_dir().join(format!("pianobox-config-test-{}", std::process::id()));
        let path = dir.join("pianobar").join("config");
        let _ = fs::remove_dir_all(&dir);

        save_login(&path, "me@example.com", Some("first")).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("user = me@example.com"));
        assert!(text.contains("password = first"));

        fs::write(
            &path,
            "# keep me\naudio_quality = low\nuser = old@example.com\npassword = old\n",
        )
        .unwrap();
        save_login(&path, "new@example.com", Some("new-pass")).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "# keep me\naudio_quality = low\nuser = new@example.com\npassword = new-pass\n"
        );
        assert_eq!(
            load_login(&path).unwrap().user.as_deref(),
            Some("new@example.com")
        );

        save_login(&path, "new@example.com", None).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("password = new-pass"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_config_path_prefers_appdata() {
        use std::ffi::OsString;
        assert_eq!(
            windows_config_path(
                Some(OsString::from(r"C:\Users\me\AppData\Roaming")),
                Some(OsString::from(r"C:\Users\me")),
            ),
            PathBuf::from(r"C:\Users\me\AppData\Roaming\pianobar\config")
        );
        assert_eq!(
            windows_config_path(None, Some(OsString::from(r"C:\Users\me"))),
            PathBuf::from(r"C:\Users\me\.config\pianobar\config")
        );
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn unix_config_path_uses_xdg_or_home() {
        use std::ffi::OsString;
        assert_eq!(
            unix_config_path(
                Some(OsString::from("/tmp/xdg")),
                Some(OsString::from("/home/me")),
            ),
            PathBuf::from("/tmp/xdg/pianobar/config")
        );
        assert_eq!(
            unix_config_path(None, Some(OsString::from("/home/me"))),
            PathBuf::from("/home/me/.config/pianobar/config")
        );
    }
}
