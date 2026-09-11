use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "fuzz", version, about = "Linux-first coverage-guided native fuzzing engine")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    Build {},
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Build {} => {
            anyhow::bail!("build is not implemented yet");
        }
    }
    Ok(())
}
