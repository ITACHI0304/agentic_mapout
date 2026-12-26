//! A throwaway project folder to ask questions about.
#![allow(dead_code)]

use mapout::Engine;
use mapout::graph::Confidence;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

pub struct Project {
    pub dir: TempDir,
}

/// Builds a project from `=== path` headers followed by file contents.
pub fn project(text: &str) -> Project {
    let project = Project {
        dir: tempfile::tempdir().expect("temporary folder"),
    };
    for part in text.split("=== ").skip(1) {
        let (path, content) = part.split_once('\n').expect("path line");
        project.write(path.trim(), content);
    }
    project
}

impl Project {
    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    pub fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        let file = self.root().join(path);
        std::fs::create_dir_all(file.parent().expect("parent")).expect("folder");
        std::fs::write(file, content).expect("write");
    }

    pub fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root().join(path)).expect("read")
    }

    pub fn engine(&self) -> Engine {
        Engine::open(self.root()).expect("open")
    }

    /// Line of the first occurrence of `marker` in a file.
    pub fn line(&self, path: &str, marker: &str) -> u32 {
        let text = self.read(path);
        let at = text.lines().position(|l| l.contains(marker));
        at.unwrap_or_else(|| panic!("no {marker:?} in {path}")) as u32 + 1
    }

    /// Uses of the definition on the line with `marker`, as `path:line`, with a
    /// `?` in front of guesses.
    pub fn uses(&self, path: &str, marker: &str) -> Vec<String> {
        let mut engine = self.engine();
        let edges = engine
            .references(path, self.line(path, marker))
            .expect("references");
        let show = |e: &mapout::graph::Edge| {
            let mark = match e.confidence {
                Confidence::Exact => "",
                Confidence::Guess => "?",
            };
            format!("{mark}{}:{}", engine.graph().file(e.file).path, e.line)
        };
        edges.iter().map(show).collect()
    }

    /// Asserts that uses of a definition are the lines holding these markers;
    /// `?` in front of a path expects a guess.
    #[track_caller]
    pub fn check(&self, path: &str, marker: &str, expected: &[(&str, &str)]) {
        let mut wanted: Vec<String> = expected
            .iter()
            .map(|(file, text)| match file.strip_prefix('?') {
                Some(file) => format!("?{file}:{}", self.line(file, text)),
                None => format!("{file}:{}", self.line(file, text)),
            })
            .collect();
        let mut found = self.uses(path, marker);
        wanted.sort();
        found.sort();
        assert_eq!(found, wanted, "uses of {marker:?} in {path}");
    }

    /// Runs git here, away from the settings of whoever runs the tests.
    pub fn git(&self, args: &[&str]) {
        let status = Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .current_dir(self.root())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("git");
        assert!(status.status.success(), "git {args:?}: {status:?}");
    }

    pub fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", "state", "--allow-empty"]);
    }
}
