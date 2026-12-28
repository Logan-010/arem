use std::io;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{Builder, JoinHandle};

pub struct MVar<T>(Arc<Slot<T>>);
pub type Worker<T> = Box<dyn FnOnce() -> T + Send + 'static>;

struct Slot<T> {
    value: Mutex<Option<T>>,
    changed: Condvar,
}

pub(super) fn available_parallelism() -> io::Result<u32> {
    u32::try_from(std::thread::available_parallelism()?.get()).map_err(io::Error::other)
}

fn slot<T>(value: Option<T>) -> MVar<T> {
    MVar(Arc::new(Slot {
        value: Mutex::new(value),
        changed: Condvar::new(),
    }))
}

pub(super) fn new_empty<T>() -> MVar<T> {
    slot(None)
}

pub(super) fn new<T>(value: T) -> MVar<T> {
    slot(Some(value))
}

pub(super) fn share<T>(cell: &MVar<T>) -> MVar<T> {
    MVar(Arc::clone(&cell.0))
}

pub(super) fn take<T>(cell: &MVar<T>) -> T {
    let value = cell.0.value.lock().unwrap();
    let mut value = cell
        .0
        .changed
        .wait_while(value, |value| value.is_none())
        .unwrap();
    let result = value.take().unwrap();
    cell.0.changed.notify_all();
    result
}

pub(super) fn put<T>(cell: &MVar<T>, item: T) {
    let value = cell.0.value.lock().unwrap();
    let mut value = cell
        .0
        .changed
        .wait_while(value, |value| value.is_some())
        .unwrap();
    *value = Some(item);
    cell.0.changed.notify_all();
}

pub(super) fn try_take<T>(cell: &MVar<T>) -> Result<T, ()> {
    let result = cell.0.value.lock().unwrap().take();
    if result.is_some() {
        cell.0.changed.notify_all();
    }
    result.ok_or(())
}

pub(super) fn try_put<T>(cell: &MVar<T>, item: T) -> Result<(), T> {
    let mut value = cell.0.value.lock().unwrap();
    if value.is_some() {
        return Err(item);
    }
    *value = Some(item);
    cell.0.changed.notify_all();
    Ok(())
}

pub(super) fn fork_os<T>(work: Worker<T>) -> io::Result<JoinHandle<T>>
where
    T: Send + 'static,
{
    Builder::new().spawn(work)
}

pub(super) fn join_thread<T>(thread: JoinHandle<T>) -> io::Result<T> {
    thread
        .join()
        .map_err(|_| io::Error::other("Arem OS thread panicked"))
}

pub struct IOVar<T>(Arc<Mutex<T>>);

pub(super) fn iovar_new<T>(value: T) -> IOVar<T> {
    IOVar(Arc::new(Mutex::new(value)))
}

pub(super) fn iovar_share<T>(cell: &IOVar<T>) -> IOVar<T> {
    IOVar(Arc::clone(&cell.0))
}

pub(super) fn iovar_read<T: Clone>(cell: &IOVar<T>) -> io::Result<T> {
    cell.0
        .lock()
        .map(|value| value.clone())
        .map_err(|_| io::Error::other("IOVar is poisoned"))
}

pub(super) fn iovar_swap<T>(cell: &IOVar<T>, value: T) -> io::Result<T> {
    let mut stored = cell
        .0
        .lock()
        .map_err(|_| io::Error::other("IOVar is poisoned"))?;
    Ok(std::mem::replace(&mut *stored, value))
}

pub(super) fn iovar_write<T>(cell: &IOVar<T>, value: T) -> io::Result<()> {
    iovar_swap(cell, value).map(drop)
}

pub(super) fn sync_channel<T>(capacity: u32) -> (mpsc::SyncSender<T>, mpsc::Receiver<T>) {
    mpsc::sync_channel(capacity as usize)
}

pub(super) fn sync_send<T>(sender: &mpsc::SyncSender<T>, value: T) -> Result<(), T> {
    sender.send(value).map_err(|error| error.0)
}

pub(super) fn sync_receive<T>(receiver: &mpsc::Receiver<T>) -> io::Result<T> {
    receiver
        .recv()
        .map_err(|error| io::Error::new(io::ErrorKind::BrokenPipe, error))
}

pub struct Semaphore(Arc<SemaphoreState>);

struct SemaphoreState {
    counts: Mutex<Counts>,
    changed: Condvar,
}

struct Counts {
    permits: u32,
    next: u64,
    serving: u64,
}

pub(super) fn sem_new(permits: u32) -> Semaphore {
    Semaphore(Arc::new(SemaphoreState {
        counts: Mutex::new(Counts {
            permits,
            next: 0,
            serving: 0,
        }),
        changed: Condvar::new(),
    }))
}

pub(super) fn sem_share(sem: &Semaphore) -> Semaphore {
    Semaphore(Arc::clone(&sem.0))
}

pub(super) fn sem_wait(sem: &Semaphore) {
    let counts = sem.0.counts.lock().unwrap();
    let mut counts = sem
        .0
        .changed
        .wait_while(counts, |counts| counts.permits == 0)
        .unwrap();
    counts.permits -= 1;
}

pub(super) fn sem_try_wait(sem: &Semaphore) -> bool {
    let mut counts = sem.0.counts.lock().unwrap();
    if counts.permits == 0 {
        return false;
    }
    counts.permits -= 1;
    true
}

pub(super) fn qsem_wait(sem: &Semaphore) {
    qnsem_wait(sem, 1);
}

pub(super) fn qnsem_wait(sem: &Semaphore, permits: u32) {
    if permits == 0 {
        return;
    }
    let mut counts = sem.0.counts.lock().unwrap();
    let ticket = counts.next;
    counts.next = counts.next.wrapping_add(1);
    let mut counts = sem
        .0
        .changed
        .wait_while(counts, |counts| {
            counts.serving != ticket || counts.permits < permits
        })
        .unwrap();
    counts.permits -= permits;
    counts.serving = counts.serving.wrapping_add(1);
    sem.0.changed.notify_all();
}

pub(super) fn sem_signal(sem: &Semaphore) -> io::Result<()> {
    qnsem_signal(sem, 1)
}

pub(super) fn qnsem_signal(sem: &Semaphore, permits: u32) -> io::Result<()> {
    let mut counts = sem.0.counts.lock().unwrap();
    counts.permits = counts
        .permits
        .checked_add(permits)
        .ok_or_else(|| io::Error::other("semaphore permit count overflow"))?;
    sem.0.changed.notify_all();
    Ok(())
}
