#[path = r"..\..\..\src\import.rs"]
pub mod import;
#[path = r"..\..\..\src\library.rs"]
pub mod library;
#[path = r"..\..\..\src\network.rs"]
mod network;
#[path = r"..\..\..\src\transport.rs"]
pub mod transport;

// The Windows player posts its latest event to the pipe's mailbox instead of waking a UI toolkit.
mod mailbox {
    use crate::transport::Packet;
    use std::sync::{Arc, Mutex};

    pub mod context {
        pub type Context = std::sync::Arc<super::Latest<crate::transport::Packet>>;
    }
    pub use context as egui;

    pub struct Latest<T>(pub Mutex<Option<T>>);

    impl Latest<Packet> {
        pub fn new(mailbox: &context::Context) -> Arc<Self> {
            mailbox.clone()
        }

        pub fn post(&self, value: Packet) {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(value);
        }

        pub fn take(&self) -> Option<Packet> {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
        }
    }
}

pub mod player {
    use crate::mailbox as pulse_ui;
    include!(r"..\..\..\src\player.rs");

    impl Default for Player {
        fn default() -> Self {
            Self::new(&Arc::new(Latest(std::sync::Mutex::new(None))))
        }
    }
}
