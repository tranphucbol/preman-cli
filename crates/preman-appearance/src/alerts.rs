//! Which corner of the workspace the window's floating alerts stand in (record 097).

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum AlertPosition {
    /// Over the end of the response, away from the request line, the tabs and Send.
    #[default]
    BottomRight,
    /// Over the end of the tab strip, where the eye already is when a request goes out.
    TopRight,
}

impl AlertPosition {
    pub const ALL: [AlertPosition; 2] = [AlertPosition::BottomRight, AlertPosition::TopRight];

    pub const fn as_str(self) -> &'static str {
        match self {
            AlertPosition::BottomRight => "bottom-right",
            AlertPosition::TopRight => "top-right",
        }
    }

    /// An unknown position is bottom right, the default.
    pub fn parse(name: &str) -> AlertPosition {
        AlertPosition::ALL
            .into_iter()
            .find(|position| position.as_str() == name)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_each_position_when_named_then_it_parses_back() {
        for position in AlertPosition::ALL {
            assert_eq!(AlertPosition::parse(position.as_str()), position);
        }
    }

    #[test]
    fn given_an_unknown_name_when_parsed_then_bottom_right() {
        assert_eq!(AlertPosition::parse("middle"), AlertPosition::BottomRight);
    }
}
