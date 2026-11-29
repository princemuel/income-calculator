# ravenos (ra·vuh·nuhs)

An experimental 64-bit RISC-V operating system kernel written in Rust.

Ravenos is a bare-metal S-mode kernel targeting `riscv64gc-unknown-none-elf`. The goal is to progressively implement the core subsystems of a real operating system; console I/O, privilege separation, batch execution, and virtual memory—on QEMU-emulated RISC-V hardware, without relying on any existing OS or runtime.

## Milestones

- [x] Bare-metal environment setup (`no_std`)
- [x] Bootstrapping via SBI / OpenSBI
- [x] Basic UART/Console text output (`println!` macro)
- [ ] Batch application loading and execution (U/S privilege separation)
- [ ] Memory management & SV39 paging
- [ ] Process scheduling & IPC

## Workspace Layout

```text
ravenos/
├── Cargo.toml                 # Virtual workspace manifest
├── rust-toolchain.toml        # Pinned Rust toolchain + riscv64gc target
├── .cargo/config.toml         # Cargo aliases, rustflags, and build settings
├── firmware/rustsbi-qemu.bin  # Optional custom SBI blob (QEMU's OpenSBI is default)
└── crates/
    ├── abi/                   # raven-abi:    syscall IDs, errno, shared types
    ├── libraven/              # libraven:     user runtime (_start, panic, syscalls, println!)
    ├── init/                  # raven-init:   first user-space process (U-mode)
    ├── kernel/                # raven-kernel: S-mode kernel
    └── xtask/                 # xtask:        host build, QEMU runner, and GDB helper
```

## Prerequisites

- **Rust Toolchain:** Installed via [rustup](https://rustup.rs) (Linux, macOS, or WSL2). `rust-toolchain.toml` automatically selects the pinned toolchain and `riscv64gc-unknown-none-elf` target.
- **`llvm-tools` component** _(recommended, strips debug info from embedded `init` ELF)_:

  ```bash
  rustup component add llvm-tools
  ```

- **QEMU (`qemu-system-riscv64` >= 7.0):**
  - **Arch Linux:** `sudo pacman -S qemu-system-riscv`
  - **Ubuntu / Debian:** `sudo apt install qemu-system-misc`
  - **macOS:** `brew install qemu`
- **GDB (`gdb-multiarch`)** _(optional, for kernel & userspace debugging)_

## Quick Start

Clone the repository and boot the kernel in QEMU:

```bash
git clone https://github.com/princemuel/ravenos.git
cd ravenos
cargo xtask run
```

## Build & Run Workflow (`cargo xtask`)

The `xtask` runner compiles `raven-init`, embeds a debug-stripped copy into `raven-kernel`, and launches QEMU or GDB.

### Commands

| Command             | Description                                                                      |
| :------------------ | :------------------------------------------------------------------------------- |
| `cargo xtask build` | Build `raven-init` (U-mode) and `raven-kernel` (S-mode).                         |
| `cargo xtask run`   | Build and boot the kernel in QEMU (`virt` machine, 128 MB RAM).                  |
| `cargo xtask debug` | Build and launch QEMU halted at the first instruction (`-S`), waiting for GDB.   |
| `cargo xtask gdb`   | Attach `gdb-multiarch` with both `raven-kernel` and `raven-init` symbols loaded. |

### Options

| Flag            | Applies To            | Description                                                                      |
| :-------------- | :-------------------- | :------------------------------------------------------------------------------- |
| `--release`     | All                   | Build or load symbols using the optimized `--release` profile.                   |
| `--sbi <path>`  | `run`, `debug`        | Use custom SBI firmware (e.g., `firmware/rustsbi-qemu.bin`) instead of OpenSBI.  |
| `--gdb`         | `run`                 | Enable the QEMU GDB stub (`-gdb tcp::<port>`) without halting at startup.        |
| `--port <port>` | `run`, `debug`, `gdb` | Use `tcp::<port>` instead of default `1234` (implies `--gdb` on `run`).          |
| `-- <args...>`  | `run`, `debug`, `gdb` | Forward trailing arguments directly to `qemu-system-riscv64` or `gdb-multiarch`. |

### Debugging Examples

**Early-boot debugging (halt at reset):**

```bash
# Terminal 1: boot paused at the first instruction
cargo xtask debug

# Terminal 2: attach GDB with kernel & init symbols
cargo xtask gdb
```

**Non-blocking attach on a custom port:**

```bash
# Terminal 1: boot normally with GDB stub open
cargo xtask run --port 1235

# Terminal 2: attach once userspace is running
cargo xtask gdb --port 1235
```

**Forwarding extra QEMU or GDB flags:**

```bash
# Log interrupts and CPU resets in QEMU
cargo xtask run -- -d int,cpu_reset

# Attach GDB, set a breakpoint, and continue immediately
cargo xtask gdb -- -ex "b kmain" -ex "c"
```

### Troubleshooting

- **Exiting QEMU (`-nographic`):** Because QEMU runs with `-serial mon:stdio`, `Ctrl+C` is forwarded to the guest kernel instead of terminating QEMU. Press **`Ctrl+A`**, release both keys, then press **`X`** to exit (or **`Ctrl+A` `C`** to toggle the QEMU monitor).

- **GDB not found:** `cargo xtask gdb` automatically searches `PATH` for `gdb-multiarch`, `riscv64-elf-gdb`, and `riscv64-unknown-elf-gdb` (or uses `$GDB` if set). Install whichever package your OS provides (`gdb-multiarch` on Debian/Ubuntu, `riscv64-elf-gdb` on Arch Linux/macOS).

  ```bash
  sudo ln -s "\$(command -v riscv64-elf-gdb)" /usr/local/bin/gdb-multiarch
  ```

- **Port `1234` already in use:** If another QEMU instance or GDB server is bound to `1234`, pass `--port <port>` to both QEMU and GDB:

  ```bash
  cargo xtask debug --port 1235
  cargo xtask gdb --port 1235
  ```

- **`llvm-objcopy not found` warning during build:** Install `llvm-tools` (`rustup component add llvm-tools`) so `xtask` strips debug symbols from the `raven-init` binary embedded inside the kernel image. Without it, `xtask` falls back to embedding the unstripped ELF, which increases kernel image size.

## License

Licensed under either of the [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE) licenses at your option.
