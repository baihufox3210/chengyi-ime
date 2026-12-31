use super::*;

// Existing readers can keep the old inode mapped until they reload.
fn publish_table(output: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::fs::{self, File};
    let dir = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let permissions = match fs::metadata(output) {
        Ok(meta) => Some(meta.permissions()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    for i in 0..128 {
        let tmp = dir.join(format!(".ime-table-{}-{i}.tmp", std::process::id()));
        let mut file = match File::create_new(&tmp) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let result = (|| {
            if let Some(mode) = permissions {
                file.set_permissions(mode)?;
            }
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, output)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result?;
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "無法建立詞庫暫存檔",
    ))
}

pub(super) fn compile_bigram(input: &Path, output: &Path) -> CliResult<ExitCode> {
    let file =
        MappedFile::open(input).map_err(|e| format!("讀取 {} 失敗：{e}", input.display()))?;
    let text = std::str::from_utf8(file.as_ref())
        .map_err(|_| format!("{} 不是 UTF-8 文字", input.display()))?;
    let bytes: Arc<Vec<u8>> = Arc::new(PairTable::compile(text)?);
    let table = PairTable::from_bytes(bytes.clone())?;
    publish_table(output, bytes.as_slice())
        .map_err(|e| format!("寫入 {} 失敗：{e}", output.display()))?;
    println!(
        "寫出 {}：{} 組詞對，{:.1} MB",
        output.display(),
        table.len(),
        bytes.len() as f64 / 1e6
    );
    Ok(ExitCode::SUCCESS)
}

pub(super) fn compile_lexicon(input: &Path, output: &Path) -> CliResult<ExitCode> {
    let file =
        MappedFile::open(input).map_err(|e| format!("讀取 {} 失敗：{e}", input.display()))?;
    let text = std::str::from_utf8(file.as_ref())
        .map_err(|_| format!("{} 不是 UTF-8 文字", input.display()))?;
    let lexicon = MemLexicon::from_tsv(text).map_err(|e| e.to_string())?;
    let bytes = lexicon.to_bytes();
    MemLexicon::from_bytes(&bytes).map_err(|e| format!("自我驗證失敗：{e}"))?;
    publish_table(output, &bytes).map_err(|e| format!("寫入 {} 失敗：{e}", output.display()))?;
    println!(
        "寫出 {}：{} 筆詞，{:.1} MB",
        output.display(),
        lexicon.len(),
        bytes.len() as f64 / 1e6
    );
    Ok(ExitCode::SUCCESS)
}
