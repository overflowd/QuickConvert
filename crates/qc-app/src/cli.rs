use qc_core::format::Format;
use std::path::PathBuf;

/// Parsed top-level command from `quickconvert.exe` command-line arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Convert { target: Format, path: PathBuf },
    Settings,
    Register,
    Unregister,
    Tray,
}

/// Parses command-line arguments into a [`CliCommand`].
pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliCommand, String> {
    let mut iter = args.into_iter();
    let _exe = iter.next();

    let Some(subcommand) = iter.next() else {
        return Ok(CliCommand::Settings);
    };

    match subcommand.to_ascii_lowercase().as_str() {
        "settings" => {
            ensure_no_extra_args("settings", iter)?;
            Ok(CliCommand::Settings)
        }
        "register" => {
            ensure_no_extra_args("register", iter)?;
            Ok(CliCommand::Register)
        }
        "unregister" => {
            ensure_no_extra_args("unregister", iter)?;
            Ok(CliCommand::Unregister)
        }
        "tray" => {
            ensure_no_extra_args("tray", iter)?;
            Ok(CliCommand::Tray)
        }
        "convert" => parse_convert_args(iter),
        other => Err(format!("unknown subcommand: '{other}'")),
    }
}

fn ensure_no_extra_args<I: Iterator<Item = String>>(
    cmd: &str,
    mut iter: I,
) -> Result<(), String> {
    if let Some(extra) = iter.next() {
        return Err(format!("unexpected argument '{extra}' for '{cmd}'"));
    }
    Ok(())
}

fn parse_convert_args<I: Iterator<Item = String>>(mut iter: I) -> Result<CliCommand, String> {
    let mut target_ext: Option<String> = None;
    let mut file_path: Option<PathBuf> = None;
    let mut positional_only = false;

    while let Some(arg) = iter.next() {
        if !positional_only && arg == "--" {
            positional_only = true;
            continue;
        }
        if !positional_only && arg == "--to" {
            if target_ext.is_some() {
                return Err("duplicate '--to' option".to_string());
            }
            let ext = iter
                .next()
                .ok_or_else(|| "missing target format after '--to'".to_string())?;
            target_ext = Some(ext);
            continue;
        }
        if !positional_only {
            if let Some(ext) = arg.strip_prefix("--to=") {
                if target_ext.is_some() {
                    return Err("duplicate '--to' option".to_string());
                }
                target_ext = Some(ext.to_string());
                continue;
            }
            if arg.starts_with('-') {
                return Err(format!("unknown option '{arg}'"));
            }
        }

        if arg.is_empty() {
            return Err("file path must not be empty".to_string());
        }
        if file_path.is_some() {
            return Err(format!("unexpected extra path argument '{arg}'"));
        }
        file_path = Some(PathBuf::from(arg));
    }

    let raw_ext = target_ext.ok_or_else(|| "missing required '--to <format>'".to_string())?;
    let target = Format::from_extension(&raw_ext)
        .ok_or_else(|| format!("unsupported target format: '{raw_ext}'"))?;
    if target.is_input_only() {
        return Err(format!(
            "format '{}' is supported as input only",
            target.extension()
        ));
    }
    let path = file_path.ok_or_else(|| "missing input file path".to_string())?;

    Ok(CliCommand::Convert { target, path })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn cli_parses_convert_settings_register_unregister() {
        assert_eq!(parse_args(Vec::<String>::new()).unwrap(), CliCommand::Settings);
        assert_eq!(
            parse_args(to_args(&["quickconvert.exe"])).unwrap(),
            CliCommand::Settings
        );
        assert_eq!(
            parse_args(to_args(&["quickconvert.exe", "settings"])).unwrap(),
            CliCommand::Settings
        );
        assert_eq!(
            parse_args(to_args(&["quickconvert.exe", "register"])).unwrap(),
            CliCommand::Register
        );
        assert_eq!(
            parse_args(to_args(&["quickconvert.exe", "unregister"])).unwrap(),
            CliCommand::Unregister
        );
        assert_eq!(
            parse_args(to_args(&["quickconvert.exe", "tray"])).unwrap(),
            CliCommand::Tray
        );
        assert!(parse_args(to_args(&["quickconvert.exe", "tray", "extra"])).is_err());

        let unicode_path = r"C:\Users\Alice\My Photos\Türkçe dosya (1).jpg";
        assert_eq!(
            parse_args(to_args(&[
                "quickconvert.exe",
                "convert",
                "--to",
                "png",
                unicode_path,
            ]))
            .unwrap(),
            CliCommand::Convert {
                target: Format::Png,
                path: PathBuf::from(unicode_path),
            }
        );

        assert_eq!(
            parse_args(to_args(&[
                "quickconvert.exe",
                "convert",
                "--to=tar.gz",
                "archive.zip",
            ]))
            .unwrap(),
            CliCommand::Convert {
                target: Format::TarGz,
                path: PathBuf::from("archive.zip"),
            }
        );

        assert!(parse_args(to_args(&[
            "quickconvert.exe",
            "convert",
            "--to",
            "not_a_format",
            "file.txt",
        ]))
        .is_err());

        assert_eq!(
            parse_args(to_args(&[
                "quickconvert.exe",
                "convert",
                "--to",
                "doc",
                "report.docx",
            ]))
            .unwrap(),
            CliCommand::Convert {
                target: Format::Doc,
                path: PathBuf::from("report.docx"),
            }
        );

        assert!(parse_args(to_args(&[
            "quickconvert.exe",
            "convert",
            "--to",
            "heic",
            "photo.jpg",
        ]))
        .is_err());

        assert!(parse_args(to_args(&["quickconvert.exe", "convert", "file.jpg"])).is_err());
        assert!(parse_args(to_args(&["quickconvert.exe", "convert", "--to", "png"])).is_err());
        assert!(parse_args(to_args(&["quickconvert.exe", "unknown"])).is_err());
        assert!(parse_args(to_args(&["quickconvert.exe", "settings", "extra"])).is_err());
    }
}
