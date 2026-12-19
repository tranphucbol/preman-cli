//! A connection url and the fields the connection tab shows are one value (record 134): editing a
//! field rewrites the url, editing the url refills the fields. [`parse`] splits a url as written
//! and [`UrlParts::compose`] puts it back byte for byte, so a field edit changes only its own span
//! of the url. A `{{token}}` is never split or escaped: it stands for whatever the active
//! environment gives it, which may hold any character.

const OPEN: &str = "{{";
const CLOSE: &str = "}}";
const AUTHORITY: &str = "//";
const SCHEME_END: char = ':';
const QUERY_START: char = '?';
const PARAM_SEPARATOR: char = '&';
const PARAM_ASSIGN: char = '=';
const PATH_START: char = '/';
const USER_END: char = '@';
const PASSWORD_START: char = ':';
const PORT_START: char = ':';
const IPV6_OPEN: char = '[';
const IPV6_CLOSE: char = ']';
/// What a literal password is shown as (the same five dots `preman-sql` masks with).
pub const MASKED_PASSWORD: &str = "•••••";
/// The MySQL family's TLS parameter, as MySQL's own clients spell it.
const MYSQL_TLS_PARAM: &str = "ssl-mode";
/// The spelling `preman-sql` also accepts for the MySQL family, as libpq's.
const MYSQL_TLS_PARAM_ALIAS: &str = "sslmode";
const POSTGRES_TLS_PARAM: &str = "sslmode";
/// Postgres only: the schema unqualified names resolve against when a request names none.
pub const SCHEMA_PARAM: &str = "schema";
/// Characters a field value cannot hold as written: each would end its span of the url.
const ESCAPED: [(char, &str); 9] = [
    ('%', "%25"),
    ('@', "%40"),
    (':', "%3A"),
    ('/', "%2F"),
    ('?', "%3F"),
    ('#', "%23"),
    ('&', "%26"),
    ('=', "%3D"),
    (' ', "%20"),
];

/// A database a connection may name, from its url's scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Database {
    Mysql,
    Mariadb,
    Tidb,
    Postgres,
    Sqlite,
}

impl Database {
    /// What the database chip offers, in its order. MariaDB is read and kept, not offered.
    pub const CHOICES: [Database; 4] = [
        Database::Mysql,
        Database::Tidb,
        Database::Postgres,
        Database::Sqlite,
    ];

    /// The database a scheme names, case aside.
    pub fn of_scheme(scheme: &str) -> Option<Self> {
        match scheme.trim().to_ascii_lowercase().as_str() {
            "mysql" => Some(Self::Mysql),
            "mariadb" => Some(Self::Mariadb),
            "tidb" => Some(Self::Tidb),
            "postgres" | "postgresql" => Some(Self::Postgres),
            "sqlite" => Some(Self::Sqlite),
            _ => None,
        }
    }

    /// The database a url names, by its scheme.
    pub fn of_url(url: &str) -> Option<Self> {
        let (scheme, _) = url.split_once(SCHEME_END)?;
        if scheme.contains(OPEN) {
            return None;
        }
        Self::of_scheme(scheme)
    }

    /// The scheme picking it writes.
    pub fn scheme(self) -> &'static str {
        match self {
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
            Self::Tidb => "tidb",
            Self::Postgres => "postgres",
            Self::Sqlite => "sqlite",
        }
    }

    /// The product's name, as the chip and the picker show it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
            Self::Tidb => "TiDB",
            Self::Postgres => "Postgres",
            Self::Sqlite => "SQLite",
        }
    }

    /// The lower-case name the wire carries.
    pub fn slug(self) -> &'static str {
        self.scheme()
    }

    /// The port picking it sets; SQLite is a file and has none.
    pub fn default_port(self) -> Option<u16> {
        match self {
            Self::Mysql | Self::Mariadb => Some(3306),
            Self::Tidb => Some(4000),
            Self::Postgres => Some(5432),
            Self::Sqlite => None,
        }
    }

    /// SQLite names a file where the others name a server.
    pub fn is_file(self) -> bool {
        self == Self::Sqlite
    }

    fn is_mysql_family(self) -> bool {
        matches!(self, Self::Mysql | Self::Mariadb | Self::Tidb)
    }

    /// Whether the url's `{{token}}`-free form reaches the Postgres family.
    pub fn is_postgres(self) -> bool {
        self == Self::Postgres
    }
}

