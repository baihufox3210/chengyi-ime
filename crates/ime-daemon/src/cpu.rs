use std::path::{Path, PathBuf};

/// Where packages for baseline x86-64 keep a second build for newer processors.
fn variant_of(program: &Path) -> Option<PathBuf> {
    let prefix = program.parent()?.parent()?;
    Some(
        prefix
            .join("lib/chengyi-ime/x86-64-v3")
            .join(program.file_name()?),
    )
}

fn has_v3() -> bool {
    use std::arch::is_x86_feature_detected as has;
    // A VM can expose AVX2 while masking other v2/v3 features.
    has!("avx2")
        && has!("avx")
        && has!("cmpxchg16b")
        && has!("popcnt")
        && has!("sse3")
        && has!("ssse3")
        && has!("sse4.1")
        && has!("sse4.2")
        // LAHF/SAHF in long mode, CPUID.80000001H:ECX[0].
        && std::arch::x86_64::__cpuid(0x8000_0001).ecx & 1 != 0
        && has!("bmi1")
        && has!("bmi2")
        && has!("f16c")
        && has!("fma")
        && has!("lzcnt")
        && has!("movbe")
}

/// Continues as the faster build if the package has one and this processor can run it.
/// The process keeps its PID, so systemd still tracks it. Call it before starting threads.
pub fn use_best_build() {
    use std::os::unix::process::CommandExt;
    // The faster build is compiled with AVX2 and must not look for itself.
    if cfg!(target_feature = "avx2") || !has_v3() {
        return;
    }
    let program = std::env::current_exe().ok();
    let Some(variant) = program.as_deref().and_then(variant_of) else {
        return;
    };
    if variant.is_file() {
        let e = std::process::Command::new(&variant)
            .args(std::env::args_os().skip(1))
            .exec();
        // `exec` only returns on failure. The baseline build still works.
        eprintln!(
            "[chengyi-ime] 無法改用 {}，繼續使用相容版本：{e}",
            variant.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variant_sits_in_the_lib_directory_of_the_same_prefix() {
        assert_eq!(
            variant_of(Path::new("/usr/bin/chengyi-ime-daemon")).unwrap(),
            Path::new("/usr/lib/chengyi-ime/x86-64-v3/chengyi-ime-daemon")
        );
        assert_eq!(variant_of(Path::new("/")), None);
    }
}
