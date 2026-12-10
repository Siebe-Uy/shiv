//! Command-line flag and subcommand parsing for `shiv`.

use crate::link_target::is_manager_uri;

/// Headless CLI subcommands executed before opening the GUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    /// Sync mounts (optionally switching profile first), repair if needed, and launch Deadlock.
    Launch {
        profile: Option<String>,
        vanilla: bool,
        no_fix: bool,
    },
    /// Print game path, active profile, mount health, and conflict counts.
    Status,
    /// Scan (and optionally apply) mod repairs for the current Deadlock build.
    Repair { apply: bool },
    /// Check installed mods with source sidecars for updates and download newer revisions.
    Update,
    /// List available profiles.
    ProfilesList,
    /// Switch to a profile by id or exact name.
    ProfilesSwitch { target: String },
    /// Run Discord Rich Presence headlessly until Deadlock closes.
    Rpc,
    /// Launch Steam's `%command%` with `-condebug` and run Discord Rich Presence headlessly.
    LaunchWithCommand(Vec<String>),
}

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Cli {
    /// Open the window, optionally forwarding a 1-click URI.
    Run { uri: Option<String> },
    /// Run a headless subcommand and exit.
    Command(CliCommand),
    /// Print this to stdout and exit 0.
    Print(String),
    /// Print this to stderr and exit 2.
    Fail(String),
}

const USAGE: &str = "\
Shiv — minimal mod manager for Deadlock

USAGE:
    shiv [OPTIONS]
    shiv <URI>
    shiv <SUBCOMMAND>

OPTIONS:
    -h, --help       Print help
    -V, --version    Print version

SUBCOMMANDS:
    launch [--profile <name|id>] [--vanilla] [--no-fix]
        Sync shard mounts, auto-repair if enabled, launch Deadlock, and exit
    status
        Print game root, active profile, health, and installed mod counts
    repair [--apply]
        Scan installed mods for Valve-patch breakages (apply fixes with --apply)
    update
        Update installed catalog mods to their latest published revisions
    profiles list
        List local mod profiles
    profiles switch <name|id>
        Activate another local mod profile
    rpc | --rpc
        Run Discord Rich Presence headlessly until Deadlock closes
    --launch-with-command -- <cmd...>
        Launch Steam's %command% with -condebug and run headless Discord RPC";

/// Parse `args` (argv\[1..\]) into [`Cli`].
#[must_use]
pub fn parse<I, S>(args: I, version: &str) -> Cli
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let items: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();
    if items.is_empty() || (items.len() == 1 && items[0].starts_with("-psn_")) {
        return Cli::Run { uri: None };
    }

    let first = items[0].as_str();
    match first {
        "-h" | "--help" => {
            if items.len() == 1 {
                Cli::Print(USAGE.to_owned())
            } else {
                Cli::Fail(format!("unexpected argument: {}", items[1]))
            }
        }
        "-V" | "--version" => {
            if items.len() == 1 {
                Cli::Print(format!("shiv {version}"))
            } else {
                Cli::Fail(format!("unexpected argument: {}", items[1]))
            }
        }
        "launch" => parse_launch(&items[1..]),
        "status" => {
            if items.len() == 1 {
                Cli::Command(CliCommand::Status)
            } else {
                Cli::Fail(format!("unexpected argument to `status`: {}", items[1]))
            }
        }
        "repair" => parse_repair(&items[1..]),
        "update" => {
            if items.len() == 1 {
                Cli::Command(CliCommand::Update)
            } else {
                Cli::Fail(format!("unexpected argument to `update`: {}", items[1]))
            }
        }
        "profiles" => parse_profiles(&items[1..]),
        "rpc" | "--rpc" => {
            if items.len() == 1 {
                Cli::Command(CliCommand::Rpc)
            } else {
                Cli::Fail(format!("unexpected argument to `rpc`: {}", items[1]))
            }
        }
        "--launch-with-command" => parse_launch_with_command(&items[1..]),
        other if items.len() == 1 && is_manager_uri(other) => Cli::Run {
            uri: Some(other.to_owned()),
        },
        other => Cli::Fail(format!("unknown argument: {other}\n\n{USAGE}")),
    }
}

fn parse_launch(args: &[String]) -> Cli {
    let mut profile = None;
    let mut vanilla = false;
    let mut no_fix = false;
    let mut idx = 0;
    while idx < args.len() {
        match args[idx].as_str() {
            "--vanilla" => vanilla = true,
            "--no-fix" => no_fix = true,
            "--profile" => {
                idx += 1;
                let Some(val) = args.get(idx) else {
                    return Cli::Fail("--profile requires a value".to_owned());
                };
                profile = Some(val.clone());
            }
            arg if arg.starts_with("--profile=") => {
                let val = &arg["--profile=".len()..];
                if val.is_empty() {
                    return Cli::Fail("--profile requires a non-empty value".to_owned());
                }
                profile = Some(val.to_owned());
            }
            "-h" | "--help" => return Cli::Print(USAGE.to_owned()),
            other => return Cli::Fail(format!("unknown option for `launch`: {other}")),
        }
        idx += 1;
    }
    Cli::Command(CliCommand::Launch {
        profile,
        vanilla,
        no_fix,
    })
}