/// What the TLS select shows and writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tls {
    /// No TLS: `ssl-mode` absent or `DISABLED`, `sslmode=disable`.
    Off,
    /// TLS, any certificate: `ssl-mode=REQUIRED`, `sslmode=require`.
    Encrypt,
    /// TLS, the certificate checked against the host: `ssl-mode=VERIFY_IDENTITY`,
    /// `sslmode=verify-full`.
    VerifyIdentity,
    /// Anything else, kept as written: `VERIFY_CA`, `prefer`. Empty for a Postgres url without
    /// `sslmode`, which uses TLS when the server offers it.
    Written(String),
}

/// One `key=value` of the query, as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub key: String,
    pub value: String,
    /// `key=` rather than a bare `key`.
    assign: bool,
}

/// A url split into the spans the fields edit. Values are shown decoded; the flags remember the
/// separators an empty value still had, so [`UrlParts::compose`] writes back what was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlParts {
    /// The scheme as written: `postgresql` stays `postgresql`.
    pub scheme: String,
    pub database: Option<Database>,
    pub user: String,
    pub password: String,
    pub host: String,
    pub port: String,
    /// The database name, the path after the host.
    pub name: String,
    /// SQLite: the path after `sqlite:`, relative to the workspace root unless absolute.
    pub file: String,
    pub params: Vec<Param>,
    authority: bool,
    at: bool,
    password_colon: bool,
    port_colon: bool,
    slash: bool,
    query: bool,
}

impl UrlParts {
    /// An empty url for `database`, its default port set.
    pub fn for_database(database: Database) -> Self {
        let mut parts = Self {
            scheme: database.scheme().to_owned(),
            database: Some(database),
            user: String::new(),
            password: String::new(),
            host: String::new(),
            port: String::new(),
            name: String::new(),
            file: String::new(),
            params: Vec::new(),
            authority: !database.is_file(),
            at: false,
            password_colon: false,
            port_colon: false,
            slash: false,
            query: false,
        };
        if let Some(port) = database.default_port() {
            parts.port = port.to_string();
        }
        parts
    }

    /// The url, as [`parse`] read it with the edits made since.
    pub fn compose(&self) -> String {
        let mut url = format!("{}{SCHEME_END}", self.scheme);
        if self.database.is_some_and(Database::is_file) || !self.authority {
            if self.authority {
                url.push_str(AUTHORITY);
            }
            url.push_str(&self.file);
        } else {
            url.push_str(AUTHORITY);
            let has_password = !self.password.is_empty() || self.password_colon;
            if !self.user.is_empty() || has_password || self.at {
                url.push_str(&escape(&self.user));
                if has_password {
                    url.push(PASSWORD_START);
                    url.push_str(&escape(&self.password));
                }
                url.push(USER_END);
            }
            url.push_str(&self.host);
            if !self.port.is_empty() || self.port_colon {
                url.push(PORT_START);
                url.push_str(&self.port);
            }
            if !self.name.is_empty() || self.slash {
                url.push(PATH_START);
                url.push_str(&escape(&self.name));
            }
        }
        if !self.params.is_empty() || self.query {
            url.push(QUERY_START);
            let params: Vec<String> = self
                .params
                .iter()
                .map(|param| {
                    if param.assign || !param.value.is_empty() {
                        format!("{}{PARAM_ASSIGN}{}", param.key, escape(&param.value))
                    } else {
                        param.key.clone()
                    }
                })
                .collect();
            url.push_str(&params.join(&PARAM_SEPARATOR.to_string()));
        }
        url
    }

    /// Drops the query, its `?` included.
    pub fn clear_params(&mut self) {
        self.params.clear();
        self.query = false;
    }

