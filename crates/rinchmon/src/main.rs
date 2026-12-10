//! rinchmon's executable: opens the window.

use rinch::prelude::*;

fn main() {
    let dark = rinchmon::settings::Settings::load().scheme == rinchmon::settings::Scheme::Dark;
    App::new(rinchmon::app::root)
        .window_props(rinchmon::app::window_props())
        .theme(rinchmon::ui::theme(dark))
        .run();
}
