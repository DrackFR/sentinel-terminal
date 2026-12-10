use std::sync::{Arc, Mutex};

use crate::StorageError;

pub(crate) struct Connection<T: Send + 'static>(Arc<ConnectionOwner<T>>);

struct ConnectionOwner<T: Send + 'static> {
    connection: Mutex<Option<T>>,
    runtime: tokio::runtime::Handle,
}

impl<T: Send + 'static> Drop for ConnectionOwner<T> {
    fn drop(&mut self) {
        let connection = self
            .connection
            .get_mut()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(connection) = connection.take() {
            self.runtime.spawn_blocking(move || drop(connection));
        }
    }
}

impl<T: Send + 'static> Clone for Connection<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Send + 'static> Connection<T> {
    pub(crate) fn from_open(connection: T, runtime: tokio::runtime::Handle) -> Self {
        Self(Arc::new(ConnectionOwner {
            connection: Mutex::new(Some(connection)),
            runtime,
        }))
    }

    pub(crate) async fn open(
        open: impl FnOnce() -> Result<T, StorageError> + Send + 'static,
    ) -> Result<Self, StorageError> {
        let runtime = tokio::runtime::Handle::current();
        // Construct the owner inside the task so even a cancelled open closes off-thread.
        tokio::task::spawn_blocking(move || {
            Ok(Self(Arc::new(ConnectionOwner {
                connection: Mutex::new(Some(open()?)),
                runtime,
            })))
        })
        .await?
    }

    pub(crate) async fn run<R: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut T) -> Result<R, StorageError> + Send + 'static,
    ) -> Result<R, StorageError> {
        let owner = Arc::clone(&self.0);
        tokio::task::spawn_blocking(move || {
            let mut lock = owner
                .connection
                .lock()
                .map_err(|_| StorageError::PoisonedConnection)?;
            let connection = lock
                .as_mut()
                .ok_or(StorageError::InvalidData("closed connection"))?;
            operation(connection)
        })
        .await?
    }
}
