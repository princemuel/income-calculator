//! Build/run helper: `cargo xtask <build|run|debug|gdb> [--release] [--sbi
//! <path>] [--gdb] [--port <port>]`. Runs on the host; everything else in
//! the workspace targets `riscv64gc-unknown-none-elf`.
#![expect(clippy::std_instead_of_alloc)]
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};

const TARGET: &str = "riscv64gc-unknown-none-elf";
const KERNEL_PACKAGE: &str = "raven-kernel";
const INIT_PACKAGE: &str = "raven-init";
const DEFAULT_GDB_PORT: u16 = 1234;
const GDB_CANDIDATES: &[&str] = &["gdb-multiarch", "riscv64-elf-gdb", "riscv64-unknown-elf-gdb"];
const QEMU_BIN: &str = "qemu-system-riscv64";

const USAGE: &str = "\
usage: cargo xtask <command> [options] [-- <extra args>...]

commands:
  build    build init (user space) and the kernel
  run      build, then boot the kernel in QEMU
  debug    like run, but halt at startup and wait for GDB
  gdb      attach a RISC-V gdb with kernel and init symbols loaded

options:
  --release          optimized build / use release symbols
  --sbi <path>       use this SBI firmware (e.g. firmware/rustsbi-qemu.bin);
                     default is QEMU's bundled OpenSBI
  --gdb              enable the GDB stub on `run` without halting at startup
  --port <port>      use tcp::<port> for QEMU/GDB (default: 1234; implies --gdb)";

#[derive(Debug, Default)]
struct Options {
    release: bool,
    sbi: Option<PathBuf>,
    gdb: bool,
    port: Option<u16>,
    extra_args: Vec<String>,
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
            "--" => {
                options.extra_args.extend(args);
                break;
            }
            "--release" => options.release = true,
            "--gdb" => options.gdb = true,
            "--port" => {
                let raw = args.next().ok_or("--port needs a port number")?;
                let port = raw
                    .parse()
                    .map_err(|err| format!("invalid port `{raw}`: {err}"))?;
                options.gdb = true;
                options.port = Some(port);
            }
            "--sbi" => {
                let path = args.next().ok_or("--sbi needs a path")?;
                options.sbi = Some(PathBuf::from(path));
            }
            other => return Err(format!("unknown option `{other}`\n\n{USAGE}")),
        }
    }

    let port = options.port.unwrap_or(DEFAULT_GDB_PORT);
    let root = workspace_root();
    match command.as_str() {
        "build" => {
            if !options.extra_args.is_empty() {
                return Err("`build` does not accept trailing `--` arguments".to_owned());
            }
            build(&root, &options).map(|_| ())
        }
        "run" => {
            let kernel = build(&root, &options)?;
            let stub =
                if options.gdb { GdbStub::EnabledNoWait { port } } else { GdbStub::Disabled };
            qemu(&root, &kernel, &options, stub)
        }
        "debug" => {
            let kernel = build(&root, &options)?;
            qemu(&root, &kernel, &options, GdbStub::WaitForAttach { port })
        }
        "gdb" => attach_gdb(&root, options.release, port, &options.extra_args),
        "help" | "--help" | "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    }
}

/// Searches `PATH` for the first matching executable name (appending `.exe` on
/// Windows).
fn find_in_path<I, S>(candidates: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let paths = env::var_os("PATH")?;

    candidates.into_iter().find_map(|candidate| {
        let candidate = candidate.as_ref();
        let bin_name = if env::consts::EXE_SUFFIX.is_empty() {
            Cow::Borrowed(candidate)
        } else {
            Cow::Owned(format!("{candidate}{}", env::consts::EXE_SUFFIX))
        };

        env::split_paths(&paths)
            .map(|dir| dir.join(bin_name.as_ref()))
            .find(|full| full.is_file())
    })
}

/// Resolves `qemu-system-riscv64` from `$QEMU` or `PATH` with OS-specific
/// install hints.
fn find_qemu() -> Result<PathBuf, String> {
    if let Some(qemu) = env::var_os("QEMU") {
        return Ok(PathBuf::from(qemu));
    }

    find_in_path([QEMU_BIN]).ok_or_else(|| {
        let hint = cfg_select! {
            target_os = "macos" => "install via Homebrew: `brew install qemu`",
            target_os = "linux" => {
                "install via your package manager:\n  - Arch Linux:    sudo pacman -S \
                 qemu-system-riscv\n  - Ubuntu/Debian: sudo apt install qemu-system-misc\n  - \
                 Fedora:        sudo dnf install qemu-system-riscv"
            }
            target_os = "windows" => "install QEMU for Windows or run inside WSL2",
            _ => "install QEMU with RISC-V 64 support and ensure it is on PATH",
        };
        format!("`{QEMU_BIN}` not found on PATH (set $QEMU to override)\n{hint}")
    })
}

