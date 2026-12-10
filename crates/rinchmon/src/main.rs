//! rinchmon's executable: opens the window.

use rinch::prelude::*;

fn main() {
    let settings = rinchmon::settings::Settings::load();
    let dark = settings.scheme == rinchmon::settings::Scheme::Dark;
    App::new(rinchmon::app::root)
        .window_props(rinchmon::app::window_props(&settings))
        .theme(rinchmon::ui::theme(dark))
        .run();
}
