use std::io::BufRead;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::pipe::{PipeFlags, pipe_with};
use wayland_client::Connection;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{wl_compositor, wl_output, wl_seat, wl_shm, wl_subcompositor};
use wayland_protocols::wp::alpha_modifier::v1::client::wp_alpha_modifier_v1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1;
use wayland_protocols::wp::viewporter::client::wp_viewporter;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1;

use noir_wallpaper::command::{Command, error_event, parse_command};
use noir_wallpaper::fit::{Fit, Rgb, parse_color};
use noir_wallpaper::surface::{App, Globals, Wallpaper, log, tune_malloc};

enum Input {
    Line(String),
    Eof,
}

fn usage() -> ! {
    eprintln!(
        "usage: noir-wallpaper serve\n       noir-wallpaper show --image <file> --fit <fill|fit|center|tile> --background <#RRGGBB>"
    );
    std::process::exit(2);
}

fn parse_show(args: &[String]) -> Option<Wallpaper> {
    let mut image = None;
    let mut fit = Fit::Fill;
    let mut background = Rgb(0x0B, 0x0B, 0x0C);
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it.next()?;
        match flag.as_str() {
            "--image" => image = Some(PathBuf::from(value)),
            "--fit" => fit = Fit::parse(value)?,
            "--background" => background = parse_color(value)?,
            _ => return None,
        }
    }
    Some(Wallpaper {
        path: Some(image?),
        fit,
        background,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let serve = match args.first().map(String::as_str) {
        Some("serve") => true,
        Some("show") => false,
        _ => usage(),
    };
    let initial = if serve {
        None
    } else {
        Some(parse_show(&args[1..]).unwrap_or_else(|| usage()))
    };
    if let Err(e) = run(serve, initial) {
        eprintln!("noir-wallpaper: {e}");
        std::process::exit(1);
    }
}

fn run(serve: bool, initial: Option<Wallpaper>) -> Result<(), Box<dyn std::error::Error>> {
    tune_malloc();
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();

    let compositor = globals.bind::<wl_compositor::WlCompositor, _, _>(&qh, 1..=6, ())?;
    let shm = globals.bind::<wl_shm::WlShm, _, _>(&qh, 1..=1, ())?;
    let layer_shell =
        globals.bind::<zwlr_layer_shell_v1::ZwlrLayerShellV1, _, _>(&qh, 1..=4, ())?;
    let viewporter = globals
        .bind::<wp_viewporter::WpViewporter, _, _>(&qh, 1..=1, ())
        .ok();
    let fractional = globals
        .bind::<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, ())
        .ok();
    let alpha = globals
        .bind::<wp_alpha_modifier_v1::WpAlphaModifierV1, _, _>(&qh, 1..=1, ())
        .ok();
    if viewporter.is_none() {
        log("wp_viewporter missing: using integer buffer scale");
    }
    if fractional.is_none() {
        log("wp_fractional_scale_manager_v1 missing: using integer output scale");
    }
    if alpha.is_none() {
        log("wp_alpha_modifier_v1 missing: wallpaper changes are instant");
    }

    let subcompositor = globals
        .bind::<wl_subcompositor::WlSubcompositor, _, _>(&qh, 1..=1, ())
        .ok();
    if subcompositor.is_none() {
        log("wl_subcompositor missing: wallpaper changes are instant");
    }
    // Optional: only needed to report right clicks on the wallpaper.
    let seat = globals.bind::<wl_seat::WlSeat, _, _>(&qh, 1..=5, ()).ok();
    if seat.is_none() {
        log("wl_seat missing: no desktop context menu");
    }

    let mut app = App::new(Globals {
        compositor,
        shm,
        layer_shell,
        viewporter,
        fractional_manager: fractional,
        alpha_modifier: alpha,
        subcompositor,
    });
    globals.contents().with_list(|list| {
        for g in list.iter().filter(|g| g.interface == "wl_output") {
            let out = globals.registry().bind::<wl_output::WlOutput, _, _>(
                g.name,
                g.version.min(4),
                &qh,
                g.name,
            );
            app.add_output(g.name, out);
        }
    });
    if let Some(w) = initial
        && let Err(e) = app.set(w, 0, &qh)
    {
        log(&e);
    }

    // stdin -> channel, with a pipe so the poll below wakes up.
    let (wake_r, wake_w) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
    let (tx, rx) = mpsc::channel::<Input>();
    if serve {
        std::thread::spawn(move || {
            let wake = |w: &std::os::fd::OwnedFd| {
                let _ = rustix::io::write(w, &[1]);
            };
            for line in std::io::stdin().lock().lines() {
                match line {
                    Ok(l) => {
                        let _ = tx.send(Input::Line(l));
                        wake(&wake_w);
                    }
                    Err(_) => break,
                }
            }
            let _ = tx.send(Input::Eof);
            wake(&wake_w);
        });
    }

    loop {
        queue.flush()?;
        queue.dispatch_pending(&mut app)?;
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let ready = {
            let wl_fd = guard.connection_fd();
            let mut fds = [
                PollFd::new(&wl_fd, PollFlags::IN),
                PollFd::new(&wake_r, PollFlags::IN),
            ];
            let timeout = app.next_deadline().map(|d| Timespec {
                tv_sec: d.as_secs() as _,
                tv_nsec: d.subsec_nanos() as _,
            });
            poll(&mut fds, timeout.as_ref())?;
            fds[0].revents().contains(PollFlags::IN)
        };
        if ready {
            guard.read()?;
        } else {
            drop(guard);
        }
        queue.dispatch_pending(&mut app)?;
        app.tick(Instant::now());

        let mut sink = [0u8; 64];
        let _ = rustix::io::read(wake_r.as_fd(), &mut sink);
        while let Ok(input) = rx.try_recv() {
            match input {
                Input::Eof => return Ok(()),
                Input::Line(line) => {
                    if !handle_line(&mut app, &line, &qh) {
                        return Ok(());
                    }
                }
            }
        }
    }
}

/// Run one command line. Returns false when the daemon should exit.
fn handle_line(app: &mut App, line: &str, qh: &wayland_client::QueueHandle<App>) -> bool {
    match parse_command(line) {
        Ok(Command::Set {
            path,
            fit,
            background,
            fade_ms,
        }) => {
            let started = Instant::now();
            let result = app.set(
                Wallpaper {
                    path: Some(path),
                    fit,
                    background,
                },
                fade_ms,
                qh,
            );
            debug(&format!("set took {} ms", started.elapsed().as_millis()));
            if let Err(e) = result {
                println!("{}", error_event(&e));
            }
        }
        Ok(Command::Color {
            background,
            fade_ms,
        }) => {
            let solid = Wallpaper {
                path: None,
                fit: Fit::Fill,
                background,
            };
            if let Err(e) = app.set(solid, fade_ms, qh) {
                println!("{}", error_event(&e));
            }
        }
        Ok(Command::Hide) => app.hide(),
        Ok(Command::Show) => app.show(qh),
        Ok(Command::Quit) => return false,
        Err(e) => println!("{}", error_event(&e)),
    }
    true
}

/// Timing lines for diagnosis, only when `NOIR_WALLPAPER_DEBUG` is set.
fn debug(msg: &str) {
    if std::env::var_os("NOIR_WALLPAPER_DEBUG").is_some() {
        log(msg);
    }
}
