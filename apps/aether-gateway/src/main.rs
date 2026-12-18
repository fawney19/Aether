#[cfg(all(not(target_env = "msvc"), feature = "jemalloc"))]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

mod bootstrap;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    bootstrap::main()
}
