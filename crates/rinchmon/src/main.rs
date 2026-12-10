//! Opens the rinchmon window.

use rinch::prelude::*;

fn main() {
    App::new(rinchmon::app::root)
        .window_props(rinchmon::app::window_props())
        .theme(ThemeProviderProps::default())
        .run();
}
