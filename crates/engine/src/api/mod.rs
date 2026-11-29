mod assistant;
mod catalog;
mod connections;
mod consoles;
mod editor;
mod history;
mod notebooks;
mod results;
mod runs;
mod tables;
mod updater;
mod workspace;

use std::time::Duration;

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
