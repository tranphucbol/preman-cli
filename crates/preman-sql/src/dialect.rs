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
        let scheme = scheme_of(url);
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

/// The product a connection reaches, which the window draws as a logo. The url's scheme names
/// it before a run; after one, the server's own answer is truer, since a `mysql://` url can reach
/// TiDB or MariaDB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brand {
    Mysql,
    Mariadb,
    Tidb,
    Postgres,
    Sqlite,
}

const BRANDS: [Brand; 5] = [
    Brand::Mysql,
    Brand::Mariadb,
    Brand::Tidb,
    Brand::Postgres,
    Brand::Sqlite,
];

impl Brand {
    /// The scheme names the product (each slug is a scheme); a scheme preman does not run names
    /// none.
    pub fn of_url(url: &str) -> Option<Self> {
        let scheme = scheme_of(url);
        if POSTGRES_SCHEMES.contains(&scheme.as_str()) {
            return Some(Self::Postgres);
        }
        Self::of_slug(&scheme)
    }

    /// The server label a run answers (`TiDB v8.5.1`, `MariaDB 11.4.2`, `Postgres 17.2`).
    pub fn of_server(label: &str) -> Option<Self> {
        let product = label.split_whitespace().next()?;
        BRANDS
            .into_iter()
            .find(|brand| brand.name().eq_ignore_ascii_case(product))
    }

    /// The slug the wire, the theme token and the logo are keyed by.
    pub fn of_slug(slug: &str) -> Option<Self> {
        BRANDS.into_iter().find(|brand| brand.slug() == slug)
    }

    /// The product's own name, as the request bar shows it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
            Self::Tidb => "TiDB",
            Self::Postgres => "Postgres",
            Self::Sqlite => "SQLite",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
            Self::Tidb => "tidb",
            Self::Postgres => "postgres",
            Self::Sqlite => "sqlite",
        }
    }
}

impl Dialect {
    /// MariaDB and TiDB speak MySQL's SQL.
    pub fn of_brand(brand: Brand) -> Self {
        match brand {
            Brand::Mysql | Brand::Mariadb | Brand::Tidb => Self::Mysql,
            Brand::Postgres => Self::Postgres,
            Brand::Sqlite => Self::Sqlite,
        }
    }
}

fn scheme_of(url: &str) -> String {
    url.split_once(':')
        .map(|(scheme, _)| scheme.trim().to_ascii_lowercase())
        .unwrap_or_default()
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
    fn given_each_scheme_when_read_then_brand_follows_it() {
        assert_eq!(Brand::of_url("mysql://a@h/db"), Some(Brand::Mysql));
        assert_eq!(Brand::of_url("MariaDB://a@h/db"), Some(Brand::Mariadb));
        assert_eq!(Brand::of_url("tidb://a@h:4000/db"), Some(Brand::Tidb));
        assert_eq!(Brand::of_url("postgresql://h/db"), Some(Brand::Postgres));
        assert_eq!(Brand::of_url("sqlite:./a.db"), Some(Brand::Sqlite));
        assert_eq!(Brand::of_url("redis://h"), None);
        assert_eq!(Brand::of_url("{{scheme}}://h"), None);
    }

    #[test]
    fn given_a_tidb_server_label_when_read_then_the_brand_is_tidb() {
        assert_eq!(Brand::of_server("TiDB v8.5.1"), Some(Brand::Tidb));
        assert_eq!(Brand::of_server("MariaDB 11.4.2"), Some(Brand::Mariadb));
        assert_eq!(Brand::of_server("MySQL 8.4.13"), Some(Brand::Mysql));
        assert_eq!(Brand::of_server("Postgres 17.2"), Some(Brand::Postgres));
        assert_eq!(Brand::of_server("SQLite 3.49.1"), Some(Brand::Sqlite));
        assert_eq!(Brand::of_server(""), None);
        assert_eq!(Dialect::of_brand(Brand::Tidb), Dialect::Mysql);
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
