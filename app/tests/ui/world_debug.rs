//! How a [`World`] prints in cucumber's output when a scenario fails. Only
//! formatting: not worth a scenario, so it is excluded from the coverage.

use std::fmt;

use crate::world::World;

impl fmt::Debug for World {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("World")
            .field("first_name", &self.session().state.first_name)
            .field("last_name", &self.session().state.last_name)
            .field("error", &self.session().state.error)
            .finish_non_exhaustive()
    }
}
