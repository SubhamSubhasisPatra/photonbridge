//! Hand-written command-line parser. Never panics: every problem becomes an
//! `Err(String)` with a message for the user.

use std::path::PathBuf;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const USAGE: &str = "\
pbcli - PhotonBridge terminal transmitter (one-way optical file transfer)

USAGE
  pbcli send <files or folders...> [options]   show the files as optical frames
  pbcli test-pattern [options]                 endless channel-measurement pattern
  pbcli info <files or folders...> [options]   print the transmission summary only
  pbcli dump <files...> --frame N --out FILE   write one frame as a PGM/PPM image
  pbcli selftest                               check this build (no terminal needed)
  pbcli --help | --version

CODING OPTIONS (send, test-pattern, info, dump)
  --parity 16|32|48|64   Reed-Solomon parity bytes per 255-byte block (default 32)
  --color                8-colour cells (3 bits per cell) instead of black and white
  --carousel             repeat the source symbols instead of sending repair symbols
  --session HEX          session id, up to 8 hex digits (default: random)
  --created SECONDS      creation time written into the archive, Unix seconds
                         (default: now; fix it for reproducible output)

DISPLAY OPTIONS (send, test-pattern)
  --fps N                frames per second, 1 to 30 (default 10; also for info)
  --seconds N            stop after N seconds
  --passes N             stop after N times the length of the source
  --forever              run until Ctrl-C, q or Esc (default)
  --exact-color          draw black and white as 24-bit #000000 / #FFFFFF instead
                         of the colour scheme's black and bright white
  --yes                  skip the 3-second countdown

DUMP OPTIONS
  --frame N              frame number, from 0 (default 0)
  --out FILE             output file (.pgm for black and white, .ppm for colour)
  --scale K              pixels per module, 1 to 64 (default 6)
  --test-pattern         dump a test-pattern frame instead of files

The picture needs a terminal of at least 320 columns x 90 rows: shrink the font
(macOS: Cmd and minus; Windows Terminal: Ctrl and minus) and maximise the window.
";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Limit {
    Forever,
    Seconds(f64),
    Passes(f64),
}

/// What is transmitted (maps onto `pb_frame::Options`).
#[derive(Debug, Clone, PartialEq)]
pub struct Coding {
    pub parity: u8,
    pub color: bool,
    pub carousel: bool,
    pub session: Option<u32>,
    pub created: Option<u64>,
}

/// How it is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub fps: f64,
    pub limit: Limit,
    pub yes: bool,
    pub exact_color: bool,
    /// Hidden (`--assume-size COLSxROWS`): treat stdout as a terminal of this
    /// size even when it is a pipe. For tests and captures.
    pub assume_size: Option<(u16, u16)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Send { paths: Vec<PathBuf>, coding: Coding, display: Display },
    TestPattern { coding: Coding, display: Display },
    /// Hidden: built-in picture source that needs no session (debugging).
    Demo { color: bool, display: Display },
    Info { paths: Vec<PathBuf>, coding: Coding, fps: f64 },
    Dump { paths: Vec<PathBuf>, test_pattern: bool, coding: Coding, frame: u32, out: PathBuf, scale: usize },
    Selftest,
    Help,
    Version,
}

const CODING: &[&str] = &["--parity", "--color", "--carousel", "--session", "--created"];
const DISPLAY: &[&str] = &["--fps", "--seconds", "--passes", "--forever", "--exact-color", "--yes", "--assume-size"];

/// Every option, before the per-command check of which ones are allowed.
struct Raw {
    paths: Vec<PathBuf>,
    seen: Vec<&'static str>,
    parity: u8,
    color: bool,
    carousel: bool,
    session: Option<u32>,
    created: Option<u64>,
    fps: f64,
    limit: Limit,
    yes: bool,
    exact_color: bool,
    assume_size: Option<(u16, u16)>,
    frame: u32,
    out: Option<PathBuf>,
    scale: usize,
    test_pattern: bool,
}

