use crate::Engine;
use crate::model::*;

impl Engine {
    /// Starts a check now, fire and forget. It does nothing while a check runs, while a release is
    /// held, or while one downloads or installs.
    pub fn update_check(&self) {
        self.shared.update_check()
    }

    /// Starts downloading the release the snapshot offers. `Stale` unless the snapshot offers
    /// `version` or already holds it.
    pub fn update_download(&self, version: String) -> Result<(), UpdateError> {
        self.shared.update_download(&version)
    }

    /// Answers `Confirm` with what a restart would end, until `accepted` covers it. Then it stops
    /// the assistant's turns, installs the verified download, and asks the shell to relaunch.
    pub async fn update_install(
        &self,
        version: String,
        accepted: Option<RestartImpact>,
    ) -> Result<InstallReply, UpdateError> {
        self.shared.update_install(&version, accepted).await
    }

    /// Saves the track and checks it at once. `Busy` while a download or an install runs.
    pub fn update_set_track(&self, track: UpdateTrack) -> Result<(), UpdateError> {
        self.shared.update_set_track(track)
    }
}
