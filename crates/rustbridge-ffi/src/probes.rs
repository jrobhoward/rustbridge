//! Probes where calls enter and leave the plugin, for tracers such as `bpftrace`
//!
//! They are compiled in by the `probes` feature. Tracing scripts depend on the
//! names and arguments of the probes, so changing them is a breaking change.

#[cfg(feature = "probes")]
pub(crate) use enabled::Call;

#[cfg(not(feature = "probes"))]
pub(crate) use disabled::Call;

#[cfg(feature = "probes")]
mod enabled {
    anyprobe::probes! {
        provider = "rustbridge";

        /// A JSON call reached the plugin
        pub fn call__start(type_tag: &str, request: &[u8]);

        /// A binary call reached the plugin
        pub fn call_raw__start(message_id: u32, request: &[u8]);

        /// A call of either kind is about to return to the host, on the thread that
        /// it started on. The error code is 0 on success.
        pub fn call__done(error_code: u32, response: &[u8]);
    }

    /// A call in progress
    pub(crate) struct Call(());

    impl Call {
        pub(crate) fn json(type_tag: &str, request: &[u8]) -> Self {
            anyprobe::fire!(call__start(type_tag, request));
            Self(())
        }

        pub(crate) fn binary(message_id: u32, request: &[u8]) -> Self {
            anyprobe::fire!(call_raw__start(message_id, request));
            Self(())
        }

        pub(crate) fn done(self, error_code: u32, response: &[u8]) {
            anyprobe::fire!(call__done(error_code, response));
            std::mem::forget(self);
        }
    }

    /// Runs if the plugin panics, which the host sees as error 11
    impl Drop for Call {
        fn drop(&mut self) {
            anyprobe::fire!(call__done(11, &[]));
        }
    }
}

#[cfg(not(feature = "probes"))]
mod disabled {
    pub(crate) struct Call;

    impl Call {
        pub(crate) fn json(_type_tag: &str, _request: &[u8]) -> Self {
            Self
        }

        pub(crate) fn binary(_message_id: u32, _request: &[u8]) -> Self {
            Self
        }

        pub(crate) fn done(self, _error_code: u32, _response: &[u8]) {}
    }
}

#[cfg(all(test, feature = "probes"))]
#[path = "probes/probes_tests.rs"]
mod probes_tests;
