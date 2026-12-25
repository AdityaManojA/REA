//! Print (File > Print, Ctrl+P): the selection (one sheet per selected layer) or else the
//! current page is written as a PDF (the same writer as PDF export) to the temporary folder
//! and handed to the system. No printing library: Windows uses the PDF app's "print" verb
//! (its print dialog), Linux and macOS send the file to the default printer with CUPS `lp`;
//! when that is not possible the PDF opens in the system viewer to be printed from there.

use std::path::{Path, PathBuf};
use std::process::Command;

use rf_model::{Document, NodeId};

/// Writes what to print as a PDF in the temporary folder: the `selection` (one page per
/// layer) or, when it is empty, everything on `page`. Returns the file and what the PDF
/// leaves out.
pub fn write_print_pdf(doc: &Document, page: NodeId, selection: &[NodeId]) -> Result<(PathBuf, Vec<String>), String> {
    let pdf = if selection.is_empty() { rf_io::export_pdf_page(doc, page) } else { rf_io::export_pdf(doc, selection) }.map_err(|e| e.to_string())?;
    let path = std::env::temp_dir().join(format!("rf-print-{}.pdf", std::process::id()));
    std::fs::write(&path, &pdf.bytes).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    Ok((path, pdf.warnings))
}

/// The command that prints `pdf` on this system. The path is one argument (on Windows an
/// environment variable read by PowerShell), never parsed by a shell.
pub fn print_command(pdf: &Path) -> Command {
    if cfg!(target_os = "windows") {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-Command", "Start-Process -FilePath $env:RF_PRINT_FILE -Verb Print"]);
        c.env("RF_PRINT_FILE", pdf);
        c
    } else {
        let mut c = Command::new("lp");
        c.arg("--").arg(pdf);
        c
    }
}

/// The command that opens `pdf` in the system's PDF viewer.
pub fn open_command(pdf: &Path) -> Command {
    let mut c = if cfg!(target_os = "windows") {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else if cfg!(target_os = "macos") {
        Command::new("open")
    } else {
        Command::new("xdg-open")
    };
    c.arg(pdf);
    c
}

/// Prints `pdf`, or opens it when printing is not possible. Returns what happened, for the
/// status line; `Err` when neither worked.
pub fn send(pdf: &Path) -> Result<&'static str, String> {
    let ok = |mut c: Command| c.output().is_ok_and(|o| o.status.success());
    if ok(print_command(pdf)) {
        return Ok(if cfg!(target_os = "windows") { "Print: sent to your PDF app's print dialog" } else { "Print: sent to the default printer" });
    }
    if ok(open_command(pdf)) {
        return Ok("Print: no printer answered, so the PDF opened in your viewer; print it from there");
    }
    Err(format!("Could not print or open {}. Open it in a PDF viewer to print it.", pdf.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_render::demo_document;

    #[test]
    fn the_page_or_the_selection_becomes_a_pdf() {
        let doc = demo_document();
        let page = doc.first_page();
        let (path, _) = write_print_pdf(&doc, page, &[]).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
        let board = doc.children(page)[0];
        let kids = doc.children(board).to_vec();
        let (path, _) = write_print_pdf(&doc, page, &kids[..1]).unwrap();
        let one = std::fs::read(&path).unwrap();
        assert!(one.starts_with(b"%PDF") && one != bytes);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_file_is_one_argument_never_shell_text() {
        let pdf = Path::new("/tmp/a b; rm -rf x.pdf");
        let c = print_command(pdf);
        let args: Vec<_> = c.get_args().collect();
        if cfg!(target_os = "windows") {
            assert!(c.get_envs().any(|(k, v)| k == "RF_PRINT_FILE" && v == Some(pdf.as_os_str())));
        } else {
            assert_eq!(c.get_program(), "lp");
            assert_eq!(args.last().copied(), Some(pdf.as_os_str()));
        }
        assert_eq!(open_command(pdf).get_args().last(), Some(pdf.as_os_str()));
    }
}
