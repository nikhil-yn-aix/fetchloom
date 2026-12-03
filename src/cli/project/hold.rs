//! taking the project lock for a command that changes the project, waiting while another
//! fetchloom holds it.

use std::time::Duration;

use crate::cli::Context;
use crate::error::{Error, Kind};
use crate::output::Warning;
use crate::project::{Held, Hold, Project};

pub(in crate::cli) enum Waited<T> {
    Held(Held),
    Ready(T),
}

/// takes the project lock, waiting while another fetchloom changes the project.
pub(in crate::cli) async fn hold(
    context: &Context,
    project: &Project,
    command: &str,
) -> Result<Held, Error> {
    match hold_until(context, project, command, || {
        Ok(None::<std::convert::Infallible>)
    })
    .await?
    {
        Waited::Held(held) => Ok(held),
        Waited::Ready(never) => match never {},
    }
}

pub(in crate::cli) async fn hold_until<T>(
    context: &Context,
    project: &Project,
    command: &str,
    mut ready: impl FnMut() -> Result<Option<T>, Error>,
) -> Result<Waited<T>, Error> {
    let mut told = false;
    let mut told_owner = false;
    let mut setup = Some(context.output.setup("Locking", "the project"));
    // on a terminal this counts the seconds spent waiting until the hold is taken
    let mut _waiting = None;
    loop {
        if context.stop.is_asked() {
            return Err(Error::new(
                Kind::Interrupted,
                "stopped while waiting for another fetchloom",
            ));
        }
        if told && let Some(answer) = ready()? {
            return Ok(Waited::Ready(answer));
        }
        match project.hold(command)? {
            Hold::Held(mut held) => {
                if let Some(path) = held.removed_unread() {
                    context.output.warn(
                        Warning::ProjectOwnerRemoved,
                        &format!(
                            "removed {}, which no fetchloom wrote for this folder, as a cloned or copied project can hold, and went on",
                            path.display()
                        ),
                    );
                }
                if project.finish_pending()? {
                    context.output.step(
                        "Finished",
                        "data.lock, which a stopped command left behind data.toml",
                    );
                }
                return Ok(Waited::Held(held));
            }
            Hold::Busy(holder) if !told => {
                // the line about the other fetchloom says what the wait is
                drop(setup.take());
                let who = holder.as_deref().unwrap_or("another fetchloom");
                _waiting = Some(
                    context
                        .output
                        .waiting("Waiting", &format!("for {who} working in this project")),
                );
                told = true;
            }
            Hold::Owner(message) if !told_owner => {
                drop(setup.take());
                _waiting = Some(context.output.waiting("Waiting", &message));
                told = true;
                told_owner = true;
            }
            Hold::Unchecked { who, path } => return Err(unchecked(&who, &path)),
            Hold::Busy(_) | Hold::Owner(_) => {}
        }
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(200)) => {}
            () = context.stop.asked() => return Err(Error::new(Kind::Interrupted, "stopped while waiting for another fetchloom")),
        }
    }
}

/// the error for a project that another system's fetchloom, `who`, may hold from a machine this
/// one cannot check. the record at `path` says so, and waiting would not end if that record is
/// gone.
fn unchecked(who: &str, path: &std::path::Path) -> Error {
    Error::new(
        Kind::ProjectInvalid,
        format!(
            "{who} may be working in this project from another system, which this machine cannot check, so this command did not wait for it"
        ),
    )
    .help(format!(
        "if no fetchloom runs in this project there, as when the project was copied from that system, delete {}, then run the command again",
        path.display()
    ))
}
