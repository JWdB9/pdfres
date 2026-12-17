# PDFres

PDF size reducer for Windows, written in Rust. One standalone `.exe`, no Ghostscript, nothing to install.

- Reduce to a maximum file size: **3 MB, 4 MB, 5 MB** or your own value
- Or a fixed compression: High quality / Medium / Smallest file
- Drag and drop PDF files or folders; the result is saved as `name (reduced).pdf`, the original is never changed

Pictures in the PDF are scaled down and re-saved as JPEG; text, tables and drawings stay sharp.
For a size target it uses the best picture quality that still fits under the limit.

## Download

See [Releases](../../releases): unzip and start `pdfres.exe`.

## Build

Requires Rust (MSVC toolchain).

```powershell
.\build.ps1     # raises the patch version, builds dist\pdfres.exe
.\release.ps1   # packs release\PDFres-v<version>.zip
```
