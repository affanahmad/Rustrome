//! Command line arguments. Names follow Chrome's where the two have the same option.

use std::path::PathBuf;

pub const USAGE: &str = "\
Rustrome, a web browser written in Rust and powered by Servo

Usage: rustrome [OPTIONS] [ADDRESS OR SEARCH]...

Options:
      --incognito               Browse without saving history, cookies or site data
      --new-window              Open the addresses in a new window
      --user-data-dir <DIR>     Keep the profile in this directory
      --certificate-file <PEM>  Trust the certificates in this file
      --window-size <W,H>       Size of the window, for example 1280,800
      --headless                Run without a window; needs one of the two options below
      --screenshot <FILE>       Save a picture of the page as a PNG file, then exit
      --dump-dom                Print the page's HTML after scripts have run, then exit
      --timeout <SECONDS>       How long a headless run may take (default: 30)
  -h, --help                    Show this help
  -V, --version                 Show the version";

#[derive(Debug, Eq, PartialEq)]
pub struct Arguments {
    pub addresses: Vec<String>,
    pub incognito: bool,
    pub new_window: bool,
    pub user_data_dir: Option<PathBuf>,
    pub certificate_file: Option<PathBuf>,
    pub window_size: (u32, u32),
    pub headless: bool,
    pub screenshot: Option<PathBuf>,
    pub dump_dom: bool,
    pub timeout: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Action {
    Run(Box<Arguments>),
    ShowHelp,
    ShowVersion,
}

pub fn parse(arguments: impl IntoIterator<Item = String>) -> Result<Action, String> {
    let mut result = Arguments {
        addresses: Vec::new(),
        incognito: false,
        new_window: false,
        user_data_dir: None,
        certificate_file: None,
        window_size: (1280, 800),
        headless: false,
        screenshot: None,
        dump_dom: false,
        timeout: 30,
    };
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        if argument == "--" {
            result.addresses.extend(arguments);
            break;
        }
        if !argument.starts_with('-') {
            result.addresses.push(argument);
            continue;
        }
        let (name, mut inline_value) = match argument.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (argument.as_str(), None),
        };
        let mut value = || {
            inline_value
                .take()
                .or_else(|| arguments.next())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match name {
            "-h" | "--help" => return Ok(Action::ShowHelp),
            "-V" | "--version" => return Ok(Action::ShowVersion),
            "--incognito" => result.incognito = true,
            "--new-window" => result.new_window = true,
            "--headless" => result.headless = true,
            "--dump-dom" => result.dump_dom = true,
            "--user-data-dir" => result.user_data_dir = Some(value()?.into()),
            "--certificate-file" => result.certificate_file = Some(value()?.into()),
            "--screenshot" => result.screenshot = Some(value()?.into()),
            "--timeout" => {
                let text = value()?;
                result.timeout = text
                    .parse()
                    .map_err(|_| format!("--timeout: {text} is not a number of seconds"))?;
            }
            "--window-size" => {
                let text = value()?;
                result.window_size = text
                    .split_once([',', 'x'])
                    .and_then(|(width, height)| {
                        Some((width.trim().parse().ok()?, height.trim().parse().ok()?))
                    })
                    .filter(|(width, height)| {
                        (1..=16384).contains(width) && (1..=16384).contains(height)
                    })
                    .ok_or_else(|| {
                        format!("--window-size: {text} is not a size such as 1280,800")
                    })?;
            }
            _ => return Err(format!("unknown option {name}")),
        }
        if inline_value.is_some() {
            return Err(format!("{name} does not take a value"));
        }
    }
    if result.headless {
        if result.screenshot.is_none() && !result.dump_dom {
            return Err("--headless needs --screenshot or --dump-dom".into());
        }
        if result.addresses.len() != 1 {
            return Err("--headless needs exactly one address".into());
        }
    } else if result.screenshot.is_some() || result.dump_dom {
        return Err("--screenshot and --dump-dom only work with --headless".into());
    }
    Ok(Action::Run(Box::new(result)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(line: &str) -> Result<Arguments, String> {
        match parse(line.split_whitespace().map(str::to_owned))? {
            Action::Run(arguments) => Ok(*arguments),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn accepts_both_ways_to_pass_values() {
        let arguments = run("--window-size=800,600 --user-data-dir /p a.com b.com").unwrap();
        assert_eq!(arguments.window_size, (800, 600));
        assert_eq!(arguments.user_data_dir, Some("/p".into()));
        assert_eq!(arguments.addresses, ["a.com", "b.com"]);
        assert_eq!(
            run("-- --not-an-option").unwrap().addresses,
            ["--not-an-option"]
        );
    }

    #[test]
    fn reports_mistakes() {
        assert!(run("--bogus").unwrap_err().contains("--bogus"));
        assert!(run("--incognito=yes").is_err());
        assert!(run("--user-data-dir").is_err());
        assert!(run("--window-size 0,5").is_err());
        assert!(run("--headless a.com").is_err());
        assert!(run("--headless --dump-dom").is_err());
        assert!(run("--dump-dom a.com").is_err());
        assert!(run("--headless --dump-dom a.com").is_ok());
    }
}
