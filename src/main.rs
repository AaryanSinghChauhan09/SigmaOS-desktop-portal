//! desktop-portal — XDG desktop portal backend and config auditor.
//!
//! Commands:
//!   portals [--dir DIR]...   Audit portal config dirs (default: XDG dirs)
//!   backend <portal>         Print the resolved preferred backend
//!   session create <appid>   Create a portal session token
//!   request screenshot ...   Build a Screenshot request (plan only)
//!
//! Config audit reads `*-portals.conf`/`portals.conf` files and
//! `portals/*.portal` backend descriptions under each config dir.

use sigmaos_desktop_portal::config::{audit_dirs, REQUIRED_PORTALS};
use sigmaos_desktop_portal::{
    FileChooserMode, FileChooserRequest, PortalBackend, ScreenshotMode, ScreenshotRequest,
};
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> ! {
    eprintln!("usage: desktop-portal <portals|backend|session|request> [args] [--dir DIR]");
    std::process::exit(2);
}

/// Default XDG portal config dirs, lowest to highest precedence.
fn default_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![PathBuf::from("/usr/share/xdg-desktop-portal")];
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_DIRS") {
        for d in std::env::split_paths(&xdg) {
            dirs.push(d.join("xdg-desktop-portal"));
        }
    } else {
        dirs.push(PathBuf::from("/etc/xdg/xdg-desktop-portal"));
    }
    dirs.push(PathBuf::from("/etc/xdg-desktop-portal"));
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(
            PathBuf::from(home)
                .join(".config")
                .join("xdg-desktop-portal"),
        );
    }
    dirs
}

fn dirs_from_args(args: &[String]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--dir" {
            if let Some(d) = it.next() {
                dirs.push(PathBuf::from(d));
            }
        }
    }
    if dirs.is_empty() {
        default_dirs()
    } else {
        dirs
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else { usage() };

    match cmd.as_str() {
        "portals" => {
            let audit = audit_dirs(&dirs_from_args(&args[1..]));
            println!("{audit}");
            println!("backend files: {}", audit.backend_files.len());
            for b in &audit.backend_files {
                println!(
                    "  {} dbus={} use_in={}",
                    b.path.display(),
                    b.dbus_name,
                    b.use_in.join(",")
                );
            }
            println!("required portals: {}", REQUIRED_PORTALS.len());
            if audit.is_complete() {
                println!("coverage: complete");
            } else {
                println!("coverage: INCOMPLETE ({} missing)", audit.missing.len());
            }
            if audit.errors.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "backend" => {
            let portal = args.get(1).cloned().unwrap_or_else(|| usage());
            let portal = if portal.contains('.') {
                portal
            } else {
                format!("org.freedesktop.impl.portal.{portal}")
            };
            let audit = audit_dirs(&dirs_from_args(&args[2..]));
            match audit.backend_for(&portal) {
                Some(b) => {
                    println!("{portal} -> {b}");
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("no backend configured for {portal}");
                    ExitCode::FAILURE
                }
            }
        }
        "session" => {
            let sub = args.get(1).map(String::as_str).unwrap_or_else(|| usage());
            let mut backend = PortalBackend::new();
            match sub {
                "create" => {
                    let appid = args.get(2).cloned().unwrap_or_else(|| usage());
                    match backend.create_session(&appid) {
                        Ok(token) => {
                            println!("{token}");
                            ExitCode::SUCCESS
                        }
                        Err(e) => {
                            eprintln!("{e}");
                            ExitCode::FAILURE
                        }
                    }
                }
                _ => usage(),
            }
        }
        "request" => {
            let sub = args.get(1).map(String::as_str).unwrap_or_else(|| usage());
            match sub {
                "screenshot" => {
                    let interactive = args.iter().any(|a| a == "--interactive");
                    let req = ScreenshotRequest {
                        app_id: "org.sigmaos.app".into(),
                        mode: ScreenshotMode::Fullscreen,
                        interactive,
                    };
                    let backend = PortalBackend::new();
                    // Plan only: no real capture without a compositor portal.
                    let resp = backend
                        .handle_screenshot(&req, Some("/tmp/sigmaos-shot.png".into()))
                        .map_err(|e| e.to_string());
                    match resp {
                        Ok(r) => {
                            println!("response={} uris={}", r.response_code, r.uris.join(","));
                            ExitCode::SUCCESS
                        }
                        Err(e) => {
                            eprintln!("{e}");
                            ExitCode::FAILURE
                        }
                    }
                }
                "chooser" => {
                    let mode = if args.iter().any(|a| a == "--save") {
                        FileChooserMode::SaveFile
                    } else {
                        FileChooserMode::OpenFile
                    };
                    let files: Vec<String> = args[2..]
                        .iter()
                        .filter(|a| !a.starts_with("--"))
                        .cloned()
                        .collect();
                    let req = FileChooserRequest::new("org.sigmaos.app", "Choose", mode);
                    let backend = PortalBackend::new();
                    match req.and_then(|r| backend.handle_file_chooser(&r, files)) {
                        Ok(resp) => {
                            println!(
                                "response={} uris={}",
                                resp.response_code,
                                resp.uris.join(",")
                            );
                            ExitCode::SUCCESS
                        }
                        Err(e) => {
                            eprintln!("{e}");
                            ExitCode::FAILURE
                        }
                    }
                }
                _ => usage(),
            }
        }
        _ => usage(),
    }
}
