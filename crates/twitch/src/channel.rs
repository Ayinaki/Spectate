use crate::Error;

/// Trim, drop a leading `#`, and lowercase a channel login.
///
/// Twitch logins are 1-25 letters, digits, or underscores. Rejecting anything
/// else keeps the login safe to put in a path.
pub fn normalize_channel(raw: &str) -> Result<String, Error> {
    let channel = raw
        .trim()
        .trim_start_matches('#')
        .trim()
        .to_ascii_lowercase();

    if channel.is_empty()
        || channel.len() > 25
        || !channel
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return Err(Error::InvalidChannel);
    }

    Ok(channel)
}

#[cfg(test)]
mod tests {
    use super::normalize_channel;

    #[test]
    fn trims_whitespace_and_a_leading_hash() {
        assert_eq!(
            normalize_channel("  #TwitchPresents ").unwrap(),
            "twitchpresents"
        );
    }

    #[test]
    fn keeps_digits_and_underscores() {
        assert_eq!(normalize_channel("channel_7").unwrap(), "channel_7");
    }

    #[test]
    fn rejects_empty_names() {
        assert!(normalize_channel(" # ").is_err());
    }

    #[test]
    fn rejects_spaces_and_long_names() {
        assert!(normalize_channel("bad name").is_err());
        assert!(normalize_channel(&"a".repeat(26)).is_err());
    }
}
