//! Which server a connection url names, and the url as it may be shown.

use preman_errors::PremanError;

const MYSQL_SCHEMES: [&str; 3] = ["mysql", "mariadb", "tidb"];
const POSTGRES_SCHEMES: [&str; 2] = ["postgres", "postgresql"];
const SQLITE_SCHEME: &str = "sqlite";
/// What a password is replaced with wherever a url is shown or recorded (decision 15).
pub const MASKED_PASSWORD: &str = "•••••";
const SUPPORTED_SCHEMES: &str = "mysql://, tidb://, postgres://, sqlite:";

/// The SQL a statement is written in, from the connection url's scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    /// MySQL, MariaDB and TiDB: TiDB is told apart once connected, by its version string.
    Mysql,
    Postgres,
    Sqlite,
}

impl Dialect {
    /// The url's scheme decides; anything else is an error naming the schemes there are.
    pub fn of_url(url: &str) -> Result<Self, PremanError> {
        let scheme = url
            .split_once(':')
            .map(|(scheme, _)| scheme.trim().to_ascii_lowercase())
            .unwrap_or_default();
        if MYSQL_SCHEMES.contains(&scheme.as_str()) {
            Ok(Self::Mysql)
        } else if POSTGRES_SCHEMES.contains(&scheme.as_str()) {
            Ok(Self::Postgres)
        } else if scheme == SQLITE_SCHEME {
            Ok(Self::Sqlite)
        } else {
            Err(PremanError::new(format!(
                "connection url \"{}\" names no database preman runs",
                mask_password(url)
            ))
            .with_details([format!("start it with one of {SUPPORTED_SCHEMES}")]))
        }
    }

    /// What the request bar and the CLI call it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Mysql => "MySQL",
            Self::Postgres => "Postgres",
            Self::Sqlite => "SQLite",
        }
    }

    /// The lower-case name the wire and the history carry.
    pub fn name(self) -> &'static str {
        match self {
            Self::Mysql => "mysql",
            Self::Postgres => "postgres",
            Self::Sqlite => "sqlite",
        }
    }

    /// The character that opens and closes a quoted name.
    pub fn identifier_quote(self) -> char {
        match self {
            Self::Mysql => '`',
            Self::Postgres | Self::Sqlite => '"',
        }
    }
}

/// `url` with the password of its user info replaced by [`MASKED_PASSWORD`]; a url without one
/// is returned as it is.
pub fn mask_password(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let Some(at) = authority.rfind('@') else {
        return url.to_owned();
    };
    let (user_info, host) = authority.split_at(at);
    match user_info.split_once(':') {
        Some((user, password)) if !password.is_empty() => {
            format!("{scheme}://{user}:{MASKED_PASSWORD}{host}{tail}")
        }
        _ => url.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_each_scheme_when_read_then_dialect_follows_it() {
        assert_eq!(Dialect::of_url("mysql://a@h/db").ok(), Some(Dialect::Mysql));
        assert_eq!(
            Dialect::of_url("tidb://a@h:4000/db").ok(),
            Some(Dialect::Mysql)
        );
        assert_eq!(
            Dialect::of_url("postgresql://h/db").ok(),
            Some(Dialect::Postgres)
        );
        assert_eq!(Dialect::of_url("sqlite:./a.db").ok(), Some(Dialect::Sqlite));
        assert!(Dialect::of_url("redis://h").is_err());
    }

    #[test]
    fn given_connection_url_when_recorded_in_history_then_password_is_masked() {
        assert_eq!(
            mask_password("mysql://app:s3cret@db.internal:3306/orders?ssl-mode=REQUIRED"),
            "mysql://app:•••••@db.internal:3306/orders?ssl-mode=REQUIRED"
        );
        assert_eq!(mask_password("postgres://app@h/db"), "postgres://app@h/db");
        assert_eq!(mask_password("sqlite:./a.db"), "sqlite:./a.db");
    }
}
