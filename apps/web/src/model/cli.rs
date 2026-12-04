//! Settings → Command line's words (record 101): what the pane says about the `preman` command the
//! app carries, from the view the shell answers.

use protocol::cli::CliView;

pub const NOT_BUNDLED: &str = "This build carries no command line. Run it from the source with cargo run -p preman.";
pub const UPDATED_WITH_APP: &str = "Updated with the app: each new version replaces it the next time the app starts.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliTone {
    Plain,
    Warning,
}

/// What the pane says the command's state is, and whether that needs the reader's attention.
pub fn cli_headline(view: &CliView) -> (String, CliTone) {
    if !view.bundled {
        return (NOT_BUNDLED.to_owned(), CliTone::Plain);
    }
    if !view.installed {
        return (
            format!(
                "Not installed. Install puts preman {} at {}.",
                view.version, view.command_path
            ),
            CliTone::Plain,
        );
    }
    if let Some(other) = &view.shadowed_by {
        return (
            format!(
                "Installed at {}, but a new terminal runs {other} first.",
                view.command_path
            ),
            CliTone::Warning,
        );
    }
    if !view.on_path {
        return (
            format!(
                "Installed at {}, which a new terminal does not look in yet.",
                view.command_path
            ),
            CliTone::Warning,
        );
    }
    (format!("Installed at {}.", view.command_path), CliTone::Plain)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled(installed: bool) -> CliView {
        CliView {
            bundled: true,
            installed,
            version: "1.2.3".to_owned(),
            command_path: "/Users/a/.local/bin/preman".to_owned(),
            on_path: true,
            ..CliView::default()
        }
    }

    #[test]
    fn given_a_build_without_the_cli_when_read_then_it_says_so() {
        assert_eq!(
            cli_headline(&CliView::default()),
            (NOT_BUNDLED.to_owned(), CliTone::Plain)
        );
    }

    #[test]
    fn given_a_carried_cli_not_installed_when_read_then_it_names_where_install_puts_it() {
        let (text, tone) = cli_headline(&bundled(false));
        assert_eq!(
            text,
            "Not installed. Install puts preman 1.2.3 at /Users/a/.local/bin/preman."
        );
        assert_eq!(tone, CliTone::Plain);
    }

    #[test]
    fn given_an_installed_cli_another_preman_hides_when_read_then_it_warns_with_that_path() {
        let view = CliView {
            shadowed_by: Some("/opt/homebrew/bin/preman".to_owned()),
            ..bundled(true)
        };
        let (text, tone) = cli_headline(&view);
        assert!(text.contains("/opt/homebrew/bin/preman"));
        assert_eq!(tone, CliTone::Warning);
    }

    #[test]
    fn given_an_installed_cli_off_the_path_when_read_then_it_warns() {
        let view = CliView {
            on_path: false,
            ..bundled(true)
        };
        assert_eq!(cli_headline(&view).1, CliTone::Warning);
    }

    #[test]
    fn given_an_installed_cli_on_the_path_when_read_then_it_names_the_command() {
        assert_eq!(
            cli_headline(&bundled(true)),
            ("Installed at /Users/a/.local/bin/preman.".to_owned(), CliTone::Plain)
        );
    }
}