impl Raw {
    fn coding(&self) -> Coding {
        Coding { parity: self.parity, color: self.color, carousel: self.carousel, session: self.session, created: self.created }
    }
    fn display(&self) -> Display {
        Display { fps: self.fps, limit: self.limit, yes: self.yes, exact_color: self.exact_color, assume_size: self.assume_size }
    }
    fn allow(&self, command: &str, groups: &[&[&str]]) -> Result<(), String> {
        for flag in &self.seen {
            if !groups.iter().any(|g| g.contains(flag)) {
                return Err(format!("option {flag} does not apply to `{command}`"));
            }
        }
        Ok(())
    }
    fn need_paths(&self, command: &str) -> Result<(), String> {
        if self.paths.is_empty() {
            return Err(format!("`{command}` needs at least one file or folder"));
        }
        Ok(())
    }
    fn no_paths(&self, command: &str) -> Result<(), String> {
        match self.paths.first() {
            Some(p) => Err(format!("`{command}` takes no file arguments (got `{}`)", p.display())),
            None => Ok(()),
        }
    }
}

pub fn parse(argv: &[String]) -> Result<Command, String> {
    let Some(command) = argv.first() else {
        return Err("no command given".into());
    };
    match command.as_str() {
        "-h" | "--help" | "help" => return Ok(Command::Help),
        "-V" | "--version" | "version" => return Ok(Command::Version),
        _ => {}
    }
    if argv[1..].iter().take_while(|a| *a != "--").any(|a| a == "--help" || a == "-h") {
        return Ok(Command::Help);
    }
    let raw = parse_options(&argv[1..])?;
    match command.as_str() {
        "send" => {
            raw.allow("send", &[CODING, DISPLAY])?;
            raw.need_paths("send")?;
            Ok(Command::Send { coding: raw.coding(), display: raw.display(), paths: raw.paths })
        }
        "test-pattern" => {
            raw.allow("test-pattern", &[CODING, DISPLAY])?;
            raw.no_paths("test-pattern")?;
            Ok(Command::TestPattern { coding: raw.coding(), display: raw.display() })
        }
        "demo" => {
            raw.allow("demo", &[&["--color"], DISPLAY])?;
            raw.no_paths("demo")?;
            Ok(Command::Demo { color: raw.color, display: raw.display() })
        }
        "info" => {
            raw.allow("info", &[CODING, &["--fps"]])?;
            raw.need_paths("info")?;
            Ok(Command::Info { coding: raw.coding(), fps: raw.fps, paths: raw.paths })
        }
        "dump" => {
            raw.allow("dump", &[CODING, &["--frame", "--out", "--scale", "--test-pattern"]])?;
            if raw.test_pattern {
                raw.no_paths("dump --test-pattern")?;
            } else {
                raw.need_paths("dump")?;
            }
            let Some(out) = raw.out.clone() else {
                return Err("`dump` needs --out FILE".into());
            };
            Ok(Command::Dump { coding: raw.coding(), test_pattern: raw.test_pattern, frame: raw.frame, out, scale: raw.scale, paths: raw.paths })
        }
        "selftest" => {
            raw.allow("selftest", &[])?;
            raw.no_paths("selftest")?;
            Ok(Command::Selftest)
        }
        other if other.starts_with('-') => Err(format!("expected a command before `{other}`")),
        other => Err(format!("unknown command `{other}`")),
    }
}

