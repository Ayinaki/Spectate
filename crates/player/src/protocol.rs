use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    LoadFile(String),
    SetPaused(bool),
    SetVolume(f32),
    SetSpeed(f64),
    Seek(f64),
    /// Seek by an offset inside the demuxer's seekable range. The live
    /// proxy window keeps recent segments, so a back step can use this.
    SeekRelative(f64),
    SetHardwareDecode(bool),
    SetCaptionProperty(&'static str, String),
    /// Drop or restore video decoding for audio-only playback. Audio and the
    /// rest of the session keep running either way.
    SetAudioOnly(bool),
    Stop,
    Quit,
    OsdOverlay {
        id: u64,
        format: &'static str,
        data: &'static str,
    },
    ObserveProperty {
        id: u64,
        name: &'static str,
    },
    /// mpv sends no `log-message` events until a client asks for a level, and
    /// the default is `no`. Without this the failure ring stays empty.
    RequestLogMessages(&'static str),
    /// Write the current video frame to a file as a PNG.
    ScreenshotToFile(String),
}

impl Command {
    pub fn to_line(&self) -> String {
        format!("{}\n", json!({ "command": self.command_json() }))
    }

    /// The same command with a request id, so its reply can be matched to it.
    pub fn to_line_with_id(&self, request_id: u64) -> String {
        format!(
            "{}\n",
            json!({ "command": self.command_json(), "request_id": request_id })
        )
    }

    /// The mpv command word, for a log line.
    pub fn name(&self) -> &'static str {
        match self {
            Self::LoadFile(_) => "loadfile",
            Self::SetPaused(_)
            | Self::SetVolume(_)
            | Self::SetSpeed(_)
            | Self::SetHardwareDecode(_)
            | Self::SetCaptionProperty(_, _)
            | Self::SetAudioOnly(_) => "set_property",
            Self::Seek(_) | Self::SeekRelative(_) => "seek",
            Self::Stop => "stop",
            Self::Quit => "quit",
            Self::OsdOverlay { .. } => "osd-overlay",
            Self::ObserveProperty { .. } => "observe_property",
            Self::RequestLogMessages(_) => "request_log_messages",
            Self::ScreenshotToFile(_) => "screenshot-to-file",
        }
    }

    fn command_json(&self) -> Value {
        match self {
            Self::LoadFile(url) => json!(["loadfile", url, "replace"]),
            Self::SetPaused(paused) => json!(["set_property", "pause", paused]),
            Self::SetVolume(volume) => json!(["set_property", "volume", volume]),
            Self::SetSpeed(speed) => json!(["set_property", "speed", speed]),
            Self::SetCaptionProperty(name, value) => json!(["set_property", name, value]),
            // A keyframe seek can land behind the target and leave playback
            // inside the muted range it was meant to skip. Exact keeps one
            // skip to one seek.
            Self::Seek(seconds) => json!(["seek", seconds, "absolute+exact"]),
            Self::SeekRelative(seconds) => json!(["seek", seconds, "relative+exact"]),
            Self::SetHardwareDecode(enabled) => {
                json!([
                    "set_property",
                    "hwdec",
                    if *enabled { "auto-safe" } else { "no" }
                ])
            }
            Self::SetAudioOnly(audio_only) => {
                json!([
                    "set_property",
                    "vid",
                    if *audio_only { "no" } else { "auto" }
                ])
            }
            Self::Stop => json!(["stop"]),
            Self::Quit => json!(["quit"]),
            Self::OsdOverlay { id, format, data } => {
                json!(["osd-overlay", id, format, data])
            }
            Self::ObserveProperty { id, name } => json!(["observe_property", id, name]),
            Self::RequestLogMessages(level) => json!(["request_log_messages", level]),
            Self::ScreenshotToFile(path) => json!(["screenshot-to-file", path, "video"]),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    FileLoaded,
    /// Playback started after a file load or a seek. mpv starts playback only
    /// once the first video frame is rendered, so this is the first moment the
    /// output window holds a picture.
    PlaybackRestart,
    EndFile {
        reason: String,
    },
    /// One mpv log line. The player keeps the recent ones so a failure can
    /// report what mpv's own libraries said about the stream.
    LogMessage {
        prefix: String,
        level: String,
        text: String,
    },
    PropertyChange {
        name: String,
        value: Value,
    },
    Reply {
        request_id: Option<u64>,
        error: String,
        data: Value,
    },
    Other(String),
}

/// Parse one JSON object from mpv. Unknown events stay intact for logging.
pub fn parse_line(line: &str) -> Option<Event> {
    let value: Value = serde_json::from_str(line).ok()?;

    if let Some(event) = value.get("event").and_then(Value::as_str) {
        return Some(match event {
            "file-loaded" => Event::FileLoaded,
            "playback-restart" => Event::PlaybackRestart,
            "end-file" => Event::EndFile {
                reason: value
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            },
            "log-message" => Event::LogMessage {
                prefix: text_field(&value, "prefix"),
                level: text_field(&value, "level"),
                text: text_field(&value, "text"),
            },
            "property-change" => Event::PropertyChange {
                name: value
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                value: value.get("data").cloned().unwrap_or(Value::Null),
            },
            other => Event::Other(other.to_string()),
        });
    }

    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Some(Event::Reply {
            request_id: value.get("request_id").and_then(Value::as_u64),
            error: error.to_string(),
            data: value.get("data").cloned().unwrap_or(Value::Null),
        });
    }

    None
}

fn text_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Command, Event, parse_line};

    #[test]
    fn serializes_commands_as_one_json_line() {
        let line = Command::LoadFile("https://example.test/stream.m3u8".to_string()).to_line();
        assert!(line.ends_with('\n'));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(line.trim()).unwrap(),
            json!({"command": ["loadfile", "https://example.test/stream.m3u8", "replace"]})
        );

        assert_eq!(
            Command::SetPaused(true).to_line(),
            "{\"command\":[\"set_property\",\"pause\",true]}\n"
        );
        assert_eq!(
            Command::SetSpeed(1.25).to_line(),
            "{\"command\":[\"set_property\",\"speed\",1.25]}\n"
        );
        assert_eq!(
            Command::Seek(91.5).to_line(),
            "{\"command\":[\"seek\",91.5,\"absolute+exact\"]}\n"
        );
        assert_eq!(
            Command::SeekRelative(-10.0).to_line(),
            "{\"command\":[\"seek\",-10.0,\"relative+exact\"]}\n"
        );
        assert_eq!(
            Command::SetHardwareDecode(false).to_line(),
            "{\"command\":[\"set_property\",\"hwdec\",\"no\"]}\n"
        );
        assert_eq!(
            Command::SetAudioOnly(true).to_line(),
            "{\"command\":[\"set_property\",\"vid\",\"no\"]}\n"
        );
        assert_eq!(
            Command::SetAudioOnly(false).to_line(),
            "{\"command\":[\"set_property\",\"vid\",\"auto\"]}\n"
        );
        let icon = r#"{\an9\p1\c&H0000FF&}"#;
        let overlay = Command::OsdOverlay {
            id: 1,
            format: "ass-events",
            data: icon,
        };
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(overlay.to_line().trim()).unwrap(),
            json!({"command": ["osd-overlay", 1, "ass-events", icon]})
        );
        assert_eq!(
            Command::ObserveProperty {
                id: 3,
                name: "width"
            }
            .to_line(),
            "{\"command\":[\"observe_property\",3,\"width\"]}\n"
        );
    }

    #[test]
    fn parses_mpv_events() {
        assert_eq!(
            parse_line(r#"{"event":"file-loaded"}"#),
            Some(Event::FileLoaded)
        );
        assert_eq!(
            parse_line(r#"{"event":"playback-restart"}"#),
            Some(Event::PlaybackRestart)
        );
        assert_eq!(
            parse_line(r#"{"event":"end-file","reason":"eof"}"#),
            Some(Event::EndFile {
                reason: "eof".to_string()
            })
        );
        assert_eq!(
            parse_line(r#"{"event":"property-change","name":"width","data":1920}"#),
            Some(Event::PropertyChange {
                name: "width".to_string(),
                value: json!(1920)
            })
        );
    }

    #[test]
    fn parses_a_log_message_event() {
        assert_eq!(
            parse_line(
                r#"{"event":"log-message","prefix":"ffmpeg/demuxer","level":"warn","text":"hls: Failed to reload playlist"}"#
            ),
            Some(Event::LogMessage {
                prefix: "ffmpeg/demuxer".to_string(),
                level: "warn".to_string(),
                text: "hls: Failed to reload playlist".to_string(),
            })
        );
        assert_eq!(
            parse_line(r#"{"event":"log-message"}"#),
            Some(Event::LogMessage {
                prefix: String::new(),
                level: String::new(),
                text: String::new(),
            })
        );
    }

    #[test]
    fn parses_replies_and_ignores_noise() {
        assert_eq!(
            parse_line(r#"{"request_id":4,"error":"success","data":1920}"#),
            Some(Event::Reply {
                request_id: Some(4),
                error: "success".to_string(),
                data: json!(1920)
            })
        );
        assert_eq!(parse_line("not json"), None);
        assert_eq!(
            parse_line(r#"{"event":"audio-reconfig"}"#),
            Some(Event::Other("audio-reconfig".to_string()))
        );
    }

    /// A partial write, a JSON scalar, or an object with neither field is not
    /// an event. Guessing here would report a stop or a property change that
    /// never happened.
    #[test]
    fn a_malformed_line_never_becomes_a_playback_event() {
        for line in [
            "",
            "   ",
            "{",
            "null",
            "[]",
            "42",
            r#"{"request_id":7,"data":1920}"#,
            r#"{"event":null,"data":1}"#,
        ] {
            assert_eq!(parse_line(line), None, "{line:?}");
        }
    }

    /// A long ffmpeg line, such as a playlist dump, must arrive whole: the log
    /// ring and the single log line are built from this text.
    #[test]
    fn a_megabyte_log_line_is_kept_whole() {
        let text = "hls: ".to_string() + &"x".repeat(1024 * 1024);
        let line = serde_json::json!({
            "event": "log-message",
            "prefix": "ffmpeg",
            "level": "info",
            "text": text,
        })
        .to_string();

        let Some(Event::LogMessage { text: parsed, .. }) = parse_line(&line) else {
            panic!("expected a log message");
        };
        assert_eq!(parsed.len(), text.len());
    }

    /// Only reason `eof` is a dropped live stream. An end-file with no reason
    /// must read as empty, or a plain stop would take the reconnect path.
    #[test]
    fn an_end_file_without_a_reason_is_not_an_eof() {
        assert_eq!(
            parse_line(r#"{"event":"end-file"}"#),
            Some(Event::EndFile {
                reason: String::new()
            })
        );
    }

    /// A property mpv cannot report carries no data field. The event must still
    /// arrive, so the stats can tell "unknown" from "unchanged".
    #[test]
    fn a_property_change_without_data_still_reports_the_property() {
        assert_eq!(
            parse_line(r#"{"event":"property-change","name":"pause"}"#),
            Some(Event::PropertyChange {
                name: "pause".to_string(),
                value: serde_json::Value::Null
            })
        );
    }
}
