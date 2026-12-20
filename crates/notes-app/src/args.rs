use std::path::PathBuf;

pub const USAGE: &str = "usage: notes [--dir <path>]";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub dir: Option<PathBuf>,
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
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(launch)
}
