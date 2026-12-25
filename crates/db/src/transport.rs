use std::{any::Any, fmt, sync::Arc};

use async_trait::async_trait;

use crate::{DbError, HostPort};

/// A way to reach a server, whatever its engine: directly, or through a tunnel.
#[async_trait]
pub trait Transport: Send + Sync {
    /// Opens a route to `target`. Calling it again for the same target may
    /// return the same route.
    async fn open(&self, target: &HostPort) -> Result<Route, DbError>;

    /// Closes every open route at once, before the Mac sleeps or the app quits
    /// (CON-4). Sessions on them are lost. Never waits.
    fn close(&self) {}
}

/// The way straight to the server.
#[derive(Clone, Copy, Debug, Default)]
pub struct Direct;

#[async_trait]
impl Transport for Direct {
    async fn open(&self, target: &HostPort) -> Result<Route, DbError> {
        Ok(Route::direct(target))
    }
}

/// An open way to a server.
#[derive(Clone)]
pub struct Route {
    /// The address to connect to. Through a tunnel this is a local port.
    pub dial: HostPort,
    /// The database server's real name. TLS must check this one, never `dial`
    /// (API-1, CON-2).
    pub verify_host: String,
    keep_alive: Option<Arc<dyn Any + Send + Sync>>,
}

impl Route {
    /// A route straight to the server.
    pub fn direct(target: &HostPort) -> Self {
        Self { dial: target.clone(), verify_host: target.host.clone(), keep_alive: None }
    }

    /// A route through a local port. The tunnel stays open until every clone of
    /// the route is dropped, so a session must hold on to its route (CON-3).
    pub fn tunnel(local_port: u16, target: &HostPort, tunnel: Arc<dyn Any + Send + Sync>) -> Self {
        Self {
            dial: HostPort { host: "127.0.0.1".into(), port: local_port },
            verify_host: target.host.clone(),
            keep_alive: Some(tunnel),
        }
    }

    /// Whether it goes through a tunnel.
    pub fn is_tunnel(&self) -> bool {
        self.keep_alive.is_some()
    }
}

impl fmt::Debug for Route {
    /// Leaves out the hosts, which must not reach a log (SEC-2).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Route").field("tunnel", &self.is_tunnel()).finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tunnel_dials_loopback_but_verifies_the_real_host() {
        let target = HostPort { host: "db.example.com".into(), port: 3306 };
        let tunnel = Arc::new(());
        let route = Route::tunnel(50_000, &target, tunnel.clone());
        assert_eq!(route.dial, HostPort { host: "127.0.0.1".into(), port: 50_000 });
        assert_eq!(route.verify_host, "db.example.com");

        let session_copy = route.clone();
        drop(route);
        assert_eq!(Arc::strong_count(&tunnel), 2, "the session keeps the tunnel open");
        drop(session_copy);
        assert_eq!(Arc::strong_count(&tunnel), 1);
    }
}
