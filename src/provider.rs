use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

/// Wires Larascraper into the application: its configuration and its commands.
///
/// ```ignore
/// Application::configure().with_providers(|providers| {
///     providers.add(LarascraperServiceProvider);
/// })
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct LarascraperServiceProvider;

impl ServiceProvider for LarascraperServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
    }
}
