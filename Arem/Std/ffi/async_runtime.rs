use ::tokio::runtime::Runtime;
use ::tokio::sync::oneshot::Receiver;
use ::tokio::task::JoinHandle;
use std::io;
use std::time::Duration;

pub(super) fn runtime(workers: u32) -> io::Result<Runtime> {
    if workers == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected at least one worker",
        ));
    }
    ::tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers as usize)
        .enable_all()
        .build()
}

pub(super) fn sleep(runtime: &Runtime, millis: u64) -> JoinHandle<()> {
    runtime.spawn(async move { ::tokio::time::sleep(Duration::from_millis(millis)).await })
}

pub(super) fn abort<T>(task: JoinHandle<T>) -> JoinHandle<T> {
    task.abort();
    task
}

pub(super) fn join<T>(runtime: &Runtime, task: JoinHandle<T>) -> io::Result<T> {
    check_blocking()?;
    runtime.block_on(task).map_err(io::Error::other)
}

pub(super) fn receive<T>(runtime: &Runtime, receiver: Receiver<T>) -> io::Result<T> {
    check_blocking()?;
    runtime
        .block_on(receiver)
        .map_err(|err| io::Error::new(io::ErrorKind::BrokenPipe, err))
}

fn check_blocking() -> io::Result<()> {
    if ::tokio::runtime::Handle::try_current().is_ok() {
        return Err(io::Error::other("cannot block inside a Tokio runtime"));
    }
    Ok(())
}
