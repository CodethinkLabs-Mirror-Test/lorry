/// There was a problem pulling from an upstream git repo.
pub use crate::git_mirror::GitMirrorError;
/// The mirroring operation failed.
pub use crate::MirroringError;
/// There was an error trying to push the newly-updated internal repository to the downstream.
pub use crate::PushToMirrorError;
