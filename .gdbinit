set confirm off
set pagination off
set architecture riscv:rv64
set disassemble-next-line auto
set riscv use-compressed-breakpoints yes

# Load kernel symbols as primary executable and add unstripped userspace symbols

file target/riscv64gc-unknown-none-elf/debug/raven-kernel
add-symbol-file target/riscv64gc-unknown-none-elf/debug/raven-init

# Connect to QEMU's GDB stub

target remote 127.0.0.1:1234
