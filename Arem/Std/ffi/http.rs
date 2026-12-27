use ::reqwest::Client;
use ::tokio::{runtime::Runtime, task::JoinHandle};
use std::io;
use std::time::Duration;

pub(super) fn client(timeout_millis: u64) -> io::Result<Client> {
    if timeout_millis == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "HTTP timeout must be positive",
        ));
    }
    Client::builder()
        .timeout(Duration::from_millis(timeout_millis))
        .build()
        .map_err(request_error)
}

pub(super) fn get(
    runtime: &Runtime,
    client: &Client,
    url: String,
    limit: u32,
) -> JoinHandle<io::Result<Vec<u8>>> {
    let client = client.clone();
    runtime.spawn(async move {
        let mut response = client.get(url).send().await.map_err(request_error)?;
        if !response.status().is_success() {
            return Err(io::Error::other(format!("HTTP {}", response.status())));
        }
        let limit = limit as usize;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(request_error)? {
            if chunk.len() > limit - body.len() {
                return Err(io::Error::other("HTTP response exceeds the byte limit"));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    })
}

fn request_error(error: ::reqwest::Error) -> io::Error {
    let kind = if error.is_timeout() {
        io::ErrorKind::TimedOut
    } else {
        io::ErrorKind::Other
    };
    io::Error::new(kind, error.without_url())
}