fn parse_repair(args: &[String]) -> Cli {
    let mut apply = false;
    for arg in args {
        match arg.as_str() {
            "--apply" => apply = true,
            "-h" | "--help" => return Cli::Print(USAGE.to_owned()),
            other => return Cli::Fail(format!("unknown option for `repair`: {other}")),
        }
    }
    Cli::Command(CliCommand::Repair { apply })
}

fn parse_profiles(args: &[String]) -> Cli {
    match args {
        [sub] if sub == "list" => Cli::Command(CliCommand::ProfilesList),
        [sub, target] if sub == "switch" && !target.trim().is_empty() => {
            Cli::Command(CliCommand::ProfilesSwitch {
                target: target.clone(),
            })
        }
        [flag] if flag == "-h" || flag == "--help" => Cli::Print(USAGE.to_owned()),
        _ => Cli::Fail(format!("invalid arguments for `profiles`\n\n{USAGE}")),
    }
}

fn parse_launch_with_command(args: &[String]) -> Cli {
    let Some(sep) = args.iter().position(|a| a == "--") else {
        return Cli::Fail(format!(
            "--launch-with-command requires `-- <command>`\n\n{USAGE}"
        ));
    };
    let cmd = args[sep + 1..].to_vec();
    if cmd.is_empty() {
        return Cli::Fail(format!(
            "--launch-with-command requires a command after `--`\n\n{USAGE}"
        ));
    }
    Cli::Command(CliCommand::LaunchWithCommand(cmd))
}

#[cfg(test)]
mod tests {
    use super::{Cli, CliCommand, parse};

    #[test]
    fn no_args_runs_gui() {
        assert_eq!(parse::<[&str; 0], _>([], "0.1.0"), Cli::Run { uri: None });
        assert_eq!(parse(["-psn_0_12345"], "0.1.0"), Cli::Run { uri: None });
    }

    #[test]
    fn uri_arg_runs_gui_with_uri() {
        assert_eq!(
            parse(["gb1click://Mod,42,1"], "0.1.0"),
            Cli::Run {
                uri: Some("gb1click://Mod,42,1".to_owned())
            }
        );
    }

    #[test]
    fn help_and_version_print() {
        assert!(matches!(parse(["--help"], "0.1.0"), Cli::Print(s) if s.contains("USAGE")));
        assert!(matches!(parse(["-h"], "0.1.0"), Cli::Print(s) if s.contains("USAGE")));
        assert_eq!(
            parse(["--version"], "0.1.0"),
            Cli::Print("shiv 0.1.0".to_owned())
        );
        assert_eq!(parse(["-V"], "0.1.0"), Cli::Print("shiv 0.1.0".to_owned()));
    }

    #[test]
    fn subcommands_parse() {
        assert_eq!(
            parse(["launch", "--profile", "comp", "--no-fix"], "0.1.0"),
            Cli::Command(CliCommand::Launch {
                profile: Some("comp".to_owned()),
                vanilla: false,
                no_fix: true,
            })
        );
        assert_eq!(
            parse(["launch", "--vanilla"], "0.1.0"),
            Cli::Command(CliCommand::Launch {
                profile: None,
                vanilla: true,
                no_fix: false,
            })
        );
        assert_eq!(parse(["status"], "0.1.0"), Cli::Command(CliCommand::Status));
        assert_eq!(
            parse(["repair", "--apply"], "0.1.0"),
            Cli::Command(CliCommand::Repair { apply: true })
        );
        assert_eq!(parse(["update"], "0.1.0"), Cli::Command(CliCommand::Update));
        assert_eq!(
            parse(["profiles", "list"], "0.1.0"),
            Cli::Command(CliCommand::ProfilesList)
        );
        assert_eq!(
            parse(["profiles", "switch", "sweat"], "0.1.0"),
            Cli::Command(CliCommand::ProfilesSwitch {
                target: "sweat".to_owned()
            })
        );
        assert_eq!(parse(["rpc"], "0.1.0"), Cli::Command(CliCommand::Rpc));
        assert_eq!(parse(["--rpc"], "0.1.0"), Cli::Command(CliCommand::Rpc));
        assert_eq!(
            parse(
                ["--launch-with-command", "--", "deadlock", "-novid"],
                "0.1.0"
            ),
            Cli::Command(CliCommand::LaunchWithCommand(vec![
                "deadlock".to_owned(),
                "-novid".to_owned(),
            ]))
        );
    }

    #[test]
    fn unknown_flag_fails() {
        assert!(matches!(parse(["--bogus"], "0.1.0"), Cli::Fail(_)));
        assert!(matches!(parse(["--help", "extra"], "0.1.0"), Cli::Fail(_)));
        assert!(matches!(
            parse(["launch", "--profile"], "0.1.0"),
            Cli::Fail(_)
        ));
        assert!(matches!(
            parse(["--launch-with-command"], "0.1.0"),
            Cli::Fail(_)
        ));
        assert!(matches!(
            parse(["--launch-with-command", "--"], "0.1.0"),
            Cli::Fail(_)
        ));
    }
}
