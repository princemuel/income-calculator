//! Build/run helper: `cargo xtask <build|run|debug> [--release] [--sbi
//! <path>]`. Runs on the host; everything else in the workspace targets
//! `riscv64gc-unknown-none-elf`.
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};

const TARGET: &str = "riscv64gc-unknown-none-elf";
const KERNEL_PACKAGE: &str = "raven-kernel";
const INIT_PACKAGE: &str = "raven-init";

const USAGE: &str = "\
usage: cargo xtask <command> [options]

commands:
  build    build init (user space) and the kernel
  run      build, then boot the kernel in QEMU
  debug    like run, but halt at startup and wait for GDB on tcp::1234

options:
  --release        optimized build
  --sbi <path>     use this SBI firmware (e.g. firmware/rustsbi-qemu.bin);
                   default is QEMU's bundled OpenSBI";

#[derive(Debug, Default)]
struct Options {
    release: bool,
    sbi: Option<PathBuf>,
}

fn main() -> ExitCode {
    if let Err(message) = try_main() {
        eprintln!("xtask: {message}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn try_main() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "help".to_string());

    let mut options = Options::default();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--release" => options.release = true,
            "--sbi" => {
                let path = args.next().ok_or("--sbi needs a path")?;
                options.sbi = Some(PathBuf::from(path));
            }
            other => return Err(format!("unknown option `{other}`\n\n{USAGE}")),
        }
    }

    let root = workspace_root();
    match command.as_str() {
        "build" => build(&root, &options).map(|_| ()),
        "run" => {
            let kernel = build(&root, &options)?;
            qemu(&root, &kernel, &options, DebugMode::Normal)
        }
        "debug" => {
            let kernel = build(&root, &options)?;
            qemu(&root, &kernel, &options, DebugMode::WaitsForGdb)
        }
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    }
}

/// Builds init, then the kernel with init embedded. Returns the path of the
/// kernel ELF.
fn build(root: &Path, options: &Options) -> Result<PathBuf, String> {
    let out_dir = artifact_dir(root, options.release);

    cargo_build(root, INIT_PACKAGE, options.release, None)?;

    // Embed a debug-stripped copy of init; the full ELF stays in target for
    // GDB.
    let init_elf = out_dir.join(INIT_PACKAGE);
    let embedded = out_dir.join("init.embedded.elf");
    stripped_copy(&init_elf, &embedded)?;

    cargo_build(root, KERNEL_PACKAGE, options.release, Some(&embedded))?;

    Ok(out_dir.join(KERNEL_PACKAGE))
}

/// Copies `elf` to `dest` without debug info (needs the `llvm-tools` rustup
/// component).
fn stripped_copy(elf: &Path, dest: &Path) -> Result<(), String> {
    if let Some(objcopy) = llvm_objcopy() {
        run(Command::new(objcopy)
            .arg("--strip-debug")
            .arg(elf)
            .arg(dest))
    } else {
        eprintln!(
            "xtask: llvm-objcopy not found (rustup component `llvm-tools`); embedding init with \
             debug info"
        );
        fs::copy(elf, dest)
            .map(|_| ())
            .map_err(|e| format!("failed to copy {}: {e}", elf.display()))
    }
}

/// `<sysroot>/lib/rustlib/<host triple>/bin/llvm-objcopy`
fn llvm_objcopy() -> Option<PathBuf> {
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .args(["--print", "sysroot"])
        .output()
        .ok()?;
    let sysroot = PathBuf::from(String::from_utf8(output.stdout).ok()?.trim());
    fs::read_dir(sysroot.join("lib").join("rustlib"))
        .ok()?
        .flatten()
        .map(|entry| entry.path().join("bin").join("llvm-objcopy"))
        .find(|candidate| candidate.is_file())
}

fn cargo_build(
    root: &Path,
    package: &str,
    release: bool,
    init_elf: Option<&Path>,
) -> Result<(), String> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    run(Command::new(cargo)
        .current_dir(root)
        .args(["build", "--package", package, "--target", TARGET])
        .args(release.then_some("--release"))
        .envs(init_elf.map(|path| ("RAVEN_INIT_ELF", path))))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DebugMode {
    Normal,
    WaitsForGdb,
}
impl DebugMode {
    pub(crate) const fn get_qemu_args(self) -> &'static [&'static str] {
        match self {
            Self::Normal => &[],
            Self::WaitsForGdb => &["-s", "-S"],
        }
    }
}

fn qemu(root: &Path, kernel: &Path, options: &Options, mode: DebugMode) -> Result<(), String> {
    // -s = gdbserver on :1234, -S = freeze CPU until a debugger attaches.
    if mode == DebugMode::WaitsForGdb {
        eprintln!("waiting for GDB: gdb-multiarch {} -ex 'target remote :1234'", kernel.display());
    }

    let sbi = options
        .sbi
        .as_deref()
        .map_or_else(|| "default".as_ref(), Path::as_os_str);

    run(Command::new("qemu-system-riscv64")
        .current_dir(root)
        .args(["-machine", "virt", "-m", "128M", "-nographic", "-serial", "mon:stdio"])
        .arg("-bios")
        .arg(sbi)
        .arg("-kernel")
        .arg(kernel)
        // -s = gdbserver on :1234, -S = freeze the CPU until a debugger attaches.
        .args(mode.get_qemu_args()))
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let status = cmd
        .status()
        .map_err(|e| format!("failed to start `{program}`: {e} (is it installed and on PATH?)"))?;
    if status.success() { Ok(()) } else { Err(format!("`{program}` exited with {status}")) }
}

/// `<target dir>/<triple>/<debug|release>`
fn artifact_dir(root: &Path, release: bool) -> PathBuf {
    let target_dir = match env::var_os("CARGO_TARGET_DIR") {
        Some(dir) => root.join(dir), // `join` keeps an absolute path as-is
        None => root.join("target"),
    };
    target_dir
        .join(TARGET)
        .join(if release { "release" } else { "debug" })
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("xtask must live in <workspace>/crates/xtask")
        .to_path_buf()
}
