use std::ops::RangeInclusive;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key(pub(crate) u16);

pub(crate) fn keys(text: &str) -> Result<Vec<Key>, String> {
    let mut keys = Vec::new();
    for token in text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
    {
        let upper = token.to_ascii_uppercase();
        let vk = match upper.as_str() {
            "BACKSPACE" => 0x08,
            "TAB" => 0x09,
            "ENTER" => 0x0D,
            "ESC" | "ESCAPE" => 0x1B,
            "SPACE" => 0x20,
            "LEFT" => 0x25,
            "UP" => 0x26,
            "RIGHT" => 0x27,
            "DOWN" => 0x28,
            _ => match upper.as_bytes() {
                [c @ (b'A'..=b'Z' | b'0'..=b'9')] => u16::from(*c),
                [b'F', n @ b'1'..=b'9'] => 0x70 + u16::from(*n - b'1'),
                [b'F', b'1', n @ b'0'..=b'2'] => 0x79 + u16::from(*n - b'0'),
                _ => {
                    return Err(format!(
                        "Unknown key: {token}. Separate keys with commas or spaces."
                    ));
                }
            },
        };
        if !keys.contains(&Key(vk)) {
            keys.push(Key(vk));
        }
    }
    if keys.is_empty() {
        Err("Enter at least one key.".into())
    } else {
        Ok(keys)
    }
}

pub(crate) const UNITS: [(&str, u64); 4] = [
    ("Milliseconds", 1),
    ("Seconds", 1_000),
    ("Minutes", 60_000),
    ("Hours", 3_600_000),
];

pub(crate) fn milliseconds(text: &str, unit: usize, field: &str) -> Result<u64, String> {
    text.trim()
        .parse::<u64>()
        .ok()
        .filter(|&value| value != 0)
        .and_then(|value| value.checked_mul(UNITS[unit].1))
        .ok_or_else(|| {
            format!("{field} must be a positive whole number that fits in milliseconds.")
        })
}

#[derive(Debug)]
pub(crate) struct Settings {
    pub(crate) keys: Vec<Key>,
    pub(crate) interval: RangeInclusive<u64>,
    pub(crate) hold: RangeInclusive<u64>,
    pub(crate) duration: Option<u64>,
    pub(crate) pause_on_focus_loss: bool,
}

impl Settings {
    pub(crate) fn new(
        keys: Vec<Key>,
        [interval_min, interval_max, hold_min, hold_max]: [u64; 4],
        duration: Option<u64>,
        pause_on_focus_loss: bool,
    ) -> Result<Self, String> {
        if interval_min > interval_max || hold_min > hold_max {
            return Err("Each minimum must be at most its maximum.".into());
        }
        if hold_max > interval_min {
            return Err(
                "Maximum hold must not exceed minimum interval (no overlapping keys).".into(),
            );
        }
        Ok(Self {
            keys,
            interval: interval_min..=interval_max,
            hold: hold_min..=hold_max,
            duration,
            pause_on_focus_loss,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_set_of_keys_and_rejects_unknowns() {
        assert_eq!(
            keys("w, A s\tD W left F12 2 esc Escape").unwrap(),
            vec![
                Key(87),
                Key(65),
                Key(83),
                Key(68),
                Key(0x25),
                Key(0x7B),
                Key(50),
                Key(0x1B)
            ]
        );
        assert!(keys("w, alt").is_err());
        assert!(keys(" , ").is_err());
    }

    #[test]
    fn converts_units_and_checks_overflow_and_zero() {
        for (unit, expected) in [2, 2_000, 120_000, 7_200_000].into_iter().enumerate() {
            assert_eq!(milliseconds(" 2 ", unit, "Input"), Ok(expected));
        }
        for value in ["0", "-1", "1.2", "18446744073709551615"] {
            assert!(milliseconds(value, 1, "Input").is_err());
        }
    }

    #[test]
    fn enforces_order_and_allows_back_to_back_presses() {
        let settings = Settings::new(keys("w").unwrap(), [75, 100, 10, 75], None, false).unwrap();
        assert_eq!(settings.interval, 75..=100);
        assert_eq!(settings.hold, 10..=75);
        assert_eq!(settings.keys, [Key(87)]);
        assert_eq!(settings.duration, None);
        assert!(!settings.pause_on_focus_loss);
        for values in [[80, 79, 10, 50], [80, 100, 51, 50], [80, 100, 10, 81]] {
            assert!(Settings::new(keys("w").unwrap(), values, Some(1), true).is_err());
        }
    }
}
