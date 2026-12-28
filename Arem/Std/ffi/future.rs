use std::future::Future as RustFuture;
use std::marker::PhantomData;

pub trait Operation<T>: Send {
    fn into_future(self) -> impl RustFuture<Output = T> + Send;
}

impl<T, F: RustFuture<Output = T> + Send> Operation<T> for F {
    fn into_future(self) -> impl RustFuture<Output = T> + Send {
        self
    }
}

pub type Future<T, F> = (F, PhantomData<fn() -> T>);

pub fn future<T, F>(operation: F) -> Future<T, F> {
    (operation, PhantomData)
}

pub fn into_future<T, F: Operation<T>>(future: Future<T, F>) -> impl RustFuture<Output = T> + Send {
    future.0.into_future()
}
