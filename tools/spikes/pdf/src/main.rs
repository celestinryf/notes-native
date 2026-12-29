mod renderer;
#[cfg(feature = "hayro")]
mod with_hayro;
#[cfg(feature = "pdfium")]
mod with_pdfium;

use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

use renderer::{Document, Picture, renderer};
use serde_json::json;

const FULL_SIZE: f32 = 96.0 / 72.0;
const ROUNDS: usize = 41;
const MANY_PAGES: usize = 100;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[&str]) -> Result<(), String> {
    match args {
        ["check", library, folder] => check(library, folder),
        ["time", library, file, password @ ..] => time(library, file, password.first().copied()),
        ["memory", library, file] => memory(library, file),
        ["draw", library, file, percent, folder, password @ ..] => draw(library, file, number(percent)?, folder, password.first().copied()),
        ["read", library, file, page, password @ ..] => read(library, file, page.parse().map_err(|_| "page is not a number")?, password.first().copied()),
        ["try", library, file] => try_file(library, file),
        ["worker", library, file] => worker(library, file),
        ["remote", library, file] => remote(library, file),
        #[cfg(feature = "pdfium")]
        ["write", file, out] => save(out, &with_pdfium::PdfiumLibrary::load()?.write(bytes_of(file)?, false)?),
        #[cfg(feature = "pdfium")]
        ["write-drawn", file, out] => save(out, &with_pdfium::PdfiumLibrary::load()?.write(bytes_of(file)?, true)?),
        #[cfg(feature = "pdfium")]
        ["type", file, out] => save(out, &with_pdfium::PdfiumLibrary::load()?.fill_as_typed(bytes_of(file)?)?),
        #[cfg(feature = "pdfium")]
        ["fill", file, out] => save(out, &with_pdfium::PdfiumLibrary::load()?.fill(bytes_of(file)?)?),
        _ => Err("use: check | time | memory | draw | read | try | worker | remote | write | write-drawn | fill | type".to_owned()),
    }
}

fn number(percent: &str) -> Result<f32, String> {
    percent.parse::<f32>().map_err(|error| error.to_string())
}

fn bytes_of(file: &str) -> Result<Vec<u8>, String> {
    std::fs::read(file).map_err(|error| format!("{file}: {error}"))
}

#[cfg(feature = "pdfium")]
fn save(file: &str, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(file, bytes).map_err(|error| format!("{file}: {error}"))
}

fn scale_of(percent: f32) -> f32 {
    FULL_SIZE * percent / 100.0
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(f64::NAN)
}