    /// The url with a literal password shown as [`MASKED_PASSWORD`]; a `{{token}}` password stays.
    pub fn masked(&self) -> String {
        if self.password.is_empty() || token_name(&self.password).is_some() {
            return self.compose();
        }
        let mut shown = self.clone();
        shown.password = MASKED_PASSWORD.to_owned();
        shown
            .compose()
            .replace(&escape(MASKED_PASSWORD), MASKED_PASSWORD)
    }

    /// The value of the first `key` parameter.
    pub fn param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|param| param.key == key)
            .map(|param| param.value.as_str())
    }

    /// Sets `key` where it stands, or appends it; `None` takes it out.
    pub fn set_param(&mut self, key: &str, value: Option<&str>) {
        match value {
            Some(value) => match self.params.iter_mut().find(|param| param.key == key) {
                Some(param) => {
                    param.value = value.to_owned();
                    param.assign = true;
                }
                None => self.params.push(Param {
                    key: key.to_owned(),
                    value: value.to_owned(),
                    assign: true,
                }),
            },
            None => self.params.retain(|param| param.key != key),
        }
        if self.params.is_empty() {
            self.query = false;
        }
    }

    /// The TLS parameter this url's database reads, as written when it is there.
    fn tls_key(&self) -> Option<&'static str> {
        let database = self.database?;
        if database.is_mysql_family() {
            Some(
                if self.param(MYSQL_TLS_PARAM).is_none()
                    && self.param(MYSQL_TLS_PARAM_ALIAS).is_some()
                {
                    MYSQL_TLS_PARAM_ALIAS
                } else {
                    MYSQL_TLS_PARAM
                },
            )
        } else if database.is_postgres() {
            Some(POSTGRES_TLS_PARAM)
        } else {
            None
        }
    }

    /// What the TLS select shows.
    pub fn tls(&self) -> Tls {
        let Some(key) = self.tls_key() else {
            return Tls::Off;
        };
        let written = self.param(key);
        if self.database.is_some_and(Database::is_postgres) {
            return match written {
                None => Tls::Written(String::new()),
                Some("disable") => Tls::Off,
                Some("require") => Tls::Encrypt,
                Some("verify-full") => Tls::VerifyIdentity,
                Some(other) => Tls::Written(other.to_owned()),
            };
        }
        match written.map(|value| value.to_ascii_uppercase().replace('-', "_")) {
            None => Tls::Off,
            Some(value) => match value.as_str() {
                "DISABLED" => Tls::Off,
                "REQUIRED" => Tls::Encrypt,
                "VERIFY_IDENTITY" => Tls::VerifyIdentity,
                _ => Tls::Written(written.unwrap_or_default().to_owned()),
            },
        }
    }

    /// Writes `tls` into the parameter the database reads. Off takes `ssl-mode` out of a MySQL
    /// url, where absent means off, and writes `sslmode=disable` into a Postgres one, where absent
    /// means TLS when offered.
    pub fn set_tls(&mut self, tls: &Tls) {
        let Some(key) = self.tls_key() else {
            return;
        };
        let postgres = self.database.is_some_and(Database::is_postgres);
        let value = match (tls, postgres) {
            (Tls::Off, false) => None,
            (Tls::Off, true) => Some("disable".to_owned()),
            (Tls::Encrypt, false) => Some("REQUIRED".to_owned()),
            (Tls::Encrypt, true) => Some("require".to_owned()),
            (Tls::VerifyIdentity, false) => Some("VERIFY_IDENTITY".to_owned()),
            (Tls::VerifyIdentity, true) => Some("verify-full".to_owned()),
            (Tls::Written(value), _) => Some(value.clone()).filter(|value| !value.is_empty()),
        };
        self.set_param(key, value.as_deref());
    }

    /// Switches the url to `database`: the scheme is rewritten, a port that was empty or the old
    /// database's default becomes the new default, and the TLS choice moves to the new database's
    /// parameter. SQLite keeps only the file; leaving it starts an empty server url.
    pub fn set_database(&mut self, database: Database) {
        if self.database == Some(database) {
            return;
        }
        if database.is_file() != self.database.is_some_and(Database::is_file) {
            let params = std::mem::take(&mut self.params);
            *self = Self::for_database(database);
            if !database.is_file() {
                self.params = params
                    .into_iter()
                    .filter(|param| param.key != SCHEMA_PARAM)
                    .collect();
                self.query = !self.params.is_empty();
            }
            return;
        }
        let tls = self.tls();
        let old_default = self
            .database
            .and_then(Database::default_port)
            .map(|port| port.to_string());
        if let Some(key) = self.tls_key() {
            self.set_param(key, None);
        }
        self.scheme = database.scheme().to_owned();
        self.database = Some(database);
        self.authority = true;
        if self.port.is_empty() || Some(&self.port) == old_default.as_ref() {
            self.port = database
                .default_port()
                .map(|port| port.to_string())
                .unwrap_or_default();
        }
        if !database.is_postgres() {
            self.set_param(SCHEMA_PARAM, None);
        }
        let carried = match tls {
            Tls::Written(_) => Tls::Off,
            other => other,
        };
        self.set_tls(&carried);
    }
}

