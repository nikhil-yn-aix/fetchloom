//! links to a share on onedrive, sharepoint, box, nextcloud or owncloud. these answer with the
//! share's web page, not its file, so the refusal tells the reader how to get the file.

use url::Url;

use crate::error::{Error, Kind};
use crate::shown::Shown;
use crate::source::share::{cloud_download, service};

/// the error for a share link that answered with a web page, or none when `url` is not a share
/// link.
pub(in crate::cli) fn page_refused(url: &Url) -> Option<Error> {
    let browser = format!(
        "download the file from that page in a browser, then add the file it saved with `{}`",
        crate::suggested::command("add <file>")
    );
    if let Some(service) = service(url) {
        return Some(
            Error::new(
                Kind::SourceInvalid,
                format!(
                    "{} answered with a {service} page, not the file",
                    Shown(url)
                ),
            )
            .help(browser),
        );
    }
    let download = cloud_download(url)?;
    Some(
        Error::new(
            Kind::SourceInvalid,
            format!(
                "{} answered with a web page, such as a nextcloud share's page, not the file",
                Shown(url)
            ),
        )
        .help(format!(
            "{browser}. if it is a nextcloud or owncloud share, the same link with /download gives the file: {}",
            Shown(&download)
        )),
    )
}
