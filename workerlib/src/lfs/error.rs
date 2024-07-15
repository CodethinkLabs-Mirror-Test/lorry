use std::io::Error as IoError;

use crate::common::FileDownloadError;

use walkdir::Error as WalkDirError;

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("Download error: {0}")]
    DownloadError(#[from] FileDownloadError),
    #[error("FS error: {0}")]
    FSError(#[from] WalkDirError),
    #[error("IO Error: {0}")]
    IoError(#[from] IoError)
}