/// Splits `url`. `None` when it has no scheme `preman` can split around: no `scheme:`, a scheme
/// inside a `{{token}}`, or a url that is one `{{token}}` as a whole.
pub fn parse(url: &str) -> Option<UrlParts> {
    let scheme_end = find_outside(url, &[SCHEME_END], false)?;
    let scheme = &url[..scheme_end];
    if scheme.is_empty() || scheme.contains(OPEN) || scheme.contains(CLOSE) {
        return None;
    }
    let database = Database::of_scheme(scheme);
    let rest = &url[scheme_end + 1..];
    let (body, query) = match find_outside(rest, &[QUERY_START], false) {
        Some(at) => (&rest[..at], Some(&rest[at + 1..])),
        None => (rest, None),
    };
    let mut parts = UrlParts {
        scheme: scheme.to_owned(),
        database,
        user: String::new(),
        password: String::new(),
        host: String::new(),
        port: String::new(),
        name: String::new(),
        file: String::new(),
        params: query.map(parse_params).unwrap_or_default(),
        authority: false,
        at: false,
        password_colon: false,
        port_colon: false,
        slash: false,
        query: query.is_some(),
    };
    let authority = body.strip_prefix(AUTHORITY);
    parts.authority = authority.is_some();
    if database.is_some_and(Database::is_file) {
        parts.file = authority.unwrap_or(body).to_owned();
        return Some(parts);
    }
    let Some(authority) = authority else {
        // `mysql:something`: nothing to split, kept whole as the file span.
        parts.file = body.to_owned();
        return Some(parts);
    };
    let (authority, path) = match find_outside(authority, &[PATH_START], false) {
        Some(at) => (&authority[..at], Some(&authority[at + 1..])),
        None => (authority, None),
    };
    if let Some(path) = path {
        parts.slash = true;
        parts.name = unescape(path);
    }
    let host_port = match find_outside(authority, &[USER_END], true) {
        Some(at) => {
            parts.at = true;
            let user_info = &authority[..at];
            match find_outside(user_info, &[PASSWORD_START], false) {
                Some(colon) => {
                    parts.user = unescape(&user_info[..colon]);
                    parts.password = unescape(&user_info[colon + 1..]);
                    parts.password_colon = true;
                }
                None => parts.user = unescape(user_info),
            }
            &authority[at + 1..]
        }
        None => authority,
    };
    // An IPv6 host is bracketed and full of colons: only one after `]` starts the port.
    let port_at = if host_port.starts_with(IPV6_OPEN) {
        host_port
            .find(IPV6_CLOSE)
            .map(|close| close + 1)
            .filter(|after| host_port[*after..].starts_with(PORT_START))
    } else {
        find_outside(host_port, &[PORT_START], true)
    };
    match port_at {
        Some(at) => {
            parts.host = host_port[..at].to_owned();
            parts.port = host_port[at + 1..].to_owned();
            parts.port_colon = true;
        }
        _ => parts.host = host_port.to_owned(),
    }
    Some(parts)
}

fn parse_params(query: &str) -> Vec<Param> {
    if query.is_empty() {
        return Vec::new();
    }
    split_outside(query, PARAM_SEPARATOR)
        .into_iter()
        .map(|pair| match find_outside(pair, &[PARAM_ASSIGN], false) {
            Some(at) => Param {
                key: pair[..at].to_owned(),
                value: unescape(&pair[at + 1..]),
                assign: true,
            },
            None => Param {
                key: pair.to_owned(),
                value: String::new(),
                assign: false,
            },
        })
        .collect()
}

