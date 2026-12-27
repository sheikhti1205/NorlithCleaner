//! Read-only validation of local profile files before a trial generation enables
//! normal writes.

/// Validates one profile file's basic encoding without modifying it.
pub fn validate_profile_file(name: &str, bytes: &[u8]) -> Result<(), String> {
    if name.ends_with(".json") {
        if bytes.is_empty() {
            return Err(format!("The profile file '{name}' is empty."));
        }
        serde_json::from_slice::<serde_json::Value>(bytes)
            .map_err(|error| format!("The profile file '{name}' is not valid JSON: {error}"))?;
    } else if std::str::from_utf8(bytes).is_err() {
        return Err(format!("The profile file '{name}' is not UTF-8 text."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_validation_accepts_json_and_text_and_rejects_damage() {
        validate_profile_file("settings.json", b"{\"version\":1}").unwrap();
        validate_profile_file("history.json", b"[1,2,3]").unwrap();
        validate_profile_file("activity.txt", b"norlith-activity\t1\n").unwrap();
        assert!(validate_profile_file("settings.json", b"").is_err());
        assert!(validate_profile_file("settings.json", b"{ broken").is_err());
        assert!(validate_profile_file("activity.txt", &[0xff, 0xfe]).is_err());
    }
}