fn parse_options(args: &[String]) -> Result<Raw, String> {
    let mut raw = Raw {
        paths: Vec::new(),
        seen: Vec::new(),
        parity: 32,
        color: false,
        carousel: false,
        session: None,
        created: None,
        fps: 10.0,
        limit: Limit::Forever,
        yes: false,
        exact_color: false,
        assume_size: None,
        frame: 0,
        out: None,
        scale: 6,
        test_pattern: false,
    };
    let mut limit_flag: Option<&'static str> = None;
    let mut only_paths = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if only_paths || !arg.starts_with('-') || arg == "-" {
            raw.paths.push(PathBuf::from(arg));
            continue;
        }
        if arg == "--" {
            only_paths = true;
            continue;
        }
        // `--name=value` or `--name value`.
        let (name, mut inline) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        let mut value = |flag: &str| -> Result<String, String> {
            if let Some(v) = inline.take() {
                return Ok(v);
            }
            match args.get(i) {
                Some(v) => {
                    i += 1;
                    Ok(v.clone())
                }
                None => Err(format!("option {flag} needs a value")),
            }
        };
        let flag: &'static str = match name {
            "--parity" => {
                let v = value("--parity")?;
                raw.parity = match v.as_str() {
                    "16" => 16,
                    "32" => 32,
                    "48" => 48,
                    "64" => 64,
                    _ => return Err(format!("--parity must be 16, 32, 48 or 64 (got `{v}`)")),
                };
                "--parity"
            }
            "--color" | "--colour" => {
                raw.color = true;
                "--color"
            }
            "--carousel" => {
                raw.carousel = true;
                "--carousel"
            }
            "--session" => {
                let v = value("--session")?;
                let digits = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")).unwrap_or(&v);
                if digits.is_empty() || digits.len() > 8 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!("--session must be 1 to 8 hex digits (got `{v}`)"));
                }
                raw.session = Some(u32::from_str_radix(digits, 16).map_err(|_| format!("--session: bad value `{v}`"))?);
                "--session"
            }
            "--created" => {
                let v = value("--created")?;
                raw.created = Some(v.parse::<u64>().map_err(|_| format!("--created must be a whole number of seconds (got `{v}`)"))?);
                "--created"
            }
            "--fps" => {
                let v = value("--fps")?;
                let fps = v.parse::<f64>().ok().filter(|f| f.is_finite() && (1.0..=30.0).contains(f));
                raw.fps = fps.ok_or_else(|| format!("--fps must be a number from 1 to 30 (got `{v}`)"))?;
                "--fps"
            }
            "--seconds" | "--passes" => {
                let flag = if name == "--seconds" { "--seconds" } else { "--passes" };
                let v = value(flag)?;
                let n = v.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0);
                let n = n.ok_or_else(|| format!("{flag} must be a positive number (got `{v}`)"))?;
                raw.limit = if flag == "--seconds" { Limit::Seconds(n) } else { Limit::Passes(n) };
                flag
            }
            "--forever" => {
                raw.limit = Limit::Forever;
                "--forever"
            }
            "--exact-color" | "--exact-colour" => {
                raw.exact_color = true;
                "--exact-color"
            }
            "--yes" | "-y" => {
                raw.yes = true;
                "--yes"
            }
            "--assume-size" => {
                let v = value("--assume-size")?;
                let parsed = v.split_once(['x', 'X']).and_then(|(c, r)| Some((c.parse::<u16>().ok()?, r.parse::<u16>().ok()?)));
                raw.assume_size = Some(parsed.filter(|(c, r)| *c > 0 && *r > 0).ok_or_else(|| format!("--assume-size must look like 320x90 (got `{v}`)"))?);
                "--assume-size"
            }
            "--frame" => {
                let v = value("--frame")?;
                raw.frame = v.parse::<u32>().map_err(|_| format!("--frame must be a whole number from 0 (got `{v}`)"))?;
                "--frame"
            }
            "--out" | "-o" => {
                let v = value("--out")?;
                if v.is_empty() {
                    return Err("--out needs a file name".into());
                }
                raw.out = Some(PathBuf::from(v));
                "--out"
            }
            "--scale" => {
                let v = value("--scale")?;
                let k = v.parse::<usize>().ok().filter(|k| (1..=64).contains(k));
                raw.scale = k.ok_or_else(|| format!("--scale must be a whole number from 1 to 64 (got `{v}`)"))?;
                "--scale"
            }
            "--test-pattern" => {
                raw.test_pattern = true;
                "--test-pattern"
            }
            _ => return Err(format!("unknown option `{name}`")),
        };
        if inline.is_some() {
            return Err(format!("option {flag} takes no value"));
        }
        if matches!(flag, "--seconds" | "--passes" | "--forever") {
            if let Some(previous) = limit_flag.filter(|p| *p != flag) {
                return Err(format!("{previous} and {flag} cannot be combined"));
            }
            limit_flag = Some(flag);
        }
        if !raw.seen.contains(&flag) {
            raw.seen.push(flag);
        }
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(line: &str) -> Result<Command, String> {
        let argv: Vec<String> = line.split_whitespace().map(String::from).collect();
        parse(&argv)
    }

    #[test]
    fn send_defaults() {
        let Command::Send { paths, coding, display } = p("send a.bin dir").unwrap() else { panic!() };
        assert_eq!(paths, vec![PathBuf::from("a.bin"), PathBuf::from("dir")]);
        assert_eq!(coding, Coding { parity: 32, color: false, carousel: false, session: None, created: None });
        assert_eq!(display, Display { fps: 10.0, limit: Limit::Forever, yes: false, exact_color: false, assume_size: None });
    }

    #[test]
    fn send_all_options_in_any_position() {
        let cmd = p("send --fps 12.5 a --parity=64 --color --carousel --session DEADbeef b --passes 2 --yes --created 1700000000").unwrap();
        let Command::Send { paths, coding, display } = cmd else { panic!() };
        assert_eq!(paths.len(), 2);
        assert_eq!(coding, Coding { parity: 64, color: true, carousel: true, session: Some(0xDEAD_BEEF), created: Some(1_700_000_000) });
        assert_eq!(display.fps, 12.5);
        assert_eq!(display.limit, Limit::Passes(2.0));
        assert!(display.yes);
    }

    #[test]
    fn double_dash_ends_the_options() {
        let Command::Send { paths, .. } = p("send -- --fps -x").unwrap() else { panic!() };
        assert_eq!(paths, vec![PathBuf::from("--fps"), PathBuf::from("-x")]);
    }

    #[test]
    fn bad_values_are_errors_not_panics() {
        for line in [
            "",
            "frobnicate",
            "--fps 3",
            "send",
            "send a --fps",
            "send a --fps 0",
            "send a --fps 31",
            "send a --fps nan",
            "send a --fps ten",
            "send a --parity 20",
            "send a --session xyz",
            "send a --session 123456789",
            "send a --session",
            "send a --seconds -1",
            "send a --seconds 5 --passes 2",
            "send a --bogus",
            "send a --yes=1",
            "send a --frame 3",
            "send a --assume-size 320",
            "test-pattern a.bin",
            "info",
            "info a --seconds 3",
            "dump a",
            "dump a --out",
            "dump --out f.pgm",
            "dump a --out f.pgm --frame -1",
            "dump a --out f.pgm --scale 0",
            "dump a --out f.pgm --fps 5",
            "selftest now",
            "selftest --color",
        ] {
            assert!(p(line).is_err(), "`{line}` should be rejected");
        }
    }

    #[test]
    fn error_messages_name_the_problem() {
        assert_eq!(p("send a --fps 99").unwrap_err(), "--fps must be a number from 1 to 30 (got `99`)");
        assert_eq!(p("info a --yes").unwrap_err(), "option --yes does not apply to `info`");
        assert_eq!(p("send").unwrap_err(), "`send` needs at least one file or folder");
        assert_eq!(p("send a --seconds 5 --passes 2").unwrap_err(), "--seconds and --passes cannot be combined");
    }

    #[test]
    fn info_dump_and_the_rest() {
        assert_eq!(
            p("info a --fps 20 --parity 16").unwrap(),
            Command::Info { paths: vec![PathBuf::from("a")], coding: Coding { parity: 16, color: false, carousel: false, session: None, created: None }, fps: 20.0 }
        );
        let Command::Dump { frame, out, scale, test_pattern, .. } = p("dump a --frame 7 --out f.pgm").unwrap() else { panic!() };
        assert_eq!((frame, out, scale, test_pattern), (7, PathBuf::from("f.pgm"), 6, false));
        assert!(matches!(p("dump --test-pattern --out f.pgm --scale 2").unwrap(), Command::Dump { test_pattern: true, scale: 2, .. }));
        assert_eq!(p("selftest").unwrap(), Command::Selftest);
        assert_eq!(p("--help").unwrap(), Command::Help);
        assert_eq!(p("send a --help").unwrap(), Command::Help);
        assert_eq!(p("--version").unwrap(), Command::Version);
        assert!(matches!(p("test-pattern --seconds 2.5").unwrap(), Command::TestPattern { display: Display { limit: Limit::Seconds(s), .. }, .. } if s == 2.5));
        assert!(matches!(p("demo --color --assume-size 330x95").unwrap(), Command::Demo { color: true, display: Display { assume_size: Some((330, 95)), .. } }));
    }
}
