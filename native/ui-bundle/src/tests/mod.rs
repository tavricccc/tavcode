mod bundle;
mod update;

use crate::files::BundleFiles;

/// The embedded bundle with some files replaced or, with `None`, removed.
fn edited(changes: &[(&str, Option<&str>)]) -> BundleFiles {
    let mut files = BundleFiles::embedded();
    for (path, content) in changes {
        match content {
            Some(content) => files.files.insert((*path).to_owned(), content.as_bytes().into()),
            None => files.files.remove(*path),
        };
    }
    files
}
