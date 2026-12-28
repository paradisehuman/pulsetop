//! Command-line arguments. Three options do not need a parser library.

use std::time::Duration;

pub const HELP: &str = "\
A terminal system monitor

Usage: pulsetop [OPTIONS]

Options:
  -i, --interval <MS>  Time between readings, 100 to 60000 [default: 1000]
      --demo           Show invented data instead of this computer's
  -h, --help           Print this help
  -V, --version        Print the version

Press ? inside pulsetop for its keys.
";

#[derive(Debug, PartialEq)]
pub enum Command {
    Run { interval: Duration, demo: bool },
    Help,
    Version,
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let mut interval = Duration::from_millis(1000);
    let mut demo = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "--demo" => demo = true,
            "-i" | "--interval" => {
                let value = args.next().ok_or("--interval needs a value")?;
                interval = parse_interval(&value)?;
            }
            other => match other.strip_prefix("--interval=") {
                Some(value) => interval = parse_interval(value)?,
                None => return Err(format!("unknown argument '{other}'")),
            },
        }
    }
    Ok(Command::Run { interval, demo })
}

fn parse_interval(value: &str) -> Result<Duration, String> {
    match value.parse() {
        Ok(ms @ 100..=60_000) => Ok(Duration::from_millis(ms)),
        _ => Err(format!(
            "invalid interval '{value}': expected milliseconds from 100 to 60000"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(|a| a.to_string()))
    }

    #[test]
    fn options() {
        let command = |ms, demo| Command::Run {
            interval: Duration::from_millis(ms),
            demo,
        };
        assert_eq!(run(&[]), Ok(command(1000, false)));
        assert_eq!(run(&["--demo", "-i", "250"]), Ok(command(250, true)));
        assert_eq!(run(&["--interval=60000"]), Ok(command(60_000, false)));
        assert_eq!(run(&["-h"]), Ok(Command::Help));
        assert_eq!(run(&["--version"]), Ok(Command::Version));
    }

    #[test]
    fn mistakes_are_explained() {
        for bad in ["99", "60001", "-5", "1s", ""] {
            assert!(
                run(&["-i", bad]).unwrap_err().contains("100 to 60000"),
                "{bad}"
            );
        }
        assert!(run(&["-i"]).unwrap_err().contains("needs a value"));
        assert!(run(&["--dmeo"]).unwrap_err().contains("--dmeo"));
    }
}
