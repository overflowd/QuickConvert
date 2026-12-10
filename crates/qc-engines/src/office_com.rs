//! Tier 2 Microsoft Office detection and silent COM automation converter.

use qc_core::converter::{ConversionError, ConversionJob, Converter, EngineId};
use qc_core::format::Format;
use qc_core::output::{AtomicOutputFile, ConversionOutput};
use std::ffi::OsStr;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use winreg::enums::HKEY_CLASSES_ROOT;
use winreg::RegKey;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(50);

const WD_FORMAT_DOCUMENT: u32 = 0;
const WD_FORMAT_XML_DOCUMENT: u32 = 16;
const WD_FORMAT_PDF: u32 = 17;
const XL_TYPE_PDF: u32 = 0;
const PP_SAVE_AS_PDF: u32 = 32;

// All paths and format codes are read strictly from environment variables so user filenames
// containing quotes, spaces, Unicode, or PowerShell metacharacters can never be evaluated as code.
const WORD_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$app = $null
$doc = $null
$failed = $false
try {
    $app = New-Object -ComObject Word.Application
    $app.Visible = $false
    $app.DisplayAlerts = 0
    try { $app.AutomationSecurity = 3 } catch {}
    $doc = $app.Documents.Open($env:QC_SRC_PATH, $false, $true)
    $doc.SaveAs2([ref]$env:QC_DST_PATH, [ref][int]$env:QC_FORMAT_CODE)
} catch {
    $failed = $true
    [Console]::Error.WriteLine($_.Exception.Message)
} finally {
    if ($null -ne $doc) {
        try { $doc.Close($false) } catch {}
        try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($doc) } catch {}
    }
    if ($null -ne $app) {
        try { $app.Quit() } catch {}
        try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($app) } catch {}
    }
    [GC]::Collect()
    [GC]::WaitForPendingFinalizers()
}
if ($failed) { exit 1 }"#;

const EXCEL_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$app = $null
$wb = $null
$failed = $false
try {
    $app = New-Object -ComObject Excel.Application
    $app.Visible = $false
    $app.DisplayAlerts = 0
    try { $app.AutomationSecurity = 3 } catch {}
    $wb = $app.Workbooks.Open($env:QC_SRC_PATH, 0, $true)
    $wb.ExportAsFixedFormat([int]$env:QC_FORMAT_CODE, $env:QC_DST_PATH)
} catch {
    $failed = $true
    [Console]::Error.WriteLine($_.Exception.Message)
} finally {
    if ($null -ne $wb) {
        try { $wb.Close($false) } catch {}
        try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($wb) } catch {}
    }
    if ($null -ne $app) {
        try { $app.Quit() } catch {}
        try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($app) } catch {}
    }
    [GC]::Collect()
    [GC]::WaitForPendingFinalizers()
}
if ($failed) { exit 1 }"#;

const POWERPOINT_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$app = $null
$pres = $null
$hadOpen = $false
$prevAlerts = $null
$prevSecurity = $null
$failed = $false
try {
    $app = New-Object -ComObject PowerPoint.Application
    $hadOpen = ($app.Presentations.Count -gt 0)
    try { $prevAlerts = $app.DisplayAlerts } catch {}
    try { $app.DisplayAlerts = 1 } catch {}
    try { $prevSecurity = $app.AutomationSecurity } catch {}
    try { $app.AutomationSecurity = 3 } catch {}
    $pres = $app.Presentations.Open($env:QC_SRC_PATH, -1, 0, 0)
    $pres.SaveAs($env:QC_DST_PATH, [int]$env:QC_FORMAT_CODE)
} catch {
    $failed = $true
    [Console]::Error.WriteLine($_.Exception.Message)
} finally {
    if ($null -ne $pres) {
        try { $pres.Close() } catch {}
        try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($pres) } catch {}
    }
    if ($null -ne $app) {
        if ($hadOpen -and $null -ne $prevAlerts) {
            try { $app.DisplayAlerts = $prevAlerts } catch {}
        }
        if ($hadOpen -and $null -ne $prevSecurity) {
            try { $app.AutomationSecurity = $prevSecurity } catch {}
        }
        try {
            if (-not $hadOpen -and $app.Presentations.Count -eq 0) {
                $app.Quit()
            }
        } catch {}
        try { [void][System.Runtime.InteropServices.Marshal]::ReleaseComObject($app) } catch {}
    }
    [GC]::Collect()
    [GC]::WaitForPendingFinalizers()
}
if ($failed) { exit 1 }"#;

