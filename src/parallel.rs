use std::cell::Cell;
use std::marker::PhantomData;

pub use tsuzuri_diagnostics::parallel::*;

thread_local! {
    static CLI_SCOPE_DEPTH: Cell<usize> = const { Cell::new(0) };
}

pub struct CommandLineScope(PhantomData<*const ()>);

impl CommandLineScope {
    pub fn enter() -> Self {
        CLI_SCOPE_DEPTH.with(|depth| depth.set(depth.get() + 1));
        Self(PhantomData)
    }
}

impl Drop for CommandLineScope {
    fn drop(&mut self) {
        CLI_SCOPE_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

/// Returns [`Parallelism::command_line`] inside a CLI [`CommandLineScope`], and
/// [`Parallelism::library`] (single-threaded when `TSUZURI_THREADS` is unset) for library callers.
pub fn active() -> Parallelism {
    if CLI_SCOPE_DEPTH.with(|depth| depth.get() > 0) {
        Parallelism::command_line()
    } else {
        Parallelism::library()
    }
}
