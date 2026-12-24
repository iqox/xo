use std::any::{Any, type_name};
use std::fmt;
use std::sync::Arc;

use xo_config::WorldName;

#[derive(Clone)]
pub struct Note {
    pub from: WorldName,
    type_name: &'static str,
    message: Arc<dyn Any + Send + Sync>,
}

impl Note {
    pub(crate) fn new<T: Any + Send + Sync>(from: WorldName, message: T) -> Self {
        Self {
            from,
            type_name: type_name::<T>(),
            message: Arc::new(message),
        }
    }

    #[must_use]
    pub fn read<T: Any>(&self) -> Option<&T> {
        self.message.downcast_ref()
    }
}

impl fmt::Debug for Note {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Note")
            .field("from", &self.from)
            .field("type_name", &self.type_name)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Note {
    fn eq(&self, other: &Self) -> bool {
        self.from == other.from && Arc::ptr_eq(&self.message, &other.message)
    }
}
