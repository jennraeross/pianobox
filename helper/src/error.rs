//! Error codes and messages, ported from `libpiano/piano.c` and `piano.h`.

use std::fmt;

/// Pandora error code offset (see `PIANO_RET_OFFSET` in `piano.h`).
pub const PANDORA_OFFSET: i32 = 1024;

/// Result of a Pandora call. Mirrors the values of `PianoReturn_t` that the
/// helper can see, plus Pandora API error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PianoReturn {
    /// `PIANO_RET_ERR`: unknown error.
    Unknown,
    /// `PIANO_RET_OK`: "Everything is fine :)".
    Ok,
    /// `PIANO_RET_INVALID_RESPONSE`.
    InvalidResponse,
    /// `PIANO_RET_OUT_OF_MEMORY`.
    OutOfMemory,
    /// `PIANO_RET_INVALID_LOGIN`: user login with wrong email or password.
    InvalidLogin,
    /// `PIANO_RET_QUALITY_UNAVAILABLE`.
    QualityUnavailable,
    /// `PIANO_RET_GCRY_ERR`: cipher setup failed.
    CryptoInit,
    /// A Pandora API error with the given API code (for example 1002).
    Pandora(i32),
}

impl PianoReturn {
    /// Build a Pandora error from the `code` field of a failed reply.
    pub fn pandora(code: i32) -> Self {
        PianoReturn::Pandora(code)
    }

    /// The user-facing message, same text as `PianoErrorToStr` in C.
    pub fn message(self) -> &'static str {
        match self {
            PianoReturn::Ok => "Everything is fine :)",
            PianoReturn::Unknown => "Unknown.",
            PianoReturn::InvalidResponse => "Invalid response.",
            PianoReturn::OutOfMemory => "Out of memory.",
            PianoReturn::InvalidLogin => "Wrong email address or password.",
            PianoReturn::QualityUnavailable => "Selected audio quality is not available.",
            PianoReturn::CryptoInit => "libgcrypt initialization failed.",
            PianoReturn::Pandora(code) => pandora_message(code),
        }
    }
}

fn pandora_message(code: i32) -> &'static str {
    match code {
        0 => "Internal error.",
        1 => "Maintenance mode.",
        12 => "Pandora is not available in your country. Set up a control proxy (see manpage).",
        1000 => "Read only mode. Try again later.",
        1001 => "Invalid auth token.",
        1002 => "Invalid partner login.",
        1003 => "Listener not authorized.",
        1005 => "Max number of stations reached.",
        1006 => "Station does not exist.",
        1008 => "Call not allowed.",
        1010 => "Invalid partner credentials.",
        1039 => "Access denied. Try again later.",
        _ => "No error message available.",
    }
}

impl fmt::Display for PianoReturn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_match_c() {
        assert_eq!(PianoReturn::Ok.message(), "Everything is fine :)");
        assert_eq!(PianoReturn::Unknown.message(), "Unknown.");
        assert_eq!(PianoReturn::InvalidResponse.message(), "Invalid response.");
        assert_eq!(PianoReturn::OutOfMemory.message(), "Out of memory.");
        assert_eq!(
            PianoReturn::InvalidLogin.message(),
            "Wrong email address or password."
        );
        assert_eq!(
            PianoReturn::QualityUnavailable.message(),
            "Selected audio quality is not available."
        );
        assert_eq!(
            PianoReturn::CryptoInit.message(),
            "libgcrypt initialization failed."
        );
    }

    #[test]
    fn pandora_messages_match_c() {
        let cases = [
            (0, "Internal error."),
            (1, "Maintenance mode."),
            (12, "Pandora is not available in your country. Set up a control proxy (see manpage)."),
            (1000, "Read only mode. Try again later."),
            (1001, "Invalid auth token."),
            (1002, "Invalid partner login."),
            (1003, "Listener not authorized."),
            (1005, "Max number of stations reached."),
            (1006, "Station does not exist."),
            (1008, "Call not allowed."),
            (1010, "Invalid partner credentials."),
            (1039, "Access denied. Try again later."),
            (9999, "No error message available."),
        ];
        for (code, msg) in cases {
            assert_eq!(PianoReturn::Pandora(code).message(), msg, "code {code}");
        }
    }
}