/// Microsoft Office desktop application backing a conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeApp {
    Word,
    Excel,
    PowerPoint,
}

impl OfficeApp {
    fn display_name(self) -> &'static str {
        match self {
            Self::Word => "Microsoft Word",
            Self::Excel => "Microsoft Excel",
            Self::PowerPoint => "Microsoft PowerPoint",
        }
    }
}

/// Availability of Microsoft Office desktop applications on the host.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InstalledOffice {
    pub word: bool,
    pub excel: bool,
    pub powerpoint: bool,
}

impl InstalledOffice {
    fn supports(self, app: OfficeApp) -> bool {
        match app {
            OfficeApp::Word => self.word,
            OfficeApp::Excel => self.excel,
            OfficeApp::PowerPoint => self.powerpoint,
        }
    }
}

/// Detects locally installed Microsoft Office desktop applications via Windows Registry.
pub struct OfficeDetector;

impl OfficeDetector {
    /// Checks `HKCR\Word.Application\CLSID`, `HKCR\Excel.Application\CLSID`, and
    /// `HKCR\PowerPoint.Application\CLSID`, returning `false` on any missing key or error.
    pub fn detect_installed() -> InstalledOffice {
        InstalledOffice {
            word: has_clsid_key(r"Word.Application\CLSID"),
            excel: has_clsid_key(r"Excel.Application\CLSID"),
            powerpoint: has_clsid_key(r"PowerPoint.Application\CLSID"),
        }
    }
}

fn has_clsid_key(subkey: &str) -> bool {
    let hkcr = RegKey::predef(HKEY_CLASSES_ROOT);
    hkcr.open_subkey(subkey).is_ok()
}

/// Process specification for invoking Office COM automation without shell interpolation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeCommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub script: &'static str,
    pub env_src: PathBuf,
    pub env_dst: PathBuf,
    pub env_format_code: u32,
    pub creation_flags: u32,
}

fn resolve_powershell_exe() -> PathBuf {
    resolve_powershell_exe_from(std::env::var_os("SystemRoot").as_deref())
}

fn resolve_powershell_exe_from(system_root: Option<&OsStr>) -> PathBuf {
    let root = system_root
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe")
}

pub(crate) fn build_office_command(
    app: OfficeApp,
    src: &Path,
    dst: &Path,
    target: Format,
) -> OfficeCommandSpec {
    let (script, env_format_code) = match app {
        OfficeApp::Word => {
            let code = match target {
                Format::Doc => WD_FORMAT_DOCUMENT,
                Format::Docx => WD_FORMAT_XML_DOCUMENT,
                _ => WD_FORMAT_PDF,
            };
            (WORD_SCRIPT, code)
        }
        OfficeApp::Excel => (EXCEL_SCRIPT, XL_TYPE_PDF),
        OfficeApp::PowerPoint => (POWERPOINT_SCRIPT, PP_SAVE_AS_PDF),
    };

    OfficeCommandSpec {
        program: resolve_powershell_exe(),
        args: vec![
            "-NoProfile".to_string(),
            "-NonInteractive".to_string(),
            "-ExecutionPolicy".to_string(),
            "Bypass".to_string(),
            "-Command".to_string(),
            script.to_string(),
        ],
        script,
        env_src: src.to_path_buf(),
        env_dst: dst.to_path_buf(),
        env_format_code,
        creation_flags: CREATE_NO_WINDOW,
    }
}

fn resolve_office_app(src: Format, dst: Format) -> Option<OfficeApp> {
    if src == dst {
        return None;
    }
    match (src, dst) {
        (Format::Doc | Format::Docx | Format::Rtf | Format::Odt, Format::Pdf)
        | (Format::Doc, Format::Docx)
        | (Format::Docx, Format::Doc) => Some(OfficeApp::Word),
        (Format::Xls | Format::Xlsx | Format::Ods, Format::Pdf) => Some(OfficeApp::Excel),
        (Format::Ppt | Format::Pptx | Format::Odp, Format::Pdf) => Some(OfficeApp::PowerPoint),
        _ => None,
    }
}

/// Tier 2 converter using locally installed Microsoft Office via hidden COM automation.
#[derive(Debug, Clone, Copy)]
pub struct Tier2OfficeConverter {
    installed: InstalledOffice,
}

