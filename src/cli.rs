use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "xroutrz", version)]
#[command(about = "XML-first static site generator", long_about = None)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Import an existing static website as an Xroutrz theme
    Import {
        /// Directory containing the existing website
        source: PathBuf,
        /// Destination theme directory
        #[arg(long)]
        theme: PathBuf,
    },
    /// Initialize a new Xroutrz project
    Init {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Theme name to use for the new project
        #[arg(long, short = 't', default_value = "default")]
        theme: String,
    },
    /// Build the site
    Build {
        #[arg(short, long, default_value = ".")]
        project: PathBuf,
    },
    /// Validate content without building
    Validate {
        #[arg(short, long, default_value = ".")]
        project: PathBuf,
    },
    /// Start development server
    Serve {
        #[arg(short, long, default_value = ".")]
        project: PathBuf,
        #[arg(short, long, default_value = "8080")]
        port: u16,
    },
    /// Clean build artifacts
    Clean {
        #[arg(short, long, default_value = ".")]
        project: PathBuf,
    },
    /// Verify published files against dist/integrity.json
    Verify {
        #[arg(short, long, default_value = ".")]
        project: PathBuf,
    },
}
