use diagnostics::{Error, Result};

use crate::components::runtime_status::{self, TailEvent};

pub async fn run(lines: usize, follow: bool) -> Result<()> {
    let (history, mut stream) = runtime_status::open_tail(lines).await.map_err(|error| {
        Error::project(
            format!("could not open the runtime log stream: {error}"),
            "start the bot with distime run, then retry distime tail",
        )
    })?;

    for entry in history {
        println!("{}", entry.line);
    }
    if !follow {
        return Ok(());
    }

    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => return Ok(()),
            event = stream.next() => match event {
                Ok(Some(TailEvent::Entry(entry))) => println!("{}", entry.line),
                Ok(Some(TailEvent::Gap { dropped })) => {
                    eprintln!(
                        "[distime] log stream fell behind; {dropped} entries were no longer available"
                    );
                }
                Ok(None) => {
                    return Err(Error::project(
                        "the runtime closed the log stream",
                        "check distime status and restart the runtime if it stopped",
                    ));
                }
                Err(error) => {
                    return Err(Error::project(
                        format!("the runtime log stream failed: {error}"),
                        "check distime status and reconnect with distime tail",
                    ));
                }
            }
        }
    }
}
