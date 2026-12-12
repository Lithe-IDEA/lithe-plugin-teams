use lithe_plugin_sdk::Backend;

mod app;
mod editor;
mod handoff;
mod lang;
mod relay;
mod store;
mod view;

fn main() {
    let mut backend = Backend::new("lithe-teams").version(env!("CARGO_PKG_VERSION"));
    let app = app::Teams::default();
    backend
        .scoped_view("teams.draw", move |event, context| {
            app.handle(event, context)
        })
        .expect("the declared view function has a valid ID");
    std::process::exit(backend.listen());
}