/// Resolves the RISC-V GDB binary from `$GDB` or `PATH`.
fn find_gdb() -> Result<PathBuf, String> {
    if let Some(gdb) = env::var_os("GDB") {
        return Ok(PathBuf::from(gdb));
    }

    find_in_path(GDB_CANDIDATES).ok_or_else(|| {
        let hint = cfg_select! {
            target_os = "macos" => "install via Homebrew: `brew install riscv64-elf-gdb`",
            target_os = "linux" => {
                "install via your package manager:\n  - Arch Linux:    sudo pacman -S \
                 riscv64-elf-gdb\n  - Ubuntu/Debian: sudo apt install gdb-multiarch"
            }
            _ => "install a RISC-V capable GDB and ensure it is on PATH",
        };
        format!(
            "no RISC-V GDB found on PATH (tried: {}; set $GDB to override)\n{hint}",
            GDB_CANDIDATES.join(", ")
        )
    })
}

/// Launches `gdb-multiarch` configured for RV64 with both kernel and init
/// symbols.
fn attach_gdb(root: &Path, release: bool, port: u16, extra_args: &[String]) -> Result<(), String> {
    let gdb = find_gdb()?;
    let out_dir = artifact_dir(root, release);
    let kernel = out_dir.join(KERNEL_PACKAGE);
    let init = out_dir.join(INIT_PACKAGE);

    if !kernel.is_file() {
        return Err(format!(
            "kernel ELF not found at {} (run `cargo xtask build{}` first)",
            kernel.display(),
            if release { " --release" } else { "" }
        ));
    }

    let init_args = init
        .is_file()
        .then(|| ["-ex".to_owned(), format!("add-symbol-file {}", init.display())])
        .into_iter()
        .flatten();

    exec_or_run(
        Command::new(gdb)
            .current_dir(root)
            .arg("-n")
            .args(["-ex", "set confirm off"])
            .args(["-ex", "set pagination off"])
            .args(["-ex", "set architecture riscv:rv64"])
            .args(["-ex", "set disassemble-next-line auto"])
            .args(["-ex", "set riscv use-compressed-breakpoints yes"])
            .arg(&kernel)
            .args(init_args)
            .args(["-ex", &format!("target remote 127.0.0.1:{port}")])
            .args(extra_args),
    )
}

fn exec_or_run(cmd: &mut Command) -> Result<(), String> {
    cfg_select! {
        unix => {
            use std::os::unix::process::CommandExt as _;
            let err = cmd.exec();
            Err(format!(
                "failed to exec `{}`: {err} (is it installed and on PATH?)",
                cmd.get_program().to_string_lossy()
            ))
        }
        _ => run(cmd),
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
    let Some(objcopy) = llvm_objcopy() else {
        eprintln!(
            "xtask: llvm-objcopy not found (rustup component `llvm-tools`); embedding init with \
             debug info"
        );
        return fs::copy(elf, dest)
            .map(|_| ())
            .map_err(|e| format!("failed to copy {}: {e}", elf.display()));
    };

    run(Command::new(objcopy)
        .arg("--strip-debug")
        .arg(elf)
        .arg(dest))
}

/// `<sysroot>/lib/rustlib/<host triple>/bin/llvm-objcopy`
fn llvm_objcopy() -> Option<PathBuf> {
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .args(["--print", "sysroot"])
        .output()
        .ok()?;
    let sysroot = PathBuf::from(String::from_utf8(output.stdout).ok()?.trim());
    let bin_name = format!("llvm-objcopy{}", env::consts::EXE_SUFFIX);

    fs::read_dir(sysroot.join("lib").join("rustlib"))
        .ok()?
        .flatten()
        .map(|entry| entry.path().join("bin").join(&bin_name))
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
enum GdbStub {
    Disabled,
    EnabledNoWait { port: u16 },
    WaitForAttach { port: u16 },
}

impl GdbStub {
    fn qemu_args(self) -> impl Iterator<Item = String> {
        let args = match self {
            Self::Disabled => [None, None, None],
            Self::EnabledNoWait { port } => {
                [Some("-gdb".to_owned()), Some(format!("tcp::{port}")), None]
            }
            Self::WaitForAttach { port } => {
                [Some("-gdb".to_owned()), Some(format!("tcp::{port}")), Some("-S".to_owned())]
            }
        };

        args.into_iter().flatten()
    }

    fn print_hint(self, release: bool) {
        let (label, port) = match self {
            Self::Disabled => return,
            Self::EnabledNoWait { port } => ("GDB stub listening (non-blocking)", port),
            Self::WaitForAttach { port } => ("waiting for GDB", port),
        };
        let rel = if release { " --release" } else { "" };
        let port_flag =
            if port == DEFAULT_GDB_PORT { String::new() } else { format!(" --port {port}") };
        eprintln!("{label}: attach with `cargo xtask gdb{rel}{port_flag}`");
    }
}

fn qemu(root: &Path, kernel: &Path, options: &Options, stub: GdbStub) -> Result<(), String> {
    let qemu_bin = find_qemu()?;
    stub.print_hint(options.release);

    let sbi = options
        .sbi
        .as_deref()
        .map_or_else(|| "default".as_ref(), Path::as_os_str);

    run(Command::new(qemu_bin)
        .current_dir(root)
        .args(["-machine", "virt", "-m", "128M", "-nographic", "-serial", "mon:stdio"])
        .arg("-bios")
        .arg(sbi)
        .arg("-kernel")
        .arg(kernel)
        .args(stub.qemu_args())
        .args(&options.extra_args))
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