/// The name inside `value` when `value` is one `{{token}}` and nothing else.
pub fn token_name(value: &str) -> Option<&str> {
    let inner = value.trim().strip_prefix(OPEN)?.strip_suffix(CLOSE)?;
    (!inner.contains(OPEN) && !inner.contains(CLOSE)).then(|| inner.trim())
}

/// The names of every `{{token}}` in `text`, in order, each once.
pub fn token_names(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find(OPEN) {
        let after = &rest[open + OPEN.len()..];
        let Some(close) = after.find(CLOSE) else {
            break;
        };
        let name = after[..close].trim();
        if !name.is_empty() && !name.contains(OPEN) && !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
        rest = &after[close + CLOSE.len()..];
    }
    names
}

/// `url` with a literal password masked; a url that does not split is returned as it is.
pub fn masked(url: &str) -> String {
    parse(url).map_or_else(|| url.to_owned(), |parts| parts.masked())
}

/// The variable name a password moved out of `connection`'s url gets: the connection's name in
/// camelCase, its trailing `db` word dropped, then `Pw` (`orders_db` gives `ordersPw`).
pub fn password_variable(connection: &str) -> String {
    let mut words: Vec<String> = connection
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if words.len() > 1 && words.last().is_some_and(|word| word == "db") {
        words.pop();
    }
    let mut name = String::new();
    for (index, word) in words.iter().enumerate() {
        if index == 0 {
            name.push_str(word);
        } else {
            let mut chars = word.chars();
            if let Some(first) = chars.next() {
                name.push(first.to_ascii_uppercase());
                name.push_str(chars.as_str());
            }
        }
    }
    if name.is_empty() {
        name.push_str("connection");
    }
    name.push_str("Pw");
    name
}

/// Where the first (or, with `last`, the final) of `targets` stands outside any `{{token}}`.
fn find_outside(text: &str, targets: &[char], last: bool) -> Option<usize> {
    let mut found = None;
    let mut depth = 0usize;
    let mut index = 0;
    let bytes = text.as_bytes();
    while index < text.len() {
        if text[index..].starts_with(OPEN) {
            depth += 1;
            index += OPEN.len();
            continue;
        }
        if depth > 0 && text[index..].starts_with(CLOSE) {
            depth -= 1;
            index += CLOSE.len();
            continue;
        }
        let c = text[index..].chars().next().unwrap_or_default();
        if depth == 0 && targets.contains(&c) {
            found = Some(index);
            if !last {
                return found;
            }
        }
        index += if bytes[index].is_ascii() {
            1
        } else {
            c.len_utf8()
        };
    }
    found
}

fn split_outside(text: &str, separator: char) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while let Some(at) = find_outside(rest, &[separator], false) {
        pieces.push(&rest[..at]);
        rest = &rest[at + separator.len_utf8()..];
    }
    pieces.push(rest);
    pieces
}

