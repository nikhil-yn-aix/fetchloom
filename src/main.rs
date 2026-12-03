//! the `fetchloom` command.

// musl's allocator is slow under many threads, so the static linux build uses mimalloc
#[cfg(all(target_os = "linux", target_env = "musl"))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> std::process::ExitCode {
    fetchloom::main()
}