fn milliseconds(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn ink(picture: &Picture) -> f64 {
    let pixels = picture.bgra.as_chunks::<4>().0;
    let marked = pixels.iter().filter(|pixel| pixel[..3].iter().any(|channel| *channel < 200)).count();
    marked as f64 / pixels.len().max(1) as f64
}

struct Expected {
    file: &'static str,
    pages: usize,
    size: (f32, f32),
    least_ink: f64,
    password: Option<&'static str>,
}

const A4: (f32, f32) = (595.0, 841.0);
const SIMPLE: [Expected; 12] = [
    Expected { file: "text-1", pages: 1, size: A4, least_ink: 0.04, password: None },
    Expected { file: "text-500", pages: 500, size: A4, least_ink: 0.04, password: None },
    Expected { file: "scan", pages: 2, size: A4, least_ink: 0.04, password: None },
    Expected { file: "vector", pages: 1, size: A4, least_ink: 0.2, password: None },
    Expected { file: "fonts-missing", pages: 1, size: A4, least_ink: 0.005, password: None },
    Expected { file: "right-to-left", pages: 1, size: (0.0, 0.0), least_ink: 0.002, password: None },
    Expected { file: "form", pages: 1, size: A4, least_ink: 0.005, password: None },
    Expected { file: "form-no-drawings", pages: 1, size: A4, least_ink: 0.0005, password: None },
    Expected { file: "comments", pages: 1, size: A4, least_ink: 0.04, password: None },
    Expected { file: "password-aes256", pages: 1, size: A4, least_ink: 0.04, password: Some("notes") },
    Expected { file: "password-rc4", pages: 1, size: A4, least_ink: 0.04, password: Some("notes") },
    Expected { file: "unusual-size", pages: 3, size: (5000.0, 300.0), least_ink: 0.005, password: None },
];

fn check(library: &str, folder: &str) -> Result<(), String> {
    let renderer = renderer(library)?;
    let mut failed = 0;
    for expected in &SIMPLE {
        let bytes = bytes_of(&format!("{folder}/{}.pdf", expected.file))?;
        let mut line = String::new();
        let outcome = renderer.open(bytes.clone(), expected.password, &mut |document| {
            let size = document.page_size(0)?;
            let picture = document.draw(0, FULL_SIZE)?;
            let found = ink(&picture);
            for page in 1..document.page_count().min(3) {
                if ink(&document.draw(page, FULL_SIZE)?) < 0.005 {
                    return Err(format!("page {} is blank", page + 1));
                }
            }
            line = format!("{} pages, {} x {} points, {} x {} pixels, ink {found:.4}", document.page_count(), size.0, size.1, picture.width, picture.height);
            let right_size = expected.size.0 == 0.0 || ((size.0 - expected.size.0).abs() < 2.0 && (size.1 - expected.size.1).abs() < 2.0);
            if document.page_count() == expected.pages && right_size && found >= expected.least_ink { Ok(()) } else { Err("not what the file holds".to_owned()) }
        });
        let refused = expected.password.is_none() || renderer.open(bytes, Some("wrong"), &mut |_| Ok(())).is_err();
        let outcome = outcome.and_then(|()| if refused { Ok(()) } else { Err("opened with a wrong password".to_owned()) });
        failed += usize::from(outcome.is_err());
        println!("{library} {}: {} ({line})", expected.file, outcome.err().unwrap_or_else(|| "ok".to_owned()));
    }
    if failed == 0 { Ok(()) } else { Err(format!("{failed} files failed")) }
}

fn time(library: &str, file: &str, password: Option<&str>) -> Result<(), String> {
    let start = Instant::now();
    let renderer = renderer(library)?;
    let load = milliseconds(start);
    let bytes = bytes_of(file)?;
    let mut open = Vec::new();
    let mut first = Vec::new();
    let mut full = Vec::new();
    let mut large = Vec::new();
    let mut marks = 0.0;
    for _ in 0..ROUNDS {
        let copy = bytes.clone();
        let start = Instant::now();
        renderer.open(copy, password, &mut |document| {
            open.push(milliseconds(start));
            for (percent, times) in [(100.0, &mut first), (100.0, &mut full), (300.0, &mut large)] {
                let start = Instant::now();
                let picture = document.draw(0, scale_of(percent))?;
                times.push(milliseconds(start));
                marks = ink(&picture);
            }
            Ok(())
        })?;
    }
    let result = json!({ "load": load, "open": median(open), "first100": median(first), "draw100": median(full), "draw300": median(large.clone()), "fastest300": large.into_iter().fold(f64::INFINITY, f64::min), "ink300": marks });
    println!("{result}");
    Ok(())
}

fn resident(field: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status.lines().find_map(|line| line.strip_prefix(field)).and_then(|rest| rest.split_whitespace().next()).and_then(|kilobytes| kilobytes.parse().ok()).unwrap_or(0)
}

fn memory(library: &str, file: &str) -> Result<(), String> {
    let bytes = bytes_of(file)?;
    let before = resident("VmRSS:");
    let renderer = renderer(library)?;
    renderer.open(bytes, None, &mut |document| {
        let opened = resident("VmRSS:");
        let start = Instant::now();
        let mut after = Vec::new();
        for page in 0..MANY_PAGES {
            if ink(&document.draw(page, FULL_SIZE)?) < 0.02 {
                return Err(format!("page {page} is blank"));
            }
            if [0, 9, 49, 99].contains(&page) {
                after.push(resident("VmRSS:"));
            }
        }
        let each = milliseconds(start) / MANY_PAGES as f64;
        println!("{}", json!({ "before": before, "opened": opened, "after_1_10_50_100": after, "peak": resident("VmHWM:"), "each_page_ms": each }));
        Ok(())
    })?;
    println!("{}", json!({ "closed": resident("VmRSS:") }));
    Ok(())
}

fn save_picture(path: &Path, picture: &Picture) -> Result<(), String> {
    let mut rgba = picture.bgra.clone();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    image::save_buffer(path, &rgba, picture.width, picture.height, image::ColorType::Rgba8).map_err(|error| error.to_string())
}

fn draw(library: &str, file: &str, percent: f32, folder: &str, password: Option<&str>) -> Result<(), String> {
    let name = Path::new(file).file_stem().and_then(|name| name.to_str()).unwrap_or("file").to_owned();
    renderer(library)?.open(bytes_of(file)?, password, &mut |document| {
        for page in 0..document.page_count().min(3) {
            let picture = document.draw(page, scale_of(percent))?;
            save_picture(&Path::new(folder).join(format!("{name}-{}-{library}.png", page + 1)), &picture)?;
        }
        Ok(())
    })
}

fn read(library: &str, file: &str, page: usize, password: Option<&str>) -> Result<(), String> {
    renderer(library)?.open(bytes_of(file)?, password, &mut |document| {
        let start = Instant::now();
        let content = document.read(page)?;
        let took = milliseconds(start);
        println!("{}", json!({ "ms": took, "content": content }));
        Ok(())
    })
}

fn try_file(library: &str, file: &str) -> Result<(), String> {
    let bytes = bytes_of(file)?;
    let mut drawn = 0;
    let mut pages = 0;
    let mut most_ink = 0.0_f64;
    let mut refused = None;
    let outcome = renderer(library)?.open(bytes, None, &mut |document| {
        pages = document.page_count();
        for page in 0..pages.min(3) {
            match document.draw(page, FULL_SIZE) {
                Ok(picture) => {
                    drawn += 1;
                    most_ink = most_ink.max(ink(&picture));
                }
                Err(error) => refused = Some(error),
            }
            document.read(page)?;
        }
        Ok(())
    });
    let error = outcome.err().or(refused);
    println!("{}", json!({ "pages": pages, "drawn": drawn, "ink": most_ink, "error": error, "peak": resident("VmHWM:") }));
    Ok(())
}

fn worker(library: &str, file: &str) -> Result<(), String> {
    let input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut lines = input.lines();
    renderer(library)?.open(bytes_of(file)?, None, &mut |document: &dyn Document| {
        for line in lines.by_ref() {
            let line = line.map_err(|error| error.to_string())?;
            let (page, percent) = line.split_once(' ').ok_or("a request is a page and a zoom")?;
            let picture = document.draw(page.parse().map_err(|_| "page is not a number")?, scale_of(number(percent)?))?;
            let reply = output
                .write_all(&picture.width.to_le_bytes())
                .and_then(|()| output.write_all(&picture.height.to_le_bytes()))
                .and_then(|()| output.write_all(&picture.bgra))
                .and_then(|()| output.flush());
            reply.map_err(|error| error.to_string())?;
        }
        Ok(())
    })
}

fn remote(library: &str, file: &str) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let start = Instant::now();
    let mut child = Command::new(program).args(["worker", library, file]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|error| error.to_string())?;
    let mut input = child.stdin.take().ok_or("no way to write to the worker")?;
    let mut output = child.stdout.take().ok_or("no way to read from the worker")?;
    let mut ask = |percent: u32| -> Result<(f64, f64), String> {
        let start = Instant::now();
        writeln!(input, "0 {percent}").map_err(|error| error.to_string())?;
        let mut size = [0; 8];
        output.read_exact(&mut size).map_err(|error| format!("the worker stopped: {error}"))?;
        let [w0, w1, w2, w3, h0, h1, h2, h3] = size;
        let (width, height) = (u32::from_le_bytes([w0, w1, w2, w3]), u32::from_le_bytes([h0, h1, h2, h3]));
        let mut bgra = vec![0; width as usize * height as usize * 4];
        output.read_exact(&mut bgra).map_err(|error| format!("the worker stopped: {error}"))?;
        Ok((milliseconds(start), ink(&Picture { width, height, bgra })))
    };
    ask(100)?;
    let ready = milliseconds(start);
    let mut full = Vec::new();
    let mut large = Vec::new();
    let mut marks = 0.0;
    for _ in 0..ROUNDS {
        full.push(ask(100)?.0);
        let answer = ask(300)?;
        large.push(answer.0);
        marks = answer.1;
    }
    drop(input);
    let left = child.wait().map_err(|error| error.to_string())?;
    println!("{}", json!({ "start_and_first_page": ready, "draw100": median(full), "draw300": median(large), "ink300": marks, "worker": left.to_string() }));
    Ok(())
}