impl Tier2OfficeConverter {
    /// Creates a converter using an explicit `InstalledOffice` capability snapshot.
    pub fn new(installed: InstalledOffice) -> Self {
        Self { installed }
    }

    /// Detects installed Office applications from the Windows Registry.
    pub fn detect() -> Self {
        Self::new(OfficeDetector::detect_installed())
    }
}

impl Converter for Tier2OfficeConverter {
    fn requirement(&self, src: Format, dst: Format) -> Option<EngineId> {
        let app = resolve_office_app(src, dst)?;
        self.installed.supports(app).then_some(EngineId::MsOffice)
    }

    fn convert(
        &self,
        job: &ConversionJob,
        cancel: &AtomicBool,
        on_progress: &dyn Fn(f32),
    ) -> Result<ConversionOutput, ConversionError> {
        check_cancelled(cancel)?;

        let src = Format::from_path(&job.source).ok_or_else(|| {
            ConversionError::InvalidInput(format!(
                "unrecognized Office format for {}",
                job.source.display()
            ))
        })?;
        let app =
            resolve_office_app(src, job.target).ok_or(ConversionError::UnsupportedConversion {
                src,
                dst: job.target,
            })?;
        if !self.installed.supports(app) {
            return Err(ConversionError::EngineUnavailable {
                engine: EngineId::MsOffice,
                reason: format!("{} is not installed", app.display_name()),
            });
        }

        let abs_src = std::path::absolute(&job.source)?;
        let meta = std::fs::metadata(&abs_src)?;
        if !meta.is_file() {
            return Err(ConversionError::InvalidInput(format!(
                "source path is not a file: {}",
                job.source.display()
            )));
        }

        on_progress(f32::NAN);
        let staged = AtomicOutputFile::new_near(&abs_src, job.target.extension())?;
        let spec = build_office_command(app, &abs_src, staged.temp_path(), job.target);

        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .env("QC_SRC_PATH", &spec.env_src)
            .env("QC_DST_PATH", &spec.env_dst)
            .env("QC_FORMAT_CODE", spec.env_format_code.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .creation_flags(spec.creation_flags);

        let mut child = cmd
            .spawn()
            .map_err(|e| ConversionError::ExternalToolFailed {
                engine: EngineId::MsOffice,
                detail: format!("failed to launch {}: {e}", spec.program.display()),
            })?;

        let mut poll_ticks: u32 = 0;
        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ConversionError::Cancelled);
            }
            match child.try_wait()? {
                Some(status) => break status,
                None => {
                    poll_ticks = poll_ticks.saturating_add(1);
                    if poll_ticks.is_multiple_of(5) {
                        on_progress(f32::NAN);
                    }
                    std::thread::sleep(CANCEL_POLL_INTERVAL);
                }
            }
        };

        let mut stderr_msg = String::new();
        if let Some(mut stderr_pipe) = child.stderr.take() {
            let _ = stderr_pipe.read_to_string(&mut stderr_msg);
        }

        if !status.success() {
            let detail = stderr_msg.trim();
            let detail = if detail.is_empty() {
                format!(
                    "{} COM conversion exited with status {status}",
                    app.display_name()
                )
            } else {
                detail.to_string()
            };
            return Err(ConversionError::ExternalToolFailed {
                engine: EngineId::MsOffice,
                detail,
            });
        }

        check_cancelled(cancel)?;

        let out_meta = std::fs::metadata(staged.temp_path()).map_err(|_| {
            ConversionError::ExternalToolFailed {
                engine: EngineId::MsOffice,
                detail: format!(
                    "{} exited cleanly but produced no output file",
                    app.display_name()
                ),
            }
        })?;
        if out_meta.len() == 0 {
            return Err(ConversionError::ExternalToolFailed {
                engine: EngineId::MsOffice,
                detail: format!("{} produced an empty output file", app.display_name()),
            });
        }

        let final_path = staged.commit()?;
        on_progress(1.0);
        Ok(ConversionOutput::SingleFile(final_path))
    }
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), ConversionError> {
    if cancel.load(Ordering::Relaxed) {
        Err(ConversionError::Cancelled)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qc_core::config::QualityPresets;

    #[test]
    fn office_routing_maps_extensions_to_apps() {
        let all_installed = Tier2OfficeConverter::new(InstalledOffice {
            word: true,
            excel: true,
            powerpoint: true,
        });
        assert_eq!(
            all_installed.requirement(Format::Doc, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Docx, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Rtf, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Odt, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Doc, Format::Docx),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Docx, Format::Doc),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Xls, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Xlsx, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Ods, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Ppt, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Pptx, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(
            all_installed.requirement(Format::Odp, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(all_installed.requirement(Format::Jpg, Format::Pdf), None);
        assert_eq!(all_installed.requirement(Format::Pdf, Format::Docx), None);
        assert_eq!(all_installed.requirement(Format::Docx, Format::Docx), None);

        let none_installed = Tier2OfficeConverter::new(InstalledOffice::default());
        assert_eq!(none_installed.requirement(Format::Doc, Format::Pdf), None);
        assert_eq!(none_installed.requirement(Format::Doc, Format::Docx), None);
        assert_eq!(none_installed.requirement(Format::Xlsx, Format::Pdf), None);
        assert_eq!(none_installed.requirement(Format::Pptx, Format::Pdf), None);

        let word_only = Tier2OfficeConverter::new(InstalledOffice {
            word: true,
            excel: false,
            powerpoint: false,
        });
        assert_eq!(
            word_only.requirement(Format::Docx, Format::Pdf),
            Some(EngineId::MsOffice)
        );
        assert_eq!(word_only.requirement(Format::Xlsx, Format::Pdf), None);
        assert_eq!(word_only.requirement(Format::Pptx, Format::Pdf), None);
    }

    #[test]
    fn office_command_passes_unicode_and_metacharacters_via_env_never_script() {
        let evil_src =
            Path::new(r"C:\Users\Şükrü\My Docs & (2026)\report'; Start-Process calc; #.docx");
        let evil_dst = Path::new(r"C:\Users\Şükrü\My Docs & (2026)\.qc-tmp-1-0.pdf");

        let spec = build_office_command(OfficeApp::Word, evil_src, evil_dst, Format::Pdf);
        assert_eq!(spec.program, resolve_powershell_exe());
        assert!(spec.program.is_absolute());
        assert!(spec.program.ends_with(
            Path::new("System32")
                .join("WindowsPowerShell")
                .join("v1.0")
                .join("powershell.exe")
        ));
        assert!(!spec.script.contains("Start-Process"));
        assert!(!spec.script.contains("Şükrü"));
        assert!(!spec.script.contains("calc"));
        assert!(spec.args.iter().all(|a| !a.contains("Start-Process")));
        assert!(spec.args.iter().all(|a| !a.contains("Şükrü")));
        assert!(spec.script.contains("$env:QC_SRC_PATH"));
        assert!(spec.script.contains("$env:QC_DST_PATH"));
        assert!(spec.script.contains("$env:QC_FORMAT_CODE"));
        assert!(spec.script.contains("ReleaseComObject"));
        assert_eq!(spec.env_src, evil_src);
        assert_eq!(spec.env_dst, evil_dst);
        assert_eq!(spec.env_format_code, 17);
        assert_ne!(spec.creation_flags & CREATE_NO_WINDOW, 0);

        let doc_to_docx = build_office_command(OfficeApp::Word, evil_src, evil_dst, Format::Docx);
        assert_eq!(doc_to_docx.env_format_code, 16);

        let docx_to_doc = build_office_command(OfficeApp::Word, evil_src, evil_dst, Format::Doc);
        assert_eq!(docx_to_doc.env_format_code, 0);

        let excel_spec = build_office_command(OfficeApp::Excel, evil_src, evil_dst, Format::Pdf);
        assert_eq!(excel_spec.env_format_code, 0);
        assert!(!excel_spec.script.contains("Şükrü"));
        assert!(excel_spec.script.contains("ReleaseComObject"));
        assert_ne!(excel_spec.creation_flags & CREATE_NO_WINDOW, 0);

        let ppt_spec = build_office_command(OfficeApp::PowerPoint, evil_src, evil_dst, Format::Pdf);
        assert_eq!(ppt_spec.env_format_code, 32);
        assert!(!ppt_spec.script.contains("Şükrü"));
        assert!(ppt_spec.script.contains("ReleaseComObject"));
        assert_ne!(ppt_spec.creation_flags & CREATE_NO_WINDOW, 0);
    }

    #[test]
    fn office_detector_does_not_panic_on_host() {
        let _detected = OfficeDetector::detect_installed();
    }

    #[test]
    fn office_converter_rejects_cancelled_unavailable_and_unsupported_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let missing_docx = dir.path().join("missing.docx");

        let cancelled_job = ConversionJob {
            source: missing_docx.clone(),
            target: Format::Pdf,
            quality: QualityPresets::default(),
            recycle_original: false,
        };
        let cancel = AtomicBool::new(true);
        let conv = Tier2OfficeConverter::new(InstalledOffice {
            word: true,
            excel: true,
            powerpoint: true,
        });
        assert!(matches!(
            conv.convert(&cancelled_job, &cancel, &|_| {}),
            Err(ConversionError::Cancelled)
        ));

        let active = AtomicBool::new(false);
        let none_conv = Tier2OfficeConverter::new(InstalledOffice::default());
        assert!(matches!(
            none_conv.convert(&cancelled_job, &active, &|_| {}),
            Err(ConversionError::EngineUnavailable {
                engine: EngineId::MsOffice,
                ..
            })
        ));

        let unsupported_job = ConversionJob {
            source: dir.path().join("photo.jpg"),
            target: Format::Pdf,
            quality: QualityPresets::default(),
            recycle_original: false,
        };
        assert!(matches!(
            conv.convert(&unsupported_job, &active, &|_| {}),
            Err(ConversionError::UnsupportedConversion {
                src: Format::Jpg,
                dst: Format::Pdf,
            })
        ));

        assert!(matches!(
            conv.convert(&cancelled_job, &active, &|_| {}),
            Err(ConversionError::Io(_))
        ));
    }

    #[test]
    fn powerpoint_script_guards_quit_against_existing_open_presentations() {
        let spec = build_office_command(
            OfficeApp::PowerPoint,
            Path::new("deck.pptx"),
            Path::new("deck.pdf"),
            Format::Pdf,
        );
        assert!(spec
            .script
            .contains("$hadOpen = ($app.Presentations.Count -gt 0)"));
        assert!(spec.script.contains("$prevAlerts = $app.DisplayAlerts"));
        assert!(spec.script.contains("if ($hadOpen"));
        assert!(spec.script.contains("$app.DisplayAlerts = $prevAlerts"));
        assert!(spec
            .script
            .contains("-not $hadOpen -and $app.Presentations.Count -eq 0"));
        assert!(spec.script.contains("$prevSecurity = $app.AutomationSecurity"));
        assert!(spec.script.contains("$app.AutomationSecurity = $prevSecurity"));
    }

    #[test]
    fn powershell_path_resolves_system_root_and_scripts_disable_macros_and_parse_cleanly() {
        assert_eq!(
            resolve_powershell_exe_from(Some(OsStr::new(r"D:\WinOS"))),
            PathBuf::from(r"D:\WinOS\System32\WindowsPowerShell\v1.0\powershell.exe")
        );
        assert_eq!(
            resolve_powershell_exe_from(Some(OsStr::new(""))),
            PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        );
        assert_eq!(
            resolve_powershell_exe_from(None),
            PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")
        );

        let ps_exe = resolve_powershell_exe();
        assert!(
            ps_exe.is_file(),
            "resolved powershell.exe must exist on Windows: {}",
            ps_exe.display()
        );

        for (label, script, open_needle) in [
            ("WORD_SCRIPT", WORD_SCRIPT, "$app.Documents.Open("),
            ("EXCEL_SCRIPT", EXCEL_SCRIPT, "$app.Workbooks.Open("),
            (
                "POWERPOINT_SCRIPT",
                POWERPOINT_SCRIPT,
                "$app.Presentations.Open(",
            ),
        ] {
            let macro_pos = script
                .find("try { $app.AutomationSecurity = 3 } catch {}")
                .unwrap_or_else(|| panic!("{label} missing AutomationSecurity = 3 hardening"));
            let open_pos = script
                .find(open_needle)
                .unwrap_or_else(|| panic!("{label} missing {open_needle}"));
            assert!(
                macro_pos < open_pos,
                "{label} must disable AutomationSecurity before opening document"
            );

            let out = Command::new(&ps_exe)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    "$errs = $null; $tokens = $null; [void][System.Management.Automation.Language.Parser]::ParseInput($env:QC_TEST_SCRIPT, [ref]$tokens, [ref]$errs); if ($errs.Count -gt 0) { $errs | ForEach-Object { [Console]::Error.WriteLine($_.Message) }; exit 1 }",
                ])
                .env("QC_TEST_SCRIPT", script)
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .expect("run PowerShell AST parser");
            assert!(
                out.status.success(),
                "{label} failed PowerShell AST parsing: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}
