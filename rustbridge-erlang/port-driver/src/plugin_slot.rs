//! The driver's plugin, shared by the thread that runs requests and the one that reads them

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use rustbridge_consumer::NativePlugin;

use crate::error::PortError;

/// Holds the plugin, and makes sure that only one thread shuts it down
#[derive(Default)]
pub struct PluginSlot {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
enum State {
    #[default]
    Empty,
    /// The thread that runs requests is loading the plugin, or shutting it down
    Busy,
    Loaded(Arc<NativePlugin>),
    /// Erlang closed the port
    Closed,
}

impl PluginSlot {
    /// Get the plugin, for the length of a call.
    pub fn get(&self) -> Result<Arc<NativePlugin>, PortError> {
        match &*self.lock() {
            State::Loaded(plugin) => Ok(plugin.clone()),
            _ => Err(PortError::PluginNotLoaded),
        }
    }

    /// Load the plugin with this function.
    pub fn load(
        &self,
        load: impl FnOnce() -> Result<NativePlugin, PortError>,
    ) -> Result<(), PortError> {
        {
            let mut state = self.lock();
            match *state {
                State::Empty => *state = State::Busy,
                State::Closed => return Err(PortError::PluginNotLoaded),
                State::Busy | State::Loaded(_) => return Err(PortError::PluginAlreadyLoaded),
            }
        }
        match load() {
            Ok(plugin) => {
                self.set(State::Loaded(Arc::new(plugin)));
                Ok(())
            }
            Err(e) => {
                self.set(State::Empty);
                Err(e)
            }
        }
    }

    /// Shut the plugin down.
    pub fn shutdown(&self) -> Result<(), PortError> {
        let plugin = {
            let mut state = self.lock();
            match std::mem::replace(&mut *state, State::Busy) {
                State::Loaded(plugin) => plugin,
                other => {
                    *state = other;
                    return Err(PortError::PluginNotLoaded);
                }
            }
        };
        let result = plugin.shutdown();
        drop(plugin);
        self.set(State::Empty);
        Ok(result?)
    }

    /// Shut the plugin down if it is loaded, even during a call, and load no other.
    ///
    /// Waits for a plugin that is being loaded or shut down. A call in progress has the plugin's
    /// `shutdown_timeout_ms` to finish.
    pub fn close(&self) {
        let previous = {
            let mut state = self
                .changed
                .wait_while(self.lock(), |state| matches!(state, State::Busy))
                .unwrap_or_else(PoisonError::into_inner);
            std::mem::replace(&mut *state, State::Closed)
        };
        if let State::Loaded(plugin) = previous {
            // Nobody is left to report an error to
            let _ = plugin.shutdown();
        }
    }

    fn set(&self, state: State) {
        *self.lock() = state;
        self.changed.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
#[path = "plugin_slot/plugin_slot_tests.rs"]
mod plugin_slot_tests;
