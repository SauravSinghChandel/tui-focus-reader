mod app;
mod config;
mod layout;
mod markdown;
mod source;
mod storage;
mod terminal;

use config::Config;
use source::Source;
use std::{
    env,
    io::{self, IsTerminal},
    os::unix::process::CommandExt,
    process::Command,
    process::Stdio,
};

const HELP: &str =
    "reader [--float | --window | --fullscreen] [--pane %ID] [--pick | --clipboard | FILE | -]
  reader                  match this tmux pane, or show the source picker
  reader --float          open automatically for this desktop
  reader --window         open a normal desktop window
  reader --fullscreen     open fullscreen in Kitty
  reader --pick           select a source manually
  reader --pane %28       match a specific tmux pane
  reader --clipboard      read the system clipboard
  reader README.md        open a local file
  git diff | reader       read a snapshot from stdin
  reader --print FILE     output rendered text without terminal controls
  ?                       keyboard help inside the reader";

fn tiling_desktop(desktop: &str) -> bool {
    desktop.to_ascii_lowercase().split([':', ';']).any(|name| {
        matches!(
            name,
            "hyprland" | "sway" | "i3" | "bspwm" | "awesome" | "qtile" | "niri" | "dwm" | "river"
        )
    })
}
fn launch(cfg: &Config, args: &[String], mode: &str, pane: Option<&str>) -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let args: Vec<_> = args.iter().filter(|s| s.as_str() != mode).collect();
    let has = |key: &str| env::var_os(key).is_some_and(|v| !v.is_empty());
    if !has("WAYLAND_DISPLAY") && !has("DISPLAY") {
        if mode == "--float" && pane.is_some() && has("TMUX") {
            // tmux concatenates a single argument as shell input. Always pass
            // the explicit pane as separate arguments to use exec directly.
            let mut cmd = Command::new("tmux");
            cmd.args(["display-popup", "-E", "-w", "95%", "-h", "95%"])
                .arg(&exe);
            if !args.iter().any(|s| s.as_str() == "--pane") {
                cmd.args(["--pane", pane.unwrap_or_default()]);
            }
            return Err(cmd.args(&args).exec().to_string());
        }
        return Err("No graphical display. Run reader without a window flag.".into());
    }
    let desktop = env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let tiled = tiling_desktop(&desktop)
        || ["HYPRLAND_INSTANCE_SIGNATURE", "SWAYSOCK", "I3SOCK"]
            .iter()
            .any(|key| has(key));
    let fullscreen = mode == "--fullscreen" || (mode == "--float" && tiled);

    let mut cmd = Command::new("kitty");
    cmd.args([
        "--detach",
        if fullscreen {
            "--start-as=fullscreen"
        } else {
            "--start-as=normal"
        },
        "--class",
        "zen-reader",
        "--title",
        "Reader",
        "--override",
        &format!("font_size={}", cfg.font),
        "--override",
        "background_opacity=1",
        "--override",
        "map plus change_font_size current +1.0",
        "--override",
        "map equal change_font_size current +1.0",
        "--override",
        "map minus change_font_size current -1.0",
        "--override",
        "map shift+equal change_font_size current +1.0",
    ]);
    if cfg.theme == "light" {
        cmd.args([
            "--override",
            "background=#f5f3ed",
            "--override",
            "foreground=#242426",
        ]);
    } else {
        cmd.args([
            "--override",
            "background=#191a21",
            "--override",
            "foreground=#e0e0e6",
        ]);
    }
    cmd.arg("--directory")
        .arg(env::current_dir().map_err(|e| e.to_string())?)
        .arg(&exe)
        .args(&args);
    match cmd.status() {
        Ok(s) if s.success() => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound && mode != "--fullscreen" => {}
        Err(e) => return Err(format!("kitty: {e}")),
        Ok(_) => return Err("Kitty failed to launch".into()),
    }
    for (program, flag) in [
        ("gnome-terminal", "--"),
        ("konsole", "-e"),
        ("foot", "--"),
        ("x-terminal-emulator", "-e"),
        ("xterm", "-e"),
    ] {
        match Command::new(program)
            .arg(flag)
            .arg(&exe)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{program}: {e}")),
        }
    }
    Err("Install Kitty or run reader inside your terminal without a window flag".into())
}
fn run() -> Result<(), String> {
    // wcwidth needs LC_CTYPE to recognize wide and combining characters.
    unsafe {
        libc::setlocale(libc::LC_CTYPE, c"".as_ptr());
    }
    let args: Vec<_> = env::args().skip(1).collect();
    let mut it = args.iter();
    let mut pane = env::var("TMUX_PANE").ok();
    let mut explicit = false;
    let mut pick = false;
    let mut window = None;
    let mut print = false;
    let mut source = None;
    while let Some(arg) = it.next() {
        let src = match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "--version" => {
                println!("reader {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--float" | "--window" | "--fullscreen" => {
                if window.replace(arg.as_str()).is_some() {
                    return Err("Choose one window mode".into());
                }
                continue;
            }
            "--print" => {
                print = true;
                continue;
            }
            "--pick" => {
                pick = true;
                continue;
            }
            "--pane" => {
                pane = Some(it.next().ok_or("Expected --pane %ID")?.clone());
                explicit = true;
                continue;
            }
            "--clipboard" => Source::Clipboard,
            "-" => Source::Pipe,
            s if s.starts_with('-') => return Err(format!("Unknown option {s}\n{HELP}")),
            path => Source::File(path.into()),
        };
        if source.replace(src).is_some() {
            return Err("Choose one source".into());
        }
    }
    if pick && source.is_some() {
        return Err("--pick takes no source".into());
    }
    if pane.as_deref().is_some_and(|p| {
        p.strip_prefix('%')
            .is_none_or(|s| s.parse::<u32>().is_err())
    }) {
        return Err("Expected --pane %ID".into());
    }
    let cfg = Config::load()?;
    if let Some(mode) = window {
        if print || source == Some(Source::Pipe) {
            return Err("Use a file, --pane or --clipboard with --float".into());
        }
        return launch(&cfg, &args, mode, pane.as_deref());
    }
    if !pick && !explicit && source.is_none() && !io::stdin().is_terminal() {
        source = Some(Source::Pipe)
    }
    let initial = match source {
        Some(Source::Pipe) => {
            let s = io::read_to_string(io::stdin()).map_err(|e| e.to_string())?;
            if s.is_empty() {
                return Err("Empty input".into());
            }
            Some((Source::Pipe, vec![s]))
        }
        Some(src) => {
            let docs = src.load()?;
            Some((src, docs))
        }
        None => None,
    };
    if print {
        let (src, docs) = initial.ok_or("--print requires a file, pipe or --clipboard")?;
        for row in layout::layout(
            &docs[0],
            cfg.width,
            cfg.mode == "raw" || src.raw_by_default(&docs[0]),
        ) {
            println!("{}", row.text)
        }
        return Ok(());
    }
    app::run(cfg, pane, initial, !pick)
        .map_err(|e| format!("Terminal unavailable ({e}). Use --print for noninteractive output."))
}
fn main() {
    if let Err(e) = run() {
        eprintln!("reader: {}", layout::clean(&e));
        std::process::exit(1)
    }
}
