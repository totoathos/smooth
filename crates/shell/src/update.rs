//! Upstream release notices only. This fork never downloads or executes an update.
use crate::jobs::{Link, Msg};
use smooth_core::release::{self, Release, REPO};
use smooth_platform::{util::thread, web};
use std::path::{Path, PathBuf};

/// What came of looking for a new version.
pub enum Answer {
    Newest(Release),
    /// There is no release, or none this program could use.
    Nothing,
    Silence,
}

/// What is remembered between two runs.
pub fn memory_file() -> PathBuf {
    crate::app::file("update.json")
}
fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}
/// The files next to the program that updating needs: the one to come and the one before.
fn new(exe: &Path) -> PathBuf {
    exe.with_extension("new.exe")
}
fn old(exe: &Path) -> PathBuf {
    exe.with_extension("old.exe")
}
/// Once nobody needs them any more.
pub fn clean() {
    clean_beside(&exe());
}
pub fn clean_beside(exe: &Path) {
    for f in [new(exe), old(exe)] {
        let _ = std::fs::remove_file(f);
    }
}

pub fn look(link: &Link) {
    let link = link.clone();
    thread("update", move || {
        link.send(Msg::Release(match web::get(&format!("https://api.github.com/repos/{REPO}/releases/latest")) {
            Ok(t) => release::read(&t).map_or(Answer::Nothing, Answer::Newest),
            Err(e) if web::missing(&e) => Answer::Nothing,
            Err(_) => Answer::Silence,
        }));
    });
}
