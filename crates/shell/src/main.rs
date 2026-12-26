//! Rustrome: a Chrome-style browser built on the Servo engine.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod cli;
mod command;
mod dialogs;
mod engine;
mod headless;
mod input;
mod platform;
mod protocol;
mod shortcuts;
mod tab;
mod ui;
mod window;

use std::path::Path;
use std::process::ExitCode;

use rustrome_core::omnibox;
use rustrome_core::profile::{Claim, Profile, ProfileLock};
use rustrome_core::search::SearchEngine;
use servo::EventLoopWaker;
use url::Url;
use winit::event_loop::EventLoop;

use crate::app::{App, Launch, UserEvent, Waker};
use crate::cli::Arguments;
use crate::engine::{Engine, EngineConfig};

fn main() -> ExitCode {
    let arguments = match cli::parse(std::env::args().skip(1)) {
        Ok(cli::Action::Run(arguments)) => arguments,
        Ok(cli::Action::ShowHelp) => {
            println!("{}", cli::USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(cli::Action::ShowVersion) => {
            println!("Rustrome {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("rustrome: {message}\nTry 'rustrome --help'.");
            return ExitCode::from(2);
        }
    };
    // Servo and rustls both need to be told which cryptography provider to use, because
    // more than one is linked in.
    if rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .is_err()
    {
        log::warn!("A cryptography provider was already installed");
    }
    let result = if arguments.headless {
        run_headless(&arguments)
    } else {
        run_browser(&arguments)
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("rustrome: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run_headless(arguments: &Arguments) -> Result<(), String> {
    let address = arguments
        .addresses
        .first()
        .map(|text| resolve(text, SearchEngine::default()));
    match address.flatten() {
        Some(url) => headless::run(arguments, url),
        None => Err("the address is empty".into()),
    }
}

fn run_browser(arguments: &Arguments) -> Result<(), String> {
    let directory = arguments
        .user_data_dir
        .clone()
        .unwrap_or_else(platform::default_profile_directory);
    let profile_error = |error| {
        format!(
            "could not open the profile in {}: {error}",
            directory.display()
        )
    };

    let profile = if arguments.incognito {
        Profile::open_incognito(&directory).map_err(profile_error)?
    } else {
        Profile::open(&directory).map_err(profile_error)?
    };
    let search_engine = profile.settings.search_engine;
    let addresses: Vec<_> = arguments
        .addresses
        .iter()
        .filter_map(|address| resolve(address, search_engine))
        .collect();

    // Incognito windows never write to the profile, so they can run next to anything.
    let lock = if arguments.incognito {
        None
    } else {
        let message = app::message(&addresses, arguments.new_window);
        match ProfileLock::claim(&directory, &message).map_err(profile_error)? {
            Claim::Owner(lock) => Some(lock),
            Claim::Forwarded => {
                println!("Opened in the Rustrome that is already running.");
                return Ok(());
            }
        }
    };

    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|error| format!("could not connect to the display: {error}"))?;
    let proxy = event_loop.create_proxy();
    if let Some(lock) = &lock {
        let proxy = proxy.clone();
        let result = lock.listen(move |message| {
            let _ = proxy.send_event(UserEvent::Message(message));
        });
        if let Err(error) = result {
            log::error!("Other launches cannot reach this one: {error}");
        }
    }

    let waker = Waker::new(proxy.clone());
    let engine = Engine::start(
        EngineConfig {
            storage: (!arguments.incognito).then(|| directory.join("engine")),
            certificate_file: arguments.certificate_file.as_deref(),
            settings: &profile.settings,
            headless: false,
        },
        waker.clone_box(),
    );
    let launch = Launch {
        user_data_dir: arguments.user_data_dir.clone(),
        certificate_file: arguments.certificate_file.clone(),
        window_size: arguments.window_size,
    };
    let mut app = App::new(engine, profile, lock, launch, addresses, proxy, waker);
    let result = event_loop.run_app(&mut app);
    app.shut_down()?;
    result.map_err(|error| format!("the event loop failed: {error}"))
}

/// Understand an address the way the address bar does, except that a name that exists on
/// disk means that file, as it does for other command line programs.
fn resolve(address: &str, search_engine: SearchEngine) -> Option<Url> {
    if let Ok(path) = Path::new(address).canonicalize() {
        return Url::from_file_path(path).ok();
    }
    omnibox::resolve(address, search_engine).map(|destination| destination.url().clone())
}
