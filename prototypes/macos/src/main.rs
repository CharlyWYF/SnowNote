// Keep the standalone smoke-test harness on the production Mac backend.
#[path = "../../../src/docking.rs"]
mod docking;
#[path = "../../../src/platform/macos/mod.rs"]
mod macos;

fn main() {
    macos::run();
}
