//! What a SQL request's sidebar row and tab show in the verb's place (record 133).

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SqlMark {
    /// `SQL` in the verb colour, like `GET` and `KAFKA`: the rows read as one list of verbs.
    #[default]
    Label,
    /// The logo of the database the request reaches in the session's environment.
    Logo,
}

impl SqlMark {
    pub const ALL: [SqlMark; 2] = [SqlMark::Label, SqlMark::Logo];

    pub const fn as_str(self) -> &'static str {
        match self {
            SqlMark::Label => "label",
            SqlMark::Logo => "logo",
        }
    }

    /// An unknown mark is the label, the default.
    pub fn parse(name: &str) -> SqlMark {
        SqlMark::ALL
            .into_iter()
            .find(|mark| mark.as_str() == name)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_the_logo_preference_when_unknown_then_it_reads_as_the_label() {
        for mark in SqlMark::ALL {
            assert_eq!(SqlMark::parse(mark.as_str()), mark);
        }
        assert_eq!(SqlMark::parse("icon"), SqlMark::Label);
    }
}
