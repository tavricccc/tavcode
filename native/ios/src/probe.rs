//! Lets the UI tests read what the app thinks and tap what it drew. GPUI does
//! not expose its elements to iOS accessibility, so tests cannot find them.
//! Inactive unless the tests set `TAVCODE_PROBE`.

use std::{cell::RefCell, env, fs, path::PathBuf, sync::LazyLock};

use gpui::{AnyElement, IntoElement, Styled, canvas};
use serde_json::{Map, Value, json};

static FILE: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
    env::var_os("TAVCODE_PROBE")?;
    Some(PathBuf::from(env::var_os("HOME")?).join("Documents/probe.json"))
});

thread_local! {
    static STATE: RefCell<Map<String, Value>> = RefCell::default();
}

pub fn record(key: &str, value: impl Into<Value>) {
    let Some(file) = FILE.as_ref() else { return };
    let value = value.into();
    STATE.with_borrow_mut(|state| {
        if state.get(key) == Some(&value) {
            return;
        }
        state.insert(key.to_owned(), value);
        // Replaced in one step so a test never reads half a file.
        let partial = file.with_extension("partial");
        let written = fs::write(&partial, Value::Object(state.clone()).to_string())
            .and_then(|()| fs::rename(&partial, file));
        if let Err(error) = written {
            eprintln!("probe: {error}");
        }
    });
}

/// Records where the parent element is on screen. The parent must be `relative`.
pub fn frame(name: &str) -> AnyElement {
    let key = format!("frame.{name}");
    canvas(
        move |bounds, _, _| {
            record(
                &key,
                json!([
                    f32::from(bounds.origin.x),
                    f32::from(bounds.origin.y),
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height)
                ]),
            )
        },
        |_, _, _, _| {},
    )
    .absolute()
    // Without these it would start after the parent's padding and content.
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}
