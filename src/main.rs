mod cli;
mod import;
mod store;
mod tui;

use clap::Parser;

fn main() -> anyhow::Result<()> {
    let cli = cli::Cli::parse();
    let path = match cli.file {
        Some(path) => path,
        None => store::Store::default_path()?,
    };
    let store = store::Store::new(path);
    match cli.command {
        Some(command) => cli::run(&store, command, cli.json),
        None if cli.json => anyhow::bail!("--json needs a command, e.g. `ampfive ls --json`"),
        None => tui::run(store),
    }
}
