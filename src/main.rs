mod cli;
mod git;
mod github;
mod gitignore;
mod json;
mod safety;
mod ui;
mod workflow;

use std::process::ExitCode;

use cli::Command;
use ui::Ui;

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match cli::parse_args(raw_args) {
        Ok(cmd) => cmd,
        Err(msg) if msg == "__HELP__" => {
            println!("{}", cli::help_text());
            return ExitCode::SUCCESS;
        }
        Err(err) => {
            let ui = Ui::new(false, false);
            ui.err(&err);
            return ExitCode::FAILURE;
        }
    };

    match parsed {
        Command::Help => {
            println!("{}", cli::help_text());
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!("ghpush {}", cli::VERSION);
            ExitCode::SUCCESS
        }
        Command::Status(args) => {
            let ui = Ui::new(args.global.no_color, args.global.yes);
            run_with_ui(&ui, || workflow::run_status(&args, &ui))
        }
        Command::Init(args) => {
            let ui = Ui::new(args.global.no_color, args.global.yes);
            run_with_ui(&ui, || workflow::run_init(&args, &ui))
        }
        Command::Create(args) => {
            let ui = Ui::new(args.global.no_color, args.global.yes);
            run_with_ui(&ui, || workflow::run_create(&args, &ui))
        }
        Command::Push(args) => {
            let ui = Ui::new(args.global.no_color, args.global.yes);
            run_with_ui(&ui, || workflow::run_push(&args, &ui))
        }
    }
}

fn run_with_ui<F>(ui: &Ui, f: F) -> ExitCode
where
    F: FnOnce() -> Result<(), String>,
{
    match f() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            ui.err(&err);
            ExitCode::FAILURE
        }
    }
}
