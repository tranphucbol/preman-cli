//! Ctrl-C, listened for from the moment it is asked for.
//!
//! `tokio::signal::ctrl_c()` installs its handler only when its future is first polled, so a
//! Ctrl-C that lands between asking and waiting kills the process instead of stopping it. A mock
//! says it listens and then waits; a caller that reads that line and presses Ctrl-C at once hits
//! exactly that gap.

use preman_errors::PremanError;
use tokio::runtime::Runtime;

#[cfg(unix)]
type Listener = tokio::signal::unix::Signal;
#[cfg(windows)]
type Listener = tokio::signal::windows::CtrlC;

pub struct Interrupts {
    runtime: Runtime,
    listener: Listener,
}

impl Interrupts {
    /// Installs the handler now: from here on a Ctrl-C is counted, not fatal.
    pub fn listen() -> Result<Self, PremanError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| PremanError::new(e.to_string()))?;
        let listener = {
            let _context = runtime.enter();
            install().map_err(|e| PremanError::new(format!("cannot wait for Ctrl-C: {e}")))?
        };
        Ok(Self { runtime, listener })
    }

    /// Blocks until the next Ctrl-C, or one already pressed since `listen`.
    pub fn next(&mut self) {
        self.runtime.block_on(self.listener.recv());
    }
}

#[cfg(unix)]
fn install() -> std::io::Result<Listener> {
    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
}

#[cfg(windows)]
fn install() -> std::io::Result<Listener> {
    tokio::signal::windows::ctrl_c()
}