/// `value` with the characters that would end its span percent-encoded, `{{tokens}}` left whole:
/// what a field's value is as written in a url, and so what a `{{variable}}` standing for it holds.
pub fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix(OPEN)
            && let Some(close) = after.find(CLOSE)
        {
            let end = OPEN.len() + close + CLOSE.len();
            out.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        let c = rest.chars().next().unwrap_or_default();
        match ESCAPED.iter().find(|(raw, _)| *raw == c) {
            Some((_, code)) => out.push_str(code),
            None => out.push(c),
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The reverse of [`escape`]; any other `%XX` is kept as written.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while !rest.is_empty() {
        if rest.starts_with('%')
            && let Some((raw, code)) = ESCAPED
                .iter()
                .find(|(_, code)| rest.get(..3).is_some_and(|head| head == *code))
        {
            out.push(*raw);
            rest = &rest[code.len()..];
            continue;
        }
        let c = rest.chars().next().unwrap_or_default();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(url: &str) {
        let parts = parse(url).unwrap_or_else(|| panic!("{url} splits"));
        assert_eq!(parts.compose(), url, "{parts:?}");
    }

    #[test]
    fn given_urls_as_written_when_split_and_composed_then_every_byte_comes_back() {
        for url in [
            "mysql://app:{{ordersPw}}@orders-qc.db.internal:3306/orders?ssl-mode=VERIFY_IDENTITY",
            "mysql://root:preman@127.0.0.1:13306/shop",
            "tidb://root@127.0.0.1:14000/shop",
            "postgresql://postgres:preman@127.0.0.1:15432/shop?sslmode=disable&schema=public",
            "postgres://h/db",
            "mysql://root:@h:/",
            "mysql://h?",
            "mysql://[::1]:3306/db",
            "mysql://{{user}}:{{pw}}@{{host}}:{{port}}/{{db}}?ssl-mode={{tls}}",
            "sqlite:shop.db",
            "sqlite://./data/a b.db",
            "sqlite:/abs/path.db?mode=ro",
            "mysql://a%40b:p%3Aw@h/db",
        ] {
            round_trip(url);
        }
    }

    #[test]
    fn given_a_url_when_split_then_each_field_holds_its_span() {
        let parts = parse(
            "mysql://app:{{ordersPw}}@orders-qc.db.internal:3306/orders?ssl-mode=VERIFY_IDENTITY",
        )
        .unwrap();
        assert_eq!(parts.database, Some(Database::Mysql));
        assert_eq!(parts.user, "app");
        assert_eq!(parts.password, "{{ordersPw}}");
        assert_eq!(parts.host, "orders-qc.db.internal");
        assert_eq!(parts.port, "3306");
        assert_eq!(parts.name, "orders");
        assert_eq!(parts.tls(), Tls::VerifyIdentity);
    }

    #[test]
    fn given_a_token_holding_separators_when_split_then_it_stays_one_value() {
        let parts = parse("postgres://{{a:b}}@{{h/x}}:5432/db").unwrap();
        assert_eq!(parts.user, "{{a:b}}");
        assert_eq!(parts.host, "{{h/x}}");
        assert_eq!(parts.name, "db");
    }

    #[test]
    fn given_a_url_that_is_one_token_when_split_then_nothing_is_split() {
        assert_eq!(parse("{{mysqlUrl}}"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("{{scheme}}://h/db"), None);
    }

    #[test]
    fn given_a_password_with_separators_when_typed_then_the_url_escapes_it() {
        let mut parts = parse("mysql://app@h:3306/db").unwrap();
        parts.password = "p@ss:w/rd".into();
        assert_eq!(parts.compose(), "mysql://app:p%40ss%3Aw%2Frd@h:3306/db");
        assert_eq!(parse(&parts.compose()).unwrap().password, "p@ss:w/rd");
    }

    #[test]
    fn given_a_field_edit_when_composed_then_only_its_span_changes() {
        let mut parts =
            parse("mysql://app:pw@h:3306/orders?ssl-mode=REQUIRED&charset=utf8").unwrap();
        parts.host = "orders-qc.db.internal".into();
        assert_eq!(
            parts.compose(),
            "mysql://app:pw@orders-qc.db.internal:3306/orders?ssl-mode=REQUIRED&charset=utf8"
        );
    }

    #[test]
    fn given_each_tls_choice_when_set_then_the_dialects_parameter_is_written() {
        let mut mysql = parse("mysql://h:3306/db?charset=utf8").unwrap();
        mysql.set_tls(&Tls::VerifyIdentity);
        assert_eq!(
            mysql.compose(),
            "mysql://h:3306/db?charset=utf8&ssl-mode=VERIFY_IDENTITY"
        );
        mysql.set_tls(&Tls::Encrypt);
        assert_eq!(
            mysql.compose(),
            "mysql://h:3306/db?charset=utf8&ssl-mode=REQUIRED"
        );
        mysql.set_tls(&Tls::Off);
        assert_eq!(mysql.compose(), "mysql://h:3306/db?charset=utf8");

        let mut postgres = parse("postgres://h:5432/db").unwrap();
        assert_eq!(postgres.tls(), Tls::Written(String::new()));
        postgres.set_tls(&Tls::Off);
        assert_eq!(postgres.compose(), "postgres://h:5432/db?sslmode=disable");
        postgres.set_tls(&Tls::VerifyIdentity);
        assert_eq!(
            postgres.compose(),
            "postgres://h:5432/db?sslmode=verify-full"
        );
    }

    #[test]
    fn given_a_mysql_url_spelling_sslmode_when_tls_is_set_then_that_spelling_is_kept() {
        let mut parts = parse("mysql://h/db?sslmode=REQUIRED").unwrap();
        assert_eq!(parts.tls(), Tls::Encrypt);
        parts.set_tls(&Tls::VerifyIdentity);
        assert_eq!(parts.compose(), "mysql://h/db?sslmode=VERIFY_IDENTITY");
    }

    #[test]
    fn given_an_unlisted_tls_mode_when_read_then_it_is_kept_as_written() {
        let parts = parse("mysql://h/db?ssl-mode=VERIFY_CA").unwrap();
        assert_eq!(parts.tls(), Tls::Written("VERIFY_CA".into()));
    }

    #[test]
    fn given_a_database_pick_when_the_port_was_the_old_default_then_the_new_default_replaces_it() {
        let mut parts = parse("mysql://root@h:3306/shop?ssl-mode=REQUIRED").unwrap();
        parts.set_database(Database::Postgres);
        assert_eq!(
            parts.compose(),
            "postgres://root@h:5432/shop?sslmode=require"
        );
        parts.set_database(Database::Tidb);
        assert_eq!(parts.compose(), "tidb://root@h:4000/shop?ssl-mode=REQUIRED");
    }

    #[test]
    fn given_a_database_pick_when_the_port_was_chosen_then_it_stays() {
        let mut parts = parse("mysql://root@h:13306/shop").unwrap();
        parts.set_database(Database::Tidb);
        assert_eq!(parts.compose(), "tidb://root@h:13306/shop");
    }

    #[test]
    fn given_sqlite_picked_when_composed_then_only_a_file_remains() {
        let mut parts = parse("mysql://root@h:3306/shop").unwrap();
        parts.set_database(Database::Sqlite);
        assert_eq!(parts.compose(), "sqlite:");
        parts.file = "shop.db".into();
        assert_eq!(parts.compose(), "sqlite:shop.db");
        parts.set_database(Database::Mysql);
        assert_eq!(parts.compose(), "mysql://:3306");
    }

    #[test]
    fn given_a_new_connection_when_a_database_is_picked_then_its_default_port_is_set() {
        assert_eq!(
            UrlParts::for_database(Database::Tidb).compose(),
            "tidb://:4000"
        );
        assert_eq!(
            UrlParts::for_database(Database::Sqlite).compose(),
            "sqlite:"
        );
    }

    #[test]
    fn given_a_literal_password_when_masked_then_dots_replace_it_and_a_token_stays() {
        assert_eq!(masked("mysql://app:s3cr@t@h/db"), "mysql://app:•••••@h/db");
        assert_eq!(masked("mysql://app:{{pw}}@h/db"), "mysql://app:{{pw}}@h/db");
        assert_eq!(masked("mysql://app@h/db"), "mysql://app@h/db");
    }

    #[test]
    fn given_connection_names_when_a_password_moves_then_the_variable_is_camel_case_pw() {
        assert_eq!(password_variable("orders_db"), "ordersPw");
        assert_eq!(password_variable("risk-tidb"), "riskTidbPw");
        assert_eq!(password_variable("shop"), "shopPw");
        assert_eq!(password_variable("Ledger DB"), "ledgerPw");
        assert_eq!(password_variable("db"), "dbPw");
    }

    #[test]
    fn given_text_with_tokens_when_listed_then_each_name_comes_once_in_order() {
        assert_eq!(
            token_names("{{a}}x{{ b }}{{a}}"),
            vec!["a".to_owned(), "b".to_owned()]
        );
        assert_eq!(token_name(" {{ db }} "), Some("db"));
        assert_eq!(token_name("{{a}}{{b}}"), None);
    }
}
