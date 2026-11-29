use crate::model::*;
use crate::{Engine, files, notebook_file};

impl Engine {
    pub async fn notebook_open(&self, path: String) -> Result<NotebookOpened, FileReadError> {
        let read = move || {
            files::open(&path).map(|f| NotebookOpened {
                binding: f.binding,
                name: f.name,
                notebook: notebook_file::parse(&f.text),
            })
        };
        self.shared
            .runtime
            .spawn_blocking(read)
            .await
            .unwrap_or_else(|e| Err(FileReadError::Io { message: e.to_string() }))
    }

    /// The notebook is printed here, never in the webview (decision 9).
    pub async fn notebook_save(
        &self,
        target: SaveTarget,
        notebook: NotebookText,
    ) -> Result<NotebookSaved, FileWriteError> {
        let write = move || {
            let (text, plain) = notebook_file::print(&notebook);
            files::save(target, &text).map(|f| NotebookSaved { binding: f.binding, name: f.name, plain })
        };
        self.shared
            .runtime
            .spawn_blocking(write)
            .await
            .unwrap_or_else(|e| Err(FileWriteError::Io { message: e.to_string() }))
    }
}
