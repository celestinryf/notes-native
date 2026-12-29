use std::path::PathBuf;

pub const USAGE: &str = "usage: notes [--dir <path> | --sample] [--hidden]\n       notes ctl <command> [json | --name value ...]";
pub const CTL: &str = "ctl";
pub const HIDDEN: &str = "--hidden";
pub const SAMPLE: &str = "--sample";
pub const INSTALLER_RUN: &str = "--veloapp-";
pub const CRASH_TEST: &str = "--crash-test";
pub const CRASH_TEST_IN_BACKGROUND: &str = "--crash-test-in-background";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub dir: Option<PathBuf>,
    pub hidden: bool,
    pub sample: bool,
}

impl Launch {
    pub fn login_args(&self) -> Vec<String> {
        let mut out = vec![HIDDEN.to_owned()];
        if let Some(dir) = &self.dir {
            out.push("--dir".to_owned());
            let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.clone());
            out.push(dir.to_string_lossy().into_owned());
        }
        out
    }
}

pub fn ctl(args: &[String]) -> Option<&[String]> {
    match args.split_first() {
        Some((first, rest)) if first == CTL => Some(rest),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashTest {
    Main,
    Background,
}

pub fn crash_test(args: &[String]) -> Option<(CrashTest, &[String])> {
    let (first, rest) = args.split_first()?;
    match first.as_str() {
        CRASH_TEST => Some((CrashTest::Main, rest)),
        CRASH_TEST_IN_BACKGROUND => Some((CrashTest::Background, rest)),
        _ => None,
    }
}

pub fn opens_the_app(args: &[String]) -> bool {
    ctl(args).is_none() && !args.iter().any(|arg| arg.starts_with(INSTALLER_RUN))
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Launch, String> {
    let mut launch = Launch::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => match args.next() {
                Some(dir) if launch.dir.is_none() => launch.dir = Some(PathBuf::from(dir)),
                Some(_) => return Err("--dir is given more than once".to_owned()),
                None => return Err("--dir needs a folder".to_owned()),
            },
            HIDDEN => launch.hidden = true,
            SAMPLE => launch.sample = true,
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    if launch.sample && launch.dir.is_some() {
        return Err("--dir and --sample can't be used together".to_owned());
    }
    Ok(launch)
}
